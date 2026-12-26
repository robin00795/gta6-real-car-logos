//! `.carpatch` files (version 2), as `carswap.dll` reads them.
//!
//! Little endian: "CARPATCH", u32 version, u32 flags, u32 parts, u32 0, u64 archive size; per part:
//! u64 offset, u64 old length, u64 new length, u32 starts, u32 0, the starts (u64 each), the original
//! bytes, the new bytes.
//!
//! A part may be longer than what it replaces (its archive's table, patched too, gives the new sizes).
//! In the file, its end lies over other entries' data, so it is only given to reads that start exactly
//! where one of its pieces starts, which is how the game reads them, or inside what it replaces.

use memmap2::{Advice, Mmap};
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
    /// Where in the file the starts, the original bytes and the new ones are. No starts: replaced in place, for any read.
    starts: Range<usize>,
    old: Range<usize>,
    new: Range<usize>,
}

impl Part {
    fn end(&self) -> u64 {
        self.offset + self.new.len() as u64
    }

    /// Where what it replaces ends.
    fn old_end(&self) -> u64 {
        self.offset + self.old.len() as u64
    }

    /// Whether a read that starts at `at` gets this part.
    fn answers(&self, file: &[u8], at: u64) -> bool {
        // An added entry has 16 old bytes; the others also answer a read that goes on inside them.
        self.starts.is_empty()
            || (self.old.len() > 16 && at > self.offset && at < self.old_end())
            || file[self.starts.clone()].as_chunks().0.contains(&at.to_le_bytes())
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
            let mut at = p.offset;
            for old in self.file[p.old.clone()].chunks(now.len()) {
                let now = &mut now[..old.len()];
                archive.read_exact_at(now, at)?;
                if now != old {
                    return Ok(false);
                }
                at += old.len() as u64;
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
            if from >= to || !p.answers(file, at) {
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
    if d[..8] != *b"CARPATCH" || version != 2 || flags & !NEEDS_UNSIGNED != 0 || count == 0 {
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
        let new = old.checked_add(usize::try_from(old_len).ok()?)?;
        let end = new.checked_add(usize::try_from(new_len).ok()?)?;
        if end > d.len() {
            return None;
        }
        parts.push(Part { offset, starts: at..old, old: old..new, new: new..end });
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

    pub fn patch(flags: u32, archive: u64, parts: &[Raw]) -> Patch {
        let bytes = file(flags, archive, parts);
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
