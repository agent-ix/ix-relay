// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Agent-IX
//! An assignment order put into a running Codex turn, and the evidence that it was read.
//!
//! Codex takes such input at the next tool boundary, and shows it only among the turn's
//! full items: the short form of a turn holds nothing but the input that started it. Input
//! that came through `turn/steer` carries the relay's client id. Typed input carries an id
//! of the terminal's own, so it is known by the relay header, which states the sender, the
//! sent time, the age and the time of the check.
//!
//! While the turn runs, input that is not there yet proves nothing. Once the turn is over
//! and the order stays out of every turn that could hold it, it was never read.

use std::{
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    sync::PoisonError,
    time::{Duration, Instant},
};

use ix_trace_rs::implements;
use relay_core::{
    PaneId, SessionId,
    codex_status::{CodexCode, CodexReason},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tungstenite::WebSocket;

use super::{
    CodexAttempt, CodexDeliverer, PAGE_LIMIT, Refusal, RowsResult, RpcError, Search, ThreadParams,
    TurnRow, TurnSteerParams, TurnSteerResult, completed_before, has_client_message_id,
    link::Opened,
    off_tick::Ran,
    readiness::{Turn, embedded, newest_turn},
    recorded_ms, remove_attempt, rpc,
    unread::{Fate, Note},
    wire::{ItemRow, ItemsParams, QueueInput},
    write_attempt,
};
use crate::{
    deliver::{BatchTarget, DeliverError, Preparation, Readiness, RunningTurn, prepared_text},
    herdr::{AgentStatus, Composer, OrderPane},
};

/// Items requested per page of one turn.
const ITEM_PAGE: u32 = 20;
/// The largest answer accepted when a turn's items are read: one item can hold the whole
/// output of a command.
const ITEM_FRAME_BYTES: usize = 64 * 1024 * 1024;
/// How long after its authority was checked an order may still be typed.
const TYPE_WITHIN: Duration = Duration::from_secs(5);

/// The terminal calls for the pane an order goes to, when this host can make them.
pub(crate) type Panes<'a> = &'a dyn Fn(&PaneId) -> Option<Box<dyn OrderPane>>;

/// What an attempt record keeps about an order put into a running turn.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct OrderAttempt {
    /// The turn that ran, when its id was known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    turn: Option<String>,
    /// The lane's pane: Herdr's view of it tells whether a turn still runs that the
    /// daemon cannot see.
    pub(super) pane: PaneId,
    /// The relay header of an order that was typed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) header: Option<String>,
}

impl OrderAttempt {
    /// Whether `item` of a turn is this order.
    fn is_in(&self, item: &Value, client_id: &str) -> bool {
        let Some(header) = &self.header else {
            return has_client_message_id(item, client_id);
        };
        item.get("type").and_then(Value::as_str) == Some("userMessage")
            && item
                .get("content")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|input| input.get("text").and_then(Value::as_str))
                .any(|text| text.contains(header.as_str()))
    }
}

/// The relay header of the message in `text`.
fn header(text: &str) -> Option<String> {
    relay_core::rendered_messages(text)
        .first()
        .map(|message| message.signature.to_owned())
}

/// How one order reaches its turn.
enum Way {
    Steer(Box<Opened>, String),
    Type(Box<dyn OrderPane>),
}

/// One order on its way, on a thread of its own.
struct Sending {
    asked: CodexDeliverer,
    session: SessionId,
    lead: String,
    client_id: String,
    marker: PathBuf,
    text: String,
    prepared: Instant,
}

impl CodexDeliverer {
    /// Puts one order into the turn `turn` of the target's thread, by `turn/steer` when the
    /// daemon runs the turn and by typing it when only its terminal reaches it. Every call
    /// to Codex and Herdr runs outside the tick.
    #[implements("FR-075-AC-15", "FR-075-AC-17", "FR-081-AC-5")]
    pub(crate) fn order(
        &self,
        target: &BatchTarget<'_>,
        home: Option<&Path>,
        (turn, pane): (&RunningTurn, &PaneId),
        panes: Panes<'_>,
        prepare: &mut Preparation<'_>,
    ) -> Result<(), DeliverError> {
        let result = self.order_into(target, home, (turn, pane), panes, prepare);
        if matches!(result, Err(DeliverError::NotSent(_))) {
            self.floor.unsent(target.lead);
        }
        result
    }

    fn order_into(
        &self,
        target: &BatchTarget<'_>,
        home: Option<&Path>,
        (turn, pane): (&RunningTurn, &PaneId),
        panes: Panes<'_>,
        prepare: &mut Preparation<'_>,
    ) -> Result<(), DeliverError> {
        let not_sent = DeliverError::NotSent;
        let home = self.lane_home(home);
        let session = target
            .session
            .ok_or_else(|| not_sent("Codex registration has no verified session id".into()))?;
        let (way, id) = match turn {
            RunningTurn::Loaded(id) => {
                let opened = self
                    .opened(session, &home)
                    .map_err(|refused| refused.error)?;
                (Way::Steer(Box::new(opened), id.clone()), Some(id.clone()))
            }
            RunningTurn::Embedded(id) => (
                Way::Type(self.typeable((session, pane), panes)?),
                id.clone(),
            ),
        };
        let text = prepared_text(prepare)?;
        let prepared = Instant::now();
        let typed = match way {
            Way::Steer(..) => None,
            Way::Type(_) => Some(
                header(&text).ok_or_else(|| not_sent("the order has no relay header".into()))?,
            ),
        };
        self.floor
            .sending(target.lead, crate::now_ms())
            .map_err(not_sent)?;
        let client_id = self.client_message_id(target.lead, target.batch);
        let marker = self.attempt_path(target.lead, target.batch);
        let mut attempt = CodexAttempt::new(target, session, &client_id, &home, false);
        attempt.order = Some(OrderAttempt {
            turn: id,
            pane: pane.clone(),
            header: typed,
        });
        write_attempt(&marker, &attempt).map_err(not_sent)?;
        let sending = Sending {
            asked: self.clone(),
            session: session.clone(),
            lead: target.lead.to_owned(),
            client_id: client_id.clone(),
            marker: marker.clone(),
            text,
            prepared,
        };
        let unsent = |why: String| match remove_attempt(&marker) {
            Ok(()) => DeliverError::NotSent(why),
            // Its note says that it was not sent: the settlement returns it.
            Err(error) => DeliverError::Pending(format!("{why}; {error}")),
        };
        match self.sends.run(&client_id, move || {
            sending.send(way).map_err(|error| Refusal {
                error,
                observed: None,
            })
        }) {
            Ran::Done(Ok(())) => Ok(()),
            Ran::Done(Err(Refusal {
                error: DeliverError::NotSent(why),
                ..
            })) => Err(unsent(why)),
            Ran::Done(Err(Refusal { error, .. })) => Err(error),
            Ran::Unknown => Err(DeliverError::Pending("the order is being sent".into())),
            Ran::NotStarted => Err(unsent("too many Codex submissions run at once".into())),
        }
    }

    /// The terminal calls for one order, once the pane was seen to accept it: the slow
    /// part of the checks, before the order's authority is checked for the last time.
    fn typeable(
        &self,
        (session, pane): (&SessionId, &PaneId),
        panes: Panes<'_>,
    ) -> Result<Box<dyn OrderPane>, DeliverError> {
        let reach = || {
            panes(pane).ok_or_else(|| {
                DeliverError::NotSent("this transport cannot reach the terminal".into())
            })
        };
        let (first, thread) = (reach()?, session.clone());
        let looked = self
            .typeables
            .ask(&format!("{pane} {session}"), Duration::ZERO, move || {
                may_type(first.as_ref(), &thread)
            });
        match looked {
            Some(Ok(())) => reach(),
            Some(Err(why)) => Err(DeliverError::NotSent(why)),
            None => Err(DeliverError::Postponed(
                "Herdr has not shown the lane's input line yet".into(),
            )),
        }
    }

    /// What became of an order put into a running turn.
    #[implements("FR-075-AC-4", "FR-075-AC-17")]
    pub(super) fn check_order(
        &self,
        path: &Path,
        attempt: &CodexAttempt,
        order: &OrderAttempt,
        session: &SessionId,
        pane: Option<Box<dyn OrderPane>>,
    ) -> Result<Fate, CodexReason> {
        let mut note = Note::read(path);
        let known = note.clone();
        let mut opened = self
            .open_home(attempt.home.as_deref(), ITEM_FRAME_BYTES)
            .map_err(|error| error.reason())?;
        let socket = &mut opened.socket;
        // Before the search, so that a turn seen to be over was read to its end.
        let newest = newest_turn(socket, session.as_str()).map_err(|error| error.reason())?;
        if note.turn.is_none() {
            note.turn = order.turn.clone().or_else(|| match &newest {
                Turn::Open(id) => id.clone(),
                _ => None,
            });
        }
        let another = |id: &Option<String>| id.is_some() && note.turn.is_some() && *id != note.turn;
        let over = match &newest {
            Turn::Idle | Turn::Completed => true,
            Turn::Running(id) => another(id),
            Turn::Open(id) => {
                another(id)
                    || pane.is_some_and(|pane| {
                        matches!(
                            embedded(pane.state(), session, Readiness::Busy(None), None),
                            Readiness::Ready | Readiness::Held(_)
                        )
                    })
            }
        };
        let client_id = attempt.client_message_id.as_str();
        let found = self.find_input(
            socket,
            (session, client_id),
            (recorded_ms(path), note.turn.as_deref()),
            Instant::now() + self.search_budget,
            &|item| order.is_in(item, client_id),
        );
        let fate = match found {
            Ok(Search::Found(_)) => return Ok(Fate::Read),
            // There is no history to look in, so Herdr's word that it submitted the
            // prompt is all the evidence there will be.
            Err(RpcError::Rejected(_)) if note.prompted => return Ok(Fate::Read),
            Err(RpcError::Rejected(_)) => note.gone(crate::now_ms()),
            Err(error) => return Err(error.reason()),
            Ok(Search::Unfinished(_)) => Err(CodexReason::SearchUnfinished),
            Ok(Search::Absent) if over => note.gone(crate::now_ms()),
            Ok(Search::Absent) => {
                note.absent_since_ms = None;
                Err(CodexReason::NotFound)
            }
        };
        if note != known {
            note.write(path).map_err(|_| CodexReason::AttemptRecord)?;
        }
        fate
    }

    /// Looks among all items of the turns since the attempt, newest turn first and never
    /// before the turn `first`, for the one that `is_it` accepts. A search that runs out of
    /// time continues where it stopped, and one that found nothing reads only what a turn
    /// gained since.
    #[implements("FR-075-AC-17")]
    fn find_input(
        &self,
        socket: &mut WebSocket<UnixStream>,
        (session, client_id): (&SessionId, &str),
        (since_ms, first): (Option<i64>, Option<&str>),
        deadline: Instant,
        is_it: &dyn Fn(&Value) -> bool,
    ) -> Result<Search, RpcError> {
        let mut turns = Vec::new();
        let mut cursor = None;
        'pages: loop {
            let params = ThreadParams {
                thread_id: session.as_str(),
                limit: PAGE_LIMIT,
                items_view: Some("summary"),
                cursor: cursor.as_deref(),
            };
            let page: RowsResult<TurnRow> = rpc(socket, "thread/turns/list", &params)?;
            for turn in page.data {
                if since_ms.is_some_and(|since| completed_before(&turn, since)) {
                    break 'pages;
                }
                if turn.items.iter().any(is_it) {
                    return Ok(Search::Found(turn.id));
                }
                let last = turn.id.is_some() && turn.id.as_deref() == first;
                turns.extend(turn.id);
                if last {
                    break 'pages;
                }
            }
            cursor = page.next_cursor;
            if cursor.is_none() {
                break;
            }
            if Instant::now() >= deadline {
                return Ok(Search::Unfinished(None));
            }
        }
        for turn in turns {
            let mut cursor = self.item_cursor(client_id, &turn);
            loop {
                let params = ItemsParams {
                    thread_id: session.as_str(),
                    turn_id: &turn,
                    limit: ITEM_PAGE,
                    cursor: cursor.as_deref(),
                };
                let page: RowsResult<ItemRow> = match rpc(socket, "thread/items/list", &params) {
                    // A cursor may die with the daemon that gave it: start over.
                    Err(RpcError::Rejected(_)) if cursor.is_some() => {
                        self.forget(client_id);
                        return Ok(Search::Unfinished(None));
                    }
                    page => page?,
                };
                if page.data.iter().any(|row| is_it(&row.item)) {
                    return Ok(Search::Found(Some(turn)));
                }
                let Some(next) = page.next_cursor else {
                    break;
                };
                self.remember_item_cursor(client_id, &turn, &next);
                cursor = Some(next);
                if Instant::now() >= deadline {
                    return Ok(Search::Unfinished(None));
                }
            }
        }
        Ok(Search::Absent)
    }

    fn item_cursor(&self, client_id: &str, turn: &str) -> Option<String> {
        self.item_cursors
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(client_id)?
            .get(turn)
            .cloned()
    }

    fn remember_item_cursor(&self, client_id: &str, turn: &str, cursor: &str) {
        self.item_cursors
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(client_id.to_owned())
            .or_default()
            .insert(turn.to_owned(), cursor.to_owned());
    }
}

impl Sending {
    fn send(self, way: Way) -> Result<(), DeliverError> {
        match way {
            Way::Steer(opened, turn) => self.steer(*opened, &turn),
            Way::Type(pane) => self.type_into(pane.as_ref()),
        }
    }

    /// Records that the order certainly did not go out.
    fn refuse(&self, why: String) -> Result<(), DeliverError> {
        self.asked.floor.unsent(&self.lead);
        if let Err(error) = Note::unsent().write(&self.marker) {
            // History decides instead.
            eprintln!("relay-watcher: cannot note an order that was not sent: {error}");
        }
        Err(DeliverError::NotSent(why))
    }

    /// Adds the order to the turn `turn` that the daemon runs. The daemon refuses it when
    /// that turn has ended. A confirmed order is in the turn's input, so it counts as read.
    #[implements("FR-075-AC-17")]
    fn steer(self, mut opened: Opened, turn: &str) -> Result<(), DeliverError> {
        let params = TurnSteerParams {
            thread_id: self.session.as_str(),
            expected_turn_id: turn,
            input: [QueueInput::Text {
                text: &self.text,
                text_elements: [],
            }],
            client_user_message_id: &self.client_id,
        };
        match rpc::<_, TurnSteerResult>(&mut opened.socket, "turn/steer", &params) {
            Ok(result) if result.turn_id == turn => {
                if let Err(error) = Note::taken().write(&self.marker) {
                    eprintln!("relay-watcher: cannot note a taken Codex order: {error}");
                }
                self.asked
                    .report(CodexCode::Queued, None, Some(&self.session));
                Ok(())
            }
            Ok(_) => Err(DeliverError::Pending(
                "Codex took the order into another turn; waiting until that turn shows it".into(),
            )),
            Err(RpcError::Rejected(why)) => self.refuse(why),
            Err(error @ RpcError::Uncertain { .. }) => {
                self.asked.report(
                    CodexCode::AcceptanceUnknown,
                    Some(error.reason()),
                    Some(&self.session),
                );
                Err(DeliverError::Pending(format!(
                    "{error}; waiting until the turn shows the order, or ends without it"
                )))
            }
        }
    }

    /// Types the order, after one more look at the pane whose last step reads the input
    /// line. What Herdr answers is no evidence that Codex read it: its history is.
    #[implements("FR-075-AC-17")]
    fn type_into(self, pane: &dyn OrderPane) -> Result<(), DeliverError> {
        if let Err(why) = may_type(pane, &self.session) {
            return self.refuse(why);
        }
        if self.prepared.elapsed() > TYPE_WITHIN {
            return self.refuse("Herdr answered too slowly".into());
        }
        let why = match pane.type_order(&self.text) {
            Err(DeliverError::NotSent(why)) => return self.refuse(why),
            Err(error) => error.to_string(),
            Ok(()) => {
                if let Err(error) = Note::prompted().write(&self.marker) {
                    eprintln!("relay-watcher: cannot note a typed Codex order: {error}");
                }
                "Herdr submitted the order".into()
            }
        };
        Err(DeliverError::Pending(format!(
            "{why}; waiting until the turn shows the order, or ends without it"
        )))
    }
}

/// Whether an order may be typed into `pane` now: the registered session works there and,
/// read last because a person can start typing at any time, its input line is empty.
#[implements("FR-075-AC-17")]
fn may_type(pane: &dyn OrderPane, session: &SessionId) -> Result<(), String> {
    match pane.state() {
        Err(error) => return Err(format!("the pane cannot be read: {error}")),
        Ok(Some(live)) if live.session_id.as_ref().is_some_and(|id| id != session) => {
            return Err("another session is in the pane".into());
        }
        Ok(Some(live)) if live.session_id.is_some() && live.status == AgentStatus::Working => {}
        Ok(_) => return Err("the session is not working in its pane".into()),
    }
    match pane.composer() {
        Composer::Empty => Ok(()),
        Composer::Draft => Err("the Codex input line holds a draft".into()),
        Composer::Unreadable => Err("the Codex input line cannot be read".into()),
    }
}

#[cfg(test)]
mod tests {
    use ix_trace_rs::trace;
    use serde_json::json;

    use super::*;

    #[test]
    #[trace("FR-075-AC-17")]
    fn typed_input_is_known_by_its_header_and_steered_input_by_its_client_id() {
        let text = "[ix-relay] from a:b:plan (sent 2026-12-30T10:00:00Z; age 5s; checked at \
                    2026-12-30T10:00:05Z): take T-1";
        let message = |kind: &str, client: &str, text: &str| {
            json!({"type": kind, "id": "i", "clientId": client,
                   "content": [{"type": "text", "text": text}]})
        };
        let mut order = OrderAttempt {
            turn: None,
            pane: "w1:p1".parse().unwrap(),
            header: header(text),
        };
        assert!(order.header.is_some());
        assert!(order.is_in(&message("userMessage", "terminal", text), "ours"));
        let later = text.replace("age 5s", "age 9s");
        assert!(!order.is_in(&message("userMessage", "terminal", &later), "ours"));
        assert!(!order.is_in(&message("agentMessage", "terminal", text), "ours"));
        order.header = None;
        assert!(order.is_in(&message("userMessage", "ours", "anything"), "ours"));
        assert!(!order.is_in(&message("userMessage", "terminal", text), "ours"));
    }
}
