// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Final delivery authority checks and removal-only supersession (FR-081).

use std::sync::LazyLock;
use std::time::Instant;

use ix_trace_rs::implements;
use redis::Commands;

use super::{Relay, lane::revision_key, receipts::decode_delivery_entry};
use crate::{
    AgentName, BatchId, DirectoryRead, Error, Popper, Result,
    delivery::{
        AssignmentState, DeliveryClaim, DeliverySnapshot, ManagedAssignmentStamp, assignment_state,
    },
    receipts::{ReceiptEvent, ReceiptOutcome},
};

static RECOVERY_CURRENT: LazyLock<String> = LazyLock::new(|| {
    super::inflight::script(
        include_str!("lua/common.lua"),
        concat!(
            include_str!("lua/recovery_pop.lua"),
            "\n",
            include_str!("lua/recovery_check.lua")
        ),
    )
});

impl Relay {
    /// Recheck the exact persisted recovery fence and M14 binding immediately before submit.
    #[implements("FR-1582-R15")]
    pub fn recovery_order_current(
        &mut self,
        agent: &AgentName,
        claim: &DeliveryClaim,
    ) -> Result<bool> {
        let Some((current, _)) = self.current_registration_cut(agent)? else {
            return Ok(false);
        };
        let inbox = self.keys.inbox_key(agent);
        let inflight = self.keys.inflight_key(agent);
        let binding = super::encode(&Some(current.binding));
        redis::Script::new(&RECOVERY_CURRENT)
            .key(inbox)
            .key(inflight)
            .arg(&claim.original_id)
            .arg(&claim.attempt_id)
            .arg(binding)
            .invoke(&mut self.conn)
            .map(|current: i64| current == 1)
            .map_err(Into::into)
    }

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
        self.prepare_delivery_for(agent, batch, popper, None)
    }

    /// Revalidates an off-tick native target and its authority at the same final boundary.
    /// Unsupported handoff/recovery fences retain their lease without provider input.
    #[implements("FR-081-AC-5", "FR-19430-AC-5")]
    pub fn prepare_openshell_delivery(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        recipient: &crate::OpenShellRecipient,
    ) -> Result<DeliverySnapshot> {
        self.prepare_delivery_for(agent, batch, Popper::Watcher, Some(recipient))
    }

    #[implements("FR-081-AC-5")]
    fn prepare_delivery_for(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        popper: Popper,
        native: Option<&crate::OpenShellRecipient>,
    ) -> Result<DeliverySnapshot> {
        let armed = self.timeout.get();
        let deadline = Instant::now()
            .checked_add(armed)
            .ok_or(Error::DeliveryPreparation(
                "preparation deadline is outside the clock",
            ))?;
        let result = self.prepare_delivery_until(agent, batch, popper, deadline, native);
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

    /// Extend the queue fence with proof keys from its actual guarded rows.
    /// Call before reading authority; later row changes invalidate the queue WATCH.
    #[implements("FR-081-AC-3", "FR-081-AC-4", "FR-081-AC-5")]
    pub(super) fn watch_assignment_proofs<'a>(
        &mut self,
        entries: impl IntoIterator<Item = &'a [u8]>,
    ) -> Result<()> {
        let mut keys = Vec::new();
        for entry in entries {
            if let Ok((message, _)) = decode_delivery_entry(entry)
                && let Some(stamp) = message.assignment
            {
                keys.extend([
                    self.keys.machine_authority_key(),
                    self.keys.scope_versions_key(),
                    self.keys.lane_scope_key(),
                    self.keys.openshell_recipients_key(),
                    self.keys.openshell_lanes_key(),
                ]);
                keys.push(self.keys.directory_key(&stamp.lane.server().parse()?));
                keys.push(
                    self.keys
                        .codex_fleet_unresolved_key(&stamp.recipient, &stamp.session),
                );
            }
        }
        if !keys.is_empty() {
            keys.sort();
            keys.dedup();
            redis::cmd("WATCH").arg(keys).exec(&mut self.conn)?;
        }
        Ok(())
    }

    #[implements(
        "FR-081-AC-3",
        "FR-081-AC-4",
        "FR-081-AC-5",
        "FR-081-AC-7",
        "FR-081-AC-8"
    )]
    fn prepare_delivery_until(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        popper: Popper,
        deadline: Instant,
        native: Option<&crate::OpenShellRecipient>,
    ) -> Result<DeliverySnapshot> {
        let current = self
            .current_registration(agent)?
            .ok_or(Error::DeliveryPreparation(
                "current M16 recipient unavailable",
            ))?;
        let DirectoryRead::Unique(directory) =
            self.directory_recipient(&current.binding.address)?
        else {
            return Err(Error::DeliveryPreparation(
                "current M15 recipient proof unavailable",
            ));
        };
        if directory.registration.name != *agent
            || directory.proof.binding.as_ref() != Some(&current.binding)
        {
            return Err(Error::DeliveryPreparation(
                "M15 and current M16 recipient disagree",
            ));
        }
        let inflight = self.keys.inflight_key(agent);
        let inbox = self.keys.inbox_key(agent);
        let fleet = self.keys.codex_fleet_key(agent);
        let notices = self.keys.validity_notices_key();
        let mut keys = vec![
            self.keys.machine_authority_key(),
            inflight.clone(),
            inbox.clone(),
            fleet.clone(),
            notices.clone(),
        ];
        if native.is_some() {
            keys.extend([
                self.keys.agents_key(),
                self.keys.openshell_recipients_key(),
                self.keys.openshell_lanes_key(),
            ]);
        }
        self.preparation_timeout(deadline, 1)?;
        self.watched_handoff(&keys, |relay| {
            relay.require_delivery_session(&directory)?;
            let Some((current, mut fences)) = relay.current_registration_cut(agent)? else {
                return Err(Error::DeliveryPreparation(
                    "current M16 generation or original registration lease unavailable",
                ));
            };
            fences.extend(directory.fences.clone());
            if let Some(expected) = native {
                relay.preparation_timeout(deadline, 4)?;
                if !relay.current_native_recipient(agent, expected)? {
                    return Err(Error::DeliveryPreparation(
                        "native recipient changed during preflight",
                    ));
                }
            }
            relay.preparation_timeout(deadline, 2)?;
            let now = relay.relay_now_ms()?;
            let rows: Vec<Vec<u8>> = relay.conn.lrange(&inflight, 0, -1)?;
            relay.preparation_timeout(deadline, 1)?;
            let fleet_reserved: bool = relay.conn.exists(&fleet)?;
            relay.preparation_timeout(deadline, 1)?;
            relay.watch_assignment_proofs(
                rows.iter()
                    .filter_map(|row| claimed_body(row, batch, popper)),
            )?;
            let mut snapshot = DeliverySnapshot {
                checked_at_ms: Some(now),
                ..Default::default()
            };
            let mut txn = redis::pipe();
            txn.atomic();
            let mut events = Vec::new();
            let mut owned = 0;
            let mut withheld = Vec::new();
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
                if message.assignment.is_none()
                    && metadata
                        .as_ref()
                        .is_some_and(|metadata| !metadata.was_delivered())
                    && let Some(validity) = super::receipts::entry_validity(body)?
                    && validity.expired(now)
                {
                    let metadata = metadata.ok_or(Error::DeliveryPreparation(
                        "expired ordinary entry has no original identity",
                    ))?;
                    if metadata.recipient != agent.as_str() {
                        return Err(Error::DeliveryPreparation(
                            "expiry recipient differs from claim",
                        ));
                    }
                    let attempt = metadata.attempt.ok_or(Error::DeliveryPreparation(
                        "expired ordinary entry has no attempt identity",
                    ))?;
                    relay.key_type(&notices, "hash")?;
                    let pending: usize = relay.conn.hlen(&notices)?;
                    if pending >= crate::receipts::RECEIPT_EVENT_CAP {
                        return Err(Error::DeliveryPreparation(
                            "expiry notification outbox is full",
                        ));
                    }
                    let notice = crate::validity::ExpiryNotice {
                        reason: crate::validity::ExpiryNoticeReason::OrdinaryValidity,
                        original_id: metadata.original.clone(),
                        sender: message.from.clone(),
                        sender_queue: super::receipts::entry_sender_queue(body)?,
                        target: agent.clone(),
                        expires_at_ms: validity.expires_at_ms,
                        detail: None,
                    };
                    txn.lrem(&inflight, 1, row)
                        .ignore()
                        .hdel(
                            relay.keys.receipt_meta_key(),
                            format!("pending:{}/{}", metadata.original, attempt),
                        )
                        .ignore()
                        .hset(&notices, &metadata.original, super::encode(&notice))
                        .ignore();
                    events.push(ReceiptEvent {
                        event_id: format!("{}/{}/validity_expired", metadata.original, attempt),
                        original_id: metadata.original,
                        attempt_id: Some(attempt),
                        outcome: ReceiptOutcome::Removed,
                        sender: message.from.to_string(),
                        target: agent.to_string(),
                        event_time_ms: Some(now),
                        observed_at_ms: now,
                        evidence: None,
                        reason: Some("validity_expired".into()),
                        handoff: None,
                    });
                    snapshot.expired += 1;
                    continue;
                }
                if native.is_some()
                    && metadata
                        .as_ref()
                        .is_some_and(|meta| meta.authority_fenced())
                {
                    return Err(Error::DeliveryPreparation(
                        "native handoff or recovery fence cannot be freshly validated",
                    ));
                }
                let fleet_pending = if let Some(meta) = metadata.as_ref().filter(|_| fleet_reserved)
                {
                    relay.preparation_timeout(deadline, 1)?;
                    relay.conn.hexists::<_, _, bool>(&fleet, &meta.original)?
                } else {
                    false
                };
                let original_binding = metadata
                    .as_ref()
                    .map(|metadata| metadata.binding())
                    .transpose()?
                    .flatten();
                let mut state = match &message.assignment {
                    _ if original_binding.as_ref().is_none_or(|binding| {
                        binding.identity != current.binding.identity
                            || binding.native != current.binding.native
                            || binding.queue != current.binding.queue
                    }) =>
                    {
                        AssignmentState::RecipientUncertain
                    }
                    _ if fleet_pending => AssignmentState::RecipientUncertain,
                    None => AssignmentState::Unmanaged,
                    Some(stamp) => {
                        // Bound the complete fixed read group, not each read by the full hook budget.
                        relay.preparation_timeout(deadline, 16)?;
                        relay.check_assignment(agent, stamp)?
                    }
                };
                let mut withheld_reason = if fleet_pending {
                    "codex_native_delivery_pending"
                } else {
                    "assignment_recipient_uncertain"
                };
                if let Some(stamp) = &message.assignment
                    && matches!(
                        state,
                        AssignmentState::Current | AssignmentState::AuthorityUncertain
                    )
                {
                    relay.preparation_timeout(deadline, 2)?;
                    let codex = relay.agent(agent)?.is_some_and(|registered| {
                        registered.kind == "codex"
                            && registered.session_id.as_ref() == Some(&stamp.session)
                    });
                    if codex {
                        let unresolved =
                            relay.keys.codex_fleet_unresolved_key(agent, &stamp.session);
                        if popper != Popper::Watcher || relay.conn.exists::<_, bool>(&unresolved)? {
                            state = AssignmentState::RecipientUncertain;
                            withheld_reason = if popper == Popper::Hook {
                                "codex_fleet_native_delivery_required"
                            } else {
                                "codex_fleet_prior_submission_unresolved"
                            };
                        }
                    }
                }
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
                            withheld.push(super::receipts::pending_delivery_entry(body)?);
                            (ReceiptOutcome::Requeued, withheld_reason)
                        };
                        txn.lrem(&inflight, 1, row)
                            .ignore()
                            .hdel(
                                relay.keys.receipt_meta_key(),
                                format!("pending:{}/{}", metadata.original, attempt),
                            )
                            .ignore();
                        events.push(ReceiptEvent {
                            event_id: format!("{}/{}/{}", metadata.original, attempt, reason,),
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
                        let recovery_order = metadata
                            .as_ref()
                            .is_some_and(|meta| meta.has_recovery_fence());
                        snapshot.redelivered.push(body.last() == Some(&b' '));
                        snapshot.claims.push(metadata.and_then(|meta| {
                            (meta.recipient == agent.as_str()).then_some(())?;
                            Some(DeliveryClaim {
                                original_id: meta.original,
                                attempt_id: meta.attempt?,
                            })
                        }));
                        snapshot.recovery_orders.push(recovery_order);
                        snapshot.messages.push(message);
                        snapshot.states.push(state);
                    }
                }
            }
            if owned == 0 {
                return Err(Error::DeliveryPreparation("claimed batch no longer exists"));
            }
            if !withheld.is_empty() {
                relay.preparation_timeout(deadline, 1)?;
                let others: usize = relay.conn.llen(&inbox)?;
                if snapshot.messages.is_empty() && others > 0 {
                    // Popped again first, they could fill every batch and hold the rest back.
                    txn.rpush(&inbox, withheld).ignore();
                } else {
                    withheld.reverse();
                    txn.lpush(&inbox, withheld).ignore();
                }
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
            relay.execute_machine_handoff(&txn, &fences)?;
            relay.observe_delivery_phase(
                batch,
                crate::delivery_observation::DeliveryPhase::Preparing,
                snapshot.claims.iter().flatten().cloned().collect(),
            );
            if snapshot.suppressed + snapshot.expired > 0 {
                relay.observe_delivery_phase(
                    batch,
                    crate::delivery_observation::DeliveryPhase::Suppressed,
                    events
                        .iter()
                        .filter_map(|event| {
                            Some(DeliveryClaim {
                                original_id: event.original_id.clone(),
                                attempt_id: event.attempt_id.clone()?,
                            })
                        })
                        .collect(),
                );
            }
            Ok(snapshot)
        })
    }

    #[implements("FR-081-AC-3")]
    pub(super) fn check_assignment(
        &mut self,
        agent: &AgentName,
        stamp: &ManagedAssignmentStamp,
    ) -> Result<AssignmentState> {
        let verified = self.current_registration(agent)?.is_some_and(|current| {
            stamp.recipient == *agent
                && current.binding.address == stamp.lane
                && current.metadata.session_id.as_ref() == Some(&stamp.session)
        });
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

    #[implements("FR-081-AC-3", "FR-081-AC-5")]
    fn current_native_recipient(
        &mut self,
        agent: &AgentName,
        expected: &crate::OpenShellRecipient,
    ) -> Result<bool> {
        let address = expected.validate()?;
        Ok(self.openshell_recipient(agent)?.as_ref() == Some(expected)
            && self.agent(agent)?.is_some_and(|registration| {
                registration.kind == crate::OPENSHELL_KIND
                    && registration
                        .session_id
                        .as_ref()
                        .is_some_and(|session| session.as_str() == expected.thread_id)
                    && registration.full_address().as_ref() == Some(&address)
            }))
    }
}

pub(super) fn claimed_body(row: &[u8], batch: BatchId, popper: Popper) -> Option<&[u8]> {
    let mut parts = row.splitn(4, |b| *b == b' ');
    if parts.next()? != batch.to_string().as_bytes() || parts.next()? != [popper.letter() as u8] {
        return None;
    }
    parts.next()?;
    parts.next()
}
