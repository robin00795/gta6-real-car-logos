//! Makes the patches (3 GB) from the player's own game, into the mod's data folder: the mod itself only
//! reads them. In release builds only, so that `cargo test` needs no game.
//!
//!   REAL_CAR_LOGOS_GAME  the game's folder (default: `game` in PengVIn's config.toml)
//!   REAL_CAR_LOGOS_DATA  where to put the patches (default: the mod's data folder in the mods folder)
//!   REAL_CAR_LOGOS_PAK   logos.pak (default: next to mod.toml, in the data folder, or the release's)

use anyhow::{ensure, Context, Result};
use patch_builder::{list, sha256_file, Builder};
use std::env::var_os;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const PACK: &str = "logos.pak";
/// The release that holds `logos.pak`. A new release needs all four changed.
const ZIP_URL: &str =
    "https://github.com/robin00795/gta6-real-car-logos/releases/download/v1.9/Vrais-Logos-Voitures-1.9.zip";
const ZIP_SHA: &str = "c7db05d9ad3d111928397b310de7b6101ffd0bba53e35da6434eeb014bafce2b";
const PACK_IN_ZIP: &str = "Vrais-Logos-Voitures-1.9/logos.pak";
const PACK_SHA: &str = "ed90790015a88599dcfdf2f00ce17155f6c4e263400095f63af7065eb16a2c07";

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    if var_os("PROFILE").is_some_and(|p| p == "release") {
        if let Err(why) = make_patches() {
            // In one line and last: PengVIn's Mod Browser shows the last line that starts with "error".
            eprintln!("error: {}", format!("{why:#}").replace('\n', " "));
            std::process::exit(1);
        }
    }
}

fn make_patches() -> Result<()> {
    for name in ["REAL_CAR_LOGOS_GAME", "REAL_CAR_LOGOS_DATA", "REAL_CAR_LOGOS_PAK", "XDG_CONFIG_HOME", "XDG_DATA_HOME"] {
        println!("cargo::rerun-if-env-changed={name}");
    }
    let config_file = pengvin("XDG_CONFIG_HOME", ".config").join("config.toml");
    let config = Config::read(&config_file)?;
    let game = setting("REAL_CAR_LOGOS_GAME").or_else(|| config.place(&["game"])).with_context(|| {
        format!("the game's folder is not known: choose it in PengVIn (`game` in {}) or set REAL_CAR_LOGOS_GAME", config_file.display())
    })?;
    ensure!(game.join("game_scarlett_master.exe").is_file(), "{} is not the game's folder: it has no game_scarlett_master.exe", game.display());
    let data = setting("REAL_CAR_LOGOS_DATA").unwrap_or_else(|| {
        let mods = config.place(&["title", "mods"]).unwrap_or_else(|| pengvin("XDG_DATA_HOME", ".local/share").join("mods"));
        mods.join(".pengvin/data/real-car-logos")
    });

    let given = match setting("REAL_CAR_LOGOS_PAK") {
        Some(pack) => {
            ensure!(pack.is_file(), "{} (REAL_CAR_LOGOS_PAK) is not there", pack.display());
            Some(pack)
        }
        None => {
            let here = PathBuf::from(var_os("CARGO_MANIFEST_DIR").context("CARGO_MANIFEST_DIR")?);
            [here, data.clone()].map(|dir| dir.join(PACK)).into_iter().find(|p| p.is_file())
        }
    };
    let pack_sha = match &given {
        Some(pack) => sha256_file(pack)?,
        None => PACK_SHA.into(),
    };

    let builder = Builder { game, data };
    if !builder.up_to_date(&pack_sha) {
        match &given {
            Some(pack) => builder.build(pack)?,
            None => {
                let pack = download()?;
                builder.build(&pack)?;
                let _ = fs::remove_file(pack); // 330 MB, not needed until the patches must be made again
            }
        }
    }

    rerun_if_changed(&builder.data.join(list::READY).join(list::LIST));
    if config_file.exists() {
        rerun_if_changed(&config_file);
    }
    if let Some(pack) = &given {
        rerun_if_changed(pack);
    }
    let list = list::read(&builder.data).context("the patches are gone")?;
    for archive in list["archives"].as_object().into_iter().flatten() {
        rerun_if_changed(&builder.game.join(archive.0));
    }
    Ok(())
}

fn rerun_if_changed(path: &Path) {
    println!("cargo::rerun-if-changed={}", path.display());
}

/// A path given by an environment variable.
fn setting(name: &str) -> Option<PathBuf> {
    var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn home() -> PathBuf {
    setting("HOME").unwrap_or_else(|| "/".into())
}

/// One of PengVIn's own folders, as PengVIn finds it.
fn pengvin(variable: &str, fallback: &str) -> PathBuf {
    setting(variable).filter(|base| base.is_absolute()).unwrap_or_else(|| home().join(fallback)).join("PengVIn")
}

/// PengVIn's config.toml.
struct Config(toml::Table);

impl Config {
    /// Empty when there is no file.
    fn read(file: &Path) -> Result<Config> {
        if !file.exists() {
            return Ok(Config(toml::Table::new()));
        }
        let text = fs::read_to_string(file).with_context(|| file.display().to_string())?;
        Ok(Config(text.parse().with_context(|| file.display().to_string())?))
    }

    /// The path at `keys`, where `~` is the home folder.
    fn place(&self, keys: &[&str]) -> Option<PathBuf> {
        let (last, tables) = keys.split_last()?;
        let mut at = &self.0;
        for key in tables {
            at = at.get(*key)?.as_table()?;
        }
        let path = Path::new(at.get(*last)?.as_str()?);
        Some(path.strip_prefix("~").map_or_else(|_| path.to_owned(), |rest| home().join(rest)))
    }
}

/// `logos.pak` from the release, in cargo's folder for this script.
fn download() -> Result<PathBuf> {
    let out = PathBuf::from(var_os("OUT_DIR").context("OUT_DIR")?);
    let (zip, pack) = (out.join("release.zip"), out.join(PACK));
    if pack.is_file() && sha256_file(&pack)? == PACK_SHA {
        return Ok(pack);
    }
    let by_hand = format!("{PACK} could not be fetched (by hand: unzip {ZIP_URL} and set REAL_CAR_LOGOS_PAK to the {PACK} inside)");
    run(Command::new("curl").args(["-fsSL", "--retry", "3", "-o"]).arg(&zip).arg(ZIP_URL)).with_context(|| by_hand.clone())?;
    let sha = sha256_file(&zip)?;
    ensure!(sha == ZIP_SHA, "{ZIP_URL} is not the expected file: its SHA-256 is {sha}, not {ZIP_SHA}");
    let to = File::create(&pack).with_context(|| pack.display().to_string())?;
    run(Command::new("unzip").arg("-p").arg(&zip).arg(PACK_IN_ZIP).stdout(to)).with_context(|| by_hand)?;
    let _ = fs::remove_file(&zip);
    ensure!(sha256_file(&pack)? == PACK_SHA, "{PACK} did not come out of the release zip whole");
    Ok(pack)
}

fn run(command: &mut Command) -> Result<()> {
    let name = command.get_program().to_string_lossy().into_owned();
    let output = command
        .stderr(Stdio::piped())
        .spawn()
        .and_then(|child| child.wait_with_output())
        .with_context(|| format!("{name} could not be run: install it"))?;
    ensure!(output.status.success(), "{name} failed: {}", String::from_utf8_lossy(&output.stderr).trim());
    Ok(())
}
