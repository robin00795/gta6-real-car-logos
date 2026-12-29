//! The code of the Windows installer that builds the patches, used as it is (see build.rs).

pub use windows::{changed_archive, entry, sha256, sha256_file, Differences};

#[allow(dead_code, unexpected_cfgs, clippy::all)]
mod windows {
    include!(concat!(env!("OUT_DIR"), "/installer.rs"));

    /// `logos.pak`: the differences between the game's files and the changed ones.
    pub struct Differences(Pack);

    impl Differences {
        pub fn open(path: &Path) -> Result<Differences> {
            open_pack(path).map(Differences)
        }

        /// What the package says of each patch: `out`, `archive`, `bytes` and more.
        pub fn patches(&self) -> Result<&Vec<Value>> {
            patches(&self.0)
        }

        /// Checks the game's version, then writes every patch into the folder `to`, made compact. The SHA-256
        /// and the size of each, in the order of `patches`. All of them or an error: what the Windows
        /// installer may leave out would go unnoticed here.
        pub fn build(&self, game: &Path, to: &Path) -> Result<Vec<(String, u64)>> {
            let odd = check_game(game, &self.0)?;
            ensure!(odd.is_empty(), "not the supported game version (Xbox 1.0.2.1): {}", odd.join(", "));
            let exe = Exe::load(&game.join("game_scarlett_master.exe"))?;
            patches(&self.0)?.iter().map(|p| {
                let out = text(p, "out")?;
                ensure!(Path::new(out).components().count() == 1 && out.ends_with(".carpatch"), "the .pak file: bad name");
                // Read again before giving up, as in `build_all`: an unstable computer fails at random.
                let once = || build_one(&exe, game, &self.0, p, false, &mut Vec::new());
                let built = once().or_else(|_| once()).or_else(|_| once()).with_context(|| out.to_string())?;
                let file = crate::compact::compact(&built.with_context(|| format!("{out}: nothing to change"))?)?;
                std::fs::write(to.join(out), &file).with_context(|| format!("{out}: cannot write"))?;
                Ok((sha(&file), file.len() as u64))
            }).collect()
        }
    }

    /// The archive a patch changes, inside `top`.
    pub fn changed_archive(exe: &Exe, top: Archive, patch: &Value) -> Result<Archive> {
        descend(exe, top, &nested_of(patch))
    }
    pub fn entry(exe: &Exe, a: &Archive, name: &str) -> Result<Entry> {
        find(exe, a, name).cloned()
    }
    pub fn sha256(bytes: &[u8]) -> String {
        sha(bytes)
    }
    pub fn sha256_file(path: &Path) -> Result<String> {
        sha_file(path).with_context(|| path.display().to_string())
    }
}
