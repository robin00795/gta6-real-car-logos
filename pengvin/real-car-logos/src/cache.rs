//! The patches that the build script made from the player's game, in the mod's data folder.

use crate::carpatch::Patch;
use crate::list::{self, text, READY};
use crate::reads::Archive;
use anyhow::{ensure, Context, Result};
use serde_json::Value;
use std::collections::btree_map::{BTreeMap, Entry};
use std::fs::File;
use std::path::PathBuf;

pub struct Cache {
    pub game: PathBuf,
    pub data: PathBuf,
}

impl Cache {
    /// The list of the patches in place, if they were made for this game's files.
    pub fn list(&self) -> Result<Value> {
        let list = list::read(&self.data).with_context(|| format!("no patches in {}", self.data.join(READY).display()))?;
        ensure!(list::fits_game(&list, &self.game), "the game's files changed since the patches were made");
        Ok(list)
    }

    /// Opens the patches by archive. `refuse` says why a patch may not be used, if so.
    pub fn open(&self, list: &Value, refuse: impl Fn(&Patch) -> Option<String>, log: impl Fn(&str)) -> Result<Vec<Archive>> {
        let mut patches: Vec<(&str, &str)> = list["patches"]
            .as_array()
            .context("\"patches\" missing")?
            .iter()
            .map(|p| Ok((text(p, "out")?, text(p, "archive")?)))
            .collect::<Result<_>>()?;
        patches.sort_unstable(); // the order in which Windows lists them
        let mut archives: BTreeMap<&str, Archive> = BTreeMap::new();
        for (out, name) in patches {
            let patch = Patch::open(&self.data.join(READY).join(out)).map_err(anyhow::Error::msg)?;
            if let Some(why) = refuse(&patch) {
                log(&format!("{out}: {why}, the original stays"));
                continue;
            }
            let archive = match archives.entry(name) {
                Entry::Occupied(known) => known.into_mut(),
                Entry::Vacant(new) => {
                    let file = File::open(self.game.join(name)).with_context(|| name.to_owned())?;
                    new.insert(Archive {
                        archive_id: 0,
                        size: file.metadata()?.len(),
                        file,
                        patches: Vec::new(),
                    })
                }
            };
            ensure!(archive.size == patch.archive_size, "{out}: made for another {name}");
            match archive.patches.iter().find(|p| p.conflicts(&patch)) {
                Some(other) => log(&format!("{out}: replaces the same data as {}, ignored", other.name)),
                None => archive.patches.push(patch),
            }
        }
        Ok(archives
            .into_values()
            .enumerate()
            .map(|(i, mut archive)| {
                archive.archive_id = i as u64 + 1;
                archive
            })
            .collect())
    }
}
