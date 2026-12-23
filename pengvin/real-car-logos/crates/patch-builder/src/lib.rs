//! Builds the patches from the player's game, with a list of what they were built from. Used by the
//! mod's build script, and by its tests on the real game.

mod installer;
#[path = "../../../src/list.rs"]
pub mod list;

use anyhow::{ensure, Context, Result};
pub use installer::{changed_archive, entry, sha256, sha256_file, Differences, NativePatchFormat};
use list::{stamp, text, LIST, READY};
use serde_json::{json, Map, Value};
use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

const TEMP: &str = "patches.new";
const OLD: &str = "patches.old";
/// Left free on the disk besides the patches.
const SPARE: u64 = 100 << 20;
const NATIVE_FORMAT: u64 = 3;

#[cfg(test)]
thread_local! {
    static RENAME_FAULTS: std::cell::RefCell<Vec<(PathBuf, PathBuf)>> = const { std::cell::RefCell::new(Vec::new()) };
    static REMOVE_FAULTS: std::cell::RefCell<Vec<PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
    static FREE_SPACE_OVERRIDE: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

fn rename(source: &Path, destination: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    if RENAME_FAULTS.with(|faults| {
        let mut faults = faults.borrow_mut();
        let Some(index) = faults
            .iter()
            .position(|(from, to)| from == source && to == destination)
        else {
            return false;
        };
        faults.remove(index);
        true
    }) {
        return Err(std::io::Error::other("injected rename failure"));
    }
    fs::rename(source, destination)
}

fn remove_dir_all(path: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    if REMOVE_FAULTS.with(|faults| {
        let mut faults = faults.borrow_mut();
        let Some(index) = faults.iter().position(|fault| fault == path) else {
            return false;
        };
        faults.remove(index);
        true
    }) {
        return Err(std::io::Error::other("injected cleanup failure"));
    }
    fs::remove_dir_all(path)
}

pub struct Builder {
    pub game: PathBuf,
    /// The mod's data folder.
    pub data: PathBuf,
}

impl Builder {
    /// Whether the patches in place are whole, and those that the `logos.pak` of this SHA-256 gives
    /// with this game.
    pub fn up_to_date(&self, pack_sha: &str) -> bool {
        let sound = |p: &Value| {
            let file = self.data.join(READY).join(text(p, "out")?);
            Ok::<_, anyhow::Error>(
                p["format"] == NATIVE_FORMAT && sha256_file(&file)? == text(p, "sha")?,
            )
        };
        list::read(&self.data).is_some_and(|list| {
            list["pack"] == pack_sha
                && list::fits_game(&list, &self.game)
                && list["patches"]
                    .as_array()
                    .is_some_and(|all| all.iter().all(|p| sound(p).unwrap_or(false)))
        })
    }

    /// Builds native v3 patches and puts them in place of the former ones. Takes minutes.
    pub fn build(&self, pack_path: &Path) -> Result<()> {
        self.clean()?;
        let built_from = sha256_file(pack_path)?;
        let pack = Differences::open(pack_path)?;
        let mut archives = Map::new();
        for p in pack.patches()? {
            let name = text(p, "archive")?;
            archives.insert(name.into(), stamp(&self.game.join(name))?);
        }
        fs::create_dir_all(&self.data).with_context(|| self.data.display().to_string())?;
        // Measure before writing: the former and new trees briefly coexist during replacement.
        let free = free_space(&self.data)?;
        ensure!(
            free >= SPARE,
            "{} MB free in {}, {} MB needed",
            free >> 20,
            self.data.display(),
            SPARE >> 20
        );

        let temp = self.data.join(TEMP);
        fs::create_dir_all(&temp).with_context(|| temp.display().to_string())?;
        let built = pack
            .build_v3_checked(&self.game, &temp, |emitted, next, out| {
                let needed = emitted
                    .checked_add(next)
                    .and_then(|bytes| bytes.checked_add(SPARE))
                    .context("patches are too large")?;
                ensure!(
                    free >= needed,
                    "{out}: {} MB free in {}, {} MB needed",
                    free >> 20,
                    self.data.display(),
                    needed >> 20
                );
                Ok(())
            })
            .and_then(|()| {
                let (mut patches, mut bytes) = (Vec::new(), 0u64);
                for p in pack.patches()? {
                    let file = temp.join(text(p, "out")?);
                    let size = fs::metadata(&file)
                        .with_context(|| file.display().to_string())?
                        .len();
                    bytes = bytes.checked_add(size).context("patches are too large")?;
                    patches.push(
                        json!({"out": p["out"], "archive": p["archive"], "sha": sha256_file(&file)?,
                    "bytes": size, "format": NATIVE_FORMAT}),
                    );
                }
                let needed = bytes.checked_add(SPARE).context("patches are too large")?;
                ensure!(
                    free >= needed,
                    "{} MB free in {}, {} MB needed",
                    free >> 20,
                    self.data.display(),
                    needed >> 20
                );
                let list = json!({"pack": built_from, "archives": archives, "patches": patches});
                ensure!(
                    list::fits_game(&list, &self.game),
                    "the game's files changed meanwhile"
                );
                fs::write(temp.join(LIST), serde_json::to_vec_pretty(&list)?)?;
                self.replace()
            });
        let cleaned = self.clean();
        match (built, cleaned) {
            (Err(build), Err(cleanup)) => {
                Err(build.context(format!("cleanup/recovery also failed: {cleanup:#}")))
            }
            (built, cleaned) => {
                cleaned?;
                built
            }
        }
    }

    /// Puts the new patches in place of the former ones. Those may be in use, and some file systems (NTFS
    /// through FUSE, NFS) then keep their folder from being removed: it is moved away first.
    fn replace(&self) -> Result<()> {
        let [ready, temp, old] = [READY, TEMP, OLD].map(|name| self.data.join(name));
        let former = ready.exists();
        if former {
            rename(&ready, &old).with_context(|| ready.display().to_string())?;
        }
        let moved = rename(&temp, &ready).with_context(|| ready.display().to_string());
        if let Err(error) = moved {
            if former {
                if let Err(recovery) = rename(&old, &ready)
                    .with_context(|| format!("failed to restore {}", ready.display()))
                {
                    return Err(error.context(format!("rollback also failed: {recovery:#}")));
                }
            }
            return Err(error);
        }
        Ok(())
    }

    /// Takes away the former patches and what a build that did not end has left.
    fn clean(&self) -> Result<()> {
        let [ready, temp, old] = [READY, TEMP, OLD].map(|name| self.data.join(name));
        if !ready.exists() && old.exists() && complete_tree(&old)? {
            rename(&old, &ready)
                .with_context(|| format!("failed to recover complete backup {}", old.display()))?;
        }
        if temp.exists() {
            remove_dir_all(&temp).with_context(|| temp.display().to_string())?;
        }
        if old.exists() && complete_tree(&ready)? {
            remove_dir_all(&old).with_context(|| old.display().to_string())?;
        }
        Ok(())
    }
}

fn complete_tree(tree: &Path) -> Result<bool> {
    let encoded = match fs::read(tree.join(LIST)) {
        Ok(encoded) => encoded,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error).with_context(|| tree.display().to_string()),
    };
    let Ok(list) = serde_json::from_slice::<Value>(&encoded) else {
        return Ok(false);
    };
    let Some(patches) = list["patches"]
        .as_array()
        .filter(|patches| !patches.is_empty())
    else {
        return Ok(false);
    };
    for patch in patches {
        let (Ok(out), Ok(expected_sha), Some(expected_bytes)) = (
            text(patch, "out"),
            text(patch, "sha"),
            patch["bytes"].as_u64(),
        ) else {
            return Ok(false);
        };
        if Path::new(out).components().count() != 1 {
            return Ok(false);
        }
        let file = tree.join(out);
        match fs::metadata(&file) {
            Ok(metadata) if metadata.is_file() && metadata.len() == expected_bytes => {}
            Ok(_) => return Ok(false),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error).with_context(|| file.display().to_string()),
        }
        if sha256_file(&file)? != expected_sha {
            return Ok(false);
        }
    }
    Ok(true)
}

fn free_space(dir: &Path) -> Result<u64> {
    #[cfg(test)]
    if let Some(free) = FREE_SPACE_OVERRIDE.get() {
        return Ok(free);
    }
    let path = CString::new(dir.as_os_str().as_bytes())?;
    // SAFETY: statvfs is plain numbers, for which zeros are valid.
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `path` ends with NUL and `s` is writable.
    ensure!(
        unsafe { libc::statvfs(path.as_ptr(), &mut s) } == 0,
        "{}: {}",
        dir.display(),
        std::io::Error::last_os_error()
    );
    Ok(s.f_bavail * s.f_frsize)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{write::ZlibEncoder, Compression};
    use std::io::Write;

    fn put_u32(bytes: &mut [u8], at: usize, value: u32) {
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn put_u64(bytes: &mut [u8], at: usize, value: u64) {
        bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }

    /// The smallest PE with the key, extension and cipher-table shapes needed by `Exe::load`.
    fn synthetic_exe(path: &Path) {
        const BASE: u64 = 0x1_4000_0000;
        const RDATA: usize = 0xb800;
        let mut bytes = vec![0; 0x1000 + RDATA];
        bytes[..2].copy_from_slice(b"MZ");
        put_u32(&mut bytes, 0x3c, 0x80);
        bytes[0x80..0x84].copy_from_slice(b"PE\0\0");
        put_u32(&mut bytes, 0x86, 1); // one section; the high half stays zero
        put_u32(&mut bytes, 0x94, 0xf0); // optional-header size; the high half stays zero
        put_u64(&mut bytes, 0xb0, BASE);
        bytes[0x188..0x18e].copy_from_slice(b".rdata");
        put_u32(&mut bytes, 0x190, RDATA as u32);
        put_u32(&mut bytes, 0x194, 0x1000);
        put_u32(&mut bytes, 0x198, RDATA as u32);
        put_u32(&mut bytes, 0x19c, 0x1000);

        let rdata = &mut bytes[0x1000..];
        put_u64(rdata, 0, (0x1000_0001_u64 << 32) | (2 << 24));
        put_u64(rdata, 8, BASE + 0x1100);
        put_u64(rdata, 16, 4340);
        put_u32(rdata, 0x100, 0x4e3b_9b8e);
        for i in 0..19 {
            let text = if i == 0 {
                "rpf".to_string()
            } else {
                format!("t{i}")
            };
            let at = 0x1300 + i * 8;
            put_u64(rdata, 0x1200 + i * 8, BASE + 0x1000 + at as u64);
            rdata[at..at + text.len()].copy_from_slice(text.as_bytes());
        }
        for set in [0x1800, 0x6800] {
            for row in 0..16 {
                for value in 0..=255 {
                    rdata[set + row * 256 + value] = value as u8;
                }
            }
        }
        fs::write(path, bytes).unwrap();
    }

    /// The independent v2 representation expected from the two raw picture replacements.
    fn raw_v2() -> Vec<u8> {
        let mut patch = b"CARPATCH".to_vec();
        for value in [2u32, 0, 2, 0] {
            patch.extend_from_slice(&value.to_le_bytes());
        }
        patch.extend_from_slice(&16u64.to_le_bytes());
        for (offset, old, new) in [(2, &b"234"[..], &b"325"[..]), (9, &b"9a"[..], &b";c"[..])] {
            for value in [offset, old.len() as u64, new.len() as u64, 0] {
                patch.extend_from_slice(&value.to_le_bytes());
            }
            patch.extend_from_slice(old);
            patch.extend_from_slice(new);
        }
        patch
    }

    /// A raw-picture pack, so no game data or real archive structures are needed.
    fn synthetic_pack(b: &Builder, planned_bytes: Option<u64>) -> PathBuf {
        synthetic_exe(&b.game.join("game_scarlett_master.exe"));
        fs::write(b.game.join("pictures.rpf"), b"0123456789abcdef").unwrap();
        let v2 = raw_v2();
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&[1, 1, 1, 2, 2]).unwrap();
        let compressed = encoder.finish().unwrap();
        let plan = json!({
            "archive": "pictures.rpf", "size": 16, "out": "pictures.carpatch",
            "places": [[2, 3], [9, 2]], "bytes": planned_bytes.unwrap_or(v2.len() as u64),
            "sha": sha256(&v2), "entries": [{"at": 0, "len": compressed.len()}]
        });
        let head = serde_json::to_vec(&json!({"patches": [plan]})).unwrap();
        let pack = b.data.join("logos.pak");
        fs::write(
            &pack,
            [
                b"LOGOPAK1".as_slice(),
                &(head.len() as u64).to_le_bytes(),
                &head,
                &compressed,
            ]
            .concat(),
        )
        .unwrap();
        pack
    }

    fn synthetic_pair_pack(b: &Builder) -> PathBuf {
        let pack = synthetic_pack(b, None);
        let encoded = fs::read(&pack).unwrap();
        let old_head_len = u64::from_le_bytes(encoded[8..16].try_into().unwrap()) as usize;
        let mut head: Value = serde_json::from_slice(&encoded[16..16 + old_head_len]).unwrap();
        let mut second = head["patches"][0].clone();
        second["out"] = json!("second.carpatch");
        head["patches"].as_array_mut().unwrap().push(second);
        let new_head = serde_json::to_vec(&head).unwrap();
        fs::write(
            &pack,
            [
                b"LOGOPAK1".as_slice(),
                &(new_head.len() as u64).to_le_bytes(),
                &new_head,
                &encoded[16 + old_head_len..],
            ]
            .concat(),
        )
        .unwrap();
        pack
    }

    /// A builder in a folder of its own, with patches in place.
    fn builder(name: &str) -> Builder {
        let dir =
            std::env::temp_dir().join(format!("real-car-logos-{}-{name}", std::process::id()));
        let builder = Builder {
            game: dir.join("game"),
            data: dir.join("data"),
        };
        fs::create_dir_all(&builder.game).unwrap();
        fs::create_dir_all(builder.data.join(READY)).unwrap();
        fs::write(builder.data.join(READY).join("former"), "").unwrap();
        builder
    }

    struct FreeSpaceOverride;

    impl Drop for FreeSpaceOverride {
        fn drop(&mut self) {
            FREE_SPACE_OVERRIDE.set(None);
        }
    }

    fn set_free_space(free: u64) -> FreeSpaceOverride {
        FREE_SPACE_OVERRIDE.set(Some(free));
        FreeSpaceOverride
    }

    fn fail_temp_cleanup_once(b: &Builder) {
        REMOVE_FAULTS.with(|faults| faults.borrow_mut().push(b.data.join(TEMP)));
    }

    fn fail_rename_once(b: &Builder, source: &str, destination: &str) {
        RENAME_FAULTS.with(|faults| {
            faults
                .borrow_mut()
                .push((b.data.join(source), b.data.join(destination)));
        });
    }

    #[test]
    fn new_patches_replace_the_former_ones() {
        let b = builder("replace");
        assert!(b.replace().is_err(), "nothing was built");
        assert!(
            b.data.join(READY).join("former").exists(),
            "the former ones are back"
        );
        fs::create_dir(b.data.join(TEMP)).unwrap();
        fs::write(b.data.join(TEMP).join("new"), "").unwrap();
        fs::write(
            b.data.join(TEMP).join(LIST),
            json!({"patches": [{"out": "new", "sha": sha256(b""), "bytes": 0}]}).to_string(),
        )
        .unwrap();
        b.replace().unwrap();
        b.clean().unwrap();
        assert!(b.data.join(READY).join("new").exists());
        assert_eq!(
            fs::read_dir(&b.data).unwrap().count(),
            1,
            "only the new ones are left"
        );
        fs::remove_dir_all(b.data.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_build_preserves_former_patches_even_when_their_game_stamps_are_stale() {
        let b = builder("stale");
        let head = br#"{"patches":[]}"#;
        let pack = b.data.join("logos.pak");
        fs::write(
            &pack,
            [b"LOGOPAK1", &(head.len() as u64).to_le_bytes()[..], head].concat(),
        )
        .unwrap();
        let archive = b.game.join("a.rpf");
        fs::write(&archive, "a").unwrap();
        let list = json!({"archives": {"a.rpf": stamp(&archive).unwrap()}});
        fs::write(b.data.join(READY).join(LIST), list.to_string()).unwrap();
        assert!(b.build(&pack).is_err(), "there is no game");
        assert!(b.data.join(READY).exists());
        fs::write(&archive, "changed").unwrap();
        assert!(b.build(&pack).is_err());
        assert!(b.data.join(READY).join("former").exists());
        assert_eq!(
            fs::read_to_string(b.data.join(READY).join(LIST)).unwrap(),
            list.to_string()
        );
        fs::remove_dir_all(b.data.parent().unwrap()).unwrap();
    }

    #[test]
    fn patches_are_up_to_date_until_the_pack_the_game_or_a_patch_changes() {
        let b = builder("fits");
        let (archive, patch) = (b.game.join("a.rpf"), b.data.join(READY).join("former"));
        fs::write(&archive, "a").unwrap();
        let list = json!({"pack": "same", "archives": {"a.rpf": stamp(&archive).unwrap()},
            "patches": [{"out": "former", "archive": "a.rpf", "format": NATIVE_FORMAT, "sha": sha256(b"")}]});
        fs::write(b.data.join(READY).join(LIST), list.to_string()).unwrap();
        assert!(b.up_to_date("same"));
        assert!(!b.up_to_date("other"));
        fs::write(&patch, "damaged").unwrap();
        assert!(!b.up_to_date("same"));
        fs::write(&patch, "").unwrap();
        fs::write(&archive, "changed").unwrap();
        assert!(!b.up_to_date("same"));
        fs::remove_dir_all(b.data.parent().unwrap()).unwrap();
    }

    #[test]
    fn build_writes_v3_and_lists_the_actual_output_digest_and_size() {
        let b = builder("v3-list");
        let pack = synthetic_pack(&b, None);
        let pack_sha = sha256_file(&pack).unwrap();

        b.build(&pack).unwrap();

        let output = fs::read(b.data.join(READY).join("pictures.carpatch")).unwrap();
        assert_eq!(&output[..8], b"CARPATCH");
        assert_eq!(u32::from_le_bytes(output[8..12].try_into().unwrap()), 3);
        assert_eq!(
            output.len(),
            165,
            "two headers, two digests and only the five replacement bytes"
        );
        let list = list::read(&b.data).unwrap();
        let entry = &list["patches"][0];
        assert_eq!(entry["format"], 3);
        assert_eq!(entry["bytes"], output.len());
        assert_eq!(entry["sha"], json!(sha256(&output)));
        assert_eq!(entry["archive"], "pictures.rpf");
        assert_eq!(entry["out"], "pictures.carpatch");
        assert!(b.up_to_date(&pack_sha));
        fs::remove_dir_all(b.data.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_same_size_modified_raw_archive_fails_v3_original_validation() {
        let b = builder("v3-modified-raw-original");
        let pack = synthetic_pack(&b, None);
        let archive = b.game.join("pictures.rpf");
        let mut modified = fs::read(&archive).unwrap();
        modified[2] ^= 1;
        fs::write(&archive, modified).unwrap();

        let error = b.build(&pack).unwrap_err();

        assert!(
            format!("{error:#}").contains("pictures.carpatch"),
            "the rejected patch must identify the failed original validation: {error:#}"
        );
        assert!(!b.data.join(READY).join("pictures.carpatch").exists());
        assert!(b.data.join(READY).join("former").exists());
        assert!(!b.data.join(TEMP).exists());
        fs::remove_dir_all(b.data.parent().unwrap()).unwrap();
    }

    #[test]
    fn insufficient_reserve_fails_before_any_v3_output_write() {
        let b = builder("v3-early-space-gate");
        let pack = synthetic_pack(&b, None);
        let _free = set_free_space(SPARE - 1);
        fail_temp_cleanup_once(&b);

        let error = b.build(&pack).unwrap_err();

        assert!(format!("{error:#}").contains("MB free"), "{error:#}");
        assert!(
            !b.data.join(TEMP).exists(),
            "the output tree was generated before the reserve check"
        );
        assert!(b.data.join(READY).join("former").exists());
        fs::remove_dir_all(b.data.parent().unwrap()).unwrap();
    }

    #[test]
    fn progressive_space_accounting_stops_before_the_next_v3_output() {
        let b = builder("v3-progressive-space-gate");
        let pack = synthetic_pair_pack(&b);
        let _free = set_free_space(SPARE + 165);
        fail_temp_cleanup_once(&b);

        let error = b.build(&pack).unwrap_err();

        assert!(format!("{error:#}").contains("MB free"), "{error:#}");
        let temp = b.data.join(TEMP);
        assert!(temp.join("pictures.carpatch").is_file());
        assert!(
            !temp.join("second.carpatch").exists(),
            "the second output was written before its progressive space check"
        );
        assert!(b.data.join(READY).join("former").exists());
        fs::remove_dir_all(b.data.parent().unwrap()).unwrap();
    }

    #[test]
    fn free_space_accounting_ignores_the_v2_plan_size() {
        let b = builder("v3-space");
        let pack = synthetic_pack(&b, Some(1 << 62));

        b.build(&pack).unwrap();

        assert!(b.data.join(READY).join("pictures.carpatch").is_file());
        fs::remove_dir_all(b.data.parent().unwrap()).unwrap();
    }

    fn stale_patch_tree(name: &str, format: Option<u64>) -> Builder {
        let b = builder(name);
        let archive = b.game.join("pictures.rpf");
        let output = b.data.join(READY).join("former");
        let bytes = raw_v2();
        fs::write(&archive, b"0123456789abcdef").unwrap();
        fs::write(&output, &bytes).unwrap();
        let mut patch = json!({"out": "former", "archive": "pictures.rpf",
            "sha": sha256(&bytes), "bytes": bytes.len()});
        if let Some(format) = format {
            patch["format"] = json!(format);
        }
        let list = json!({"pack": "same", "archives": {"pictures.rpf": stamp(&archive).unwrap()},
            "patches": [patch]});
        fs::write(
            b.data.join(READY).join(LIST),
            serde_json::to_vec(&list).unwrap(),
        )
        .unwrap();
        b
    }

    #[test]
    fn complete_v2_trees_are_stale_even_when_their_sha_and_game_still_match() {
        let b = stale_patch_tree("v2-stale", Some(2));
        assert!(
            !b.up_to_date("same"),
            "v2 must be rebuilt even though its files are intact"
        );
        fs::remove_dir_all(b.data.parent().unwrap()).unwrap();
    }

    #[test]
    fn complete_format_less_trees_are_stale_even_when_their_sha_and_game_still_match() {
        let b = stale_patch_tree("format-less-stale", None);
        assert!(
            !b.up_to_date("same"),
            "legacy v2 must be rebuilt even though its files are intact"
        );
        fs::remove_dir_all(b.data.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_second_rename_failure_rolls_back_to_the_complete_former_tree() {
        let b = builder("second-rename-failure");
        let pack = synthetic_pack(&b, None);
        b.build(&pack).unwrap();
        let expected = fs::read(b.data.join(READY).join("pictures.carpatch")).unwrap();
        fail_rename_once(&b, TEMP, READY);

        assert!(b.build(&pack).is_err());

        assert_eq!(
            fs::read(b.data.join(READY).join("pictures.carpatch")).unwrap(),
            expected
        );
        assert!(!b.data.join(OLD).exists());
        assert!(!b.data.join(TEMP).exists());
        fs::remove_dir_all(b.data.parent().unwrap()).unwrap();
    }

    #[test]
    fn failed_second_rename_and_rollback_remain_recoverable_by_cleanup() {
        let b = builder("second-rename-and-rollback-failure");
        let pack = synthetic_pack(&b, None);
        b.build(&pack).unwrap();
        let expected = fs::read(b.data.join(READY).join("pictures.carpatch")).unwrap();
        fail_rename_once(&b, TEMP, READY);
        fail_rename_once(&b, OLD, READY);

        let error = b.build(&pack).unwrap_err();

        assert!(format!("{error:#}").contains("injected rename failure"));
        assert_eq!(
            fs::read(b.data.join(READY).join("pictures.carpatch")).unwrap(),
            expected
        );
        assert!(!b.data.join(OLD).exists());
        assert!(!b.data.join(TEMP).exists());
        assert!(b.up_to_date(&sha256_file(&pack).unwrap()));
        fs::remove_dir_all(b.data.parent().unwrap()).unwrap();
    }

    #[test]
    fn cleanup_recovers_a_complete_backup_after_an_interrupted_replacement() {
        let b = builder("recover-interrupted-replacement");
        let pack = synthetic_pack(&b, None);
        b.build(&pack).unwrap();
        let expected_patch = fs::read(b.data.join(READY).join("pictures.carpatch")).unwrap();
        let expected_list = fs::read(b.data.join(READY).join(LIST)).unwrap();
        fs::rename(b.data.join(READY), b.data.join(OLD)).unwrap();

        b.clean().unwrap();
        b.clean().unwrap();

        assert!(!b.data.join(OLD).exists());
        assert_eq!(
            fs::read(b.data.join(READY).join("pictures.carpatch")).unwrap(),
            expected_patch
        );
        assert_eq!(
            fs::read(b.data.join(READY).join(LIST)).unwrap(),
            expected_list
        );
        assert!(b.up_to_date(&sha256_file(&pack).unwrap()));
        fs::remove_dir_all(b.data.parent().unwrap()).unwrap();
    }

    fn check_failed_v3_build_preserves_the_former_complete_tree(name: &str, stale_game: bool) {
        let b = builder(name);
        let pack = synthetic_pack(&b, None);
        b.build(&pack).unwrap();
        let patch = b.data.join(READY).join("pictures.carpatch");
        let before_patch = fs::read(&patch).unwrap();
        let before_list = fs::read(b.data.join(READY).join(LIST)).unwrap();

        if stale_game {
            let archive = b.game.join("pictures.rpf");
            let before = stamp(&archive).unwrap();
            fs::write(&archive, b"fedcba9876543210").unwrap();
            assert_ne!(
                stamp(&archive).unwrap(),
                before,
                "the former tree must not fit the changed game"
            );
        }
        // Damage only packed payload; rebuilding must fail after any stale-game handling.
        let mut damaged = fs::read(&pack).unwrap();
        let head_len = u64::from_le_bytes(damaged[8..16].try_into().unwrap()) as usize;
        damaged[16 + head_len..].fill(0xff);
        fs::write(&pack, damaged).unwrap();
        assert!(b.build(&pack).is_err());

        assert_eq!(fs::read(&patch).unwrap(), before_patch);
        assert_eq!(
            fs::read(b.data.join(READY).join(LIST)).unwrap(),
            before_list
        );
        assert!(!b.data.join(TEMP).exists());
        assert!(!b.data.join(OLD).exists());
        fs::remove_dir_all(b.data.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_failed_v3_build_preserves_the_former_complete_tree() {
        check_failed_v3_build_preserves_the_former_complete_tree("v3-failure", false);
    }

    #[test]
    fn a_failed_v3_build_with_stale_game_stamps_preserves_the_former_complete_tree() {
        check_failed_v3_build_preserves_the_former_complete_tree("v3-stale-game-failure", true);
    }
}
