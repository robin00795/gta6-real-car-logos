//! Tests on the player's own game, not run by default. They need:
//!
//!   REAL_CAR_LOGOS_GAME  the game's folder
//!   REAL_CAR_LOGOS_PAK   logos.pak
//!   REAL_CAR_LOGOS_DATA  a folder with 2.3 GB free, for the patches
//!
//! `cargo test --release -- --ignored build` builds the patches, then
//! `cargo test --release -- --ignored every` reads them back.
//!
//! With `--release`, the build script (build.rs) already makes missing patches there.

use crate::cache::Cache;
use crate::reads::{tests::read, Reads};
use anyhow::{Context, Result};
use patch_builder::{changed_archive, entry, sha256, sha256_file, Builder, Differences};
use serde_json::Value;
use std::collections::HashSet;
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::Arc;
use vicerpf_core::exe::Exe;
use vicerpf_core::rpf::{Archive, Entry, Source};

fn folder(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(name).unwrap_or_else(|| panic!("{name} is not set")))
}

fn cache() -> Cache {
    Cache { game: folder("REAL_CAR_LOGOS_GAME"), data: folder("REAL_CAR_LOGOS_DATA") }
}

/// An archive as the title sees it.
struct Seen {
    reads: Arc<Reads>,
    file: File,
}

impl Source for Seen {
    fn read_at(&self, at: u64, len: usize) -> Result<Vec<u8>> {
        read(&self.reads, &self.file, false, at, len, len).context("the read failed")
    }
}

/// Where the title may start a read of `e`: the entry, then each chunk (stored bytes, size, codec).
fn chunks(a: &Archive, e: &Entry) -> Vec<(u64, usize, usize, u8)> {
    let total: u64 = e.chunks.iter().map(|c| u64::from(c.stored + c.pad)).sum();
    let mut at = a.base + e.offset + e.stored - total;
    let mut found = Vec::new();
    for c in &e.chunks {
        found.push((at, (c.stored + c.pad) as usize, c.size as usize, c.codec));
        at += u64::from(c.stored + c.pad);
    }
    found
}

#[test]
#[ignore = "needs the game"]
fn build_from_the_game() {
    let (cache, pak) = (cache(), folder("REAL_CAR_LOGOS_PAK"));
    let builder = Builder { game: cache.game.clone(), data: cache.data.clone() };
    builder.build(&pak).unwrap();
    assert!(builder.up_to_date(&sha256_file(&pak).unwrap()));
    cache.list().unwrap();
}

#[test]
#[ignore = "needs the game"]
fn every_changed_entry_is_read_as_new() {
    let cache = cache();
    let archives = cache.open(&cache.list().unwrap(), |_| None, |line| panic!("{line}")).unwrap();
    let reads = Arc::new(Reads::new(archives, Box::new(|level, line| println!("{level:?} {line}")), Box::new(|_| None)));
    let exe = Exe::load(&cache.game.join("game_scarlett_master.exe")).unwrap();
    let pack = Differences::open(&folder("REAL_CAR_LOGOS_PAK")).unwrap();
    let patches = pack.patches().unwrap();

    let (next, zlib_reads, entries, pictures) =
        (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0));
    let check = |p: &Value| {
        let name = p["archive"].as_str().unwrap();
        let path = cache.game.join(name);
        let (file, size) = (File::open(&path).unwrap(), std::fs::metadata(&path).unwrap().len());
        if let Some(places) = p["places"].as_array() {
            // A picture is a row of zlib streams, whose sizes the title knows from a table left as it is.
            for place in places {
                let (at, len) = (place[0].as_u64().unwrap(), place[1].as_u64().unwrap() as usize);
                let mut old = vec![0; len];
                file.read_exact_at(&mut old, at).unwrap();
                let new = read(&reads, &file, false, at, len, len).unwrap();
                assert_ne!(old, new, "{name} +{at}");
                let (mut old_z, mut new_z) = (flate2::Decompress::new(true), flate2::Decompress::new(true));
                let (mut a, mut b) = (vec![0; 1 << 20], vec![0; 1 << 20]);
                old_z.decompress(&old, &mut a, flate2::FlushDecompress::Finish).unwrap();
                new_z.decompress(&new, &mut b, flate2::FlushDecompress::Finish).unwrap();
                let n = old_z.total_out() as usize;
                assert_eq!(new_z.total_out() as usize, n, "{name} +{at}: size of the first stream");
                assert_eq!(read(&reads, &file, true, at, len, n).unwrap(), b[..n]);
                pictures.fetch_add(1, Relaxed);
            }
            return;
        }
        let seen = Arc::new(Seen { reads: reads.clone(), file: file.try_clone().unwrap() });
        let top = Archive::open_source(&exe, seen, &path, 0, size, name.into()).unwrap();
        let a = changed_archive(&exe, top, p).unwrap();
        let mut changed = HashSet::new();
        for e in p["entries"].as_array().unwrap() {
            let name = e["name"].as_str().unwrap();
            let found = entry(&exe, &a, name).unwrap();
            let whole = a.read(&exe, &found).unwrap();
            assert_eq!(sha256(&whole), e["new"].as_str().unwrap(), "{name}");
            let stored = a.read_raw(&found).unwrap();
            let mut done = 0;
            for (at, len, size, codec) in chunks(&a, &found) {
                let from = (at - a.base - found.offset) as usize;
                let plain = read(&reads, &file, false, at, len, len).unwrap();
                assert!(plain == stored[from..from + len], "{name}: stored chunk at {from}");
                if codec == 3 && found.cipher.is_none() {
                    let got = read(&reads, &file, true, at, len, size).unwrap();
                    assert!(got == whole[done..done + size], "{name}: chunk at {from}");
                    zlib_reads.fetch_add(1, Relaxed);
                }
                done += size;
            }
            changed.insert(found.offset);
            entries.fetch_add(1, Relaxed);
        }
        // The other entries keep their bytes, also where a changed one now lies over them.
        for e in a.entries.iter().filter(|e| !changed.contains(&e.offset) && e.stored > 0) {
            let whole = (a.base + e.offset, e.stored as usize, 0, 0);
            for (at, len, ..) in std::iter::once(whole).chain(chunks(&a, e)) {
                if len == 0 || !reads.meets(&file, at, len) {
                    continue;
                }
                let mut old = vec![0; len];
                file.read_exact_at(&mut old, at).unwrap();
                let got = read(&reads, &file, false, at, len, len).unwrap();
                assert!(got == old, "{name}: entry {:016x} at {at} is not its own any more", e.name);
            }
        }
    };
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| {
                while let Some(p) = patches.get(next.fetch_add(1, Relaxed)) {
                    check(p);
                }
            });
        }
    });
    println!("{entries:?} entries, {zlib_reads:?} zlib reads, {pictures:?} pictures");
    assert!(entries.into_inner() > 0 && zlib_reads.into_inner() > 0 && pictures.into_inner() > 0);
}
