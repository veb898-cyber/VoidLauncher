//! Process-local, per-key mutex registry.
//!
//! A single global mutex would serialize every file mutation in the launcher.
//! This registry gives each logical target (a normalized file path or an
//! instance name) its own mutex, so unrelated targets can proceed in parallel
//! while operations on the same target are serialized.
//!
//! Entries are reference-counted and removed once the last waiter releases
//! them. The registry mutex itself is only held while looking up/inserting a
//! key, never while the caller's work runs.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Mutex, OnceLock};

pub(crate) struct KeyedLocks<K> {
    locks: OnceLock<Mutex<HashMap<K, Arc<Mutex<()>>>>>,
}

impl<K> KeyedLocks<K> {
    pub(crate) const fn new() -> Self {
        Self {
            locks: OnceLock::new(),
        }
    }

    fn registry(&self) -> &Mutex<HashMap<K, Arc<Mutex<()>>>> {
        self.locks.get_or_init(|| Mutex::new(HashMap::new()))
    }
}

impl<K> Default for KeyedLocks<K> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K> KeyedLocks<K>
where
    K: Eq + Hash + Ord + Clone,
{
    /// Run `f` while holding the lock for one key.
    pub(crate) fn with<T>(&self, key: K, f: impl FnOnce() -> T) -> T {
        self.with_many(&[key], f)
    }

    /// Run `f` while holding locks for every key. Keys are sorted and
    /// deduplicated so two callers that reserve the same set in different
    /// orders cannot deadlock each other.
    pub(crate) fn with_many<T>(&self, keys: &[K], f: impl FnOnce() -> T) -> T {
        let mut unique = keys.to_vec();
        unique.sort();
        unique.dedup();

        let arcs: Vec<Arc<Mutex<()>>> = {
            let mut map = self
                .registry()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            unique
                .iter()
                .map(|key| {
                    map.entry(key.clone())
                        .or_insert_with(|| Arc::new(Mutex::new(())))
                        .clone()
                })
                .collect()
        };

        let mut guards = Vec::with_capacity(arcs.len());
        for arc in &arcs {
            guards.push(arc.lock().unwrap_or_else(|poisoned| poisoned.into_inner()));
        }

        let result = f();
        drop(guards);

        // If this was the last user (registry + this call), remove the entry.
        // A concurrent waiter has another Arc and performs the cleanup itself
        // when it finishes. The registry mutex prevents new clones between the
        // strong-count check and the removal.
        let mut map = self
            .registry()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for (key, arc) in unique.iter().zip(&arcs) {
            if Arc::strong_count(arc) == 2 {
                map.remove(key);
            }
        }

        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn same_key_is_serialized() {
        let locks = KeyedLocks::<u32>::new();
        let (held_tx, held_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();

        std::thread::scope(|scope| {
            let locks = &locks;
            let first = scope.spawn(move || {
                locks.with(7, || {
                    held_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                });
            });
            held_rx.recv().unwrap();

            let (started_tx, started_rx) = mpsc::channel();
            let (done_tx, done_rx) = mpsc::channel();
            let second = scope.spawn(move || {
                started_tx.send(()).unwrap();
                locks.with(7, || {
                    done_tx.send(()).unwrap();
                });
            });
            started_rx.recv().unwrap();
            assert!(
                done_rx.recv_timeout(Duration::from_millis(200)).is_err(),
                "a second holder entered the same-key critical section"
            );

            release_tx.send(()).unwrap();
            first.join().unwrap();
            assert!(
                done_rx.recv_timeout(Duration::from_secs(2)).is_ok(),
                "the waiter did not acquire the released key"
            );
            second.join().unwrap();
        });
    }

    #[test]
    fn different_keys_run_in_parallel() {
        let locks = KeyedLocks::<u32>::new();
        let (held_tx, held_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();

        std::thread::scope(|scope| {
            let locks = &locks;
            let blocked = scope.spawn(move || {
                locks.with(1, || {
                    held_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                });
            });
            held_rx.recv().unwrap();

            let (done_tx, done_rx) = mpsc::channel();
            let other = scope.spawn(move || {
                locks.with(2, || {
                    done_tx.send(()).unwrap();
                });
            });
            assert!(
                done_rx.recv_timeout(Duration::from_secs(2)).is_ok(),
                "an unrelated key was blocked by the held lock"
            );

            release_tx.send(()).unwrap();
            blocked.join().unwrap();
            other.join().unwrap();
        });
    }
}
