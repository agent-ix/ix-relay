// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Agent-IX

//! Expiring build continuation authority from the program's verified recovery watcher.

use super::{
    DirectoryRead, PublicationFence, Relay, Result,
    codex_wake_route::{ScopedWakeReady, WakeRoute},
    decode_bytes, encode,
    lane::revision_key,
    recovery::{RecoveryCut, ScopedWakeDelivery, WakeDelivery},
};
use crate::{
    Address, AgentName, DirectoryRecipient, Error, Place, RecoveryMode, RecoveryOutcome,
    RecoveryRequest, Registration, ScopeRefKind, TicketId,
    native_start::RegistrationObservationKind, work::WorkBinding,
};
use ix_trace_rs::implements;
use redis::Commands;
use relay_work_wire::AssignmentEpochs;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::LazyLock;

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
static REGISTER_CURRENT: LazyLock<String> = LazyLock::new(|| {
    super::inflight::script(
        include_str!("lua/common.lua"),
        r"
if not machine_cut_valid(KEYS[3], ARGV[8]) then return 0 end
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
",
    )
});

static CHANGE_CURRENT: LazyLock<String> = LazyLock::new(|| {
    super::inflight::script(
        include_str!("lua/common.lua"),
        r"
if not machine_cut_valid(KEYS[3], ARGV[5]) then return 0 end
local time = redis.call('TIME')
local now = time[1] * 1000 + math.floor(time[2] / 1000)
if now >= tonumber(ARGV[1]) or redis.call('GET', KEYS[1]) ~= ARGV[2]
    or redis.call('GET', KEYS[2]) ~= ARGV[3] then return 0 end
if not redis.call('SET', KEYS[1], ARGV[4], 'XX', 'KEEPTTL') then return 0 end
return 1
",
    )
});

struct WakeMachineCut {
    watcher: DirectoryRecipient,
    recipient: DirectoryRecipient,
    fences: Vec<(String, PublicationFence)>,
}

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
        let Some(cut) = self.codex_wake_machine_cut(watcher, recipient)? else {
            return Ok(None);
        };
        let mut keys = self.codex_wake_watch_keys(&key, &request.program, watcher, recipient);
        keys.extend(ready.as_ref().map(|ready| ready.key.clone()));
        self.watched_handoff(&keys, |relay| {
            if let Some(ready) = &ready
                && !relay.scoped_codex_wake_ready_now(ready)?
            {
                return Ok(None);
            }
            let Some(scope) =
                relay.codex_wake_authority(&request.into(), watcher, recipient, &cut)?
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
            if !relay.commit_codex_wake(&key, &record, ready.as_ref(), None, &cut.fences)? {
                return Ok(None);
            }
            Ok(record.into_v1())
        })
    }

    #[implements("FR-078-AC-1", "FR-1575-AC-2", "FR-1576-AC-2")]
    fn commit_codex_wake(
        &mut self,
        key: &str,
        record: &StoredLease,
        ready: Option<&ScopedWakeReady>,
        expected: Option<&StoredLease>,
        fences: &[(String, PublicationFence)],
    ) -> Result<bool> {
        let lease = record.view();
        let committed: Option<(i64,)> = redis::pipe()
            .atomic()
            .cmd("EVAL")
            .arg(REGISTER_CURRENT.as_str())
            .arg(3)
            .arg(key)
            .arg(ready.map_or(key, |ready| &ready.key))
            .arg(self.keys.machine_authority_key())
            .arg(encode(record))
            .arg(lease.source_observed_at_ms)
            .arg(SOURCE_AGE_MS)
            .arg(lease.expires_at_ms)
            .arg(ready.map_or("", |ready| &ready.owner))
            .arg(expected.map_or_else(String::new, encode))
            .arg(expected.map_or(0, |expected| expected.view().expires_at_ms))
            .arg(encode(&fences))
            .query(&mut self.conn)?;
        Ok(committed == Some((1,)))
    }

    #[implements("FR-078-AC-8", "FR-1575-AC-2", "FR-1576-AC-2")]
    fn replace_codex_wake_record(
        &mut self,
        key: &str,
        ready: &ScopedWakeReady,
        prior: &StoredLease,
        next: &StoredLease,
        fences: &[(String, PublicationFence)],
    ) -> Result<bool> {
        let committed: Option<(i64,)> = redis::pipe()
            .atomic()
            .cmd("EVAL")
            .arg(CHANGE_CURRENT.as_str())
            .arg(3)
            .arg(key)
            .arg(&ready.key)
            .arg(self.keys.machine_authority_key())
            .arg(prior.view().expires_at_ms)
            .arg(encode(prior))
            .arg(&ready.owner)
            .arg(encode(next))
            .arg(encode(&fences))
            .query(&mut self.conn)?;
        Ok(committed == Some((1,)))
    }

    #[implements("FR-1575-AC-2", "FR-1576-AC-2")]
    pub(super) fn commit_codex_wake_commands(
        &mut self,
        transaction: &redis::Pipeline,
        fences: &[(String, PublicationFence)],
    ) -> Result<bool> {
        match self.execute_machine_handoff(transaction, fences) {
            Ok(()) => Ok(true),
            Err(Error::HandoffRejected(_)) => Ok(false),
            Err(error) => Err(error),
        }
    }

    #[implements("FR-078-AC-9", "FR-1575-AC-2", "FR-1576-AC-2")]
    fn confirm_codex_wake_cut(&mut self, cut: &WakeMachineCut, expires_at_ms: i64) -> Result<bool> {
        let mut fences = cut.fences.clone();
        fences.push((
            self.keys.machine_authority_key(),
            PublicationFence::ClockBefore(expires_at_ms.to_string()),
        ));
        let mut transaction = redis::pipe();
        transaction.atomic().cmd("PING").ignore();
        self.commit_codex_wake_commands(&transaction, &fences)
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
        let Some(cut) = self.codex_wake_machine_cut(watcher, recipient)? else {
            return Ok(None);
        };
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
                    .codex_wake_authority(&request.into(), watcher, recipient, &cut)?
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
            if !relay.commit_codex_wake(&key, &record, Some(&ready), Some(&stored), &cut.fences)? {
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
        let Some(cut) = self.codex_wake_machine_cut(watcher, replacement)? else {
            return Ok(None);
        };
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
                    .codex_wake_authority(&request.into(), watcher, replacement, &cut)?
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
            if !relay.replace_codex_wake_record(&key, &ready, &stored, &record, &cut.fences)? {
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

    /// Tests whether a scoped resume still names an eligible M16 registration.
    /// A wake lease or process observation cannot create, retain Live, renew or
    /// rebind a registration independently of that authority.
    ///
    /// # Errors
    /// An identity is invalid or relay state is unavailable.
    #[implements("FR-078-AC-9", "FR-1576-AC-1", "FR-1576-AC-4")]
    pub fn retains_codex_resume_registration(
        &mut self,
        observed: &WorkBinding,
        program: &str,
    ) -> Result<bool> {
        Ok(self
            .with_codex_resume_registration(observed, program, |_, _| Ok(Some(())))?
            .is_some())
    }

    /// Submit owning same-thread metadata to the M16 topology owner, then return
    /// its exact eligible native binding for the watcher's complete publication.
    /// Wake process evidence grants neither native-generation nor home authority.
    /// This observation grants no scoped wake or custody authority. Only the
    /// owning watcher publishes M15 before protected consumers can use it.
    ///
    /// # Errors
    /// Invalid identity, missing owner/policy evidence, unavailable current
    /// authority, or an uncertain owning machine commit.
    #[implements("FR-078-AC-9", "FR-1575-AC-4", "FR-1576-AC-1", "FR-1576-AC-4")]
    pub fn observe_scoped_codex_resume(
        &mut self,
        observed: &WorkBinding,
        place: &Place,
    ) -> Result<Option<crate::machine::CurrentRegistration>> {
        let address = crate::assignment::lane_address(&observed.address)?;
        observed.validate()?;
        let name = AgentName::for_session(&observed.machine, &observed.session);
        let Some(original) = self.registration_for_queue(&name)? else {
            return Ok(None);
        };
        let Some(seen) = self.machine_metadata(&name)? else {
            return Ok(None);
        };
        if seen.name != AgentName::for_session(&observed.machine, &observed.session)
            || seen.machine != observed.machine
            || seen.kind != "codex"
            || observed.kind != "codex"
            || seen.session_id.as_ref() != Some(&observed.session)
            || seen.herdr_pane.as_ref() != Some(&observed.pane)
            || !place
                .herdr_ids
                .as_ref()
                .is_some_and(|ids| ids.pane == observed.pane && ids.session_id == observed.session)
            || place.tab_address(&observed.machine) != address
        {
            return Ok(None);
        }
        let candidate = Registration {
            place: Some(place.clone()),
            ..seen
        };
        if original.binding.status == crate::machine::RegistrationStatus::Live
            && crate::registration::pane_projection(&candidate)? == original.pane
            && candidate.full_address().as_ref() == Some(&original.binding.address)
        {
            return self.qualify_unchanged_registration_topology(&candidate, &original);
        }
        self.normalize_registration_observation(RegistrationObservationKind::Topology, &candidate)?;
        let Some(current) = self.current_registration(&candidate.name)? else {
            return Ok(None);
        };
        let metadata = &current.metadata;
        if current.binding.identity != original.binding.identity
            || current.binding.native != original.binding.native
            || current.binding.queue != original.binding.queue
            || current.binding.address != address
            || metadata.name != candidate.name
            || metadata.machine != candidate.machine
            || metadata.kind != candidate.kind
            || metadata.session_id != candidate.session_id
            || metadata.herdr_pane != candidate.herdr_pane
            || metadata.place != candidate.place
            || metadata.codex_home != candidate.codex_home
        {
            return Ok(None);
        }
        Ok(Some(current))
    }

    #[implements("FR-078-AC-9", "FR-1576-AC-1", "FR-1576-AC-4")]
    fn with_codex_resume_registration<T>(
        &mut self,
        observed: &WorkBinding,
        program: &str,
        on_verified: impl FnOnce(&mut Self, Registration) -> Result<Option<T>>,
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
        let Some(cut) = self.codex_wake_machine_cut(watcher, observed)? else {
            return Ok(None);
        };
        let mut keys = self.codex_wake_watch_keys(&key, request.program, watcher, observed);
        keys.push(ready.key.clone());
        keys.push(self.keys.openshell_lanes_key());
        self.watched_handoff(&keys, |relay| {
            let Some(current) = relay.codex_wake_record(&key)? else {
                return Ok(None);
            };
            if current != candidate
                || lease.expires_at_ms <= relay.relay_now_ms()?
                || !relay.scoped_codex_wake_ready_now(&ready)?
                || !relay.codex_wake_watcher_current(request, watcher, &cut.watcher)?
                || !relay.codex_wake_session_at_cut(observed, &cut.recipient)?
                || !relay.codex_wake_scope(request)?.is_some_and(|scope| {
                    scope.has_ticket_epochs
                        && scope.revision == lease.scope_revision
                        && scope.retained_tickets == lease.retained_tickets
                })
            {
                return Ok(None);
            }
            let name = AgentName::for_session(&observed.machine, &observed.session);
            let Some(current) = relay.current_registration(&name)? else {
                return Ok(None);
            };
            let registration = current.metadata;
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
            if !relay.confirm_codex_wake_cut(&cut, lease.expires_at_ms)? {
                return Ok(None);
            }
            on_verified(relay, registration)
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
        let Some(cut) = self.codex_wake_machine_cut(lease.watcher, lease.recipient)? else {
            return Ok(None);
        };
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
                relay.current_codex_wake(&key, lane, lease.id, candidate.route(), &cut)?
            else {
                return Ok(None);
            };
            if let Some(ready) = &ready
                && !relay.scoped_codex_wake_ready_now(ready)?
            {
                return Ok(None);
            }
            Ok(relay
                .confirm_codex_wake_cut(&cut, current.view().expires_at_ms)?
                .then_some(current))
        })
    }

    fn current_codex_wake(
        &mut self,
        key: &str,
        lane: &str,
        id: &str,
        route: WakeRoute,
        cut: &WakeMachineCut,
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
                .codex_wake_authority(&lease.request, lease.watcher, lease.recipient, cut)?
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
        let Some(cut) = self.codex_wake_machine_cut(watcher, recipient)? else {
            return Ok(RecoveryOutcome::Refused);
        };
        let mut keys = self.codex_wake_watch_keys(&key, &recovery.program, watcher, recipient);
        keys.extend(ready.as_ref().map(|ready| ready.key.clone()));
        self.watched_child_wake(
            keys,
            &recovery.program,
            recipient,
            guard,
            RecoveryOutcome::Refused,
            |relay| {
                let record = relay.current_codex_wake(
                    &key,
                    &recovery.lane,
                    &completion.lease_id,
                    route,
                    &cut,
                )?;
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
                        relay.recover_work_at_cut_inner(
                            &recovery,
                            recipient,
                            idle,
                            true,
                            Some(delivery),
                            RecoveryCut {
                                recipient: &cut.recipient,
                                fences: &cut.fences,
                            },
                        )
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
        _watcher: &WorkBinding,
        _recipient: &WorkBinding,
    ) -> Vec<String> {
        vec![
            key.to_owned(),
            self.keys.machine_authority_key(),
            self.keys.lane_scope_key(),
            self.keys.scope_versions_key(),
            self.keys.program_doc_key(program),
            self.keys.lane_pause_key(),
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
        cut: &WakeMachineCut,
    ) -> Result<Option<WakeScope>> {
        watcher.validate()?;
        recipient.validate()?;
        if recipient.kind != "codex" || !recipient.address.eq_ignore_ascii_case(request.lane) {
            return Ok(None);
        }
        if !self.codex_wake_watcher_current(request, watcher, &cut.watcher)?
            || !self.codex_wake_session_at_cut(recipient, &cut.recipient)?
        {
            return Ok(None);
        }
        self.codex_wake_scope(request)
    }

    fn codex_wake_watcher_current(
        &mut self,
        request: &WakeAssignment<'_>,
        watcher: &WorkBinding,
        proof: &DirectoryRecipient,
    ) -> Result<bool> {
        let address = crate::assignment::lane_address(request.lane)?;
        Ok(
            self.codex_wake_program_revision(request.program, &address, watcher)?
                == Some(request.program_revision)
                && self.codex_wake_session_at_cut(watcher, proof)?,
        )
    }

    #[cfg(test)]
    pub(super) fn codex_wake_session_current(&mut self, binding: &WorkBinding) -> Result<bool> {
        Ok(self.codex_wake_session_cut(binding)?.is_some())
    }

    #[implements("FR-1575-AC-2", "FR-1576-AC-2")]
    pub(super) fn codex_wake_session_cut(
        &mut self,
        binding: &WorkBinding,
    ) -> Result<Option<DirectoryRecipient>> {
        binding.validate()?;
        let address = crate::assignment::lane_address(&binding.address)?;
        let DirectoryRead::Unique(proof) = self.directory_recipient(&address)? else {
            return Ok(None);
        };
        Ok(self
            .codex_wake_session_at_cut(binding, &proof)?
            .then_some(*proof))
    }

    #[implements("FR-1575-AC-2", "FR-1576-AC-2")]
    fn codex_wake_machine_cut(
        &mut self,
        watcher: &WorkBinding,
        recipient: &WorkBinding,
    ) -> Result<Option<WakeMachineCut>> {
        let Some(watcher) = self.codex_wake_session_cut(watcher)? else {
            return Ok(None);
        };
        let Some(recipient) = self.codex_wake_session_cut(recipient)? else {
            return Ok(None);
        };
        let mut fences = watcher.fences.clone();
        fences.extend(recipient.fences.clone());
        Ok(Some(WakeMachineCut {
            watcher,
            recipient,
            fences,
        }))
    }

    #[implements("FR-1575-AC-2", "FR-1576-AC-2")]
    pub(super) fn codex_wake_session_at_cut(
        &mut self,
        binding: &WorkBinding,
        proof: &DirectoryRecipient,
    ) -> Result<bool> {
        let address = crate::assignment::lane_address(&binding.address)?;
        let registration = &proof.registration;
        if registration.name != AgentName::for_session(&binding.machine, &binding.session)
            || registration.full_address().as_ref() != Some(&address)
            || registration.machine != binding.machine
            || registration.kind != binding.kind
            || registration.session_id.as_ref() != Some(&binding.session)
            || registration.herdr_pane.as_ref() != Some(&binding.pane)
        {
            return Ok(false);
        }
        let Some(current) = self.current_registration(&registration.name)? else {
            return Ok(false);
        };
        Ok(proof.proof.binding.as_ref() == Some(&current.binding)
            && current.metadata == *registration
            && self.directory_proof_times(proof)?.is_some())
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

    fn local_connection(bus: &Bus) -> Relay {
        Relay::connect(&bus.url, Duration::from_secs(2))
            .expect("unit-test owning relay connection")
            .with_prefix(bus.prefix.clone())
    }
    use std::{
        sync::{Arc, Mutex},
        time::Duration,
    };

    use crate::{
        config::MachinePolicies,
        machine::{
            Actor, AuthorityEvidence, DurationPolicy, EvidenceGap, EvidenceRef, GenerationRef,
            IdentityRef, RegistrationBindingRef, RegistrationStatus, SPEC_REVISION,
        },
        native_start::{RegistrationAdmission, RegistrationObservation, RegistrationOwnerPort},
        registration::{
            BusinessRequest, Coverage, Event, Evidence, HeartbeatEvidence, Holder, HomeEvidence,
            Kind, NativeEvidence, Policy, RoleOwner, StartEvidence, State, TopologyEvidence,
            TopologyLossEvidence,
        },
    };

    fn identity(kind: &str, issuer: &str, id: &str) -> IdentityRef {
        IdentityRef {
            kind: kind.into(),
            issuer: issuer.into(),
            id: id.into(),
        }
    }

    fn authority(id: &str) -> IdentityRef {
        identity("authority", "synthetic-resume-root", id)
    }

    fn duration(id: &str) -> DurationPolicy {
        DurationPolicy {
            identity: identity("duration", "resume-policy", id),
            approval: identity("approval", "resume-policy", id),
            model_revision: SPEC_REVISION.into(),
            duration_ms: 60_000,
        }
    }

    fn resume_policies() -> MachinePolicies {
        MachinePolicies {
            registration: Some(Policy {
                model_revision: SPEC_REVISION.into(),
                scope: identity("scope", "resume-relay", "resume-M16"),
                roles: [Actor::NativeHook, Actor::Watcher, Actor::NativeOwner]
                    .into_iter()
                    .map(|role| RoleOwner {
                        role,
                        identity: authority(&format!("{role:?}-resume")),
                    })
                    .collect(),
                native_owner: Some(authority("resume-native")),
                start_owner: Some(authority("resume-start")),
                launcher_owner: None,
                topology_owner: Some(authority("resume-topology")),
                home_owner: Some(authority("resume-home")),
                home_qualifications: vec![identity(
                    "qualification",
                    "resume-policy",
                    "synthetic-home",
                )],
                registration_owner: Some(authority("resume-relay")),
                operator_owner: None,
                custody_owner: None,
                lane_owner: None,
                clock_authority: Some(authority("resume-clock")),
                clock_domain: Some("synthetic-resume-Redis".into()),
                policy_owner: Some(authority("resume-policy")),
                verification: Some(duration("P17")),
                relink: None,
                heartbeat: Some(duration("P15")),
                stale: None,
                displaced: None,
            }),
            directory: Some(crate::directory::Policy {
                model_revision: Some(SPEC_REVISION.into()),
                watcher: Some(authority("resume-watcher")),
                resolver: Some(authority("resume-resolver")),
                clock: Some(authority("resume-clock")),
                clock_domain: Some("synthetic-resume-Redis".into()),
                registration_authority: Some(authority("resume-relay")),
                topology_owner: Some(authority("resume-topology")),
                policy_owner: Some(authority("resume-policy")),
                publication_lease: Some(duration("P13")),
                refresh: Some(duration("P14")),
            }),
        }
    }

    // Independent qualified source records for this component seam, not an
    // actual M26 provider/platform or approval of a deployment duration.
    struct ResumeOwner {
        registration: Registration,
        subject: IdentityRef,
        native: GenerationRef,
        superseded: Vec<GenerationRef>,
        request: BusinessRequest,
        process: IdentityRef,
        thread: IdentityRef,
        observations: Mutex<Vec<RegistrationObservation>>,
    }

    impl ResumeOwner {
        fn new(registration: Registration) -> Self {
            let native = GenerationRef {
                subject: identity(
                    "native_session",
                    "resume-native",
                    registration.session_id.as_ref().unwrap().as_str(),
                ),
                generation: identity(
                    "native_generation",
                    "resume-native",
                    &uuid::Uuid::new_v4().to_string(),
                ),
            };
            Self {
                subject: identity(
                    "registration",
                    "resume-relay",
                    &uuid::Uuid::new_v4().to_string(),
                ),
                request: BusinessRequest {
                    original: identity(
                        "request",
                        "resume-start",
                        &uuid::Uuid::new_v4().to_string(),
                    ),
                    scope: resume_policies().registration.unwrap().scope,
                    address: registration.full_address().unwrap(),
                    native: native.clone(),
                    declared_home: registration
                        .codex_home
                        .as_ref()
                        .unwrap()
                        .to_string_lossy()
                        .into(),
                    correlation: identity(
                        "native_start",
                        "resume-start",
                        &uuid::Uuid::new_v4().to_string(),
                    ),
                    topology: identity(
                        "topology",
                        "resume-topology",
                        &uuid::Uuid::new_v4().to_string(),
                    ),
                },
                native,
                superseded: Vec::new(),
                process: identity(
                    "process",
                    "resume-native",
                    &uuid::Uuid::new_v4().to_string(),
                ),
                thread: identity("thread", "resume-native", &uuid::Uuid::new_v4().to_string()),
                registration,
                observations: Mutex::new(Vec::new()),
            }
        }

        fn absent(&self) -> State {
            State {
                binding: RegistrationBindingRef {
                    identity: self.subject.clone(),
                    revision: 0,
                    address: self.request.address.clone(),
                    native: self.native.clone(),
                    queue: self.registration.name.clone(),
                    status: RegistrationStatus::Absent,
                    lease: None,
                },
                admission: None,
                clocks: crate::registration::RegistrationClocks::default(),
                fence: None,
                home: None,
                replacement: None,
                pane: None,
            }
        }

        fn reference(&self, state: &State, issuer: &str, event: &IdentityRef) -> EvidenceRef {
            EvidenceRef {
                identity: identity("evidence", issuer, &event.id),
                subject: self.subject.clone(),
                revision: state.binding.revision,
                generation: Some(self.native.clone()),
            }
        }

        fn live(&self, relay: &mut Relay) -> State {
            relay.register(&self.registration).unwrap();
            let pending = relay.registration_state(&self.subject).unwrap().unwrap();
            assert_eq!(pending.binding.status, RegistrationStatus::Pending);
            relay
                .normalize_registration_observation(
                    RegistrationObservationKind::Topology,
                    &self.registration,
                )
                .unwrap();
            let verified = relay.registration_state(&self.subject).unwrap().unwrap();
            assert_eq!(verified.binding.status, RegistrationStatus::Verified);
            relay
                .commit_identity(&crate::IdentityCommit {
                    registration: Some(self.registration.clone()),
                    ..crate::IdentityCommit::default()
                })
                .unwrap();
            let live = relay.registration_state(&self.subject).unwrap().unwrap();
            assert_eq!(live.binding.status, RegistrationStatus::Live);
            assert_eq!(live.binding.native, self.native);
            let original = pending.clocks.verification.as_ref().unwrap();
            assert!(verified.clocks.verification.is_none());
            assert!(live.clocks.verification.is_none());
            let producer = relay
                .registration_revision_original(
                    &verified.binding.identity,
                    verified.binding.revision,
                )
                .unwrap()
                .unwrap();
            let mut closed = original.clone();
            closed.ended_by = Some(producer.event.identity.clone());
            assert!(resume_outbox(relay, &producer.event.identity).iter().any(|entry| matches!(&entry.output, crate::machine::Output::RegistrationEffect(effect) if effect.kind == crate::registration::EffectKind::CancelVerificationDeadline && effect.deadline.as_ref() == Some(&closed))));
            live
        }
    }

    impl RegistrationOwnerPort for ResumeOwner {
        fn qualify(
            &self,
            observation: &RegistrationObservation,
            current: Option<&State>,
        ) -> std::result::Result<RegistrationAdmission, EvidenceGap> {
            let unknown = || EvidenceGap {
                cause: "independent_resume_native_record_does_not_match".into(),
                owner: "synthetic resume native/topology owner".into(),
                subject: Some(self.subject.clone()),
            };
            self.observations.lock().unwrap().push(observation.clone());
            if observation.registration != self.registration {
                return Err(unknown());
            }
            let absent = self.absent();
            let state = match current {
                Some(current)
                    if current.binding.identity == self.subject
                        && current.binding.native == self.native =>
                {
                    current
                }
                Some(current)
                    if observation.purpose == RegistrationObservationKind::NativeStart
                        && self.superseded.contains(&current.binding.native) =>
                {
                    &absent
                }
                None => &absent,
                Some(_) => return Err(unknown()),
            };
            let (kind, actor) = match (observation.purpose, state.binding.status) {
                (RegistrationObservationKind::NativeStart, RegistrationStatus::Absent) => {
                    (Kind::RegistrationRequested, Actor::NativeHook)
                }
                (
                    RegistrationObservationKind::Topology,
                    RegistrationStatus::Pending | RegistrationStatus::Unverified,
                ) => (Kind::RegistrationVerified, Actor::Watcher),
                (RegistrationObservationKind::NativeStart, RegistrationStatus::Verified) => {
                    (Kind::NativeSessionStarted, Actor::NativeOwner)
                }
                (RegistrationObservationKind::Topology, RegistrationStatus::Live) => {
                    (Kind::DirectoryRefreshFailed, Actor::Watcher)
                }
                _ => return Err(unknown()),
            };
            let actor_identity = identity(
                "actor",
                "synthetic-authentication",
                &observation.identity.issuer,
            );
            let role = format!("{actor:?}-resume");
            let event = Event {
                identity: observation.identity.clone(),
                subject: self.subject.clone(),
                expected_revision: state.binding.revision,
                model_revision: SPEC_REVISION.into(),
                kind,
                actor,
                actor_identity: actor_identity.clone(),
                native: self.native.clone(),
                request: (kind == Kind::RegistrationRequested).then(|| self.request.clone()),
                deadline: None,
                resolution: None,
                replacement: None,
            };
            let reference = |issuer| self.reference(state, issuer, &event.identity);
            let evidence = Evidence {
                pane: crate::registration::pane_projection(&self.registration)
                    .expect("independent complete topology record")
                    .map(|current_pane| crate::registration::PaneLocationEvidence {
                        reference: reference("resume-topology"),
                        native: self.native.clone(),
                        process: self.process.clone(),
                        thread: self.thread.clone(),
                        previous: state.pane.clone(),
                        current: current_pane,
                    }),
                authority: Some(AuthorityEvidence {
                    reference: reference(&role),
                    actor: actor_identity,
                    role: actor,
                    scope: self.request.scope.clone(),
                }),
                start: (kind == Kind::RegistrationRequested).then(|| StartEvidence {
                    reference: reference("resume-start"),
                    request: self.request.clone(),
                    process: self.process.clone(),
                    thread: self.thread.clone(),
                }),
                native: Some(NativeEvidence {
                    reference: reference("resume-native"),
                    current: self.native.clone(),
                    superseded: self.superseded.clone(),
                    process: self.process.clone(),
                    thread: self.thread.clone(),
                    ended: None,
                }),
                topology: (kind == Kind::RegistrationVerified).then(|| TopologyEvidence {
                    reference: reference("resume-topology"),
                    coverage: Coverage::Complete,
                    holders: vec![Holder {
                        native: self.native.clone(),
                        process: self.process.clone(),
                        thread: self.thread.clone(),
                        address: self.request.address.clone(),
                    }],
                }),
                home: (kind == Kind::RegistrationVerified).then(|| HomeEvidence {
                    reference: reference("resume-home"),
                    qualification: identity("qualification", "resume-policy", "synthetic-home"),
                    process: self.process.clone(),
                    thread: self.thread.clone(),
                    declared: self.request.declared_home.clone(),
                    canonical: self.request.declared_home.clone(),
                }),
                heartbeat: (kind == Kind::NativeSessionStarted
                    || (kind == Kind::RegistrationVerified
                        && state.binding.status == RegistrationStatus::Unverified))
                    .then(|| HeartbeatEvidence {
                        reference: reference(&role),
                        event: event.identity.clone(),
                    }),
                topology_loss: (kind == Kind::DirectoryRefreshFailed).then(|| {
                    TopologyLossEvidence {
                        reference: reference("resume-topology"),
                        event: event.identity.clone(),
                    }
                }),
                ..Evidence::default()
            };
            Ok(RegistrationAdmission { event, evidence })
        }
    }

    struct ReissuedResumeOwner {
        original: Arc<ResumeOwner>,
        replacement: Arc<ResumeOwner>,
        url: String,
        prefix: String,
        pending: Mutex<bool>,
    }

    impl RegistrationOwnerPort for ReissuedResumeOwner {
        fn qualify(
            &self,
            observation: &RegistrationObservation,
            current: Option<&State>,
        ) -> std::result::Result<RegistrationAdmission, EvidenceGap> {
            assert_eq!(current.unwrap().binding.native, self.original.native);
            let mut pending = self.pending.lock().unwrap();
            assert!(*pending, "the fixture interposes exactly once");
            *pending = false;
            drop(pending);
            // A second real client admits an independently issued native
            // generation between the producer's read and its owner response.
            let mut concurrent = Relay::connect(&self.url, Duration::from_secs(2))
                .unwrap()
                .with_prefix(self.prefix.clone())
                .with_machine_policies(resume_policies())
                .with_registration_owner(self.replacement.clone());
            self.replacement.live(&mut concurrent);
            concurrent
                .normalize_registration_observation(
                    RegistrationObservationKind::Topology,
                    &self.replacement.registration,
                )
                .unwrap();
            let current = concurrent
                .registration_state(&self.replacement.subject)
                .unwrap()
                .unwrap();
            assert_eq!(current.binding.status, RegistrationStatus::Unverified);
            self.replacement.qualify(observation, Some(&current))
        }
    }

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

    fn resume_observation(now: i64) -> (WorkBinding, Registration, Place) {
        let machine = "host".parse().unwrap();
        let session = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".parse().unwrap();
        let pane = "w1:p2".parse().unwrap();
        let observed = WorkBinding {
            machine,
            pane,
            session,
            process_id: 123,
            kind: "codex".into(),
            address: "host:SWM:code".into(),
        };
        let seen = Registration {
            name: AgentName::for_session(&observed.machine, &observed.session),
            machine: observed.machine.clone(),
            kind: "codex".into(),
            session_id: Some(observed.session.clone()),
            cwd: None,
            // A declaration is not approval of this home or its native owner.
            codex_home: Some("/synthetic/declared/home".into()),
            herdr_pane: Some(observed.pane.clone()),
            place: None,
            last_seen_ms: now,
        };
        let place = Place {
            workspace: "SWM".into(),
            tab: "code".into(),
            herdr_ids: Some(crate::address::HerdrPlaceIds {
                workspace: "w1".parse().unwrap(),
                tab: "w1:t2".parse().unwrap(),
                pane: observed.pane.clone(),
                session_id: observed.session.clone(),
                verified_at_ms: now,
            }),
        };
        (observed, seen, place)
    }

    fn resume_directory_source(
        observed: &WorkBinding,
        place: &Place,
    ) -> Arc<crate::directory_observation::fixture::DirectorySource> {
        use crate::directory_observation::{
            LocalWatcherBinding, SourceAssociation, SourceDomain, fixture::DirectorySource,
        };
        let expected = resume_policies();
        let policy = expected.directory.unwrap();
        let source = Arc::new(DirectorySource::new(
            LocalWatcherBinding {
                host: observed.machine.clone(),
                watcher: policy.watcher.unwrap(),
                topology_owner: policy.topology_owner.unwrap(),
                source_instance: identity(
                    "source_instance",
                    "resume-topology",
                    &uuid::Uuid::new_v4().to_string(),
                ),
            },
            expected.registration.unwrap().native_owner.unwrap(),
        ));
        let ids = place.herdr_ids.as_ref().unwrap();
        source.observe(SourceAssociation {
            domain: SourceDomain::Herdr,
            session: observed.session.clone(),
            address: observed.address.parse().unwrap(),
            pane: Some(crate::registration::PaneLocator {
                machine: observed.machine.clone(),
                workspace: ids.workspace.clone(),
                tab: ids.tab.clone(),
                pane: observed.pane.clone(),
            }),
        });
        source
    }

    fn resume_outbox(relay: &mut Relay, cause: &IdentityRef) -> Vec<crate::machine::OutboxRecord> {
        let fields: std::collections::BTreeMap<String, String> = relay
            .conn
            .hgetall(relay.keys.machine_authority_key())
            .unwrap();
        fields
            .into_iter()
            .filter(|(field, _)| field.starts_with("outbox/"))
            .map(|(_, raw)| {
                let stored: serde_json::Value = serde_json::from_str(&raw).unwrap();
                serde_json::from_value::<crate::machine::OutboxRecord>(stored["value"].clone())
                    .unwrap()
            })
            .filter(|entry| &entry.causation == cause)
            .collect()
    }

    #[test]
    #[trace("FR-078-AC-9", "FR-1575-AC-4", "FR-1576-AC-1", "FR-1576-AC-4")]
    fn qualified_resume_produces_current_m16_before_m15_without_wake_authority() {
        let bus = Bus::connect(&format!("resume-qualified-{}", uuid::Uuid::new_v4())).unwrap();
        let mut relay = local_connection(&bus).with_machine_policies(resume_policies());
        let (observed, mut registration, place) = resume_observation(relay.relay_now_ms().unwrap());
        let directory_source = resume_directory_source(&observed, &place);
        relay.install_directory_owner(directory_source.clone());
        registration.place = Some(place.clone());
        let owner = Arc::new(ResumeOwner::new(registration.clone()));
        relay = relay.with_registration_owner(owner.clone());
        let live = owner.live(&mut relay);
        relay
            .normalize_registration_observation(
                RegistrationObservationKind::Topology,
                &registration,
            )
            .unwrap();
        let held = relay.registration_state(&owner.subject).unwrap().unwrap();
        assert_eq!(held.binding.status, RegistrationStatus::Unverified);
        assert_eq!(held.binding.native, live.binding.native);
        assert_eq!(held.clocks, live.clocks);
        assert_eq!(held.binding.lease, live.binding.lease);
        assert!(
            relay
                .current_registration(&registration.name)
                .unwrap()
                .is_none()
        );
        assert!(!relay.codex_wake_session_current(&observed).unwrap());
        assert!(
            !relay
                .retains_codex_resume_registration(&observed, "SWM")
                .unwrap()
        );
        assert!(!matches!(
            relay.directory_recipient(&owner.request.address).unwrap(),
            DirectoryRead::Unique(_)
        ));

        let candidate = relay
            .observe_scoped_codex_resume(&observed, &place)
            .unwrap()
            .unwrap();
        let committed = relay.registration_state(&owner.subject).unwrap().unwrap();
        assert_eq!(committed.binding.status, RegistrationStatus::Live);
        assert_eq!(committed.binding.revision, held.binding.revision + 1);
        assert_eq!(candidate.binding, committed.binding);
        assert_eq!(candidate.binding.identity, live.binding.identity);
        assert_eq!(candidate.binding.native, live.binding.native);
        assert_eq!(candidate.binding.queue, live.binding.queue);
        let lease = candidate.binding.lease.as_ref().unwrap();
        let mut expected_metadata = registration.clone();
        expected_metadata.last_seen_ms = lease.started.now_ms;
        assert_eq!(candidate.metadata, expected_metadata);
        assert_eq!(committed.admission, held.admission);
        assert_eq!(committed.clocks, held.clocks);
        assert_eq!(
            committed.home.as_ref().unwrap().canonical,
            held.home.as_ref().unwrap().canonical
        );
        assert_eq!(
            committed.home.as_ref().unwrap().qualification,
            held.home.as_ref().unwrap().qualification
        );
        assert!(committed.fence.is_none());
        assert_eq!(lease.generation.as_ref(), Some(&owner.native));
        assert_eq!(lease.ends_at_ms - lease.started.now_ms, 60_000);
        let observation = owner.observations.lock().unwrap().last().unwrap().clone();
        assert_eq!(observation.purpose, RegistrationObservationKind::Topology);
        assert_eq!(observation.registration, registration);
        assert_eq!(lease.start_event, observation.identity);
        let original_receipt: String = relay
            .conn
            .hget(
                relay.keys.machine_authority_key(),
                format!(
                    "event/{}",
                    serde_json::to_string(&observation.identity).unwrap()
                ),
            )
            .unwrap();
        let original_receipt: serde_json::Value = serde_json::from_str(&original_receipt).unwrap();
        let mut ended = held.binding.lease.clone().unwrap();
        ended.ended_by = Some(observation.identity.clone());
        assert_eq!(
            original_receipt["value"]["committed"]["result"]["Ok"]["clock_changes"],
            serde_json::to_value(vec![ended]).unwrap()
        );
        assert_eq!(committed.binding.lease.as_ref(), Some(lease));
        let outbox = resume_outbox(&mut relay, &observation.identity);
        let effects: Vec<_> = outbox
            .iter()
            .filter_map(|entry| match &entry.output {
                crate::machine::Output::RegistrationEffect(effect) => Some(effect.kind),
                _ => None,
            })
            .collect();
        assert_eq!(effects.len(), 2);
        assert!(effects.contains(&crate::registration::EffectKind::AdmitLive));
        assert!(effects.contains(&crate::registration::EffectKind::RenewRegistrationLease));
        assert_eq!(outbox.len(), 3);
        let emissions: Vec<_> = outbox
            .iter()
            .filter_map(|entry| match &entry.output {
                crate::machine::Output::RegistrationEvent(event) => Some(event.kind),
                _ => None,
            })
            .collect();
        assert_eq!(
            emissions,
            [crate::registration::EmissionKind::RegistrationVerified]
        );
        // The observation has returned a publication candidate, but cannot
        // itself satisfy either directory or scoped wake consumption authority.
        assert!(!relay.codex_wake_session_current(&observed).unwrap());
        assert!(
            !relay
                .retains_codex_resume_registration(&observed, "SWM")
                .unwrap()
        );
        let revision = relay
            .begin_directory_observation(&registration.machine)
            .unwrap();
        let source = directory_source.acquire(&revision).unwrap();
        assert!(
            relay
                .publish_directory(
                    &revision,
                    &source,
                    std::slice::from_ref(&candidate.metadata)
                )
                .unwrap()
        );
        let DirectoryRead::Unique(published) =
            relay.directory_recipient(&owner.request.address).unwrap()
        else {
            panic!("owning watcher publication must provide exact Unique proof");
        };
        assert_eq!(published.proof.binding.as_ref(), Some(&candidate.binding));
        assert_eq!(published.registration, candidate.metadata);
        assert_eq!(published.revision(), revision.generation);
        assert!(relay.codex_wake_session_current(&observed).unwrap());
        // M15 alone still cannot manufacture an original scoped lease/scope.
        assert!(
            !relay
                .retains_codex_resume_registration(&observed, "SWM")
                .unwrap()
        );
        assert_eq!(
            relay.registration_state(&owner.subject).unwrap().unwrap(),
            committed
        );
    }

    #[test]
    #[trace("FR-078-AC-9", "FR-1576-AC-4")]
    fn owning_resume_metadata_still_requires_independent_native_owner() {
        let bus = Bus::connect(&format!("resume-owner-unknown-{}", uuid::Uuid::new_v4())).unwrap();
        let mut relay = local_connection(&bus).with_machine_policies(resume_policies());
        let (observed, mut registration, place) = resume_observation(relay.relay_now_ms().unwrap());
        registration.place = Some(place.clone());
        let owner = Arc::new(ResumeOwner::new(registration.clone()));
        relay = relay.with_registration_owner(owner.clone());
        owner.live(&mut relay);
        relay
            .normalize_registration_observation(
                RegistrationObservationKind::Topology,
                &registration,
            )
            .unwrap();
        let original = relay.registration_state(&owner.subject).unwrap().unwrap();
        relay =
            relay.with_registration_owner(Arc::new(crate::native_start::NativeV1RegistrationPort));
        let error = relay
            .observe_scoped_codex_resume(&observed, &place)
            .unwrap_err();
        let crate::Error::Machine(rejection) = error else {
            panic!("expected owner unknown");
        };
        assert_eq!(
            rejection.code,
            crate::machine::RejectionCode::EvidenceUnknown
        );
        assert!(
            rejection
                .gaps
                .iter()
                .any(|gap| gap.cause == "qualified_native_owner_observation_unavailable")
        );
        assert_eq!(
            relay.registration_state(&owner.subject).unwrap().unwrap(),
            original
        );
        assert!(
            relay
                .current_registration(&registration.name)
                .unwrap()
                .is_none()
        );
        assert!(!relay.codex_wake_session_current(&observed).unwrap());
    }

    #[test]
    #[trace("FR-078-AC-9", "FR-1576-AC-1", "FR-1576-AC-4")]
    fn resume_fences_a_new_native_generation_committed_during_qualification() {
        let bus =
            Bus::connect(&format!("resume-generation-race-{}", uuid::Uuid::new_v4())).unwrap();
        let mut relay = local_connection(&bus).with_machine_policies(resume_policies());
        let (observed, mut registration, place) = resume_observation(relay.relay_now_ms().unwrap());
        registration.place = Some(place.clone());
        let original = Arc::new(ResumeOwner::new(registration.clone()));
        relay = relay.with_registration_owner(original.clone());
        original.live(&mut relay);
        relay
            .normalize_registration_observation(
                RegistrationObservationKind::Topology,
                &registration,
            )
            .unwrap();
        let held = relay
            .registration_state(&original.subject)
            .unwrap()
            .unwrap();
        assert_eq!(held.binding.status, RegistrationStatus::Unverified);
        let mut replacement = ResumeOwner::new(registration.clone());
        replacement.superseded.push(original.native.clone());
        assert_ne!(replacement.subject, original.subject);
        assert_eq!(replacement.native.subject, original.native.subject);
        assert_ne!(replacement.native.generation, original.native.generation);
        let replacement = Arc::new(replacement);
        relay = relay.with_registration_owner(Arc::new(ReissuedResumeOwner {
            original: original.clone(),
            replacement: replacement.clone(),
            url: bus.url.clone(),
            prefix: bus.prefix.clone(),
            pending: Mutex::new(true),
        }));
        assert!(
            relay
                .observe_scoped_codex_resume(&observed, &place)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            relay
                .registration_state(&original.subject)
                .unwrap()
                .unwrap(),
            held
        );
        let actual = relay
            .current_registration(&registration.name)
            .unwrap()
            .unwrap();
        assert_eq!(actual.binding.identity, replacement.subject);
        assert_eq!(actual.binding.native, replacement.native);
        assert_eq!(actual.metadata, registration);
        assert_eq!(
            relay
                .registration_for_queue(&registration.name)
                .unwrap()
                .unwrap()
                .binding,
            actual.binding
        );
        assert!(!relay.codex_wake_session_current(&observed).unwrap());
        assert!(
            !relay
                .retains_codex_resume_registration(&observed, "SWM")
                .unwrap()
        );
    }

    #[test]
    #[trace("FR-078-AC-9", "FR-1575-AC-4", "FR-1576-AC-4")]
    fn legacy_resume_is_not_owning_metadata_and_preserves_original_wake_and_mail_custody() {
        let mut bus = Bus::connect("codex-resume-m16-native-v1-refusal").unwrap();
        let mut relay = Relay::connect(&bus.url, Duration::from_secs(2))
            .unwrap()
            .with_prefix(bus.prefix.clone());
        let now = relay.relay_now_ms().unwrap();
        let (observed, seen, place) = resume_observation(now);
        let watcher = WorkBinding {
            pane: "w1:p1".parse().unwrap(),
            session: "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb".parse().unwrap(),
            address: "host:SWM:coord".into(),
            ..observed.clone()
        };
        let mut source = request();
        source.observed_at_ms = now;
        let lease = CodexWakeLease {
            id: "c".repeat(64),
            request: source,
            watcher,
            recipient: observed.clone(),
            scope_revision: 1,
            retained_tickets: vec!["SWM-1".into()],
            observed_at_ms: now,
            expires_at_ms: now + LEASE_MS,
        };
        let key = relay.codex_wake_lane_key(&observed.address).unwrap();
        let stored = StoredLease::new(lease.clone(), WakeRoute::Scoped);
        // Preexisting boundary bytes establish retained custody, not a
        // qualified registration or a positive wake-admission fixture.
        let _: () = redis::cmd("SET")
            .arg(&key)
            .arg(encode(&stored))
            .arg("PXAT")
            .arg(lease.expires_at_ms)
            .query(&mut relay.conn)
            .unwrap();
        let original_wake: Vec<u8> = relay.conn.get(&key).unwrap();
        let message = crate::Message {
            from: "synthetic-sender".parse().unwrap(),
            to: crate::Target::Agent(seen.name.clone()),
            text: "retained exact resume original".into(),
            sent_at_ms: now,
            forwarded: false,
            assignment: None,
        };
        let encoded = serde_json::to_vec(&message).unwrap();
        let entry = crate::receipts::InboxEntry::try_from(encoded.as_slice()).unwrap();
        relay
            .requeue_front(&seen.name, &[entry.clone(), entry])
            .unwrap();
        let popped = relay
            .pop_inbox_budget(
                &seen.name,
                std::num::NonZeroUsize::new(1).unwrap(),
                16 * 1024,
                crate::Claim::new(crate::Popper::Watcher),
            )
            .unwrap();
        let batch = popped.batch.unwrap();
        assert_eq!(popped.messages.len(), 1);
        assert_eq!(popped.messages[0], message);
        let original_queue: Vec<Vec<u8>> = relay
            .conn
            .lrange(relay.keys.inbox_key(&seen.name), 0, -1)
            .unwrap();
        let original_inflight: Vec<Vec<u8>> = relay
            .conn
            .lrange(relay.keys.inflight_key(&seen.name), 0, -1)
            .unwrap();
        // A legacy row is untrusted boundary data, never a positive writer fixture.
        let original_registry = encode(&seen);
        bus.plant(seen.name.as_str(), original_registry.as_bytes());
        assert!(
            relay
                .observe_scoped_codex_resume(&observed, &place)
                .unwrap()
                .is_none()
        );
        assert!(
            matches!(relay.register_codex_wake(&lease.request, &lease.watcher, &lease.recipient),
            Err(Error::Machine(rejection)) if rejection.code == crate::machine::RejectionCode::EvidenceUnknown)
        );
        let after_wake: Vec<u8> = relay.conn.get(&key).unwrap();
        let after_queue: Vec<Vec<u8>> = relay
            .conn
            .lrange(relay.keys.inbox_key(&seen.name), 0, -1)
            .unwrap();
        let after_inflight: Vec<Vec<u8>> = relay
            .conn
            .lrange(relay.keys.inflight_key(&seen.name), 0, -1)
            .unwrap();
        let after_registry: String = relay
            .conn
            .hget(relay.keys.agents_key(), seen.name.as_str())
            .unwrap();
        assert_eq!(after_wake, original_wake);
        assert_eq!(
            relay
                .codex_wake_record(&key)
                .unwrap()
                .unwrap()
                .view()
                .expires_at_ms,
            lease.expires_at_ms
        );
        assert_eq!(after_queue, original_queue);
        assert_eq!(after_inflight, original_inflight);
        assert_eq!(after_registry, original_registry);
        assert!(
            relay
                .batch_is_inflight(&seen.name, batch, crate::Popper::Watcher)
                .unwrap()
        );
        assert!(relay.registration_for_queue(&seen.name).unwrap().is_none());
        assert!(relay.agent(&seen.name).unwrap().is_none());
        assert!(matches!(
            relay.directory_available(&observed.machine),
            Err(crate::Error::Machine(rejection))
                if rejection.code == crate::machine::RejectionCode::EvidenceUnknown
        ));
        let legacy_publication_exists: bool = relay
            .conn
            .exists(relay.keys.directory_key(&observed.machine))
            .unwrap();
        assert!(!legacy_publication_exists);
    }

    #[test]
    #[trace("FR-078-AC-9", "FR-1576-AC-4")]
    fn resume_identity_mismatches_create_no_observation_or_publication() {
        let mut bus =
            Bus::connect(&format!("resume-identity-refusal-{}", uuid::Uuid::new_v4())).unwrap();
        let mut relay = local_connection(&bus).with_machine_policies(resume_policies());
        let (observed, mut seen, place) = resume_observation(relay.relay_now_ms().unwrap());
        seen.place = Some(place.clone());
        let owner = Arc::new(ResumeOwner::new(seen));
        relay = relay.with_registration_owner(owner.clone());
        let original = owner.live(&mut relay);
        let observations = owner.observations.lock().unwrap().len();
        let before = bus.keys();
        let mut foreign = observed.clone();
        foreign.session = "foreign-session".parse().unwrap();
        assert!(
            relay
                .observe_scoped_codex_resume(&foreign, &place)
                .unwrap()
                .is_none()
        );
        foreign = observed.clone();
        foreign.pane = "w1:p3".parse().unwrap();
        assert!(
            relay
                .observe_scoped_codex_resume(&foreign, &place)
                .unwrap()
                .is_none()
        );
        let mut unverified = place;
        unverified.herdr_ids = None;
        assert!(
            relay
                .observe_scoped_codex_resume(&observed, &unverified)
                .unwrap()
                .is_none()
        );
        assert!(
            !relay
                .retains_codex_resume_registration(&observed, "SWM")
                .unwrap()
        );
        assert_eq!(bus.keys(), before);
        assert_eq!(owner.observations.lock().unwrap().len(), observations);
        assert_eq!(
            relay.registration_state(&owner.subject).unwrap().unwrap(),
            original
        );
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

    #[trace("FR-078-AC-1", "FR-078-AC-4", "FR-1575-AC-2", "FR-1576-AC-2")]
    #[test]
    fn redis_commit_refuses_to_create_or_renew_a_lease_from_an_expired_observation() {
        let bus = Bus::connect(&format!("codex-wake-commit-age-{}", uuid::Uuid::new_v4())).unwrap();
        let mut relay = local_connection(&bus).with_machine_policies(resume_policies());
        let (observed, mut metadata, place) = resume_observation(relay.relay_now_ms().unwrap());
        let directory_source = resume_directory_source(&observed, &place);
        relay.install_directory_owner(directory_source.clone());
        metadata.place = Some(place);
        let owner = Arc::new(ResumeOwner::new(metadata.clone()));
        relay = relay.with_registration_owner(owner.clone());
        owner.live(&mut relay);
        let revision = relay
            .begin_directory_observation(&metadata.machine)
            .unwrap();
        assert!(
            relay
                .publish_directory(
                    &revision,
                    &directory_source.acquire(&revision).unwrap(),
                    std::slice::from_ref(&metadata)
                )
                .unwrap()
        );
        let cut = relay
            .codex_wake_machine_cut(&observed, &observed)
            .unwrap()
            .unwrap();
        let key = relay.codex_wake_lane_key(&observed.address).unwrap();
        let now = relay.relay_now_ms().unwrap();
        let mut request = request();
        request.observed_at_ms = now;
        let current = CodexWakeLease {
            id: "b".repeat(64),
            request,
            watcher: observed.clone(),
            recipient: observed,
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
                .watched_handoff(
                    &[key.clone(), relay.keys.machine_authority_key()],
                    |relay| relay.commit_codex_wake(&key, &record, None, None, &cut.fences),
                )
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
            Some(Some(current.clone()))
        );
        // Qualified current topology loss changes the actual owning cut;
        // the exact old proof cannot create or renew another wake lease.
        relay
            .normalize_registration_observation(RegistrationObservationKind::Topology, &metadata)
            .unwrap();
        let before: Vec<u8> = relay.conn.get(&key).unwrap();
        assert!(current.request.fresh(relay.relay_now_ms().unwrap()));
        assert!(!commit(&mut relay, &current));
        assert_eq!(relay.conn.get::<_, Vec<u8>>(&key).unwrap(), before);
    }

    #[test]
    #[trace("FR-078-AC-5", "FR-078-AC-8", "FR-1575-AC-2", "FR-1576-AC-2")]
    fn original_machine_clock_expiry_gates_wake_writes_without_a_state_mutation() {
        let bus = Bus::connect(&format!("codex-wake-cut-expiry-{}", uuid::Uuid::new_v4())).unwrap();
        let mut policies = resume_policies();
        let heartbeat = policies
            .registration
            .as_mut()
            .unwrap()
            .heartbeat
            .as_mut()
            .unwrap();
        // A qualified synthetic component policy, not deployment approval.
        heartbeat.identity.id = "P15-short-cut-fixture".into();
        heartbeat.approval.id = "P15-short-cut-fixture".into();
        heartbeat.duration_ms = 10_000;
        let mut relay = local_connection(&bus).with_machine_policies(policies);
        let (observed, mut metadata, place) = resume_observation(relay.relay_now_ms().unwrap());
        let directory_source = resume_directory_source(&observed, &place);
        relay.install_directory_owner(directory_source.clone());
        metadata.place = Some(place);
        let owner = Arc::new(ResumeOwner::new(metadata.clone()));
        relay = relay.with_registration_owner(owner.clone());
        let original = owner.live(&mut relay);
        let expires = original.binding.lease.as_ref().unwrap().ends_at_ms;
        let revision = relay
            .begin_directory_observation(&metadata.machine)
            .unwrap();
        assert!(
            relay
                .publish_directory(
                    &revision,
                    &directory_source.acquire(&revision).unwrap(),
                    std::slice::from_ref(&metadata)
                )
                .unwrap()
        );
        relay
            .put_program_doc(
                "SWM",
                None,
                &serde_json::json!({
                    "program":"SWM", "coordinator":observed.address,
                    "planner":"host:SWM:plan", "orchestrator":"host:SWM:plan",
                    "lanes":[{"address":observed.address}]
                }),
                &observed.address,
            )
            .unwrap();
        assert!(
            relay
                .renew_scoped_codex_wake("SWM", &observed.address, &observed)
                .unwrap()
        );
        let ready = relay
            .scoped_codex_wake_ready("SWM", &observed.address, &observed)
            .unwrap();
        let original_ready: Vec<u8> = relay.conn.get(&ready.key).unwrap();
        let cut = relay
            .codex_wake_machine_cut(&observed, &observed)
            .unwrap()
            .unwrap();
        let key = relay.codex_wake_lane_key(&observed.address).unwrap();
        let now = relay.relay_now_ms().unwrap();
        let mut source = request();
        source.observed_at_ms = now;
        let current = StoredLease::new(
            CodexWakeLease {
                id: "d".repeat(64),
                request: source,
                watcher: observed.clone(),
                recipient: observed.clone(),
                scope_revision: 1,
                retained_tickets: vec!["SWM-1".into()],
                observed_at_ms: now,
                expires_at_ms: now + LEASE_MS,
            },
            WakeRoute::Scoped,
        );
        let keys = [
            key.clone(),
            relay.keys.machine_authority_key(),
            ready.key.clone(),
        ];
        assert!(
            relay
                .watched_handoff(&keys, |relay| relay.commit_codex_wake(
                    &key,
                    &current,
                    Some(&ready),
                    None,
                    &cut.fences
                ))
                .unwrap()
        );
        let original_wake: Vec<u8> = relay.conn.get(&key).unwrap();
        // This local deadline bounds the test only. Eligibility comes solely
        // from the original owning lease and actual Redis TIME observations.
        let limit = std::time::Instant::now() + Duration::from_secs(15);
        while relay.relay_now_ms().unwrap() < expires {
            assert!(
                std::time::Instant::now() < limit,
                "Redis clock observation budget exceeded"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            relay.registration_state(&owner.subject).unwrap().unwrap(),
            original
        );
        assert!(
            current
                .v1()
                .unwrap()
                .request
                .fresh(relay.relay_now_ms().unwrap())
        );
        assert!(relay.relay_now_ms().unwrap() < current.view().expires_at_ms);
        assert!(relay.scoped_codex_wake_ready_now(&ready).unwrap());
        let mut replacement = current.v1().unwrap().clone();
        replacement.recipient.process_id += 1;
        let replacement = StoredLease::new(replacement, WakeRoute::Scoped);
        assert!(
            !relay
                .watched_handoff(&keys, |relay| relay.commit_codex_wake(
                    &key,
                    &replacement,
                    Some(&ready),
                    Some(&current),
                    &cut.fences
                ))
                .unwrap()
        );
        assert!(
            !relay
                .watched_handoff(&keys, |relay| relay.replace_codex_wake_record(
                    &key,
                    &ready,
                    &current,
                    &replacement,
                    &cut.fences
                ))
                .unwrap()
        );
        assert_eq!(relay.conn.get::<_, Vec<u8>>(&key).unwrap(), original_wake);
        assert_eq!(
            relay.conn.get::<_, Vec<u8>>(&ready.key).unwrap(),
            original_ready
        );
        assert_eq!(
            relay.registration_state(&owner.subject).unwrap().unwrap(),
            original
        );
    }
}
