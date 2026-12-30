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
    CodexAttempt, CodexDeliverer, CodexReason, PENDING_RENEW_LEASE, PoisonError, QueueServer,
    RpcError, Scan, Search, find_queued, has_client_message_id, initialize, queue_delete,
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
/// The least time between two checks that start a role app server of their own.
const ROLE_CHECK_EVERY: Duration = Duration::from_secs(10);

/// What the watcher knows about an attempt beyond its record, in a file next to it. The
/// record itself is written once, because its modification time is the attempt time.
#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Note {
    /// The queue accepted the item.
    #[serde(default)]
    queued: bool,
    /// The item's removal was requested.
    #[serde(default)]
    withdrawing: bool,
    /// The turn the batch was steered into, when it did not go through the queue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    steered: Option<String>,
}

impl Note {
    pub(super) fn queued() -> Self {
        Self {
            queued: true,
            ..Self::default()
        }
    }

    pub(super) fn steered(turn: &str) -> Self {
        Self {
            steered: Some(turn.to_owned()),
            ..Self::default()
        }
    }

    pub(super) fn path(attempt: &Path) -> PathBuf {
        attempt.with_extension("note")
    }

    /// An absent or unreadable note says nothing: history is searched instead.
    fn read(attempt: &Path) -> Self {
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
    /// It is in neither queue nor history after a removal or a steer whose answer was
    /// lost.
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
    ) -> Vec<Settlement> {
        attempts
            .into_iter()
            .map(|(path, attempt)| self.settle_one(path, attempt))
            .collect()
    }

    fn settle_one(&self, path: PathBuf, attempt: CodexAttempt) -> Settlement {
        let mut settlement = attempt.settlement(
            SettleAction::Renew(PENDING_RENEW_LEASE),
            "Codex has not read the batch yet; retaining it",
        );
        let Ok(session) = attempt.session.parse::<SessionId>() else {
            return settlement;
        };
        let every = if attempt.home.is_some() {
            ROLE_CHECK_EVERY
        } else {
            Duration::ZERO
        };
        if attempt.fleet.is_some() {
            return self.settle_fleet(path, &attempt, &session, every);
        }
        let key = attempt.client_message_id.clone();
        let (asked, thread) = (self.clone(), session.clone());
        let fate = self
            .fates
            .ask(&key, every, move || asked.fate(&path, &attempt, &thread));
        let (code, reason) = match fate {
            None => return settlement,
            Some(Fate::Unread) => (CodexCode::Queued, None),
            Some(Fate::Read) => {
                settlement.action = SettleAction::AckQueued;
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
                settlement.why = "the batch is in neither the Codex queue nor its history".into();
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

    fn fate(&self, path: &Path, attempt: &CodexAttempt, session: &SessionId) -> Fate {
        self.check(path, attempt, session)
            .unwrap_or_else(Fate::Unresolved)
    }

    #[implements("FR-075-AC-3", "FR-075-AC-14")]
    fn check(
        &self,
        path: &Path,
        attempt: &CodexAttempt,
        session: &SessionId,
    ) -> Result<Fate, CodexReason> {
        let (_server, mut socket) = self.attempt_socket(attempt.home.as_deref())?;
        let failed = |error: RpcError| error.reason();
        let mut note = Note::read(path);
        let deadline = Instant::now() + self.search_budget;
        let client_id = attempt.client_message_id.as_str();
        let scan = find_queued(&mut socket, session, client_id, deadline).map_err(failed)?;
        match scan {
            Scan::Found(item) => {
                if !overdue(&mut socket, session, recorded_ms(path)).map_err(failed)? {
                    return Ok(Fate::Unread);
                }
                note.withdrawing = true;
                note.write(path).map_err(|_| CodexReason::AttemptRecord)?;
                if queue_delete(&mut socket, session.as_str(), &item.id).map_err(failed)? {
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
                        &mut socket,
                        session,
                        client_id,
                        recorded_ms(path),
                        scan == Scan::Absent,
                        deadline,
                        &|item| has_client_message_id(item, client_id),
                    )
                    .map_err(failed)?;
                Ok(match found {
                    Search::Found(_) => Fate::Read,
                    Search::Unfinished(_) => Fate::Unresolved(CodexReason::SearchUnfinished),
                    Search::Absent if note.withdrawing => Fate::Lost,
                    Search::Absent => match &note.steered {
                        Some(turn) if !runs(&mut socket, session, turn).map_err(failed)? => {
                            Fate::Lost
                        }
                        _ => Fate::Unresolved(CodexReason::NotFound),
                    },
                })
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
    pub(super) fn attempt_socket(
        &self,
        home: Option<&Path>,
    ) -> Result<(Option<QueueServer>, WebSocket<UnixStream>), CodexReason> {
        let server = home
            .map(QueueServer::start)
            .transpose()
            .map_err(|_| CodexReason::NoResponse)?;
        let endpoint = server
            .as_ref()
            .map_or(self.socket_path.as_path(), QueueServer::socket);
        let mut socket = self
            .connect(endpoint)
            .map_err(|_| CodexReason::NoResponse)?;
        initialize(&mut socket, home).map_err(|why| why.reason())?;
        if home.is_some_and(|home| !QueueServer::matches_home(socket.get_ref(), home)) {
            return Err(CodexReason::ResponseMalformed);
        }
        Ok((server, socket))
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
                Turn::Running(_) | Turn::Open
            )))
}

/// Whether the daemon still runs the turn `turn`.
fn runs(
    socket: &mut WebSocket<UnixStream>,
    session: &SessionId,
    turn: &str,
) -> Result<bool, RpcError> {
    Ok(match newest_turn(socket, session.as_str())? {
        Turn::Running(None) => true,
        Turn::Running(Some(running)) => running == turn,
        Turn::Idle | Turn::Completed | Turn::Open => false,
    })
}
