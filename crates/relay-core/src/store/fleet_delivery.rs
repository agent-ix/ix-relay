//! Shared ownership of exact Fleet originals during native delivery.

use std::collections::BTreeSet;

use ix_trace_rs::implements;
use redis::{Commands, streams::StreamRangeReply};

use super::{
    Relay, decode, delivery::claimed_body, inflight::DEAD_LETTER_CAP,
    receipts::decode_delivery_entry,
};
use crate::{
    AgentName, BatchId, Error, Popper, Result, SessionId,
    delivery::{AssignmentState, DeliveryClaim},
    receipts::{
        CodexQueueAcceptance, CodexTurn, DeadLetterReason, DeliveryEvidence, RECEIPT_WINDOW_MS,
        ReceiptEvent, ReceiptOutcome,
    },
};

const MAX_FLEET_CLAIMS: usize = 50;
const MAX_REAPED_INBOX_ROWS: isize = 4096;
const INVALID_CLAIM: Error =
    Error::DeliveryPreparation("Fleet settlement claim cannot be verified");

fn binding(batch: BatchId, session: &SessionId, claim: &DeliveryClaim) -> String {
    format!("{batch}/{session}/{}", claim.attempt_id)
}

impl Relay {
    /// Record the first verified native queue observation for every exact original.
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
        if session.as_str().parse::<uuid::Uuid>() != Ok(acceptance.session)
            || acceptance.first_observed_at_ms <= 0
        {
            return Err(INVALID_CLAIM);
        }
        let fence = self.keys.codex_fleet_key(agent);
        let mut keys = vec![
            fence.clone(),
            self.keys.receipt_stream_key(),
            self.keys.receipt_meta_key(),
        ];
        keys.extend(
            claims
                .iter()
                .map(|claim| self.keys.codex_fleet_settled_key(agent, &claim.original_id)),
        );
        self.watched_handoff(&keys, |relay| {
            let now = relay.relay_now_ms()?;
            let mut events = Vec::new();
            for claim in claims {
                let expected = binding(batch, session, claim);
                let pending: Option<String> = relay.conn.hget(&fence, &claim.original_id)?;
                let settled: Option<String> = relay.conn.get(
                    relay
                        .keys
                        .codex_fleet_settled_key(agent, &claim.original_id),
                )?;
                let exact = match (pending, settled) {
                    (Some(current), None) | (None, Some(current)) => current == expected,
                    _ => false,
                };
                if !exact {
                    return Err(INVALID_CLAIM);
                }
                let suffix = "codex_queue_accepted";
                let outcome = ReceiptOutcome::CodexQueueAccepted;
                let evidence = Some(DeliveryEvidence::CodexQueueAccepted(acceptance));
                if let Some(replay) = relay.fleet_event(agent, claim, suffix, outcome)? {
                    if replay.evidence != evidence {
                        return Err(INVALID_CLAIM);
                    }
                } else {
                    let original = relay
                        .fleet_event(
                            agent,
                            claim,
                            "attempt_started",
                            ReceiptOutcome::AttemptStarted,
                        )?
                        .ok_or(INVALID_CLAIM)?;
                    events.push(fleet_event(&original, now, suffix, outcome, evidence, None));
                }
            }
            let mut txn = redis::pipe();
            txn.atomic();
            relay.append_handoff_receipts(&mut txn, &events)?;
            txn.cmd("PING").ignore();
            relay.execute_handoff(&txn)?;
            Ok(claims.len())
        })
    }

    /// Fence the exact prepared originals before the watcher can submit a native Fleet item.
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
        let fence = self.keys.codex_fleet_key(agent);
        self.watched_handoff(&[inflight.clone(), fence.clone()], |relay| {
            let current: Vec<Vec<u8>> = relay.conn.lrange(&inflight, 0, -1)?;
            relay.watch_assignment_proofs(
                current
                    .iter()
                    .filter_map(|row| claimed_body(row, batch, Popper::Watcher)),
            )?;
            let now = relay.relay_now_ms()?;
            let mut txn = redis::pipe();
            txn.atomic();
            let mut managed = false;
            for claim in claims {
                let mut found = current.iter().filter_map(|row| {
                    let body = claimed_body(row, batch, Popper::Watcher)?;
                    let deadline = std::str::from_utf8(row.split(|byte| *byte == b' ').nth(2)?)
                        .ok()?
                        .parse::<i64>()
                        .ok()?;
                    (deadline > now && matches_claim(body, agent, claim, true)).then_some(body)
                });
                let body = found.next().ok_or(INVALID_CLAIM)?;
                if found.next().is_some() {
                    return Err(INVALID_CLAIM);
                }
                let (message, _) = decode_delivery_entry(body).map_err(|_| INVALID_CLAIM)?;
                if let Some(stamp) = message.assignment {
                    if stamp.session != *session
                        || relay.check_assignment(agent, &stamp)? != AssignmentState::Current
                    {
                        return Err(INVALID_CLAIM);
                    }
                    managed = true;
                }
                let prior: Option<String> = relay.conn.hget(&fence, &claim.original_id)?;
                let expected = binding(batch, session, claim);
                if prior.is_some_and(|prior| prior != expected) {
                    return Err(INVALID_CLAIM);
                }
                txn.hset(&fence, &claim.original_id, expected).ignore();
            }
            if !managed {
                return Err(INVALID_CLAIM);
            }
            relay.execute_handoff(&txn)
        })
    }

    /// Release the exact reservation once no provider add can have occurred.
    #[implements("FR-075-AC-11")]
    pub fn release_unsent_codex_fleet(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        session: &SessionId,
        claims: &[DeliveryClaim],
    ) -> Result<()> {
        validate_claims(claims)?;
        let fence = self.keys.codex_fleet_key(agent);
        self.watched_handoff(std::slice::from_ref(&fence), |relay| {
            let mut txn = redis::pipe();
            txn.atomic();
            for claim in claims {
                let prior: Option<String> = relay.conn.hget(&fence, &claim.original_id)?;
                if let Some(prior) = prior {
                    if prior != binding(batch, session, claim) {
                        return Err(INVALID_CLAIM);
                    }
                    txn.hdel(&fence, &claim.original_id).ignore();
                }
            }
            txn.cmd("PING").ignore();
            relay.execute_handoff(&txn)
        })
    }

    /// Settle an exact Fleet attempt, including originals reaped back to the inbox.
    /// Repeated settlement proves the previously committed exact receipts.
    #[implements("FR-075-AC-11")]
    pub fn settle_codex_fleet(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        session: &SessionId,
        claims: &[DeliveryClaim],
        settlement: std::result::Result<CodexTurn, DeadLetterReason>,
    ) -> Result<usize> {
        validate_claims(claims)?;
        if settlement
            .as_ref()
            .is_ok_and(|turn| session.as_str().parse::<uuid::Uuid>() != Ok(turn.session))
        {
            return Err(INVALID_CLAIM);
        }
        let inbox = self.keys.inbox_key(agent);
        let inflight = self.keys.inflight_key(agent);
        let dead = self.keys.dead_letter_key(agent);
        let fence = self.keys.codex_fleet_key(agent);
        let stream = self.keys.receipt_stream_key();
        let meta = self.keys.receipt_meta_key();
        let mut keys = vec![
            inbox.clone(),
            inflight.clone(),
            dead.clone(),
            fence.clone(),
            stream,
            meta.clone(),
        ];
        keys.extend(
            claims
                .iter()
                .map(|claim| self.keys.codex_fleet_settled_key(agent, &claim.original_id)),
        );
        self.watched_handoff(&keys, |relay| {
            let active: Vec<Vec<u8>> = relay.conn.lrange(&inflight, 0, -1)?;
            let mut reaped = None;
            let mut txn = redis::pipe();
            txn.atomic();
            let now = relay.relay_now_ms()?;
            let mut receipts = Vec::new();
            let mut buried = Vec::new();
            for claim in claims {
                let (suffix, outcome) = match settlement {
                    Ok(_) => ("acknowledged", ReceiptOutcome::Acknowledged),
                    Err(_) => ("dead_lettered", ReceiptOutcome::DeadLettered),
                };
                let existing = relay.fleet_event(agent, claim, suffix, outcome)?;
                let stored: Option<String> = relay.conn.hget(&fence, &claim.original_id)?;
                let settled_key = relay
                    .keys
                    .codex_fleet_settled_key(agent, &claim.original_id);
                let settled: Option<String> = relay.conn.get(&settled_key)?;
                let expected = binding(batch, session, claim);
                if let Some(event) = existing {
                    let exact = match settlement {
                        Ok(turn) => relay
                            .fleet_event(agent, claim, "delivered", ReceiptOutcome::Delivered)?
                            .is_some_and(|event| {
                                event.evidence == Some(DeliveryEvidence::CodexTurn(turn))
                            }),
                        Err(reason) => event.reason.as_deref() == Some(reason.code()),
                    };
                    if !exact || stored.is_some() || settled.as_deref() != Some(expected.as_str()) {
                        return Err(INVALID_CLAIM);
                    }
                    continue;
                }
                if stored.as_deref() != Some(expected.as_str()) || settled.is_some() {
                    return Err(INVALID_CLAIM);
                }
                let started = relay
                    .fleet_event(
                        agent,
                        claim,
                        "attempt_started",
                        ReceiptOutcome::AttemptStarted,
                    )?
                    .ok_or(INVALID_CLAIM)?;
                let mut matching = active.iter().filter_map(|row| {
                    let body = claimed_body(row, batch, Popper::Watcher)?;
                    matches_claim(body, agent, claim, true).then_some((row, body))
                });
                let (key, row, body) = if let Some((row, body)) = matching.next() {
                    if matching.next().is_some() {
                        return Err(INVALID_CLAIM);
                    }
                    (&inflight, row, body)
                } else {
                    if reaped.is_none() {
                        reaped = Some(relay.conn.lrange::<_, Vec<Vec<u8>>>(
                            &inbox,
                            0,
                            MAX_REAPED_INBOX_ROWS - 1,
                        )?);
                    }
                    let mut matching = reaped
                        .iter()
                        .flatten()
                        .filter(|row| matches_claim(row, agent, claim, false));
                    let row = matching.next().ok_or(INVALID_CLAIM)?;
                    if matching.next().is_some() {
                        return Err(INVALID_CLAIM);
                    }
                    (&inbox, row, row.as_slice())
                };
                txn.lrem(key, 1, row)
                    .ignore()
                    .hdel(&fence, &claim.original_id)
                    .ignore()
                    .pset_ex(&settled_key, expected, RECEIPT_WINDOW_MS as u64)
                    .ignore()
                    .hdel(
                        &meta,
                        format!("pending:{}/{}", claim.original_id, claim.attempt_id),
                    )
                    .ignore();
                match settlement {
                    Ok(turn) => {
                        receipts.push(fleet_event(
                            &started,
                            now,
                            "delivered",
                            ReceiptOutcome::Delivered,
                            Some(DeliveryEvidence::CodexTurn(turn)),
                            None,
                        ));
                        receipts.push(fleet_event(&started, now, suffix, outcome, None, None));
                    }
                    Err(reason) => {
                        receipts.push(fleet_event(
                            &started,
                            now,
                            suffix,
                            outcome,
                            None,
                            Some(reason.code()),
                        ));
                        let end = body
                            .iter()
                            .rposition(|byte| *byte != b' ')
                            .ok_or(INVALID_CLAIM)?;
                        buried.push(body[..=end].to_vec());
                    }
                }
            }
            if !buried.is_empty() {
                relay.key_type(&dead, "list")?;
                txn.rpush(&dead, buried)
                    .ignore()
                    .pexpire(&dead, RECEIPT_WINDOW_MS)
                    .ignore()
                    .ltrim(&dead, -(DEAD_LETTER_CAP as isize), -1)
                    .ignore();
            }
            relay.append_handoff_receipts(&mut txn, &receipts)?;
            txn.cmd("PING").ignore();
            relay.execute_handoff(&txn)?;
            Ok(claims.len())
        })
    }

    /// Join a native turn observed after expiration to the exact failed originals.
    #[implements("FR-075-AC-11")]
    pub fn record_late_codex_fleet_turn(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        session: &SessionId,
        claims: &[DeliveryClaim],
        reason: DeadLetterReason,
        turn: CodexTurn,
    ) -> Result<usize> {
        validate_claims(claims)?;
        if session.as_str().parse::<uuid::Uuid>() != Ok(turn.session) {
            return Err(INVALID_CLAIM);
        }
        let stream = self.keys.receipt_stream_key();
        let meta = self.keys.receipt_meta_key();
        let mut keys = vec![stream, meta];
        keys.extend(
            claims
                .iter()
                .map(|claim| self.keys.codex_fleet_settled_key(agent, &claim.original_id)),
        );
        self.watched_handoff(&keys, |relay| {
            let now = relay.relay_now_ms()?;
            let mut events = Vec::new();
            for claim in claims {
                let stored: Option<String> = relay.conn.get(
                    relay
                        .keys
                        .codex_fleet_settled_key(agent, &claim.original_id),
                )?;
                if stored.as_deref() != Some(binding(batch, session, claim).as_str()) {
                    return Err(INVALID_CLAIM);
                }
                let failed = relay
                    .fleet_event(agent, claim, "dead_lettered", ReceiptOutcome::DeadLettered)?
                    .filter(|event| event.reason.as_deref() == Some(reason.code()))
                    .ok_or(INVALID_CLAIM)?;
                let suffix = "codex_turn_observed_late";
                let outcome = ReceiptOutcome::CodexTurnObservedLate;
                let evidence = Some(DeliveryEvidence::CodexTurn(turn));
                if let Some(replay) = relay.fleet_event(agent, claim, suffix, outcome)? {
                    if replay.evidence != evidence {
                        return Err(INVALID_CLAIM);
                    }
                } else {
                    events.push(fleet_event(
                        &failed,
                        now,
                        suffix,
                        outcome,
                        evidence,
                        Some(reason.code()),
                    ));
                }
            }
            let mut txn = redis::pipe();
            txn.atomic();
            relay.append_handoff_receipts(&mut txn, &events)?;
            txn.cmd("PING").ignore();
            relay.execute_handoff(&txn)?;
            Ok(claims.len())
        })
    }

    fn fleet_event(
        &mut self,
        agent: &AgentName,
        claim: &DeliveryClaim,
        suffix: &str,
        outcome: ReceiptOutcome,
    ) -> Result<Option<ReceiptEvent>> {
        let id = format!("{}/{}/{suffix}", claim.original_id, claim.attempt_id);
        let key = self.keys.receipt_meta_key();
        let Some(cursor) = self
            .conn
            .hget::<_, _, Option<String>>(&key, format!("event:{id}"))?
        else {
            return Ok(None);
        };
        let stream = self.keys.receipt_stream_key();
        let rows: StreamRangeReply = self.conn.xrange_count(&stream, &cursor, &cursor, 1)?;
        let raw = rows
            .ids
            .first()
            .and_then(|row| row.get::<String>("event"))
            .ok_or(INVALID_CLAIM)?;
        let event: ReceiptEvent = decode(&stream, &raw)?;
        if event.event_id != id
            || event.original_id != claim.original_id
            || event.attempt_id.as_deref() != Some(claim.attempt_id.as_str())
            || event.target != agent.as_str()
            || event.outcome != outcome
        {
            return Err(INVALID_CLAIM);
        }
        Ok(Some(event))
    }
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

fn matches_claim(
    body: &[u8],
    agent: &AgentName,
    claim: &DeliveryClaim,
    exact_attempt: bool,
) -> bool {
    decode_delivery_entry(body).is_ok_and(|(_, metadata)| {
        metadata.is_some_and(|meta| {
            meta.recipient == agent.as_str()
                && meta.original == claim.original_id
                && (!exact_attempt || meta.attempt.as_deref() == Some(claim.attempt_id.as_str()))
        })
    })
}

fn fleet_event(
    original: &ReceiptEvent,
    now: i64,
    suffix: &str,
    outcome: ReceiptOutcome,
    evidence: Option<DeliveryEvidence>,
    reason: Option<&str>,
) -> ReceiptEvent {
    ReceiptEvent {
        event_id: format!(
            "{}/{}/{suffix}",
            original.original_id,
            original.attempt_id.as_deref().unwrap_or_default()
        ),
        original_id: original.original_id.clone(),
        attempt_id: original.attempt_id.clone(),
        outcome,
        sender: original.sender.clone(),
        target: original.target.clone(),
        event_time_ms: None,
        observed_at_ms: now,
        evidence,
        reason: reason.map(str::to_owned),
        handoff: None,
    }
}
