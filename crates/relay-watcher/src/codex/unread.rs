// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Agent-IX
//! What became of a batch the watcher put into a Codex queue or turn.
//!
//! The batch stays in flight in the relay until Codex takes the item out of its queue for
//! a turn. An item that would be read late is taken back instead, so that its age and its
//! authority are judged again when the thread can read it.

use std::{
    fs,
    io::Write,
    os::unix::{fs::OpenOptionsExt, net::UnixStream},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use ix_trace_rs::implements;
use relay_core::SessionId;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tungstenite::WebSocket;

use super::{
    CodexAttempt, CodexDeliverer, CodexReason, MAX_FRAME_BYTES, Opened, PENDING_RENEW_LEASE, Panes,
    PoisonError, RpcError, Scan, Search, find_queued,
    fleet::GONE_AFTER_MS,
    has_client_message_id, queue_delete,
    readiness::{Turn, newest_turn},
    recorded_ms, search_history,
};
use crate::deliver::{SettleAction, Settlement};
use relay_core::codex_status::CodexCode;

/// How long an accepted item may stay unread before a thread that is in another turn
/// loses it.
const UNREAD_IN_TURN: Duration = Duration::from_secs(10);
/// How long an accepted item may stay unread in any case.
const UNREAD_LIMIT: Duration = Duration::from_secs(60);
/// The least time between two checks of one lane that start an app server of their own.
pub(super) const ROLE_CHECK_EVERY: Duration = Duration::from_secs(10);

/// What the watcher knows about an attempt beyond its record, in a file next to it. The
/// record itself is written once, because its modification time is the attempt time.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Note {
    /// The queue accepted the item.
    #[serde(default)]
    queued: bool,
    /// The item's removal was requested.
    #[serde(default)]
    withdrawing: bool,
    /// The batch certainly was not sent.
    #[serde(default)]
    unsent: bool,
    /// Codex confirmed an order as input of the running turn.
    #[serde(default)]
    taken: bool,
    /// Herdr said that it submitted a typed order.
    #[serde(default)]
    pub(super) prompted: bool,
    /// The turn an order was put into, when its id was learned later.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) turn: Option<String>,
    /// Since when the batch is nowhere it could be.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) absent_since_ms: Option<i64>,
}

impl Note {
    pub(super) fn queued() -> Self {
        Self {
            queued: true,
            ..Self::default()
        }
    }

    pub(super) fn unsent() -> Self {
        Self {
            unsent: true,
            ..Self::default()
        }
    }

    pub(super) fn taken() -> Self {
        Self {
            taken: true,
            ..Self::default()
        }
    }

    pub(super) fn prompted() -> Self {
        Self {
            prompted: true,
            ..Self::default()
        }
    }

    /// The batch is nowhere it could be. It counts as lost only once that has lasted:
    /// history can show an item later than the queue loses it.
    #[implements("FR-075-AC-3")]
    pub(super) fn gone(&mut self, now_ms: i64) -> Result<Fate, CodexReason> {
        let since = *self.absent_since_ms.get_or_insert(now_ms);
        if now_ms.saturating_sub(since) >= GONE_AFTER_MS {
            Ok(Fate::Lost)
        } else {
            Err(CodexReason::NotFound)
        }
    }

    pub(super) fn path(attempt: &Path) -> PathBuf {
        attempt.with_extension("note")
    }

    /// An absent or unreadable note says nothing: history is searched instead.
    pub(super) fn read(attempt: &Path) -> Self {
        fs::read(Self::path(attempt))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub(super) fn write(&self, attempt: &Path) -> std::io::Result<()> {
        let path = Self::path(attempt);
        let staged = path.with_extension("note-new");
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&staged)?;
        file.write_all(&serde_json::to_vec(self)?)?;
        file.sync_all()?;
        fs::rename(&staged, &path)
    }
}

/// What became of a submitted batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fate {
    /// Codex took it for a turn.
    Read,
    /// It waits in the Codex queue.
    Unread,
    /// It was taken back unread.
    Withdrawn,
    /// It is nowhere it could be: it was not read, and cannot be read later.
    Lost,
    /// Not established yet.
    Unresolved(CodexReason),
}

impl CodexDeliverer {
    /// Settles every recorded attempt as far as its thread's answer allows; until then
    /// its batch stays in flight.
    #[implements("FR-075-AC-3", "FR-075-AC-14", "FR-075-AC-15")]
    pub(super) fn settle_submitted(
        &self,
        attempts: Vec<(PathBuf, CodexAttempt)>,
        panes: Panes<'_>,
    ) -> Vec<Settlement> {
        attempts
            .into_iter()
            .map(|(path, attempt)| self.settle_one(path, attempt, panes))
            .collect()
    }

    fn settle_one(&self, path: PathBuf, attempt: CodexAttempt, panes: Panes<'_>) -> Settlement {
        let mut settlement = attempt.settlement(
            SettleAction::Renew(PENDING_RENEW_LEASE),
            "Codex has not read the batch yet; retaining it",
        );
        let Ok(session) = attempt.session.parse::<SessionId>() else {
            return settlement;
        };
        // What its send learned is in the note once it ended.
        if self.sends.running(&attempt.client_message_id) {
            return settlement;
        }
        let noted = Note::read(&path);
        if noted.unsent {
            settlement.action = SettleAction::Requeue;
            settlement.why = "Codex did not take the batch".into();
            return settlement;
        }
        let every = self.look_every(attempt.home.as_deref());
        if attempt.fleet.is_some() {
            return self.settle_fleet(path, &attempt, &session, every);
        }
        let key = attempt.client_message_id.clone();
        let (asked, thread) = (self.clone(), session.clone());
        let typed = attempt
            .order
            .as_ref()
            .is_some_and(|order| order.header.is_some());
        let pane = attempt.order.as_ref().and_then(|order| panes(&order.pane));
        let fate = if noted.taken {
            Some(Fate::Read)
        } else {
            self.fates.ask(&key, every, move || {
                match &attempt.order {
                    Some(order) => asked.check_order(&path, &attempt, order, &thread, pane),
                    None => asked.check(&path, &attempt, &thread),
                }
                .unwrap_or_else(Fate::Unresolved)
            })
        };
        let (code, reason) = match fate {
            None => return settlement,
            Some(Fate::Unread) => (CodexCode::Queued, None),
            Some(Fate::Read) => {
                settlement.action = if typed {
                    SettleAction::AckPrompt
                } else {
                    SettleAction::AckQueued
                };
                settlement.why = "Codex took the batch for a turn".into();
                (CodexCode::Queued, None)
            }
            Some(Fate::Withdrawn) => {
                settlement.action = SettleAction::Requeue;
                settlement.why =
                    "Codex had not read the batch; took it back until the thread can read it"
                        .into();
                (CodexCode::Queued, None)
            }
            Some(Fate::Lost) => {
                settlement.action = SettleAction::Redeliver;
                settlement.why = "Codex neither read the batch nor holds it".into();
                (CodexCode::AcceptanceUnknown, Some(CodexReason::NotFound))
            }
            Some(Fate::Unresolved(reason)) => {
                settlement.why = format!(
                    "Codex queue acceptance remains unresolved ({}); retaining the batch",
                    reason.describe()
                );
                (CodexCode::AcceptanceUnknown, Some(reason))
            }
        };
        self.report(code, reason, Some(&session));
        settlement
    }

    #[implements("FR-075-AC-3", "FR-075-AC-14")]
    fn check(
        &self,
        path: &Path,
        attempt: &CodexAttempt,
        session: &SessionId,
    ) -> Result<Fate, CodexReason> {
        let mut opened = self.attempt_link(attempt)?;
        let socket = &mut opened.socket;
        let failed = |error: RpcError| error.reason();
        let mut note = Note::read(path);
        let deadline = Instant::now() + self.search_budget;
        let client_id = attempt.client_message_id.as_str();
        let scan = find_queued(socket, session, client_id, deadline).map_err(failed)?;
        match scan {
            Scan::Found(item) => {
                if !note.queued {
                    note = Note::queued();
                    note.write(path).map_err(|_| CodexReason::AttemptRecord)?;
                }
                if !overdue(socket, session, recorded_ms(path)).map_err(failed)? {
                    return Ok(Fate::Unread);
                }
                note.withdrawing = true;
                note.write(path).map_err(|_| CodexReason::AttemptRecord)?;
                if queue_delete(socket, session.as_str(), &item.id).map_err(failed)? {
                    return Ok(Fate::Withdrawn);
                }
                // It left for a turn after the listing.
                note.queued = true;
                note.withdrawing = false;
                note.write(path).map_err(|_| CodexReason::AttemptRecord)?;
                Ok(Fate::Read)
            }
            Scan::Absent if note.queued && !note.withdrawing => Ok(Fate::Read),
            Scan::Absent | Scan::Cut => {
                let found = self
                    .history(
                        socket,
                        session,
                        client_id,
                        recorded_ms(path),
                        scan == Scan::Absent,
                        deadline,
                        &|item| has_client_message_id(item, client_id),
                    )
                    .map_err(failed)?;
                match found {
                    Search::Found(_) => Ok(Fate::Read),
                    Search::Unfinished(_) => Err(CodexReason::SearchUnfinished),
                    Search::Absent => {
                        let known = note.clone();
                        let fate = note.gone(crate::now_ms());
                        if note != known {
                            note.write(path).map_err(|_| CodexReason::AttemptRecord)?;
                        }
                        fate
                    }
                }
            }
        }
    }

    /// Searches history from where the last unfinished search stopped, and remembers
    /// where this one does.
    pub(super) fn history(
        &self,
        socket: &mut WebSocket<UnixStream>,
        session: &SessionId,
        client_id: &str,
        recorded_ms: Option<i64>,
        queue_read: bool,
        deadline: Instant,
        is_it: &dyn Fn(&Value) -> bool,
    ) -> Result<Search, RpcError> {
        let resume = self
            .cursors
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(client_id)
            .cloned();
        let result = search_history(
            socket,
            session,
            recorded_ms,
            resume,
            queue_read,
            deadline,
            is_it,
        );
        self.remember(client_id, &result);
        result
    }

    /// Connects to the app server that holds an attempt's queue.
    pub(super) fn attempt_link(&self, attempt: &CodexAttempt) -> Result<Opened, CodexReason> {
        self.open_home(attempt.home.as_deref(), MAX_FRAME_BYTES)
            .map_err(|error| error.reason())
    }
}

/// Whether an item submitted at `since_ms` has waited so long that it is taken back.
pub(super) fn overdue(
    socket: &mut WebSocket<UnixStream>,
    session: &SessionId,
    since_ms: Option<i64>,
) -> Result<bool, RpcError> {
    let waited = since_ms
        .and_then(|at| u64::try_from(crate::now_ms().saturating_sub(at)).ok())
        .map_or(Duration::ZERO, Duration::from_millis);
    Ok(waited >= UNREAD_LIMIT
        || (waited >= UNREAD_IN_TURN
            && matches!(
                newest_turn(socket, session.as_str())?,
                Turn::Running(_) | Turn::Open(_)
            )))
}
