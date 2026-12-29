//! Gives the title the new bytes when it reads a patched part of an archive.
//!
//! PengVIn hands over a compressed DirectStorage read once it is decoded, and the patches hold the bytes
//! as they are stored. So a zlib read that meets a part is taken over whole: its stored bytes are put
//! together here, then inflated. Any other read has the new bytes written over what was read.

use crate::carpatch::{Patch, Piece};
use flate2::{Decompress, FlushDecompress};
use pengvin_mod::events::{FileWatcher, ReadInfo, ReadPlan, COMPRESSION_NONE, COMPRESSION_ZLIB};
use pengvin_mod::{LogLevel, Utf8};
use std::borrow::Cow;
use std::fs::File;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Told to `after_read` for a read that `before_read` took over.
const TAKEN: u64 = 1;

pub struct Archive {
    pub size: u64,
    pub file: File,
    patches: Vec<Patch>,
    /// Where the pieces of all its patches start, in order.
    starts: Vec<u64>,
}

impl Archive {
    pub fn new(size: u64, file: File) -> Archive {
        Archive { size, file, patches: Vec::new(), starts: Vec::new() }
    }

    pub fn patches(&self) -> &[Patch] {
        &self.patches
    }

    pub fn add(&mut self, patch: Patch) {
        self.starts.extend(patch.starts());
        self.starts.sort_unstable();
        self.patches.push(patch);
    }

    /// Whether `file` is this archive, or holds the original bytes of all its patches.
    fn is(&self, file: &File) -> std::io::Result<bool> {
        let (ours, other) = (self.file.metadata()?, file.metadata()?);
        if (ours.dev(), ours.ino()) == (other.dev(), other.ino()) {
            return Ok(true); // the patches were built from it
        }
        for p in &self.patches {
            if !p.fits(file)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn is_start(&self, at: u64) -> bool {
        self.starts.binary_search(&at).is_ok()
    }

    /// What the patches give to a read, in the order it is to be written.
    fn pieces(&self, at: u64, len: usize) -> impl Iterator<Item = Piece<'_>> {
        let a_start = self.is_start(at);
        self.patches.iter().flat_map(move |p| p.pieces(at, len, a_start))
    }

    fn meets(&self, at: u64, len: usize) -> bool {
        self.pieces(at, len).next().is_some()
    }

    /// The `len` stored bytes at `at`, with the patches in them.
    fn stored(&self, at: u64, len: usize) -> std::io::Result<Cow<'_, [u8]>> {
        let last = self.pieces(at, len).last();
        if let Some(whole) = last.filter(|p| p.place == (0..len)) {
            return Ok(Cow::Borrowed(whole.bytes));
        }
        let mut out = vec![0; len];
        self.file.read_exact_at(&mut out, at)?;
        self.overlay(at, &mut out);
        Ok(Cow::Owned(out))
    }

    fn overlay(&self, at: u64, out: &mut [u8]) {
        let len = out.len();
        for piece in self.pieces(at, len) {
            out[piece.place].copy_from_slice(piece.bytes);
        }
    }
}

type Log = Box<dyn Fn(LogLevel, &str) + Send + Sync>;
/// Opens the file that the title reaches by a path, if it can be found.
type Find = Box<dyn Fn(&str) -> Option<File> + Send + Sync>;

pub struct Reads {
    archives: Vec<Archive>,
    log: Log,
    find: Find,
    bcpack_told: AtomicBool,
    unchecked_told: AtomicBool,
}

impl Reads {
    pub fn new(archives: Vec<Archive>, log: Log, find: Find) -> Reads {
        Reads { archives, log, find, bcpack_told: AtomicBool::new(false), unchecked_told: AtomicBool::new(false) }
    }

    /// The `user` of these callbacks is a `Reads` that lives as long as the process.
    pub fn watcher() -> FileWatcher {
        FileWatcher {
            on_open: Some(on_open),
            before_read: Some(before_read),
            after_read: Some(after_read),
            ..FileWatcher::default()
        }
    }

    /// An archive is known by its exact size, then by the original bytes, as in `carswap.dll`. Its token
    /// is its place, from 1. A file that cannot be found by its path is known by its size only.
    fn claim(&self, path: &str, size: u64) -> u64 {
        let Some(i) = self.archives.iter().position(|a| a.size == size) else { return 0 };
        match (self.find)(path) {
            Some(file) => match self.archives[i].is(&file) {
                Ok(true) => {}
                Ok(false) => {
                    (self.log)(LogLevel::Warn, &format!("{path}: not the expected bytes, it stays original"));
                    return 0;
                }
                Err(why) => {
                    (self.log)(LogLevel::Warn, &format!("{path}: cannot be checked, it stays original: {why}"));
                    return 0;
                }
            },
            None if !self.unchecked_told.swap(true, Relaxed) => {
                (self.log)(LogLevel::Warn, &format!("{path}: not found on the disk, known by its size only"));
            }
            None => {}
        }
        i as u64 + 1
    }

    fn archive(&self, token: u64) -> Option<&Archive> {
        self.archives.get(usize::try_from(token).ok()?.checked_sub(1)?)
    }

    fn before(&self, token: u64, read: &ReadInfo) -> ReadPlan {
        let usual = ReadPlan::as_usual(0);
        let Some(archive) = self.archive(token) else { return usual };
        if read.compression == COMPRESSION_NONE || !archive.meets(read.offset, read.source_size as usize) {
            return usual;
        }
        if read.compression != COMPRESSION_ZLIB {
            if !self.bcpack_told.swap(true, Relaxed) {
                let at = read.offset;
                (self.log)(LogLevel::Warn, &format!("a BCPack read at {at} meets a patch: it stays original"));
            }
            return usual;
        }
        ReadPlan::skip(TAKEN)
    }

    /// The bytes served, or None to fail the read.
    fn after(&self, token: u64, read: &ReadInfo, out: &mut [u8], filled: usize, cookie: u64) -> Option<usize> {
        let Some(archive) = self.archive(token) else { return Some(filled) };
        let (at, len) = (read.offset, read.source_size as usize);
        if cookie == TAKEN {
            let done = archive.stored(at, len).map_err(|e| e.to_string()).and_then(|s| inflate(&s, out));
            if let Err(why) = done {
                (self.log)(LogLevel::Error, &format!("the read of {len} bytes at {at} failed: {why}"));
                return None;
            }
            self.note_use(archive, at, len);
            return Some(out.len());
        }
        if read.compression == COMPRESSION_NONE {
            let got = filled.min(len).min(out.len());
            archive.overlay(at, &mut out[..got]);
            self.note_use(archive, at, got);
        }
        Some(filled)
    }

    fn note_use(&self, archive: &Archive, at: u64, len: usize) {
        let a_start = archive.is_start(at);
        for p in &archive.patches {
            if !p.used.load(Relaxed) && p.pieces(at, len, a_start).next().is_some() && !p.used.swap(true, Relaxed) {
                (self.log)(LogLevel::Info, &format!("{}: in use", p.name));
            }
        }
    }
}

/// Fills `out` from a zlib stream. Padding may follow the stream.
fn inflate(stream: &[u8], out: &mut [u8]) -> Result<(), String> {
    let mut z = Decompress::new(true);
    z.decompress(stream, out, FlushDecompress::Finish).map_err(|e| e.to_string())?;
    if z.total_out() != out.len() as u64 {
        return Err(format!("{} bytes inflated, {} expected", z.total_out(), out.len()));
    }
    Ok(())
}

/// # Safety
/// `user` is the address of a `Reads` that lives as long as the process.
unsafe fn reads(user: usize) -> &'static Reads {
    unsafe { &*(user as *const Reads) }
}

unsafe extern "C" fn on_open(user: usize, path: *const u8, path_len: usize, file_len: u64) -> u64 {
    let path = Utf8 { data: path, len: path_len };
    // SAFETY: `user` as registered; the host lends the path for this call.
    let (reads, path) = unsafe { (reads(user), path.text(65_536).unwrap_or("")) };
    catch_unwind(AssertUnwindSafe(|| reads.claim(path, file_len))).unwrap_or(0)
}

unsafe extern "C" fn before_read(user: usize, token: u64, read: *const ReadInfo) -> ReadPlan {
    // SAFETY: `user` as registered; the host lends `read` for this call.
    let (reads, read) = unsafe { (reads(user), &*read) };
    catch_unwind(AssertUnwindSafe(|| reads.before(token, read))).unwrap_or_default()
}

unsafe extern "C" fn after_read(
    user: usize,
    token: u64,
    read: *const ReadInfo,
    out: *mut u8,
    out_len: usize,
    filled: usize,
    cookie: u64,
) -> i64 {
    if out_len == 0 || out.is_null() {
        return filled as i64;
    }
    // SAFETY: `user` as registered; the host lends `read` and the `out_len` bytes at `out` for this call.
    let (reads, read, out) = unsafe { (reads(user), &*read, std::slice::from_raw_parts_mut(out, out_len)) };
    catch_unwind(AssertUnwindSafe(|| reads.after(token, read, out, filled, cookie)))
        .ok()
        .flatten()
        .map_or(-1, |n| n as i64)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::carpatch::tests::{patch, Raw};
    use flate2::{write::ZlibEncoder, Compression};
    use pengvin_mod::events::{COMPRESSION_BCPACK, PATH_DSTORAGE, PLAN_AS_USUAL, PLAN_SKIP};
    use std::io::Write;

    fn info(compression: u32, offset: u64, source: usize, destination: usize) -> ReadInfo {
        ReadInfo {
            size: size_of::<ReadInfo>() as u32,
            path_kind: PATH_DSTORAGE,
            compression,
            offset,
            source_size: source as u64,
            destination_size: destination as u64,
            destination: 0,
            name: std::ptr::null(),
            name_len: 0,
        }
    }

    /// One read, through the callbacks, as PengVIn does it. None: the read failed.
    pub fn read(reads: &Reads, file: &File, zlib: bool, at: u64, len: usize, size: usize) -> Option<Vec<u8>> {
        let w = Reads::watcher();
        let user = std::ptr::from_ref(reads) as usize;
        let info = info(u32::from(zlib), at, len, size);
        let mut out = vec![0; size];
        // SAFETY: `reads`, `info` and `out` outlive the calls.
        unsafe {
            let token = w.on_open.unwrap()(user, std::ptr::null(), 0, file.metadata().unwrap().len());
            assert_ne!(token, 0, "the archive is claimed");
            let plan = w.before_read.unwrap()(user, token, &info);
            let mut filled = 0;
            if plan.kind == PLAN_AS_USUAL {
                let mut stored = vec![0; len];
                file.read_exact_at(&mut stored, at).unwrap();
                if zlib {
                    inflate(&stored, &mut out).unwrap();
                } else {
                    out[..len].copy_from_slice(&stored);
                }
                filled = if zlib { size } else { len };
            }
            let n = w.after_read.unwrap()(user, token, &info, out.as_mut_ptr(), size, filled, plan.cookie);
            out.truncate(usize::try_from(n).ok()?);
        }
        Some(out)
    }

    impl Reads {
        pub fn meets(&self, file: &File, at: u64, len: usize) -> bool {
            let token = self.claim("", file.metadata().unwrap().len());
            self.archive(token).unwrap().meets(at, len)
        }
    }

    fn zlib(bytes: &[u8]) -> Vec<u8> {
        let mut z = ZlibEncoder::new(Vec::new(), Compression::best());
        z.write_all(bytes).unwrap();
        z.finish().unwrap()
    }

    /// An archive holding `bytes`, with one patch.
    fn archive(name: &str, bytes: &[u8], parts: &[Raw]) -> (Reads, File) {
        patched(name, bytes, &[parts])
    }

    /// An archive holding `bytes`, with a patch for each of `patches`.
    fn patched(name: &str, bytes: &[u8], patches: &[&[Raw]]) -> (Reads, File) {
        let path = std::env::temp_dir().join(format!("real-car-logos-{}-{name}", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        let open = || File::open(&path).unwrap();
        let size = bytes.len() as u64;
        let mut a = Archive::new(size, open());
        patches.iter().for_each(|parts| a.add(patch(0, size, parts)));
        let found = (Reads::new(vec![a], Box::new(|_, _| ()), Box::new(|_| None)), open());
        std::fs::remove_file(&path).unwrap();
        found
    }

    #[test]
    fn only_a_patched_archive_is_claimed() {
        let (r, _file) = archive("claim", &[0; 50], &[(10, b"\0\0", b"AB", &[])]);
        assert_eq!((r.claim("", 50), r.claim("", 49)), (1, 0));
    }

    #[test]
    fn a_file_of_the_same_size_is_claimed_only_with_the_original_bytes() {
        let dir = std::env::temp_dir().join(format!("real-car-logos-{}-same-size", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, bytes) in [("copy", b"..ab..cd"), ("first", b"..xb..cd"), ("last", b"..ab..cx"), ("short", b"..ab..cd")] {
            std::fs::write(dir.join(name), &bytes[..if name == "short" { 7 } else { 8 }]).unwrap();
        }
        let (mut r, file) = archive("original", b"..ab..cd", &[(2, b"ab", b"AB", &[]), (6, b"cd", b"CD", &[])]);
        let folder = dir.clone();
        r.find = Box::new(move |name| match name {
            "itself" => file.try_clone().ok(),
            _ => File::open(folder.join(name)).ok(),
        });
        let claimed = ["itself", "copy", "first", "last", "short", "missing"].map(|name| r.claim(name, 8));
        assert_eq!(claimed, [1, 1, 0, 0, 0, 1]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_plain_read_is_overlaid() {
        let (r, file) = archive("plain", &[b'.'; 50], &[(10, b"....", b"ABCD", &[])]);
        assert_eq!(read(&r, &file, false, 8, 8, 8).unwrap(), b"..ABCD..");
        assert_eq!(read(&r, &file, false, 12, 4, 4).unwrap(), b"CD..");
        assert_eq!(read(&r, &file, false, 20, 4, 4).unwrap(), b"....");
        // A destination longer than what is read: nothing is written past the file's bytes.
        assert_eq!(read(&r, &file, false, 8, 3, 8).unwrap(), b"..A");
    }

    #[test]
    fn a_read_for_a_neighbour_that_grew_is_not_given_the_part_it_lies_over() {
        // The first part grew from 20 to 40 bytes, over the second one: its piece at 30 is read there.
        let grown: Raw = (0, &[b'.'; 20], &[b'A'; 40], &[0, 30]);
        let beside: Raw = (20, &[b'.'; 20], &[b'B'; 20], &[20]);
        for (name, patches) in [
            ("one", &[&[grown, beside][..]][..]),
            ("one-turned", &[&[beside, grown]]),
            ("two", &[&[grown], &[beside]]),
            ("two-turned", &[&[beside], &[grown]]),
        ] {
            let (r, file) = patched(&format!("neighbour-{name}"), &[b'.'; 50], patches);
            let given = |at| read(&r, &file, false, at, 4, 4).unwrap();
            assert_eq!(given(30), b"AAAA", "{name}: the piece of the first");
            assert_eq!(given(20), b"BBBB", "{name}: the start of the second");
            assert_eq!(given(29), b"BBBB", "{name}: inside the second only");
            assert_eq!(given(31), b"BBBB", "{name}: inside the second, no start");
            assert_eq!(given(10), b"AAAA", "{name}: inside the first");
        }
    }

    #[test]
    fn a_zlib_read_covered_whole_or_in_part_is_inflated_with_the_new_bytes() {
        let (old, new) = ([1u8; 4000], (0..4000).map(|i| (i % 7) as u8).collect::<Vec<_>>());
        let (mut a, mut b) = (zlib(&old), zlib(&new));
        a.resize(100, 0);
        b.resize(100, 0);
        let bytes = [&[9; 32][..], &a, &[9; 32]].concat();
        let (r, file) = archive("whole", &bytes, &[(32, &a, &b, &[])]);
        assert_eq!(read(&r, &file, true, 32, 100, 4000).unwrap(), new);

        // The first bytes come from the archive: the same ones in both streams.
        let same = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
        assert!(same > 0);
        let (r, file) = archive("part", &bytes, &[(32 + same as u64, &a[same..], &b[same..], &[])]);
        assert_eq!(read(&r, &file, true, 32, 100, 4000).unwrap(), new);

        let (r, file) = archive("beside", &bytes, &[(0, &[9; 32], &[8; 32], &[])]);
        assert_eq!(read(&r, &file, true, 32, 100, 4000).unwrap(), old);
    }

    #[test]
    fn a_stream_that_does_not_fill_the_read_fails_it() {
        let z = zlib(&[1; 100]);
        let (r, file) = archive("short", &vec![0; z.len()], &[(0, &vec![0; z.len()], &z, &[])]);
        assert!(read(&r, &file, true, 0, z.len(), 100).is_some());
        assert!(read(&r, &file, true, 0, z.len(), 101).is_none());
        assert!(read(&r, &file, true, 1, z.len() - 1, 100).is_none(), "not a stream");
    }

    #[test]
    fn a_bcpack_read_is_left_alone() {
        let (r, _file) = archive("bcpack", &[0; 50], &[(10, b"\0\0", b"AB", &[])]);
        for (compression, plan) in [
            (COMPRESSION_ZLIB, PLAN_SKIP),
            (COMPRESSION_BCPACK | 7 << 8, PLAN_AS_USUAL),
            (COMPRESSION_ZLIB | COMPRESSION_BCPACK | 7 << 8, PLAN_AS_USUAL),
        ] {
            assert_eq!(r.before(1, &info(compression, 8, 8, 64)).kind, plan);
        }
    }
}
