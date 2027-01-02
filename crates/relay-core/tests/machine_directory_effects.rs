// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Qualified owner-port/Redis component contracts, not actual M26 provider proof.
//! Requires explicit disposable IX_RELAY_TEST_URL; no fallback service or skip.
#![expect(
    clippy::expect_used,
    reason = "component assertions must fail the test"
)]

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use ix_trace_rs::trace;
use redis::Commands;
use relay_core::{
    AgentName, Claim, DirectoryRead, Error, IdentityCommit, MachineName, Message, Place, Popper,
    Registration, Relay, SessionId, Target,
    config::MachinePolicies,
    directory::{self, EffectKind as D},
    directory_observation::{
        DirectoryObservation, DirectoryObservationOwner, DomainReadback, LocalWatcherBinding,
        ObservationAttempt, ObservationRequest, ObservationResult, SourceAssociation, SourceDomain,
    },
    machine::{
        Actor, AuthorityEvidence, Committed, DurationPolicy, EvidenceGap, EvidenceRef,
        GenerationRef, IdentityRef, OutboxRecord, Output, RegistrationStatus as Status,
        RejectionCode, SPEC_REVISION,
    },
    native_start::{
        RegistrationAdmission, RegistrationObservation, RegistrationObservationKind as Purpose,
        RegistrationOwnerPort,
    },
    registration::{
        BusinessRequest, Coverage, EffectKind as F, EmissionKind as O, Event, Evidence,
        HeartbeatEvidence, Holder, HomeEvidence, Kind, NativeEvidence, Policy, RoleOwner,
        StartEvidence, State, TopologyEvidence,
    },
};
use uuid::Uuid;

// Reuse the existing namespace-bound, one-shot actual COMMIT fault seam.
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
fn duration(name: &str) -> DurationPolicy {
    DurationPolicy {
        identity: id("duration", "policy-owner", name),
        approval: id("approval", "policy-owner", name),
        model_revision: SPEC_REVISION.into(),
        duration_ms: 60_000,
    }
}
fn policies() -> MachinePolicies {
    MachinePolicies {
        registration: Some(Policy {
            model_revision: SPEC_REVISION.into(),
            scope: id("scope", "relay-owner", "directory-effects"),
            roles: [
                Actor::NativeHook,
                Actor::Watcher,
                Actor::NativeOwner,
                Actor::Clock,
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
            clock_domain: Some("synthetic-directory-clock".into()),
            policy_owner: Some(owner("policy-owner")),
            verification: Some(duration("P17")),
            relink: Some(duration("P17-relink")),
            heartbeat: Some(duration("P15")),
            stale: Some(duration("P16")),
            displaced: Some(duration("displaced")),
        }),
        directory: Some(directory::Policy {
            model_revision: Some(SPEC_REVISION.into()),
            watcher: Some(owner("directory-watcher")),
            resolver: Some(owner("directory-resolver")),
            clock: Some(owner("redis-clock")),
            clock_domain: Some("synthetic-directory-clock".into()),
            registration_authority: Some(owner("relay-owner")),
            topology_owner: Some(owner("topology-owner")),
            policy_owner: Some(owner("policy-owner")),
            publication_lease: Some(duration("P13")),
            refresh: Some(duration("P14")),
        }),
    }
}

#[derive(Clone)]
struct NativeRecord {
    metadata: Registration,
    subject: IdentityRef,
    native: GenerationRef,
    request: BusinessRequest,
    process: IdentityRef,
    thread: IdentityRef,
}
impl NativeRecord {
    fn new(now: i64, tab: &str) -> Self {
        let host: MachineName = "directory-fixture".parse().expect("fake host");
        let session: SessionId = Uuid::new_v4().to_string().parse().expect("native session");
        let pane: relay_core::PaneId = "w1:p1".parse().expect("pane");
        let metadata = Registration {
            name: AgentName::for_session(&host, &session),
            machine: host,
            kind: "codex".into(),
            session_id: Some(session.clone()),
            cwd: None,
            codex_home: Some("/synthetic/home".into()),
            herdr_pane: Some(pane.clone()),
            place: Some(Place {
                workspace: "effects".into(),
                tab: tab.into(),
                herdr_ids: Some(relay_core::HerdrPlaceIds {
                    workspace: "w1".parse().expect("workspace"),
                    tab: "w1:t1".parse().expect("tab"),
                    pane,
                    session_id: session.clone(),
                    verified_at_ms: now,
                }),
            }),
            last_seen_ms: now,
        };
        let native = GenerationRef {
            subject: id("native_session", "native-owner", session.as_str()),
            generation: id(
                "native_generation",
                "native-owner",
                &Uuid::new_v4().to_string(),
            ),
        };
        Self {
            subject: id("registration", "relay-owner", &Uuid::new_v4().to_string()),
            request: BusinessRequest {
                original: id(
                    "original_request",
                    "native-owner",
                    &Uuid::new_v4().to_string(),
                ),
                scope: policies().registration.expect("fixture policy").scope,
                address: metadata.full_address().expect("exact observed address"),
                native: native.clone(),
                declared_home: "/synthetic/home".into(),
                correlation: id("native_start", "native-owner", &Uuid::new_v4().to_string()),
                topology: id("topology", "topology-owner", &Uuid::new_v4().to_string()),
            },
            metadata,
            native,
            process: id("process", "native-owner", &Uuid::new_v4().to_string()),
            thread: id("thread", "native-owner", &Uuid::new_v4().to_string()),
        }
    }
}
#[derive(Default)]
struct FixtureOwner(Mutex<BTreeMap<String, NativeRecord>>);
impl FixtureOwner {
    fn add(&self, record: &NativeRecord) {
        self.0
            .lock()
            .expect("independent native records")
            .insert(record.native.subject.id.clone(), record.clone());
    }
}
impl RegistrationOwnerPort for FixtureOwner {
    fn qualify(
        &self,
        observation: &RegistrationObservation,
        current: Option<&State>,
    ) -> Result<RegistrationAdmission, EvidenceGap> {
        let records = self.0.lock().expect("independent native records");
        let record = observation
            .registration
            .session_id
            .as_ref()
            .and_then(|session| records.get(session.as_str()))
            .filter(|record| record.metadata == observation.registration)
            .ok_or_else(|| EvidenceGap {
                cause: "native_metadata_not_qualified".into(),
                owner: "synthetic native owner".into(),
                subject: None,
            })?;
        let revision = current.map_or(0, |state| state.binding.revision);
        if current.is_some_and(|state| {
            state.binding.identity != record.subject || state.binding.native != record.native
        }) {
            return Err(EvidenceGap {
                cause: "native_generation_changed".into(),
                owner: "synthetic native owner".into(),
                subject: Some(record.subject.clone()),
            });
        }
        let (kind, actor) = match (
            observation.purpose,
            current.map(|state| state.binding.status),
        ) {
            (Purpose::NativeStart, None) => (Kind::RegistrationRequested, Actor::NativeHook),
            (Purpose::Topology, Some(Status::Pending)) => {
                (Kind::RegistrationVerified, Actor::Watcher)
            }
            (Purpose::NativeStart, Some(Status::Verified)) => {
                (Kind::NativeSessionStarted, Actor::NativeOwner)
            }
            _ => {
                return Err(EvidenceGap {
                    cause: "unsupported_independent_observation".into(),
                    owner: "synthetic native owner".into(),
                    subject: Some(record.subject.clone()),
                });
            }
        };
        let reference = |issuer: &str| EvidenceRef {
            identity: id("evidence", issuer, &observation.identity.id),
            subject: record.subject.clone(),
            revision,
            generation: Some(record.native.clone()),
        };
        let actor_identity = id(
            "actor",
            "synthetic-authentication",
            &observation.identity.issuer,
        );
        let event = Event {
            identity: observation.identity.clone(),
            subject: record.subject.clone(),
            expected_revision: revision,
            model_revision: SPEC_REVISION.into(),
            kind,
            actor,
            actor_identity: actor_identity.clone(),
            native: record.native.clone(),
            request: (kind == Kind::RegistrationRequested).then(|| record.request.clone()),
            deadline: None,
            resolution: None,
            replacement: None,
        };
        let evidence = Evidence {
            pane: relay_core::registration::pane_projection(&record.metadata)
                .expect("independent complete topology record")
                .map(
                    |current_pane| relay_core::registration::PaneLocationEvidence {
                        reference: reference("topology-owner"),
                        native: record.native.clone(),
                        process: record.process.clone(),
                        thread: record.thread.clone(),
                        previous: current.and_then(|state| state.pane.clone()),
                        current: current_pane,
                    },
                ),
            authority: Some(AuthorityEvidence {
                reference: reference(&format!("{actor:?}-authority")),
                actor: actor_identity,
                role: actor,
                scope: record.request.scope.clone(),
            }),
            native: Some(NativeEvidence {
                reference: reference("native-owner"),
                current: record.native.clone(),
                superseded: Vec::new(),
                process: record.process.clone(),
                thread: record.thread.clone(),
                ended: None,
            }),
            start: (kind == Kind::RegistrationRequested).then(|| StartEvidence {
                reference: reference("start-owner"),
                request: record.request.clone(),
                process: record.process.clone(),
                thread: record.thread.clone(),
            }),
            topology: (kind == Kind::RegistrationVerified).then(|| TopologyEvidence {
                reference: reference("topology-owner"),
                coverage: Coverage::Complete,
                holders: vec![Holder {
                    native: record.native.clone(),
                    process: record.process.clone(),
                    thread: record.thread.clone(),
                    address: record.request.address.clone(),
                }],
            }),
            home: (kind == Kind::RegistrationVerified).then(|| HomeEvidence {
                reference: reference("home-owner"),
                qualification: id("qualification", "policy-owner", "synthetic-home"),
                process: record.process.clone(),
                thread: record.thread.clone(),
                declared: record.request.declared_home.clone(),
                canonical: record.request.declared_home.clone(),
            }),
            heartbeat: (kind == Kind::NativeSessionStarted).then(|| HeartbeatEvidence {
                reference: reference("NativeOwner-authority"),
                event: event.identity.clone(),
            }),
            ..Evidence::default()
        };
        Ok(RegistrationAdmission { event, evidence })
    }
}

struct FixtureDirectoryOwner {
    native: Arc<FixtureOwner>,
    frames: Mutex<BTreeMap<String, DirectoryObservation>>,
}
impl FixtureDirectoryOwner {
    fn capture(&self, attempt: &ObservationAttempt, failure: Option<EvidenceGap>) -> IdentityRef {
        let source = id(
            "source_frame",
            "topology-owner",
            &Uuid::new_v4().to_string(),
        );
        let reference = |issuer: &str, label: &str| EvidenceRef {
            identity: id("source_read", issuer, label),
            subject: attempt.subject.clone(),
            revision: attempt.generation,
            generation: None,
        };
        // The fixture owns this inventory before any candidate array is supplied.
        let associations = self
            .native
            .0
            .lock()
            .expect("independent source inventory")
            .values()
            .filter(|record| record.metadata.machine == attempt.local.host)
            .map(|record| SourceAssociation {
                domain: SourceDomain::Herdr,
                session: record
                    .metadata
                    .session_id
                    .clone()
                    .expect("genuine native session"),
                address: record.request.address.clone(),
                pane: relay_core::registration::pane_projection(&record.metadata)
                    .expect("independent actual source coordinates"),
            })
            .collect();
        let result = match failure {
            Some(gap) => ObservationResult::Failed { gap },
            None => ObservationResult::Complete {
                domains: vec![
                    DomainReadback {
                        domain: SourceDomain::Herdr,
                        reference: reference("topology-owner", &format!("{}/herdr", source.id)),
                    },
                    DomainReadback {
                        domain: SourceDomain::Native,
                        reference: reference("native-owner", &format!("{}/native", source.id)),
                    },
                ],
                associations,
            },
        };
        let observation = DirectoryObservation {
            request: ObservationRequest {
                attempt: attempt.clone(),
                source: source.clone(),
            },
            authority: AuthorityEvidence {
                reference: EvidenceRef {
                    identity: id("evidence", "directory-watcher", &source.id),
                    subject: attempt.subject.clone(),
                    revision: attempt.expected_revision,
                    generation: None,
                },
                actor: owner("directory-watcher"),
                role: Actor::Watcher,
                scope: attempt.subject.clone(),
            },
            reference: EvidenceRef {
                identity: source.clone(),
                subject: attempt.subject.clone(),
                revision: attempt.generation,
                generation: None,
            },
            result,
        };
        self.frames
            .lock()
            .expect("retained immutable source frames")
            .insert(source.id.clone(), observation);
        source
    }
}
impl DirectoryObservationOwner for FixtureDirectoryOwner {
    fn local_binding(&self) -> Result<LocalWatcherBinding, EvidenceGap> {
        Ok(LocalWatcherBinding {
            host: "directory-fixture".parse().expect("fixture physical host"),
            watcher: owner("directory-watcher"),
            topology_owner: owner("topology-owner"),
            source_instance: id("source_instance", "actual-component-source", "one-process"),
        })
    }
    fn qualify(&self, request: &ObservationRequest) -> Result<DirectoryObservation, EvidenceGap> {
        self.frames
            .lock()
            .expect("source frame readback")
            .get(&request.source.id)
            .filter(|frame| frame.request == *request)
            .cloned()
            .ok_or_else(|| EvidenceGap {
                cause: "source_frame_not_observed".into(),
                owner: "independent component source".into(),
                subject: Some(request.attempt.subject.clone()),
            })
    }
}

struct Bus {
    relay: Relay,
    raw: redis::Connection,
    url: String,
    prefix: String,
    owner: Arc<FixtureOwner>,
    directory_owner: Arc<FixtureDirectoryOwner>,
}
impl Bus {
    fn new(label: &str, configured: MachinePolicies) -> Self {
        let url = std::env::var("IX_RELAY_TEST_URL")
            .expect("explicit disposable IX_RELAY_TEST_URL required; no fallback or skip");
        let prefix = format!(
            "test:machine-adapters:directory-effects:{label}:{}:",
            Uuid::new_v4()
        );
        let raw = redis::Client::open(url.as_str())
            .expect("explicit test URL")
            .get_connection()
            .expect("test Redis available");
        let owner = Arc::new(FixtureOwner::default());
        let directory_owner = Arc::new(FixtureDirectoryOwner {
            native: owner.clone(),
            frames: Mutex::new(BTreeMap::new()),
        });
        let relay = Relay::connect(&url, Duration::from_secs(3))
            .expect("test Relay")
            .with_prefix(prefix.clone())
            .with_machine_policies(configured)
            .with_registration_owner(owner.clone())
            .with_directory_owner(directory_owner.clone());
        Self {
            relay,
            raw,
            url,
            prefix,
            owner,
            directory_owner,
        }
    }
    fn restart(&mut self, configured: MachinePolicies) {
        self.relay = Relay::connect(&self.url, Duration::from_secs(3))
            .expect("new adapter client")
            .with_prefix(self.prefix.clone())
            .with_machine_policies(configured)
            .with_registration_owner(self.owner.clone())
            .with_directory_owner(self.directory_owner.clone());
    }
    fn hash(&mut self) -> BTreeMap<String, String> {
        self.raw
            .hgetall(format!("{}machine-authority:v2", self.prefix))
            .expect("actual owning machine hash")
    }
    fn directory_receipts(&mut self) -> Vec<(directory::Event, Committed<directory::Transition>)> {
        self.hash()
            .iter()
            .filter(|(field, _)| field.starts_with("event/"))
            .filter_map(|(_, raw)| {
                let receipt = value(raw);
                let event =
                    serde_json::from_value::<directory::Event>(receipt["envelope"].clone()).ok()?;
                Some((
                    event,
                    serde_json::from_value(receipt["committed"].clone())
                        .expect("canonical directory disposition"),
                ))
            })
            .collect()
    }
    fn receipt(&mut self, event: &IdentityRef) -> String {
        self.raw
            .hget(
                format!("{}machine-authority:v2", self.prefix),
                format!("event/{}", serde_json::to_string(event).expect("event key")),
            )
            .expect("canonical original receipt")
    }
    fn outboxes(&mut self) -> Vec<OutboxRecord> {
        self.hash()
            .iter()
            .filter(|(field, _)| field.starts_with("outbox/"))
            .map(|(_, raw)| serde_json::from_value(value(raw)).expect("shared outbox codec"))
            .collect()
    }
    fn state(&mut self, record: &NativeRecord) -> State {
        self.relay
            .registration_state(&record.subject)
            .expect("owning registration read")
            .expect("committed registration")
    }
    fn publication(&mut self, record: &NativeRecord) -> Option<directory::Record> {
        self.relay
            .directory_state(&directory::publication_subject(
                &record.metadata.machine,
                &owner("directory-watcher"),
            ))
            .expect("owning M15 publication")
    }
    fn verified(&mut self, record: &NativeRecord) -> OutboxRecord {
        self.owner.add(record);
        self.relay
            .register(&record.metadata)
            .expect("normal genuine Pending producer");
        let pending = self.state(record);
        assert_eq!(pending.binding.status, Status::Pending);
        assert_eq!(pending.binding.revision, 1);
        assert_eq!(pending.deadlines().count(), 1);
        let original_verification = pending.clocks.verification.clone().expect("original P17");
        let mut observation =
            RegistrationObservation::without_generation(Purpose::Topology, &record.metadata);
        observation.admission = Some(
            self.owner
                .qualify(&observation, Some(&pending))
                .expect("independent native/topology/home records"),
        );
        let transition = self
            .relay
            .observe_native_registration(&observation)
            .expect("normal qualified topology entrypoint")
            .result
            .expect("actual verification");
        assert_eq!(transition.next.binding.status, Status::Verified);
        assert_eq!(transition.next.binding.revision, 2);
        assert_eq!(transition.next.binding.native, record.native);
        let mut ended_verification = original_verification;
        ended_verification.ended_by = Some(observation.identity);
        assert_eq!(transition.clock_changes, [ended_verification]);
        assert!(transition.next.clocks.verification.is_none());
        assert_eq!(
            transition
                .effects
                .iter()
                .map(|effect| effect.kind)
                .collect::<Vec<_>>(),
            [F::BindRegistration, F::CancelVerificationDeadline]
        );
        assert_eq!(transition.emissions.len(), 1);
        assert_eq!(transition.emissions[0].kind, O::RegistrationVerified);
        assert_eq!(self.state(record), transition.next);
        self.relay
            .machine_outbox(&transition.emissions[0].identity)
            .expect("committed actual source")
            .expect("catalogue source outbox")
    }
    fn live(&mut self, record: &NativeRecord) -> OutboxRecord {
        let verified = self.state(record);
        assert_eq!(verified.binding.status, Status::Verified);
        self.relay
            .commit_identity(&IdentityCommit {
                registration: Some(record.metadata.clone()),
                ..Default::default()
            })
            .expect("normal T05 producer");
        let live = self.state(record);
        assert_eq!(live.binding.status, Status::Live);
        assert_eq!(live.binding.revision, 3);
        assert_eq!(live.binding.native, record.native);
        assert_eq!(live.binding.queue, record.metadata.name);
        assert_eq!(live.admission, verified.admission);
        assert_eq!(live.clocks, verified.clocks);
        let original = self
            .relay
            .registration_revision_original(&live.binding.identity, live.binding.revision)
            .expect("canonical revision-original index")
            .expect("actual T05 original input");
        let event = &original.event;
        assert_eq!(event.kind, Kind::NativeSessionStarted);
        let records: Vec<_> = self
            .outboxes()
            .into_iter()
            .filter(|record| record.causation == event.identity)
            .collect();
        assert_eq!(records.len(), 3);
        for kind in [
            F::AdmitLive,
            F::RenewRegistrationLease,
            F::MarkPublicationDirty,
        ] {
            assert_eq!(records.iter().filter(|record| matches!(&record.output,
                Output::RegistrationEffect(effect) if effect.kind == kind && effect.binding == live.binding)).count(), 1);
        }
        let lease = live
            .binding
            .lease
            .as_ref()
            .expect("actual approved original P15");
        assert_eq!(lease.start_event, event.identity);
        assert_eq!(lease.policy, duration("P15"));
        let dirty: Vec<_> = self.outboxes().into_iter().filter(|record| matches!(&record.output,
            Output::RegistrationEffect(effect) if effect.kind == F::MarkPublicationDirty && effect.binding == live.binding)).collect();
        assert_eq!(dirty.len(), 1);
        assert!(dirty[0].acknowledgement.is_none());
        let hosts_field = format!(
            "registration-schedule-hosts/{}",
            serde_json::to_string(&dirty[0].identity).expect("effect identity")
        );
        let hosts: Vec<MachineName> = serde_json::from_value(value(
            self.hash()
                .get(&hosts_field)
                .expect("actual original scheduling host set"),
        ))
        .expect("shared host names");
        assert_eq!(
            hosts.as_slice(),
            std::slice::from_ref(&record.metadata.machine)
        );
        dirty[0].clone()
    }
    fn publish(
        &mut self,
        host: &MachineName,
        registrations: &[Registration],
    ) -> (ObservationAttempt, IdentityRef) {
        let attempt = self
            .relay
            .begin_directory_observation(host)
            .expect("genuine topology observation fence");
        let source = self.directory_owner.capture(&attempt, None);
        assert!(
            self.relay
                .publish_directory(&attempt, &source, registrations)
                .expect("independent complete source publication")
        );
        (attempt, source)
    }
    fn apply_acquired(
        &mut self,
        attempt: &ObservationAttempt,
        source: &IdentityRef,
        input: directory::Input,
    ) -> Committed<directory::Transition> {
        let frame = self
            .directory_owner
            .qualify(&ObservationRequest {
                attempt: attempt.clone(),
                source: source.clone(),
            })
            .expect("actual acquired source frame");
        let event = directory::Event {
            identity: attempt.event.clone(),
            actor: Actor::Watcher,
            actor_identity: attempt.local.watcher.clone(),
            subject: attempt.subject.clone(),
            expected_revision: attempt.expected_revision,
            model_revision: SPEC_REVISION.into(),
            input,
        };
        let evidence = directory::Evidence {
            observation: Some(frame.clone()),
            refresh_failure: None,
            publication_owner: None,
            actor: Some(frame.authority),
            clock: None,
            observation_fence: None,
            registrations: directory::RegistrationCut::Unavailable {
                gap: EvidenceGap {
                    cause: "backend_must_read_current_M16".into(),
                    owner: "component fixture".into(),
                    subject: None,
                },
            },
            references: Vec::new(),
        };
        let policy = self
            .relay
            .directory_observation_policy()
            .expect("configured explicit fixture policy");
        self.relay
            .apply_directory(&event, &evidence, &policy)
            .expect("actual owner-qualified source CAS")
    }
    fn attempts(&mut self) -> Vec<(directory::Event, Committed<directory::Transition>)> {
        self.hash()
            .iter()
            .filter(|(field, _)| field.starts_with("event/"))
            .filter_map(|(_, raw)| {
                let receipt = value(raw);
                let event =
                    serde_json::from_value::<directory::Event>(receipt["envelope"].clone()).ok()?;
                if !matches!(event.input, directory::Input::RegistrationChanged { .. }) {
                    return None;
                }
                let committed = serde_json::from_value(receipt["committed"].clone())
                    .expect("shared actual committed result");
                Some((event, committed))
            })
            .collect()
    }
}
impl Drop for Bus {
    fn drop(&mut self) {
        let mut cursor = 0u64;
        loop {
            let (next, keys): (u64, Vec<String>) = redis::cmd("SCAN")
                .arg(cursor)
                .arg("MATCH")
                .arg(format!("{}*", self.prefix))
                .arg("COUNT")
                .arg(128)
                .query(&mut self.raw)
                .expect("own namespace cleanup scan");
            for key in keys {
                assert!(key.starts_with(&self.prefix));
                let _: usize = self.raw.del(key).expect("delete only own key");
            }
            cursor = next;
            if cursor == 0 {
                break;
            }
        }
    }
}
fn value(raw: &str) -> serde_json::Value {
    let stored: serde_json::Value = serde_json::from_str(raw).expect("stored schema");
    assert_eq!(stored["schema"], 3);
    assert_eq!(stored["model_revision"], SPEC_REVISION);
    stored["value"].clone()
}

fn queue_originals(bus: &mut Bus, record: &NativeRecord) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
    let message = Message {
        from: "synthetic-component-sender".parse().expect("sender"),
        to: Target::Agent(record.metadata.name.clone()),
        text: "retained original".into(),
        sent_at_ms: bus.relay.relay_now_ms().expect("Redis TIME"),
        forwarded: false,
        assignment: None,
    };
    let raw = serde_json::to_vec(&message).expect("shared message codec");
    let entry =
        relay_core::receipts::InboxEntry::try_from(raw.as_slice()).expect("shared original entry");
    bus.relay
        .requeue_front(&record.metadata.name, &[entry.clone(), entry])
        .expect("public original custody producer");
    assert_eq!(
        bus.relay
            .pop_inbox_budget(
                &record.metadata.name,
                std::num::NonZeroUsize::new(1).expect("one"),
                16 * 1024,
                Claim::new(Popper::Watcher)
            )
            .expect("public original in-flight producer")
            .messages
            .len(),
        1
    );
    originals(bus, record)
}
fn originals(bus: &mut Bus, record: &NativeRecord) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
    let queued = bus
        .raw
        .lrange(
            format!("{}inbox:{}", bus.prefix, record.metadata.name),
            0,
            -1,
        )
        .expect("actual queued originals");
    let inflight = bus
        .raw
        .lrange(
            format!("{}inflight:{}", bus.prefix, record.metadata.name),
            0,
            -1,
        )
        .expect("actual in-flight originals");
    (queued, inflight)
}
fn source_input(source: &OutboxRecord) -> directory::Input {
    let Output::RegistrationEvent(emission) = &source.output else {
        panic!("actual catalogue event required")
    };
    assert_eq!(emission.identity, source.identity);
    assert_eq!(emission.kind, O::RegistrationVerified);
    directory::Input::RegistrationChanged {
        change: directory::InputKind::RegistrationVerified,
        binding: emission.binding.clone(),
    }
}
fn dirty_effect(bus: &mut Bus, source: &OutboxRecord) -> OutboxRecord {
    let input = source_input(source);
    let attempts: Vec<_> = bus
        .attempts()
        .into_iter()
        .filter(|(event, _)| event.input == input && event.actor == Actor::Watcher)
        .collect();
    assert_eq!(attempts.len(), 1);
    let (event, committed) = &attempts[0];
    let receipt_field = format!(
        "event/{}",
        serde_json::to_string(&event.identity).expect("shared attempt identity")
    );
    let fields = bus.hash();
    assert_eq!(
        serde_json::from_value::<IdentityRef>(
            value(fields.get(&receipt_field).expect("actual source receipt"))["source"].clone()
        )
        .expect("actual committed source metadata"),
        source.identity
    );
    let transition = committed
        .result
        .as_ref()
        .expect("current committed catalogue source selects M15 dirty effect");
    assert_eq!(transition.effects.len(), 1);
    assert_eq!(transition.effects[0].kind, D::MarkPublicationDirty);
    assert_eq!(transition.effects[0].input, input);
    assert!(transition.emitted_events.is_empty());
    assert!(transition.next_state.dirty);
    let Output::RegistrationEvent(emission) = &source.output else {
        panic!("catalogue source")
    };
    assert!(transition.evidence.contains(&EvidenceRef {
        identity: source.identity.clone(),
        subject: emission.binding.identity.clone(),
        revision: emission.binding.revision,
        generation: Some(emission.binding.native.clone())
    }));
    let effects: Vec<_> = bus
        .outboxes()
        .into_iter()
        .filter(|record| record.causation == event.identity)
        .collect();
    assert_eq!(effects.len(), 1);
    assert!(
        matches!(&effects[0].output, Output::DirectoryEffect(effect) if effect.kind == D::MarkPublicationDirty && effect.input == input)
    );
    assert_eq!(effects[0].consumer, Some(owner("directory-watcher")));
    assert!(effects[0].acknowledgement.is_none());
    effects[0].clone()
}
fn assert_published_ack(
    bus: &mut Bus,
    record: &NativeRecord,
    dirty: &OutboxRecord,
) -> directory::Record {
    let publication = bus
        .publication(record)
        .expect("committed publication record");
    assert_eq!(publication.state, directory::State::Fresh);
    assert!(!publication.dirty);
    let snapshot = publication
        .publication
        .as_ref()
        .expect("actual complete publication");
    let directory::Coverage::Complete { host, proof } = &snapshot.coverage else {
        panic!("complete topology is the acknowledgement authority")
    };
    assert_eq!(host, &record.metadata.machine);
    assert_eq!(proof.identity.issuer, "topology-owner");
    let acknowledged = bus
        .relay
        .machine_outbox(&dirty.identity)
        .expect("original scheduling outbox readback")
        .expect("original retained");
    let mut expected = dirty.clone();
    expected.acknowledgement = Some(proof.clone());
    assert_eq!(
        acknowledged, expected,
        "only actual complete configured topology acknowledges the M16 effect"
    );
    let fields = bus.hash();
    let hosts_field = format!(
        "registration-schedule-hosts/{}",
        serde_json::to_string(&dirty.identity).expect("effect identity")
    );
    let remaining: Vec<MachineName> = serde_json::from_value(value(
        fields
            .get(&hosts_field)
            .expect("retained scheduling host original"),
    ))
    .expect("remaining hosts");
    assert!(remaining.is_empty());
    let host_ack = format!(
        "registration-schedule-ack/{}",
        serde_json::to_string(&(&record.metadata.machine, &dirty.identity))
            .expect("exact host/effect key")
    );
    assert_eq!(
        serde_json::from_value::<EvidenceRef>(value(
            fields
                .get(&host_ack)
                .expect("per-host configured topology receipt")
        ))
        .expect("shared topology proof"),
        *proof
    );
    let DirectoryRead::Unique(recipient) = bus
        .relay
        .directory_recipient(&record.request.address)
        .expect("actual M15 lookup")
    else {
        panic!("published actual current binding resolves uniquely")
    };
    assert_eq!(
        recipient.proof.binding.as_ref(),
        Some(&bus.state(record).binding)
    );
    assert!(
        bus.relay
            .directory_proof_times(&recipient)
            .expect("actual protected proof cut")
            .is_some()
    );
    publication
}

#[test]
#[trace("FR-1575-AC-1", "FR-1575-AC-2", "FR-1575-AC-4", "FR-1576-AC-4")]
fn catalogue_dirty_then_normal_live_publication_acknowledges_only_after_complete_topology() {
    let mut bus = Bus::new("catalogue-live", policies());
    let record = NativeRecord::new(bus.relay.relay_now_ms().expect("Redis TIME"), "lead");
    let source = bus.verified(&record);
    let verified = bus.state(&record);
    let mail = queue_originals(&mut bus, &record);
    assert_eq!(mail.0.len(), 1);
    assert_eq!(mail.1.len(), 1);
    bus.relay
        .maintain_directory(&record.metadata.machine)
        .expect("normal committed catalogue consumer");
    let marked = bus
        .publication(&record)
        .expect("dirty M15 publication subject");
    assert_eq!(marked.state, directory::State::Unknown);
    assert_eq!(marked.revision, 1);
    assert!(marked.publication.is_none() && marked.refresh.is_none() && marked.dirty);
    let directory_dirty = dirty_effect(&mut bus, &source);
    let fields = bus.hash();
    assert!(
        bus.relay
            .take_directory_refresh(&record.metadata.machine)
            .expect("dirty requests genuine observation")
    );
    assert!(
        bus.relay
            .take_directory_refresh(&record.metadata.machine)
            .expect("reading does not acknowledge work")
    );
    assert_eq!(bus.hash(), fields);
    assert_eq!(bus.state(&record), verified);
    bus.restart(policies());
    assert!(
        bus.relay
            .take_directory_refresh(&record.metadata.machine)
            .expect("dirty original survives restart")
    );
    let dirty = bus.live(&record);
    assert!(
        bus.relay
            .take_directory_refresh(&record.metadata.machine)
            .expect("T05 scheduling effect remains pending")
    );
    assert!(matches!(
        bus.relay
            .directory_recipient(&record.request.address)
            .expect("prepublication M15 result"),
        DirectoryRead::Unavailable
    ));
    let incomplete = bus
        .relay
        .begin_directory_observation(&record.metadata.machine)
        .expect("actual incomplete observation fence");
    let incomplete_source = bus.directory_owner.capture(&incomplete, None);
    assert!(
        matches!(bus.relay.publish_directory(&incomplete, &incomplete_source, &[]),
        Err(Error::Machine(ref refusal)) if refusal.code == RejectionCode::EvidenceUnknown)
    );
    assert_eq!(
        bus.relay
            .machine_outbox(&dirty.identity)
            .expect("unacknowledged source effect"),
        Some(dirty.clone())
    );
    assert_eq!(
        bus.relay
            .machine_outbox(&directory_dirty.identity)
            .expect("unacknowledged M15 dirty effect"),
        Some(directory_dirty.clone())
    );
    bus.publish(
        &record.metadata.machine,
        std::slice::from_ref(&record.metadata),
    );
    let fresh = assert_published_ack(&mut bus, &record, &dirty);
    let acknowledged = bus
        .relay
        .machine_outbox(&directory_dirty.identity)
        .expect("retained M15 effect")
        .expect("actual original");
    let mut expected = directory_dirty;
    expected.acknowledgement = Some(EvidenceRef {
        identity: fresh
            .publication
            .as_ref()
            .expect("publication")
            .deadline
            .start_event
            .clone(),
        subject: fresh.subject.clone(),
        revision: fresh.revision,
        generation: None,
    });
    assert_eq!(acknowledged, expected);
    assert_eq!(
        bus.relay
            .machine_outbox(&source.identity)
            .expect("immutable catalogue original"),
        Some(source)
    );
    assert_eq!(originals(&mut bus, &record), mail);
    let fields = bus.hash();
    bus.restart(policies());
    assert!(
        !bus.relay
            .take_directory_refresh(&record.metadata.machine)
            .expect("complete publication consumed scheduling work")
    );
    bus.relay
        .maintain_directory(&record.metadata.machine)
        .expect("idempotent source consumer restart");
    assert_eq!(bus.hash(), fields);
    assert_eq!(originals(&mut bus, &record), mail);
}

#[test]
#[trace("FR-1575-AC-1", "FR-1575-AC-2", "FR-1575-AC-4", "FR-1576-AC-4")]
fn superseded_catalogue_is_consumed_but_stale_publication_cannot_ack_new_live_work() {
    let mut bus = Bus::new("stale-source", policies());
    let first = NativeRecord::new(bus.relay.relay_now_ms().expect("Redis TIME"), "first");
    let source = bus.verified(&first);
    let dirty = bus.live(&first);
    let mail = queue_originals(&mut bus, &first);
    bus.relay
        .maintain_directory(&first.metadata.machine)
        .expect("known stale catalogue disposition consumed");
    let attempts = bus.attempts();
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].0.input, source_input(&source));
    assert_eq!(
        attempts[0]
            .1
            .result
            .as_ref()
            .expect_err("Verified source revision is superseded by actual Live")
            .code,
        RejectionCode::Blocked
    );
    assert!(
        bus.publication(&first).is_none(),
        "known false source cannot dirty a publication subject"
    );
    assert!(
        bus.relay
            .take_directory_refresh(&first.metadata.machine)
            .expect("actual T05 dirty effect forces observation despite stale catalogue")
    );
    let before = bus.hash();
    bus.relay
        .maintain_directory(&first.metadata.machine)
        .expect("consumed source does not generate another disposition");
    assert_eq!(bus.hash(), before);
    let (attempt, source_frame) = bus.publish(
        &first.metadata.machine,
        std::slice::from_ref(&first.metadata),
    );
    assert_published_ack(&mut bus, &first, &dirty);
    let second = NativeRecord::new(bus.relay.relay_now_ms().expect("Redis TIME"), "second");
    let second_source = bus.verified(&second);
    let second_dirty = bus.live(&second);
    bus.relay
        .maintain_directory(&first.metadata.machine)
        .expect("second stale catalogue consumed independently");
    let attempts = bus.attempts();
    assert_eq!(attempts.len(), 2);
    let second_attempt = attempts
        .iter()
        .find(|(event, _)| event.input == source_input(&second_source))
        .expect("actual second source disposition");
    assert_eq!(
        second_attempt
            .1
            .result
            .as_ref()
            .expect_err("new generation's exact source revision was superseded")
            .code,
        RejectionCode::Blocked
    );
    assert!(
        bus.relay
            .take_directory_refresh(&first.metadata.machine)
            .expect("new actual source effect remains unacknowledged")
    );
    let fresh_before = bus
        .publication(&first)
        .expect("retained previous publication");
    assert!(
        bus.relay
            .publish_directory(
                &attempt,
                &source_frame,
                std::slice::from_ref(&first.metadata)
            )
            .expect("exact original publication replay returns its original disposition")
    );
    assert_eq!(bus.publication(&first), Some(fresh_before));
    assert_eq!(
        bus.relay
            .machine_outbox(&second_dirty.identity)
            .expect("new effect survives old publication replay"),
        Some(second_dirty.clone())
    );
    assert!(
        bus.relay
            .take_directory_refresh(&first.metadata.machine)
            .expect("old replay cannot clear new observation work")
    );
    bus.restart(policies());
    assert!(
        bus.relay
            .take_directory_refresh(&first.metadata.machine)
            .expect("pending source survives client restart")
    );
    bus.publish(
        &first.metadata.machine,
        &[first.metadata.clone(), second.metadata.clone()],
    );
    assert_published_ack(&mut bus, &second, &second_dirty);
    assert!(
        !bus.relay
            .take_directory_refresh(&first.metadata.machine)
            .expect("only actual complete new publication finishes work")
    );
    assert_eq!(originals(&mut bus, &first), mail);
    assert_eq!(
        bus.relay
            .machine_outbox(&source.identity)
            .expect("original first catalogue retained"),
        Some(source)
    );
    assert_eq!(
        bus.relay
            .machine_outbox(&second_source.identity)
            .expect("original second catalogue retained"),
        Some(second_source)
    );
}

#[test]
#[trace("FR-1575-AC-1", "FR-1575-AC-4", "FR-1576-AC-4")]
fn unknown_source_authority_replays_unchanged_cut_and_retries_changed_qualification() {
    let mut missing = policies();
    missing
        .directory
        .as_mut()
        .expect("fixture M15 policy")
        .registration_authority = None;
    let mut bus = Bus::new("unknown-retry", missing.clone());
    let record = NativeRecord::new(bus.relay.relay_now_ms().expect("Redis TIME"), "lead");
    let source = bus.verified(&record);
    let verified = bus.state(&record);
    let mail = queue_originals(&mut bus, &record);
    for _ in 0..2 {
        assert!(
            matches!(bus.relay.maintain_directory(&record.metadata.machine),
            Err(Error::Machine(ref refusal)) if refusal.code == RejectionCode::EvidenceUnknown)
        );
    }
    let attempts = bus.attempts();
    assert_eq!(
        attempts.len(),
        1,
        "unchanged Unknown polling retains one original refusal"
    );
    for (event, committed) in &attempts {
        assert_eq!(event.input, source_input(&source));
        assert_eq!(event.actor, Actor::Watcher);
        assert_eq!(event.actor_identity, owner("directory-watcher"));
        assert_eq!(event.expected_revision, 0);
        assert_eq!(
            committed
                .result
                .as_ref()
                .expect_err("unqualified M16 readback cannot dirty M15")
                .code,
            RejectionCode::EvidenceUnknown
        );
        let receipt_field = format!(
            "event/{}",
            serde_json::to_string(&event.identity).expect("shared attempt identity")
        );
        let fields = bus.hash();
        let receipt = value(
            fields
                .get(&receipt_field)
                .expect("retained attributable refused attempt"),
        );
        assert_eq!(
            serde_json::from_value::<IdentityRef>(receipt["source"].clone())
                .expect("actual source metadata outside the envelope"),
            source.identity
        );
    }
    assert!(bus.publication(&record).is_none());
    assert_eq!(bus.state(&record), verified);
    let refused = bus.hash();
    bus.restart(missing);
    assert!(
        matches!(bus.relay.maintain_directory(&record.metadata.machine), Err(Error::Machine(ref refusal)) if refusal.code == RejectionCode::EvidenceUnknown)
    );
    assert_eq!(
        bus.hash(),
        refused,
        "restart on the same unknown cut retains its original receipt and context"
    );
    let original_receipts: BTreeMap<_, _> = bus
        .hash()
        .into_iter()
        .filter(|(field, _)| field.starts_with("event/"))
        .collect();
    bus.restart(policies());
    bus.relay
        .maintain_directory(&record.metadata.machine)
        .expect("later qualified current cut gets a fresh attempt");
    let all = bus.attempts();
    assert_eq!(all.len(), 2);
    let successful: Vec<_> = all
        .iter()
        .filter(|(_, committed)| committed.result.is_ok())
        .collect();
    assert_eq!(successful.len(), 1);
    assert!(
        !attempts
            .iter()
            .any(|(event, _)| event.identity == successful[0].0.identity)
    );
    let transition = successful[0]
        .1
        .result
        .as_ref()
        .expect("actual qualified dirty transition");
    assert_eq!(
        transition
            .effects
            .iter()
            .map(|effect| effect.kind)
            .collect::<Vec<_>>(),
        [D::MarkPublicationDirty]
    );
    assert!(transition.emitted_events.is_empty());
    assert_eq!(transition.next_state.state, directory::State::Unknown);
    assert!(transition.next_state.dirty);
    let fields = bus.hash();
    for (field, raw) in original_receipts {
        assert_eq!(
            fields.get(&field),
            Some(&raw),
            "retained refusal/context bytes are immutable"
        );
    }
    let no_replay_effects = bus.hash();
    bus.relay
        .maintain_directory(&record.metadata.machine)
        .expect("consumed retry reads no new source");
    assert_eq!(bus.hash(), no_replay_effects);
    assert!(
        bus.relay
            .take_directory_refresh(&record.metadata.machine)
            .expect("qualified dirty effect schedules genuine observation")
    );
    let dirty = bus.live(&record);
    bus.publish(
        &record.metadata.machine,
        std::slice::from_ref(&record.metadata),
    );
    assert_published_ack(&mut bus, &record, &dirty);
    assert!(
        !bus.relay
            .take_directory_refresh(&record.metadata.machine)
            .expect("complete configured topology finishes source scheduling")
    );
    assert_eq!(originals(&mut bus, &record), mail);
}

#[test]
#[trace("FR-1575-AC-1", "FR-1575-AC-4", "FR-1576-AC-4")]
fn catalogue_consumption_compares_current_registration_at_its_actual_m15_commit() {
    let mut bus = Bus::new("source-cas", policies());
    let record = NativeRecord::new(bus.relay.relay_now_ms().expect("Redis TIME"), "lead");
    let source = bus.verified(&record);
    let mail = queue_originals(&mut bus, &record);
    let (guarded, fault) = machine_fault::intercept(
        &bus.url,
        &bus.prefix,
        machine_fault::Fault::PauseBeforeForward,
    );
    let mut guarded = guarded
        .with_machine_policies(policies())
        .with_registration_owner(bus.owner.clone());
    let (result, dirty, winner) = std::thread::scope(|threads| {
        let host = record.metadata.machine.clone();
        let pending = threads.spawn(move || {
            let result = guarded.maintain_directory(&host);
            drop(guarded);
            result
        });
        fault.wait_paused();
        assert!(bus.publication(&record).is_none());
        assert!(
            bus.attempts().is_empty(),
            "planned dirty result is not yet a committed disposition"
        );
        let dirty = bus.live(&record);
        let winner = bus.hash();
        fault.release();
        (
            pending
                .join()
                .expect("bounded owned M15 COMMIT race thread"),
            dirty,
            winner,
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
        winner,
        "failed M15 CAS adds no state, dirty effect, consumed marker or refusal receipt"
    );
    assert!(bus.publication(&record).is_none());
    assert!(bus.attempts().is_empty());
    assert_eq!(
        bus.relay
            .machine_outbox(&source.identity)
            .expect("source preserved at failed CAS"),
        Some(source.clone())
    );
    assert_eq!(
        bus.relay
            .machine_outbox(&dirty.identity)
            .expect("new actual T05 effect preserved"),
        Some(dirty.clone())
    );
    bus.relay
        .maintain_directory(&record.metadata.machine)
        .expect("new current source attempt consumes known stale catalogue");
    let attempts = bus.attempts();
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].0.input, source_input(&source));
    assert_eq!(
        attempts[0]
            .1
            .result
            .as_ref()
            .expect_err("actual new revision defeats old catalogue qualification")
            .code,
        RejectionCode::Blocked
    );
    assert!(
        bus.relay
            .take_directory_refresh(&record.metadata.machine)
            .expect("real T05 effect still requires complete observation")
    );
    bus.publish(
        &record.metadata.machine,
        std::slice::from_ref(&record.metadata),
    );
    assert_published_ack(&mut bus, &record, &dirty);
    assert_eq!(originals(&mut bus, &record), mail);
}

#[test]
#[trace("FR-1575-AC-1", "FR-1575-AC-2", "FR-1575-AC-4", "FR-1576-AC-4")]
fn qualified_failed_acquisition_finishes_only_its_admitted_refresh_and_keeps_dirty_work_pending() {
    let mut bus = Bus::new("actual-source-failure", policies());
    let record = NativeRecord::new(bus.relay.relay_now_ms().expect("Redis TIME"), "lead");
    let catalogue = bus.verified(&record);
    bus.relay
        .maintain_directory(&record.metadata.machine)
        .expect("normal catalogue consumer");
    let directory_dirty = dirty_effect(&mut bus, &catalogue);
    let native_dirty = bus.live(&record);
    let mail = queue_originals(&mut bus, &record);
    bus.relay
        .request_directory_refresh(&record.metadata.machine)
        .expect("actual owning M15-T05 refresh producer");
    assert!(bus.directory_receipts().iter().any(|(_, receipt)| {
        receipt
            .result
            .as_ref()
            .is_ok_and(|transition| transition.source == "M15-T05")
    }));
    assert!(matches!(
        bus.relay
            .directory_recipient(&record.request.address)
            .expect("normal original lookup"),
        DirectoryRead::Unavailable
    ));
    let foreign_address = "foreign-fixture:effects:lead"
        .parse()
        .expect("foreign host lane");
    assert!(matches!(
        bus.relay
            .directory_recipient(&foreign_address)
            .expect("foreign original lookup"),
        DirectoryRead::Unavailable
    ));
    let pending: Vec<_> = bus
        .outboxes()
        .into_iter()
        .filter(|record| {
            matches!(&record.output,
        Output::DirectoryEffect(effect) if effect.kind == D::RequestRefresh)
        })
        .collect();
    assert_eq!(pending.len(), 2);
    let exact = pending.iter().find(|record| matches!(&record.output, Output::DirectoryEffect(effect)
        if effect.refresh.as_ref().is_some_and(|refresh| refresh.host == "directory-fixture".parse::<MachineName>().expect("host")))).expect("exact admitted refresh").clone();
    let foreign = pending
        .iter()
        .find(|record| record.identity != exact.identity)
        .expect("independent foreign refresh")
        .clone();
    let admitted = bus
        .publication(&record)
        .expect("T05 owning host projection");
    assert_eq!(admitted.state, directory::State::RefreshRequested);
    let attempt = bus
        .relay
        .begin_directory_observation(&record.metadata.machine)
        .expect("qualified local attempt");
    assert_eq!(attempt.refresh, admitted.refresh);
    let source = bus.directory_owner.capture(
        &attempt,
        Some(EvidenceGap {
            cause: "actual_provider_read_failed".into(),
            owner: "independent component source".into(),
            subject: Some(attempt.subject.clone()),
        }),
    );
    let observation = bus
        .directory_owner
        .qualify(&ObservationRequest {
            attempt: attempt.clone(),
            source: source.clone(),
        })
        .expect("actual immutable failed frame");
    let ObservationResult::Failed { gap } = &observation.result else {
        panic!("actual failed source")
    };
    let gap = gap.clone();
    let mut changed_payload = directory::Event {
        identity: attempt.event.clone(),
        actor: Actor::Watcher,
        actor_identity: attempt.local.watcher.clone(),
        subject: attempt.subject.clone(),
        expected_revision: attempt.expected_revision,
        model_revision: SPEC_REVISION.into(),
        input: directory::Input::DirectoryRefreshFailed(directory::RefreshFailure {
            host: attempt.local.host.clone(),
            refresh: attempt
                .refresh
                .as_ref()
                .map(|refresh| refresh.identity.clone()),
            publication_generation: attempt.publication_generation,
            deadline: None,
            gap: gap.clone(),
        }),
    };
    let directory::Input::DirectoryRefreshFailed(failure) = &mut changed_payload.input else {
        panic!("failure input")
    };
    failure.gap.cause = "caller_changed_payload".into();
    let evidence = directory::Evidence {
        observation: Some(observation),
        refresh_failure: None,
        publication_owner: None,
        actor: None,
        clock: None,
        observation_fence: None,
        registrations: directory::RegistrationCut::Unavailable { gap },
        references: Vec::new(),
    };
    let before = bus.hash();
    assert!(
        matches!(bus.relay.apply_directory(&changed_payload, &evidence, &policies().directory.expect("owning policy")), Err(Error::Machine(ref refusal)) if refusal.code == RejectionCode::EvidenceUnknown)
    );
    assert_eq!(
        bus.hash(),
        before,
        "caller payload cannot replace independently acquired failure"
    );
    for wrong in ["issuer", "source", "host", "refresh", "source-instance"] {
        let mut changed = attempt.clone();
        let mut frame = source.clone();
        match wrong {
            "issuer" => changed.event.issuer = "foreign-watcher".into(),
            "source" => frame.id = "never-acquired".into(),
            "host" => changed.local.host = "foreign-fixture".parse().expect("host"),
            "refresh" => {
                changed.refresh.as_mut().expect("refresh").identity.id = "another-refresh".into()
            }
            "source-instance" => changed.local.source_instance.id = "another-process".into(),
            _ => unreachable!(),
        }
        let before = bus.hash();
        assert!(
            matches!(bus.relay.fail_directory_observation(&changed, &frame), Err(Error::Machine(ref refusal)) if refusal.code == RejectionCode::EvidenceUnknown),
            "{wrong}"
        );
        assert_eq!(bus.hash(), before, "unobserved {wrong} grants no effects");
    }
    bus.relay
        .fail_directory_observation(&attempt, &source)
        .expect("normal genuine failed acquisition");
    let receipt_bytes = bus.receipt(&attempt.event);
    let receipt = value(&receipt_bytes);
    assert_eq!(receipt["context"]["schema_version"], 3);
    let event: directory::Event =
        serde_json::from_value(receipt["envelope"].clone()).expect("canonical T07 input");
    let committed: Committed<directory::Transition> =
        serde_json::from_value(receipt["committed"].clone()).expect("canonical T07 disposition");
    let transition = committed.result.expect("actual T07");
    assert_eq!(transition.source, "M15-T07");
    assert_eq!(
        transition
            .effects
            .iter()
            .map(|effect| effect.kind)
            .collect::<Vec<_>>(),
        [D::FinishRefresh]
    );
    assert_eq!(transition.emitted_events.len(), 1);
    assert_eq!(
        transition.emitted_events[0].kind,
        directory::EmissionKind::DirectoryRefreshFailed
    );
    assert_eq!(transition.emitted_events[0].causation, event.identity);
    let mut ended = admitted
        .refresh
        .as_ref()
        .expect("admitted original")
        .deadline
        .clone();
    ended.ended_by = Some(attempt.event.clone());
    assert_eq!(transition.clock_changes, [ended]);
    assert!(transition.next_state.refresh.is_none());
    let acknowledged = bus
        .relay
        .machine_outbox(&exact.identity)
        .expect("exact request readback")
        .expect("original retained");
    let mut expected = exact;
    expected.acknowledgement = Some(EvidenceRef {
        identity: attempt.event.clone(),
        subject: attempt.subject.clone(),
        revision: transition.next_state.revision,
        generation: None,
    });
    assert_eq!(acknowledged, expected);
    for pending in [&foreign, &native_dirty, &directory_dirty] {
        assert_eq!(
            bus.relay
                .machine_outbox(&pending.identity)
                .expect("pending original"),
            Some(pending.clone())
        );
    }
    let terminal: Vec<_> = bus
        .directory_receipts()
        .into_iter()
        .filter(|(_, result)| {
            result
                .result
                .as_ref()
                .is_ok_and(|transition| transition.source == "M15-T17")
        })
        .collect();
    assert_eq!(
        terminal.len(),
        1,
        "only exact admitted caller consumes E133"
    );
    assert!(
        terminal[0]
            .1
            .result
            .as_ref()
            .expect("terminal")
            .clock_changes
            .is_empty()
    );
    assert!(
        bus.relay
            .take_directory_refresh(&record.metadata.machine)
            .expect("dirty work survives failure")
    );
    let before = bus.hash();
    bus.restart(policies());
    bus.relay
        .fail_directory_observation(&attempt, &source)
        .expect("canonical failure replay after restart");
    assert_eq!(bus.hash(), before);
    assert_eq!(bus.receipt(&attempt.event), receipt_bytes);
    assert_eq!(originals(&mut bus, &record), mail);
    bus.publish(
        &record.metadata.machine,
        std::slice::from_ref(&record.metadata),
    );
    assert_published_ack(&mut bus, &record, &native_dirty);
    assert_eq!(
        bus.relay
            .machine_outbox(&foreign.identity)
            .expect("foreign request pending"),
        Some(foreign)
    );
}

#[test]
#[trace("FR-1575-AC-1", "FR-1575-AC-4")]
fn missing_or_unobserved_source_stays_unknown_without_publication_or_failed_refresh_effects() {
    let mut bus = Bus::new("source-unavailable", policies());
    let host = "directory-fixture".parse().expect("local host");
    let address = "directory-fixture:effects:missing"
        .parse()
        .expect("caller address");
    assert!(matches!(
        bus.relay
            .directory_recipient(&address)
            .expect("actual admitted refresh"),
        DirectoryRead::Unavailable
    ));
    let attempt = bus
        .relay
        .begin_directory_observation(&host)
        .expect("qualified source binding");
    let never_read = id("source_frame", "topology-owner", "never-read");
    let before = bus.hash();
    assert!(
        matches!(bus.relay.fail_directory_observation(&attempt, &never_read), Err(Error::Machine(ref refusal)) if refusal.code == RejectionCode::EvidenceUnknown)
    );
    assert!(
        matches!(bus.relay.publish_directory(&attempt, &never_read, &[]), Err(Error::Machine(ref refusal)) if refusal.code == RejectionCode::EvidenceUnknown)
    );
    assert_eq!(bus.hash(), before);
    bus.relay.install_directory_owner(Arc::new(
        relay_core::directory_observation::UnavailableDirectoryOwner,
    ));
    assert!(
        matches!(bus.relay.begin_directory_observation(&host), Err(Error::Machine(ref refusal)) if refusal.code == RejectionCode::EvidenceUnknown)
    );
    assert!(
        matches!(bus.relay.fail_directory_observation(&attempt, &never_read), Err(Error::Machine(ref refusal)) if refusal.code == RejectionCode::EvidenceUnknown)
    );
    assert_eq!(bus.hash(), before);
    assert!(!bus.directory_receipts().iter().any(|(_, committed)| {
        committed
            .result
            .as_ref()
            .is_ok_and(|transition| transition.source == "M15-T07")
    }));
    assert!(
        bus.relay
            .take_directory_refresh(&host)
            .expect("unqualified source cannot settle admitted work")
    );
}

#[test]
#[trace("FR-1575-AC-1", "FR-1575-AC-2", "FR-1575-AC-4", "NFR-002")]
fn repeated_actual_m15_publications_keep_current_record_bounded_and_old_t07_replay_unchanged() {
    let mut configured = policies();
    configured
        .directory
        .as_mut()
        .expect("directory policy")
        .publication_lease
        .as_mut()
        .expect("P13")
        .duration_ms = 86_400_000;
    configured
        .directory
        .as_mut()
        .expect("directory policy")
        .refresh
        .as_mut()
        .expect("P14")
        .duration_ms = 86_400_000;
    let mut bus = Bus::new("bounded-original-clocks", configured.clone());
    let host: MachineName = "directory-fixture".parse().expect("source host");
    let address = "directory-fixture:effects:original"
        .parse()
        .expect("original caller lane");
    bus.relay
        .request_directory_refresh(&host)
        .expect("actual M15-T05 before caller join");
    assert!(bus.directory_receipts().iter().any(|(_, receipt)| {
        receipt
            .result
            .as_ref()
            .is_ok_and(|transition| transition.source == "M15-T05")
    }));
    assert!(matches!(
        bus.relay
            .directory_recipient(&address)
            .expect("real T16/T05 producer"),
        DirectoryRead::Unavailable
    ));
    let attempt = bus
        .relay
        .begin_directory_observation(&host)
        .expect("real failed acquisition attempt");
    let source = bus.directory_owner.capture(
        &attempt,
        Some(EvidenceGap {
            cause: "actual_read_failure".into(),
            owner: "independent component source".into(),
            subject: Some(attempt.subject.clone()),
        }),
    );
    let frame = bus
        .directory_owner
        .qualify(&ObservationRequest {
            attempt: attempt.clone(),
            source: source.clone(),
        })
        .expect("actual failed read");
    let ObservationResult::Failed { gap } = frame.result else {
        panic!("actual failure frame");
    };
    let failed = bus.apply_acquired(
        &attempt,
        &source,
        directory::Input::DirectoryRefreshFailed(directory::RefreshFailure {
            host: host.clone(),
            refresh: attempt
                .refresh
                .as_ref()
                .map(|refresh| refresh.identity.clone()),
            publication_generation: attempt.publication_generation,
            deadline: None,
            gap,
        }),
    );
    assert_eq!(failed.result.expect("actual T07").source, "M15-T07");
    let original = bus.receipt(&attempt.event);
    let awaiting = bus
        .directory_receipts()
        .into_iter()
        .find(|(_, committed)| {
            committed.result.as_ref().is_ok_and(|transition| {
                transition.next_state.state == directory::State::AwaitingRefresh
            })
        })
        .expect("actual original caller remains awaiting its independently scheduled Resolver");
    let mut ended_bytes = 0;
    let mut closed_originals = Vec::new();
    let mut cycles = 0;
    while ended_bytes <= 1024 * 1024 {
        cycles += 1;
        assert!(
            cycles <= 4096,
            "history boundary reached within bounded fixture cycles"
        );
        let publication = bus
            .relay
            .begin_directory_observation(&host)
            .expect("actual publication scope");
        let source = bus.directory_owner.capture(&publication, None);
        let frame = bus
            .directory_owner
            .qualify(&ObservationRequest {
                attempt: publication.clone(),
                source: source.clone(),
            })
            .expect("independent complete source");
        let policy = bus
            .relay
            .directory_observation_policy()
            .expect("fixture policy");
        let deadline = relay_core::machine::Deadline::try_start(
            relay_core::machine::derived_identity(&publication.event, "P13-original"),
            publication.subject.clone(),
            None,
            relay_core::machine::ClockPurpose::Publication,
            publication.event.clone(),
            publication.expected_revision + 1,
            policy.publication_lease.expect("explicit P13"),
            relay_core::machine::ClockEvidence {
                authority: policy.clock.expect("actual clock binding"),
                domain: policy.clock_domain.expect("clock domain"),
                now_ms: bus.relay.relay_now_ms().expect("actual Redis TIME"),
            },
        )
        .expect("actual original publication clock");
        let committed = bus.apply_acquired(
            &publication,
            &source,
            directory::Input::DirectoryPublished(Box::new(directory::PublicationSnapshot {
                host: host.clone(),
                generation: publication.generation,
                watcher: publication.local.watcher.clone(),
                coverage: directory::Coverage::Complete {
                    host: host.clone(),
                    proof: frame.reference,
                },
                bindings: Vec::new(),
                deadline,
            })),
        );
        assert!(!committed.replay);
        let raw = bus.receipt(&publication.event);
        let receipt = value(&raw);
        let committed: Committed<directory::Transition> =
            serde_json::from_value(receipt["committed"].clone())
                .expect("actual publication receipt");
        let transition = committed.result.expect("real publication cycle");
        assert_eq!(
            transition.source,
            if cycles == 1 { "M15-T01" } else { "M15-T02" }
        );
        for closed in &transition.clock_changes {
            ended_bytes += serde_json::to_vec(closed)
                .expect("original ended clock")
                .len()
                + usize::from(!closed_originals.is_empty());
            closed_originals.push(closed.clone());
        }
        let current = bus
            .relay
            .directory_state(&attempt.subject)
            .expect("actual current record")
            .expect("publication state");
        assert!(
            serde_json::to_vec(&current)
                .expect("bounded current encoding")
                .len()
                < 8192
        );
        assert_eq!(current, transition.next_state);
    }
    assert!(cycles > 1);
    assert!(
        serde_json::to_vec(&closed_originals)
            .expect("actual former deadline history representation")
            .len()
            > 1024 * 1024
    );
    assert_eq!(
        bus.relay
            .directory_state(&awaiting.0.subject)
            .expect("actual caller cut")
            .expect("caller")
            .state,
        directory::State::AwaitingRefresh
    );
    bus.relay.install_directory_owner(Arc::new(
        relay_core::directory_observation::UnavailableDirectoryOwner,
    ));
    bus.relay.maintain_directory(&host).expect(
        "Resolver consumes exact old T07 after later host cycles without a provider reread",
    );
    let terminal = bus
        .directory_receipts()
        .into_iter()
        .find(|(_, receipt)| {
            receipt.result.as_ref().is_ok_and(|transition| {
                transition.source == "M15-T17"
                    && transition.next_state.subject == awaiting.0.subject
            })
        })
        .expect("actual late original-failure completion");
    let terminal_bytes = bus.receipt(&terminal.0.identity);
    assert_eq!(
        terminal
            .1
            .result
            .as_ref()
            .expect("actual T17")
            .next_state
            .state,
        directory::State::Unavailable
    );
    assert_eq!(bus.receipt(&attempt.event), original);
    let before = bus.hash();
    bus.restart(configured);
    bus.relay
        .fail_directory_observation(&attempt, &source)
        .expect("old original failure replay beyond former record limit");
    assert_eq!(
        bus.hash(),
        before,
        "replay adds no lease, clock, result, or receipt"
    );
    assert_eq!(bus.receipt(&attempt.event), original);
    assert_eq!(bus.receipt(&terminal.0.identity), terminal_bytes);
    let replay = bus
        .relay
        .apply_directory(
            &terminal.0,
            &directory::Evidence {
                observation: None,
                refresh_failure: None,
                publication_owner: None,
                actor: None,
                clock: None,
                observation_fence: None,
                registrations: directory::RegistrationCut::Unavailable {
                    gap: EvidenceGap {
                        cause: "replay_needs_no_new_source".into(),
                        owner: "fixture".into(),
                        subject: None,
                    },
                },
                references: Vec::new(),
            },
            &policies().directory.expect("exact owning policy"),
        )
        .expect("canonical caller replay uses original receipt");
    assert!(replay.replay);
    assert_eq!(replay.result, terminal.1.result);
    assert_eq!(bus.hash(), before);
}
