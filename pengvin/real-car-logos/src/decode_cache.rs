//! Bounded, sharded storage for successfully decoded byte strings.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
#[cfg(feature = "profile")]
use std::sync::atomic::{AtomicU64, Ordering::Relaxed as ProfileRelaxed};
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct CacheKey {
    pub archive_id: u64,
    pub offset: u64,
    pub source_len: u64,
    pub destination_len: u64,
}

pub struct DecodeCache {
    shards: Box<[Shard]>,
    enabled: bool,
    #[cfg(test)]
    lookups: AtomicUsize,
    #[cfg(feature = "profile")]
    profile: CacheProfileCounters,
}

#[cfg(feature = "profile")]
#[derive(Default)]
struct CacheProfileCounters {
    hits: AtomicU64,
    misses: AtomicU64,
    shared_misses: AtomicU64,
    evictions: AtomicU64,
}

#[cfg(feature = "profile")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CacheProfileStats {
    pub hits: u64,
    pub misses: u64,
    pub shared_misses: u64,
    pub evictions: u64,
    pub payload_bytes: usize,
}

struct Shard {
    state: Mutex<ShardState>,
    wake: Condvar,
    payload_budget: usize,
}

#[derive(Default)]
struct ShardState {
    entries: HashMap<CacheKey, Entry>,
    in_flight: HashSet<CacheKey>,
    clock: u64,
    payload_bytes: usize,
}

struct Entry {
    bytes: Arc<Vec<u8>>,
    last_used: u64,
}

impl DecodeCache {
    pub fn new(total_payload_bytes: usize, shard_count: usize) -> Self {
        let count = shard_count.max(1);
        let shards = (0..count)
            .map(|i| {
                let payload_budget =
                    total_payload_bytes / count + usize::from(i < total_payload_bytes % count);
                Shard {
                    state: Mutex::new(ShardState::default()),
                    wake: Condvar::new(),
                    payload_budget,
                }
            })
            .collect();
        Self {
            shards,
            enabled: total_payload_bytes != 0,
            #[cfg(test)]
            lookups: AtomicUsize::new(0),
            #[cfg(feature = "profile")]
            profile: CacheProfileCounters::default(),
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn get_or_decode(
        &self,
        key: CacheKey,
        decode: impl FnOnce() -> Result<Vec<u8>, String>,
    ) -> Result<Arc<Vec<u8>>, String> {
        #[cfg(test)]
        self.lookups.fetch_add(1, Relaxed);
        let shard = self.shard(key);
        let mut state = lock(&shard.state);
        loop {
            let ShardState { entries, clock, .. } = &mut *state;
            if let Some(entry) = entries.get_mut(&key) {
                *clock = clock.wrapping_add(1);
                entry.last_used = *clock;
                #[cfg(feature = "profile")]
                self.profile.hits.fetch_add(1, ProfileRelaxed);
                return Ok(Arc::clone(&entry.bytes));
            }
            if state.in_flight.contains(&key) {
                #[cfg(feature = "profile")]
                self.profile.shared_misses.fetch_add(1, ProfileRelaxed);
                #[cfg(test)]
                tests::note_flight_wait();
                state = shard
                    .wake
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
                continue;
            }
            state.in_flight.insert(key);
            #[cfg(feature = "profile")]
            self.profile.misses.fetch_add(1, ProfileRelaxed);
            break;
        }
        drop(state);

        // Removing the flight and waking its waiters must also happen while unwinding `decode`.
        let flight = Flight { shard, key };
        let bytes = Arc::new(decode()?);
        if !bytes.is_empty() && bytes.len() <= shard.payload_budget && shard.payload_budget != 0 {
            let mut state = lock(&shard.state);
            state.clock = state.clock.wrapping_add(1);
            let last_used = state.clock;
            if let Some(old) = state.entries.insert(
                key,
                Entry {
                    bytes: Arc::clone(&bytes),
                    last_used,
                },
            ) {
                state.payload_bytes -= old.bytes.len();
            }
            state.payload_bytes += bytes.len();
            while state.payload_bytes > shard.payload_budget {
                let oldest = state
                    .entries
                    .iter()
                    .min_by_key(|(_, entry)| entry.last_used)
                    .map(|(key, _)| *key)
                    .expect("payload over budget with no entries");
                let old = state
                    .entries
                    .remove(&oldest)
                    .expect("least recently used entry disappeared");
                state.payload_bytes -= old.bytes.len();
                #[cfg(feature = "profile")]
                self.profile.evictions.fetch_add(1, ProfileRelaxed);
            }
        }
        drop(flight);
        Ok(bytes)
    }

    #[cfg(any(test, feature = "profile"))]
    pub fn payload_bytes(&self) -> usize {
        self.shards
            .iter()
            .map(|shard| lock(&shard.state).payload_bytes)
            .sum()
    }

    #[cfg(feature = "profile")]
    pub fn profile_stats(&self) -> CacheProfileStats {
        CacheProfileStats {
            hits: self.profile.hits.load(ProfileRelaxed),
            misses: self.profile.misses.load(ProfileRelaxed),
            shared_misses: self.profile.shared_misses.load(ProfileRelaxed),
            evictions: self.profile.evictions.load(ProfileRelaxed),
            payload_bytes: self.payload_bytes(),
        }
    }

    #[cfg(test)]
    pub fn lookup_count(&self) -> usize {
        self.lookups.load(Relaxed)
    }

    fn shard(&self, key: CacheKey) -> &Shard {
        let mut hasher = DefaultHasher::new();
        key.hash(&mut hasher);
        &self.shards[hasher.finish() as usize % self.shards.len()]
    }
}

struct Flight<'a> {
    shard: &'a Shard,
    key: CacheKey,
}

impl Drop for Flight<'_> {
    fn drop(&mut self) {
        lock(&self.shard.state).in_flight.remove(&self.key);
        self.shard.wake.notify_all();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::panic::{catch_unwind, AssertUnwindSafe};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{mpsc, Arc, Condvar, Mutex, MutexGuard};
    use std::thread;
    use std::time::Duration;

    const TIMEOUT: Duration = Duration::from_secs(5);

    thread_local! {
        static FLIGHT_WAIT_HOOK: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
    }

    pub(super) fn note_flight_wait() {
        FLIGHT_WAIT_HOOK.with(|hook| {
            if let Some(hook) = hook.borrow().as_ref() {
                hook();
            }
        });
    }

    fn report_flight_wait(reported: mpsc::Sender<()>) {
        FLIGHT_WAIT_HOOK.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                let _ = reported.send(());
            }));
        });
    }

    fn key(offset: u64) -> CacheKey {
        CacheKey {
            archive_id: 7,
            offset,
            source_len: 20,
            destination_len: 8,
        }
    }

    struct Gate {
        open: Mutex<bool>,
        wake: Condvar,
    }

    impl Gate {
        fn new() -> Self {
            Self {
                open: Mutex::new(false),
                wake: Condvar::new(),
            }
        }

        fn wait(&self) {
            let mut open = self.open.lock().unwrap();
            while !*open {
                open = self.wake.wait(open).unwrap();
            }
        }

        fn open(&self) {
            *self.open.lock().unwrap() = true;
            self.wake.notify_all();
        }
    }

    struct OpenOnDrop<'a>(&'a Gate);

    impl Drop for OpenOnDrop<'_> {
        fn drop(&mut self) {
            self.0.open();
        }
    }

    /// The hook runs with the shard lock held immediately before `Condvar::wait`. Reacquiring that
    /// lock proves the final reporter has atomically released the lock and become a queued waiter.
    fn registered_waiters<'a>(
        cache: &'a DecodeCache,
        key: CacheKey,
        reported: &mpsc::Receiver<()>,
        expected: usize,
    ) -> MutexGuard<'a, ShardState> {
        for _ in 0..expected {
            reported
                .recv_timeout(TIMEOUT)
                .expect("an intended waiter never reached the condition variable");
        }
        lock(&cache.shard(key).state)
    }

    #[cfg(feature = "profile")]
    #[test]
    fn profile_counters_accumulate_hits_misses_evictions_and_live_payload() {
        let cache = DecodeCache::new(8, 1);
        for key in [key(0), key(0), key(8)] {
            cache.get_or_decode(key, || Ok(vec![3; 4])).unwrap();
        }
        assert_eq!(cache.payload_bytes(), 8);
        cache.get_or_decode(key(16), || Ok(vec![7; 4])).unwrap();

        let stats = cache.profile_stats();
        assert_eq!(stats.hits, 1);
        assert_eq!(stats.misses, 3);
        assert_eq!(stats.shared_misses, 0);
        assert_eq!(stats.evictions, 1);
        assert_eq!(stats.payload_bytes, 8);
        assert_eq!(stats.payload_bytes, cache.payload_bytes());
    }

    #[test]
    fn hit_reuses_the_same_immutable_bytes_without_decoding() {
        let cache = DecodeCache::new(64, 4);
        let key = key(0);
        let mut decodes = 0;

        let first = cache
            .get_or_decode(key, || {
                decodes += 1;
                Ok(vec![1, 2, 3])
            })
            .unwrap();
        let second = cache
            .get_or_decode(key, || panic!("a cache hit must not decode"))
            .unwrap();

        assert_eq!(decodes, 1);
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(second.as_slice(), [1, 2, 3]);
        assert_eq!(cache.payload_bytes(), 3);
    }

    #[test]
    fn lru_hit_prevents_eviction_and_accounting_follows_live_entries() {
        let cache = DecodeCache::new(8, 1);
        let (a, b, c) = (key(0), key(8), key(16));
        cache.get_or_decode(a, || Ok(vec![1; 4])).unwrap();
        cache.get_or_decode(b, || Ok(vec![2; 4])).unwrap();
        assert_eq!(cache.payload_bytes(), 8);

        cache
            .get_or_decode(a, || panic!("a must still be cached"))
            .unwrap();
        cache.get_or_decode(c, || Ok(vec![3; 4])).unwrap();
        assert_eq!(cache.payload_bytes(), 8);

        cache
            .get_or_decode(a, || panic!("the recently used a was evicted"))
            .unwrap();
        cache
            .get_or_decode(c, || panic!("the new entry c was evicted"))
            .unwrap();
        let b_again = cache.get_or_decode(b, || Ok(vec![9; 4])).unwrap();

        assert_eq!(b_again.as_slice(), [9; 4]);
        assert_eq!(cache.payload_bytes(), 8);
    }

    #[test]
    fn evicted_payload_is_subtracted_even_while_caller_holds_arc() {
        let cache = DecodeCache::new(6, 1);
        let old = cache.get_or_decode(key(0), || Ok(vec![4; 6])).unwrap();
        cache.get_or_decode(key(8), || Ok(vec![5; 6])).unwrap();

        assert_eq!(cache.payload_bytes(), 6);
        assert_eq!(old.as_slice(), [4; 6]);
        drop(old);
        assert_eq!(cache.payload_bytes(), 6);
    }

    #[test]
    fn every_key_field_isolates_cached_values() {
        let cache = DecodeCache::new(64, 4);
        let base = CacheKey {
            archive_id: 11,
            offset: 22,
            source_len: 33,
            destination_len: 44,
        };
        let keys = [
            base,
            CacheKey {
                archive_id: 12,
                ..base
            },
            CacheKey { offset: 23, ..base },
            CacheKey {
                source_len: 34,
                ..base
            },
            CacheKey {
                destination_len: 45,
                ..base
            },
        ];

        for (i, key) in keys.into_iter().enumerate() {
            let value = cache.get_or_decode(key, || Ok(vec![i as u8])).unwrap();
            assert_eq!(value.as_slice(), [i as u8]);
        }
        for (i, key) in keys.into_iter().enumerate() {
            let value = cache
                .get_or_decode(key, || panic!("key fields were not isolated"))
                .unwrap();
            assert_eq!(value.as_slice(), [i as u8]);
        }
        assert_eq!(cache.payload_bytes(), keys.len());
    }

    #[test]
    fn empty_values_bypass_without_retaining_entry_metadata() {
        let cache = DecodeCache::new(64, 4);
        for i in 0..512 {
            let empty = cache.get_or_decode(key(i * 8), || Ok(Vec::new())).unwrap();
            assert!(empty.is_empty());
        }
        assert_eq!(cache.payload_bytes(), 0);
        let retained_entries: usize = cache
            .shards
            .iter()
            .map(|shard| lock(&shard.state).entries.len())
            .sum();
        assert_eq!(retained_entries, 0, "empty decodes retained cache metadata");

        let mut decodes = 0;
        for _ in 0..2 {
            let empty = cache
                .get_or_decode(key(0), || {
                    decodes += 1;
                    Ok(Vec::new())
                })
                .unwrap();
            assert!(empty.is_empty());
        }
        assert_eq!(
            decodes, 2,
            "an empty decode was incorrectly treated as a cache hit"
        );
    }

    #[test]
    fn zero_budget_and_oversized_values_bypass_without_evicting_cached_data() {
        let disabled = DecodeCache::new(0, 4);
        let mut disabled_decodes = 0;
        for expected in [1, 2] {
            let value = disabled
                .get_or_decode(key(0), || {
                    disabled_decodes += 1;
                    Ok(vec![expected])
                })
                .unwrap();
            assert_eq!(value.as_slice(), [expected]);
        }
        assert_eq!(disabled_decodes, 2);
        assert_eq!(disabled.payload_bytes(), 0);

        let cache = DecodeCache::new(5, 1);
        cache.get_or_decode(key(0), || Ok(vec![7; 5])).unwrap();
        for expected in [8, 9] {
            let oversized = cache
                .get_or_decode(key(8), || Ok(vec![expected; 6]))
                .unwrap();
            assert_eq!(oversized.as_slice(), [expected; 6]);
        }
        assert_eq!(cache.payload_bytes(), 5);
        let retained = cache
            .get_or_decode(key(0), || panic!("oversized bypass evicted a cached value"))
            .unwrap();
        assert_eq!(retained.as_slice(), [7; 5]);
    }

    #[test]
    fn errors_are_not_cached() {
        let cache = DecodeCache::new(16, 1);
        let mut attempts = 0;
        let error = cache.get_or_decode(key(0), || {
            attempts += 1;
            Err("bad zlib stream".to_owned())
        });
        assert_eq!(error.unwrap_err(), "bad zlib stream");
        assert_eq!(cache.payload_bytes(), 0);

        let decoded = cache
            .get_or_decode(key(0), || {
                attempts += 1;
                Ok(vec![3, 1, 4])
            })
            .unwrap();
        assert_eq!(decoded.as_slice(), [3, 1, 4]);
        cache
            .get_or_decode(key(0), || panic!("successful retry was not cached"))
            .unwrap();
        assert_eq!(attempts, 2);
        assert_eq!(cache.payload_bytes(), 3);
    }

    #[test]
    fn zero_shards_is_treated_as_one_bounded_shard() {
        let cache = DecodeCache::new(4, 0);
        cache
            .get_or_decode(key(0), || Ok(vec![1, 2, 3, 4]))
            .unwrap();
        cache
            .get_or_decode(key(0), || panic!("the value was not cached"))
            .unwrap();
        assert_eq!(cache.payload_bytes(), 4);
    }

    #[test]
    fn total_budget_remains_bounded_when_smaller_than_shard_count() {
        let cache = DecodeCache::new(5, 32);
        for i in 0..256 {
            cache
                .get_or_decode(key(i * 8), || Ok(vec![i as u8]))
                .unwrap();
            assert!(cache.payload_bytes() <= 5);
        }
        assert!(cache.payload_bytes() <= 5);
    }

    #[test]
    fn many_same_key_callers_share_one_decode() {
        const CALLERS: usize = 16;
        let cache = Arc::new(DecodeCache::new(64, 4));
        let gate = Arc::new(Gate::new());
        let decodes = Arc::new(AtomicUsize::new(0));
        let (entered_tx, entered_rx) = mpsc::channel();
        let (waiting_tx, waiting_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let mut threads = Vec::new();

        for _ in 0..CALLERS {
            let cache = Arc::clone(&cache);
            let gate = Arc::clone(&gate);
            let decodes = Arc::clone(&decodes);
            let entered_tx = entered_tx.clone();
            let waiting_tx = waiting_tx.clone();
            let done_tx = done_tx.clone();
            threads.push(thread::spawn(move || {
                report_flight_wait(waiting_tx);
                let result = cache.get_or_decode(key(0), || {
                    decodes.fetch_add(1, Ordering::SeqCst);
                    entered_tx.send(()).unwrap();
                    gate.wait();
                    Ok(vec![6; 8])
                });
                done_tx.send(result).unwrap();
            }));
        }
        drop(entered_tx);
        drop(waiting_tx);
        drop(done_tx);

        entered_rx
            .recv_timeout(TIMEOUT)
            .expect("the decoder did not start");
        let _open_on_drop = OpenOnDrop(&gate);
        let registered = registered_waiters(&cache, key(0), &waiting_rx, CALLERS - 1);
        gate.open();
        drop(registered);
        let results: Vec<_> = (0..CALLERS)
            .map(|_| {
                done_rx
                    .recv_timeout(TIMEOUT)
                    .expect("a same-key caller remained blocked")
                    .unwrap()
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }

        assert_eq!(decodes.load(Ordering::SeqCst), 1);
        for result in &results[1..] {
            assert!(Arc::ptr_eq(&results[0], result));
        }
        assert_eq!(results[0].as_slice(), [6; 8]);
        assert_eq!(cache.payload_bytes(), 8);
        #[cfg(feature = "profile")]
        {
            let stats = cache.profile_stats();
            assert_eq!(stats.hits, CALLERS as u64 - 1);
            assert_eq!(stats.misses, 1);
            assert_eq!(stats.shared_misses, CALLERS as u64 - 1);
            assert_eq!(stats.payload_bytes, 8);
        }
    }

    #[test]
    fn different_keys_decode_outside_shard_locks() {
        let cache = Arc::new(DecodeCache::new(64, 1));
        let gate = Arc::new(Gate::new());
        let (entered_tx, entered_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let mut threads = Vec::new();

        for offset in [0, 8] {
            let cache = Arc::clone(&cache);
            let gate = Arc::clone(&gate);
            let entered_tx = entered_tx.clone();
            let done_tx = done_tx.clone();
            threads.push(thread::spawn(move || {
                let result = cache.get_or_decode(key(offset), || {
                    entered_tx.send(offset).unwrap();
                    gate.wait();
                    Ok(vec![offset as u8; 4])
                });
                done_tx.send(result).unwrap();
            }));
        }
        drop(entered_tx);
        drop(done_tx);

        let first_entered = entered_rx.recv_timeout(TIMEOUT).is_ok();
        let second_entered = entered_rx.recv_timeout(TIMEOUT).is_ok();
        gate.open();
        for _ in 0..2 {
            done_rx
                .recv_timeout(TIMEOUT)
                .expect("a decoder remained blocked")
                .unwrap();
        }
        for thread in threads {
            thread.join().unwrap();
        }

        assert!(
            first_entered && second_entered,
            "one key's decode closure excluded the other key"
        );
        assert_eq!(cache.payload_bytes(), 8);
    }

    #[test]
    fn decode_error_wakes_all_waiters_and_allows_successful_retry() {
        const CALLERS: usize = 8;
        let cache = Arc::new(DecodeCache::new(64, 4));
        let gate = Arc::new(Gate::new());
        let (entered_tx, entered_rx) = mpsc::channel();
        let (waiting_tx, waiting_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let mut threads = Vec::new();

        for _ in 0..CALLERS {
            let cache = Arc::clone(&cache);
            let gate = Arc::clone(&gate);
            let entered_tx = entered_tx.clone();
            let waiting_tx = waiting_tx.clone();
            let done_tx = done_tx.clone();
            threads.push(thread::spawn(move || {
                report_flight_wait(waiting_tx);
                let result = cache.get_or_decode(key(0), || {
                    entered_tx.send(()).unwrap();
                    gate.wait();
                    Err("decode failed".to_owned())
                });
                done_tx.send(result).unwrap();
            }));
        }
        drop(entered_tx);
        drop(waiting_tx);
        drop(done_tx);

        entered_rx
            .recv_timeout(TIMEOUT)
            .expect("the failing decoder did not start");
        let _open_on_drop = OpenOnDrop(&gate);
        let registered = registered_waiters(&cache, key(0), &waiting_rx, CALLERS - 1);
        gate.open();
        drop(registered);
        for _ in 0..CALLERS {
            let error = done_rx
                .recv_timeout(TIMEOUT)
                .expect("an error stranded a waiter");
            assert_eq!(error.unwrap_err(), "decode failed");
        }
        for thread in threads {
            thread.join().unwrap();
        }

        let retry = cache
            .get_or_decode(key(0), || Ok(vec![2, 7, 1, 8]))
            .unwrap();
        assert_eq!(retry.as_slice(), [2, 7, 1, 8]);
        assert_eq!(cache.payload_bytes(), 4);
    }

    #[test]
    fn decode_panic_wakes_waiters_and_does_not_poison_later_reads() {
        const WAITERS: usize = 8;
        let cache = Arc::new(DecodeCache::new(64, 4));
        let gate = Arc::new(Gate::new());
        let (entered_tx, entered_rx) = mpsc::channel();
        let (waiting_tx, waiting_rx) = mpsc::channel();
        let (panic_tx, panic_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let mut waiters = Vec::new();

        let panicker = {
            let cache = Arc::clone(&cache);
            let gate = Arc::clone(&gate);
            thread::spawn(move || {
                let result = catch_unwind(AssertUnwindSafe(|| {
                    cache.get_or_decode(key(0), || {
                        entered_tx.send(()).unwrap();
                        gate.wait();
                        panic!("decoder panic")
                    })
                }));
                panic_tx.send(result.is_err()).unwrap();
            })
        };
        entered_rx
            .recv_timeout(TIMEOUT)
            .expect("the panicking decoder did not start");

        for _ in 0..WAITERS {
            let cache = Arc::clone(&cache);
            let waiting_tx = waiting_tx.clone();
            let done_tx = done_tx.clone();
            waiters.push(thread::spawn(move || {
                report_flight_wait(waiting_tx);
                let result = cache.get_or_decode(key(0), || Ok(vec![5; 4]));
                done_tx.send(result).unwrap();
            }));
        }
        drop(waiting_tx);
        drop(done_tx);
        let _open_on_drop = OpenOnDrop(&gate);
        let registered = registered_waiters(&cache, key(0), &waiting_rx, WAITERS);
        gate.open();
        drop(registered);

        assert!(panic_rx
            .recv_timeout(TIMEOUT)
            .expect("the panicking caller did not finish"));
        panicker.join().unwrap();
        for _ in 0..WAITERS {
            let value = done_rx
                .recv_timeout(TIMEOUT)
                .expect("a panic stranded a waiter")
                .unwrap();
            assert_eq!(value.as_slice(), [5; 4]);
        }
        for waiter in waiters {
            waiter.join().unwrap();
        }

        cache
            .get_or_decode(key(0), || panic!("a successful waiter was not cached"))
            .unwrap();
        assert_eq!(cache.payload_bytes(), 4);
    }
}
