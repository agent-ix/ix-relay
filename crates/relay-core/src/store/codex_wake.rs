// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Agent-IX

//! Expiring build continuation authority from the program's verified recovery watcher.

use super::{
    DirectoryRead, Relay, Result,
    codex_wake_route::{ScopedWakeReady, WakeRoute},
    decode_bytes,
    directory::{Publication, validate_entries},
    encode,
    lane::revision_key,
    recovery::{ScopedWakeDelivery, WakeDelivery},
};
use crate::{
    Address, AgentName, Place, RecoveryMode, RecoveryOutcome, RecoveryRequest, Registration,
    ScopeRefKind, TicketId, work::WorkBinding,
};
use ix_trace_rs::implements;
use redis::Commands;
use relay_work_wire::AssignmentEpochs;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

mod child_guard;
pub use child_guard::CodexWakeChildGuard;
mod v2;
pub use v2::{
    CodexWakeAdmission, CodexWakeAdmissionEvidence, CodexWakeCompletionV2, CodexWakeLeaseV2,
    CodexWakeProvider, CodexWakeRegistration, CodexWakeRequestV2, CodexWakeTerminalAdmission,
};

const LEASE_MS: i64 = 65_000;
const SOURCE_AGE_MS: i64 = 10_000;
const TERMINAL_STATES: [&str; 6] = [
    "succeeded",
    "failed",
    "timed_out",
    "cancelled",
    "refused",
    "supervisor_lost",
];

// Check the producer deadline in Redis as part of the watched registration commit.
const REGISTER_CURRENT: &str = r"
local time = redis.call('TIME')
local now = time[1] * 1000 + math.floor(time[2] / 1000)
local seen = tonumber(ARGV[2])
if seen > now or now - seen > tonumber(ARGV[3]) then return 0 end
if ARGV[5] ~= '' and redis.call('GET', KEYS[2]) ~= ARGV[5] then return 0 end
if ARGV[6] ~= '' then
  if now >= tonumber(ARGV[7]) or redis.call('GET', KEYS[1]) ~= ARGV[6] then return 0 end
  if not redis.call('SET', KEYS[1], ARGV[1], 'PXAT', ARGV[4], 'XX') then return 0 end
  return 1
end
redis.call('SET', KEYS[1], ARGV[1], 'PXAT', ARGV[4])
return 1
";

const PUBLISH_RESUME: &str = r"
local time = redis.call('TIME')
local now = time[1] * 1000 + math.floor(time[2] / 1000)
if now >= tonumber(ARGV[1]) or redis.call('GET', KEYS[1]) ~= ARGV[2]
    or redis.call('GET', KEYS[2]) ~= ARGV[3]
    or redis.call('GET', KEYS[3]) ~= ARGV[4]
    or redis.call('GET', KEYS[4]) ~= ARGV[4]
    or redis.call('GET', KEYS[5]) ~= ARGV[5]
    or redis.call('HGET', KEYS[6], ARGV[6]) ~= ARGV[7]
    or redis.call('HGET', KEYS[7], ARGV[8]) then return 0 end
if not redis.call('SET', KEYS[5], ARGV[9], 'XX', 'KEEPTTL') then return 0 end
redis.call('HSET', KEYS[6], ARGV[6], ARGV[10])
return 1
";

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

// Keep the legacy record and public Board wire unchanged. The scoped envelope makes
// an older producer reject this lease instead of sending it to the ordinary inbox.
#[derive(Deserialize, PartialEq, Eq, Serialize)]
#[serde(untagged)]
enum StoredLease {
    Scoped { scoped: CodexWakeLease },
    V2 { scoped: CodexWakeLeaseV2 },
    Shared(CodexWakeLease),
}

struct WakeAssignment<'a> {
    program: &'a str,
    program_revision: u64,
    lane: &'a str,
    scope_set_at_ms: i64,
    ticket: &'a str,
    ticket_epoch_ms: i64,
}

impl<'a> From<&'a CodexWakeRequest> for WakeAssignment<'a> {
    fn from(request: &'a CodexWakeRequest) -> Self {
        Self {
            program: &request.program,
            program_revision: request.program_revision,
            lane: &request.lane,
            scope_set_at_ms: request.scope_set_at_ms,
            ticket: &request.ticket,
            ticket_epoch_ms: request.ticket_epoch_ms,
        }
    }
}

struct LeaseView<'a> {
    id: &'a str,
    request: WakeAssignment<'a>,
    watcher: &'a WorkBinding,
    recipient: &'a WorkBinding,
    scope_revision: u64,
    retained_tickets: &'a [String],
    source_observed_at_ms: i64,
    expires_at_ms: i64,
}

impl StoredLease {
    fn new(lease: CodexWakeLease, route: WakeRoute) -> Self {
        match route {
            WakeRoute::Shared => Self::Shared(lease),
            WakeRoute::Scoped => Self::Scoped { scoped: lease },
        }
    }

    fn view(&self) -> LeaseView<'_> {
        match self {
            Self::Scoped { scoped } | Self::Shared(scoped) => LeaseView {
                id: &scoped.id,
                request: (&scoped.request).into(),
                watcher: &scoped.watcher,
                recipient: &scoped.recipient,
                scope_revision: scoped.scope_revision,
                retained_tickets: &scoped.retained_tickets,
                source_observed_at_ms: scoped.request.observed_at_ms,
                expires_at_ms: scoped.expires_at_ms,
            },
            Self::V2 { scoped } => scoped.view(),
        }
    }

    fn v1(&self) -> Option<&CodexWakeLease> {
        match self {
            Self::Scoped { scoped } | Self::Shared(scoped) => Some(scoped),
            Self::V2 { .. } => None,
        }
    }

    fn into_v1(self) -> Option<CodexWakeLease> {
        match self.into_registration() {
            CodexWakeRegistration::V1(lease) => Some(lease),
            CodexWakeRegistration::V2(_) => None,
        }
    }

    fn into_registration(self) -> CodexWakeRegistration {
        match self {
            Self::Scoped { scoped } | Self::Shared(scoped) => CodexWakeRegistration::V1(scoped),
            Self::V2 { scoped } => CodexWakeRegistration::V2(scoped),
        }
    }

    fn route(&self) -> WakeRoute {
        match self {
            Self::Scoped { .. } | Self::V2 { .. } => WakeRoute::Scoped,
            Self::Shared(_) => WakeRoute::Shared,
        }
    }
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

struct WakeScope {
    revision: u64,
    retained_tickets: Vec<String>,
    has_ticket_epochs: bool,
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
    fn claim(&self, terminal_state: &str) -> Option<String> {
        let request = &self.request;
        let action = if terminal_state == "succeeded" {
            "CHECK_WORK"
        } else {
            "CHECK_BUILD"
        };
        let build = format!(
            "build-{}-{}",
            request.attempt_sha256.get(..16)?,
            terminal_state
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
            && TERMINAL_STATES.contains(&completion.terminal_state.as_str())
    }
}

impl Relay {
    /// Register or renew the exact running attempt observed by the authenticated recovery service.
    /// Callers must establish the producer facts and observe both native bindings outside Redis.
    ///
    /// # Errors
    /// Invalid identities or unavailable relay state.
    #[implements("FR-078-AC-1", "FR-078-AC-2", "FR-078-AC-4", "FR-078-AC-5")]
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
        let route = WakeRoute::configured()?;
        let ready = self.ready_for_route(route, &request.program, &request.lane, watcher)?;
        let mut keys = self.codex_wake_watch_keys(&key, &request.program, watcher, recipient);
        keys.extend(ready.as_ref().map(|ready| ready.key.clone()));
        self.watched_handoff(&keys, |relay| {
            if let Some(ready) = &ready
                && !relay.scoped_codex_wake_ready_now(ready)?
            {
                return Ok(None);
            }
            let Some(scope) = relay.codex_wake_authority(&request.into(), watcher, recipient)?
            else {
                return Ok(None);
            };
            let now = relay.relay_now_ms()?;
            let prior = relay.codex_wake_record(&key)?;
            if prior.as_ref().is_some_and(|record| {
                (record.route() != route || record.v1().is_none())
                    && record.view().expires_at_ms > now
            }) {
                return Ok(None);
            }
            let id = prior
                .as_ref()
                .and_then(StoredLease::v1)
                .filter(|lease| lease.expires_at_ms > now)
                .filter(|lease| lease.matches_renewal(request, watcher, recipient, scope.revision))
                .map_or_else(
                    || {
                        format!(
                            "{:x}",
                            Sha256::digest(encode(&(request, watcher, recipient, now, route)))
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
            let record = StoredLease::new(lease, route);
            if !relay.commit_codex_wake(&key, &record, ready.as_ref(), None)? {
                return Ok(None);
            }
            Ok(record.into_v1())
        })
    }

    fn commit_codex_wake(
        &mut self,
        key: &str,
        record: &StoredLease,
        ready: Option<&ScopedWakeReady>,
        expected: Option<&StoredLease>,
    ) -> Result<bool> {
        let lease = record.view();
        let committed: Option<(i64,)> = redis::pipe()
            .atomic()
            .cmd("EVAL")
            .arg(REGISTER_CURRENT)
            .arg(2)
            .arg(key)
            .arg(ready.map_or(key, |ready| &ready.key))
            .arg(encode(record))
            .arg(lease.source_observed_at_ms)
            .arg(SOURCE_AGE_MS)
            .arg(lease.expires_at_ms)
            .arg(ready.map_or("", |ready| &ready.owner))
            .arg(expected.map_or_else(String::new, encode))
            .arg(expected.map_or(0, |expected| expected.view().expires_at_ms))
            .query(&mut self.conn)?;
        Ok(committed == Some((1,)))
    }

    /// Renew the exact existing scoped build wake from a fresh observation of
    /// the same running build. The caller verifies the native bindings and the
    /// retained accepted Stop. This cannot create, replace, or rebind a lease.
    ///
    /// # Errors
    /// Invalid identities, unavailable relay state, or an uncertain response.
    #[implements("FR-078-AC-10")]
    pub fn renew_scoped_codex_wake_lease(
        &mut self,
        expected: &CodexWakeLease,
        request: &CodexWakeRequest,
    ) -> Result<Option<CodexWakeLease>> {
        let watcher = &expected.watcher;
        let recipient = &expected.recipient;
        if WakeRoute::configured()? != WakeRoute::Scoped
            || request.observed_at_ms <= expected.request.observed_at_ms
            || !expected.matches_renewal(request, watcher, recipient, expected.scope_revision)
        {
            return Ok(None);
        }
        let key = self.codex_wake_lane_key(&request.lane)?;
        let ready = self.scoped_codex_wake_ready(&request.program, &request.lane, watcher)?;
        let mut keys = self.codex_wake_watch_keys(&key, &request.program, watcher, recipient);
        keys.push(ready.key.clone());
        self.watched_handoff(&keys, |relay| {
            let Some(stored) = relay.codex_wake_record(&key)? else {
                return Ok(None);
            };
            let now = relay.relay_now_ms()?;
            if stored.route() != WakeRoute::Scoped
                || stored.v1() != Some(expected)
                || now >= expected.expires_at_ms
                || !request.fresh(now)
                || !relay.scoped_codex_wake_ready_now(&ready)?
                || !relay
                    .codex_wake_authority(&request.into(), watcher, recipient)?
                    .is_some_and(|scope| {
                        scope.has_ticket_epochs
                            && scope.revision == expected.scope_revision
                            && scope.retained_tickets == expected.retained_tickets
                    })
            {
                return Ok(None);
            }
            let spent = relay.recovery_spent(&request.lane)?;
            if TERMINAL_STATES.iter().any(|state| {
                expected
                    .claim(state)
                    .is_some_and(|claim| spent.contains(&claim))
            }) {
                return Ok(None);
            }
            let record = StoredLease::new(
                CodexWakeLease {
                    request: request.clone(),
                    observed_at_ms: now,
                    expires_at_ms: now.saturating_add(LEASE_MS),
                    ..expected.clone()
                },
                WakeRoute::Scoped,
            );
            if !relay.commit_codex_wake(&key, &record, Some(&ready), Some(&stored))? {
                return Ok(None);
            }
            Ok(record.into_v1())
        })
    }

    /// Continue a live declared scoped wake into the verified replacement process.
    /// The caller verifies the accepted Stop, protected case and native replacement,
    /// and fences the old process before requesting the rebind.
    ///
    /// # Errors
    /// Invalid identities, unavailable relay state, or an uncertain response.
    #[implements("FR-078-AC-8")]
    pub fn rebind_scoped_codex_wake(
        &mut self,
        expected: &CodexWakeLease,
        replacement: &WorkBinding,
    ) -> Result<Option<CodexWakeLease>> {
        self.rebind_scoped_codex_wake_inner(expected, replacement, None)
    }

    /// Rebind when the declared parent's protected child and assignment evidence
    /// still matches Board's observation at the recipient replacement commit.
    ///
    /// # Errors
    /// Invalid identities, unavailable relay state, or an uncertain response.
    #[implements("FR-078-AC-8", "FR-078-AC-14")]
    pub fn rebind_scoped_codex_wake_guarded(
        &mut self,
        expected: &CodexWakeLease,
        replacement: &WorkBinding,
        guard: CodexWakeChildGuard<'_>,
    ) -> Result<Option<CodexWakeLease>> {
        self.rebind_scoped_codex_wake_inner(expected, replacement, Some(guard))
    }

    fn rebind_scoped_codex_wake_inner(
        &mut self,
        expected: &CodexWakeLease,
        replacement: &WorkBinding,
        guard: Option<CodexWakeChildGuard<'_>>,
    ) -> Result<Option<CodexWakeLease>> {
        if WakeRoute::configured()? != WakeRoute::Scoped
            || replacement.process_id == expected.recipient.process_id
            || *replacement
                != (WorkBinding {
                    process_id: replacement.process_id,
                    ..expected.recipient.clone()
                })
        {
            return Ok(None);
        }
        let request = &expected.request;
        let watcher = &expected.watcher;
        let key = self.codex_wake_lane_key(&request.lane)?;
        let ready = self.scoped_codex_wake_ready(&request.program, &request.lane, watcher)?;
        let mut keys = self.codex_wake_watch_keys(&key, &request.program, watcher, replacement);
        keys.push(ready.key.clone());
        self.watched_child_wake(keys, &request.program, replacement, guard, None, |relay| {
            let Some(stored) = relay.codex_wake_record(&key)? else {
                return Ok(None);
            };
            if stored.route() != WakeRoute::Scoped
                || stored.v1() != Some(expected)
                || expected.expires_at_ms <= relay.relay_now_ms()?
                || !relay.scoped_codex_wake_ready_now(&ready)?
                || !relay
                    .codex_wake_authority(&request.into(), watcher, replacement)?
                    .is_some_and(|scope| {
                        scope.has_ticket_epochs
                            && scope.revision == expected.scope_revision
                            && scope.retained_tickets == expected.retained_tickets
                    })
            {
                return Ok(None);
            }
            let rebound = CodexWakeLease {
                recipient: replacement.clone(),
                ..expected.clone()
            };
            let record = StoredLease::new(rebound, WakeRoute::Scoped);
            let committed: Option<(Option<String>,)> = redis::pipe()
                .atomic()
                .cmd("SET")
                .arg(&key)
                .arg(encode(&record))
                .arg("XX")
                .arg("KEEPTTL")
                .query(&mut relay.conn)?;
            if committed.and_then(|(reply,)| reply).is_none() {
                return Ok(None);
            }
            Ok(record.into_v1())
        })
    }

    /// Read a current registration. Reading cannot reserve or send a reminder.
    ///
    /// # Errors
    /// Invalid lane or unavailable relay state.
    #[implements("FR-078-AC-1", "FR-078-AC-4", "FR-078-AC-5")]
    pub fn read_codex_wake(&mut self, lane: &str, id: &str) -> Result<Option<CodexWakeLease>> {
        let record = self.read_codex_wake_record(lane, Some(id))?;
        Ok(record.and_then(StoredLease::into_v1))
    }

    /// Tests whether independently verified local resume evidence can retain an
    /// existing canonical registration while Herdr has no session report. This
    /// authority comes from a current scoped lease with the same lane, pane and
    /// thread. It can neither enroll a new registration nor rebind the lease.
    ///
    /// # Errors
    /// An identity is invalid or relay state is unavailable.
    #[implements("FR-078-AC-9")]
    pub fn retains_codex_resume_registration(
        &mut self,
        observed: &WorkBinding,
        program: &str,
    ) -> Result<bool> {
        Ok(self
            .with_codex_resume_registration(observed, program, &[], |relay, _, _, _, _, _| {
                redis::pipe()
                    .atomic()
                    .cmd("PING")
                    .ignore()
                    .query::<Option<()>>(&mut relay.conn)
                    .map_err(Into::into)
            })?
            .is_some())
    }

    /// Join a verified same-thread resume to an already published, still-current
    /// directory. The watcher supplies one independently verified local process
    /// and the exact known registration. Commit the restored place and its
    /// directory entry together without extending the directory lease.
    ///
    /// # Errors
    /// An identity, current directory or registry row could not be read or the
    /// transaction outcome is uncertain.
    #[implements("FR-078-AC-9")]
    pub fn publish_scoped_codex_resume(
        &mut self,
        observed: &WorkBinding,
        program: &str,
        revision: u64,
        seen: &Registration,
        place: &Place,
    ) -> Result<Option<Registration>> {
        let address = crate::assignment::lane_address(&observed.address)?;
        let directory = self.keys.directory_key(&observed.machine);
        let sequence = self.keys.directory_sequence_key(&observed.machine);
        let committed = self.keys.directory_committed_key(&observed.machine);
        self.with_codex_resume_registration(
            observed,
            program,
            &[sequence.clone(), committed.clone()],
            |relay, key, record, ready, current, raw| {
                if current != *seen
                    || !place.herdr_ids.as_ref().is_some_and(|ids| {
                        ids.pane == observed.pane && ids.session_id == observed.session
                    })
                    || place.tab_address(&observed.machine).to_string() != observed.address
                {
                    return Ok(None);
                }
                let Some(snapshot): Option<String> = relay.conn.get(&directory)? else {
                    return Ok(None);
                };
                let mut publication: Publication = super::decode(&directory, &snapshot)?;
                validate_entries(&observed.machine, &publication.registrations)?;
                if publication.revision != revision
                    || publication.registrations.iter().any(|entry| {
                        entry.name == current.name
                            || entry.session_id.as_ref() == Some(&observed.session)
                            || entry.herdr_pane.as_ref() == Some(&observed.pane)
                            || entry.full_address().as_ref() == Some(&address)
                    })
                {
                    return Ok(None);
                }
                let mut updated_row: serde_json::Value =
                    decode_bytes(&relay.keys.agents_key(), &raw)?;
                updated_row["place"] = serde_json::to_value(place).map_err(|error| {
                    crate::Error::UnverifiedEnrollment {
                        reason: error.to_string(),
                    }
                })?;
                let registration = Registration {
                    place: Some(place.clone()),
                    ..current
                };
                validate_entries(&observed.machine, std::slice::from_ref(&registration))?;
                publication.registrations.push(registration.clone());
                let published: Option<(i64,)> = redis::pipe()
                    .atomic()
                    .cmd("EVAL")
                    .arg(PUBLISH_RESUME)
                    .arg(7)
                    .arg(key)
                    .arg(&ready.key)
                    .arg(&sequence)
                    .arg(&committed)
                    .arg(&directory)
                    .arg(relay.keys.agents_key())
                    .arg(relay.keys.openshell_lanes_key())
                    .arg(record.view().expires_at_ms)
                    .arg(encode(record))
                    .arg(&ready.owner)
                    .arg(revision)
                    .arg(&snapshot)
                    .arg(registration.name.as_str())
                    .arg(raw)
                    .arg(&observed.address)
                    .arg(encode(&publication))
                    .arg(encode(&updated_row))
                    .query(&mut relay.conn)?;
                Ok((published == Some((1,))).then_some(registration))
            },
        )
    }

    fn with_codex_resume_registration<T>(
        &mut self,
        observed: &WorkBinding,
        program: &str,
        extra_keys: &[String],
        on_verified: impl FnOnce(
            &mut Self,
            &str,
            &StoredLease,
            &ScopedWakeReady,
            Registration,
            Vec<u8>,
        ) -> Result<Option<T>>,
    ) -> Result<Option<T>> {
        observed.validate()?;
        let address = crate::assignment::lane_address(&observed.address)?;
        let key = self.codex_wake_lane_key(&observed.address)?;
        let Some(candidate) = self.codex_wake_record(&key)? else {
            return Ok(None);
        };
        let lease = candidate.view();
        if candidate.route() != WakeRoute::Scoped
            || observed.kind != "codex"
            || lease.request.program != program
            || *observed
                != (WorkBinding {
                    process_id: observed.process_id,
                    ..lease.recipient.clone()
                })
        {
            return Ok(None);
        }
        let request = &lease.request;
        let watcher = lease.watcher;
        let ready = self.scoped_codex_wake_ready(request.program, request.lane, watcher)?;
        let mut keys = self.codex_wake_watch_keys(&key, request.program, watcher, observed);
        keys.push(ready.key.clone());
        keys.push(self.keys.openshell_lanes_key());
        keys.extend_from_slice(extra_keys);
        self.watched_handoff(&keys, |relay| {
            let Some(current) = relay.codex_wake_record(&key)? else {
                return Ok(None);
            };
            if current != candidate
                || lease.expires_at_ms <= relay.relay_now_ms()?
                || !relay.scoped_codex_wake_ready_now(&ready)?
                || !relay.codex_wake_watcher_current(request, watcher)?
                || !relay.codex_wake_scope(request)?.is_some_and(|scope| {
                    scope.has_ticket_epochs
                        && scope.revision == lease.scope_revision
                        && scope.retained_tickets == lease.retained_tickets
                })
            {
                return Ok(None);
            }
            let name = AgentName::for_session(&observed.machine, &observed.session);
            let agents = relay.keys.agents_key();
            let Some(raw): Option<Vec<u8>> = relay.conn.hget(&agents, name.as_str())? else {
                return Ok(None);
            };
            let registration: Registration = decode_bytes(&agents, &raw)?;
            let openshell_lanes: Vec<String> =
                relay.conn.hkeys(relay.keys.openshell_lanes_key())?;
            if registration.name != name
                || registration.machine != observed.machine
                || registration.kind != observed.kind
                || registration.session_id.as_ref() != Some(&observed.session)
                || registration.herdr_pane.as_ref() != Some(&observed.pane)
                || (registration.place.is_some()
                    && registration
                        .full_address()
                        .is_none_or(|address| address.to_string() != observed.address))
                || openshell_lanes
                    .iter()
                    .any(|lane| lane.parse::<Address>().is_ok_and(|owner| owner == address))
            {
                return Ok(None);
            }
            on_verified(relay, &key, &current, &ready, registration, raw)
        })
    }

    /// Read the current scoped consumer's exact native recipient for an explicit lane.
    /// A caller must compare this binding with the live process before attempting delivery.
    ///
    /// # Errors
    /// An identity is invalid or relay state is unavailable.
    #[implements("FR-078-AC-5", "FR-078-AC-6")]
    pub fn scoped_codex_wake_recipient(
        &mut self,
        program: &str,
        lane: &str,
        coordinator: &WorkBinding,
    ) -> Result<Option<WorkBinding>> {
        let Some(record) = self.read_codex_wake_record(lane, None)? else {
            return Ok(None);
        };
        let lease = record.view();
        Ok((record.route() == WakeRoute::Scoped
            && lease.request.program == program
            && lease.watcher == coordinator)
            .then(|| lease.recipient.clone()))
    }

    fn read_codex_wake_record(
        &mut self,
        lane: &str,
        id: Option<&str>,
    ) -> Result<Option<StoredLease>> {
        let key = self.codex_wake_lane_key(lane)?;
        let Some(candidate) = self.codex_wake_record(&key)? else {
            return Ok(None);
        };
        let lease = candidate.view();
        if id.is_some_and(|id| lease.id != id) {
            return Ok(None);
        }
        let mut keys =
            self.codex_wake_watch_keys(&key, lease.request.program, lease.watcher, lease.recipient);
        let ready = self.ready_for_route(
            candidate.route(),
            lease.request.program,
            lane,
            lease.watcher,
        )?;
        keys.extend(ready.as_ref().map(|ready| ready.key.clone()));
        self.watched_handoff(&keys, |relay| {
            let Some(current) =
                relay.current_codex_wake(&key, lane, lease.id, candidate.route())?
            else {
                return Ok(None);
            };
            if let Some(ready) = &ready
                && !relay.scoped_codex_wake_ready_now(ready)?
            {
                return Ok(None);
            }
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
        route: WakeRoute,
    ) -> Result<Option<StoredLease>> {
        let Some(record) = self.codex_wake_record(key)? else {
            return Ok(None);
        };
        let lease = record.view();
        if record.route() != route
            || lease.id != id
            || lease.expires_at_ms <= self.relay_now_ms()?
            || !lease.request.lane.eq_ignore_ascii_case(lane)
            || !self
                .codex_wake_authority(&lease.request, lease.watcher, lease.recipient)?
                .is_some_and(|scope| {
                    scope.revision == lease.scope_revision
                        && scope.retained_tickets == lease.retained_tickets
                        && (record.v1().is_some() || scope.has_ticket_epochs)
                })
        {
            return Ok(None);
        }
        Ok(Some(record))
    }

    /// Check the authenticated service's terminal attempt against the same lease and spend
    /// the normal recovery fence atomically with enqueuing the reminder.
    ///
    /// # Errors
    /// Invalid identities, unavailable relay state, or an uncertain response.
    #[implements(
        "FR-078-AC-1",
        "FR-078-AC-2",
        "FR-078-AC-4",
        "FR-078-AC-5",
        "FR-078-AC-6"
    )]
    pub fn recover_codex_wake(
        &mut self,
        recovery: &RecoveryRequest,
        watcher: &WorkBinding,
        recipient: &WorkBinding,
        idle: bool,
        completion: &CodexWakeCompletion,
    ) -> Result<RecoveryOutcome> {
        self.recover_codex_wake_inner(recovery, watcher, recipient, idle, completion, None)
    }

    /// Claim and queue the scoped wake only if the declared parent's protected
    /// child and assignment evidence still matches Board's observation at enqueue.
    ///
    /// # Errors
    /// Invalid identities, unavailable relay state, or an uncertain response.
    #[implements("FR-078-AC-6", "FR-078-AC-14")]
    pub fn recover_codex_wake_guarded(
        &mut self,
        recovery: &RecoveryRequest,
        watcher: &WorkBinding,
        recipient: &WorkBinding,
        idle: bool,
        completion: &CodexWakeCompletion,
        guard: CodexWakeChildGuard<'_>,
    ) -> Result<RecoveryOutcome> {
        self.recover_codex_wake_inner(recovery, watcher, recipient, idle, completion, Some(guard))
    }

    fn recover_codex_wake_inner(
        &mut self,
        recovery: &RecoveryRequest,
        watcher: &WorkBinding,
        recipient: &WorkBinding,
        idle: bool,
        completion: &CodexWakeCompletion,
        guard: Option<CodexWakeChildGuard<'_>>,
    ) -> Result<RecoveryOutcome> {
        let key = self.codex_wake_lane_key(&recovery.lane)?;
        let route = WakeRoute::configured()?;
        if guard.is_some() && route != WakeRoute::Scoped {
            return Ok(RecoveryOutcome::Refused);
        }
        let ready = self.ready_for_route(route, &recovery.program, &recovery.lane, watcher)?;
        let mut keys = self.codex_wake_watch_keys(&key, &recovery.program, watcher, recipient);
        keys.extend(ready.as_ref().map(|ready| ready.key.clone()));
        self.watched_child_wake(
            keys,
            &recovery.program,
            recipient,
            guard,
            RecoveryOutcome::Refused,
            |relay| {
                let record =
                    relay.current_codex_wake(&key, &recovery.lane, &completion.lease_id, route)?;
                match record.as_ref().and_then(StoredLease::v1) {
                    Some(lease)
                        if lease.watcher == *watcher
                            && lease.recipient == *recipient
                            && lease.matches_completion(
                                recovery,
                                completion,
                                relay.relay_now_ms()?,
                            ) =>
                    {
                        let Some(claim) = lease.claim(&completion.terminal_state) else {
                            return Ok(RecoveryOutcome::Refused);
                        };
                        let recovery = RecoveryRequest {
                            claim,
                            ..recovery.clone()
                        };
                        let deadline = lease
                            .expires_at_ms
                            .min(completion.finished_at_ms.saturating_add(LEASE_MS));
                        let delivery = WakeDelivery {
                            deadline,
                            scoped: ready.as_ref().map(|ready| ScopedWakeDelivery {
                                ready,
                                lease_key: &key,
                                lease_id: &lease.id,
                                lease_record: "",
                                source_observed_at_ms: None,
                            }),
                        };
                        relay.recover_work_inner(&recovery, recipient, idle, true, Some(delivery))
                    }
                    _ => Ok(RecoveryOutcome::Refused),
                }
            },
        )
    }

    #[implements("FR-078-AC-13")]
    pub(super) fn blocks_plain_codex_wake(
        &mut self,
        key: &str,
        request: &RecoveryRequest,
        binding: &WorkBinding,
    ) -> Result<bool> {
        let Some(record) = self.codex_wake_record(key)? else {
            return Ok(false);
        };
        let lease = record.view();
        if lease.request.program != request.program
            || lease.request.program_revision != request.program_revision
            || lease.request.scope_set_at_ms != request.scope_set_at_ms
            || lease.request.ticket != request.ticket
            || lease.expires_at_ms <= self.relay_now_ms()?
        {
            return Ok(false);
        }
        if let Some(v1) = record.v1() {
            return Ok(lease.recipient == binding
                && TERMINAL_STATES
                    .iter()
                    .any(|state| v1.claim(state).is_some_and(|claim| claim == request.claim)));
        }
        // The scoped route follows the native thread. A successor cannot spend
        // a generic claim while the exact wait still names its predecessor PID.
        let native_thread = WorkBinding {
            process_id: binding.process_id,
            ..lease.recipient.clone()
        };
        Ok(*binding == native_thread
            && self.codex_wake_scope(&lease.request)?.is_some_and(|scope| {
                scope.has_ticket_epochs
                    && scope.revision == lease.scope_revision
                    && scope.retained_tickets == lease.retained_tickets
            }))
    }

    pub(super) fn codex_wake_lane_key(&mut self, lane: &str) -> Result<String> {
        let lane = self.scope_lane(lane)?;
        Ok(self.keys.codex_wake_key(&revision_key(&lane)))
    }

    fn codex_wake_record(&mut self, key: &str) -> Result<Option<StoredLease>> {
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
    ) -> Vec<String> {
        vec![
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

    fn ready_for_route(
        &self,
        route: WakeRoute,
        program: &str,
        lane: &str,
        watcher: &WorkBinding,
    ) -> Result<Option<ScopedWakeReady>> {
        (route == WakeRoute::Scoped)
            .then(|| self.scoped_codex_wake_ready(program, lane, watcher))
            .transpose()
    }

    fn codex_wake_authority(
        &mut self,
        request: &WakeAssignment<'_>,
        watcher: &WorkBinding,
        recipient: &WorkBinding,
    ) -> Result<Option<WakeScope>> {
        watcher.validate()?;
        recipient.validate()?;
        if recipient.kind != "codex" || !recipient.address.eq_ignore_ascii_case(request.lane) {
            return Ok(None);
        }
        if !self.codex_wake_watcher_current(request, watcher)?
            || !self.codex_wake_session_current(recipient)?
        {
            return Ok(None);
        }
        self.codex_wake_scope(request)
    }

    fn codex_wake_watcher_current(
        &mut self,
        request: &WakeAssignment<'_>,
        watcher: &WorkBinding,
    ) -> Result<bool> {
        let address = crate::assignment::lane_address(request.lane)?;
        Ok(
            self.codex_wake_program_revision(request.program, &address, watcher)?
                == Some(request.program_revision)
                && self.codex_wake_session_current(watcher)?,
        )
    }

    pub(super) fn codex_wake_session_current(&mut self, binding: &WorkBinding) -> Result<bool> {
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

    #[implements("FR-072-AC-13", "FR-078-AC-1")]
    fn codex_wake_scope(&mut self, request: &WakeAssignment<'_>) -> Result<Option<WakeScope>> {
        let (scope, revision) = self.watched_scope_versioned(request.lane)?;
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
        let lane = self.scope_lane(request.lane)?;
        let key = self.keys.scope_versions_key();
        let raw: Option<Vec<u8>> = redis::cmd("HGET")
            .arg(&key)
            .arg(format!("epoch:{}", revision_key(&lane)))
            .query(&mut self.conn)?;
        let has_ticket_epochs = raw.is_some();
        let tickets: Vec<_> = scope
            .refs
            .into_iter()
            .map(|reference| reference.id)
            .collect();
        let retained_tickets = match raw {
            Some(bytes) => {
                let epochs: AssignmentEpochs = decode_bytes(&key, &bytes)?;
                if epochs.revision != revision.to_string()
                    || epochs.set_at_ms != scope.set_at_ms
                    || epochs.tickets.len() != tickets.len()
                    || epochs.tickets.get(request.ticket).copied() != Some(request.ticket_epoch_ms)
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
            has_ticket_epochs,
        }))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "test fixtures")]

    use super::*;
    use ix_trace_rs::trace;
    use relay_test_support::Bus;
    use std::time::Duration;

    fn request() -> CodexWakeRequest {
        CodexWakeRequest {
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
        }
    }

    #[trace("FR-078-AC-1", "FR-078-AC-4")]
    #[test]
    fn a_queued_or_stale_observation_cannot_register_a_wake() {
        let request = request();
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

    #[trace("FR-078-AC-1", "FR-078-AC-4")]
    #[test]
    fn redis_commit_refuses_to_create_or_renew_a_lease_from_an_expired_observation() {
        let Some(bus) = Bus::connect("codex-wake-commit-age") else {
            return;
        };
        let mut relay = Relay::connect(&bus.url, Duration::from_secs(2))
            .unwrap()
            .with_prefix(bus.prefix.clone());
        let key = bus.key("codex-wake:host:swm:code");
        let now = relay.relay_now_ms().unwrap();
        let binding = |tab| WorkBinding {
            machine: "host".parse().unwrap(),
            pane: if tab == "coord" { "w1:p1" } else { "w1:p2" }
                .parse()
                .unwrap(),
            session: format!("session-{tab}").parse().unwrap(),
            process_id: 1,
            kind: "codex".into(),
            address: format!("host:SWM:{tab}"),
        };
        let mut request = request();
        request.observed_at_ms = now;
        let current = CodexWakeLease {
            id: "b".repeat(64),
            request,
            watcher: binding("coord"),
            recipient: binding("code"),
            scope_revision: 1,
            retained_tickets: vec!["SWM-1".into()],
            observed_at_ms: now,
            expires_at_ms: now + LEASE_MS,
        };
        let mut expired = current.clone();
        expired.request.observed_at_ms = now - SOURCE_AGE_MS - 1;
        expired.expires_at_ms += 1_000;

        let commit = |relay: &mut Relay, lease: &CodexWakeLease| {
            let record = StoredLease::new(lease.clone(), WakeRoute::Shared);
            relay
                .watched_handoff(std::slice::from_ref(&key), |relay| {
                    relay.commit_codex_wake(&key, &record, None, None)
                })
                .unwrap()
        };
        assert!(!commit(&mut relay, &expired));
        assert!(relay.codex_wake_record(&key).unwrap().is_none());
        assert!(commit(&mut relay, &current));
        assert!(!commit(&mut relay, &expired));
        assert_eq!(
            relay
                .codex_wake_record(&key)
                .unwrap()
                .map(StoredLease::into_v1),
            Some(Some(current))
        );
    }
}
