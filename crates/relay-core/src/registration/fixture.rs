// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2027 Agent-IX
//! Controlled native/source records for normal-port component tests.
//! These synthetic records qualify this seam, never a production native provider.
#![expect(
    clippy::expect_used,
    reason = "controlled fixture failures fail the calling test"
)]

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use crate::{
    IdentityCommit, MachineName, OpenShellRecipient, Registration, Relay, SessionId,
    config::MachinePolicies,
    directory,
    directory_observation::{
        LocalWatcherBinding, ObservationAttempt, SourceAssociation, fixture::DirectorySource,
    },
    machine::{
        Actor, AuthorityEvidence, DurationPolicy, EvidenceGap, EvidenceRef, GenerationRef,
        IdentityRef, RegistrationBindingRef, RegistrationStatus, SPEC_REVISION,
    },
    native_start::{
        RegistrationAdmission, RegistrationObservation, RegistrationObservationKind as Purpose,
        RegistrationOwnerPort,
    },
    registration::{
        BusinessRequest, Coverage, Event, Evidence, HeartbeatEvidence, Holder, HomeEvidence, Kind,
        NativeEvidence, PaneLocationEvidence, RoleOwner, StartEvidence, State,
        TopologyLossEvidence,
    },
};

fn identity(kind: &str, issuer: &str, value: &str) -> IdentityRef {
    IdentityRef {
        kind: kind.into(),
        issuer: issuer.into(),
        id: value.into(),
    }
}
fn issued(kind: &str, issuer: &str) -> IdentityRef {
    identity(kind, issuer, &uuid::Uuid::new_v4().to_string())
}
fn owner(name: &str) -> IdentityRef {
    identity("authority", "controlled-component-root", name)
}
fn gap(cause: &str) -> EvidenceGap {
    EvidenceGap {
        cause: cause.into(),
        owner: "independently held component native source".into(),
        subject: None,
    }
}

fn same_metadata(source: &Registration, observed: &Registration) -> bool {
    let without_diagnostic_times = |registration: &Registration| {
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
    let mut observed = without_diagnostic_times(observed);
    if observed.kind == "codex" && observed.codex_home.is_none() {
        observed.codex_home = source.codex_home.clone();
    }
    without_diagnostic_times(source) == observed
}
fn duration(name: &str) -> DurationPolicy {
    DurationPolicy {
        identity: identity("duration", "policy-owner", name),
        approval: identity("approval", "policy-owner", name),
        model_revision: SPEC_REVISION.into(),
        duration_ms: 60_000,
    }
}

/// Explicit controlled authority and approval bindings, with no default activation.
#[must_use]
pub fn policies() -> MachinePolicies {
    MachinePolicies {
        registration: Some(super::Policy {
            model_revision: SPEC_REVISION.into(),
            scope: identity("scope", "relay-owner", "controlled-native-fixture"),
            roles: [Actor::NativeHook, Actor::Watcher, Actor::NativeOwner]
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
            home_qualifications: vec![identity("qualification", "policy-owner", "controlled-home")],
            registration_owner: Some(owner("relay-owner")),
            operator_owner: Some(owner("operator-owner")),
            custody_owner: Some(owner("custody-owner")),
            lane_owner: Some(owner("lane-owner")),
            clock_authority: Some(owner("redis-clock")),
            clock_domain: Some("controlled-redis-domain".into()),
            policy_owner: Some(owner("policy-owner")),
            verification: Some(duration("P17-verification")),
            relink: Some(duration("P17-relink")),
            heartbeat: Some(duration("P15")),
            stale: Some(duration("P16")),
            displaced: Some(duration("displaced-wait")),
        }),
        directory: Some(directory::Policy {
            model_revision: Some(SPEC_REVISION.into()),
            watcher: Some(owner("directory-watcher")),
            resolver: Some(owner("directory-resolver")),
            clock: Some(owner("redis-clock")),
            clock_domain: Some("controlled-redis-domain".into()),
            registration_authority: Some(owner("relay-owner")),
            topology_owner: Some(owner("topology-owner")),
            policy_owner: Some(owner("policy-owner")),
            publication_lease: Some(duration("P13")),
            refresh: Some(duration("P14")),
        }),
    }
}

/// Independently issued native/process/thread/business facts held before enrollment.
#[derive(Clone)]
pub struct NativeRecord {
    /// Exact observed metadata, which alone supplies no authority.
    pub registration: Registration,
    /// Separately issued registration subject.
    pub subject: IdentityRef,
    /// Separately issued native generation; no epoch or timestamp conversion.
    pub native: GenerationRef,
    /// Original immutable native start/business request.
    pub request: BusinessRequest,
    /// Independent owning process.
    pub process: IdentityRef,
    /// Independent owning native thread.
    pub thread: IdentityRef,
    /// Explicit separately supplied Herdr/native source association.
    pub association: SourceAssociation,
    /// Exact provider target for a native-only fixture, when supplied.
    pub target: Option<OpenShellRecipient>,
}

/// Native owner whose positive qualification requires exact independently held facts.
#[derive(Default)]
pub struct RegistryOwner {
    records: Mutex<BTreeMap<SessionId, NativeRecord>>,
}

impl RegistrationOwnerPort for RegistryOwner {
    fn qualify_native_credential(
        &self,
        recipient: &OpenShellRecipient,
        binding: &RegistrationBindingRef,
    ) -> Result<EvidenceRef, EvidenceGap> {
        let session: SessionId = recipient
            .thread_id
            .parse()
            .map_err(|_| gap("native_credential_session_invalid"))?;
        let records = self.records.lock().expect("independent credential records");
        let record = records
            .get(&session)
            .ok_or_else(|| gap("native_credential_not_issued"))?;
        if record.target.as_ref() != Some(recipient)
            || record.subject != binding.identity
            || record.native != binding.native
        {
            return Err(gap("native_credential_binding_changed"));
        }
        Ok(EvidenceRef {
            identity: issued("native_credential", "native-owner"),
            subject: binding.identity.clone(),
            revision: binding.revision,
            generation: Some(binding.native.clone()),
        })
    }

    fn qualify(
        &self,
        observation: &RegistrationObservation,
        current: Option<&State>,
    ) -> Result<RegistrationAdmission, EvidenceGap> {
        let session = observation
            .registration
            .session_id
            .as_ref()
            .ok_or_else(|| gap("native_session_missing"))?;
        let records = self
            .records
            .lock()
            .expect("independently issued native records");
        let record = records
            .get(session)
            .ok_or_else(|| gap("native_source_not_issued"))?;
        if !same_metadata(&record.registration, &observation.registration)
            || observation
                .native_target
                .as_ref()
                .is_some_and(|target| record.target.as_ref() != Some(target))
        {
            return Err(gap("native_metadata_or_target_not_observed"));
        }
        if current.is_some_and(|state| {
            state.binding.identity != record.subject || state.binding.native != record.native
        }) {
            return Err(gap("native_generation_not_current"));
        }
        let moved = current.is_some_and(|state| {
            state.binding.address != record.association.address
                || state.pane != record.association.pane
        });
        let competing = records.values().any(|other| {
            other.subject != record.subject
                && other.association.address == record.association.address
        });
        let (kind, actor) = match (
            observation.purpose,
            current.map(|state| state.binding.status),
        ) {
            (
                Purpose::NativeStart,
                None
                | Some(
                    RegistrationStatus::Absent
                    | RegistrationStatus::Pending
                    | RegistrationStatus::Live,
                ),
            ) => (Kind::RegistrationRequested, Actor::NativeHook),
            (Purpose::Topology, Some(RegistrationStatus::Pending)) => {
                (Kind::RegistrationVerified, Actor::Watcher)
            }
            (Purpose::NativeStart, Some(RegistrationStatus::Verified)) => {
                (Kind::NativeSessionStarted, Actor::NativeOwner)
            }
            (Purpose::NativePresence, Some(RegistrationStatus::Live)) => {
                (Kind::RegistrationRenewed, Actor::Watcher)
            }
            (Purpose::Topology, Some(RegistrationStatus::Live)) if competing => {
                (Kind::DirectoryRefreshFailed, Actor::Watcher)
            }
            (Purpose::Topology, Some(RegistrationStatus::Live)) => {
                (Kind::DirectoryPublished, Actor::Watcher)
            }
            (Purpose::Topology, Some(RegistrationStatus::Relinking)) if moved => {
                (Kind::RegistrationRelinked, Actor::Watcher)
            }
            _ => return Err(gap("native_observation_not_independently_supported")),
        };
        let revision = current.map_or(0, |state| state.binding.revision);
        let reference = |issuer: &str| EvidenceRef {
            identity: identity("evidence", issuer, &observation.identity.id),
            subject: record.subject.clone(),
            revision,
            generation: Some(record.native.clone()),
        };
        let actor_identity = identity(
            "actor",
            "controlled-authentication",
            &observation.identity.issuer,
        );
        let role = format!("{actor:?}-authority");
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
            authority: Some(AuthorityEvidence {
                reference: reference(&role),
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
            topology: (kind != Kind::RegistrationRequested).then(|| super::TopologyEvidence {
                reference: reference("topology-owner"),
                coverage: Coverage::Complete,
                holders: records
                    .values()
                    .filter(|holder| holder.association.address == record.association.address)
                    .map(|holder| Holder {
                        native: holder.native.clone(),
                        process: holder.process.clone(),
                        thread: holder.thread.clone(),
                        address: holder.association.address.clone(),
                    })
                    .collect(),
            }),
            topology_loss: (kind == Kind::DirectoryRefreshFailed).then(|| TopologyLossEvidence {
                reference: reference("topology-owner"),
                event: event.identity.clone(),
            }),
            home: (kind == Kind::RegistrationVerified).then(|| HomeEvidence {
                reference: reference("home-owner"),
                qualification: identity("qualification", "policy-owner", "controlled-home"),
                process: record.process.clone(),
                thread: record.thread.clone(),
                declared: record.request.declared_home.clone(),
                canonical: record.request.declared_home.clone(),
            }),
            pane: (kind != Kind::RegistrationRequested)
                .then(|| record.association.pane.clone())
                .flatten()
                .map(|pane| PaneLocationEvidence {
                    reference: reference("topology-owner"),
                    native: record.native.clone(),
                    process: record.process.clone(),
                    thread: record.thread.clone(),
                    previous: current.and_then(|state| state.pane.clone()),
                    current: pane,
                }),
            heartbeat: matches!(
                kind,
                Kind::NativeSessionStarted | Kind::RegistrationRenewed | Kind::RegistrationRelinked
            )
            .then(|| HeartbeatEvidence {
                reference: reference(&role),
                event: event.identity.clone(),
            }),
            ..Evidence::default()
        };
        Ok(RegistrationAdmission { event, evidence })
    }
}

/// A controlled normal-port fixture shared by downstream caller tests.
pub struct QualifiedRegistry {
    /// Independent native/credential owner; no candidate echo path.
    pub owner: Arc<RegistryOwner>,
    /// Canonical independently maintained directory source fixture.
    pub directory: Arc<DirectorySource>,
    host: MachineName,
}

impl QualifiedRegistry {
    /// Issue a controlled source instance for one explicit host.
    #[must_use]
    pub fn new(host: MachineName) -> Self {
        Self {
            directory: Arc::new(DirectorySource::new(
                LocalWatcherBinding {
                    host: host.clone(),
                    watcher: owner("directory-watcher"),
                    topology_owner: owner("topology-owner"),
                    source_instance: issued("source_instance", "topology-owner"),
                },
                owner("native-owner"),
            )),
            owner: Arc::new(RegistryOwner::default()),
            host,
        }
    }
    /// Bind this fixture's explicit owners and approved policies to one connection.
    #[must_use]
    pub fn configure(&self, relay: Relay) -> Relay {
        relay
            .with_machine_policies(policies())
            .with_registration_owner(self.owner.clone())
            .with_directory_owner(self.directory.clone())
    }
    /// Hold separately issued native facts and an explicit source fact before commands.
    #[must_use]
    pub fn admit(
        &self,
        registration: Registration,
        association: SourceAssociation,
        target: Option<OpenShellRecipient>,
    ) -> NativeRecord {
        assert!(
            registration.codex_home.is_none(),
            "a declared Codex home needs a separate initial home source fact"
        );
        self.admit_with_home(
            registration,
            association,
            target,
            "/controlled/component/home".into(),
        )
    }

    /// Issue a native record against an independently supplied initial home fact.
    /// Metadata alone cannot change or qualify this source after admission.
    #[must_use]
    pub fn admit_with_home(
        &self,
        registration: Registration,
        association: SourceAssociation,
        target: Option<OpenShellRecipient>,
        declared_home: String,
    ) -> NativeRecord {
        assert!(
            std::path::Path::new(&declared_home).is_absolute(),
            "controlled canonical home fact is absolute"
        );
        if let Some(home) = &registration.codex_home {
            assert_eq!(
                home.to_str(),
                Some(declared_home.as_str()),
                "candidate must match the independent initial home fact"
            );
        }
        assert_eq!(registration.machine, self.host);
        assert_eq!(registration.session_id.as_ref(), Some(&association.session));
        assert_eq!(
            registration.full_address().as_ref(),
            Some(&association.address)
        );
        assert_eq!(
            super::pane_projection(&registration).expect("candidate has consistent coordinates"),
            association.pane
        );
        let native = GenerationRef {
            subject: identity(
                "native_session",
                "native-owner",
                association.session.as_str(),
            ),
            generation: issued("native_generation", "native-owner"),
        };
        let record = NativeRecord {
            registration,
            subject: issued("registration", "relay-owner"),
            native: native.clone(),
            request: BusinessRequest {
                original: issued("original_request", "native-owner"),
                scope: policies().registration.expect("controlled policy").scope,
                address: association.address.clone(),
                native,
                declared_home,
                correlation: issued("native_start", "native-owner"),
                topology: issued("topology", "topology-owner"),
            },
            process: issued("process", "native-owner"),
            thread: issued("thread", "native-owner"),
            association: association.clone(),
            target,
        };
        let previous = self
            .owner
            .records
            .lock()
            .expect("independent native owner inventory")
            .insert(association.session.clone(), record.clone());
        assert!(
            previous.is_none(),
            "a new fixture record cannot silently replace a generation"
        );
        self.directory.observe(association);
        record
    }
    /// Drive normal T01, topology T03 and native-presence T05 with canonical readback.
    pub fn enroll(&self, relay: &mut Relay, record: &NativeRecord) -> State {
        if let Some(target) = &record.target {
            relay
                .register_openshell(&record.registration, target, &[])
                .expect("normal independent provider admission");
        } else {
            relay
                .register(&record.registration)
                .expect("normal independent native admission");
        }
        let pending = relay
            .registration_state(&record.subject)
            .expect("pending readback")
            .expect("actual Pending");
        assert_eq!(pending.binding.status, RegistrationStatus::Pending);
        let p17 = pending
            .clocks
            .verification
            .clone()
            .expect("original current P17");
        relay
            .observe_registration_topology(&record.registration)
            .expect("normal independently qualified topology T03");
        let verified = relay
            .registration_state(&record.subject)
            .expect("verified readback")
            .expect("actual Verified");
        assert_eq!(verified.binding.status, RegistrationStatus::Verified);
        assert!(verified.clocks.verification.is_none());
        let original = relay
            .registration_revision_original(&record.subject, verified.binding.revision)
            .expect("canonical T03 original")
            .expect("accepted original");
        assert_eq!(original.event.kind, Kind::RegistrationVerified);
        assert_eq!(original.event.native, record.native);
        assert_eq!(original.event.expected_revision, pending.binding.revision);
        assert_eq!(original.disposition.revision, verified.binding.revision);
        assert_eq!(p17.start_revision, pending.binding.revision);
        relay
            .commit_identity(&IdentityCommit {
                registration: Some(record.registration.clone()),
                session_name: Some((
                    record.association.session.clone(),
                    record.registration.name.clone(),
                )),
                ..IdentityCommit::default()
            })
            .expect("normal native first presence T05");
        let live = relay
            .registration_state(&record.subject)
            .expect("live readback")
            .expect("actual Live");
        assert_eq!(live.binding.status, RegistrationStatus::Live);
        assert_eq!(live.binding.native, record.native);
        assert_eq!(live.pane, record.association.pane);
        let original = relay
            .registration_revision_original(&record.subject, live.binding.revision)
            .expect("canonical T05 original")
            .expect("accepted original");
        assert_eq!(original.event.kind, Kind::NativeSessionStarted);
        let context = relay
            .machine_input_context(&original.event.identity)
            .expect("canonical T05 context")
            .expect("actual original context");
        assert_eq!(context.schema_version, 3);
        context
            .validate()
            .expect("supported bounded original context");
        let lease = live.binding.lease.as_ref().expect("original actual P15");
        assert_eq!(lease.start_event, original.event.identity);
        assert_eq!(lease.start_revision, live.binding.revision);
        assert!(lease.ended_by.is_none());
        assert_eq!(lease.policy, duration("P15"));
        assert_eq!(live.deadlines().count(), 1);
        live
    }
    /// Acquire from the already independent roster, then submit candidate rows.
    pub fn publish(&self, relay: &mut Relay, candidates: &[Registration]) -> ObservationAttempt {
        let attempt = relay
            .begin_directory_observation(&self.host)
            .expect("qualified local source attempt");
        let frame = self
            .directory
            .acquire(&attempt)
            .expect("actual independent source acquisition");
        assert!(
            relay
                .publish_directory(&attempt, &frame, candidates)
                .expect("normal qualified complete publication")
        );
        attempt
    }
    /// Change independently held same-generation source coordinates and drive T11/T12.
    pub fn relocate(
        &self,
        relay: &mut Relay,
        registration: Registration,
        association: SourceAssociation,
    ) -> NativeRecord {
        assert_eq!(registration.session_id.as_ref(), Some(&association.session));
        assert_eq!(
            registration.full_address().as_ref(),
            Some(&association.address)
        );
        assert_eq!(
            super::pane_projection(&registration).expect("new source coordinates"),
            association.pane
        );
        let record = {
            let mut records = self
                .owner
                .records
                .lock()
                .expect("independent native relocation source");
            let record = records
                .get_mut(&association.session)
                .expect("relocation requires an issued native generation");
            record.registration = registration;
            record.association = association.clone();
            record.clone()
        };
        self.directory.observe(association);
        let before = relay
            .registration_state(&record.subject)
            .expect("current source move cut")
            .expect("issued current binding");
        let admission = before.admission.clone();
        let native = before.binding.native.clone();
        relay
            .observe_registration_topology(&record.registration)
            .expect("normal qualified source move T11");
        let moving = relay
            .registration_state(&record.subject)
            .expect("T11 readback")
            .expect("owning state");
        assert_eq!(moving.binding.status, RegistrationStatus::Relinking);
        let original = relay
            .registration_revision_original(&record.subject, moving.binding.revision)
            .expect("canonical T11 producer")
            .expect("original source move");
        assert_eq!(original.disposition.source, "M16-T11");
        assert_eq!(original.event.native, native);
        relay
            .observe_registration_topology(&record.registration)
            .expect("normal qualified source relink T12");
        let linked = relay
            .registration_state(&record.subject)
            .expect("T12 readback")
            .expect("owning state");
        assert_eq!(linked.binding.status, RegistrationStatus::Live);
        assert_eq!(linked.pane, record.association.pane);
        assert_eq!(linked.binding.address, record.association.address);
        assert_eq!(linked.admission, admission);
        assert_eq!(linked.binding.native, native);
        let original = relay
            .registration_revision_original(&record.subject, linked.binding.revision)
            .expect("canonical T12 producer")
            .expect("original source relink");
        assert_eq!(original.disposition.source, "M16-T12");
        assert_eq!(original.event.kind, Kind::RegistrationRelinked);
        assert_eq!(original.disposition.emissions.len(), 1);
        let emission = relay
            .machine_outbox(&original.disposition.emissions[0])
            .expect("canonical E117 outbox")
            .expect("committed relink emission");
        assert!(
            matches!(emission.output, crate::machine::Output::RegistrationEvent(ref event)
            if event.kind == super::EmissionKind::RegistrationRelinked && event.binding == linked.binding)
        );
        assert!(
            relay
                .recent_moves(10)
                .expect("actual committed move diagnostic")
                .entries
                .iter()
                .any(|event| event.lead == record.registration.name
                    && event.session_id.as_ref() == record.registration.session_id.as_ref()
                    && event.new_place == record.registration.place)
        );
        record
    }
}
