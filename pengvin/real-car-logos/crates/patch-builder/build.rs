//! Copies the Windows installer's source without its `//!` lines, which `include!` does not accept.

use std::path::Path;

const INSTALLER: &str = "../../../../src/installer/src/main.rs";

fn main() {
    println!("cargo:rerun-if-changed={INSTALLER}");
    let source = std::fs::read_to_string(INSTALLER).expect(INSTALLER);
    let kept: String = source.lines().filter(|l| !l.starts_with("//!")).flat_map(|l| [l, "\n"]).collect();
    let out = std::env::var_os("OUT_DIR").expect("OUT_DIR");
    std::fs::write(Path::new(&out).join("installer.rs"), kept).expect("installer.rs");
}
