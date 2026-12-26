//! Instance-local aggregate diagnostics, present only in `profile` builds.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Default)]
pub(crate) struct Metrics {
    inner: Arc<Counters>,
}

#[derive(Default)]
struct Counters {
    reads: AtomicU64,
    bytes: AtomicU64,
    candidates: AtomicU64,
    decode_ns: AtomicU64,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct MetricsSnapshot {
    pub reads: u64,
    pub bytes: u64,
    pub candidates: u64,
    pub decode_ns: u64,
}

impl Metrics {
    pub(crate) fn note_candidate(&self) {
        self.inner.candidates.fetch_add(1, Relaxed);
    }

    pub(crate) fn note_decode(&self, elapsed: Duration) {
        self.inner.decode_ns.fetch_add(nanos(elapsed), Relaxed);
    }

    pub(crate) fn note_read(&self, bytes: usize) {
        self.inner.reads.fetch_add(1, Relaxed);
        self.inner.bytes.fetch_add(bytes as u64, Relaxed);
    }

    pub(crate) fn snapshot(&self) -> MetricsSnapshot {
        MetricsSnapshot {
            reads: self.inner.reads.load(Relaxed),
            bytes: self.inner.bytes.load(Relaxed),
            candidates: self.inner.candidates.load(Relaxed),
            decode_ns: self.inner.decode_ns.load(Relaxed),
        }
    }
}

fn nanos(duration: Duration) -> u64 {
    duration.as_nanos().min(u64::MAX as u128) as u64
}
