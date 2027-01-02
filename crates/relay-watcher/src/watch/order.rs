// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! What reaches a Codex thread that is in a turn (FR-075-AC-16, FR-075-AC-17).
//!
//! Mail waits for the end of the turn. The one exception is decided by the message's
//! typed event kind: a lane that works on a replaced assignment must hear the new one now.

use ix_trace_rs::implements;
use relay_core::{EventKind, PaneId, SessionId};

use super::{Inbox, LaneHome, OrderPop, Outcome, Via, conclude, exact_process};
use crate::{
    deliver::{BatchTarget, Deliverer, Readiness, RunningTurn},
    episodes::Notice,
    herdr::Herdr,
    watch::PoppedBatch,
};

/// The event kinds that may enter a running turn. Every other kind waits for its end.
// Managed R04 requires an operation-scoped qualified Runtime capability. This
// adapter has no such capability and cannot obtain it from a typed envelope.
const INTO_RUNNING_TURN: &[EventKind] = &[];

/// Asks whether a Codex lead would read new mail next. `None`: it would, hand it over.
/// Otherwise what was done instead; ordinary mail then stays in the inbox.
#[implements("FR-075-AC-13", "FR-075-AC-16")]
pub(super) fn before_hand_over<H: Herdr + Deliverer>(
    herdr: &H,
    lead: &str,
    kind: &str,
    pane: &PaneId,
    (session, home): (Option<&SessionId>, &LaneHome),
    inbox: &mut impl Inbox,
    app_server_reachable: &mut bool,
) -> Option<Outcome> {
    let session = session?;
    let path = home.path.as_deref();
    let readiness =
        herdr.codex_readiness(lead, session, path, &|| herdr.get_job(pane), &mut || {
            inbox.order_waiting()
        });
    let in_turn = || Outcome::CodexWaiting {
        why: "the lane is in a turn".into(),
    };
    let turn = match readiness {
        Readiness::Ready => {
            *app_server_reachable = true;
            return None;
        }
        Readiness::Unreachable(why) => {
            return Some(Outcome::CodexWaiting {
                why: format!("the Codex daemon did not answer: {why}"),
            });
        }
        Readiness::Held(why) => return Some(Outcome::CodexWaiting { why }),
        Readiness::Busy(None) => return Some(in_turn()),
        Readiness::Busy(Some(turn)) => turn,
    };
    let lane = Lane {
        lead,
        kind,
        pane,
        session,
        home,
    };
    Some(into_turn(herdr, &lane, &turn, inbox).unwrap_or_else(in_turn))
}

struct Lane<'a> {
    lead: &'a str,
    kind: &'a str,
    pane: &'a PaneId,
    session: &'a SessionId,
    home: &'a LaneHome,
}

/// Puts the lane's current assignment order into its running turn; `None` when there is
/// none, or it may not go now. The order is taken out of the inbox only once the lane's live
/// process is verified, so that it keeps its place there until then.
#[implements("FR-075-AC-16", "FR-075-AC-17", "FR-081-AC-5", "FR-082-AC-3")]
fn into_turn<H: Herdr + Deliverer>(
    herdr: &H,
    lane: &Lane<'_>,
    turn: &RunningTurn,
    inbox: &mut impl Inbox,
) -> Option<Outcome> {
    if !herdr.order_due(lane.lead) || !inbox.order_waiting() {
        return None;
    }
    if let Err(why) = exact_process(herdr, lane.pane, Some(lane.session), lane.home) {
        return Some(Outcome::CodexWaiting {
            why: format!("the lane is in a turn, and its order waits: {why}"),
        });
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
    if !allowed {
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
    let result = herdr.order_prepared(
        &target,
        lane.home.path.as_deref(),
        (turn, lane.pane),
        &mut prepare,
    );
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
        (Via::Codex, Notice::Done),
        inbox,
        &target,
        &batch,
        result,
        &[],
    ))
}

#[cfg(test)]
mod tests {
    use ix_trace_rs::trace;

    use super::*;

    #[test]
    #[trace("FR-075-AC-16", "FR-075-AC-17")]
    fn every_event_kind_holds_without_qualified_running_turn_authority() {
        for kind in EventKind::ALL {
            assert!(!INTO_RUNNING_TURN.contains(&kind), "{kind:?}");
        }
    }
}
