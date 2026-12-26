//! Replay an opt-in RCLTRACE against an unchanged original and an explicit V2 or V3 patch tree.
//! This is non-production diagnostics; no game process is launched and no game file is written.

use real_car_logos::trace::{replay_trace, LookupMode, ReplayOptions};
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "Usage: replay_trace --trace FILE --game-dir DIR --patch-tree DIR [--lookup linear|indexed] [--cache-mib N]\n\
Use V2 + --lookup linear + --cache-mib 0 for the original exhaustive baseline.\n\
Only JSON ReplayReport fields are printed to stdout.";

fn main() -> ExitCode {
    match run() {
        Ok(Some(json)) => {
            println!("{json}");
            ExitCode::SUCCESS
        }
        Ok(None) => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Err(why) => {
            eprintln!("replay_trace: {why}\n{USAGE}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<Option<String>, String> {
    let mut args = std::env::args_os();
    let _program = args.next();
    let mut trace = None;
    let mut game = None;
    let mut patch_tree = None;
    let mut options = ReplayOptions::default();
    while let Some(flag) = args.next() {
        if flag == "--help" || flag == "-h" {
            return Ok(None);
        }
        let value = args
            .next()
            .ok_or_else(|| format!("{} needs a value", flag.to_string_lossy()))?;
        match flag.to_str() {
            Some("--trace") => set_once(&mut trace, PathBuf::from(value), "trace")?,
            Some("--game-dir") => set_once(&mut game, PathBuf::from(value), "game-dir")?,
            Some("--patch-tree") => set_once(&mut patch_tree, PathBuf::from(value), "patch-tree")?,
            Some("--lookup") => {
                options.lookup = match value.to_str() {
                    Some("linear") => LookupMode::Linear,
                    Some("indexed") => LookupMode::Indexed,
                    _ => return Err("--lookup must be linear or indexed".into()),
                };
            }
            Some("--cache-mib") => {
                let text = value.to_str().ok_or("--cache-mib must be an integer")?;
                let mib = text
                    .parse::<usize>()
                    .map_err(|_| "--cache-mib must be a nonnegative integer")?;
                options.cache_payload_bytes = mib
                    .checked_mul(1024 * 1024)
                    .ok_or("--cache-mib overflows this host")?;
            }
            _ => return Err(format!("unknown option {}", flag.to_string_lossy())),
        }
    }
    let (trace, game, patch_tree) = (
        trace.ok_or("--trace is required")?,
        game.ok_or("--game-dir is required")?,
        patch_tree.ok_or("--patch-tree is required")?,
    );
    let report = replay_trace(&trace, &game, &patch_tree, options)?;
    serde_json::to_string(&report.to_json())
        .map(Some)
        .map_err(|e| e.to_string())
}

fn set_once(slot: &mut Option<PathBuf>, value: PathBuf, name: &str) -> Result<(), String> {
    if slot.replace(value).is_some() {
        return Err(format!("--{name} was given more than once"));
    }
    Ok(())
}
