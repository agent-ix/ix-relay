// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Agent-IX
//! What became of a managed assignment the watcher put into a Codex queue.
//!
//! Exact timely native input may consume the original. Verified take-back fails it;
//! uncertain absence retains custody and its original deadline without restoration.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use ix_trace_rs::implements;
use relay_core::{
    BatchId, SessionId,
    codex_status::CodexCode,
    receipts::{CodexQueueTakeBack, CodexTurn, FleetRelease},
};
use uuid::Uuid;

use super::{
    CodexAttempt, CodexDeliverer, CodexReason, FleetAcceptance, FleetAttempt, FleetOutcome,
    FleetSettlement, PENDING_RENEW_LEASE, RpcError, Scan, Search, SettleAction, Settlement,
    exact_native_text, find_queued, native_user_message, queue_delete, replace_attempt,
    unread::{Fate, overdue},
};

/// How long an item must stay out of both queue and history before it counts as removed
/// unread. History can show a turn later than the queue loses its item.
#[cfg(test)]
pub(super) const GONE_AFTER_MS: i64 = 45_000;

impl CodexDeliverer {
    /// Settles a Fleet attempt as far as its record allows, after one more check of the
    /// thread when the record decides nothing yet.
    #[implements("FR-075-AC-11", "FR-075-AC-15")]
    pub(super) fn settle_fleet(
        &self,
        path: PathBuf,
        attempt: &CodexAttempt,
        session: &SessionId,
        every: Duration,
    ) -> Settlement {
        if let Some(decided) = self.recorded(attempt, session) {
            return decided;
        }
        let mut settlement = attempt.settlement(
            SettleAction::Renew(PENDING_RENEW_LEASE),
            "Fleet assignment awaits its exact native Codex turn",
        );
        let (asked, thread, record) = (self.clone(), session.clone(), path.clone());
        let checked = self.fates.ask(&attempt.client_message_id, every, move || {
            asked
                .check_fleet(&record, &thread)
                .map_or_else(Fate::Unresolved, |()| Fate::Unread)
        });
        match checked {
            None => {}
            Some(Fate::Unresolved(reason)) => {
                self.report(CodexCode::AcceptanceUnknown, Some(reason), Some(session));
                settlement.why = format!(
                    "Fleet assignment awaits its exact native Codex turn ({})",
                    reason.describe()
                );
            }
            Some(_) => {
                if let Some(attempt) = self.read_pending_attempt(&path) {
                    if let Some(decided) = self.recorded(&attempt, session) {
                        return decided;
                    }
                    if attempt.fleet.is_some_and(|fleet| fleet.accepted.is_some()) {
                        self.report(CodexCode::Queued, None, Some(session));
                    }
                }
            }
        }
        settlement
    }

    /// The step the attempt record already decides.
    fn recorded(&self, attempt: &CodexAttempt, session: &SessionId) -> Option<Settlement> {
        let fleet = attempt.fleet.as_ref()?;
        if !fleet.armed {
            return Some(attempt.settlement(
                SettleAction::ReleaseFleet(FleetRelease::Unsent),
                "Fleet preflight never submitted a native queue item",
            ));
        }
        if let Some(acceptance) = attempt.fleet_acceptance() {
            return Some(acceptance);
        }
        match fleet.outcome.as_ref()? {
            FleetOutcome::Consumed(turn) => {
                self.report(CodexCode::Consumed, None, Some(session));
                Some(attempt.settlement(
                    SettleAction::AckCodexTurn(*turn),
                    &format!(
                        "Codex native turn {} contains the Fleet assignment",
                        turn.turn
                    ),
                ))
            }
            // Legacy "unread" records contain no authoritative no-late-effect proof.
            // Keep their original custody and continue the exact operation lookup.
            FleetOutcome::Unread => None,
            FleetOutcome::TakenBack(proof) => Some(attempt.settlement(
                SettleAction::ReleaseFleet(FleetRelease::VerifiedTakeBack(*proof)),
                "the original native queue item was positively removed and its no-late-application readback was verified",
            )),
        }
    }

    /// Looks for the assignment in the thread's queue and history, takes it back when it
    /// would be read late, and saves what it learned in the record at `path`.
    #[implements("FR-075-AC-11", "FR-075-AC-14")]
    pub(super) fn check_fleet(&self, path: &Path, session: &SessionId) -> Result<(), CodexReason> {
        let unusable = CodexReason::AttemptRecord;
        let attempt = self.read_pending_attempt(path).ok_or(unusable)?;
        let mut fleet = attempt.fleet.clone().ok_or(unusable)?;
        let save = |fleet: &FleetAttempt| {
            let changed = CodexAttempt {
                fleet: Some(fleet.clone()),
                ..attempt.clone()
            };
            replace_attempt(path, &changed).map_err(|_| unusable)
        };
        let client_id = attempt.client_message_id.as_str();
        let failed = |error: RpcError| error.reason();
        // It is nowhere. That may still change, so it counts only once it has lasted.
        let missing = |mut fleet: FleetAttempt| {
            let now = crate::now_ms();
            let since = *fleet.absent_since_ms.get_or_insert(now);
            if since != now {
                return Err(CodexReason::NotFound);
            }
            save(&fleet)
        };
        if attempt.home_is_gone() {
            return missing(fleet);
        }
        let mut opened = self.attempt_link(&attempt)?;
        let socket = &mut opened.socket;
        let deadline = Instant::now() + self.search_budget;
        let scan = match find_queued(socket, session, client_id, deadline) {
            Err(RpcError::Rejected(_)) => return missing(fleet),
            scan => scan.map_err(failed)?,
        };
        if let Scan::Found(item) = &scan {
            if item.id.parse::<Uuid>().is_err() {
                return Err(CodexReason::ResponseMalformed);
            }
            match &fleet.accepted {
                Some(known) if known.queued_id != item.id => {
                    return Err(CodexReason::ClientIdMismatch);
                }
                None if exact_native_text(&item.input, &fleet.input_sha256) => {
                    fleet.accepted = Some(FleetAcceptance::new(
                        item.id.clone(),
                        fleet.started_at_ms,
                        crate::now_ms(),
                    ));
                    save(&fleet)?;
                }
                _ => {}
            }
            if fleet.absent_since_ms.take().is_some() {
                save(&fleet)?;
            }
            // An item that a turn took meanwhile shows in history at the next check.
            // Queue removal is only an observation. The store's one original P4
            // clock decides managed failure; a delete reply cannot restore custody.
            if overdue(socket, session, Some(fleet.started_at_ms)).map_err(failed)?
                && queue_delete(socket, session.as_str(), &item.id).map_err(failed)?
            {
                fleet.takeback_removed_at_ms = Some(crate::now_ms());
                save(&fleet)?;
            }
            return Ok(());
        }
        let found = self.history(
            socket,
            session,
            client_id,
            Some(fleet.started_at_ms),
            scan == Scan::Absent,
            deadline,
            &|item| native_user_message(item, client_id, &fleet.input_sha256),
        );
        match found {
            Ok(Search::Unfinished(_)) => Err(CodexReason::SearchUnfinished),
            Ok(Search::Found(turn)) => {
                let malformed = CodexReason::ResponseMalformed;
                fleet.outcome = Some(FleetOutcome::Consumed(CodexTurn {
                    session: session.as_str().parse().map_err(|_| malformed)?,
                    turn: turn.and_then(|id| id.parse().ok()).ok_or(malformed)?,
                    client_message: client_id.parse().map_err(|_| unusable)?,
                    first_observed_at_ms: crate::now_ms(),
                    input_sha256: Some(fleet.input_sha256),
                }));
                save(&fleet)
            }
            Ok(Search::Absent)
                if scan == Scan::Absent && fleet.takeback_removed_at_ms.is_some() =>
            {
                let accepted = fleet.accepted.as_ref().ok_or(unusable)?;
                let malformed = CodexReason::ResponseMalformed;
                fleet.outcome = Some(FleetOutcome::TakenBack(CodexQueueTakeBack {
                    session: session.as_str().parse().map_err(|_| malformed)?,
                    queued_submission: accepted.queued_id.parse().map_err(|_| malformed)?,
                    client_message: client_id.parse().map_err(|_| malformed)?,
                    removed_at_ms: fleet.takeback_removed_at_ms.ok_or(unusable)?,
                    readback_at_ms: crate::now_ms(),
                }));
                save(&fleet)
            }
            Ok(Search::Absent) | Err(RpcError::Rejected(_)) => missing(fleet),
            Err(error) => Err(failed(error)),
        }
    }

    pub(crate) fn fleet_settlement(&self, settlement: &Settlement) -> Option<FleetSettlement> {
        let attempt =
            self.read_pending_attempt(&self.attempt_path(&settlement.lead, settlement.batch))?;
        Some(FleetSettlement {
            session: attempt.session.parse().ok()?,
            claims: attempt.fleet?.claims,
        })
    }
}

impl CodexAttempt {
    pub(super) fn settlement(&self, action: SettleAction, why: &str) -> Settlement {
        Settlement {
            lead: self.lead.clone(),
            batch: BatchId::new(self.batch),
            action,
            why: why.to_owned(),
            notice: None,
            dead_letter_reason: None,
            route_claims: self.route_claims.clone(),
            route_state: None,
            late_proof_observed: false,
        }
    }
}
