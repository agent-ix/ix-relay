//! Atomic custody and versioned readback for native Codex Fleet assignments.

use std::collections::BTreeSet;

use ix_trace_rs::implements;
use redis::Commands;
use serde::{Deserialize, Serialize};

use super::{
    Relay, decode,
    delivery::claimed_body,
    encode,
    receipts::{decode_delivery_entry, pending_delivery_entry},
};
use crate::{
    AgentName, BatchId, Error, Popper, Result, SessionId,
    delivery::{AssignmentState, DeliveryClaim},
    receipts::{
        CodexFleetReceipt, CodexQueueAcceptance, CodexTurn, DeliveryEvidence, FleetRelease,
        ManagedDelivery, ManagedDisposition, ManagedFailure, RECEIPT_WINDOW_MS, ReceiptEvent,
        ReceiptOutcome,
    },
};

const MAX_FLEET_CLAIMS: usize = 50;
const INVALID_CLAIM: Error =
    Error::DeliveryPreparation("Fleet settlement claim cannot be verified");

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct HeldFleetRow {
    binding: String,
    row: String,
}

impl Relay {
    /// Seal and move the exact live claims outside ordinary pop and reaping before native input.
    #[implements("FR-075-AC-11")]
    pub fn reserve_codex_fleet(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        session: &SessionId,
        claims: &[DeliveryClaim],
    ) -> Result<()> {
        validate_claims(claims)?;
        let inflight = self.keys.inflight_key(agent);
        let holding = self.keys.codex_fleet_key(agent);
        let unresolved = self.keys.codex_fleet_unresolved_key(agent, session);
        let owner = fleet_owner(batch, claims);
        let mut keys = self.fleet_receipt_keys(agent, claims);
        keys.extend([inflight.clone(), holding.clone(), unresolved.clone()]);
        self.watched_handoff(&keys, |relay| {
            let prior: Option<String> = relay.conn.get(&unresolved)?;
            if prior.as_ref().is_some_and(|prior| prior != &owner) {
                return Err(INVALID_CLAIM);
            }
            let active: Vec<Vec<u8>> = relay.conn.lrange(&inflight, 0, -1)?;
            relay.watch_assignment_proofs(
                active
                    .iter()
                    .filter_map(|row| claimed_body(row, batch, Popper::Watcher)),
            )?;
            let now = relay.relay_now_ms()?;
            let mut managed = false;
            let mut txn = redis::pipe();
            txn.atomic();
            for claim in claims {
                let saved = relay.codex_fleet_receipt(agent, claim)?;
                if let Some(saved) = saved {
                    if prior.is_none() {
                        return Err(INVALID_CLAIM);
                    }
                    require_receipt(&saved, batch, session)?;
                    let held = relay
                        .held_fleet_row(agent, batch, session, claim)?
                        .ok_or(INVALID_CLAIM)?;
                    let body = held_body(&held, agent, batch, claim)?;
                    relay.watch_assignment_proofs([body])?;
                    managed |= relay.check_fleet_body(agent, session, body)?;
                    continue;
                }
                if prior.is_some() {
                    return Err(INVALID_CLAIM);
                }
                let mut candidates = active.iter().filter_map(|row| {
                    let body = claimed_body(row, batch, Popper::Watcher)?;
                    let deadline = std::str::from_utf8(row.split(|byte| *byte == b' ').nth(2)?)
                        .ok()?
                        .parse::<i64>()
                        .ok()?;
                    (deadline > now && matches_claim(body, agent, claim)).then_some((row, body))
                });
                let (row, body) = candidates.next().ok_or(INVALID_CLAIM)?;
                if candidates.next().is_some()
                    || relay
                        .conn
                        .hexists::<_, _, bool>(&holding, &claim.original_id)?
                {
                    return Err(INVALID_CLAIM);
                }
                let row_managed = relay.check_fleet_body(agent, session, body)?;
                managed |= row_managed;
                let held = HeldFleetRow {
                    binding: binding(batch, session, claim),
                    row: std::str::from_utf8(row)
                        .map_err(|_| INVALID_CLAIM)?
                        .to_owned(),
                };
                let receipt = CodexFleetReceipt {
                    schema: 2,
                    recipient: agent.clone(),
                    session: session.clone(),
                    batch: batch.get(),
                    claim: claim.clone(),
                    acceptance: None,
                    consumed: None,
                    failure: None,
                    managed: row_managed
                        .then(|| ManagedDelivery::submitted(now).ok_or(INVALID_CLAIM))
                        .transpose()?,
                    restored_unsent: false,
                };
                txn.hset(&holding, &claim.original_id, encode(&held))
                    .ignore()
                    .lrem(&inflight, 1, row)
                    .ignore();
                relay.write_fleet_receipt(&mut txn, &receipt);
            }
            if !managed {
                return Err(INVALID_CLAIM);
            }
            txn.set(&unresolved, &owner).ignore();
            relay.execute_handoff(&txn)
        })
    }

    /// Return exclusively held originals that Codex will not read where they were sent.
    #[implements("FR-075-AC-11", "FR-075-AC-14")]
    pub fn release_codex_fleet(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        session: &SessionId,
        claims: &[DeliveryClaim],
        why: FleetRelease,
    ) -> Result<usize> {
        // A legacy "unread" observation does not prove no late application and cannot
        // grant restoration of a possibly submitted managed original.
        if why == FleetRelease::Unread {
            return Err(INVALID_CLAIM);
        }
        validate_claims(claims)?;
        let inbox = self.keys.inbox_key(agent);
        let holding = self.keys.codex_fleet_key(agent);
        let unresolved = self.keys.codex_fleet_unresolved_key(agent, session);
        let owner = fleet_owner(batch, claims);
        let mut keys = self.fleet_receipt_keys(agent, claims);
        keys.extend([
            inbox.clone(),
            holding.clone(),
            unresolved.clone(),
            self.keys.receipt_stream_key(),
            self.keys.receipt_meta_key(),
        ]);
        self.watched_handoff(&keys, |relay| {
            let now = relay.relay_now_ms()?;
            let mut txn = redis::pipe();
            txn.atomic();
            let mut events = Vec::new();
            let mut restored = 0;
            let mut pending_rows = Vec::new();
            relay.key_type(&inbox, "list")?;
            for claim in claims {
                let Some(mut record) = relay.codex_fleet_receipt(agent, claim)? else {
                    continue;
                };
                require_receipt(&record, batch, session)?;
                if record.restored_unsent
                    || record.managed.as_ref().is_some_and(|managed| {
                        managed.disposition == ManagedDisposition::NotSubmitted
                    })
                {
                    restored += 1;
                    continue;
                }
                if (why == FleetRelease::Unsent && record.acceptance.is_some())
                    || record.consumed.is_some()
                    || record.failure.is_some()
                {
                    return Err(INVALID_CLAIM);
                }
                let held = relay
                    .held_fleet_row(agent, batch, session, claim)?
                    .ok_or(INVALID_CLAIM)?;
                let body = held_body(&held, agent, batch, claim)?;
                pending_rows.push(pending_delivery_entry(body)?);
                events.push(legacy_event(
                    &record,
                    body,
                    now,
                    "requeued",
                    ReceiptOutcome::Requeued,
                    None,
                    Some(why.code()),
                )?);
                record.failure = Some(why.code().into());
                record.restored_unsent = true;
                if let Some(managed) = record.managed.as_mut() {
                    managed.disposition = ManagedDisposition::NotSubmitted;
                    managed.may_still_execute = false;
                }
                relay.write_fleet_receipt(&mut txn, &record);
                relay.release_fleet_row(&mut txn, agent, claim);
                restored += 1;
            }
            if !pending_rows.is_empty() {
                let prior: Option<String> = relay.conn.get(&unresolved)?;
                if prior.as_ref() != Some(&owner) {
                    return Err(INVALID_CLAIM);
                }
                for row in pending_rows.iter().rev() {
                    txn.lpush(&inbox, row).ignore();
                }
                txn.del(&unresolved).ignore();
            }
            relay.append_handoff_receipts(&mut txn, &events)?;
            txn.cmd("PING").ignore();
            relay.execute_handoff(&txn)?;
            Ok(restored)
        })
    }

    /// Record independent acceptance while preserving the original receipt stream's wire format.
    #[implements("FR-075-AC-11")]
    pub fn record_codex_fleet_acceptance(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        session: &SessionId,
        claims: &[DeliveryClaim],
        acceptance: CodexQueueAcceptance,
    ) -> Result<usize> {
        validate_claims(claims)?;
        require_observation(session, acceptance.session, acceptance.first_observed_at_ms)?;
        let mut keys = self.fleet_receipt_keys(agent, claims);
        keys.extend([
            self.keys.codex_fleet_key(agent),
            self.keys.receipt_stream_key(),
            self.keys.receipt_meta_key(),
        ]);
        self.watched_handoff(&keys, |relay| {
            let now = relay.relay_now_ms()?;
            let mut txn = redis::pipe();
            txn.atomic();
            let mut events = Vec::new();
            for claim in claims {
                let mut record = relay
                    .codex_fleet_receipt(agent, claim)?
                    .ok_or(INVALID_CLAIM)?;
                require_receipt(&record, batch, session)?;
                if let Some(previous) = record.acceptance {
                    if previous != acceptance {
                        return Err(INVALID_CLAIM);
                    }
                    continue;
                }
                if let Some(held) = relay.held_fleet_row(agent, batch, session, claim)? {
                    let body = held_body(&held, agent, batch, claim)?;
                    let ordinary = decode_delivery_entry(body)
                        .map_err(|_| INVALID_CLAIM)?
                        .0
                        .assignment
                        .is_none();
                    let current = record
                        .managed
                        .as_ref()
                        .map_or(ordinary, |managed| managed.proof_live(now));
                    if current {
                        events.push(legacy_event(
                            &record,
                            body,
                            now,
                            "delivered",
                            ReceiptOutcome::Delivered,
                            Some(DeliveryEvidence::CodexQueued),
                            None,
                        )?);
                    }
                } else if record.consumed.is_none() {
                    return Err(INVALID_CLAIM);
                }
                record.acceptance = Some(acceptance);
                relay.write_fleet_receipt(&mut txn, &record);
            }
            relay.append_handoff_receipts(&mut txn, &events)?;
            txn.cmd("PING").ignore();
            relay.execute_handoff(&txn)?;
            if !events.is_empty() {
                relay.observe_delivery_phase(
                    batch,
                    crate::delivery_observation::DeliveryPhase::ConsumptionPending,
                    claims.to_vec(),
                );
            }
            Ok(claims.len())
        })
    }

    /// Commit the exact native turn and release its protected originals, including on retry.
    #[implements("FR-075-AC-11")]
    pub fn settle_codex_fleet(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        session: &SessionId,
        claims: &[DeliveryClaim],
        turn: CodexTurn,
    ) -> Result<usize> {
        validate_claims(claims)?;
        require_observation(session, turn.session, turn.first_observed_at_ms)?;
        let unresolved = self.keys.codex_fleet_unresolved_key(agent, session);
        let owner = fleet_owner(batch, claims);
        let mut keys = self.fleet_receipt_keys(agent, claims);
        keys.extend([
            self.keys.codex_fleet_key(agent),
            unresolved.clone(),
            self.keys.receipt_stream_key(),
            self.keys.receipt_meta_key(),
        ]);
        self.watched_handoff(&keys, |relay| {
            let now = relay.relay_now_ms()?;
            let mut events = Vec::new();
            let mut txn = redis::pipe();
            txn.atomic();
            let current: Option<String> = relay.conn.get(&unresolved)?;
            let mut settled = 0;
            for claim in claims {
                let mut record = relay
                    .codex_fleet_receipt(agent, claim)?
                    .ok_or(INVALID_CLAIM)?;
                require_receipt(&record, batch, session)?;
                let held = relay.held_fleet_row(agent, batch, session, claim)?;
                if record.consumed.is_some() {
                    if record.consumed != Some(turn) || held.is_some() {
                        return Err(INVALID_CLAIM);
                    }
                    settled += 1;
                    continue;
                }
                if current.as_ref() != Some(&owner) {
                    return Err(INVALID_CLAIM);
                }
                let held = held.ok_or(INVALID_CLAIM)?;
                let body = held_body(&held, agent, batch, claim)?;
                relay.watch_assignment_proofs([body])?;
                let ordinary = decode_delivery_entry(body)
                    .map_err(|_| INVALID_CLAIM)?
                    .0
                    .assignment
                    .is_none();
                if !ordinary {
                    let current_scope = match relay.check_fleet_body(agent, session, body) {
                        Ok(current) => current,
                        Err(Error::DeliveryPreparation(_)) => false,
                        Err(error) => return Err(error),
                    };
                    let managed = record.managed.as_mut().ok_or(INVALID_CLAIM)?;
                    if !managed.proof_live(now) || !current_scope {
                        if managed.historical_turn.is_some_and(|prior| prior != turn) {
                            return Err(INVALID_CLAIM);
                        }
                        managed.historical_turn = Some(turn);
                        if now >= managed.deadline_ms
                            && managed.disposition == ManagedDisposition::ConsumptionPending
                        {
                            managed.disposition = ManagedDisposition::Failed;
                            managed.reason = Some(ManagedFailure::ProofDeadlineElapsed);
                            record.failure = Some("managed_not_consumed".into());
                            events.push(legacy_event(
                                &record,
                                body,
                                now,
                                "managed_failed",
                                ReceiptOutcome::DeadLettered,
                                None,
                                Some("managed_not_consumed"),
                            )?);
                        }
                        relay.write_fleet_receipt(&mut txn, &record);
                        continue;
                    }
                    managed.disposition = ManagedDisposition::Consumed;
                    managed.may_still_execute = false;
                }
                record.consumed = Some(turn);
                settled += 1;
                events.push(legacy_event(
                    &record,
                    body,
                    now,
                    "acknowledged",
                    ReceiptOutcome::Acknowledged,
                    None,
                    None,
                )?);
                relay.write_fleet_receipt(&mut txn, &record);
                relay.release_fleet_row(&mut txn, agent, claim);
            }
            let all_consumed = settled == claims.len();
            if all_consumed {
                txn.del(&unresolved).ignore();
            }
            relay.append_handoff_receipts(&mut txn, &events)?;
            txn.cmd("PING").ignore();
            relay.execute_handoff(&txn)?;
            if all_consumed && !events.is_empty() {
                relay.observe_delivery_phase(
                    batch,
                    crate::delivery_observation::DeliveryPhase::Consumed,
                    claims.to_vec(),
                );
            }
            Ok(settled)
        })
    }

    /// Read the exact original and attempt in the versioned Fleet receipt surface.
    #[implements("FR-075-AC-11")]
    pub fn codex_fleet_receipt(
        &mut self,
        agent: &AgentName,
        claim: &DeliveryClaim,
    ) -> Result<Option<CodexFleetReceipt>> {
        validate_claims(std::slice::from_ref(claim))?;
        let key = self.keys.codex_fleet_receipt_key(agent, claim);
        let raw: Option<String> = self.conn.get(&key)?;
        let record: Option<CodexFleetReceipt> = raw
            .as_deref()
            .map(|contents| decode(&key, contents))
            .transpose()?;
        if record.as_ref().is_some_and(|record| {
            !matches!(record.schema, 1 | 2)
                || record.recipient != *agent
                || record.claim != *claim
                || record.managed.as_ref().is_some_and(|managed| {
                    managed.submitted_at_ms <= 0
                        || managed.submitted_at_ms.checked_add(45_000) != Some(managed.deadline_ms)
                })
        }) {
            return Err(INVALID_CLAIM);
        }
        Ok(record)
    }

    /// Apply the original P4 deadline without releasing possible original native effects.
    /// A missing legacy clock is retained as uncertainty, never reset at recovery.
    #[implements("FR-1581-AC-2", "FR-1583-AC-2", "FR-1583-AC-4")]
    pub fn expire_codex_fleet(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        session: &SessionId,
        claims: &[DeliveryClaim],
    ) -> Result<usize> {
        validate_claims(claims)?;
        let mut keys = self.fleet_receipt_keys(agent, claims);
        keys.extend([
            self.keys.codex_fleet_key(agent),
            self.keys.receipt_stream_key(),
            self.keys.receipt_meta_key(),
        ]);
        self.watched_handoff(&keys, |relay| {
            let now = relay.relay_now_ms()?;
            let mut txn = redis::pipe();
            txn.atomic();
            let mut events = Vec::new();
            for claim in claims {
                let mut record = relay
                    .codex_fleet_receipt(agent, claim)?
                    .ok_or(INVALID_CLAIM)?;
                require_receipt(&record, batch, session)?;
                let Some(managed) = record.managed.as_mut() else {
                    continue;
                };
                if managed.disposition != ManagedDisposition::ConsumptionPending
                    || now < managed.deadline_ms
                {
                    continue;
                }
                managed.disposition = ManagedDisposition::Failed;
                managed.reason = Some(ManagedFailure::ProofDeadlineElapsed);
                record.failure = Some("managed_not_consumed".into());
                let held = relay
                    .held_fleet_row(agent, batch, session, claim)?
                    .ok_or(INVALID_CLAIM)?;
                let body = held_body(&held, agent, batch, claim)?;
                events.push(legacy_event(
                    &record,
                    body,
                    now,
                    "managed_failed",
                    ReceiptOutcome::DeadLettered,
                    None,
                    Some("managed_not_consumed"),
                )?);
                // This recovery projection and pending notice use the same original and
                // transaction as the terminal result; native custody stays fenced.
                txn.hset(
                    relay.keys.receipt_meta_key(),
                    format!("managed-recovery:{}", claim.original_id),
                    encode(&record),
                )
                .ignore();
                relay.write_fleet_receipt(&mut txn, &record);
            }
            relay.append_handoff_receipts(&mut txn, &events)?;
            txn.cmd("PING").ignore();
            relay.execute_handoff(&txn)?;
            if !events.is_empty() {
                relay.observe_delivery_phase(
                    batch,
                    crate::delivery_observation::DeliveryPhase::Failed,
                    claims.to_vec(),
                );
            }
            Ok(events.len())
        })
    }

    fn fleet_receipt_keys(&self, agent: &AgentName, claims: &[DeliveryClaim]) -> Vec<String> {
        claims
            .iter()
            .map(|claim| self.keys.codex_fleet_receipt_key(agent, claim))
            .collect()
    }

    fn write_fleet_receipt(&self, txn: &mut redis::Pipeline, record: &CodexFleetReceipt) {
        let key = self
            .keys
            .codex_fleet_receipt_key(&record.recipient, &record.claim);
        if record.consumed.is_some() || record.failure.is_some() {
            txn.pset_ex(key, encode(record), RECEIPT_WINDOW_MS as u64)
                .ignore();
        } else {
            txn.set(key, encode(record)).ignore();
        }
    }

    fn check_fleet_body(
        &mut self,
        agent: &AgentName,
        session: &SessionId,
        body: &[u8],
    ) -> Result<bool> {
        let (message, _) = decode_delivery_entry(body).map_err(|_| INVALID_CLAIM)?;
        let Some(stamp) = message.assignment else {
            return Ok(false);
        };
        if stamp.session != *session
            || self.check_assignment(agent, &stamp)? != AssignmentState::Current
        {
            return Err(INVALID_CLAIM);
        }
        Ok(true)
    }

    fn held_fleet_row(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        session: &SessionId,
        claim: &DeliveryClaim,
    ) -> Result<Option<HeldFleetRow>> {
        let key = self.keys.codex_fleet_key(agent);
        let raw: Option<String> = self.conn.hget(&key, &claim.original_id)?;
        let held: Option<HeldFleetRow> = raw
            .as_deref()
            .map(|value| decode(&key, value))
            .transpose()?;
        if held
            .as_ref()
            .is_some_and(|row| row.binding != binding(batch, session, claim))
        {
            return Err(INVALID_CLAIM);
        }
        Ok(held)
    }

    fn release_fleet_row(
        &self,
        txn: &mut redis::Pipeline,
        agent: &AgentName,
        claim: &DeliveryClaim,
    ) {
        txn.hdel(self.keys.codex_fleet_key(agent), &claim.original_id)
            .ignore()
            .hdel(
                self.keys.receipt_meta_key(),
                format!("pending:{}/{}", claim.original_id, claim.attempt_id),
            )
            .ignore();
    }
}

fn binding(batch: BatchId, session: &SessionId, claim: &DeliveryClaim) -> String {
    format!("{batch}/{session}/{}", claim.attempt_id)
}

fn fleet_owner(batch: BatchId, claims: &[DeliveryClaim]) -> String {
    encode(&(batch.get(), claims))
}

fn validate_claims(claims: &[DeliveryClaim]) -> Result<()> {
    let mut originals = BTreeSet::new();
    if claims.is_empty()
        || claims.len() > MAX_FLEET_CLAIMS
        || claims.iter().any(|claim| {
            claim.original_id.is_empty()
                || claim.original_id.len() > 128
                || claim.attempt_id.is_empty()
                || claim.attempt_id.len() > 128
                || !originals.insert(claim.original_id.as_str())
        })
    {
        return Err(INVALID_CLAIM);
    }
    Ok(())
}

fn require_receipt(record: &CodexFleetReceipt, batch: BatchId, session: &SessionId) -> Result<()> {
    if record.batch == batch.get() && record.session == *session {
        Ok(())
    } else {
        Err(INVALID_CLAIM)
    }
}

fn require_observation(session: &SessionId, observed: uuid::Uuid, observed_ms: i64) -> Result<()> {
    if session.as_str().parse::<uuid::Uuid>() == Ok(observed) && observed_ms > 0 {
        Ok(())
    } else {
        Err(INVALID_CLAIM)
    }
}

fn matches_claim(body: &[u8], agent: &AgentName, claim: &DeliveryClaim) -> bool {
    decode_delivery_entry(body).is_ok_and(|(_, metadata)| {
        metadata.is_some_and(|meta| {
            meta.recipient == agent.as_str()
                && meta.original == claim.original_id
                && meta.attempt.as_deref() == Some(claim.attempt_id.as_str())
        })
    })
}

fn held_body<'a>(
    held: &'a HeldFleetRow,
    agent: &AgentName,
    batch: BatchId,
    claim: &DeliveryClaim,
) -> Result<&'a [u8]> {
    claimed_body(held.row.as_bytes(), batch, Popper::Watcher)
        .filter(|body| matches_claim(body, agent, claim))
        .ok_or(INVALID_CLAIM)
}

fn legacy_event(
    record: &CodexFleetReceipt,
    body: &[u8],
    now: i64,
    suffix: &str,
    outcome: ReceiptOutcome,
    evidence: Option<DeliveryEvidence>,
    reason: Option<&str>,
) -> Result<ReceiptEvent> {
    let (message, _) = decode_delivery_entry(body).map_err(|_| INVALID_CLAIM)?;
    Ok(ReceiptEvent {
        event_id: format!(
            "{}/{}/{suffix}",
            record.claim.original_id, record.claim.attempt_id
        ),
        original_id: record.claim.original_id.clone(),
        attempt_id: Some(record.claim.attempt_id.clone()),
        outcome,
        sender: message.from.to_string(),
        target: record.recipient.to_string(),
        event_time_ms: (outcome != ReceiptOutcome::Delivered).then_some(now),
        observed_at_ms: now,
        evidence,
        reason: reason.map(str::to_owned),
        handoff: None,
    })
}
