//! Gives the title the new bytes when it reads a patched part of an archive.
//!
//! PengVIn hands over a compressed DirectStorage read once it is decoded, and the patches hold the bytes
//! as they are stored. So a zlib read that meets a part is taken over whole: its stored bytes are put
//! together here, then inflated. Any other read has the new bytes written over what was read.

use crate::carpatch::Patch;
use crate::decode_cache::{CacheKey, DecodeCache};
use flate2::{Decompress, FlushDecompress};
use pengvin_mod::events::{FileWatcher, ReadInfo, ReadPlan, COMPRESSION_NONE, COMPRESSION_ZLIB};
use pengvin_mod::{LogLevel, Utf8};
use std::borrow::Cow;
use std::ffi::OsStr;
use std::fs::File;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Told to `after_read` for a read that `before_read` took over.
const TAKEN: u64 = 1;

pub struct Archive {
    pub archive_id: u64,
    pub size: u64,
    pub file: File,
    pub patches: Vec<Patch>,
}

impl Archive {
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

    fn meets(&self, at: u64, len: usize) -> bool {
        self.patches.iter().any(|p| p.pieces(at, len).next().is_some())
    }

    /// The `len` stored bytes at `at`, with the patches in them.
    fn stored(&self, at: u64, len: usize) -> std::io::Result<Cow<'_, [u8]>> {
        let last = self.patches.iter().flat_map(|p| p.pieces(at, len)).last();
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
        for piece in self.patches.iter().flat_map(|p| p.pieces(at, len)) {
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
    cache: DecodeCache,
    bcpack_told: AtomicBool,
    unchecked_told: AtomicBool,
}

impl Reads {
    pub fn new(archives: Vec<Archive>, log: Log, find: Find) -> Reads {
        let value = std::env::var_os("REAL_CAR_LOGOS_CACHE_MIB");
        let budget = cache_environment_budget(value.as_deref(), || {
            log(LogLevel::Warn, "invalid REAL_CAR_LOGOS_CACHE_MIB; using 128 MiB")
        });
        Self::new_with_cache(archives, log, find, DecodeCache::new(budget, 32))
    }

    pub fn new_with_cache(archives: Vec<Archive>, log: Log, find: Find, cache: DecodeCache) -> Reads {
        Reads {
            archives,
            log,
            find,
            cache,
            bcpack_told: AtomicBool::new(false),
            unchecked_told: AtomicBool::new(false),
        }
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
            let done = if self.cache.is_enabled() {
                let key = CacheKey {
                    archive_id: archive.archive_id,
                    offset: at,
                    source_len: read.source_size,
                    destination_len: read.destination_size,
                };
                self.cache
                    .get_or_decode(key, || {
                        let stored = archive.stored(at, len).map_err(|e| e.to_string())?;
                        let mut decoded = vec![0; out.len()];
                        inflate(&stored, &mut decoded)?;
                        Ok(decoded)
                    })
                    .map(|decoded| out.copy_from_slice(&decoded))
            } else {
                archive.stored(at, len).map_err(|e| e.to_string()).and_then(|s| inflate(&s, out))
            };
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
        for p in &archive.patches {
            if !p.used.load(Relaxed) && p.pieces(at, len).next().is_some() && !p.used.swap(true, Relaxed) {
                (self.log)(LogLevel::Info, &format!("{}: in use", p.name));
            }
        }
    }
}

fn cache_environment_budget(value: Option<&OsStr>, warn: impl FnOnce()) -> usize {
    const MIB: usize = 1024 * 1024;
    const DEFAULT: usize = 128 * MIB;
    let Some(value) = value else { return DEFAULT };
    if let Some(bytes) = value
        .to_str()
        .and_then(|text| text.parse::<usize>().ok())
        .and_then(|mib| mib.checked_mul(MIB))
    {
        return bytes;
    }
    warn();
    DEFAULT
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
    use crate::carpatch::tests::{patch, reference_pieces, Raw};
    use crate::decode_cache::DecodeCache;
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

    fn archive_with_patches(name: &str, bytes: &[u8], parts: &[&[Raw]]) -> (Reads, File) {
        let path = std::env::temp_dir().join(format!("real-car-logos-{}-{name}", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        let open = || File::open(&path).unwrap();
        let size = bytes.len() as u64;
        let patches = parts.iter().map(|parts| patch(0, size, parts)).collect();
        let a = Archive { archive_id: 1, size, file: open(), patches };
        let found = (Reads::new(vec![a], Box::new(|_, _| ()), Box::new(|_| None)), open());
        std::fs::remove_file(&path).unwrap();
        found
    }

    /// An archive holding `bytes`, with one patch.
    fn archive(name: &str, bytes: &[u8], parts: &[Raw]) -> (Reads, File) {
        archive_with_patches(name, bytes, &[parts])
    }

    fn cached_archive_with_patches(
        name: &str,
        bytes: &[u8],
        parts: &[&[Raw]],
        cache: DecodeCache,
    ) -> (Reads, File) {
        let path = std::env::temp_dir().join(format!("real-car-logos-{}-{name}", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        let open = || File::open(&path).unwrap();
        let size = bytes.len() as u64;
        let patches = parts.iter().map(|parts| patch(0, size, parts)).collect();
        let a = Archive { archive_id: 1, size, file: open(), patches };
        let found = (Reads::new_with_cache(vec![a], Box::new(|_, _| ()), Box::new(|_| None), cache), open());
        std::fs::remove_file(&path).unwrap();
        found
    }

    fn cached_archive(name: &str, bytes: &[u8], parts: &[Raw], cache: DecodeCache) -> (Reads, File) {
        cached_archive_with_patches(name, bytes, &[parts], cache)
    }

    fn detached_file(name: &str, bytes: &[u8]) -> File {
        let path = std::env::temp_dir().join(format!("real-car-logos-{}-{name}", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        let file = File::open(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        file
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
    fn indexed_reads_match_multi_patch_overlay_order_exhaustively() {
        let first: Vec<Raw> = vec![
            (2, b"....", b"AAAA", &[]),
            (8, b"....", b"bbbb", &[]),
            (8, b"....", b"CCCC", &[]),
            (
                16,
                b"12345678901234567890",
                b"abcdefghijklmnopqrstuvwxyz",
                &[14, 16, 20, 20, 40],
            ),
        ];
        let second: Vec<Raw> = vec![
            (4, b"......", b"BBBBBB", &[]),
            (10, b"....", b"ZZZZ", &[]),
            (16, b"......", b"second", &[]),
        ];
        let bytes = [b'.'; 64];
        let (r, file) = archive_with_patches("multi-indexed", &bytes, &[&first, &second]);
        for at in 0..=48usize {
            for len in 0..=20usize.min(64 - at) {
                let mut expected = bytes[at..at + len].to_vec();
                for parts in [&first, &second] {
                    for (place, new) in reference_pieces(parts, at as u64, len) {
                        expected[place].copy_from_slice(&new);
                    }
                }
                assert_eq!(
                    read(&r, &file, false, at as u64, len, len).unwrap(),
                    expected,
                    "read at {at} of {len} bytes",
                );
            }
        }

        let (r, _file) = archive_with_patches(
            "last-piece",
            b"........",
            &[&[(0, b"........", b"12345678", &[])], &[(0, b"--------", b"ABCDEFGH", &[])]],
        );
        let stored = r.archive(1).unwrap().stored(0, 8).unwrap();
        assert!(matches!(stored, Cow::Borrowed(_)), "a final whole piece stays zero-copy");
        assert_eq!(stored.as_ref(), b"ABCDEFGH");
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

    #[test]
    fn a_repeated_patched_zlib_read_decodes_only_once() {
        let decoded = (0..128).map(|i| (i % 11) as u8).collect::<Vec<_>>();
        let stored = zlib(&decoded);
        let broken = vec![0; stored.len()];
        let (mut r, file) = cached_archive(
            "decode-once",
            &stored,
            &[(0, &stored, &stored, &[])],
            DecodeCache::new(1024, 1),
        );
        assert_eq!(read(&r, &file, true, 0, stored.len(), decoded.len()).unwrap(), decoded);

        r.archives[0].patches = vec![patch(0, stored.len() as u64, &[(0, &broken, &broken, &[])])];
        assert_eq!(read(&r, &file, true, 0, stored.len(), decoded.len()).unwrap(), decoded);
        assert_eq!(r.cache.payload_bytes(), decoded.len());

        r.archives[0].archive_id += 1;
        assert!(read(&r, &file, true, 0, stored.len(), decoded.len()).is_none(), "a changed key must decode");
    }

    #[test]
    fn a_patched_zlib_cache_hit_does_not_read_the_stored_payload() {
        let old = [1u8; 128];
        let new = [7u8; 128];
        let (mut a, mut b) = (zlib(&old), zlib(&new));
        a.resize(100, 0);
        b.resize(100, 0);
        let same = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
        assert!(same > 0 && same < a.len());
        let bytes = [&[9; 32][..], &a, &[9; 32]].concat();
        let (mut r, file) = cached_archive(
            "hit-skips-stored",
            &bytes,
            &[(32 + same as u64, &a[same..], &b[same..], &[])],
            DecodeCache::new(1024, 1),
        );
        assert_eq!(read(&r, &file, true, 32, 100, new.len()).unwrap(), new);

        r.archives[0].file = detached_file("wrong-stored", &vec![0; bytes.len()]);
        assert_eq!(read(&r, &file, true, 32, 100, new.len()).unwrap(), new);

        r.archives[0].archive_id += 1;
        assert!(read(&r, &file, true, 32, 100, new.len()).is_none(), "the replacement file is not zlib");
    }

    #[test]
    fn every_read_cache_key_field_isolates_entries() {
        let decoded = [5u8; 64];
        let stored = zlib(&decoded);

        let (mut r, file) = cached_archive(
            "key-archive",
            &stored,
            &[(0, &stored, &stored, &[])],
            DecodeCache::new(1024, 1),
        );
        assert_eq!(read(&r, &file, true, 0, stored.len(), decoded.len()).unwrap(), decoded);
        r.archives[0].archive_id += 1;
        assert_eq!(read(&r, &file, true, 0, stored.len(), decoded.len()).unwrap(), decoded);
        assert_eq!(r.cache.payload_bytes(), 2 * decoded.len(), "archive ID is not part of the key");

        let (r, file) = cached_archive(
            "key-offset",
            &stored,
            &[(0, &stored, &stored, &[])],
            DecodeCache::new(1024, 1),
        );
        assert_eq!(read(&r, &file, true, 0, stored.len(), decoded.len()).unwrap(), decoded);
        assert!(read(&r, &file, true, 1, stored.len(), decoded.len()).is_none(), "offset was not part of the key");

        let (r, file) = cached_archive(
            "key-source",
            &stored,
            &[(0, &stored, &stored, &[])],
            DecodeCache::new(1024, 1),
        );
        assert_eq!(read(&r, &file, true, 0, stored.len(), decoded.len()).unwrap(), decoded);
        assert_eq!(read(&r, &file, true, 0, stored.len() - 1, decoded.len()).unwrap(), decoded);
        assert_eq!(r.cache.payload_bytes(), 2 * decoded.len(), "source length is not part of the key");

        let (r, file) = cached_archive(
            "key-destination",
            &stored,
            &[(0, &stored, &stored, &[])],
            DecodeCache::new(1024, 1),
        );
        assert_eq!(read(&r, &file, true, 0, stored.len(), decoded.len()).unwrap(), decoded);
        let changed = info(COMPRESSION_ZLIB, 0, stored.len(), decoded.len() + 1);
        let mut out = vec![0; decoded.len()];
        assert_eq!(r.after(1, &changed, &mut out, 0, TAKEN), Some(decoded.len()));
        assert_eq!(out, decoded);
        assert_eq!(r.cache.payload_bytes(), 2 * decoded.len(), "destination length is not part of the key");
    }

    #[test]
    fn a_failed_inflate_is_retried_and_only_success_is_cached() {
        let decoded = [3u8; 64];
        let stored = zlib(&decoded);
        let broken = vec![0; stored.len()];
        let (mut r, file) = cached_archive(
            "retry",
            &stored,
            &[(0, &stored, &broken, &[])],
            DecodeCache::new(1024, 1),
        );
        assert!(read(&r, &file, true, 0, stored.len(), decoded.len()).is_none());
        assert_eq!(r.cache.payload_bytes(), 0);

        r.archives[0].patches = vec![patch(0, stored.len() as u64, &[(0, &stored, &stored, &[])])];
        assert_eq!(read(&r, &file, true, 0, stored.len(), decoded.len()).unwrap(), decoded);
        assert_eq!(r.cache.payload_bytes(), decoded.len());

        r.archives[0].patches = vec![patch(0, stored.len() as u64, &[(0, &broken, &broken, &[])])];
        assert_eq!(read(&r, &file, true, 0, stored.len(), decoded.len()).unwrap(), decoded);
    }

    #[test]
    fn zero_cache_budget_preserves_every_served_byte_without_retention() {
        let decoded = (0..512).map(|i| (i % 13) as u8).collect::<Vec<_>>();
        let stored = zlib(&decoded);
        let (r, file) = cached_archive(
            "zero-budget",
            &stored,
            &[(0, &stored, &stored, &[])],
            DecodeCache::new(0, 32),
        );
        for _ in 0..2 {
            assert_eq!(read(&r, &file, true, 0, stored.len(), decoded.len()).unwrap(), decoded);
            assert_eq!(r.cache.payload_bytes(), 0);
            assert_eq!(r.cache.lookup_count(), 0, "a disabled cache must not run lookup machinery");
        }
    }

    #[test]
    fn enabled_and_disabled_caches_serve_identical_bytes() {
        let decoded = (0..512).map(|i| (i % 17) as u8).collect::<Vec<_>>();
        let stored = zlib(&decoded);
        let archive = |name, budget| {
            cached_archive(
                name,
                &stored,
                &[(0, &stored, &stored, &[])],
                DecodeCache::new(budget, 32),
            )
        };
        let (disabled, disabled_file) = archive("equivalence-off", 0);
        let (enabled, enabled_file) = archive("equivalence-on", 1024 * 1024);
        for _ in 0..2 {
            let off = read(&disabled, &disabled_file, true, 0, stored.len(), decoded.len()).unwrap();
            let on = read(&enabled, &enabled_file, true, 0, stored.len(), decoded.len()).unwrap();
            assert_eq!(off, decoded);
            assert_eq!(on, off);
        }
    }

    #[test]
    fn the_cache_environment_budget_defaults_is_checked_and_warns_once_when_invalid() {
        const MIB: usize = 1024 * 1024;
        for (value, expected) in [(None, 128 * MIB), (Some("0"), 0), (Some("1"), MIB), (Some("128"), 128 * MIB)] {
            assert_eq!(cache_environment_budget(value.map(std::ffi::OsStr::new), || panic!("unexpected warning")), expected);
        }
        for value in ["", "-1", "1.5", " 1", &usize::MAX.to_string()] {
            let mut warnings = 0;
            assert_eq!(
                cache_environment_budget(Some(std::ffi::OsStr::new(value)), || warnings += 1),
                128 * MIB,
                "invalid value {value:?}",
            );
            assert_eq!(warnings, 1);
        }

        use std::os::unix::ffi::OsStringExt;
        let non_unicode = std::ffi::OsString::from_vec(vec![b'1', 0xff]);
        let mut warnings = 0;
        assert_eq!(cache_environment_budget(Some(&non_unicode), || warnings += 1), 128 * MIB);
        assert_eq!(warnings, 1, "non-Unicode input must warn once");
    }
}
