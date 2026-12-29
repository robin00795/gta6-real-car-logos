//! Copies the Windows installer's source in one file, without its `//!` lines, which `include!` does not accept.

use std::path::Path;

const INSTALLER: &str = "../../../../src/installer/src/main.rs";
const PRODUCT: &str = "../../../../src/installer/src/product.rs";

fn main() {
    let product = format!("mod product {{\n{}}}\n", source(PRODUCT));
    let mut found = 0;
    let mut kept = String::new();
    for line in source(INSTALLER).split_inclusive('\n') {
        if line.starts_with("mod product;") {
            found += 1;
            kept.push_str(&product);
        } else {
            kept.push_str(line);
        }
    }
    assert_eq!(found, 1, "{INSTALLER}: one line \"mod product;\" expected");
    let out = std::env::var_os("OUT_DIR").expect("OUT_DIR");
    std::fs::write(Path::new(&out).join("installer.rs"), kept).expect("installer.rs");
}

/// A file without its `//!` lines.
fn source(path: &str) -> String {
    println!("cargo:rerun-if-changed={path}");
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    text.lines().filter(|l| !l.starts_with("//!")).flat_map(|l| [l, "\n"]).collect()
}
