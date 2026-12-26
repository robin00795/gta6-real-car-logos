//! `.carpatch` files (versions 2 and 3), as `carswap.dll` and PengVIn read them.
//!
//! Little endian: "CARPATCH", u32 version, u32 flags, u32 parts, u32 0, u64 archive size; per part:
//! u64 offset, u64 old length, u64 new length, u32 starts, u32 0, the starts (u64 each). Version 2
//! then stores the original bytes and the new bytes; version 3 stores the original's SHA-256 and
//! only the new bytes.
//!
//! A part may be longer than what it replaces (its archive's table, patched too, gives the new sizes).
//! In the file, its end lies over other entries' data, so it is only given to reads that start exactly
//! where one of its pieces starts, which is how the game reads them, or inside what it replaces.

#[cfg(feature = "profile")]
use crate::{metrics::Metrics, reads::LookupMode};
use memmap2::{Advice, Mmap};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::ops::Range;
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::sync::atomic::AtomicBool;
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

const NEEDS_UNSIGNED: u32 = 1;
const MAX_STARTS: u32 = 4096;

#[derive(Debug)]
enum Original {
    Mapped(Range<usize>),
    Sha256([u8; 32]),
}

#[derive(Debug)]
struct Part {
    offset: u64,
    /// Sorted reads that get this part. No starts: replaced in place, for any read.
    starts: Vec<u64>,
    old_len: u64,
    original: Original,
    new: Range<usize>,
    #[cfg(test)]
    start_checks: AtomicUsize,
}

impl Part {
    fn end(&self) -> u64 {
        self.offset + self.new.len() as u64
    }

    /// Where what it replaces ends.
    fn old_end(&self) -> u64 {
        self.offset + self.old_len
    }

    #[cfg(feature = "profile")]
    fn has_start_linear(&self, at: u64) -> bool {
        self.starts.iter().any(|start| {
            #[cfg(test)]
            self.start_checks.fetch_add(1, Relaxed);
            *start == at
        })
    }

    fn has_start(&self, at: u64) -> bool {
        let (mut low, mut high) = (0, self.starts.len());
        while low < high {
            #[cfg(test)]
            self.start_checks.fetch_add(1, Relaxed);
            let middle = low + (high - low) / 2;
            if self.starts[middle] < at {
                low = middle + 1;
            } else if self.starts[middle] > at {
                high = middle;
            } else {
                return true;
            }
        }
        false
    }

    /// Whether a read that starts at `at` gets this part.
    #[cfg(any(not(feature = "profile"), test))]
    fn answers(&self, at: u64) -> bool {
        #[cfg(test)]
        self.start_checks.store(0, Relaxed);
        // An added entry has 16 old bytes; the others also answer a read that goes on inside them.
        self.starts.is_empty()
            || (self.old_len > 16 && at > self.offset && at < self.old_end())
            || self.has_start(at)
    }

    #[cfg(feature = "profile")]
    fn answers_profile(&self, at: u64, mode: LookupMode) -> bool {
        #[cfg(test)]
        self.start_checks.store(0, Relaxed);
        self.starts.is_empty()
            || (self.old_len > 16 && at > self.offset && at < self.old_end())
            || match mode {
                LookupMode::Linear => self.has_start_linear(at),
                LookupMode::Indexed => self.has_start(at),
            }
    }
}

/// The part of a read that a patch gives: which bytes of the read, and those bytes.
pub struct Piece<'a> {
    pub place: Range<usize>,
    pub bytes: &'a [u8],
}

pub struct Patch {
    pub name: String,
    pub archive_size: u64,
    /// It changes an archive's table: the game must not check that archive's signature.
    pub needs_unsigned: bool,
    /// Set at its first use, which is written in the log.
    pub used: AtomicBool,
    file: Mmap,
    parts: Vec<Part>,
    /// Maximum replacement end among all parts through the same index.
    prefix_ends: Vec<u64>,
    /// Whether offset sorting cannot change replacement overlay precedence.
    can_index_by_offset: bool,
}

impl Patch {
    pub fn open(path: &Path) -> Result<Patch, String> {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let file = File::open(path).map_err(|e| format!("{name}: {e}"))?;
        // SAFETY: the file is in this mod's data folder. The mod replaces it by renaming only.
        let map = unsafe { Mmap::map(&file) }.map_err(|e| format!("{name}: {e}"))?;
        // The parts' headers lie far apart: without this, reading them alone makes the system read about
        // half of the file. Only a hint, so a failure does not matter.
        let _ = map.advise(Advice::Random);
        let patch = Patch::parse(name, map)?;
        let _ = patch.file.advise(Advice::Normal);
        Ok(patch)
    }

    fn parse(name: String, file: Mmap) -> Result<Patch, String> {
        let (archive_size, flags, mut parts) =
            parse(&file).ok_or_else(|| format!("{name}: not a valid .carpatch file"))?;
        let can_index_by_offset = parts.iter().enumerate().all(|(i, earlier)| {
            parts[i + 1..].iter().all(|later| {
                earlier.offset <= later.offset
                    || earlier.end() <= later.offset
                    || later.end() <= earlier.offset
            })
        });
        if can_index_by_offset {
            // Equal offsets retain their serialized order. Out-of-order overlapping replacements
            // retain the full ordered path instead of changing their overlay precedence.
            parts.sort_by_key(|p| p.offset);
        }
        let mut prefix_ends = Vec::with_capacity(parts.len());
        let mut farthest_end = 0;
        for part in &parts {
            farthest_end = farthest_end.max(part.end());
            prefix_ends.push(farthest_end);
        }
        Ok(Patch {
            name,
            archive_size,
            needs_unsigned: flags & NEEDS_UNSIGNED != 0,
            used: AtomicBool::new(false),
            file,
            parts,
            prefix_ends,
            can_index_by_offset,
        })
    }

    /// Whether both replace the same data of one archive.
    pub fn conflicts(&self, other: &Patch) -> bool {
        self.archive_size == other.archive_size
            && self.parts.iter().any(|a| {
                other
                    .parts
                    .iter()
                    .any(|b| a.offset < b.old_end() && b.offset < a.old_end())
            })
    }

    /// Whether `archive` holds the original bytes of every part.
    pub fn fits(&self, archive: &File) -> std::io::Result<bool> {
        let mut now = vec![0; 1 << 20];
        for p in &self.parts {
            match &p.original {
                Original::Mapped(old) => {
                    let mut at = p.offset;
                    for old in self.file[old.clone()].chunks(now.len()) {
                        let now = &mut now[..old.len()];
                        archive.read_exact_at(now, at)?;
                        if now != old {
                            return Ok(false);
                        }
                        at += old.len() as u64;
                    }
                }
                Original::Sha256(expected) => {
                    let mut hash = Sha256::new();
                    let mut at = p.offset;
                    let mut left = p.old_len;
                    while left != 0 {
                        let len = left.min(now.len() as u64) as usize;
                        archive.read_exact_at(&mut now[..len], at)?;
                        hash.update(&now[..len]);
                        at += len as u64;
                        left -= len as u64;
                    }
                    if hash.finalize().as_slice() != expected {
                        return Ok(false);
                    }
                }
            }
        }
        Ok(true)
    }

    fn candidate_range(&self, at: u64, len: usize) -> Range<usize> {
        if len == 0 {
            return 0..0;
        }
        if !self.can_index_by_offset {
            return 0..self.parts.len();
        }
        let end = at.saturating_add(len as u64);
        // Before `first`, every prefix maximum is at most `at`, so every such part has ended. An
        // earlier part that still overlaps makes its whole prefix end above `at`, and is included.
        let first = self
            .prefix_ends
            .partition_point(|prefix_end| *prefix_end <= at);
        // Sorted offsets let us exclude the first part at or beyond the read end and all after it.
        let last = first + self.parts[first..].partition_point(|part| part.offset < end);
        first..last
    }

    /// Profile-only lookup with an independently selectable V2-compatible exhaustive scan.
    #[cfg(feature = "profile")]
    pub fn pieces_profile<'a>(
        &'a self,
        at: u64,
        len: usize,
        mode: LookupMode,
        metrics: &'a Metrics,
    ) -> impl Iterator<Item = Piece<'a>> + 'a {
        let candidates = match mode {
            LookupMode::Linear => 0..self.parts.len(),
            LookupMode::Indexed => self.candidate_range(at, len),
        };
        let file: &[u8] = &self.file;
        let end = at.saturating_add(len as u64);
        self.parts[candidates].iter().filter_map(move |p| {
            metrics.note_candidate();
            let (from, to) = (at.max(p.offset), end.min(p.end()));
            if from >= to || !p.answers_profile(at, mode) {
                return None;
            }
            let new = &file[p.new.clone()];
            Some(Piece {
                place: (from - at) as usize..(to - at) as usize,
                bytes: &new[(from - p.offset) as usize..(to - p.offset) as usize],
            })
        })
    }

    /// What this patch gives to a read of `len` bytes at `at`, in the order it is to be written.
    #[cfg(any(not(feature = "profile"), test))]
    pub fn pieces(&self, at: u64, len: usize) -> impl Iterator<Item = Piece<'_>> {
        let file: &[u8] = &self.file;
        let end = at.saturating_add(len as u64);
        self.parts[self.candidate_range(at, len)]
            .iter()
            .filter_map(move |p| {
                let (from, to) = (at.max(p.offset), end.min(p.end()));
                if from >= to || !p.answers(at) {
                    return None;
                }
                let new = &file[p.new.clone()];
                Some(Piece {
                    place: (from - at) as usize..(to - at) as usize,
                    bytes: &new[(from - p.offset) as usize..(to - p.offset) as usize],
                })
            })
    }
}

fn parse(d: &[u8]) -> Option<(u64, u32, Vec<Part>)> {
    let u32_at = |at: usize| {
        Some(u32::from_le_bytes(
            d.get(at..at.checked_add(4)?)?.try_into().ok()?,
        ))
    };
    let u64_at = |at: usize| {
        Some(u64::from_le_bytes(
            d.get(at..at.checked_add(8)?)?.try_into().ok()?,
        ))
    };
    let (version, flags, count, archive) = (u32_at(8)?, u32_at(12)?, u32_at(16)?, u64_at(24)?);
    if d.get(..8)? != b"CARPATCH"
        || !matches!(version, 2 | 3)
        || flags & !NEEDS_UNSIGNED != 0
        || count == 0
        || version == 3 && u32_at(20)? != 0
    {
        return None;
    }
    let mut parts = Vec::new();
    let mut at = 32usize;
    for _ in 0..count {
        let (offset, old_len, new_len) = (
            u64_at(at)?,
            u64_at(at.checked_add(8)?)?,
            u64_at(at.checked_add(16)?)?,
        );
        let (starts, reserved) = (u32_at(at.checked_add(24)?)?, u32_at(at.checked_add(28)?)?);
        at = at.checked_add(32)?;
        if old_len == 0
            || new_len == 0
            || offset.checked_add(old_len.max(new_len))? > archive
            || starts == 0 && old_len != new_len
            || starts > MAX_STARTS
            || version == 3 && reserved != 0
        {
            return None;
        }
        let starts_len = (starts as usize).checked_mul(8)?;
        let payload = at.checked_add(starts_len)?;
        let new = payload.checked_add(if version == 2 {
            usize::try_from(old_len).ok()?
        } else {
            32
        })?;
        let end = new.checked_add(usize::try_from(new_len).ok()?)?;
        if end > d.len() {
            return None;
        }
        let mut owned_starts = Vec::with_capacity(starts as usize);
        for s in d.get(at..payload)?.as_chunks::<8>().0 {
            owned_starts.push(u64::from_le_bytes(*s));
        }
        owned_starts.sort_unstable();
        let original = if version == 2 {
            Original::Mapped(payload..new)
        } else {
            Original::Sha256(d.get(payload..new)?.try_into().ok()?)
        };
        parts.push(Part {
            offset,
            starts: owned_starts,
            old_len,
            original,
            new: new..end,
            #[cfg(test)]
            start_checks: AtomicUsize::new(0),
        });
        at = end;
    }
    (at == d.len()).then_some((archive, flags, parts))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// offset, original bytes, new bytes, starts
    pub type Raw<'a> = (u64, &'a [u8], &'a [u8], &'a [u64]);

    pub fn file(flags: u32, archive: u64, parts: &[Raw]) -> Vec<u8> {
        let mut f = b"CARPATCH".to_vec();
        for v in [2, flags, parts.len() as u32, 0] {
            f.extend(v.to_le_bytes());
        }
        f.extend(archive.to_le_bytes());
        for (offset, old, new, starts) in parts {
            for v in [
                *offset,
                old.len() as u64,
                new.len() as u64,
                starts.len() as u64,
            ] {
                f.extend(v.to_le_bytes());
            }
            starts.iter().for_each(|s| f.extend(s.to_le_bytes()));
            f.extend(*old);
            f.extend(*new);
        }
        f
    }

    pub fn v3_file(flags: u32, archive: u64, parts: &[Raw]) -> Vec<u8> {
        use sha2::{Digest, Sha256};

        let mut f = b"CARPATCH".to_vec();
        for v in [3, flags, parts.len() as u32, 0] {
            f.extend(v.to_le_bytes());
        }
        f.extend(archive.to_le_bytes());
        for (offset, old, new, starts) in parts {
            for v in [
                *offset,
                old.len() as u64,
                new.len() as u64,
                starts.len() as u64,
            ] {
                f.extend(v.to_le_bytes());
            }
            starts.iter().for_each(|s| f.extend(s.to_le_bytes()));
            f.extend(Sha256::digest(old));
            f.extend(*new);
        }
        f
    }

    pub fn patch(flags: u32, archive: u64, parts: &[Raw]) -> Patch {
        let bytes = file(flags, archive, parts);
        let mut map = memmap2::MmapMut::map_anon(bytes.len()).unwrap();
        map.copy_from_slice(&bytes);
        Patch::parse("test".into(), map.make_read_only().unwrap()).unwrap()
    }

    fn v3_patch(flags: u32, archive: u64, parts: &[Raw]) -> Patch {
        let bytes = v3_file(flags, archive, parts);
        let mut map = memmap2::MmapMut::map_anon(bytes.len()).unwrap();
        map.copy_from_slice(&bytes);
        Patch::parse("test".into(), map.make_read_only().unwrap()).unwrap()
    }

    fn given(p: &Patch, at: u64, len: usize) -> Vec<u8> {
        let mut out = vec![b'.'; len];
        for piece in p.pieces(at, len) {
            out[piece.place].copy_from_slice(piece.bytes);
        }
        out
    }

    /// A deliberately simple V2 read implementation. Fixtures are serialized in overlay order.
    pub fn reference_pieces(parts: &[Raw], at: u64, len: usize) -> Vec<(Range<usize>, Vec<u8>)> {
        let end = at.saturating_add(len as u64);
        parts
            .iter()
            .filter_map(|&(offset, old, new, starts)| {
                let old_end = offset + old.len() as u64;
                let answers = starts.is_empty()
                    || (old.len() > 16 && at > offset && at < old_end)
                    || starts.contains(&at);
                let (from, to) = (at.max(offset), end.min(offset + new.len() as u64));
                if !answers || from >= to {
                    return None;
                }
                Some((
                    (from - at) as usize..(to - at) as usize,
                    new[(from - offset) as usize..(to - offset) as usize].to_vec(),
                ))
            })
            .collect()
    }

    #[test]
    fn a_valid_v3_file_is_read_with_sorted_owned_starts() {
        let p = v3_patch(
            1,
            100,
            &[
                (10, b"abc", b"ABC", &[]),
                (20, b"abc", b"ABCDEF", &[24, 20, 20]),
            ],
        );
        assert_eq!(
            (p.archive_size, p.needs_unsigned, p.parts.len()),
            (100, true, 2)
        );
        assert_eq!(
            p.parts[1].starts.clone().into_iter().collect::<Vec<_>>(),
            vec![20, 20, 24]
        );
        assert_eq!(given(&p, 20, 8), b"ABCDEF..");
        assert_eq!(
            given(&p, 24, 2),
            b"EF",
            "duplicate starts retain membership behavior"
        );
        assert_eq!(
            p.pieces(23, 2).count(),
            0,
            "an unlisted start gets no replacement"
        );
    }

    #[test]
    fn a_damaged_v3_file_is_refused() {
        let good = v3_file(0, 100, &[(10, b"abc", b"ABCD", &[24, 10])]);
        assert!(parse(&good).is_some());
        for n in 0..good.len() {
            assert!(parse(&good[..n]).is_none(), "cut to {n} bytes");
        }
        assert!(
            parse(&[&good[..], b"x"].concat()).is_none(),
            "a byte too many"
        );

        for version in [0, 1, 2, 4, u32::MAX] {
            let mut bad = good.clone();
            bad[8..12].copy_from_slice(&version.to_le_bytes());
            assert!(parse(&bad).is_none(), "version {version}");
        }
        for flags in [2, u32::MAX] {
            let mut bad = good.clone();
            bad[12..16].copy_from_slice(&flags.to_le_bytes());
            assert!(parse(&bad).is_none(), "flags {flags}");
        }
        for count in [0, 2, u32::MAX] {
            let mut bad = good.clone();
            bad[16..20].copy_from_slice(&count.to_le_bytes());
            assert!(parse(&bad).is_none(), "part count {count}");
        }
        for at in [0, 20, 60] {
            let mut bad = good.clone();
            bad[at] ^= 1;
            assert!(parse(&bad).is_none(), "magic or reserved field at {at}");
        }

        let huge = u64::MAX.to_le_bytes();
        for at in [32, 40, 48] {
            let mut bad = good.clone();
            bad[at..at + 8].copy_from_slice(&huge);
            assert!(parse(&bad).is_none(), "a huge number at {at}");
        }
        for at in [40, 48] {
            let mut bad = good.clone();
            bad[at..at + 8].copy_from_slice(&0u64.to_le_bytes());
            assert!(parse(&bad).is_none(), "a zero length at {at}");
        }
        let mut excess_starts = good.clone();
        excess_starts[56..60].copy_from_slice(&(MAX_STARTS + 1).to_le_bytes());
        assert!(parse(&excess_starts).is_none(), "too many starts");

        let mut past_file = good.clone();
        past_file[48..56].copy_from_slice(&5u64.to_le_bytes());
        assert!(
            parse(&past_file).is_none(),
            "replacement ends past the patch file"
        );
        assert!(
            parse(&v3_file(0, 12, &[(10, b"abc", b"ABC", &[])])).is_none(),
            "past the archive's end"
        );
        assert!(
            parse(&v3_file(0, 100, &[(10, b"abc", b"ABCD", &[])])).is_none(),
            "grew without starts"
        );
        assert!(parse(&v3_file(0, 100, &[])).is_none(), "no parts");
    }

    #[test]
    fn v3_original_digest_validation_streams_one_mib_chunks() {
        let original: Vec<u8> = (0..2 * (1 << 20) + 17).map(|i| (i % 251) as u8).collect();
        let changed = vec![b'X'; original.len()];
        let p = v3_patch(0, original.len() as u64, &[(0, &original, &changed, &[])]);
        let dir =
            std::env::temp_dir().join(format!("real-car-logos-v3-digest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let matching = dir.join("matching");
        let modified = dir.join("modified");
        std::fs::write(&matching, &original).unwrap();
        let mut different = original.clone();
        different[(1 << 20) + 9] ^= 1;
        std::fs::write(&modified, &different).unwrap();
        let (matching, modified) = (
            File::open(&matching).unwrap(),
            File::open(&modified).unwrap(),
        );
        assert!(matching.metadata().unwrap().len() == modified.metadata().unwrap().len());
        assert!(
            p.fits(&matching).unwrap(),
            "the identical original must pass beyond one buffer"
        );
        assert!(
            !p.fits(&modified).unwrap(),
            "one changed byte after the first buffer must fail"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_valid_file_is_read() {
        let p = patch(
            1,
            100,
            &[
                (10, b"abc", b"ABC", &[]),
                (20, b"abc", b"ABCDEF", &[20, 24]),
            ],
        );
        assert_eq!(
            (p.archive_size, p.needs_unsigned, p.parts.len()),
            (100, true, 2)
        );
        assert!(!patch(0, 100, &[(10, b"abc", b"ABC", &[])]).needs_unsigned);
    }

    #[test]
    fn a_damaged_file_is_refused() {
        let good = file(0, 100, &[(10, b"abc", b"ABCD", &[10])]);
        assert!(parse(&good).is_some());
        for n in 0..good.len() {
            assert!(parse(&good[..n]).is_none(), "cut to {n} bytes");
        }
        assert!(
            parse(&[&good[..], b"x"].concat()).is_none(),
            "a byte too many"
        );
        for (at, why) in [(0, "magic"), (8, "version"), (12, "flags"), (16, "count")] {
            let mut bad = good.clone();
            bad[at] ^= 0x40;
            assert!(parse(&bad).is_none(), "{why}");
        }
        let huge = u64::MAX.to_le_bytes();
        for at in [32, 40, 48] {
            let mut bad = good.clone();
            bad[at..at + 8].copy_from_slice(&huge);
            assert!(parse(&bad).is_none(), "a huge number at {at}");
        }
        assert!(
            parse(&file(0, 12, &[(10, b"abc", b"ABC", &[])])).is_none(),
            "past the archive's end"
        );
        assert!(
            parse(&file(0, 100, &[(10, b"abc", b"ABCD", &[])])).is_none(),
            "grew without starts"
        );
        assert!(parse(&file(0, 100, &[])).is_none(), "no parts");
    }

    #[test]
    fn a_part_in_place_answers_every_read() {
        let p = patch(0, 100, &[(10, b"abcd", b"ABCD", &[])]);
        assert_eq!(given(&p, 0, 20), b"..........ABCD......");
        assert_eq!(given(&p, 12, 4), b"CD..");
        assert_eq!(given(&p, 8, 4), b"..AB");
        assert_eq!(given(&p, 11, 2), b"BC");
        assert_eq!(p.pieces(0, 10).count() + p.pieces(14, 10).count(), 0);
    }

    #[test]
    fn a_part_that_grew_answers_its_own_reads_only() {
        let old = [b'o'; 20];
        let new: Vec<u8> = (b'a'..b'a' + 26).collect();
        let p = patch(0, 200, &[(100, &old, &new, &[100, 122])]);
        assert_eq!(given(&p, 100, 30), b"abcdefghijklmnopqrstuvwxyz....");
        assert_eq!(
            given(&p, 122, 4),
            b"wxyz",
            "a start past the original's end"
        );
        assert_eq!(given(&p, 105, 3), b"fgh", "inside the original");
        assert_eq!(given(&p, 119, 2), b"tu", "its last byte");
        assert_eq!(p.pieces(120, 4).count(), 0, "the next entry's first byte");
        assert_eq!(p.pieces(90, 40).count(), 0, "a read that starts before it");
        // An added entry lies over others: a read inside its 16 old bytes is not its own.
        let p = patch(0, 200, &[(100, &old[..16], &new, &[100])]);
        assert_eq!(p.pieces(101, 4).count(), 0);
        assert_eq!(given(&p, 100, 4), b"abcd");
    }

    #[test]
    fn indexed_pieces_match_the_exhaustive_v2_reference() {
        let long_old = [b'o'; 40];
        let long_new = [b'L'; 40];
        let parts: Vec<Raw> = vec![
            (4, &long_old, &long_new, &[]),
            (
                16,
                b"12345678901234567890",
                b"abcdefghijklmnopqrstuvwxyz",
                &[12, 16, 22, 22, 40, 41],
            ),
            (16, b"1234567890123456", b"UVWXYZ", &[16, 20]),
            (24, b"abcd", b"wxyz", &[]),
            (60, b"abc", b"123", &[]),
            (60, b"abc", b"ghi", &[]),
            (85, b"no", b"NO", &[]),
            (u64::MAX - 4, b"last", b"WXYZ", &[]),
        ];
        let p = patch(0, u64::MAX, &parts);
        for at in 0..=100 {
            for len in 0..=32 {
                let expected = reference_pieces(&parts, at, len);
                let actual: Vec<_> = p
                    .pieces(at, len)
                    .map(|piece| (piece.place, piece.bytes.to_vec()))
                    .collect();
                assert_eq!(actual, expected, "read at {at} of {len} bytes");
            }
        }
        for len in 0..8 {
            let at = u64::MAX - 2;
            let expected = reference_pieces(&parts, at, len);
            let actual: Vec<_> = p
                .pieces(at, len)
                .map(|piece| (piece.place, piece.bytes.to_vec()))
                .collect();
            assert_eq!(actual, expected, "saturating read end, len {len}");
        }
        let actual: Vec<_> = p
            .pieces(u64::MAX - 2, 4)
            .map(|piece| (piece.place, piece.bytes.to_vec()))
            .collect();
        assert_eq!(
            actual,
            vec![(0..2, b"YZ".to_vec())],
            "a saturated read really overlaps the last part"
        );
    }

    #[test]
    fn unsorted_serialized_overlaps_keep_their_original_overlay_order() {
        let fixtures: [(&[Raw], &[u8]); 2] = [
            (
                &[
                    (20, b"12345678", b"dddddddd", &[]),
                    (15, b"1234567890", b"CCCCCCCCCC", &[]),
                    (10, b"123", b"BBB", &[]),
                    (10, b"123", b"AAA", &[]),
                ],
                b"AAA..CCCCCCCCCCddd",
            ),
            (
                &[
                    (20, b"12345678", b"dddddddd", &[]),
                    (10, b"123", b"AAA", &[]),
                    (10, b"123", b"BBB", &[]),
                    (15, b"1234567890", b"CCCCCCCCCC", &[]),
                ],
                b"BBB..CCCCCCCCCCddd",
            ),
        ];

        for (parts, expected) in fixtures {
            let p = patch(0, 100, parts);
            let reference = reference_pieces(parts, 10, 18);
            let actual: Vec<_> = p
                .pieces(10, 18)
                .map(|piece| (piece.place, piece.bytes.to_vec()))
                .collect();
            assert_eq!(actual, reference);
            assert_eq!(given(&p, 10, 18), expected);
        }
    }

    #[test]
    fn the_candidate_index_skips_irrelevant_ranges() {
        let mut parts: Vec<Raw> = (0..512)
            .map(|i| (i * 16, b".." as &[u8], b"XX" as &[u8], &[] as &[u64]))
            .collect();
        parts.reverse();
        let p = patch(0, 512 * 16, &parts);

        let at = 192 * 16;
        let candidates = p.candidate_range(at, 2);
        assert_eq!(candidates.len(), 1);
        assert!(
            candidates.len() < p.parts.len(),
            "a read must not inspect all 512 parts"
        );
        assert_eq!(given(&p, at, 2), b"XX");
        assert_eq!(
            p.candidate_range(at + 2, 14).len(),
            0,
            "the gap between parts"
        );
        assert_eq!(p.candidate_range(at, 0).len(), 0, "an empty read");
        assert_eq!(
            p.candidate_range(512 * 16, 2).len(),
            0,
            "past the final part"
        );
        assert!(p
            .parts
            .windows(2)
            .all(|pair| pair[0].offset <= pair[1].offset));
    }

    #[test]
    fn prefix_ends_keep_an_earlier_long_candidate() {
        let long_old = [b'o'; 30];
        let long_new = [b'L'; 30];
        let parts: Vec<Raw> = vec![
            (0, b"aa", b"AA", &[]),
            (100, &long_old, &long_new, &[]),
            (110, b"bb", b"BB", &[]),
            (140, b"cc", b"CC", &[]),
        ];
        let p = patch(0, 200, &parts);
        let candidates = p.candidate_range(111, 3);
        assert_eq!(
            candidates.len(),
            2,
            "the long part at 100 and the part at 110"
        );
        assert_eq!(
            given(&p, 111, 3),
            b"BLL",
            "ascending overlay order is retained"
        );
    }

    #[test]
    fn equal_offsets_keep_their_serialized_overlay_order() {
        let p = patch(
            0,
            50,
            &[
                (10, b"aa", b"first", &[10]),
                (10, b"bb", b"other", &[10]),
                (10, b"cc", b"last!", &[10]),
            ],
        );
        let bytes: Vec<_> = p.pieces(10, 5).map(|piece| piece.bytes).collect();
        assert_eq!(bytes, [b"first" as &[u8], b"other", b"last!"]);
        assert_eq!(given(&p, 10, 5), b"last!");
    }

    #[test]
    fn replacement_start_membership_uses_binary_search() {
        let starts: Vec<u64> = (0..2048).flat_map(|start| [start, start]).collect();
        let p = patch(
            0,
            20_000,
            &[(10_000, b"1234567890123456", b"ABCDEFGHIJKLMNOP", &starts)],
        );
        assert_eq!(
            p.parts[0].starts.len(),
            4096,
            "duplicate starts remain stored"
        );

        assert!(p.parts[0].answers(2047));
        assert!(
            p.parts[0].start_checks.load(Relaxed) <= 12,
            "membership must not be linear"
        );
        assert!(!p.parts[0].answers(4096));
        assert!(
            p.parts[0].start_checks.load(Relaxed) <= 12,
            "a miss must not scan every start"
        );
    }

    #[cfg(feature = "profile")]
    #[test]
    fn linear_profile_scans_starts_while_indexed_profile_binary_searches() {
        let starts: Vec<u64> = (0..2048).map(|index| 10_000 + index * 2).collect();
        let p = patch(
            0,
            20_000,
            &[(10_000, b"1234567890123456", b"ABCDEFGHIJKLMNOP", &starts)],
        );
        let metrics = Metrics::default();

        assert_eq!(
            p.pieces_profile(10_001, 16, LookupMode::Linear, &metrics)
                .count(),
            0
        );
        assert_eq!(
            p.parts[0].start_checks.load(Relaxed),
            2048,
            "a linear miss must inspect every serialized start"
        );

        assert_eq!(
            p.pieces_profile(10_001, 16, LookupMode::Indexed, &metrics)
                .count(),
            0
        );
        assert!(
            p.parts[0].start_checks.load(Relaxed) <= 12,
            "the indexed profile must retain logarithmic membership"
        );
    }

    #[test]
    fn patches_of_the_same_data_conflict() {
        let a = patch(0, 100, &[(10, b"abcd", b"ABCD", &[])]);
        let at = |archive, offset| patch(0, archive, &[(offset, b"abcd", b"ABCD", &[])]);
        assert!(a.conflicts(&at(100, 13)) && a.conflicts(&at(100, 7)));
        assert!(
            !a.conflicts(&at(100, 14)) && !a.conflicts(&at(100, 6)) && !a.conflicts(&at(200, 10))
        );
    }
}
