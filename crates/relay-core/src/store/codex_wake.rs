// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Agent-IX

//! Expiring build continuation authority from the program's verified recovery watcher.

use super::{DirectoryRead, Relay, Result, decode_bytes, encode, lane::revision_key};
use crate::{
    RecoveryMode, RecoveryOutcome, RecoveryRequest, ScopeRefKind, TicketId, work::WorkBinding,
};
use ix_trace_rs::implements;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const LEASE_MS: i64 = 65_000;
const SOURCE_AGE_MS: i64 = 10_000;

/// Source facts from the recovery watcher's attributed, running ix-build attempt.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CodexWakeRequest {
    /// Registry wire protocol, currently 1.
    pub version: u8,
    /// Registered program and its observed revision.
    pub program: String,
    /// Exact program document revision.
    pub program_revision: u64,
    /// Full recipient lane address.
    pub lane: String,
    /// Current lane scope timestamp.
    pub scope_set_at_ms: i64,
    /// Exact assigned issue.
    pub ticket: String,
    /// Assignment start retained for this ticket.
    pub ticket_epoch_ms: i64,
    /// Full SHA-256 of the producer's attempt identifier.
    pub attempt_sha256: String,
    /// Producer-observed enqueue timestamp.
    pub queued_at_ms: i64,
    /// Producer-observed transition to running.
    pub running_at_ms: i64,
    /// Relay-clock time of the board's source observation.
    pub observed_at_ms: i64,
}

/// A live registration for one exact recipient and build attempt.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CodexWakeLease {
    /// Opaque server-issued lease identity.
    pub id: String,
    /// The registered running attempt.
    pub request: CodexWakeRequest,
    /// Verified coordinator session managing the continuation.
    pub watcher: WorkBinding,
    /// Exact Codex session eligible for the continuation.
    pub recipient: WorkBinding,
    /// Scope revision verified by relay.
    pub scope_revision: u64,
    /// Ordered ticket prefix belonging to the same or an earlier assignment epoch.
    pub retained_tickets: Vec<String>,
    /// Relay time of registration or renewal.
    pub observed_at_ms: i64,
    /// Relay-clock liveness limit.
    pub expires_at_ms: i64,
}

/// Terminal producer evidence for the same registered attempt.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CodexWakeCompletion {
    /// Opaque lease identity.
    pub lease_id: String,
    /// Full attempt identity recorded on the lease.
    pub attempt_sha256: String,
    /// Producer-observed terminal transition.
    pub finished_at_ms: i64,
    /// Producer terminal outcome.
    pub terminal_state: String,
}

#[derive(Deserialize)]
struct TicketEpochs {
    revision: String,
    set_at_ms: i64,
    tickets: BTreeMap<String, i64>,
}

struct WakeScope {
    revision: u64,
    retained_tickets: Vec<String>,
}

impl CodexWakeRequest {
    fn fresh(&self, now: i64) -> bool {
        self.version == 1
            && crate::program::is_program_name(&self.program)
            && self
                .ticket
                .parse::<TicketId>()
                .is_ok_and(|ticket| ticket.as_str() == self.ticket)
            && self.attempt_sha256.len() == 64
            && self
                .attempt_sha256
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            && (1..=self.scope_set_at_ms).contains(&self.ticket_epoch_ms)
            && self.ticket_epoch_ms <= self.queued_at_ms
            && self.queued_at_ms <= self.running_at_ms
            && self.running_at_ms <= self.observed_at_ms
            && (0..=SOURCE_AGE_MS).contains(&now.saturating_sub(self.observed_at_ms))
    }
}

impl CodexWakeLease {
    fn claim(&self, completion: &CodexWakeCompletion) -> Option<String> {
        let request = &self.request;
        let action = if completion.terminal_state == "succeeded" {
            "CHECK_WORK"
        } else {
            "CHECK_BUILD"
        };
        let build = format!(
            "build-{}-{}",
            request.attempt_sha256.get(..16)?,
            completion.terminal_state
        );
        let subject = encode(&(
            &request.program,
            request.lane.to_lowercase(),
            &self.retained_tickets,
            request.ticket_epoch_ms,
            &request.ticket,
            action,
            Some(build),
        ));
        Some(format!("{:x}", Sha256::digest(subject)))
    }

    fn matches_renewal(
        &self,
        request: &CodexWakeRequest,
        watcher: &WorkBinding,
        recipient: &WorkBinding,
        scope_revision: u64,
    ) -> bool {
        let mut prior = self.request.clone();
        prior.observed_at_ms = request.observed_at_ms;
        prior == *request
            && self.watcher == *watcher
            && self.recipient == *recipient
            && self.scope_revision == scope_revision
    }

    fn matches_completion(
        &self,
        recovery: &RecoveryRequest,
        completion: &CodexWakeCompletion,
        now: i64,
    ) -> bool {
        recovery.mode == RecoveryMode::Wake
            && self.id == completion.lease_id
            && self.request.attempt_sha256 == completion.attempt_sha256
            && self.request.program == recovery.program
            && self.request.program_revision == recovery.program_revision
            && self.request.lane.eq_ignore_ascii_case(&recovery.lane)
            && self.request.scope_set_at_ms == recovery.scope_set_at_ms
            && self.request.ticket == recovery.ticket
            && (self.request.running_at_ms..=recovery.observed_at_ms)
                .contains(&completion.finished_at_ms)
            && (0..=LEASE_MS).contains(&now.saturating_sub(completion.finished_at_ms))
            && matches!(
                completion.terminal_state.as_str(),
                "succeeded" | "failed" | "timed_out" | "cancelled" | "refused" | "supervisor_lost"
            )
    }
}

impl Relay {
    /// Register or renew the exact running attempt observed by the authenticated recovery service.
    /// Callers must establish the producer facts and observe both native bindings outside Redis.
    ///
    /// # Errors
    /// Invalid identities or unavailable relay state.
    #[implements("FR-078-AC-1", "FR-078-AC-2", "FR-078-AC-4")]
    pub fn register_codex_wake(
        &mut self,
        request: &CodexWakeRequest,
        watcher: &WorkBinding,
        recipient: &WorkBinding,
    ) -> Result<Option<CodexWakeLease>> {
        if !request.fresh(self.relay_now_ms()?) {
            return Ok(None);
        }
        let key = self.codex_wake_lane_key(&request.lane)?;
        let keys = self.codex_wake_watch_keys(&key, &request.program, watcher, recipient);
        self.watched_handoff(&keys, |relay| {
            let Some(scope) = relay.codex_wake_authority(request, watcher, recipient)? else {
                return Ok(None);
            };
            let now = relay.relay_now_ms()?;
            let prior = relay.codex_wake_record(&key)?;
            let id = prior
                .as_ref()
                .filter(|lease| lease.expires_at_ms > now)
                .filter(|lease| lease.matches_renewal(request, watcher, recipient, scope.revision))
                .map_or_else(
                    || {
                        format!(
                            "{:x}",
                            Sha256::digest(encode(&(request, watcher, recipient, now)))
                        )
                    },
                    |lease| lease.id.clone(),
                );
            let lease = CodexWakeLease {
                id,
                request: request.clone(),
                watcher: watcher.clone(),
                recipient: recipient.clone(),
                scope_revision: scope.revision,
                retained_tickets: scope.retained_tickets,
                observed_at_ms: now,
                expires_at_ms: now.saturating_add(LEASE_MS),
            };
            let committed: Option<()> = redis::pipe()
                .atomic()
                .cmd("SET")
                .arg(&key)
                .arg(encode(&lease))
                .arg("PX")
                .arg(LEASE_MS)
                .ignore()
                .query(&mut relay.conn)?;
            Ok(committed.map(|()| lease))
        })
    }

    /// Read a current registration. Reading cannot reserve or send a reminder.
    ///
    /// # Errors
    /// Invalid lane or unavailable relay state.
    #[implements("FR-078-AC-1", "FR-078-AC-4")]
    pub fn read_codex_wake(&mut self, lane: &str, id: &str) -> Result<Option<CodexWakeLease>> {
        let key = self.codex_wake_lane_key(lane)?;
        let Some(candidate) = self.codex_wake_record(&key)? else {
            return Ok(None);
        };
        if candidate.id != id {
            return Ok(None);
        }
        let keys = self.codex_wake_watch_keys(
            &key,
            &candidate.request.program,
            &candidate.watcher,
            &candidate.recipient,
        );
        self.watched_handoff(&keys, |relay| {
            let Some(current) = relay.current_codex_wake(&key, lane, id)? else {
                return Ok(None);
            };
            let verified: Option<()> = redis::pipe()
                .atomic()
                .cmd("PING")
                .ignore()
                .query(&mut relay.conn)?;
            Ok(verified.map(|()| current))
        })
    }

    fn current_codex_wake(
        &mut self,
        key: &str,
        lane: &str,
        id: &str,
    ) -> Result<Option<CodexWakeLease>> {
        let Some(lease) = self.codex_wake_record(key)? else {
            return Ok(None);
        };
        if lease.id != id
            || lease.expires_at_ms <= self.relay_now_ms()?
            || !lease.request.lane.eq_ignore_ascii_case(lane)
            || !self
                .codex_wake_authority(&lease.request, &lease.watcher, &lease.recipient)?
                .is_some_and(|scope| {
                    scope.revision == lease.scope_revision
                        && scope.retained_tickets == lease.retained_tickets
                })
        {
            return Ok(None);
        }
        Ok(Some(lease))
    }

    /// Check the authenticated service's terminal attempt against the same lease and spend
    /// the normal recovery fence atomically with enqueuing the reminder.
    ///
    /// # Errors
    /// Invalid identities, unavailable relay state, or an uncertain response.
    #[implements("FR-078-AC-1", "FR-078-AC-2", "FR-078-AC-4")]
    pub fn recover_codex_wake(
        &mut self,
        recovery: &RecoveryRequest,
        watcher: &WorkBinding,
        recipient: &WorkBinding,
        idle: bool,
        completion: &CodexWakeCompletion,
    ) -> Result<RecoveryOutcome> {
        let key = self.codex_wake_lane_key(&recovery.lane)?;
        let keys = self.codex_wake_watch_keys(&key, &recovery.program, watcher, recipient);
        self.watched_handoff(&keys, |relay| {
            match relay.current_codex_wake(&key, &recovery.lane, &completion.lease_id)? {
                Some(lease)
                    if lease.watcher == *watcher
                        && lease.recipient == *recipient
                        && lease.matches_completion(
                            recovery,
                            completion,
                            relay.relay_now_ms()?,
                        ) =>
                {
                    let Some(claim) = lease.claim(completion) else {
                        return Ok(RecoveryOutcome::Refused);
                    };
                    let recovery = RecoveryRequest {
                        claim,
                        ..recovery.clone()
                    };
                    relay.recover_work_inner(&recovery, recipient, idle, true)
                }
                _ => Ok(RecoveryOutcome::Refused),
            }
        })
    }

    fn codex_wake_lane_key(&mut self, lane: &str) -> Result<String> {
        let lane = self.scope_lane(lane)?;
        Ok(self.keys.codex_wake_key(&revision_key(&lane)))
    }

    fn codex_wake_record(&mut self, key: &str) -> Result<Option<CodexWakeLease>> {
        let bytes: Option<Vec<u8>> = redis::cmd("GET").arg(key).query(&mut self.conn)?;
        bytes
            .as_deref()
            .map(|bytes| decode_bytes(key, bytes))
            .transpose()
    }

    fn codex_wake_watch_keys(
        &self,
        key: &str,
        program: &str,
        watcher: &WorkBinding,
        recipient: &WorkBinding,
    ) -> [String; 8] {
        [
            key.to_owned(),
            self.keys.agents_key(),
            self.keys.lane_scope_key(),
            self.keys.scope_versions_key(),
            self.keys.program_doc_key(program),
            self.keys.lane_pause_key(),
            self.keys.directory_key(&watcher.machine),
            self.keys.directory_key(&recipient.machine),
        ]
    }

    fn codex_wake_authority(
        &mut self,
        request: &CodexWakeRequest,
        watcher: &WorkBinding,
        recipient: &WorkBinding,
    ) -> Result<Option<WakeScope>> {
        watcher.validate()?;
        recipient.validate()?;
        if recipient.kind != "codex" || !recipient.address.eq_ignore_ascii_case(&request.lane) {
            return Ok(None);
        }
        let Some(program) = self.program_doc(&request.program)? else {
            return Ok(None);
        };
        if program.revision != request.program_revision
            || !program.body["coordinator"]
                .as_str()
                .is_some_and(|lane| lane.eq_ignore_ascii_case(&watcher.address))
            || !program.body["lanes"].as_array().is_some_and(|lanes| {
                lanes.iter().any(|lane| {
                    lane["address"]
                        .as_str()
                        .is_some_and(|address| address.eq_ignore_ascii_case(&request.lane))
                })
            })
            || !self.codex_wake_session_current(watcher)?
            || !self.codex_wake_session_current(recipient)?
        {
            return Ok(None);
        }
        self.codex_wake_scope(request)
    }

    fn codex_wake_session_current(&mut self, binding: &WorkBinding) -> Result<bool> {
        let address = crate::assignment::lane_address(&binding.address)?;
        let DirectoryRead::Unique(proof) = self.directory_recipient(&address)? else {
            return Ok(false);
        };
        let registration = &proof.registration;
        if registration.machine != binding.machine
            || registration.kind != binding.kind
            || registration.session_id.as_ref() != Some(&binding.session)
            || registration.herdr_pane.as_ref() != Some(&binding.pane)
        {
            return Ok(false);
        }
        match self.require_delivery_session(&proof) {
            Ok(()) => Ok(true),
            Err(crate::Error::HandoffRejected(_)) => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn codex_wake_scope(&mut self, request: &CodexWakeRequest) -> Result<Option<WakeScope>> {
        let (scope, revision) = self.watched_scope_versioned(&request.lane)?;
        let Some(scope) = scope else { return Ok(None) };
        if scope.set_at_ms != request.scope_set_at_ms
            || !scope.refs.iter().all(|reference| {
                reference.kind == ScopeRefKind::Ticket
                    && reference
                        .id
                        .parse::<TicketId>()
                        .is_ok_and(|ticket| ticket.as_str() == reference.id)
            })
            || !scope.refs.iter().any(|reference| {
                reference.kind == ScopeRefKind::Ticket && reference.id == request.ticket
            })
        {
            return Ok(None);
        }
        let lane = self.scope_lane(&request.lane)?;
        let key = self.keys.scope_versions_key();
        let raw: Option<Vec<u8>> = redis::cmd("HGET")
            .arg(&key)
            .arg(format!("epoch:{}", revision_key(&lane)))
            .query(&mut self.conn)?;
        let tickets: Vec<_> = scope
            .refs
            .into_iter()
            .map(|reference| reference.id)
            .collect();
        let retained_tickets = match raw {
            Some(bytes) => {
                let epochs: TicketEpochs = decode_bytes(&key, &bytes)?;
                if epochs.revision != revision.to_string()
                    || epochs.set_at_ms != scope.set_at_ms
                    || epochs.tickets.len() != tickets.len()
                    || epochs.tickets.get(&request.ticket).copied() != Some(request.ticket_epoch_ms)
                {
                    return Ok(None);
                }
                let mut previous = 0;
                let mut retained = Vec::new();
                for ticket in tickets {
                    let Some(&epoch) = epochs.tickets.get(&ticket) else {
                        return Ok(None);
                    };
                    if epoch < previous || !(1..=scope.set_at_ms).contains(&epoch) {
                        return Ok(None);
                    }
                    previous = epoch;
                    if epoch <= request.ticket_epoch_ms {
                        retained.push(ticket);
                    }
                }
                if previous != scope.set_at_ms {
                    return Ok(None);
                }
                retained
            }
            None if request.ticket_epoch_ms == scope.set_at_ms => tickets,
            None => return Ok(None),
        };
        Ok(Some(WakeScope {
            revision,
            retained_tickets,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ix_trace_rs::trace;

    #[trace("FR-078-AC-1", "FR-078-AC-4")]
    #[test]
    fn a_queued_or_stale_observation_cannot_register_a_wake() {
        let request = CodexWakeRequest {
            version: 1,
            program: "SWM".into(),
            program_revision: 3,
            lane: "host:SWM:code".into(),
            scope_set_at_ms: 10_000,
            ticket: "SWM-1".into(),
            ticket_epoch_ms: 8_000,
            attempt_sha256: "a".repeat(64),
            queued_at_ms: 9_000,
            running_at_ms: 11_000,
            observed_at_ms: 12_000,
        };
        assert!(request.fresh(12_001));
        assert!(!request.fresh(12_000 + SOURCE_AGE_MS + 1));
        assert!(
            !CodexWakeRequest {
                running_at_ms: 0,
                ..request.clone()
            }
            .fresh(12_001)
        );
        assert!(
            !CodexWakeRequest {
                ticket_epoch_ms: 9_001,
                ..request
            }
            .fresh(12_001)
        );
    }
}
