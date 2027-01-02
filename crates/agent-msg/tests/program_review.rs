//! Default executable refusals and independent program-review codecs.
//! Qualified normal-dispatch positives live in `program_command_tests`.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test assertions fail the test"
)]

mod support;

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use ix_trace_rs::trace;
use redis::Commands;
use relay_core::{Registration, Relay};

fn test_url() -> Option<String> {
    let Ok(url) = std::env::var("IX_RELAY_TEST_URL") else {
        eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
        return None;
    };
    Some(url)
}

fn assert_json_keys(value: &serde_json::Value, expected: &[&str]) {
    assert_eq!(
        value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<BTreeSet<_>>(),
        expected.iter().copied().collect()
    );
}

#[test]
#[trace("FR-008-AC-7", "FR-1576-AC-4")]
fn unplaced_registration_codec_preserves_evidence_without_default_authority() {
    let Some(url) = test_url() else {
        return;
    };
    let prefix = format!("test:{}:who-evidence:", std::process::id());
    let registration = Registration {
        name: "historical-session".parse().unwrap(),
        machine: "hub".parse().unwrap(),
        kind: "codex".into(),
        session_id: Some("closed-session".parse().unwrap()),
        cwd: None,
        codex_home: None,
        herdr_pane: Some("w1:p1".parse().unwrap()),
        place: None,
        last_seen_ms: 1,
    };
    let encoded = serde_json::to_string(&registration).unwrap();
    let decoded: Registration = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded, registration);
    assert!(decoded.place.is_none());
    assert_eq!(
        decoded.session_id.as_ref().unwrap().as_str(),
        "closed-session"
    );
    let mut raw = redis::Client::open(url.as_str())
        .unwrap()
        .get_connection()
        .unwrap();
    let key = format!("{prefix}agents");
    let _: () = raw
        .hset(&key, registration.name.as_str(), &encoded)
        .unwrap();
    let _: () = raw.hset(&key, "corrupt", "{broken-json").unwrap();
    let before: BTreeMap<String, String> = raw.hgetall(&key).unwrap();
    let result = support::agent_msg(
        &["who", "--json"],
        Some("hub:EA:code"),
        Some(&url),
        Some(&prefix),
        "",
    );
    assert_eq!(result.status, 0, "{}", result.stderr);
    let document: serde_json::Value = serde_json::from_str(&result.stdout).unwrap();
    assert_json_keys(&document, &["registrations", "pauses"]);
    assert_eq!(document["registrations"], serde_json::json!([]));
    assert_eq!(document["pauses"], serde_json::json!([]));
    assert_eq!(
        raw.hgetall::<_, BTreeMap<String, String>>(&key).unwrap(),
        before
    );
    let mut relay = Relay::connect(&url, Duration::from_secs(2))
        .unwrap()
        .with_prefix(prefix);
    assert!(relay.agent(&registration.name).unwrap().is_none());
    assert!(relay.agents().unwrap().registrations.is_empty());
}

#[test]
#[trace("FR-1576-AC-4", "FR-056-AC-1")]
fn default_program_commands_refuse_unqualified_enrollment_and_preserve_custody() {
    let Some(url) = test_url() else {
        return;
    };
    let prefix = format!(
        "test:{}:program-review-default-refusal:",
        std::process::id()
    );
    let mut raw = redis::Client::open(url.as_str())
        .unwrap()
        .get_connection()
        .unwrap();
    for args in [
        vec!["register"],
        vec!["status-request", "all"],
        vec![
            "status-reply",
            "request-1",
            "--state",
            "idle",
            "--spare-coder-slots",
            "0",
        ],
    ] {
        let result = support::agent_msg(&args, Some("hub:EA:code"), Some(&url), Some(&prefix), "");
        assert_ne!(
            result.status, 0,
            "{args:?} accepted default/native-v1 authority"
        );
        assert!(
            result.stderr.contains("EvidenceUnknown"),
            "{args:?}: {}",
            result.stderr
        );
        assert!(
            result.stdout.is_empty(),
            "a refusal must not report an accepted request or reply"
        );
        let keys: Vec<String> = raw.keys(format!("{prefix}*")).unwrap();
        assert!(
            keys.iter().all(|key| !key.contains("inbox:")
                && !key.contains("inflight:")
                && !key.contains("receipt-meta")),
            "{args:?}: {keys:?}"
        );
    }
    let mut relay = Relay::connect(&url, Duration::from_secs(2))
        .unwrap()
        .with_prefix(prefix);
    assert!(relay.log(0, 10).unwrap().is_empty());
    assert!(relay.agents().unwrap().registrations.is_empty());
}

#[test]
#[trace("FR-056-AC-3")]
fn status_reply_argument_codecs_refuse_missing_and_invalid_required_fields() {
    for args in [
        vec!["status-reply", "request-1", "--spare-coder-slots", "0"],
        vec!["status-reply", "request-1", "--state", "active"],
        vec![
            "status-reply",
            "request-1",
            "--state",
            "unknown",
            "--spare-coder-slots",
            "0",
        ],
    ] {
        let result = support::agent_msg(&args, None, None, None, "");
        assert_ne!(result.status, 0, "{args:?}");
        assert!(
            result.stderr.contains("required") || result.stderr.contains("invalid value"),
            "{}",
            result.stderr
        );
        assert!(result.stdout.is_empty());
    }
}
