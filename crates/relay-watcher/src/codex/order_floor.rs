// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Agent-IX
//! The least time between two orders put into a lane's running turns.

use std::{
    collections::HashMap,
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use ix_trace_rs::implements;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// A lane's running turns take at most one order in this long. Later orders wait, and
/// the newest of them is delivered when it ends.
pub(crate) const ORDER_FLOOR: Duration = Duration::from_secs(10 * 60);
/// How long after an order that did not go out the next try waits.
const RETRY_AFTER: Duration = Duration::from_secs(30);

/// When each lead's running turn last took an order. Kept on disk, so a restarted
/// watcher keeps the floor.
#[derive(Debug)]
pub(super) struct OrderFloor {
    dir: PathBuf,
    retry_at: Mutex<HashMap<String, Instant>>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sent {
    lead: String,
    at_ms: i64,
}

impl OrderFloor {
    pub(super) fn new(state_dir: &Path) -> Self {
        Self {
            dir: state_dir.join("codex-orders"),
            retry_at: Mutex::default(),
        }
    }

    fn path(&self, lead: &str) -> PathBuf {
        let name = Uuid::new_v5(&super::CLIENT_NAMESPACE, lead.as_bytes());
        self.dir.join(format!("{name}.json"))
    }

    /// Whether an order may enter `lead`'s running turn at `now_ms`. A record that cannot
    /// be read counts as an order just sent.
    #[implements("FR-075-AC-16")]
    pub(super) fn due(&self, lead: &str, now_ms: i64) -> bool {
        let waiting = self
            .retry_at
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(lead)
            .is_some_and(|at| *at > Instant::now());
        if waiting {
            return false;
        }
        match fs::read(self.path(lead)) {
            Err(error) => error.kind() == std::io::ErrorKind::NotFound,
            Ok(bytes) => serde_json::from_slice::<Sent>(&bytes).is_ok_and(|sent| {
                // A clock set back must not hold orders for longer than one floor.
                let apart = now_ms.abs_diff(sent.at_ms);
                u128::from(apart) >= ORDER_FLOOR.as_millis()
            }),
        }
    }

    /// Records an order before it is sent.
    #[implements("FR-075-AC-16")]
    pub(super) fn sending(&self, lead: &str, now_ms: i64) -> Result<(), String> {
        let sent = Sent {
            lead: lead.to_owned(),
            at_ms: now_ms,
        };
        let write = || -> std::io::Result<()> {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&self.dir)?;
            let path = self.path(lead);
            let staged = path.with_extension("new");
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&staged)?;
            file.write_all(&serde_json::to_vec(&sent)?)?;
            file.sync_all()?;
            fs::rename(&staged, &path)
        };
        write().map_err(|error| format!("cannot record an order into a running turn: {error}"))
    }

    /// Withdraws the record of an order that certainly did not go out, and waits a
    /// little before the next try.
    pub(super) fn unsent(&self, lead: &str) {
        // A record that stays only makes the next order wait for the floor.
        let _ = fs::remove_file(self.path(lead));
        self.retry_at
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(lead.to_owned(), Instant::now() + RETRY_AFTER);
    }
}

#[cfg(test)]
mod tests {
    use ix_trace_rs::trace;

    use super::*;

    #[test]
    #[trace("FR-075-AC-16")]
    fn the_floor_is_per_lead_survives_a_restart_and_ends_on_time() {
        let dir = tempfile::tempdir().unwrap();
        let floor = OrderFloor::new(dir.path());
        let sent = 1_800_000_000_000;
        let after = |minutes: i64| sent + minutes * 60_000;
        assert!(floor.due("lane-a", sent));
        floor.sending("lane-a", sent).unwrap();
        for floor in [&floor, &OrderFloor::new(dir.path())] {
            assert!(!floor.due("lane-a", after(2)));
            assert!(!floor.due("lane-a", after(10) - 1));
            assert!(floor.due("lane-a", after(10)));
            assert!(floor.due("lane-b", after(2)));
            assert!(!floor.due("lane-a", after(-2)), "a clock set back");
        }
        fs::write(floor.path("lane-a"), b"not a record").unwrap();
        assert!(!floor.due("lane-a", after(60)));
    }

    #[test]
    #[trace("FR-075-AC-16")]
    fn an_order_that_did_not_go_out_frees_the_floor_after_a_short_wait() {
        let dir = tempfile::tempdir().unwrap();
        let floor = OrderFloor::new(dir.path());
        floor.sending("lane", 1_800_000_000_000).unwrap();
        floor.unsent("lane");
        assert!(!floor.due("lane", 1_800_000_000_000));
        assert!(OrderFloor::new(dir.path()).due("lane", 1_800_000_000_000));
    }
}
