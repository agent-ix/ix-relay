// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Atomic transfer from transport leases to durable exact native-operation custody.

use ix_trace_rs::implements;
use redis::Commands;

use super::{
    PublicationFence, Relay, decode, delivery::claimed_body, encode,
    receipts::decode_delivery_entry,
};
use crate::{
    AgentName, BatchId, Error, Message, OpenShellRecipient, Popper, Result, Target,
    native_operation::{
        MAX_NATIVE_OPERATIONS, MAX_NATIVE_OUTPUT_BYTES, NativeOperation, NativeOriginal,
        NativeOutcome,
    },
    receipts::{
        DeliveryEvidence, ManagedDelivery, ManagedDisposition, ManagedFailure, ReceiptEvent,
        ReceiptOutcome,
    },
};

const INVALID: Error =
    Error::DeliveryPreparation("native original-operation binding is unverifiable");

impl Relay {
    /// Retain a post-exec availability observation without changing original outcome.
    #[implements("FR-19430-AC-2", "FR-19430-AC-5", "FR-19430-AC-7")]
    pub fn observe_native_recipient_unavailable(&mut self, key: &str, detail: &str) -> Result<()> {
        let journal = self.keys.native_operations_key();
        self.watched_handoff(std::slice::from_ref(&journal), |relay| {
            let raw: String = relay.conn.hget(&journal, key)?;
            let mut operation: NativeOperation = decode(&journal, &raw)?;
            if operation.schema != 1 || operation.key() != key {
                return Err(INVALID);
            }
            operation.recipient_unavailable = Some(detail.to_owned());
            let mut txn = redis::pipe();
            txn.atomic();
            txn.hset(&journal, key, encode(&operation)).ignore();
            relay.execute_handoff(&txn)
        })
    }
    /// Transfer exact originals out of expiring leases before possible provider entry.
    /// A repeated reservation reads the original; it never grants another execution.
    #[implements("FR-19430-AC-2", "FR-19430-AC-5")]
    #[implements("FR-19430-AC-9")]
    pub fn reserve_native_operation(
        &mut self,
        lead: &AgentName,
        batch: BatchId,
        attempt_id: u64,
        recipient: &OpenShellRecipient,
    ) -> Result<bool> {
        let address = recipient.validate()?;
        let journal = self.keys.native_operations_key();
        let inflight = self.keys.inflight_key(lead);
        let key = NativeOperation::binding_key(lead, batch.get(), attempt_id);
        if let Some(raw) = self.conn.hget::<_, _, Option<String>>(&journal, &key)? {
            let original: NativeOperation = decode(&journal, &raw)?;
            if original.schema != 1 || original.lead != *lead || original.recipient != *recipient {
                return Err(INVALID);
            }
            return Ok(false);
        }
        let crate::DirectoryRead::Unique(directory) = self.directory_recipient(&address)? else {
            return Err(INVALID);
        };
        if directory.registration.name != *lead {
            return Err(INVALID);
        }
        let keys = [
            journal.clone(),
            inflight.clone(),
            self.keys.machine_authority_key(),
            self.keys.openshell_recipients_key(),
            self.keys.openshell_lanes_key(),
        ];
        self.watched_handoff(&keys, |relay| {
            relay.require_delivery_session(&directory)?;
            if relay.openshell_recipient(lead)?.as_ref() != Some(recipient) {
                return Err(INVALID);
            }
            let count: usize = relay.conn.hlen(&journal)?;
            if count >= MAX_NATIVE_OPERATIONS {
                return Err(Error::DeliveryPreparation(
                    "native retained-operation capacity reached",
                ));
            }
            let existing: Vec<String> = relay.conn.hvals(&journal)?;
            for raw in existing {
                let prior: NativeOperation = decode(&journal, &raw)?;
                if prior.schema != 1 {
                    return Err(INVALID);
                }
                if prior.key() == key || (prior.lead == *lead && !prior.settled) {
                    return Ok(false);
                }
            }
            let rows: Vec<Vec<u8>> = relay.conn.lrange(&inflight, 0, -1)?;
            relay.watch_assignment_proofs(
                rows.iter()
                    .filter_map(|row| claimed_body(row, batch, Popper::Watcher)),
            )?;
            let mut originals = Vec::new();
            for row in rows {
                let Some(body) = claimed_body(&row, batch, Popper::Watcher) else {
                    continue;
                };
                let (message, metadata) = decode_delivery_entry(body).map_err(|_| INVALID)?;
                if let Some(stamp) = &message.assignment
                    && (stamp.session.as_str() != recipient.thread_id
                        || relay.check_assignment(lead, stamp)?
                            != crate::delivery::AssignmentState::Current)
                {
                    return Err(INVALID);
                }
                let sender_queue = super::receipts::entry_sender_queue(body)?.or_else(|| {
                    message
                        .from
                        .as_str()
                        .starts_with("session/")
                        .then(|| message.from.clone())
                });
                let metadata = metadata.ok_or(INVALID)?;
                let binding = metadata.binding()?.ok_or(INVALID)?;
                if directory.proof.binding.as_ref().is_none_or(|current| {
                    current.identity != binding.identity
                        || current.native != binding.native
                        || current.queue != binding.queue
                }) {
                    return Err(INVALID);
                }
                let receipt_attempt = metadata.attempt.ok_or(INVALID)?;
                if metadata.original.is_empty() || receipt_attempt.is_empty() {
                    return Err(INVALID);
                }
                originals.push(NativeOriginal {
                    row,
                    message,
                    original_id: metadata.original,
                    receipt_attempt,
                    sender_queue,
                });
            }
            // The public native route promises one original per completed turn.
            if originals.len() != 1 {
                return Err(INVALID);
            }
            let now = relay.relay_now_ms()?;
            let managed = originals
                .iter()
                .any(|original| original.message.assignment.is_some())
                .then(|| ManagedDelivery::submitted(now).ok_or(INVALID))
                .transpose()?;
            let operation = NativeOperation {
                schema: 1,
                lead: lead.clone(),
                batch: batch.get(),
                attempt_id,
                recipient: recipient.clone(),
                originals,
                prepared_at_ms: now,
                managed,
                outcome: NativeOutcome::PossibleExec,
                recipient_unavailable: None,
                receipts_committed: false,
                settled: false,
            };
            let mut txn = redis::pipe();
            txn.atomic();
            txn.hset(&journal, &key, encode(&operation)).ignore();
            for original in &operation.originals {
                txn.lrem(&inflight, 1, &original.row).ignore();
            }
            relay.execute_machine_handoff(&txn, &directory.fences)?;
            Ok(true)
        })
    }

    /// Read retained operations, including terminal history, strictly by schema.
    #[implements("FR-19430-AC-4", "FR-19430-AC-5")]
    #[implements("FR-19430-AC-9")]
    pub fn native_operations(&mut self) -> Result<Vec<NativeOperation>> {
        let journal = self.keys.native_operations_key();
        let count: usize = self.conn.hlen(&journal)?;
        if count > MAX_NATIVE_OPERATIONS {
            return Err(Error::DeliveryPreparation(
                "native retained-operation capacity exceeded",
            ));
        }
        let rows: Vec<String> = self.conn.hvals(&journal)?;
        rows.into_iter()
            .map(|raw| {
                let operation: NativeOperation = decode(&journal, &raw)?;
                if operation.schema != 1 {
                    return Err(INVALID);
                }
                Ok(operation)
            })
            .collect()
    }

    /// Attach a result to the same original operation before worker notification.
    /// A completed result cannot be erased by a timeout or retirement observation.
    #[implements("FR-19430-AC-2", "FR-19430-AC-4", "FR-19430-AC-5", "FR-19430-AC-7")]
    #[implements("FR-19430-AC-9")]
    pub fn complete_native_operation(
        &mut self,
        key: &str,
        outcome: &NativeOutcome,
        unavailable: Option<&str>,
    ) -> Result<()> {
        if let NativeOutcome::Completed { output, reply } = outcome
            && (output.len() > MAX_NATIVE_OUTPUT_BYTES || reply.len() > super::MAX_MESSAGE_BYTES)
        {
            return Err(Error::DeliveryPreparation(
                "native output exceeds retained evidence capacity",
            ));
        }
        let journal = self.keys.native_operations_key();
        self.watched_handoff(std::slice::from_ref(&journal), |relay| {
            let raw: String = relay.conn.hget(&journal, key)?;
            let mut operation: NativeOperation = decode(&journal, &raw)?;
            if operation.schema != 1 || operation.key() != key {
                return Err(INVALID);
            }
            if matches!(operation.outcome, NativeOutcome::Completed { .. })
                && operation.outcome != *outcome
            {
                return Err(INVALID);
            }
            if operation.settled || operation.receipts_committed {
                return Err(INVALID);
            }
            operation.outcome = outcome.clone();
            if let Some(unavailable) = unavailable {
                operation.recipient_unavailable = Some(unavailable.to_owned());
            }
            let mut txn = redis::pipe();
            txn.atomic();
            txn.hset(&journal, key, encode(&operation)).ignore();
            relay.execute_handoff(&txn)
        })
    }

    /// Commit original receipts and durable reply intent without restoring a lease.
    /// Unknown output retains exact custody indefinitely, never authorizing re-exec.
    #[implements("FR-19430-AC-4", "FR-19430-AC-5", "FR-19430-AC-7")]
    pub fn settle_native_operation(&mut self, key: &str) -> Result<bool> {
        let journal = self.keys.native_operations_key();
        let route_attempts = self.keys.route_attempts_key();
        let receipt_keys = [
            journal.clone(),
            self.keys.receipt_stream_key(),
            self.keys.receipt_meta_key(),
            route_attempts.clone(),
        ];
        self.watched_handoff(&receipt_keys, |relay| {
            let raw: String = relay.conn.hget(&journal, key)?;
            let mut operation: NativeOperation = decode(&journal, &raw)?;
            if operation.schema != 1 || operation.key() != key {
                return Err(INVALID);
            }
            if operation.receipts_committed || operation.settled {
                return Ok(());
            }
            if operation.managed.is_none()
                && operation
                    .originals
                    .iter()
                    .any(|original| original.message.assignment.is_some())
            {
                return Ok(());
            }
            let now = relay.relay_now_ms()?;
            let mut events = Vec::new();
            let mut txn = redis::pipe();
            txn.atomic();
            let managed_expired = operation
                .managed
                .as_ref()
                .is_some_and(|managed| now >= managed.deadline_ms);
            let managed_proof_current = if operation.managed.is_some() && !managed_expired {
                relay.watch_assignment_proofs(operation.originals.iter().filter_map(
                    |original| {
                        claimed_body(
                            &original.row,
                            BatchId::new(operation.batch),
                            Popper::Watcher,
                        )
                    },
                ))?;
                let mut current = true;
                for original in &operation.originals {
                    if let Some(stamp) = &original.message.assignment {
                        current &= relay.check_assignment(&operation.lead, stamp)?
                            == crate::delivery::AssignmentState::Current;
                    }
                }
                current
            } else {
                true
            };
            if let Some(managed) = operation.managed.as_mut() {
                if managed.disposition == ManagedDisposition::Failed {
                    return Ok(());
                }
                if now >= managed.deadline_ms {
                    managed.disposition = ManagedDisposition::Failed;
                    managed.reason = Some(ManagedFailure::ProofDeadlineElapsed);
                    for original in &operation.originals {
                        let body = claimed_body(
                            &original.row,
                            BatchId::new(operation.batch),
                            Popper::Watcher,
                        )
                        .ok_or(INVALID)?;
                        relay.queue_managed_notice(
                            &mut txn,
                            body,
                            &operation.lead,
                            operation.managed.as_ref().ok_or(INVALID)?.deadline_ms,
                        )?;
                        let mut event = native_event(
                            &operation,
                            original,
                            now,
                            ReceiptOutcome::DeadLettered,
                            None,
                        );
                        event.reason = Some("managed_not_consumed".into());
                        events.push(event);
                    }
                    relay.append_handoff_receipts(&mut txn, &events)?;
                    let mut route_settlements = Vec::new();
                    for original in &operation.originals {
                        let claim = crate::delivery::DeliveryClaim {
                            original_id: original.original_id.clone(),
                            attempt_id: original.receipt_attempt.clone(),
                        };
                        if relay.route_attempt(&claim)?.is_some() {
                            route_settlements.push(crate::route::RouteAttemptSettlement {
                                claim,
                                state: crate::route::RouteAttemptState::Expired,
                            });
                        }
                    }
                    for (field, _expected, next) in relay.route_settlement_values(
                        BatchId::new(operation.batch),
                        &route_settlements,
                    )? {
                        txn.hset(&route_attempts, field, next).ignore();
                    }
                    txn.hset(&journal, key, encode(&operation))
                        .ignore()
                        .hset(
                            relay.keys.receipt_meta_key(),
                            format!("managed-recovery:{key}"),
                            encode(&operation),
                        )
                        .ignore();
                    return relay.execute_handoff(&txn);
                }
                if !managed_proof_current {
                    return Ok(());
                }
            }
            match &operation.outcome {
                NativeOutcome::PossibleExec | NativeOutcome::Ambiguous => return Ok(()),
                NativeOutcome::Completed { .. } => {
                    if let Some(managed) = operation.managed.as_mut() {
                        managed.disposition = ManagedDisposition::Consumed;
                        managed.may_still_execute = false;
                    }
                    for original in &operation.originals {
                        events.push(native_event(
                            &operation,
                            original,
                            now,
                            ReceiptOutcome::Delivered,
                            Some(DeliveryEvidence::CodexQueued),
                        ));
                        events.push(native_event(
                            &operation,
                            original,
                            now,
                            ReceiptOutcome::Acknowledged,
                            None,
                        ));
                    }
                }
                NativeOutcome::NotSent { undeliverable } => {
                    if let Some(managed) = operation.managed.as_mut() {
                        managed.disposition = ManagedDisposition::NotSubmitted;
                        managed.may_still_execute = false;
                    }
                    let inbox = relay.keys.inbox_key(&operation.lead);
                    let dead = relay.keys.dead_letter_key(&operation.lead);
                    redis::cmd("WATCH")
                        .arg(&[inbox.as_str(), dead.as_str()])
                        .exec(&mut relay.conn)?;
                    relay.key_type(if *undeliverable { &dead } else { &inbox }, "list")?;
                    for original in operation.originals.iter().rev() {
                        let body = claimed_body(
                            &original.row,
                            BatchId::new(operation.batch),
                            Popper::Watcher,
                        )
                        .ok_or(INVALID)?;
                        if *undeliverable {
                            txn.rpush(&dead, body).ignore();
                        } else {
                            txn.lpush(&inbox, body).ignore();
                        }
                        events.push(native_event(
                            &operation,
                            original,
                            now,
                            if *undeliverable {
                                ReceiptOutcome::DeadLettered
                            } else {
                                ReceiptOutcome::Requeued
                            },
                            None,
                        ));
                    }
                    operation.settled = true;
                }
            }
            let route_state = match &operation.outcome {
                NativeOutcome::Completed { .. } => Some(crate::route::RouteAttemptState::Consumed),
                NativeOutcome::NotSent {
                    undeliverable: true,
                } => Some(crate::route::RouteAttemptState::Undeliverable),
                NativeOutcome::NotSent {
                    undeliverable: false,
                } => Some(crate::route::RouteAttemptState::NotSent),
                NativeOutcome::PossibleExec | NativeOutcome::Ambiguous => None,
            };
            if let Some(state) = route_state {
                let mut route_settlements = Vec::new();
                for original in &operation.originals {
                    let claim = crate::delivery::DeliveryClaim {
                        original_id: original.original_id.clone(),
                        attempt_id: original.receipt_attempt.clone(),
                    };
                    if relay.route_attempt(&claim)?.is_some() {
                        route_settlements
                            .push(crate::route::RouteAttemptSettlement { claim, state });
                    }
                }
                for (field, _expected, next) in relay
                    .route_settlement_values(BatchId::new(operation.batch), &route_settlements)?
                {
                    txn.hset(&route_attempts, field, next).ignore();
                }
            }
            operation.receipts_committed = true;
            relay.append_handoff_receipts(&mut txn, &events)?;
            txn.hset(&journal, key, encode(&operation)).ignore();
            relay.execute_handoff(&txn)
        })?;
        let raw: String = self.conn.hget(&journal, key)?;
        let mut operation: NativeOperation = decode(&journal, &raw)?;
        if operation.settled {
            return Ok(true);
        }
        let NativeOutcome::Completed { reply, .. } = &operation.outcome else {
            return Ok(false);
        };
        if !operation.receipts_committed {
            return Ok(false);
        }
        for original in &operation.originals {
            let idempotency = format!(
                "native-reply:{}:{}",
                operation.recipient.thread_id, original.original_id
            );
            if self
                .conn
                .hexists::<_, _, bool>(self.keys.openshell_replies_key(), &idempotency)?
            {
                continue;
            }
            let sender = original.sender_queue.as_ref().ok_or(INVALID)?;
            let current = self
                .current_registration(sender)?
                .ok_or_else(|| Error::UnknownAgent(sender.clone()))?;
            let crate::DirectoryRead::Unique(destination) =
                self.directory_recipient(&current.binding.address)?
            else {
                return Ok(false);
            };
            if destination.registration.name != *sender {
                return Ok(false);
            }
            let message = Message {
                from: operation.recipient.lane.parse()?,
                to: Target::Agent(destination.proof.address.to_string().parse()?),
                text: format!(
                    "[reply batch={} thread={}] {}",
                    operation.batch, operation.recipient.thread_id, reply
                ),
                sent_at_ms: self.relay_now_ms()?,
                forwarded: false,
                assignment: None,
            };
            Self::validate_external_message(&message)?;
            Self::validate_message(&message)?;
            let mut publications = destination.fences;
            publications.push((
                journal.clone(),
                PublicationFence::HashFieldEquals {
                    field: key.to_owned(),
                    value: raw.clone(),
                },
            ));
            if !self.enqueue_receipted(
                &message,
                std::slice::from_ref(sender),
                &publications,
                Some(&idempotency),
            )? && !self
                .conn
                .hexists::<_, _, bool>(self.keys.openshell_replies_key(), &idempotency)?
            {
                return Ok(false);
            }
        }
        self.watched_handoff(std::slice::from_ref(&journal), |relay| {
            let current: String = relay.conn.hget(&journal, key)?;
            if current != raw {
                return Err(INVALID);
            }
            operation.settled = true;
            let mut txn = redis::pipe();
            txn.atomic();
            txn.hset(&journal, key, encode(&operation)).ignore();
            relay.execute_handoff(&txn)
        })?;
        Ok(true)
    }
}

fn native_event(
    operation: &NativeOperation,
    original: &NativeOriginal,
    now: i64,
    outcome: ReceiptOutcome,
    evidence: Option<DeliveryEvidence>,
) -> ReceiptEvent {
    ReceiptEvent {
        event_id: format!(
            "{}/{}/native-{outcome:?}",
            original.original_id, original.receipt_attempt
        ),
        original_id: original.original_id.clone(),
        attempt_id: Some(original.receipt_attempt.clone()),
        outcome,
        sender: original.message.from.to_string(),
        target: operation.lead.to_string(),
        event_time_ms: Some(now),
        observed_at_ms: now,
        evidence,
        reason: (outcome == ReceiptOutcome::DeadLettered).then(|| "undeliverable".to_owned()),
        handoff: None,
    }
}
