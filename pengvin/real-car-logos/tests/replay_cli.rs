#![cfg(feature = "profile")]

use real_car_logos::trace::{write_trace, TraceRecord};
use sha2::{Digest, Sha256};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

struct Fixture(std::path::PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fixture(name: &str) -> Fixture {
    let root = std::env::temp_dir().join(format!(
        "real-car-logos-replay-cli-{}-{name}",
        std::process::id()
    ));
    let (game, ready) = (root.join("game"), root.join("data/patches"));
    std::fs::create_dir_all(&game).unwrap();
    std::fs::create_dir_all(&ready).unwrap();
    let archive = game.join("sample.rpf");
    std::fs::write(&archive, b"old!").unwrap();

    let mut patch = b"CARPATCH".to_vec();
    for value in [3u32, 0, 1, 0] {
        patch.extend(value.to_le_bytes());
    }
    patch.extend(4u64.to_le_bytes());
    for value in [0u64, 4, 4, 0] {
        patch.extend(value.to_le_bytes());
    }
    patch.extend(Sha256::digest(b"old!"));
    patch.extend(b"NEW!");
    std::fs::write(ready.join("sample.carpatch"), patch).unwrap();

    let metadata = archive.metadata().unwrap();
    let list = serde_json::json!({
        "archives": {"sample.rpf": [metadata.len(), metadata.mtime(), metadata.mtime_nsec()]},
        "patches": [{"out": "sample.carpatch", "archive": "sample.rpf"}],
    });
    std::fs::write(ready.join("list.json"), serde_json::to_vec(&list).unwrap()).unwrap();

    let mut trace = Vec::new();
    write_trace(
        &mut trace,
        &[TraceRecord {
            archive_id: 1,
            archive_size: 4,
            offset: 0,
            compression: 0,
            source_len: 4,
            destination_len: 4,
        }],
    )
    .unwrap();
    std::fs::write(root.join("reads.trace"), trace).unwrap();
    Fixture(root)
}

fn json_for(root: &Path, extra: &[&str]) -> serde_json::Value {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_replay_trace"))
        .arg("--trace")
        .arg(root.join("reads.trace"))
        .arg("--game-dir")
        .arg(root.join("game"))
        .arg("--patch-tree")
        .arg(root.join("data"))
        .args(["--lookup", "linear", "--cache-mib", "0"])
        .args(extra)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn synthetic_cli_replay_prints_finite_measured_json() {
    let fixture = fixture("valid");
    let report = json_for(&fixture.0, &[]);
    assert_eq!(report["bytes"], 4);
    assert_eq!(report["cache_hits"], 0);
    assert_eq!(report["cache_misses"], 0);
    assert!(report["candidates"].as_u64().unwrap() > 0);
    assert!(report["wall_ns"].as_u64().unwrap() > 0);
    assert!(report["cpu_ns"].as_u64().unwrap() > 0);
    for field in report.as_object().unwrap().values() {
        assert!(field.is_u64() && field.as_f64().is_none_or(f64::is_finite));
    }
}

#[test]
fn cli_rejects_invalid_control_options() {
    let fixture = fixture("invalid");
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_replay_trace"))
        .arg("--trace")
        .arg(fixture.0.join("reads.trace"))
        .arg("--game-dir")
        .arg(fixture.0.join("game"))
        .arg("--patch-tree")
        .arg(fixture.0.join("data"))
        .args(["--lookup", "bogus"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(!output.stderr.is_empty());
}
