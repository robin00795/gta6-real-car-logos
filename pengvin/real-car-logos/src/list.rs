//! `list.json`, next to the patches: what they were built from, with each output's native format,
//! actual size and SHA-256. Written by `crates/patch-builder`, which uses this same file, and read by the mod.

use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// The folder of the patches, in the mod's data folder.
pub const READY: &str = "patches";
pub const LIST: &str = "list.json";

/// Size and last change of a file: what tells that it is still the same.
pub fn stamp(path: &Path) -> Result<Value> {
    let m = fs::metadata(path).with_context(|| path.display().to_string())?;
    Ok(json!([m.len(), m.mtime(), m.mtime_nsec()]))
}

pub fn text<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v[key].as_str().with_context(|| format!("\"{key}\" missing"))
}

/// What the patches in the data folder were built from, unless there are none.
pub fn read(data: &Path) -> Option<Value> {
    serde_json::from_slice(&fs::read(data.join(READY).join(LIST)).ok()?).ok()
}

/// Whether the game's archives are still those the patches were built from.
pub fn fits_game(list: &Value, game: &Path) -> bool {
    list["archives"].as_object().is_some_and(|archives| {
        archives.iter().all(|(name, was)| stamp(&game.join(name)).is_ok_and(|now| now == *was))
    })
}
