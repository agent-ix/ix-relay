// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Agent-IX

//! Scoped wake transport for one accepted ix-build request, including its queue time.

use super::{
    AgentName, CodexWakeChildGuard, CodexWakeLease, Digest, LEASE_MS, LeaseView, PublicationFence,
    RecoveryCut, RecoveryMode, RecoveryOutcome, RecoveryRequest, Relay, Result, SOURCE_AGE_MS,
    ScopedWakeDelivery, ScopedWakeReady, Sha256, StoredLease, TERMINAL_STATES, WakeAssignment,
    WakeDelivery, WakeRoute, WorkBinding, encode,
};
use crate::store::keys::Keys;
use ix_trace_rs::implements;
use redis::Commands;
use serde::{Deserialize, Serialize};

/// Exact identity of the ix-build request store observed by the recovery service.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CodexWakeProvider {
    /// Host reported by ix-build.
    pub host: String,
    /// Stable identity reported by that host's request store.
    pub store_id: String,
}

/// A verified accepted nonterminal ix-build request for one exact case assignment.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CodexWakeRequestV2 {
    /// Registry wire version, 2.
    pub version: u8,
    /// Registered program.
    pub program: String,
    /// Exact program document revision.
    pub program_revision: u64,
    /// Full recipient and verified build-owner lane.
    pub lane: String,
    /// Current lane scope timestamp.
    pub scope_set_at_ms: i64,
    /// Exact assigned issue.
    pub ticket: String,
    /// Assignment generation retained for this issue.
    pub ticket_epoch_ms: i64,
    /// Opaque lifecycle case identity issued by Board.
    pub case_id: String,
    /// Raw accepted ix-build request identity.
    pub request_id: String,
    /// Exact producer host and request store.
    pub provider: CodexWakeProvider,
    /// Provider-observed enqueue timestamp.
    pub queued_at_ms: i64,
    /// Relay-clock time at which Board observed the nonterminal source.
    pub observed_at_ms: i64,
}

/// Actual recorded timestamp proving admission of the provider request.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CodexWakeAdmissionEvidence {
    /// An explicit admission read from provider history.
    AdmittedAt(i64),
    /// An explicit running transition when no admission timestamp is available.
    RunningAt(i64),
}

/// Both decision handles derived by Board after observing provider admission.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CodexWakeAdmission {
    /// Short Board job identity.
    pub job_id: String,
    /// Full Board attempt identity.
    pub attempt_sha256: String,
    /// Provider evidence used to prove admission of both handles.
    pub evidence: CodexWakeAdmissionEvidence,
}

/// A scoped native wake registration for one accepted request.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CodexWakeLeaseV2 {
    /// Opaque server-issued lease identity.
    pub id: String,
    /// Verified provider identity, assignment and latest nonterminal observation.
    pub request: CodexWakeRequestV2,
    /// Verified coordinator session managing the continuation.
    pub watcher: WorkBinding,
    /// Exact Codex generation eligible to receive the continuation.
    pub recipient: WorkBinding,
    /// Current scope revision verified by Relay.
    pub scope_revision: u64,
    /// Ordered ticket prefix belonging to the same or an earlier assignment epoch.
    pub retained_tickets: Vec<String>,
    /// Relay time of registration or renewal.
    pub observed_at_ms: i64,
    /// Relay-clock liveness limit.
    pub expires_at_ms: i64,
    /// Admission pair, absent until provider evidence proves admission.
    pub admission: Option<CodexWakeAdmission>,
    /// Exact request-stable delivery claim, unchanged by admission or rebinding.
    pub claim: String,
}

/// A current registration, preserving the protocol under which it was issued.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CodexWakeRegistration {
    /// An already registered v1 running attempt.
    V1(CodexWakeLease),
    /// A v2 request from explicit accepted provider evidence.
    V2(CodexWakeLeaseV2),
}

/// Provider evidence for the admission state at terminal transition.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CodexWakeTerminalAdmission {
    /// The provider proved cancellation or refusal before admission.
    NeverAdmitted,
    /// The provider proved admission and both derived decision handles.
    Admitted(CodexWakeAdmission),
}

/// Attributed terminal evidence joined to the original protected accepted Stop.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CodexWakeCompletionV2 {
    /// Raw request identity present in the protected Stop and producer history.
    pub request_id: String,
    /// Exact producer identity in both observations.
    pub provider: CodexWakeProvider,
    /// Relay-clock time of the terminal provider read.
    pub terminal_observed_at_ms: i64,
    /// Relay-clock time of the accepted Stop's nonterminal provider read.
    pub accepted_nonterminal_observed_at_ms: i64,
    /// Provider event-log cut from that accepted nonterminal snapshot.
    pub accepted_nonterminal_next_event_sequence: u64,
    /// Sequence of the exact same-request terminal transition in that provider log.
    pub terminal_event_sequence: u64,
    /// Provider-observed terminal transition.
    pub finished_at_ms: i64,
    /// Provider terminal outcome.
    pub terminal_state: String,
    /// Explicit provider admission evidence, including proven absence.
    pub admission: CodexWakeTerminalAdmission,
}

impl<'a> From<&'a CodexWakeRequestV2> for WakeAssignment<'a> {
    fn from(request: &'a CodexWakeRequestV2) -> Self {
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

fn opaque(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 1024
        && value == value.trim()
        && !value.chars().any(char::is_control)
}

impl CodexWakeRequestV2 {
    fn fresh(&self, now: i64) -> bool {
        self.version == 2
            && crate::program::is_program_name(&self.program)
            && self
                .ticket
                .parse::<crate::TicketId>()
                .is_ok_and(|ticket| ticket.as_str() == self.ticket)
            && opaque(&self.case_id)
            && opaque(&self.request_id)
            && opaque(&self.provider.host)
            && opaque(&self.provider.store_id)
            && (1..=self.scope_set_at_ms).contains(&self.ticket_epoch_ms)
            && self.scope_set_at_ms <= self.observed_at_ms
            && (self.ticket_epoch_ms..=self.observed_at_ms).contains(&self.queued_at_ms)
            && (0..=SOURCE_AGE_MS).contains(&now.saturating_sub(self.observed_at_ms))
    }

    fn same_request(&self, observed: &Self) -> bool {
        *self
            == Self {
                observed_at_ms: self.observed_at_ms,
                ..observed.clone()
            }
    }

    fn claim(&self, recipient: &WorkBinding) -> String {
        let subject = encode(&(
            "codex-wake-request-v2",
            &self.program,
            self.lane.to_lowercase(),
            &self.case_id,
            &self.ticket,
            self.ticket_epoch_ms,
            &recipient.session,
            &self.request_id,
        ));
        format!("{:x}", Sha256::digest(subject))
    }
}

impl CodexWakeAdmissionEvidence {
    fn time(&self) -> i64 {
        match self {
            Self::AdmittedAt(time) | Self::RunningAt(time) => *time,
        }
    }

    fn compatible(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::AdmittedAt(admitted), Self::RunningAt(running))
            | (Self::RunningAt(running), Self::AdmittedAt(admitted)) => admitted <= running,
            _ => self == other,
        }
    }
}

impl CodexWakeAdmission {
    fn matches(&self, request: &CodexWakeRequestV2, latest_ms: i64) -> bool {
        let digest = format!("{:x}", Sha256::digest(request.request_id.as_bytes()));
        self.attempt_sha256 == digest
            && self.job_id == digest[..16]
            && (request.queued_at_ms..=latest_ms).contains(&self.evidence.time())
    }

    fn compatible(&self, other: &Self) -> bool {
        self.job_id == other.job_id
            && self.attempt_sha256 == other.attempt_sha256
            && self.evidence.compatible(&other.evidence)
    }
}

impl CodexWakeLeaseV2 {
    pub(super) fn view(&self) -> LeaseView<'_> {
        LeaseView {
            id: &self.id,
            request: (&self.request).into(),
            watcher: &self.watcher,
            recipient: &self.recipient,
            scope_revision: self.scope_revision,
            retained_tickets: &self.retained_tickets,
            source_observed_at_ms: self.request.observed_at_ms,
            expires_at_ms: self.expires_at_ms,
        }
    }

    fn matches_completion(
        &self,
        recovery: &RecoveryRequest,
        completion: &CodexWakeCompletionV2,
        now: i64,
    ) -> bool {
        let request = &self.request;
        recovery.mode == RecoveryMode::Wake
            && request.program == recovery.program
            && request.program_revision == recovery.program_revision
            && request.lane == recovery.lane
            && request.scope_set_at_ms == recovery.scope_set_at_ms
            && request.ticket == recovery.ticket
            && request.request_id == completion.request_id
            && request.provider == completion.provider
            && request.queued_at_ms <= completion.accepted_nonterminal_observed_at_ms
            && request.queued_at_ms <= completion.finished_at_ms
            && completion.accepted_nonterminal_next_event_sequence > 0
            && completion.accepted_nonterminal_next_event_sequence
                <= completion.terminal_event_sequence
            && completion.accepted_nonterminal_observed_at_ms <= completion.terminal_observed_at_ms
            && completion.finished_at_ms <= completion.terminal_observed_at_ms
            && completion.terminal_observed_at_ms <= recovery.observed_at_ms
            && (0..=SOURCE_AGE_MS).contains(&now.saturating_sub(completion.terminal_observed_at_ms))
            && (0..LEASE_MS).contains(&now.saturating_sub(completion.finished_at_ms))
            && TERMINAL_STATES.contains(&completion.terminal_state.as_str())
            && match (&self.admission, &completion.admission) {
                (None, CodexWakeTerminalAdmission::NeverAdmitted) => {
                    matches!(completion.terminal_state.as_str(), "cancelled" | "refused")
                }
                (Some(bound), CodexWakeTerminalAdmission::Admitted(proven)) => {
                    (bound.evidence.time() <= completion.finished_at_ms)
                        && bound.compatible(proven)
                        && proven.matches(request, completion.finished_at_ms)
                }
                _ => false,
            }
    }
}

impl Relay {
    /// Read the currently authorized lane registration without granting delivery authority.
    ///
    /// # Errors
    /// Invalid lane or unavailable Relay state.
    pub fn read_current_codex_wake(&mut self, lane: &str) -> Result<Option<CodexWakeRegistration>> {
        Ok(self
            .read_codex_wake_record(lane, None)?
            .map(StoredLease::into_registration))
    }

    /// Read the current explicit request registration by its opaque lease ID.
    ///
    /// # Errors
    /// Invalid lane or unavailable Relay state.
    pub fn read_codex_wake_v2(&mut self, lane: &str, id: &str) -> Result<Option<CodexWakeLeaseV2>> {
        let record = self.read_codex_wake_record(lane, Some(id))?;
        Ok(match record {
            Some(StoredLease::V2 { scoped }) => Some(scoped),
            _ => None,
        })
    }

    /// Release the exact settled wait once its delivery claim is spent and the
    /// dedicated mailbox for that recipient is drained. Board must establish
    /// settlement of the original accepted Stop before calling.
    ///
    /// # Errors
    /// Invalid identities, unavailable Relay state, or an uncertain transaction response.
    #[implements("FR-078-AC-11")]
    pub fn release_settled_codex_wake(&mut self, expected: &CodexWakeRegistration) -> Result<bool> {
        let record = match expected {
            CodexWakeRegistration::V1(lease) => StoredLease::new(lease.clone(), WakeRoute::Scoped),
            CodexWakeRegistration::V2(lease) => StoredLease::V2 {
                scoped: lease.clone(),
            },
        };
        let lease = record.view();
        let request = &lease.request;
        let key = self.codex_wake_lane_key(request.lane)?;
        let mailbox = Keys::new(self.scoped_codex_wake_prefix(request.program)?);
        let target = AgentName::for_session(&lease.recipient.machine, &lease.recipient.session);
        let inbox = mailbox.inbox_key(&target);
        let inflight = mailbox.inflight_key(&target);
        let mut keys =
            self.codex_wake_watch_keys(&key, request.program, lease.watcher, lease.recipient);
        keys.extend([inbox.clone(), inflight.clone()]);
        self.watched_handoff(&keys, |relay| {
            if relay.codex_wake_record(&key)?.as_ref() != Some(&record) {
                return Ok(false);
            }
            let spent = relay.recovery_spent(request.lane)?;
            let settled = match expected {
                CodexWakeRegistration::V1(lease) => TERMINAL_STATES.iter().any(|state| {
                    lease
                        .claim(state)
                        .is_some_and(|claim| spent.contains(&claim))
                }),
                CodexWakeRegistration::V2(lease) => spent.contains(&lease.claim),
            };
            if !settled
                || relay.conn.llen::<_, usize>(&inbox)? != 0
                || relay.conn.llen::<_, usize>(&inflight)? != 0
            {
                return Ok(false);
            }
            let removed: Option<(u32,)> =
                redis::pipe().atomic().del(&key).query(&mut relay.conn)?;
            Ok(removed == Some((1,)))
        })
    }

    /// Register a verified accepted nonterminal request without replacing a live wait.
    /// An identical observation reads the original lease. Renewal is explicit.
    ///
    /// # Errors
    /// Invalid identities, unavailable Relay state, or an uncertain transaction response.
    #[implements("FR-078-AC-11")]
    pub fn register_codex_wake_v2(
        &mut self,
        request: &CodexWakeRequestV2,
        watcher: &WorkBinding,
        recipient: &WorkBinding,
    ) -> Result<Option<CodexWakeLeaseV2>> {
        if WakeRoute::configured()? != WakeRoute::Scoped
            || request.lane != recipient.address
            || !request.fresh(self.relay_now_ms()?)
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
            let now = relay.relay_now_ms()?;
            let claim = request.claim(recipient);
            let scope = relay.codex_wake_authority(&request.into(), watcher, recipient, &cut)?;
            let Some(scope) = scope.filter(|scope| scope.has_ticket_epochs) else {
                return Ok(None);
            };
            if !request.fresh(now) || !relay.scoped_codex_wake_ready_now(&ready)? {
                return Ok(None);
            }
            if let Some(prior) = relay.codex_wake_record(&key)?
                && prior.view().expires_at_ms > now
            {
                if let StoredLease::V2 { scoped } = prior
                    && scoped.request.same_request(request)
                    && scoped.watcher == *watcher
                    && scoped.recipient == *recipient
                    && scoped.scope_revision == scope.revision
                    && scoped.retained_tickets == scope.retained_tickets
                {
                    return Ok(relay
                        .confirm_codex_wake_cut(&cut, scoped.expires_at_ms)?
                        .then_some(scoped));
                }
                return Ok(None);
            }
            if relay.recovery_spent(&request.lane)?.contains(&claim) {
                return Ok(None);
            }
            let lease = CodexWakeLeaseV2 {
                id: format!(
                    "{:x}",
                    Sha256::digest(encode(&(request, watcher, recipient, now, &claim)))
                ),
                request: request.clone(),
                watcher: watcher.clone(),
                recipient: recipient.clone(),
                scope_revision: scope.revision,
                retained_tickets: scope.retained_tickets,
                observed_at_ms: now,
                expires_at_ms: now.saturating_add(LEASE_MS),
                admission: None,
                claim,
            };
            let record = StoredLease::V2 {
                scoped: lease.clone(),
            };
            Ok(relay
                .commit_codex_wake(&key, &record, Some(&ready), None, &cut.fences)?
                .then_some(lease))
        })
    }

    /// Bind both admission handles to the exact live accepted request. An
    /// equivalent later observation retains the original binding and expiry.
    ///
    /// # Errors
    /// Invalid identities, unavailable Relay state, or an uncertain transaction response.
    #[implements("FR-078-AC-12")]
    pub fn bind_codex_wake_admission_v2(
        &mut self,
        expected: &CodexWakeLeaseV2,
        admission: &CodexWakeAdmission,
    ) -> Result<Option<CodexWakeLeaseV2>> {
        self.change_codex_wake_v2(
            expected,
            &expected.recipient,
            None,
            |relay, key, ready, prior, now, fences| {
                if !admission.matches(&expected.request, now)
                    || expected
                        .admission
                        .as_ref()
                        .is_some_and(|bound| !bound.compatible(admission))
                {
                    return Ok(None);
                }
                let mut next = expected.clone();
                next.admission.get_or_insert_with(|| admission.clone());
                relay.replace_current_codex_wake_v2(key, ready, prior, next, fences)
            },
        )
    }

    /// Renew a live accepted request from a new verified nonterminal observation.
    /// This operation cannot create, bind, replace, or renew a spent registration.
    ///
    /// # Errors
    /// Invalid identities, unavailable Relay state, or an uncertain transaction response.
    #[implements("FR-078-AC-10")]
    pub fn renew_scoped_codex_wake_lease_v2(
        &mut self,
        expected: &CodexWakeLeaseV2,
        request: &CodexWakeRequestV2,
    ) -> Result<Option<CodexWakeLeaseV2>> {
        if request.observed_at_ms <= expected.request.observed_at_ms
            || !expected.request.same_request(request)
        {
            return Ok(None);
        }
        self.change_codex_wake_v2(
            expected,
            &expected.recipient,
            None,
            |relay, key, ready, prior, now, fences| {
                if !request.fresh(now)
                    || expected
                        .admission
                        .as_ref()
                        .is_some_and(|bound| bound.evidence.time() > request.observed_at_ms)
                {
                    return Ok(None);
                }
                let next = CodexWakeLeaseV2 {
                    request: request.clone(),
                    observed_at_ms: now,
                    expires_at_ms: now.saturating_add(LEASE_MS),
                    ..expected.clone()
                };
                let record = StoredLease::V2 {
                    scoped: next.clone(),
                };
                Ok(relay
                    .commit_codex_wake(key, &record, Some(ready), Some(prior), fences)?
                    .then_some(next))
            },
        )
    }

    /// Continue the exact registration into a verified same-thread replacement.
    /// The caller must prove the accepted Stop and fence the previous process.
    ///
    /// # Errors
    /// Invalid identities, unavailable Relay state, or an uncertain transaction response.
    #[implements("FR-078-AC-8")]
    pub fn rebind_scoped_codex_wake_v2(
        &mut self,
        expected: &CodexWakeLeaseV2,
        replacement: &WorkBinding,
    ) -> Result<Option<CodexWakeLeaseV2>> {
        self.rebind_scoped_codex_wake_v2_inner(expected, replacement, None)
    }

    /// Rebind the accepted request only if the declared parent's protected child
    /// and assignment evidence still matches Board's observation at commit.
    ///
    /// # Errors
    /// Invalid identities, unavailable Relay state, or an uncertain transaction response.
    #[implements("FR-078-AC-8", "FR-078-AC-14")]
    pub fn rebind_scoped_codex_wake_v2_guarded(
        &mut self,
        expected: &CodexWakeLeaseV2,
        replacement: &WorkBinding,
        guard: CodexWakeChildGuard<'_>,
    ) -> Result<Option<CodexWakeLeaseV2>> {
        self.rebind_scoped_codex_wake_v2_inner(expected, replacement, Some(guard))
    }

    fn rebind_scoped_codex_wake_v2_inner(
        &mut self,
        expected: &CodexWakeLeaseV2,
        replacement: &WorkBinding,
        guard: Option<CodexWakeChildGuard<'_>>,
    ) -> Result<Option<CodexWakeLeaseV2>> {
        if replacement.process_id == expected.recipient.process_id
            || *replacement
                != (WorkBinding {
                    process_id: replacement.process_id,
                    ..expected.recipient.clone()
                })
        {
            return Ok(None);
        }
        self.change_codex_wake_v2(
            expected,
            replacement,
            guard,
            |relay, key, ready, prior, _, fences| {
                let next = CodexWakeLeaseV2 {
                    recipient: replacement.clone(),
                    ..expected.clone()
                };
                relay.replace_current_codex_wake_v2(key, ready, prior, next, fences)
            },
        )
    }

    #[implements(
        "FR-078-AC-8",
        "FR-078-AC-10",
        "FR-078-AC-12",
        "FR-1575-AC-2",
        "FR-1576-AC-2"
    )]
    fn change_codex_wake_v2(
        &mut self,
        expected: &CodexWakeLeaseV2,
        recipient: &WorkBinding,
        guard: Option<CodexWakeChildGuard<'_>>,
        change: impl FnOnce(
            &mut Self,
            &str,
            &ScopedWakeReady,
            &StoredLease,
            i64,
            &[(String, PublicationFence)],
        ) -> Result<Option<CodexWakeLeaseV2>>,
    ) -> Result<Option<CodexWakeLeaseV2>> {
        if WakeRoute::configured()? != WakeRoute::Scoped {
            return Ok(None);
        }
        let request = &expected.request;
        let watcher = &expected.watcher;
        let key = self.codex_wake_lane_key(&request.lane)?;
        let ready = self.scoped_codex_wake_ready(&request.program, &request.lane, watcher)?;
        let Some(cut) = self.codex_wake_machine_cut(watcher, recipient)? else {
            return Ok(None);
        };
        let mut keys = self.codex_wake_watch_keys(&key, &request.program, watcher, recipient);
        keys.push(ready.key.clone());
        self.watched_child_wake(keys, &request.program, recipient, guard, None, |relay| {
            let Some(prior) = relay.codex_wake_record(&key)? else {
                return Ok(None);
            };
            let now = relay.relay_now_ms()?;
            if !matches!(&prior, StoredLease::V2 { scoped } if scoped == expected)
                || now >= expected.expires_at_ms
                || !relay.scoped_codex_wake_ready_now(&ready)?
                || !relay
                    .codex_wake_authority(&request.into(), watcher, recipient, &cut)?
                    .is_some_and(|scope| {
                        scope.has_ticket_epochs
                            && scope.revision == expected.scope_revision
                            && scope.retained_tickets == expected.retained_tickets
                    })
                || relay
                    .recovery_spent(&request.lane)?
                    .contains(&expected.claim)
            {
                return Ok(None);
            }
            change(relay, &key, &ready, &prior, now, &cut.fences)
        })
    }

    #[implements("FR-078-AC-8", "FR-078-AC-12", "FR-1575-AC-2", "FR-1576-AC-2")]
    fn replace_current_codex_wake_v2(
        &mut self,
        key: &str,
        ready: &ScopedWakeReady,
        prior: &StoredLease,
        next: CodexWakeLeaseV2,
        fences: &[(String, PublicationFence)],
    ) -> Result<Option<CodexWakeLeaseV2>> {
        let replacement = StoredLease::V2 {
            scoped: next.clone(),
        };
        Ok(self
            .replace_codex_wake_record(key, ready, prior, &replacement, fences)?
            .then_some(next))
    }

    /// Spend the request-stable claim and queue one continuation from the exact
    /// terminal request. Board must verify the original accepted Stop and the
    /// provider's nonterminal-to-terminal ordering before calling.
    ///
    /// # Errors
    /// Invalid identities, unavailable Relay state, or an uncertain transaction response.
    #[implements("FR-078-AC-13")]
    pub fn recover_codex_wake_v2(
        &mut self,
        recovery: &RecoveryRequest,
        expected: &CodexWakeLeaseV2,
        idle: bool,
        completion: &CodexWakeCompletionV2,
    ) -> Result<RecoveryOutcome> {
        self.recover_codex_wake_v2_inner(recovery, expected, idle, completion, None)
    }

    /// Claim the terminal request and enqueue only while Board's exact protected
    /// child and assignment evidence for the declared parent remains current.
    ///
    /// # Errors
    /// Invalid identities, unavailable Relay state, or an uncertain transaction response.
    #[implements("FR-078-AC-13", "FR-078-AC-14")]
    pub fn recover_codex_wake_v2_guarded(
        &mut self,
        recovery: &RecoveryRequest,
        expected: &CodexWakeLeaseV2,
        idle: bool,
        completion: &CodexWakeCompletionV2,
        guard: CodexWakeChildGuard<'_>,
    ) -> Result<RecoveryOutcome> {
        self.recover_codex_wake_v2_inner(recovery, expected, idle, completion, Some(guard))
    }

    fn recover_codex_wake_v2_inner(
        &mut self,
        recovery: &RecoveryRequest,
        expected: &CodexWakeLeaseV2,
        idle: bool,
        completion: &CodexWakeCompletionV2,
        guard: Option<CodexWakeChildGuard<'_>>,
    ) -> Result<RecoveryOutcome> {
        if WakeRoute::configured()? != WakeRoute::Scoped {
            return Ok(RecoveryOutcome::Refused);
        }
        let request = &expected.request;
        let watcher = &expected.watcher;
        let recipient = &expected.recipient;
        let key = self.codex_wake_lane_key(&request.lane)?;
        let ready = self.scoped_codex_wake_ready(&request.program, &request.lane, watcher)?;
        let Some(cut) = self.codex_wake_machine_cut(watcher, recipient)? else {
            return Ok(RecoveryOutcome::Refused);
        };
        let mut keys = self.codex_wake_watch_keys(&key, &request.program, watcher, recipient);
        keys.push(ready.key.clone());
        self.watched_child_wake(
            keys,
            &request.program,
            recipient,
            guard,
            RecoveryOutcome::Refused,
            |relay| {
                let Some(record) = relay.current_codex_wake(
                    &key,
                    &request.lane,
                    &expected.id,
                    WakeRoute::Scoped,
                    &cut,
                )?
                else {
                    return Ok(RecoveryOutcome::Refused);
                };
                if !matches!(&record, StoredLease::V2 { scoped } if scoped == expected)
                    || !relay.scoped_codex_wake_ready_now(&ready)?
                    || !expected.matches_completion(recovery, completion, relay.relay_now_ms()?)
                {
                    return Ok(RecoveryOutcome::Refused);
                }
                let recovery = RecoveryRequest {
                    claim: expected.claim.clone(),
                    ..recovery.clone()
                };
                let lease_record = encode(&record);
                let delivery = WakeDelivery {
                    deadline: expected
                        .expires_at_ms
                        .min(completion.finished_at_ms.saturating_add(LEASE_MS)),
                    scoped: Some(ScopedWakeDelivery {
                        ready: &ready,
                        lease_key: &key,
                        lease_id: &expected.id,
                        lease_record: &lease_record,
                        source_observed_at_ms: Some(completion.terminal_observed_at_ms),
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
            },
        )
    }
}
