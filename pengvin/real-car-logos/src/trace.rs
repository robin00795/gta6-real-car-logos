//! Opt-in deterministic read traces and replay reports.
//!
//! The binary format is little endian. A 16-byte header (`RCLTRACE`, version 1, record size 48) is
//! followed by fixed-size records. `archive_id` and `archive_size` together identify the captured
//! archive generation; replay also validates the original bytes against the selected patches.

pub use crate::reads::LookupMode;
use crate::{cache::Cache, decode_cache::DecodeCache, reads::Reads};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::time::Instant;

const MAGIC: &[u8; 8] = b"RCLTRACE";
const VERSION: u32 = 1;
const HEADER_LEN: usize = 16;
const RECORD_LEN: usize = 48;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TraceRecord {
    pub archive_id: u64,
    pub archive_size: u64,
    pub offset: u64,
    pub compression: u32,
    pub source_len: u64,
    pub destination_len: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReplayOptions {
    pub lookup: LookupMode,
    pub cache_payload_bytes: usize,
}

impl Default for ReplayOptions {
    fn default() -> Self {
        Self {
            lookup: LookupMode::Indexed,
            cache_payload_bytes: 128 * 1024 * 1024,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReplayReport {
    pub wall_ns: u64,
    pub cpu_ns: u64,
    pub decode_ns: u64,
    pub bytes: u64,
    pub cache_hits: u64,
    pub cache_misses: u64,
    pub candidates: u64,
    pub minor_faults: u64,
    pub major_faults: u64,
}

impl ReplayReport {
    pub fn to_json(self) -> Value {
        json!({
            "wall_ns": self.wall_ns,
            "cpu_ns": self.cpu_ns,
            "decode_ns": self.decode_ns,
            "bytes": self.bytes,
            "cache_hits": self.cache_hits,
            "cache_misses": self.cache_misses,
            "candidates": self.candidates,
            "minor_faults": self.minor_faults,
            "major_faults": self.major_faults,
        })
    }
}

pub(crate) struct TraceCapture {
    file: File,
}

impl TraceCapture {
    pub(crate) fn create(path: &Path) -> Result<Self, String> {
        let mut file = File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
        write_header(&mut file)?;
        Ok(Self { file })
    }

    pub(crate) fn append(&mut self, record: TraceRecord) -> Result<(), String> {
        write_record(&mut self.file, record)
    }
}

pub fn write_trace(mut out: impl Write, records: &[TraceRecord]) -> Result<(), String> {
    write_header(&mut out)?;
    for &record in records {
        write_record(&mut out, record)?;
    }
    Ok(())
}

fn write_header(out: &mut impl Write) -> Result<(), String> {
    out.write_all(MAGIC).map_err(|e| e.to_string())?;
    out.write_all(&VERSION.to_le_bytes())
        .map_err(|e| e.to_string())?;
    out.write_all(&(RECORD_LEN as u32).to_le_bytes())
        .map_err(|e| e.to_string())
}

fn write_record(out: &mut impl Write, record: TraceRecord) -> Result<(), String> {
    if record.archive_id == 0 {
        return Err("archive ID zero is not a valid trace identity".into());
    }
    for value in [
        record.archive_id,
        record.archive_size,
        record.offset,
        record.source_len,
        record.destination_len,
    ] {
        out.write_all(&value.to_le_bytes())
            .map_err(|e| e.to_string())?;
    }
    out.write_all(&record.compression.to_le_bytes())
        .map_err(|e| e.to_string())?;
    out.write_all(&0u32.to_le_bytes())
        .map_err(|e| e.to_string())
}

pub fn read_trace(bytes: &[u8]) -> Result<Vec<TraceRecord>, String> {
    if bytes.len() < HEADER_LEN || bytes.get(..8) != Some(MAGIC) {
        return Err("not a complete RCLTRACE header".into());
    }
    let version = u32_at(bytes, 8)?;
    let record_len = u32_at(bytes, 12)? as usize;
    if version != VERSION || record_len != RECORD_LEN {
        return Err(format!(
            "unsupported trace version {version} or record size {record_len}"
        ));
    }
    let payload = &bytes[HEADER_LEN..];
    if payload.len() % RECORD_LEN != 0 {
        return Err("trace ends in a partial record".into());
    }
    let mut records = Vec::with_capacity(payload.len() / RECORD_LEN);
    for (index, _) in payload.chunks_exact(RECORD_LEN).enumerate() {
        let offset = HEADER_LEN + index * RECORD_LEN;
        let record = TraceRecord {
            archive_id: u64_at(bytes, offset)?,
            archive_size: u64_at(bytes, offset + 8)?,
            offset: u64_at(bytes, offset + 16)?,
            source_len: u64_at(bytes, offset + 24)?,
            destination_len: u64_at(bytes, offset + 32)?,
            compression: u32_at(bytes, offset + 40)?,
        };
        if record.archive_id == 0 || u32_at(bytes, offset + 44)? != 0 {
            return Err(format!("invalid trace record {}", index + 1));
        }
        records.push(record);
    }
    Ok(records)
}

pub fn replay_trace(
    trace: &Path,
    game: &Path,
    patch_tree: &Path,
    options: ReplayOptions,
) -> Result<ReplayReport, String> {
    replay_trace_inner(trace, game, patch_tree, options, |_| {})
}

fn replay_trace_inner(
    trace: &Path,
    game: &Path,
    patch_tree: &Path,
    options: ReplayOptions,
    mut output: impl FnMut(&[u8]),
) -> Result<ReplayReport, String> {
    let bytes = std::fs::read(trace).map_err(|e| format!("{}: {e}", trace.display()))?;
    let records = read_trace(&bytes)?;
    let cache = Cache {
        game: game.to_owned(),
        data: patch_tree.to_owned(),
    };
    let list = cache
        .list()
        .map_err(|e| format!("patch/game identity mismatch: {e:#}"))?;
    let archives = cache
        .open(&list, |_| None, |_| {})
        .map_err(|e| format!("cannot open replay patches: {e:#}"))?;
    let reads = Reads::new_profile(
        archives,
        DecodeCache::new(options.cache_payload_bytes, 32),
        options.lookup,
    );

    let mut validated = HashSet::new();
    for record in &records {
        let archive = reads.archive(record.archive_id).ok_or_else(|| {
            format!(
                "trace archive ID {} is not in this patch tree",
                record.archive_id
            )
        })?;
        if archive.size != record.archive_size {
            return Err(format!(
                "trace archive ID {} has size {}, patch tree has {}",
                record.archive_id, record.archive_size, archive.size
            ));
        }
        if record
            .offset
            .checked_add(record.source_len)
            .is_none_or(|end| end > archive.size)
        {
            return Err(format!(
                "trace read range exceeds archive ID {}",
                record.archive_id
            ));
        }
        usize::try_from(record.source_len)
            .map_err(|_| "trace source length does not fit this host")?;
        usize::try_from(record.destination_len)
            .map_err(|_| "trace destination length does not fit this host")?;
        if record.compression == pengvin_mod::events::COMPRESSION_NONE
            && record.source_len > record.destination_len
        {
            return Err("plain trace source is larger than its destination".into());
        }
        if validated.insert(record.archive_id)
            && !archive
                .original_fits()
                .map_err(|e| format!("archive {} cannot be validated: {e}", record.archive_id))?
        {
            return Err(format!(
                "archive {} does not contain the original bytes expected by the patches",
                record.archive_id
            ));
        }
    }

    let before = ProcessMeasurement::now()?;
    let wall = Instant::now();
    for record in records {
        let out = reads.replay_record(record)?;
        output(&out);
    }
    let wall_ns = nanos(wall.elapsed());
    let after = ProcessMeasurement::now()?;
    let metrics = reads.metrics.snapshot();
    let cache = reads.cache.profile_stats();
    Ok(ReplayReport {
        wall_ns,
        cpu_ns: after
            .cpu_ns
            .checked_sub(before.cpu_ns)
            .ok_or("process CPU clock went backwards")?,
        decode_ns: metrics.decode_ns,
        bytes: metrics.bytes,
        cache_hits: cache.hits,
        cache_misses: cache.misses,
        candidates: metrics.candidates,
        minor_faults: after
            .minor_faults
            .checked_sub(before.minor_faults)
            .ok_or("minor fault counter went backwards")?,
        major_faults: after
            .major_faults
            .checked_sub(before.major_faults)
            .ok_or("major fault counter went backwards")?,
    })
}

struct ProcessMeasurement {
    cpu_ns: u64,
    minor_faults: u64,
    major_faults: u64,
}

impl ProcessMeasurement {
    fn now() -> Result<Self, String> {
        let mut time = std::mem::MaybeUninit::<libc::timespec>::uninit();
        // SAFETY: `time` points to writable storage and CLOCK_PROCESS_CPUTIME_ID needs no other argument.
        if unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, time.as_mut_ptr()) } != 0 {
            return Err(format!(
                "process CPU clock failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        // SAFETY: the successful call initialized `time`.
        let time = unsafe { time.assume_init() };
        let seconds = u64::try_from(time.tv_sec).map_err(|_| "negative process CPU time")?;
        let nanos = u64::try_from(time.tv_nsec).map_err(|_| "negative process CPU nanoseconds")?;
        let cpu_ns = seconds
            .checked_mul(1_000_000_000)
            .and_then(|s| s.checked_add(nanos))
            .ok_or("process CPU time overflow")?;

        let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
        // SAFETY: `usage` points to writable storage for RUSAGE_SELF.
        if unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) } != 0 {
            return Err(format!(
                "getrusage failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        // SAFETY: the successful call initialized `usage`.
        let usage = unsafe { usage.assume_init() };
        Ok(Self {
            cpu_ns,
            minor_faults: u64::try_from(usage.ru_minflt)
                .map_err(|_| "negative minor fault count")?,
            major_faults: u64::try_from(usage.ru_majflt)
                .map_err(|_| "negative major fault count")?,
        })
    }
}

fn nanos(duration: std::time::Duration) -> u64 {
    duration.as_nanos().min(u64::MAX as u128) as u64
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32, String> {
    let raw = bytes
        .get(at..at.checked_add(4).ok_or("trace offset overflow")?)
        .ok_or("truncated u32")?;
    Ok(u32::from_le_bytes(
        raw.try_into().map_err(|_| "invalid u32")?,
    ))
}

fn u64_at(bytes: &[u8], at: usize) -> Result<u64, String> {
    let raw = bytes
        .get(at..at.checked_add(8).ok_or("trace offset overflow")?)
        .ok_or("truncated u64")?;
    Ok(u64::from_le_bytes(
        raw.try_into().map_err(|_| "invalid u64")?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(offset: u64) -> TraceRecord {
        TraceRecord {
            archive_id: 7,
            archive_size: 4096,
            offset,
            compression: 1,
            source_len: 100,
            destination_len: 512,
        }
    }

    #[test]
    fn binary_trace_round_trip_preserves_every_record_field() {
        let expected = vec![
            record(32),
            TraceRecord {
                compression: 0,
                source_len: 8,
                destination_len: 16,
                ..record(64)
            },
        ];
        let mut encoded = Vec::new();
        write_trace(&mut encoded, &expected).unwrap();
        assert_eq!(read_trace(&encoded).unwrap(), expected);
    }

    #[test]
    fn malformed_traces_are_rejected() {
        let mut valid = Vec::new();
        write_trace(&mut valid, &[record(32)]).unwrap();
        for end in 0..valid.len() {
            if end == HEADER_LEN {
                assert_eq!(read_trace(&valid[..end]).unwrap(), Vec::new());
            } else {
                assert!(
                    read_trace(&valid[..end]).is_err(),
                    "truncated trace of {end} bytes was accepted"
                );
            }
        }
        assert!(
            read_trace(&[&valid[..], b"x"].concat()).is_err(),
            "trailing bytes"
        );

        let mut wrong_magic = valid.clone();
        wrong_magic[0] ^= 1;
        assert!(read_trace(&wrong_magic).is_err());
        let mut wrong_version = valid.clone();
        wrong_version[8..12].copy_from_slice(&2u32.to_le_bytes());
        assert!(read_trace(&wrong_version).is_err());

        let mut wrong_identity = valid.clone();
        const HEADER_LEN: usize = 16;
        wrong_identity[HEADER_LEN..HEADER_LEN + 8].copy_from_slice(&0u64.to_le_bytes());
        assert!(read_trace(&wrong_identity).is_err());
        let mut reserved = valid;
        reserved[HEADER_LEN + 44..HEADER_LEN + 48].copy_from_slice(&1u32.to_le_bytes());
        assert!(read_trace(&reserved).is_err());
    }

    struct Fixture {
        root: std::path::PathBuf,
        game: std::path::PathBuf,
        v2: std::path::PathBuf,
        v3: std::path::PathBuf,
        decoded: Vec<u8>,
        records: Vec<TraceRecord>,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            use crate::carpatch::tests::{file, v3_file, Raw};
            use flate2::{write::ZlibEncoder, Compression};
            use std::io::Write;

            let root = std::env::temp_dir().join(format!(
                "real-car-logos-trace-{}-{name}",
                std::process::id()
            ));
            let (game, v2, v3) = (root.join("game"), root.join("v2"), root.join("v3"));
            std::fs::create_dir_all(&game).unwrap();
            let decoded: Vec<u8> = (0..512).map(|i| (i % 23) as u8).collect();
            let zlib = |bytes: &[u8]| {
                let mut z = ZlibEncoder::new(Vec::new(), Compression::best());
                z.write_all(bytes).unwrap();
                let mut stored = z.finish().unwrap();
                stored.resize(100, 0);
                stored
            };
            let (old_stored, new_stored) = (zlib(&[1; 512]), zlib(&decoded));
            let original = [b"old!" as &[u8], &[2; 28], &old_stored].concat();
            let archive_path = game.join("sample.rpf");
            std::fs::write(&archive_path, &original).unwrap();
            let parts: Vec<Raw> = vec![
                (0, b"old!", b"NEW!", &[]),
                (32, &old_stored, &new_stored, &[]),
            ];
            for (data, patch_bytes) in [
                (&v2, file(0, original.len() as u64, &parts)),
                (&v3, v3_file(0, original.len() as u64, &parts)),
            ] {
                let ready = data.join("patches");
                std::fs::create_dir_all(&ready).unwrap();
                std::fs::write(ready.join("sample.carpatch"), patch_bytes).unwrap();
                let list = serde_json::json!({
                    "archives": {"sample.rpf": crate::list::stamp(&archive_path).unwrap()},
                    "patches": [{"out": "sample.carpatch", "archive": "sample.rpf"}],
                });
                std::fs::write(ready.join("list.json"), serde_json::to_vec(&list).unwrap())
                    .unwrap();
            }
            let record = |offset, compression, source_len, destination_len| TraceRecord {
                archive_id: 1,
                archive_size: original.len() as u64,
                offset,
                compression,
                source_len,
                destination_len,
            };
            Self {
                root,
                game,
                v2,
                v3,
                decoded,
                records: vec![
                    record(0, 0, 4, 4),
                    record(32, 1, 100, 512),
                    record(32, 1, 100, 512),
                ],
            }
        }

        fn trace_bytes(&self) -> Vec<u8> {
            let mut bytes = Vec::new();
            write_trace(&mut bytes, &self.records).unwrap();
            bytes
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn v2_linear_cache_off_and_v3_indexed_replay_identical_outputs() {
        let fixture = Fixture::new("comparison");
        let trace_path = fixture.root.join("reads.trace");
        std::fs::write(&trace_path, fixture.trace_bytes()).unwrap();
        let mut baseline_outputs = Vec::new();
        let baseline = replay_trace_inner(
            &trace_path,
            &fixture.game,
            &fixture.v2,
            ReplayOptions {
                lookup: LookupMode::Linear,
                cache_payload_bytes: 0,
            },
            |out| baseline_outputs.push(out.to_vec()),
        )
        .unwrap();
        let expected = [
            b"NEW!".to_vec(),
            fixture.decoded.clone(),
            fixture.decoded.clone(),
        ];
        assert_eq!(baseline_outputs, expected);
        assert_eq!(
            (baseline.cache_hits, baseline.cache_misses),
            (0, 0),
            "baseline must bypass the cache"
        );
        assert_eq!(baseline.bytes, 1028);
        assert!(baseline.wall_ns > 0 && baseline.cpu_ns > 0 && baseline.decode_ns > 0);

        let mut indexed_outputs = Vec::new();
        let indexed = replay_trace_inner(
            &trace_path,
            &fixture.game,
            &fixture.v3,
            ReplayOptions {
                lookup: LookupMode::Indexed,
                cache_payload_bytes: 1024 * 1024,
            },
            |out| indexed_outputs.push(out.to_vec()),
        )
        .unwrap();
        assert_eq!(indexed_outputs, baseline_outputs);
        assert_eq!(indexed.bytes, baseline.bytes);
        assert_eq!((indexed.cache_hits, indexed.cache_misses), (1, 1));
        assert!(
            indexed.candidates < baseline.candidates,
            "the baseline did not exhaustively scan candidates"
        );

        let (mut uncached_outputs, mut uncached_bytes) = (Vec::new(), Vec::new());
        write_trace(&mut uncached_bytes, &fixture.records).unwrap();
        std::fs::write(fixture.root.join("uncached.trace"), uncached_bytes).unwrap();
        let uncached = replay_trace_inner(
            &fixture.root.join("uncached.trace"),
            &fixture.game,
            &fixture.v3,
            ReplayOptions {
                lookup: LookupMode::Indexed,
                cache_payload_bytes: 0,
            },
            |out| uncached_outputs.push(out.to_vec()),
        )
        .unwrap();
        assert_eq!(uncached_outputs, baseline_outputs);
        assert_eq!((uncached.cache_hits, uncached.cache_misses), (0, 0));
        assert!(
            uncached.candidates < baseline.candidates,
            "cache state must not be the lookup comparison"
        );

        let encoded = serde_json::to_string(&indexed.to_json()).unwrap();
        let decoded: serde_json::Value = serde_json::from_str(&encoded).unwrap();
        for field in decoded.as_object().unwrap().values() {
            assert!(
                field.is_u64() && field.as_f64().is_none_or(f64::is_finite),
                "non-finite JSON: {encoded}"
            );
        }
    }

    #[test]
    fn replay_rejects_cross_archive_identities_and_changed_originals() {
        let fixture = Fixture::new("identity");
        for change in ["archive", "size", "compression"] {
            let mut records = fixture.records.clone();
            match change {
                "archive" => records[0].archive_id = 2,
                "size" => records[0].archive_size += 1,
                _ => records[1].compression = 2,
            }
            let path = fixture.root.join(format!("{change}.trace"));
            let mut bytes = Vec::new();
            write_trace(&mut bytes, &records).unwrap();
            std::fs::write(&path, bytes).unwrap();
            let why = replay_trace(&path, &fixture.game, &fixture.v3, ReplayOptions::default())
                .unwrap_err();
            assert!(!why.is_empty());
        }

        let path = fixture.root.join("unchanged.trace");
        std::fs::write(&path, fixture.trace_bytes()).unwrap();
        let original = fixture.game.join("sample.rpf");
        let mut changed = std::fs::read(&original).unwrap();
        changed[1] ^= 1;
        std::fs::write(&original, changed).unwrap();
        assert!(replay_trace(&path, &fixture.game, &fixture.v3, ReplayOptions::default()).is_err());
    }

    #[test]
    fn replay_rejects_unreasonable_lengths_without_panicking() {
        let fixture = Fixture::new("lengths");
        for field in ["source", "destination"] {
            let mut records = fixture.records.clone();
            if field == "source" {
                records[1].source_len = u64::MAX;
            } else {
                records[1].destination_len = u64::MAX;
            }
            let path = fixture.root.join(format!("{field}-length.trace"));
            let mut bytes = Vec::new();
            write_trace(&mut bytes, &records).unwrap();
            std::fs::write(&path, bytes).unwrap();
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                replay_trace(&path, &fixture.game, &fixture.v3, ReplayOptions::default())
            }));
            assert!(
                matches!(result, Ok(Err(_))),
                "{field} length did not fail cleanly: {result:?}"
            );
        }
    }

    #[test]
    fn replay_report_json_contains_lossless_finite_integer_fields() {
        let report = ReplayReport {
            wall_ns: u64::MAX,
            cpu_ns: u64::MAX - 1,
            decode_ns: 3,
            bytes: 4,
            cache_hits: 5,
            cache_misses: 6,
            candidates: 7,
            minor_faults: 8,
            major_faults: 9,
        };
        let value = report.to_json();
        for name in [
            "wall_ns",
            "cpu_ns",
            "decode_ns",
            "bytes",
            "cache_hits",
            "cache_misses",
            "candidates",
            "minor_faults",
            "major_faults",
        ] {
            assert!(
                value[name].is_u64(),
                "{name} is not an unsigned JSON integer: {value}"
            );
            assert!(value[name].as_f64().is_none_or(f64::is_finite));
        }
        assert_eq!(value["wall_ns"].as_u64(), Some(u64::MAX));
        assert_eq!(value["cpu_ns"].as_u64(), Some(u64::MAX - 1));
    }
}
