// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Qualified synthetic owner-port/component contracts against explicit test Redis.
//! These records qualify the adapter seam, not an actual M26 provider or platform.
#![expect(
    clippy::expect_used,
    reason = "component fixture failures must fail the test"
)]

use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use ix_trace_rs::trace;
use redis::Commands;
use relay_core::{
    Address, AgentName, Claim, DirectoryRead, DirectoryRecipient, Error, IdentityCommit, LaneScope,
    MachineName, Message, OpenShellLifecycleProof, OpenShellLifecycleState, OpenShellRecipient,
    Place, PlaceRefresh, Popper, Registration, Relay, ScopeRef, ScopeRefKind, SessionId, Target,
    config::MachinePolicies,
    directory,
    directory_observation::{
        DirectoryObservation, DirectoryObservationOwner, DomainReadback, LocalWatcherBinding,
        ObservationAttempt, ObservationRequest, ObservationResult, SourceAssociation, SourceDomain,
    },
    machine::{
        Actor, AuthorityEvidence, ClockPurpose, DurationPolicy, EvidenceGap, EvidenceRef,
        GenerationRef, IdentityRef, Output, RegistrationBindingRef, RegistrationStatus as Status,
        RejectionCode, SPEC_REVISION,
    },
    moves::{MoveEvent, MoveKind},
    native_start::{
        RegistrationAdmission, RegistrationObservation, RegistrationObservationKind as Purpose,
        RegistrationOwnerPort,
    },
    registration::{
        BusinessRequest, ClaimEvidence, Coverage, DisplacedWaitEvidence, EffectKind as F,
        EmissionKind as O, Event, Evidence, HeartbeatEvidence, Holder, HomeEvidence, Kind,
        NativeEvidence, PaneLocationEvidence, PaneLocator, Policy, RecordedEvent,
        ReplacementObservationEvidence, ReplacementPhase, ReplacementRequest, RetirementEvidence,
        RetirementReason, RoleOwner, StartEvidence, State, TopologyEvidence, TopologyLossEvidence,
        Transition,
    },
};
use uuid::Uuid;

#[path = "fixtures/machine_fault.rs"]
mod machine_fault;

fn id(kind: &str, issuer: &str, value: &str) -> IdentityRef {
    IdentityRef {
        kind: kind.into(),
        issuer: issuer.into(),
        id: value.into(),
    }
}
fn owner(name: &str) -> IdentityRef {
    id("authority", "synthetic-component-root", name)
}
fn gap(cause: &str) -> EvidenceGap {
    EvidenceGap {
        cause: cause.into(),
        owner: "synthetic qualified native owner".into(),
        subject: None,
    }
}
fn duration(name: &str, ms: u64) -> DurationPolicy {
    DurationPolicy {
        identity: id("duration", "policy-owner", name),
        approval: id("approval", "policy-owner", name),
        model_revision: SPEC_REVISION.into(),
        duration_ms: ms,
    }
}
fn registration_policy(heartbeat_ms: u64) -> Policy {
    Policy {
        model_revision: SPEC_REVISION.into(),
        scope: id("scope", "relay-owner", "synthetic-adapters-M16"),
        roles: [
            Actor::NativeHook,
            Actor::Watcher,
            Actor::NativeOwner,
            Actor::Launcher,
            Actor::Clock,
            Actor::Operator,
            Actor::Retention,
        ]
        .into_iter()
        .map(|role| RoleOwner {
            role,
            identity: owner(&format!("{role:?}-authority")),
        })
        .collect(),
        native_owner: Some(owner("native-owner")),
        start_owner: Some(owner("start-owner")),
        launcher_owner: Some(owner("launcher-owner")),
        topology_owner: Some(owner("topology-owner")),
        home_owner: Some(owner("home-owner")),
        home_qualifications: vec![id("qualification", "policy-owner", "synthetic-home")],
        registration_owner: Some(owner("relay-owner")),
        operator_owner: Some(owner("operator-owner")),
        custody_owner: Some(owner("custody-owner")),
        lane_owner: Some(owner("lane-owner")),
        clock_authority: Some(owner("redis-clock")),
        clock_domain: Some("synthetic-redis-domain".into()),
        policy_owner: Some(owner("policy-owner")),
        verification: Some(duration("P17-verification", 60_000)),
        relink: Some(duration("P17-relink", 60_000)),
        heartbeat: Some(duration("P15", heartbeat_ms)),
        stale: Some(duration("P16", 60_000)),
        displaced: Some(duration("displaced-wait", 60_000)),
    }
}
fn directory_policy() -> directory::Policy {
    directory::Policy {
        model_revision: Some(SPEC_REVISION.into()),
        watcher: Some(owner("directory-watcher")),
        resolver: Some(owner("directory-resolver")),
        clock: Some(owner("redis-clock")),
        clock_domain: Some("synthetic-redis-domain".into()),
        registration_authority: Some(owner("relay-owner")),
        topology_owner: Some(owner("topology-owner")),
        policy_owner: Some(owner("policy-owner")),
        publication_lease: Some(duration("P13", 60_000)),
        refresh: Some(duration("P14", 60_000)),
    }
}
fn policies(heartbeat_ms: u64) -> MachinePolicies {
    MachinePolicies {
        registration: Some(registration_policy(heartbeat_ms)),
        directory: Some(directory_policy()),
    }
}

fn assert_renewed_metadata(
    actual: &Registration,
    expected: &Registration,
    lease: &relay_core::machine::Deadline,
) {
    assert_eq!(
        actual.last_seen_ms, lease.started.now_ms,
        "diagnostic freshness comes from the accepted owning Redis clock"
    );
    let mut normalized = actual.clone();
    normalized.last_seen_ms = expected.last_seen_ms;
    assert_eq!(
        &normalized, expected,
        "native identity, location and every non-diagnostic member are preserved"
    );
}

fn same_source_metadata(source: &Registration, observed: &Registration) -> bool {
    let without_capture_times = |registration: &Registration| {
        let mut registration = registration.clone();
        registration.last_seen_ms = 0;
        if let Some(ids) = registration
            .place
            .as_mut()
            .and_then(|place| place.herdr_ids.as_mut())
        {
            ids.verified_at_ms = 0;
        }
        registration
    };
    without_capture_times(source) == without_capture_times(observed)
}

#[derive(Clone)]
struct NativeRecord {
    registration: Registration,
    subject: IdentityRef,
    native: GenerationRef,
    superseded: Vec<GenerationRef>,
    request: BusinessRequest,
    process: IdentityRef,
    thread: IdentityRef,
    target: Option<OpenShellRecipient>,
    pane: Option<PaneLocator>,
}
impl NativeRecord {
    fn new(now: i64, tab: &str, openshell: bool) -> Self {
        let machine: MachineName = "fixture-host".parse().expect("fixture host");
        let session: SessionId = Uuid::new_v4()
            .to_string()
            .parse()
            .expect("explicit native session");
        let address: Address = format!("fixture-host:adapters:{tab}")
            .parse()
            .expect("exact lane");
        // Generation is separately issued and retained by this fixture owner.
        // It is never reconstructed from a PID, queue, label or timestamp.
        let native = GenerationRef {
            subject: id("native_session", "native-owner", session.as_str()),
            generation: id(
                "native_generation",
                "native-owner",
                &Uuid::new_v4().to_string(),
            ),
        };
        let pane: relay_core::PaneId = "w1:p1".parse().expect("fixture pane");
        let place = Place {
            workspace: "adapters".into(),
            tab: tab.into(),
            herdr_ids: (!openshell).then(|| relay_core::HerdrPlaceIds {
                workspace: "w1".parse().expect("workspace"),
                tab: "w1:t1".parse().expect("tab"),
                pane: pane.clone(),
                session_id: session.clone(),
                verified_at_ms: now,
            }),
        };
        let registration = Registration {
            name: AgentName::for_session(&machine, &session),
            machine,
            kind: if openshell {
                relay_core::OPENSHELL_KIND
            } else {
                "codex"
            }
            .into(),
            session_id: Some(session.clone()),
            cwd: None,
            codex_home: Some("/synthetic/adapters/home".into()),
            herdr_pane: (!openshell).then_some(pane),
            place: Some(place),
            last_seen_ms: now,
        };
        let target = openshell.then(|| OpenShellRecipient {
            gateway: "fixture-gateway".into(),
            workspace: "default".into(),
            sandbox_name: "fixture-sandbox".into(),
            sandbox_id: Uuid::new_v4().to_string(),
            thread_id: session.to_string(),
            lane: address.to_string(),
        });
        Self {
            registration,
            subject: id("registration", "relay-owner", &Uuid::new_v4().to_string()),
            native: native.clone(),
            superseded: Vec::new(),
            request: BusinessRequest {
                original: id(
                    "original_request",
                    "native-owner",
                    &Uuid::new_v4().to_string(),
                ),
                scope: registration_policy(60_000).scope,
                address,
                native,
                declared_home: "/synthetic/adapters/home".into(),
                correlation: id("native_start", "native-owner", &Uuid::new_v4().to_string()),
                topology: id("topology", "topology-owner", &Uuid::new_v4().to_string()),
            },
            process: id("process", "native-owner", &Uuid::new_v4().to_string()),
            thread: id("thread", "native-owner", &Uuid::new_v4().to_string()),
            target,
            pane: (!openshell).then(|| PaneLocator {
                machine: "fixture-host".parse().expect("independent topology host"),
                workspace: "w1".parse().expect("source workspace ID"),
                tab: "w1:t1".parse().expect("source tab ID"),
                pane: "w1:p1".parse().expect("source pane ID"),
            }),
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
                status: Status::Absent,
                lease: None,
            },
            admission: None,
            clocks: Default::default(),
            fence: None,
            home: None,
            replacement: None,
            pane: None,
        }
    }

    fn next_generation(&self) -> Self {
        let mut next = self.clone();
        next.superseded.push(self.native.clone());
        next.native.generation = id(
            "native_generation",
            "native-owner",
            &Uuid::new_v4().to_string(),
        );
        next.subject = id("registration", "relay-owner", &Uuid::new_v4().to_string());
        next.process = id("process", "native-owner", &Uuid::new_v4().to_string());
        next.thread = id("thread", "native-owner", &Uuid::new_v4().to_string());
        next.request.native = next.native.clone();
        next.request.original = id(
            "original_request",
            "native-owner",
            &Uuid::new_v4().to_string(),
        );
        next.request.correlation = id("native_start", "native-owner", &Uuid::new_v4().to_string());
        next.request.topology = id("topology", "topology-owner", &Uuid::new_v4().to_string());
        next
    }
}
fn reference(state: &State, issuer: &str, event: &IdentityRef) -> EvidenceRef {
    EvidenceRef {
        identity: id("evidence", issuer, &event.id),
        subject: state.binding.identity.clone(),
        revision: state.binding.revision,
        generation: Some(state.binding.native.clone()),
    }
}

#[derive(Clone)]
struct NativeEndSource {
    native: GenerationRef,
    process: IdentityRef,
    thread: IdentityRef,
    end: IdentityRef,
}
#[derive(Clone)]
struct TopologySource {
    identity: IdentityRef,
    holders: Vec<Holder>,
    pane: Option<PaneLocator>,
}
#[derive(Clone)]
struct OperatorSource {
    reference: EvidenceRef,
    operator: IdentityRef,
    request: ReplacementRequest,
    native: NativeEvidence,
    topology: TopologyEvidence,
}
#[derive(Clone)]
struct DisplacedClockSource {
    original: DisplacedWaitEvidence,
    native: GenerationRef,
    end: IdentityRef,
    policy: DurationPolicy,
}

/// An independent controlled source roster and actual immutable acquisitions.
/// Neither M16 inventory nor publication candidate arrays populate a frame.
struct FixtureDirectoryOwner {
    host: Mutex<MachineName>,
    instance: IdentityRef,
    roster: Mutex<BTreeMap<SessionId, SourceAssociation>>,
    frames: Mutex<BTreeMap<IdentityRef, DirectoryObservation>>,
}
impl FixtureDirectoryOwner {
    fn new() -> Self {
        Self {
            host: Mutex::new("fixture-host".parse().expect("source host")),
            instance: id(
                "source_instance",
                "topology-owner",
                &Uuid::new_v4().to_string(),
            ),
            roster: Mutex::new(BTreeMap::new()),
            frames: Mutex::new(BTreeMap::new()),
        }
    }
    fn observe(&self, record: &NativeRecord) {
        let session = record
            .registration
            .session_id
            .clone()
            .expect("independent source session");
        self.roster.lock().expect("separate source roster").insert(
            session.clone(),
            SourceAssociation {
                domain: if record.pane.is_some() {
                    SourceDomain::Herdr
                } else {
                    SourceDomain::Native
                },
                session,
                address: record
                    .registration
                    .full_address()
                    .expect("independent source lane"),
                pane: record.pane.clone(),
            },
        );
    }
    fn acquire(&self, attempt: &ObservationAttempt, failure: Option<EvidenceGap>) -> IdentityRef {
        assert_eq!(
            self.local_binding().expect("actual capability"),
            attempt.local
        );
        let source = id(
            "source_frame",
            "topology-owner",
            &Uuid::new_v4().to_string(),
        );
        let request = ObservationRequest {
            attempt: attempt.clone(),
            source: source.clone(),
        };
        let reference = EvidenceRef {
            identity: source.clone(),
            subject: attempt.subject.clone(),
            revision: attempt.generation,
            generation: None,
        };
        let result = failure.map_or_else(
            || {
                let associations = self
                    .roster
                    .lock()
                    .expect("actual controlled source acquisition")
                    .values()
                    .cloned()
                    .collect();
                let domains = [SourceDomain::Herdr, SourceDomain::Native]
                    .into_iter()
                    .map(|domain| DomainReadback {
                        domain,
                        reference: EvidenceRef {
                            identity: id(
                                "domain_read",
                                if domain == SourceDomain::Herdr {
                                    "topology-owner"
                                } else {
                                    "native-owner"
                                },
                                &Uuid::new_v4().to_string(),
                            ),
                            subject: attempt.subject.clone(),
                            revision: attempt.generation,
                            generation: None,
                        },
                    })
                    .collect();
                ObservationResult::Complete {
                    domains,
                    associations,
                }
            },
            |gap| ObservationResult::Failed { gap },
        );
        let frame = DirectoryObservation {
            request,
            authority: AuthorityEvidence {
                reference: EvidenceRef {
                    identity: id("watcher_proof", "directory-watcher", &source.id),
                    subject: attempt.subject.clone(),
                    revision: attempt.expected_revision,
                    generation: None,
                },
                actor: attempt.local.watcher.clone(),
                role: Actor::Watcher,
                scope: attempt.subject.clone(),
            },
            reference,
            result,
        };
        self.frames
            .lock()
            .expect("immutable source frames")
            .insert(source.clone(), frame);
        source
    }
}
impl DirectoryObservationOwner for FixtureDirectoryOwner {
    fn local_binding(&self) -> Result<LocalWatcherBinding, EvidenceGap> {
        Ok(LocalWatcherBinding {
            host: self.host.lock().expect("source host").clone(),
            watcher: owner("directory-watcher"),
            topology_owner: owner("topology-owner"),
            source_instance: self.instance.clone(),
        })
    }
    fn qualify(&self, request: &ObservationRequest) -> Result<DirectoryObservation, EvidenceGap> {
        self.frames
            .lock()
            .expect("actual acquired frame")
            .get(&request.source)
            .filter(|frame| frame.request == *request)
            .cloned()
            .ok_or_else(|| gap("directory_frame_not_acquired_for_exact_attempt"))
    }
}

struct FixtureOwner {
    directory: Arc<FixtureDirectoryOwner>,
    clocks: Mutex<BTreeMap<IdentityRef, relay_core::machine::Deadline>>,
    records: Mutex<BTreeMap<String, NativeRecord>>,
    observations: Mutex<Vec<RegistrationObservation>>,
    withdrawal_calls: AtomicUsize,
    credential: String,
    withdrawal: Mutex<Option<EvidenceRef>>,
    provider: Mutex<Option<OpenShellLifecycleProof>>,
    topology: Mutex<BTreeMap<IdentityRef, TopologySource>>,
    operators: Mutex<BTreeMap<IdentityRef, OperatorSource>>,
    ends: Mutex<BTreeMap<IdentityRef, NativeEndSource>>,
    displaced: Mutex<BTreeMap<IdentityRef, DisplacedClockSource>>,
}
impl FixtureOwner {
    fn new() -> Self {
        Self {
            directory: Arc::new(FixtureDirectoryOwner::new()),
            clocks: Mutex::new(BTreeMap::new()),
            records: Mutex::new(BTreeMap::new()),
            observations: Mutex::new(Vec::new()),
            withdrawal_calls: AtomicUsize::new(0),
            credential: Uuid::new_v4().to_string(),
            withdrawal: Mutex::new(None),
            provider: Mutex::new(None),
            topology: Mutex::new(BTreeMap::new()),
            operators: Mutex::new(BTreeMap::new()),
            ends: Mutex::new(BTreeMap::new()),
            displaced: Mutex::new(BTreeMap::new()),
        }
    }
    fn add(&self, record: &NativeRecord) {
        self.records
            .lock()
            .expect("owner records")
            .insert(record.native.subject.id.clone(), record.clone());
    }
    fn last(&self) -> RegistrationObservation {
        self.observations
            .lock()
            .expect("owner observations")
            .last()
            .expect("actual owner invocation")
            .clone()
    }
    fn observe_topology(&self, record: &NativeRecord) {
        self.directory.observe(record);
        self.topology
            .lock()
            .expect("independent topology source")
            .insert(
                record.native.generation.clone(),
                TopologySource {
                    identity: id("topology", "topology-owner", &Uuid::new_v4().to_string()),
                    holders: vec![Holder {
                        native: record.native.clone(),
                        process: record.process.clone(),
                        thread: record.thread.clone(),
                        address: record
                            .registration
                            .full_address()
                            .expect("observed native place"),
                    }],
                    pane: record.pane.clone(),
                },
            );
    }
}
impl RegistrationOwnerPort for FixtureOwner {
    fn qualify_native_credential(
        &self,
        recipient: &OpenShellRecipient,
        binding: &RegistrationBindingRef,
    ) -> Result<EvidenceRef, EvidenceGap> {
        let records = self
            .records
            .lock()
            .expect("native credential source records");
        let record = records
            .get(&recipient.thread_id)
            .ok_or_else(|| gap("unknown_native_credential_target"))?;
        if record.target.as_ref() != Some(recipient)
            || record.native != binding.native
            || record.subject != binding.identity
        {
            return Err(gap("native_credential_binding_changed"));
        }
        Ok(EvidenceRef {
            identity: id(
                "native_credential_qualification",
                "native-owner",
                &Uuid::new_v4().to_string(),
            ),
            subject: binding.identity.clone(),
            revision: binding.revision,
            generation: Some(binding.native.clone()),
        })
    }
    fn verify_withdrawal(
        &self,
        recipient: &OpenShellRecipient,
        credential: &str,
    ) -> Result<EvidenceRef, EvidenceGap> {
        self.withdrawal_calls.fetch_add(1, Ordering::SeqCst);
        let records = self.records.lock().expect("native records");
        let record = records
            .get(&recipient.thread_id)
            .ok_or_else(|| gap("unknown_native_target"))?;
        if record.target.as_ref() != Some(recipient) || credential != self.credential {
            return Err(gap("withdrawal_credential_not_verified"));
        }
        self.withdrawal
            .lock()
            .expect("withdrawal proof")
            .clone()
            .ok_or_else(|| gap("withdrawal_readback_missing"))
    }
    fn qualify(
        &self,
        observation: &RegistrationObservation,
        current: Option<&State>,
    ) -> Result<RegistrationAdmission, EvidenceGap> {
        self.observations
            .lock()
            .expect("owner observations")
            .push(observation.clone());
        let records = self.records.lock().expect("native records");
        let session = observation
            .registration
            .session_id
            .as_ref()
            .ok_or_else(|| gap("session_missing"))?;
        let record = records
            .get(session.as_str())
            .ok_or_else(|| gap("native_source_missing"))?;
        if !same_source_metadata(&record.registration, &observation.registration) {
            return Err(gap("native_metadata_not_verified"));
        }
        let absent = record.absent();
        let state = match current {
            Some(current)
                if current.binding.identity == record.subject
                    && current.binding.native == record.native =>
            {
                current
            }
            Some(current)
                if observation.purpose == Purpose::NativeStart
                    && current.binding.native.subject == record.native.subject
                    && record.superseded.contains(&current.binding.native) =>
            {
                &absent
            }
            Some(_) => return Err(gap("native_generation_not_current")),
            None => &absent,
        };
        let topology_source = self
            .topology
            .lock()
            .expect("qualified topology sources")
            .get(&record.native.generation)
            .cloned();
        let moved = topology_source.as_ref().is_some_and(|source| {
            matches!(source.holders.as_slice(), [holder]
                if holder.native == record.native && (holder.address != state.binding.address
                    || source.pane.as_ref().is_some_and(|current| state.pane.as_ref() != Some(current))))
        });
        let current_pane = topology_source
            .as_ref()
            .map_or_else(|| record.pane.clone(), |source| source.pane.clone());
        let end_source = self
            .ends
            .lock()
            .expect("independent native ends")
            .get(&record.native.generation)
            .cloned();
        let (kind, actor) = match (observation.purpose, state.binding.status) {
            (Purpose::NativeStart, Status::Absent | Status::Pending | Status::Live) => {
                (Kind::RegistrationRequested, Actor::NativeHook)
            }
            (Purpose::NativeStart, Status::Verified) => {
                (Kind::NativeSessionStarted, Actor::NativeOwner)
            }
            (Purpose::Topology, Status::Pending) => (Kind::RegistrationVerified, Actor::Watcher),
            (Purpose::Topology, Status::Live) if moved => {
                (Kind::DirectoryPublished, Actor::Watcher)
            }
            (Purpose::Topology, Status::Relinking) if moved => {
                (Kind::RegistrationRelinked, Actor::Watcher)
            }
            (Purpose::Topology, Status::Live) => (Kind::DirectoryRefreshFailed, Actor::Watcher),
            (Purpose::NativePresence, Status::Live) => (Kind::RegistrationRenewed, Actor::Watcher),
            (Purpose::Retirement, Status::Live) => (Kind::RegistrationRetired, Actor::Watcher),
            (Purpose::Retirement, Status::Displaced) => {
                (Kind::NativeSessionEnded, Actor::NativeOwner)
            }
            (Purpose::OperatorClaim, Status::Live | Status::Displaced) => {
                (Kind::RegistrationClaimed, Actor::Operator)
            }
            (Purpose::Clock, Status::Displaced) => {
                let deadline = observation
                    .deadline
                    .as_ref()
                    .ok_or_else(|| gap("clock_original_missing"))?;
                let source = self
                    .displaced
                    .lock()
                    .expect("independent displaced clock source")
                    .get(&record.subject)
                    .cloned()
                    .ok_or_else(|| gap("displaced_clock_owner_record_missing"))?;
                let end = end_source
                    .as_ref()
                    .ok_or_else(|| gap("native_end_source_missing"))?;
                if source.original.deadline != *deadline
                    || source.native != record.native
                    || source.end != end.end
                    || source.original.end != end.end
                    || deadline.start_event != end.end
                    || deadline.policy != source.policy
                    || deadline.generation.as_ref() != Some(&record.native)
                    || deadline.subject != record.subject
                    || deadline.purpose != ClockPurpose::Displaced
                    || deadline.ended_by.is_some()
                    || deadline.started.authority != owner("redis-clock")
                    || deadline.started.domain != "synthetic-redis-domain"
                {
                    return Err(gap("displaced_clock_source_not_qualified"));
                }
                (Kind::DisplacedDeadlineElapsed, Actor::Clock)
            }
            (Purpose::Clock, _) => {
                let deadline = observation
                    .deadline
                    .as_ref()
                    .ok_or_else(|| gap("clock_original_missing"))?;
                let clocks = self
                    .clocks
                    .lock()
                    .expect("independent clock-owner originals");
                if clocks.get(&deadline.identity) != Some(deadline)
                    || !state.deadlines().any(|current| current == deadline)
                    || deadline.ended_by.is_some()
                    || deadline.started.authority != owner("redis-clock")
                    || deadline.started.domain != "synthetic-redis-domain"
                {
                    return Err(gap("clock_deadline_owner_record_not_supplied"));
                }
                let kind = match deadline.purpose {
                    ClockPurpose::Verification => Kind::VerificationDeadlineElapsed,
                    ClockPurpose::Registration => Kind::RegistrationDeadlineElapsed,
                    ClockPurpose::Relink => Kind::RelinkDeadlineElapsed,
                    _ => return Err(gap("clock_original_purpose_unqualified")),
                };
                (kind, Actor::Clock)
            }
            _ => return Err(gap("unsupported_fixture_observation")),
        };
        let mut actor_identity = id(
            "actor",
            "synthetic-authentication",
            &observation.identity.issuer,
        );
        let operator = if kind == Kind::RegistrationClaimed {
            let source = self
                .operators
                .lock()
                .expect("independent operator decision")
                .get(&record.subject)
                .cloned()
                .ok_or_else(|| gap("operator_decision_missing"))?;
            let candidate = records
                .values()
                .find(|candidate| candidate.subject == source.request.successor.identity)
                .ok_or_else(|| gap("claim_candidate_native_source_missing"))?;
            if observation.successor.as_ref() != Some(&candidate.registration)
                || candidate.native != source.request.successor.native
                || source.operator.id != observation.identity.issuer
            {
                return Err(gap("operator_candidate_not_qualified"));
            }
            actor_identity = source.operator.clone();
            Some(source)
        } else {
            None
        };
        let event = Event {
            identity: observation.identity.clone(),
            subject: record.subject.clone(),
            expected_revision: state.binding.revision,
            model_revision: SPEC_REVISION.into(),
            kind,
            actor,
            actor_identity: actor_identity.clone(),
            native: record.native.clone(),
            request: (kind == Kind::RegistrationRequested).then(|| record.request.clone()),
            deadline: observation
                .deadline
                .as_ref()
                .map(|deadline| deadline.identity.clone()),
            resolution: None,
            replacement: operator.as_ref().map(|source| source.request.clone()),
        };
        let role_owner = format!("{actor:?}-authority");
        let mut evidence = Evidence {
            authority: Some(AuthorityEvidence {
                reference: reference(state, &role_owner, &event.identity),
                actor: actor_identity,
                role: actor,
                scope: record.request.scope.clone(),
            }),
            start: Some(StartEvidence {
                reference: reference(state, "start-owner", &event.identity),
                request: record.request.clone(),
                process: record.process.clone(),
                thread: record.thread.clone(),
            }),
            native: Some(NativeEvidence {
                reference: reference(state, "native-owner", &event.identity),
                current: record.native.clone(),
                superseded: record.superseded.clone(),
                process: record.process.clone(),
                thread: record.thread.clone(),
                ended: None,
            }),
            topology: Some(TopologyEvidence {
                reference: reference(state, "topology-owner", &event.identity),
                coverage: Coverage::Complete,
                holders: records
                    .values()
                    .filter(|holder| holder.request.address == record.request.address)
                    .map(|holder| Holder {
                        native: holder.native.clone(),
                        process: holder.process.clone(),
                        thread: holder.thread.clone(),
                        address: holder.request.address.clone(),
                    })
                    .collect(),
            }),
            home: Some(HomeEvidence {
                reference: reference(state, "home-owner", &event.identity),
                qualification: id("qualification", "policy-owner", "synthetic-home"),
                process: record.process.clone(),
                thread: record.thread.clone(),
                declared: record.request.declared_home.clone(),
                canonical: record.request.declared_home.clone(),
            }),
            heartbeat: Some(HeartbeatEvidence {
                reference: reference(state, &role_owner, &event.identity),
                event: event.identity.clone(),
            }),
            topology_loss: Some(TopologyLossEvidence {
                reference: reference(state, "topology-owner", &event.identity),
                event: event.identity.clone(),
            }),
            ..Evidence::default()
        };
        if let Some(source) = topology_source {
            let mut reference = reference(state, "topology-owner", &event.identity);
            reference.identity = source.identity;
            evidence.topology = Some(TopologyEvidence {
                reference,
                coverage: Coverage::Complete,
                holders: source.holders,
            });
        }
        if kind != Kind::RegistrationRequested {
            evidence.start = None;
        }
        if !matches!(
            kind,
            Kind::RegistrationVerified
                | Kind::NativeSessionStarted
                | Kind::RegistrationRenewed
                | Kind::DirectoryPublished
                | Kind::RegistrationRelinked
        ) {
            evidence.topology = None;
        }
        if kind != Kind::RegistrationVerified {
            evidence.home = None;
        }
        if matches!(
            kind,
            Kind::RegistrationVerified
                | Kind::NativeSessionStarted
                | Kind::RegistrationRenewed
                | Kind::DirectoryPublished
                | Kind::RegistrationRelinked
        ) {
            evidence.pane = current_pane.map(|current| PaneLocationEvidence {
                reference: reference(state, "topology-owner", &event.identity),
                native: record.native.clone(),
                process: record.process.clone(),
                thread: record.thread.clone(),
                previous: state.pane.clone(),
                current,
            });
        }
        if !matches!(
            kind,
            Kind::NativeSessionStarted | Kind::RegistrationRenewed | Kind::RegistrationRelinked
        ) {
            evidence.heartbeat = None;
        }
        if kind != Kind::DirectoryRefreshFailed {
            evidence.topology_loss = None;
        }
        if matches!(
            kind,
            Kind::NativeSessionEnded | Kind::DisplacedDeadlineElapsed
        ) {
            let source = end_source.ok_or_else(|| gap("native_end_source_missing"))?;
            if source.native != record.native
                || source.process != record.process
                || source.thread != record.thread
            {
                return Err(gap("native_end_source_not_current"));
            }
            evidence
                .native
                .as_mut()
                .expect("qualified native source")
                .ended = Some(source.end);
        }
        if let Some(source) = operator {
            evidence.claim = Some(ClaimEvidence {
                reference: source.reference.clone(),
                operator: source.operator,
                claimant: source.request.successor.native.clone(),
            });
            evidence.replacement_observation = Some(ReplacementObservationEvidence {
                reference: reference(state, "relay-owner", &source.request.cause),
                request: source.request,
                native: source.native,
                topology: source.topology,
            });
        }
        if kind == Kind::RegistrationRetired {
            let provider = self.provider.lock().expect("independent provider readback");
            if observation.retirement.as_ref() != provider.as_ref()
                || !provider
                    .as_ref()
                    .is_some_and(|proof| matches!(proof.state, OpenShellLifecycleState::Absent))
                || observation.native_target.as_ref() != record.target.as_ref()
                || observation.withdrawal != *self.withdrawal.lock().expect("withdrawal readback")
            {
                return Err(gap("provider_gone_not_proven"));
            }
            evidence.retirement = Some(RetirementEvidence {
                reference: reference(state, "native-owner", &event.identity),
                reason: RetirementReason::ProviderGone {
                    observation: id("provider_gone", "native-owner", &Uuid::new_v4().to_string()),
                },
            });
        }
        let admission = RegistrationAdmission { event, evidence };
        let mut qualified = observation.clone();
        qualified.admission = Some(admission.clone());
        if let Some(saved) = self
            .observations
            .lock()
            .expect("exact qualified observations")
            .iter_mut()
            .rev()
            .find(|saved| saved.identity == observation.identity)
        {
            *saved = qualified;
        }
        Ok(admission)
    }
}
struct QualificationOnly(Arc<FixtureOwner>);
struct NoCredentialQualification(Arc<FixtureOwner>);
impl RegistrationOwnerPort for NoCredentialQualification {
    fn qualify(
        &self,
        observation: &RegistrationObservation,
        current: Option<&State>,
    ) -> Result<RegistrationAdmission, EvidenceGap> {
        self.0.qualify(observation, current)
    }
}
impl RegistrationOwnerPort for QualificationOnly {
    fn qualify_native_credential(
        &self,
        recipient: &OpenShellRecipient,
        binding: &RegistrationBindingRef,
    ) -> Result<EvidenceRef, EvidenceGap> {
        self.0.qualify_native_credential(recipient, binding)
    }
    fn qualify(
        &self,
        observation: &RegistrationObservation,
        current: Option<&State>,
    ) -> Result<RegistrationAdmission, EvidenceGap> {
        self.0.qualify(observation, current)
    }
}

struct Bus {
    relay: Relay,
    raw: redis::Connection,
    prefix: String,
    owner: Arc<FixtureOwner>,
}
impl Bus {
    fn new(label: &str, configured: MachinePolicies, qualifier_only: bool) -> Self {
        let url = std::env::var("IX_RELAY_TEST_URL")
            .expect("machine_adapters requires explicit IX_RELAY_TEST_URL; no fallback or skip");
        let prefix = format!("test:machine-adapters:{label}:{}:", Uuid::new_v4());
        let raw = redis::Client::open(url.as_str())
            .expect("explicit test Redis")
            .get_connection()
            .expect("test Redis available");
        let owner = Arc::new(FixtureOwner::new());
        let port: Arc<dyn RegistrationOwnerPort> = if qualifier_only {
            Arc::new(QualificationOnly(owner.clone()))
        } else {
            owner.clone()
        };
        let relay = Relay::connect(&url, Duration::from_secs(3))
            .expect("test Relay")
            .with_prefix(prefix.clone())
            .with_machine_policies(configured)
            .with_registration_owner(port)
            .with_directory_owner(owner.directory.clone());
        Self {
            relay,
            raw,
            prefix,
            owner,
        }
    }
    fn hash(&mut self) -> BTreeMap<String, String> {
        self.raw
            .hgetall(format!("{}machine-authority:v2", self.prefix))
            .expect("owning machine readback")
    }
    fn state(&mut self, record: &NativeRecord) -> State {
        self.relay
            .registration_state(&record.subject)
            .expect("M16 read")
            .expect("actual committed M16 record")
    }
    fn latest_original(&mut self, state: &State) -> RecordedEvent {
        self.relay
            .registration_revision_original(&state.binding.identity, state.binding.revision)
            .expect("canonical revision lookup")
            .expect("same-CAS canonical original")
    }
    fn outcome(&mut self, event: &IdentityRef) -> Transition {
        let raw = self.receipt_bytes(event);
        let stored: serde_json::Value = serde_json::from_str(&raw).expect("actual stored receipt");
        assert_eq!(
            stored["value"]["committed"]["event"],
            serde_json::to_value(event).expect("shared identity")
        );
        serde_json::from_value(stored["value"]["committed"]["result"]["Ok"].clone())
            .expect("canonical exact successful outcome")
    }
    fn receipt_bytes(&mut self, event: &IdentityRef) -> String {
        self.raw
            .hget(
                format!("{}machine-authority:v2", self.prefix),
                format!(
                    "event/{}",
                    serde_json::to_string(event).expect("published original field codec")
                ),
            )
            .expect("actual original receipt retained")
    }
    fn outboxes(&mut self) -> Vec<relay_core::machine::OutboxRecord> {
        self.hash()
            .iter()
            .filter(|(field, _)| field.starts_with("outbox/"))
            .map(|(_, raw)| {
                let stored: serde_json::Value = serde_json::from_str(raw).expect("stored schema");
                serde_json::from_value(stored["value"].clone()).expect("shared outbox record")
            })
            .collect()
    }
    fn qualify_observation(
        &mut self,
        record: &NativeRecord,
        purpose: Purpose,
    ) -> relay_core::registration::Transition {
        let current = self
            .relay
            .registration_for_queue(&record.registration.name)
            .expect("owning current state");
        let mut observation =
            RegistrationObservation::without_generation(purpose, &record.registration);
        observation.admission = Some(
            self.owner
                .qualify(&observation, current.as_ref())
                .expect("typed fixture-owner source records"),
        );
        let committed = self
            .relay
            .observe_native_registration(&observation)
            .expect("normal qualified observation entrypoint");
        assert!(!committed.replay);
        let transition = committed.result.expect("qualified M16 transition");
        assert_eq!(self.state(record), transition.next);
        let outboxes = self.outboxes().len();
        let replay = self
            .relay
            .observe_native_registration(&observation)
            .expect("exact normal observation retry");
        assert!(replay.replay);
        assert_eq!(
            replay.result.expect("original observation result"),
            transition
        );
        assert_eq!(self.outboxes().len(), outboxes);
        transition
    }
    fn live(&mut self, record: &NativeRecord) -> State {
        let original_outboxes = self.outboxes().len();
        self.owner.add(record);
        self.owner.directory.observe(record);
        if let Some(target) = &record.target {
            self.relay
                .register_openshell(&record.registration, target, &[])
                .expect("normal provider-native admission entrypoint");
        } else {
            self.relay
                .register(&record.registration)
                .expect("normal native admission entrypoint");
        }
        let pending = self.state(record);
        assert_eq!(pending.binding.status, Status::Pending);
        assert_eq!(pending.binding.revision, 1);
        assert_eq!(pending.binding.native, record.native);
        assert!(
            self.relay
                .agent(&record.registration.name)
                .expect("current reader")
                .is_none()
        );
        assert_eq!(pending.deadlines().count(), 1);
        let original = pending
            .clocks
            .verification
            .as_ref()
            .expect("current original P17")
            .clone();
        assert_eq!(original.purpose, ClockPurpose::Verification);
        assert_eq!(original.start_event, self.owner.last().identity);
        assert_eq!(original.ends_at_ms - original.started.now_ms, 60_000);
        assert!(original.started.now_ms > 0);
        let initial: Vec<_> = self
            .outboxes()
            .into_iter()
            .filter(|entry| entry.causation == original.start_event)
            .filter_map(|entry| match entry.output {
                Output::RegistrationEffect(effect) => Some(effect.kind),
                _ => None,
            })
            .collect();
        assert_eq!(initial.len(), 2);
        assert_eq!(self.outboxes().len(), original_outboxes + 2);
        assert!(initial.contains(&F::PersistRequest));
        assert!(initial.contains(&F::StartVerificationDeadline));
        let verified = self.qualify_observation(record, Purpose::Topology);
        assert_eq!(verified.next.binding.status, Status::Verified);
        assert_eq!(verified.next.pane, record.pane);
        assert_eq!(
            verified
                .effects
                .iter()
                .map(|effect| effect.kind)
                .collect::<Vec<_>>(),
            [F::BindRegistration, F::CancelVerificationDeadline]
        );
        assert_eq!(
            verified
                .emissions
                .iter()
                .map(|event| event.kind)
                .collect::<Vec<_>>(),
            [O::RegistrationVerified]
        );
        assert_eq!(verified.clock_changes[0].identity, original.identity);
        assert_eq!(
            verified.clock_changes[0].ended_by,
            Some(self.owner.last().identity)
        );
        let before = self.outboxes().len();
        let first_presence_started = self.relay.relay_now_ms().expect("actual Redis lower bound");
        self.relay
            .commit_identity(&IdentityCommit {
                registration: Some(record.registration.clone()),
                session_name: Some((
                    record.registration.session_id.clone().expect("session"),
                    record.registration.name.clone(),
                )),
                ..IdentityCommit::default()
            })
            .expect("normal hook commit first native presence");
        let live = self.state(record);
        assert_eq!(live.binding.status, Status::Live);
        assert_eq!(live.pane, record.pane);
        assert_eq!(live.binding.revision, 3);
        assert_eq!(live.binding.native, record.native);
        assert_eq!(live.binding.queue, record.registration.name);
        assert!(live.clocks.verification.is_none());
        assert_eq!(
            self.outcome(&verified.disposition.event).clock_changes,
            verified.clock_changes
        );
        let lease = live.binding.lease.as_ref().expect("original approved P15");
        assert!(lease.started.now_ms >= first_presence_started);
        assert_eq!(lease.purpose, ClockPurpose::Registration);
        assert_eq!(lease.start_event, self.owner.last().identity);
        assert_eq!(self.outboxes().len(), before + 3);
        let cause = self.owner.last().identity;
        let effects: Vec<_> = self
            .outboxes()
            .into_iter()
            .filter(|entry| entry.causation == cause)
            .map(|entry| {
                let Output::RegistrationEffect(effect) = entry.output else {
                    panic!("first presence emits no extra event")
                };
                assert_eq!(effect.binding, live.binding);
                effect.kind
            })
            .collect();
        assert_eq!(effects.len(), 3);
        for expected in [
            F::AdmitLive,
            F::RenewRegistrationLease,
            F::MarkPublicationDirty,
        ] {
            assert_eq!(effects.iter().filter(|kind| **kind == expected).count(), 1);
        }
        let cached: String = self
            .raw
            .get(format!(
                "{}session:{}",
                self.prefix, record.native.subject.id
            ))
            .expect("normal admitted session cache");
        assert_eq!(cached, record.registration.name.as_str());
        assert_eq!(
            self.relay
                .current_registration(&record.registration.name)
                .expect("eligible owning read")
                .expect("Live eligible")
                .binding,
            live.binding
        );
        let metadata = self
            .relay
            .agent(&record.registration.name)
            .expect("current agent")
            .expect("qualified Live metadata");
        assert_renewed_metadata(&metadata, &record.registration, lease);
        assert!(lease.started.now_ms <= self.relay.relay_now_ms().expect("actual Redis bound"));
        let legacy: usize = self
            .raw
            .hlen(format!("{}agents", self.prefix))
            .expect("legacy registry remains unused");
        assert_eq!(legacy, 0);
        live
    }
    fn publish(&mut self, record: &NativeRecord) -> DirectoryRecipient {
        let revision = self
            .relay
            .begin_directory_observation(&record.registration.machine)
            .expect("normal observation fence");
        let source = self.owner.directory.acquire(&revision, None);
        assert!(
            self.relay
                .publish_directory(
                    &revision,
                    &source,
                    std::slice::from_ref(&record.registration)
                )
                .expect("owning watcher publication")
        );
        let DirectoryRead::Unique(recipient) = self
            .relay
            .directory_recipient(&record.request.address)
            .expect("normal M15 resolver")
        else {
            panic!("qualified complete one-Live cut must resolve Unique");
        };
        let mut expected_metadata = record.registration.clone();
        expected_metadata.last_seen_ms = self
            .state(record)
            .binding
            .lease
            .as_ref()
            .expect("actual current P15")
            .started
            .now_ms;
        assert_eq!(recipient.registration, expected_metadata);
        assert_eq!(recipient.revision(), revision.generation);
        assert_eq!(recipient.proof.cardinality, 1);
        assert_eq!(
            recipient.proof.binding.as_ref(),
            Some(&self.state(record).binding)
        );
        *recipient
    }
}
impl Drop for Bus {
    fn drop(&mut self) {
        let keys = match self
            .raw
            .scan_match::<_, String>(format!("{}*", self.prefix))
        {
            Ok(scan) => scan.collect::<redis::RedisResult<Vec<_>>>(),
            Err(_) if std::thread::panicking() => return,
            Err(_) => panic!("could not scan the owned adapter namespace for cleanup"),
        };
        let keys = match keys {
            Ok(keys) => keys,
            Err(_) if std::thread::panicking() => return,
            Err(_) => panic!("could not read the owned adapter namespace for cleanup"),
        };
        assert!(keys.iter().all(|key| key.starts_with(&self.prefix)));
        if !keys.is_empty() {
            let deleted: redis::RedisResult<usize> = self.raw.del(keys);
            assert!(
                deleted.is_ok() || std::thread::panicking(),
                "could not remove the owned adapter namespace"
            );
        }
    }
}
fn machine_unknown<T: std::fmt::Debug>(
    result: relay_core::Result<T>,
) -> relay_core::machine::Rejection {
    match result.expect_err("required authority must refuse") {
        Error::Machine(rejection) => {
            assert_eq!(rejection.code, RejectionCode::EvidenceUnknown);
            rejection
        }
        other => panic!("expected typed machine refusal, got {other:?}"),
    }
}

#[test]
#[trace("FR-19430-AC-8", "FR-1576-AC-2", "FR-1576-AC-4")]
fn private_native_credentials_preserve_old_token_cas_without_copying_sensitive_values() {
    let mut bus = Bus::new("private-native-credential", policies(60_000), false);
    let record = NativeRecord::new(
        bus.relay.relay_now_ms().expect("server time"),
        "native",
        true,
    );
    bus.owner.add(&record);
    let target = record.target.as_ref().expect("exact native target");
    let environment = [relay_core::OpenShellExecEnv {
        name: "SWM1653_FIXTURE_TOKEN".into(),
        value: format!("synthetic-manifest-{}", Uuid::new_v4()),
    }];
    let first = Uuid::new_v4().to_string();
    assert_eq!(
        bus.relay
            .register_openshell_with_run_token(
                &record.registration,
                target,
                &environment,
                None,
                &first,
                None
            )
            .expect("qualified native and credential producers"),
        first
    );
    let observation = bus.owner.last();
    assert_eq!(observation.native_target.as_ref(), Some(target));
    let observation_json =
        serde_json::to_string(&observation).expect("nonsecret observation codec");
    let observation_debug = format!("{observation:?}");
    for text in [&observation_json, &observation_debug] {
        assert!(
            !text.contains(&first)
                && !text.contains(&environment[0].value)
                && !text.contains("sha256:")
        );
    }
    bus.qualify_observation(&record, Purpose::Topology);
    bus.relay
        .commit_identity(&IdentityCommit {
            registration: Some(record.registration.clone()),
            ..Default::default()
        })
        .expect("actual qualified first heartbeat");
    let live = bus.state(&record);
    assert_eq!(live.binding.status, Status::Live);
    let key = format!("{}openshell:recipients", bus.prefix);
    let original: String = bus
        .raw
        .hget(&key, record.registration.name.as_str())
        .expect("private credential record");
    let private: relay_core::OpenShellRegistration =
        serde_json::from_str(&original).expect("exact private shared record");
    assert!(
        private
            .run_token_verifier
            .as_ref()
            .is_some_and(|value| value.starts_with("sha256:"))
    );
    assert!(!original.contains(&first));
    assert!(original.contains(&environment[0].value));
    let private_debug = format!("{private:?}");
    assert!(!private_debug.contains("sha256:") && !private_debug.contains(&environment[0].value));
    assert!(bus.hash().values().all(|value| !value.contains("sha256:")
        && !value.contains(&first)
        && !value.contains(&environment[0].value)));
    bus.relay
        .register_openshell_with_run_token(
            &record.registration,
            target,
            &environment,
            None,
            &first,
            None,
        )
        .expect("exact original token replay");
    let unchanged: String = bus
        .raw
        .hget(&key, record.registration.name.as_str())
        .expect("same private original");
    assert_eq!(unchanged, original);
    let second = Uuid::new_v4().to_string();
    assert!(
        matches!(bus.relay.register_openshell_with_run_token(&record.registration, target, &environment, None, &second, None), Err(Error::Machine(ref rejection)) if rejection.code == RejectionCode::Blocked)
    );
    let wrong = Uuid::new_v4().to_string();
    assert!(
        matches!(bus.relay.register_openshell_with_run_token(&record.registration, target, &environment, None, &second, Some(&wrong)), Err(Error::Machine(ref rejection)) if rejection.code == RejectionCode::Blocked)
    );
    let after_refusal: String = bus
        .raw
        .hget(&key, record.registration.name.as_str())
        .expect("old token remains current");
    assert_eq!(after_refusal, original);
    let url = std::env::var("IX_RELAY_TEST_URL").expect("explicit isolated Redis URL");
    let mut unavailable = Relay::connect(&url, Duration::from_secs(3))
        .expect("independent qualified port client")
        .with_prefix(&bus.prefix)
        .with_machine_policies(policies(60_000))
        .with_registration_owner(Arc::new(NoCredentialQualification(bus.owner.clone())));
    let unknown = machine_unknown(unavailable.register_openshell_with_run_token(
        &record.registration,
        target,
        &environment,
        None,
        &second,
        Some(&first),
    ));
    assert!(
        unknown
            .gaps
            .iter()
            .any(|gap| gap.cause == "native_credential_owner_qualification_unavailable")
    );
    let after_unknown: String = bus
        .raw
        .hget(&key, record.registration.name.as_str())
        .expect("unknown did not rotate credentials");
    assert_eq!(after_unknown, original);
    bus.relay
        .register_openshell_with_run_token(
            &record.registration,
            target,
            &environment,
            None,
            &second,
            Some(&first),
        )
        .expect("actual authorized old-token rotation");
    let rotated: String = bus
        .raw
        .hget(&key, record.registration.name.as_str())
        .expect("rotated private verifier");
    assert_ne!(rotated, original);
    assert_eq!(
        bus.state(&record),
        live,
        "credential rotation is not a lifecycle move"
    );
    let attempted = Uuid::new_v4().to_string();
    let winner = Uuid::new_v4().to_string();
    let (guarded, fault) = machine_fault::intercept(
        &url,
        &bus.prefix,
        machine_fault::Fault::PauseBeforeNativeCredential,
    );
    let mut guarded = guarded
        .with_machine_policies(policies(60_000))
        .with_registration_owner(bus.owner.clone())
        .with_directory_owner(bus.owner.directory.clone());
    let result = std::thread::scope(|scope| {
        let registration = &record.registration;
        let attempted = &attempted;
        let second = &second;
        let environment = &environment;
        let pending = scope.spawn(move || {
            let result = guarded.register_openshell_with_run_token(
                registration,
                target,
                environment,
                None,
                attempted,
                Some(second),
            );
            drop(guarded);
            result
        });
        fault.wait_paused();
        bus.relay
            .register_openshell_with_run_token(
                &record.registration,
                target,
                environment,
                None,
                &winner,
                Some(second),
            )
            .expect("competing actual old-token CAS winner");
        let winner_record: String = bus
            .raw
            .hget(&key, record.registration.name.as_str())
            .expect("winning private original");
        fault.release();
        let result = pending.join().expect("owned bounded credential CAS thread");
        let retained: String = bus
            .raw
            .hget(&key, record.registration.name.as_str())
            .expect("credential race retains winning original");
        assert_eq!(retained, winner_record);
        result
    });
    let report = fault.finish();
    assert_eq!(report.commits, 1);
    assert_eq!(report.reply, 0);
    assert!(
        matches!(result, Err(Error::Machine(ref rejection)) if rejection.code == RejectionCode::StaleRevision)
    );
    assert_eq!(bus.state(&record), live);
    assert!(bus.hash().values().all(|value| !value.contains("sha256:")
        && !value.contains(&environment[0].value)
        && !value.contains(&winner)
        && !value.contains(&attempted)));
}
fn message(record: &NativeRecord, now: i64) -> Message {
    Message {
        from: "synthetic-component-sender".parse().expect("sender"),
        to: Target::Agent(record.registration.name.clone()),
        text: "exact adapter original".into(),
        sent_at_ms: now,
        forwarded: false,
        assignment: None,
    }
}
fn assert_stale_send(bus: &mut Bus, record: &NativeRecord, proof: &DirectoryRecipient) {
    let before = bus
        .relay
        .inbox_len(&record.registration.name)
        .expect("queue before");
    let message = message(record, bus.relay.relay_now_ms().expect("server clock"));
    let result = bus.relay.send_directory(&message, proof);
    assert!(
        matches!(result, Err(Error::DirectoryChanged)),
        "stale protected enqueue result: {result:?}"
    );
    assert_eq!(
        bus.relay
            .inbox_len(&record.registration.name)
            .expect("queue after"),
        before
    );
    assert!(
        bus.relay
            .directory_proof_times(proof)
            .expect("owning proof recheck")
            .is_none()
    );
}

#[test]
#[trace("FR-1575-AC-2", "FR-1576-AC-2", "FR-1576-AC-4", "FR-081-AC-5")]
fn protected_delivery_compares_actual_original_clock_and_binding_at_the_commit() {
    for expire in [true, false] {
        let heartbeat = if expire { 10_000 } else { 60_000 };
        let mut bus = Bus::new(
            if expire {
                "commit-clock"
            } else {
                "commit-binding"
            },
            policies(heartbeat),
            false,
        );
        let record = NativeRecord::new(
            bus.relay.relay_now_ms().expect("server time"),
            "commit",
            false,
        );
        let live = bus.live(&record);
        let proof = bus.publish(&record);
        let original = message(&record, bus.relay.relay_now_ms().expect("server time"));
        bus.relay
            .send_directory(&original, &proof)
            .expect("actual original enqueue");
        let pop = bus
            .relay
            .pop_inbox_budget(
                &record.registration.name,
                std::num::NonZeroUsize::new(1).expect("one original"),
                16 * 1024,
                Claim::new(Popper::Watcher),
            )
            .expect("actual claimed original");
        let batch = pop.batch.expect("actual batch identity");
        let ready = bus
            .relay
            .prepare_delivery(&record.registration.name, batch, Popper::Watcher)
            .expect("unchanged cut actually permits preparation");
        assert_eq!(ready.messages.len(), 1);
        let original_rows: Vec<Vec<u8>> = bus
            .raw
            .lrange(
                format!("{}inflight:{}", bus.prefix, record.registration.name),
                0,
                -1,
            )
            .expect("exact original claimed rows");
        let receipts: Option<Vec<u8>> = redis::cmd("DUMP")
            .arg(format!("{}receipt-meta", bus.prefix))
            .query(&mut bus.raw)
            .expect("original receipt bytes");
        let url = std::env::var("IX_RELAY_TEST_URL").expect("explicit isolated Redis URL");
        let (guarded, fault) = machine_fault::intercept(
            &url,
            &bus.prefix,
            machine_fault::Fault::PauseBeforeProtectedHandoff,
        );
        let mut guarded = guarded
            .with_machine_policies(policies(heartbeat))
            .with_registration_owner(bus.owner.clone())
            .with_directory_owner(bus.owner.directory.clone());
        guarded
            .set_timeout(Duration::from_secs(30))
            .expect("bounded fixture read budget");
        let target = record.registration.name.clone();
        let result = std::thread::scope(|scope| {
            let pending = scope.spawn(move || {
                let result = guarded.prepare_delivery(&target, batch, Popper::Watcher);
                drop(guarded);
                result
            });
            fault.wait_paused();
            let expected_hash = if expire {
                let hash = bus.hash();
                let end = live
                    .binding
                    .lease
                    .as_ref()
                    .expect("actual original P15")
                    .ends_at_ms;
                let budget = Instant::now();
                while bus.relay.relay_now_ms().expect("actual Redis TIME") < end {
                    assert!(
                        budget.elapsed() < Duration::from_secs(15),
                        "original clock must actually elapse within fixture bound"
                    );
                    std::thread::sleep(Duration::from_millis(1));
                }
                hash
            } else {
                let renewed = bus.qualify_observation(&record, Purpose::NativePresence);
                assert_eq!(renewed.next.binding.revision, live.binding.revision + 1);
                bus.hash()
            };
            fault.release();
            let result = pending.join().expect("owned bounded preparation thread");
            assert_eq!(
                bus.hash(),
                expected_hash,
                "refused protected cut adds no machine disposition or outbox"
            );
            result
        });
        let report = fault.finish();
        assert_eq!(report.commits, 1);
        assert_eq!(report.reply, 0, "actual EXEC/Lua refuses the changed cut");
        assert!(!report.dropped);
        assert!(
            matches!(result, Err(Error::HandoffRejected(_))),
            "no delivery snapshot is authorized after the protected cut changes: {result:?}"
        );
        let retained: Vec<Vec<u8>> = bus
            .raw
            .lrange(
                format!("{}inflight:{}", bus.prefix, record.registration.name),
                0,
                -1,
            )
            .expect("original remains claimed");
        assert_eq!(retained, original_rows);
        let retained_receipts: Option<Vec<u8>> = redis::cmd("DUMP")
            .arg(format!("{}receipt-meta", bus.prefix))
            .query(&mut bus.raw)
            .expect("retained receipt bytes");
        assert_eq!(retained_receipts, receipts);
        assert_eq!(
            bus.relay
                .inbox_len(&record.registration.name)
                .expect("original was not cloned"),
            0
        );
    }
}

#[test]
#[trace(
    "FR-008-AC-7",
    "FR-1575-AC-2",
    "FR-1575-AC-4",
    "FR-1576-AC-2",
    "FR-1576-AC-4"
)]
fn normal_owner_hook_publication_lookup_and_enqueue_share_exact_authority() {
    let mut bus = Bus::new("normal-producers", policies(60_000), false);
    let record = NativeRecord::new(
        bus.relay.relay_now_ms().expect("server clock"),
        "code",
        false,
    );
    let live = bus.live(&record);
    let before_outbox = bus.outboxes().len();
    bus.relay
        .register(&record.registration)
        .expect("same business with another observation identity");
    assert_eq!(bus.state(&record), live);
    assert_eq!(bus.outboxes().len(), before_outbox);
    let proof = bus.publish(&record);
    let (_, observed, expires) = bus
        .relay
        .directory_proof_times(&proof)
        .expect("current exact proof")
        .expect("proof remains usable");
    assert!(observed <= bus.relay.relay_now_ms().expect("server clock"));
    assert_eq!(
        expires,
        live.binding.lease.as_ref().expect("P15").ends_at_ms
    );
    let sent = message(&record, bus.relay.relay_now_ms().expect("server clock"));
    assert_eq!(
        bus.relay
            .send_directory(&sent, &proof)
            .expect("protected actual enqueue")
            .as_slice(),
        std::slice::from_ref(&record.registration.name)
    );
    assert_eq!(
        bus.relay
            .inbox_len(&record.registration.name)
            .expect("actual queue"),
        1
    );
    let popped = bus
        .relay
        .pop_inbox_budget(
            &record.registration.name,
            std::num::NonZeroUsize::new(1).expect("one"),
            16 * 1024,
            Claim::new(Popper::Watcher),
        )
        .expect("actual original queue reader");
    assert_eq!(popped.messages.len(), 1);
    let mut expected = sent;
    expected.to = Target::Agent(
        record
            .request
            .address
            .to_string()
            .parse()
            .expect("canonical destination"),
    );
    assert_eq!(popped.messages[0], expected);
    assert_eq!(bus.state(&record).binding, live.binding);
}

#[test]
#[trace("FR-1575-AC-2", "FR-1575-AC-4", "FR-1576-AC-4")]
fn changed_current_binding_and_shared_index_refuse_previously_unique_enqueue() {
    let mut bus = Bus::new("changed-binding", policies(60_000), false);
    let record = NativeRecord::new(
        bus.relay.relay_now_ms().expect("server time"),
        "code",
        false,
    );
    bus.live(&record);
    let proof = bus.publish(&record);
    let prior = bus.state(&record);
    let renewed = bus.qualify_observation(&record, Purpose::NativePresence);
    assert_eq!(renewed.next.binding.status, Status::Live);
    assert_eq!(renewed.next.binding.native, prior.binding.native);
    assert_eq!(renewed.next.binding.revision, prior.binding.revision + 1);
    assert_eq!(
        renewed
            .effects
            .iter()
            .map(|effect| effect.kind)
            .collect::<Vec<_>>(),
        [F::RenewRegistrationLease]
    );
    assert_stale_send(&mut bus, &record, &proof);

    let proof = bus.publish(&record);
    let candidate = NativeRecord::new(
        bus.relay.relay_now_ms().expect("server time"),
        "code",
        false,
    );
    bus.owner.add(&candidate);
    bus.relay
        .register(&candidate.registration)
        .expect("independent Pending candidate via owner");
    assert_eq!(bus.state(&candidate).binding.status, Status::Pending);
    assert_eq!(bus.state(&record).binding.status, Status::Live);
    assert_stale_send(&mut bus, &record, &proof);
    assert_eq!(
        bus.relay
            .agents()
            .expect("current eligibility readers")
            .registrations
            .len(),
        1
    );
}

#[test]
#[trace("FR-1575-AC-2", "FR-1575-AC-4", "FR-1576-AC-2")]
fn exact_server_lease_expiry_refuses_enqueue_without_fabricating_an_expiry_event() {
    let mut bus = Bus::new("lease-boundary", policies(2_000), false);
    let record = NativeRecord::new(
        bus.relay.relay_now_ms().expect("server time"),
        "code",
        false,
    );
    let live = bus.live(&record);
    let proof = bus.publish(&record);
    let ends = live
        .binding
        .lease
        .as_ref()
        .expect("original P15")
        .ends_at_ms;
    let budget = Instant::now();
    while bus.relay.relay_now_ms().expect("actual Redis TIME") < ends {
        assert!(
            budget.elapsed() < Duration::from_secs(5),
            "bounded original deadline observation"
        );
        std::thread::yield_now();
    }
    assert_stale_send(&mut bus, &record, &proof);
    assert_eq!(
        bus.state(&record),
        live,
        "eligibility expiry does not invent an M16 lifecycle input"
    );
    assert!(
        bus.relay
            .current_registration(&record.registration.name)
            .expect("expired eligibility")
            .is_none()
    );
    let outboxes = bus.outboxes().len();
    let url = std::env::var("IX_RELAY_TEST_URL").expect("explicit test service");
    for authority in [None, Some(owner("foreign-clock"))] {
        let mut configured = policies(2_000);
        configured
            .registration
            .as_mut()
            .expect("fixture policy")
            .clock_authority = authority;
        let mut unqualified = Relay::connect(&url, Duration::from_secs(3))
            .expect("independent clock boundary")
            .with_prefix(bus.prefix.clone())
            .with_machine_policies(configured)
            .with_registration_owner(bus.owner.clone())
            .with_directory_owner(bus.owner.directory.clone());
        assert!(
            matches!(unqualified.observe_registration_clock(&record.registration.name),
            Err(Error::Machine(ref rejection)) if rejection.code == RejectionCode::EvidenceUnknown)
        );
    }
    assert_eq!(bus.state(&record), live);
    assert_eq!(bus.outboxes().len(), outboxes);
    let calls = bus
        .owner
        .observations
        .lock()
        .expect("owner invocation records")
        .len();
    bus.relay
        .observe_registration_clock(&record.registration.name)
        .expect("Relay qualifies its actual original clock without M26");
    let stale = bus.state(&record);
    assert_eq!(stale.binding.status, Status::Stale);
    assert_eq!(stale.binding.native, record.native);
    assert_eq!(
        bus.owner
            .observations
            .lock()
            .expect("owner invocation records")
            .len(),
        calls
    );
    let canonical = bus.latest_original(&stale);
    let event = &canonical.event;
    assert_eq!(event.kind, Kind::RegistrationDeadlineElapsed);
    assert_eq!(
        event.deadline.as_ref(),
        live.binding
            .lease
            .as_ref()
            .map(|deadline| &deadline.identity)
    );
    registration_outputs(
        &mut bus,
        &event.identity,
        &stale.binding,
        &[
            F::HoldNewAttempts,
            F::RequestOpenCustodyRecovery,
            F::StartStaleAge,
        ],
        &[O::RegistrationExpired],
    );
}

#[test]
#[trace("FR-1575-AC-4", "FR-1576-AC-4")]
fn independently_issued_new_native_generation_invalidates_the_old_queue_proof() {
    let mut bus = Bus::new("new-native-generation", policies(60_000), false);
    let original = NativeRecord::new(
        bus.relay.relay_now_ms().expect("server time"),
        "code",
        false,
    );
    let old = bus.live(&original);
    let proof = bus.publish(&original);
    let next = original.next_generation();
    assert_eq!(next.native.subject, original.native.subject);
    assert_ne!(next.native.generation, original.native.generation);
    bus.owner.add(&next);
    bus.relay
        .register(&next.registration)
        .expect("owner proves a separately issued new generation");
    let pending = bus.state(&next);
    assert_eq!(pending.binding.status, Status::Pending);
    assert!(
        pending.pane.is_none(),
        "new generation cannot inherit the old committed locator before qualification"
    );
    assert_eq!(pending.binding.native, next.native);
    assert_eq!(pending.binding.queue, old.binding.queue);
    assert_eq!(
        bus.state(&original),
        old,
        "new Pending cannot resurrect or rewrite the old binding"
    );
    assert!(
        bus.relay
            .current_registration(&next.registration.name)
            .expect("new generation not yet Live")
            .is_none()
    );
    assert_stale_send(&mut bus, &original, &proof);
}

#[test]
#[trace("FR-1575-AC-2", "FR-1575-AC-4")]
fn normal_refresh_requests_join_one_original_deadline_and_take_is_nondestructive() {
    let mut bus = Bus::new("refresh", policies(60_000), false);
    let host: MachineName = "unpublished-fixture-host".parse().expect("host");
    bus.relay
        .request_directory_refresh(&host)
        .expect("approved synthetic refresh policy");
    let subject = directory::publication_subject(&host, &owner("directory-watcher"));
    let original = bus
        .relay
        .directory_state(&subject)
        .expect("M15 readback")
        .expect("refresh record");
    assert_eq!(original.state, directory::State::RefreshRequested);
    let refresh = original.refresh.expect("actual original refresh");
    assert!(
        bus.relay
            .take_directory_refresh(&host)
            .expect("watcher reads original request")
    );
    assert!(
        bus.relay
            .take_directory_refresh(&host)
            .expect("second read must retain pending request")
    );
    bus.relay
        .request_directory_refresh(&host)
        .expect("new caller joins original refresh");
    let current = bus
        .relay
        .directory_state(&subject)
        .expect("M15 readback")
        .expect("refresh record");
    assert_eq!(current.refresh.as_ref(), Some(&refresh));
    let emissions: Vec<_> = bus
        .outboxes()
        .into_iter()
        .filter_map(|entry| match entry.output {
            Output::DirectoryEvent(event) => Some(event.kind),
            _ => None,
        })
        .collect();
    assert_eq!(
        emissions,
        [directory::EmissionKind::DirectoryRefreshRequested]
    );
}

#[test]
#[trace("FR-1575-AC-4", "FR-1576-AC-2", "FR-1576-AC-4")]
fn native_v1_and_missing_policy_cannot_create_timerless_pending_or_publish() {
    let mut bus = Bus::new("default-policy", MachinePolicies::default(), false);
    let record = NativeRecord::new(
        bus.relay.relay_now_ms().expect("server time"),
        "code",
        false,
    );
    bus.owner.add(&record);
    let error = machine_unknown(bus.relay.register(&record.registration));
    assert!(
        error
            .gaps
            .iter()
            .any(|gap| gap.cause == "registration_policy_binding_unavailable")
    );
    assert!(
        bus.relay
            .registration_state(&record.subject)
            .expect("no owner state")
            .is_none()
    );
    assert!(bus.outboxes().is_empty());
    machine_unknown(
        bus.relay
            .begin_directory_observation(&record.registration.machine),
    );
    machine_unknown(bus.relay.directory_recipient(&record.request.address));
    machine_unknown(
        bus.relay
            .request_directory_refresh(&record.registration.machine),
    );

    let url = std::env::var("IX_RELAY_TEST_URL").expect("explicit test URL");
    let mut native_v1 = Relay::connect(&url, Duration::from_secs(3))
        .expect("default native owner")
        .with_prefix(bus.prefix.clone())
        .with_machine_policies(policies(60_000));
    let error = machine_unknown(native_v1.register(&record.registration));
    assert!(
        error
            .gaps
            .iter()
            .any(|gap| gap.cause == "native_generation_not_produced_by_v1")
    );
    assert!(
        native_v1
            .registration_for_queue(&record.registration.name)
            .expect("no default-v1 registration")
            .is_none()
    );
    assert!(bus.outboxes().is_empty());

    let mut configured = policies(60_000);
    configured
        .registration
        .as_mut()
        .expect("policy")
        .verification = None;
    configured.directory.as_mut().expect("policy").refresh = None;
    bus.relay = Relay::connect(&url, Duration::from_secs(3))
        .expect("explicit policy gap")
        .with_prefix(bus.prefix.clone())
        .with_machine_policies(configured)
        .with_registration_owner(bus.owner.clone())
        .with_directory_owner(bus.owner.directory.clone());
    machine_unknown(bus.relay.register(&record.registration));
    assert!(
        bus.relay
            .registration_for_queue(&record.registration.name)
            .expect("no timerless Pending")
            .is_none()
    );
    machine_unknown(
        bus.relay
            .request_directory_refresh(&record.registration.machine),
    );
    assert!(bus.outboxes().is_empty());
}

fn registration_outputs(
    bus: &mut Bus,
    cause: &IdentityRef,
    binding: &RegistrationBindingRef,
    effects: &[F],
    emissions: &[O],
) {
    let records: Vec<_> = bus
        .outboxes()
        .into_iter()
        .filter(|record| record.causation == *cause)
        .collect();
    assert_eq!(records.len(), effects.len() + emissions.len());
    for expected in effects {
        assert_eq!(records.iter().filter(|record| matches!(&record.output,
            Output::RegistrationEffect(effect) if effect.kind == *expected && effect.binding == *binding)).count(), 1);
    }
    for expected in emissions {
        assert_eq!(records.iter().filter(|record| matches!(&record.output,
            Output::RegistrationEvent(event) if event.kind == *expected && event.binding == *binding && event.cause == *cause)).count(), 1);
    }
    assert!(
        records
            .iter()
            .all(|record| record.subject == binding.identity)
    );
}

fn held_claim(bus: &mut Bus) -> (NativeRecord, NativeRecord, State) {
    let old = NativeRecord::new(
        bus.relay.relay_now_ms().expect("Redis TIME"),
        "claimed",
        false,
    );
    let live = bus.live(&old);
    queue_original(bus, &old);
    let mail = originals(bus, &old);
    let candidate = NativeRecord::new(
        bus.relay.relay_now_ms().expect("Redis TIME"),
        "claimed",
        false,
    );
    assert_ne!(candidate.native, old.native);
    bus.owner.add(&candidate);
    // Current native topology independently observes the candidate, while the
    // old cached Live binding awaits the operator's actual fence commit.
    bus.owner.observe_topology(&candidate);
    bus.relay
        .register(&candidate.registration)
        .expect("normal candidate Pending admission");
    let pending = bus.state(&candidate);
    assert_eq!(pending.binding.status, Status::Pending);
    assert_eq!(pending.binding.revision, 1);
    assert_eq!(pending.deadlines().count(), 1);
    let original = pending
        .clocks
        .verification
        .as_ref()
        .expect("current original P17")
        .clone();
    let verification = bus.qualify_observation(&candidate, Purpose::Topology);
    let verified = verification.next;
    assert_eq!(verified.binding.status, Status::Verified);
    assert_eq!(verified.binding.revision, 2);
    assert_eq!(verification.clock_changes[0].identity, original.identity);
    assert_eq!(
        verification.clock_changes[0].start_event,
        original.start_event
    );
    assert_eq!(
        verification.clock_changes[0].ended_by,
        Some(bus.owner.last().identity)
    );
    assert_eq!(bus.state(&old), live);
    assert!(
        bus.relay
            .current_registration(&candidate.registration.name)
            .expect("candidate current read")
            .is_none()
    );
    let decision = id(
        "operator_decision",
        "operator-owner",
        &Uuid::new_v4().to_string(),
    );
    let request = ReplacementRequest {
        identity: id("replacement", "relay-owner", &Uuid::new_v4().to_string()),
        cause: decision.clone(),
        old: live.binding.clone(),
        successor: verified.binding.clone(),
    };
    let source = OperatorSource {
        reference: reference(&live, "operator-owner", &decision),
        operator: id(
            "actor",
            "synthetic-authentication",
            &format!("ix-relay/native-observer/{}", old.registration.machine),
        ),
        request: request.clone(),
        native: NativeEvidence {
            reference: reference(&verified, "native-owner", &decision),
            current: candidate.native.clone(),
            superseded: Vec::new(),
            process: candidate.process.clone(),
            thread: candidate.thread.clone(),
            ended: None,
        },
        topology: TopologyEvidence {
            reference: EvidenceRef {
                identity: bus
                    .owner
                    .topology
                    .lock()
                    .expect("observed candidate topology")
                    .get(&candidate.native.generation)
                    .expect("independent topology source")
                    .identity
                    .clone(),
                subject: candidate.subject.clone(),
                revision: verified.binding.revision,
                generation: Some(candidate.native.clone()),
            },
            coverage: Coverage::Complete,
            holders: vec![Holder {
                native: candidate.native.clone(),
                process: candidate.process.clone(),
                thread: candidate.thread.clone(),
                address: candidate.request.address.clone(),
            }],
        },
    };
    bus.owner
        .operators
        .lock()
        .expect("qualified operator source")
        .insert(old.subject.clone(), source);
    let intent = bus
        .relay
        .claim_socket_placement(&old.registration, &candidate.registration)
        .expect("normal operator producer fences the actual old Live holder");
    let cause = bus.owner.last().identity;
    let displaced = bus.state(&old);
    let mut expected = live.binding.clone();
    expected.status = Status::Displaced;
    expected.revision = 4;
    assert_eq!(displaced.binding, expected);
    assert_eq!(
        displaced.deadlines().collect::<Vec<_>>(),
        live.deadlines().collect::<Vec<_>>()
    );
    assert_eq!(displaced.admission, live.admission);
    assert_eq!(displaced.fence.as_ref(), Some(&intent.fence));
    assert_eq!(displaced.replacement.as_ref(), Some(&intent));
    assert_eq!(intent.request, request);
    assert_eq!(intent.phase, ReplacementPhase::Held);
    assert_eq!(bus.state(&candidate), verified);
    registration_outputs(
        bus,
        &cause,
        &displaced.binding,
        &[
            F::FenceGeneration,
            F::ReserveReplacementAdmission,
            F::HoldNewAttempts,
            F::RequestOpenCustodyRecovery,
        ],
        &[O::RegistrationClaimed],
    );
    assert!(
        bus.relay
            .current_registration(&old.registration.name)
            .expect("fenced old read")
            .is_none()
    );
    assert!(
        bus.relay
            .current_registration(&candidate.registration.name)
            .expect("unadmitted candidate read")
            .is_none()
    );
    let outputs = bus.outboxes();
    let retry = bus
        .relay
        .claim_socket_placement(&old.registration, &candidate.registration)
        .expect("same independent operator intent with a distinct transport ID");
    assert_ne!(bus.owner.last().identity, cause);
    assert_eq!(retry, intent);
    assert_eq!(bus.state(&old), displaced);
    assert_eq!(bus.outboxes(), outputs);
    assert_eq!(originals(bus, &old), mail);
    (old, candidate, displaced)
}

fn original_native_end(
    bus: &mut Bus,
    old: &NativeRecord,
    policy: &DurationPolicy,
) -> DisplacedWaitEvidence {
    let source = NativeEndSource {
        native: old.native.clone(),
        process: old.process.clone(),
        thread: old.thread.clone(),
        end: id("native_end", "native-owner", &Uuid::new_v4().to_string()),
    };
    bus.owner
        .ends
        .lock()
        .expect("native owner's independent end source")
        .insert(old.native.generation.clone(), source.clone());
    let before = bus.state(old);
    let outputs = bus.outboxes();
    let lower = bus
        .relay
        .relay_now_ms()
        .expect("Redis TIME before original end");
    bus.relay
        .observe_registration_end(
            &old.registration.name,
            old.registration
                .session_id
                .as_ref()
                .expect("original native session"),
        )
        .expect("normal native-end observation persists one original wait");
    let upper = bus
        .relay
        .relay_now_ms()
        .expect("Redis TIME after original end");
    let wait = bus
        .relay
        .registration_displaced_wait(&old.registration.name)
        .expect("owning wait readback")
        .expect("original wait was committed");
    assert_eq!(
        bus.state(old),
        before,
        "E066 is not a registration lifecycle edge"
    );
    assert_eq!(bus.outboxes(), outputs);
    assert_eq!(wait.end, source.end);
    assert_eq!(wait.deadline.start_event, source.end);
    assert_eq!(wait.deadline.start_revision, before.binding.revision);
    assert_eq!(wait.deadline.subject, old.subject);
    assert_eq!(wait.deadline.generation.as_ref(), Some(&source.native));
    assert_eq!(wait.deadline.purpose, ClockPurpose::Displaced);
    assert_eq!(&wait.deadline.policy, policy);
    assert_eq!(wait.deadline.started.authority, owner("redis-clock"));
    assert_eq!(wait.deadline.started.domain, "synthetic-redis-domain");
    assert!((lower..=upper).contains(&wait.deadline.started.now_ms));
    assert_eq!(
        wait.deadline.ends_at_ms - wait.deadline.started.now_ms,
        i64::try_from(policy.duration_ms).expect("bounded fixture policy")
    );
    assert!(wait.deadline.ended_by.is_none());
    bus.owner
        .displaced
        .lock()
        .expect("separate qualified clock source")
        .insert(
            old.subject.clone(),
            DisplacedClockSource {
                original: wait.clone(),
                native: source.native,
                end: source.end,
                policy: policy.clone(),
            },
        );
    wait
}

fn elapsed_original(bus: &mut Bus, deadline: &relay_core::machine::Deadline) {
    let budget = Instant::now();
    while bus.relay.relay_now_ms().expect("actual Redis TIME") < deadline.ends_at_ms {
        assert!(
            budget.elapsed() < Duration::from_secs(5),
            "bounded original deadline observation"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
#[trace(
    "FR-1576-AC-1",
    "FR-1576-AC-2",
    "FR-1576-AC-3",
    "FR-1576-AC-4",
    "FR-057-AC-10",
    "FR-043-AC-3"
)]
fn normal_move_reserves_one_diagnostic_and_scope_follow_at_the_same_registration_commit() {
    let configured = policies(60_000);
    let mut bus = Bus::new("normal-move", configured.clone(), false);
    let original = NativeRecord::new(
        bus.relay.relay_now_ms().expect("Redis TIME"),
        "before",
        false,
    );
    let live = bus.live(&original);
    let proof = bus.publish(&original);
    queue_original(&mut bus, &original);
    let mail = originals(&mut bus, &original);
    let old_address = original.request.address.to_string();
    let scope = bus
        .relay
        .set_lane_scope(
            &old_address,
            &LaneScope {
                refs: vec![ScopeRef {
                    kind: ScopeRefKind::Ticket,
                    id: "SWM-1653".into(),
                    label: Some("original accepted scope".into()),
                }],
                description: Some("immutable scope carried by this lane move".into()),
                set_by: "fixture-host:adapters:plan".into(),
                set_at_ms: 0,
            },
            0,
        )
        .expect("public original scope producer");
    let mut moved = original.clone();
    let mut place = original
        .registration
        .place
        .clone()
        .expect("independently observed original place");
    place.tab = "after".into();
    moved.registration.place = Some(place.clone());
    let new_address = moved
        .registration
        .full_address()
        .expect("observed new native address");
    assert_ne!(new_address, original.request.address);
    assert_eq!(
        moved.request, original.request,
        "native topology does not rewrite immutable admission business payload"
    );
    bus.owner.add(&moved);
    bus.owner.observe_topology(&moved);
    assert_eq!(
        bus.relay
            .refresh_place(&original.registration.name, &place, i64::MAX, true)
            .expect("normal T11 observation starts bounded relink"),
        PlaceRefresh::Unchanged
    );
    let t11 = bus.owner.last();
    let relinking = bus.state(&original);
    let mut expected = live.binding.clone();
    expected.status = Status::Relinking;
    expected.revision = 4;
    assert_eq!(relinking.binding, expected);
    assert_eq!(relinking.admission, live.admission);
    assert_eq!(relinking.binding.lease, live.binding.lease);
    assert_eq!(relinking.clocks.verification, live.clocks.verification);
    assert_eq!(relinking.clocks.stale, live.clocks.stale);
    let deadline = relinking
        .deadline(ClockPurpose::Relink)
        .expect("original T11 P17")
        .clone();
    assert_eq!(deadline.purpose, ClockPurpose::Relink);
    assert_eq!(deadline.start_event, t11.identity);
    assert_eq!(deadline.start_revision, relinking.binding.revision);
    assert_eq!(
        deadline.policy,
        configured
            .registration
            .as_ref()
            .expect("policy")
            .relink
            .clone()
            .expect("P17")
    );
    registration_outputs(
        &mut bus,
        &t11.identity,
        &relinking.binding,
        &[F::HoldNewAttempts, F::StartRelinkDeadline],
        &[],
    );
    assert!(
        bus.relay
            .recent_moves(10)
            .expect("pre-move diagnostic reader")
            .entries
            .is_empty()
    );
    assert_eq!(
        bus.relay
            .lane_scope(&old_address)
            .expect("old scope before actual move"),
        Some(scope.clone())
    );
    assert!(
        bus.relay
            .lane_scope(&new_address.to_string())
            .expect("new scope before actual move")
            .is_none()
    );
    assert_stale_send(&mut bus, &original, &proof);
    let cut = bus.hash();
    assert!(!cut.contains_key("move-history"));
    assert!(!cut.contains_key("scope-follow-pending"));
    let url = std::env::var("IX_RELAY_TEST_URL").expect("explicit test service");
    let (guarded, fault) =
        machine_fault::intercept(&url, &bus.prefix, machine_fault::Fault::PauseBeforeForward);
    let mut guarded = guarded
        .with_machine_policies(configured)
        .with_registration_owner(bus.owner.clone())
        .with_directory_owner(bus.owner.directory.clone());
    let result = std::thread::scope(|threads| {
        let name = &original.registration.name;
        let place = &place;
        let pending = threads.spawn(move || {
            let result = guarded.refresh_place(name, place, i64::MAX, true);
            drop(guarded);
            result
        });
        fault.wait_paused();
        assert_eq!(
            bus.hash(),
            cut,
            "no diagnostic/scope-follow projection before the actual M16 commit"
        );
        assert_eq!(bus.state(&original), relinking);
        assert_eq!(
            bus.relay
                .lane_scope(&old_address)
                .expect("original scope at held commit"),
            Some(scope.clone())
        );
        fault.release();
        pending.join().expect("bounded actual move producer thread")
    });
    let report = fault.finish();
    assert_eq!(report.commits, 1);
    assert_eq!(report.reply, 1);
    let PlaceRefresh::Renamed(diagnostic) = result.expect("normal T12 admitted move") else {
        panic!("a committed same-pane label change returns its exact Rename diagnostic")
    };
    let t12 = bus.owner.last();
    let current = bus.state(&original);
    let mut expected = live.binding.clone();
    expected.status = Status::Live;
    expected.revision = 5;
    expected.address = new_address.clone();
    expected.lease = current.binding.lease.clone();
    assert_eq!(current.binding, expected);
    assert_eq!(current.admission, live.admission);
    let lease = current
        .binding
        .lease
        .as_ref()
        .expect("T12 approved P15 original");
    assert_ne!(
        lease.identity,
        live.binding.lease.as_ref().expect("old P15").identity
    );
    assert_eq!(lease.start_event, t12.identity);
    assert_eq!(
        lease.policy,
        registration_policy(60_000).heartbeat.expect("P15")
    );
    let original_outcome = bus.outcome(&t12.identity);
    let retained = original_outcome
        .clock_changes
        .iter()
        .find(|item| item.identity == deadline.identity)
        .expect("canonical original P17 closure");
    let mut ended = deadline;
    ended.ended_by = Some(t12.identity.clone());
    assert_eq!(retained, &ended);
    registration_outputs(
        &mut bus,
        &t12.identity,
        &current.binding,
        &[
            F::UpdatePlace,
            F::CancelRelinkDeadline,
            F::AdmitLive,
            F::RenewRegistrationLease,
        ],
        &[O::RegistrationRelinked],
    );
    let expected_diagnostic = MoveEvent {
        lead: original.registration.name.clone(),
        machine: original.registration.machine.clone(),
        kind: MoveKind::Rename,
        session_id: original.registration.session_id.clone(),
        previous_pane: None,
        pane: original.registration.herdr_pane.clone(),
        old_place: original.registration.place.clone(),
        new_place: Some(place.clone()),
        at_ms: lease.started.now_ms,
    };
    assert_eq!(*diagnostic, expected_diagnostic);
    let fields = bus.hash();
    let history: Vec<(IdentityRef, MoveEvent)> = stored_field(&fields, "move-history");
    assert_eq!(
        history,
        [(t12.identity.clone(), expected_diagnostic.clone())]
    );
    let follow_field = format!(
        "scope-follow/{}",
        serde_json::to_string(&t12.identity).expect("shared semantic identity")
    );
    let follow: MoveEvent = stored_field(&fields, &follow_field);
    let pending: Vec<IdentityRef> = stored_field(&fields, "scope-follow-pending");
    assert_eq!(follow, expected_diagnostic);
    assert_eq!(pending.as_slice(), std::slice::from_ref(&t12.identity));
    assert_eq!(
        bus.relay
            .recent_moves(10)
            .expect("owning diagnostic readback")
            .entries
            .as_slice(),
        std::slice::from_ref(&expected_diagnostic)
    );
    let legacy: usize = bus
        .raw
        .xlen(format!("{}health:moves", bus.prefix))
        .expect("no parallel legacy diagnostic writer");
    assert_eq!(legacy, 0);
    assert_eq!(
        bus.relay
            .lane_scope(&old_address)
            .expect("scope original awaits dispatch"),
        Some(scope.clone())
    );
    bus.relay
        .drain_registration_scope_follows(&original.registration.machine)
        .expect("public dispatch of exact retained scope-follow original");
    assert_eq!(
        bus.relay
            .lane_scope(&new_address.to_string())
            .expect("scope follows admitted native generation"),
        Some(scope)
    );
    assert!(
        bus.relay
            .lane_scope(&old_address)
            .expect("old scope transferred")
            .is_none()
    );
    let pending: Vec<IdentityRef> = stored_field(&bus.hash(), "scope-follow-pending");
    assert!(pending.is_empty());
    assert_eq!(
        stored_field::<MoveEvent>(&bus.hash(), &follow_field),
        expected_diagnostic
    );
    assert_stale_send(&mut bus, &original, &proof);
    let revision = bus
        .relay
        .begin_directory_observation(&moved.registration.machine)
        .expect("complete new current publication observation");
    let source = bus.owner.directory.acquire(&revision, None);
    assert!(
        bus.relay
            .publish_directory(
                &revision,
                &source,
                std::slice::from_ref(&moved.registration)
            )
            .expect("normal complete M15 publication of moved owner readback")
    );
    let DirectoryRead::Unique(new_proof) = bus
        .relay
        .directory_recipient(&new_address)
        .expect("new-address M15 proof")
    else {
        panic!("complete current new-address publication resolves uniquely")
    };
    assert_eq!(new_proof.proof.binding.as_ref(), Some(&current.binding));
    assert!(
        bus.relay
            .directory_proof_times(&new_proof)
            .expect("owning publication/registration proof")
            .is_some()
    );
    assert!(!matches!(
        bus.relay
            .directory_recipient(&original.request.address)
            .expect("old address complete lookup"),
        DirectoryRead::Unique(_)
    ));
    let outputs = bus.outboxes();
    assert_eq!(
        bus.relay
            .refresh_place(&original.registration.name, &place, 0, true)
            .expect("exact already moved topology"),
        PlaceRefresh::Unchanged
    );
    assert_eq!(bus.state(&original), current);
    assert_eq!(bus.outboxes(), outputs);
    assert_eq!(
        bus.relay
            .recent_moves(10)
            .expect("one diagnostic after retry")
            .entries,
        [expected_diagnostic]
    );
    assert_eq!(originals(&mut bus, &original), mail);
}

fn stored_field<T: serde::de::DeserializeOwned>(
    fields: &BTreeMap<String, String>,
    name: &str,
) -> T {
    let stored: serde_json::Value =
        serde_json::from_str(fields.get(name).expect("actual committed field"))
            .expect("stored machine schema");
    serde_json::from_value(stored["value"].clone()).expect("shared typed original")
}

fn relocated(original: &NativeRecord, workspace: &str, tab: &str, pane: &str) -> NativeRecord {
    let mut moved = original.clone();
    // These coordinates are a separately issued topology source record. The
    // metadata below is only the candidate projection checked by production.
    moved.pane = Some(PaneLocator {
        machine: "fixture-host".parse().expect("source host"),
        workspace: workspace.parse().expect("source workspace ID"),
        tab: tab.parse().expect("source tab ID"),
        pane: pane.parse().expect("source pane ID"),
    });
    moved.registration.herdr_pane = Some(pane.parse().expect("candidate pane"));
    let ids = moved
        .registration
        .place
        .as_mut()
        .expect("candidate place")
        .herdr_ids
        .as_mut()
        .expect("candidate association");
    ids.workspace = workspace.parse().expect("candidate workspace ID");
    ids.tab = tab.parse().expect("candidate tab ID");
    ids.pane = pane.parse().expect("candidate pane ID");
    assert_eq!(moved.request, original.request);
    assert_eq!(
        moved.registration.full_address(),
        original.registration.full_address()
    );
    moved
}

fn indexed_live_bindings(bus: &mut Bus) -> Vec<RegistrationBindingRef> {
    bus.hash()
        .iter()
        .filter(|(field, _)| field.starts_with("address/"))
        .flat_map(|(_, raw)| {
            let stored: serde_json::Value = serde_json::from_str(raw).expect("actual index schema");
            serde_json::from_value::<Vec<RegistrationBindingRef>>(stored["value"]["live"].clone())
                .expect("shared actual indexed binding refs")
        })
        .collect()
}

#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4", "FR-043-AC-3", "FR-043-AC-4")]
fn normal_same_label_locator_move_commits_one_original_relink_and_fences_old_m15_proof() {
    for (workspace, tab, pane) in [("w1", "w1:t1", "w1:p2"), ("w2", "w2:t3", "w1:p1")] {
        let configured = policies(60_000);
        let mut bus = Bus::new("same-label-locator", configured.clone(), false);
        let original = NativeRecord::new(
            bus.relay.relay_now_ms().expect("Redis TIME"),
            "same-label",
            false,
        );
        let live = bus.live(&original);
        assert_eq!(live.pane, original.pane);
        let proof = bus.publish(&original);
        queue_original(&mut bus, &original);
        let mail = originals(&mut bus, &original);
        let moved = relocated(&original, workspace, tab, pane);
        assert_ne!(moved.pane, original.pane);
        assert!(
            !relay_core::registration::same_location_projection(
                &original.registration,
                &moved.registration
            )
            .expect("complete candidates")
        );
        bus.owner.add(&moved);
        bus.owner.observe_topology(&moved);
        let place = moved
            .registration
            .place
            .as_ref()
            .expect("observed candidate place");
        let pane_changed = moved.registration.herdr_pane != original.registration.herdr_pane;
        if pane_changed {
            assert!(
                bus.relay
                    .relink_pane(
                        &original.registration,
                        moved
                            .registration
                            .herdr_pane
                            .as_ref()
                            .expect("candidate pane"),
                        place,
                        i64::MAX
                    )
                    .expect("actual T11 producer")
                    .is_none()
            );
        } else {
            assert_eq!(
                bus.relay
                    .refresh_place(&original.registration.name, place, i64::MAX, true)
                    .expect("source coordinate T11 producer"),
                PlaceRefresh::Unchanged
            );
        }
        let observed = bus.owner.last();
        let moving = bus.state(&original);
        assert_eq!(moving.binding.status, Status::Relinking);
        assert_eq!(moving.binding.revision, 4);
        assert_eq!(moving.binding.address, live.binding.address);
        assert_eq!(moving.binding.native, live.binding.native);
        assert_eq!(moving.binding.queue, live.binding.queue);
        assert_eq!(moving.pane, live.pane);
        assert!(
            indexed_live_bindings(&mut bus).is_empty(),
            "held location is not an eligible Live address holder"
        );
        assert_eq!(moving.admission, live.admission);
        assert_eq!(moving.binding.lease, live.binding.lease);
        assert_eq!(moving.clocks.verification, live.clocks.verification);
        assert_eq!(moving.clocks.stale, live.clocks.stale);
        let deadline = moving
            .deadline(ClockPurpose::Relink)
            .expect("actual original P17")
            .clone();
        assert_eq!(deadline.start_event, observed.identity);
        assert_eq!(deadline.purpose, ClockPurpose::Relink);
        assert_eq!(
            deadline.policy,
            configured
                .registration
                .as_ref()
                .expect("policy")
                .relink
                .clone()
                .expect("approved synthetic P17")
        );
        registration_outputs(
            &mut bus,
            &observed.identity,
            &moving.binding,
            &[F::HoldNewAttempts, F::StartRelinkDeadline],
            &[],
        );
        assert_eq!(
            bus.relay
                .registration_observations(&original.registration.machine)
                .expect("checked owning metadata"),
            std::slice::from_ref(&original.registration)
        );
        assert!(
            bus.relay
                .recent_moves(10)
                .expect("no premature diagnostics")
                .entries
                .is_empty()
        );
        assert_stale_send(&mut bus, &original, &proof);
        let fields = bus.hash();
        let outputs = bus.outboxes();
        let url = std::env::var("IX_RELAY_TEST_URL").expect("explicit disposable test service");
        let mut restarted = Relay::connect(&url, Duration::from_secs(3))
            .expect("new actual adapter")
            .with_prefix(bus.prefix.clone())
            .with_machine_policies(configured)
            .with_registration_owner(bus.owner.clone())
            .with_directory_owner(bus.owner.directory.clone());
        let replay = restarted
            .observe_native_registration(&observed)
            .expect("exact original T11 retry after restart");
        assert!(replay.replay);
        assert_eq!(
            replay.result.expect("original T11 disposition").next,
            moving
        );
        assert_eq!(bus.hash(), fields);
        assert_eq!(bus.outboxes(), outputs);
        if pane_changed {
            assert!(
                restarted
                    .relink_pane(
                        &original.registration,
                        moved
                            .registration
                            .herdr_pane
                            .as_ref()
                            .expect("candidate pane"),
                        place,
                        0
                    )
                    .expect("actual T12 producer")
                    .is_some()
            );
        } else {
            assert_eq!(
                restarted
                    .refresh_place(&original.registration.name, place, 0, true)
                    .expect("source ID T12 producer"),
                PlaceRefresh::Refreshed
            );
        }
        let finished = bus.owner.last();
        let current = bus.state(&original);
        assert_eq!(current.binding.status, Status::Live);
        assert_eq!(current.binding.revision, 5);
        assert_eq!(current.binding.address, live.binding.address);
        assert_eq!(current.binding.native, original.native);
        assert_eq!(current.binding.queue, original.registration.name);
        assert_eq!(current.pane, moved.pane);
        assert_eq!(
            indexed_live_bindings(&mut bus),
            std::slice::from_ref(&current.binding)
        );
        assert_eq!(current.admission, live.admission);
        let metadata = bus
            .relay
            .current_registration(&original.registration.name)
            .expect("eligible exact current read")
            .expect("sole Live holder")
            .metadata;
        assert_renewed_metadata(
            &metadata,
            &moved.registration,
            current
                .binding
                .lease
                .as_ref()
                .expect("original qualified P15"),
        );
        let mut ended = deadline.clone();
        ended.ended_by = Some(finished.identity.clone());
        assert!(
            bus.outcome(&finished.identity)
                .clock_changes
                .contains(&ended)
        );
        assert!(current.clocks.relink.is_none());
        registration_outputs(
            &mut bus,
            &finished.identity,
            &current.binding,
            &[
                F::UpdatePlace,
                F::CancelRelinkDeadline,
                F::AdmitLive,
                F::RenewRegistrationLease,
            ],
            &[O::RegistrationRelinked],
        );
        let diagnostic = MoveEvent {
            lead: original.registration.name.clone(),
            machine: original.registration.machine.clone(),
            kind: if pane_changed {
                MoveKind::Relink
            } else {
                MoveKind::Rename
            },
            session_id: original.registration.session_id.clone(),
            previous_pane: pane_changed
                .then(|| original.registration.herdr_pane.clone())
                .flatten(),
            pane: moved.registration.herdr_pane.clone(),
            old_place: original.registration.place.clone(),
            new_place: moved.registration.place.clone(),
            at_ms: current
                .binding
                .lease
                .as_ref()
                .expect("new approved P15")
                .started
                .now_ms,
        };
        assert_eq!(
            bus.relay
                .recent_moves(10)
                .expect("one actual committed diagnostic")
                .entries,
            std::slice::from_ref(&diagnostic)
        );
        let fields = bus.hash();
        let history: Vec<(IdentityRef, MoveEvent)> = stored_field(&fields, "move-history");
        assert_eq!(history, [(finished.identity.clone(), diagnostic.clone())]);
        let follow_field = format!(
            "scope-follow/{}",
            serde_json::to_string(&finished.identity).expect("source identity")
        );
        assert_eq!(
            stored_field::<MoveEvent>(&fields, &follow_field),
            diagnostic
        );
        assert_eq!(
            stored_field::<Vec<IdentityRef>>(&fields, "scope-follow-pending"),
            std::slice::from_ref(&finished.identity)
        );
        assert!(!bus.outboxes().iter().any(|item| matches!(&item.output, Output::RegistrationEvent(event) if event.kind == O::RegistrationRetired)));
        assert_stale_send(&mut bus, &original, &proof);
        let outputs = bus.outboxes();
        let fields = bus.hash();
        let replay = restarted
            .observe_native_registration(&finished)
            .expect("exact original T12 retry");
        assert!(replay.replay);
        assert_eq!(
            replay.result.expect("original T12 disposition").next,
            current
        );
        assert_eq!(bus.outboxes(), outputs);
        assert_eq!(bus.hash(), fields);
        let new_proof = bus.publish(&moved);
        assert_eq!(new_proof.proof.binding.as_ref(), Some(&current.binding));
        let fields = bus.hash();
        assert_eq!(
            restarted
                .refresh_place(&original.registration.name, place, i64::MAX, true)
                .expect("unchanged exact candidate after restart"),
            PlaceRefresh::Unchanged
        );
        assert_eq!(bus.hash(), fields);
        assert_eq!(bus.state(&original), current);
        assert_eq!(originals(&mut bus, &original), mail);
    }
}

#[test]
#[trace("FR-1576-AC-4", "FR-043-AC-4")]
fn diagnostic_timestamps_do_not_move_a_locator_and_only_qualified_presence_renews_p15() {
    let mut bus = Bus::new("locator-timestamp-noop", policies(60_000), false);
    let original = NativeRecord::new(
        bus.relay.relay_now_ms().expect("Redis TIME"),
        "same-label",
        false,
    );
    let live = bus.live(&original);
    let mut diagnostic = original.clone();
    diagnostic.registration.last_seen_ms += 100_000;
    diagnostic
        .registration
        .place
        .as_mut()
        .expect("place")
        .herdr_ids
        .as_mut()
        .expect("source IDs")
        .verified_at_ms += 200_000;
    assert!(
        relay_core::registration::same_location_projection(
            &original.registration,
            &diagnostic.registration
        )
        .expect("complete same physical projection")
    );
    bus.owner.add(&diagnostic);
    bus.owner.observe_topology(&diagnostic);
    let calls = bus
        .owner
        .observations
        .lock()
        .expect("actual owner calls")
        .len();
    let fields = bus.hash();
    assert_eq!(
        bus.relay
            .refresh_place(
                &original.registration.name,
                diagnostic
                    .registration
                    .place
                    .as_ref()
                    .expect("candidate diagnostic place"),
                i64::MAX,
                true
            )
            .expect("diagnostic-only observation"),
        PlaceRefresh::Unchanged
    );
    assert_eq!(bus.hash(), fields);
    assert_eq!(bus.state(&original), live);
    assert_eq!(
        bus.owner
            .observations
            .lock()
            .expect("no topology move dispatch")
            .len(),
        calls
    );
    let renewed = bus.qualify_observation(&diagnostic, Purpose::NativePresence);
    assert_eq!(
        renewed
            .effects
            .iter()
            .map(|effect| effect.kind)
            .collect::<Vec<_>>(),
        [F::RenewRegistrationLease]
    );
    assert!(renewed.emissions.is_empty());
    assert_eq!(renewed.next.pane, live.pane);
    assert_eq!(renewed.next.binding.native, live.binding.native);
    assert_eq!(renewed.next.binding.queue, live.binding.queue);
    assert_eq!(renewed.next.binding.revision, live.binding.revision + 1);
    assert_ne!(renewed.next.binding.lease, live.binding.lease);
    let renewed_clock = renewed
        .next
        .binding
        .lease
        .as_ref()
        .expect("actual approved current P15");
    assert!(renewed_clock.started.now_ms <= bus.relay.relay_now_ms().expect("actual Redis TIME"));
    assert_eq!(
        renewed_clock.ends_at_ms - renewed_clock.started.now_ms,
        60_000
    );
    assert!(
        renewed_clock.started.now_ms < diagnostic.registration.last_seen_ms,
        "diagnostic future time supplies no clock authority"
    );
    assert!(
        bus.relay
            .recent_moves(10)
            .expect("no false timestamp move diagnostic")
            .entries
            .is_empty()
    );
    let fields = bus.hash();
    assert!(!fields.contains_key("move-history") && !fields.contains_key("scope-follow-pending"));
    let url = std::env::var("IX_RELAY_TEST_URL").expect("explicit test URL");
    let mut unavailable = Relay::connect(&url, Duration::from_secs(3))
        .expect("default native v1 client")
        .with_prefix(bus.prefix.clone())
        .with_machine_policies(policies(60_000));
    let observation = RegistrationObservation::without_generation(
        Purpose::NativePresence,
        &diagnostic.registration,
    );
    let refused = unavailable
        .observe_native_registration(&observation)
        .expect("retained unqualified observation");
    assert_eq!(
        refused
            .result
            .expect_err("equal projection/time does not authorize native presence")
            .code,
        RejectionCode::EvidenceUnknown
    );
    assert_eq!(bus.state(&original), renewed.next);
    let mut missing = policies(60_000);
    missing.registration.as_mut().expect("policy").heartbeat = None;
    let mut unapproved = Relay::connect(&url, Duration::from_secs(3))
        .expect("missing-P15 client")
        .with_prefix(bus.prefix.clone())
        .with_machine_policies(missing)
        .with_registration_owner(bus.owner.clone())
        .with_directory_owner(bus.owner.directory.clone());
    let mut observation = RegistrationObservation::without_generation(
        Purpose::NativePresence,
        &diagnostic.registration,
    );
    observation.admission = Some(
        bus.owner
            .qualify(&observation, Some(&renewed.next))
            .expect("independent actual presence records"),
    );
    let refused = unapproved
        .observe_native_registration(&observation)
        .expect("retained policy refusal");
    assert_eq!(
        refused
            .result
            .expect_err("new diagnostic timestamp does not approve P15")
            .code,
        RejectionCode::EvidenceUnknown
    );
    assert_eq!(bus.state(&original), renewed.next);
    assert!(
        bus.relay
            .recent_moves(10)
            .expect("still no invented diagnostic")
            .entries
            .is_empty()
    );
    let mut partial = diagnostic.registration.clone();
    partial.place.as_mut().expect("place").herdr_ids = None;
    assert_eq!(
        relay_core::registration::pane_projection(&partial)
            .expect_err("partial association is unknown, not absent")
            .code,
        RejectionCode::EvidenceUnknown
    );
    let mut foreign = diagnostic.registration.clone();
    foreign
        .place
        .as_mut()
        .expect("place")
        .herdr_ids
        .as_mut()
        .expect("IDs")
        .session_id = Uuid::new_v4()
        .to_string()
        .parse()
        .expect("foreign native session");
    assert_eq!(
        relay_core::registration::pane_projection(&foreign)
            .expect_err("foreign session candidate is unknown")
            .code,
        RejectionCode::EvidenceUnknown
    );
}

#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4", "FR-043-AC-4")]
fn inconsistent_old_metadata_cannot_be_repaired_from_a_new_location_candidate() {
    for corruption in ["address", "queue", "session"] {
        let mut bus = Bus::new("old-pane-projection-refusal", policies(60_000), false);
        let original = NativeRecord::new(
            bus.relay.relay_now_ms().expect("Redis TIME"),
            "same-label",
            false,
        );
        let live = bus.live(&original);
        queue_original(&mut bus, &original);
        let mail = originals(&mut bus, &original);
        let candidate = relocated(&original, "w2", "w2:t4", "w2:p2");
        bus.owner.add(&candidate);
        bus.owner.observe_topology(&candidate);
        let metadata_field = format!(
            "metadata/{}",
            serde_json::to_string(&original.subject).unwrap()
        );
        let original_fields = bus.hash();
        let mut stored: serde_json::Value = serde_json::from_str(
            original_fields
                .get(&metadata_field)
                .expect("actual committed metadata"),
        )
        .expect("shared stored codec");
        let mut invalid = original.registration.clone();
        match corruption {
            "address" => invalid.place.as_mut().unwrap().workspace = "foreign-label".into(),
            "queue" => invalid.name = "foreign-queue".parse().unwrap(),
            "session" => {
                let foreign: SessionId = "foreign-session".parse().unwrap();
                invalid.session_id = Some(foreign.clone());
                invalid
                    .place
                    .as_mut()
                    .unwrap()
                    .herdr_ids
                    .as_mut()
                    .unwrap()
                    .session_id = foreign;
            }
            _ => unreachable!("closed negative-corruption fixtures"),
        }
        // Negative storage corruption after actual T01/T03/T05; no lifecycle or index is primed.
        stored["value"] = serde_json::to_value(invalid).unwrap();
        let _: () = bus
            .raw
            .hset(
                format!("{}machine-authority:v2", bus.prefix),
                metadata_field,
                serde_json::to_string(&stored).unwrap(),
            )
            .unwrap();
        let fields = bus.hash();
        let error = bus
            .relay
            .observe_registration_topology(&candidate.registration)
            .expect_err(
                "new qualified input cannot repair an inconsistent committed old projection",
            );
        assert!(
            matches!(error, Error::Machine(ref refusal) if refusal.code == RejectionCode::EvidenceUnknown),
            "{corruption}: {error:?}"
        );
        assert_eq!(bus.state(&original), live);
        assert_eq!(bus.hash(), fields);
        assert_eq!(originals(&mut bus, &original), mail);
    }
}

#[test]
#[trace("FR-008-AC-4", "FR-008-AC-7", "FR-1576-AC-4", "FR-1575-AC-1")]
fn corrupt_current_records_are_reported_without_hiding_healthy_registrations() {
    for corruption in [
        "json",
        "utf8",
        "schema",
        "model",
        "oversized",
        "metadata",
        "queue",
    ] {
        let mut bus = Bus::new("corrupt-current-inventory", policies(60_000), false);
        let now = bus.relay.relay_now_ms().unwrap();
        let healthy = NativeRecord::new(now, "healthy", false);
        let bad = relocated(
            &NativeRecord::new(now, "bad", false),
            "w2",
            "w2:t1",
            "w2:p1",
        );
        let healthy_live = bus.live(&healthy);
        bus.live(&bad);
        queue_original(&mut bus, &bad);
        let mail = originals(&mut bus, &bad);
        let authority = format!("{}machine-authority:v2", bus.prefix);
        let subject = serde_json::to_string(&bad.subject).unwrap();
        let field = match corruption {
            "metadata" => format!("metadata/{subject}"),
            "queue" => format!(
                "queue/{}",
                serde_json::to_string(&bad.registration.name).unwrap()
            ),
            _ => format!("registration/{subject}"),
        };
        let original: String = bus.raw.hget(&authority, &field).unwrap();
        let mut stored: serde_json::Value = serde_json::from_str(&original).unwrap();
        let changed = match corruption {
            "json" => b"{invalid".to_vec(),
            "utf8" => vec![0xff, 0xfe],
            "schema" => {
                stored["schema"] = serde_json::json!(999);
                serde_json::to_vec(&stored).unwrap()
            }
            "model" => {
                stored["model_revision"] = serde_json::json!("unsupported-model");
                serde_json::to_vec(&stored).unwrap()
            }
            "oversized" => vec![b' '; 1_048_577],
            "metadata" => {
                stored["value"]["name"] = serde_json::json!("foreign-queue");
                serde_json::to_vec(&stored).unwrap()
            }
            "queue" => {
                stored["value"] = serde_json::to_value(&healthy.subject).unwrap();
                serde_json::to_vec(&stored).unwrap()
            }
            _ => unreachable!("closed corruption cases"),
        };
        // Only negative corruption is injected; both lifecycle producers above are real.
        let _: () = bus.raw.hset(&authority, &field, &changed).unwrap();
        let before: BTreeMap<String, Vec<u8>> = bus.raw.hgetall(&authority).unwrap();
        let listed = bus
            .relay
            .agents()
            .expect("one corrupt record cannot abort healthy listing");
        assert_eq!(listed.registrations.len(), 1, "{corruption}");
        assert_eq!(listed.registrations[0].name, healthy.registration.name);
        assert_eq!(listed.skipped.len(), 1, "{corruption}");
        assert_eq!(listed.skipped[0].field, format!("{authority}/{field}"));
        assert!(
            listed.skipped[0].raw.is_empty(),
            "owning record is never legacy salvage"
        );
        let observed = bus
            .relay
            .registration_observation_inventory(&bad.registration.machine)
            .unwrap();
        assert_eq!(observed.registrations.len(), 1);
        assert_eq!(observed.skipped.len(), 1);
        assert!(
            matches!(
                bus.relay.agent(&bad.registration.name),
                Err(Error::Decode { .. } | Error::Machine(_))
            ),
            "direct bad read remains a typed error: {corruption}"
        );
        assert!(
            matches!(
                bus.relay.registration_observations(&bad.registration.machine),
                Err(Error::Machine(ref refusal)) if refusal.code == RejectionCode::EvidenceUnknown
            ),
            "incomplete inventory cannot become authoritative absence: {corruption}"
        );
        assert_eq!(bus.state(&healthy), healthy_live);
        assert_eq!(originals(&mut bus, &bad), mail);
        let after: BTreeMap<String, Vec<u8>> = bus.raw.hgetall(&authority).unwrap();
        assert_eq!(
            after, before,
            "diagnostic and failed authority reads never write: {corruption}"
        );
    }
}

#[test]
#[trace("FR-1575-AC-1", "FR-1575-AC-4", "FR-036-AC-9")]
fn socket_only_fallback_cannot_replace_an_actual_qualified_complete_publication() {
    let mut bus = Bus::new(
        "qualified-publication-socket-refusal",
        policies(60_000),
        false,
    );
    let record = NativeRecord::new(bus.relay.relay_now_ms().unwrap(), "lead", false);
    bus.live(&record);
    let recipient = bus.publish(&record);
    queue_original(&mut bus, &record);
    let mail = originals(&mut bus, &record);
    let before = bus.hash();
    assert!(
        matches!(bus.relay.publish_directory_if_absent(&record.registration.machine, recipient.revision() + 1, &[]), Err(Error::Machine(ref refusal)) if refusal.code == RejectionCode::EvidenceUnknown)
    );
    assert_eq!(bus.hash(), before);
    assert_eq!(originals(&mut bus, &record), mail);
    let DirectoryRead::Unique(current) = bus
        .relay
        .directory_recipient(&record.request.address)
        .unwrap()
    else {
        panic!("qualified complete publication survives an unqualified supplement");
    };
    assert_eq!(current.revision(), recipient.revision());
    assert_eq!(current.proof.binding, recipient.proof.binding);
}

#[test]
#[trace("FR-1575-AC-4", "FR-1576-AC-4")]
fn qualified_directory_send_with_a_wrong_log_type_leaves_no_partial_enqueue() {
    let mut bus = Bus::new("qualified-wrong-log-atomicity", policies(60_000), false);
    let record = NativeRecord::new(bus.relay.relay_now_ms().unwrap(), "lead", false);
    bus.live(&record);
    let recipient = bus.publish(&record);
    let before = bus.hash();
    let _: () = bus
        .raw
        .set(format!("{}log", bus.prefix), "wrong-type")
        .unwrap();
    let message = message(&record, bus.relay.relay_now_ms().unwrap());
    assert!(bus.relay.send_directory(&message, &recipient).is_err());
    assert_eq!(bus.relay.inbox_len(&record.registration.name).unwrap(), 0);
    assert_eq!(bus.hash(), before);
    assert_eq!(
        bus.raw
            .get::<_, String>(format!("{}log", bus.prefix))
            .unwrap(),
        "wrong-type"
    );
}

#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4", "FR-043-AC-4")]
fn same_label_locator_cas_loses_to_an_actual_qualified_second_move_without_partial_writes() {
    let mut bus = Bus::new("locator-cas-race", policies(60_000), false);
    let original = NativeRecord::new(
        bus.relay.relay_now_ms().expect("Redis TIME"),
        "same-label",
        false,
    );
    let live = bus.live(&original);
    let attempted = relocated(&original, "w1", "w1:t1", "w1:p2");
    let winning = relocated(&original, "w2", "w2:t4", "w2:p3");
    queue_original(&mut bus, &original);
    let mail = originals(&mut bus, &original);
    bus.owner.add(&attempted);
    bus.owner.observe_topology(&attempted);
    assert!(
        bus.relay
            .relink_pane(
                &original.registration,
                attempted
                    .registration
                    .herdr_pane
                    .as_ref()
                    .expect("attempt pane"),
                attempted
                    .registration
                    .place
                    .as_ref()
                    .expect("attempt place"),
                0
            )
            .expect("normal T11")
            .is_none()
    );
    let moving = bus.state(&original);
    assert_eq!(moving.pane, live.pane);
    let deadline = moving
        .deadline(ClockPurpose::Relink)
        .expect("original P17")
        .clone();
    let url = std::env::var("IX_RELAY_TEST_URL").expect("explicit test service");
    let (guarded, fault) =
        machine_fault::intercept(&url, &bus.prefix, machine_fault::Fault::PauseBeforeForward);
    let mut guarded = guarded
        .with_machine_policies(policies(60_000))
        .with_registration_owner(bus.owner.clone())
        .with_directory_owner(bus.owner.directory.clone());
    let (result, winner_fields, failed_identity) = std::thread::scope(|threads| {
        let old = &original.registration;
        let attempted = &attempted.registration;
        let pending = threads.spawn(move || {
            let result = guarded.relink_pane(
                old,
                attempted.herdr_pane.as_ref().expect("attempt pane"),
                attempted.place.as_ref().expect("attempt place"),
                i64::MAX,
            );
            drop(guarded);
            result
        });
        fault.wait_paused();
        let failed_identity = bus.owner.last().identity;
        assert_eq!(bus.state(&original), moving);
        assert!(
            bus.relay
                .recent_moves(10)
                .expect("nothing before actual CAS")
                .entries
                .is_empty()
        );
        bus.owner.add(&winning);
        bus.owner.observe_topology(&winning);
        assert!(
            bus.relay
                .relink_pane(
                    &original.registration,
                    winning
                        .registration
                        .herdr_pane
                        .as_ref()
                        .expect("winner pane"),
                    winning.registration.place.as_ref().expect("winner place"),
                    0
                )
                .expect("second actual qualified T12 winner")
                .is_some()
        );
        let winner_fields = bus.hash();
        fault.release();
        (
            pending.join().expect("bounded owned locator CAS thread"),
            winner_fields,
            failed_identity,
        )
    });
    let report = fault.finish();
    assert_eq!(report.commits, 1);
    assert_eq!(report.reply, 0);
    assert!(!report.dropped);
    assert!(
        matches!(result, Err(Error::Machine(ref refusal)) if refusal.code == RejectionCode::StaleRevision)
    );
    assert_eq!(
        bus.hash(),
        winner_fields,
        "losing CAS creates no partial State, metadata, index, receipt or diagnostic"
    );
    assert!(
        bus.relay
            .machine_input_context(&failed_identity)
            .expect("failed attempt receipt read")
            .is_none()
    );
    let current = bus.state(&original);
    assert_eq!(current.pane, winning.pane);
    assert_eq!(
        indexed_live_bindings(&mut bus),
        std::slice::from_ref(&current.binding)
    );
    assert_eq!(current.binding.status, Status::Live);
    assert_eq!(current.binding.revision, 5);
    assert_eq!(current.binding.native, original.native);
    assert_eq!(current.binding.queue, original.registration.name);
    assert_eq!(current.binding.address, live.binding.address);
    let metadata = bus
        .relay
        .current_registration(&original.registration.name)
        .expect("exact winner eligibility")
        .expect("sole Live winner")
        .metadata;
    assert_renewed_metadata(
        &metadata,
        &winning.registration,
        current
            .binding
            .lease
            .as_ref()
            .expect("winner qualified P15"),
    );
    let finished = bus.owner.last();
    let mut ended = deadline;
    ended.ended_by = Some(finished.identity.clone());
    assert!(
        bus.outcome(&finished.identity)
            .clock_changes
            .contains(&ended)
    );
    assert!(current.clocks.relink.is_none());
    registration_outputs(
        &mut bus,
        &finished.identity,
        &current.binding,
        &[
            F::UpdatePlace,
            F::CancelRelinkDeadline,
            F::AdmitLive,
            F::RenewRegistrationLease,
        ],
        &[O::RegistrationRelinked],
    );
    assert!(
        !bus.outboxes()
            .iter()
            .any(|record| record.causation == failed_identity)
    );
    assert_eq!(
        bus.relay
            .recent_moves(10)
            .expect("exactly one winner diagnostic")
            .entries
            .len(),
        1
    );
    assert_eq!(originals(&mut bus, &original), mail);
}

fn provider(record: &NativeRecord, state: OpenShellLifecycleState) -> OpenShellLifecycleProof {
    let target = record.target.as_ref().expect("native target fixture");
    OpenShellLifecycleProof {
        gateway: target.gateway.clone(),
        workspace: target.workspace.clone(),
        sandbox_name: target.sandbox_name.clone(),
        sandbox_id: target.sandbox_id.clone(),
        state,
    }
}
fn queue_original(bus: &mut Bus, record: &NativeRecord) {
    let message = message(record, bus.relay.relay_now_ms().expect("server time"));
    let encoded = serde_json::to_vec(&message).expect("shared message writer");
    let entry = relay_core::receipts::InboxEntry::try_from(encoded.as_slice())
        .expect("shared original reader");
    bus.relay
        .requeue_front(&record.registration.name, &[entry.clone(), entry])
        .expect("public original queue producer");
    let popped = bus
        .relay
        .pop_inbox_budget(
            &record.registration.name,
            std::num::NonZeroUsize::new(1).expect("one"),
            16 * 1024,
            Claim::new(Popper::Watcher),
        )
        .expect("public original in-flight producer");
    assert_eq!(popped.messages.len(), 1);
}
fn originals(bus: &mut Bus, record: &NativeRecord) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
    let name = &record.registration.name;
    (
        bus.raw
            .lrange(format!("{}inbox:{name}", bus.prefix), 0, -1)
            .expect("queued originals"),
        bus.raw
            .lrange(format!("{}inflight:{name}", bus.prefix), 0, -1)
            .expect("in-flight originals"),
    )
}

#[test]
#[trace("FR-19430-AC-7", "FR-19430-AC-8", "FR-1576-AC-4")]
fn withdrawal_verifier_requires_actual_metadata_target_and_persists_only_qualified_proof() {
    let mut bus = Bus::new("withdrawal", policies(60_000), false);
    let record = NativeRecord::new(
        bus.relay.relay_now_ms().expect("server clock"),
        "native",
        true,
    );
    bus.owner.add(&record);
    let target = record.target.as_ref().expect("target");
    let gone = provider(&record, OpenShellLifecycleState::Absent);
    let credential = bus.owner.credential.clone();
    machine_unknown(bus.relay.unregister_openshell_with_run_token(
        target,
        &gone,
        Some(&credential),
    ));
    assert_eq!(
        bus.owner.withdrawal_calls.load(Ordering::SeqCst),
        0,
        "absence cannot claim verifier coverage"
    );
    let live = bus.live(&record);
    let mut foreign = target.clone();
    foreign.sandbox_id = Uuid::new_v4().to_string();
    let mut foreign_proof = gone.clone();
    foreign_proof.sandbox_id = foreign.sandbox_id.clone();
    assert!(matches!(
        bus.relay
            .unregister_openshell_with_run_token(&foreign, &foreign_proof, Some(&credential)),
        Err(Error::UnverifiedEnrollment { .. })
    ));
    assert_eq!(bus.owner.withdrawal_calls.load(Ordering::SeqCst), 0);
    let proof = EvidenceRef {
        identity: id(
            "withdrawal_approval",
            "native-owner",
            &Uuid::new_v4().to_string(),
        ),
        subject: record.subject.clone(),
        revision: live.binding.revision,
        generation: Some(record.native.clone()),
    };
    *bus.owner
        .withdrawal
        .lock()
        .expect("qualified nonsecret owner approval") = Some(proof.clone());
    *bus.owner
        .provider
        .lock()
        .expect("independent exact provider readback") = Some(gone.clone());
    queue_original(&mut bus, &record);
    let before = originals(&mut bus, &record);
    assert_eq!(before.0.len(), 1);
    assert_eq!(before.1.len(), 1);
    machine_unknown(bus.relay.unregister_openshell_with_run_token(
        target,
        &gone,
        Some("wrong-transient-credential"),
    ));
    assert_eq!(bus.state(&record), live);
    let outage = provider(&record, OpenShellLifecycleState::GatewayUnreachable);
    machine_unknown(bus.relay.unregister_openshell_with_run_token(
        target,
        &outage,
        Some(&credential),
    ));
    assert_eq!(
        bus.state(&record),
        live,
        "credential proof does not establish ProviderGone"
    );
    assert_eq!(
        bus.relay
            .unregister_openshell_with_run_token(target, &gone, Some(&credential))
            .expect("qualified exact native withdrawal"),
        (true, 0, 0)
    );
    assert_eq!(bus.owner.withdrawal_calls.load(Ordering::SeqCst), 3);
    let retired = bus.state(&record);
    assert_eq!(retired.binding.status, Status::Retired);
    assert_eq!(retired.binding.native, live.binding.native);
    assert_eq!(retired.binding.queue, live.binding.queue);
    assert!(retired.fence.is_some());
    assert_eq!(
        bus.relay
            .openshell_recipient(&record.registration.name)
            .expect("retained native target"),
        Some(target.clone())
    );
    assert!(
        retired
            .binding
            .lease
            .as_ref()
            .expect("original P15 retained")
            .ended_by
            .is_some()
    );
    assert_eq!(
        retired.binding.lease.as_ref().expect("P15").identity,
        live.binding.lease.as_ref().expect("P15").identity
    );
    assert_eq!(
        originals(&mut bus, &record),
        before,
        "M22 original custody remains unsettled"
    );
    assert!(
        bus.relay
            .agent(&record.registration.name)
            .expect("current reader")
            .is_none()
    );
    let observation = bus.owner.last();
    assert_eq!(observation.purpose, Purpose::Retirement);
    assert_eq!(observation.withdrawal.as_ref(), Some(&proof));
    assert_eq!(
        observation
            .native_target
            .as_ref()
            .expect("actual retained native target"),
        target
    );
    let fields = bus.hash();
    assert!(fields.values().all(|raw| !raw.contains(credential.as_str())
        && !raw.contains("wrong-transient-credential")
        && !raw.contains("sha256:")));
    let event_wire = serde_json::to_value(&observation.identity).expect("shared event identity");
    let receipt = fields
        .values()
        .map(|raw| {
            serde_json::from_str::<serde_json::Value>(raw).expect("stored typed machine envelope")
        })
        .find(|stored| stored["value"]["committed"]["event"] == event_wire)
        .expect("exact successful withdrawal original receipt");
    assert_eq!(
        receipt["value"]["envelope"]["withdrawal"],
        serde_json::to_value(&proof).expect("shared nonsecret proof")
    );
    assert_eq!(
        receipt["value"]["committed"]["result"]["Ok"]["next"],
        serde_json::to_value(&retired).expect("exact retired snapshot")
    );
    let retired_events = bus
        .outboxes()
        .into_iter()
        .filter(|entry| {
            matches!(&entry.output,
        Output::RegistrationEvent(event) if event.kind == O::RegistrationRetired)
        })
        .count();
    assert_eq!(retired_events, 1);
    let requests: Vec<_> = bus
        .outboxes()
        .into_iter()
        .filter(|entry| {
            matches!(&entry.output,
        Output::RegistrationEffect(effect) if effect.kind == F::RequestRetiredCustody)
        })
        .collect();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].acknowledgement.is_none());
    assert_eq!(requests[0].consumer, Some(owner("custody-owner")));
    let calls = bus
        .owner
        .observations
        .lock()
        .expect("owner observations")
        .len();
    assert_eq!(
        bus.relay
            .unregister_openshell_with_run_token(target, &gone, Some(&credential))
            .expect("exact retired target recovers its original outcome"),
        (true, 0, 0)
    );
    assert_eq!(bus.owner.withdrawal_calls.load(Ordering::SeqCst), 3);
    assert_eq!(
        bus.owner
            .observations
            .lock()
            .expect("owner observations")
            .len(),
        calls
    );
    assert_eq!(
        bus.hash(),
        fields,
        "retry cannot produce another custody request"
    );
    assert_eq!(originals(&mut bus, &record), before);
}

#[test]
#[trace("FR-19430-AC-8", "FR-1576-AC-4")]
fn default_withdrawal_verifier_refuses_after_actual_qualified_native_admission() {
    let mut bus = Bus::new("default-withdrawal-port", policies(60_000), true);
    let record = NativeRecord::new(
        bus.relay.relay_now_ms().expect("server time"),
        "native",
        true,
    );
    let live = bus.live(&record);
    let before = bus.outboxes().len();
    let error = machine_unknown(bus.relay.unregister_openshell_with_run_token(
        record.target.as_ref().expect("actual target"),
        &provider(&record, OpenShellLifecycleState::Absent),
        Some("transient-default-verifier-input"),
    ));
    assert!(
        error
            .gaps
            .iter()
            .any(|gap| gap.cause == "owner_withdrawal_verification_unavailable")
    );
    assert_eq!(bus.state(&record), live);
    assert_eq!(bus.outboxes().len(), before);
    assert!(
        bus.hash()
            .values()
            .all(|raw| !raw.contains("transient-default-verifier-input"))
    );
}

#[test]
#[trace(
    "FR-074-AC-1",
    "FR-1576-AC-1",
    "FR-1576-AC-2",
    "FR-1576-AC-3",
    "FR-1576-AC-4"
)]
fn normal_claim_native_end_and_clock_preserve_the_original_wait_across_restart_and_replay() {
    let mut configured = policies(60_000);
    let policy = duration("normal-displaced-wait", 250);
    configured
        .registration
        .as_mut()
        .expect("fixture policy")
        .displaced = Some(policy.clone());
    let mut bus = Bus::new("normal-displaced-clock", configured.clone(), false);
    let (old, candidate, displaced) = held_claim(&mut bus);
    let mail = originals(&mut bus, &old);
    let wrong_session: SessionId = Uuid::new_v4()
        .to_string()
        .parse()
        .expect("different genuine session");
    assert!(
        matches!(bus.relay.observe_registration_end(&old.registration.name, &wrong_session),
        Err(Error::Machine(ref rejection)) if rejection.code == RejectionCode::InvalidIdentity)
    );
    assert!(
        bus.relay
            .registration_displaced_wait(&old.registration.name)
            .expect("no wrong-session clock")
            .is_none()
    );
    let wait = original_native_end(&mut bus, &old, &policy);
    let url = std::env::var("IX_RELAY_TEST_URL").expect("explicit test service");
    let mut restarted = Relay::connect(&url, Duration::from_secs(3))
        .expect("new public adapter")
        .with_prefix(bus.prefix.clone())
        .with_machine_policies(configured.clone())
        .with_registration_owner(bus.owner.clone())
        .with_directory_owner(bus.owner.directory.clone());
    restarted
        .observe_registration_end(
            &old.registration.name,
            old.registration.session_id.as_ref().expect("session"),
        )
        .expect("new transport ID after restart retains original native-end wait");
    assert_eq!(
        restarted
            .registration_displaced_wait(&old.registration.name)
            .expect("restart wait"),
        Some(wait.clone())
    );
    let outputs = bus.outboxes();
    let original_end = bus
        .owner
        .ends
        .lock()
        .expect("independent native end")
        .get(&old.native.generation)
        .expect("original end")
        .clone();
    bus.owner
        .ends
        .lock()
        .expect("independent native end")
        .get_mut(&old.native.generation)
        .expect("original end")
        .end = id("native_end", "native-owner", &Uuid::new_v4().to_string());
    assert!(
        matches!(restarted.observe_registration_end(&old.registration.name, old.registration.session_id.as_ref().expect("session")),
        Err(Error::Machine(ref rejection)) if rejection.code == RejectionCode::IdentityConflict)
    );
    bus.owner
        .ends
        .lock()
        .expect("restore actual original end")
        .insert(old.native.generation.clone(), original_end);
    assert_eq!(bus.state(&old), displaced);
    assert_eq!(bus.outboxes(), outputs);
    assert_eq!(
        bus.relay
            .registration_displaced_wait(&old.registration.name)
            .expect("retained original"),
        Some(wait.clone())
    );
    elapsed_original(&mut bus, &wait.deadline);
    bus.owner
        .displaced
        .lock()
        .expect("clock source")
        .get_mut(&old.subject)
        .expect("qualified clock original")
        .original
        .deadline
        .identity = id("deadline", "redis-clock", &Uuid::new_v4().to_string());
    let unknown = machine_unknown(bus.relay.observe_registration_clock(&old.registration.name));
    assert!(
        unknown
            .gaps
            .iter()
            .any(|gap| gap.cause == "displaced_clock_source_not_qualified")
    );
    assert_eq!(bus.state(&old), displaced);
    assert_eq!(bus.outboxes(), outputs);
    bus.owner
        .displaced
        .lock()
        .expect("restore exact clock original")
        .get_mut(&old.subject)
        .expect("qualified clock source")
        .original = wait.clone();
    bus.relay
        .observe_registration_clock(&old.registration.name)
        .expect("normal exact end-bound clock producer");
    let clock = bus.owner.last();
    assert_eq!(clock.purpose, Purpose::Clock);
    assert_eq!(clock.deadline.as_ref(), Some(&wait.deadline));
    let qualified = clock
        .admission
        .as_ref()
        .expect("actual qualified clock envelope");
    assert_eq!(
        qualified.event.deadline.as_ref(),
        Some(&wait.deadline.identity)
    );
    assert_eq!(qualified.event.actor, Actor::Clock);
    assert_eq!(
        qualified
            .evidence
            .native
            .as_ref()
            .expect("independent native end proof")
            .ended
            .as_ref(),
        Some(&wait.end)
    );
    let stale = bus.state(&old);
    let mut expected = displaced.binding.clone();
    expected.status = Status::Stale;
    expected.revision = 5;
    expected
        .lease
        .as_mut()
        .expect("retained original P15")
        .ended_by = Some(clock.identity.clone());
    assert_eq!(stale.binding, expected);
    assert_eq!(stale.admission, displaced.admission);
    assert_eq!(stale.fence, displaced.fence);
    assert_eq!(stale.replacement, displaced.replacement);
    let mut ended: Vec<_> = displaced
        .deadlines()
        .filter(|clock| clock.purpose == ClockPurpose::Registration && clock.ended_by.is_none())
        .cloned()
        .collect();
    for deadline in &mut ended {
        if deadline.purpose == ClockPurpose::Registration && deadline.ended_by.is_none() {
            deadline.ended_by = Some(clock.identity.clone());
        }
    }
    let mut consumed_wait = wait.deadline.clone();
    consumed_wait.ended_by = Some(clock.identity.clone());
    ended.push(consumed_wait);
    assert_eq!(bus.outcome(&clock.identity).clock_changes, ended);
    let retention = stale
        .deadline(ClockPurpose::Stale)
        .expect("actual original P16");
    assert_eq!(retention.purpose, ClockPurpose::Stale);
    assert_eq!(retention.start_event, clock.identity);
    assert_eq!(
        retention.policy,
        configured
            .registration
            .as_ref()
            .expect("policy")
            .stale
            .clone()
            .expect("P16")
    );
    registration_outputs(
        &mut bus,
        &clock.identity,
        &stale.binding,
        &[
            F::HoldNewAttempts,
            F::RequestOpenCustodyRecovery,
            F::StartStaleAge,
        ],
        &[O::RegistrationExpired],
    );
    assert_eq!(bus.state(&candidate).binding.status, Status::Verified);
    assert_eq!(originals(&mut bus, &old), mail);
    let fields = bus.hash();
    let outputs = bus.outboxes();
    let context = bus
        .relay
        .machine_input_context(&clock.identity)
        .expect("original input context")
        .expect("persisted actual first clock observation");
    let replay = restarted
        .observe_native_registration(&clock)
        .expect("exact original clock replay after restart");
    assert!(replay.replay);
    assert_eq!(replay.result.expect("original disposition").next, stale);
    assert_eq!(bus.hash(), fields);
    assert_eq!(bus.outboxes(), outputs);
    assert_eq!(
        restarted
            .machine_input_context(&clock.identity)
            .expect("same first observation context"),
        Some(context.clone())
    );
    assert!(
        outputs
            .iter()
            .filter(|item| item.causation == clock.identity)
            .all(|item| item.context == context)
    );
    restarted
        .observe_registration_clock(&old.registration.name)
        .expect("no new displaced timer after Stale");
    assert_eq!(bus.state(&old), stale);
    assert_eq!(bus.hash(), fields);
    assert!(!outputs.iter().any(|item| matches!(&item.output,
        Output::RegistrationEvent(event) if event.kind == O::RegistrationReplaced)));
}

#[test]
#[trace("FR-1576-AC-1", "FR-1576-AC-2", "FR-1576-AC-3", "FR-1576-AC-4")]
fn normal_displaced_clock_cannot_expire_after_the_exact_candidate_actually_becomes_live() {
    let mut configured = policies(60_000);
    let policy = duration("normal-displaced-wait", 250);
    configured
        .registration
        .as_mut()
        .expect("fixture policy")
        .displaced = Some(policy.clone());
    let mut bus = Bus::new("normal-clock-candidate-race", configured, false);
    let (old, candidate, displaced) = held_claim(&mut bus);
    let mail = originals(&mut bus, &old);
    let wait = original_native_end(&mut bus, &old, &policy);
    let verified = bus.state(&candidate);
    bus.relay
        .commit_identity(&IdentityCommit {
            registration: Some(candidate.registration.clone()),
            ..Default::default()
        })
        .expect("normal exact candidate first heartbeat consumes its held admission");
    let live = bus.state(&candidate);
    assert_eq!(live.binding.status, Status::Live);
    assert_eq!(live.binding.revision, 3);
    assert_eq!(live.binding.native, candidate.native);
    assert_eq!(live.binding.queue, candidate.registration.name);
    assert_eq!(live.admission, verified.admission);
    assert_eq!(live.clocks, verified.clocks);
    let admitted = bus.owner.last();
    let lease = live
        .binding
        .lease
        .as_ref()
        .expect("candidate's own approved original P15");
    assert_eq!(lease.start_event, admitted.identity);
    assert_eq!(lease.purpose, ClockPurpose::Registration);
    registration_outputs(
        &mut bus,
        &admitted.identity,
        &live.binding,
        &[
            F::AdmitLive,
            F::RenewRegistrationLease,
            F::MarkPublicationDirty,
        ],
        &[],
    );
    assert_eq!(
        bus.relay
            .current_registration(&candidate.registration.name)
            .expect("sole Live current read")
            .expect("candidate is current")
            .binding,
        live.binding
    );
    assert!(
        bus.relay
            .current_registration(&old.registration.name)
            .expect("old fenced read")
            .is_none()
    );
    let old_current = bus.state(&old);
    assert_eq!(old_current.binding, displaced.binding);
    assert_eq!(
        old_current
            .replacement
            .as_ref()
            .expect("actual current intent")
            .phase,
        ReplacementPhase::Admitted
    );
    let original_intent = displaced
        .replacement
        .as_ref()
        .expect("original held intent");
    let admitted_intent = old_current
        .replacement
        .as_ref()
        .expect("actual admitted intent");
    assert_eq!(admitted_intent.request, original_intent.request);
    assert_eq!(admitted_intent.token, original_intent.token);
    assert_eq!(admitted_intent.fence, original_intent.fence);
    let outputs = bus.outboxes();
    elapsed_original(&mut bus, &wait.deadline);
    assert!(
        matches!(bus.relay.observe_registration_clock(&old.registration.name),
        Err(Error::Machine(ref rejection)) if rejection.code == RejectionCode::Blocked)
    );
    assert_eq!(bus.state(&old), old_current);
    assert_eq!(bus.state(&candidate), live);
    assert_eq!(bus.outboxes(), outputs);
    assert_eq!(
        bus.relay
            .registration_displaced_wait(&old.registration.name)
            .expect("original wait after successor race"),
        Some(wait)
    );
    assert_eq!(originals(&mut bus, &old), mail);
    assert!(!outputs.iter().any(|item| matches!(&item.output,
        Output::RegistrationEvent(event) if event.kind == O::RegistrationExpired || event.kind == O::RegistrationReplaced)));
}

#[test]
#[trace("FR-1576-AC-1", "FR-1576-AC-2", "FR-1576-AC-3", "FR-1576-AC-4")]
fn normal_clock_consumes_the_actual_original_once_and_restart_preserves_custody() {
    let mut bus = Bus::new("qualified-clock", policies(10_000), false);
    let record = NativeRecord::new(
        bus.relay.relay_now_ms().expect("Redis TIME"),
        "clock",
        false,
    );
    let live = bus.live(&record);
    queue_original(&mut bus, &record);
    let mail = originals(&mut bus, &record);
    let deadline = live
        .binding
        .lease
        .as_ref()
        .expect("actual P15 original")
        .clone();
    let owner_calls = bus
        .owner
        .observations
        .lock()
        .expect("native owner calls")
        .len();
    let budget = Instant::now();
    while bus.relay.relay_now_ms().expect("actual Redis TIME") < deadline.ends_at_ms {
        assert!(
            budget.elapsed() < Duration::from_secs(15),
            "bounded original clock observation"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    bus.relay
        .observe_registration_clock(&record.registration.name)
        .expect("qualified original clock entry");
    let stale = bus.state(&record);
    assert_eq!(stale.binding.status, Status::Stale);
    assert_eq!(stale.binding.native, live.binding.native);
    assert_eq!(stale.binding.queue, live.binding.queue);
    assert_eq!(
        stale.binding.lease.as_ref().expect("retained P15").identity,
        deadline.identity
    );
    assert!(
        stale
            .binding
            .lease
            .as_ref()
            .expect("ended P15")
            .ended_by
            .is_some()
    );
    assert_eq!(
        bus.owner
            .observations
            .lock()
            .expect("native owner calls")
            .len(),
        owner_calls,
        "ordinary P15 expiry uses configured Relay clock authority and no new native proof"
    );
    let canonical = bus.latest_original(&stale);
    let original = &canonical.event;
    assert_eq!(original.kind, Kind::RegistrationDeadlineElapsed);
    assert_eq!(original.actor, Actor::Clock);
    assert_eq!(original.actor_identity, owner("redis-clock"));
    assert_eq!(original.native, record.native);
    assert_eq!(original.deadline.as_ref(), Some(&deadline.identity));
    assert_eq!(original.expected_revision, live.binding.revision);
    assert_eq!(
        stale
            .binding
            .lease
            .as_ref()
            .expect("original consumed P15")
            .ended_by
            .as_ref(),
        Some(&original.identity)
    );
    assert_eq!(
        stale
            .deadline(ClockPurpose::Stale)
            .expect("original P16")
            .start_event,
        original.identity
    );
    registration_outputs(
        &mut bus,
        &original.identity,
        &stale.binding,
        &[
            F::HoldNewAttempts,
            F::RequestOpenCustodyRecovery,
            F::StartStaleAge,
        ],
        &[O::RegistrationExpired],
    );
    let context = bus
        .relay
        .machine_input_context(&original.identity)
        .expect("original ordinary clock context")
        .expect("persisted first actual receipt");
    let fields = bus.hash();
    let outboxes = bus.outboxes();
    bus.relay
        .observe_registration_clock(&record.registration.name)
        .expect("normal repeated clock observation");
    assert_eq!(bus.state(&record), stale);
    assert_eq!(bus.hash(), fields);
    assert_eq!(bus.outboxes(), outboxes);
    assert_eq!(
        outboxes
            .iter()
            .filter(|item| matches!(&item.output,
        Output::RegistrationEvent(event) if event.kind == O::RegistrationExpired))
            .count(),
        1
    );
    let requests: Vec<_> = outboxes
        .iter()
        .filter(|item| {
            matches!(&item.output,
        Output::RegistrationEffect(effect) if effect.kind == F::RequestOpenCustodyRecovery)
        })
        .collect();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].acknowledgement.is_none());
    assert!(
        outboxes
            .iter()
            .filter(|item| item.causation == original.identity)
            .all(|item| item.context == context)
    );
    let url = std::env::var("IX_RELAY_TEST_URL").expect("explicit test service");
    let mut restarted = Relay::connect(&url, Duration::from_secs(2))
        .expect("new adapter")
        .with_prefix(bus.prefix.clone())
        .with_machine_policies(policies(10_000))
        .with_registration_owner(bus.owner.clone())
        .with_directory_owner(bus.owner.directory.clone());
    restarted
        .observe_registration_clock(&record.registration.name)
        .expect("consumed clock not recreated");
    assert_eq!(
        restarted
            .registration_for_queue(&record.registration.name)
            .expect("restart readback"),
        Some(stale.clone())
    );
    assert_eq!(
        restarted
            .machine_input_context(&original.identity)
            .expect("same original receipt context"),
        Some(context)
    );
    assert_eq!(originals(&mut bus, &record), mail);
    assert_eq!(bus.hash(), fields);
}

#[test]
#[trace("FR-1575-AC-1", "FR-1575-AC-2", "FR-1575-AC-4")]
fn actual_watcher_failure_commits_e133_before_resolver_finishes_its_original_lookup() {
    let mut bus = Bus::new("watcher-failure", policies(60_000), false);
    let address: Address = "failure-fixture:work:lead".parse().expect("exact address");
    assert!(matches!(
        bus.relay
            .directory_recipient(&address)
            .expect("actual lookup admission"),
        DirectoryRead::Unavailable
    ));
    let lookup: directory::Record = bus
        .hash()
        .values()
        .filter_map(|raw| {
            let stored: serde_json::Value = serde_json::from_str(raw).ok()?;
            serde_json::from_value::<directory::Record>(stored["value"].clone()).ok()
        })
        .find(|record| record.state == directory::State::AwaitingRefresh)
        .expect("actual original awaiting lookup");
    let refresh = lookup.refresh.as_ref().expect("original refresh").clone();
    let host: MachineName = address.server().parse().expect("host");
    *bus.owner
        .directory
        .host
        .lock()
        .expect("independent failure-source host") = host.clone();
    let attempt = bus
        .relay
        .begin_directory_observation(&host)
        .expect("actual local failed acquisition admission");
    let source = bus
        .owner
        .directory
        .acquire(&attempt, Some(gap("actual_source_acquisition_failed")));
    bus.relay
        .fail_directory_observation(&attempt, &source)
        .expect("actual Watcher producer then Resolver consumption");
    let terminal = bus
        .relay
        .directory_state(&lookup.subject)
        .expect("Resolver readback")
        .expect("original retained");
    assert_eq!(terminal.state, directory::State::Unavailable);
    assert_eq!(
        terminal.lookup.as_ref().expect("original caller").identity,
        lookup.lookup.as_ref().expect("caller").identity
    );
    assert_eq!(
        terminal.lookup.as_ref().expect("caller clock").deadline,
        lookup.lookup.as_ref().expect("caller clock").deadline
    );
    let facts: Vec<_> = bus
        .outboxes()
        .into_iter()
        .filter_map(|entry| match entry.output {
            Output::DirectoryEvent(event) => Some(event),
            _ => None,
        })
        .collect();
    let failure = facts
        .iter()
        .find(|event| event.kind == directory::EmissionKind::DirectoryRefreshFailed)
        .expect("actual E133 original");
    assert_eq!(failure.identity.issuer, "directory-watcher");
    assert!(
        matches!(&failure.input, directory::Input::DirectoryRefreshFailed(input)
        if input.refresh.as_ref() == Some(&refresh.identity) && input.deadline.is_none())
    );
    let resolved = facts
        .iter()
        .find(|event| event.kind == directory::EmissionKind::DirectoryResolved)
        .expect("actual E134");
    assert_eq!(
        resolved.resolved.as_ref().expect("typed E134").status,
        directory::ResolutionStatus::Unavailable
    );
    assert!(
        terminal
            .resolved
            .as_ref()
            .expect("terminal result")
            .evidence
            .iter()
            .any(|reference| reference.identity == failure.identity)
    );
    let fields = bus.hash();
    bus.relay
        .maintain_directory(&host)
        .expect("terminal/restart maintenance");
    assert_eq!(
        bus.relay
            .directory_state(&lookup.subject)
            .expect("readback"),
        Some(terminal)
    );
    assert_eq!(
        bus.hash(),
        fields,
        "late failure/maintenance cannot rewrite original result"
    );
    assert_eq!(
        facts
            .iter()
            .filter(|event| event.kind == directory::EmissionKind::DirectoryResolved)
            .count(),
        1
    );
}

#[test]
#[trace("NFR-002", "FR-1576-AC-2", "FR-1576-AC-4")]
fn normal_renewals_cross_the_old_history_limit_and_keep_original_replay_clock_and_custody() {
    const CAP: usize = 1024 * 1024;
    let configured = policies(600_000);
    let mut bus = Bus::new("bounded-normal-renewals", configured.clone(), false);
    let record = NativeRecord::new(
        bus.relay.relay_now_ms().expect("server clock"),
        "bounded",
        false,
    );
    let live = bus.live(&record);
    let admission_ref = live.admission.clone().expect("bounded business reference");
    let admission_bytes = bus.receipt_bytes(&admission_ref.event);
    queue_original(&mut bus, &record);
    let custody = originals(&mut bus, &record);
    assert!(!custody.0.is_empty() && !custody.1.is_empty());
    let mut legacy_events = Vec::new();
    let mut legacy_clocks = vec![live.binding.lease.clone().expect("first P15")];
    let mut replays = Vec::new();
    let initial_outboxes = bus.outboxes().len();
    let mut current = live;
    for index in 0..1024 {
        let metadata = bus
            .relay
            .current_registration(&record.registration.name)
            .expect("eligible current cut")
            .expect("long approved lease")
            .metadata;
        let before = current.clone();
        let earliest = bus.relay.relay_now_ms().expect("server lower bound");
        assert!(
            bus.relay
                .touch_last_seen(&record.registration.name, metadata.last_seen_ms, i64::MAX)
                .expect("normal independent current NativePresence")
        );
        let latest = bus.relay.relay_now_ms().expect("server upper bound");
        let observation = bus.owner.last();
        assert_eq!(observation.purpose, Purpose::NativePresence);
        assert!(
            matches!(
                observation
                    .admission
                    .as_ref()
                    .expect("native-qualified envelope")
                    .evidence
                    .original,
                relay_core::registration::OriginalLookup::Unknown
            ),
            "native owner never supplies Relay journal absence or originals"
        );
        current = bus.state(&record);
        assert_eq!(current.binding.revision, before.binding.revision + 1);
        assert_eq!(current.binding.native, record.native);
        assert_eq!(current.binding.queue, record.registration.name);
        assert_eq!(current.binding.address, before.binding.address);
        assert_eq!(current.pane, before.pane);
        assert_eq!(current.admission.as_ref(), Some(&admission_ref));
        assert_eq!(current.deadlines().count(), 1);
        assert!(
            current.clocks.verification.is_none()
                && current.clocks.relink.is_none()
                && current.clocks.stale.is_none()
        );
        let original = bus
            .relay
            .registration_original(&observation.identity)
            .expect("actual canonical event lookup")
            .expect("committed renewal original");
        assert_eq!(original, bus.latest_original(&current));
        assert_eq!(original.event.identity, observation.identity);
        assert_eq!(original.event.expected_revision, before.binding.revision);
        assert_eq!(original.disposition.source, "M16-T06");
        let outcome = bus.outcome(&observation.identity);
        assert_eq!(outcome.next, current);
        assert_eq!(outcome.effects.len(), 1);
        assert_eq!(outcome.effects[0].kind, F::RenewRegistrationLease);
        assert!(outcome.emissions.is_empty());
        let lease = current.binding.lease.as_ref().expect("new original P15");
        assert_eq!(lease.start_event, observation.identity);
        assert_eq!(lease.start_revision, current.binding.revision);
        assert_eq!(lease.generation.as_ref(), Some(&record.native));
        assert!((earliest..=latest).contains(&lease.started.now_ms));
        assert_eq!(
            lease.policy,
            configured
                .registration
                .as_ref()
                .expect("policy")
                .heartbeat
                .clone()
                .expect("approved P15")
        );
        let mut ended = before.binding.lease.expect("superseded original");
        ended.ended_by = Some(observation.identity.clone());
        assert_eq!(outcome.clock_changes, [ended.clone()]);
        let output = bus
            .relay
            .machine_outbox(&outcome.effects[0].identity)
            .expect("actual outbox lookup")
            .expect("one original effect");
        assert_eq!(
            output.output,
            Output::RegistrationEffect(Box::new(outcome.effects[0].clone()))
        );
        let receipt = bus.receipt_bytes(&observation.identity);
        assert!(receipt.len() < CAP);
        assert!(
            serde_json::to_vec(&current)
                .expect("current shared codec")
                .len()
                < CAP
        );
        *legacy_clocks.last_mut().expect("prior original") = ended;
        legacy_clocks.push(lease.clone());
        legacy_events.push(original);
        if [0, 511, 1023].contains(&index) {
            replays.push((observation, outcome, receipt));
        }
    }
    assert!(
        serde_json::to_vec(&(legacy_events, legacy_clocks))
            .expect("actual old accumulated members")
            .len()
            > CAP,
        "the unchanged cap would reject the former count-dependent State"
    );
    assert_eq!(bus.outboxes().len(), initial_outboxes + 1024);
    assert!(
        bus.hash().values().all(|raw| raw.len() < CAP),
        "each current record and each independent original remains bounded"
    );
    assert_eq!(bus.receipt_bytes(&admission_ref.event), admission_bytes);
    assert_eq!(originals(&mut bus, &record), custody);
    let url = std::env::var("IX_RELAY_TEST_URL").expect("explicit isolated Redis");
    bus.relay = Relay::connect(&url, Duration::from_secs(3))
        .expect("restart client")
        .with_prefix(bus.prefix.clone())
        .with_machine_policies(configured.clone())
        .with_registration_owner(bus.owner.clone())
        .with_directory_owner(bus.owner.directory.clone());
    let current_fields = bus.hash();
    for (observation, original, receipt) in &replays {
        let context = bus
            .relay
            .machine_input_context(&observation.identity)
            .expect("original context");
        let replay = bus
            .relay
            .observe_native_registration(observation)
            .expect("exact early/middle/latest original after restart");
        assert!(replay.replay);
        assert_eq!(
            replay.result.expect("canonical original outcome"),
            *original
        );
        assert_eq!(bus.state(&record), current);
        assert_eq!(bus.receipt_bytes(&observation.identity), *receipt);
        assert_eq!(
            bus.relay
                .machine_input_context(&observation.identity)
                .expect("replay context"),
            context
        );
        let mut collision = observation.clone();
        collision.registration.last_seen_ms += 1;
        assert!(
            matches!(bus.relay.observe_native_registration(&collision), Err(Error::Machine(ref refusal)) if refusal.code == RejectionCode::IdentityConflict)
        );
    }
    assert_eq!(
        bus.hash(),
        current_fields,
        "original replays and envelope collisions write nothing"
    );
    bus.relay
        .register(&record.registration)
        .expect("same immutable business request with a fresh event ID");
    assert_eq!(bus.state(&record), current);
    assert_eq!(bus.outboxes().len(), initial_outboxes + 1024);
    let business_retry = bus.owner.last();
    assert_eq!(
        bus.outcome(&business_retry.identity).disposition,
        bus.outcome(&admission_ref.event).disposition
    );

    let (guarded, fault) =
        machine_fault::intercept(&url, &bus.prefix, machine_fault::Fault::DropSuccessfulReply);
    let mut guarded = guarded
        .with_machine_policies(configured.clone())
        .with_registration_owner(bus.owner.clone())
        .with_directory_owner(bus.owner.directory.clone());
    let seen = bus
        .relay
        .current_registration(&record.registration.name)
        .expect("current cut")
        .expect("Live")
        .metadata;
    assert!(matches!(
        guarded.touch_last_seen(&record.registration.name, seen.last_seen_ms, i64::MAX),
        Err(Error::MachineOutcomeUnknown { .. })
    ));
    drop(guarded);
    let report = fault.finish();
    assert_eq!(report.commits, 1);
    assert_eq!(report.reply, 1);
    assert!(report.dropped);
    let lost = bus.owner.last();
    let committed = bus.state(&record);
    assert_eq!(committed.binding.revision, current.binding.revision + 1);
    let canonical = bus.outcome(&lost.identity);
    assert_eq!(canonical.next, committed);
    let committed_fields = bus.hash();
    bus.relay = Relay::connect(&url, Duration::from_secs(3))
        .expect("reconnect after lost successful reply")
        .with_prefix(bus.prefix.clone())
        .with_machine_policies(configured.clone())
        .with_registration_owner(bus.owner.clone())
        .with_directory_owner(bus.owner.directory.clone());
    let replay = bus
        .relay
        .observe_native_registration(&lost)
        .expect("actual lost-success recovery");
    assert!(replay.replay);
    assert_eq!(replay.result.expect("one original outcome"), canonical);
    assert_eq!(bus.hash(), committed_fields);
    assert_eq!(originals(&mut bus, &record), custody);

    let mut short = configured;
    short.registration.as_mut().expect("policy").heartbeat =
        Some(duration("bounded-final-P15", 250));
    bus.relay = Relay::connect(&url, Duration::from_secs(3))
        .expect("qualified short-policy client")
        .with_prefix(bus.prefix.clone())
        .with_machine_policies(short)
        .with_registration_owner(bus.owner.clone())
        .with_directory_owner(bus.owner.directory.clone());
    let seen = bus
        .relay
        .current_registration(&record.registration.name)
        .expect("original current cut")
        .expect("long original still current")
        .metadata;
    assert!(
        bus.relay
            .touch_last_seen(&record.registration.name, seen.last_seen_ms, i64::MAX)
            .expect("separate approved short original")
    );
    let last_live = bus.state(&record);
    let deadline = last_live.binding.lease.clone().expect("last actual P15");
    let budget = Instant::now();
    while bus.relay.relay_now_ms().expect("actual server time") < deadline.ends_at_ms {
        assert!(
            budget.elapsed() < Duration::from_secs(5),
            "bounded Redis observations must reach the actual approved original"
        );
    }
    bus.relay
        .observe_registration_clock(&record.registration.name)
        .expect("normal current original expiry after the history boundary");
    let stale = bus.state(&record);
    assert_eq!(stale.binding.status, Status::Stale);
    let expiry = bus.latest_original(&stale);
    assert_eq!(expiry.event.kind, Kind::RegistrationDeadlineElapsed);
    assert_eq!(expiry.event.deadline.as_ref(), Some(&deadline.identity));
    let mut ended = deadline;
    ended.ended_by = Some(expiry.event.identity.clone());
    assert_eq!(bus.outcome(&expiry.event.identity).clock_changes, [ended]);
    assert_eq!(bus.receipt_bytes(&admission_ref.event), admission_bytes);
    assert_eq!(originals(&mut bus, &record), custody);
}
