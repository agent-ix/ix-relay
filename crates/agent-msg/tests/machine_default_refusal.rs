//! Actual default CLI boundaries cannot promote topology labels into owner proof.
#![allow(clippy::expect_used, reason = "isolated component assertions")]

mod support;

use std::{collections::BTreeMap, num::NonZeroUsize};

use ix_trace_rs::trace;
use relay_core::{AgentName, Claim, Message, Popper, Target};
use relay_test_support::Bus;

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
#[trace(
    "FR-1575-AC-1",
    "FR-1575-AC-4",
    "FR-1576-AC-1",
    "FR-1576-AC-4",
    "FR-010-AC-9"
)]
fn default_subprocess_refuses_unqualified_registration_and_send_without_promoting_custody() {
    std::env::var("IX_RELAY_TEST_URL").expect("explicit disposable Redis is required");
    let mut bus = Bus::connect("machine-default-cli").expect("isolated Redis connection");
    let queue = AgentName::for_session(
        &"hub".parse().expect("host"),
        &"s1".parse().expect("native session"),
    );
    let message = Message {
        from: "hub:EA:sender".parse().expect("sender address"),
        to: Target::Agent(queue.clone()),
        text: "retained original custody".into(),
        sent_at_ms: 1,
        forwarded: false,
        assignment: None,
    };
    let raw = serde_json::to_vec(&message).expect("shared original codec");
    let entry = relay_core::receipts::InboxEntry::try_from(raw.as_slice()).expect("original entry");
    bus.relay
        .requeue_front(&queue, &[entry.clone(), entry])
        .expect("public original producer");
    assert_eq!(
        bus.relay
            .pop_inbox_budget(&queue, NonZeroUsize::MIN, 4096, Claim::new(Popper::Watcher))
            .expect("public in-flight producer")
            .messages
            .len(),
        1
    );
    let originals = custody(&mut bus);
    for (args, warning) in [
        (vec!["register"], false),
        (vec!["send", "hub:EA:code", "must not queue"], false),
        (
            vec!["send", "hub:EA:code", "check [cut and `unfinished"],
            true,
        ),
    ] {
        let mut command = support::base_cmd(&args, Some("hub:EA:code"));
        command
            .env("IX_RELAY_URL", &bus.url)
            .env("IX_RELAY_PREFIX", &bus.prefix);
        let result = support::run(command, "");
        assert_ne!(result.status, 0, "default CLI cannot acquire owner policy");
        assert!(
            result.stderr.contains("EvidenceUnknown"),
            "{}",
            result.stderr
        );
        if warning {
            assert!(
                result.stderr.contains("warning") && result.stderr.contains("--file"),
                "{}",
                result.stderr
            );
        }
        assert!(!result.stdout.contains("queued for"));
        assert_eq!(custody(&mut bus), originals);
        assert!(bus.relay.agent(&queue).expect("current M16 read").is_none());
        assert!(
            bus.relay
                .agents()
                .expect("owning inventory")
                .registrations
                .is_empty()
        );
        assert_eq!(
            bus.relay
                .probe_session(&"s1".parse().expect("session"))
                .expect("session cache read")
                .name,
            None
        );
    }
    let key = bus.key("machine-authority:v2");
    let fields: BTreeMap<String, String> = redis::cmd("HGETALL")
        .arg(key)
        .query(&mut bus.raw)
        .expect("original refusal ledger");
    assert!(
        !fields.is_empty(),
        "registration refusal has a durable original"
    );
    for (field, raw) in fields {
        assert!(
            field.starts_with("event/"),
            "no lifecycle/index/publication/outbox projection: {field}"
        );
        let stored: serde_json::Value = serde_json::from_str(&raw).expect("owning stored codec");
        assert_eq!(stored["schema"], 3);
        let refusal: relay_core::machine::Rejection =
            serde_json::from_value(stored["value"]["committed"]["result"]["Err"].clone())
                .expect("typed original refusal");
        assert_eq!(
            refusal.code,
            relay_core::machine::RejectionCode::EvidenceUnknown
        );
    }
}
