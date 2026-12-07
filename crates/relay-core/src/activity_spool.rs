// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Bounded local hook activity handoff, shared by hooks and the watcher (FR-068).

use crate::{ActivityEvent, MachineName};
use ix_trace_rs::implements;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// Maximum pending records per configuration directory.
pub const MAX_PENDING: usize = 4096;
/// The oldest record the watcher publishes, with its original capture time: the activity
/// stream's age bound, [`crate::activity::ACTIVITY_MAX_AGE_MS`]. Older records are dropped.
pub const MAX_REPLAY_AGE_MS: i64 = 24 * 60 * 60 * 1_000;
const _: () = assert!(MAX_REPLAY_AGE_MS.unsigned_abs() == crate::activity::ACTIVITY_MAX_AGE_MS);
/// How long a record waits for its session to have one verified lane on its machine (one
/// minute); after that it is dropped, so records no lane will claim cannot fill the spool.
/// Also how long a quarantined record is kept.
pub const UNMATCHED_HOLD_MS: i64 = 60_000;
const MAX_RECORD_BYTES: u64 = 8192;
/// The longest a push or a listing waits for the spool lock.
const LOCK_WAIT: Duration = Duration::from_millis(50);
static SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// One normalized event, carrying its original observation time and machine.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PendingActivity {
    /// Machine that captured this event; the watcher verifies the session on this machine.
    pub machine: MachineName,
    /// Original event; only normalized bounded fields are persisted.
    pub event: ActivityEvent,
}

/// A private bounded directory of atomically published records.
#[derive(Clone, Debug)]
pub struct ActivitySpool {
    path: PathBuf,
}
impl ActivitySpool {
    /// A spool in an explicit directory, for production and isolated fixtures.
    pub fn at(path: PathBuf) -> Self {
        Self { path }
    }
    /// The shared configured spool location.
    pub fn in_config_dir(url: &str, prefix: &str) -> Option<Self> {
        let dir = crate::config::config_dir()?;
        dir.is_absolute()
            .then(|| Self::for_route(dir.join("spool").join("events"), url, prefix))
    }
    /// Scope a spool to its exact bus and namespace without persisting credentials.
    #[implements("FR-068-AC-17")]
    pub fn for_route(path: PathBuf, url: &str, prefix: &str) -> Self {
        let mut digest = Sha256::new();
        digest.update(u64::try_from(url.len()).unwrap_or(u64::MAX).to_le_bytes());
        digest.update(url.as_bytes());
        digest.update(prefix.as_bytes());
        Self::at(path.join(format!("{:x}", digest.finalize())))
    }
    fn lock(&self) -> io::Result<File> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.path)?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .mode(0o600)
            .open(self.path.join("lock"))?;
        // The other side holds the lock only to write or list small files: wait briefly
        // rather than lose the event.
        let started = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(TryLockError::WouldBlock) if started.elapsed() < LOCK_WAIT => {
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(error) => return Err(io::Error::other(error)),
            }
        }
    }
    /// Persist without network I/O, waiting at most 50 ms for the lock. Full or busy
    /// spools refuse explicitly.
    #[implements("FR-068-AC-17")]
    pub fn push(&self, machine: &MachineName, event: &ActivityEvent) -> io::Result<()> {
        let _lock = self.lock()?;
        if fs::read_dir(&self.path)?.take(MAX_PENDING + 1).count() > MAX_PENDING {
            return Err(io::Error::other("activity spool full"));
        }
        let event: ActivityEvent = serde_json::from_str(&event.encode())?;
        let bytes = serde_json::to_vec(&PendingActivity {
            machine: machine.clone(),
            event,
        })?;
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos();
        let id = format!(
            "{stamp:032}-{:010}-{:020}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        );
        let temporary = self.path.join(format!("{id}.tmp"));
        let result = (|| {
            let mut file = OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(&temporary)?;
            file.write_all(&bytes)?;
            fs::rename(&temporary, self.path.join(format!("{id}.json")))
        })();
        if result.is_err() {
            let _ = fs::remove_file(temporary);
        }
        result
    }
    /// Read a bounded batch in observation order, leaving it intact until acknowledged.
    #[implements("FR-068-AC-17")]
    pub fn pending(&self) -> io::Result<Vec<(PathBuf, PendingActivity)>> {
        if !self.path.exists() {
            return Ok(Vec::new());
        }
        let _lock = self.lock()?;
        let mut files = fs::read_dir(&self.path)?
            .take(MAX_PENDING + 1)
            .collect::<io::Result<Vec<_>>>()?;
        files.sort_by_key(|entry| entry.file_name());
        let mut records = Vec::new();
        for entry in files {
            let path = entry.path();
            let extension = path.extension().and_then(|value| value.to_str());
            if extension == Some("tmp") {
                // The exclusive lock proves no writer can still own this file.
                fs::remove_file(&path)?;
                eprintln!("activity_spool: removed abandoned temporary record");
                continue;
            }
            if extension == Some("invalid") {
                if entry.metadata()?.modified()?.elapsed().is_ok_and(|age| {
                    age.as_millis() > u128::try_from(UNMATCHED_HOLD_MS).unwrap_or(u128::MAX)
                }) {
                    fs::remove_file(&path)?;
                    eprintln!("activity_spool: expired quarantined record");
                }
                continue;
            }
            if extension != Some("json") || records.len() >= 256 {
                continue;
            }
            let record = (|| -> io::Result<PendingActivity> {
                let path = entry.path();
                let mut bytes = Vec::new();
                File::open(&path)?
                    .take(MAX_RECORD_BYTES + 1)
                    .read_to_end(&mut bytes)?;
                if bytes.len() > usize::try_from(MAX_RECORD_BYTES).unwrap_or(usize::MAX) {
                    return Err(io::Error::other("oversized activity spool record"));
                }
                let record = serde_json::from_slice(&bytes)?;
                Ok(record)
            })();
            match record {
                Ok(record) => records.push((path, record)),
                Err(_) => {
                    fs::rename(&path, path.with_extension("invalid"))?;
                    eprintln!(
                        "activity_spool: quarantined unreadable, malformed or oversized record; healthy records continue"
                    );
                }
            }
        }
        Ok(records)
    }
    /// Remove only a record returned by this spool after successful publication or expiry.
    #[implements("FR-068-AC-17")]
    pub fn acknowledge(&self, path: &Path) -> io::Result<()> {
        if path.parent() != Some(self.path.as_path())
            || path.extension().is_none_or(|ext| ext != "json")
        {
            return Err(io::Error::other("invalid activity spool acknowledgment"));
        }
        fs::remove_file(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ix_trace_rs::trace;
    #[test]
    #[trace("FR-068-AC-17")]
    fn spool_keeps_original_time_bounds_fields_and_acknowledges_only_its_record() {
        let dir = tempfile::tempdir().unwrap();
        let spool = ActivitySpool::at(dir.path().join("events"));
        let mut event = ActivityEvent::new(
            crate::ActivityKind::PostTool,
            crate::Harness::Codex,
            "session",
            42,
        );
        event.tool = Some("x".repeat(10000));
        spool.push(&"host-a".parse().unwrap(), &event).unwrap();
        let rows = spool.pending().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].1.event.ts, 42);
        assert!(rows[0].1.event.tool.as_ref().unwrap().len() <= crate::ACTIVITY_MAX_FIELD_BYTES);
        assert_eq!(spool.pending().unwrap().len(), 1);
        assert!(spool.acknowledge(&dir.path().join("other.json")).is_err());
        spool.acknowledge(&rows[0].0).unwrap();
        assert!(spool.pending().unwrap().is_empty());
    }

    #[test]
    #[trace("FR-068-AC-17")]
    fn locked_and_full_spools_refuse_without_losing_existing_records() {
        let dir = tempfile::tempdir().unwrap();
        let spool = ActivitySpool::at(dir.path().join("events"));
        let event = ActivityEvent::new(
            crate::ActivityKind::PostTool,
            crate::Harness::Claude,
            "session",
            42,
        );
        let held = spool.lock().unwrap();
        assert!(spool.push(&"host-a".parse().unwrap(), &event).is_err());
        drop(held);
        for slot in 0..MAX_PENDING {
            fs::write(spool.path.join(format!("{slot}.json")), b"{}").unwrap();
        }
        assert!(
            spool
                .push(&"host-a".parse().unwrap(), &event)
                .unwrap_err()
                .to_string()
                .contains("full")
        );
        assert_eq!(fs::read_dir(&spool.path).unwrap().count(), MAX_PENDING + 1);
    }

    #[test]
    #[trace("FR-068-AC-17")]
    fn corrupt_and_crashed_records_do_not_block_healthy_replay_and_routes_are_isolated() {
        let dir = tempfile::tempdir().unwrap();
        let spool =
            ActivitySpool::for_route(dir.path().to_owned(), "redis://service-a", "namespace-a:");
        let other =
            ActivitySpool::for_route(dir.path().to_owned(), "redis://service-a", "namespace-b:");
        let another =
            ActivitySpool::for_route(dir.path().to_owned(), "redis://service-b", "namespace-a:");
        let event = ActivityEvent::new(
            crate::ActivityKind::PostTool,
            crate::Harness::Claude,
            "session",
            42,
        );
        spool.push(&"host-a".parse().unwrap(), &event).unwrap();
        fs::write(spool.path.join("bad.json"), b"not json").unwrap();
        fs::write(spool.path.join("abandoned.tmp"), b"partial").unwrap();
        assert_eq!(spool.pending().unwrap().len(), 1);
        assert!(spool.path.join("bad.invalid").exists());
        assert!(!spool.path.join("abandoned.tmp").exists());
        assert_eq!(spool.pending().unwrap().len(), 1);
        assert!(other.pending().unwrap().is_empty());
        assert!(another.pending().unwrap().is_empty());
    }
}
