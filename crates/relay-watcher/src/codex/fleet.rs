//! Nonblocking late Fleet readback after authoritative Relay settlement.

use std::{path::Path, sync::atomic::Ordering};

use relay_core::{
    SessionId,
    receipts::{CodexTurn, DeadLetterReason, DeliveryEvidence, RECEIPT_WINDOW_MS},
};

use super::{
    CodexDeliverer, FleetDisposition, FleetSettlement, Search, SettleAction, Settlement,
    remove_attempt, replace_attempt,
};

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
        let attempts = self.attempts_with_extension("late");
        let index = self
            .next_late_reconcile
            .fetch_add(1, Ordering::Relaxed)
            .checked_rem(attempts.len())?;
        let (path, attempt) = attempts.get(index)?;
        let fleet = attempt.fleet.as_ref()?;
        let settled = fleet.settled_at_ms?;
        if crate::now_ms().saturating_sub(settled) >= RECEIPT_WINDOW_MS {
            let _ = remove_attempt(path);
            self.forget(&attempt.client_message_id);
            return None;
        }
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
        let turn = if let Some(DeliveryEvidence::CodexTurn(turn)) = fleet.late_turn {
            turn
        } else {
            let observed = self.reconcile(&session, attempt, path);
            let mut updated = self.read_pending_attempt(path)?;
            let Ok(Search::Consumed(turn)) = observed else {
                return updated.fleet_acceptance(true);
            };
            let turn = CodexTurn {
                session: session.as_str().parse().ok()?,
                turn,
                client_message: attempt.client_message_id.parse().ok()?,
            };
            updated.fleet.as_mut()?.late_turn = Some(DeliveryEvidence::CodexTurn(turn));
            replace_attempt(path, &updated).ok()?;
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
}
