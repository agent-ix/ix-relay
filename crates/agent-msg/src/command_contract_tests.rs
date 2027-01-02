// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2027 Agent-IX
//! Normal command handlers with qualified controlled owners and actual Redis.
//! Raw caller/topology fixtures qualify this component seam, not a native provider.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "component fixture assertions must fail the test"
)]

use std::{
    collections::BTreeMap,
    net::ToSocketAddrs,
    num::NonZeroUsize,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

#[path = "../tests/fixtures/recipient_probe.rs"]
mod recipient_probe;

use clap::Parser;
use ix_trace_rs::trace;
use redis::Commands;
use relay_core::{
    AgentName, Claim, HerdrPlaceIds, MachineName, Place, Popper, Registration, Relay,
    config::{CoreSettings, Resolved, Source},
    directory_observation::{SourceAssociation, SourceDomain},
    health::WatcherHeartbeat,
    receipts::{DeliveryEvidence, ReceiptEvent, ReceiptOutcome, ReceiptRequest},
    registration::PaneLocator,
};
use relay_test_support::{
    Bus,
    registration::{NativeRecord, QualifiedRegistry},
};

use crate::{
    BoxError, Cli, Cmd,
    identity::{CallerSource, CapturedCallerSource},
};

/// Actual raw command output only: no identity, address or resolver callback.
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
            _ => panic!("unexpected actual topology command: {args:?}"),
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

fn source_facts(
    host: &MachineName,
    session: &str,
    tab: &str,
    ordinal: u8,
) -> (Registration, SourceAssociation) {
    let session = session.parse().unwrap();
    let locator = PaneLocator {
        machine: host.clone(),
        workspace: "w1".parse().unwrap(),
        tab: format!("w1:t{ordinal}").parse().unwrap(),
        pane: format!("w1:p{ordinal}").parse().unwrap(),
    };
    let metadata = Registration {
        name: AgentName::for_session(host, &session),
        machine: host.clone(),
        kind: relay_core::CLAUDE_KIND.into(),
        session_id: Some(session.clone()),
        cwd: None,
        codex_home: None,
        herdr_pane: Some(locator.pane.clone()),
        place: Some(Place {
            workspace: "work".into(),
            tab: tab.into(),
            herdr_ids: Some(HerdrPlaceIds {
                workspace: locator.workspace.clone(),
                tab: locator.tab.clone(),
                pane: locator.pane.clone(),
                session_id: session.clone(),
                verified_at_ms: 1,
            }),
        }),
        last_seen_ms: 1,
    };
    let association = SourceAssociation {
        domain: SourceDomain::Herdr,
        session,
        address: format!("{host}:work:{tab}").parse().unwrap(),
        pane: Some(locator),
    };
    (metadata, association)
}

struct Fixture {
    bus: Bus,
    registry: QualifiedRegistry,
    settings: CoreSettings,
    records: Vec<NativeRecord>,
}

impl Fixture {
    fn new(label: &str, host: &str) -> Self {
        std::env::var("IX_RELAY_TEST_URL")
            .expect("command contracts require an explicit disposable IX_RELAY_TEST_URL");
        let mut bus =
            Bus::connect(label).expect("explicit isolated Redis; no skip or default service");
        bus.prefix = format!("test:command-contract:{label}:{}:", uuid::Uuid::new_v4());
        let host: MachineName = host.parse().unwrap();
        let registry = QualifiedRegistry::new(host.clone());
        bus.relay = registry.configure(
            Relay::connect(&bus.url, Duration::from_secs(3))
                .unwrap()
                .with_prefix(bus.prefix.clone()),
        );
        let records: Vec<_> = [
            ("sender-native", "sender", 1),
            ("receiver-native", "receiver", 2),
            ("neighbour-native", "neighbour", 3),
        ]
        .into_iter()
        .map(|(session, tab, ordinal)| {
            let (metadata, source) = source_facts(&host, session, tab, ordinal);
            registry.admit(metadata, source, None)
        })
        .collect();
        for record in &records {
            registry.enroll(&mut bus.relay, record);
        }
        registry.publish(
            &mut bus.relay,
            &records
                .iter()
                .map(|record| record.registration.clone())
                .collect::<Vec<_>>(),
        );
        let settings = CoreSettings {
            url: resolved(bus.url.clone()),
            prefix: resolved(bus.prefix.clone()),
            machine: resolved(host),
            human: resolved("component-operator".into()),
        };
        Self {
            bus,
            registry,
            settings,
            records,
        }
    }

    fn client_at(&self, url: &str) -> Relay {
        self.registry.configure(
            Relay::connect(url, Duration::from_secs(3))
                .unwrap()
                .with_prefix(self.bus.prefix.clone()),
        )
    }

    fn invoke(
        &self,
        args: &[&str],
        raw: Option<&str>,
        input: &[u8],
    ) -> (Result<(), BoxError>, String, usize) {
        self.invoke_at(args, raw, input, &self.bus.url)
    }

    fn invoke_at(
        &self,
        args: &[&str],
        raw: Option<&str>,
        input: &[u8],
        url: &str,
    ) -> (Result<(), BoxError>, String, usize) {
        let mut output = Vec::new();
        let runner = EmptyTopology::default();
        let calls = runner.0.clone();
        let result = (|| {
            let cli =
                Cli::try_parse_from(std::iter::once("agent-msg").chain(args.iter().copied()))?;
            let body = if let Cmd::Send { text, file, .. } = &cli.cmd {
                Some(
                    crate::send_body::read(text, file.as_deref(), input).map_err(|error| {
                        crate::send_result::failure(crate::send_result::Stage::Body, error.into())
                    })?,
                )
            } else {
                None
            };
            let caller = CallerSource::with_runner(
                CapturedCallerSource::from_codex_thread(raw.map(str::to_owned)),
                runner,
                None,
                None,
            );
            // Healthy read-only commands keep this configured connection. No
            // retry fault is induced with the production default redial factory.
            crate::dispatch(
                cli,
                &self.settings,
                body,
                self.client_at(url),
                &mut output,
                crate::retry::Redial::new(url, &self.bus.prefix),
                caller,
            )
        })();
        (
            result,
            String::from_utf8(output).unwrap(),
            calls.load(Ordering::SeqCst),
        )
    }

    fn rows(&mut self, offset: usize) -> Vec<Vec<u8>> {
        self.bus
            .raw
            .lrange(
                self.bus
                    .key(&format!("inbox:{}", self.records[offset].registration.name)),
                0,
                -1,
            )
            .unwrap()
    }

    fn custody(&mut self) -> BTreeMap<String, Vec<u8>> {
        self.bus
            .keys()
            .into_iter()
            .filter(|key| {
                key.contains("inbox:") || key.contains("inflight:") || key.contains("receipt-meta")
            })
            .map(|key| {
                let raw = relay_test_support::canonical_dump(&mut self.bus.raw, &key);
                (key, raw)
            })
            .collect()
    }

    fn export(&mut self) -> relay_core::receipts::ReceiptExport {
        let now = self.bus.relay.relay_now_ms().unwrap();
        let page = self
            .bus
            .relay
            .receipt_export(&ReceiptRequest {
                since_ms: now - 60_000,
                until_ms: now,
                now_ms: now,
                page_size: relay_core::receipts::RECEIPT_PAGE_CAP,
                after: None,
            })
            .unwrap();
        let start = page
            .instrumentation_start_ms
            .expect("actual receipt instrumentation boundary");
        let page = self
            .bus
            .relay
            .receipt_export(&ReceiptRequest {
                since_ms: start,
                until_ms: now,
                now_ms: now,
                page_size: relay_core::receipts::RECEIPT_PAGE_CAP,
                after: None,
            })
            .unwrap();
        assert!(!page.has_more && page.next_cursor.is_none());
        page
    }

    fn events(&mut self) -> Vec<ReceiptEvent> {
        let page = self.export();
        assert!(page.complete);
        page.events.into_iter().map(|row| row.event).collect()
    }

    fn heartbeat(&mut self) {
        let now = self.bus.relay.relay_now_ms().unwrap();
        self.bus
            .relay
            .write_heartbeat(
                &WatcherHeartbeat {
                    machine: self.settings.machine.value.clone(),
                    pid: 1,
                    version: "controlled-component".into(),
                    started_at_ms: now,
                    last_tick_ms: now,
                    last_sweep_ms: Some(now),
                    sweep_secs: 15,
                    herdr_ok: true,
                    herdr_blocks_delivery: false,
                    herdr_waiting_leads: Vec::new(),
                    herdr_problem: None,
                    redis_ok: true,
                    leads_watched: 3,
                    otlp: None,
                    fleet_failed_sources: Vec::new(),
                    capacity_failure: None,
                    fleet_lanes_dropped: 0,
                    last_error: None,
                },
                Duration::from_secs(60),
            )
            .unwrap();
    }
}

fn report(output: &str) -> serde_json::Value {
    assert!(output.ends_with('\n') && !output.ends_with("\n\n"));
    assert_eq!(
        output.lines().count(),
        1,
        "JSON is one compact line even for multiline text"
    );
    serde_json::from_str(output).unwrap()
}

#[test]
#[trace("FR-041-AC-3", "FR-010-AC-1", "FR-041-AC-4")]
fn qualified_send_stalled_recipient_probe_preserves_enqueue_within_the_original_bound() {
    let mut fixture = Fixture::new("bounded-probe", "component-host");
    let states: Vec<_> = fixture
        .records
        .iter()
        .map(|record| {
            fixture
                .bus
                .relay
                .registration_state(&record.subject)
                .unwrap()
        })
        .collect();
    let upstream = fixture
        .bus
        .url
        .trim_start_matches("redis://")
        .to_socket_addrs()
        .unwrap()
        .next()
        .unwrap();
    let args = ["send", "component-host:work:receiver", "bounded-probe-body"];
    let started = Instant::now();
    let (healthy, output, calls) = fixture.invoke(&args, Some("sender-native"), b"");
    let baseline = started.elapsed();
    healthy.unwrap();
    assert_eq!(calls, 0);
    assert!(output.contains("(no watcher heartbeat"), "{output}");
    let first_rows = fixture.rows(1);
    assert_eq!(first_rows.len(), 1);
    let original = fixture
        .events()
        .into_iter()
        .filter(|event| event.outcome == ReceiptOutcome::Queued)
        .collect::<Vec<_>>();
    assert_eq!(original.len(), 1);
    let proxy = recipient_probe::stall_on_recipient_probe(
        upstream,
        fixture
            .bus
            .key(&format!("inbox:{}", fixture.records[1].registration.name)),
        fixture.bus.key("health:watcher:component-host"),
    );
    let started = Instant::now();
    let (result, output, calls) = fixture.invoke_at(&args, Some("sender-native"), b"", &proxy);
    let took = started.elapsed();
    result.unwrap();
    assert_eq!(
        calls, 0,
        "qualified caller requires no local topology fallback"
    );
    assert_eq!(output, "queued for component-host:work:receiver\n");
    let bound = baseline + Duration::from_millis(250 + 150);
    assert!(
        took < bound,
        "took {took:?}, baseline {baseline:?}: more than one 250 ms bound"
    );
    assert!(
        took >= Duration::from_millis(200),
        "the probe waited: {took:?}"
    );
    let rows = fixture.rows(1);
    assert_eq!(
        rows.len(),
        2,
        "the protected enqueue precedes the stalled probe"
    );
    assert!(
        rows.contains(&first_rows[0]),
        "the first original is retained"
    );
    assert!(fixture.rows(0).is_empty() && fixture.rows(2).is_empty());
    let queued = fixture
        .events()
        .into_iter()
        .filter(|event| event.outcome == ReceiptOutcome::Queued)
        .collect::<Vec<_>>();
    assert_eq!(queued.len(), 2);
    assert_eq!(
        queued
            .iter()
            .filter(|event| event.original_id == original[0].original_id)
            .count(),
        1
    );
    assert_ne!(queued[0].original_id, queued[1].original_id);
    for event in queued {
        assert_eq!(event.sender, "component-host:work:sender");
        assert_eq!(event.target, fixture.records[1].registration.name.as_str());
    }
    for (record, state) in fixture.records.iter().zip(states) {
        assert_eq!(
            fixture
                .bus
                .relay
                .registration_state(&record.subject)
                .unwrap(),
            state,
            "courtesy probe failure cannot change native authority or original clocks"
        );
    }
}

#[test]
#[trace("FR-1580-AC-4", "FR-081-AC-2")]
fn qualified_send_reports_original_id_and_current_state_for_an_explicit_retry_key() {
    let mut fixture = Fixture::new("m17-explicit-key", "component-host");
    let args = [
        "send",
        "component-host:work:receiver",
        "retry-safe body",
        "--idempotency-key",
        "m17-cli-operation-001",
    ];
    let (first_result, first_output, _) = fixture.invoke(&args, Some("sender-native"), b"");
    first_result.unwrap();
    let (retry_result, retry_output, _) = fixture.invoke(&args, Some("sender-native"), b"");
    retry_result.unwrap();
    assert_eq!(fixture.rows(1).len(), 1, "retry adds no second inbox entry");
    assert!(first_output.contains("message ") && first_output.contains("current queued"));
    assert!(retry_output.contains("message ") && retry_output.contains("existing"));
    assert!(retry_output.contains("current queued"));
}

#[test]
#[trace(
    "FR-010-AC-1",
    "FR-010-AC-8",
    "FR-012-AC-6",
    "FR-049-AC-1",
    "FR-041-AC-4"
)]
fn qualified_send_literal_sources_peek_and_pop_preserve_exact_order_json_and_custody() {
    let mut fixture = Fixture::new("literal-inbox", "component-host");
    let states: Vec<_> = fixture
        .records
        .iter()
        .map(|record| {
            fixture
                .bus
                .relay
                .registration_state(&record.subject)
                .unwrap()
        })
        .collect();
    let destination = "component-host:work:receiver";
    let bodies = [
        "  first `function` [criteria] $(literal) λ\ntrailing \n",
        "second \"quoted\" 'apostrophe'\tλ\n",
        "third balanced [body] `code`\n",
    ];
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), bodies[0]).unwrap();
    for (args, input) in [
        (
            vec!["send", destination, "--file", file.path().to_str().unwrap()],
            &b""[..],
        ),
        (
            vec!["send", destination, "--file", "-"],
            bodies[1].as_bytes(),
        ),
        (vec!["send", destination, "-"], bodies[2].as_bytes()),
    ] {
        let before = fixture.rows(1).len();
        let (result, output, calls) = fixture.invoke(&args, Some("sender-native"), input);
        result.unwrap();
        assert_eq!(calls, 0, "current M15/M16 proof avoids topology fallback");
        assert!(
            output.starts_with(
                "queued for component-host:work:receiver (no watcher heartbeat from component-host,"
            ),
            "{output}"
        );
        assert_eq!(fixture.rows(1).len(), before + 1);
        assert!(fixture.rows(0).is_empty() && fixture.rows(2).is_empty());
    }
    fixture
        .bus
        .rpush_raw(fixture.records[1].registration.name.as_str(), b"not json");
    let original_rows = fixture.rows(1);
    let original_custody = fixture.custody();
    for _ in 0..2 {
        let (result, output, calls) = fixture.invoke(
            &["inbox", "--peek", "--json", "--max", "2"],
            Some("receiver-native"),
            b"",
        );
        result.unwrap();
        assert_eq!(calls, 0);
        let value = report(&output);
        assert_eq!(value["messages"].as_array().unwrap().len(), 2);
        assert_eq!(value["messages"][0]["text"], bodies[0]);
        assert_eq!(value["messages"][1]["text"], bodies[1]);
        assert_eq!(value["rejected"], serde_json::json!([]));
        assert_eq!(fixture.rows(1), original_rows);
        assert_eq!(fixture.custody(), original_custody);
    }
    let (result, output, _) = fixture.invoke(&["inbox", "--json"], Some("receiver-native"), b"");
    result.unwrap();
    let value = report(&output);
    assert!(output.starts_with("{\"messages\":[{\"from\":\"component-host:work:sender\",\"to\":\"component-host:work:receiver\",\"text\":"));
    let messages = value["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 3);
    for (message, expected) in messages.iter().zip(bodies) {
        assert_eq!(message.as_object().unwrap().len(), 5);
        assert_eq!(message["from"], "component-host:work:sender");
        assert_eq!(message["to"], destination);
        assert_eq!(message["text"], expected);
        assert!(message["sent_at_ms"].as_i64().unwrap() > 0);
        let rendered = message["rendered"].as_str().unwrap();
        assert!(rendered.starts_with("[ix-relay] from component-host:work:sender (sent "));
        assert!(!rendered.contains("watcher heartbeat") && !rendered.contains("waiting, reason="));
    }
    assert_eq!(value["rejected"].as_array().unwrap().len(), 1);
    assert!(
        value["rejected"][0]
            .as_str()
            .unwrap()
            .contains("corrupt record")
    );
    assert!(fixture.rows(1).is_empty());
    let (result, empty, _) = fixture.invoke(&["inbox", "--json"], Some("receiver-native"), b"");
    result.unwrap();
    assert_eq!(empty, "{\"messages\":[],\"rejected\":[]}\n");
    let page = fixture.export();
    assert!(
        !page.complete
            && page
                .reasons
                .contains(&relay_core::receipts::ReceiptCoverageReason::RecordingGap),
        "the corrupt removed row remains an explicit receipt coverage gap"
    );
    let events: Vec<_> = page.events.into_iter().map(|row| row.event).collect();
    let queued: Vec<_> = events
        .iter()
        .filter(|event| event.outcome == ReceiptOutcome::Queued)
        .collect();
    let removed: Vec<_> = events
        .iter()
        .filter(|event| event.outcome == ReceiptOutcome::Removed)
        .collect();
    assert_eq!(queued.len(), 3);
    assert_eq!(removed.len(), 3);
    assert_eq!(
        queued
            .iter()
            .map(|event| &event.original_id)
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        3
    );
    for original in queued {
        assert_eq!(original.sender, "component-host:work:sender");
        assert_eq!(
            original.target,
            fixture.records[1].registration.name.as_str()
        );
        assert_eq!(
            removed
                .iter()
                .filter(|event| event.original_id == original.original_id)
                .count(),
            1
        );
    }
    for (record, state) in fixture.records.iter().zip(states) {
        assert_eq!(
            fixture
                .bus
                .relay
                .registration_state(&record.subject)
                .unwrap(),
            state,
            "raw caller acquisition and business retries cannot reissue a native generation or reset original clocks"
        );
    }
}

#[test]
#[trace("FR-010-AC-8", "FR-010-AC-9")]
fn invalid_body_sources_fail_before_dispatch_and_ordinary_argv_punctuation_is_preserved() {
    let mut fixture = Fixture::new("body-refusals", "component-host");
    let before = fixture.custody();
    let directory = tempfile::tempdir().unwrap();
    let missing_file = directory.path().join("missing-message.md");
    for (args, input) in [
        (vec!["send", "component-host:work:receiver"], vec![]),
        (
            vec![
                "send",
                "component-host:work:receiver",
                "--file",
                missing_file.to_str().unwrap(),
            ],
            vec![],
        ),
        (
            vec!["send", "component-host:work:receiver", "--file", "-"],
            vec![],
        ),
        (
            vec!["send", "component-host:work:receiver", "--file", "-"],
            vec![0xff],
        ),
        (
            vec!["send", "component-host:work:receiver", "--file", "-"],
            b"unsafe\x1b".to_vec(),
        ),
        (
            vec!["send", "component-host:work:receiver", "--file", "-"],
            vec![b'x'; relay_core::MAX_MESSAGE_BYTES + 1],
        ),
        (
            vec!["send", "component-host:work:receiver", "fixed `` today"],
            vec![],
        ),
        (
            vec!["send", "component-host:work:receiver", "fixed $() today"],
            vec![],
        ),
        (
            vec![
                "send",
                "component-host:work:receiver",
                "body",
                "--file",
                "-",
            ],
            vec![],
        ),
    ] {
        let (result, output, calls) = fixture.invoke(&args, Some("sender-native"), &input);
        assert!(result.is_err());
        assert!(output.is_empty());
        assert_eq!(calls, 0);
        assert_eq!(fixture.custody(), before);
    }
    for body in [
        "don't retry",
        "Peter's [balanced] `fix`",
        "check [cut and `unfinished",
    ] {
        let (result, _, _) = fixture.invoke(
            &["send", "component-host:work:receiver", body],
            Some("sender-native"),
            b"",
        );
        result.unwrap();
        let popped = fixture
            .bus
            .relay
            .pop_inbox(&fixture.records[1].registration.name, NonZeroUsize::MIN)
            .unwrap();
        assert_eq!(popped.messages.len(), 1);
        assert_eq!(popped.messages[0].text, body);
    }
}

#[test]
#[trace("FR-010-AC-1", "FR-041-AC-4")]
fn broadcast_queues_one_original_per_other_lead_and_prints_no_recipient_state() {
    let mut fixture = Fixture::new("broadcast", "component-host");
    fixture.heartbeat();
    let (result, output, _) = fixture.invoke(
        &["send", "all", "broadcast body"],
        Some("sender-native"),
        b"",
    );
    result.unwrap();
    assert!(output.starts_with("queued for 2: "), "{output}");
    assert!(
        output.contains("component-host:work:receiver")
            && output.contains("component-host:work:neighbour")
    );
    assert!(
        !output.contains("heartbeat") && !output.contains("waiting") && !output.contains("reason=")
    );
    assert!(fixture.rows(0).is_empty());
    assert_eq!(fixture.rows(1).len(), 1);
    assert_eq!(fixture.rows(2).len(), 1);
    for session in ["receiver-native", "neighbour-native"] {
        let (result, output, _) = fixture.invoke(&["inbox", "--json"], Some(session), b"");
        result.unwrap();
        let value = report(&output);
        assert_eq!(value["messages"][0]["text"], "broadcast body");
        assert_eq!(value["messages"][0]["to"], "all");
        assert!(
            value["messages"][0]["rendered"]
                .as_str()
                .unwrap()
                .starts_with("[ix-relay] from component-host:work:sender (to all) ")
        );
    }
}

#[test]
#[trace("FR-041-AC-1", "FR-041-AC-7")]
fn delivery_status_keeps_activity_transport_acknowledgment_and_consumption_separate() {
    let mut fixture = Fixture::new("delivery-status", "component-host");
    fixture.heartbeat();
    fixture
        .bus
        .relay
        .record_activity(
            &"component-host:work:receiver".parse().unwrap(),
            &relay_core::activity::ActivityEvent::new(
                relay_core::activity::ActivityKind::PreTool,
                relay_core::activity::Harness::Claude,
                "receiver-native",
                crate::now_ms(),
            ),
        )
        .unwrap();
    let (result, output, _) = fixture.invoke(
        &[
            "send",
            "component-host:work:receiver",
            "content-not-in-status",
        ],
        Some("sender-native"),
        b"",
    );
    result.unwrap();
    assert!(
        output.contains("watcher heartbeat from component-host")
            && output.contains("reason=recipient_mid_turn"),
        "{output}"
    );
    let (result, output, _) = fixture.invoke(
        &["delivery-status", "component-host:work:receiver", "--json"],
        None,
        b"",
    );
    result.unwrap();
    let queued = report(&output);
    assert_eq!(queued["queue_reason"], "recipient_mid_turn");
    assert_eq!(queued["recipient_input"], "not_codex");
    assert_eq!(queued["messages"][0]["state"], "queued");
    assert_eq!(queued["messages"][0]["consumption"], "unconfirmed");
    assert!(!output.contains("content-not-in-status"));
    let original = queued["messages"][0]["message_id"].clone();
    let target = &fixture.records[1].registration.name;
    let popped = fixture
        .bus
        .relay
        .pop_inbox_budget(
            target,
            NonZeroUsize::MIN,
            16 * 1024,
            Claim::new(Popper::Watcher),
        )
        .unwrap();
    assert_eq!(popped.messages.len(), 1);
    assert!(
        fixture
            .bus
            .relay
            .ack_delivered(
                target,
                popped.batch.unwrap(),
                Popper::Watcher,
                DeliveryEvidence::HerdrPrompt
            )
            .unwrap()
    );
    let (result, output, _) = fixture.invoke(
        &["delivery-status", "component-host:work:receiver", "--json"],
        None,
        b"",
    );
    result.unwrap();
    let acknowledged = report(&output);
    assert_eq!(acknowledged["messages"][0]["message_id"], original);
    assert_eq!(acknowledged["messages"][0]["state"], "acknowledged");
    assert_eq!(
        acknowledged["messages"][0]["reason"],
        "transport_acknowledged"
    );
    assert_eq!(acknowledged["messages"][0]["consumption"], "unconfirmed");
    assert_eq!(acknowledged["queue_reason"], "recipient_mid_turn");
}

#[test]
#[trace("FR-041-AC-5")]
fn qualified_recipient_with_a_long_machine_name_gets_only_the_plain_confirmation() {
    let host = "h".repeat(33);
    let mut fixture = Fixture::new("long-host", &host);
    let destination = format!("{host}:work:receiver");
    let (result, output, _) = fixture.invoke(
        &["send", &destination, "private status"],
        Some("sender-native"),
        b"",
    );
    result.unwrap();
    assert_eq!(output, format!("queued for {destination}\n"));
    assert_eq!(fixture.rows(1).len(), 1);
}

#[test]
#[trace("FR-012-AC-6", "FR-012-AC-7")]
fn explicit_peek_address_requires_a_current_unique_proof_before_it_reads_the_queue() {
    let mut fixture = Fixture::new("peek-as", "component-host");
    let (result, _, _) = fixture.invoke(
        &[
            "send",
            "component-host:work:receiver",
            "retained address original",
        ],
        Some("sender-native"),
        b"",
    );
    result.unwrap();
    let original = fixture.custody();
    let (result, output, calls) = fixture.invoke(
        &[
            "inbox",
            "--peek",
            "--json",
            "--as",
            "component-host:work:receiver",
        ],
        None,
        b"",
    );
    result.unwrap();
    assert_eq!(calls, 0);
    let value = report(&output);
    assert_eq!(value["messages"][0]["text"], "retained address original");
    assert_eq!(fixture.custody(), original);
    for address in [
        "component-host:work:missing",
        "unavailable-host:work:receiver",
    ] {
        let (result, output, calls) =
            fixture.invoke(&["inbox", "--peek", "--as", address], None, b"");
        assert!(result.is_err());
        assert!(output.is_empty());
        assert_eq!(calls, 0);
        assert_eq!(fixture.custody(), original);
    }
    let mut moved = fixture.records[1].registration.clone();
    moved.place.as_mut().unwrap().tab = "moved-receiver".into();
    let mut association = fixture.records[1].association.clone();
    association.address = "component-host:work:moved-receiver".parse().unwrap();
    fixture
        .registry
        .relocate(&mut fixture.bus.relay, moved, association);
    let after_move = fixture.custody();
    let (result, output, calls) = fixture.invoke(
        &["inbox", "--peek", "--as", "component-host:work:receiver"],
        None,
        b"",
    );
    assert!(result.is_err());
    assert!(output.is_empty());
    assert_eq!(calls, 0);
    assert_eq!(fixture.custody(), after_move);
    assert_eq!(
        after_move, original,
        "moving a binding grants no original-custody settlement"
    );
}

#[test]
#[trace("FR-1575-AC-4", "FR-1576-AC-4")]
fn missing_invalid_stale_and_foreign_raw_callers_cannot_read_or_change_original_custody() {
    for case in ["missing", "invalid", "stale", "foreign"] {
        let mut fixture = Fixture::new(case, "component-host");
        let (result, _, _) = fixture.invoke(
            &["send", "component-host:work:receiver", "original retained"],
            Some("sender-native"),
            b"",
        );
        result.unwrap();
        let mut foreign_state = None;
        let raw = match case {
            "missing" => None,
            "invalid" => Some("invalid\nthread"),
            "stale" => {
                let mut moved = fixture.records[0].registration.clone();
                moved.place.as_mut().unwrap().tab = "moved-sender".into();
                let mut association = fixture.records[0].association.clone();
                association.address = "component-host:work:moved-sender".parse().unwrap();
                fixture
                    .registry
                    .relocate(&mut fixture.bus.relay, moved, association);
                Some("sender-native")
            }
            "foreign" => {
                let registry = QualifiedRegistry::new("foreign-host".parse().unwrap());
                let (metadata, association) = source_facts(
                    &"foreign-host".parse().unwrap(),
                    "foreign-native",
                    "foreign",
                    4,
                );
                let record = registry.admit(metadata, association, None);
                let mut client = registry.configure(
                    Relay::connect(&fixture.bus.url, Duration::from_secs(3))
                        .unwrap()
                        .with_prefix(fixture.bus.prefix.clone()),
                );
                let state = registry.enroll(&mut client, &record);
                foreign_state = Some((record.subject, state));
                Some("foreign-native")
            }
            _ => unreachable!(),
        };
        let states: Vec<_> = fixture
            .records
            .iter()
            .map(|record| {
                fixture
                    .bus
                    .relay
                    .registration_state(&record.subject)
                    .unwrap()
            })
            .collect();
        let originals = fixture.custody();
        let events = fixture.events();
        let (result, output, calls) = fixture.invoke(&["inbox", "--count"], raw, b"");
        assert!(result.is_err());
        assert!(output.is_empty());
        assert_eq!(
            calls,
            if matches!(case, "missing" | "invalid") {
                0
            } else {
                3
            }
        );
        assert_eq!(fixture.custody(), originals);
        assert_eq!(fixture.events(), events);
        for (record, state) in fixture.records.iter().zip(states) {
            assert_eq!(
                fixture
                    .bus
                    .relay
                    .registration_state(&record.subject)
                    .unwrap(),
                state
            );
        }
        if let Some((subject, state)) = foreign_state {
            assert_eq!(
                fixture.bus.relay.registration_state(&subject).unwrap(),
                Some(state)
            );
        }
    }
}
