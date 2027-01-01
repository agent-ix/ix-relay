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
    Address, AgentName, Claim, DirectoryRead, DirectoryRecipient, Error, IdentityCommit,
    MachineName, Message, OpenShellLifecycleProof, OpenShellLifecycleState, OpenShellRecipient,
    Place, Popper, Registration, Relay, SessionId, Target,
    config::MachinePolicies,
    directory,
    machine::{
        Actor, AuthorityEvidence, ClockPurpose, DurationPolicy, EvidenceGap, EvidenceRef,
        GenerationRef, IdentityRef, Output, RegistrationBindingRef, RegistrationStatus as Status,
        RejectionCode, SPEC_REVISION,
    },
    native_start::{
        RegistrationAdmission, RegistrationObservation, RegistrationObservationKind as Purpose,
        RegistrationOwnerPort,
    },
    registration::{
        BusinessRequest, Coverage, EffectKind as F, EmissionKind as O, Event, Evidence,
        HeartbeatEvidence, Holder, HomeEvidence, Kind, NativeEvidence, Policy, RetirementEvidence,
        RetirementReason, RoleOwner, StartEvidence, State, TopologyEvidence, TopologyLossEvidence,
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
            request: None,
            deadlines: Vec::new(),
            fence: None,
            processed: Vec::new(),
            home: None,
            replacement: None,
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

struct FixtureOwner {
    clocks: Mutex<BTreeMap<IdentityRef, relay_core::machine::Deadline>>,
    records: Mutex<BTreeMap<String, NativeRecord>>,
    observations: Mutex<Vec<RegistrationObservation>>,
    withdrawal_calls: AtomicUsize,
    credential: String,
    withdrawal: Mutex<Option<EvidenceRef>>,
    provider: Mutex<Option<OpenShellLifecycleProof>>,
}
impl FixtureOwner {
    fn new() -> Self {
        Self {
            clocks: Mutex::new(BTreeMap::new()),
            records: Mutex::new(BTreeMap::new()),
            observations: Mutex::new(Vec::new()),
            withdrawal_calls: AtomicUsize::new(0),
            credential: Uuid::new_v4().to_string(),
            withdrawal: Mutex::new(None),
            provider: Mutex::new(None),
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
        if observation.registration != record.registration {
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
        let (kind, actor) = match (observation.purpose, state.binding.status) {
            (Purpose::NativeStart, Status::Absent | Status::Pending | Status::Live) => {
                (Kind::RegistrationRequested, Actor::NativeHook)
            }
            (Purpose::NativeStart, Status::Verified) => {
                (Kind::NativeSessionStarted, Actor::NativeOwner)
            }
            (Purpose::Topology, Status::Pending) => (Kind::RegistrationVerified, Actor::Watcher),
            (Purpose::Topology, Status::Live) => (Kind::DirectoryRefreshFailed, Actor::Watcher),
            (Purpose::NativePresence, Status::Live) => (Kind::RegistrationRenewed, Actor::Watcher),
            (Purpose::Retirement, Status::Live) => (Kind::RegistrationRetired, Actor::Watcher),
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
                    || !state.deadlines.contains(deadline)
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
        let actor_identity = id(
            "actor",
            "synthetic-authentication",
            &observation.identity.issuer,
        );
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
            replacement: None,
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
        if kind != Kind::RegistrationRequested {
            evidence.start = None;
        }
        if kind != Kind::RegistrationVerified {
            evidence.topology = None;
            evidence.home = None;
        }
        if !matches!(kind, Kind::NativeSessionStarted | Kind::RegistrationRenewed) {
            evidence.heartbeat = None;
        }
        if kind != Kind::DirectoryRefreshFailed {
            evidence.topology_loss = None;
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
        Ok(RegistrationAdmission { event, evidence })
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
            .with_registration_owner(port);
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
        self.owner.add(record);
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
        assert_eq!(pending.deadlines.len(), 1);
        let original = pending.deadlines[0].clone();
        assert_eq!(original.purpose, ClockPurpose::Verification);
        assert_eq!(original.start_event, self.owner.last().identity);
        assert_eq!(original.ends_at_ms - original.started.now_ms, 60_000);
        assert!(original.started.now_ms > 0);
        let initial: Vec<_> = self
            .outboxes()
            .into_iter()
            .filter_map(|entry| match entry.output {
                Output::RegistrationEffect(effect) => Some(effect.kind),
                _ => None,
            })
            .collect();
        assert_eq!(initial.len(), 2);
        assert_eq!(self.outboxes().len(), 2);
        assert!(initial.contains(&F::PersistRequest));
        assert!(initial.contains(&F::StartVerificationDeadline));
        let verified = self.qualify_observation(record, Purpose::Topology);
        assert_eq!(verified.next.binding.status, Status::Verified);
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
        assert_eq!(verified.next.deadlines[0].identity, original.identity);
        assert_eq!(
            verified.next.deadlines[0].ended_by,
            Some(self.owner.last().identity)
        );
        let before = self.outboxes().len();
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
        assert_eq!(live.binding.revision, 3);
        assert_eq!(live.binding.native, record.native);
        assert_eq!(live.binding.queue, record.registration.name);
        assert_eq!(live.deadlines[0], verified.next.deadlines[0]);
        let lease = live.binding.lease.as_ref().expect("original approved P15");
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
        assert_eq!(
            self.relay
                .agent(&record.registration.name)
                .expect("current agent"),
            Some(record.registration.clone())
        );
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
        assert!(
            self.relay
                .publish_directory(
                    &record.registration.machine,
                    revision,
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
        assert_eq!(recipient.registration, record.registration);
        assert_eq!(recipient.revision(), revision);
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
        .with_registration_owner(bus.owner.clone());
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
    assert!(matches!(
        bus.relay.send_directory(&message, proof),
        Err(Error::DirectoryChanged)
    ));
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
        let heartbeat = if expire { 1500 } else { 60_000 };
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
            .with_registration_owner(bus.owner.clone());
        guarded
            .set_timeout(Duration::from_secs(12))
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
                        budget.elapsed() < Duration::from_secs(3),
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
#[trace("FR-1575-AC-2", "FR-1575-AC-4", "FR-1576-AC-2", "FR-1576-AC-4")]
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
    let unknown = machine_unknown(
        bus.relay
            .observe_registration_clock(&record.registration.name),
    );
    assert!(
        unknown
            .gaps
            .iter()
            .any(|gap| gap.cause == "clock_deadline_owner_record_not_supplied")
    );
    assert_eq!(
        bus.owner.last().deadline.as_ref(),
        live.binding.lease.as_ref()
    );
    assert_eq!(bus.state(&record), live);
    assert_eq!(bus.outboxes().len(), outboxes);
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
        .with_registration_owner(bus.owner.clone());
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
#[trace("FR-1576-AC-1", "FR-1576-AC-2", "FR-1576-AC-3", "FR-1576-AC-4")]
fn normal_clock_consumes_the_actual_original_once_and_restart_preserves_custody() {
    let mut bus = Bus::new("qualified-clock", policies(250), false);
    let record = NativeRecord::new(
        bus.relay.relay_now_ms().expect("Redis TIME"),
        "clock",
        false,
    );
    let live = bus.live(&record);
    let deadline = live
        .binding
        .lease
        .as_ref()
        .expect("actual P15 original")
        .clone();
    bus.owner
        .clocks
        .lock()
        .expect("independent clock owner")
        .insert(deadline.identity.clone(), deadline.clone());
    let budget = Instant::now();
    while bus.relay.relay_now_ms().expect("actual Redis TIME") < deadline.ends_at_ms {
        assert!(
            budget.elapsed() < Duration::from_secs(5),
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
    let original = bus.owner.last();
    assert_eq!(original.purpose, Purpose::Clock);
    assert_eq!(original.deadline.as_ref(), Some(&deadline));
    let fields = bus.hash();
    let outboxes = bus.outboxes();
    let replay = bus
        .relay
        .observe_native_registration(&original)
        .expect("exact clock recovery");
    assert!(replay.replay);
    assert_eq!(
        replay.result.expect("original clock disposition").next,
        stale
    );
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
    let url = std::env::var("IX_RELAY_TEST_URL").expect("explicit test service");
    let mut restarted = Relay::connect(&url, Duration::from_secs(2))
        .expect("new adapter")
        .with_prefix(bus.prefix.clone())
        .with_machine_policies(policies(250))
        .with_registration_owner(bus.owner.clone());
    restarted
        .observe_registration_clock(&record.registration.name)
        .expect("consumed clock not recreated");
    assert_eq!(
        restarted
            .registration_for_queue(&record.registration.name)
            .expect("restart readback"),
        Some(stale)
    );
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
    bus.relay
        .fail_directory_observation(&host)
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
