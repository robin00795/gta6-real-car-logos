//! `.carpatch` files (version 3), made by `crates/patch-builder` from those (version 2) of `carswap.dll`.
//!
//! Little endian: "CARPATCH", u32 version, u32 flags, u32 parts, u32 0, u64 archive size; per part:
//! u64 offset, u64 old length, u64 new length, u32 starts, u32 0, the starts (u64 each), the SHA-256
//! of the original bytes, the new bytes.
//!
//! A part may be longer than what it replaces (its archive's table, patched too, gives the new sizes).
//! In the file, its end lies over other entries' data, so it is only given to reads that start exactly
//! where one of its pieces starts, which is how the game reads them, or inside what it replaces but not
//! where a piece of another part starts.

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
struct Part {
    offset: u64,
    /// Where its pieces start, in order. None: replaced in place, for any read.
    starts: Vec<u64>,
    old_len: u64,
    /// Of the original bytes.
    old_sha: [u8; 32],
    /// Where in the file the new bytes are.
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

    /// Whether a read that starts at `at` gets this part. `a_start`: some part of the archive has a piece
    /// that starts there.
    fn answers(&self, at: u64, a_start: bool) -> bool {
        // An added entry has 16 old bytes; the others also answer a read that goes on inside them, unless
        // it is for a piece of a neighbour that grew over them.
        self.starts.is_empty()
            || (!a_start && self.old_len > 16 && at > self.offset && at < self.old_end())
            || (a_start && self.starts.binary_search(&at).is_ok())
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
    /// By offset, unless `ends` is None.
    parts: Vec<Part>,
    /// For each part, the furthest end among it and those before it. None: some parts lie over others in an
    /// order that sorting would change, so that every read looks at all of them.
    ends: Option<Vec<u64>>,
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
        let (archive_size, flags, mut parts) = parse(&file).ok_or_else(|| format!("{name}: not a valid .carpatch file"))?;
        let sortable = parts.iter().enumerate().all(|(i, a)| {
            parts[i + 1..].iter().all(|b| a.offset <= b.offset || b.end() <= a.offset)
        });
        let ends = sortable.then(|| {
            parts.sort_by_key(|p| p.offset);
            let mut furthest = 0;
            let ends = parts.iter().map(|p| {
                furthest = p.end().max(furthest);
                furthest
            });
            ends.collect()
        });
        Ok(Patch {
            name,
            archive_size,
            needs_unsigned: flags & NEEDS_UNSIGNED != 0,
            used: AtomicBool::new(false),
            file,
            parts,
            ends,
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
            let mut sha = Sha256::new();
            let mut at = p.offset;
            while at < p.old_end() {
                let len = (p.old_end() - at).min(now.len() as u64) as usize;
                archive.read_exact_at(&mut now[..len], at)?;
                sha.update(&now[..len]);
                at += len as u64;
            }
            if sha.finalize()[..] != p.old_sha {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Where the pieces of its parts start.
    pub fn starts(&self) -> impl Iterator<Item = u64> + '_ {
        self.parts.iter().flat_map(|p| p.starts.iter().copied())
    }

    /// The parts among which are all those that meet the bytes from `at` to `end`.
    fn near(&self, at: u64, end: u64) -> &[Part] {
        let Some(ends) = &self.ends else { return &self.parts };
        let first = ends.partition_point(|e| *e <= at);
        let last = self.parts.partition_point(|p| p.offset < end);
        self.parts.get(first..last).unwrap_or_default()
    }

    /// What this patch gives to a read of `len` bytes at `at`, in the order it is to be written.
    /// `a_start`: `at` is one of the `starts` of the archive's patches.
    pub fn pieces(&self, at: u64, len: usize, a_start: bool) -> impl Iterator<Item = Piece<'_>> {
        let file: &[u8] = &self.file;
        let end = at.saturating_add(len as u64);
        self.near(at, end).iter().filter_map(move |p| {
            let (from, to) = (at.max(p.offset), end.min(p.end()));
            if from >= to || !p.answers(at, a_start) {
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
    let u32_at = |at: usize| Some(u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?));
    let u64_at = |at: usize| Some(u64::from_le_bytes(d.get(at..at + 8)?.try_into().ok()?));
    let (version, flags, count, archive) = (u32_at(8)?, u32_at(12)?, u32_at(16)?, u64_at(24)?);
    if d[..8] != *b"CARPATCH" || version != 3 || flags & !NEEDS_UNSIGNED != 0 || count == 0 {
        return None;
    }
    let mut parts = Vec::new();
    let mut at = 32usize;
    for _ in 0..count {
        let (offset, old_len, new_len) = (u64_at(at)?, u64_at(at + 8)?, u64_at(at + 16)?);
        let starts = u32_at(at + 24)?;
        at += 32;
        if old_len == 0
            || new_len == 0
            || offset.checked_add(old_len.max(new_len))? > archive
            || starts == 0 && old_len != new_len
            || starts > MAX_STARTS
        {
            return None;
        }
        let old = at + 8 * starts as usize;
        let new = old + 32;
        let end = new.checked_add(usize::try_from(new_len).ok()?)?;
        if end > d.len() {
            return None;
        }
        let old_sha = d[old..new].try_into().ok()?;
        let mut starts: Vec<u64> = d[at..old].as_chunks().0.iter().map(|s| u64::from_le_bytes(*s)).collect();
        starts.sort_unstable();
        parts.push(Part { offset, starts, old_len, old_sha, new: new..end });
        at = end;
    }
    (at == d.len()).then_some((archive, flags, parts))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// offset, original bytes, new bytes, starts
    pub type Raw<'a> = (u64, &'a [u8], &'a [u8], &'a [u64]);

    /// As the installer builds it, then made compact.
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
        patch_builder::compact(&f).unwrap()
    }

    pub fn patch(flags: u32, archive: u64, parts: &[Raw]) -> Patch {
        let bytes = file(flags, archive, parts);
        let mut map = memmap2::MmapMut::map_anon(bytes.len()).unwrap();
        map.copy_from_slice(&bytes);
        Patch::parse("test".into(), map.make_read_only().unwrap()).unwrap()
    }

    /// As in an archive with this patch only.
    fn pieces(p: &Patch, at: u64, len: usize) -> impl Iterator<Item = Piece<'_>> {
        p.pieces(at, len, p.starts().any(|s| s == at))
    }

    fn given(p: &Patch, at: u64, len: usize) -> Vec<u8> {
        let mut out = vec![b'.'; len];
        for piece in pieces(p, at, len) {
            out[piece.place].copy_from_slice(piece.bytes);
        }
        out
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
    fn a_file_holds_the_sha_of_the_original_bytes_not_these_bytes() {
        let f = file(1, 100, &[(10, b"abc", b"ABCD", &[13, 10])]);
        assert_eq!(f.len(), 32 + 32 + 2 * 8 + 32 + 4);
        let (archive, flags, parts) = parse(&f).unwrap();
        let p = &parts[0];
        assert_eq!((archive, flags, parts.len(), p.offset, p.old_len), (100, 1, 1, 10, 3));
        assert_eq!((&p.starts[..], &f[p.new.clone()]), (&[10, 13][..], &b"ABCD"[..]));
        assert_eq!(p.old_sha[..], Sha256::digest(b"abc")[..]);
    }

    #[test]
    fn a_damaged_file_is_not_made_compact() {
        let mut v2 = b"CARPATCH".to_vec();
        [2u32, 0, 1, 0].iter().for_each(|v| v2.extend(v.to_le_bytes()));
        [100u64, 10, 3, 4, 1, 10].iter().for_each(|v| v2.extend(v.to_le_bytes()));
        v2.extend(b"abcABCD");
        assert_eq!(patch_builder::compact(&v2).unwrap(), file(0, 100, &[(10, b"abc", b"ABCD", &[10])]));
        // Cut to 32 bytes, it is whole but has no parts, which `parse` refuses.
        for n in (0..v2.len()).filter(|n| *n != 32) {
            assert!(patch_builder::compact(&v2[..n]).is_err(), "cut to {n} bytes");
        }
        for at in [0, 8, 40, 48, 56] {
            let mut bad = v2.clone();
            bad[at..at + 8].copy_from_slice(&u64::MAX.to_le_bytes());
            assert!(patch_builder::compact(&bad).is_err(), "a huge number at {at}");
        }
    }

    #[test]
    fn a_patch_fits_only_the_original_bytes() {
        let path = std::env::temp_dir().join(format!("real-car-logos-{}-fits", std::process::id()));
        let original: Vec<u8> = (0..(2 << 20) + 100).map(|i| (i % 251) as u8).collect();
        let size = original.len() as u64;
        // Longer than what is read at once.
        let long = &original[50..(2 << 20) + 60];
        let p = patch(0, size, &[(10, &original[10..13], b"ABC", &[]), (50, long, long, &[])]);
        let fits = |change: Option<usize>| {
            let mut now = original.clone();
            change.into_iter().for_each(|at| now[at] ^= 1);
            std::fs::write(&path, now).unwrap();
            p.fits(&File::open(&path).unwrap()).unwrap()
        };
        assert!(fits(None));
        for at in [10, 12, 50, 50 + (1 << 20), (2 << 20) + 59] {
            assert!(!fits(Some(at)), "byte {at} changed");
        }
        for at in [9, 13, 49, (2 << 20) + 60] {
            assert!(fits(Some(at)), "byte {at} is not replaced");
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_part_in_place_answers_every_read() {
        let p = patch(0, 100, &[(10, b"abcd", b"ABCD", &[])]);
        assert_eq!(given(&p, 0, 20), b"..........ABCD......");
        assert_eq!(given(&p, 12, 4), b"CD..");
        assert_eq!(given(&p, 8, 4), b"..AB");
        assert_eq!(given(&p, 11, 2), b"BC");
        assert_eq!(pieces(&p, 0, 10).count() + pieces(&p, 14, 10).count(), 0);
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
        assert_eq!(pieces(&p, 120, 4).count(), 0, "the next entry's first byte");
        assert_eq!(pieces(&p, 90, 40).count(), 0, "a read that starts before it");
        // An added entry lies over others: a read inside its 16 old bytes is not its own.
        let p = patch(0, 200, &[(100, &old[..16], &new, &[100])]);
        assert_eq!(pieces(&p, 101, 4).count(), 0);
        assert_eq!(given(&p, 100, 4), b"abcd");
    }

    #[test]
    fn a_read_gets_the_same_as_from_a_look_at_every_part() {
        let mut seed = 1u64;
        let mut random = |below: u64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) % below
        };
        let (mut sorted, mut unsorted) = (0, 0);
        for round in 0..400 {
            // Some rounds with short parts, which seldom meet, and some with long ones.
            let longest = [4, 12, 40][round % 3];
            let parts: Vec<_> = (0..6u8)
                .map(|i| {
                    let (offset, old, new) = (random(100), 1 + random(longest), 1 + random(longest));
                    let in_place = random(2) == 0;
                    let old = if in_place { new } else { old };
                    let starts = if in_place { vec![] } else { vec![offset + random(new), offset] };
                    (offset, vec![b'.'; old as usize], vec![b'A' + i; new as usize], starts)
                })
                .collect();
            let raw: Vec<Raw> = parts.iter().map(|(at, old, new, starts)| (*at, &old[..], &new[..], &starts[..])).collect();
            let p = patch(0, 200, &raw);
            *if p.ends.is_some() { &mut sorted } else { &mut unsorted } += 1;
            for at in 0..150 {
                for len in [0, 1, 7, 50] {
                    let mut expected = vec![b'.'; len];
                    let a_start = parts.iter().any(|p| p.3.contains(&at));
                    for (offset, old, new, starts) in &parts {
                        let inside = old.len() > 16 && at > *offset && at < offset + old.len() as u64;
                        if starts.is_empty() || starts.contains(&at) || (inside && !a_start) {
                            for (i, byte) in expected.iter_mut().enumerate() {
                                if let Some(n) = (at + i as u64).checked_sub(*offset).and_then(|k| new.get(k as usize)) {
                                    *byte = *n;
                                }
                            }
                        }
                    }
                    assert_eq!(given(&p, at, len), expected, "round {round}: {len} bytes at {at}");
                }
            }
        }
        assert!(sorted > 50 && unsorted > 50, "{sorted} sorted, {unsorted} not");
    }

    #[test]
    fn patches_of_the_same_data_conflict() {
        let a = patch(0, 100, &[(10, b"abcd", b"ABCD", &[])]);
        let at = |archive, offset| patch(0, archive, &[(offset, b"abcd", b"ABCD", &[])]);
        assert!(a.conflicts(&at(100, 13)) && a.conflicts(&at(100, 7)));
        assert!(!a.conflicts(&at(100, 14)) && !a.conflicts(&at(100, 6)) && !a.conflicts(&at(200, 10)));
    }
}
