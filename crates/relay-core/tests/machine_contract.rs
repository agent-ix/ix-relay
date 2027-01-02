// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Independent M15 row and recovery contracts. All approval records are
//! synthetic; these tests do not qualify a production owner or platform.
#![expect(
    clippy::expect_used,
    reason = "fixture assertions fail the contract test"
)]

use ix_trace_rs::trace;
use relay_core::{
    Address, MachineName,
    directory::{
        self, Coverage, EffectKind as F, EmissionKind as O, Event, Evidence, Input, InputKind,
        Lookup, Policy, PublicationSnapshot, Record, Refresh, RefreshFailure, RegistrationCut,
        ResolutionStatus, State,
    },
    directory_observation::{
        DirectoryObservation, DomainReadback, LocalWatcherBinding, ObservationAttempt,
        ObservationRequest, ObservationResult, SourceAssociation, SourceDomain,
    },
    machine::{
        Actor, AuthorityEvidence, ClockEvidence, ClockPurpose, Deadline, DurationPolicy,
        EvidenceGap, EvidenceRef, GenerationRef, IdentityRef, RegistrationBindingRef,
        RegistrationStatus, RejectionCode, SPEC_REVISION,
    },
};

fn id(kind: &str, issuer: &str, value: &str) -> IdentityRef {
    IdentityRef {
        kind: kind.into(),
        issuer: issuer.into(),
        id: value.into(),
    }
}

fn owner(value: &str) -> IdentityRef {
    id("authority", "synthetic-root", value)
}
fn host() -> MachineName {
    "test-host".parse().expect("synthetic host")
}
fn address() -> Address {
    "test-host:factory:code".parse().expect("synthetic lane")
}
fn native(value: &str) -> GenerationRef {
    GenerationRef {
        subject: id("native_session", "native-owner", value),
        generation: id(
            "native_generation",
            "native-owner",
            &format!("{value}-generation"),
        ),
    }
}

fn policy() -> Policy {
    let duration = |name: &str, duration_ms| DurationPolicy {
        identity: id("duration", "policy-owner", name),
        approval: id("approval", "policy-owner", name),
        model_revision: SPEC_REVISION.into(),
        duration_ms,
    };
    Policy {
        model_revision: Some(SPEC_REVISION.into()),
        watcher: Some(owner("watcher-owner")),
        resolver: Some(owner("resolver-owner")),
        clock: Some(owner("relay-clock")),
        clock_domain: Some("synthetic-redis-time".into()),
        registration_authority: Some(owner("registration-owner")),
        topology_owner: Some(owner("topology-owner")),
        policy_owner: Some(owner("policy-owner")),
        publication_lease: Some(duration("publication", 1000)),
        refresh: Some(duration("refresh", 300)),
    }
}

fn clock(now_ms: i64) -> ClockEvidence {
    ClockEvidence {
        authority: owner("relay-clock"),
        domain: "synthetic-redis-time".into(),
        now_ms,
    }
}

fn deadline(
    subject: &IdentityRef,
    purpose: ClockPurpose,
    event: &IdentityRef,
    revision: u64,
    label: &str,
    started_ms: i64,
    duration: &DurationPolicy,
    generation: Option<GenerationRef>,
) -> Deadline {
    Deadline::try_start(
        id("deadline", "relay-owner", label),
        subject.clone(),
        generation,
        purpose,
        event.clone(),
        revision,
        duration.clone(),
        clock(started_ms),
    )
    .expect("valid synthetic original clock")
}

fn binding(label: &str, location: &Address) -> RegistrationBindingRef {
    let identity = id("registration", "registration-owner", label);
    let native = native(label);
    let lease_policy = DurationPolicy {
        identity: id("duration", "policy-owner", "registration"),
        approval: id("approval", "policy-owner", "registration"),
        model_revision: SPEC_REVISION.into(),
        duration_ms: 20_000,
    };
    RegistrationBindingRef {
        identity: identity.clone(),
        revision: 7,
        address: location.clone(),
        native: native.clone(),
        queue: format!("session/test/{label}")
            .parse()
            .expect("immutable session queue"),
        status: RegistrationStatus::Live,
        lease: Some(deadline(
            &identity,
            ClockPurpose::Registration,
            &id("event", "native-owner", &format!("{label}-heartbeat")),
            7,
            &format!("{label}-lease"),
            1000,
            &lease_policy,
            Some(native),
        )),
    }
}

fn pub_subject() -> IdentityRef {
    directory::publication_subject(&host(), &owner("watcher-owner"))
}

fn proof(subject: &IdentityRef, revision: u64, issuer: &str, label: &str) -> EvidenceRef {
    EvidenceRef {
        identity: id("evidence", issuer, label),
        subject: subject.clone(),
        revision,
        generation: None,
    }
}

fn snapshot(
    generation: u64,
    now_ms: i64,
    bindings: Vec<RegistrationBindingRef>,
) -> PublicationSnapshot {
    let subject = pub_subject();
    let policy = policy();
    PublicationSnapshot {
        host: host(),
        generation,
        watcher: policy.watcher.clone().expect("watcher"),
        coverage: Coverage::Complete {
            host: host(),
            proof: proof(
                &subject,
                generation,
                "topology-owner",
                &format!("topology-{generation}"),
            ),
        },
        bindings,
        deadline: deadline(
            &subject,
            ClockPurpose::Publication,
            &id(
                "event",
                "watcher-owner",
                &format!("publication-{generation}"),
            ),
            generation,
            &format!("publication-deadline-{generation}"),
            now_ms,
            policy.publication_lease.as_ref().expect("P13"),
            None,
        ),
    }
}

fn blank(state: State, subject: IdentityRef) -> Record {
    Record {
        subject,
        revision: 0,
        state,
        publication: None,
        refresh: None,
        lookup: None,
        dirty: false,
        resolved: None,
    }
}

fn event(record: &Record, actor: Actor, mut input: Input, label: &str) -> Event {
    let actor_identity = match actor {
        Actor::Watcher => owner("watcher-owner"),
        Actor::Resolver => owner("resolver-owner"),
        Actor::Clock => owner("relay-clock"),
        _ => owner("foreign-producer"),
    };
    let identity = id("event", &actor_identity.id, label);
    match &mut input {
        Input::DirectoryPublished(candidate)
            if actor == Actor::Watcher
                && record
                    .publication
                    .as_ref()
                    .is_none_or(|current| candidate.generation > current.generation) =>
        {
            candidate.deadline.start_event = identity.clone();
            candidate.deadline.start_revision = record.revision + 1;
        }
        Input::DirectoryRefreshRequested(refresh) => {
            refresh.deadline.start_event = identity.clone();
            refresh.deadline.start_revision = record.revision + 1;
        }
        Input::LookupRequested(lookup) if record.lookup.is_none() => {
            if let Some(deadline) = &mut lookup.deadline {
                deadline.start_event = identity.clone();
                deadline.start_revision = record.revision + 1;
            }
        }
        _ => {}
    }
    Event {
        identity,
        actor,
        actor_identity,
        subject: record.subject.clone(),
        expected_revision: record.revision,
        model_revision: SPEC_REVISION.into(),
        input,
    }
}

fn source(
    record: &Record,
    event: &Event,
    now_ms: i64,
    registrations: Vec<RegistrationBindingRef>,
    fence: Option<u64>,
) -> Evidence {
    let actor_proof = proof(
        &record.subject,
        record.revision,
        &event.actor_identity.id,
        "authenticated-producer",
    );
    let registration_proof = proof(
        &record.subject,
        record.revision,
        "registration-owner",
        "current-registration-cut",
    );
    let mut references = vec![actor_proof.clone(), registration_proof.clone()];
    let publication = match &event.input {
        Input::DirectoryPublished(candidate) => Some(candidate.as_ref()),
        _ => record.publication.as_ref(),
    };
    if let Some(PublicationSnapshot {
        coverage: Coverage::Complete { proof, .. },
        ..
    }) = publication
    {
        references.push(proof.clone());
    }
    let authority = AuthorityEvidence {
        reference: actor_proof.clone(),
        actor: event.actor_identity.clone(),
        role: event.actor,
        scope: record.subject.clone(),
    };
    let observation = if event.actor == Actor::Watcher {
        let (generation, reference, result) = match &event.input {
            Input::DirectoryPublished(candidate) => {
                let reference = self::proof(
                    &record.subject,
                    candidate.generation,
                    "topology-owner",
                    &format!("topology-{}", candidate.generation),
                );
                let domains = [SourceDomain::Herdr, SourceDomain::Native]
                    .into_iter()
                    .map(|domain| DomainReadback {
                        domain,
                        reference: self::proof(
                            &record.subject,
                            candidate.generation,
                            if domain == SourceDomain::Herdr {
                                "topology-owner"
                            } else {
                                "native-owner"
                            },
                            &format!("independent-{domain:?}-{}", candidate.generation),
                        ),
                    })
                    .collect();
                let associations = registrations
                    .iter()
                    .map(|binding| SourceAssociation {
                        domain: SourceDomain::Native,
                        session: binding.native.subject.id.parse().expect("source session"),
                        address: binding.address.clone(),
                        pane: None,
                    })
                    .collect();
                (
                    candidate.generation,
                    reference,
                    ObservationResult::Complete {
                        domains,
                        associations,
                    },
                )
            }
            Input::DirectoryRefreshFailed(failure) => {
                let generation = fence.unwrap_or(0) + 1;
                (
                    generation,
                    self::proof(
                        &record.subject,
                        generation,
                        "topology-owner",
                        &format!("failed-source-{}", event.identity.id),
                    ),
                    ObservationResult::Failed {
                        gap: failure.gap.clone(),
                    },
                )
            }
            _ => (
                0,
                actor_proof.clone(),
                ObservationResult::Complete {
                    domains: Vec::new(),
                    associations: Vec::new(),
                },
            ),
        };
        Some(DirectoryObservation {
            request: ObservationRequest {
                attempt: ObservationAttempt {
                    local: LocalWatcherBinding {
                        host: host(),
                        watcher: owner("watcher-owner"),
                        topology_owner: owner("topology-owner"),
                        source_instance: id(
                            "source_instance",
                            "independent-source",
                            "contract-source",
                        ),
                    },
                    subject: record.subject.clone(),
                    generation,
                    expected_revision: record.revision,
                    event: event.identity.clone(),
                    model_revision: SPEC_REVISION.into(),
                    refresh: record.refresh.clone(),
                    publication_generation: record
                        .publication
                        .as_ref()
                        .map(|publication| publication.generation),
                },
                source: reference.identity.clone(),
            },
            authority: authority.clone(),
            reference,
            result,
        })
    } else {
        None
    };
    Evidence {
        observation,
        refresh_failure: None,
        publication_owner: Some(Record {
            subject: pub_subject(),
            revision: record.revision,
            state: if record.refresh.is_some() {
                State::RefreshRequested
            } else if record.publication.is_some() {
                State::Expired
            } else {
                State::Unknown
            },
            publication: record.publication.clone(),
            refresh: record.refresh.clone(),
            lookup: None,
            dirty: false,
            resolved: None,
        }),
        actor: Some(authority),
        clock: Some(clock(now_ms)),
        observation_fence: fence,
        registrations: RegistrationCut::Complete {
            proof: registration_proof,
            bindings: registrations,
        },
        references,
    }
}

fn publish_initial() -> Record {
    let record = blank(State::Unknown, pub_subject());
    let binding = binding("session-one", &address());
    let candidate = snapshot(1, 1000, vec![binding.clone()]);
    let event = event(
        &record,
        Actor::Watcher,
        Input::DirectoryPublished(Box::new(candidate)),
        "initial-publication",
    );
    let evidence = source(&record, &event, 1000, vec![binding], Some(1));
    directory::transition(&record, &event, &evidence, &policy())
        .expect("genuine T01 fixture")
        .next_state
}

fn expired() -> Record {
    let record = publish_initial();
    let publication = record.publication.as_ref().expect("produced publication");
    let event = event(
        &record,
        Actor::Clock,
        Input::PublicationDeadlineElapsed(publication.deadline.identity.clone()),
        "initial-expiry",
    );
    let evidence = source(
        &record,
        &event,
        publication.deadline.ends_at_ms,
        publication.bindings.clone(),
        Some(1),
    );
    directory::transition(&record, &event, &evidence, &policy())
        .expect("exact T04 fixture")
        .next_state
}

fn refresh_for(record: &Record, label: &str, now_ms: i64) -> Refresh {
    let identity = id("refresh", "resolver-owner", label);
    Refresh {
        identity: identity.clone(),
        host: host(),
        publication_generation: record
            .publication
            .as_ref()
            .map(|publication| publication.generation),
        deadline: deadline(
            &pub_subject(),
            ClockPurpose::Refresh,
            &identity,
            record.revision + 1,
            &format!("{label}-deadline"),
            now_ms,
            policy().refresh.as_ref().expect("P14"),
            None,
        ),
    }
}

fn refreshing(had_publication: bool) -> Record {
    let record = if had_publication {
        expired()
    } else {
        blank(State::Unknown, pub_subject())
    };
    let refresh = refresh_for(&record, "original-refresh", 3000);
    let event = event(
        &record,
        Actor::Resolver,
        Input::DirectoryRefreshRequested(refresh),
        "refresh-admission",
    );
    let registrations = record
        .publication
        .as_ref()
        .map(|publication| publication.bindings.clone())
        .unwrap_or_default();
    let evidence = source(
        &record,
        &event,
        3000,
        registrations,
        record
            .publication
            .as_ref()
            .map(|publication| publication.generation),
    );
    directory::transition(&record, &event, &evidence, &policy())
        .expect("genuine T05 fixture")
        .next_state
}

fn lookup_for(subject: &IdentityRef, label: &str, deadline_ms: u64) -> Lookup {
    let mut duration = policy().refresh.expect("P14");
    duration.duration_ms = deadline_ms;
    Lookup {
        identity: subject.clone(),
        address: address().to_string(),
        host: host(),
        deadline: Some(deadline(
            subject,
            ClockPurpose::Lookup,
            &id("event", "resolver-owner", label),
            1,
            &format!("{label}-caller-deadline"),
            3000,
            &duration,
            None,
        )),
        refresh: None,
    }
}

fn lookup_started() -> Record {
    blank(
        State::LookupStarted,
        id("lookup", "resolver-owner", "lookup-one"),
    )
}

fn awaiting() -> Record {
    let record = lookup_started();
    let event = event(
        &record,
        Actor::Resolver,
        Input::LookupRequested(lookup_for(&record.subject, "lookup-one", 300)),
        "lookup-wait",
    );
    let evidence = source(&record, &event, 3000, Vec::new(), None);
    directory::transition(&record, &event, &evidence, &policy())
        .expect("genuine T16 fixture")
        .next_state
}

fn state_record(state: State) -> Record {
    match state {
        State::Unknown => blank(state, pub_subject()),
        State::Fresh => publish_initial(),
        State::Expired => expired(),
        State::RefreshRequested => refreshing(true),
        State::LookupStarted => lookup_started(),
        State::AwaitingRefresh => awaiting(),
        State::LookupAbsent | State::Unique | State::Ambiguous | State::Unavailable => {
            panic!("terminal fixture requires its independent result oracle")
        }
    }
}

#[derive(Clone, Copy)]
struct Oracle {
    row: u8,
    variant: &'static str,
    target: Option<State>,
    effects: &'static [F],
    emissions: &'static [O],
    resolution: Option<ResolutionStatus>,
    candidates: usize,
}

fn oracles() -> Vec<Oracle> {
    vec![
        Oracle {
            row: 1,
            variant: "publish_initial",
            target: Some(State::Fresh),
            effects: &[F::WritePublication, F::StartPublicationLease],
            emissions: &[],
            resolution: None,
            candidates: 0,
        },
        Oracle {
            row: 2,
            variant: "publish_replace",
            target: Some(State::Fresh),
            effects: &[F::WritePublication, F::StartPublicationLease],
            emissions: &[],
            resolution: None,
            candidates: 0,
        },
        Oracle {
            row: 3,
            variant: "publish_stale",
            target: None,
            effects: &[],
            emissions: &[],
            resolution: None,
            candidates: 0,
        },
        Oracle {
            row: 4,
            variant: "publication_expired",
            target: Some(State::Expired),
            effects: &[F::InvalidatePublication],
            emissions: &[],
            resolution: None,
            candidates: 0,
        },
        Oracle {
            row: 5,
            variant: "refresh_start",
            target: Some(State::RefreshRequested),
            effects: &[F::RequestRefresh, F::StartRefreshDeadline],
            emissions: &[O::DirectoryRefreshRequested],
            resolution: None,
            candidates: 0,
        },
        Oracle {
            row: 6,
            variant: "refresh_published",
            target: Some(State::Fresh),
            effects: &[
                F::WritePublication,
                F::StartPublicationLease,
                F::CompleteRefresh,
            ],
            emissions: &[],
            resolution: None,
            candidates: 0,
        },
        Oracle {
            row: 7,
            variant: "refresh_failed_previous",
            target: Some(State::Expired),
            effects: &[F::FinishRefresh],
            emissions: &[O::DirectoryRefreshFailed],
            resolution: None,
            candidates: 0,
        },
        Oracle {
            row: 7,
            variant: "refresh_failed_initial",
            target: Some(State::Unknown),
            effects: &[F::FinishRefresh],
            emissions: &[O::DirectoryRefreshFailed],
            resolution: None,
            candidates: 0,
        },
        Oracle {
            row: 8,
            variant: "refresh_join",
            target: None,
            effects: &[F::JoinRefresh],
            emissions: &[],
            resolution: None,
            candidates: 0,
        },
        Oracle {
            row: 9,
            variant: "refresh_failure_diagnostic",
            target: None,
            effects: &[],
            emissions: &[],
            resolution: None,
            candidates: 0,
        },
        Oracle {
            row: 10,
            variant: "publish_after_expiry",
            target: Some(State::Fresh),
            effects: &[F::WritePublication, F::StartPublicationLease],
            emissions: &[],
            resolution: None,
            candidates: 0,
        },
        Oracle {
            row: 11,
            variant: "registration_change",
            target: None,
            effects: &[F::MarkPublicationDirty],
            emissions: &[],
            resolution: None,
            candidates: 0,
        },
        Oracle {
            row: 12,
            variant: "lookup_unique",
            target: Some(State::Unique),
            effects: &[F::ReturnBinding],
            emissions: &[O::DirectoryResolved],
            resolution: Some(ResolutionStatus::Unique),
            candidates: 1,
        },
        Oracle {
            row: 13,
            variant: "lookup_absent",
            target: Some(State::LookupAbsent),
            effects: &[F::ReturnAbsent],
            emissions: &[O::DirectoryResolved],
            resolution: Some(ResolutionStatus::Absent),
            candidates: 0,
        },
        Oracle {
            row: 14,
            variant: "lookup_ambiguous",
            target: Some(State::Ambiguous),
            effects: &[F::ReturnAmbiguous],
            emissions: &[O::DirectoryResolved],
            resolution: Some(ResolutionStatus::Ambiguous),
            candidates: 2,
        },
        Oracle {
            row: 15,
            variant: "lookup_unverified",
            target: Some(State::Unavailable),
            effects: &[F::ReturnUnavailable],
            emissions: &[O::DirectoryResolved],
            resolution: Some(ResolutionStatus::Unavailable),
            candidates: 1,
        },
        Oracle {
            row: 16,
            variant: "lookup_refresh_start",
            target: Some(State::AwaitingRefresh),
            effects: &[F::RequestRefresh, F::StartRefreshDeadline],
            emissions: &[O::DirectoryRefreshRequested],
            resolution: None,
            candidates: 0,
        },
        Oracle {
            row: 16,
            variant: "lookup_refresh_join",
            target: Some(State::AwaitingRefresh),
            effects: &[F::JoinRefresh],
            emissions: &[],
            resolution: None,
            candidates: 0,
        },
        Oracle {
            row: 17,
            variant: "lookup_failed",
            target: Some(State::Unavailable),
            effects: &[F::ReturnUnavailable],
            emissions: &[O::DirectoryResolved],
            resolution: Some(ResolutionStatus::Unavailable),
            candidates: 0,
        },
        Oracle {
            row: 18,
            variant: "invalid_address",
            target: None,
            effects: &[F::RefuseInvalidAddress],
            emissions: &[],
            resolution: None,
            candidates: 0,
        },
    ]
}

fn failure(record: &Record, timeout: bool) -> RefreshFailure {
    RefreshFailure {
        host: host(),
        refresh: record
            .refresh
            .as_ref()
            .map(|refresh| refresh.identity.clone()),
        publication_generation: record
            .publication
            .as_ref()
            .map(|publication| publication.generation),
        deadline: timeout.then(|| {
            record
                .refresh
                .as_ref()
                .expect("original timed refresh")
                .deadline
                .identity
                .clone()
        }),
        gap: EvidenceGap {
            cause: if timeout {
                "refresh_deadline_elapsed"
            } else {
                "topology_read_failed"
            }
            .into(),
            owner: if timeout {
                "resolver-owner"
            } else {
                "watcher-owner"
            }
            .into(),
            subject: Some(record.subject.clone()),
        },
    }
}

fn fixture(
    oracle: Oracle,
    state: State,
    kind: InputKind,
    actor: Actor,
) -> (Record, Event, Evidence, Policy) {
    let mut record = state_record(state);
    let mut now = 3000;
    let mut registrations = vec![binding("session-one", &address())];
    let input = match oracle.row {
        1 | 2 | 6 | 10 => {
            let generation = record
                .publication
                .as_ref()
                .map_or(1, |publication| publication.generation + 1);
            Input::DirectoryPublished(Box::new(snapshot(generation, now, registrations.clone())))
        }
        3 => Input::DirectoryPublished(Box::new(
            record.publication.clone().expect("retained original"),
        )),
        4 => {
            let publication = record.publication.as_ref().expect("original publication");
            now = publication.deadline.ends_at_ms;
            Input::PublicationDeadlineElapsed(publication.deadline.identity.clone())
        }
        5 => Input::DirectoryRefreshRequested(refresh_for(&record, "row-five-refresh", now)),
        7 => {
            if oracle.variant == "refresh_failed_initial" {
                record = refreshing(false);
                registrations.clear();
            }
            let timeout = actor == Actor::Resolver;
            if timeout {
                now = record
                    .refresh
                    .as_ref()
                    .expect("refresh")
                    .deadline
                    .ends_at_ms;
            }
            Input::DirectoryRefreshFailed(failure(&record, timeout))
        }
        8 => {
            Input::DirectoryRefreshRequested(refresh_for(&record, "distinct-joining-request", now))
        }
        9 => {
            now = 1000;
            if actor == Actor::Resolver {
                record.refresh = Some(refresh_for(&record, "diagnostic-resolver-refresh", 500));
                Input::DirectoryRefreshFailed(failure(&record, true))
            } else {
                Input::DirectoryRefreshFailed(failure(&record, false))
            }
        }
        11 => {
            now = 1000;
            registrations[0].status = match kind {
                InputKind::RegistrationVerified => RegistrationStatus::Verified,
                InputKind::RegistrationExpired => RegistrationStatus::Stale,
                InputKind::RegistrationReplaced => RegistrationStatus::Replaced,
                InputKind::RegistrationRelinked => RegistrationStatus::Live,
                InputKind::RegistrationRetired => RegistrationStatus::Retired,
                InputKind::RegistrationPruned => RegistrationStatus::Pruned,
                _ => unreachable!("closed registration-change case"),
            };
            Input::RegistrationChanged {
                change: kind,
                binding: registrations[0].clone(),
            }
        }
        12..=15 => {
            match oracle.row {
                13 => registrations.clear(),
                14 => registrations.push(binding("session-two", &address())),
                15 => registrations[0].status = RegistrationStatus::Unverified,
                _ => {}
            }
            let current = snapshot(2, now, registrations.clone());
            if state == State::AwaitingRefresh {
                record
                    .lookup
                    .as_mut()
                    .expect("original lookup")
                    .deadline
                    .as_mut()
                    .expect("caller clock")
                    .ends_at_ms = 3300;
            }
            record.publication = Some(current.clone());
            if kind == InputKind::DirectoryPublished {
                if record.lookup.is_none() {
                    record.lookup = Some(lookup_for(
                        &record.subject,
                        "original-lookup-before-publication-fact",
                        300,
                    ));
                }
                Input::DirectoryPublished(Box::new(current))
            } else {
                Input::LookupRequested(
                    record
                        .lookup
                        .clone()
                        .unwrap_or_else(|| lookup_for(&record.subject, "result-lookup", 300)),
                )
            }
        }
        16 => {
            if oracle.variant == "lookup_refresh_join" {
                record.refresh = Some(refresh_for(&record, "existing-shared-refresh", now));
            }
            Input::LookupRequested(lookup_for(&record.subject, "bounded-lookup", 200))
        }
        17 => {
            registrations.clear();
            if kind == InputKind::LookupDeadlineElapsed {
                let deadline = record
                    .lookup
                    .as_ref()
                    .expect("original lookup")
                    .deadline
                    .as_ref()
                    .expect("caller clock");
                now = deadline.ends_at_ms;
                Input::LookupDeadlineElapsed(deadline.identity.clone())
            } else {
                now = record
                    .refresh
                    .as_ref()
                    .expect("shared refresh")
                    .deadline
                    .ends_at_ms;
                Input::DirectoryRefreshFailed(failure(&record, true))
            }
        }
        18 => {
            let mut lookup = lookup_for(&record.subject, "invalid-lookup", 200);
            lookup.address = "test-host:factory".into();
            Input::LookupRequested(lookup)
        }
        _ => unreachable!("closed independent row oracle"),
    };
    let event = event(
        &record,
        actor,
        input,
        &format!("oracle-{}-{state:?}-{kind:?}-{actor:?}", oracle.variant),
    );
    let fence = match &event.input {
        Input::DirectoryPublished(candidate) => Some(candidate.generation),
        _ => record
            .publication
            .as_ref()
            .map(|publication| publication.generation),
    };
    let evidence = source(&record, &event, now, registrations, fence);
    (record, event, evidence, policy())
}

fn assert_resolution(
    result: &directory::Transition,
    oracle: Oracle,
    record: &Record,
    event: &Event,
    evidence: &Evidence,
) {
    let Some(status) = oracle.resolution else {
        assert!(result.next_state.resolved.is_none());
        return;
    };
    let resolved = result
        .next_state
        .resolved
        .as_ref()
        .expect("selected return effect produces exact E134");
    assert_eq!(resolved.status, status);
    assert_eq!(resolved.cardinality, oracle.candidates);
    assert_eq!(resolved.address, address());
    assert_eq!(resolved.evidence, evidence.references);
    let lookup = match &event.input {
        Input::LookupRequested(lookup) => lookup,
        _ => record.lookup.as_ref().expect("retained original lookup"),
    };
    assert_eq!(resolved.lookup, lookup.identity);
    assert_eq!(
        resolved.binding.is_some(),
        status == ResolutionStatus::Unique
    );
    assert_eq!(resolved.candidates.len(), oracle.candidates);
    if (12..=15).contains(&oracle.row) {
        assert_eq!(
            resolved
                .publication
                .as_ref()
                .map(|publication| publication.generation),
            Some(2)
        );
        assert!(
            matches!(&resolved.coverage, Coverage::Complete { host: covered, proof }
            if covered == &host() && proof.revision == 2 && proof.subject == pub_subject())
        );
    } else {
        assert_eq!(resolved.publication.as_ref(), record.publication.as_ref());
    }
    let payload = serde_json::to_value(resolved).expect("E134 payload");
    let mut impossible = payload.clone();
    impossible["cardinality"] = serde_json::json!(resolved.candidates.len() + 1);
    assert!(serde_json::from_value::<directory::Resolved>(impossible).is_err());
    assert_eq!(
        payload.get("binding").is_some(),
        status == ResolutionStatus::Unique
    );
    assert_eq!(payload.get("reason").is_some(), resolved.reason.is_some());
    if let Some(publication) = &resolved.publication {
        assert_eq!(
            payload["publication"],
            serde_json::to_value(publication).expect("exact publication and lease")
        );
    } else {
        assert!(payload.get("publication").is_none());
    }
    if status == ResolutionStatus::Unique {
        assert_eq!(resolved.binding.as_ref(), resolved.candidates.first());
        assert_eq!(
            resolved
                .binding
                .as_ref()
                .expect("selected binding")
                .queue
                .as_str(),
            "session/test/session-one"
        );
    }
    if matches!(status, ResolutionStatus::Absent | ResolutionStatus::Unique) {
        assert!(resolved.reason.is_none());
    } else {
        assert!(
            resolved
                .reason
                .as_ref()
                .is_some_and(|reason| !reason.is_empty())
        );
    }
    assert_eq!(result.emitted_events.len(), 1);
    assert_eq!(result.emitted_events[0].resolved.as_ref(), Some(resolved));
    assert!(
        result
            .effects
            .iter()
            .all(|effect| effect.resolved.as_ref() == Some(resolved))
    );
}

#[test]
#[trace("FR-1575-AC-1", "FR-1575-AC-2", "FR-1575-AC-4")]
fn all_eighteen_source_rows_and_normalized_variants_match_independent_oracles() {
    let table = directory::operating_table().expect("closed pinned runtime table");
    let cases = oracles();
    assert_eq!(table.rows.len(), cases.len());
    for oracle in cases {
        let expected_source = format!("M15-T{:02}", oracle.row);
        let row = table
            .rows
            .iter()
            .find(|row| row.id == oracle.variant)
            .expect("independent normalized variant exists");
        assert_eq!(row.source, expected_source);
        for state in &row.from {
            for kind in &row.events {
                for actor in &row.actors {
                    let (record, event, evidence, policy) = fixture(oracle, *state, *kind, *actor);
                    if oracle.row == 18 {
                        let original = record.clone();
                        let refused = directory::transition(&record, &event, &evidence, &policy)
                            .expect_err("T18 refuses before writes or E134");
                        assert_eq!(refused.code, RejectionCode::InvalidInput);
                        assert_eq!(record, original);
                    } else {
                        let result = directory::transition(&record, &event, &evidence, &policy)
                            .unwrap_or_else(|error| {
                                panic!(
                                    "{expected_source}/{}/{state:?}/{kind:?}/{actor:?}: {error:?}",
                                    oracle.variant
                                )
                            });
                        assert_eq!(
                            result.next_state.state,
                            oracle.target.unwrap_or(*state),
                            "{expected_source}"
                        );
                        assert_eq!(
                            result
                                .effects
                                .iter()
                                .map(|effect| effect.kind)
                                .collect::<Vec<_>>(),
                            oracle.effects,
                            "{expected_source}"
                        );
                        assert_eq!(
                            result
                                .emitted_events
                                .iter()
                                .map(|event| event.kind)
                                .collect::<Vec<_>>(),
                            oracle.emissions,
                            "{expected_source}"
                        );
                        assert_eq!(
                            result.evidence, evidence.references,
                            "{expected_source} exact source refs"
                        );
                        assert_eq!(result.source, expected_source);
                        assert_eq!(result.row, oracle.variant);
                        assert_eq!(result.next_state.subject, record.subject);
                        for effect in &result.effects {
                            assert_eq!(effect.input, event.input);
                        }
                        for emitted in &result.emitted_events {
                            assert_eq!(emitted.causation, event.identity);
                            assert_eq!(emitted.input, event.input);
                        }
                        if oracle.row == 3 || oracle.row == 9 {
                            assert_eq!(result.next_state.publication, record.publication);
                            assert_eq!(result.next_state.refresh, record.refresh);
                        }
                        if oracle.row == 8 {
                            assert_eq!(result.next_state.refresh, record.refresh);
                        }
                        if oracle.row == 11 {
                            assert!(result.next_state.dirty);
                            assert_eq!(result.next_state.publication, record.publication);
                        }
                        assert_resolution(&result, oracle, &record, &event, &evidence);
                    }
                    let mut false_proof = evidence.clone();
                    false_proof.actor.as_mut().expect("actor proof").actor.id =
                        "foreign-producer".into();
                    assert_eq!(
                        directory::transition(&record, &event, &false_proof, &policy)
                            .expect_err("false actor must grant zero effects")
                            .code,
                        RejectionCode::Blocked,
                        "{expected_source}"
                    );
                    let mut unknown = evidence.clone();
                    unknown.actor = None;
                    assert_eq!(
                        directory::transition(&record, &event, &unknown, &policy)
                            .expect_err("unknown actor must grant zero effects")
                            .code,
                        RejectionCode::EvidenceUnknown,
                        "{expected_source}"
                    );
                }
            }
        }
    }
}

#[test]
#[trace("FR-1575-AC-2", "FR-1575-AC-4")]
fn publication_produces_one_original_lease_and_exact_expiry_consumes_only_that_lease() {
    let fresh = publish_initial();
    let original = fresh
        .publication
        .as_ref()
        .expect("T01 publication")
        .deadline
        .clone();
    assert_eq!(original.purpose, ClockPurpose::Publication);
    assert_eq!(
        original.start_event,
        id("event", "watcher-owner", "initial-publication")
    );
    assert_eq!(original.start_revision, fresh.revision);
    assert_eq!(original.started, clock(1000));
    assert_eq!(original.ends_at_ms, 2000);
    let recovered: Record =
        serde_json::from_str(&serde_json::to_string(&fresh).expect("typed persisted record"))
            .expect("restart original readback");
    let expired_input = event(
        &recovered,
        Actor::Clock,
        Input::PublicationDeadlineElapsed(original.identity.clone()),
        "exact-original-expiry",
    );
    let registrations = recovered
        .publication
        .as_ref()
        .expect("publication")
        .bindings
        .clone();
    let mut evidence = source(&recovered, &expired_input, 1999, registrations, Some(1));
    assert_eq!(
        directory::transition(&recovered, &expired_input, &evidence, &policy())
            .expect_err("one millisecond early")
            .code,
        RejectionCode::Blocked
    );
    evidence.clock.as_mut().expect("clock").now_ms = 2000;
    let expired = directory::transition(&recovered, &expired_input, &evidence, &policy())
        .expect("T04 exact original expiry");
    assert_eq!(expired.next_state.state, State::Expired);
    assert_eq!(
        expired
            .effects
            .iter()
            .map(|effect| effect.kind)
            .collect::<Vec<_>>(),
        [F::InvalidatePublication]
    );
    let retained = &expired
        .next_state
        .publication
        .as_ref()
        .expect("diagnostic original")
        .deadline;
    assert_eq!(retained.identity, original.identity);
    assert_eq!(retained.started, original.started);
    assert_eq!(retained.ends_at_ms, original.ends_at_ms);
    assert_eq!(retained.ended_by, Some(expired_input.identity.clone()));
    for wrong in ["authority", "domain", "missing"] {
        let mut unverified = evidence.clone();
        match wrong {
            "authority" => {
                unverified.clock.as_mut().expect("clock").authority = owner("foreign-clock")
            }
            "domain" => unverified.clock.as_mut().expect("clock").domain = "foreign-domain".into(),
            "missing" => unverified.clock = None,
            _ => unreachable!(),
        }
        assert_eq!(
            directory::transition(&recovered, &expired_input, &unverified, &policy())
                .expect_err("unverified original clock cannot expire")
                .code,
            RejectionCode::EvidenceUnknown
        );
    }
}

#[test]
#[trace("FR-1575-AC-2", "FR-1575-AC-4")]
fn duplicate_old_and_changed_publications_cannot_renew_or_resurrect_ownership() {
    for state in [State::Fresh, State::Expired, State::RefreshRequested] {
        let record = state_record(state);
        let original = record.publication.clone().expect("original publication");
        let duplicate = event(
            &record,
            Actor::Watcher,
            Input::DirectoryPublished(Box::new(original.clone())),
            "duplicate-different-event-id",
        );
        let evidence = source(
            &record,
            &duplicate,
            3000,
            original.bindings.clone(),
            Some(original.generation),
        );
        let kept = directory::transition(&record, &duplicate, &evidence, &policy())
            .expect("known duplicate T03");
        assert_eq!(kept.next_state.state, state);
        assert_eq!(kept.next_state.publication, Some(original.clone()));
        assert_eq!(kept.next_state.refresh, record.refresh);
        assert!(kept.effects.is_empty());
        assert!(kept.emitted_events.is_empty());
        let mut older = original.clone();
        older.generation = 0;
        let old_event = event(
            &record,
            Actor::Watcher,
            Input::DirectoryPublished(Box::new(older)),
            "known-older-event",
        );
        let ignored = directory::transition(&record, &old_event, &evidence, &policy())
            .expect("known older T03");
        assert_eq!(ignored.next_state.publication, record.publication);
        assert!(ignored.effects.is_empty());
        let mut changed = original;
        changed.bindings[0].native = native("different-native-generation");
        let changed_event = event(
            &record,
            Actor::Watcher,
            Input::DirectoryPublished(Box::new(changed)),
            "same-generation-changed-content",
        );
        assert_eq!(
            directory::transition(&record, &changed_event, &evidence, &policy())
                .expect_err("publication generation is immutable")
                .code,
            RejectionCode::IdentityConflict
        );
    }
    let record = publish_initial();
    let old_deadline = record
        .publication
        .as_ref()
        .expect("publication")
        .deadline
        .clone();
    let replacement = snapshot(2, 1500, vec![binding("session-two", &address())]);
    let input = event(
        &record,
        Actor::Watcher,
        Input::DirectoryPublished(Box::new(replacement.clone())),
        "replacement",
    );
    let evidence = source(&record, &input, 1500, replacement.bindings.clone(), Some(2));
    let replaced =
        directory::transition(&record, &input, &evidence, &policy()).expect("T02 replacement");
    assert_eq!(replaced.clock_changes[0].identity, old_deadline.identity);
    assert_eq!(replaced.clock_changes[0].ended_by, Some(input.identity));
    let late = event(
        &replaced.next_state,
        Actor::Clock,
        Input::PublicationDeadlineElapsed(old_deadline.identity),
        "superseded-expiry",
    );
    let proof = source(
        &replaced.next_state,
        &late,
        2500,
        replacement.bindings,
        Some(2),
    );
    assert_eq!(
        directory::transition(&replaced.next_state, &late, &proof, &policy())
            .expect_err("old expiry has no new publication authority")
            .code,
        RejectionCode::Blocked
    );
    let current = &replaced
        .next_state
        .publication
        .as_ref()
        .expect("current publication")
        .deadline;
    assert_eq!(current.identity, replacement.deadline.identity);
    assert_eq!(current.started, replacement.deadline.started);
    assert_eq!(current.ends_at_ms, replacement.deadline.ends_at_ms);
    assert_eq!(
        current.start_event,
        id("event", "watcher-owner", "replacement")
    );
}

#[test]
#[trace("FR-1575-AC-4")]
fn foreign_host_or_topology_issuer_never_grants_publication_authority() {
    let record = blank(State::Unknown, pub_subject());
    let oracle = oracles()
        .into_iter()
        .find(|oracle| oracle.row == 1)
        .expect("T01 oracle");
    for cause in [
        "foreign-host",
        "forged-coverage",
        "foreign-watcher",
        "missing-observation-fence",
        "missing-source",
        "unobserved-empty",
        "missing-native-domain",
        "foreign-source-instance",
        "foreign-source-issuer",
    ] {
        let (_, mut input, mut evidence, policy) = fixture(
            oracle,
            State::Unknown,
            InputKind::DirectoryPublished,
            Actor::Watcher,
        );
        match cause {
            "foreign-host" => {
                let Input::DirectoryPublished(candidate) = &mut input.input else {
                    panic!("publication input")
                };
                candidate.host = "foreign-host".parse().expect("host");
                candidate.bindings.clear();
                let Coverage::Complete { host, .. } = &mut candidate.coverage else {
                    panic!("complete proof")
                };
                *host = candidate.host.clone();
                evidence.registrations = RegistrationCut::Complete {
                    proof: proof(
                        &record.subject,
                        record.revision,
                        "registration-owner",
                        "empty-complete-cut",
                    ),
                    bindings: Vec::new(),
                };
            }
            "forged-coverage" => {
                let Input::DirectoryPublished(candidate) = &mut input.input else {
                    panic!("publication input")
                };
                let Coverage::Complete { proof, .. } = &mut candidate.coverage else {
                    panic!("complete proof")
                };
                proof.identity.issuer = "untrusted-topology".into();
            }
            "foreign-watcher" => {
                let Input::DirectoryPublished(candidate) = &mut input.input else {
                    panic!("publication input")
                };
                candidate.watcher = owner("other-watcher");
            }
            "missing-observation-fence" => evidence.observation_fence = None,
            "missing-source" => evidence.observation = None,
            "unobserved-empty" => {
                let ObservationResult::Complete { associations, .. } =
                    &mut evidence.observation.as_mut().expect("source").result
                else {
                    panic!("complete source")
                };
                associations.clear();
            }
            "missing-native-domain" => {
                let ObservationResult::Complete { domains, .. } =
                    &mut evidence.observation.as_mut().expect("source").result
                else {
                    panic!("complete source")
                };
                domains.retain(|domain| domain.domain != SourceDomain::Native);
            }
            "foreign-source-instance" => {
                evidence
                    .observation
                    .as_mut()
                    .expect("source")
                    .request
                    .attempt
                    .local
                    .watcher = owner("foreign-source")
            }
            "foreign-source-issuer" => {
                evidence
                    .observation
                    .as_mut()
                    .expect("source")
                    .reference
                    .identity
                    .issuer = "foreign-topology".into()
            }
            _ => unreachable!(),
        }
        let refusal = directory::transition(&record, &input, &evidence, &policy)
            .expect_err("foreign or missing source cannot publish");
        assert!(
            matches!(
                refusal.code,
                RejectionCode::Blocked | RejectionCode::EvidenceUnknown
            ),
            "{cause}: {refusal:?}"
        );
        assert!(record.publication.is_none());
    }
}

#[test]
#[trace("FR-1575-AC-1", "FR-1575-AC-2", "FR-1575-AC-4")]
fn original_t07_remains_sufficient_after_current_publication_clock_history_is_bounded() {
    let waiting = awaiting();
    let host_record = Record {
        subject: pub_subject(),
        revision: 1,
        state: State::RefreshRequested,
        publication: None,
        refresh: waiting.refresh.clone(),
        lookup: None,
        dirty: false,
        resolved: None,
    };
    let failed = failure(&host_record, false);
    let original = event(
        &host_record,
        Actor::Watcher,
        Input::DirectoryRefreshFailed(failed.clone()),
        "old-original-failure",
    );
    let ended = directory::transition(
        &host_record,
        &original,
        &source(&host_record, &original, 3010, Vec::new(), None),
        &policy(),
    )
    .expect("original T07");
    assert_eq!(ended.source, "M15-T07");
    let old_clock = host_record
        .refresh
        .as_ref()
        .expect("original refresh")
        .deadline
        .clone();
    assert_eq!(ended.clock_changes.len(), 1);
    let mut expected_clock = old_clock;
    expected_clock.ended_by = Some(original.identity.clone());
    assert_eq!(ended.clock_changes, [expected_clock]);
    let retained: directory::CommittedFailure = serde_json::from_str(
        &serde_json::to_string(&directory::CommittedFailure {
            event: original.clone(),
            transition: ended.clone(),
        })
        .expect("canonical original bytes"),
    )
    .expect("original restart readback");
    let mut current = ended.next_state;
    let mut ended_bytes = 0;
    for generation in 1..=2048 {
        let candidate = snapshot(generation, 3020, Vec::new());
        let input = event(
            &current,
            Actor::Watcher,
            Input::DirectoryPublished(Box::new(candidate)),
            &format!("cycle-{generation}"),
        );
        let next = directory::transition(
            &current,
            &input,
            &source(&current, &input, 3020, Vec::new(), Some(generation)),
            &policy(),
        )
        .expect("real M15 replacement cycle");
        ended_bytes += serde_json::to_vec(&next.clock_changes)
            .expect("ended original bytes")
            .len();
        current = next.next_state;
        assert!(
            serde_json::to_vec(&current)
                .expect("bounded current state")
                .len()
                < 8192
        );
    }
    assert!(
        ended_bytes > 1024 * 1024,
        "cycles cross the removed current-record history boundary"
    );
    let consume = event(
        &waiting,
        Actor::Resolver,
        Input::DirectoryRefreshFailed(failed),
        "late-original-consumer",
    );
    let mut evidence = source(&waiting, &consume, 3021, Vec::new(), None);
    evidence.refresh_failure = Some(Box::new(retained));
    let terminal = directory::transition(&waiting, &consume, &evidence, &policy())
        .expect("canonical old T07 still finishes exact original caller");
    assert_eq!(terminal.source, "M15-T17");
    assert_eq!(terminal.next_state.lookup, waiting.lookup);
    assert_eq!(terminal.next_state.state, State::Unavailable);
    assert!(terminal.clock_changes.is_empty());
    assert_eq!(
        directory::transition(&waiting, &consume, &evidence, &policy())
            .expect("same canonical reducer input"),
        terminal
    );
}

#[test]
#[trace("FR-1575-AC-2", "FR-1575-AC-4")]
fn refresh_joiners_keep_original_dispatch_clock_and_each_callers_bounded_deadline() {
    let original = refreshing(true);
    let shared = original.refresh.clone().expect("original admitted refresh");
    let incoming = refresh_for(&original, "joiner-with-different-id-and-time", 3100);
    assert_ne!(incoming.identity, shared.identity);
    assert_ne!(incoming.deadline.identity, shared.deadline.identity);
    let request = event(
        &original,
        Actor::Resolver,
        Input::DirectoryRefreshRequested(incoming),
        "host-joiner",
    );
    let evidence = source(
        &original,
        &request,
        3100,
        vec![binding("session-one", &address())],
        Some(1),
    );
    let joined = directory::transition(&original, &request, &evidence, &policy())
        .expect("T08 shares original refresh");
    assert_eq!(joined.next_state.refresh, Some(shared.clone()));
    assert_eq!(
        joined
            .effects
            .iter()
            .map(|effect| effect.kind)
            .collect::<Vec<_>>(),
        [F::JoinRefresh]
    );
    assert!(joined.emitted_events.is_empty());
    let mut lookups = Vec::new();
    for (label, duration) in [("caller-short", 100), ("caller-long", 250)] {
        let mut record = blank(State::LookupStarted, id("lookup", "resolver-owner", label));
        record.publication = original.publication.clone();
        record.refresh = Some(shared.clone());
        let lookup = lookup_for(&record.subject, label, duration);
        let own_clock = lookup.deadline.clone();
        let request = event(
            &record,
            Actor::Resolver,
            Input::LookupRequested(lookup),
            label,
        );
        let proof = source(
            &record,
            &request,
            3000,
            vec![binding("session-one", &address())],
            Some(1),
        );
        let joined = directory::transition(&record, &request, &proof, &policy())
            .expect("T16 joins existing host scope");
        assert_eq!(
            joined
                .effects
                .iter()
                .map(|effect| effect.kind)
                .collect::<Vec<_>>(),
            [F::JoinRefresh]
        );
        assert!(joined.emitted_events.is_empty());
        assert_eq!(
            joined.next_state.lookup.as_ref().expect("caller").deadline,
            own_clock
        );
        assert_eq!(
            joined.next_state.lookup.as_ref().expect("caller").refresh,
            Some(shared.identity.clone())
        );
        assert_eq!(joined.next_state.refresh, Some(shared.clone()));
        lookups.push(joined.next_state);
    }
    let short = &lookups[0];
    let long = &lookups[1];
    let short_clock = short
        .lookup
        .as_ref()
        .expect("short lookup")
        .deadline
        .as_ref()
        .expect("short clock");
    let foreign_expiry = event(
        long,
        Actor::Resolver,
        Input::LookupDeadlineElapsed(short_clock.identity.clone()),
        "wrong-caller-timeout",
    );
    let proof = source(
        long,
        &foreign_expiry,
        short_clock.ends_at_ms,
        Vec::new(),
        Some(1),
    );
    assert_eq!(
        directory::transition(long, &foreign_expiry, &proof, &policy())
            .expect_err("another caller cannot close this lookup")
            .code,
        RejectionCode::Blocked
    );
    let own_expiry = event(
        short,
        Actor::Resolver,
        Input::LookupDeadlineElapsed(short_clock.identity.clone()),
        "own-caller-timeout",
    );
    let proof = source(
        short,
        &own_expiry,
        short_clock.ends_at_ms,
        Vec::new(),
        Some(1),
    );
    let terminal = directory::transition(short, &own_expiry, &proof, &policy())
        .expect("only short caller ends");
    assert_eq!(terminal.next_state.state, State::Unavailable);
    assert_eq!(
        terminal.next_state.resolved.as_ref().expect("E134").lookup,
        short.subject
    );
    assert_eq!(long.state, State::AwaitingRefresh);
    assert_eq!(long.refresh, Some(shared));
}

#[test]
#[trace("FR-1575-AC-2", "FR-1575-AC-4")]
fn refresh_requires_actual_approved_policy_and_exact_unelapsed_caller_budget() {
    let record = lookup_started();
    let lookup = lookup_for(&record.subject, "bounded", 200);
    let input = event(
        &record,
        Actor::Resolver,
        Input::LookupRequested(lookup),
        "bounded-admission",
    );
    let evidence = source(&record, &input, 3000, Vec::new(), None);
    let mut missing = policy();
    missing.refresh = None;
    assert_eq!(
        directory::transition(&record, &input, &evidence, &missing)
            .expect_err("D047 has no guessed cap")
            .code,
        RejectionCode::EvidenceUnknown
    );
    let mut expired = evidence.clone();
    expired.clock.as_mut().expect("clock").now_ms = 3200;
    assert_eq!(
        directory::transition(&record, &input, &expired, &policy())
            .expect_err("caller deadline exhausted")
            .code,
        RejectionCode::Blocked
    );
    let mut over_cap = input.clone();
    let Input::LookupRequested(lookup) = &mut over_cap.input else {
        panic!("lookup")
    };
    let deadline = lookup.deadline.as_mut().expect("deadline");
    deadline.policy.duration_ms = 301;
    deadline.ends_at_ms = 3301;
    assert_eq!(
        directory::transition(&record, &over_cap, &evidence, &policy())
            .expect_err("caller cannot enlarge approved refresh cap")
            .code,
        RejectionCode::Blocked
    );
    let mut forged = policy();
    forged.refresh.as_mut().expect("policy").approval.issuer = "caller".into();
    let mut matching_forgery = input.clone();
    let Input::LookupRequested(lookup) = &mut matching_forgery.input else {
        panic!("lookup")
    };
    lookup
        .deadline
        .as_mut()
        .expect("deadline")
        .policy
        .approval
        .issuer = "caller".into();
    assert_eq!(
        directory::transition(&record, &matching_forgery, &evidence, &forged)
            .expect_err("equal unapproved policy values are not approval")
            .code,
        RejectionCode::EvidenceUnknown
    );
}

#[test]
#[trace("FR-1575-AC-2", "FR-1575-AC-4")]
fn wrong_or_premature_resolver_timeout_cannot_finish_refresh_or_lookup() {
    for record in [refreshing(true), awaiting()] {
        let exact = failure(&record, true);
        let timeout = event(
            &record,
            Actor::Resolver,
            Input::DirectoryRefreshFailed(exact.clone()),
            "resolver-timeout",
        );
        let proof = source(
            &record,
            &timeout,
            3100,
            Vec::new(),
            record
                .publication
                .as_ref()
                .map(|publication| publication.generation),
        );
        assert_eq!(
            directory::transition(&record, &timeout, &proof, &policy())
                .expect_err("resolver timeout must actually elapse")
                .code,
            RejectionCode::Blocked
        );
        let mut wrong = exact;
        wrong.deadline = Some(id("deadline", "resolver-owner", "unrelated-original-clock"));
        let wrong_input = event(
            &record,
            Actor::Resolver,
            Input::DirectoryRefreshFailed(wrong),
            "wrong-resolver-timeout",
        );
        let proof = source(
            &record,
            &wrong_input,
            4000,
            Vec::new(),
            record
                .publication
                .as_ref()
                .map(|publication| publication.generation),
        );
        assert_eq!(
            directory::transition(&record, &wrong_input, &proof, &policy())
                .expect_err("wrong timeout instance has no authority")
                .code,
            RejectionCode::Blocked
        );
        let mut foreign = failure(&record, false);
        foreign.refresh = Some(id("refresh", "resolver-owner", "another-refresh"));
        let foreign_input = event(
            &record,
            Actor::Resolver,
            Input::DirectoryRefreshFailed(foreign),
            "another-refresh-failure",
        );
        assert_eq!(
            directory::transition(&record, &foreign_input, &proof, &policy())
                .expect_err("different refresh cannot finish current one")
                .code,
            RejectionCode::Blocked
        );
    }
}

#[test]
#[trace("FR-1575-AC-1", "FR-1575-AC-2", "FR-1575-AC-4")]
fn resolver_consumes_only_the_exact_committed_watcher_failure_for_its_original_caller() {
    let waiting = awaiting();
    let host_record = Record {
        subject: pub_subject(),
        revision: 1,
        state: State::RefreshRequested,
        publication: None,
        refresh: waiting.refresh.clone(),
        lookup: None,
        dirty: false,
        resolved: None,
    };
    let failed = failure(&host_record, false);
    let watcher = event(
        &host_record,
        Actor::Watcher,
        Input::DirectoryRefreshFailed(failed.clone()),
        "watcher-failed",
    );
    let committed = directory::transition(
        &host_record,
        &watcher,
        &source(&host_record, &watcher, 3010, Vec::new(), None),
        &policy(),
    )
    .expect("actual pure T07 producer");
    let resolver = event(
        &waiting,
        Actor::Resolver,
        Input::DirectoryRefreshFailed(failed),
        "consume-watcher-failure",
    );
    let mut evidence = source(&waiting, &resolver, 3011, Vec::new(), None);
    evidence.refresh_failure = Some(Box::new(directory::CommittedFailure {
        event: watcher,
        transition: committed,
    }));
    let terminal = directory::transition(&waiting, &resolver, &evidence, &policy())
        .expect("exact T17 consumer");
    assert_eq!(terminal.source, "M15-T17");
    assert_eq!(terminal.next_state.state, State::Unavailable);
    assert_eq!(terminal.next_state.lookup, waiting.lookup);
    for corruption in 0..8 {
        let mut evidence = evidence.clone();
        let mut input = resolver.clone();
        match corruption {
            0 => evidence.refresh_failure = None,
            1 => {
                evidence
                    .refresh_failure
                    .as_mut()
                    .expect("original")
                    .event
                    .identity
                    .issuer = "foreign".into()
            }
            2 => {
                evidence
                    .refresh_failure
                    .as_mut()
                    .expect("original")
                    .transition
                    .emitted_events[0]
                    .causation = id("event", "watcher-owner", "other")
            }
            3 => {
                evidence
                    .refresh_failure
                    .as_mut()
                    .expect("original")
                    .transition
                    .clock_changes[0]
                    .ended_by = None
            }
            4 => {
                let Input::DirectoryRefreshFailed(failure) = &mut input.input else {
                    panic!("failure")
                };
                failure.host = "other-host".parse().expect("host");
            }
            5 => {
                let Input::DirectoryRefreshFailed(failure) = &mut input.input else {
                    panic!("failure")
                };
                failure.refresh = Some(id("refresh", "resolver-owner", "other"));
            }
            6 => {
                let Input::DirectoryRefreshFailed(failure) = &mut input.input else {
                    panic!("failure")
                };
                failure.publication_generation = Some(999);
            }
            7 => {
                let Input::DirectoryRefreshFailed(failure) = &mut input.input else {
                    panic!("failure")
                };
                failure.gap.cause = "changed-payload".into();
            }
            _ => unreachable!(),
        }
        assert!(
            directory::transition(&waiting, &input, &evidence, &policy()).is_err(),
            "corrupt original {corruption} cannot finish a caller"
        );
    }
    let late = event(
        &terminal.next_state,
        Actor::Resolver,
        resolver.input.clone(),
        "late-duplicate",
    );
    assert!(
        directory::transition(
            &terminal.next_state,
            &late,
            &source(&terminal.next_state, &late, 3012, Vec::new(), None),
            &policy()
        )
        .is_err()
    );
}

#[test]
#[trace("FR-1575-AC-2", "FR-036-AC-9")]
fn allocating_an_uncommitted_observation_does_not_invalidate_the_original_publication_lease() {
    let published = publish_initial();
    let mut record = lookup_started();
    record.publication = published.publication.clone();
    let lookup = event(
        &record,
        Actor::Resolver,
        Input::LookupRequested(lookup_for(&record.subject, "leased-read", 300)),
        "leased-read",
    );
    let publication = record.publication.as_ref().expect("original publication");
    let evidence = source(
        &record,
        &lookup,
        1500,
        publication.bindings.clone(),
        Some(publication.generation + 1),
    );
    let selected = directory::transition(&record, &lookup, &evidence, &policy())
        .expect("original lease remains current");
    assert_eq!(selected.next_state.state, State::Unique);
    assert_eq!(selected.next_state.publication, record.publication);
}

#[test]
#[trace("FR-1575-AC-4")]
fn cardinality_requires_complete_coverage_and_current_exact_live_registration_lease() {
    let oracle = oracles()
        .into_iter()
        .find(|oracle| oracle.row == 12)
        .expect("Unique oracle");
    let (record, event, evidence, policy) = fixture(
        oracle,
        State::LookupStarted,
        InputKind::LookupRequested,
        Actor::Resolver,
    );
    for missing in [
        "registration-cut",
        "registration-lease",
        "coverage",
        "publication-clock",
    ] {
        let mut record = record.clone();
        let mut proof = evidence.clone();
        match missing {
            "registration-cut" => {
                proof.registrations = RegistrationCut::Unavailable {
                    gap: EvidenceGap {
                        cause: "owner_unreadable".into(),
                        owner: "M16".into(),
                        subject: None,
                    },
                }
            }
            "registration-lease" => {
                record.publication.as_mut().expect("publication").bindings[0].lease = None;
                let RegistrationCut::Complete { bindings, .. } = &mut proof.registrations else {
                    panic!("cut")
                };
                bindings[0].lease = None;
            }
            "coverage" => {
                record.publication.as_mut().expect("publication").coverage = Coverage::Incomplete {
                    gap: EvidenceGap {
                        cause: "partial-topology".into(),
                        owner: "watcher-owner".into(),
                        subject: Some(pub_subject()),
                    },
                }
            }
            "publication-clock" => proof.clock = None,
            _ => unreachable!(),
        }
        assert_eq!(
            directory::transition(&record, &event, &proof, &policy)
                .expect_err("unknown is never Unique or complete absence")
                .code,
            RejectionCode::EvidenceUnknown,
            "{missing}"
        );
    }
    for stale in [
        "revision",
        "generation",
        "expired-lease",
        "wrong-lease-generation",
        "not-live",
    ] {
        let mut record = record.clone();
        let mut proof = evidence.clone();
        match stale {
            "revision" => {
                let RegistrationCut::Complete { bindings, .. } = &mut proof.registrations else {
                    panic!("cut")
                };
                bindings[0].revision += 1;
            }
            "generation" => {
                let RegistrationCut::Complete { bindings, .. } = &mut proof.registrations else {
                    panic!("cut")
                };
                bindings[0].native = native("new-generation");
            }
            "expired-lease" => {
                let lease = record.publication.as_mut().expect("publication").bindings[0]
                    .lease
                    .as_mut()
                    .expect("P15");
                lease.policy.duration_ms = 1000;
                lease.ends_at_ms = 2000;
                let RegistrationCut::Complete { bindings, .. } = &mut proof.registrations else {
                    panic!("cut")
                };
                bindings[0].lease = Some(lease.clone());
            }
            "wrong-lease-generation" => {
                let binding = &mut record.publication.as_mut().expect("publication").bindings[0];
                binding.lease.as_mut().expect("P15").generation =
                    Some(native("foreign-generation"));
                let RegistrationCut::Complete { bindings, .. } = &mut proof.registrations else {
                    panic!("cut")
                };
                bindings[0] = binding.clone();
            }
            "not-live" => {
                record.publication.as_mut().expect("publication").bindings[0].status =
                    RegistrationStatus::Stale;
                let RegistrationCut::Complete { bindings, .. } = &mut proof.registrations else {
                    panic!("cut")
                };
                bindings[0].status = RegistrationStatus::Stale;
            }
            _ => unreachable!(),
        }
        let result = directory::transition(&record, &event, &proof, &policy)
            .expect("known unverified recipient takes T15");
        assert_eq!(result.next_state.state, State::Unavailable, "{stale}");
        assert_eq!(result.effects[0].kind, F::ReturnUnavailable);
        assert!(
            result
                .next_state
                .resolved
                .as_ref()
                .expect("E134")
                .binding
                .is_none()
        );
    }
    let absent_oracle = oracles()
        .into_iter()
        .find(|oracle| oracle.row == 13)
        .expect("Absent oracle");
    let (mut no_matches, event, evidence, policy) = fixture(
        absent_oracle,
        State::LookupStarted,
        InputKind::LookupRequested,
        Actor::Resolver,
    );
    no_matches
        .publication
        .as_mut()
        .expect("publication")
        .coverage = Coverage::Incomplete {
        gap: EvidenceGap {
            cause: "host-unreadable".into(),
            owner: "watcher-owner".into(),
            subject: Some(pub_subject()),
        },
    };
    assert_eq!(
        directory::transition(&no_matches, &event, &evidence, &policy)
            .expect_err("partial zero is not complete Absent")
            .code,
        RejectionCode::EvidenceUnknown
    );
}

#[test]
#[trace("FR-1575-AC-4")]
fn malformed_addresses_produce_no_lookup_refresh_or_e134_and_spaces_case_preserve_identity() {
    let record = lookup_started();
    let oversized = format!("test-host:factory:{}", "x".repeat(8192));
    for malformed in [
        "",
        "test-host",
        "test-host:factory",
        "test-host:factory:code:pane",
        ":factory:code",
        "test-host::code",
        "test-host:factory:",
        "test-host:factory:co\nde",
        oversized.as_str(),
    ] {
        let mut lookup = lookup_for(&record.subject, "malformed", 100);
        lookup.address = malformed.into();
        let event = event(
            &record,
            Actor::Resolver,
            Input::LookupRequested(lookup),
            "invalid-address",
        );
        let evidence = source(&record, &event, 3000, Vec::new(), None);
        let original = record.clone();
        let error = directory::transition(&record, &event, &evidence, &policy())
            .expect_err("invalid full public address");
        assert_eq!(error.code, RejectionCode::InvalidInput, "{malformed:?}");
        assert_eq!(record, original);
        assert!(record.lookup.is_none());
        assert!(record.refresh.is_none());
        assert!(record.resolved.is_none());
    }
    let oracle = oracles()
        .into_iter()
        .find(|oracle| oracle.row == 12)
        .expect("Unique oracle");
    let (mut record, mut event, mut evidence, policy) = fixture(
        oracle,
        State::LookupStarted,
        InputKind::LookupRequested,
        Actor::Resolver,
    );
    let spaced: Address = "test-host:Factory Space:Code Tab"
        .parse()
        .expect("literal spaces in labels");
    record.publication.as_mut().expect("publication").bindings[0].address = spaced.clone();
    let RegistrationCut::Complete { bindings, .. } = &mut evidence.registrations else {
        panic!("complete cut")
    };
    bindings[0].address = spaced.clone();
    let Input::LookupRequested(lookup) = &mut event.input else {
        panic!("lookup")
    };
    lookup.address = "TEST-HOST:factory space:code tab".into();
    let resolved = directory::transition(&record, &event, &evidence, &policy)
        .expect("case ignored, literal spaces retained");
    assert_eq!(
        resolved
            .next_state
            .resolved
            .as_ref()
            .expect("E134")
            .binding
            .as_ref()
            .expect("Unique binding")
            .address,
        spaced
    );
}

#[test]
#[trace("FR-1575-AC-2", "FR-1575-AC-4")]
fn late_fresh_publication_updates_host_but_never_rewrites_a_terminal_callers_result() {
    let waiting = awaiting();
    let lookup_clock = waiting
        .lookup
        .as_ref()
        .expect("lookup")
        .deadline
        .as_ref()
        .expect("caller clock");
    let timeout = event(
        &waiting,
        Actor::Resolver,
        Input::LookupDeadlineElapsed(lookup_clock.identity.clone()),
        "caller-completed-first",
    );
    let proof = source(
        &waiting,
        &timeout,
        lookup_clock.ends_at_ms,
        Vec::new(),
        None,
    );
    let completed = directory::transition(&waiting, &timeout, &proof, &policy())
        .expect("caller reaches terminal Unavailable")
        .next_state;
    let original_result = completed
        .resolved
        .clone()
        .expect("original terminal result");
    let host_record = refreshing(false);
    let candidate = snapshot(1, 3400, vec![binding("session-one", &address())]);
    let host_event = event(
        &host_record,
        Actor::Watcher,
        Input::DirectoryPublished(Box::new(candidate.clone())),
        "late-host-publication",
    );
    let host_proof = source(
        &host_record,
        &host_event,
        3400,
        candidate.bindings.clone(),
        Some(1),
    );
    let refreshed = directory::transition(&host_record, &host_event, &host_proof, &policy())
        .expect("T06 updates the host authority");
    assert_eq!(refreshed.next_state.state, State::Fresh);
    assert!(refreshed.next_state.refresh.is_none());
    let late_event = event(
        &completed,
        Actor::Resolver,
        Input::DirectoryPublished(Box::new(candidate.clone())),
        "late-lookup-notification",
    );
    let late_proof = source(&completed, &late_event, 3400, candidate.bindings, Some(1));
    assert_eq!(
        directory::transition(&completed, &late_event, &late_proof, &policy())
            .expect_err("terminal lookup has no late publication edge")
            .code,
        RejectionCode::NoApplicableTransition
    );
    assert_eq!(completed.resolved, Some(original_result));
    for row in [12, 13, 14, 15] {
        let oracle = oracles()
            .into_iter()
            .find(|oracle| oracle.row == row)
            .expect("terminal result oracle");
        let (record, input, evidence, policy) = fixture(
            oracle,
            State::LookupStarted,
            InputKind::LookupRequested,
            Actor::Resolver,
        );
        let terminal = directory::transition(&record, &input, &evidence, &policy)
            .expect("terminal lookup")
            .next_state;
        let late = event(
            &terminal,
            Actor::Resolver,
            Input::DirectoryPublished(Box::new(snapshot(9, 3500, Vec::new()))),
            "late-result-rewrite",
        );
        let proof = source(&terminal, &late, 3500, Vec::new(), Some(9));
        let kept = terminal.clone();
        assert_eq!(
            directory::transition(&terminal, &late, &proof, &policy)
                .expect_err("completed result cannot change after late host update")
                .code,
            RejectionCode::NoApplicableTransition
        );
        assert_eq!(terminal, kept);
    }
}

#[test]
#[trace("FR-1575-AC-4")]
fn stale_subject_revision_wrong_actor_and_unresolved_model_never_grant_effects() {
    let oracle = oracles()
        .into_iter()
        .find(|oracle| oracle.row == 1)
        .expect("initial oracle");
    let (record, mut event, evidence, mut policy) = fixture(
        oracle,
        State::Unknown,
        InputKind::DirectoryPublished,
        Actor::Watcher,
    );
    event.expected_revision = 1;
    assert_eq!(
        directory::transition(&record, &event, &evidence, &policy)
            .expect_err("stale CAS input")
            .code,
        RejectionCode::StaleRevision
    );
    event.expected_revision = 0;
    policy.model_revision = None;
    assert_eq!(
        directory::transition(&record, &event, &evidence, &policy)
            .expect_err("unresolved model")
            .code,
        RejectionCode::ModelUnavailable
    );
    let policy = self::policy();
    event.actor = Actor::Resolver;
    let mut proof = source(
        &record,
        &event,
        3000,
        vec![binding("session-one", &address())],
        Some(1),
    );
    proof.actor.as_mut().expect("actor").role = Actor::Resolver;
    assert_eq!(
        directory::transition(&record, &event, &proof, &policy)
            .expect_err("resolver cannot publish")
            .code,
        RejectionCode::NoApplicableTransition
    );
}
