// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! M16 pure contracts: real operating-table selection against independent row
//! oracles. Synthetic approvals here do not qualify a production platform.
#![expect(
    clippy::expect_used,
    reason = "fixture assertions fail the contract test"
)]

use std::{cell::RefCell, collections::BTreeMap};

use ix_trace_rs::trace;
use relay_core::{
    Address,
    machine::{
        Actor, ClockEvidence, ClockPurpose, DurationPolicy, EvidenceRef, GenerationRef,
        IdentityRef, RegistrationBindingRef, RegistrationStatus as Status, RejectionCode,
        SPEC_REVISION,
    },
    registration::{
        self, AddressIndexEvidence, AuthorityEvidence, BusinessRequest, BusinessRequestRecord,
        ClaimEvidence, Coverage, CustodyEvidence, DisplacedWaitEvidence, EffectKind as F,
        EmissionKind as O, Event, Evidence, FenceEvidence, HeartbeatEvidence, Holder, HomeEvidence,
        Kind, NativeEvidence, OriginalLookup, PaneLocationEvidence, PaneLocator, Policy,
        RecordedEvent, RegistrationClocks, ReplacementAdmissionHold,
        ReplacementCancellationEvidence, ReplacementIntent, ReplacementObservationEvidence,
        ReplacementOriginalLookup, ReplacementPhase, ReplacementReadback, ReplacementRequest,
        ResolutionEvidence, RetirementEvidence, RetirementReason, RoleOwner, StartEvidence, State,
        SuccessorAbsenceEvidence, SuccessorEvidence, TopologyEvidence, TopologyLossEvidence,
        Transition,
    },
};

fn identity(kind: &str, issuer: &str, id: &str) -> IdentityRef {
    IdentityRef {
        kind: kind.into(),
        issuer: issuer.into(),
        id: id.into(),
    }
}

fn owner(name: &str) -> IdentityRef {
    identity("authority", "test-root", name)
}

fn native(id: &str) -> GenerationRef {
    GenerationRef {
        subject: identity("native_session", "native-owner", id),
        generation: identity(
            "native_generation",
            "native-owner",
            &format!("{id}-generation"),
        ),
    }
}

fn address() -> Address {
    "test-host:factory:code"
        .parse()
        .expect("valid synthetic address")
}
fn moved_address() -> Address {
    "test-host:factory:other"
        .parse()
        .expect("valid synthetic address")
}

fn policy() -> Policy {
    let duration = |name: &str| DurationPolicy {
        identity: identity("duration", "policy-owner", name),
        approval: identity("approval", "policy-owner", name),
        model_revision: SPEC_REVISION.into(),
        duration_ms: 100,
    };
    Policy {
        model_revision: SPEC_REVISION.into(),
        scope: identity("scope", "relay-owner", "test-m16"),
        roles: [
            Actor::NativeHook,
            Actor::Launcher,
            Actor::Watcher,
            Actor::Clock,
            Actor::NativeOwner,
            Actor::Operator,
            Actor::Retention,
        ]
        .into_iter()
        .map(|role| RoleOwner {
            role,
            identity: owner(&format!("{role:?}-auth")),
        })
        .collect(),
        native_owner: Some(owner("native-owner")),
        start_owner: Some(owner("start-owner")),
        launcher_owner: Some(owner("launch-owner")),
        topology_owner: Some(owner("topology-owner")),
        home_owner: Some(owner("home-owner")),
        home_qualifications: vec![identity("qualification", "policy-owner", "test-platform")],
        registration_owner: Some(owner("relay-owner")),
        operator_owner: Some(owner("operator-owner")),
        custody_owner: Some(owner("custody-owner")),
        lane_owner: Some(owner("lane-owner")),
        clock_authority: Some(owner("redis-clock")),
        clock_domain: Some("test-durable-clock".into()),
        policy_owner: Some(owner("policy-owner")),
        verification: Some(duration("verification")),
        relink: Some(duration("relink")),
        heartbeat: Some(duration("heartbeat")),
        stale: Some(duration("stale")),
        displaced: Some(duration("displaced")),
    }
}

/// Canonical originals from actual reducer outputs, scoped to a controlled cut.
/// This journal supplies no native, topology, policy or custody facts.
#[derive(Clone, Default)]
struct CanonicalJournal {
    originals: BTreeMap<IdentityRef, RecordedEvent>,
    rejections: BTreeMap<IdentityRef, (Event, relay_core::machine::Rejection)>,
    admission: Option<BusinessRequestRecord>,
    clocks: BTreeMap<IdentityRef, relay_core::machine::Deadline>,
    transitions: BTreeMap<IdentityRef, Transition>,
}

thread_local! {
    static JOURNALS: RefCell<BTreeMap<String, CanonicalJournal>> = RefCell::default();
}

fn snapshot_key(state: &State) -> String {
    serde_json::to_string(state).expect("exact controlled state cut")
}

fn journal(state: &State) -> CanonicalJournal {
    JOURNALS.with(|journals| {
        let journals = journals.borrow();
        journals
            .get(&snapshot_key(state))
            .cloned()
            .unwrap_or_else(|| {
                journals
                    .values()
                    .filter(|journal| {
                        state.admission.as_ref().is_some_and(|reference| {
                            journal
                                .admission
                                .as_ref()
                                .map(BusinessRequestRecord::reference)
                                .as_ref()
                                == Some(reference)
                        })
                    })
                    .max_by_key(|journal| journal.originals.len())
                    .cloned()
                    .expect("controlled cut or exact canonical admission must already exist")
            })
    })
}

fn admission(state: &State) -> Option<BusinessRequestRecord> {
    journal(state).admission
}

fn hold_admission(state: &State, original: BusinessRequestRecord) {
    let mut cut = journal(state);
    cut.admission = Some(original);
    JOURNALS.with(|journals| journals.borrow_mut().insert(snapshot_key(state), cut));
}

fn retain_refusal(state: &State, event: &Event, rejection: &relay_core::machine::Rejection) {
    assert_eq!(event.subject, state.binding.identity);
    let mut cut = journal(state);
    assert!(!cut.originals.contains_key(&event.identity));
    assert!(
        cut.rejections
            .insert(event.identity.clone(), (event.clone(), rejection.clone()))
            .is_none()
    );
    JOURNALS.with(|journals| journals.borrow_mut().insert(snapshot_key(state), cut));
}

fn clock_history(state: &State) -> Vec<relay_core::machine::Deadline> {
    journal(state).clocks.into_values().collect()
}

fn recorded(state: &State, event: &IdentityRef) -> RecordedEvent {
    journal(state)
        .originals
        .get(event)
        .expect("canonical accepted original")
        .clone()
}

fn original_transition(state: &State, event: &IdentityRef) -> Transition {
    journal(state)
        .transitions
        .get(event)
        .expect("canonical original outcome")
        .clone()
}

fn bind_journal_cut(state: &State, event: &Event, evidence: &mut Evidence) {
    let cut = journal(state);
    evidence.original = cut.originals.get(&event.identity).cloned().map_or_else(
        || {
            cut.rejections.get(&event.identity).map_or_else(
                || OriginalLookup::Absent {
                    event: event.identity.clone(),
                    subject: state.binding.identity.clone(),
                },
                |(original, rejection)| OriginalLookup::Rejected {
                    event: Box::new(original.clone()),
                    rejection: rejection.clone(),
                },
            )
        },
        |record| OriginalLookup::Present(Box::new(record)),
    );
    evidence.admission = cut.admission;
    evidence.producers = state
        .deadlines()
        .filter_map(|clock| cut.originals.get(&clock.start_event).cloned())
        .collect();
    evidence.replacement_original =
        event
            .replacement
            .as_ref()
            .map_or(ReplacementOriginalLookup::Unknown, |intent| {
                cut.originals
                    .values()
                    .find(|original| {
                        original.event.subject == event.subject
                            && original.event.kind == event.kind
                            && original.event.actor == event.actor
                            && original
                                .event
                                .replacement
                                .as_ref()
                                .is_some_and(|request| request.identity == intent.identity)
                    })
                    .cloned()
                    .map_or_else(
                        || ReplacementOriginalLookup::Absent {
                            intent: intent.identity.clone(),
                            kind: event.kind,
                            actor: event.actor,
                        },
                        |original| ReplacementOriginalLookup::Present(Box::new(original)),
                    )
            });
}

fn reduce(
    state: &State,
    event: &Event,
    evidence: &Evidence,
    policy: &Policy,
) -> Result<Transition, relay_core::machine::Rejection> {
    let mut cut = journal(state);
    let mut qualified = evidence.clone();
    let mut lookup = Evidence::default();
    bind_journal_cut(state, event, &mut lookup);
    qualified.original = lookup.original;
    qualified.replacement_original = lookup.replacement_original;
    let result = registration::transition(state, event, &qualified, policy)?;
    if !result.replay {
        cut.originals.insert(
            event.identity.clone(),
            RecordedEvent {
                event: Box::new(event.clone()),
                disposition: result.disposition.clone(),
            },
        );
        if let Some(admission) = &result.original {
            cut.admission = Some(admission.clone());
        }
        for clock in result.next.deadlines().chain(result.clock_changes.iter()) {
            cut.clocks.insert(clock.identity.clone(), clock.clone());
        }
        cut.transitions
            .insert(event.identity.clone(), result.clone());
        JOURNALS.with(|journals| {
            journals
                .borrow_mut()
                .insert(snapshot_key(&result.next), cut)
        });
    }
    Ok(result)
}

fn absent() -> State {
    JOURNALS.with(|journals| journals.borrow_mut().clear());
    bare_absent()
}

fn bare_absent() -> State {
    let state = State {
        binding: RegistrationBindingRef {
            identity: identity("registration", "relay-owner", "registration-1"),
            revision: 0,
            address: address(),
            native: native("session-1"),
            queue: "session/test/session-1".parse().expect("valid queue"),
            status: Status::Absent,
            lease: None,
        },
        admission: None,
        clocks: RegistrationClocks::default(),
        fence: None,
        home: None,
        replacement: None,
        pane: None,
    };
    seed_empty_journal(&state);
    state
}

fn seed_empty_journal(state: &State) {
    assert_eq!(state.binding.status, Status::Absent);
    assert!(state.admission.is_none());
    JOURNALS.with(|journals| {
        journals
            .borrow_mut()
            .entry(snapshot_key(state))
            .or_default();
    });
}

fn request(state: &State, policy: &Policy) -> BusinessRequest {
    admission(state)
        .map(|record| record.request)
        .unwrap_or_else(|| BusinessRequest {
            original: identity(
                "original_request",
                "native-owner",
                &format!("{}-original-start", state.binding.native.subject.id),
            ),
            scope: policy.scope.clone(),
            address: state.binding.address.clone(),
            native: state.binding.native.clone(),
            declared_home: "/test/home".into(),
            correlation: identity(
                "start",
                "native-owner",
                &format!("{}-genuine-start", state.binding.native.subject.id),
            ),
            topology: identity("topology", "topology-owner", "original-topology"),
        })
}

fn reference(state: &State, source: &str, label: &str) -> EvidenceRef {
    EvidenceRef {
        identity: identity("evidence", source, label),
        subject: state.binding.identity.clone(),
        revision: state.binding.revision,
        generation: Some(state.binding.native.clone()),
    }
}

fn inputs(state: &State, kind: Kind, actor: Actor, id: &str) -> (Event, Evidence, Policy) {
    let policy = policy();
    let original = request(state, &policy);
    let actor_identity = identity(
        "actor",
        "test-authentication",
        &format!("{actor:?}-producer"),
    );
    let event = Event {
        identity: identity("event", &actor_identity.id, id),
        subject: state.binding.identity.clone(),
        expected_revision: state.binding.revision,
        model_revision: SPEC_REVISION.into(),
        kind,
        actor,
        actor_identity: actor_identity.clone(),
        native: state.binding.native.clone(),
        request: matches!(kind, Kind::RegistrationRequested | Kind::PolicyResolved)
            .then_some(original.clone()),
        deadline: None,
        resolution: None,
        replacement: None,
    };
    let process = identity(
        "process",
        "native-owner",
        &format!("{}-process", state.binding.native.subject.id),
    );
    let thread = identity(
        "thread",
        "native-owner",
        &format!("{}-thread", state.binding.native.subject.id),
    );
    let authority_owner = format!("{actor:?}-auth");
    let clock = ClockEvidence {
        authority: owner("redis-clock"),
        domain: "test-durable-clock".into(),
        now_ms: 1000,
    };
    let mut evidence = Evidence {
        original: OriginalLookup::Unknown,
        admission: None,
        producers: Vec::new(),
        replacement_original: ReplacementOriginalLookup::Unknown,
        authority: Some(AuthorityEvidence {
            reference: reference(state, &authority_owner, "actor-proof"),
            actor: actor_identity.clone(),
            role: actor,
            scope: policy.scope.clone(),
        }),
        start: Some(StartEvidence {
            reference: reference(
                state,
                if actor == Actor::Launcher {
                    "launch-owner"
                } else {
                    "start-owner"
                },
                "start-proof",
            ),
            request: original.clone(),
            process: process.clone(),
            thread: thread.clone(),
        }),
        native: Some(NativeEvidence {
            reference: reference(state, "native-owner", "native-proof"),
            current: state.binding.native.clone(),
            superseded: vec![native("old-session")],
            process: process.clone(),
            thread: thread.clone(),
            ended: None,
        }),
        topology: Some(TopologyEvidence {
            reference: reference(state, "topology-owner", "topology-proof"),
            coverage: Coverage::Complete,
            holders: vec![Holder {
                native: state.binding.native.clone(),
                process: process.clone(),
                thread: thread.clone(),
                address: state.binding.address.clone(),
            }],
        }),
        home: Some(HomeEvidence {
            reference: reference(state, "home-owner", "home-proof"),
            qualification: policy.home_qualifications[0].clone(),
            process,
            thread,
            declared: original.declared_home.clone(),
            canonical: original.declared_home,
        }),
        heartbeat: Some(HeartbeatEvidence {
            reference: reference(state, &authority_owner, "heartbeat-proof"),
            event: event.identity.clone(),
        }),
        topology_loss: Some(TopologyLossEvidence {
            reference: reference(state, "topology-owner", "loss-proof"),
            event: event.identity.clone(),
        }),
        claim: Some(ClaimEvidence {
            reference: reference(state, "operator-owner", "claim-proof"),
            operator: actor_identity,
            claimant: state.binding.native.clone(),
        }),
        successor: None,
        fence: state.fence.as_ref().map(|fence| FenceEvidence {
            reference: reference(state, "relay-owner", "fence-proof"),
            fence: fence.clone(),
        }),
        retirement: Some(RetirementEvidence {
            reference: reference(state, "native-owner", "retirement-proof"),
            reason: RetirementReason::ProviderGone {
                observation: identity("provider_gone", "native-owner", "gone-proof"),
            },
        }),
        custody: Some(CustodyEvidence {
            reference: reference(state, "custody-owner", "custody-proof"),
            queued: 0,
            in_flight: 0,
            managed: 0,
            fleet: 0,
            native_operations: 0,
            wakes: 0,
            final_acknowledgement: Some(identity(
                "final_ack",
                "custody-owner",
                "final-disposition",
            )),
        }),
        successor_absence: Some(SuccessorAbsenceEvidence {
            reference: reference(state, "relay-owner", "successor-absence"),
            successors: Vec::new(),
        }),
        resolution: None,
        address_index: Some(AddressIndexEvidence {
            reference: reference(state, "relay-owner", "address-cut"),
            address: state.binding.address.clone(),
            live: if state.binding.status == Status::Live {
                vec![state.binding.clone()]
            } else {
                Vec::new()
            },
            hold: state
                .replacement
                .as_ref()
                .filter(|intent| {
                    matches!(
                        intent.phase,
                        ReplacementPhase::Held
                            | ReplacementPhase::Admitted
                            | ReplacementPhase::CancelAuthorized
                    )
                })
                .map(|intent| ReplacementAdmissionHold {
                    intent: intent.clone(),
                    old: state.binding.clone(),
                    old_fence: intent.fence.clone(),
                }),
            revoked: state
                .replacement
                .as_ref()
                .filter(|intent| intent.cancellation.is_some())
                .map(|intent| vec![intent.request.successor.native.clone()])
                .unwrap_or_default(),
        }),
        displaced_wait: None,
        clock: Some(clock),
        replacement: Some(ReplacementReadback {
            reference: reference(state, "relay-owner", "complete-related-obligations"),
            intents: state.replacement.iter().cloned().collect(),
            old: state.replacement.as_ref().map(|_| state.binding.clone()),
            old_fence: state.fence.clone(),
            candidate: state
                .replacement
                .as_ref()
                .map(|intent| intent.request.successor.clone()),
            pending: Vec::new(),
        }),
        replacement_observation: None,
        replacement_cancellation: None,
        pane: None,
    };
    bind_journal_cut(state, &event, &mut evidence);
    (event, evidence, policy)
}

fn step(state: &State, kind: Kind, actor: Actor, label: &str) -> State {
    let (event, evidence, policy) = inputs(state, kind, actor, label);
    reduce(state, &event, &evidence, &policy)
        .expect("fixture's genuine transition")
        .next
}

fn assert_move(result: &Transition, status: Status, effects: &[F], emissions: &[O]) {
    assert_eq!(result.next.binding.status, status);
    assert_eq!(
        result
            .effects
            .iter()
            .map(|effect| effect.kind)
            .collect::<Vec<_>>(),
        effects
    );
    assert_eq!(
        result
            .emissions
            .iter()
            .map(|event| event.kind)
            .collect::<Vec<_>>(),
        emissions
    );
    for effect in &result.effects {
        assert_eq!(effect.binding, result.next.binding);
    }
}

fn final_custody(evidence: &mut Evidence) {
    let custody = evidence
        .custody
        .as_mut()
        .expect("complete final M22 owner read");
    custody.reference.identity.id = format!("{}-final-empty", custody.reference.identity.id);
    custody.queued = 0;
    custody.in_flight = 0;
    custody.managed = 0;
    custody.fleet = 0;
    custody.native_operations = 0;
    custody.wakes = 0;
    custody.final_acknowledgement = Some(identity(
        "final_ack",
        "custody-owner",
        "actual-synthetic-final-ack",
    ));
}

fn pane_locator(workspace: &str, tab: &str, pane: &str) -> PaneLocator {
    PaneLocator {
        machine: "test-host".parse().expect("source host"),
        workspace: workspace.parse().expect("source workspace ID"),
        tab: tab.parse().expect("source tab ID"),
        pane: pane.parse().expect("source pane ID"),
    }
}
fn qualify_pane(state: &State, evidence: &mut Evidence, current: &PaneLocator) {
    let native = evidence
        .native
        .as_ref()
        .expect("independently qualified native source");
    evidence.pane = Some(PaneLocationEvidence {
        reference: reference(state, "topology-owner", "independent-pane-source"),
        native: native.current.clone(),
        process: native.process.clone(),
        thread: native.thread.clone(),
        previous: state.pane.clone(),
        current: current.clone(),
    });
}
fn pane_bound() -> (State, State, PaneLocator) {
    let pending = at(Status::Pending);
    assert!(pending.pane.is_none());
    let initial = pane_locator("w1", "w1:t1", "w1:p1");
    let (event, mut evidence, policy) = inputs(
        &pending,
        Kind::RegistrationVerified,
        Actor::Watcher,
        "qualified-initial-pane",
    );
    qualify_pane(&pending, &mut evidence, &initial);
    let verified = reduce(&pending, &event, &evidence, &policy)
        .expect("T03 binds independently qualified first pane");
    assert_move(
        &verified,
        Status::Verified,
        &[F::BindRegistration, F::CancelVerificationDeadline],
        &[O::RegistrationVerified],
    );
    assert_eq!(verified.next.pane.as_ref(), Some(&initial));
    let (event, mut evidence, policy) = inputs(
        &verified.next,
        Kind::NativeSessionStarted,
        Actor::NativeOwner,
        "qualified-initial-presence",
    );
    qualify_pane(&verified.next, &mut evidence, &initial);
    let live =
        reduce(&verified.next, &event, &evidence, &policy).expect("T05 retains exact initial pane");
    assert_move(
        &live,
        Status::Live,
        &[
            F::AdmitLive,
            F::RenewRegistrationLease,
            F::MarkPublicationDirty,
        ],
        &[],
    );
    assert_eq!(live.next.pane.as_ref(), Some(&initial));
    (verified.next, live.next, initial)
}

#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4", "FR-043-AC-4")]
fn same_address_different_source_locator_uses_original_t11_t12_and_exact_replay() {
    for destination in [
        pane_locator("w1", "w1:t1", "w1:p2"),
        pane_locator("w2", "w2:t3", "w1:p1"),
    ] {
        let (_, live, original) = pane_bound();
        let (event, mut evidence, policy) = inputs(
            &live,
            Kind::DirectoryPublished,
            Actor::Watcher,
            "same-label-current-source-moved",
        );
        qualify_pane(&live, &mut evidence, &destination);
        let moving = reduce(&live, &event, &evidence, &policy)
            .expect("distinct source coordinates move without changing labels");
        assert_move(
            &moving,
            Status::Relinking,
            &[F::HoldNewAttempts, F::StartRelinkDeadline],
            &[],
        );
        assert_eq!(moving.next.pane.as_ref(), Some(&original));
        assert_eq!(moving.next.binding.address, live.binding.address);
        assert_eq!(moving.next.binding.native, live.binding.native);
        assert_eq!(moving.next.binding.queue, live.binding.queue);
        let deadline = moving
            .next
            .deadline(ClockPurpose::Relink)
            .expect("original approved P17")
            .clone();
        assert_eq!(deadline.start_event, event.identity);
        assert_eq!(deadline.purpose, ClockPurpose::Relink);
        let (finished, mut evidence, policy) = inputs(
            &moving.next,
            Kind::RegistrationRelinked,
            Actor::Watcher,
            "same-label-final-current-pane",
        );
        qualify_pane(&moving.next, &mut evidence, &destination);
        let moved = reduce(&moving.next, &finished, &evidence, &policy)
            .expect("T12 commits current qualified destination");
        assert_move(
            &moved,
            Status::Live,
            &[
                F::UpdatePlace,
                F::CancelRelinkDeadline,
                F::AdmitLive,
                F::RenewRegistrationLease,
            ],
            &[O::RegistrationRelinked],
        );
        assert_eq!(moved.next.pane.as_ref(), Some(&destination));
        assert_eq!(moved.next.binding.native, live.binding.native);
        assert_eq!(moved.next.binding.queue, live.binding.queue);
        assert_eq!(moved.next.binding.address, live.binding.address);
        let mut cancelled = deadline;
        cancelled.ended_by = Some(finished.identity.clone());
        assert!(moved.clock_changes.contains(&cancelled));
        assert!(moved.next.clocks.relink.is_none());
        assert_eq!(moved.evidence, references(&evidence));
        let replay = reduce(&moved.next, &finished, &evidence, &policy)
            .expect("exact original final replay");
        assert!(replay.replay);
        assert_eq!(replay.next, moved.next);
        assert!(replay.effects.is_empty() && replay.emissions.is_empty());
    }
}

#[test]
#[trace("FR-1576-AC-4", "FR-043-AC-4")]
fn pane_movement_refuses_equal_missing_foreign_stale_and_partial_source_records() {
    let (_, live, original) = pane_bound();
    let target = pane_locator("w1", "w1:t2", "w1:p2");
    let (event, mut source, policy) = inputs(
        &live,
        Kind::DirectoryPublished,
        Actor::Watcher,
        "pane-negative-source",
    );
    qualify_pane(&live, &mut source, &target);
    let moving = reduce(&live, &event, &source, &policy)
        .expect("actual T11 for T12 refusal oracles")
        .next;
    for (base, kind) in [
        (&live, Kind::DirectoryPublished),
        (&moving, Kind::RegistrationRelinked),
    ] {
        let (event, mut source, policy) =
            inputs(base, kind, Actor::Watcher, "current-pane-guard-negative");
        qualify_pane(base, &mut source, &target);
        for case in [
            "equal",
            "missing",
            "old-missing",
            "machine",
            "subject",
            "revision",
            "generation-ref",
            "native",
            "native-missing",
            "topology-missing",
            "process",
            "thread",
            "issuer",
            "previous",
            "partial",
            "ambiguous",
        ] {
            let mut state = base.clone();
            let mut evidence = source.clone();
            let expected = match case {
                "equal" => {
                    evidence.pane.as_mut().expect("pane").current = original.clone();
                    RejectionCode::Blocked
                }
                "missing" => {
                    evidence.pane = None;
                    RejectionCode::EvidenceUnknown
                }
                "old-missing" => {
                    state.pane = None;
                    evidence.pane.as_mut().expect("pane").previous = None;
                    RejectionCode::EvidenceUnknown
                }
                "machine" => {
                    evidence.pane.as_mut().expect("pane").current.machine =
                        "foreign-host".parse().expect("host");
                    RejectionCode::Blocked
                }
                "subject" => {
                    evidence.pane.as_mut().expect("pane").reference.subject.id =
                        "foreign-subject".into();
                    RejectionCode::EvidenceUnknown
                }
                "revision" => {
                    evidence.pane.as_mut().expect("pane").reference.revision -= 1;
                    RejectionCode::EvidenceUnknown
                }
                "generation-ref" => {
                    evidence.pane.as_mut().expect("pane").reference.generation =
                        Some(native("foreign-generation"));
                    RejectionCode::EvidenceUnknown
                }
                "native" => {
                    evidence.pane.as_mut().expect("pane").native = native("foreign-generation");
                    RejectionCode::Blocked
                }
                "native-missing" => {
                    evidence.native = None;
                    RejectionCode::EvidenceUnknown
                }
                "topology-missing" => {
                    evidence.topology = None;
                    RejectionCode::EvidenceUnknown
                }
                "process" => {
                    evidence.pane.as_mut().expect("pane").process.id = "foreign-process".into();
                    RejectionCode::Blocked
                }
                "thread" => {
                    evidence.pane.as_mut().expect("pane").thread.id = "foreign-thread".into();
                    RejectionCode::Blocked
                }
                "issuer" => {
                    evidence
                        .pane
                        .as_mut()
                        .expect("pane")
                        .reference
                        .identity
                        .issuer = "foreign-topology".into();
                    RejectionCode::EvidenceUnknown
                }
                "previous" => {
                    evidence.pane.as_mut().expect("pane").previous = Some(target.clone());
                    RejectionCode::Blocked
                }
                "partial" => {
                    evidence.topology.as_mut().expect("topology").coverage = Coverage::Partial;
                    RejectionCode::EvidenceUnknown
                }
                "ambiguous" => {
                    let duplicate =
                        evidence.topology.as_ref().expect("topology").holders[0].clone();
                    evidence
                        .topology
                        .as_mut()
                        .expect("topology")
                        .holders
                        .push(duplicate);
                    RejectionCode::Blocked
                }
                _ => unreachable!("closed oracle cases"),
            };
            assert_eq!(
                reduce(&state, &event, &evidence, &policy)
                    .expect_err(case)
                    .code,
                expected,
                "{case}"
            );
        }
    }
}

#[test]
#[trace("FR-1576-AC-4", "FR-043-AC-4")]
fn native_start_and_heartbeat_never_relocate_an_already_bound_pane() {
    let (verified, live, original) = pane_bound();
    let native_only = at(Status::Verified);
    assert!(native_only.pane.is_none());
    let (event, mut evidence, policy) = inputs(
        &native_only,
        Kind::NativeSessionStarted,
        Actor::NativeOwner,
        "separately-qualified-first-pane-at-T05",
    );
    qualify_pane(&native_only, &mut evidence, &original);
    let first = reduce(&native_only, &event, &evidence, &policy)
        .expect("T05 may establish an independently qualified initial pane");
    assert_move(
        &first,
        Status::Live,
        &[
            F::AdmitLive,
            F::RenewRegistrationLease,
            F::MarkPublicationDirty,
        ],
        &[],
    );
    assert_eq!(first.next.pane.as_ref(), Some(&original));
    assert_eq!(first.next.binding.native, native_only.binding.native);
    let changed = pane_locator("w1", "w1:t1", "w1:p2");
    for (state, kind, actor) in [
        (&verified, Kind::NativeSessionStarted, Actor::NativeOwner),
        (&live, Kind::RegistrationRenewed, Actor::Watcher),
    ] {
        let (event, mut evidence, policy) = inputs(state, kind, actor, "non-moving-native-input");
        qualify_pane(state, &mut evidence, &changed);
        assert_eq!(
            reduce(state, &event, &evidence, &policy)
                .expect_err("only admitted location transitions may move the bound locator")
                .code,
            RejectionCode::Blocked
        );
        qualify_pane(state, &mut evidence, &original);
        let unchanged = reduce(state, &event, &evidence, &policy)
            .expect("independent same-pane current presence");
        assert_eq!(unchanged.next.pane.as_ref(), Some(&original));
    }
}

#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4", "FR-043-AC-4")]
fn held_reverification_and_cancelled_claim_bind_only_the_qualified_current_pane() {
    let (_, live, original) = pane_bound();
    let changed = pane_locator("w2", "w2:t3", "w2:p2");
    let unverified = step(
        &live,
        Kind::DirectoryRefreshFailed,
        Actor::Watcher,
        "actual-topology-loss",
    );
    assert_eq!(unverified.pane.as_ref(), Some(&original));
    let (event, mut evidence, policy) = inputs(
        &unverified,
        Kind::RegistrationVerified,
        Actor::Watcher,
        "qualified-held-readmission",
    );
    qualify_pane(&unverified, &mut evidence, &changed);
    let mut missing = evidence.clone();
    missing.pane = None;
    assert_eq!(
        reduce(&unverified, &event, &missing, &policy)
            .expect_err("T08 cannot call a bound pane absent")
            .code,
        RejectionCode::EvidenceUnknown
    );
    let admitted = reduce(&unverified, &event, &evidence, &policy)
        .expect("T08 qualified new same-native pane");
    assert_move(
        &admitted,
        Status::Live,
        &[F::AdmitLive, F::RenewRegistrationLease],
        &[O::RegistrationVerified],
    );
    assert_eq!(admitted.next.pane.as_ref(), Some(&changed));
    let (mut expiry, mut evidence, policy) = inputs(
        &live,
        Kind::RegistrationDeadlineElapsed,
        Actor::Clock,
        "actual-original-p15-expiry",
    );
    let lease = live.binding.lease.as_ref().expect("actual original P15");
    expiry.deadline = Some(lease.identity.clone());
    evidence.clock.as_mut().expect("actual clock").now_ms = lease.ends_at_ms;
    let stale = reduce(&live, &expiry, &evidence, &policy)
        .expect("T09 preserves committed pane")
        .next;
    assert_eq!(stale.pane.as_ref(), Some(&original));
    let (event, mut evidence, policy) = inputs(
        &stale,
        Kind::RegistrationVerified,
        Actor::Watcher,
        "qualified-stale-pane-reverification",
    );
    qualify_pane(&stale, &mut evidence, &changed);
    evidence.clock.as_mut().expect("current clock").now_ms = lease.ends_at_ms;
    let mut missing = evidence.clone();
    missing.pane = None;
    assert_eq!(
        reduce(&stale, &event, &missing, &policy)
            .expect_err("T10 requires actual current pane evidence")
            .code,
        RejectionCode::EvidenceUnknown
    );
    let admitted =
        reduce(&stale, &event, &evidence, &policy).expect("T10 binds only qualified current pane");
    assert_move(
        &admitted,
        Status::Live,
        &[F::AdmitLive, F::RenewRegistrationLease],
        &[O::RegistrationVerified],
    );
    assert_eq!(admitted.next.pane.as_ref(), Some(&changed));
    let mut world = ReplacementWorld::new(live);
    world.observe(true);
    world.cancel();
    assert_eq!(world.old.pane.as_ref(), Some(&original));
    let (event, mut evidence, policy) = world.inputs(
        false,
        Kind::RegistrationClaimed,
        Actor::Operator,
        "qualified-cancelled-claim-pane",
    );
    qualify_pane(&world.old, &mut evidence, &changed);
    let mut missing = evidence.clone();
    missing.pane = None;
    assert_eq!(
        reduce(&world.old, &event, &missing, &policy)
            .expect_err("T16 cancellation does not supply current pane authority")
            .code,
        RejectionCode::EvidenceUnknown
    );
    let restored = reduce(&world.old, &event, &evidence, &policy)
        .expect("T16 needs actual cancellation plus qualified current original pane");
    assert_move(
        &restored,
        Status::Live,
        &[
            F::RemoveFence,
            F::AdmitLive,
            F::RenewRegistrationLease,
            F::FinishReplacementCancellation,
        ],
        &[O::RegistrationClaimed],
    );
    assert_eq!(restored.next.pane.as_ref(), Some(&changed));
    assert_eq!(restored.next.binding.native, world.old.binding.native);
    assert_eq!(restored.next.binding.queue, world.old.binding.queue);
}

/// Controlled owner readbacks are materialized only from the preceding real
/// reducer outputs. The world's hold/token ledger follows explicit effects;
/// it never promotes a candidate by constructing a Live fixture.
struct ReplacementWorld {
    old: State,
    candidate: State,
    intent: Option<ReplacementIntent>,
    hold: Option<ReplacementAdmissionHold>,
    revoked: Vec<GenerationRef>,
    now: i64,
}

impl ReplacementWorld {
    fn new(old: State) -> Self {
        let now = old
            .deadlines()
            .map(|deadline| deadline.started.now_ms)
            .max()
            .unwrap_or(1000);
        let mut candidate = bare_absent();
        candidate.binding.identity.id = "successor-registration".into();
        candidate.binding.native = native("successor");
        candidate.binding.queue = "session/test/successor".parse().expect("candidate queue");
        seed_empty_journal(&candidate);
        for (kind, actor, expected, effects, emitted) in [
            (
                Kind::RegistrationRequested,
                Actor::NativeHook,
                Status::Pending,
                &[F::PersistRequest, F::StartVerificationDeadline][..],
                &[][..],
            ),
            (
                Kind::RegistrationVerified,
                Actor::Watcher,
                Status::Verified,
                &[F::BindRegistration, F::CancelVerificationDeadline][..],
                &[O::RegistrationVerified][..],
            ),
        ] {
            let (event, mut evidence, policy) =
                inputs(&candidate, kind, actor, &format!("candidate-{kind:?}"));
            evidence.clock.as_mut().expect("current owner time").now_ms = now;
            evidence
                .address_index
                .as_mut()
                .expect("complete index")
                .live = if old.binding.status == Status::Live {
                vec![old.binding.clone()]
            } else {
                Vec::new()
            };
            let result =
                reduce(&candidate, &event, &evidence, &policy).expect("genuine candidate producer");
            assert_move(&result, expected, effects, emitted);
            candidate = result.next;
        }
        Self {
            old,
            candidate,
            intent: None,
            hold: None,
            revoked: Vec::new(),
            now,
        }
    }

    fn inputs(
        &self,
        candidate: bool,
        kind: Kind,
        actor: Actor,
        label: &str,
    ) -> (Event, Evidence, Policy) {
        let state = if candidate {
            &self.candidate
        } else {
            &self.old
        };
        let (mut event, mut evidence, policy) = inputs(state, kind, actor, label);
        evidence.clock.as_mut().expect("owning clock").now_ms = self.now;
        if matches!(
            kind,
            Kind::ReplacementCancelled | Kind::RegistrationReplaced
        ) {
            event.replacement = self.intent.as_ref().map(|intent| intent.request.clone());
        }
        let index = evidence
            .address_index
            .as_mut()
            .expect("complete owner index");
        index.live = [&self.old, &self.candidate]
            .into_iter()
            .filter(|state| state.binding.status == Status::Live)
            .map(|state| state.binding.clone())
            .collect();
        index.hold = self.hold.clone();
        index.revoked = self.revoked.clone();
        evidence.replacement = Some(ReplacementReadback {
            reference: reference(state, "relay-owner", "actual-world-intent-cut"),
            intents: self.intent.iter().cloned().collect(),
            old: self.intent.as_ref().map(|_| self.old.binding.clone()),
            old_fence: self.old.fence.clone(),
            candidate: Some(self.candidate.binding.clone()),
            pending: Vec::new(),
        });
        let custody = evidence
            .custody
            .as_mut()
            .expect("complete original custody cut");
        custody.queued = 2;
        custody.in_flight = 1;
        custody.managed = 1;
        custody.fleet = 1;
        custody.native_operations = 1;
        custody.wakes = 1;
        custody.final_acknowledgement = None;
        if self.candidate.binding.status == Status::Live {
            evidence.successor = Some(SuccessorEvidence {
                reference: reference(state, "relay-owner", "actual-successor-live"),
                binding: self.candidate.binding.clone(),
            });
        }
        (event, evidence, policy)
    }

    fn apply(&mut self, candidate: bool, result: Transition) {
        let prior = if candidate {
            &self.candidate
        } else {
            &self.old
        };
        assert_eq!(result.next.binding.native, prior.binding.native);
        assert_eq!(result.next.binding.queue, prior.binding.queue);
        let updated_intent = result
            .effects
            .iter()
            .filter_map(|effect| effect.replacement.as_ref())
            .max_by_key(|intent| intent.revision)
            .cloned();
        if candidate {
            self.candidate = result.next;
        } else {
            self.old = result.next;
        }
        if let Some(intent) = updated_intent {
            if intent.phase == ReplacementPhase::CancelAuthorized
                && !self.revoked.contains(&intent.request.successor.native)
            {
                self.revoked.push(intent.request.successor.native.clone());
            }
            self.intent = Some(intent);
        }
        // The old record projects the same M16-owned intent ledger updated by
        // the candidate's explicit AdmitLive effect; no lifecycle is inferred.
        if let Some(intent) = &self.intent {
            let old_cut = journal(&self.old);
            self.old.replacement = Some(intent.clone());
            JOURNALS.with(|journals| {
                journals
                    .borrow_mut()
                    .insert(snapshot_key(&self.old), old_cut)
            });
        }
        self.hold = self
            .intent
            .as_ref()
            .filter(|intent| {
                matches!(
                    intent.phase,
                    ReplacementPhase::Held
                        | ReplacementPhase::Admitted
                        | ReplacementPhase::CancelAuthorized
                )
            })
            .map(|intent| ReplacementAdmissionHold {
                intent: intent.clone(),
                old: self.old.binding.clone(),
                old_fence: intent.fence.clone(),
            });
        assert!(
            [&self.old, &self.candidate]
                .iter()
                .filter(|state| state.binding.status == Status::Live)
                .count()
                <= 1,
            "every committed observable cut has at most one Live holder"
        );
    }

    fn observation(&self, operator: bool) -> (Event, Evidence, Policy) {
        let actor = if operator {
            Actor::Operator
        } else {
            Actor::Watcher
        };
        let kind = if operator {
            Kind::RegistrationClaimed
        } else {
            Kind::ReplacementObserved
        };
        let (mut event, mut evidence, policy) = self.inputs(
            false,
            kind,
            actor,
            if operator {
                "original-operator-claim"
            } else {
                "original-native-observation"
            },
        );
        let request = ReplacementRequest {
            identity: identity("replacement", "relay-owner", "original-replacement"),
            cause: identity(
                "native_observation",
                "native-owner",
                "original-candidate-observation",
            ),
            old: self.old.binding.clone(),
            successor: self.candidate.binding.clone(),
        };
        let (_, candidate_evidence, _) = inputs(
            &self.candidate,
            Kind::RegistrationVerified,
            Actor::Watcher,
            "independent-candidate-owner-read",
        );
        evidence.replacement_observation = Some(ReplacementObservationEvidence {
            reference: reference(&self.old, "relay-owner", "exact-replacement-observation"),
            request: request.clone(),
            native: candidate_evidence.native.expect("M26 candidate owner"),
            topology: candidate_evidence
                .topology
                .expect("unique candidate topology"),
        });
        evidence.claim.as_mut().expect("operator decision").claimant =
            self.candidate.binding.native.clone();
        event.replacement = Some(request);
        (event, evidence, policy)
    }

    fn observe(&mut self, operator: bool) {
        let (event, evidence, policy) = self.observation(operator);
        let result =
            reduce(&self.old, &event, &evidence, &policy).expect("actual fence/hold producer");
        if operator {
            assert_move(
                &result,
                Status::Displaced,
                &[
                    F::FenceGeneration,
                    F::ReserveReplacementAdmission,
                    F::HoldNewAttempts,
                    F::RequestOpenCustodyRecovery,
                ],
                &[O::RegistrationClaimed],
            );
        } else {
            assert_move(
                &result,
                Status::Unverified,
                &[
                    F::FenceGeneration,
                    F::HoldNewAttempts,
                    F::ReserveReplacementAdmission,
                    F::CancelRelinkDeadline,
                ],
                &[],
            );
        }
        self.apply(false, result);
        assert_eq!(
            self.intent.as_ref().expect("produced intent").phase,
            ReplacementPhase::Held
        );
        assert_eq!(
            self.hold.as_ref().expect("produced reservation").old.status,
            self.old.binding.status
        );
    }

    fn admit(&mut self) {
        let (event, evidence, policy) = self.inputs(
            true,
            Kind::RegistrationRenewed,
            Actor::Watcher,
            "exact-candidate-first-heartbeat",
        );
        let result = reduce(&self.candidate, &event, &evidence, &policy)
            .expect("only original held candidate admits Live");
        assert_move(
            &result,
            Status::Live,
            &[
                F::AdmitLive,
                F::RenewRegistrationLease,
                F::MarkPublicationDirty,
            ],
            &[],
        );
        self.apply(true, result);
        assert_eq!(
            self.intent.as_ref().expect("admission receipt").phase,
            ReplacementPhase::Admitted
        );
    }

    fn cancel_input(&self) -> (Event, Evidence, Policy) {
        let (event, mut evidence, policy) = self.inputs(
            false,
            Kind::ReplacementCancelled,
            Actor::Operator,
            "authorized-original-cancellation",
        );
        let intent = self.intent.as_ref().expect("produced original intent");
        evidence.replacement_cancellation = Some(ReplacementCancellationEvidence {
            reference: reference(&self.old, "operator-owner", "exact-token-cancellation"),
            intent: intent.request.identity.clone(),
            token: intent.token.clone(),
        });
        (event, evidence, policy)
    }

    fn cancel(&mut self) {
        let (event, evidence, policy) = self.cancel_input();
        let result =
            reduce(&self.old, &event, &evidence, &policy).expect("real token revocation producer");
        assert_move(
            &result,
            self.old.binding.status,
            &[F::CancelReplacementAdmission],
            &[],
        );
        self.apply(false, result);
        assert_eq!(
            self.intent.as_ref().expect("cancellation receipt").phase,
            ReplacementPhase::CancelAuthorized
        );
        assert!(self.revoked.contains(&self.candidate.binding.native));
        assert!(self.old.fence.is_some());
    }

    fn expire_old(&mut self) {
        let original = self
            .old
            .binding
            .lease
            .clone()
            .expect("T05-produced old lease");
        self.now = original.ends_at_ms;
        let (mut event, evidence, policy) = self.inputs(
            false,
            Kind::RegistrationDeadlineElapsed,
            Actor::Clock,
            "held-old-original-lease-expiry",
        );
        event.deadline = Some(original.identity);
        let result = reduce(&self.old, &event, &evidence, &policy)
            .expect("existing original P15 expiry preserves hold");
        assert_move(
            &result,
            Status::Stale,
            &[
                F::HoldNewAttempts,
                F::RequestOpenCustodyRecovery,
                F::StartStaleAge,
            ],
            &[O::RegistrationExpired],
        );
        self.apply(false, result);
    }

    fn final_input(&self) -> (Event, Evidence, Policy) {
        self.inputs(
            false,
            Kind::RegistrationReplaced,
            Actor::Watcher,
            "actual-successor-live-observed",
        )
    }

    fn finish(&mut self) {
        let (event, evidence, policy) = self.final_input();
        let result = reduce(&self.old, &event, &evidence, &policy)
            .expect("actual successor Live permits final replacement");
        assert_move(
            &result,
            Status::Replaced,
            &[
                F::FenceGeneration,
                F::CancelRegistrationDeadlines,
                F::RequestSuccessorCustody,
                F::CompleteReplacementIntent,
            ],
            &[O::RegistrationReplaced],
        );
        self.apply(false, result);
        assert_eq!(
            self.intent.as_ref().expect("finality receipt").phase,
            ReplacementPhase::Completed
        );
        assert!(self.hold.is_none());
    }
}

fn at(status: Status) -> State {
    let absent = absent();
    if status == Status::Absent {
        return absent;
    }
    let pending = step(
        &absent,
        Kind::RegistrationRequested,
        Actor::NativeHook,
        "original-e112",
    );
    if status == Status::Pending {
        return pending;
    }
    if status == Status::Pruned {
        let (mut event, mut evidence, policy) = inputs(
            &pending,
            Kind::VerificationDeadlineElapsed,
            Actor::Clock,
            "initial-expiry",
        );
        event.deadline = Some(
            pending
                .clocks
                .verification
                .as_ref()
                .expect("current original P17")
                .identity
                .clone(),
        );
        evidence.clock.as_mut().expect("clock").now_ms = pending
            .clocks
            .verification
            .as_ref()
            .expect("current original P17")
            .ends_at_ms;
        return reduce(&pending, &event, &evidence, &policy)
            .expect("pending expiry")
            .next;
    }
    let verified = step(
        &pending,
        Kind::RegistrationVerified,
        Actor::Watcher,
        "initial-verification",
    );
    if status == Status::Verified {
        return verified;
    }
    let live = step(
        &verified,
        Kind::RegistrationRenewed,
        Actor::Watcher,
        "initial-heartbeat",
    );
    match status {
        Status::Live => live,
        Status::Unverified => step(
            &live,
            Kind::DirectoryRefreshFailed,
            Actor::Watcher,
            "initial-loss",
        ),
        Status::Stale => {
            let (mut event, mut evidence, policy) = inputs(
                &live,
                Kind::RegistrationDeadlineElapsed,
                Actor::Clock,
                "initial-registration-expiry",
            );
            let lease = live.binding.lease.as_ref().expect("produced lease");
            event.deadline = Some(lease.identity.clone());
            evidence.clock.as_mut().expect("clock").now_ms = lease.ends_at_ms;
            reduce(&live, &event, &evidence, &policy)
                .expect("lease expiry")
                .next
        }
        Status::Relinking => {
            let (event, mut evidence, policy) = inputs(
                &live,
                Kind::DirectoryPublished,
                Actor::Watcher,
                "initial-move",
            );
            evidence.topology.as_mut().expect("topology").holders[0].address = moved_address();
            reduce(&live, &event, &evidence, &policy)
                .expect("move observation")
                .next
        }
        Status::Displaced => {
            let mut world = ReplacementWorld::new(live);
            world.observe(true);
            world.old
        }
        Status::Retired => step(
            &live,
            Kind::RegistrationRetired,
            Actor::Watcher,
            "initial-retirement",
        ),
        Status::Replaced => {
            let mut world = ReplacementWorld::new(live);
            world.observe(false);
            world.admit();
            world.finish();
            world.old
        }
        Status::Absent | Status::Pending | Status::Verified | Status::Pruned => {
            unreachable!("earlier fixture returns")
        }
    }
}

fn case(row: u8, status: Status, kind: Kind, actor: Actor) -> (State, Event, Evidence, Policy) {
    if matches!(row, 14..=16 | 18) || (row == 19 && status == Status::Displaced) {
        let start = if row == 18 && kind == Kind::ReplacementObserved {
            at(status)
        } else {
            at(Status::Live)
        };
        let mut world = ReplacementWorld::new(start);
        if row == 14 || (row == 18 && kind == Kind::ReplacementObserved) {
            let (event, evidence, policy) = world.observation(row == 14);
            return (world.old, event, evidence, policy);
        }
        world.observe(matches!(row, 15 | 16 | 19));
        if status == Status::Stale {
            world.expire_old();
        }
        if row == 16 || row == 19 {
            world.cancel();
        } else {
            world.admit();
        }
        let (event, evidence, policy) =
            world.inputs(false, kind, actor, &format!("row-{row}-current-cut"));
        return (world.old, event, evidence, policy);
    }
    let state = at(status);
    let (mut event, mut evidence, policy) = inputs(
        &state,
        kind,
        actor,
        &format!("row-{row}-{kind:?}-{actor:?}"),
    );
    match row {
        2 => {
            evidence
                .start
                .as_mut()
                .expect("start")
                .request
                .correlation
                .id = "known-wrong-origin".into();
        }
        4 | 9 | 13 => {
            let purpose = match row {
                4 => ClockPurpose::Verification,
                9 => ClockPurpose::Registration,
                13 => ClockPurpose::Relink,
                _ => unreachable!(),
            };
            let deadline = state
                .deadlines()
                .find(|clock| clock.purpose == purpose && clock.ended_by.is_none())
                .expect("produced original clock");
            event.deadline = Some(deadline.identity.clone());
            evidence.clock.as_mut().expect("clock").now_ms = deadline.ends_at_ms;
        }
        11 | 12 => {
            evidence.topology.as_mut().expect("topology").holders[0].address = moved_address();
            evidence
                .address_index
                .as_mut()
                .expect("address index")
                .address = moved_address();
            evidence
                .address_index
                .as_mut()
                .expect("address index")
                .live
                .clear();
        }
        17 => {
            let (end_event, mut end_evidence, _) = inputs(
                &state,
                Kind::NativeSessionEnded,
                Actor::NativeOwner,
                "displaced-native-end",
            );
            let end = identity("native_end", "native-owner", "displaced-end-observation");
            end_evidence.native.as_mut().expect("native").ended = Some(end.clone());
            let deadline =
                registration::displaced_wait_deadline(&state, &end_event, &end_evidence, &policy)
                    .expect("qualified separate displaced wait");
            event.deadline = Some(deadline.identity.clone());
            evidence.native.as_mut().expect("native").ended = Some(end.clone());
            evidence.clock.as_mut().expect("clock").now_ms = deadline.ends_at_ms;
            evidence.displaced_wait = Some(DisplacedWaitEvidence {
                reference: reference(&state, "relay-owner", "displaced-clock-readback"),
                end,
                deadline,
            });
        }
        20 => {
            evidence.native.as_mut().expect("native").ended =
                Some(identity("native_end", "native-owner", "exact-native-end"));
        }
        21 | 22 => {
            evidence.clock.as_mut().expect("clock").now_ms = state
                .deadlines()
                .find(|clock| clock.purpose == ClockPurpose::Stale && clock.ended_by.is_none())
                .expect("T09 stale start")
                .ends_at_ms;
            if row == 22 {
                evidence.custody.as_mut().expect("custody").wakes = 1;
            }
        }
        24 => {
            event.native = native("old-session");
        }
        1 if kind == Kind::PolicyResolved => {
            let (original, mut original_evidence, mut original_policy) = inputs(
                &state,
                Kind::RegistrationRequested,
                actor,
                "unresolved-original",
            );
            original_policy.verification = None;
            let refusal = reduce(&state, &original, &original_evidence, &original_policy)
                .expect_err("missing P17");
            hold_admission(
                &state,
                registration::unresolved_admission(
                    &state,
                    &original,
                    &original_evidence,
                    &original_policy,
                    &refusal,
                )
                .expect("qualified held original"),
            );
            event.request = Some(request(&state, &policy));
            original_evidence.start.as_mut().expect("start").request =
                event.request.clone().expect("request");
            evidence.start = original_evidence.start;
            let resolution = reference(&state, "policy-owner", "separate-policy-resolution");
            event.resolution = Some(resolution.identity.clone());
            evidence.resolution = Some(ResolutionEvidence {
                reference: resolution,
                original: event.request.as_ref().expect("request").original.clone(),
            });
        }
        _ => {}
    }
    bind_journal_cut(&state, &event, &mut evidence);
    (state, event, evidence, policy)
}

struct Oracle {
    row: u8,
    target: Option<Status>,
    effects: &'static [F],
    emissions: &'static [O],
}

fn oracles() -> Vec<Oracle> {
    vec![
        Oracle {
            row: 1,
            target: Some(Status::Pending),
            effects: &[F::PersistRequest, F::StartVerificationDeadline],
            emissions: &[],
        },
        Oracle {
            row: 2,
            target: None,
            effects: &[F::RefuseRequest],
            emissions: &[],
        },
        Oracle {
            row: 3,
            target: Some(Status::Verified),
            effects: &[F::BindRegistration, F::CancelVerificationDeadline],
            emissions: &[O::RegistrationVerified],
        },
        Oracle {
            row: 4,
            target: Some(Status::Pruned),
            effects: &[F::RemoveRequest, F::ConsumeDeadline],
            emissions: &[O::RegistrationPruned],
        },
        Oracle {
            row: 5,
            target: Some(Status::Live),
            effects: &[
                F::AdmitLive,
                F::RenewRegistrationLease,
                F::MarkPublicationDirty,
            ],
            emissions: &[],
        },
        Oracle {
            row: 6,
            target: Some(Status::Live),
            effects: &[F::RenewRegistrationLease],
            emissions: &[],
        },
        Oracle {
            row: 7,
            target: Some(Status::Unverified),
            effects: &[F::HoldNewAttempts],
            emissions: &[],
        },
        Oracle {
            row: 8,
            target: Some(Status::Live),
            effects: &[F::AdmitLive, F::RenewRegistrationLease],
            emissions: &[O::RegistrationVerified],
        },
        Oracle {
            row: 9,
            target: Some(Status::Stale),
            effects: &[
                F::HoldNewAttempts,
                F::RequestOpenCustodyRecovery,
                F::StartStaleAge,
            ],
            emissions: &[O::RegistrationExpired],
        },
        Oracle {
            row: 10,
            target: Some(Status::Live),
            effects: &[F::AdmitLive, F::RenewRegistrationLease],
            emissions: &[O::RegistrationVerified],
        },
        Oracle {
            row: 11,
            target: Some(Status::Relinking),
            effects: &[F::HoldNewAttempts, F::StartRelinkDeadline],
            emissions: &[],
        },
        Oracle {
            row: 12,
            target: Some(Status::Live),
            effects: &[
                F::UpdatePlace,
                F::CancelRelinkDeadline,
                F::AdmitLive,
                F::RenewRegistrationLease,
            ],
            emissions: &[O::RegistrationRelinked],
        },
        Oracle {
            row: 13,
            target: Some(Status::Unverified),
            effects: &[F::HoldNewAttempts, F::ConsumeDeadline],
            emissions: &[],
        },
        Oracle {
            row: 14,
            target: Some(Status::Displaced),
            effects: &[
                F::FenceGeneration,
                F::ReserveReplacementAdmission,
                F::HoldNewAttempts,
                F::RequestOpenCustodyRecovery,
            ],
            emissions: &[O::RegistrationClaimed],
        },
        Oracle {
            row: 15,
            target: Some(Status::Replaced),
            effects: &[
                F::FenceGeneration,
                F::CancelRegistrationDeadlines,
                F::RequestSuccessorCustody,
                F::CompleteReplacementIntent,
            ],
            emissions: &[O::RegistrationReplaced],
        },
        Oracle {
            row: 16,
            target: Some(Status::Live),
            effects: &[
                F::RemoveFence,
                F::AdmitLive,
                F::RenewRegistrationLease,
                F::FinishReplacementCancellation,
            ],
            emissions: &[O::RegistrationClaimed],
        },
        Oracle {
            row: 17,
            target: Some(Status::Stale),
            effects: &[
                F::HoldNewAttempts,
                F::RequestOpenCustodyRecovery,
                F::StartStaleAge,
            ],
            emissions: &[O::RegistrationExpired],
        },
        Oracle {
            row: 18,
            target: Some(Status::Replaced),
            effects: &[
                F::FenceGeneration,
                F::CancelRegistrationDeadlines,
                F::RequestSuccessorCustody,
                F::CompleteReplacementIntent,
            ],
            emissions: &[O::RegistrationReplaced],
        },
        Oracle {
            row: 19,
            target: Some(Status::Retired),
            effects: &[
                F::FenceGeneration,
                F::FinalizeReplacementAdmission,
                F::CancelRegistrationDeadlines,
                F::RequestRetiredCustody,
            ],
            emissions: &[O::RegistrationRetired],
        },
        Oracle {
            row: 20,
            target: Some(Status::Unverified),
            effects: &[F::HoldNewAttempts],
            emissions: &[],
        },
        Oracle {
            row: 21,
            target: Some(Status::Pruned),
            effects: &[F::RemoveBinding],
            emissions: &[O::RegistrationPruned],
        },
        Oracle {
            row: 22,
            target: None,
            effects: &[F::RefuseCustody],
            emissions: &[],
        },
        Oracle {
            row: 23,
            target: None,
            effects: &[F::ReturnOriginalDisposition],
            emissions: &[],
        },
        Oracle {
            row: 24,
            target: None,
            effects: &[],
            emissions: &[],
        },
    ]
}

fn references(evidence: &Evidence) -> Vec<EvidenceRef> {
    let mut result = vec![
        evidence
            .authority
            .as_ref()
            .expect("authority")
            .reference
            .clone(),
        evidence.start.as_ref().expect("start").reference.clone(),
        evidence.native.as_ref().expect("native").reference.clone(),
        evidence
            .topology
            .as_ref()
            .expect("topology")
            .reference
            .clone(),
        evidence.home.as_ref().expect("home").reference.clone(),
        evidence
            .heartbeat
            .as_ref()
            .expect("heartbeat")
            .reference
            .clone(),
        evidence
            .topology_loss
            .as_ref()
            .expect("loss")
            .reference
            .clone(),
        evidence.claim.as_ref().expect("claim").reference.clone(),
    ];
    if let Some(proof) = &evidence.successor {
        result.push(proof.reference.clone());
    }
    if let Some(proof) = &evidence.fence {
        result.push(proof.reference.clone());
    }
    result.extend([
        evidence
            .retirement
            .as_ref()
            .expect("retirement")
            .reference
            .clone(),
        evidence
            .custody
            .as_ref()
            .expect("custody")
            .reference
            .clone(),
        evidence
            .successor_absence
            .as_ref()
            .expect("absence")
            .reference
            .clone(),
    ]);
    if let Some(proof) = &evidence.resolution {
        result.push(proof.reference.clone());
    }
    result.push(
        evidence
            .address_index
            .as_ref()
            .expect("index")
            .reference
            .clone(),
    );
    if let Some(proof) = &evidence.displaced_wait {
        result.push(proof.reference.clone());
    }
    if let Some(proof) = &evidence.replacement {
        result.push(proof.reference.clone());
    }
    if let Some(proof) = &evidence.replacement_observation {
        result.push(proof.reference.clone());
    }
    if let Some(proof) = &evidence.replacement_cancellation {
        result.push(proof.reference.clone());
    }
    if let Some(proof) = &evidence.pane {
        result.insert(4, proof.reference.clone());
    }
    result
}

fn normalized_oracles() -> Vec<(Oracle, &'static str)> {
    let names = [
        "request",
        "request_invalid",
        "verify",
        "verification_expired",
        "first_heartbeat",
        "heartbeat",
        "topology_lost",
        "reverify",
        "registration_expired",
        "stale_reverify",
        "move_observed",
        "relink",
        "relink_expired",
        "claim",
        "displaced_replaced",
        "reclaim",
        "displaced_ended",
        "replace",
        "retire",
        "native_ended",
        "prune",
        "prune_refused",
        "request_duplicate",
        "stale_evidence",
    ];
    let mut result: Vec<_> = oracles().into_iter().zip(names).collect();
    result.extend([
        (
            Oracle {
                row: 18,
                target: Some(Status::Unverified),
                effects: &[
                    F::FenceGeneration,
                    F::HoldNewAttempts,
                    F::ReserveReplacementAdmission,
                    F::CancelRelinkDeadline,
                ],
                emissions: &[],
            },
            "replacement_observed",
        ),
        (
            Oracle {
                row: 18,
                target: None,
                effects: &[F::CancelReplacementAdmission],
                emissions: &[],
            },
            "replacement_cancel_authorized",
        ),
        (
            Oracle {
                row: 8,
                target: Some(Status::Live),
                effects: &[
                    F::RemoveFence,
                    F::AdmitLive,
                    F::RenewRegistrationLease,
                    F::FinishReplacementCancellation,
                ],
                emissions: &[O::RegistrationVerified],
            },
            "replacement_reverified",
        ),
        (
            Oracle {
                row: 10,
                target: Some(Status::Live),
                effects: &[
                    F::RemoveFence,
                    F::AdmitLive,
                    F::RenewRegistrationLease,
                    F::FinishReplacementCancellation,
                ],
                emissions: &[O::RegistrationVerified],
            },
            "stale_replacement_reverified",
        ),
    ]);
    result
}

fn variant_case(
    oracle: &Oracle,
    variant: &str,
    status: Status,
    kind: Kind,
    actor: Actor,
) -> (State, Event, Evidence, Policy) {
    if matches!(
        variant,
        "replacement_cancel_authorized" | "replacement_reverified" | "stale_replacement_reverified"
    ) {
        let mut world = ReplacementWorld::new(at(Status::Live));
        world.observe(status == Status::Displaced);
        if status == Status::Stale {
            world.expire_old();
        }
        if variant == "replacement_cancel_authorized" {
            let (event, evidence, policy) = world.cancel_input();
            return (world.old, event, evidence, policy);
        }
        world.cancel();
        let (event, evidence, policy) =
            world.inputs(false, kind, actor, "qualified-original-revalidation");
        return (world.old, event, evidence, policy);
    }
    case(oracle.row, status, kind, actor)
}

#[test]
#[trace("FR-1576-AC-1", "FR-1576-AC-2", "FR-1576-AC-4")]
fn every_runtime_row_variant_matches_independent_state_effect_and_emission_oracles() {
    let table = registration::operating_table().expect("pinned closed production table");
    let independent = normalized_oracles();
    assert_eq!(table.rows.len(), independent.len());
    for (oracle, variant) in independent {
        let source = format!("M16-T{:02}", oracle.row);
        let row = table
            .rows
            .iter()
            .find(|row| row.source == source && row.id == variant)
            .expect("every independent source exists");
        for status in &row.from {
            for kind in &row.events {
                for actor in &row.actors {
                    let (state, event, evidence, policy) =
                        variant_case(&oracle, variant, *status, *kind, *actor);
                    let result =
                        reduce(&state, &event, &evidence, &policy).unwrap_or_else(|error| {
                            panic!("{source}/{status:?}/{kind:?}/{actor:?}: {error:?}")
                        });
                    assert_eq!(
                        result.next.binding.status,
                        oracle.target.unwrap_or(*status),
                        "{source}"
                    );
                    assert_eq!(
                        result
                            .effects
                            .iter()
                            .map(|effect| effect.kind)
                            .collect::<Vec<_>>(),
                        oracle.effects,
                        "{source}"
                    );
                    assert_eq!(
                        result
                            .emissions
                            .iter()
                            .map(|event| event.kind)
                            .collect::<Vec<_>>(),
                        oracle.emissions,
                        "{source}"
                    );
                    assert_eq!(
                        result.next.binding.native, state.binding.native,
                        "{source} must preserve M26 generation"
                    );
                    assert_eq!(
                        result.next.binding.queue, state.binding.queue,
                        "{source} must preserve native queue"
                    );
                    assert_eq!(
                        result.next.binding.address,
                        if oracle.row == 12 {
                            moved_address()
                        } else {
                            state.binding.address.clone()
                        }
                    );
                    assert_eq!(
                        result.evidence,
                        references(&evidence),
                        "{source} must carry exact attributable source records"
                    );
                    assert_eq!(result.source, source);
                    assert_eq!(result.variant, row.id);
                    assert!(!result.replay);
                    for effect in &result.effects {
                        assert_eq!(effect.binding, result.next.binding);
                        assert_eq!(effect.evidence, result.evidence);
                    }
                    for emission in &result.emissions {
                        assert_eq!(emission.binding, result.next.binding);
                        assert_eq!(emission.evidence, result.evidence);
                        assert_eq!(emission.cause, event.identity);
                    }
                    // Guard alternatives have independent original-ledger cuts.
                    // An accepted no-lifecycle input already owns this ID and
                    // must replay rather than re-evaluate changed evidence.
                    let (false_state, false_event, mut false_evidence, false_policy) =
                        variant_case(&oracle, variant, *status, *kind, *actor);
                    false_evidence
                        .authority
                        .as_mut()
                        .expect("authority")
                        .actor
                        .id = "another-producer".into();
                    assert_eq!(
                        reduce(&false_state, &false_event, &false_evidence, &false_policy)
                            .expect_err("false actor cannot authorize effects")
                            .code,
                        RejectionCode::Blocked,
                        "{source}"
                    );
                    let (unknown_state, unknown_event, mut unknown_evidence, unknown_policy) =
                        variant_case(&oracle, variant, *status, *kind, *actor);
                    unknown_evidence.authority = None;
                    assert_eq!(
                        reduce(
                            &unknown_state,
                            &unknown_event,
                            &unknown_evidence,
                            &unknown_policy
                        )
                        .expect_err("unknown actor cannot authorize effects")
                        .code,
                        RejectionCode::EvidenceUnknown,
                        "{source}"
                    );
                }
            }
        }
    }
}

#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4")]
fn different_event_ids_for_one_business_request_preserve_all_seven_current_nonterminal_states() {
    for status in [
        Status::Pending,
        Status::Verified,
        Status::Live,
        Status::Unverified,
        Status::Relinking,
        Status::Displaced,
        Status::Stale,
    ] {
        let state = at(status);
        let original = admission(&state).expect("canonical original admission");
        let (first, evidence, policy) = inputs(
            &state,
            Kind::RegistrationRequested,
            Actor::NativeHook,
            "retry-one",
        );
        let result = reduce(&state, &first, &evidence, &policy).expect("same business request");
        assert_eq!(result.next.binding, state.binding);
        assert_eq!(
            result.next.deadlines().collect::<Vec<_>>(),
            state.deadlines().collect::<Vec<_>>()
        );
        assert_eq!(result.next.fence, state.fence);
        assert_eq!(result.original, Some(original.clone()));
        assert_eq!(
            result.disposition,
            original
                .disposition
                .clone()
                .expect("original admission disposition")
        );
        assert_eq!(
            result
                .effects
                .iter()
                .map(|effect| effect.kind)
                .collect::<Vec<_>>(),
            [F::ReturnOriginalDisposition]
        );
        assert!(result.emissions.is_empty());
        assert!(
            result
                .effects
                .iter()
                .all(|effect| effect.deadline.is_none())
        );
        let (second, evidence, _) = inputs(
            &result.next,
            Kind::RegistrationRequested,
            Actor::NativeHook,
            "retry-two",
        );
        assert_ne!(first.identity, second.identity);
        let again =
            reduce(&result.next, &second, &evidence, &policy).expect("second distinct delivery");
        assert_eq!(again.next.binding, state.binding);
        assert_eq!(
            again.next.deadlines().collect::<Vec<_>>(),
            state.deadlines().collect::<Vec<_>>()
        );
        assert_eq!(again.original, Some(original));
        assert_eq!(again.disposition, result.disposition);
        assert!(again.emissions.is_empty());
        for change in ["home", "correlation", "original", "topology", "address"] {
            let mut changed = second.clone();
            changed.identity.id = format!("changed-{change}");
            let payload = changed.request.as_mut().expect("E112 payload");
            match change {
                "home" => payload.declared_home = "/other/home".into(),
                "correlation" => payload.correlation.id = "other".into(),
                "original" => payload.original.id = "other".into(),
                "topology" => payload.topology.id = "other".into(),
                "address" => payload.address = moved_address(),
                _ => unreachable!(),
            }
            assert_eq!(
                reduce(&result.next, &changed, &evidence, &policy)
                    .expect_err("immutable business payload conflict")
                    .code,
                RejectionCode::IdentityConflict
            );
        }
    }
}

#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4")]
fn t01_clock_survives_replay_restart_and_lost_ack_then_exact_t04_consumes_it() {
    let state = absent();
    let (event, evidence, policy) = inputs(
        &state,
        Kind::RegistrationRequested,
        Actor::NativeHook,
        "original-clock-request",
    );
    let accepted = reduce(&state, &event, &evidence, &policy).expect("T01");
    let original = accepted
        .next
        .clocks
        .verification
        .as_ref()
        .expect("current original P17")
        .clone();
    assert_eq!(original.purpose, ClockPurpose::Verification);
    assert_eq!(original.start_event, event.identity);
    assert_eq!(original.start_revision, accepted.next.binding.revision);
    assert_eq!(original.started.now_ms, 1000);
    assert_eq!(original.ends_at_ms, 1100);
    assert_eq!(original.generation, Some(event.native.clone()));
    let recovered: State = serde_json::from_str(
        &serde_json::to_string(&accepted.next).expect("serialize owning state"),
    )
    .expect("restart readback");
    let mut later = evidence.clone();
    later.clock.as_mut().expect("clock").now_ms = 1099;
    let replay =
        reduce(&recovered, &event, &later, &policy).expect("lost-ack exact original readback");
    assert!(replay.replay);
    assert_eq!(replay.next, recovered);
    assert!(replay.effects.is_empty());
    assert!(replay.emissions.is_empty());
    let (mut expiry, mut expiry_evidence, _) = inputs(
        &recovered,
        Kind::VerificationDeadlineElapsed,
        Actor::Clock,
        "exact-expiry",
    );
    expiry.deadline = Some(original.identity.clone());
    expiry_evidence.clock.as_mut().expect("clock").now_ms = 1099;
    assert_eq!(
        reduce(&recovered, &expiry, &expiry_evidence, &policy)
            .expect_err("premature clock")
            .code,
        RejectionCode::Blocked
    );
    expiry_evidence.clock.as_mut().expect("clock").now_ms = 1100;
    let expired =
        reduce(&recovered, &expiry, &expiry_evidence, &policy).expect("T04 exact persisted clock");
    assert_eq!(expired.next.binding.status, Status::Pruned);
    assert_eq!(expired.emissions[0].kind, O::RegistrationPruned);
    let consumed = expired
        .clock_changes
        .iter()
        .find(|clock| clock.identity == original.identity)
        .expect("canonical exact consumed P17");
    assert!(expired.next.clocks.verification.is_none());
    assert_eq!(consumed.identity, original.identity);
    assert_eq!(consumed.started, original.started);
    assert_eq!(consumed.ends_at_ms, original.ends_at_ms);
    assert_eq!(consumed.ended_by, Some(expiry.identity));
}

#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4")]
fn cancelled_verification_and_relink_expiry_cannot_prune_or_move_current_binding() {
    for (start, verify, deadline_kind, purpose) in [
        (
            Status::Pending,
            Kind::RegistrationVerified,
            Kind::VerificationDeadlineElapsed,
            ClockPurpose::Verification,
        ),
        (
            Status::Relinking,
            Kind::RegistrationRelinked,
            Kind::RelinkDeadlineElapsed,
            ClockPurpose::Relink,
        ),
    ] {
        let state = at(start);
        let row = if start == Status::Pending { 3 } else { 12 };
        let (_, event, evidence, policy) = case(row, start, verify, Actor::Watcher);
        let accepted = reduce(&state, &event, &evidence, &policy).expect("verified cancellation");
        let original = state
            .deadlines()
            .find(|clock| clock.purpose == purpose && clock.ended_by.is_none())
            .expect("produced clock");
        let cancelled = accepted
            .clock_changes
            .iter()
            .find(|clock| clock.identity == original.identity)
            .expect("canonical closure retains original clock");
        assert_eq!(cancelled.ended_by, Some(event.identity));
        assert_eq!(cancelled.started, original.started);
        let (mut late, mut evidence, _) = inputs(
            &accepted.next,
            deadline_kind,
            Actor::Clock,
            "cancelled-late-expiry",
        );
        late.deadline = Some(original.identity.clone());
        evidence.clock.as_mut().expect("clock").now_ms = original.ends_at_ms + 1;
        assert_eq!(
            reduce(&accepted.next, &late, &evidence, &policy)
                .expect_err("cancelled expiry has no current lifecycle edge")
                .code,
            RejectionCode::NoApplicableTransition
        );
    }
}

#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4")]
fn missing_policy_holds_original_admission_and_only_separate_resolution_starts_pending() {
    let state = absent();
    let (original, evidence, mut policy) = inputs(
        &state,
        Kind::RegistrationRequested,
        Actor::NativeHook,
        "unapproved-request",
    );
    policy.verification = None;
    let diagnostic =
        reduce(&state, &original, &evidence, &policy).expect_err("P17 remains unknown");
    assert_eq!(diagnostic.code, RejectionCode::EvidenceUnknown);
    assert!(state.deadlines().next().is_none());
    assert_eq!(state.binding.status, Status::Absent);
    hold_admission(
        &state,
        registration::unresolved_admission(&state, &original, &evidence, &policy, &diagnostic)
            .expect("verified original can reserve held admission"),
    );
    let (retry, retry_evidence, approved) = inputs(
        &state,
        Kind::RegistrationRequested,
        Actor::NativeHook,
        "new-delivery-after-policy-arrived",
    );
    assert_eq!(
        reduce(&state, &retry, &retry_evidence, &approved)
            .expect_err("ordinary retry cannot resume admission"),
        diagnostic
    );
    let (mut resolution, mut proof, _) = inputs(
        &state,
        Kind::PolicyResolved,
        Actor::NativeHook,
        "policy-resolved",
    );
    let reference = reference(&state, "policy-owner", "approved-resolution");
    resolution.resolution = Some(reference.identity.clone());
    proof.resolution = Some(ResolutionEvidence {
        reference,
        original: admission(&state)
            .expect("held original")
            .request
            .original
            .clone(),
    });
    proof.clock.as_mut().expect("clock").now_ms = 5000;
    let accepted = reduce(&state, &resolution, &proof, &approved)
        .expect("separately authorized original resolution");
    assert_eq!(accepted.next.binding.status, Status::Pending);
    assert_eq!(
        accepted
            .next
            .clocks
            .verification
            .as_ref()
            .expect("current original P17")
            .started
            .now_ms,
        5000
    );
    assert_eq!(
        accepted
            .next
            .clocks
            .verification
            .as_ref()
            .expect("current original P17")
            .ends_at_ms,
        5100
    );
    assert_eq!(
        accepted
            .next
            .clocks
            .verification
            .as_ref()
            .expect("current original P17")
            .start_event,
        resolution.identity
    );
    assert_eq!(
        accepted
            .original
            .as_ref()
            .expect("retained refused original")
            .original_event
            .identity,
        original.identity
    );
    let mut untrusted = evidence.clone();
    untrusted.authority = None;
    assert_eq!(
        registration::unresolved_admission(&absent(), &original, &untrusted, &policy, &diagnostic)
            .expect_err("unauthenticated producer cannot reserve business key")
            .code,
        RejectionCode::EvidenceUnknown
    );
}

#[test]
#[trace("FR-1576-AC-4")]
fn replay_conflict_stale_revision_and_terminal_states_never_resurrect() {
    let pending = at(Status::Pending);
    let original = admission(&pending)
        .expect("canonical admission")
        .original_event;
    let (_, evidence, policy) = inputs(
        &pending,
        Kind::RegistrationRequested,
        Actor::NativeHook,
        "unrelated",
    );
    let mut changed = original.clone();
    changed.request.as_mut().expect("request").declared_home = "/changed".into();
    assert_eq!(
        reduce(&pending, &changed, &evidence, &policy)
            .expect_err("same event changed bytes")
            .code,
        RejectionCode::IdentityConflict
    );
    let (mut stale, evidence, _) = inputs(
        &pending,
        Kind::RegistrationVerified,
        Actor::Watcher,
        "stale-revision",
    );
    stale.expected_revision = 0;
    assert_eq!(
        reduce(&pending, &stale, &evidence, &policy)
            .expect_err("CAS stale revision")
            .code,
        RejectionCode::StaleRevision
    );
    for status in [Status::Replaced, Status::Retired, Status::Pruned] {
        let terminal = at(status);
        for kind in [
            Kind::RegistrationRequested,
            Kind::RegistrationVerified,
            Kind::RegistrationRenewed,
            Kind::RegistrationRelinked,
        ] {
            let actor = if kind == Kind::RegistrationRequested {
                Actor::NativeHook
            } else {
                Actor::Watcher
            };
            let (event, proof, policy) = inputs(&terminal, kind, actor, "terminal-new-input");
            let refusal = reduce(&terminal, &event, &proof, &policy)
                .expect_err("terminal current evidence cannot resurrect");
            assert!(matches!(
                refusal.code,
                RejectionCode::NoApplicableTransition | RejectionCode::Blocked
            ));
        }
        let (mut event, evidence, policy) = inputs(
            &terminal,
            Kind::RegistrationVerified,
            Actor::Watcher,
            "known-old-terminal-input",
        );
        event.native = native("old-session");
        let ignored =
            reduce(&terminal, &event, &evidence, &policy).expect("T24 terminal stale evidence");
        assert_eq!(ignored.next.binding, terminal.binding);
        assert!(ignored.effects.is_empty());
        assert!(ignored.emissions.is_empty());
    }
}

#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4")]
fn missing_or_foreign_clock_generation_home_and_custody_never_authorize_effects() {
    let (state, event, mut evidence, policy) = case(
        3,
        Status::Pending,
        Kind::RegistrationVerified,
        Actor::Watcher,
    );
    evidence.home.as_mut().expect("home").process =
        identity("process", "native-owner", "foreign-process");
    assert_eq!(
        reduce(&state, &event, &evidence, &policy)
            .expect_err("foreign native home")
            .code,
        RejectionCode::Blocked
    );
    evidence.home = None;
    assert_eq!(
        reduce(&state, &event, &evidence, &policy)
            .expect_err("unqualified home")
            .code,
        RejectionCode::EvidenceUnknown
    );
    let (state, event, mut evidence, policy) = case(
        4,
        Status::Pending,
        Kind::VerificationDeadlineElapsed,
        Actor::Clock,
    );
    evidence.clock.as_mut().expect("clock").domain = "another-clock-domain".into();
    assert_eq!(
        reduce(&state, &event, &evidence, &policy)
            .expect_err("original durable clock domain required")
            .code,
        RejectionCode::EvidenceUnknown
    );
    let no_producer = state.clone();
    evidence.admission = None;
    evidence.producers.clear();
    evidence.clock.as_mut().expect("clock").domain = "test-durable-clock".into();
    assert_eq!(
        reduce(&no_producer, &event, &evidence, &policy)
            .expect_err("injected expiry lacks canonical T01 producer")
            .code,
        RejectionCode::EvidenceUnknown
    );
    let (state, event, mut evidence, policy) =
        case(21, Status::Stale, Kind::PruneRequested, Actor::Retention);
    evidence.custody = None;
    assert_eq!(
        reduce(&state, &event, &evidence, &policy)
            .expect_err("unknown custody is not empty")
            .code,
        RejectionCode::EvidenceUnknown
    );
    let (_, _, mut evidence, _) = case(21, Status::Stale, Kind::PruneRequested, Actor::Retention);
    evidence
        .custody
        .as_mut()
        .expect("custody")
        .native_operations = 1;
    let refusal =
        reduce(&state, &event, &evidence, &policy).expect("known outstanding custody T22");
    assert_eq!(refusal.next.binding, state.binding);
    assert_eq!(refusal.effects[0].kind, F::RefuseCustody);
    assert!(refusal.emissions.is_empty());
}

#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4")]
fn live_admission_race_and_generation_authority_are_independently_checked() {
    let (state, event, mut evidence, policy) = case(
        5,
        Status::Verified,
        Kind::RegistrationRenewed,
        Actor::Watcher,
    );
    let mut competitor = state.binding.clone();
    competitor.identity.id = "competing-registration".into();
    competitor.native = native("competitor");
    competitor.status = Status::Live;
    evidence
        .address_index
        .as_mut()
        .expect("address cut")
        .live
        .push(competitor);
    assert_eq!(
        reduce(&state, &event, &evidence, &policy)
            .expect_err("two Live address contenders")
            .code,
        RejectionCode::Blocked
    );
    let (state, mut event, mut evidence, mut policy) =
        case(24, Status::Live, Kind::RegistrationRenewed, Actor::Watcher);
    evidence.native = None;
    assert_eq!(
        reduce(&state, &event, &evidence, &policy)
            .expect_err("unknown generation is not stale")
            .code,
        RejectionCode::EvidenceUnknown
    );
    let (_, _, qualified, _) = case(24, Status::Live, Kind::RegistrationRenewed, Actor::Watcher);
    evidence = qualified;
    event.native = native("caller-invented-generation");
    assert_eq!(
        reduce(&state, &event, &evidence, &policy)
            .expect_err("unissued generation grants no renewal")
            .code,
        RejectionCode::Blocked
    );
    let new_state = absent();
    let (new_event, new_proof, _) = inputs(
        &new_state,
        Kind::RegistrationRequested,
        Actor::NativeHook,
        "new-current-subject",
    );
    policy.native_owner = None;
    assert_eq!(
        reduce(&new_state, &new_event, &new_proof, &policy)
            .expect_err("missing external M26 binding")
            .code,
        RejectionCode::EvidenceUnknown
    );
    let mut genuine_new_state = absent();
    genuine_new_state.binding.native = native("genuinely-new-session");
    seed_empty_journal(&genuine_new_state);
    let (new_event, new_proof, policy) = inputs(
        &genuine_new_state,
        Kind::RegistrationRequested,
        Actor::NativeHook,
        "separate-genuine-request",
    );
    let admitted = reduce(&genuine_new_state, &new_event, &new_proof, &policy)
        .expect("independent proven subject can have its own T01");
    assert_eq!(admitted.next.binding.status, Status::Pending);
    assert_eq!(
        admitted.next.binding.native,
        genuine_new_state.binding.native
    );
}

#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4")]
fn displaced_wait_readback_preserves_original_clock_and_requires_separate_policy() {
    let state = at(Status::Displaced);
    let (event, mut evidence, mut policy) = inputs(
        &state,
        Kind::NativeSessionEnded,
        Actor::NativeOwner,
        "native-end",
    );
    let end = identity("native_end", "native-owner", "original-native-end");
    evidence.native.as_mut().expect("native").ended = Some(end.clone());
    let approved_displaced = policy.displaced.clone();
    policy.displaced = None;
    assert_eq!(
        registration::displaced_wait_deadline(&state, &event, &evidence, &policy)
            .expect_err("P16 stale policy cannot stand in for displaced wait")
            .code,
        RejectionCode::EvidenceUnknown
    );
    policy.displaced = approved_displaced;
    let original = registration::displaced_wait_deadline(&state, &event, &evidence, &policy)
        .expect("approved original wait");
    evidence.displaced_wait = Some(DisplacedWaitEvidence {
        reference: reference(&state, "relay-owner", "original-wait-readback"),
        end,
        deadline: original.clone(),
    });
    evidence.clock.as_mut().expect("clock").now_ms = 9999;
    let readback = registration::displaced_wait_deadline(&state, &event, &evidence, &policy)
        .expect("restart readback");
    assert_eq!(readback, original);
    assert_eq!(readback.purpose, ClockPurpose::Displaced);
    assert_eq!(state.binding.status, Status::Displaced);
    assert!(
        state
            .deadlines()
            .all(|clock| clock.purpose != ClockPurpose::Displaced)
    );
}

#[test]
#[trace("FR-1576-AC-1", "FR-1576-AC-4")]
fn closed_payloads_refuse_unknown_fields_and_wrong_kind_payloads() {
    let state = absent();
    let (event, evidence, policy) = inputs(
        &state,
        Kind::RegistrationRequested,
        Actor::NativeHook,
        "closed-payload",
    );
    let encoded = serde_json::to_string(&event).expect("typed event writer");
    let with_unknown = encoded.replacen('{', "{\"unrecognized\":true,", 1);
    assert!(serde_json::from_str::<Event>(&with_unknown).is_err());
    let mut wrong_kind = event;
    wrong_kind.kind = Kind::RegistrationVerified;
    assert_eq!(
        reduce(&state, &wrong_kind, &evidence, &policy)
            .expect_err("typed kind owns payload presence")
            .code,
        RejectionCode::InvalidInput
    );
}

#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4")]
fn actual_old_fence_candidate_admission_and_final_replacement_preserve_one_original_intent() {
    for operator in [false, true] {
        let mut world = ReplacementWorld::new(at(Status::Live));
        let old_binding = world.old.binding.clone();
        let old_deadlines = clock_history(&world.old);
        let old_business = admission(&world.old);
        let (original_event, original_evidence, policy) = world.observation(operator);
        world.observe(operator);
        let original_intent = world.intent.clone().expect("actual original intent");
        assert_eq!(world.old.binding.queue, old_binding.queue);
        assert_eq!(world.old.binding.native, old_binding.native);
        assert_eq!(admission(&world.old), old_business);
        assert_eq!(
            clock_history(&world.old),
            old_deadlines,
            "held admission cannot renew or consume an original attempt/registration clock"
        );
        assert_eq!(world.old.fence, Some(original_intent.fence.clone()));
        assert_eq!(
            world
                .hold
                .as_ref()
                .expect("held exact candidate")
                .intent
                .token,
            original_intent.token
        );
        assert_eq!(world.candidate.binding.status, Status::Verified);
        let recovered: State = serde_json::from_str(
            &serde_json::to_string(&world.old).expect("persisted fence result"),
        )
        .expect("restart old record");
        let replay = reduce(&recovered, &original_event, &original_evidence, &policy)
            .expect("lost fence acknowledgement returns original disposition");
        assert!(replay.replay);
        assert_eq!(replay.next, recovered);
        assert!(replay.effects.is_empty());
        assert!(replay.emissions.is_empty());
        if !operator {
            let mut copy = original_event.clone();
            copy.identity.id = "same-intent-new-transport-event".into();
            copy.expected_revision = world.old.binding.revision;
            let (_, evidence, _) = world.inputs(
                false,
                Kind::ReplacementObserved,
                Actor::Watcher,
                "retry-readback",
            );
            let duplicate = reduce(&world.old, &copy, &evidence, &policy)
                .expect("same replacement business intent returns original outcome");
            assert_eq!(duplicate.next.binding, world.old.binding);
            assert_eq!(duplicate.next.replacement, world.old.replacement);
            assert!(duplicate.effects.is_empty());
            assert!(duplicate.emissions.is_empty());
            copy.replacement
                .as_mut()
                .expect("original intent")
                .successor
                .native = native("changed-candidate");
            assert_eq!(
                reduce(&world.old, &copy, &evidence, &policy)
                    .expect_err("same intent cannot swap candidate")
                    .code,
                RejectionCode::IdentityConflict
            );
        }
        let (early, evidence, policy) = world.final_input();
        assert!(
            reduce(&world.old, &early, &evidence, &policy).is_err(),
            "held candidate is not an actual Live successor"
        );
        for changed in [
            "candidate",
            "generation",
            "token",
            "old-revision",
            "unknown-cut",
            "missing-policy",
        ] {
            let (event, mut evidence, mut policy) = world.inputs(
                true,
                Kind::RegistrationRenewed,
                Actor::Watcher,
                "candidate-negative-admission",
            );
            match changed {
                "candidate" => {
                    evidence
                        .address_index
                        .as_mut()
                        .expect("index")
                        .hold
                        .as_mut()
                        .expect("hold")
                        .intent
                        .request
                        .successor
                        .identity
                        .id = "another-candidate".into()
                }
                "generation" => {
                    evidence.native.as_mut().expect("M26").current = native("another-generation")
                }
                "token" => {
                    evidence
                        .address_index
                        .as_mut()
                        .expect("index")
                        .hold
                        .as_mut()
                        .expect("hold")
                        .intent
                        .token
                        .id = "foreign-token".into()
                }
                "old-revision" => {
                    evidence
                        .replacement
                        .as_mut()
                        .expect("cut")
                        .old
                        .as_mut()
                        .expect("old")
                        .revision += 1
                }
                "unknown-cut" => evidence.replacement = None,
                "missing-policy" => policy.heartbeat = None,
                _ => unreachable!(),
            }
            assert!(
                reduce(&world.candidate, &event, &evidence, &policy).is_err(),
                "{changed} cannot consume held admission"
            );
        }
        world.admit();
        let admitted = world.intent.clone().expect("actual admitted token");
        assert_eq!(admitted.token, original_intent.token);
        assert_eq!(admitted.fence, original_intent.fence);
        assert_eq!(
            world.old.binding.status,
            if operator {
                Status::Displaced
            } else {
                Status::Unverified
            }
        );
        assert_eq!(world.candidate.binding.status, Status::Live);
        let (final_event, final_proof, policy) = world.final_input();
        let mut stale = final_proof.clone();
        stale
            .replacement
            .as_mut()
            .expect("current cut")
            .reference
            .revision -= 1;
        assert_eq!(
            reduce(&world.old, &final_event, &stale, &policy)
                .expect_err("stale finality cut")
                .code,
            RejectionCode::EvidenceUnknown
        );
        world.finish();
        assert_eq!(
            world.old.fence,
            Some(original_intent.fence.clone()),
            "final replacement retains original generation fence"
        );
        let finality = world.intent.as_ref().expect("actual completed intent");
        assert_eq!(finality.request, original_intent.request);
        assert_eq!(finality.token, original_intent.token);
        assert_eq!(finality.fence, original_intent.fence);
        assert_eq!(finality.finality, Some(final_event.identity.clone()));
        let replay = reduce(&world.old, &final_event, &final_proof, &policy)
            .expect("lost final/outbox acknowledgement reads exact original");
        assert!(replay.replay);
        assert!(replay.effects.is_empty());
        assert!(replay.emissions.is_empty());
        assert_eq!(
            replay.disposition,
            recorded(&world.old, &final_event.identity).disposition
        );
        for original in &old_deadlines {
            let retained_history = clock_history(&world.old);
            let retained = retained_history
                .iter()
                .find(|deadline| deadline.identity == original.identity)
                .expect("retained original history");
            assert_eq!(retained.started, original.started);
            assert_eq!(retained.ends_at_ms, original.ends_at_ms);
        }
    }
}

#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4")]
fn produced_cancellation_fences_late_candidate_before_qualified_original_reclaim() {
    for status in [Status::Unverified, Status::Stale, Status::Displaced] {
        let mut world = ReplacementWorld::new(at(Status::Live));
        world.observe(status == Status::Displaced);
        if status == Status::Stale {
            world.expire_old();
        }
        let held = world.intent.clone().expect("original held intent");
        let (mut event, mut evidence, policy) = world.cancel_input();
        evidence
            .replacement_cancellation
            .as_mut()
            .expect("operator cancellation")
            .token
            .id = "wrong-token".into();
        assert!(reduce(&world.old, &event, &evidence, &policy).is_err());
        let (_, mut evidence, _) = world.cancel_input();
        evidence.authority = None;
        assert_eq!(
            reduce(&world.old, &event, &evidence, &policy)
                .expect_err("no operator authority")
                .code,
            RejectionCode::EvidenceUnknown
        );
        event.expected_revision = world.old.binding.revision.saturating_sub(1);
        assert_eq!(
            reduce(&world.old, &event, &evidence, &policy)
                .expect_err("stale cancellation CAS")
                .code,
            RejectionCode::StaleRevision
        );
        world.cancel();
        assert_eq!(world.old.binding.status, status);
        assert_eq!(world.old.fence, Some(held.fence.clone()));
        assert_eq!(
            world
                .hold
                .as_ref()
                .expect("old-address reservation")
                .intent
                .phase,
            ReplacementPhase::CancelAuthorized
        );
        let (late, late_evidence, policy) = world.inputs(
            true,
            Kind::RegistrationRenewed,
            Actor::Watcher,
            "late-candidate-after-cancellation",
        );
        assert_eq!(
            reduce(&world.candidate, &late, &late_evidence, &policy)
                .expect_err("revoked candidate cannot admit before old reclaim")
                .code,
            RejectionCode::Blocked
        );
        let kind = if status == Status::Displaced {
            Kind::RegistrationClaimed
        } else {
            Kind::RegistrationVerified
        };
        let actor = if status == Status::Displaced {
            Actor::Operator
        } else {
            Actor::Watcher
        };
        let (event, evidence, policy) =
            world.inputs(false, kind, actor, "qualified-original-safe-reclaim");
        for absent in ["home", "presence", "P15", "tombstone", "cancellation"] {
            let mut proof = evidence.clone();
            let mut policy = policy.clone();
            match absent {
                "home" => proof.home = None,
                "presence" => proof.heartbeat = None,
                "P15" => policy.heartbeat = None,
                "tombstone" => proof.address_index.as_mut().expect("index").revoked.clear(),
                "cancellation" => {
                    proof
                        .address_index
                        .as_mut()
                        .expect("index")
                        .hold
                        .as_mut()
                        .expect("hold")
                        .intent
                        .cancellation = None
                }
                _ => unreachable!(),
            }
            assert!(
                reduce(&world.old, &event, &proof, &policy).is_err(),
                "missing {absent} cannot reclaim Live"
            );
        }
        let result = reduce(&world.old, &event, &evidence, &policy)
            .expect("actual cancellation + current native/home/presence/P15 admits original");
        assert_move(
            &result,
            Status::Live,
            &[
                F::RemoveFence,
                F::AdmitLive,
                F::RenewRegistrationLease,
                F::FinishReplacementCancellation,
            ],
            if status == Status::Displaced {
                &[O::RegistrationClaimed]
            } else {
                &[O::RegistrationVerified]
            },
        );
        let renewed = result.next.binding.lease.clone().expect("new original P15");
        assert_eq!(renewed.start_event, event.identity);
        assert_eq!(renewed.started.now_ms, world.now);
        world.apply(false, result);
        assert!(world.old.fence.is_none());
        assert!(world.hold.is_none());
        assert_eq!(
            world.intent.as_ref().expect("cancellation finality").phase,
            ReplacementPhase::Cancelled
        );
        assert!(world.revoked.contains(&world.candidate.binding.native));
        let (late, mut evidence, policy) = world.inputs(
            true,
            Kind::RegistrationRenewed,
            Actor::Watcher,
            "late-candidate-new-event-after-release",
        );
        evidence.address_index.as_mut().expect("index").live.clear();
        assert_eq!(reduce(&world.candidate, &late, &evidence, &policy).expect_err("durable revoked generation remains blocked even with apparently empty released index").code, RejectionCode::Blocked);
    }
}

#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4")]
fn relink_with_elapsed_p15_requires_fresh_presence_and_renews_before_live() {
    let live = at(Status::Live);
    let old_lease = live.binding.lease.clone().expect("T05 original P15");
    let (observed, mut topology, mut policy) = inputs(
        &live,
        Kind::DirectoryPublished,
        Actor::Watcher,
        "real-move-observation",
    );
    policy.relink.as_mut().expect("synthetic P17").duration_ms = 1000;
    topology
        .topology
        .as_mut()
        .expect("unique moved holder")
        .holders[0]
        .address = moved_address();
    let moving = reduce(&live, &observed, &topology, &policy).expect("T11 produces separate P17");
    assert_move(
        &moving,
        Status::Relinking,
        &[F::HoldNewAttempts, F::StartRelinkDeadline],
        &[],
    );
    let (event, mut evidence, _) = inputs(
        &moving.next,
        Kind::RegistrationRelinked,
        Actor::Watcher,
        "actual-relink-after-old-p15",
    );
    evidence.clock.as_mut().expect("clock").now_ms = old_lease.ends_at_ms + 1;
    evidence.topology.as_mut().expect("topology").holders[0].address = moved_address();
    evidence
        .address_index
        .as_mut()
        .expect("actual target index")
        .address = moved_address();
    let mut no_presence = evidence.clone();
    no_presence.heartbeat = None;
    assert_eq!(
        reduce(&moving.next, &event, &no_presence, &policy)
            .expect_err("topology alone cannot re-enable expired lease")
            .code,
        RejectionCode::EvidenceUnknown
    );
    let mut no_policy = policy.clone();
    no_policy.heartbeat = None;
    assert_eq!(
        reduce(&moving.next, &event, &evidence, &no_policy)
            .expect_err("no inferred P15")
            .code,
        RejectionCode::EvidenceUnknown
    );
    let result = reduce(&moving.next, &event, &evidence, &policy)
        .expect("current presence + approved P15 completes relink");
    assert_move(
        &result,
        Status::Live,
        &[
            F::UpdatePlace,
            F::CancelRelinkDeadline,
            F::AdmitLive,
            F::RenewRegistrationLease,
        ],
        &[O::RegistrationRelinked],
    );
    assert_eq!(result.next.binding.native, live.binding.native);
    assert_eq!(result.next.binding.queue, live.binding.queue);
    assert_eq!(result.next.binding.address, moved_address());
    let lease = result
        .next
        .binding
        .lease
        .as_ref()
        .expect("T12-produced P15");
    assert_eq!(lease.start_event, event.identity);
    assert_eq!(lease.started.now_ms, old_lease.ends_at_ms + 1);
    assert_ne!(lease.identity, old_lease.identity);
    let (mut late, mut proof, _) = inputs(
        &result.next,
        Kind::RegistrationDeadlineElapsed,
        Actor::Clock,
        "late-old-p15-expiry",
    );
    late.deadline = Some(old_lease.identity);
    proof.clock.as_mut().expect("clock").now_ms = old_lease.ends_at_ms + 2;
    assert_eq!(
        reduce(&result.next, &late, &proof, &policy)
            .expect_err("superseded lease cannot expire renewed binding")
            .code,
        RejectionCode::Blocked
    );
}

#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4")]
fn active_holds_block_retirement_and_prune_until_actual_finality_producers_settle_admission() {
    for operator in [false, true] {
        for admit in [false, true] {
            let mut world = ReplacementWorld::new(at(Status::Live));
            world.observe(operator);
            let (event, mut evidence, policy) = world.inputs(
                false,
                Kind::RegistrationRetired,
                Actor::Watcher,
                "held-retirement-attempt",
            );
            final_custody(&mut evidence);
            assert_eq!(
                reduce(&world.old, &event, &evidence, &policy)
                    .expect_err("empty mail does not settle held admission")
                    .code,
                RejectionCode::Blocked
            );
            if !operator {
                world.expire_old();
                world.now = world
                    .old
                    .deadlines()
                    .find(|clock| clock.purpose == ClockPurpose::Stale && clock.ended_by.is_none())
                    .expect("actual stale clock")
                    .ends_at_ms;
                let (event, mut evidence, policy) = world.inputs(
                    false,
                    Kind::PruneRequested,
                    Actor::Retention,
                    "held-empty-mail-prune",
                );
                final_custody(&mut evidence);
                assert_eq!(
                    reduce(&world.old, &event, &evidence, &policy)
                        .expect_err("T21 cannot manufacture replacement finality")
                        .code,
                    RejectionCode::Blocked
                );
            }
            if admit {
                world.admit();
            } else {
                world.cancel();
            }
            let intent = world
                .intent
                .clone()
                .expect("actual admitted or revoked token");
            let (event, evidence, policy) = world.inputs(
                false,
                Kind::RegistrationRetired,
                Actor::Watcher,
                "qualified-original-retirement",
            );
            let mut unknown = evidence.clone();
            unknown.replacement = None;
            assert_eq!(
                reduce(&world.old, &event, &unknown, &policy)
                    .expect_err("finality owner unreadable")
                    .code,
                RejectionCode::EvidenceUnknown
            );
            let result = reduce(&world.old, &event, &evidence, &policy)
                .expect("actual admitted successor or produced revocation permits T19 finality");
            assert_move(
                &result,
                Status::Retired,
                &[
                    F::FenceGeneration,
                    F::FinalizeReplacementAdmission,
                    F::CancelRegistrationDeadlines,
                    F::RequestRetiredCustody,
                ],
                &[O::RegistrationRetired],
            );
            assert!(
                result
                    .emissions
                    .iter()
                    .all(|event| event.kind != O::RegistrationReplaced)
            );
            world.apply(false, result);
            assert_eq!(
                world.intent.as_ref().expect("retirement finality").phase,
                ReplacementPhase::Finalized
            );
            assert_eq!(
                world
                    .intent
                    .as_ref()
                    .expect("original token preserved")
                    .token,
                intent.token
            );
            assert!(world.hold.is_none());
            if !admit {
                assert!(world.revoked.contains(&world.candidate.binding.native));
                let (late, evidence, policy) = world.inputs(
                    true,
                    Kind::RegistrationRenewed,
                    Actor::Watcher,
                    "late-candidate-after-retirement-finality",
                );
                assert_eq!(
                    reduce(&world.candidate, &late, &evidence, &policy)
                        .expect_err("T19 retains revocation tombstone after release")
                        .code,
                    RejectionCode::Blocked
                );
            }
            let replay = reduce(&world.old, &event, &evidence, &policy)
                .expect("lost finality response readback");
            assert!(replay.replay);
            assert!(replay.effects.is_empty());
            assert!(replay.emissions.is_empty());
        }
    }
}

#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4")]
fn completed_cancellation_then_actual_stale_age_and_custody_gate_t21_t22_without_erasing_tombstone()
{
    let mut world = ReplacementWorld::new(at(Status::Live));
    world.observe(false);
    world.cancel();
    let (event, evidence, policy) = world.inputs(
        false,
        Kind::RegistrationVerified,
        Actor::Watcher,
        "original-revalidated-before-prune",
    );
    let result =
        reduce(&world.old, &event, &evidence, &policy).expect("real cancellation completion");
    assert_move(
        &result,
        Status::Live,
        &[
            F::RemoveFence,
            F::AdmitLive,
            F::RenewRegistrationLease,
            F::FinishReplacementCancellation,
        ],
        &[O::RegistrationVerified],
    );
    world.apply(false, result);
    world.expire_old();
    world.now = world
        .old
        .deadlines()
        .find(|clock| clock.purpose == ClockPurpose::Stale && clock.ended_by.is_none())
        .expect("produced stale age")
        .ends_at_ms;
    let (event, mut evidence, policy) = world.inputs(
        false,
        Kind::PruneRequested,
        Actor::Retention,
        "final-custody-recheck",
    );
    final_custody(&mut evidence);
    evidence
        .custody
        .as_mut()
        .expect("complete M22 cut")
        .in_flight = 1;
    let held =
        reduce(&world.old, &event, &evidence, &policy).expect("known in-flight obligation T22");
    assert_move(&held, Status::Stale, &[F::RefuseCustody], &[]);
    assert_eq!(held.next.binding, world.old.binding);
    let mut settled_evidence = evidence.clone();
    settled_evidence
        .custody
        .as_mut()
        .expect("fresh final custody read")
        .in_flight = 0;
    let replay = reduce(&world.old, &event, &settled_evidence, &policy)
        .expect("accepted T22 retains its canonical original");
    assert!(replay.replay);
    assert_eq!(replay.disposition, held.disposition);
    assert_eq!(replay.next, world.old);
    assert!(
        replay.effects.is_empty() && replay.emissions.is_empty() && replay.clock_changes.is_empty()
    );
    let (unknown_event, mut unknown, _) = world.inputs(
        false,
        Kind::PruneRequested,
        Actor::Retention,
        "foreign-generation-final-custody-cut",
    );
    final_custody(&mut unknown);
    unknown
        .custody
        .as_mut()
        .expect("current in-flight original")
        .in_flight = 1;
    unknown
        .replacement
        .as_mut()
        .expect("actual finality cut")
        .reference
        .generation = Some(native("foreign-native-generation"));
    assert_eq!(
        reduce(&world.old, &unknown_event, &unknown, &policy)
            .expect_err("wrong-generation finality cannot prune")
            .code,
        RejectionCode::EvidenceUnknown
    );
    let (event, mut evidence, policy) = world.inputs(
        false,
        Kind::PruneRequested,
        Actor::Retention,
        "settled-current-final-custody-cut",
    );
    final_custody(&mut evidence);
    let pruned = reduce(&world.old, &event, &evidence, &policy)
        .expect("actual finality + stale age + complete final custody T21");
    assert_move(
        &pruned,
        Status::Pruned,
        &[F::RemoveBinding],
        &[O::RegistrationPruned],
    );
    let finality = world.intent.clone();
    let revoked = world.revoked.clone();
    world.apply(false, pruned);
    assert_eq!(world.intent, finality);
    assert_eq!(world.revoked, revoked);
    let (late, proof, policy) = world.inputs(
        true,
        Kind::RegistrationRenewed,
        Actor::Watcher,
        "late-after-binding-removal",
    );
    assert_eq!(
        reduce(&world.candidate, &late, &proof, &policy)
            .expect_err("binding removal cannot erase generation-scoped revocation")
            .code,
        RejectionCode::Blocked
    );
}

#[test]
#[trace("FR-1576-AC-4")]
fn independently_current_unique_candidate_owner_is_required_for_the_fence_producer() {
    let world = ReplacementWorld::new(at(Status::Live));
    for corrupt in [
        "native-owner",
        "same-name-new-time",
        "multiple-holders",
        "partial-topology",
        "stale-cut",
        "other-actor",
    ] {
        let (event, mut evidence, policy) = world.observation(false);
        let observation = evidence
            .replacement_observation
            .as_mut()
            .expect("independent source proof");
        match corrupt {
            "native-owner" => {
                observation.native.reference.identity.issuer = "unqualified-owner".into()
            }
            "same-name-new-time" => {
                observation.native.current.generation =
                    identity("native_generation", "caller", "newer-looking-timestamp")
            }
            "multiple-holders" => observation
                .topology
                .holders
                .push(observation.topology.holders[0].clone()),
            "partial-topology" => observation.topology.coverage = Coverage::Partial,
            "stale-cut" => {
                observation.reference.revision = observation.reference.revision.saturating_sub(1)
            }
            "other-actor" => {
                evidence.authority.as_mut().expect("actor proof").actor.id =
                    "another-producer".into()
            }
            _ => unreachable!(),
        }
        assert!(
            reduce(&world.old, &event, &evidence, &policy).is_err(),
            "{corrupt} cannot create a fence/token/hold"
        );
        assert!(world.old.fence.is_none());
        assert!(world.intent.is_none());
        assert!(world.hold.is_none());
    }
}
#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-3", "FR-1576-AC-4")]
fn admitted_candidate_must_leave_live_before_qualified_cancellation_and_cannot_receive_a_new_token()
{
    for operator in [false, true] {
        let mut world = ReplacementWorld::new(at(Status::Live));
        world.observe(operator);
        world.admit();
        let original = world.intent.clone().expect("admitted original");
        let (cancel, proof, policy) = world.cancel_input();
        assert_eq!(
            reduce(&world.old, &cancel, &proof, &policy)
                .expect_err("a Live candidate cannot be cancelled")
                .code,
            RejectionCode::Blocked
        );
        let lease = world
            .candidate
            .binding
            .lease
            .clone()
            .expect("produced candidate P15");
        world.now = lease.ends_at_ms;
        let (mut expiry, evidence, policy) = world.inputs(
            true,
            Kind::RegistrationDeadlineElapsed,
            Actor::Clock,
            "admitted-candidate-original-P15-expiry",
        );
        expiry.deadline = Some(lease.identity.clone());
        let expired = reduce(&world.candidate, &expiry, &evidence, &policy)
            .expect("actual T09 removes candidate Live authority");
        assert_eq!(expired.next.binding.status, Status::Stale);
        world.apply(true, expired);
        world.cancel();
        assert_eq!(
            world.intent.as_ref().expect("produced cancellation").token,
            original.token
        );
        let (reclaim, evidence, policy) = world.inputs(
            false,
            if operator {
                Kind::RegistrationClaimed
            } else {
                Kind::RegistrationVerified
            },
            if operator {
                Actor::Operator
            } else {
                Actor::Watcher
            },
            "old-original-qualified-reclaim-after-admitted-failure",
        );
        let reclaimed = reduce(&world.old, &reclaim, &evidence, &policy)
            .expect("only qualified old revalidation clears its fence");
        assert_eq!(reclaimed.next.binding.status, Status::Live);
        world.apply(false, reclaimed);
        let (mut replacement, mut evidence, policy) = world.observation(false);
        replacement
            .replacement
            .as_mut()
            .expect("fresh original")
            .identity
            .id = "new-intent-cannot-regrant-revoked-generation".into();
        evidence
            .replacement_observation
            .as_mut()
            .expect("qualified observation")
            .request = replacement
            .replacement
            .clone()
            .expect("same immutable proposal");
        if !operator {
            assert_eq!(
                reduce(&world.old, &replacement, &evidence, &policy)
                    .expect_err(
                        "reusing the original transport ID with a changed intent is a conflict"
                    )
                    .code,
                RejectionCode::IdentityConflict
            );
        }
        replacement.identity.id = "fresh-envelope-cannot-regrant-revoked-generation".into();
        assert_eq!(
            reduce(&world.old, &replacement, &evidence, &policy)
                .expect_err("a new intent cannot reserve a revoked native generation")
                .code,
            RejectionCode::Blocked
        );
        assert_eq!(world.old.binding.status, Status::Live);
    }
}

#[test]
#[trace("NFR-002", "FR-1576-AC-2", "FR-1576-AC-4")]
fn repeated_renewals_bound_current_state_and_replay_every_retained_original_without_regression() {
    const CAP: usize = 1024 * 1024;
    let mut state = at(Status::Live);
    let admitted = admission(&state).expect("canonical business admission");
    let first_lease = state.binding.lease.clone().expect("initial original P15");
    let mut old_events = Vec::new();
    let mut old_clocks = vec![first_lease.clone()];
    let mut replay_cases = Vec::new();
    for index in 0..1024 {
        let (event, mut evidence, policy) = inputs(
            &state,
            Kind::RegistrationRenewed,
            Actor::Watcher,
            &format!("bounded-renewal-{index:04}"),
        );
        evidence
            .clock
            .as_mut()
            .expect("qualified fixture clock")
            .now_ms = 1001 + index;
        assert_eq!(evidence.producers.len(), 1);
        let original_producer = &evidence.producers[0];
        let prior = state
            .binding
            .lease
            .as_ref()
            .expect("current original lease");
        assert_eq!(original_producer.event.identity, prior.start_event);
        assert_eq!(original_producer.disposition.revision, prior.start_revision);
        let result = reduce(&state, &event, &evidence, &policy)
            .expect("valid qualified T06 past the old count-dependent limit");
        assert_move(&result, Status::Live, &[F::RenewRegistrationLease], &[]);
        assert_eq!(result.clock_changes.len(), 1);
        let mut ended = prior.clone();
        ended.ended_by = Some(event.identity.clone());
        assert_eq!(result.clock_changes, [ended.clone()]);
        assert_eq!(result.next.admission, Some(admitted.reference()));
        assert_eq!(result.original.as_ref(), Some(&admitted));
        assert!(result.next.clocks.verification.is_none());
        assert!(result.next.clocks.relink.is_none());
        assert!(result.next.clocks.stale.is_none());
        assert_eq!(result.next.deadlines().count(), 1);
        assert!(
            serde_json::to_vec(&result.next)
                .expect("current codec")
                .len()
                < CAP
        );
        assert!(
            serde_json::to_vec(&result)
                .expect("bounded original codec")
                .len()
                < CAP
        );
        *old_clocks.last_mut().expect("previous original") = ended;
        old_clocks.push(result.next.binding.lease.clone().expect("new actual lease"));
        old_events.push(recorded(&result.next, &event.identity));
        if [0, 511, 1023].contains(&index) {
            replay_cases.push((event.clone(), result.clone()));
        }
        let previous_key = snapshot_key(&state);
        state = result.next;
        // This linear test advances one cut; every canonical original remains.
        JOURNALS.with(|journals| journals.borrow_mut().remove(&previous_key));
    }
    assert!(
        serde_json::to_vec(&(old_events, old_clocks))
            .expect("actual former history members")
            .len()
            > CAP,
        "the same genuine records would exceed the unchanged old per-object bound"
    );
    let current = state.clone();
    let current_clock = current.binding.lease.clone();
    for (event, original) in replay_cases {
        let (_, mut evidence, policy) =
            inputs(&current, event.kind, event.actor, "unused-replay-candidate");
        bind_journal_cut(&current, &event, &mut evidence);
        assert!(matches!(evidence.original, OriginalLookup::Present(_)));
        let replay = registration::transition(&current, &event, &evidence, &policy)
            .expect("canonical early/middle/latest replay");
        assert!(replay.replay);
        assert_eq!(replay.next, current);
        assert_eq!(replay.disposition, original.disposition);
        assert_eq!(original_transition(&current, &event.identity), original);
        assert!(
            replay.effects.is_empty()
                && replay.emissions.is_empty()
                && replay.clock_changes.is_empty()
        );
        let mut collision = event.clone();
        collision.actor_identity.id = "changed-original-producer".into();
        assert_eq!(
            registration::transition(&current, &collision, &evidence, &policy)
                .expect_err("immutable envelope collision")
                .code,
            RejectionCode::IdentityConflict
        );
    }
    let (mut expiry, mut evidence, policy) = inputs(
        &current,
        Kind::RegistrationDeadlineElapsed,
        Actor::Clock,
        "superseded-original-expiry",
    );
    expiry.deadline = Some(first_lease.identity);
    evidence
        .clock
        .as_mut()
        .expect("actual fixture clock")
        .now_ms = 10_000;
    assert_eq!(
        registration::transition(&current, &expiry, &evidence, &policy)
            .expect_err("superseded clock never expires the current lease")
            .code,
        RejectionCode::Blocked
    );
    assert_eq!(current.binding.lease, current_clock);
    let lease = current.binding.lease.as_ref().expect("latest original");
    expiry.deadline = Some(lease.identity.clone());
    evidence.clock.as_mut().expect("clock").now_ms = lease.ends_at_ms;
    let ended = registration::transition(&current, &expiry, &evidence, &policy)
        .expect("latest original still governs T09");
    assert_move(
        &ended,
        Status::Stale,
        &[
            F::HoldNewAttempts,
            F::RequestOpenCustodyRecovery,
            F::StartStaleAge,
        ],
        &[O::RegistrationExpired],
    );
    assert_eq!(ended.clock_changes.len(), 1);
    assert_eq!(ended.clock_changes[0].identity, lease.identity);
    assert_eq!(
        ended.clock_changes[0].ended_by.as_ref(),
        Some(&expiry.identity)
    );
}

#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4")]
fn original_admission_and_clock_producer_reads_require_exact_canonical_scope() {
    let state = at(Status::Live);
    let (mut event, mut evidence, policy) = inputs(
        &state,
        Kind::RegistrationDeadlineElapsed,
        Actor::Clock,
        "exact-canonical-expiry",
    );
    let lease = state.binding.lease.as_ref().expect("actual current lease");
    event.deadline = Some(lease.identity.clone());
    evidence.clock.as_mut().expect("clock").now_ms = lease.ends_at_ms;
    let accepted = registration::transition(&state, &event, &evidence, &policy)
        .expect("exact canonical producer permits real expiry");
    assert_eq!(accepted.next.binding.status, Status::Stale);
    for changed in [
        "original-unknown",
        "absence-event",
        "absence-subject",
        "admission",
        "producer-missing",
        "producer-subject",
        "producer-native",
    ] {
        let mut source = evidence.clone();
        match changed {
            "original-unknown" => source.original = OriginalLookup::Unknown,
            "absence-event" => {
                source.original = OriginalLookup::Absent {
                    event: identity("event", "other", "other"),
                    subject: state.binding.identity.clone(),
                }
            }
            "absence-subject" => {
                source.original = OriginalLookup::Absent {
                    event: event.identity.clone(),
                    subject: identity("registration", "other", "other"),
                }
            }
            "admission" => source.admission = None,
            "producer-missing" => source.producers.clear(),
            "producer-subject" => source.producers[0].event.subject.id = "foreign-subject".into(),
            "producer-native" => source.producers[0].event.native = native("foreign-native"),
            _ => unreachable!(),
        }
        assert_eq!(
            registration::transition(&state, &event, &source, &policy)
                .expect_err(changed)
                .code,
            RejectionCode::EvidenceUnknown,
            "{changed}"
        );
    }
}

#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4")]
fn accepted_and_refused_originals_replay_without_fresh_policy_or_evidence_upgrade() {
    let state = at(Status::Live);
    let (event, evidence, policy) = inputs(
        &state,
        Kind::RegistrationRenewed,
        Actor::Watcher,
        "canonical-refused-replay",
    );
    let mut missing = evidence.clone();
    missing.native = None;
    let refusal = registration::transition(&state, &event, &missing, &policy)
        .expect_err("actual native gap refuses this input");
    assert_eq!(refusal.code, RejectionCode::EvidenceUnknown);
    retain_refusal(&state, &event, &refusal);
    let mut original = evidence.clone();
    bind_journal_cut(&state, &event, &mut original);
    assert!(matches!(original.original, OriginalLookup::Rejected { .. }));
    assert_eq!(
        reduce(&state, &event, &original, &policy)
            .expect_err("later evidence cannot rewrite its canonical refusal"),
        refusal
    );
    let mut unavailable = policy.clone();
    unavailable.model_revision = "current-policy-unavailable".into();
    unavailable.heartbeat = None;
    unavailable.roles.clear();
    assert_eq!(
        reduce(&state, &event, &original, &unavailable)
            .expect_err("canonical refusal needs no fresh policy approval"),
        refusal
    );
    let mut changed = event.clone();
    changed.actor_identity.id.push_str("-changed");
    assert_eq!(
        registration::transition(&state, &changed, &original, &policy)
            .expect_err("same ID changed refused envelope")
            .code,
        RejectionCode::IdentityConflict
    );
    let (accepted_event, accepted_evidence, _) = inputs(
        &state,
        Kind::RegistrationRenewed,
        Actor::Watcher,
        "separate-qualified-current-renewal",
    );
    assert!(matches!(
        accepted_evidence.original,
        OriginalLookup::Absent { .. }
    ));
    let accepted = reduce(&state, &accepted_event, &accepted_evidence, &policy)
        .expect("distinct original with qualified current evidence renews");
    let mut original = accepted_evidence;
    bind_journal_cut(&accepted.next, &accepted_event, &mut original);
    assert!(matches!(original.original, OriginalLookup::Present(_)));
    let replay = registration::transition(&accepted.next, &accepted_event, &original, &unavailable)
        .expect("canonical accepted readback needs no new approval/effects");
    assert!(replay.replay);
    assert_eq!(replay.next, accepted.next);
    assert_eq!(replay.disposition, accepted.disposition);
    assert!(
        replay.effects.is_empty() && replay.emissions.is_empty() && replay.clock_changes.is_empty()
    );
}
