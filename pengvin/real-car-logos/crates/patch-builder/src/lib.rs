//! Builds the patches from the player's game, with a list of what they were built from. Used by the
//! mod's build script, and by its tests on the real game.

mod compact;
mod installer;
#[path = "../../../src/list.rs"]
pub mod list;

use anyhow::{ensure, Context, Result};
pub use compact::compact;
pub use installer::{changed_archive, entry, sha256, sha256_file, Differences};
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
/// Which kind of patches `list.json` tells of: the version of the `.carpatch` files.
const FORMAT: u32 = 3;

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
            Ok::<_, anyhow::Error>(p["bytes"] == fs::metadata(&file)?.len() && sha256_file(&file)? == text(p, "sha")?)
        };
        list::read(&self.data).is_some_and(|list| {
            list["format"] == FORMAT
                && list["pack"] == pack_sha
                && list::fits_game(&list, &self.game)
                && list["patches"].as_array().is_some_and(|all| all.iter().all(|p| sound(p).unwrap_or(false)))
        })
    }

    /// Builds the patches and puts them in place of the former ones. Takes minutes.
    pub fn build(&self, pack_path: &Path) -> Result<()> {
        self.clean();
        let built_from = sha256_file(pack_path)?;
        let pack = Differences::open(pack_path)?;
        let (mut archives, mut patches, mut bytes) = (Map::new(), Vec::new(), 0);
        for p in pack.patches()? {
            let name = text(p, "archive")?;
            archives.insert(name.into(), stamp(&self.game.join(name))?);
            patches.push(json!({"out": p["out"], "archive": name}));
            bytes += p["bytes"].as_u64().context("\"bytes\" missing")?;
        }
        if !list::read(&self.data).is_some_and(|list| list::fits_game(&list, &self.game)) {
            // Made for other files: of no use any more, and their room may be needed.
            let _ = fs::remove_dir_all(self.data.join(READY));
        }
        fs::create_dir_all(&self.data).with_context(|| self.data.display().to_string())?;
        // The package tells the sizes before `compact`, which leaves 54% in 2.3.
        let (free, needed) = (free_space(&self.data)?, bytes / 5 * 3 + SPARE);
        ensure!(free >= needed, "{} MB free in {}, {} MB needed", free >> 20, self.data.display(), needed >> 20);

        let temp = self.data.join(TEMP);
        fs::create_dir_all(&temp).with_context(|| temp.display().to_string())?;
        let built = pack.build(&self.game, &temp).and_then(|made| {
            for (patch, (sha, bytes)) in patches.iter_mut().zip(made) {
                patch["sha"] = sha.into();
                patch["bytes"] = bytes.into();
            }
            let list = json!({"format": FORMAT, "pack": built_from, "archives": archives, "patches": patches});
            ensure!(list::fits_game(&list, &self.game), "the game's files changed meanwhile");
            fs::write(temp.join(LIST), serde_json::to_vec_pretty(&list)?)?;
            self.replace()
        });
        self.clean();
        built
    }

    /// Puts the new patches in place of the former ones. Those may be in use, and some file systems (NTFS
    /// through FUSE, NFS) then keep their folder from being removed: it is moved away first.
    fn replace(&self) -> Result<()> {
        let [ready, temp, old] = [READY, TEMP, OLD].map(|name| self.data.join(name));
        let former = ready.exists();
        if former {
            fs::rename(&ready, &old).with_context(|| ready.display().to_string())?;
        }
        let moved = fs::rename(&temp, &ready).with_context(|| ready.display().to_string());
        if moved.is_err() && former {
            let _ = fs::rename(&old, &ready);
        }
        moved
    }

    /// Takes away the former patches and what a build that did not end has left.
    fn clean(&self) {
        for name in [TEMP, OLD] {
            let _ = fs::remove_dir_all(self.data.join(name));
        }
    }
}

fn free_space(dir: &Path) -> Result<u64> {
    let path = CString::new(dir.as_os_str().as_bytes())?;
    // SAFETY: statvfs is plain numbers, for which zeros are valid.
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `path` ends with NUL and `s` is writable.
    ensure!(unsafe { libc::statvfs(path.as_ptr(), &mut s) } == 0, "{}: {}", dir.display(), std::io::Error::last_os_error());
    Ok(s.f_bavail * s.f_frsize)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A builder in a folder of its own, with patches in place.
    fn builder(name: &str) -> Builder {
        let dir = std::env::temp_dir().join(format!("real-car-logos-{}-{name}", std::process::id()));
        let builder = Builder { game: dir.join("game"), data: dir.join("data") };
        fs::create_dir_all(&builder.game).unwrap();
        fs::create_dir_all(builder.data.join(READY)).unwrap();
        fs::write(builder.data.join(READY).join("former"), "").unwrap();
        builder
    }

    #[test]
    fn new_patches_replace_the_former_ones() {
        let b = builder("replace");
        assert!(b.replace().is_err(), "nothing was built");
        assert!(b.data.join(READY).join("former").exists(), "the former ones are back");
        fs::create_dir(b.data.join(TEMP)).unwrap();
        fs::write(b.data.join(TEMP).join("new"), "").unwrap();
        b.replace().unwrap();
        b.clean();
        assert!(b.data.join(READY).join("new").exists());
        assert_eq!(fs::read_dir(&b.data).unwrap().count(), 1, "only the new ones are left");
        fs::remove_dir_all(b.data.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_build_takes_away_only_patches_that_do_not_fit_the_game() {
        let b = builder("stale");
        let head = br#"{"patches":[]}"#;
        let pack = b.data.join("logos.pak");
        fs::write(&pack, [b"LOGOPAK1", &(head.len() as u64).to_le_bytes()[..], head].concat()).unwrap();
        let archive = b.game.join("a.rpf");
        fs::write(&archive, "a").unwrap();
        let list = json!({"archives": {"a.rpf": stamp(&archive).unwrap()}});
        fs::write(b.data.join(READY).join(LIST), list.to_string()).unwrap();
        assert!(b.build(&pack).is_err(), "there is no game");
        assert!(b.data.join(READY).exists());
        fs::write(&archive, "changed").unwrap();
        assert!(b.build(&pack).is_err());
        assert!(!b.data.join(READY).exists());
        fs::remove_dir_all(b.data.parent().unwrap()).unwrap();
    }

    #[test]
    fn patches_are_up_to_date_until_the_pack_the_game_or_a_patch_changes() {
        let b = builder("fits");
        let (archive, patch) = (b.game.join("a.rpf"), b.data.join(READY).join("former"));
        fs::write(&archive, "a").unwrap();
        let mut list = json!({"pack": "same", "archives": {"a.rpf": stamp(&archive).unwrap()},
            "patches": [{"out": "former", "archive": "a.rpf", "sha": sha256(b""), "bytes": 0}]});
        let write = |list: &Value| fs::write(b.data.join(READY).join(LIST), list.to_string()).unwrap();
        write(&list);
        assert!(!b.up_to_date("same"), "made before the list told the format");
        list["format"] = FORMAT.into();
        write(&list);
        assert!(b.up_to_date("same"));
        assert!(!b.up_to_date("other"));
        fs::write(&patch, "damaged").unwrap();
        assert!(!b.up_to_date("same"));
        fs::write(&patch, "").unwrap();
        fs::write(&archive, "changed").unwrap();
        assert!(!b.up_to_date("same"));
        fs::remove_dir_all(b.data.parent().unwrap()).unwrap();
    }
}
