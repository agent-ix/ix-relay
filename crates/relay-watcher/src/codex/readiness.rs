// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Agent-IX
//! Whether a Codex thread would read new mail next.
//!
//! A thread the daemon holds reports its own state. A Codex process without a control
//! socket shares only its stores with the daemon: its running turn shows as a newest
//! turn without a completion time, and so does a turn that ended with its process, which
//! Herdr's view of the pane tells apart.

use std::{os::unix::net::UnixStream, path::PathBuf, time::Duration};

use ix_trace_rs::implements;
use relay_core::SessionId;
use tungstenite::WebSocket;

use super::{
    CodexDeliverer, RowsResult, RpcError, ThreadParams, TurnRow, initialize, open,
    queue_admin::{Unread, clear_leftovers},
    rpc,
    wire::{ThreadReadParams, ThreadReadResult, ThreadStatus},
};
use crate::{
    deliver::{Readiness, RunningTurn},
    herdr::{AgentStatus, PaneJob},
};

/// How old an answer may be when it is used: longer than the watcher's retry interval, so
/// that a daemon slower than one tick's wait still answers. A turn that started or ended
/// since is caught when the mail is sent, or by its settlement.
pub(super) const FRESH: Duration = Duration::from_secs(10);

/// What the daemon and its stores say about a thread's turns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Turn {
    /// None runs on a thread the daemon holds.
    Idle,
    /// The daemon does not hold the thread, and its newest turn completed.
    Completed,
    /// The daemon runs one, with this id when it named it.
    Running(Option<String>),
    /// The daemon does not hold the thread, and its newest turn, when it has one, has no
    /// completion time.
    Open,
}

/// Reads the state of `thread`'s newest turn.
#[implements("FR-075-AC-13")]
pub(super) fn newest_turn(
    socket: &mut WebSocket<UnixStream>,
    thread: &str,
) -> Result<Turn, RpcError> {
    let read = ThreadReadParams { thread_id: thread };
    let status = match rpc::<_, ThreadReadResult>(socket, "thread/read", &read) {
        Ok(result) => result.thread.status,
        // A thread the daemon knows nothing about.
        Err(RpcError::Rejected(_)) => ThreadStatus::NotLoaded,
        Err(error) => return Err(error),
    };
    if matches!(status, ThreadStatus::Idle | ThreadStatus::Other) {
        return Ok(Turn::Idle);
    }
    let newest = ThreadParams {
        thread_id: thread,
        limit: 1,
        items_view: Some("summary"),
        cursor: None,
    };
    let turn = match rpc::<_, RowsResult<TurnRow>>(socket, "thread/turns/list", &newest) {
        Ok(page) => page.data.into_iter().next(),
        Err(RpcError::Rejected(_)) => None,
        Err(error) => return Err(error),
    };
    Ok(match (status, turn) {
        (ThreadStatus::Active, turn) => Turn::Running(
            turn.filter(|turn| turn.completed_at.is_none())
                .and_then(|turn| turn.id),
        ),
        (_, Some(turn)) if turn.completed_at.is_some() => Turn::Completed,
        _ => Turn::Open,
    })
}

/// One thread's answer, before the unread items are weighed.
#[derive(Debug)]
pub(super) struct Probe {
    unread: Unread,
    turn: Readiness,
}

struct Question {
    endpoint: PathBuf,
    state_dir: PathBuf,
    session: SessionId,
    order_waiting: bool,
    pane: PaneJob,
}

impl Question {
    fn answer(self) -> Result<Probe, String> {
        let mut socket = open(&self.endpoint).map_err(|error| error.to_string())?;
        initialize(&mut socket, None).map_err(|error| error.to_string())?;
        let thread = self.session.as_str();
        let unread = clear_leftovers(
            &mut socket,
            thread,
            &self.state_dir,
            crate::now_ms(),
            self.order_waiting,
        )?;
        let turn = newest_turn(&mut socket, thread).map_err(|error| error.to_string())?;
        let turn = match turn {
            Turn::Idle => Readiness::Ready,
            Turn::Running(id) => Readiness::Busy(id.map(RunningTurn::Loaded)),
            Turn::Completed => embedded(self.pane, &self.session, Readiness::Ready),
            Turn::Open => embedded(self.pane, &self.session, Readiness::Busy(None)),
        };
        Ok(Probe { unread, turn })
    }
}

/// The state of a session only its own process runs. Herdr's view of the pane decides an
/// open turn and shows a session that is gone; `recorded` is what the turn record alone
/// says.
#[implements("FR-075-AC-13")]
fn embedded(pane: PaneJob, session: &SessionId, recorded: Readiness) -> Readiness {
    let Ok(seen) = pane() else {
        return recorded;
    };
    let Some(seen) = seen else {
        return Readiness::Held;
    };
    match (seen.session_id, seen.status) {
        (None, _) => recorded,
        (Some(live), _) if live != *session => Readiness::Held,
        _ if recorded == Readiness::Ready => Readiness::Ready,
        (_, AgentStatus::Idle | AgentStatus::Done) => Readiness::Ready,
        (_, AgentStatus::Working) => Readiness::Busy(Some(RunningTurn::Embedded)),
        (_, AgentStatus::Blocked | AgentStatus::Unknown) => Readiness::Busy(None),
    }
}

impl CodexDeliverer {
    /// Whether `session` would read new mail next. Relay items an earlier watcher left
    /// unread on it are cleared on the way.
    #[implements("FR-075-AC-13", "FR-075-AC-15")]
    pub(crate) fn readiness(
        &self,
        session: &SessionId,
        pane: &dyn Fn() -> PaneJob,
        order_waiting: &mut dyn FnMut() -> bool,
    ) -> Readiness {
        let key = session.as_str();
        let clear_orders = {
            let mut waiting = self.lock_order_leftovers();
            waiting.remove(key) && order_waiting()
        };
        let question = Question {
            endpoint: self.socket_path.clone(),
            state_dir: self.state_dir.clone(),
            session: session.clone(),
            order_waiting: clear_orders,
            pane: pane(),
        };
        let answer = self
            .probes
            .ask(key, Duration::ZERO, move || question.answer());
        match answer {
            None => Readiness::Held,
            Some(Err(why)) => Readiness::Unreachable(why),
            Some(Ok(probe)) if probe.unread.items > 0 => {
                if probe.unread.orders {
                    self.lock_order_leftovers().insert(key.to_owned());
                }
                Readiness::Held
            }
            Some(Ok(probe)) => probe.turn,
        }
    }
}
