// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! What reaches a Codex thread that is in a turn (FR-075-AC-16, FR-075-AC-17).
//!
//! Mail waits for the end of the turn. The one exception is decided by the message's
//! typed event kind: a lane that works on a replaced assignment must hear the new one now.

use ix_trace_rs::implements;
use relay_core::{EventKind, PaneId, SessionId, receipts::DeliveryEvidence};

use super::{Inbox, OrderPop, Outcome, Via, conclude, session_matches};
use crate::{
    deliver::{
        BatchTarget, DeliverError, Deliverer, Preparation, Readiness, RunningTurn, prepared_text,
    },
    episodes::Notice,
    herdr::{AgentStatus, Composer, Herdr},
    watch::PoppedBatch,
};

/// The event kinds that may enter a running turn. Every other kind waits for its end.
const INTO_RUNNING_TURN: &[EventKind] = &[EventKind::AssignmentOrder];

/// Asks whether a Codex lead would read new mail next. `None`: it would, hand it over.
/// Otherwise what was done instead; ordinary mail then stays in the inbox.
#[implements("FR-075-AC-13", "FR-075-AC-16")]
pub(super) fn before_hand_over<H: Herdr + Deliverer>(
    herdr: &H,
    lead: &str,
    kind: &str,
    pane: &PaneId,
    session: Option<&SessionId>,
    inbox: &mut impl Inbox,
) -> Option<Outcome> {
    let session = session?;
    let readiness = herdr.codex_readiness(lead, session, &|| herdr.get_job(pane), &mut || {
        inbox.order_waiting()
    });
    let turn = match readiness {
        Readiness::Ready => return None,
        Readiness::Unreachable(why) => {
            return Some(Outcome::SocketWaiting {
                why: format!("the Codex daemon did not answer: {why}"),
            });
        }
        Readiness::Held | Readiness::Busy(None) => return Some(Outcome::SocketHeldQuiet),
        Readiness::Busy(Some(turn)) => turn,
    };
    let lane = Lane {
        lead,
        kind,
        pane,
        session,
    };
    Some(into_turn(herdr, &lane, &turn, inbox).unwrap_or(Outcome::SocketHeldQuiet))
}

struct Lane<'a> {
    lead: &'a str,
    kind: &'a str,
    pane: &'a PaneId,
    session: &'a SessionId,
}

/// Puts the lane's current assignment order into its running turn; `None` when there is
/// none, or it may not go now.
#[implements("FR-075-AC-16", "FR-075-AC-17", "FR-081-AC-5")]
fn into_turn<H: Herdr + Deliverer>(
    herdr: &H,
    lane: &Lane<'_>,
    turn: &RunningTurn,
    inbox: &mut impl Inbox,
) -> Option<Outcome> {
    if !herdr.order_due(lane.lead) {
        return None;
    }
    let batch = match inbox.pop_order() {
        OrderPop::Absent => return None,
        OrderPop::Failed(why) => return Some(Outcome::PopFailed(why)),
        OrderPop::Refused(why) => {
            eprintln!(
                "relay-watcher: {}: an assignment order waits for the end of the turn: {why}",
                lane.lead
            );
            herdr.order_unsent(lane.lead);
            return None;
        }
        OrderPop::Popped(batch) => batch,
    };
    let allowed = batch
        .messages
        .iter()
        .all(|message| INTO_RUNNING_TURN.contains(&message.event_kind()));
    if !allowed || herdr.order_sending(lane.lead).is_err() {
        inbox.requeue(&batch);
        return None;
    }
    let target = BatchTarget {
        lead: lane.lead,
        kind: lane.kind,
        batch: batch.batch,
        session: Some(lane.session),
        senders: &batch.senders,
    };
    let mut prepared = None;
    let mut preparation_failed = None;
    let mut prepare = || {
        let snapshot = match inbox.prepare(&batch) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                preparation_failed = Some(error.to_string());
                return Err(error);
            }
        };
        let text = snapshot.as_ref().map_or_else(
            || Some(batch.rendered.clone()),
            |snapshot| (!snapshot.messages.is_empty()).then(|| inbox.render_prepared(snapshot)),
        );
        prepared = snapshot;
        Ok(text.map(Into::into))
    };
    let (via, result) = match turn {
        RunningTurn::Loaded(id) => (Via::Codex, herdr.steer_prepared(&target, id, &mut prepare)),
        RunningTurn::Embedded => (
            Via::Terminal,
            type_into(herdr, lane.pane, lane.session, &mut prepare),
        ),
    };
    if matches!(result, Err(DeliverError::NotSent(_))) {
        herdr.order_unsent(lane.lead);
    }
    if let Some(why) = preparation_failed {
        return Some(Outcome::PreparationFailed { why });
    }
    let batch = match prepared {
        Some(snapshot) if snapshot.messages.is_empty() => {
            return Some(Outcome::Withheld {
                suppressed: snapshot.suppressed,
                retained: snapshot.withheld,
            });
        }
        Some(snapshot) => PoppedBatch {
            messages: snapshot.messages,
            ..batch.clone()
        },
        None => batch.clone(),
    };
    Some(conclude(
        herdr,
        lane.lead,
        (via, Notice::Done),
        inbox,
        &target,
        &batch,
        result,
    ))
}

/// Types an order into the turn of a Codex process that has no control socket: only when
/// its input line is empty and, at the last moment, the registered session works there.
#[implements("FR-075-AC-17")]
fn type_into<H: Herdr + Deliverer>(
    herdr: &H,
    pane: &PaneId,
    session: &SessionId,
    prepare: &mut Preparation<'_>,
) -> Result<DeliveryEvidence, DeliverError> {
    let refuse = |why: &str| Err(DeliverError::NotSent(why.to_owned()));
    match herdr.composer(pane) {
        Composer::Empty => {}
        Composer::Draft => return refuse("the Codex input line holds a draft"),
        Composer::Unreadable => return refuse("the Codex input line cannot be read"),
    }
    let text = prepared_text(prepare)?;
    match herdr.get_now(pane) {
        Ok(Some(live)) if !session_matches(Some(session), live.session_id.as_ref()) => {
            return refuse("another session is in the pane");
        }
        Ok(Some(live)) if live.status == AgentStatus::Working => {}
        Ok(_) => return refuse("the session is not working in its pane"),
        Err(error) => return refuse(&format!("the pane cannot be read: {error}")),
    }
    herdr
        .type_order(pane, &text)
        .map(|()| DeliveryEvidence::HerdrPrompt)
}

#[cfg(test)]
mod tests {
    use ix_trace_rs::trace;

    use super::*;

    #[test]
    #[trace("FR-075-AC-16")]
    fn only_assignment_orders_enter_a_running_turn() {
        for kind in EventKind::ALL {
            assert_eq!(
                INTO_RUNNING_TURN.contains(&kind),
                kind == EventKind::AssignmentOrder,
                "{kind:?}"
            );
        }
    }
}
