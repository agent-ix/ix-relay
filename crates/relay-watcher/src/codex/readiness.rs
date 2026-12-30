// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Agent-IX
//! Whether a Codex thread would read new mail next.
//!
//! A thread the daemon holds reports its own state. A Codex process without a control
//! socket shares only its stores with the daemon: its running turn shows as a newest
//! turn without a completion time, and so does a turn that ended with its process, which
//! Herdr's view of the pane tells apart.

use std::{
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    time::Duration,
};

use ix_trace_rs::implements;
use relay_core::SessionId;
use tungstenite::WebSocket;

use super::{
    CodexDeliverer, MAX_FRAME_BYTES, Opened, RowsResult, RpcError, ThreadParams, TurnRow,
    queue_admin::{Unread, clear_leftovers},
    rpc,
    wire::{ThreadReadParams, ThreadReadResult, ThreadStatus},
};
use crate::{
    deliver::{Readiness, RunningTurn},
    herdr::{AgentGet, AgentStatus, PaneJob, ProcessError},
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
    /// completion time. Its id is given when there is one.
    Open(Option<String>),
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
        (_, turn) => Turn::Open(turn.and_then(|turn| turn.id)),
    })
}

/// One thread's answer, before the unread items are weighed.
#[derive(Debug)]
pub(super) struct Probe {
    unread: Unread,
    turn: Readiness,
    /// The connection, when the daemon can take new input on it now.
    opened: Option<Opened>,
}

struct Question {
    asked: CodexDeliverer,
    home: Option<PathBuf>,
    session: SessionId,
    order_waiting: bool,
    pane: PaneJob,
}

impl Question {
    fn answer(self) -> Result<Probe, String> {
        let mut opened = self
            .asked
            .open_home(self.home.as_deref(), MAX_FRAME_BYTES)
            .map_err(|error| error.to_string())?;
        let socket = &mut opened.socket;
        let thread = self.session.as_str();
        let unread = clear_leftovers(
            socket,
            thread,
            &self.asked.state_dir,
            crate::now_ms(),
            self.order_waiting,
        )?;
        let turn = newest_turn(socket, thread).map_err(|error| error.to_string())?;
        let turn = match turn {
            Turn::Idle => Readiness::Ready,
            Turn::Running(id) => Readiness::Busy(id.map(RunningTurn::Loaded)),
            Turn::Completed => embedded((self.pane)(), &self.session, Readiness::Ready, None),
            Turn::Open(id) => embedded((self.pane)(), &self.session, Readiness::Busy(None), id),
        };
        let takes_input = matches!(
            turn,
            Readiness::Ready | Readiness::Busy(Some(RunningTurn::Loaded(_)))
        );
        Ok(Probe {
            opened: (unread.items == 0 && takes_input).then_some(opened),
            unread,
            turn,
        })
    }
}

/// The state of a session only its own process runs. Herdr's view of the pane decides an
/// open turn and shows a session that is gone; `recorded` is what the turn record alone
/// says, and `turn` the id of an open turn.
#[implements("FR-075-AC-13")]
pub(super) fn embedded(
    seen: Result<Option<AgentGet>, ProcessError>,
    session: &SessionId,
    recorded: Readiness,
    turn: Option<String>,
) -> Readiness {
    let gone = || Readiness::Held("the session is not in its pane".into());
    let Ok(seen) = seen else {
        return recorded;
    };
    let Some(seen) = seen else {
        return gone();
    };
    match (seen.session_id, seen.status) {
        (None, _) => recorded,
        (Some(live), _) if live != *session => gone(),
        _ if recorded == Readiness::Ready => Readiness::Ready,
        (_, AgentStatus::Idle | AgentStatus::Done) => Readiness::Ready,
        (_, AgentStatus::Working) => Readiness::Busy(Some(RunningTurn::Embedded(turn))),
        (_, AgentStatus::Blocked | AgentStatus::Unknown) => Readiness::Busy(None),
    }
}

impl CodexDeliverer {
    /// Whether `session` would read new mail next. Relay items an earlier watcher left
    /// unread on it are cleared on the way. `home` is the home the lane works in.
    #[implements("FR-075-AC-13", "FR-075-AC-15")]
    pub(crate) fn readiness(
        &self,
        session: &SessionId,
        home: Option<&Path>,
        pane: &dyn Fn() -> PaneJob,
        order_waiting: &mut dyn FnMut() -> bool,
    ) -> Readiness {
        let key = self.thread_key(session, home);
        let clear_orders = {
            let mut waiting = self.lock_order_leftovers();
            waiting.remove(&key) && order_waiting()
        };
        let question = Question {
            asked: self.clone(),
            home: home.map(Path::to_owned),
            session: session.clone(),
            order_waiting: clear_orders,
            pane: pane(),
        };
        let answer = self
            .probes
            .ask(&key, self.look_every(home), move || question.answer());
        match answer {
            None => Readiness::Held("Codex has not said yet whether a turn runs".into()),
            Some(Err(why)) => Readiness::Unreachable(why),
            Some(Ok(probe)) if probe.unread.items > 0 => {
                if probe.unread.orders {
                    self.lock_order_leftovers().insert(key);
                }
                Readiness::Held("an earlier message waits unread in its Codex queue".into())
            }
            Some(Ok(probe)) => {
                if let Some(opened) = probe.opened {
                    self.keep_opened(key, opened);
                }
                probe.turn
            }
        }
    }
}
