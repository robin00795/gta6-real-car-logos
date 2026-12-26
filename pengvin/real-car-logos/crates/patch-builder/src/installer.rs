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

        /// Checks the game's version, then writes every patch into the folder `to`.
        pub fn build(&self, game: &Path, to: &Path) -> Result<()> {
            check_game(game, &self.0)?;
            build_all(game, &self.0, to)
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
