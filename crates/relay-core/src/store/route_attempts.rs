//! Durable M19 attempt binding and lifecycle projection.

use redis::Commands;
use sha2::{Digest, Sha256};

use super::{Relay, decode, encode};
use crate::{
    AgentName, Error, Popper, Result,
    delivery::DeliveryClaim,
    route::{RouteAttempt, RouteAttemptSettlement, RouteAttemptState, RouteId},
};

const INVALID: Error = Error::DeliveryPreparation("M19 route attempt is unverifiable");

fn claim_key(claim: &DeliveryClaim) -> String {
    let mut digest = Sha256::new();
    digest.update(claim.original_id.as_bytes());
    digest.update([0]);
    digest.update(claim.attempt_id.as_bytes());
    let mut key = String::with_capacity(64);
    for byte in digest.finalize() {
        use std::fmt::Write as _;
        let _ = write!(&mut key, "{byte:02x}");
    }
    key
}

fn allowed(from: RouteAttemptState, to: RouteAttemptState) -> bool {
    use RouteAttemptState::*;
    matches!(
        (from, to),
        (WaitingForRoute, Expired)
            | (Prepared, Submitting | NotSent | Undeliverable | Expired)
            | (
                Submitting,
                Accepted | Ambiguous | NotSent | Denied | Undeliverable | Expired
            )
            | (
                Accepted,
                AwaitingProof | AcceptedTerminal | Consumed | Ambiguous | Expired | NotSent
            )
            | (Ambiguous, Accepted | Consumed | Expired | NotSent)
            | (AwaitingProof, Consumed | Expired | Ambiguous | NotSent)
            | (Consumed, Consumed)
            | (NotSent, NotSent)
            | (Denied, Denied)
            | (Expired, Expired)
            | (Undeliverable, Undeliverable)
            | (AcceptedTerminal, AcceptedTerminal)
    )
}

impl Relay {
    pub(super) fn route_settlement_values(
        &mut self,
        batch: crate::BatchId,
        settlements: &[RouteAttemptSettlement],
    ) -> Result<Vec<(String, String, String)>> {
        let key = self.keys.route_attempts_key();
        let mut values = Vec::with_capacity(settlements.len());
        for settlement in settlements {
            let field = claim_key(&settlement.claim);
            let raw: String = self.conn.hget(&key, &field).map_err(|_| INVALID)?;
            let mut attempt: RouteAttempt = decode(&key, &raw)?;
            if attempt.claim != settlement.claim
                || attempt.batch != batch.get()
                || !allowed(attempt.state, settlement.state)
            {
                return Err(INVALID);
            }
            attempt.state = settlement.state;
            attempt.updated_at_ms = self.relay_now_ms()?;
            values.push((field, raw, encode(&attempt)));
        }
        Ok(values)
    }

    /// Persist E135's exact route and M16 recipient generation after final preparation.
    /// The current registration and M15 publication are fenced in the same commit.
    pub fn prepare_route_attempt(
        &mut self,
        agent: &AgentName,
        batch: crate::BatchId,
        claim: &DeliveryClaim,
        route: RouteId,
        delegate: Option<RouteId>,
    ) -> Result<RouteAttempt> {
        if claim.original_id.is_empty()
            || claim.attempt_id.is_empty()
            || claim.original_id.len() > 128
            || claim.attempt_id.len() > 128
            || (route != RouteId::R15 && delegate.is_some())
            || (route == RouteId::R15
                && !matches!(
                    delegate,
                    Some(RouteId::R01 | RouteId::R03 | RouteId::R04 | RouteId::R11)
                ))
        {
            return Err(INVALID);
        }
        let Some(current) = self.current_registration(agent)? else {
            return Err(INVALID);
        };
        let crate::DirectoryRead::Unique(directory) =
            self.directory_recipient(&current.binding.address)?
        else {
            return Err(INVALID);
        };
        if directory.registration.name != *agent
            || directory.proof.binding.as_ref() != Some(&current.binding)
        {
            return Err(INVALID);
        }
        let key = self.keys.route_attempts_key();
        let field = claim_key(claim);
        let now = self.relay_now_ms()?;
        let proposed = RouteAttempt {
            schema: 1,
            claim: claim.clone(),
            batch: batch.get(),
            route,
            delegate,
            destination: current.binding.clone(),
            state: if route == RouteId::R16 {
                RouteAttemptState::WaitingForRoute
            } else {
                RouteAttemptState::Prepared
            },
            late_proof_observed_at_ms: None,
            selected_at_ms: now,
            updated_at_ms: now,
        };
        let fences = directory.fences.clone();
        let machine = self
            .current_registration_with_fences(agent)?
            .ok_or(INVALID)?;
        if machine.0.binding != current.binding {
            return Err(INVALID);
        }
        let mut all_fences = machine.1;
        all_fences.extend(fences);
        self.watched_handoff(&[key.clone()], |relay| {
            if let Some(raw) = relay.conn.hget::<_, _, Option<String>>(&key, &field)? {
                let existing: RouteAttempt = decode(&key, &raw)?;
                if existing.claim == *claim
                    && existing.batch == batch.get()
                    && existing.route == route
                    && existing.delegate == delegate
                    && existing.destination == current.binding
                {
                    return Ok(existing);
                }
                return Err(INVALID);
            }
            // No accepted M19 retention window exists yet, and late proof needs its
            // original attempt. Keep history without imposing a permanent HLEN stop.
            let mut txn = redis::pipe();
            txn.atomic();
            txn.hset(&key, &field, encode(&proposed)).ignore();
            relay.execute_machine_handoff(&txn, &all_fences)?;
            Ok(proposed)
        })
    }

    /// Advance one exact attempt under a compare-and-set lifecycle transition.
    pub fn transition_route_attempt(
        &mut self,
        claim: &DeliveryClaim,
        next: RouteAttemptState,
    ) -> Result<RouteAttempt> {
        let key = self.keys.route_attempts_key();
        let field = claim_key(claim);
        let hint = self.route_attempt(claim)?.ok_or(INVALID)?;
        let inflight = (next == RouteAttemptState::Submitting)
            .then(|| self.keys.inflight_key(&hint.destination.queue));
        let mut watched = vec![key.clone()];
        if let Some(inflight) = &inflight {
            watched.push(inflight.clone());
        }
        self.watched_handoff(&watched, |relay| {
            let Some(raw) = relay.conn.hget::<_, _, Option<String>>(&key, &field)? else {
                return Err(INVALID);
            };
            let mut attempt: RouteAttempt = decode(&key, &raw)?;
            if attempt.schema != 1 || attempt.claim != *claim || !allowed(attempt.state, next) {
                return Err(INVALID);
            }
            if attempt.state == next {
                if next == RouteAttemptState::Submitting
                    && !live_claim_row(relay, inflight.as_deref().ok_or(INVALID)?, &attempt)?
                {
                    return Err(INVALID);
                }
                return Ok(attempt);
            }
            let mut machine_fences = Vec::new();
            if next == RouteAttemptState::Submitting {
                if !live_claim_row(relay, inflight.as_deref().ok_or(INVALID)?, &attempt)? {
                    return Err(INVALID);
                }
                let current = relay
                    .current_registration_with_fences(&attempt.destination.queue)?
                    .ok_or(INVALID)?;
                if current.0.binding != attempt.destination {
                    return Err(INVALID);
                }
                let crate::DirectoryRead::Unique(directory) =
                    relay.directory_recipient(&attempt.destination.address)?
                else {
                    return Err(INVALID);
                };
                if directory.registration.name != attempt.destination.queue
                    || directory.proof.binding.as_ref() != Some(&attempt.destination)
                {
                    return Err(INVALID);
                }
                machine_fences = current.1;
                machine_fences.extend(directory.fences.clone());
            }
            attempt.state = next;
            attempt.updated_at_ms = relay.relay_now_ms()?;
            let mut txn = redis::pipe();
            txn.atomic();
            txn.hset(&key, &field, encode(&attempt)).ignore();
            if machine_fences.is_empty() {
                relay.execute_handoff(&txn)?;
            } else {
                relay.execute_machine_handoff(&txn, &machine_fences)?;
            }
            Ok(attempt)
        })
    }

    /// Read the exact retained M19 attempt by its original enqueue and claim.
    pub fn route_attempt(&mut self, claim: &DeliveryClaim) -> Result<Option<RouteAttempt>> {
        let key = self.keys.route_attempts_key();
        let field = claim_key(claim);
        let raw: Option<String> = self.conn.hget(&key, field)?;
        raw.map(|raw| decode(&key, &raw)).transpose()
    }

    /// Records matching historical consumption against an expired R03 attempt without changing
    /// route disposition or M18 custody.
    pub fn observe_late_route_proof(
        &mut self,
        batch: crate::BatchId,
        claim: &DeliveryClaim,
    ) -> Result<RouteAttempt> {
        let key = self.keys.route_attempts_key();
        let field = claim_key(claim);
        self.watched_handoff(std::slice::from_ref(&key), |relay| {
            let Some(raw) = relay.conn.hget::<_, _, Option<String>>(&key, &field)? else {
                return Err(INVALID);
            };
            let mut attempt: RouteAttempt = decode(&key, &raw)?;
            if attempt.claim != *claim
                || attempt.batch != batch.get()
                || attempt.state != RouteAttemptState::Expired
                || !(attempt.route == RouteId::R03
                    || (attempt.route == RouteId::R15 && attempt.delegate == Some(RouteId::R03)))
            {
                return Err(INVALID);
            }
            if attempt.late_proof_observed_at_ms.is_none() {
                attempt.late_proof_observed_at_ms = Some(relay.relay_now_ms()?);
            }
            let mut txn = redis::pipe();
            txn.atomic();
            txn.hset(&key, &field, encode(&attempt)).ignore();
            relay.execute_handoff(&txn)?;
            Ok(attempt)
        })
    }
}

/// The provider-entry decision must still own the exact live M18 row. WATCH on
/// the in-flight list makes a requeue/reap conflict with the M19 Submitting write.
fn live_claim_row(relay: &mut Relay, key: &str, attempt: &RouteAttempt) -> Result<bool> {
    let rows: Vec<Vec<u8>> = relay.conn.lrange(key, 0, -1)?;
    let batch = attempt.batch.to_string();
    let popper = Popper::Watcher.letter().to_string();
    let now = relay.relay_now_ms()?;
    let mut exact = 0;
    for row in rows {
        let mut parts = row.splitn(4, |byte| *byte == b' ');
        if parts.next() != Some(batch.as_bytes()) || parts.next() != Some(popper.as_bytes()) {
            continue;
        }
        let (Some(deadline), Some(body)) = (parts.next(), parts.next()) else {
            continue;
        };
        let Some(deadline) = std::str::from_utf8(deadline)
            .ok()
            .and_then(|value| value.parse::<i64>().ok())
        else {
            continue;
        };
        let Ok(entry) = serde_json::from_slice::<serde_json::Value>(body) else {
            continue;
        };
        if entry["_relay"]["original"].as_str() != Some(attempt.claim.original_id.as_str())
            || entry["_relay"]["attempt"].as_str() != Some(attempt.claim.attempt_id.as_str())
        {
            continue;
        }
        if deadline <= now {
            return Ok(false);
        }
        exact += 1;
    }
    Ok(exact == 1)
}
