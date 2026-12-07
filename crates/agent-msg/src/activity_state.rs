//! The hook's local activity count: the events its spool refused (FR-068).
//!
//! One small JSON file beside the failure spool, per host. `relay-watcher`
//! reads the count for `ix.relay.hook.activity_skipped`. Updates are a
//! read-modify-write under an advisory lock on a sidecar file, taken without
//! ever waiting longer than [`LOCK_WAIT`]: a hook that cannot get the lock
//! skips the update rather than delay the agent. An update dropped for want of the
//! lock, or because the files could not be written, is counted in a sidecar file
//! that needs no lock (see [`relay_core::hook_skips`]).

use std::{
    fs::{self, DirBuilder, File, OpenOptions, TryLockError},
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::PathBuf,
    time::{Duration, Instant},
};

use ix_trace_rs::implements;
use relay_core::hook_skips::{self, Reason};
use serde::{Deserialize, Serialize};

/// The longest an update waits for the lock.
const LOCK_WAIT: Duration = Duration::from_millis(50);

/// What the file holds.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ActivityCounts {
    /// Events dropped because the spool refused them.
    #[serde(default)]
    pub(crate) dropped: u64,
    /// Updates dropped because the lock was not free, counted in a sidecar file
    /// and never stored in the JSON.
    #[serde(skip)]
    pub(crate) lock_skipped: u64,
    /// Updates dropped because the files could not be written, counted in a
    /// sidecar file and never stored in the JSON.
    #[serde(skip)]
    pub(crate) write_failed: u64,
}

/// The state file.
#[derive(Debug, Clone)]
pub(crate) struct ActivityState {
    path: PathBuf,
    spool: relay_core::activity_spool::ActivitySpool,
}

impl ActivityState {
    /// `spool/activity.json` beside `config.toml`; `None` when the config
    /// directory is unknown or relative (same rule as the spool).
    #[implements("FR-068-AC-17")]
    pub(crate) fn in_config_dir(url: &str, prefix: &str) -> Option<Self> {
        let path = Self::configured_state_path()?;
        Some(Self {
            spool: relay_core::activity_spool::ActivitySpool::for_route(
                path.with_file_name("events"),
                url,
                prefix,
            ),
            path,
        })
    }
    /// Shared counter-file path; reading counters does not choose a telemetry route.
    pub(crate) fn configured_state_path() -> Option<PathBuf> {
        let dir = relay_core::config::config_dir()?;
        dir.is_absolute()
            .then(|| dir.join("spool").join("activity.json"))
    }

    /// A state file at `path`.
    #[cfg(test)]
    pub(crate) fn at(path: PathBuf) -> Self {
        Self {
            spool: relay_core::activity_spool::ActivitySpool::at(path.with_file_name("events")),
            path,
        }
    }
    /// Route-scoped local telemetry handoff.
    pub(crate) fn spool(&self) -> &relay_core::activity_spool::ActivitySpool {
        &self.spool
    }

    /// The state file's path, which the skip sidecars sit beside.
    #[cfg(test)]
    pub(crate) fn state_path(&self) -> &std::path::Path {
        &self.path
    }

    /// What the file holds, with the lock skips; empty when both are missing or
    /// unreadable.
    pub(crate) fn counts(&self) -> ActivityCounts {
        let mut counts: ActivityCounts = fs::read(&self.path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        counts.lock_skipped = hook_skips::count(&self.path, Reason::Lock).unwrap_or(0);
        counts.write_failed = hook_skips::count(&self.path, Reason::WriteFailed).unwrap_or(0);
        counts
    }

    /// Records an event the spool refused.
    pub(crate) fn dropped(&self) {
        self.update(|c| c.dropped = c.dropped.saturating_add(1));
    }

    /// Applies `change` to the file under the lock; when the lock is not free
    /// within [`LOCK_WAIT`] the update is dropped and counted as a lock skip, and
    /// when the files cannot be written it is dropped and counted as a write
    /// failure.
    fn update(&self, change: impl FnOnce(&mut ActivityCounts)) {
        if let Err(e) = self.try_update(change) {
            let reason = if e.kind() == io::ErrorKind::WouldBlock {
                Reason::Lock
            } else {
                Reason::WriteFailed
            };
            hook_skips::record(&self.path, reason);
        }
    }

    fn try_update(&self, change: impl FnOnce(&mut ActivityCounts)) -> io::Result<()> {
        if fs::symlink_metadata(&self.path).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the activity state path is a symlink",
            ));
        }
        if let Some(dir) = self.path.parent() {
            DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        }
        let lock = self.lock()?;
        let mut counts = self.counts();
        change(&mut counts);
        let tmp = self
            .path
            .with_extension(format!("tmp{}", std::process::id()));
        let mut file = OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(&serde_json::to_vec(&counts).map_err(io::Error::other)?)?;
        fs::rename(&tmp, &self.path)?;
        drop(lock);
        Ok(())
    }

    /// The advisory lock on the sidecar file, polled for at most [`LOCK_WAIT`].
    fn lock(&self) -> io::Result<File> {
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(self.path.with_extension("lock"))?;
        let started = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(TryLockError::Error(e)) => return Err(e),
                Err(TryLockError::WouldBlock) if started.elapsed() >= LOCK_WAIT => {
                    return Err(io::Error::from(io::ErrorKind::WouldBlock));
                }
                Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_micros(200)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use ix_trace_rs::trace;

    use super::*;

    /// Concurrent hooks lose no applied update: the file holds exactly the updates that
    /// took the lock, and an update that finds the lock held is dropped after the
    /// 50 ms bound, not after the holder lets go, and is counted as a lock skip.
    #[trace("FR-068-AC-14", "FR-068-AC-15")]
    #[test]
    fn concurrent_updates_apply_exactly_the_counted_ones_and_a_held_lock_drops_within_the_bound() {
        let dir = tempfile::tempdir().unwrap();
        let state = ActivityState::at(dir.path().join("activity.json"));
        let counted = std::sync::atomic::AtomicU64::new(0);
        let skipped = std::sync::atomic::AtomicU64::new(0);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for _ in 0..10 {
                        let outcome = state.try_update(|c| c.dropped += 1);
                        let tally = if outcome.is_ok() { &counted } else { &skipped };
                        tally.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                });
            }
        });
        // A loaded host can keep the lock past the bound, and that update is skipped by
        // design; what must hold is that every update that got the lock is in the file.
        let (counted, skipped) = (counted.into_inner(), skipped.into_inner());
        assert_eq!(counted + skipped, 40);
        assert!(counted > 0, "every update skipping would pass the sum");
        assert_eq!(state.counts().dropped, counted);
        let base = counted;
        assert_eq!(
            state.counts().lock_skipped,
            skipped,
            "each concurrent skip is counted"
        );
        let held = state.lock().unwrap();
        let started = Instant::now();
        state.dropped();
        let waited = started.elapsed();
        assert!(
            waited >= LOCK_WAIT,
            "it waited the bound before giving up: {waited:?}"
        );
        // The margin is scheduling slack on a loaded host, not part of the bound.
        assert!(
            waited < LOCK_WAIT + Duration::from_millis(450),
            "{waited:?}"
        );
        assert_eq!(state.counts().dropped, base, "not applied");
        assert_eq!(
            state.counts().lock_skipped,
            skipped + 1,
            "counted as a skip"
        );
        drop(held);
        state.dropped();
        assert_eq!(state.counts().dropped, base + 1);
        assert_eq!(state.counts().lock_skipped, skipped + 1, "no further skip");
    }

    /// Two handles on one state file share the count through the sidecar file (the real
    /// processes are in `tests/hook_activity.rs`), and a
    /// skipped update leaves the JSON untouched.
    #[trace("FR-068-AC-15")]
    #[test]
    fn two_handles_on_one_state_file_share_the_lock_skip_count() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activity.json");
        let (a, b) = (ActivityState::at(path.clone()), ActivityState::at(path));
        let held = a.lock().unwrap();
        a.dropped();
        b.dropped();
        b.dropped();
        assert_eq!(a.counts().lock_skipped, 3);
        assert_eq!(b.counts().lock_skipped, 3);
        drop(held);
        assert_eq!(a.counts().dropped, 0);
    }
}
