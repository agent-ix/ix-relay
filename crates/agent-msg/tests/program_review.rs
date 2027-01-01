//! FR-056 through FR-058 and FR-076: the program review status, lane scope, server and lane pause
//! CLI contracts.
//! Redis-backed commands skip when `IX_RELAY_TEST_URL` is unset.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a failed unwrap/expect is the failure signal"
)]

mod support;

use std::time::Duration;
use std::{collections::BTreeSet, num::NonZeroUsize};

use ix_trace_rs::trace;
use relay_core::{LaneScope, Place, Registration, Relay, ScopeRef, ScopeRefKind};

fn test_url() -> Option<String> {
    let Ok(url) = std::env::var("IX_RELAY_TEST_URL") else {
        eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
        return None;
    };
    Some(url)
}

fn run(args: &[&str], name: &str, url: &str, prefix: &str) -> support::Run {
    support::agent_msg(args, Some(name), Some(url), Some(prefix), "")
}

fn assert_success(result: &support::Run, args: &[&str]) {
    assert_eq!(
        result.status, 0,
        "agent-msg {args:?} failed: {}",
        result.stderr
    );
}

fn assert_json_keys(value: &serde_json::Value, expected: &[&str]) {
    let actual = value
        .as_object()
        .expect("JSON value is an object")
        .keys()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    assert_eq!(actual, expected.iter().copied().collect());
}

#[test]
#[trace("FR-008-AC-4")]
fn who_json_preserves_unplaced_registration_evidence_without_mutation() {
    use redis::Commands;
    let Some(url) = test_url() else { return };
    let prefix = format!("test:{}:who-evidence:", std::process::id());
    let mut relay = Relay::connect(&url, Duration::from_secs(2))
        .unwrap()
        .with_prefix(prefix.clone());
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
    relay.register(&registration).unwrap();
    let mut raw = redis::Client::open(url.as_str())
        .unwrap()
        .get_connection()
        .unwrap();
    let key = format!("{prefix}agents");
    let _: () = raw.hset(&key, "corrupt", "{broken-json").unwrap();
    let raw_before: std::collections::BTreeMap<String, String> = raw.hgetall(&key).unwrap();
    let before = relay.agents().unwrap().registrations;
    let args = ["who", "--json"];
    let result = run(&args, "hub:EA:code", &url, &prefix);
    assert_success(&result, &args);
    assert!(result.stderr.contains("corrupt"));
    let document: serde_json::Value = serde_json::from_str(&result.stdout).unwrap();
    assert_json_keys(&document, &["registrations", "pauses"]);
    assert_eq!(document["pauses"], serde_json::json!([]));
    let listed: Vec<Registration> =
        serde_json::from_value(document["registrations"].clone()).unwrap();
    assert_eq!(listed, before);
    assert_eq!(listed[0].place, None);
    assert_eq!(
        listed[0].session_id.as_ref().unwrap().as_str(),
        "closed-session"
    );
    assert_eq!(relay.agents().unwrap().registrations, before);
    let raw_after: std::collections::BTreeMap<String, String> = raw.hgetall(&key).unwrap();
    assert_eq!(raw_after, raw_before);
}

/// Trace: FR-056-AC-1, FR-056-AC-2, FR-056-AC-3, FR-056-AC-4, FR-056-AC-5, FR-056-AC-7
#[test]
#[trace("FR-056-AC-1")]
fn tc_056_status_commands_parse_arguments_and_report_the_collection_contract() {
    let Some(url) = test_url() else { return };
    let prefix = format!("test:{}:program-review-status:", std::process::id());
    for name in ["hub:EA:code", "hub:EA:sender"] {
        let result = run(&["register"], name, &url, &prefix);
        assert_success(&result, &["register"]);
    }

    let mut relay = Relay::connect(&url, Duration::from_secs(2))
        .unwrap()
        .with_prefix(prefix.clone());
    relay
        .register(&Registration {
            name: "review-lane".parse().unwrap(),
            machine: "hub".parse().unwrap(),
            kind: "codex".into(),
            session_id: Some("review-lane-session".parse().unwrap()),
            cwd: None,
            codex_home: None,
            herdr_pane: None,
            place: Some(Place {
                workspace: "EA".into(),
                tab: "review".into(),
                herdr_ids: None,
            }),
            last_seen_ms: 1,
        })
        .unwrap();
    let hub: relay_core::MachineName = "hub".parse().unwrap();
    let code_name = relay_core::AgentName::for_session(&hub, &"s1".parse().unwrap());
    let live_code = relay
        .agent(&code_name)
        .unwrap()
        .expect("registered code lead");
    let revision = relay.begin_directory_observation(&hub).unwrap();
    relay
        .publish_directory(&revision, &revision.event, &[live_code])
        .unwrap();

    for target in ["hub:EA:missing", "hub:EA:code,hub:EA:code", "hub:EA:sender"] {
        let args = ["status-request", target];
        let refused = run(&args, "hub:EA:sender", &url, &prefix);
        assert_ne!(refused.status, 0, "target {target:?} was accepted");
        assert!(
            !refused.stderr.is_empty(),
            "target {target:?}: {}",
            refused.stderr
        );
    }

    let all_args = ["status-request", "all"];
    let all_result = run(&all_args, "hub:EA:sender", &url, &prefix);
    assert_success(&all_result, &all_args);
    let all: serde_json::Value = serde_json::from_str(all_result.stdout.trim()).unwrap();
    assert_json_keys(
        &all,
        &["request_id", "created_at_ms", "requested", "deliveries"],
    );
    assert!(all["created_at_ms"].as_u64().is_some());
    let all_request_id = all["request_id"].as_str().expect("request id");
    assert!((1..=64).contains(&all_request_id.len()));
    assert!(
        all_request_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    );
    let sender_name = relay_core::AgentName::for_session(&hub, &"sender-session".parse().unwrap());
    let all_requested = all["requested"].as_array().unwrap();
    assert!(all_requested.len() <= 128);
    assert_eq!(all_requested.len(), 1);
    assert!(!all_requested.contains(&serde_json::json!("review-lane")));
    assert!(all_requested.contains(&serde_json::json!(code_name.as_str())));
    assert!(!all_requested.contains(&serde_json::json!(sender_name.as_str())));
    assert!(
        all["deliveries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|delivery| delivery["outcome"] == "queued")
    );
    for delivery in all["deliveries"].as_array().unwrap() {
        assert_json_keys(delivery, &["agent", "outcome"]);
        assert!(delivery["agent"].as_str().is_some());
        assert!(delivery["outcome"].as_str().is_some());
    }
    let review_lane: relay_core::AgentName = "review-lane".parse().unwrap();
    let notice = relay
        .pop_inbox(&code_name, NonZeroUsize::new(1).unwrap())
        .unwrap();
    let message = notice.messages.first().expect("one queued status notice");
    assert!(message.text.contains(all_request_id), "{}", message.text);
    assert!(
        message
            .text
            .contains(&format!("agent-msg status-reply {all_request_id}")),
        "{}",
        message.text
    );

    let requested_args = ["status-request", "hub:EA:code"];
    let requested = run(&requested_args, "hub:EA:sender", &url, &prefix);
    assert_success(&requested, &requested_args);
    let request: serde_json::Value = serde_json::from_str(requested.stdout.trim()).unwrap();
    let request_id = request["request_id"].as_str().expect("request id");
    let requested_lane = request["requested"][0].as_str().expect("requested lane");
    assert!(!requested_lane.is_empty());
    assert_eq!(request["deliveries"][0]["outcome"], "queued");
    let request_notice = relay
        .pop_inbox(&code_name, NonZeroUsize::new(1).unwrap())
        .unwrap();
    assert_eq!(request_notice.messages.len(), 1);
    assert!(request_notice.messages[0].text.contains(request_id));

    let reviewer_request_args = ["status-request", "review-lane"];
    let reviewer_request = run(&reviewer_request_args, "hub:EA:sender", &url, &prefix);
    assert_success(&reviewer_request, &reviewer_request_args);
    let reviewer_request_report: serde_json::Value =
        serde_json::from_str(reviewer_request.stdout.trim()).unwrap();
    let reviewer_request_id = reviewer_request_report["request_id"]
        .as_str()
        .expect("reviewer request id");
    let reviewer_notice = relay
        .pop_inbox(&review_lane, NonZeroUsize::new(1).unwrap())
        .unwrap();
    assert_eq!(reviewer_notice.messages.len(), 1);
    assert!(
        reviewer_notice.messages[0]
            .text
            .contains(reviewer_request_id)
    );
    assert!(
        reviewer_notice.messages[0]
            .text
            .contains(&format!("agent-msg status-reply {reviewer_request_id}"))
    );
    let unrequested_args = [
        "status-reply",
        reviewer_request_id,
        "--state",
        "idle",
        "--spare-coder-slots",
        "1",
    ];
    let unrequested = run(&unrequested_args, "hub:EA:code", &url, &prefix);
    assert_ne!(unrequested.status, 0);
    assert!(!unrequested.stderr.is_empty(), "{}", unrequested.stderr);

    let replies_args = ["status-replies", request_id];
    let partial = run(&replies_args, "hub:EA:sender", &url, &prefix);
    assert_success(&partial, &replies_args);
    let partial_report: serde_json::Value = serde_json::from_str(partial.stdout.trim()).unwrap();
    assert_eq!(partial_report["request_id"], request_id);
    assert_eq!(
        partial_report["requested"],
        serde_json::json!([requested_lane])
    );
    assert_eq!(partial_report["replies"], serde_json::json!([]));
    assert_eq!(
        partial_report["nonresponders"],
        serde_json::json!([requested_lane])
    );

    let reply_args = [
        "status-reply",
        request_id,
        "--ticket",
        "SWM-107",
        "--pull-request",
        "https://github.com/agent-ix/ix-relay/pull/26",
        "--blocker-ticket",
        "SWM-109",
        "--state",
        "active",
        "--spare-coder-slots",
        "2",
        "--owner-decision",
        "send lane-a review now",
    ];
    assert_eq!(relay.inbox_len(&code_name).unwrap(), 0);
    assert_eq!(relay.inbox_len(&review_lane).unwrap(), 0);
    let first = run(&reply_args, "hub:EA:code", &url, &prefix);
    assert_success(&first, &reply_args);
    assert_eq!(first.stdout.trim(), "reply recorded");
    assert_eq!(relay.inbox_len(&code_name).unwrap(), 0);
    assert_eq!(relay.inbox_len(&review_lane).unwrap(), 0);

    let changed_reply_args = [
        "status-reply",
        request_id,
        "--ticket",
        "SWM-999",
        "--state",
        "blocked",
        "--spare-coder-slots",
        "0",
    ];
    let changed_duplicate = run(&changed_reply_args, "hub:EA:code", &url, &prefix);
    assert_success(&changed_duplicate, &changed_reply_args);
    assert_eq!(
        changed_duplicate.stdout.trim(),
        "reply already recorded; the first reply was kept"
    );

    let collected = run(&replies_args, "hub:EA:sender", &url, &prefix);
    assert_success(&collected, &replies_args);
    let report: serde_json::Value = serde_json::from_str(collected.stdout.trim()).unwrap();
    assert_eq!(report["request_id"], request_id);
    assert_eq!(report["requested"], serde_json::json!([requested_lane]));
    assert_eq!(report["nonresponders"], serde_json::json!([]));
    assert_eq!(report["replies"].as_array().unwrap().len(), 1);
    assert_json_keys(
        &report,
        &[
            "request_id",
            "created_at_ms",
            "requested",
            "replies",
            "nonresponders",
        ],
    );
    assert!(report["created_at_ms"].as_u64().is_some());
    let reply = &report["replies"][0];
    assert_json_keys(
        reply,
        &[
            "request_id",
            "agent",
            "tickets",
            "pull_requests",
            "blocker_ticket_ids",
            "lane_state",
            "spare_coder_slots",
            "owner_decisions",
            "submitted_at_ms",
        ],
    );
    for list in [
        "tickets",
        "pull_requests",
        "blocker_ticket_ids",
        "owner_decisions",
    ] {
        assert!(reply[list].as_array().is_some());
        assert!(reply[list].as_array().unwrap().len() <= 64);
        assert!(
            reply[list]
                .as_array()
                .unwrap()
                .iter()
                .all(serde_json::Value::is_string)
        );
    }
    assert_eq!(reply["blocker_ticket_ids"][0], "SWM-109");
    assert_eq!(reply["spare_coder_slots"], 2);
    assert_eq!(reply["owner_decisions"][0], "send lane-a review now");
    assert!(reply["submitted_at_ms"].as_u64().is_some());
    assert_eq!(report["replies"][0]["tickets"][0], "SWM-107");
    assert_eq!(report["replies"][0]["lane_state"], "active");

    let minimal_request_args = ["status-request", "hub:EA:code"];
    let minimal_request = run(&minimal_request_args, "hub:EA:sender", &url, &prefix);
    assert_success(&minimal_request, &minimal_request_args);
    let minimal_request: serde_json::Value =
        serde_json::from_str(minimal_request.stdout.trim()).unwrap();
    let minimal_request_id = minimal_request["request_id"].as_str().unwrap();
    let minimal_notice = relay
        .pop_inbox(&code_name, NonZeroUsize::new(1).unwrap())
        .unwrap();
    assert_eq!(minimal_notice.messages.len(), 1);
    let minimal_reply_args = [
        "status-reply",
        minimal_request_id,
        "--state",
        "idle",
        "--spare-coder-slots",
        "0",
    ];
    let minimal_reply = run(&minimal_reply_args, "hub:EA:code", &url, &prefix);
    assert_success(&minimal_reply, &minimal_reply_args);
    let minimal_collection_args = ["status-replies", minimal_request_id];
    let minimal_collection = run(&minimal_collection_args, "hub:EA:sender", &url, &prefix);
    assert_success(&minimal_collection, &minimal_collection_args);
    let minimal_report: serde_json::Value =
        serde_json::from_str(minimal_collection.stdout.trim()).unwrap();
    for list in [
        "tickets",
        "pull_requests",
        "blocker_ticket_ids",
        "owner_decisions",
    ] {
        assert_eq!(minimal_report["replies"][0][list], serde_json::json!([]));
    }

    let empty_prefix = format!("test:{}:program-review-empty:", std::process::id());
    let empty_sender = run(&["register"], "hub:EA:code", &url, &empty_prefix);
    assert_success(&empty_sender, &["register"]);
    let empty_request_args = ["status-request", "all"];
    let empty_request = run(&empty_request_args, "hub:EA:code", &url, &empty_prefix);
    assert_success(&empty_request, &empty_request_args);
    let empty_request: serde_json::Value =
        serde_json::from_str(empty_request.stdout.trim()).unwrap();
    assert_json_keys(
        &empty_request,
        &["request_id", "created_at_ms", "requested", "deliveries"],
    );
    assert_eq!(empty_request["requested"], serde_json::json!([]));
    assert_eq!(empty_request["deliveries"], serde_json::json!([]));
    let empty_request_id = empty_request["request_id"].as_str().unwrap();
    let empty_collection_args = ["status-replies", empty_request_id];
    let empty_collection = run(&empty_collection_args, "hub:EA:code", &url, &empty_prefix);
    assert_success(&empty_collection, &empty_collection_args);
    let empty_collection: serde_json::Value =
        serde_json::from_str(empty_collection.stdout.trim()).unwrap();
    assert_json_keys(
        &empty_collection,
        &[
            "request_id",
            "created_at_ms",
            "requested",
            "replies",
            "nonresponders",
        ],
    );
    for field in ["requested", "replies", "nonresponders"] {
        assert_eq!(empty_collection[field], serde_json::json!([]));
    }

    let missing_state = [
        "status-reply",
        minimal_request_id,
        "--spare-coder-slots",
        "0",
    ];
    let missing_required = run(&missing_state, "hub:EA:code", &url, &prefix);
    assert_ne!(missing_required.status, 0);
    let missing_spare = ["status-reply", minimal_request_id, "--state", "active"];
    let missing_required = run(&missing_spare, "hub:EA:code", &url, &prefix);
    assert_ne!(missing_required.status, 0);

    let invalid_state = [
        "status-reply",
        request_id,
        "--state",
        "unknown",
        "--spare-coder-slots",
        "0",
    ];
    let refused = run(&invalid_state, "hub:EA:code", &url, &prefix);
    assert_ne!(refused.status, 0);
    assert!(
        refused.stderr.contains("invalid value"),
        "{}",
        refused.stderr
    );

    let invalid_blocker_args = [
        "status-reply",
        request_id,
        "--state",
        "active",
        "--spare-coder-slots",
        "0",
        "--blocker-ticket",
        "not-a-ticket",
    ];
    let invalid_blocker = run(&invalid_blocker_args, "hub:EA:code", &url, &prefix);
    assert_ne!(invalid_blocker.status, 0);
}

/// `who --scope` lists every registered lane with the scope ix-board set for it, or says it is
/// unset, marks an old scope stale without hiding it, and never reads a scope from activity;
/// `who --scope --json` prints the stored records by lane.
#[test]
#[trace("FR-057-AC-1", "FR-057-AC-4", "FR-057-AC-7")]
fn tc_057_who_scope_lists_each_lane_scope_or_unset_and_marks_stale() {
    let Some(url) = test_url() else { return };
    let prefix = format!("test:{}:program-review-scope:", std::process::id());
    let registered = run(&["register"], "hub:EA:code", &url, &prefix);
    assert_success(&registered, &["register"]);
    let mut relay = Relay::connect(&url, Duration::from_secs(2))
        .unwrap()
        .with_prefix(prefix.clone());
    let other_lane: relay_core::AgentName = "other-lane".parse().unwrap();
    relay
        .register(&Registration {
            name: other_lane.clone(),
            machine: "hub".parse().unwrap(),
            kind: "codex".into(),
            session_id: Some("other-lane-session".parse().unwrap()),
            cwd: None,
            codex_home: None,
            herdr_pane: None,
            place: Some(Place {
                workspace: "EA".into(),
                tab: "other".into(),
                herdr_ids: None,
            }),
            last_seen_ms: 1,
        })
        .unwrap();
    let set = relay
        .set_lane_scope(
            "hub:EA:code",
            &LaneScope {
                refs: vec![
                    ScopeRef {
                        kind: ScopeRefKind::Project,
                        id: "0a1b2c3d-4e5f-6a7b-8c9d-0e1f2a3b4c5d".into(),
                        label: Some("Relay".into()),
                    },
                    ScopeRef {
                        kind: ScopeRefKind::Ticket,
                        id: "SWM-108".into(),
                        label: None,
                    },
                ],
                description: Some("program review".into()),
                set_by: "hub:EA:plan".into(),
                set_at_ms: 0,
            },
            0,
        )
        .unwrap();
    // Activity that could suggest a scope does not make one.
    relay
        .send(&relay_core::Message {
            from: "hub:EA:code".parse().unwrap(),
            to: relay_core::Target::Agent(other_lane.clone()),
            text: "SWM-108 open ticket needs review".into(),
            sent_at_ms: 1,
            forwarded: false,
            assignment: None,
        })
        .unwrap();
    std::thread::sleep(Duration::from_millis(1_100));
    let who_args = ["who", "--scope", "--stale-after", "1s"];
    let listed = run(&who_args, "hub:EA:code", &url, &prefix);
    assert_success(&listed, &who_args);
    let own = listed
        .stdout
        .lines()
        .find(|line| line.starts_with("hub:EA:code  "))
        .unwrap_or_else(|| panic!("{}", listed.stdout));
    assert!(
        own.starts_with(
            "hub:EA:code  project 0a1b2c3d-4e5f-6a7b-8c9d-0e1f2a3b4c5d (Relay), ticket SWM-108 \u{2014} program review  set by hub:EA:plan "
        ),
        "{own}"
    );
    assert!(own.ends_with("  STALE"), "{own}");
    assert!(
        listed.stdout.contains("other-lane  scope unset"),
        "{}",
        listed.stdout
    );
    assert_eq!(
        relay.inbox_len(&other_lane).unwrap(),
        1,
        "who consumed no mail"
    );
    let fresh = run(&["who", "--scope"], "hub:EA:code", &url, &prefix);
    assert!(!fresh.stdout.contains("STALE"), "{}", fresh.stdout);

    let json_args = ["who", "--scope", "--json"];
    let shown = run(&json_args, "hub:EA:code", &url, &prefix);
    assert_success(&shown, &json_args);
    let shown: serde_json::Value = serde_json::from_str(&shown.stdout).unwrap();
    assert_eq!(shown.as_object().unwrap().len(), 1);
    assert_json_keys(
        &shown["hub:EA:code"],
        &["refs", "description", "set_by", "set_at_ms"],
    );
    assert_json_keys(&shown["hub:EA:code"]["refs"][0], &["kind", "id", "label"]);
    assert_eq!(shown["hub:EA:code"]["refs"][0]["kind"], "project");
    assert_eq!(shown["hub:EA:code"]["set_at_ms"], set.set_at_ms);
}

/// An operator pause names another lane, shows in `who`, and ends early on resume.
#[test]
#[trace("FR-076-AC-1", "FR-076-AC-3", "FR-076-AC-4", "FR-076-AC-6")]
fn tc_076_operator_pause_names_another_lane_shows_in_who_and_resumes() {
    let Some(url) = test_url() else { return };
    let prefix = format!("test:{}:program-review-pause:", std::process::id());
    let registered = run(&["register"], "hub:EA:code", &url, &prefix);
    assert_success(&registered, &["register"]);
    let pause_args = [
        "work",
        "pause",
        "--lane",
        "hub:EA:code",
        "--until",
        "6h",
        "--reason",
        "quota exhausted",
    ];
    let refused = run(&pause_args, "hub:EA:code", &url, &prefix);
    assert_ne!(refused.status, 0);
    assert!(refused.stderr.contains("own_lane"), "{}", refused.stderr);

    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    std::fs::write(&config, "").unwrap();
    let as_operator = |args: &[&str]| {
        let mut cmd = support::base_cmd(args, None);
        cmd.env("IX_RELAY_URL", &url)
            .env("IX_RELAY_PREFIX", &prefix)
            .env("IX_RELAY_MACHINE", "hub")
            .env("IX_RELAY_CONFIG", &config);
        support::run(cmd, "")
    };
    let paused = as_operator(&pause_args);
    assert_success(&paused, &pause_args);
    assert!(
        paused.stdout.starts_with("paused hub:EA:code until "),
        "{}",
        paused.stdout
    );
    let who = run(&["who"], "hub:EA:code", &url, &prefix);
    assert_success(&who, &["who"]);
    let line = who
        .stdout
        .lines()
        .find(|line| line.starts_with("hub:EA:code"))
        .unwrap_or_else(|| panic!("{}", who.stdout));
    assert!(line.contains("  PAUSED until "), "{line}");
    assert!(line.contains(" by operator@hub at "), "{line}");
    assert!(line.ends_with(": quota exhausted"), "{line}");
    let too_long = as_operator(&[
        "work",
        "pause",
        "--lane",
        "hub:EA:code",
        "--until",
        "15d",
        "--reason",
        "x",
    ]);
    assert_ne!(too_long.status, 0);

    // `who --json` lists every pause in force by lane, also for a lane with no binding.
    let gone_args = [
        "work",
        "pause",
        "--lane",
        "hub:gone:lane",
        "--until",
        "1d",
        "--reason",
        "host down",
    ];
    assert_success(&as_operator(&gone_args), &gone_args);
    let who_json = run(&["who", "--json"], "hub:EA:code", &url, &prefix);
    assert_success(&who_json, &["who", "--json"]);
    let who_json: serde_json::Value = serde_json::from_str(&who_json.stdout).unwrap();
    let pauses = who_json["pauses"].as_array().unwrap();
    assert_eq!(pauses.len(), 2, "{who_json}");
    for pause in pauses {
        assert_json_keys(pause, &["lane", "until_ms", "reason", "by", "at_ms"]);
        assert_eq!(pause["by"], "operator@hub");
    }
    assert_eq!(pauses[0]["lane"], "hub:EA:code");
    assert_eq!(pauses[1]["lane"], "hub:gone:lane");
    assert_eq!(pauses[1]["reason"], "host down");
    assert_eq!(
        pauses[1]["until_ms"].as_i64().unwrap() - pauses[1]["at_ms"].as_i64().unwrap(),
        86_400_000,
        "the end is counted from the relay clock at the write"
    );

    let resume_args = ["work", "resume", "--lane", "hub:EA:code"];
    let resumed = as_operator(&resume_args);
    assert_success(&resumed, &resume_args);
    assert_eq!(resumed.stdout.trim(), "resumed hub:EA:code");
    let who = run(&["who"], "hub:EA:code", &url, &prefix);
    assert!(!who.stdout.contains("PAUSED"), "{}", who.stdout);
}

/// Trace: FR-058-AC-1, FR-058-AC-2, FR-058-AC-3, FR-058-AC-4, FR-058-AC-5, FR-058-AC-6
#[test]
fn tc_058_capacity_commands_record_clear_and_group_server_lanes() {
    let Some(url) = test_url() else { return };
    let prefix = format!("test:{}:program-review-capacity:", std::process::id());
    let registered = run(&["register"], "hub:EA:code", &url, &prefix);
    assert_success(&registered, &["register"]);

    let mut relay = Relay::connect(&url, Duration::from_secs(2))
        .unwrap()
        .with_prefix(prefix.clone());
    relay
        .register(&Registration {
            name: "node-a:EA:reviewer".parse().unwrap(),
            machine: "node-a".parse().unwrap(),
            kind: "codex".into(),
            session_id: Some("reviewer-session".parse().unwrap()),
            cwd: None,
            codex_home: None,
            herdr_pane: None,
            place: Some(Place {
                workspace: "EA".into(),
                tab: "reviewer".into(),
                herdr_ids: None,
            }),
            last_seen_ms: 1,
        })
        .unwrap();

    let set_args = [
        "server-capacity",
        "set",
        "node-a",
        "--cores",
        "8",
        "--ram-gib",
        "32",
        "--max-agents",
        "4",
        "--owner-rule",
        "review team",
    ];
    let set = run(&set_args, "hub:EA:code", &url, &prefix);
    assert_success(&set, &set_args);
    assert!(
        set.stdout
            .contains("capacity recorded for node-a (8 cores, 32768 MiB RAM)"),
        "{}",
        set.stdout
    );
    let empty_server_args = [
        "server-capacity",
        "set",
        "capacity-only",
        "--cores",
        "2",
        "--ram-gib",
        "8",
    ];
    let empty_server = run(&empty_server_args, "hub:EA:code", &url, &prefix);
    assert_success(&empty_server, &empty_server_args);
    assert!(
        empty_server
            .stdout
            .contains("capacity recorded for capacity-only")
    );

    let who_args = ["who", "--servers"];
    let listed = run(&who_args, "hub:EA:code", &url, &prefix);
    assert_success(&listed, &who_args);
    assert!(
        listed
            .stdout
            .lines()
            .any(|line| line.starts_with("hub: capacity unset, lanes=[")),
        "{}",
        listed.stdout
    );
    assert!(listed.stdout.contains("node-a: cores=8, RAM=32768 MiB, max-agents=4, rules=review team, lanes=[node-a:EA:reviewer]"), "{}", listed.stdout);
    assert!(
        listed.stdout.contains(
            "capacity-only: cores=2, RAM=8192 MiB, max-agents=unset, rules=none, lanes=[none]"
        ),
        "{}",
        listed.stdout
    );

    let clear_args = ["server-capacity", "clear", "node-a"];
    let cleared = run(&clear_args, "hub:EA:code", &url, &prefix);
    assert_success(&cleared, &clear_args);
    assert_eq!(cleared.stdout.trim(), "capacity cleared for node-a");
    let after_clear = run(&who_args, "hub:EA:code", &url, &prefix);
    assert_success(&after_clear, &who_args);
    assert!(
        after_clear
            .stdout
            .contains("node-a: capacity unset, lanes=[node-a:EA:reviewer]"),
        "{}",
        after_clear.stdout
    );
    assert!(
        after_clear.stdout.contains(
            "capacity-only: cores=2, RAM=8192 MiB, max-agents=unset, rules=none, lanes=[none]"
        ),
        "clearing node-a changed the other server's capacity: {}",
        after_clear.stdout
    );
}
