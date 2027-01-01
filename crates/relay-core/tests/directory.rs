//! Directory state machine refinement tests against real Redis.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test fixtures")]
use ix_trace_rs::trace;
use relay_core::{
    AgentName, DirectoryRead, HerdrPlaceIds, IdentityCommit, Message, Place, Registration, Target,
};
use relay_test_support::Bus;

fn registration(session: &str, tab: &str) -> Registration {
    let machine = "host-c".parse().unwrap();
    let session = session.parse().unwrap();
    Registration {
        name: AgentName::for_session(&machine, &session),
        machine,
        kind: "codex".into(),
        session_id: Some(session.clone()),
        cwd: None,
        codex_home: None,
        herdr_pane: Some("w1:p1".parse().unwrap()),
        place: Some(Place {
            workspace: "QSL".into(),
            tab: tab.into(),
            herdr_ids: Some(HerdrPlaceIds {
                workspace: "w1".parse().unwrap(),
                tab: "w1:t1".parse().unwrap(),
                pane: "w1:p1".parse().unwrap(),
                session_id: session,
                verified_at_ms: 1,
            }),
        }),
        last_seen_ms: 1,
    }
}
fn resolved(bus: &mut Bus) -> relay_core::DirectoryRecipient {
    let DirectoryRead::Unique(recipient) = bus
        .relay
        .directory_recipient(&"host-c:QSL:plan".parse().unwrap())
        .unwrap()
    else {
        panic!("unique expected")
    };
    *recipient
}
fn message(recipient: &relay_core::DirectoryRecipient) -> Message {
    Message {
        from: "host-b:IR:code".parse().unwrap(),
        to: Target::Agent(recipient.registration.name.clone()),
        text: "one-way network proof".into(),
        sent_at_ms: 1,
        forwarded: false,
        assignment: None,
    }
}
#[test]
fn fenced_enqueue_rejects_replacement_and_preserves_original_session_mail() {
    let Some(mut bus) = Bus::connect("directory-replacement") else {
        return;
    };
    let machine = "host-c".parse().unwrap();
    let old = registration("old-session", "plan");
    bus.relay
        .commit_identity(&IdentityCommit {
            registration: Some(old.clone()),
            ..Default::default()
        })
        .unwrap();
    let revision = bus.relay.begin_directory_observation(&machine).unwrap();
    assert!(
        bus.relay
            .publish_directory(&revision, &revision.event, std::slice::from_ref(&old))
            .unwrap()
    );
    let recipient = resolved(&mut bus);
    bus.relay
        .send_directory(&message(&recipient), &recipient)
        .unwrap();
    let new = registration("new-session", "plan");
    let revision = bus.relay.begin_directory_observation(&machine).unwrap();
    assert!(
        bus.relay
            .publish_directory(&revision, &revision.event, std::slice::from_ref(&new))
            .unwrap()
    );
    assert!(
        bus.relay
            .send_directory(&message(&recipient), &recipient)
            .is_err()
    );
    assert_eq!(bus.relay.inbox_len(&old.name).unwrap(), 1);
    assert_eq!(bus.relay.inbox_len(&new.name).unwrap(), 0);
    assert_eq!(bus.relay.log(0, 20).unwrap().len(), 1);
}
#[test]
fn delayed_and_replayed_publications_cannot_restore_expired_ownership() {
    let Some(mut bus) = Bus::connect("directory-fence") else {
        return;
    };
    let machine = "host-c".parse().unwrap();
    let old = bus.relay.begin_directory_observation(&machine).unwrap();
    let new = bus.relay.begin_directory_observation(&machine).unwrap();
    assert!(
        !bus.relay
            .publish_directory(&old, &old.event, &[registration("old", "plan")])
            .unwrap()
    );
    assert!(bus.relay.publish_directory(&new, &new.event, &[]).unwrap());
    assert!(
        !bus.relay
            .publish_directory(&new, &new.event, &[registration("replay", "plan")])
            .unwrap()
    );
    let _: i64 = redis::cmd("DEL")
        .arg(bus.key("directory:host-c"))
        .query(&mut bus.raw)
        .unwrap();
    assert!(
        !bus.relay
            .publish_directory(&new, &new.event, &[registration("replay", "plan")])
            .unwrap()
    );
    assert!(matches!(
        bus.relay
            .directory_recipient(&"host-c:QSL:plan".parse().unwrap())
            .unwrap(),
        DirectoryRead::Unavailable
    ));
}

#[trace("FR-036-AC-9")]
#[test]
fn socket_only_fallback_does_not_replace_a_snapshot_published_after_the_absence_check() {
    let Some(mut bus) = Bus::connect("directory-fallback-if-absent") else {
        return;
    };
    let machine = "host-c".parse().unwrap();
    let complete = registration("layout-session", "plan");
    let fallback = registration("socket-session", "plan");
    let complete_revision = bus.relay.begin_directory_observation(&machine).unwrap();
    assert!(
        bus.relay
            .publish_directory(
                &complete_revision,
                &complete_revision.event,
                std::slice::from_ref(&complete)
            )
            .unwrap()
    );

    // Simulate a complete layout observation publishing after the watcher checked
    // for a directory snapshot but before its socket-only fallback reaches Redis.
    let fallback_revision = bus.relay.begin_directory_observation(&machine).unwrap();
    assert!(
        !bus.relay
            .publish_directory_if_absent(
                &machine,
                fallback_revision,
                std::slice::from_ref(&fallback)
            )
            .unwrap()
    );
    assert_eq!(
        bus.relay.directory_entries(&machine).unwrap().unwrap(),
        vec![complete]
    );
}

#[test]
fn expired_or_ambiguous_directory_does_not_route_even_with_a_registry_record() {
    let Some(mut bus) = Bus::connect("directory-ambiguity-expiry") else {
        return;
    };
    let machine = "host-c".parse().unwrap();
    let one = registration("one", "plan");
    let two = registration("two", "plan");
    let revision = bus.relay.begin_directory_observation(&machine).unwrap();
    bus.relay
        .publish_directory(&revision, &revision.event, &[one.clone(), two])
        .unwrap();
    assert!(matches!(
        bus.relay
            .directory_recipient(&"host-c:QSL:plan".parse().unwrap())
            .unwrap(),
        DirectoryRead::Ambiguous
    ));
    let revision = bus.relay.begin_directory_observation(&machine).unwrap();
    bus.relay
        .publish_directory(&revision, &revision.event, &[one])
        .unwrap();
    let recipient = resolved(&mut bus);
    let _: bool = redis::cmd("PEXPIRE")
        .arg(bus.key("directory:host-c"))
        .arg(1)
        .query(&mut bus.raw)
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(10));
    assert!(
        bus.relay
            .send_directory(&message(&recipient), &recipient)
            .is_err()
    );
    assert!(bus.relay.log(0, 20).unwrap().is_empty());
}
#[test]
fn wrong_log_type_never_leaves_a_partial_enqueue() {
    let Some(mut bus) = Bus::connect("directory-wrong-type") else {
        return;
    };
    let machine = "host-c".parse().unwrap();
    let revision = bus.relay.begin_directory_observation(&machine).unwrap();
    bus.relay
        .publish_directory(&revision, &revision.event, &[registration("one", "plan")])
        .unwrap();
    let recipient = resolved(&mut bus);
    let _: () = redis::cmd("SET")
        .arg(bus.key("log"))
        .arg("bad")
        .query(&mut bus.raw)
        .unwrap();
    assert!(
        bus.relay
            .send_directory(&message(&recipient), &recipient)
            .is_err()
    );
    assert_eq!(
        bus.relay.inbox_len(&recipient.registration.name).unwrap(),
        0
    );
}
