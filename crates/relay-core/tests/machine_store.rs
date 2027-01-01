// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! M15/M16 Redis component contracts. Requires an explicitly supplied disposable
//! IX_RELAY_TEST_URL. Native/provider authority records are controlled fixtures;
//! these tests do not qualify a native platform or execute external effects.
#![expect(
    clippy::expect_used,
    reason = "fixture assertions fail the component test"
)]

use std::{
    collections::BTreeMap,
    num::NonZeroUsize,
    sync::{Arc, Barrier},
    time::{Duration, Instant},
};

use ix_trace_rs::trace;
use redis::Commands;
use relay_core::directory_observation::{
    DirectoryObservationOwner, LocalWatcherBinding, ObservationRequest, SourceAssociation,
    SourceDomain,
};
use relay_core::{
    Address, AgentName, Claim, Error, HerdrPlaceIds, MachineName, Message, Place, Popper,
    Registration, Relay, SessionId,
    directory::{self, Input as DirectoryInput, ResolutionStatus},
    machine::{
        Actor, AuthorityEvidence, ClockEvidence, ClockPurpose, Committed, Deadline, DurationPolicy,
        EvidenceGap, EvidenceRef, GenerationRef, IdentityRef, Output, RegistrationBindingRef,
        RegistrationStatus as Status, RejectionCode, SPEC_REVISION,
    },
    native_start::{
        RegistrationAdmission, RegistrationObservation, RegistrationObservationKind as Purpose,
    },
    registration::{
        BusinessRequest, ClaimEvidence, Coverage, CustodyEvidence, EffectKind as F,
        EmissionKind as O, Event, Evidence, HeartbeatEvidence, Holder, HomeEvidence, Kind,
        NativeEvidence, PaneLocationEvidence, PaneLocator, Policy, ReplacementCancellationEvidence,
        ReplacementObservationEvidence, ReplacementPhase, ReplacementRequest, RetirementEvidence,
        RetirementReason, RoleOwner, StartEvidence, State, TopologyEvidence, Transition,
    },
};
use relay_test_support::directory::DirectorySource;
use uuid::Uuid;

#[path = "fixtures/machine_fault.rs"]
mod machine_fault;

struct Bus {
    relay: Relay,
    raw: redis::Connection,
    url: String,
    prefix: String,
}

impl Bus {
    fn connect(label: &str) -> Self {
        let url = std::env::var("IX_RELAY_TEST_URL").expect(
            "machine_store requires explicit IX_RELAY_TEST_URL; no service is skipped or started",
        );
        let prefix = format!("test:machine-store:{label}:{}:", Uuid::new_v4());
        let raw = redis::Client::open(url.as_str())
            .expect("explicit test Redis URL")
            .get_connection()
            .expect("explicit disposable Redis must be available");
        let relay = Relay::connect(&url, Duration::from_secs(2))
            .expect("explicit disposable Redis connection")
            .with_prefix(prefix.clone());
        Self {
            relay,
            raw,
            url,
            prefix,
        }
    }

    fn restart(&mut self) {
        self.relay = Relay::connect(&self.url, Duration::from_secs(2))
            .expect("new client reads same test authority")
            .with_prefix(self.prefix.clone());
    }

    fn key(&self, suffix: &str) -> String {
        format!("{}{suffix}", self.prefix)
    }

    fn hash(&mut self) -> BTreeMap<String, String> {
        self.raw
            .hgetall(self.key("machine-authority:v2"))
            .expect("read actual committed machine hash")
    }

    fn index(&mut self) -> serde_json::Value {
        let fields = self.hash();
        let indexes: Vec<_> = fields
            .iter()
            .filter(|(field, _)| field.starts_with("address/"))
            .collect();
        assert_eq!(
            indexes.len(),
            1,
            "this test owns one canonical address index"
        );
        let record: serde_json::Value =
            serde_json::from_str(indexes[0].1).expect("published stored schema");
        assert_eq!(record["schema"], 3);
        assert_eq!(record["model_revision"], SPEC_REVISION);
        record["value"].clone()
    }

    fn outbox_count(&mut self) -> usize {
        self.hash()
            .keys()
            .filter(|field| field.starts_with("outbox/"))
            .count()
    }

    fn state(&mut self, subject: &IdentityRef) -> State {
        self.relay
            .registration_state(subject)
            .expect("actual owning readback")
            .expect("committed registration exists")
    }

    fn outcome(&mut self, event: &IdentityRef) -> Transition {
        let raw: String = self
            .raw
            .hget(
                self.key("machine-authority:v2"),
                format!(
                    "event/{}",
                    serde_json::to_string(event).expect("shared original key codec")
                ),
            )
            .expect("canonical receipt retained");
        let stored: serde_json::Value =
            serde_json::from_str(&raw).expect("actual canonical schema");
        assert_eq!(stored["schema"], 3);
        assert_eq!(
            stored["value"]["committed"]["event"],
            serde_json::to_value(event).expect("original identity")
        );
        serde_json::from_value(stored["value"]["committed"]["result"]["Ok"].clone())
            .expect("actual accepted original outcome")
    }

    fn admission(
        &mut self,
        state: &State,
    ) -> Option<relay_core::registration::BusinessRequestRecord> {
        state.admission.as_ref().map(|reference| {
            let record = self
                .outcome(&reference.event)
                .original
                .expect("canonical original admission");
            assert_eq!(record.reference(), *reference);
            record
        })
    }

    fn apply(
        &mut self,
        state: &State,
        event: &Event,
        evidence: &Evidence,
        policy: &Policy,
        status: Status,
        effects: &[F],
        emissions: &[O],
    ) -> Transition {
        assert!(matches!(
            evidence.original,
            relay_core::registration::OriginalLookup::Unknown
        ));
        assert!(
            evidence.admission.is_none() && evidence.producers.is_empty(),
            "native/provider fixtures grant no Relay journal read authority"
        );
        let committed = self
            .relay
            .apply_registration(event, evidence, policy)
            .expect("machine CAS transport result");
        assert!(!committed.replay);
        let result = committed.result.expect("qualified owning transition");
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
                .map(|emission| emission.kind)
                .collect::<Vec<_>>(),
            emissions
        );
        assert_eq!(
            self.state(&event.subject),
            result.next,
            "actual stored registration equals committed result"
        );
        assert_eq!(result.next.binding.native, state.binding.native);
        assert_eq!(result.next.binding.queue, state.binding.queue);
        let original = self
            .relay
            .registration_original(&event.identity)
            .expect("canonical event read")
            .expect("same-CAS original");
        assert_eq!(original.event.as_ref(), event);
        assert_eq!(original.disposition, result.disposition);
        if result.next.binding.revision > state.binding.revision {
            assert_eq!(
                self.relay
                    .registration_revision_original(&event.subject, result.next.binding.revision)
                    .expect("canonical producing revision"),
                Some(original)
            );
        }
        for effect in &result.effects {
            let item = self
                .relay
                .machine_outbox(&effect.identity)
                .expect("actual effect outbox read")
                .expect("effect committed with owning move");
            assert_eq!(item.identity, effect.identity);
            assert_eq!(item.causation, event.identity);
            assert_eq!(item.subject, event.subject);
            assert_eq!(
                item.output,
                Output::RegistrationEffect(Box::new(effect.clone()))
            );
            let external = matches!(
                effect.kind,
                F::RequestOpenCustodyRecovery
                    | F::RequestSuccessorCustody
                    | F::RequestRetiredCustody
                    | F::MarkPublicationDirty
            );
            assert_eq!(item.acknowledgement.is_none(), external);
            assert_eq!(
                item.consumer,
                match effect.kind {
                    F::RequestOpenCustodyRecovery
                    | F::RequestSuccessorCustody
                    | F::RequestRetiredCustody => policy.custody_owner.clone(),
                    F::MarkPublicationDirty => policy.topology_owner.clone(),
                    _ => None,
                }
            );
        }
        for emission in &result.emissions {
            let item = self
                .relay
                .machine_outbox(&emission.identity)
                .expect("actual event outbox read")
                .expect("event committed atomically");
            assert_eq!(
                item.output,
                Output::RegistrationEvent(Box::new(emission.clone()))
            );
            assert_eq!(item.causation, event.identity);
        }
        result
    }

    fn wait_until(&mut self, ends_at_ms: i64) {
        let budget = Instant::now();
        loop {
            if self.relay.relay_now_ms().expect("authoritative Redis TIME") >= ends_at_ms {
                return;
            }
            assert!(
                budget.elapsed() < Duration::from_secs(4),
                "bounded server-clock observation did not reach test deadline"
            );
            std::thread::yield_now();
        }
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let pattern = format!("{}*", self.prefix);
        let scanned = match self.raw.scan_match::<_, String>(&pattern) {
            Ok(iter) => iter.collect::<redis::RedisResult<Vec<_>>>(),
            Err(error) => {
                eprintln!("owned machine_store cleanup could not scan: {error}");
                return;
            }
        };
        let keys = match scanned {
            Ok(keys) => keys,
            Err(error) if std::thread::panicking() => {
                eprintln!("owned machine_store cleanup failed: {error}");
                return;
            }
            Err(error) => panic!("owned machine_store cleanup failed: {error}"),
        };
        assert!(
            keys.iter().all(|key| key.starts_with(&self.prefix)),
            "cleanup is confined to this UUID namespace"
        );
        if !keys.is_empty() {
            let result: redis::RedisResult<usize> = self.raw.del(&keys);
            if let Err(error) = result {
                eprintln!("owned machine_store cleanup failed: {error}");
            }
        }
    }
}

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
fn address() -> Address {
    "test-host:machine-store:code"
        .parse()
        .expect("synthetic exact lane")
}
fn host() -> MachineName {
    "test-host".parse().expect("synthetic host")
}
fn native(label: &str) -> GenerationRef {
    GenerationRef {
        subject: id("native_session", "native-owner", label),
        generation: id(
            "native_generation",
            "native-owner",
            &format!("{label}-generation"),
        ),
    }
}
fn duration(label: &str, duration_ms: u64) -> DurationPolicy {
    DurationPolicy {
        identity: id("duration", "policy-owner", label),
        approval: id("approval", "policy-owner", label),
        model_revision: SPEC_REVISION.into(),
        duration_ms,
    }
}

fn policy() -> Policy {
    Policy {
        model_revision: SPEC_REVISION.into(),
        scope: id("scope", "relay-owner", "synthetic-M16"),
        roles: [
            Actor::NativeHook,
            Actor::Watcher,
            Actor::Clock,
            Actor::Operator,
            Actor::Retention,
            Actor::NativeOwner,
            Actor::Launcher,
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
        home_qualifications: vec![id("qualification", "policy-owner", "synthetic-home-rule")],
        registration_owner: Some(owner("relay-owner")),
        operator_owner: Some(owner("operator-owner")),
        custody_owner: Some(owner("custody-owner")),
        lane_owner: Some(owner("lane-owner")),
        clock_authority: Some(owner("redis-clock")),
        clock_domain: Some("test-redis-domain".into()),
        policy_owner: Some(owner("policy-owner")),
        verification: Some(duration("verification", 60_000)),
        relink: Some(duration("relink", 60_000)),
        heartbeat: Some(duration("heartbeat", 60_000)),
        stale: Some(duration("stale", 250)),
        displaced: Some(duration("displaced", 60_000)),
    }
}

fn seed(label: &str) -> State {
    let session: SessionId = label.parse().expect("synthetic session");
    State {
        binding: RegistrationBindingRef {
            identity: id(
                "registration",
                "relay-owner",
                &format!("registration-{label}"),
            ),
            revision: 0,
            address: address(),
            native: native(label),
            queue: AgentName::for_session(&host(), &session),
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

fn reference(state: &State, issuer: &str, label: &str) -> EvidenceRef {
    EvidenceRef {
        identity: id("evidence", issuer, label),
        subject: state.binding.identity.clone(),
        revision: state.binding.revision,
        generation: Some(state.binding.native.clone()),
    }
}

fn inputs(
    relay: &mut Relay,
    state: &State,
    kind: Kind,
    actor: Actor,
    label: &str,
) -> (Event, Evidence) {
    let policy = policy();
    let actor_identity = id(
        "actor",
        "synthetic-authentication",
        &format!("{actor:?}-producer"),
    );
    let request = state
        .admission
        .as_ref()
        .map(|reference| {
            let original = relay
                .registration_original(&reference.event)
                .expect("canonical admitted original read")
                .expect("accepted original retained");
            assert_eq!(original.event.subject, state.binding.identity);
            let request = original
                .event
                .request
                .expect("canonical original business payload");
            assert_eq!(request.original, reference.original);
            request
        })
        .unwrap_or_else(|| BusinessRequest {
            original: id(
                "original_request",
                "native-owner",
                &format!("{}-original", state.binding.native.subject.id),
            ),
            scope: policy.scope.clone(),
            address: state.binding.address.clone(),
            native: state.binding.native.clone(),
            declared_home: "/synthetic/home".into(),
            correlation: id(
                "native_start",
                "native-owner",
                &format!("{}-genuine-start", state.binding.native.subject.id),
            ),
            topology: id("topology", "topology-owner", "original-topology"),
        });
    let event = Event {
        identity: id("event", &actor_identity.id, label),
        subject: state.binding.identity.clone(),
        expected_revision: state.binding.revision,
        model_revision: SPEC_REVISION.into(),
        kind,
        actor,
        actor_identity: actor_identity.clone(),
        native: state.binding.native.clone(),
        request: matches!(kind, Kind::RegistrationRequested | Kind::PolicyResolved)
            .then_some(request.clone()),
        deadline: None,
        resolution: None,
        replacement: matches!(
            kind,
            Kind::RegistrationReplaced | Kind::ReplacementCancelled
        )
        .then(|| {
            state
                .replacement
                .as_ref()
                .expect("actual original intent")
                .request
                .clone()
        }),
    };
    let process = id(
        "process",
        "native-owner",
        &format!("{}-process", state.binding.native.subject.id),
    );
    let thread = id(
        "thread",
        "native-owner",
        &format!("{}-thread", state.binding.native.subject.id),
    );
    let evidence = Evidence {
        authority: Some(AuthorityEvidence {
            reference: reference(state, &format!("{actor:?}-auth"), label),
            actor: actor_identity.clone(),
            role: actor,
            scope: policy.scope,
        }),
        start: Some(StartEvidence {
            reference: reference(state, "start-owner", label),
            request: request.clone(),
            process: process.clone(),
            thread: thread.clone(),
        }),
        native: Some(NativeEvidence {
            reference: reference(state, "native-owner", label),
            current: state.binding.native.clone(),
            superseded: Vec::new(),
            process: process.clone(),
            thread: thread.clone(),
            ended: None,
        }),
        topology: Some(TopologyEvidence {
            reference: reference(state, "topology-owner", label),
            coverage: Coverage::Complete,
            holders: vec![Holder {
                native: state.binding.native.clone(),
                process: process.clone(),
                thread: thread.clone(),
                address: state.binding.address.clone(),
            }],
        }),
        home: Some(HomeEvidence {
            reference: reference(state, "home-owner", label),
            qualification: id("qualification", "policy-owner", "synthetic-home-rule"),
            process,
            thread,
            declared: request.declared_home.clone(),
            canonical: request.declared_home,
        }),
        heartbeat: Some(HeartbeatEvidence {
            reference: reference(state, &format!("{actor:?}-auth"), label),
            event: event.identity.clone(),
        }),
        claim: Some(ClaimEvidence {
            reference: reference(state, "operator-owner", label),
            operator: actor_identity,
            claimant: state.binding.native.clone(),
        }),
        retirement: Some(RetirementEvidence {
            reference: reference(state, "native-owner", label),
            reason: RetirementReason::ProviderGone {
                observation: id("provider_gone", "native-owner", label),
            },
        }),
        custody: Some(CustodyEvidence {
            reference: reference(state, "custody-owner", label),
            queued: 0,
            in_flight: 0,
            managed: 0,
            fleet: 0,
            native_operations: 0,
            wakes: 0,
            final_acknowledgement: Some(id("final_ack", "custody-owner", label)),
        }),
        clock: Some(ClockEvidence {
            authority: owner("redis-clock"),
            domain: "test-redis-domain".into(),
            now_ms: 0,
        }),
        ..Evidence::default()
    };
    (event, evidence)
}

fn enroll(bus: &mut Bus, label: &str, live: bool, policy: &Policy) -> State {
    let absent = seed(label);
    let (event, evidence) = inputs(
        &mut bus.relay,
        &absent,
        Kind::RegistrationRequested,
        Actor::NativeHook,
        &format!("{label}-T01"),
    );
    let before = bus
        .relay
        .relay_now_ms()
        .expect("before authoritative start");
    let pending = bus
        .apply(
            &absent,
            &event,
            &evidence,
            policy,
            Status::Pending,
            &[F::PersistRequest, F::StartVerificationDeadline],
            &[],
        )
        .next;
    let after = bus.relay.relay_now_ms().expect("after authoritative start");
    let clock = &pending
        .clocks
        .verification
        .as_ref()
        .expect("current original P17");
    assert!(before <= clock.started.now_ms && clock.started.now_ms <= after);
    assert_ne!(
        clock.started.now_ms, 0,
        "store must override caller clock with Redis TIME"
    );
    assert_eq!(clock.start_event, event.identity);
    let (event, evidence) = inputs(
        &mut bus.relay,
        &pending,
        Kind::RegistrationVerified,
        Actor::Watcher,
        &format!("{label}-T03"),
    );
    let verification = bus.apply(
        &pending,
        &event,
        &evidence,
        policy,
        Status::Verified,
        &[F::BindRegistration, F::CancelVerificationDeadline],
        &[O::RegistrationVerified],
    );
    let verified = verification.next;
    assert!(verified.clocks.verification.is_none());
    let mut ended = clock.clone();
    ended.ended_by = Some(event.identity.clone());
    assert_eq!(verification.clock_changes, [ended]);
    assert_eq!(
        bus.outcome(&event.identity).clock_changes,
        verification.clock_changes
    );
    if !live {
        return verified;
    }
    let (event, evidence) = inputs(
        &mut bus.relay,
        &verified,
        Kind::RegistrationRenewed,
        Actor::Watcher,
        &format!("{label}-T05"),
    );
    bus.apply(
        &verified,
        &event,
        &evidence,
        policy,
        Status::Live,
        &[
            F::AdmitLive,
            F::RenewRegistrationLease,
            F::MarkPublicationDirty,
        ],
        &[],
    )
    .next
}

fn observe(
    bus: &mut Bus,
    old: &State,
    candidate: &State,
    operator: bool,
    policy: &Policy,
) -> State {
    let kind = if operator {
        Kind::RegistrationClaimed
    } else {
        Kind::ReplacementObserved
    };
    let (mut event, mut evidence) = inputs(
        &mut bus.relay,
        old,
        kind,
        if operator {
            Actor::Operator
        } else {
            Actor::Watcher
        },
        if operator {
            "original-operator-claim"
        } else {
            "original-replacement-observation"
        },
    );
    let request = ReplacementRequest {
        identity: id("replacement", "relay-owner", "original-replacement-intent"),
        cause: id(
            "native_observation",
            "native-owner",
            "original-candidate-observation",
        ),
        old: old.binding.clone(),
        successor: candidate.binding.clone(),
    };
    let (_, candidate_evidence) = inputs(
        &mut bus.relay,
        candidate,
        Kind::RegistrationVerified,
        Actor::Watcher,
        "independent-current-candidate",
    );
    evidence.replacement_observation = Some(ReplacementObservationEvidence {
        reference: reference(old, "relay-owner", "current-old-and-candidate-cut"),
        request: request.clone(),
        native: candidate_evidence.native.expect("candidate owner proof"),
        topology: candidate_evidence
            .topology
            .expect("unique candidate topology"),
    });
    evidence.claim.as_mut().expect("operator decision").claimant = candidate.binding.native.clone();
    event.replacement = Some(request);
    let result = if operator {
        bus.apply(
            old,
            &event,
            &evidence,
            policy,
            Status::Displaced,
            &[
                F::FenceGeneration,
                F::ReserveReplacementAdmission,
                F::HoldNewAttempts,
                F::RequestOpenCustodyRecovery,
            ],
            &[O::RegistrationClaimed],
        )
    } else {
        bus.apply(
            old,
            &event,
            &evidence,
            policy,
            Status::Unverified,
            &[
                F::FenceGeneration,
                F::HoldNewAttempts,
                F::ReserveReplacementAdmission,
                F::CancelRelinkDeadline,
            ],
            &[],
        )
    };
    let index = bus.index();
    assert_eq!(
        index["live"].as_array().expect("actual live index").len(),
        0
    );
    assert_eq!(index["hold"]["intent"]["phase"], "held");
    assert_eq!(
        index["hold"]["intent"]["request"]["successor"]["identity"],
        serde_json::to_value(&candidate.binding.identity).expect("shared identity")
    );
    result.next
}

fn rejection<T>(committed: Committed<T>, expected: RejectionCode) {
    let Err(error) = committed.result else {
        panic!("expected typed machine refusal")
    };
    assert_eq!(error.code, expected);
}

#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4")]
fn redis_replacement_chain_commits_actual_hold_successor_live_finality_and_original_outbox() {
    let mut bus = Bus::connect("replacement-chain");
    let policy = policy();
    let old = enroll(&mut bus, "old", true, &policy);
    let candidate = enroll(&mut bus, "candidate", false, &policy);
    assert_eq!(bus.index()["live"].as_array().expect("sole Live").len(), 1);
    let old_deadlines = old.deadlines().cloned().collect::<Vec<_>>();
    let held = observe(&mut bus, &old, &candidate, false, &policy);
    assert_eq!(held.deadlines().cloned().collect::<Vec<_>>(), old_deadlines);
    assert_eq!(held.binding.queue, old.binding.queue);
    let intent = held.replacement.clone().expect("actual stored intent");
    bus.restart();
    assert_eq!(bus.state(&old.binding.identity), held);
    let (heartbeat, evidence) = inputs(
        &mut bus.relay,
        &candidate,
        Kind::RegistrationRenewed,
        Actor::Watcher,
        "candidate-real-T05",
    );
    let live = bus
        .apply(
            &candidate,
            &heartbeat,
            &evidence,
            &policy,
            Status::Live,
            &[
                F::AdmitLive,
                F::RenewRegistrationLease,
                F::MarkPublicationDirty,
            ],
            &[],
        )
        .next;
    let index = bus.index();
    assert_eq!(index["live"].as_array().expect("sole Live").len(), 1);
    assert_eq!(
        index["live"][0]["identity"],
        serde_json::to_value(&live.binding.identity).expect("actual successor")
    );
    assert_eq!(index["hold"]["intent"]["phase"], "admitted");
    let held = bus.state(&old.binding.identity);
    assert_eq!(held.binding.status, Status::Unverified);
    assert_eq!(
        held.replacement
            .as_ref()
            .expect("owning ledger readback")
            .phase,
        ReplacementPhase::Admitted
    );
    let (final_event, evidence) = inputs(
        &mut bus.relay,
        &held,
        Kind::RegistrationReplaced,
        Actor::Watcher,
        "actual-live-final-T18",
    );
    let final_move = bus.apply(
        &held,
        &final_event,
        &evidence,
        &policy,
        Status::Replaced,
        &[
            F::FenceGeneration,
            F::CancelRegistrationDeadlines,
            F::RequestSuccessorCustody,
            F::CompleteReplacementIntent,
        ],
        &[O::RegistrationReplaced],
    );
    assert_eq!(final_move.next.fence, Some(intent.fence));
    assert_eq!(
        final_move
            .next
            .replacement
            .as_ref()
            .expect("completed original")
            .token,
        intent.token
    );
    assert!(bus.index()["hold"].is_null());
    assert_eq!(
        bus.index()["live"]
            .as_array()
            .expect("actual sole successor")
            .len(),
        1
    );
    let hash_before = bus.hash();
    let count = bus.outbox_count();
    bus.restart();
    let replay = bus
        .relay
        .apply_registration(&final_event, &evidence, &policy)
        .expect("lost-ack exact original readback");
    assert!(replay.replay);
    assert_eq!(
        replay.result.expect("original final disposition"),
        final_move
    );
    assert_eq!(bus.hash(), hash_before);
    assert_eq!(bus.outbox_count(), count);
}

#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4")]
fn redis_business_retries_restart_and_changed_envelopes_preserve_original_clock_and_disposition() {
    let mut bus = Bus::connect("business-replay");
    let policy = policy();
    let initial = seed("original");
    let (event, evidence) = inputs(
        &mut bus.relay,
        &initial,
        Kind::RegistrationRequested,
        Actor::NativeHook,
        "original-E112",
    );
    let first = bus.apply(
        &initial,
        &event,
        &evidence,
        &policy,
        Status::Pending,
        &[F::PersistRequest, F::StartVerificationDeadline],
        &[],
    );
    let original = first.original.clone();
    let deadline = first.next.deadlines().cloned().collect::<Vec<_>>();
    let original_outbox = bus.hash();
    bus.restart();
    let replay = bus
        .relay
        .apply_registration(&event, &evidence, &policy)
        .expect("exact replay after restart");
    assert!(replay.replay);
    assert_eq!(replay.result.expect("original decision"), first);
    assert_eq!(bus.hash(), original_outbox);
    let current = bus.state(&event.subject);
    let (copy, proof) = inputs(
        &mut bus.relay,
        &current,
        Kind::RegistrationRequested,
        Actor::NativeHook,
        "same-business-different-event",
    );
    let before_copy = bus.hash();
    let duplicate = bus
        .relay
        .apply_registration(&copy, &proof, &policy)
        .expect("same business request returns original disposition");
    assert!(duplicate.replay);
    let duplicate = duplicate
        .result
        .expect("original admitted business request");
    assert_eq!(duplicate.disposition, first.disposition);
    assert_eq!(duplicate.next, current);
    assert!(duplicate.emissions.is_empty());
    assert_eq!(duplicate.original, first.original);
    let after_copy = bus.hash();
    for (field, original) in &before_copy {
        assert_eq!(
            after_copy.get(field),
            Some(original),
            "business retry cannot rewrite original state/index/outbox bytes"
        );
    }
    let new_fields: Vec<_> = after_copy
        .keys()
        .filter(|field| !before_copy.contains_key(*field))
        .collect();
    assert_eq!(
        new_fields.len(),
        1,
        "only the new transport event's original-disposition correlation is committed"
    );
    assert!(new_fields[0].starts_with("event/"));
    let current = bus.state(&event.subject);
    assert_eq!(bus.admission(&current), original);
    assert_eq!(current.deadlines().cloned().collect::<Vec<_>>(), deadline);
    assert_eq!(current.binding, first.next.binding);
    assert_eq!(
        bus.outbox_count(),
        first.effects.len() + first.emissions.len(),
        "different-ID business retry creates no fresh effect or outbox record"
    );
    for effect in &first.effects {
        let original = bus
            .relay
            .machine_outbox(&effect.identity)
            .expect("original intent readback")
            .expect("original effect remains committed");
        assert_eq!(
            original.output,
            Output::RegistrationEffect(Box::new(effect.clone()))
        );
    }
    let before = bus.hash();
    let mut changed = event.clone();
    changed
        .request
        .as_mut()
        .expect("original payload")
        .declared_home = "/changed".into();
    assert!(
        matches!(bus.relay.apply_registration(&changed, &evidence, &policy), Err(Error::Machine(error)) if error.code == RejectionCode::IdentityConflict)
    );
    assert_eq!(
        bus.hash(),
        before,
        "changed immutable envelope cannot write another disposition"
    );
}

#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4")]
fn redis_unknown_policy_retains_only_original_diagnostic_without_registration_or_outbox() {
    let mut bus = Bus::connect("policy-unknown");
    let initial = seed("held-request");
    let mut policy = policy();
    policy.verification = None;
    let (event, evidence) = inputs(
        &mut bus.relay,
        &initial,
        Kind::RegistrationRequested,
        Actor::NativeHook,
        "held-original-E112",
    );
    let refusal = bus
        .relay
        .apply_registration(&event, &evidence, &policy)
        .expect("diagnostic committed once");
    assert!(!refusal.replay);
    assert_eq!(
        refusal.result.as_ref().expect_err("P17 unavailable").code,
        RejectionCode::EvidenceUnknown
    );
    assert!(
        bus.relay
            .registration_state(&event.subject)
            .expect("no lifecycle writer")
            .is_none()
    );
    assert_eq!(bus.outbox_count(), 0);
    assert!(
        !bus.hash()
            .keys()
            .any(|field| field.starts_with("registration/")
                || field.starts_with("address/")
                || field.starts_with("host/"))
    );
    bus.restart();
    let before = bus.hash();
    let replay = bus
        .relay
        .apply_registration(&event, &evidence, &policy)
        .expect("same original held diagnostic");
    assert!(replay.replay);
    assert_eq!(replay.result, refusal.result);
    assert_eq!(bus.hash(), before);
}

#[test]
#[trace("FR-1576-AC-4")]
fn redis_current_native_proof_and_expected_revision_are_checked_before_live_and_cas() {
    let mut bus = Bus::connect("stale-proof");
    let policy = policy();
    let verified = enroll(&mut bus, "verified", false, &policy);
    let (mut event, evidence) = inputs(
        &mut bus.relay,
        &verified,
        Kind::RegistrationRenewed,
        Actor::Watcher,
        "stale-cas-heartbeat",
    );
    event.expected_revision -= 1;
    rejection(
        bus.relay
            .apply_registration(&event, &evidence, &policy)
            .expect("typed stale decision"),
        RejectionCode::StaleRevision,
    );
    assert_eq!(bus.state(&verified.binding.identity), verified);
    let (event, mut evidence) = inputs(
        &mut bus.relay,
        &verified,
        Kind::RegistrationRenewed,
        Actor::Watcher,
        "foreign-native-generation",
    );
    evidence.native.as_mut().expect("M26 proof").current = native("caller-invented-generation");
    rejection(
        bus.relay
            .apply_registration(&event, &evidence, &policy)
            .expect("typed native refusal"),
        RejectionCode::EvidenceUnknown,
    );
    assert_eq!(bus.state(&verified.binding.identity), verified);
    let (event, mut evidence) = inputs(
        &mut bus.relay,
        &verified,
        Kind::RegistrationRenewed,
        Actor::Watcher,
        "stale-source-revision",
    );
    evidence
        .authority
        .as_mut()
        .expect("authenticated source")
        .reference
        .revision -= 1;
    rejection(
        bus.relay
            .apply_registration(&event, &evidence, &policy)
            .expect("typed actor cut refusal"),
        RejectionCode::EvidenceUnknown,
    );
    assert_eq!(bus.state(&verified.binding.identity), verified);
}

fn directory_policy() -> directory::Policy {
    directory::Policy {
        model_revision: Some(SPEC_REVISION.into()),
        watcher: Some(owner("directory-watcher")),
        resolver: Some(owner("directory-resolver")),
        clock: Some(owner("redis-clock")),
        clock_domain: Some("test-redis-domain".into()),
        registration_authority: Some(owner("relay-owner")),
        topology_owner: Some(owner("topology-owner")),
        policy_owner: Some(owner("policy-owner")),
        publication_lease: Some(duration("directory-publication", 60_000)),
        refresh: Some(duration("directory-refresh", 60_000)),
    }
}

fn enroll_directory_native(bus: &mut Bus, locator: &PaneLocator) -> State {
    let session: SessionId = "directory-native"
        .parse()
        .expect("independent source session");
    let metadata = Registration {
        name: AgentName::for_session(&host(), &session),
        machine: host(),
        kind: relay_core::CLAUDE_KIND.into(),
        session_id: Some(session.clone()),
        cwd: None,
        codex_home: None,
        herdr_pane: Some(locator.pane.clone()),
        place: Some(Place {
            workspace: "machine-store".into(),
            tab: "code".into(),
            herdr_ids: Some(HerdrPlaceIds {
                workspace: locator.workspace.clone(),
                tab: locator.tab.clone(),
                pane: locator.pane.clone(),
                session_id: session,
                verified_at_ms: 1,
            }),
        }),
        last_seen_ms: 1,
    };
    let policy = policy();
    bus.relay = Relay::connect(&bus.url, Duration::from_secs(2))
        .expect("native observation client with explicit synthetic policy")
        .with_prefix(bus.prefix.clone())
        .with_machine_policies(relay_core::config::MachinePolicies {
            registration: Some(policy.clone()),
            directory: None,
        });
    let mut state = seed("directory-native");
    for (kind, actor, purpose, status, effects, emissions) in [
        (
            Kind::RegistrationRequested,
            Actor::NativeHook,
            Purpose::NativeStart,
            Status::Pending,
            &[F::PersistRequest, F::StartVerificationDeadline][..],
            &[][..],
        ),
        (
            Kind::RegistrationVerified,
            Actor::Watcher,
            Purpose::Topology,
            Status::Verified,
            &[F::BindRegistration, F::CancelVerificationDeadline][..],
            &[O::RegistrationVerified][..],
        ),
        (
            Kind::RegistrationRenewed,
            Actor::Watcher,
            Purpose::NativePresence,
            Status::Live,
            &[
                F::AdmitLive,
                F::RenewRegistrationLease,
                F::MarkPublicationDirty,
            ][..],
            &[][..],
        ),
    ] {
        let (event, mut evidence) = inputs(
            &mut bus.relay,
            &state,
            kind,
            actor,
            &format!("directory-native-{kind:?}"),
        );
        if kind != Kind::RegistrationRequested {
            let native = evidence
                .native
                .as_ref()
                .expect("separately issued native/process/thread record");
            evidence.pane = Some(PaneLocationEvidence {
                reference: reference(&state, "topology-owner", "independent-directory-pane-cut"),
                native: native.current.clone(),
                process: native.process.clone(),
                thread: native.thread.clone(),
                previous: state.pane.clone(),
                current: locator.clone(),
            });
        }
        let mut observation = RegistrationObservation::without_generation(purpose, &metadata);
        observation.identity = event.identity.clone();
        observation.admission = Some(RegistrationAdmission {
            event: event.clone(),
            evidence,
        });
        let original = bus
            .relay
            .observe_native_registration(&observation)
            .expect("normal typed native observation transport");
        assert!(!original.replay);
        let original = original
            .result
            .expect("actual qualified native/source records");
        assert_eq!(original.next.binding.status, status);
        assert_eq!(
            original
                .effects
                .iter()
                .map(|effect| effect.kind)
                .collect::<Vec<_>>(),
            effects
        );
        assert_eq!(
            original
                .emissions
                .iter()
                .map(|emission| emission.kind)
                .collect::<Vec<_>>(),
            emissions
        );
        assert_eq!(bus.state(&state.binding.identity), original.next);
        assert_eq!(
            bus.relay
                .registration_original(&event.identity)
                .expect("canonical original")
                .expect("accepted input")
                .event
                .as_ref(),
            &event
        );
        if kind == Kind::RegistrationVerified {
            let mut ended = state
                .clocks
                .verification
                .clone()
                .expect("actual original P17");
            ended.ended_by = Some(event.identity.clone());
            assert_eq!(original.clock_changes, [ended]);
        }
        state = original.next;
    }
    assert_eq!(state.pane.as_ref(), Some(locator));
    let current = bus
        .relay
        .current_registration(&metadata.name)
        .expect("actual current read")
        .expect("eligible committed M16");
    let mut diagnostic = current.metadata;
    assert_eq!(
        diagnostic.last_seen_ms,
        state
            .binding
            .lease
            .as_ref()
            .expect("actual P15")
            .started
            .now_ms
    );
    diagnostic.last_seen_ms = metadata.last_seen_ms;
    assert_eq!(diagnostic, metadata);
    state
}

fn directory_input(
    subject: IdentityRef,
    revision: u64,
    actor: Actor,
    input: DirectoryInput,
    label: &str,
) -> (directory::Event, directory::Evidence) {
    let actor_identity = if actor == Actor::Watcher {
        owner("directory-watcher")
    } else {
        owner("directory-resolver")
    };
    let reference = EvidenceRef {
        identity: id("evidence", &actor_identity.id, label),
        subject: subject.clone(),
        revision,
        generation: None,
    };
    let event = directory::Event {
        identity: id("event", &actor_identity.id, label),
        actor,
        actor_identity: actor_identity.clone(),
        subject: subject.clone(),
        expected_revision: revision,
        model_revision: SPEC_REVISION.into(),
        input,
    };
    let evidence = directory::Evidence {
        actor: Some(AuthorityEvidence {
            reference: reference.clone(),
            actor: actor_identity,
            role: actor,
            scope: subject.clone(),
        }),
        clock: Some(ClockEvidence {
            authority: owner("redis-clock"),
            domain: "test-redis-domain".into(),
            now_ms: 0,
        }),
        observation_fence: None,
        registrations: directory::RegistrationCut::Unavailable {
            gap: EvidenceGap {
                cause: "adapter-must-read-current-owner".into(),
                owner: "relay-owner".into(),
                subject: Some(subject),
            },
        },
        references: vec![reference],
        refresh_failure: None,
        publication_owner: None,
        observation: None,
    };
    (event, evidence)
}

#[test]
#[trace("FR-1575-AC-2", "FR-1575-AC-4", "FR-1576-AC-4")]
fn redis_directory_publishes_actual_live_binding_and_commits_exact_resolution_and_replay() {
    let mut bus = Bus::connect("directory");
    let source = Arc::new(DirectorySource::new(
        LocalWatcherBinding {
            host: host(),
            watcher: owner("directory-watcher"),
            topology_owner: owner("topology-owner"),
            source_instance: id(
                "source_instance",
                "topology-owner",
                "machine-store-independent-source",
            ),
        },
        owner("native-owner"),
    ));
    // Independently supplied Herdr/native association, issued before enrollment and
    // never reconstructed from the committed binding or publication candidates.
    let locator = PaneLocator {
        machine: host(),
        workspace: "w1".parse().expect("source workspace"),
        tab: "w1:t1".parse().expect("source tab"),
        pane: "w1:p1".parse().expect("source pane"),
    };
    source.observe(SourceAssociation {
        domain: SourceDomain::Herdr,
        session: "directory-native".parse().expect("source native session"),
        address: address(),
        pane: Some(locator.clone()),
    });
    let registration = enroll_directory_native(&mut bus, &locator);
    let registration_policy = policy();
    let policy = directory_policy();
    bus.relay = Relay::connect(&bus.url, Duration::from_secs(2))
        .expect("configured directory observation connection")
        .with_prefix(bus.prefix.clone())
        .with_machine_policies(relay_core::config::MachinePolicies {
            directory: Some(policy.clone()),
            registration: Some(registration_policy),
        })
        .with_directory_owner(source.clone());
    let attempt = bus
        .relay
        .begin_directory_observation(&host())
        .expect("actual allocated observation fence");
    let source_id = source
        .acquire(&attempt)
        .expect("actual independently acquired complete source domains");
    let observation = source
        .qualify(&ObservationRequest {
            attempt: attempt.clone(),
            source: source_id,
        })
        .expect("exact immutable acquired frame");
    let subject = attempt.subject.clone();
    let generation = attempt.generation;
    let now = bus.relay.relay_now_ms().expect("actual publication clock");
    let event_id = attempt.event.clone();
    let publication = directory::PublicationSnapshot {
        host: host(),
        generation,
        watcher: owner("directory-watcher"),
        coverage: directory::Coverage::Complete {
            host: host(),
            proof: observation.reference.clone(),
        },
        bindings: vec![registration.binding.clone()],
        deadline: Deadline::try_start(
            id("deadline", "relay-owner", "actual-publication-deadline"),
            subject.clone(),
            None,
            ClockPurpose::Publication,
            event_id.clone(),
            attempt.expected_revision + 1,
            policy.publication_lease.clone().expect("P13"),
            ClockEvidence {
                authority: owner("redis-clock"),
                domain: "test-redis-domain".into(),
                now_ms: now,
            },
        )
        .expect("server-time bound publication"),
    };
    let (mut event, mut evidence) = directory_input(
        subject.clone(),
        attempt.expected_revision,
        Actor::Watcher,
        DirectoryInput::DirectoryPublished(Box::new(publication.clone())),
        "owning-directory-publication",
    );
    event.identity = attempt.event;
    evidence.actor = Some(observation.authority.clone());
    evidence.references = vec![observation.reference.clone()];
    evidence.observation = Some(observation);
    assert_eq!(event.identity, event_id);
    let committed = bus
        .relay
        .apply_directory(&event, &evidence, &policy)
        .expect("M15 CAS transport");
    let result = committed.result.expect("actual host publication");
    assert!(!committed.replay);
    assert_eq!(result.next_state.state, directory::State::Fresh);
    assert_eq!(result.next_state.publication, Some(publication));
    assert_eq!(
        result
            .effects
            .iter()
            .map(|effect| effect.kind)
            .collect::<Vec<_>>(),
        [
            directory::EffectKind::WritePublication,
            directory::EffectKind::StartPublicationLease
        ]
    );
    assert!(result.emitted_events.is_empty());
    assert_eq!(
        bus.relay
            .directory_state(&subject)
            .expect("actual owning host read"),
        Some(result.next_state.clone())
    );
    let before = bus.hash();
    bus.restart();
    let replay = bus
        .relay
        .apply_directory(&event, &evidence, &policy)
        .expect("publication lost-ack exact replay");
    assert!(replay.replay);
    assert_eq!(replay.result.expect("original publication"), result);
    assert_eq!(bus.hash(), before);
    let lookup_id = id("lookup", "directory-resolver", "original-directory-lookup");
    let lookup = directory::Lookup {
        identity: lookup_id.clone(),
        address: address().to_string(),
        host: host(),
        deadline: None,
        refresh: None,
    };
    let (lookup_event, proof) = directory_input(
        lookup_id.clone(),
        0,
        Actor::Resolver,
        DirectoryInput::LookupRequested(lookup),
        "exact-directory-lookup",
    );
    let answer = bus
        .relay
        .apply_directory(&lookup_event, &proof, &policy)
        .expect("actual lookup CAS")
        .result
        .expect("actual sole current Live binding");
    assert_eq!(answer.next_state.state, directory::State::Unique);
    assert_eq!(
        answer
            .effects
            .iter()
            .map(|effect| effect.kind)
            .collect::<Vec<_>>(),
        [directory::EffectKind::ReturnBinding]
    );
    assert_eq!(
        answer
            .emitted_events
            .iter()
            .map(|event| event.kind)
            .collect::<Vec<_>>(),
        [directory::EmissionKind::DirectoryResolved]
    );
    let resolved = answer.next_state.resolved.as_ref().expect("committed E134");
    assert_eq!(resolved.status, ResolutionStatus::Unique);
    assert_eq!(resolved.cardinality, 1);
    assert_eq!(resolved.binding, Some(registration.binding));
    assert_eq!(resolved.lookup, lookup_id);
    assert_eq!(
        bus.relay
            .directory_state(&lookup_id)
            .expect("actual terminal lookup"),
        Some(answer.next_state.clone())
    );
    let emission = &answer.emitted_events[0];
    let outbox = bus
        .relay
        .machine_outbox(&emission.identity)
        .expect("actual E134 outbox")
        .expect("E134 committed with result");
    let context = bus
        .relay
        .machine_input_context(&lookup_event.identity)
        .expect("first observed lookup context")
        .expect("committed receipt context");
    assert_eq!(outbox.context, context);
    assert_eq!(context.schema_version, 3);
    assert!(context.observed_at.parse::<jiff::Timestamp>().is_ok());
    assert!(matches!(
        context.producer_occurrence,
        relay_core::machine::ProducerOccurrence::Unknown(_)
    ));
    let source_time = context.observed_at.clone();
    bus.restart();
    let replay = bus
        .relay
        .apply_directory(&lookup_event, &proof, &policy)
        .expect("original E134 replay after restart");
    assert!(replay.replay);
    assert_eq!(
        bus.relay
            .machine_input_context(&lookup_event.identity)
            .expect("original observed time")
            .expect("same receipt")
            .observed_at,
        source_time
    );
    assert_eq!(
        bus.relay
            .machine_outbox(&emission.identity)
            .expect("original outbox context")
            .expect("same E134")
            .context,
        context
    );
    assert_eq!(
        outbox.output,
        Output::DirectoryEvent(Box::new(emission.clone()))
    );
    assert!(outbox.acknowledgement.is_none());
    let count = bus.outbox_count();
    let malformed_id = id("lookup", "directory-resolver", "malformed-lookup");
    let invalid = directory::Lookup {
        identity: malformed_id.clone(),
        address: "test-host:machine-store".into(),
        host: host(),
        deadline: None,
        refresh: None,
    };
    let (invalid, evidence) = directory_input(
        malformed_id.clone(),
        0,
        Actor::Resolver,
        DirectoryInput::LookupRequested(invalid),
        "malformed-before-admission",
    );
    rejection(
        bus.relay
            .apply_directory(&invalid, &evidence, &policy)
            .expect("recorded invalid syntax"),
        RejectionCode::InvalidInput,
    );
    assert!(
        bus.relay
            .directory_state(&malformed_id)
            .expect("no invalid lookup write")
            .is_none()
    );
    assert_eq!(bus.outbox_count(), count);
}

#[test]
#[trace("FR-1576-AC-4")]
fn redis_concurrent_candidates_converge_on_exactly_one_actual_live_address_holder() {
    let mut bus = Bus::connect("concurrent-live");
    let policy = policy();
    let first = enroll(&mut bus, "first-candidate", false, &policy);
    let second = enroll(&mut bus, "second-candidate", false, &policy);
    let barrier = Arc::new(Barrier::new(2));
    let url = bus.url.clone();
    let prefix = bus.prefix.clone();
    let contenders: Vec<_> = [first.clone(), second.clone()]
        .into_iter()
        .map(|state| {
            let relay = Relay::connect(&url, Duration::from_secs(2))
                .expect("independent test contender before barrier")
                .with_prefix(prefix.clone());
            (state, relay)
        })
        .collect();
    let results = std::thread::scope(|scope| {
        let mut jobs = Vec::new();
        for (state, mut relay) in contenders {
            let barrier = Arc::clone(&barrier);
            let policy = policy.clone();
            jobs.push(scope.spawn(move || {
                let (event, evidence) = inputs(
                    &mut relay,
                    &state,
                    Kind::RegistrationRenewed,
                    Actor::Watcher,
                    &format!("{}-contending-T05", state.binding.native.subject.id),
                );
                barrier.wait();
                relay.apply_registration(&event, &evidence, &policy)
            }));
        }
        jobs.into_iter()
            .map(|job| job.join().expect("contender must not panic"))
            .collect::<Vec<_>>()
    });
    let admitted = results.iter().filter(|result| matches!(result, Ok(committed) if committed.result.as_ref().is_ok_and(|result| result.next.binding.status == Status::Live))).count();
    assert_eq!(
        admitted, 1,
        "actual current state/index CAS admits only one contender"
    );
    for result in &results {
        match result {
            Ok(committed) if committed.result.is_ok() => {}
            Ok(committed) => assert!(matches!(
                committed
                    .result
                    .as_ref()
                    .expect_err("loser is refused")
                    .code,
                RejectionCode::Blocked | RejectionCode::StaleRevision
            )),
            Err(Error::Machine(rejection)) => {
                assert_eq!(rejection.code, RejectionCode::StaleRevision)
            }
            Err(error) => panic!("unexpected contender transport failure: {error}"),
        }
    }
    let states = [
        bus.state(&first.binding.identity),
        bus.state(&second.binding.identity),
    ];
    assert_eq!(
        states
            .iter()
            .filter(|state| state.binding.status == Status::Live)
            .count(),
        1
    );
    let index = bus.index();
    assert_eq!(
        index["live"]
            .as_array()
            .expect("actual address index")
            .len(),
        1
    );
    let actual = states
        .iter()
        .find(|state| state.binding.status == Status::Live)
        .expect("one actual holder");
    assert_eq!(
        index["live"][0]["identity"],
        serde_json::to_value(&actual.binding.identity).expect("shared identity")
    );
}

#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4")]
fn redis_cancelled_operator_hold_revokes_late_candidate_before_and_after_safe_reclaim() {
    let mut bus = Bus::connect("cancel-hold");
    let policy = policy();
    let old = enroll(&mut bus, "old", true, &policy);
    let candidate = enroll(&mut bus, "candidate", false, &policy);
    let displaced = observe(&mut bus, &old, &candidate, true, &policy);
    let intent = displaced
        .replacement
        .as_ref()
        .expect("produced operator intent");
    let (retire, proof) = inputs(
        &mut bus.relay,
        &displaced,
        Kind::RegistrationRetired,
        Actor::Watcher,
        "retire-unresolved-hold",
    );
    rejection(
        bus.relay
            .apply_registration(&retire, &proof, &policy)
            .expect("held retirement diagnostic"),
        RejectionCode::Blocked,
    );
    assert_eq!(
        bus.state(&old.binding.identity).binding.status,
        Status::Displaced
    );
    let (event, mut proof) = inputs(
        &mut bus.relay,
        &displaced,
        Kind::ReplacementCancelled,
        Actor::Operator,
        "actual-cancel-original-token",
    );
    proof.replacement_cancellation = Some(ReplacementCancellationEvidence {
        reference: reference(&displaced, "operator-owner", "exact-cancellation-decision"),
        intent: intent.request.identity.clone(),
        token: intent.token.clone(),
    });
    let cancelled = bus
        .apply(
            &displaced,
            &event,
            &proof,
            &policy,
            Status::Displaced,
            &[F::CancelReplacementAdmission],
            &[],
        )
        .next;
    assert_eq!(bus.index()["hold"]["intent"]["phase"], "cancel_authorized");
    assert_eq!(
        bus.index()["revoked"]
            .as_array()
            .expect("durable revocation")
            .len(),
        1
    );
    let (late, proof) = inputs(
        &mut bus.relay,
        &candidate,
        Kind::RegistrationRenewed,
        Actor::Watcher,
        "late-before-original-reclaim",
    );
    rejection(
        bus.relay
            .apply_registration(&late, &proof, &policy)
            .expect("recorded revoked candidate refusal"),
        RejectionCode::Blocked,
    );
    bus.restart();
    let cancelled = bus.state(&cancelled.binding.identity);
    let (event, proof) = inputs(
        &mut bus.relay,
        &cancelled,
        Kind::RegistrationClaimed,
        Actor::Operator,
        "qualified-original-T16",
    );
    let reclaimed = bus
        .apply(
            &cancelled,
            &event,
            &proof,
            &policy,
            Status::Live,
            &[
                F::RemoveFence,
                F::AdmitLive,
                F::RenewRegistrationLease,
                F::FinishReplacementCancellation,
            ],
            &[O::RegistrationClaimed],
        )
        .next;
    assert!(reclaimed.fence.is_none());
    assert_eq!(
        reclaimed
            .replacement
            .as_ref()
            .expect("actual completed cancellation")
            .phase,
        ReplacementPhase::Cancelled
    );
    assert!(bus.index()["hold"].is_null());
    assert_eq!(
        bus.index()["live"]
            .as_array()
            .expect("atomic original Live admission")
            .len(),
        1
    );
    assert_eq!(
        bus.index()["revoked"]
            .as_array()
            .expect("tombstone survives release")
            .len(),
        1
    );
    let (late, proof) = inputs(
        &mut bus.relay,
        &candidate,
        Kind::RegistrationRenewed,
        Actor::Watcher,
        "late-new-event-after-hold-release",
    );
    rejection(
        bus.relay
            .apply_registration(&late, &proof, &policy)
            .expect("durably revoked same native generation"),
        RejectionCode::Blocked,
    );
    assert_eq!(
        bus.state(&candidate.binding.identity).binding.status,
        Status::Verified
    );
}

#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4")]
fn redis_native_end_produces_original_displaced_wait_before_actual_t17() {
    let mut bus = Bus::connect("displaced-end-clock");
    let mut policy = policy();
    policy.displaced = Some(duration("displaced-end-wait", 250));
    let old = enroll(&mut bus, "displaced-end-old", true, &policy);
    let candidate = enroll(&mut bus, "displaced-end-candidate", false, &policy);
    let displaced = observe(&mut bus, &old, &candidate, true, &policy);
    let (event, mut evidence) = inputs(
        &mut bus.relay,
        &displaced,
        Kind::NativeSessionEnded,
        Actor::NativeOwner,
        "qualified-original-end",
    );
    let end = id("native_end", "native-owner", "actual-original-session-end");
    evidence
        .native
        .as_mut()
        .expect("native owner readback")
        .ended = Some(end.clone());
    let original_outboxes = bus.outbox_count();
    let committed = bus
        .relay
        .record_displaced_native_end(&event, &evidence, &policy)
        .expect("end clock CAS");
    assert!(!committed.replay);
    let deadline = committed
        .result
        .expect("qualified end creates its separate wait");
    assert_eq!(deadline.start_event, end);
    assert_eq!(deadline.start_revision, displaced.binding.revision);
    assert_eq!(
        deadline.generation.as_ref(),
        Some(&displaced.binding.native)
    );
    assert_eq!(deadline.purpose, ClockPurpose::Displaced);
    assert_eq!(deadline.ends_at_ms - deadline.started.now_ms, 250);
    assert_eq!(
        bus.state(&old.binding.identity),
        displaced,
        "metadata clock creates no lifecycle edge"
    );
    assert_eq!(bus.outbox_count(), original_outboxes);
    let original_hash = bus.hash();
    bus.restart();
    let replay = bus
        .relay
        .record_displaced_native_end(&event, &evidence, &policy)
        .expect("lost end response readback");
    assert!(replay.replay);
    assert_eq!(replay.result.expect("original end deadline"), deadline);
    assert_eq!(bus.hash(), original_hash);
    let mut duplicate = event.clone();
    duplicate.identity = id(
        "event",
        &event.actor_identity.id,
        "same-native-end-another-envelope",
    );
    assert_eq!(
        bus.relay
            .record_displaced_native_end(&duplicate, &evidence, &policy)
            .expect("same end new event")
            .result
            .expect("original end disposition"),
        deadline
    );
    assert_eq!(bus.outbox_count(), original_outboxes);
    let mut wrong = evidence.clone();
    wrong.native.as_mut().expect("native proof").ended =
        Some(id("native_end", "native-owner", "different-end"));
    duplicate.identity.id = "changed-end-must-not-restart-wait".into();
    rejection(
        bus.relay
            .record_displaced_native_end(&duplicate, &wrong, &policy)
            .expect("changed end refusal"),
        RejectionCode::IdentityConflict,
    );
    let (mut expiry, proof) = inputs(
        &mut bus.relay,
        &displaced,
        Kind::DisplacedDeadlineElapsed,
        Actor::Clock,
        "actual-T17-clock",
    );
    expiry.deadline = Some(deadline.identity.clone());
    let mut proof = proof;
    proof.native.as_mut().expect("current native end").ended = Some(end);
    bus.wait_until(deadline.ends_at_ms);
    let result = bus.apply(
        &displaced,
        &expiry,
        &proof,
        &policy,
        Status::Stale,
        &[
            F::HoldNewAttempts,
            F::RequestOpenCustodyRecovery,
            F::StartStaleAge,
        ],
        &[O::RegistrationExpired],
    );
    assert_eq!(result.next.binding.native, old.binding.native);
    assert_eq!(bus.state(&candidate.binding.identity), candidate);
}

fn stale(bus: &mut Bus, label: &str) -> State {
    let mut policy = policy();
    policy.heartbeat = Some(duration("short-heartbeat", 500));
    policy.stale = Some(duration("short-stale", 250));
    let live = enroll(bus, label, true, &policy);
    let lease = live.binding.lease.clone().expect("real P15 producer");
    bus.wait_until(lease.ends_at_ms);
    let (mut event, evidence) = inputs(
        &mut bus.relay,
        &live,
        Kind::RegistrationDeadlineElapsed,
        Actor::Clock,
        &format!("{label}-actual-P15-expiry"),
    );
    event.deadline = Some(lease.identity);
    let stale = bus
        .apply(
            &live,
            &event,
            &evidence,
            &policy,
            Status::Stale,
            &[
                F::HoldNewAttempts,
                F::RequestOpenCustodyRecovery,
                F::StartStaleAge,
            ],
            &[O::RegistrationExpired],
        )
        .next;
    let age = stale
        .deadlines()
        .find(|deadline| deadline.purpose == ClockPurpose::Stale && deadline.ended_by.is_none())
        .expect("actual T09 age producer");
    bus.wait_until(age.ends_at_ms);
    stale
}

fn queue_one(bus: &mut Bus, recipient: &AgentName) {
    let message = Message {
        from: "synthetic-sender".parse().expect("test sender"),
        to: relay_core::Target::Agent(recipient.clone()),
        text: "retained original".into(),
        sent_at_ms: bus.relay.relay_now_ms().expect("server time"),
        forwarded: false,
        assignment: None,
    };
    let encoded = serde_json::to_vec(&message).expect("shared message writer");
    let entry = relay_core::receipts::InboxEntry::try_from(encoded.as_slice())
        .expect("shared original row reader");
    bus.relay
        .requeue_front(recipient, &[entry])
        .expect("public retained-original queue producer");
}

#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4")]
fn redis_actual_queued_and_inflight_originals_block_prune_without_changing_original_rows() {
    let mut bus = Bus::connect("queued-inflight-custody");
    let state = stale(&mut bus, "retained-native");
    queue_one(&mut bus, &state.binding.queue);
    let inbox = bus.key(&format!("inbox:{}", state.binding.queue));
    let inflight = bus.key(&format!("inflight:{}", state.binding.queue));
    let originals: Vec<Vec<u8>> = bus
        .raw
        .lrange(&inbox, 0, -1)
        .expect("actual original queue bytes");
    assert_eq!(originals.len(), 1);
    let (event, evidence) = inputs(
        &mut bus.relay,
        &state,
        Kind::PruneRequested,
        Actor::Retention,
        "prune-with-actual-queue",
    );
    let refusal = bus.apply(
        &state,
        &event,
        &evidence,
        &policy(),
        Status::Stale,
        &[F::RefuseCustody],
        &[],
    );
    assert_eq!(refusal.next.binding, state.binding);
    let retained: Vec<Vec<u8>> = bus
        .raw
        .lrange(&inbox, 0, -1)
        .expect("original queue readback");
    assert_eq!(retained, originals);
    let claimed = bus
        .relay
        .pop_inbox_budget(
            &state.binding.queue,
            NonZeroUsize::new(1).expect("one"),
            64 * 1024,
            Claim::new(Popper::Watcher),
        )
        .expect("public actual inflight producer");
    assert!(claimed.batch.is_some());
    assert_eq!(claimed.messages.len(), 1);
    let claims: Vec<Vec<u8>> = bus
        .raw
        .lrange(&inflight, 0, -1)
        .expect("actual inflight rows and original deadlines");
    assert_eq!(claims.len(), 1);
    let state = bus.state(&state.binding.identity);
    let (event, evidence) = inputs(
        &mut bus.relay,
        &state,
        Kind::PruneRequested,
        Actor::Retention,
        "prune-with-actual-inflight",
    );
    bus.apply(
        &state,
        &event,
        &evidence,
        &policy(),
        Status::Stale,
        &[F::RefuseCustody],
        &[],
    );
    let retained: Vec<Vec<u8>> = bus
        .raw
        .lrange(&inflight, 0, -1)
        .expect("inflight deadline preserved byte for byte");
    assert_eq!(retained, claims);
    assert_eq!(bus.state(&state.binding.identity).binding, state.binding);
}

#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4")]
fn redis_external_fleet_native_and_wake_custody_records_block_prune() {
    for custody in ["fleet", "native", "wake", "managed"] {
        let mut bus = Bus::connect(custody);
        let state = stale(&mut bus, "custody-native");
        let mut actual_key = None;
        match custody {
            "fleet" => {
                // A retained, unreadable external Fleet row must still hold custody.
                let key = bus.key(&format!("codex-fleet:{}", state.binding.queue));
                let claim = relay_core::delivery::DeliveryClaim {
                    original_id: "retained-original".into(),
                    attempt_id: "original-attempt".into(),
                };
                let _: usize = bus
                    .raw
                    .hset(
                        &key,
                        "retained-external-claim",
                        serde_json::to_string(&claim).expect("shared claim fixture"),
                    )
                    .expect("retained Fleet custody row");
                actual_key = Some(key);
            }
            "native" => {
                let key = bus.key("native-operations");
                let message = Message {
                    from: "synthetic-sender".parse().expect("sender"),
                    to: relay_core::Target::Agent(state.binding.queue.clone()),
                    text: "exclusive original with uncertain native outcome".into(),
                    sent_at_ms: bus.relay.relay_now_ms().expect("server source time"),
                    forwarded: false,
                    assignment: None,
                };
                let original = relay_core::native_operation::NativeOriginal {
                    row: serde_json::to_vec(&message).expect("shared original writer"),
                    message,
                    original_id: "native-original-id".into(),
                    receipt_attempt: "native-original-attempt".into(),
                    sender_queue: None,
                };
                let operation = relay_core::native_operation::NativeOperation {
                    schema: 1,
                    lead: state.binding.queue.clone(),
                    batch: 1,
                    attempt_id: 1,
                    recipient: relay_core::OpenShellRecipient {
                        gateway: "synthetic-gateway".into(),
                        workspace: "synthetic-workspace".into(),
                        sandbox_name: "synthetic-sandbox".into(),
                        sandbox_id: "synthetic-incarnation".into(),
                        thread_id: state.binding.native.subject.id.clone(),
                        lane: address().to_string(),
                    },
                    originals: vec![original],
                    prepared_at_ms: bus.relay.relay_now_ms().expect("actual source clock"),
                    managed: None,
                    outcome: relay_core::native_operation::NativeOutcome::Ambiguous,
                    recipient_unavailable: None,
                    receipts_committed: false,
                    settled: false,
                };
                let _: usize = bus
                    .raw
                    .hset(
                        &key,
                        operation.key(),
                        serde_json::to_string(&operation).expect("shared native operation fixture"),
                    )
                    .expect("retained native original outcome");
                actual_key = Some(key);
            }
            "wake" => {
                let key = bus.key(&format!(
                    "codex-wake:{}",
                    address().to_string().to_lowercase()
                ));
                let _: () = bus
                    .raw
                    .set(&key, "unreadable-retained-original-wake")
                    .expect("unreadable wake is retained custody, never empty");
                actual_key = Some(key);
            }
            "managed" => {}
            _ => unreachable!(),
        }
        let (event, mut evidence) = inputs(
            &mut bus.relay,
            &state,
            Kind::PruneRequested,
            Actor::Retention,
            &format!("prune-with-{custody}"),
        );
        if custody == "managed" {
            evidence
                .custody
                .as_mut()
                .expect("qualified complete M22 readback")
                .managed = 1;
        }
        let before: Option<Vec<u8>> = actual_key.as_ref().map(|key| {
            redis::cmd("DUMP")
                .arg(key)
                .query(&mut bus.raw)
                .expect("exact original external row snapshot")
        });
        bus.apply(
            &state,
            &event,
            &evidence,
            &policy(),
            Status::Stale,
            &[F::RefuseCustody],
            &[],
        );
        if let Some(key) = actual_key {
            let after: Vec<u8> = redis::cmd("DUMP")
                .arg(key)
                .query(&mut bus.raw)
                .expect("external custody retained");
            assert_eq!(Some(after), before);
        }
        assert_eq!(bus.state(&state.binding.identity).binding, state.binding);
    }
}

#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4")]
fn redis_retirement_finalizes_produced_revocation_and_keeps_late_candidate_fenced() {
    let mut bus = Bus::connect("retirement-finality");
    let policy = policy();
    let old = enroll(&mut bus, "old", true, &policy);
    let candidate = enroll(&mut bus, "candidate", false, &policy);
    let held = observe(&mut bus, &old, &candidate, false, &policy);
    let intent = held.replacement.clone().expect("actual held intent");
    let (cancel, mut evidence) = inputs(
        &mut bus.relay,
        &held,
        Kind::ReplacementCancelled,
        Actor::Operator,
        "retirement-token-revocation",
    );
    evidence.replacement_cancellation = Some(ReplacementCancellationEvidence {
        reference: reference(&held, "operator-owner", "retirement-cancel-decision"),
        intent: intent.request.identity,
        token: intent.token.clone(),
    });
    let cancelled = bus
        .apply(
            &held,
            &cancel,
            &evidence,
            &policy,
            Status::Unverified,
            &[F::CancelReplacementAdmission],
            &[],
        )
        .next;
    bus.restart();
    let cancelled = bus.state(&cancelled.binding.identity);
    let (retire, evidence) = inputs(
        &mut bus.relay,
        &cancelled,
        Kind::RegistrationRetired,
        Actor::Watcher,
        "actual-retirement-finality",
    );
    let retired = bus.apply(
        &cancelled,
        &retire,
        &evidence,
        &policy,
        Status::Retired,
        &[
            F::FenceGeneration,
            F::FinalizeReplacementAdmission,
            F::CancelRegistrationDeadlines,
            F::RequestRetiredCustody,
        ],
        &[O::RegistrationRetired],
    );
    assert_eq!(
        retired
            .next
            .replacement
            .as_ref()
            .expect("committed finality")
            .phase,
        ReplacementPhase::Finalized
    );
    assert_eq!(
        retired
            .next
            .replacement
            .as_ref()
            .expect("original capability")
            .token,
        intent.token
    );
    assert_eq!(retired.next.fence, held.fence);
    let index = bus.index();
    assert!(index["hold"].is_null());
    assert!(
        index["live"]
            .as_array()
            .expect("no retired Live holder")
            .is_empty()
    );
    assert_eq!(
        index["revoked"]
            .as_array()
            .expect("retained tombstone")
            .len(),
        1
    );
    let (late, proof) = inputs(
        &mut bus.relay,
        &candidate,
        Kind::RegistrationRenewed,
        Actor::Watcher,
        "late-generation-after-retirement-release",
    );
    rejection(
        bus.relay
            .apply_registration(&late, &proof, &policy)
            .expect("revocation checked after finality release"),
        RejectionCode::Blocked,
    );
    let before = bus.hash();
    let replay = bus
        .relay
        .apply_registration(&retire, &evidence, &policy)
        .expect("lost finality response");
    assert!(replay.replay);
    assert_eq!(replay.result.expect("original retirement result"), retired);
    assert_eq!(bus.hash(), before);
}

#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4")]
fn redis_actual_stale_age_empty_custody_and_no_related_admission_commit_one_prune() {
    let mut bus = Bus::connect("final-prune");
    let state = stale(&mut bus, "prunable-native");
    let (event, evidence) = inputs(
        &mut bus.relay,
        &state,
        Kind::PruneRequested,
        Actor::Retention,
        "actual-empty-final-prune",
    );
    let pruned = bus.apply(
        &state,
        &event,
        &evidence,
        &policy(),
        Status::Pruned,
        &[F::RemoveBinding],
        &[O::RegistrationPruned],
    );
    assert_eq!(pruned.next.binding.queue, state.binding.queue);
    assert_eq!(pruned.next.binding.native, state.binding.native);
    let index = bus.index();
    assert!(index["hold"].is_null());
    assert!(index["live"].as_array().expect("pruned index").is_empty());
    let before = bus.hash();
    bus.restart();
    let replay = bus
        .relay
        .apply_registration(&event, &evidence, &policy())
        .expect("original prune readback");
    assert!(replay.replay);
    assert_eq!(replay.result.expect("original prune result"), pruned);
    assert_eq!(bus.hash(), before);
}

#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4")]
fn redis_successful_commit_with_lost_reply_recovers_one_original_deadline_and_outbox() {
    let mut bus = Bus::connect("actual-lost-commit-reply");
    let initial = seed("lost-reply-native");
    let policy = policy();
    let (event, evidence) = inputs(
        &mut bus.relay,
        &initial,
        Kind::RegistrationRequested,
        Actor::NativeHook,
        "lost-reply-original-E112",
    );
    let (mut guarded, fault) = machine_fault::intercept(
        &bus.url,
        &bus.prefix,
        machine_fault::Fault::DropSuccessfulReply,
    );
    let result = guarded.apply_registration(&event, &evidence, &policy);
    match result {
        Err(Error::MachineOutcomeUnknown {
            event: uncertain, ..
        }) => assert_eq!(uncertain, event.identity),
        _ => panic!("a real successful COMMIT reply loss must surface MachineOutcomeUnknown"),
    }
    drop(guarded);
    let report = fault.finish();
    assert_eq!(report.commits, 1);
    assert_eq!(report.reply, 1);
    assert!(report.dropped);

    bus.restart();
    let stored = bus.state(&event.subject);
    assert_eq!(stored.binding.status, Status::Pending);
    assert_eq!(stored.binding.revision, 1);
    assert_eq!(stored.deadlines().count(), 1);
    let original_deadline = stored
        .clocks
        .verification
        .as_ref()
        .expect("current original P17")
        .clone();
    assert_eq!(original_deadline.purpose, ClockPurpose::Verification);
    assert_eq!(original_deadline.start_event, event.identity);
    assert_eq!(original_deadline.start_revision, stored.binding.revision);
    assert!(original_deadline.ended_by.is_none());
    assert!(original_deadline.started.now_ms > 0);
    assert_eq!(
        original_deadline
            .ends_at_ms
            .checked_sub(original_deadline.started.now_ms),
        Some(60_000)
    );
    let original_business = bus
        .admission(&stored)
        .expect("canonical original business admission committed with lost reply");
    assert_eq!(*original_business.original_event, event);
    let index = bus.index();
    assert!(
        index["live"]
            .as_array()
            .expect("Pending has no Live index holder")
            .is_empty()
    );
    assert!(index["hold"].is_null());
    assert_eq!(
        bus.outbox_count(),
        2,
        "only persist-request and original P17 effect exist"
    );
    let before = bus.hash();
    let recovered = bus
        .relay
        .apply_registration(&event, &evidence, &policy)
        .expect("new client reads exact original decision");
    assert!(recovered.replay);
    let recovered = recovered
        .result
        .expect("original successful Pending admission");
    assert_eq!(recovered.next, stored);
    assert_eq!(
        recovered
            .effects
            .iter()
            .map(|effect| effect.kind)
            .collect::<Vec<_>>(),
        [F::PersistRequest, F::StartVerificationDeadline]
    );
    assert!(recovered.emissions.is_empty());
    assert_eq!(
        recovered.disposition,
        original_business
            .disposition
            .expect("original accepted disposition")
    );
    assert_eq!(
        bus.hash(),
        before,
        "exact retry performs no second state, index, disposition or outbox write"
    );
    assert_eq!(
        bus.state(&event.subject)
            .deadlines()
            .cloned()
            .collect::<Vec<_>>(),
        vec![original_deadline]
    );
    for effect in &recovered.effects {
        let original = bus
            .relay
            .machine_outbox(&effect.identity)
            .expect("original outbox read")
            .expect("original effect remained committed");
        assert_eq!(original.causation, event.identity);
        assert_eq!(original.subject, event.subject);
        assert_eq!(
            original.output,
            Output::RegistrationEffect(Box::new(effect.clone()))
        );
        assert!(
            original.acknowledgement.is_some(),
            "internal effect receipt committed before lost reply"
        );
    }
    assert_eq!(bus.outbox_count(), 2);
}

#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4")]
fn redis_custody_arriving_after_reads_invalidates_the_exact_prune_commit_atomically() {
    let mut bus = Bus::connect("actual-external-cas-race");
    let state = stale(&mut bus, "custody-race-native");
    let (event, evidence) = inputs(
        &mut bus.relay,
        &state,
        Kind::PruneRequested,
        Actor::Retention,
        "prune-racing-real-new-original",
    );
    let policy = policy();
    let original_hash = bus.hash();
    let original_index = bus.index();
    let original_outbox = bus.outbox_count();
    let inbox = bus.key(&format!("inbox:{}", state.binding.queue));
    let initial_rows: Vec<Vec<u8>> = bus
        .raw
        .lrange(&inbox, 0, -1)
        .expect("actual empty queue before snapshot");
    assert!(initial_rows.is_empty());
    let (mut guarded, fault) = machine_fault::intercept(
        &bus.url,
        &bus.prefix,
        machine_fault::Fault::PauseBeforeForward,
    );
    let attempt = event.clone();
    let proof = evidence.clone();
    let policy = policy.clone();
    let (result, injected_rows) = std::thread::scope(|scope| {
        let pending = scope.spawn(move || {
            let result = guarded.apply_registration(&attempt, &proof, &policy);
            drop(guarded);
            result
        });
        fault.wait_paused();
        assert_eq!(
            bus.hash(),
            original_hash,
            "read snapshot has not written any original disposition or effect"
        );
        assert_eq!(bus.state(&state.binding.identity), state);
        // This direct client uses the public retained-original producer after
        // the guarded adapter's DUMP/read set, before its one COMMIT EVAL.
        queue_one(&mut bus, &state.binding.queue);
        let rows: Vec<Vec<u8>> = bus
            .raw
            .lrange(&inbox, 0, -1)
            .expect("actual concurrent queue write");
        assert_eq!(rows.len(), 1);
        fault.release();
        (pending.join().expect("bounded protected CAS worker"), rows)
    });
    let report = fault.finish();
    assert_eq!(report.commits, 1);
    assert_eq!(report.reply, 0);
    assert!(!report.dropped);
    assert!(
        matches!(result, Err(Error::Machine(ref rejection)) if rejection.code == RejectionCode::StaleRevision),
        "Redis's actual external DUMP comparison must refuse the stale protected plan"
    );
    assert_eq!(
        bus.hash(),
        original_hash,
        "failed COMMIT writes no registration, intent, index, original disposition or outbox field"
    );
    assert_eq!(bus.index(), original_index);
    assert_eq!(bus.outbox_count(), original_outbox);
    assert_eq!(bus.state(&state.binding.identity), state);
    let retained: Vec<Vec<u8>> = bus
        .raw
        .lrange(&inbox, 0, -1)
        .expect("concurrent original remains accountable");
    assert_eq!(retained, injected_rows);
}
#[test]
#[trace("FR-1576-AC-2", "FR-1576-AC-4")]
fn redis_replacement_business_retry_preserves_the_original_unknown_and_rejects_changed_payload() {
    let mut bus = Bus::connect("replacement-original-unknown");
    let policy = policy();
    let old = enroll(&mut bus, "old", true, &policy);
    let candidate = enroll(&mut bus, "candidate", false, &policy);
    let (mut event, mut evidence) = inputs(
        &mut bus.relay,
        &old,
        Kind::ReplacementObserved,
        Actor::Watcher,
        "original-unqualified-replacement",
    );
    let request = ReplacementRequest {
        identity: id("replacement", "relay-owner", "one-original-unknown"),
        cause: id(
            "native_observation",
            "native-owner",
            "one-original-owner-observation",
        ),
        old: old.binding.clone(),
        successor: candidate.binding.clone(),
    };
    event.replacement = Some(request.clone());
    evidence.replacement_observation = None;
    let index = bus.index();
    let outbox = bus.outbox_count();
    let first = bus
        .relay
        .apply_registration(&event, &evidence, &policy)
        .expect("original unknown is durably diagnosed");
    let original = first.result.expect_err("native qualification is missing");
    assert_eq!(original.code, RejectionCode::EvidenceUnknown);
    let (_, qualified) = inputs(
        &mut bus.relay,
        &candidate,
        Kind::RegistrationVerified,
        Actor::Watcher,
        "later-independent-candidate-read",
    );
    evidence.replacement_observation = Some(ReplacementObservationEvidence {
        reference: reference(&old, "relay-owner", "later-native-and-topology-read"),
        request,
        native: qualified.native.expect("actual qualified native fixture"),
        topology: qualified
            .topology
            .expect("actual qualified topology fixture"),
    });
    event.identity.id = "same-business-new-transport-ID".into();
    let retry = bus
        .relay
        .apply_registration(&event, &evidence, &policy)
        .expect("ordinary business retry reads its original unknown");
    assert!(retry.replay);
    assert_eq!(
        retry
            .result
            .expect_err("new evidence does not rewrite the original disposition"),
        original
    );
    assert_eq!(bus.state(&old.binding.identity), old);
    assert_eq!(bus.state(&candidate.binding.identity), candidate);
    assert_eq!(bus.index(), index);
    assert_eq!(bus.outbox_count(), outbox);
    event.identity.id = "changed-payload-same-business".into();
    event
        .replacement
        .as_mut()
        .expect("immutable payload")
        .cause
        .id = "changed-cause".into();
    let error = bus
        .relay
        .apply_registration(&event, &evidence, &policy)
        .expect_err("changed original payload conflicts");
    assert!(
        matches!(error, Error::Machine(refusal) if refusal.code == RejectionCode::IdentityConflict)
    );
    assert_eq!(bus.state(&old.binding.identity), old);
    assert_eq!(bus.index(), index);
    assert_eq!(bus.outbox_count(), outbox);
}
