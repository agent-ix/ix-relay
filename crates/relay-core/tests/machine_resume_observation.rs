//! Controlled owner/source component proofs, not a native provider qualification.
#![expect(clippy::expect_used, reason = "isolated contract assertions")]

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use ix_trace_rs::trace;
use redis::Commands;
use relay_core::{
    AgentName, Claim, HerdrPlaceIds, Message, Place, Popper, Registration, Relay, Target,
    machine::{EvidenceGap, RejectionCode},
    native_start::{RegistrationAdmission, RegistrationObservation, RegistrationOwnerPort},
    registration::State,
    work::WorkBinding,
};
use relay_test_support::{
    Bus,
    registration::{QualifiedRegistry, RegistryOwner, policies},
};
use uuid::Uuid;

#[path = "fixtures/machine_fault.rs"]
mod machine_fault;

fn setup(label: &str) -> (Bus, QualifiedRegistry, WorkBinding, Place) {
    std::env::var("IX_RELAY_TEST_URL").expect("explicit disposable Redis required");
    let mut bus = Bus::connect(label).expect("isolated Redis");
    bus.prefix = format!(
        "test:machine-adapters:resume-observation:{}:",
        Uuid::new_v4()
    );
    let host = "resume-fixture".parse().expect("host");
    let registry = QualifiedRegistry::new(host);
    bus.relay = registry.configure(bus.another_connection());
    let session = "same-native-thread".parse().expect("session");
    let place = Place {
        workspace: "work".into(),
        tab: "code".into(),
        herdr_ids: Some(HerdrPlaceIds {
            workspace: "w1".parse().expect("workspace"),
            tab: "w1:t1".parse().expect("tab"),
            pane: "w1:p1".parse().expect("pane"),
            session_id: session,
            verified_at_ms: 1,
        }),
    };
    let ids = place
        .herdr_ids
        .as_ref()
        .expect("independent location facts");
    let association = relay_core::directory_observation::SourceAssociation {
        domain: relay_core::directory_observation::SourceDomain::Herdr,
        session: ids.session_id.clone(),
        address: "resume-fixture:work:code".parse().expect("address"),
        pane: Some(relay_core::registration::PaneLocator {
            machine: "resume-fixture".parse().expect("host"),
            workspace: ids.workspace.clone(),
            tab: ids.tab.clone(),
            pane: ids.pane.clone(),
        }),
    };
    let registration = Registration {
        name: AgentName::for_session(&"resume-fixture".parse().expect("host"), &ids.session_id),
        machine: "resume-fixture".parse().expect("host"),
        kind: "codex".into(),
        session_id: Some(ids.session_id.clone()),
        cwd: None,
        codex_home: None,
        herdr_pane: Some(ids.pane.clone()),
        place: Some(place.clone()),
        last_seen_ms: 1,
    };
    let record = registry.admit(registration, association, None);
    registry.enroll(&mut bus.relay, &record);
    let observed = WorkBinding {
        machine: "resume-fixture".parse().expect("host"),
        address: "resume-fixture:work:code".into(),
        kind: "codex".into(),
        pane: ids.pane.clone(),
        session: ids.session_id.clone(),
        process_id: 771,
    };
    (bus, registry, observed, place)
}

fn authority(bus: &mut Bus) -> BTreeMap<String, Vec<u8>> {
    bus.raw
        .hgetall(bus.key("machine-authority:v2"))
        .expect("exact authority bytes")
}

fn originals(bus: &mut Bus, observed: &WorkBinding) -> BTreeMap<String, Vec<u8>> {
    let queue = AgentName::for_session(&observed.machine, &observed.session);
    let message = Message {
        from: "resume-fixture:work:sender".parse().expect("sender"),
        to: Target::Agent(queue.clone()),
        text: "retained original".into(),
        sent_at_ms: 1,
        forwarded: false,
        assignment: None,
    };
    let raw = serde_json::to_vec(&message).expect("shared message codec");
    let entry = relay_core::receipts::InboxEntry::try_from(raw.as_slice()).expect("entry");
    bus.relay
        .requeue_front(&queue, &[entry.clone(), entry])
        .expect("actual originals");
    assert_eq!(
        bus.relay
            .pop_inbox_budget(
                &queue,
                std::num::NonZeroUsize::MIN,
                4096,
                Claim::new(Popper::Watcher)
            )
            .expect("actual in-flight original")
            .messages
            .len(),
        1
    );
    custody(bus)
}

fn custody(bus: &mut Bus) -> BTreeMap<String, Vec<u8>> {
    bus.keys()
        .into_iter()
        .filter(|key| key.contains("inbox:") || key.contains("inflight:"))
        .map(|key| {
            let bytes = relay_test_support::canonical_dump(&mut bus.raw, &key);
            (key, bytes)
        })
        .collect()
}

#[test]
#[trace("FR-078-AC-9", "FR-1576-AC-1", "FR-1576-AC-4", "FR-1575-AC-4")]
fn unchanged_resume_qualifies_existing_proof_without_any_move_renewal_or_publication() {
    let (mut bus, registry, observed, mut place) = setup("unchanged-resume");
    let queue = AgentName::for_session(&observed.machine, &observed.session);
    let original = bus
        .relay
        .current_registration(&queue)
        .expect("current read")
        .expect("normal Live");
    let mail = originals(&mut bus, &observed);
    let before = authority(&mut bus);
    place
        .herdr_ids
        .as_mut()
        .expect("source coordinates")
        .verified_at_ms += 1;
    for _ in 0..2 {
        let current = bus
            .relay
            .observe_scoped_codex_resume(&observed, &place)
            .expect("qualified unchanged observation")
            .expect("same eligible binding");
        assert_eq!(current.binding, original.binding);
        assert_eq!(current.metadata, original.metadata);
        assert_eq!(current.evidence, original.evidence);
        assert!(current.observed.now_ms >= original.observed.now_ms);
        assert!(current.observed.now_ms <= bus.relay.relay_now_ms().expect("actual read clock"));
        assert_eq!(
            authority(&mut bus),
            before,
            "no original, effect, deadline or lifecycle write"
        );
        assert_eq!(custody(&mut bus), mail);
    }
    assert!(matches!(
        bus.relay
            .directory_recipient(&original.binding.address)
            .expect("real unresolved lookup"),
        relay_core::DirectoryRead::Unavailable
    ));
    registry.publish(&mut bus.relay, std::slice::from_ref(&original.metadata));
    assert!(
        matches!(bus.relay.directory_recipient(&original.binding.address).expect("real owning publication"), relay_core::DirectoryRead::Unique(proof) if proof.proof.binding.as_ref() == Some(&original.binding))
    );
}

struct BrokenSource {
    owner: Arc<RegistryOwner>,
    foreign: bool,
}
impl RegistrationOwnerPort for BrokenSource {
    fn qualify(
        &self,
        observation: &RegistrationObservation,
        current: Option<&State>,
    ) -> Result<RegistrationAdmission, EvidenceGap> {
        let mut admission = self.owner.qualify(observation, current)?;
        if self.foreign {
            admission
                .evidence
                .topology
                .as_mut()
                .expect("independent source topology")
                .reference
                .identity
                .issuer = "foreign-topology-owner".into();
        } else {
            admission.evidence.native = None;
        }
        Ok(admission)
    }
}

#[test]
#[trace("FR-078-AC-9", "FR-1576-AC-4")]
fn unchanged_resume_missing_or_foreign_owner_proof_never_becomes_eligibility() {
    for foreign in [false, true] {
        let (mut bus, registry, observed, place) = setup("unchanged-refusal");
        let mail = originals(&mut bus, &observed);
        let before = authority(&mut bus);
        let mut refusing = registry
            .configure(bus.another_connection())
            .with_registration_owner(Arc::new(BrokenSource {
                owner: registry.owner.clone(),
                foreign,
            }));
        assert!(
            matches!(refusing.observe_scoped_codex_resume(&observed, &place), Err(relay_core::Error::Machine(ref refusal)) if refusal.code == RejectionCode::EvidenceUnknown)
        );
        assert_eq!(authority(&mut bus), before);
        assert_eq!(custody(&mut bus), mail);
        let mut unavailable = Relay::connect(&bus.url, Duration::from_secs(3))
            .expect("default owner client")
            .with_prefix(&bus.prefix)
            .with_machine_policies(policies());
        assert!(
            matches!(unavailable.observe_scoped_codex_resume(&observed, &place), Err(relay_core::Error::Machine(ref refusal)) if refusal.code == RejectionCode::EvidenceUnknown)
        );
        assert_eq!(authority(&mut bus), before);
    }
}

#[test]
#[trace("FR-078-AC-9", "FR-1576-AC-2", "FR-1576-AC-4")]
fn unchanged_resume_compares_its_exact_current_cut_at_the_final_read_confirmation() {
    let (mut bus, registry, observed, place) = setup("unchanged-cut-race");
    let queue = AgentName::for_session(&observed.machine, &observed.session);
    let before = bus
        .relay
        .current_registration(&queue)
        .expect("current read")
        .expect("Live");
    let mail = originals(&mut bus, &observed);
    let (guarded, fault) = machine_fault::intercept(
        &bus.url,
        &bus.prefix,
        machine_fault::Fault::PauseBeforeProtectedHandoff,
    );
    let mut guarded = registry.configure(guarded);
    let handle = std::thread::spawn(move || {
        let result = guarded.observe_scoped_codex_resume(&observed, &place);
        drop(guarded);
        result
    });
    fault.wait_paused();
    assert!(
        bus.relay
            .touch_last_seen(&queue, before.metadata.last_seen_ms, 0)
            .expect("independently qualified actual T06")
    );
    let winner = authority(&mut bus);
    fault.release();
    assert!(matches!(
        handle.join().expect("owned observer thread"),
        Err(relay_core::Error::HandoffRejected(_))
    ));
    let report = fault.finish();
    assert_eq!(report.commits, 1);
    assert_eq!(report.reply, 0);
    assert_eq!(
        authority(&mut bus),
        winner,
        "losing read creates no partial original or effect"
    );
    assert_eq!(custody(&mut bus), mail);
}
