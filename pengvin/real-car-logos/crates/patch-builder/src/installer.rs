//! The code of the Windows installer that builds the patches, used as it is (see build.rs).

pub use windows::{changed_archive, entry, sha256, sha256_file, Differences, NativePatchFormat};

#[allow(dead_code, unexpected_cfgs, clippy::all)]
mod windows {
    include!(concat!(env!("OUT_DIR"), "/installer.rs"));

    /// The native patch representation to build.
    pub enum NativePatchFormat {
        V2,
        V3,
    }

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

        /// Checks the game's version, then writes every v2 patch into the folder `to`.
        pub fn build(&self, game: &Path, to: &Path) -> Result<()> {
            check_game(game, &self.0)?;
            build_all(game, &self.0, to)
        }

        /// Checks the game's version, then writes every patch in the requested format into `to`.
        pub fn build_with_format(
            &self,
            game: &Path,
            to: &Path,
            format: NativePatchFormat,
        ) -> Result<()> {
            check_game(game, &self.0)?;
            let format = match format {
                NativePatchFormat::V2 => PatchFormat::V2,
                NativePatchFormat::V3 => PatchFormat::V3,
            };
            build_all_with_format(game, &self.0, to, format)
        }

        /// Builds V3 while checking space before each native output is written.
        pub fn build_v3_checked<F>(&self, game: &Path, to: &Path, before_write: F) -> Result<()>
        where
            F: FnMut(u64, u64, &str) -> Result<()>,
        {
            check_game(game, &self.0)?;
            build_all_with_format_checked(game, &self.0, to, PatchFormat::V3, before_write)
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

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::fs;

        fn u32_at(bytes: &[u8], at: usize) -> u32 {
            u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
        }

        fn u64_at(bytes: &[u8], at: usize) -> u64 {
            u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
        }

        fn raw_fixture(name: &str) -> (PathBuf, PathBuf) {
            let dir = std::env::temp_dir().join(format!(
                "real-car-logos-writer-{}-{name}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).unwrap();
            let archive = dir.join("pictures.rpf");
            fs::write(&archive, b"0123456789abcdef").unwrap();
            (dir, archive)
        }

        fn ordinary_patch(format: PatchFormat) -> Vec<u8> {
            let mut patch = carpatch_header(4096, 1, 1, format);
            append_carpatch_part(
                &mut patch,
                1024,
                b"original",
                b"replacement",
                &[1024, 2048],
                format,
            );
            patch
        }

        #[test]
        fn raw_pictures_v3_hash_originals_and_store_only_replacements() {
            let (dir, archive) = raw_fixture("raw-v3");
            let places = [(2, 3), (9, 2)];
            let mixed = [1, 1, 1, 2, 2];
            let patch =
                raw_carpatch_with_format(&archive, &places, &mixed, PatchFormat::V3).unwrap();

            assert_eq!(&patch[..8], b"CARPATCH");
            assert_eq!(u32_at(&patch, 8), 3);
            assert_eq!(u32_at(&patch, 12), 0);
            assert_eq!(u32_at(&patch, 16), 2);
            assert_eq!(u32_at(&patch, 20), 0);
            assert_eq!(u64_at(&patch, 24), 16);

            let mut at = 32;
            for (offset, old, new) in [(2, &b"234"[..], &b"325"[..]), (9, &b"9a"[..], &b";c"[..])] {
                assert_eq!(u64_at(&patch, at), offset);
                assert_eq!(u64_at(&patch, at + 8), old.len() as u64);
                assert_eq!(u64_at(&patch, at + 16), new.len() as u64);
                assert_eq!(u64_at(&patch, at + 24), 0);
                at += 32;
                assert_eq!(&patch[at..at + 32], Sha256::digest(old).as_slice());
                at += 32;
                assert_eq!(&patch[at..at + new.len()], new);
                assert_ne!(&patch[at..at + new.len()], old);
                at += new.len();
            }
            assert_eq!(
                at,
                patch.len(),
                "no original payloads or trailing bytes follow the replacements"
            );
            fs::remove_dir_all(dir).unwrap();
        }

        #[test]
        fn ordinary_parts_v3_hash_originals_and_store_only_replacements() {
            let patch = ordinary_patch(PatchFormat::V3);
            let (old, new) = (&b"original"[..], &b"replacement"[..]);

            assert_eq!(&patch[..8], b"CARPATCH");
            assert_eq!(u32_at(&patch, 8), 3);
            assert_eq!(u32_at(&patch, 12), 1);
            assert_eq!(u32_at(&patch, 16), 1);
            assert_eq!(u64_at(&patch, 24), 4096);
            assert_eq!(u64_at(&patch, 32), 1024);
            assert_eq!(u64_at(&patch, 40), old.len() as u64);
            assert_eq!(u64_at(&patch, 48), new.len() as u64);
            assert_eq!(u32_at(&patch, 56), 2);
            assert_eq!(u32_at(&patch, 60), 0);
            assert_eq!(u64_at(&patch, 64), 1024);
            assert_eq!(u64_at(&patch, 72), 2048);
            assert_eq!(&patch[80..112], Sha256::digest(old).as_slice());
            assert_eq!(&patch[112..], new);
            assert_eq!(
                patch.len(),
                112 + new.len(),
                "the original payload is absent"
            );
        }

        #[test]
        fn ordinary_parts_v2_store_original_then_replacement() {
            let patch = ordinary_patch(PatchFormat::V2);

            assert_eq!(u32_at(&patch, 8), 2);
            assert_eq!(&patch[80..88], b"original");
            assert_eq!(&patch[88..], b"replacement");
        }

        #[test]
        fn raw_picture_v2_bytes_are_unchanged() {
            let (dir, archive) = raw_fixture("raw-v2");
            let patch = raw_carpatch(&archive, &[(2, 3), (9, 2)], &[1, 1, 1, 2, 2]).unwrap();

            let mut expected = b"CARPATCH".to_vec();
            for value in [2u32, 0, 2, 0] {
                expected.extend_from_slice(&value.to_le_bytes());
            }
            expected.extend_from_slice(&16u64.to_le_bytes());
            for (offset, old, new) in [(2, &b"234"[..], &b"325"[..]), (9, &b"9a"[..], &b";c"[..])] {
                for value in [offset, old.len() as u64, new.len() as u64, 0] {
                    expected.extend_from_slice(&value.to_le_bytes());
                }
                expected.extend_from_slice(old);
                expected.extend_from_slice(new);
            }
            assert_eq!(patch, expected);
            fs::remove_dir_all(dir).unwrap();
        }
    }
}
