//! Process-local readers/writer gate between destructive cache clearing and
//! operations that use the shared Minecraft cache (`assets/`, `libraries/`).
//!
//! Clearing holds the write side for the whole deletion (including while the
//! blocking worker runs). Launch preparation, version installation, loader
//! install/update, Repair and Verify hold the read side while they may touch
//! or hash those shared directories. This closes the check-to-start race:
//! either the operation gets its read lease first (clearing is refused with a
//! clear reason) or clearing gets the write lease first (the operation fails
//! before touching cache files and the user can retry when it finishes).

use std::sync::Arc;
use tokio::sync::{OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock};

pub(crate) type CacheGate = Arc<RwLock<()>>;

pub(crate) fn new_cache_gate() -> CacheGate {
    Arc::new(RwLock::new(()))
}

/// Read lease held by an operation that may read or write shared cache files.
pub(crate) struct CacheUseGuard(OwnedRwLockReadGuard<()>);

impl CacheUseGuard {
    /// Release the lease early, e.g. once a launch is registered as `Running`
    /// and the running-process check owns the exclusion instead.
    pub(crate) fn release(self) {
        drop(self.0);
    }
}

/// Non-blocking read lease. Fails only while cache clearing owns the write
/// side, so unrelated instance operations are never serialized behind each
/// other.
pub(crate) fn try_begin_cache_use(gate: &CacheGate) -> Result<CacheUseGuard, String> {
    gate.clone()
        .try_read_owned()
        .map(CacheUseGuard)
        .map_err(|_| {
            "Cache clearing is in progress. Wait for it to finish before continuing.".to_string()
        })
}

/// Exclusive write lease for cache clearing. Fails while any cache-using
/// operation is active (or another clear is already running).
pub(crate) struct CacheClearGuard {
    _guard: OwnedRwLockWriteGuard<()>,
}

pub(crate) fn try_begin_cache_clear(gate: &CacheGate) -> Result<CacheClearGuard, String> {
    gate.clone()
        .try_write_owned()
        .map(|guard| CacheClearGuard { _guard: guard })
        .map_err(|_| {
            "Cannot clear the cache while another launcher operation is using it or another cache clear is already in progress. Wait for it to finish and try again."
                .to_string()
        })
}
