// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Final delivery authority checks and removal-only supersession (FR-081).

use ix_trace_rs::implements;
use redis::Commands;
use std::time::Instant;

use super::{Relay, lane::revision_key, receipts::decode_delivery_entry};
use crate::{
    AgentName, BatchId, DirectoryRead, Error, Popper, Result,
    delivery::{AssignmentState, DeliverySnapshot, ManagedAssignmentStamp, assignment_state},
    receipts::{ReceiptEvent, ReceiptOutcome},
};

impl Relay {
    /// Refresh a claimed batch immediately before irreversible transport input.
    /// Suppressed rows receive removal-only receipts; uncertain recipients stay queued.
    /// Failure, including unknown EXEC outcome, never authorizes a send or acknowledgement.
    #[implements("FR-081-AC-3", "FR-081-AC-4", "FR-081-AC-5")]
    pub fn prepare_delivery(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        popper: Popper,
    ) -> Result<DeliverySnapshot> {
        let armed = self.timeout.get();
        let deadline = Instant::now()
            .checked_add(armed)
            .ok_or(Error::DeliveryPreparation(
                "preparation deadline is outside the clock",
            ))?;
        let result = self.prepare_delivery_until(agent, batch, popper, deadline);
        self.set_timeout(armed)?;
        if result.is_ok() && Instant::now() >= deadline {
            return Err(Error::DeliveryPreparation(
                "preparation budget exhausted before transport",
            ));
        }
        result
    }

    #[implements("FR-081-AC-5")]
    fn preparation_timeout(&self, deadline: Instant, reads: u32) -> Result<()> {
        let timeout = deadline.saturating_duration_since(Instant::now()) / reads;
        if timeout.is_zero() {
            return Err(Error::DeliveryPreparation(
                "preparation budget exhausted before transport",
            ));
        }
        self.set_timeout(timeout)
    }

    #[implements("FR-081-AC-3", "FR-081-AC-4", "FR-081-AC-5")]
    fn prepare_delivery_until(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        popper: Popper,
        deadline: Instant,
    ) -> Result<DeliverySnapshot> {
        let inflight = self.keys.inflight_key(agent);
        let inbox = self.keys.inbox_key(agent);
        let mut keys = vec![inflight.clone(), inbox.clone()];
        self.preparation_timeout(deadline, 1)?;
        let initial: Vec<Vec<u8>> = self.conn.lrange(&inflight, 0, -1)?;
        for raw in &initial {
            if let Some(body) = claimed_body(raw, batch, popper)
                && let Ok((message, _)) = decode_delivery_entry(body)
                && let Some(stamp) = message.assignment
            {
                keys.extend([
                    self.keys.agents_key(),
                    self.keys.scope_versions_key(),
                    self.keys.lane_scope_key(),
                ]);
                keys.push(self.keys.directory_key(&stamp.lane.server().parse()?));
            }
        }
        keys.sort();
        keys.dedup();
        self.preparation_timeout(deadline, 1)?;
        self.watched_handoff(&keys, |relay| {
            relay.preparation_timeout(deadline, 2)?;
            let now = relay.relay_now_ms()?;
            let rows: Vec<Vec<u8>> = relay.conn.lrange(&inflight, 0, -1)?;
            let mut snapshot = DeliverySnapshot {
                checked_at_ms: Some(now),
                ..Default::default()
            };
            let mut txn = redis::pipe();
            txn.atomic();
            let mut events = Vec::new();
            let mut owned = 0;
            for row in &rows {
                let Some(body) = claimed_body(row, batch, popper) else {
                    continue;
                };
                let lease_deadline = row
                    .split(|byte| *byte == b' ')
                    .nth(2)
                    .and_then(|part| std::str::from_utf8(part).ok())
                    .and_then(|part| part.parse::<i64>().ok());
                if lease_deadline.is_none_or(|deadline| deadline <= now) {
                    return Err(Error::DeliveryPreparation("claimed delivery lease expired"));
                }
                owned += 1;
                let (message, metadata) = match decode_delivery_entry(body) {
                    Ok(entry) => entry,
                    Err(_) => continue,
                };
                let state = match &message.assignment {
                    None => AssignmentState::Unmanaged,
                    Some(stamp) => {
                        // Bound the complete fixed read group, not each read by the full hook budget.
                        relay.preparation_timeout(deadline, 16)?;
                        relay.check_assignment(agent, stamp)?
                    }
                };
                match state {
                    AssignmentState::Superseded | AssignmentState::RecipientUncertain => {
                        let metadata = metadata.ok_or(Error::DeliveryPreparation(
                            "managed entry has no receipt identity",
                        ))?;
                        if metadata.recipient != agent.as_str() {
                            return Err(Error::DeliveryPreparation(
                                "receipt recipient differs from claim",
                            ));
                        }
                        let attempt = metadata.attempt.ok_or(Error::DeliveryPreparation(
                            "managed entry has no attempt identity",
                        ))?;
                        let (outcome, reason) = if state == AssignmentState::Superseded {
                            snapshot.suppressed += 1;
                            (ReceiptOutcome::Removed, "superseded_assignment")
                        } else {
                            snapshot.withheld += 1;
                            // Requeue original content without copying an attempt into the inbox.
                            let pending = super::receipts::pending_delivery_entry(body)?;
                            txn.rpush(&inbox, pending).ignore();
                            (ReceiptOutcome::Requeued, "assignment_recipient_uncertain")
                        };
                        txn.lrem(&inflight, 1, row)
                            .ignore()
                            .hdel(
                                relay.keys.receipt_meta_key(),
                                format!("pending:{}/{}", metadata.original, attempt),
                            )
                            .ignore();
                        events.push(ReceiptEvent {
                            event_id: format!(
                                "{}/{}/{}",
                                metadata.original,
                                attempt,
                                if state == AssignmentState::Superseded {
                                    "superseded_assignment"
                                } else {
                                    "assignment_recipient_uncertain"
                                }
                            ),
                            original_id: metadata.original,
                            attempt_id: Some(attempt),
                            outcome,
                            sender: message.from.to_string(),
                            target: agent.to_string(),
                            event_time_ms: Some(now),
                            observed_at_ms: now,
                            evidence: None,
                            reason: Some(reason.into()),
                            handoff: None,
                        });
                    }
                    AssignmentState::Unmanaged
                    | AssignmentState::Current
                    | AssignmentState::AuthorityUncertain => {
                        snapshot.redelivered.push(body.last() == Some(&b' '));
                        snapshot.messages.push(message);
                        snapshot.states.push(state);
                    }
                }
            }
            if owned == 0 {
                return Err(Error::DeliveryPreparation("claimed batch no longer exists"));
            }
            if !events.is_empty() {
                // Only a removal/requeue reads or mutates receipts. Ordinary preparations
                // must not conflict with every other lane's receipt traffic.
                relay.preparation_timeout(deadline, 12)?;
                redis::cmd("WATCH")
                    .arg(&[
                        relay.keys.receipt_stream_key(),
                        relay.keys.receipt_meta_key(),
                    ])
                    .exec(&mut relay.conn)?;
                relay.append_handoff_receipts(&mut txn, &events)?;
            }
            txn.cmd("PING").ignore();
            relay.preparation_timeout(deadline, 3)?;
            snapshot.checked_at_ms = Some(relay.relay_now_ms()?);
            relay.execute_handoff(&txn)?;
            Ok(snapshot)
        })
    }

    #[implements("FR-081-AC-3")]
    pub(super) fn check_assignment(
        &mut self,
        agent: &AgentName,
        stamp: &ManagedAssignmentStamp,
    ) -> Result<AssignmentState> {
        let verified = if stamp.recipient != *agent {
            false
        } else {
            match self.directory_recipient(&stamp.lane)? {
                DirectoryRead::Unique(proof) => {
                    proof.registration.name == *agent
                        && proof.registration.session_id.as_ref() == Some(&stamp.session)
                        && self.require_delivery_session(&proof).is_ok()
                }
                DirectoryRead::Absent | DirectoryRead::Unavailable | DirectoryRead::Ambiguous => {
                    false
                }
            }
        };
        let key = revision_key(&stamp.lane.to_string());
        let versions = self.keys.scope_versions_key();
        let current_revision: Option<u64> = self.conn.hget(&versions, &key)?;
        let active: Option<String> = self.conn.hget(&versions, format!("claim:{key}"))?;
        let active =
            active.and_then(|raw| serde_json::from_str::<ManagedAssignmentStamp>(&raw).ok());
        let scope = self.lane_scope(&stamp.lane.to_string())?;
        let authority = scope.and_then(|scope| scope.set_by.parse().ok());
        Ok(assignment_state(
            stamp,
            active.as_ref(),
            current_revision.unwrap_or(0),
            authority.as_ref(),
            verified,
        ))
    }
}

fn claimed_body(row: &[u8], batch: BatchId, popper: Popper) -> Option<&[u8]> {
    let mut parts = row.splitn(4, |b| *b == b' ');
    if parts.next()? != batch.to_string().as_bytes() || parts.next()? != [popper.letter() as u8] {
        return None;
    }
    parts.next()?;
    parts.next()
}
