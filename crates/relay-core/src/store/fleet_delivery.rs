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
        CodexFleetReceipt, CodexQueueAcceptance, CodexQueueTakeBack, CodexSubmission, CodexTurn,
        DeliveryEvidence, FleetRelease, ManagedDelivery, ManagedDisposition, ManagedFailure,
        RECEIPT_WINDOW_MS, ReceiptEvent, ReceiptOutcome,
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
        if let Some(prior) = self.conn.get::<_, Option<String>>(&unresolved)? {
            if prior != owner {
                return Err(INVALID_CLAIM);
            }
            for claim in claims {
                let saved = self
                    .codex_fleet_receipt(agent, claim)?
                    .ok_or(INVALID_CLAIM)?;
                require_receipt(&saved, batch, session)?;
                let held = self
                    .held_fleet_row(agent, batch, session, claim)?
                    .ok_or(INVALID_CLAIM)?;
                held_body(&held, agent, batch, claim)?;
            }
            return Ok(());
        }
        let current = self.current_registration(agent)?.ok_or(INVALID_CLAIM)?;
        let crate::DirectoryRead::Unique(directory) =
            self.directory_recipient(&current.binding.address)?
        else {
            return Err(INVALID_CLAIM);
        };
        if directory.registration.name != *agent
            || directory.registration.session_id.as_ref() != Some(session)
        {
            return Err(INVALID_CLAIM);
        }
        let mut keys = self.fleet_receipt_keys(agent, claims);
        keys.extend([
            inflight.clone(),
            holding.clone(),
            unresolved.clone(),
            self.keys.machine_authority_key(),
        ]);
        self.watched_handoff(&keys, |relay| {
            relay.require_delivery_session(&directory)?;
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
                let (_, metadata) =
                    super::receipts::decode_delivery_entry(body).map_err(|_| INVALID_CLAIM)?;
                let admitted_binding = metadata
                    .ok_or(INVALID_CLAIM)?
                    .binding()?
                    .ok_or(INVALID_CLAIM)?;
                if directory.proof.binding.as_ref().is_none_or(|current| {
                    admitted_binding.identity != current.identity
                        || admitted_binding.native != current.native
                        || admitted_binding.queue != current.queue
                }) {
                    return Err(INVALID_CLAIM);
                }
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
                    takeback: None,
                    submission: None,
                };
                txn.hset(&holding, &claim.original_id, encode(&held))
                    .ignore()
                    .lrem(&inflight, 1, row)
                    .ignore();
                relay.write_fleet_receipt(&mut txn, &receipt)?;
            }
            if !managed {
                return Err(INVALID_CLAIM);
            }
            txn.set(&unresolved, &owner).ignore();
            relay.execute_machine_handoff(&txn, &directory.fences)
        })
    }

    /// Bind the exact native input once, before the one possible provider submission.
    #[implements("FR-075-AC-3", "FR-1583-AC-4")]
    pub fn bind_codex_fleet_submission(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        session: &SessionId,
        claims: &[DeliveryClaim],
        submission: &CodexSubmission,
    ) -> Result<()> {
        validate_claims(claims)?;
        if submission.client_message.is_nil()
            || !submission.home.is_absolute()
            || submission
                .home
                .components()
                .any(|component| component == std::path::Component::ParentDir)
        {
            return Err(INVALID_CLAIM);
        }
        let unresolved = self.keys.codex_fleet_unresolved_key(agent, session);
        let owner = fleet_owner(batch, claims);
        let mut complete = true;
        for claim in claims {
            let saved = self
                .codex_fleet_receipt(agent, claim)?
                .ok_or(INVALID_CLAIM)?;
            require_receipt(&saved, batch, session)?;
            if let Some(previous) = &saved.submission {
                if previous != submission {
                    return Err(INVALID_CLAIM);
                }
            } else {
                complete = false;
            }
        }
        if complete {
            return Ok(());
        }
        let current = self.current_registration(agent)?.ok_or(INVALID_CLAIM)?;
        let crate::DirectoryRead::Unique(directory) =
            self.directory_recipient(&current.binding.address)?
        else {
            return Err(INVALID_CLAIM);
        };
        if directory.registration.name != *agent
            || directory.registration.session_id.as_ref() != Some(session)
        {
            return Err(INVALID_CLAIM);
        }
        let mut keys = self.fleet_receipt_keys(agent, claims);
        keys.extend([
            unresolved.clone(),
            self.keys.codex_fleet_key(agent),
            self.keys.machine_authority_key(),
        ]);
        self.watched_handoff(&keys, |relay| {
            relay.require_delivery_session(&directory)?;
            let current: Option<String> = relay.conn.get(&unresolved)?;
            if current.as_ref() != Some(&owner) {
                return Err(INVALID_CLAIM);
            }
            let now = relay.relay_now_ms()?;
            let mut txn = redis::pipe();
            txn.atomic();
            for claim in claims {
                let mut record = relay
                    .codex_fleet_receipt(agent, claim)?
                    .ok_or(INVALID_CLAIM)?;
                require_receipt(&record, batch, session)?;
                if let Some(previous) = &record.submission {
                    if previous != submission {
                        return Err(INVALID_CLAIM);
                    }
                    continue;
                }
                if record.acceptance.is_some()
                    || record.consumed.is_some()
                    || record.failure.is_some()
                    || record
                        .managed
                        .as_ref()
                        .is_some_and(|managed| !managed.proof_live(now))
                    || relay
                        .held_fleet_row(agent, batch, session, claim)?
                        .is_none()
                {
                    return Err(INVALID_CLAIM);
                }
                let held = relay
                    .held_fleet_row(agent, batch, session, claim)?
                    .ok_or(INVALID_CLAIM)?;
                let body = held_body(&held, agent, batch, claim)?;
                let (_, metadata) =
                    super::receipts::decode_delivery_entry(body).map_err(|_| INVALID_CLAIM)?;
                let admitted = metadata
                    .ok_or(INVALID_CLAIM)?
                    .binding()?
                    .ok_or(INVALID_CLAIM)?;
                if directory.proof.binding.as_ref().is_none_or(|current| {
                    current.identity != admitted.identity
                        || current.native != admitted.native
                        || current.queue != admitted.queue
                }) {
                    return Err(INVALID_CLAIM);
                }
                relay.watch_assignment_proofs([body])?;
                if relay.check_fleet_body(agent, session, body)? && record.managed.is_none() {
                    return Err(INVALID_CLAIM);
                }
                record.submission = Some(submission.clone());
                relay.write_fleet_receipt(&mut txn, &record)?;
            }
            relay.execute_machine_handoff(&txn, &directory.fences)
        })
    }

    /// Return only definitely unsent originals; proved take-back settles per message kind.
    #[implements("FR-075-AC-11", "FR-075-AC-14")]
    pub fn release_codex_fleet(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        session: &SessionId,
        claims: &[DeliveryClaim],
        why: FleetRelease,
    ) -> Result<usize> {
        if let FleetRelease::VerifiedTakeBack(proof) = why {
            return self.take_back_codex_fleet(agent, batch, session, claims, proof);
        }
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
                relay.write_fleet_receipt(&mut txn, &record)?;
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
            if !events.is_empty() {
                relay.observe_delivery_phase(
                    batch,
                    crate::delivery_observation::DeliveryPhase::Requeued,
                    claims.to_vec(),
                );
            }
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
                if record.submission.as_ref().is_some_and(|submission| {
                    submission.client_message != acceptance.client_message
                }) {
                    return Err(INVALID_CLAIM);
                }
                if let Some(held) = relay.held_fleet_row(agent, batch, session, claim)? {
                    let body = held_body(&held, agent, batch, claim)?;
                    let ordinary = decode_delivery_entry(body)
                        .map_err(|_| INVALID_CLAIM)?
                        .0
                        .assignment
                        .is_none();
                    let current = record.submission.is_some()
                        && record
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
                relay.write_fleet_receipt(&mut txn, &record)?;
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
                let submission = record.submission.as_ref().ok_or(INVALID_CLAIM)?;
                if submission.client_message != turn.client_message
                    || turn.input_sha256 != Some(submission.input_sha256)
                {
                    return Err(INVALID_CLAIM);
                }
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
                            relay.queue_managed_notice(
                                &mut txn,
                                body,
                                agent,
                                record.managed.as_ref().ok_or(INVALID_CLAIM)?.deadline_ms,
                            )?;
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
                        relay.write_fleet_receipt(&mut txn, &record)?;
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
                relay.write_fleet_receipt(&mut txn, &record)?;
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

    /// Commit managed failure or ordinary restoration from exact take-back evidence.
    #[implements("FR-1581-AC-4", "FR-1583-AC-4")]
    fn take_back_codex_fleet(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        session: &SessionId,
        claims: &[DeliveryClaim],
        proof: CodexQueueTakeBack,
    ) -> Result<usize> {
        validate_claims(claims)?;
        require_observation(session, proof.session, proof.removed_at_ms)?;
        if proof.readback_at_ms < proof.removed_at_ms {
            return Err(INVALID_CLAIM);
        }
        let holding = self.keys.codex_fleet_key(agent);
        let unresolved = self.keys.codex_fleet_unresolved_key(agent, session);
        let inbox = self.keys.inbox_key(agent);
        let dead = self.keys.dead_letter_key(agent);
        let owner = fleet_owner(batch, claims);
        let mut keys = self.fleet_receipt_keys(agent, claims);
        keys.extend([
            holding.clone(),
            unresolved.clone(),
            inbox.clone(),
            dead.clone(),
            self.keys.receipt_stream_key(),
            self.keys.receipt_meta_key(),
        ]);
        self.watched_handoff(&keys, |relay| {
            let now = relay.relay_now_ms()?;
            let current: Option<String> = relay.conn.get(&unresolved)?;
            let mut txn = redis::pipe();
            txn.atomic();
            let mut events = Vec::new();
            let mut ordinary = Vec::new();
            let mut changed = 0;
            relay.key_type(&inbox, "list")?;
            relay.key_type(&dead, "list")?;
            for claim in claims {
                let mut record = relay
                    .codex_fleet_receipt(agent, claim)?
                    .ok_or(INVALID_CLAIM)?;
                require_receipt(&record, batch, session)?;
                if let Some(previous) = record.takeback {
                    if previous != proof {
                        return Err(INVALID_CLAIM);
                    }
                    continue;
                }
                if current.as_ref() != Some(&owner)
                    || record.consumed.is_some()
                    || record.submission.is_none()
                    || record
                        .managed
                        .as_ref()
                        .is_some_and(|managed| managed.historical_turn.is_some())
                {
                    return Err(INVALID_CLAIM);
                }
                let accepted = record.acceptance.ok_or(INVALID_CLAIM)?;
                if accepted.session != proof.session
                    || accepted.queued_submission != proof.queued_submission
                    || accepted.client_message != proof.client_message
                {
                    return Err(INVALID_CLAIM);
                }
                let held = relay
                    .held_fleet_row(agent, batch, session, claim)?
                    .ok_or(INVALID_CLAIM)?;
                let body = held_body(&held, agent, batch, claim)?;
                let managed_original = decode_delivery_entry(body)
                    .map_err(|_| INVALID_CLAIM)?
                    .0
                    .assignment
                    .is_some();
                if managed_original {
                    let managed = record.managed.as_mut().ok_or(INVALID_CLAIM)?;
                    let already_failed = managed.disposition == ManagedDisposition::Failed;
                    managed.disposition = ManagedDisposition::Failed;
                    if !already_failed {
                        managed.reason = Some(if now >= managed.deadline_ms {
                            ManagedFailure::ProofDeadlineElapsed
                        } else {
                            ManagedFailure::VerifiedTakeBack
                        });
                    }
                    managed.may_still_execute = false;
                    record.failure = Some("managed_not_consumed".into());
                    if !already_failed {
                        relay.queue_managed_notice(
                            &mut txn,
                            body,
                            agent,
                            record.managed.as_ref().ok_or(INVALID_CLAIM)?.deadline_ms,
                        )?;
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
                    txn.rpush(&dead, body).ignore();
                } else {
                    ordinary.push(pending_delivery_entry(body)?);
                    record.failure = Some("ordinary_taken_back".into());
                    events.push(legacy_event(
                        &record,
                        body,
                        now,
                        "verified_takeback",
                        ReceiptOutcome::Requeued,
                        None,
                        Some("codex_item_taken_back_verified"),
                    )?);
                }
                record.takeback = Some(proof);
                relay.write_fleet_receipt(&mut txn, &record)?;
                relay.release_fleet_row(&mut txn, agent, claim);
                txn.hset(
                    relay.keys.receipt_meta_key(),
                    format!("managed-recovery:{}", claim.original_id),
                    encode(&record),
                )
                .ignore();
                changed += 1;
            }
            if changed > 0 {
                txn.del(&unresolved).ignore();
                let cap =
                    i64::try_from(super::inflight::DEAD_LETTER_CAP).map_err(|_| INVALID_CLAIM)?;
                txn.cmd("LTRIM").arg(&dead).arg(-cap).arg(-1).ignore();
            }
            if !ordinary.is_empty() {
                ordinary.reverse();
                txn.lpush(&inbox, ordinary).ignore();
            }
            relay.append_handoff_receipts(&mut txn, &events)?;
            txn.cmd("PING").ignore();
            relay.execute_handoff(&txn)?;
            for event in &events {
                let phase = if event.outcome == ReceiptOutcome::DeadLettered {
                    crate::delivery_observation::DeliveryPhase::Failed
                } else {
                    crate::delivery_observation::DeliveryPhase::Requeued
                };
                relay.observe_delivery_phase(
                    batch,
                    phase,
                    vec![DeliveryClaim {
                        original_id: event.original_id.clone(),
                        attempt_id: event.attempt_id.clone().ok_or(INVALID_CLAIM)?,
                    }],
                );
            }
            Ok(claims.len())
        })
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
                relay.queue_managed_notice(
                    &mut txn,
                    body,
                    agent,
                    record.managed.as_ref().ok_or(INVALID_CLAIM)?.deadline_ms,
                )?;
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
                relay.write_fleet_receipt(&mut txn, &record)?;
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

    #[implements("FR-1581-AC-4", "FR-1583-AC-4")]
    fn write_fleet_receipt(
        &self,
        txn: &mut redis::Pipeline,
        record: &CodexFleetReceipt,
    ) -> Result<()> {
        let key = self
            .keys
            .codex_fleet_receipt_key(&record.recipient, &record.claim);
        let unresolved_effect = record.managed.as_ref().map_or(
            record.consumed.is_none() && !record.restored_unsent && record.takeback.is_none(),
            |managed| managed.may_still_execute,
        );
        if !unresolved_effect && (record.consumed.is_some() || record.failure.is_some()) {
            let retention = u64::try_from(RECEIPT_WINDOW_MS).map_err(|_| INVALID_CLAIM)?;
            txn.pset_ex(key, encode(record), retention).ignore();
        } else {
            txn.set(&key, encode(record)).ignore().persist(key).ignore();
        }
        Ok(())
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
