//! Nonblocking late Fleet readback after authoritative Relay settlement.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::PoisonError,
};

use relay_core::{
    SessionId,
    receipts::{CodexTurn, DeadLetterReason},
};

use super::{
    CodexAttempt, CodexDeliverer, FleetDisposition, FleetSettlement, Search, SettleAction,
    Settlement, replace_attempt,
};

const LATE_DIRECTORY_READS_PER_TICK: usize = 16;

impl CodexDeliverer {
    pub(super) fn retain_late_fleet(&self, active: &Path) -> Result<(), String> {
        let late = active.with_extension("late");
        if self.read_pending_attempt(&late).is_some() {
            return Ok(());
        }
        let mut attempt = self
            .read_pending_attempt(active)
            .ok_or("active Fleet record unavailable")?;
        let fleet = attempt
            .fleet
            .as_mut()
            .ok_or("active Fleet record has no binding")?;
        fleet.settled_at_ms = Some(crate::now_ms());
        replace_attempt(&late, &attempt)
    }

    pub(crate) fn fleet_settlement(&self, settlement: &Settlement) -> Option<FleetSettlement> {
        let active = self.attempt_path(&settlement.lead, settlement.batch);
        let marker = match settlement.action {
            SettleAction::RecordLateFleetTurn(_)
            | SettleAction::RecordFleetAcceptance { late: true, .. } => {
                active.with_extension("late")
            }
            _ => active,
        };
        let attempt = self.read_pending_attempt(&marker)?;
        Some(FleetSettlement {
            session: attempt.session.parse().ok()?,
            claims: attempt.fleet?.claims,
        })
    }

    pub(super) fn settle_late_fleet(&self) -> Option<Settlement> {
        let (path, attempt) = self.next_late_attempt()?;
        let fleet = attempt.fleet.as_ref()?;
        fleet.settled_at_ms?;
        if let Some(acceptance) = attempt.fleet_acceptance(true) {
            return Some(acceptance);
        }
        let reason = match fleet.disposition.as_ref()? {
            FleetDisposition::AcceptedNotConsumed => DeadLetterReason::CodexAcceptedNotConsumed,
            FleetDisposition::AcceptanceUnverified => DeadLetterReason::CodexAcceptanceUnverified,
            FleetDisposition::ConsumptionUnverified => DeadLetterReason::CodexConsumptionUnverified,
            FleetDisposition::TurnObservedLate(_) => DeadLetterReason::CodexTurnObservedLate,
            FleetDisposition::Consumed(_) => return None,
        };
        let session: SessionId = attempt.session.parse().ok()?;
        let turn = if let Some(turn) = fleet.late_turn {
            turn
        } else {
            let observed = self.reconcile(&session, &attempt, &path);
            let mut updated = self.read_pending_attempt(&path)?;
            let Ok(Search::Consumed(turn)) = observed else {
                return updated.fleet_acceptance(true);
            };
            let turn = CodexTurn {
                session: session.as_str().parse().ok()?,
                turn,
                client_message: attempt.client_message_id.parse().ok()?,
                first_observed_at_ms: crate::now_ms(),
            };
            updated.fleet.as_mut()?.late_turn = Some(turn);
            replace_attempt(&path, &updated).ok()?;
            if let Some(acceptance) = updated.fleet_acceptance(true) {
                return Some(acceptance);
            }
            turn
        };
        Some(Settlement {
            lead: attempt.lead.clone(),
            batch: relay_core::BatchId::new(attempt.batch),
            action: SettleAction::RecordLateFleetTurn(turn),
            why: format!(
                "late Fleet native turn {} contains the original assignment",
                turn.turn
            ),
            dead_letter_reason: Some(reason),
            notice: None,
        })
    }

    pub(super) fn next_late_attempt(&self) -> Option<(PathBuf, CodexAttempt)> {
        let directory = self.private_attempt_directory()?;
        let mut scan = self
            .next_late_entry
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if scan.is_none() {
            *scan = Some(fs::read_dir(directory).ok()?);
        }
        for _ in 0..LATE_DIRECTORY_READS_PER_TICK {
            let Some(item) = scan.as_mut()?.next() else {
                *scan = None;
                break;
            };
            let Ok(entry) = item else {
                continue;
            };
            let path = entry.path();
            if path
                .extension()
                .is_some_and(|extension| extension == "late")
                && let Some(attempt) = self.read_pending_attempt(&path)
            {
                return Some((path, attempt));
            }
        }
        None
    }
}
