// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2027 Agent-IX
//! Normal program command dispatch with independently held native/source fixtures.
//! This controlled component seam does not qualify a production native provider.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "component assertions fail the test"
)]

use std::{
    collections::{BTreeMap, BTreeSet},
    num::NonZeroUsize,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use clap::Parser;
use ix_trace_rs::trace;
use redis::Commands;
use relay_core::{
    AgentName, HerdrPlaceIds, LaneScope, MachineName, Place, Registration, Relay, ScopeRef,
    ScopeRefKind, SessionId,
    config::{CoreSettings, Resolved, Source},
    directory_observation::{SourceAssociation, SourceDomain},
    registration::PaneLocator,
};
use relay_test_support::{
    Bus,
    registration::{NativeRecord, QualifiedRegistry},
};

use crate::{
    Cli,
    identity::{CallerSource, CapturedCallerSource},
};

#[derive(Clone, Default)]
struct EmptyTopology(Arc<AtomicUsize>);
impl herdr_cli::ProcessRunner for EmptyTopology {
    fn run(
        &self,
        program: &str,
        args: &[&str],
        timeout: Duration,
    ) -> Result<herdr_cli::Output, herdr_cli::ProcessError> {
        assert_eq!(program, "herdr");
        assert!(!timeout.is_zero() && timeout <= crate::identity::SESSION_START_HERDR_BUDGET);
        self.0.fetch_add(1, Ordering::SeqCst);
        let stdout = match args {
            ["agent", "list"] => br#"{"result":{"agents":[]}}"#.to_vec(),
            ["workspace", "list"] => br#"{"result":{"workspaces":[]}}"#.to_vec(),
            ["tab", "list"] => br#"{"result":{"tabs":[]}}"#.to_vec(),
            _ => panic!("unexpected raw topology read: {args:?}"),
        };
        Ok(herdr_cli::Output {
            success: true,
            status_code: 0,
            stdout,
            stderr: Vec::new(),
        })
    }
}

fn resolved<T>(value: T) -> Resolved<T> {
    Resolved {
        value,
        source: Source::Flag,
        origin: None,
    }
}

struct Run {
    status: i32,
    stdout: String,
    stderr: String,
    topology_reads: usize,
}
impl Run {
    fn success(&self) {
        assert_eq!(self.status, 0, "{}", self.stderr);
        assert_eq!(
            self.topology_reads, 0,
            "qualified caller never falls back to an empty source"
        );
    }
    fn json(&self) -> serde_json::Value {
        self.success();
        serde_json::from_str(&self.stdout).unwrap()
    }
}

struct Fixture {
    bus: Bus,
    owners: BTreeMap<MachineName, QualifiedRegistry>,
    records: Vec<NativeRecord>,
    settings: CoreSettings,
}
impl Fixture {
    fn new(label: &str) -> Self {
        std::env::var("IX_RELAY_TEST_URL")
            .expect("program contracts require explicit disposable IX_RELAY_TEST_URL");
        let mut bus = Bus::connect(label).expect("explicit isolated Redis");
        bus.prefix = format!("test:program-command:{label}:{}:", uuid::Uuid::new_v4());
        let settings = CoreSettings {
            url: resolved(bus.url.clone()),
            prefix: resolved(bus.prefix.clone()),
            machine: resolved("hub".parse().unwrap()),
            human: resolved("component-operator".into()),
        };
        Self {
            bus,
            owners: BTreeMap::new(),
            records: Vec::new(),
            settings,
        }
    }
    fn enroll(
        &mut self,
        host: &str,
        session: &str,
        tab: &str,
        ordinal: u8,
        publish: bool,
    ) -> AgentName {
        let machine: MachineName = host.parse().unwrap();
        let session: SessionId = session.parse().unwrap();
        let pane = PaneLocator {
            machine: machine.clone(),
            workspace: "w1".parse().unwrap(),
            tab: format!("w1:t{ordinal}").parse().unwrap(),
            pane: format!("w1:p{ordinal}").parse().unwrap(),
        };
        let source = SourceAssociation {
            domain: SourceDomain::Herdr,
            session: session.clone(),
            address: format!("{host}:EA:{tab}").parse().unwrap(),
            pane: Some(pane.clone()),
        };
        let metadata = Registration {
            name: AgentName::for_session(&machine, &session),
            machine: machine.clone(),
            kind: "codex".into(),
            session_id: Some(session.clone()),
            cwd: None,
            codex_home: Some("/controlled/program/home".into()),
            herdr_pane: Some(pane.pane.clone()),
            place: Some(Place {
                workspace: "EA".into(),
                tab: tab.into(),
                herdr_ids: Some(HerdrPlaceIds {
                    workspace: pane.workspace,
                    tab: pane.tab,
                    pane: pane.pane,
                    session_id: session,
                    verified_at_ms: 1,
                }),
            }),
            last_seen_ms: 1,
        };
        let owner = self
            .owners
            .entry(machine.clone())
            .or_insert_with(|| QualifiedRegistry::new(machine.clone()));
        self.bus.relay = owner.configure(
            Relay::connect(&self.bus.url, Duration::from_secs(3))
                .unwrap()
                .with_prefix(self.bus.prefix.clone()),
        );
        let record =
            owner.admit_with_home(metadata, source, None, "/controlled/program/home".into());
        owner.enroll(&mut self.bus.relay, &record);
        let name = record.registration.name.clone();
        self.records.push(record);
        if publish {
            let rows: Vec<_> = self
                .records
                .iter()
                .filter(|record| record.registration.machine == machine)
                .map(|record| record.registration.clone())
                .collect();
            owner.publish(&mut self.bus.relay, &rows);
        }
        name
    }
    fn invoke(&self, args: &[&str], raw_session: Option<&str>) -> Run {
        let mut output = Vec::new();
        let runner = EmptyTopology::default();
        let reads = runner.0.clone();
        let result = (|| {
            let cli =
                Cli::try_parse_from(std::iter::once("agent-msg").chain(args.iter().copied()))?;
            let relay = self.owners[&self.settings.machine.value].configure(
                Relay::connect(&self.bus.url, Duration::from_secs(3))
                    .unwrap()
                    .with_prefix(self.bus.prefix.clone()),
            );
            let caller = CallerSource::with_runner(
                CapturedCallerSource::from_codex_thread(raw_session.map(str::to_owned)),
                runner,
                None,
                None,
            );
            crate::dispatch(
                cli,
                &self.settings,
                None,
                relay,
                &mut output,
                crate::retry::Redial::new(&self.bus.url, &self.bus.prefix),
                caller,
            )
        })();
        Run {
            status: i32::from(result.is_err()),
            stdout: String::from_utf8(output).unwrap(),
            stderr: result
                .err()
                .map_or_else(String::new, |error| error.to_string()),
            topology_reads: reads.load(Ordering::SeqCst),
        }
    }
    fn custody(&mut self) -> BTreeMap<String, Vec<u8>> {
        self.bus
            .keys()
            .into_iter()
            .filter(|key| {
                key.contains("inbox:")
                    || key.contains("inflight:")
                    || key.contains("receipt-meta")
                    || key.ends_with("receipts")
            })
            .map(|key| {
                let bytes = relay_test_support::canonical_dump(&mut self.bus.raw, &key);
                (key, bytes)
            })
            .collect()
    }
    fn pop(&mut self, agent: &AgentName) -> relay_core::PopResult {
        self.bus.relay.pop_inbox(agent, NonZeroUsize::MIN).unwrap()
    }
}

fn keys(value: &serde_json::Value, expected: &[&str]) {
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
#[trace(
    "FR-056-AC-1",
    "FR-056-AC-2",
    "FR-056-AC-3",
    "FR-056-AC-4",
    "FR-056-AC-5",
    "FR-056-AC-7"
)]
fn status_commands_parse_arguments_and_report_the_collection_contract() {
    let mut fixture = Fixture::new("status");
    let code = fixture.enroll("hub", "code-session", "code", 1, true);
    let sender = fixture.enroll("hub", "sender-session", "sender", 2, true);
    let reviewer = fixture.enroll("unpublished-host", "review-session", "review", 1, false);
    for target in ["hub:EA:missing", "hub:EA:code,hub:EA:code", "hub:EA:sender"] {
        let result = fixture.invoke(&["status-request", target], Some("sender-session"));
        assert_ne!(result.status, 0, "target {target:?}");
        assert!(!result.stderr.is_empty());
    }
    let all = fixture
        .invoke(&["status-request", "all"], Some("sender-session"))
        .json();
    keys(
        &all,
        &["request_id", "created_at_ms", "requested", "deliveries"],
    );
    let all_id = all["request_id"].as_str().unwrap();
    assert!((1..=64).contains(&all_id.len()));
    assert!(
        all_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    );
    assert!(all["created_at_ms"].as_u64().is_some());
    let requested = all["requested"].as_array().unwrap();
    assert!(requested.len() <= 128);
    assert_eq!(requested, &vec![serde_json::json!(code)]);
    assert!(!requested.contains(&serde_json::json!(sender)));
    assert!(!requested.contains(&serde_json::json!(reviewer)));
    for delivery in all["deliveries"].as_array().unwrap() {
        keys(delivery, &["agent", "outcome"]);
        assert_eq!(delivery["outcome"], "queued");
        assert!(delivery["agent"].is_string());
    }
    let notice = fixture.pop(&code);
    assert_eq!(notice.messages.len(), 1);
    assert!(notice.messages[0].text.contains(all_id));
    assert!(
        notice.messages[0]
            .text
            .contains(&format!("agent-msg status-reply {all_id}"))
    );

    let request = fixture
        .invoke(&["status-request", "hub:EA:code"], Some("sender-session"))
        .json();
    let id = request["request_id"].as_str().unwrap();
    let selected = request["requested"][0].as_str().unwrap();
    assert!(!selected.is_empty());
    assert_eq!(request["deliveries"][0]["outcome"], "queued");
    let notice = fixture.pop(&code);
    assert_eq!(notice.messages.len(), 1);
    assert!(notice.messages[0].text.contains(id));
    let review = fixture
        .invoke(
            &["status-request", reviewer.as_str()],
            Some("sender-session"),
        )
        .json();
    let review_id = review["request_id"].as_str().unwrap();
    let notice = fixture.pop(&reviewer);
    assert_eq!(notice.messages.len(), 1);
    assert!(notice.messages[0].text.contains(review_id));
    assert!(
        notice.messages[0]
            .text
            .contains(&format!("agent-msg status-reply {review_id}"))
    );
    let unrequested = fixture.invoke(
        &[
            "status-reply",
            review_id,
            "--state",
            "idle",
            "--spare-coder-slots",
            "1",
        ],
        Some("code-session"),
    );
    assert_ne!(unrequested.status, 0);
    assert!(!unrequested.stderr.is_empty());
    let partial = fixture
        .invoke(&["status-replies", id], Some("sender-session"))
        .json();
    assert_eq!(partial["request_id"], id);
    assert_eq!(partial["requested"], serde_json::json!([selected]));
    assert_eq!(partial["replies"], serde_json::json!([]));
    assert_eq!(partial["nonresponders"], serde_json::json!([selected]));

    let before_reply = fixture.custody();
    let first = fixture.invoke(
        &[
            "status-reply",
            id,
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
        ],
        Some("code-session"),
    );
    first.success();
    assert_eq!(first.stdout.trim(), "reply recorded");
    assert_eq!(fixture.custody(), before_reply);
    let duplicate = fixture.invoke(
        &[
            "status-reply",
            id,
            "--ticket",
            "SWM-999",
            "--state",
            "blocked",
            "--spare-coder-slots",
            "0",
        ],
        Some("code-session"),
    );
    duplicate.success();
    assert_eq!(
        duplicate.stdout.trim(),
        "reply already recorded; the first reply was kept"
    );
    let report = fixture
        .invoke(&["status-replies", id], Some("sender-session"))
        .json();
    keys(
        &report,
        &[
            "request_id",
            "created_at_ms",
            "requested",
            "replies",
            "nonresponders",
        ],
    );
    assert_eq!(report["request_id"], id);
    assert_eq!(report["requested"], serde_json::json!([selected]));
    assert_eq!(report["nonresponders"], serde_json::json!([]));
    assert!(report["created_at_ms"].as_u64().is_some());
    assert_eq!(report["replies"].as_array().unwrap().len(), 1);
    let reply = &report["replies"][0];
    keys(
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
        let values = reply[list].as_array().unwrap();
        assert!(values.len() <= 64);
        assert!(values.iter().all(serde_json::Value::is_string));
    }
    assert_eq!(reply["tickets"][0], "SWM-107");
    assert_eq!(
        reply["pull_requests"][0],
        "https://github.com/agent-ix/ix-relay/pull/26"
    );
    assert_eq!(reply["blocker_ticket_ids"][0], "SWM-109");
    assert_eq!(reply["lane_state"], "active");
    assert_eq!(reply["spare_coder_slots"], 2);
    assert_eq!(reply["owner_decisions"][0], "send lane-a review now");
    assert!(reply["submitted_at_ms"].as_u64().is_some());
    assert_eq!(
        fixture.custody(),
        before_reply,
        "owner decisions remain data and dispatch no commands"
    );

    let minimal = fixture
        .invoke(&["status-request", "hub:EA:code"], Some("sender-session"))
        .json();
    let minimal_id = minimal["request_id"].as_str().unwrap();
    assert_eq!(fixture.pop(&code).messages.len(), 1);
    fixture
        .invoke(
            &[
                "status-reply",
                minimal_id,
                "--state",
                "idle",
                "--spare-coder-slots",
                "0",
            ],
            Some("code-session"),
        )
        .success();
    let minimal = fixture
        .invoke(&["status-replies", minimal_id], Some("sender-session"))
        .json();
    for list in [
        "tickets",
        "pull_requests",
        "blocker_ticket_ids",
        "owner_decisions",
    ] {
        assert_eq!(minimal["replies"][0][list], serde_json::json!([]));
    }
    for args in [
        vec!["status-reply", minimal_id, "--spare-coder-slots", "0"],
        vec!["status-reply", minimal_id, "--state", "active"],
        vec![
            "status-reply",
            id,
            "--state",
            "unknown",
            "--spare-coder-slots",
            "0",
        ],
        vec![
            "status-reply",
            id,
            "--state",
            "active",
            "--spare-coder-slots",
            "0",
            "--blocker-ticket",
            "not-a-ticket",
        ],
    ] {
        assert_ne!(fixture.invoke(&args, Some("code-session")).status, 0);
    }
    let invalid = fixture.invoke(
        &[
            "status-reply",
            id,
            "--state",
            "unknown",
            "--spare-coder-slots",
            "0",
        ],
        Some("code-session"),
    );
    assert!(invalid.stderr.contains("invalid value"));

    let mut empty = Fixture::new("empty-status");
    empty.enroll("hub", "code-session", "code", 1, true);
    let request = empty
        .invoke(&["status-request", "all"], Some("code-session"))
        .json();
    keys(
        &request,
        &["request_id", "created_at_ms", "requested", "deliveries"],
    );
    assert_eq!(request["requested"], serde_json::json!([]));
    assert_eq!(request["deliveries"], serde_json::json!([]));
    let report = empty
        .invoke(
            &["status-replies", request["request_id"].as_str().unwrap()],
            Some("code-session"),
        )
        .json();
    keys(
        &report,
        &[
            "request_id",
            "created_at_ms",
            "requested",
            "replies",
            "nonresponders",
        ],
    );
    for list in ["requested", "replies", "nonresponders"] {
        assert_eq!(report[list], serde_json::json!([]));
    }
}

#[test]
#[trace("FR-057-AC-1", "FR-057-AC-4", "FR-057-AC-7")]
fn who_scope_lists_each_lane_scope_or_unset_and_marks_stale() {
    let mut fixture = Fixture::new("scope");
    fixture.enroll("hub", "code-session", "code", 1, true);
    let other = fixture.enroll("hub", "other-session", "other", 2, true);
    let set = fixture
        .bus
        .relay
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
    fixture
        .bus
        .relay
        .send(&relay_core::Message {
            from: "hub:EA:code".parse().unwrap(),
            to: relay_core::Target::Agent(other.clone()),
            text: "SWM-108 open ticket needs review".into(),
            sent_at_ms: 1,
            forwarded: false,
            assignment: None,
        })
        .unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    let before = fixture.custody();
    let listed = fixture.invoke(
        &["who", "--scope", "--stale-after", "1s"],
        Some("code-session"),
    );
    listed.success();
    let own = listed
        .stdout
        .lines()
        .find(|line| line.starts_with("hub:EA:code  "))
        .unwrap();
    assert!(own.starts_with("hub:EA:code  project 0a1b2c3d-4e5f-6a7b-8c9d-0e1f2a3b4c5d (Relay), ticket SWM-108 \u{2014} program review  set by hub:EA:plan "));
    assert!(own.ends_with("  STALE"));
    assert!(listed.stdout.contains("hub:EA:other  scope unset"));
    assert_eq!(fixture.bus.relay.inbox_len(&other).unwrap(), 1);
    let fresh = fixture.invoke(&["who", "--scope"], Some("code-session"));
    fresh.success();
    assert!(!fresh.stdout.contains("STALE"));
    let shown = fixture
        .invoke(&["who", "--scope", "--json"], Some("code-session"))
        .json();
    assert_eq!(shown.as_object().unwrap().len(), 1);
    keys(
        &shown["hub:EA:code"],
        &["refs", "description", "set_by", "set_at_ms"],
    );
    keys(&shown["hub:EA:code"]["refs"][0], &["kind", "id", "label"]);
    assert_eq!(shown["hub:EA:code"]["refs"][0]["kind"], "project");
    assert_eq!(shown["hub:EA:code"]["set_at_ms"], set.set_at_ms);
    assert_eq!(fixture.custody(), before);
}

#[test]
#[trace("FR-076-AC-1", "FR-076-AC-3", "FR-076-AC-4", "FR-076-AC-6")]
fn operator_pause_names_another_lane_shows_in_who_and_resumes() {
    let mut fixture = Fixture::new("operator-pause");
    fixture.enroll("hub", "code-session", "code", 1, true);
    let args = [
        "work",
        "pause",
        "--lane",
        "hub:EA:code",
        "--until",
        "6h",
        "--reason",
        "quota exhausted",
    ];
    let own = fixture.invoke(&args, Some("code-session"));
    assert_ne!(own.status, 0);
    assert!(own.stderr.contains("own_lane"));
    let paused = fixture.invoke(&args, None);
    paused.success();
    assert!(paused.stdout.starts_with("paused hub:EA:code until "));
    let who = fixture.invoke(&["who"], Some("code-session"));
    who.success();
    let line = who
        .stdout
        .lines()
        .find(|line| line.starts_with("hub:EA:code"))
        .unwrap();
    assert!(line.contains("  PAUSED until "));
    assert!(line.contains(" by operator@hub at "));
    assert!(line.ends_with(": quota exhausted"));
    assert_ne!(
        fixture
            .invoke(
                &[
                    "work",
                    "pause",
                    "--lane",
                    "hub:EA:code",
                    "--until",
                    "15d",
                    "--reason",
                    "x"
                ],
                None
            )
            .status,
        0
    );
    fixture
        .invoke(
            &[
                "work",
                "pause",
                "--lane",
                "hub:gone:lane",
                "--until",
                "1d",
                "--reason",
                "host down",
            ],
            None,
        )
        .success();
    let shown = fixture
        .invoke(&["who", "--json"], Some("code-session"))
        .json();
    let pauses = shown["pauses"].as_array().unwrap();
    assert_eq!(pauses.len(), 2);
    for pause in pauses {
        keys(pause, &["lane", "until_ms", "reason", "by", "at_ms"]);
        assert_eq!(pause["by"], "operator@hub");
    }
    assert_eq!(pauses[0]["lane"], "hub:EA:code");
    assert_eq!(pauses[1]["lane"], "hub:gone:lane");
    assert_eq!(pauses[1]["reason"], "host down");
    assert_eq!(
        pauses[1]["until_ms"].as_i64().unwrap() - pauses[1]["at_ms"].as_i64().unwrap(),
        86_400_000
    );
    let resumed = fixture.invoke(&["work", "resume", "--lane", "hub:EA:code"], None);
    resumed.success();
    assert_eq!(resumed.stdout.trim(), "resumed hub:EA:code");
    let who = fixture.invoke(&["who"], Some("code-session"));
    who.success();
    assert!(!who.stdout.contains("PAUSED"));
}

#[test]
#[trace(
    "FR-058-AC-1",
    "FR-058-AC-2",
    "FR-058-AC-3",
    "FR-058-AC-4",
    "FR-058-AC-5",
    "FR-058-AC-6"
)]
fn capacity_commands_record_clear_and_group_server_lanes() {
    let mut fixture = Fixture::new("capacity");
    fixture.enroll("hub", "code-session", "code", 1, true);
    fixture.enroll("node-a", "reviewer-session", "reviewer", 1, true);
    let set = fixture.invoke(
        &[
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
        ],
        None,
    );
    set.success();
    assert!(
        set.stdout
            .contains("capacity recorded for node-a (8 cores, 32768 MiB RAM)")
    );
    let empty = fixture.invoke(
        &[
            "server-capacity",
            "set",
            "capacity-only",
            "--cores",
            "2",
            "--ram-gib",
            "8",
        ],
        None,
    );
    empty.success();
    assert!(empty.stdout.contains("capacity recorded for capacity-only"));
    let shown = fixture.invoke(&["who", "--servers"], None);
    shown.success();
    assert!(
        shown
            .stdout
            .lines()
            .any(|line| line.starts_with("hub: capacity unset, lanes=["))
    );
    assert!(shown.stdout.contains("node-a: cores=8, RAM=32768 MiB, max-agents=4, rules=review team, lanes=[node-a:EA:reviewer]"));
    assert!(shown.stdout.contains(
        "capacity-only: cores=2, RAM=8192 MiB, max-agents=unset, rules=none, lanes=[none]"
    ));
    let cleared = fixture.invoke(&["server-capacity", "clear", "node-a"], None);
    cleared.success();
    assert_eq!(cleared.stdout.trim(), "capacity cleared for node-a");
    let shown = fixture.invoke(&["who", "--servers"], None);
    shown.success();
    assert!(
        shown
            .stdout
            .contains("node-a: capacity unset, lanes=[node-a:EA:reviewer]")
    );
    assert!(shown.stdout.contains(
        "capacity-only: cores=2, RAM=8192 MiB, max-agents=unset, rules=none, lanes=[none]"
    ));
}

#[test]
#[trace("FR-008-AC-4", "FR-008-AC-7")]
fn who_json_reports_qualified_and_corrupt_records_without_mutation() {
    let mut fixture = Fixture::new("who-records");
    let code = fixture.enroll("hub", "code-session", "code", 1, true);
    fixture.enroll("hub", "sender-session", "sender", 2, true);
    fixture.enroll("hub", "broken-session", "broken", 3, true);
    fixture
        .bus
        .relay
        .send(&relay_core::Message {
            from: "hub:EA:sender".parse().unwrap(),
            to: relay_core::Target::Agent(code),
            text: "who must preserve custody".into(),
            sent_at_ms: 1,
            forwarded: false,
            assignment: None,
        })
        .unwrap();
    let field = format!(
        "metadata/{}",
        serde_json::to_string(&fixture.records[2].subject).unwrap()
    );
    let key = fixture.bus.key("machine-authority:v2");
    let _: () = fixture.bus.raw.hset(&key, &field, "{broken-json").unwrap();
    let before: BTreeMap<String, String> = fixture.bus.raw.hgetall(&key).unwrap();
    let custody = fixture.custody();
    let list = fixture.bus.relay.agents().unwrap();
    assert_eq!(list.skipped.len(), 1);
    assert_eq!(list.skipped[0].field, field);
    assert!(matches!(
        list.skipped[0].error,
        relay_core::Error::Decode { .. }
    ));
    assert!(
        list.skipped[0]
            .to_string()
            .contains("skipped registry record")
    );
    let shown = fixture.invoke(&["who", "--json"], None).json();
    keys(&shown, &["registrations", "pauses"]);
    assert_eq!(shown["pauses"], serde_json::json!([]));
    let registrations: Vec<Registration> =
        serde_json::from_value(shown["registrations"].clone()).unwrap();
    assert_eq!(registrations, list.registrations);
    assert_eq!(fixture.custody(), custody);
    assert_eq!(
        fixture
            .bus
            .raw
            .hgetall::<_, BTreeMap<String, String>>(&key)
            .unwrap(),
        before
    );
}
