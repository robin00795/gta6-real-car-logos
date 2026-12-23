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

use memmap2::{Advice, Mmap};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::ops::Range;
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::sync::atomic::AtomicBool;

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
}

impl Part {
    fn end(&self) -> u64 {
        self.offset + self.new.len() as u64
    }

    /// Where what it replaces ends.
    fn old_end(&self) -> u64 {
        self.offset + self.old_len
    }

    /// Whether a read that starts at `at` gets this part.
    fn answers(&self, at: u64) -> bool {
        // An added entry has 16 old bytes; the others also answer a read that goes on inside them.
        self.starts.is_empty()
            || (self.old_len > 16 && at > self.offset && at < self.old_end())
            || self.starts.contains(&at)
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
}

impl Patch {
    pub fn open(path: &Path) -> Result<Patch, String> {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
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
        let (archive_size, flags, parts) = parse(&file).ok_or_else(|| format!("{name}: not a valid .carpatch file"))?;
        Ok(Patch {
            name,
            archive_size,
            needs_unsigned: flags & NEEDS_UNSIGNED != 0,
            used: AtomicBool::new(false),
            file,
            parts,
        })
    }

    /// Whether both replace the same data of one archive.
    pub fn conflicts(&self, other: &Patch) -> bool {
        self.archive_size == other.archive_size
            && self.parts.iter().any(|a| {
                other.parts.iter().any(|b| a.offset < b.old_end() && b.offset < a.old_end())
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

    /// What this patch gives to a read of `len` bytes at `at`, in the order it is to be written.
    pub fn pieces(&self, at: u64, len: usize) -> impl Iterator<Item = Piece<'_>> {
        let file: &[u8] = &self.file;
        let end = at.saturating_add(len as u64);
        self.parts.iter().filter_map(move |p| {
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
        Some(u32::from_le_bytes(d.get(at..at.checked_add(4)?)?.try_into().ok()?))
    };
    let u64_at = |at: usize| {
        Some(u64::from_le_bytes(d.get(at..at.checked_add(8)?)?.try_into().ok()?))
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
        let (offset, old_len, new_len) = (u64_at(at)?, u64_at(at.checked_add(8)?)?, u64_at(at.checked_add(16)?)?);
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
        let new = payload.checked_add(if version == 2 { usize::try_from(old_len).ok()? } else { 32 })?;
        let end = new.checked_add(usize::try_from(new_len).ok()?)?;
        if end > d.len() {
            return None;
        }
        let mut owned_starts = Vec::with_capacity(starts as usize);
        for s in d.get(at..payload)?.chunks_exact(8) {
            owned_starts.push(u64::from_le_bytes(s.try_into().ok()?));
        }
        owned_starts.sort_unstable();
        let original = if version == 2 {
            Original::Mapped(payload..new)
        } else {
            Original::Sha256(d.get(payload..new)?.try_into().ok()?)
        };
        parts.push(Part { offset, starts: owned_starts, old_len, original, new: new..end });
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
            for v in [*offset, old.len() as u64, new.len() as u64, starts.len() as u64] {
                f.extend(v.to_le_bytes());
            }
            starts.iter().for_each(|s| f.extend(s.to_le_bytes()));
            f.extend(*old);
            f.extend(*new);
        }
        f
    }

    fn v3_file(flags: u32, archive: u64, parts: &[Raw]) -> Vec<u8> {
        use sha2::{Digest, Sha256};

        let mut f = b"CARPATCH".to_vec();
        for v in [3, flags, parts.len() as u32, 0] {
            f.extend(v.to_le_bytes());
        }
        f.extend(archive.to_le_bytes());
        for (offset, old, new, starts) in parts {
            for v in [*offset, old.len() as u64, new.len() as u64, starts.len() as u64] {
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

    #[test]
    fn a_valid_v3_file_is_read_with_sorted_owned_starts() {
        let p = v3_patch(
            1,
            100,
            &[(10, b"abc", b"ABC", &[]), (20, b"abc", b"ABCDEF", &[24, 20, 20])],
        );
        assert_eq!((p.archive_size, p.needs_unsigned, p.parts.len()), (100, true, 2));
        assert_eq!(p.parts[1].starts.clone().into_iter().collect::<Vec<_>>(), vec![20, 20, 24]);
        assert_eq!(given(&p, 20, 8), b"ABCDEF..");
        assert_eq!(given(&p, 24, 2), b"EF", "duplicate starts retain membership behavior");
        assert_eq!(p.pieces(23, 2).count(), 0, "an unlisted start gets no replacement");
    }

    #[test]
    fn a_damaged_v3_file_is_refused() {
        let good = v3_file(0, 100, &[(10, b"abc", b"ABCD", &[24, 10])]);
        assert!(parse(&good).is_some());
        for n in 0..good.len() {
            assert!(parse(&good[..n]).is_none(), "cut to {n} bytes");
        }
        assert!(parse(&[&good[..], b"x"].concat()).is_none(), "a byte too many");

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
        assert!(parse(&past_file).is_none(), "replacement ends past the patch file");
        assert!(parse(&v3_file(0, 12, &[(10, b"abc", b"ABC", &[])])).is_none(), "past the archive's end");
        assert!(parse(&v3_file(0, 100, &[(10, b"abc", b"ABCD", &[])])).is_none(), "grew without starts");
        assert!(parse(&v3_file(0, 100, &[])).is_none(), "no parts");
    }

    #[test]
    fn v3_original_digest_validation_streams_one_mib_chunks() {
        let original: Vec<u8> = (0..2 * (1 << 20) + 17).map(|i| (i % 251) as u8).collect();
        let changed = vec![b'X'; original.len()];
        let p = v3_patch(0, original.len() as u64, &[(0, &original, &changed, &[])]);
        let dir = std::env::temp_dir().join(format!("real-car-logos-v3-digest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let matching = dir.join("matching");
        let modified = dir.join("modified");
        std::fs::write(&matching, &original).unwrap();
        let mut different = original.clone();
        different[(1 << 20) + 9] ^= 1;
        std::fs::write(&modified, &different).unwrap();
        let (matching, modified) = (File::open(&matching).unwrap(), File::open(&modified).unwrap());
        assert!(matching.metadata().unwrap().len() == modified.metadata().unwrap().len());
        assert!(p.fits(&matching).unwrap(), "the identical original must pass beyond one buffer");
        assert!(!p.fits(&modified).unwrap(), "one changed byte after the first buffer must fail");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_valid_file_is_read() {
        let p = patch(1, 100, &[(10, b"abc", b"ABC", &[]), (20, b"abc", b"ABCDEF", &[20, 24])]);
        assert_eq!((p.archive_size, p.needs_unsigned, p.parts.len()), (100, true, 2));
        assert!(!patch(0, 100, &[(10, b"abc", b"ABC", &[])]).needs_unsigned);
    }

    #[test]
    fn a_damaged_file_is_refused() {
        let good = file(0, 100, &[(10, b"abc", b"ABCD", &[10])]);
        assert!(parse(&good).is_some());
        for n in 0..good.len() {
            assert!(parse(&good[..n]).is_none(), "cut to {n} bytes");
        }
        assert!(parse(&[&good[..], b"x"].concat()).is_none(), "a byte too many");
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
        assert!(parse(&file(0, 12, &[(10, b"abc", b"ABC", &[])])).is_none(), "past the archive's end");
        assert!(parse(&file(0, 100, &[(10, b"abc", b"ABCD", &[])])).is_none(), "grew without starts");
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
        assert_eq!(given(&p, 122, 4), b"wxyz", "a start past the original's end");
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
    fn patches_of_the_same_data_conflict() {
        let a = patch(0, 100, &[(10, b"abcd", b"ABCD", &[])]);
        let at = |archive, offset| patch(0, archive, &[(offset, b"abcd", b"ABCD", &[])]);
        assert!(a.conflicts(&at(100, 13)) && a.conflicts(&at(100, 7)));
        assert!(!a.conflicts(&at(100, 14)) && !a.conflicts(&at(100, 6)) && !a.conflicts(&at(200, 10)));
    }
}
