// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Watcher/resolver adapters for the sole M15 authority.
use super::{PublicationFence, Relay, registration::directory_registration_change};
use crate::{
    Address, AgentName, Error, MachineName, Message, Registration, Result, Target, directory,
    directory_observation::{ObservationAttempt, ObservationRequest, ObservationResult},
    machine::{
        self, Actor, AuthorityEvidence, ClockPurpose, Deadline, EvidenceRef, IdentityRef,
        Rejection, RejectionCode,
    },
};
use ix_trace_rs::implements;
use redis::Commands;
use std::time::Duration;
/// Existing P13; activation also requires its approval binding.
pub const DIRECTORY_LEASE: Duration = Duration::from_secs(90);
/// Exact result of an authoritative M15 lookup.
#[derive(Debug)]
pub enum DirectoryRead {
    /// Required current evidence is unavailable.
    Unavailable,
    /// Complete current coverage proves no recipient.
    Absent,
    /// Complete coverage proves several owners.
    Ambiguous,
    /// Current selection and protected enqueue read set.
    Unique(Box<DirectoryRecipient>),
}
/// An M15 selection rechecked with M16 authority at enqueue.
#[derive(Debug)]
pub struct DirectoryRecipient {
    /// Exact owning native session metadata.
    pub registration: Registration,
    pub(super) machine: MachineName,
    pub(super) revision: u64,
    pub(super) fences: Vec<(String, PublicationFence)>,
    pub(super) observed_at_ms: i64,
    pub(super) expires_at_ms: i64,
    /// Explicit version-2 result and evidence.
    pub proof: directory::Resolved,
}
impl DirectoryRecipient {
    /// Generation of the owning publication.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }
}
fn unknown(reason: &'static str) -> Error {
    Rejection::new(RejectionCode::EvidenceUnknown, reason).into()
}

impl Relay {
    /// Read expected bindings only; this does not qualify a local source.
    pub fn directory_observation_policy(&self) -> Result<directory::Policy> {
        self.directory_policy()
    }
    /// Retain an attributable local watcher failure without manufacturing
    /// partial coverage or extending an earlier publication lease.
    #[implements("FR-1575-AC-1", "FR-1575-AC-2", "FR-1575-AC-4")]
    pub fn fail_directory_observation(
        &mut self,
        attempt: &ObservationAttempt,
        source: &IdentityRef,
    ) -> Result<()> {
        let policy = self.directory_policy()?;
        let request = ObservationRequest {
            attempt: attempt.clone(),
            source: source.clone(),
        };
        if let Some(original) = self.directory_original_source(&attempt.event)? {
            if original.request != request {
                return Err(Rejection::new(
                    RejectionCode::IdentityConflict,
                    "failed acquisition changed its original source scope",
                )
                .into());
            }
            let event = self
                .directory_original_event(&attempt.event)?
                .ok_or_else(|| unknown("failed acquisition original input is missing"))?;
            if !matches!(event.input, directory::Input::DirectoryRefreshFailed(_)) {
                return Err(Rejection::new(
                    RejectionCode::IdentityConflict,
                    "failed acquisition changed its original input kind",
                )
                .into());
            }
            self.apply_directory(&event, &evidence(&event), &policy)?
                .result?;
            return Ok(());
        }
        let observation = self
            .directory_owner
            .qualify(&request)
            .map_err(source_unknown)?;
        let ObservationResult::Failed { gap } = &observation.result else {
            return Err(unknown(
                "source did not report an actual failed acquisition",
            ));
        };
        let input = directory::Input::DirectoryRefreshFailed(directory::RefreshFailure {
            host: attempt.local.host.clone(),
            refresh: attempt
                .refresh
                .as_ref()
                .map(|refresh| refresh.identity.clone()),
            publication_generation: attempt.publication_generation,
            deadline: None,
            gap: gap.clone(),
        });
        let event = directory::Event {
            identity: attempt.event.clone(),
            actor: Actor::Watcher,
            actor_identity: attempt.local.watcher.clone(),
            subject: attempt.subject.clone(),
            expected_revision: attempt.expected_revision,
            model_revision: attempt.model_revision.clone(),
            input,
        };
        observation.validate_failure(&event, &policy)?;
        let mut source = evidence(&event);
        source.actor = Some(observation.authority.clone());
        source.observation = Some(observation);
        self.apply_directory(&event, &source, &policy)?.result?;
        self.maintain_directory(&attempt.local.host)
    }

    fn directory_observed_input(
        &mut self,
        record: &directory::Record,
        input: directory::Input,
        actor: Actor,
        original: &IdentityRef,
        policy: &directory::Policy,
    ) -> Result<()> {
        let owner = match actor {
            Actor::Clock => policy.clock.as_ref(),
            Actor::Resolver => policy.resolver.as_ref(),
            Actor::Watcher => policy.watcher.as_ref(),
            _ => None,
        }
        .ok_or_else(|| unknown("M15 producer authority unavailable"))?;
        let mut identity = machine::derived_identity(
            original,
            &format!(
                "M15/{:?}/{}/{}",
                input.kind(),
                record.subject.id,
                record.revision
            ),
        );
        identity.issuer = owner.id.clone();
        let event = directory::Event {
            identity,
            actor,
            actor_identity: owner.clone(),
            subject: record.subject.clone(),
            expected_revision: record.revision,
            model_revision: machine::SPEC_REVISION.into(),
            input,
        };
        self.apply_directory(&event, &evidence(&event), policy)?
            .result?;
        Ok(())
    }

    /// Consume original publication/refresh/caller clocks and wake admitted
    /// lookup originals from an actual committed watcher publication.
    #[implements("FR-1575-AC-1", "FR-1575-AC-2", "FR-1575-AC-4")]
    pub fn maintain_directory(&mut self, host: &MachineName) -> Result<()> {
        let policy = self.directory_policy()?;
        let (_, record) = self.directory_subject_record(host, &policy)?;
        if let Some(record) = record {
            let clock = self.machine_clock(&policy)?;
            if record.state == directory::State::Fresh
                && let Some(publication) = &record.publication
                && publication.deadline.ended_by.is_none()
                && publication.deadline.elapsed(&clock) == machine::Truth::True
            {
                self.directory_observed_input(
                    &record,
                    directory::Input::PublicationDeadlineElapsed(
                        publication.deadline.identity.clone(),
                    ),
                    Actor::Clock,
                    &publication.deadline.identity,
                    &policy,
                )?;
            } else if record.state == directory::State::RefreshRequested
                && let Some(refresh) = &record.refresh
                && refresh.deadline.elapsed(&clock) == machine::Truth::True
            {
                self.directory_observed_input(
                    &record,
                    directory::Input::DirectoryRefreshFailed(directory::RefreshFailure {
                        host: host.clone(),
                        refresh: Some(refresh.identity.clone()),
                        publication_generation: refresh.publication_generation,
                        deadline: Some(refresh.deadline.identity.clone()),
                        gap: machine::EvidenceGap {
                            cause: "original_refresh_deadline_elapsed".into(),
                            owner: "Relay resolver".into(),
                            subject: Some(record.subject.clone()),
                        },
                    }),
                    Actor::Resolver,
                    &refresh.deadline.identity,
                    &policy,
                )?;
            }
        }
        let (_, host_record) = self.directory_subject_record(host, &policy)?;
        for subject in self.active_directory_lookups(host)? {
            let Some(record) = self.directory_state(&subject)? else {
                return Err(unknown("active M15 lookup original unavailable"));
            };
            if record.state != directory::State::AwaitingRefresh {
                continue;
            }
            let clock = self.machine_clock(&policy)?;
            if let Some(deadline) = record
                .lookup
                .as_ref()
                .and_then(|lookup| lookup.deadline.as_ref())
                && deadline.elapsed(&clock) == machine::Truth::True
            {
                self.directory_observed_input(
                    &record,
                    directory::Input::LookupDeadlineElapsed(deadline.identity.clone()),
                    Actor::Resolver,
                    &deadline.identity,
                    &policy,
                )?;
            } else if let Some(refresh) = record
                .lookup
                .as_ref()
                .and_then(|lookup| lookup.refresh.as_ref())
                && let Some(original) = self.committed_directory_failure(refresh)?
            {
                self.directory_observed_input(
                    &record,
                    original.event.input.clone(),
                    Actor::Resolver,
                    &original.event.identity,
                    &policy,
                )?;
            } else if let Some(publication) = host_record
                .as_ref()
                .and_then(|record| record.publication.as_ref())
                && publication.deadline.ended_by.is_none()
                && publication.deadline.elapsed(&clock) == machine::Truth::False
            {
                self.directory_observed_input(
                    &record,
                    directory::Input::DirectoryPublished(Box::new(publication.clone())),
                    Actor::Resolver,
                    &publication.deadline.start_event,
                    &policy,
                )?;
            }
        }
        self.consume_directory_registration_signals(host, &policy)?;
        Ok(())
    }

    #[implements("FR-1575-AC-1", "FR-1575-AC-4")]
    fn consume_directory_registration_signals(
        &mut self,
        host: &MachineName,
        policy: &directory::Policy,
    ) -> Result<()> {
        let watcher = policy
            .watcher
            .as_ref()
            .ok_or_else(|| unknown("M15 registration signal watcher unavailable"))?;
        for signal in self.registration_directory_signals(host)? {
            let Some((change, binding)) = directory_registration_change(&signal) else {
                continue;
            };
            let (subject, record) = self.directory_subject_record(host, policy)?;
            let revision = record.as_ref().map_or(0, |record| record.revision);
            let current = self
                .registration_state(&binding.identity)?
                .map(|state| state.binding);
            let attempt = serde_json::to_string(&(host, revision, policy, current))
                .map_err(|_| unknown("registration signal attempt scope could not be encoded"))?;
            let mut identity = machine::derived_identity(&signal.identity, &attempt);
            identity.issuer = watcher.id.clone();
            let event = directory::Event {
                identity,
                actor: Actor::Watcher,
                actor_identity: watcher.clone(),
                subject,
                expected_revision: revision,
                model_revision: machine::SPEC_REVISION.into(),
                input: directory::Input::RegistrationChanged {
                    change,
                    binding: binding.clone(),
                },
            };
            let mut source = evidence(&event);
            source.references.push(EvidenceRef {
                identity: signal.identity.clone(),
                subject: binding.identity.clone(),
                revision: binding.revision,
                generation: Some(binding.native.clone()),
            });
            let committed = self.apply_directory_registration_signal(
                &event,
                &source,
                policy,
                host,
                &signal.identity,
            )?;
            if let Err(refusal) = committed.result
                && !matches!(
                    refusal.code,
                    RejectionCode::Blocked | RejectionCode::NoApplicableTransition
                )
            {
                return Err(refusal.into());
            }
        }
        Ok(())
    }

    /// Normalize complete local topology through M15 with exact M16 references.
    #[implements("FR-036-AC-9", "FR-1575-AC-1", "FR-1575-AC-4")]
    pub fn publish_directory(
        &mut self,
        attempt: &ObservationAttempt,
        source: &IdentityRef,
        registrations: &[Registration],
    ) -> Result<bool> {
        let machine = &attempt.local.host;
        let revision = attempt.generation;
        let policy = self.directory_policy()?;
        let watcher = policy
            .watcher
            .as_ref()
            .ok_or_else(|| unknown("watcher authority unavailable"))?;
        let (subject, current) = self.directory_subject_record(machine, &policy)?;
        let event_identity = attempt.event.clone();
        let request = ObservationRequest {
            attempt: attempt.clone(),
            source: source.clone(),
        };
        let original = self.directory_original_event(&event_identity)?;
        let observation = if original.is_some() {
            let retained = self
                .directory_original_source(&event_identity)?
                .ok_or_else(|| unknown("publication has no canonical owning source"))?;
            if retained.request != request {
                return Err(Rejection::new(
                    RejectionCode::IdentityConflict,
                    "publication changed its original source scope",
                )
                .into());
            }
            retained
        } else {
            if current.as_ref().map_or(0, |record| record.revision) != attempt.expected_revision {
                return Err(Rejection::new(
                    RejectionCode::StaleRevision,
                    "publication attempt owning revision changed",
                )
                .into());
            }
            self.directory_owner
                .qualify(&request)
                .map_err(source_unknown)?
        };
        if original.is_none() {
            if self.machine_policies.registration.is_none() {
                return Err(unknown("current M16 policy/readback binding unavailable"));
            }
            for queue in self.machine_host_queues(machine)? {
                if let Some(current) = self.current_registration(&queue)?
                    && !registrations.iter().any(|observed| {
                        observed.name == queue
                            && observed.full_address().as_ref() == Some(&current.binding.address)
                    })
                {
                    return Err(unknown(
                        "complete topology omits a current Live M16 generation",
                    ));
                }
            }
        }
        let mut bindings = Vec::new();
        for observed in registrations {
            let session = observed
                .session_id
                .as_ref()
                .ok_or_else(|| unknown("topology lacks genuine native session"))?;
            if observed.machine != *machine
                || observed.name != AgentName::for_session(machine, session)
                || observed.verified_place().is_none()
            {
                return Err(unknown("topology is not a genuine local session cut"));
            }
            let binding = if let Some(directory::Event {
                input: directory::Input::DirectoryPublished(candidate),
                ..
            }) = &original
            {
                candidate
                    .bindings
                    .iter()
                    .find(|binding| binding.queue == observed.name)
                    .cloned()
                    .ok_or_else(|| {
                        Rejection::new(
                            RejectionCode::IdentityConflict,
                            "original topology session changed",
                        )
                    })?
            } else {
                self.registration_for_queue(&observed.name)?
                    .ok_or_else(|| unknown("topology session has no qualified M16 generation"))?
                    .binding
            };
            if binding.address
                != observed
                    .full_address()
                    .ok_or_else(|| unknown("topology address unavailable"))?
                || binding.native.subject.id != session.as_str()
            {
                return Err(unknown("topology and M16 generation disagree"));
            }
            bindings.push(binding);
        }
        let event = if let Some(original) = original {
            let directory::Input::DirectoryPublished(candidate) = &original.input else {
                return Err(unknown("publication original has another kind"));
            };
            if candidate.host != *machine
                || candidate.generation != revision
                || candidate.bindings != bindings
            {
                return Err(Rejection::new(
                    RejectionCode::IdentityConflict,
                    "original publication changed payload",
                )
                .into());
            }
            original
        } else {
            let expected_revision = attempt.expected_revision;
            let next_revision = expected_revision
                .checked_add(1)
                .ok_or_else(|| unknown("publication revision exhausted"))?;
            let duration = policy
                .publication_lease
                .clone()
                .ok_or_else(|| unknown("approved P13 evidence unavailable"))?;
            let deadline = Deadline::try_start(
                identity(watcher, "deadline", format!("{machine}/{revision}/P13")),
                subject.clone(),
                None,
                ClockPurpose::Publication,
                event_identity.clone(),
                next_revision,
                duration,
                self.machine_clock(&policy)?,
            )?;
            directory::Event {
                identity: event_identity,
                actor: Actor::Watcher,
                actor_identity: watcher.clone(),
                subject: subject.clone(),
                expected_revision,
                model_revision: machine::SPEC_REVISION.into(),
                input: directory::Input::DirectoryPublished(Box::new(
                    directory::PublicationSnapshot {
                        host: machine.clone(),
                        generation: revision,
                        watcher: watcher.clone(),
                        coverage: directory::Coverage::Complete {
                            host: machine.clone(),
                            proof: observation.reference.clone(),
                        },
                        bindings,
                        deadline,
                    },
                )),
            }
        };
        observation.validate_publication(&event, &policy)?;
        let mut source = evidence(&event);
        source.actor = Some(observation.authority.clone());
        source.observation = Some(observation);
        let committed = self.apply_directory(&event, &source, &policy)?;
        let replay = committed.replay;
        let result = committed.result?;
        let written = result
            .effects
            .iter()
            .any(|effect| effect.kind == directory::EffectKind::WritePublication);
        if written && !replay {
            self.maintain_directory(machine)?;
        }
        Ok(written)
    }
    /// Incomplete socket topology cannot authorize an M15 publication.
    #[implements("FR-1575-AC-1", "FR-1575-AC-2")]
    pub fn publish_directory_if_absent(
        &mut self,
        _machine: &MachineName,
        _revision: u64,
        _registrations: &[Registration],
    ) -> Result<bool> {
        Err(unknown(
            "socket-only topology has no complete M15 publication evidence",
        ))
    }
}
fn identity(owner: &IdentityRef, kind: &str, name: String) -> IdentityRef {
    IdentityRef {
        kind: kind.into(),
        issuer: owner.id.clone(),
        id: name,
    }
}
impl Relay {
    /// Select an individual exact-address lookup using Redis owner readbacks.
    #[implements("FR-1575-AC-1", "FR-1575-AC-2", "FR-1575-AC-4")]
    pub fn directory_recipient(&mut self, address: &Address) -> Result<DirectoryRead> {
        let machine: MachineName = address.server().parse()?;
        let policy = self.directory_policy()?;
        let resolver = policy
            .resolver
            .as_ref()
            .ok_or_else(|| unknown("resolver authority unavailable"))?;
        let lookup = identity(
            resolver,
            "directory_lookup",
            uuid::Uuid::new_v4().to_string(),
        );
        let event_identity = machine::derived_identity(&lookup, "request");
        let deadline = if let Some(duration) = &policy.refresh {
            Some(Deadline::try_start(
                machine::derived_identity(&lookup, "caller-deadline"),
                lookup.clone(),
                None,
                ClockPurpose::Lookup,
                event_identity.clone(),
                1,
                duration.clone(),
                self.machine_clock(&policy)?,
            )?)
        } else {
            None
        };
        let event = directory::Event {
            identity: event_identity,
            actor: Actor::Resolver,
            actor_identity: resolver.clone(),
            subject: lookup.clone(),
            expected_revision: 0,
            model_revision: machine::SPEC_REVISION.into(),
            input: directory::Input::LookupRequested(directory::Lookup {
                identity: lookup,
                address: address.to_string(),
                host: machine,
                deadline,
                refresh: None,
            }),
        };
        let result = self
            .apply_directory(&event, &evidence(&event), &policy)?
            .result?;
        let Some(resolved) = result.next_state.resolved else {
            return Ok(DirectoryRead::Unavailable);
        };
        match resolved.status {
            directory::ResolutionStatus::Absent => Ok(DirectoryRead::Absent),
            directory::ResolutionStatus::Ambiguous => Ok(DirectoryRead::Ambiguous),
            directory::ResolutionStatus::Unavailable => Ok(DirectoryRead::Unavailable),
            directory::ResolutionStatus::Unique => {
                let Some(publication) = result.next_state.publication else {
                    return Ok(DirectoryRead::Unavailable);
                };
                Ok(self
                    .machine_recipient(&resolved, &publication)?
                    .map_or(DirectoryRead::Unavailable, |recipient| {
                        DirectoryRead::Unique(Box::new(recipient))
                    }))
            }
        }
    }
    /// Discover only entries M15 resolves uniquely at a current M16 cut.
    pub fn directory_entries(
        &mut self,
        machine: &MachineName,
    ) -> Result<Option<Vec<Registration>>> {
        let policy = self.directory_policy()?;
        let (_, record) = self.directory_subject_record(machine, &policy)?;
        let Some(publication) = record.and_then(|record| record.publication) else {
            return Ok(None);
        };
        let mut entries = Vec::new();
        for binding in publication.bindings {
            if let DirectoryRead::Unique(recipient) = self.directory_recipient(&binding.address)?
                && recipient.registration.name == binding.queue
            {
                entries.push(recipient.registration);
            }
        }
        Ok(Some(entries))
    }

    /// Reads the currently published M15 audience and confirms each binding at
    /// M16 without creating per-address lookup transitions. This is for replay
    /// paths that must discover their prior recipient set without writing.
    pub(super) fn published_directory_registrations(
        &mut self,
        machine: &MachineName,
    ) -> Result<Option<Vec<Registration>>> {
        if !self.directory_available(machine)? {
            return Ok(None);
        }
        let policy = self.directory_policy()?;
        let (_, record) = self.directory_subject_record(machine, &policy)?;
        let Some(publication) = record.and_then(|record| record.publication) else {
            return Ok(None);
        };
        let mut entries = Vec::new();
        for binding in publication.bindings {
            let Some(current) = self.current_registration(&binding.queue)? else {
                continue;
            };
            if current.binding == binding {
                entries.push(current.metadata);
            }
        }
        Ok(Some(entries))
    }

    /// Whether M15 retains its original unexpired publication authority.
    pub fn directory_available(&mut self, machine: &MachineName) -> Result<bool> {
        let policy = self.directory_policy()?;
        let (_, record) = self.directory_subject_record(machine, &policy)?;
        let Some(record) = record else {
            return Ok(false);
        };
        let Some(publication) = record.publication else {
            return Ok(false);
        };
        Ok(publication.deadline.ended_by.is_none()
            && publication.deadline.elapsed(&self.machine_clock(&policy)?) == machine::Truth::False)
    }
    /// Resolve one genuine session through M15, preserving ambiguity.
    pub fn directory_session(
        &mut self,
        machine: &MachineName,
        session: &crate::SessionId,
    ) -> Result<Option<Registration>> {
        let queue = AgentName::for_session(machine, session);
        let Some(current) = self.current_registration(&queue)? else {
            return Ok(None);
        };
        match self.directory_recipient(&current.binding.address)? {
            DirectoryRead::Unique(recipient) if recipient.registration.name == queue => {
                Ok(Some(recipient.registration))
            }
            _ => Ok(None),
        }
    }
}
fn evidence(event: &directory::Event) -> directory::Evidence {
    let reference = EvidenceRef {
        identity: identity(
            &event.actor_identity,
            "authority_observation",
            event.identity.id.clone(),
        ),
        subject: event.subject.clone(),
        revision: event.expected_revision,
        generation: None,
    };
    directory::Evidence {
        observation: None,
        refresh_failure: None,
        publication_owner: None,
        actor: Some(AuthorityEvidence {
            reference: reference.clone(),
            actor: event.actor_identity.clone(),
            role: event.actor,
            scope: event.subject.clone(),
        }),
        clock: None,
        observation_fence: None,
        registrations: directory::RegistrationCut::Unavailable {
            gap: machine::EvidenceGap {
                cause: "current_M16_cut_not_read".into(),
                owner: "M16".into(),
                subject: Some(event.subject.clone()),
            },
        },
        references: vec![reference],
    }
}
impl Relay {
    /// Admit an original host refresh with approved P14 and durable outbox.
    #[implements("FR-033-AC-5", "FR-1575-AC-1", "FR-1575-AC-4")]
    pub fn request_directory_refresh(&mut self, machine: &MachineName) -> Result<()> {
        let policy = self.directory_policy()?;
        let resolver = policy
            .resolver
            .as_ref()
            .ok_or_else(|| unknown("resolver authority unavailable"))?;
        let duration = policy
            .refresh
            .clone()
            .ok_or_else(|| unknown("approved P14 evidence unavailable"))?;
        let (subject, record) = self.directory_subject_record(machine, &policy)?;
        let expected_revision = record.as_ref().map_or(0, |record| record.revision);
        let event_identity = identity(
            resolver,
            "directory_refresh_request",
            uuid::Uuid::new_v4().to_string(),
        );
        let refresh_identity = machine::derived_identity(&event_identity, "refresh");
        let deadline = Deadline::try_start(
            machine::derived_identity(&refresh_identity, "deadline"),
            subject.clone(),
            None,
            ClockPurpose::Refresh,
            event_identity.clone(),
            expected_revision
                .checked_add(1)
                .ok_or_else(|| unknown("refresh revision exhausted"))?,
            duration,
            self.machine_clock(&policy)?,
        )?;
        let event = directory::Event {
            identity: event_identity,
            actor: Actor::Resolver,
            actor_identity: resolver.clone(),
            subject,
            expected_revision,
            model_revision: machine::SPEC_REVISION.into(),
            input: directory::Input::DirectoryRefreshRequested(directory::Refresh {
                identity: refresh_identity,
                host: machine.clone(),
                publication_generation: record
                    .and_then(|record| record.publication)
                    .map(|publication| publication.generation),
                deadline,
            }),
        };
        self.apply_directory(&event, &evidence(&event), &policy)?
            .result?;
        Ok(())
    }
    /// Read pending refresh/dirty work without clearing it before complete
    /// watcher publication acknowledges the exact original scheduling effect.
    #[implements("FR-033-AC-5", "FR-1575-AC-1", "FR-1575-AC-4")]
    pub fn take_directory_refresh(&mut self, machine: &MachineName) -> Result<bool> {
        self.maintain_directory(machine)?;
        let policy = self.directory_policy()?;
        let (_, record) = self.directory_subject_record(machine, &policy)?;
        let dirty_signal = self
            .registration_directory_signals(machine)?
            .iter()
            .any(|record| {
                matches!(&record.output, machine::Output::RegistrationEffect(effect)
                if effect.kind == crate::registration::EffectKind::MarkPublicationDirty)
            });
        Ok(dirty_signal || record.is_some_and(|record| record.dirty || record.refresh.is_some()))
    }
    /// Broadcast with the union of exact M15/M16 enqueue fences.
    #[implements("FR-081-AC-2")]
    pub fn send_directory_broadcast(&mut self, msg: &Message) -> Result<Vec<AgentName>> {
        self.send_directory_broadcast_with_validity(msg, Default::default())
    }
    /// Broadcast with ordinary validity measured by the Relay clock.
    #[implements("FR-081-AC-6", "FR-1575-AC-2")]
    pub fn send_directory_broadcast_with_validity(
        &mut self,
        msg: &Message,
        valid_for: crate::validity::ValidFor,
    ) -> Result<Vec<AgentName>> {
        Self::validate_external_message(msg)?;
        Self::validate_message(msg)?;
        if msg.to != Target::All {
            return Err(unknown("broadcast requires all target"));
        }
        let mut recipients = std::collections::BTreeSet::new();
        let mut fences = Vec::new();
        for host in self.machine_hosts()? {
            for registration in self.directory_entries(&host)?.unwrap_or_default() {
                let Some(address) = registration.full_address() else {
                    continue;
                };
                if address.to_string().eq_ignore_ascii_case(msg.from.as_str()) {
                    continue;
                }
                if let DirectoryRead::Unique(recipient) = self.directory_recipient(&address)? {
                    recipients.insert(recipient.registration.name);
                    fences.extend(recipient.fences);
                }
            }
        }
        let recipients: Vec<_> = recipients.into_iter().collect();
        if !self.enqueue_receipted_with_validity(msg, &recipients, &fences, None, valid_for)? {
            return Err(Error::DirectoryChanged);
        }
        Ok(recipients)
    }
    /// Enqueue only while exact owning cut and original leases hold.
    #[implements("FR-081-AC-2", "FR-1575-AC-2")]
    pub fn send_directory(
        &mut self,
        msg: &Message,
        recipient: &DirectoryRecipient,
    ) -> Result<Vec<AgentName>> {
        self.send_directory_with_validity(msg, recipient, Default::default())
    }
    /// Enqueue ordinary validity under the authoritative recipient cut.
    #[implements("FR-081-AC-6", "FR-1575-AC-2")]
    pub fn send_directory_with_validity(
        &mut self,
        msg: &Message,
        recipient: &DirectoryRecipient,
        valid_for: crate::validity::ValidFor,
    ) -> Result<Vec<AgentName>> {
        Self::validate_external_message(msg)?;
        Self::validate_message(msg)?;
        if msg.to != Target::Agent(recipient.registration.name.clone()) {
            return Err(unknown("message target differs from exact M15 selection"));
        }
        let mut stored = msg.clone();
        stored.to = Target::Agent(recipient.proof.address.to_string().parse()?);
        if !self.enqueue_receipted_with_validity(
            &stored,
            std::slice::from_ref(&recipient.registration.name),
            &recipient.fences,
            None,
            valid_for,
        )? {
            return Err(Error::DirectoryChanged);
        }
        Ok(vec![recipient.registration.name.clone()])
    }
}
impl Relay {
    fn directory_policy(&self) -> Result<directory::Policy> {
        self.machine_policies
            .directory
            .clone()
            .ok_or_else(|| unknown("qualified M15 policy binding unavailable"))
    }
    fn directory_subject_record(
        &mut self,
        machine: &MachineName,
        policy: &directory::Policy,
    ) -> Result<(IdentityRef, Option<directory::Record>)> {
        let watcher = policy
            .watcher
            .as_ref()
            .ok_or_else(|| unknown("owning watcher authority unavailable"))?;
        let subject = directory::publication_subject(machine, watcher);
        let record = self.directory_state(&subject)?;
        Ok((subject, record))
    }
    /// Return original bounds while all publication and M16 fields remain current.
    #[implements("FR-033-AC-5", "FR-033-AC-6", "FR-1575-AC-2")]
    pub fn directory_proof_times(
        &mut self,
        receipt: &DirectoryRecipient,
    ) -> Result<Option<(Registration, i64, i64)>> {
        let policy = self.directory_policy()?;
        let (_, record) = self.directory_subject_record(&receipt.machine, &policy)?;
        let Some(publication) = record.and_then(|record| record.publication) else {
            return Ok(None);
        };
        let Some(current) = self.machine_recipient(&receipt.proof, &publication)? else {
            return Ok(None);
        };
        if current.revision != receipt.revision || current.fences != receipt.fences {
            return Ok(None);
        }
        Ok(Some((
            current.registration,
            current.observed_at_ms,
            current.expires_at_ms,
        )))
    }
    /// Allocate the shared monotonic fence before querying local Herdr.
    #[implements("FR-1575-AC-1", "FR-1575-AC-4")]
    pub fn begin_directory_observation(
        &mut self,
        machine: &MachineName,
    ) -> Result<ObservationAttempt> {
        let policy = self.directory_policy()?;
        let local = self
            .directory_owner
            .local_binding()
            .map_err(source_unknown)?;
        if local.host != *machine
            || policy.watcher.as_ref() != Some(&local.watcher)
            || policy.topology_owner.as_ref() != Some(&local.topology_owner)
            || local.source_instance.validate().is_err()
        {
            return Err(unknown(
                "local watcher/source binding does not qualify the requested host",
            ));
        }
        let (subject, current) = self.directory_subject_record(machine, &policy)?;
        let generation: u64 = self
            .conn
            .incr(self.keys.directory_sequence_key(machine), 1)?;
        Ok(ObservationAttempt {
            event: identity(
                &local.watcher,
                "directory_observation",
                format!("{machine}/{generation}"),
            ),
            local,
            subject,
            generation,
            expected_revision: current.as_ref().map_or(0, |record| record.revision),
            model_revision: machine::SPEC_REVISION.into(),
            refresh: current.as_ref().and_then(|record| record.refresh.clone()),
            publication_generation: current
                .as_ref()
                .and_then(|record| record.publication.as_ref())
                .map(|publication| publication.generation),
        })
    }
}

fn source_unknown(gap: machine::EvidenceGap) -> Error {
    let mut rejection = Rejection::new(
        RejectionCode::EvidenceUnknown,
        "genuine owning observation unavailable",
    );
    rejection.gaps.push(gap);
    rejection.into()
}
