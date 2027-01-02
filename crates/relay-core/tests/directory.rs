// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2027 Agent-IX
//! Default-source refusals preserve legacy diagnostics and existing custody.
#![expect(
    clippy::expect_used,
    reason = "a component fixture must fail if its isolated service is unavailable"
)]

use std::{collections::BTreeMap, time::Duration};

use ix_trace_rs::trace;
use redis::Commands;
use relay_core::{
    AgentName, Claim, MachineName, Message, Popper, Registration, Relay, Target,
    config::MachinePolicies,
    directory,
    machine::{
        Actor, AuthorityEvidence, ClockEvidence, ClockPurpose, Deadline, DurationPolicy,
        EvidenceGap, EvidenceRef, IdentityRef, RejectionCode, SPEC_REVISION,
    },
};
use relay_test_support::Bus;
use uuid::Uuid;

fn id(kind: &str, issuer: &str) -> IdentityRef {
    IdentityRef {
        kind: kind.into(),
        issuer: issuer.into(),
        id: Uuid::new_v4().to_string(),
    }
}
fn expected_policy() -> directory::Policy {
    let mut policy = directory::Policy::unqualified();
    let policy_owner = id("authority", "controlled-policy-root");
    policy.model_revision = Some(SPEC_REVISION.into());
    policy.watcher = Some(id("authority", "controlled-watcher-root"));
    policy.resolver = Some(id("authority", "controlled-resolver-root"));
    policy.topology_owner = Some(id("authority", "controlled-topology-root"));
    policy.registration_authority = Some(id("authority", "controlled-registration-root"));
    policy.clock = Some(id("authority", "controlled-clock-root"));
    policy.clock_domain = Some("controlled-directory-clock".into());
    policy.publication_lease = Some(DurationPolicy {
        identity: id("duration", &policy_owner.id),
        approval: id("approval", &policy_owner.id),
        model_revision: SPEC_REVISION.into(),
        duration_ms: u64::try_from(relay_core::DIRECTORY_LEASE.as_millis())
            .expect("existing P13 fits"),
    });
    policy.policy_owner = Some(policy_owner);
    policy
}
fn fixture(label: &str) -> (Bus, Registration, directory::Policy) {
    std::env::var("IX_RELAY_TEST_URL").expect("explicit disposable Redis required");
    let mut bus = Bus::connect(label).expect("actual isolated test Redis");
    bus.prefix = format!("test:directory-default-refusal:{}:", Uuid::new_v4());
    let policy = expected_policy();
    bus.relay = Relay::connect(&bus.url, Duration::from_secs(3))
        .expect("test Relay")
        .with_prefix(bus.prefix.clone())
        .with_machine_policies(MachinePolicies {
            registration: None,
            directory: Some(policy.clone()),
        });
    let host: MachineName = "source-fixture".parse().expect("host");
    let session = "legacy-diagnostic-session".parse().expect("session");
    let registration = Registration {
        name: AgentName::for_session(&host, &session),
        machine: host,
        kind: "claude".into(),
        session_id: Some(session),
        cwd: None,
        codex_home: None,
        herdr_pane: None,
        place: None,
        last_seen_ms: 1,
    };
    let _: () = bus
        .raw
        .hset(
            bus.key("agents"),
            registration.name.as_str(),
            serde_json::to_string(&registration).expect("legacy diagnostic codec"),
        )
        .expect("negative legacy fixture");
    let message = Message {
        from: "source-fixture:work:sender"
            .parse()
            .expect("source address"),
        to: Target::Agent(registration.name.clone()),
        text: "original custody".into(),
        sent_at_ms: 1,
        forwarded: false,
        assignment: None,
    };
    let raw = serde_json::to_vec(&message).expect("original message");
    let entry = relay_core::receipts::InboxEntry::try_from(raw.as_slice()).expect("original bytes");
    bus.relay
        .requeue_front(&registration.name, &[entry.clone(), entry])
        .expect("actual queue originals");
    assert_eq!(
        bus.relay
            .pop_inbox_budget(
                &registration.name,
                std::num::NonZeroUsize::MIN,
                4096,
                Claim::new(Popper::Watcher)
            )
            .expect("actual inflight original")
            .messages
            .len(),
        1
    );
    (bus, registration, policy)
}
fn namespace(bus: &mut Bus) -> BTreeMap<String, Vec<u8>> {
    bus.keys()
        .into_iter()
        .map(|key| {
            let bytes = relay_test_support::canonical_dump(&mut bus.raw, &key);
            (key, bytes)
        })
        .collect()
}

#[test]
#[trace("FR-1575-AC-1", "FR-1575-AC-4", "FR-1576-AC-4")]
fn configured_identities_and_legacy_rows_cannot_allocate_local_or_foreign_observations() {
    let (mut bus, registration, _) = fixture("no-source-capability");
    let before = namespace(&mut bus);
    for host in [
        &registration.machine,
        &"unobserved-foreign".parse().expect("foreign host"),
    ] {
        assert!(
            matches!(bus.relay.begin_directory_observation(host), Err(relay_core::Error::Machine(ref rejection)) if rejection.code == RejectionCode::EvidenceUnknown)
        );
        assert_eq!(namespace(&mut bus), before);
    }
    assert!(
        bus.relay
            .agent(&registration.name)
            .expect("current authority read")
            .is_none()
    );
}

#[test]
#[trace("FR-1575-AC-1", "FR-1575-AC-4")]
fn caller_constructed_complete_coverage_never_creates_publication_or_absence_authority() {
    let (mut bus, registration, policy) = fixture("caller-coverage-refusal");
    let watcher = policy.watcher.clone().expect("expected watcher only");
    let topology = policy
        .topology_owner
        .clone()
        .expect("expected topology owner only");
    let subject = directory::publication_subject(&registration.machine, &watcher);
    let event_id = id("event", &watcher.id);
    let proof = EvidenceRef {
        identity: id("complete_topology", &topology.id),
        subject: subject.clone(),
        revision: 1,
        generation: None,
    };
    let deadline = Deadline::try_start(
        id("deadline", &watcher.id),
        subject.clone(),
        None,
        ClockPurpose::Publication,
        event_id.clone(),
        1,
        policy
            .publication_lease
            .clone()
            .expect("explicit fixture P13"),
        ClockEvidence {
            authority: policy.clock.clone().expect("clock binding"),
            domain: policy.clock_domain.clone().expect("clock domain"),
            now_ms: bus.relay.relay_now_ms().expect("actual Redis TIME"),
        },
    )
    .expect("bounded candidate clock");
    let event = directory::Event {
        identity: event_id,
        actor: Actor::Watcher,
        actor_identity: watcher.clone(),
        subject: subject.clone(),
        expected_revision: 0,
        model_revision: SPEC_REVISION.into(),
        input: directory::Input::DirectoryPublished(Box::new(directory::PublicationSnapshot {
            host: registration.machine.clone(),
            generation: 1,
            watcher: watcher.clone(),
            coverage: directory::Coverage::Complete {
                host: registration.machine.clone(),
                proof,
            },
            bindings: Vec::new(),
            deadline,
        })),
    };
    let source = directory::Evidence {
        observation: None,
        refresh_failure: None,
        publication_owner: None,
        actor: Some(AuthorityEvidence {
            reference: EvidenceRef {
                identity: id("authority_proof", &watcher.id),
                subject: subject.clone(),
                revision: 0,
                generation: None,
            },
            actor: watcher,
            role: Actor::Watcher,
            scope: subject,
        }),
        clock: None,
        observation_fence: Some(1),
        registrations: directory::RegistrationCut::Unavailable {
            gap: EvidenceGap {
                cause: "no_actual_owner_read".into(),
                owner: "negative fixture".into(),
                subject: None,
            },
        },
        references: Vec::new(),
    };
    let before = namespace(&mut bus);
    assert!(
        matches!(bus.relay.apply_directory(&event, &source, &policy), Err(relay_core::Error::Machine(ref rejection)) if rejection.code == RejectionCode::EvidenceUnknown)
    );
    assert_eq!(namespace(&mut bus), before);
    assert_eq!(
        bus.relay
            .inbox_len(&registration.name)
            .expect("original queued custody"),
        1
    );
}
