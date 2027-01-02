// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Protocol-fixture custody and route tests over private Redis. These fixtures
//! do not qualify native servers or another operating system.

use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

use relay_core::{Claim, Now, Popper};

use super::*;
use crate::codex::queue_admin::prune_thread;

const SPEC: &str =
    include_str!("../../../../spec/functional/FR-082-codex-lane-delivery-state-machine.md");
const WITH_CODEX: [&str; 5] = ["Queued", "Steered", "Typed", "Unconfirmed", "TakingBack"];
/// The text of the one message a scenario follows.
const BODY: &str = "take T-0";
const MINUTE: Duration = Duration::from_secs(60);

/// The cells of every row in the specification whose first cell is `letter` and a number.
fn rows(letter: char) -> Vec<Vec<&'static str>> {
    SPEC.lines()
        .filter_map(|line| {
            let cells: Vec<_> = line.trim_matches('|').split('|').map(str::trim).collect();
            let number = cells.first()?.strip_prefix(letter)?;
            (cells.len() > 1 && number.parse::<u32>().is_ok()).then_some(cells)
        })
        .collect()
}

/// Every state that `named` in the specification stands for.
fn states(named: &'static str) -> Vec<&'static str> {
    named
        .split(", ")
        .flat_map(|state| {
            if state == "WithCodex" {
                WITH_CODEX.to_vec()
            } else {
                vec![state]
            }
        })
        .collect()
}

/// The specified machine, and which of its transitions happened.
struct Machine {
    /// Identifier, first state, last state.
    allowed: BTreeSet<(&'static str, &'static str, &'static str)>,
}

impl Machine {
    fn specified() -> Self {
        let mut allowed = BTreeSet::new();
        for row in rows('T') {
            for from in states(row[2]) {
                let to = if row[3] == "same" {
                    vec![from]
                } else {
                    states(row[3])
                };
                allowed.extend(to.into_iter().map(|to| (row[0], from, to)));
            }
        }
        Self { allowed }
    }

    /// Runs `event`, which must take the message along `path` and nowhere else.
    fn step(
        &mut self,
        fleet: &mut Fleet,
        path: &[&'static str],
        to: &str,
        event: impl FnOnce(&mut Fleet),
    ) {
        let from = fleet.state();
        event(fleet);
        let now = fleet.state();
        assert_eq!(now, to, "{path:?} from {from}; log: {:#?}", fleet.log);
        let mut reached = BTreeSet::from([from]);
        for id in path {
            reached = self
                .allowed
                .iter()
                .filter(|(allowed, first, _)| allowed == id && reached.contains(first))
                .map(|(_, _, last)| *last)
                .collect();
            assert!(!reached.is_empty(), "{id} of {path:?} does not follow");
        }
        assert!(reached.contains(now), "{path:?} from {from} ends in {now}");
        // `path` is an expected endpoint path, never an observed transition.
        // Production observations are compared independently below.
    }
}

/// The state of an open attempt, from what the watcher keeps on disk about it.
fn attempt_state(path: &Path) -> &'static str {
    let read = |path: &Path| -> Value {
        fs::read(path).map_or(Value::Null, |bytes| serde_json::from_slice(&bytes).unwrap())
    };
    let attempt = read(path);
    let fleet = &attempt["fleet"];
    if !fleet.is_null() {
        let queued = !fleet["accepted"].is_null() && fleet["absent_since_ms"].is_null();
        return if queued { "Queued" } else { "Unconfirmed" };
    }
    let note = read(&path.with_extension("note"));
    let noted = |name: &str| note[name] == true;
    if noted("withdrawing") {
        "TakingBack"
    } else if noted("queued") {
        "Queued"
    } else if noted("taken") {
        "Steered"
    } else if noted("prompted") {
        "Typed"
    } else {
        "Unconfirmed"
    }
}

fn candidate_agent_msg() -> std::path::PathBuf {
    use sha2::{Digest, Sha256};
    use std::io::Read as _;

    let target = std::env::var_os("CARGO_TARGET_DIR")
        .expect("actual hook requires this admitted Cargo job's explicit CARGO_TARGET_DIR");
    let binary = std::path::PathBuf::from(target).join("debug/agent-msg");
    assert!(
        binary.is_file(),
        "same Cargo plan must build agent-msg: {}",
        binary.display()
    );
    let source_directory = std::env::current_dir().expect("this Cargo job's source directory");
    let source = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(&source_directory)
        .output()
        .expect("read this Cargo job's source revision");
    assert!(source.status.success(), "source revision unavailable");
    let source = String::from_utf8(source.stdout).expect("source revision UTF-8");
    let source = source.trim();
    assert!(source.len() == 40 && source.bytes().all(|byte| byte.is_ascii_hexdigit()));
    let mut file = std::fs::File::open(&binary).expect("same-job candidate executable");
    let mut digest = Sha256::new();
    let mut bytes = [0; 64 * 1024];
    loop {
        let length = file.read(&mut bytes).expect("hash candidate executable");
        if length == 0 {
            break;
        }
        digest.update(&bytes[..length]);
    }
    eprintln!(
        "{}",
        json!({
            "evidence_kind": "same_job_candidate_hook",
            "candidate_binary": binary,
            "candidate_sha256": format!("{:x}", digest.finalize()),
            "source_commit": source,
        "source_directory": source_directory,
        })
    );
    binary
}

impl Fleet {
    /// Execute the candidate public hook producer with a genuine cached enrollment.
    /// This observes its real flushed pipe output and Redis settlement, not a
    /// reconstructed pop/ack or a fabricated native turn.
    fn hook_stop(&mut self) -> Value {
        let binary = candidate_agent_msg();
        let lane = self.lanes[0].clone();
        relay_ops::enrollment::enroll(&mut self.relay, &lane).unwrap();
        let mut child = Command::new(binary)
            .args(["hook", "codex"])
            .env("HERDR_ENV", "1")
            .env("IX_RELAY_MACHINE", self.machine.as_str())
            .env("IX_RELAY_URL", std::env::var("IX_RELAY_TEST_URL").unwrap())
            .env("IX_RELAY_PREFIX", &self.prefix)
            .env("HOME", self.home.path())
            .env("CODEX_HOME", self.home.path())
            .env_remove("AGENT_MSG_NAME")
            .env_remove("XDG_CONFIG_HOME")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let input = json!({"hook_event_name": "Stop", "session_id": lane.session_id,
            "cwd": self.home.path(), "last_assistant_message": "fixture turn complete"});
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.to_string().as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let output: Value = serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
            panic!(
                "hook output: {error}; stderr: {}",
                String::from_utf8_lossy(&output.stderr)
            )
        });
        if let Some(text) = output["reason"].as_str() {
            self.hook_output.push(text.to_owned());
        }
        output
    }

    fn kept(&self) -> PathBuf {
        self.home.path().join("ix-relay-state")
    }

    /// The rows of one of the first lane's Redis lists that hold the message.
    fn stored(&self, list: &str) -> Vec<String> {
        let url = std::env::var("IX_RELAY_TEST_URL").unwrap();
        let mut store = redis::Client::open(url).unwrap().get_connection().unwrap();
        let rows: Vec<String> = redis::cmd("LRANGE")
            .arg(format!("{}{list}:{}", self.prefix, self.lanes[0].name))
            .arg(0)
            .arg(-1)
            .query(&mut store)
            .unwrap();
        rows.into_iter().filter(|row| row.contains(BODY)).collect()
    }

    /// Where the message is now.
    fn state(&mut self) -> &'static str {
        if let Some(row) = self.stored("inbox").first() {
            return if row.ends_with(' ') {
                "Redelivered"
            } else {
                "Inbox"
            };
        }
        if !self.stored("deadletter").is_empty() {
            return "DeadLettered";
        }
        let attempt = fs::read_dir(self.kept().join("codex"))
            .into_iter()
            .flatten()
            .map(|entry| entry.unwrap().path())
            .find(|path| path.extension().is_some_and(|kind| kind == "json"));
        if let Some(attempt) = attempt {
            return attempt_state(&attempt);
        }
        if !self.stored("inflight").is_empty() {
            return "Popped";
        }
        let pruned = fs::read_to_string(self.kept().join("codex-queue-pruned.jsonl"));
        let read = self.hook_output.iter().any(|text| text.contains(BODY))
            || self
                .thread(0)
                .reads
                .iter()
                .any(|(_, text)| text.contains(BODY));
        let replaced = || {
            let url = std::env::var("IX_RELAY_TEST_URL").unwrap();
            let mut store = redis::Client::open(url).unwrap().get_connection().unwrap();
            let receipts: redis::Value = redis::cmd("XRANGE")
                .arg(format!("{}receipts", self.prefix))
                .arg("-")
                .arg("+")
                .query(&mut store)
                .unwrap();
            format!("{receipts:?}").contains("superseded_assignment")
        };
        match (read, pruned.is_ok_and(|kept| kept.contains(BODY))) {
            (true, false) => "Read",
            (false, true) => "Removed",
            (false, false) if replaced() => "Removed",
            other => panic!("the message is lost: {other:?}; log: {:#?}", self.log),
        }
    }

    /// Lets the lease of everything in flight expire, as if no watcher had run for `after`.
    fn lease_expires(&mut self, after: Duration) {
        let at = self.relay.relay_now_ms().unwrap() + i64::try_from(after.as_millis()).unwrap();
        let lead = self.lanes[0].name.clone();
        self.relay.reap_expired(&lead, Now::AtMs(at)).unwrap();
    }

    /// A consumer takes the message and says nothing more.
    fn popped_by(&mut self, popper: Popper) -> BatchId {
        let lead = self.lanes[0].name.clone();
        let one = NonZeroUsize::MIN;
        self.relay
            .pop_inbox_budget(&lead, one, 16 * 1024, Claim::new(popper))
            .unwrap()
            .batch
            .unwrap()
    }

    /// Ticks as a watcher with real waits does, until the message has left the relay inbox.
    fn hand_over_in_a_hurry(&mut self) {
        self.herdr = impatient(self.panes(), self.home.path());
        self.ticks_until(MINUTE, |fleet| fleet.stored("inbox").is_empty());
    }

    /// Herdr's view of the same lanes, with what their terminals do.
    fn panes(&self) -> Panes {
        let mut panes = Panes::new(&self.daemon, &self.lanes);
        panes.typing = Arc::clone(&self.herdr.herdr().typing);
        panes.live = RefCell::new(self.herdr.herdr().live.borrow().clone());
        panes.home_takes = Cell::new(self.herdr.herdr().home_takes.get());
        panes
    }
}

/// How a scenario's message reaches its lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Mail for an idle lane.
    Notice,
    /// A Board recovery wake for an idle lane.
    Wake,
    /// A managed assignment for an idle lane.
    Order,
    /// A managed assignment for a lane in a turn that the daemon runs.
    Steered,
    /// The same for a turn that only its terminal reaches.
    Typed,
}

impl Kind {
    const EXACT: [Self; 4] = [Self::Wake, Self::Order, Self::Steered, Self::Typed];

    fn in_turn(self) -> bool {
        matches!(self, Self::Steered | Self::Typed)
    }
}

/// A lane with one message of `kind` in its inbox. Its history is larger than one answer of
/// the app server may be.
fn sent(test: &str, kind: Kind) -> Option<Fleet> {
    sent_home(test, kind, InitialHome::Own)
}

fn sent_home(test: &str, kind: Kind, home: InitialHome) -> Option<Fleet> {
    let runs = if kind == Kind::Typed {
        Runs::Embedded
    } else {
        Runs::Loaded
    };
    let mut fleet =
        Fleet::registered_home(&format!("machine-{test}-{kind:?}"), &[runs], home, true)?;
    let output = json!({"type": "commandExecution", "id": "x", "output": "x".repeat(1_500_000)});
    fleet.thread(0).turns[0].2.push(output.clone());
    if kind.in_turn() {
        fleet.orchestrated_by(COORDINATOR);
        fleet.thread(0).begin(vec![output]);
    }
    match kind {
        Kind::Notice => fleet.notice(0, BODY, now_ms()),
        Kind::Wake => {
            let mut wake = fleet.message(0, BODY, now_ms());
            wake.from = "ix-board-recovery".parse().unwrap();
            fleet.relay.send(&wake).unwrap();
        }
        Kind::Order | Kind::Steered | Kind::Typed => fleet.order(0, now_ms()),
    }
    Some(fleet)
}

/// The same, and a person starts a turn just before the watcher's item is queued.
fn overtaken(test: &str, kind: Kind) -> Option<Fleet> {
    let fleet = sent(test, kind)?;
    fleet.thread(0).human_first = true;
    Some(fleet)
}

fn tick_once(fleet: &mut Fleet) {
    fleet.tick();
}

/// A tick of a watcher that looks for the first time after `by`.
fn tick_after(by: Duration) -> impl FnOnce(&mut Fleet) {
    move |fleet| {
        fleet.files_back("codex", by);
        fleet.tick();
    }
}

fn mail_waits_or_is_not_sent(machine: &mut Machine) -> Option<()> {
    let mut fleet = sent("held", Kind::Notice)?;
    fleet.thread(0).begin(Vec::new());
    machine.step(&mut fleet, &["T1"], "Inbox", tick_once);
    machine.step(&mut fleet, &["T2"], "Read", |fleet| {
        let output = fleet.hook_stop();
        assert_eq!(output["decision"], "block");
        assert!(output["reason"].as_str().unwrap().contains(BODY));
        assert!(fleet.stored("inbox").is_empty());
        assert!(fleet.stored("inflight").is_empty());
    });

    let mut fleet = sent("refused", Kind::Notice)?;
    fleet
        .daemon
        .lock()
        .unwrap()
        .refused
        .insert("thread/queue/add");
    machine.step(&mut fleet, &["T3", "T6"], "Inbox", tick_once);

    let mut fleet = sent("refused-late", Kind::Notice)?;
    {
        let mut daemon = fleet.daemon.lock().unwrap();
        daemon.refused.insert("thread/queue/add");
        daemon.slow.insert("thread/queue/add");
    }
    machine.step(&mut fleet, &["T3", "T10"], "Unconfirmed", |fleet| {
        fleet.hand_over_in_a_hurry();
    });
    fleet.thread(0).begin(Vec::new());
    machine.step(&mut fleet, &["T14"], "Inbox", |fleet| {
        fleet.ticks_until(MINUTE, |fleet| !fleet.stored("inbox").is_empty());
    });

    let mut fleet = sent("replaced", Kind::Order)?;
    fleet.order(1, now_ms());
    // The later assignment settles too, so that the only attempts left would be the first's.
    machine.step(&mut fleet, &["T3", "T5"], "Removed", |fleet| fleet.ticks(3));
    let reads = fleet.thread(0).reads.clone();
    assert_eq!(bodies(&reads), [(Read::Turn, vec!["take T-1"])]);
    Some(())
}

fn a_queued_item_is_read_or_taken_back(machine: &mut Machine) -> Option<()> {
    let mut fleet = overtaken("queued", Kind::Notice)?;
    machine.step(&mut fleet, &["T3", "T7"], "Queued", tick_once);
    fleet.thread(0).end_turn();
    machine.step(&mut fleet, &["T18"], "Read", tick_once);

    let mut fleet = overtaken("taken-back", Kind::Notice)?;
    machine.step(&mut fleet, &["T3", "T7"], "Queued", tick_once);
    let late = Duration::from_secs(11);
    machine.step(&mut fleet, &["T19", "T21"], "Inbox", tick_after(late));
    assert!(fleet.thread(0).queue.is_empty());

    let mut fleet = overtaken("taken-by-a-turn", Kind::Notice)?;
    machine.step(&mut fleet, &["T3", "T7"], "Queued", tick_once);
    fleet.daemon.lock().unwrap().turn_ends_first = true;
    machine.step(&mut fleet, &["T19", "T22"], "Read", tick_after(late));

    let mut fleet = overtaken("removal-lost", Kind::Notice)?;
    machine.step(&mut fleet, &["T3", "T7"], "Queued", tick_once);
    let delete = "thread/queue/delete";
    fleet.daemon.lock().unwrap().unanswered.insert(delete);
    machine.step(&mut fleet, &["T19"], "TakingBack", tick_after(late));
    machine.step(&mut fleet, &["T23"], "TakingBack", tick_once);
    let gone = Duration::from_secs(46);
    machine.step(&mut fleet, &["T30"], "Redelivered", tick_after(gone));

    let mut fleet = overtaken("pruned", Kind::Notice)?;
    machine.step(&mut fleet, &["T3", "T7"], "Queued", tick_once);
    machine.step(&mut fleet, &["T20"], "Removed", |fleet| {
        let session = fleet.lanes[0].session_id.clone().unwrap();
        prune_thread(fleet.home.path(), &fleet.kept(), session.as_str());
        fleet.tick();
    });
    Some(())
}

fn a_send_without_an_answer_is_settled_by_evidence(machine: &mut Machine) -> Option<()> {
    let add = "thread/queue/add";
    let mut fleet = overtaken("answer-lost", Kind::Notice)?;
    fleet.daemon.lock().unwrap().unanswered.insert(add);
    machine.step(&mut fleet, &["T3", "T10"], "Unconfirmed", tick_once);
    machine.step(&mut fleet, &["T12"], "Queued", tick_once);

    for kind in [Kind::Notice, Kind::Order] {
        let mut fleet = sent("answer-lost-and-read", kind)?;
        fleet.daemon.lock().unwrap().unanswered.insert(add);
        machine.step(&mut fleet, &["T3", "T10"], "Unconfirmed", tick_once);
        machine.step(&mut fleet, &["T13"], "Read", |fleet| fleet.ticks(2));
        assert_eq!(fleet.thread(0).reads.len(), 1);
    }

    let gone = Duration::from_secs(46);
    let mut fleet = sent("never-arrived", Kind::Notice)?;
    fleet.daemon.lock().unwrap().lost.insert(add);
    machine.step(&mut fleet, &["T3", "T10"], "Unconfirmed", tick_once);
    machine.step(&mut fleet, &["T15"], "Unconfirmed", tick_once);
    fleet.thread(0).begin(Vec::new());
    machine.step(&mut fleet, &["T16"], "Redelivered", tick_after(gone));

    let mut fleet = overtaken("assignment-gone", Kind::Order)?;
    // The second tick records the acceptance in the receipt.
    machine.step(&mut fleet, &["T3", "T7"], "Queued", |fleet| fleet.ticks(2));
    // Fleet custody has no lease that could expire.
    fleet.lease_expires(10 * MINUTE);
    assert_eq!(fleet.state(), "Queued");
    fleet.thread(0).queue.clear();
    machine.step(&mut fleet, &["T31"], "Unconfirmed", tick_once);
    machine.step(&mut fleet, &["T17"], "Inbox", tick_after(gone));

    // The thread is gone: whether its queue was read is unknown, and nobody can read it now.
    let calls = ["thread/queue/list", "thread/turns/list", add];
    for (kind, back) in [(Kind::Notice, "Redelivered"), (Kind::Order, "Inbox")] {
        let left: &[&'static str] = match kind {
            Kind::Order => &["T17"],
            _ => &["T16"],
        };
        let mut fleet = sent("thread-gone", kind)?;
        fleet.daemon.lock().unwrap().lost.insert(add);
        machine.step(&mut fleet, &["T3", "T10"], "Unconfirmed", tick_once);
        fleet.daemon.lock().unwrap().lost.clear();
        fleet.daemon.lock().unwrap().refused.extend(calls);
        machine.step(&mut fleet, &["T15"], "Unconfirmed", tick_once);
        machine.step(&mut fleet, left, back, tick_after(gone));

        let mut fleet = overtaken("thread-gone-queued", kind)?;
        machine.step(&mut fleet, &["T3", "T7"], "Queued", |fleet| fleet.ticks(2));
        fleet.daemon.lock().unwrap().refused.extend(calls);
        machine.step(&mut fleet, &["T31"], "Unconfirmed", tick_once);
        machine.step(&mut fleet, left, back, tick_after(gone));
        // The lane is not silenced: once its thread is back, the message arrives.
        fleet.thread(0).queue.clear();
        fleet.thread(0).end_turn();
        fleet.daemon.lock().unwrap().refused.clear();
        fleet.ticks(3);
        assert_eq!(fleet.state(), "Read");
    }

    let mut fleet = overtaken("late-answer", Kind::Notice)?;
    fleet.daemon.lock().unwrap().slow.insert(add);
    machine.step(&mut fleet, &["T3", "T10"], "Unconfirmed", |fleet| {
        fleet.hand_over_in_a_hurry();
    });
    machine.step(&mut fleet, &["T32"], "Queued", |_| thread::sleep(2 * SLOW));
    Some(())
}

fn an_order_enters_the_running_turn(machine: &mut Machine) -> Option<()> {
    let mut fleet = sent("steered", Kind::Steered)?;
    machine.step(&mut fleet, &["T4", "T8", "T24"], "Read", tick_once);
    assert_eq!(read_midturn(&fleet), [BODY]);

    let mut fleet = sent("steered-late", Kind::Steered)?;
    fleet.daemon.lock().unwrap().slow.insert("turn/steer");
    machine.step(&mut fleet, &["T4", "T10"], "Unconfirmed", |fleet| {
        fleet.hand_over_in_a_hurry();
    });
    machine.step(&mut fleet, &["T32"], "Steered", |_| thread::sleep(2 * SLOW));
    machine.step(&mut fleet, &["T24"], "Read", tick_once);

    let mut fleet = sent("typed", Kind::Typed)?;
    machine.step(&mut fleet, &["T4", "T9"], "Typed", tick_once);
    machine.step(&mut fleet, &["T25"], "Read", tick_once);
    assert_eq!(read_midturn(&fleet), [BODY]);

    let mut fleet = sent("typed-late", Kind::Typed)?;
    fleet.herdr.herdr().typing().answer = Typed::Slow;
    machine.step(&mut fleet, &["T4", "T10"], "Unconfirmed", |fleet| {
        fleet.hand_over_in_a_hurry();
    });
    machine.step(&mut fleet, &["T32"], "Typed", |_| thread::sleep(2 * SLOW));

    let mut fleet = sent("typed-lost", Kind::Typed)?;
    fleet.herdr.herdr().typing().answer = Typed::SubmittedAndLost;
    machine.step(&mut fleet, &["T4", "T9"], "Typed", tick_once);
    machine.step(&mut fleet, &["T26"], "Typed", tick_after(10 * MINUTE));
    fleet.thread(0).end_turn();
    fleet.thread(0).begin(Vec::new());
    machine.step(&mut fleet, &["T26"], "Typed", tick_once);
    let gone = Duration::from_secs(46);
    machine.step(&mut fleet, &["T27"], "Redelivered", tick_after(gone));
    assert_eq!(fleet.herdr.herdr().typing().typed.len(), 1);
    Some(())
}

fn a_lease_that_nobody_renews_expires(machine: &mut Machine) -> Option<()> {
    let expired = |fleet: &mut Fleet| fleet.lease_expires(3 * MINUTE);
    let popped = |fleet: &mut Fleet| {
        fleet.popped_by(Popper::Watcher);
    };
    let mut fleet = sent("watcher-died", Kind::Notice)?;
    for _ in 0..3 {
        machine.step(&mut fleet, &["T3"], "Popped", popped);
        machine.step(&mut fleet, &["T11"], "Redelivered", expired);
    }
    fleet.thread(0).begin(Vec::new());
    machine.step(&mut fleet, &["T1"], "Redelivered", tick_once);
    machine.step(&mut fleet, &["T3"], "Popped", popped);
    machine.step(&mut fleet, &["T29"], "DeadLettered", expired);

    let mut fleet = overtaken("no-watcher-queued", Kind::Notice)?;
    machine.step(&mut fleet, &["T3", "T7"], "Queued", tick_once);
    machine.step(&mut fleet, &["T28"], "Redelivered", expired);
    let mut fleet = sent("no-watcher-typed", Kind::Typed)?;
    machine.step(&mut fleet, &["T4", "T9"], "Typed", tick_once);
    machine.step(&mut fleet, &["T28"], "Redelivered", expired);
    Some(())
}

#[test]
#[trace("FR-082-AC-1", "FR-081-AC-5")]
fn hook_stop_delivers_real_flushed_output_and_settles_once() {
    let Some(mut fleet) = sent("hook-producer", Kind::Notice) else {
        return;
    };
    fleet.thread(0).begin(Vec::new());
    let output = fleet.hook_stop();
    assert_eq!(output["decision"], "block");
    let text = output["reason"].as_str().unwrap();
    assert_eq!(relay_core::rendered_messages(text).len(), 1);
    assert!(text.contains(BODY));
    assert!(fleet.stored("inbox").is_empty());
    assert!(fleet.stored("inflight").is_empty());
    assert!(
        fleet.thread(0).reads.is_empty(),
        "hook pipe output is not native consumption proof"
    );
    let mut store = redis::Client::open(std::env::var("IX_RELAY_TEST_URL").unwrap())
        .unwrap()
        .get_connection()
        .unwrap();
    let receipts: Vec<redis::streams::StreamId> = redis::cmd("XRANGE")
        .arg(format!("{}receipts", fleet.prefix))
        .arg("-")
        .arg("+")
        .query::<redis::streams::StreamRangeReply>(&mut store)
        .unwrap()
        .ids;
    assert!(
        !receipts.is_empty(),
        "real hook must leave settlement receipts"
    );
    let acknowledged = receipts
        .iter()
        .filter(|entry| {
            let event: relay_core::receipts::ReceiptEvent =
                serde_json::from_str(&entry.get::<String>("event").unwrap()).unwrap();
            event.outcome == relay_core::receipts::ReceiptOutcome::Acknowledged
        })
        .count();
    assert_eq!(
        acknowledged, 1,
        "hook must acknowledge exactly one flushed original"
    );
    let settled = receipts.len();
    // A second producer invocation has no output and no new settlement.
    let binary = candidate_agent_msg();
    let output = Command::new(binary)
        .args(["hook", "codex"])
        .env("HERDR_ENV", "1")
        .env("IX_RELAY_MACHINE", fleet.machine.as_str())
        .env("IX_RELAY_URL", std::env::var("IX_RELAY_TEST_URL").unwrap())
        .env("IX_RELAY_PREFIX", &fleet.prefix)
        .env("HOME", fleet.home.path())
        .env_remove("AGENT_MSG_NAME")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut child = output;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(
            json!({"hook_event_name":"Stop",
        "session_id":fleet.lanes[0].session_id})
            .to_string()
            .as_bytes(),
        )
        .unwrap();
    let repeated = child.wait_with_output().unwrap();
    assert!(repeated.status.success());
    assert!(
        repeated.stdout.is_empty(),
        "duplicate hook output: {:?}",
        repeated.stdout
    );
    let count: usize = redis::cmd("XLEN")
        .arg(format!("{}receipts", fleet.prefix))
        .query(&mut store)
        .unwrap();
    assert_eq!(count, settled, "duplicate hook must not settle twice");
}

#[test]
#[trace("FR-075-AC-17", "FR-082-AC-3")]
fn managed_unqualified_running_turn_routes_hold_until_idle_queue() {
    for kind in [Kind::Steered, Kind::Typed] {
        let Some(mut fleet) = sent("r04-held", kind) else {
            return;
        };
        fleet.ticks(3);
        assert_eq!(fleet.waiting(0), 1);
        assert!(fleet.thread(0).reads.is_empty());
        assert!(fleet.herdr.herdr().typing().typed.is_empty());
        assert!(!fleet.daemon.lock().unwrap().methods.contains("turn/steer"));
        fleet.thread(0).end_turn();
        fleet.ticks(3);
        assert_eq!(bodies(&fleet.thread(0).reads), [(Read::Turn, vec![BODY])]);
        assert!(fleet.herdr.herdr().typing().typed.is_empty());
    }
}

#[test]
#[trace("FR-082-AC-1", "FR-075-AC-11")]
fn production_delivery_observations_include_each_intermediate_phase_once() {
    let Some(mut fleet) = sent("observed-managed", Kind::Order) else {
        return;
    };
    fleet.ticks(3);
    assert_eq!(fleet.state(), "Read");
    let observations = fleet.observations.lock().unwrap();
    let phases: Vec<_> = observations
        .iter()
        .map(|observation| format!("{:?}", observation.phase))
        .collect();
    assert_eq!(
        phases,
        [
            "Claimed",
            "Preparing",
            "Submitted",
            "Accepted",
            "ConsumptionPending",
            "Consumed"
        ],
        "producer/store trace must include intermediate phases and reject extra effects"
    );
    let first = observations.first().unwrap();
    assert!(!first.claims.is_empty());
    for observed in observations.iter() {
        assert_eq!(
            observed.batch, first.batch,
            "trace crossed attempt identity"
        );
        assert_eq!(
            observed.claims, first.claims,
            "trace changed original claims"
        );
    }
}

#[test]
#[trace("FR-082-AC-1", "FR-082-AC-5", "FR-1583-AC-2")]
fn production_uncertain_submission_trace_never_reports_acceptance_or_restoration() {
    let Some(mut fleet) = sent("observed-uncertain", Kind::Order) else {
        return;
    };
    fleet.daemon.lock().unwrap().lost.insert("thread/queue/add");
    fleet.tick();
    assert_eq!(fleet.state(), "Unconfirmed");
    let phases = |fleet: &Fleet| {
        fleet
            .observations
            .lock()
            .unwrap()
            .iter()
            .map(|observation| format!("{:?}", observation.phase))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        phases(&fleet),
        ["Claimed", "Preparing", "Submitted", "Unconfirmed"]
    );
    fleet.daemon.lock().unwrap().silent = true;
    fleet.ticks(2);
    assert_eq!(fleet.state(), "Unconfirmed");
    assert_eq!(
        phases(&fleet),
        ["Claimed", "Preparing", "Submitted", "Unconfirmed"],
        "probe retries must not invent acceptance, reset submission or restore custody"
    );
    assert!(fleet.stored("inbox").is_empty());
}

#[test]
#[ignore = "SWM-1465: historical endpoint scenarios include disabled R04 and superseded restore rules; not transition evidence"]
#[trace(
    "FR-075-AC-3",
    "FR-075-AC-4",
    "FR-075-AC-14",
    "FR-082-AC-1",
    "FR-082-AC-4"
)]
fn historical_machine_endpoint_scenarios() {
    let mut machine = Machine::specified();
    let scenarios = [
        mail_waits_or_is_not_sent,
        a_queued_item_is_read_or_taken_back,
        a_send_without_an_answer_is_settled_by_evidence,
        an_order_enters_the_running_turn,
        a_lease_that_nobody_renews_expires,
    ];
    for scenario in scenarios {
        if scenario(&mut machine).is_none() {
            return;
        }
    }
}

#[test]
#[trace("FR-082-AC-1")]
#[ignore = "SWM-1465: FR082 diagram is a historical adapter projection, not complete owner transition evidence"]
fn the_diagram_shows_the_transitions_of_the_table() {
    let diagram = SPEC.split_once("stateDiagram-v2").unwrap().1;
    let diagram = diagram.split_once("```").unwrap().0;
    let mut drawn = BTreeSet::new();
    for line in diagram.lines() {
        let Some((from, rest)) = line.trim().split_once(" --> ") else {
            continue;
        };
        let Some((to, label)) = rest.split_once(": T") else {
            continue;
        };
        let id = label.split(' ').next().unwrap();
        for from in states(from) {
            drawn.insert((format!("T{id}"), from, to));
        }
    }
    let table: BTreeSet<_> = Machine::specified()
        .allowed
        .into_iter()
        .map(|(id, from, to)| (id.to_owned(), from, to))
        .collect();
    assert_eq!(drawn, table);
}

/// Serves one home as the stock app server would, until it is killed. Not a test: the
/// watcher under test starts this program again with this one name.
#[test]
#[ignore = "the app server of another home, started by the tests"]
fn serves_a_home_of_its_own() {
    let (Some(home), Some(socket)) = (
        std::env::var_os("CODEX_HOME").map(PathBuf::from),
        std::env::var_os("IX_TEST_APP_SERVER_SOCKET"),
    ) else {
        return;
    };
    // Its queue store stays open, which tells the watcher whose server this is.
    let store = fs::File::options()
        .create(true)
        .append(true)
        .open(home.join("queue_1.sqlite"))
        .unwrap();
    let kept = home.join("threads.json");
    let daemon: Daemon = serde_json::from_slice(&fs::read(&kept).unwrap()).unwrap();
    let listener = UnixListener::bind(socket).unwrap();
    answer_all(&listener, &Arc::new(Mutex::new(daemon)), &|daemon| {
        let staged = kept.with_extension("new");
        fs::write(&staged, serde_json::to_vec(daemon).unwrap()).unwrap();
        fs::rename(&staged, &kept).unwrap();
    });
    drop(store);
}

/// Starts [`serves_a_home_of_its_own`].
fn launch(home: &Path, socket: &Path) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "codex_lane_tests::machine::serves_a_home_of_its_own",
        ])
        .args(["--ignored", "--nocapture"])
        .env("CODEX_HOME", home)
        .env("IX_TEST_APP_SERVER_SOCKET", socket);
    command
}

/// The home of a lane that the shared daemon does not serve, holding the same thread.
struct OtherHome(tempfile::TempDir);

impl OtherHome {
    fn empty() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn of(fleet: &Fleet) -> Self {
        Self::with_history(fleet, false)
    }

    fn with_history(fleet: &Fleet, large: bool) -> Self {
        let home = Self::empty();
        home.seed(fleet, large);
        home
    }

    fn seed(&self, fleet: &Fleet, large: bool) {
        let session = fleet.lanes[0].session_id.clone().unwrap().to_string();
        let daemon = Daemon {
            home: Some(self.path()),
            threads: BTreeMap::from([(
                session,
                Thread {
                    runs: Runs::Embedded,
                    turns: vec![(
                        "turn-0".into(),
                        Some(now_ms() / 1000 - 60),
                        vec![json!({"type":"commandExecution", "id":"prior-output",
                            "output":"x".repeat(if large { 1_500_000 } else { 32 })})],
                    )],
                    queue: Vec::new(),
                    reads: Vec::new(),
                    human_first: false,
                },
            )]),
            ..Daemon::default()
        };
        fs::write(
            self.0.path().join("threads.json"),
            serde_json::to_vec(&daemon).unwrap(),
        )
        .unwrap();
    }

    fn path(&self) -> PathBuf {
        self.0.path().canonicalize().unwrap()
    }

    /// What was read there.
    fn reads(&self) -> Vec<(Read, String)> {
        let kept = fs::read(self.0.path().join("threads.json")).unwrap();
        let daemon: Daemon = serde_json::from_slice(&kept).unwrap();
        daemon
            .threads
            .into_values()
            .flat_map(|thread| thread.reads)
            .collect()
    }
}

/// Runs one row of the table of homes for one kind of message, with the home that the row
/// speaks of being the shared daemon's or another one. Returns the server that was used.
fn home_row(row: &[&'static str], kind: Kind, shared: bool) -> Option<&'static str> {
    let [id, _, registered, live, used, change] = *row else {
        panic!("{row:?}");
    };
    let other = OtherHome::empty();
    let recipient_home = match registered {
        "yes" if shared => InitialHome::Own,
        "yes" => InitialHome::External(other.path()),
        "no" => InitialHome::Unknown,
        other => panic!("{other}"),
    };
    let mut fleet = sent_home(&format!("{id}-{shared}"), kind, recipient_home)?;
    other.seed(&fleet, false);
    let daemons = fleet.home.path().canonicalize().unwrap();
    let (named, stranger) = if shared {
        (daemons, other.path())
    } else {
        (other.path(), daemons)
    };
    let slow = live == "no answer in this tick";
    *fleet.herdr.herdr().live.borrow_mut() = match live {
        // Nobody may ask: the answer would hold the mail.
        "not asked" | "not verified" => Live::NotVerified,
        "verified, same home" | "verified, home readable" => Live::In(named.clone()),
        "verified, another home" => Live::In(stranger),
        "verified, home not readable on this host" => Live::HomeNotReadable,
        "no answer in this tick" => Live::In(named.clone()),
        other => panic!("{other}"),
    };
    if slow {
        fleet.herdr.herdr().home_takes.set(2 * SLOW);
    }
    let at = fleet.home.path().to_owned();
    let codex = if slow {
        CodexDeliverer::hurried(at.clone())
    } else {
        CodexDeliverer::at_home(at.clone())
    };
    fleet.herdr = Routed::socket_unavailable(fleet.panes(), "none", Some(at), None)
        .with_codex(Some(codex.launching(launch)));
    fleet.tick();

    let context = format!("{id} {kind:?} shared: {shared}; log: {:#?}", fleet.log);
    let here = fleet.thread(0).reads.len();
    let there = other.reads().len();
    assert!(fleet.thread(0).queue.is_empty(), "{context}");
    let offered = |fleet: &Fleet| {
        let asked = fleet.daemon.lock().unwrap().methods.clone();
        asked.contains("thread/queue/add") || asked.contains("turn/steer")
    };
    let typed = fleet.herdr.herdr().typing().typed.len();
    let held = |fleet: &mut Fleet| {
        assert_eq!((here, there, typed), (0, 0, 0), "{context}");
        assert!(!offered(fleet), "{context}");
        assert_eq!(fleet.state(), "Inbox", "{context}");
    };
    if kind.in_turn() {
        held(&mut fleet);
        return Some("none");
    }
    if used == "none" {
        assert!(matches!(change, "T1" | "T1 or T6"), "{context}");
        held(&mut fleet);
        return Some("none");
    }
    assert!(matches!(change, "T3" | "T3 or T4"), "{context}");
    if shared {
        assert_eq!((here, there), (1, 0), "{context}");
        assert_eq!(typed, usize::from(kind == Kind::Typed), "{context}");
        fleet.ticks(2);
        assert_eq!(fleet.state(), "Read", "{context}");
        return Some("S1");
    }
    if there == 1 {
        assert_eq!((here, there), (0, 1), "{context}");
        assert!(!offered(&fleet), "{context}");
        return Some("S2");
    }
    held(&mut fleet);
    let refused = "role app server opened a different queue database";
    assert!(
        fleet.log.iter().any(|line| line.contains(refused)),
        "{context}"
    );
    Some("S3")
}

#[test]
#[trace("FR-075-AC-10", "FR-075-AC-11", "FR-082-AC-2")]
fn enrolled_home_protocol_rows_cover_both_history_sizes_and_restart_bindings() {
    for explicit in [false, true] {
        for shared in [false, true] {
            for large in [false, true] {
                let label = format!("enrolled-home-{explicit}-{shared}-{large}");
                let private = OtherHome::empty();
                let recipient_home = if shared {
                    InitialHome::Own
                } else {
                    InitialHome::External(private.path())
                };
                let Some(mut fleet) =
                    Fleet::registered_home(&label, &[Runs::Loaded], recipient_home, explicit)
                else {
                    return;
                };
                let output = json!({"type":"commandExecution", "id":"prior-output",
                    "output":"x".repeat(if large { 1_500_000 } else { 32 })});
                fleet.thread(0).turns[0].2.push(output);
                private.seed(&fleet, large);
                let original_home = if shared {
                    fleet.home.path().canonicalize().unwrap()
                } else {
                    private.path()
                };
                assert_eq!(fleet.lanes[0].codex_home.as_ref(), Some(&original_home));
                let original_state = fleet
                    .relay
                    .registration_state(&fleet.native[0].subject)
                    .unwrap();
                *fleet.herdr.herdr().live.borrow_mut() = Live::In(original_home.clone());
                let home = fleet.home.path().to_owned();
                fleet.herdr =
                    Routed::socket_unavailable(fleet.panes(), "none", Some(home.clone()), None)
                        .with_codex(Some(CodexDeliverer::at_home(home).launching(launch)));
                // Lost acceptance forces reconciliation in the persisted original home.
                if shared {
                    fleet
                        .daemon
                        .lock()
                        .unwrap()
                        .unanswered
                        .insert("thread/queue/add");
                }
                fleet.order(0, now_ms());
                fleet.tick();
                let observed_refusal = fleet
                    .log
                    .iter()
                    .find(|line| line.contains("role app server opened a different queue database"))
                    .cloned();
                if observed_refusal.is_none() {
                    let other = OtherHome::of(&fleet);
                    // Only the watcher execution home changes. Recipient native
                    // home and original attempt records remain immutable.
                    fleet.herdr =
                        Routed::socket_unavailable(fleet.panes(), "none", Some(other.path()), None)
                            .with_codex(Some(
                                CodexDeliverer::moved_to(&other.path(), fleet.home.path())
                                    .launching(launch),
                            ));
                    fleet.state = WatcherState::default();
                    fleet.ticks(3);
                    assert!(
                        other.reads().is_empty(),
                        "restart must not send to replacement home"
                    );
                    let (here, there) = (fleet.thread(0).reads.len(), private.reads().len());
                    assert_eq!((here, there), if shared { (1, 0) } else { (0, 1) });
                    assert_eq!(fleet.lanes[0].codex_home.as_ref(), Some(&original_home));
                    assert_eq!(
                        fleet
                            .relay
                            .registration_state(&fleet.native[0].subject)
                            .unwrap(),
                        original_state,
                        "watcher execution home cannot rebind native generation, home, or clocks"
                    );
                } else {
                    assert_eq!(fleet.waiting(0), 1);
                    assert!(fleet.thread(0).reads.is_empty());
                    assert!(private.reads().is_empty());
                }
                let evidence = json!({"row":label, "host_os":std::env::consts::OS,
                    "codex_home_set":explicit, "route":if shared {"shared"} else {"private"},
                    "history_large":large, "original_home":original_home,
                    "shared_reads":fleet.thread(0).reads, "private_reads":private.reads(),
                    "named_refusal":observed_refusal, "log":fleet.log,
                    "evidence_kind":"protocol_fixture_only", "native_qualification":"held",
                    "other_os_execution":"held"});
                if let Some(directory) = std::env::var_os("IX_RELAY_TEST_EVIDENCE_DIR") {
                    let directory = Path::new(&directory);
                    fs::create_dir_all(directory).unwrap();
                    fs::write(
                        directory.join(format!("{label}.json")),
                        serde_json::to_vec_pretty(&evidence).unwrap(),
                    )
                    .unwrap();
                }
                eprintln!("{evidence}");
            }
        }
    }
}

/// The home that is chosen has no such thread, and an attempt outlives its lane's move.
fn other_server_rows() -> Option<[&'static str; 2]> {
    let mut fleet = sent("S4", Kind::Notice)?;
    let session = fleet.lanes[0].session_id.clone().unwrap().to_string();
    let unknown = Thread {
        runs: Runs::Loaded,
        turns: Vec::new(),
        queue: Vec::new(),
        reads: Vec::new(),
        human_first: false,
    };
    // Herdr still needs a thread to show; this one is not the lane's.
    let panes = fleet.panes();
    fleet
        .daemon
        .lock()
        .unwrap()
        .threads
        .insert(session, unknown);
    fleet.herdr = routed(panes, fleet.home.path());
    {
        let mut daemon = fleet.daemon.lock().unwrap();
        daemon.refused = BTreeSet::from([
            "thread/read",
            "thread/turns/list",
            "thread/queue/list",
            "thread/queue/add",
        ]);
    }
    fleet.ticks(2);
    assert_eq!(fleet.state(), "Inbox");
    assert!(fleet.thread(0).reads.is_empty());

    let mut fleet = sent("S5", Kind::Order)?;
    fleet
        .daemon
        .lock()
        .unwrap()
        .unanswered
        .insert("thread/queue/add");
    fleet.tick();
    assert_eq!(fleet.state(), "Unconfirmed");
    let original_registration = fleet.lanes[0].clone();
    let original_state = fleet
        .relay
        .registration_state(&fleet.native[0].subject)
        .unwrap();
    let original_attempts: Vec<_> = fs::read_dir(fleet.kept().join("codex"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .map(|path| serde_json::from_slice::<Value>(&fs::read(path).unwrap()).unwrap())
        .collect();
    assert_eq!(original_attempts.len(), 1);
    assert_eq!(original_attempts[0]["home"], json!(fleet.home.path()));
    let claim = fleet.observations.lock().unwrap()[0].claims[0].clone();
    let original_receipt = fleet
        .relay
        .codex_fleet_receipt(&fleet.lanes[0].name, &claim)
        .unwrap()
        .unwrap();
    assert_eq!(
        original_receipt.submission.as_ref().unwrap().home,
        fleet.home.path()
    );
    let other = OtherHome::of(&fleet);
    fleet.herdr = Routed::socket_unavailable(fleet.panes(), "none", Some(other.path()), None)
        .with_codex(Some(
            CodexDeliverer::moved_to(&other.path(), fleet.home.path()).launching(launch),
        ));
    fleet.state = WatcherState::default();
    fleet.ticks(2);
    assert_eq!(fleet.state(), "Read", "{:#?}", fleet.log);
    assert!(other.reads().is_empty());
    assert_eq!(fleet.lanes[0], original_registration);
    let settled = fleet
        .relay
        .codex_fleet_receipt(&fleet.lanes[0].name, &claim)
        .unwrap()
        .unwrap();
    assert_eq!(settled.claim, original_receipt.claim);
    assert_eq!(settled.batch, original_receipt.batch);
    assert_eq!(settled.session, original_receipt.session);
    assert_eq!(settled.submission, original_receipt.submission);
    assert_eq!(
        settled.managed.as_ref().unwrap().submitted_at_ms,
        original_receipt.managed.as_ref().unwrap().submitted_at_ms
    );
    assert_eq!(
        settled.managed.as_ref().unwrap().deadline_ms,
        original_receipt.managed.as_ref().unwrap().deadline_ms
    );
    assert_eq!(
        fleet
            .relay
            .registration_state(&fleet.native[0].subject)
            .unwrap(),
        original_state,
        "S5 restarts watcher execution without changing recipient home/native/clocks"
    );
    Some(["S4", "S5"])
}

#[test]
#[trace(
    "FR-075-AC-10",
    "FR-075-AC-11",
    "FR-075-AC-15",
    "FR-082-AC-2",
    "FR-082-AC-3"
)]
fn every_row_of_the_home_tables_gives_its_home_and_no_other() {
    let mut servers = BTreeSet::new();
    for row in rows('H') {
        let kinds: &[Kind] = match row[1] {
            "ordinary" => &[Kind::Notice],
            "exact-process work" => &Kind::EXACT,
            "any" => &[
                Kind::Notice,
                Kind::Wake,
                Kind::Order,
                Kind::Steered,
                Kind::Typed,
            ],
            other => panic!("{other}"),
        };
        for kind in kinds {
            let Some(server) = home_row(&row, *kind, true) else {
                return;
            };
            servers.insert(server);
            // The turns of the other home's lane are not running.
            let named_by_the_row = !row[4].contains("shared daemon");
            if named_by_the_row && !kind.in_turn() {
                servers.extend(home_row(&row, *kind, false));
            }
        }
    }
    servers.extend(other_server_rows().unwrap());
    servers.remove("none");
    assert!(servers.contains("S1"));
    assert!(servers.contains("S4"));
    assert!(servers.contains("S5"));
    assert!(
        servers.contains("S2") || servers.contains("S3"),
        "no observed private route or named refusal"
    );
}

/// A batch that may have reached Codex, and then a daemon that says nothing: the operator
/// hears about it, also when no other mail waits, and only once.
#[test]
#[trace("FR-044-AC-21", "FR-082-AC-5")]
fn an_unconfirmed_batch_counts_as_waiting_for_the_operators_notification() {
    for others in [false, true] {
        let test = format!("unconfirmed-alarm-{others}");
        let Some(mut fleet) = Fleet::new(&test, &[Runs::Loaded]) else {
            return;
        };
        fleet.notice(0, BODY, now_ms() - 6 * 60_000);
        {
            let mut daemon = fleet.daemon.lock().unwrap();
            daemon.lost.insert("thread/queue/add");
        }
        fleet.tick();
        assert_eq!(fleet.state(), "Unconfirmed");
        fleet.daemon.lock().unwrap().silent = true;
        if others {
            fleet.notice(0, "later mail", now_ms());
        }
        fleet.ticks(4);
        assert_eq!(fleet.state(), "Unconfirmed");
        let told = fleet.herdr.herdr().notified.borrow().clone();
        assert_eq!(told.len(), 1, "{told:?}");
        assert!(told[0].1.contains("has waited 6 minute(s)"), "{told:?}");
    }
}

/// The home in the record of an open attempt was deleted: nobody can read the message there.
#[test]
#[trace("FR-082-AC-5")]
fn a_deleted_attempt_home_is_unknown_and_never_restores_the_original() {
    let Some(mut fleet) = sent("home-gone", Kind::Notice) else {
        return;
    };
    let add = "thread/queue/add";
    fleet.daemon.lock().unwrap().lost.insert(add);
    fleet.tick();
    assert_eq!(fleet.state(), "Unconfirmed");
    let attempt = fs::read_dir(fleet.kept().join("codex"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.extension().is_some_and(|kind| kind == "json"))
        .unwrap();
    let mut kept: Value = serde_json::from_slice(&fs::read(&attempt).unwrap()).unwrap();
    kept["home"] = json!(fleet.home.path().join("deleted"));
    fs::write(&attempt, kept.to_string()).unwrap();
    fleet.daemon.lock().unwrap().lost.clear();
    fleet.tick();
    assert_eq!(fleet.state(), "Unconfirmed");
    fleet.files_back("codex", Duration::from_secs(46));
    fleet.ticks(3);
    assert_eq!(fleet.state(), "Unconfirmed", "{:#?}", fleet.log);
    assert!(fleet.thread(0).reads.is_empty());
    assert!(fleet.stored("inbox").is_empty());
}

#[test]
#[trace("FR-082-AC-1", "FR-082-AC-5", "FR-1583-AC-2", "FR-1583-AC-4")]
fn production_original_deadline_trace_fails_once_without_restoration_or_second_submission() {
    let Some(mut fleet) = sent("observed-original-deadline", Kind::Order) else {
        return;
    };
    fleet.daemon.lock().unwrap().lost.insert("thread/queue/add");
    fleet.tick();
    let first = fleet.observations.lock().unwrap().first().unwrap().clone();
    let claim = first.claims.first().unwrap().clone();
    let lead = fleet.lanes[0].name.clone();
    let mut receipt = fleet
        .relay
        .codex_fleet_receipt(&lead, &claim)
        .unwrap()
        .unwrap();
    let now = fleet.relay.relay_now_ms().unwrap();
    receipt.managed.as_mut().unwrap().submitted_at_ms = now - 45_000;
    receipt.managed.as_mut().unwrap().deadline_ms = now;
    let url = std::env::var("IX_RELAY_TEST_URL").unwrap();
    let mut store = redis::Client::open(url).unwrap().get_connection().unwrap();
    let key = format!(
        "{}codex-fleet-receipt:v1:{lead}:{}/{}",
        fleet.prefix, claim.original_id, claim.attempt_id
    );
    redis::cmd("SET")
        .arg(key)
        .arg(serde_json::to_string(&receipt).unwrap())
        .exec(&mut store)
        .unwrap();
    fleet.daemon.lock().unwrap().silent = true;
    fleet.ticks(3);
    let observations = fleet.observations.lock().unwrap();
    let phases: Vec<_> = observations
        .iter()
        .map(|observation| format!("{:?}", observation.phase))
        .collect();
    assert_eq!(
        phases,
        ["Claimed", "Preparing", "Submitted", "Unconfirmed", "Failed"]
    );
    assert!(
        observations
            .iter()
            .all(|observation| observation.batch == first.batch
                && observation.claims == first.claims)
    );
    drop(observations);
    let failed = fleet
        .relay
        .codex_fleet_receipt(&lead, &claim)
        .unwrap()
        .unwrap();
    assert_eq!(
        failed.managed.as_ref().unwrap().disposition,
        relay_core::receipts::ManagedDisposition::Failed
    );
    assert!(failed.managed.as_ref().unwrap().may_still_execute);
    assert!(failed.consumed.is_none());
    assert!(fleet.stored("inbox").is_empty());
}

#[test]
#[trace("FR-082-AC-1", "FR-075-AC-4")]
fn production_definite_refusal_trace_restores_only_the_unsent_attempt() {
    let Some(mut fleet) = sent("observed-no-entry", Kind::Order) else {
        return;
    };
    fleet
        .daemon
        .lock()
        .unwrap()
        .refused
        .insert("thread/queue/add");
    fleet.tick();
    let first = fleet.observations.lock().unwrap().first().unwrap().clone();
    fleet.daemon.lock().unwrap().silent = true;
    fleet.ticks(3);
    let observations = fleet.observations.lock().unwrap();
    let phases: Vec<_> = observations
        .iter()
        .filter(|observation| observation.batch == first.batch)
        .map(|observation| format!("{:?}", observation.phase))
        .collect();
    assert_eq!(phases, ["Claimed", "Preparing", "Submitted", "Requeued"]);
    assert!(
        !observations
            .iter()
            .any(|observation| observation.batch == first.batch
                && matches!(
                    observation.phase,
                    relay_core::delivery_observation::DeliveryPhase::Accepted
                        | relay_core::delivery_observation::DeliveryPhase::Consumed
                ))
    );
}

#[derive(Debug, Clone, Copy)]
enum TakebackCase {
    ExternalRemoval,
    ConcurrentRemoval,
    LostDeleteAnswer,
    PartialQueue,
    RejectedHistory,
    DequeueRace,
    VerifiedRemoval,
}

fn takeback_observation_case(kind: Kind, case: TakebackCase) -> Option<()> {
    use relay_core::receipts::{ManagedDisposition, ReceiptOutcome, ReceiptRequest};

    let mut fleet = overtaken(&format!("takeback-{case:?}"), kind)?;
    fleet.tick();
    assert_eq!(fleet.thread(0).queue.len(), 1, "{kind:?}/{case:?}");
    let claim = fleet.observations.lock().unwrap()[0].claims[0].clone();
    match case {
        TakebackCase::ExternalRemoval => fleet.thread(0).queue.clear(),
        TakebackCase::ConcurrentRemoval => fleet.daemon.lock().unwrap().remove_before_delete = true,
        TakebackCase::LostDeleteAnswer => {
            fleet
                .daemon
                .lock()
                .unwrap()
                .unanswered
                .insert("thread/queue/delete");
        }
        TakebackCase::PartialQueue => fleet.daemon.lock().unwrap().partial_queue = true,
        TakebackCase::RejectedHistory => {
            fleet.thread(0).queue.clear();
            fleet
                .daemon
                .lock()
                .unwrap()
                .refused
                .insert("thread/turns/list");
        }
        TakebackCase::DequeueRace => fleet.daemon.lock().unwrap().turn_ends_first = true,
        TakebackCase::VerifiedRemoval => {}
    }
    // Probe eligibility changes; the store's original managed deadline does not.
    fleet.files_back("codex", Duration::from_secs(11));
    for _ in 0..8 {
        fleet.tick();
        thread::sleep(Duration::from_millis(20));
    }
    let now = fleet.relay.relay_now_ms().unwrap();
    let receipts = fleet
        .relay
        .receipt_export(&ReceiptRequest {
            since_ms: now - 60_000,
            until_ms: now,
            now_ms: now,
            page_size: 100,
            after: None,
        })
        .unwrap();
    let outcomes: Vec<_> = receipts
        .events
        .iter()
        .filter(|receipt| receipt.event.original_id == claim.original_id)
        .map(|receipt| receipt.event.outcome)
        .collect();
    let acknowledgments = outcomes
        .iter()
        .filter(|outcome| **outcome == ReceiptOutcome::Acknowledged)
        .count();
    let restores = outcomes
        .iter()
        .filter(|outcome| **outcome == ReceiptOutcome::Requeued)
        .count();
    let managed = if kind == Kind::Order {
        Some(
            fleet
                .relay
                .codex_fleet_receipt(&fleet.lanes[0].name, &claim)
                .unwrap()
                .unwrap(),
        )
    } else {
        None
    };
    match case {
        TakebackCase::DequeueRace => {
            assert_eq!(acknowledgments, 1, "{kind:?}: {:#?}", fleet.log);
            assert_eq!(restores, 0);
            assert_eq!(fleet.thread(0).reads.len(), 1);
            if let Some(receipt) = managed {
                assert!(receipt.consumed.is_some());
                assert_eq!(
                    receipt.managed.unwrap().disposition,
                    ManagedDisposition::Consumed
                );
            }
        }
        TakebackCase::VerifiedRemoval => {
            assert_eq!(acknowledgments, 0, "{kind:?}");
            assert!(fleet.thread(0).reads.is_empty());
            if let Some(receipt) = managed {
                let disposition = receipt.managed.unwrap();
                assert_eq!(disposition.disposition, ManagedDisposition::Failed);
                assert_eq!(
                    disposition.reason,
                    Some(relay_core::receipts::ManagedFailure::VerifiedTakeBack)
                );
                assert!(!disposition.may_still_execute);
                assert!(receipt.consumed.is_none());
                assert!(receipt.takeback.is_some());
                assert_eq!(restores, 0);
                assert!(fleet.stored("inbox").is_empty());
            } else {
                assert_eq!(restores, 1);
                assert_eq!(fleet.stored("inbox").len(), 1);
            }
        }
        _ => {
            assert_eq!(acknowledgments, 0, "{kind:?}/{case:?}: {:#?}", fleet.log);
            assert_eq!(restores, 0, "{kind:?}/{case:?}");
            assert!(fleet.stored("inbox").is_empty());
            assert!(fleet.thread(0).reads.is_empty());
            if let Some(receipt) = managed {
                assert!(receipt.consumed.is_none());
                assert!(receipt.takeback.is_none());
                let disposition = receipt.managed.unwrap();
                assert_eq!(
                    disposition.disposition,
                    ManagedDisposition::ConsumptionPending
                );
                assert!(disposition.may_still_execute);
            } else {
                assert_eq!(fleet.stored("inflight").len(), 1);
            }
        }
    }
    let methods = &fleet.daemon.lock().unwrap().methods;
    assert!(methods.contains("thread/queue/list"));
    if !matches!(case, TakebackCase::PartialQueue) {
        assert!(methods.contains("thread/turns/list"), "{kind:?}/{case:?}");
    }
    if matches!(
        case,
        TakebackCase::ConcurrentRemoval
            | TakebackCase::LostDeleteAnswer
            | TakebackCase::DequeueRace
            | TakebackCase::VerifiedRemoval
    ) {
        assert!(methods.contains("thread/queue/delete"), "{kind:?}/{case:?}");
    }
    Some(())
}

#[test]
#[trace("FR-082-AC-4", "FR-075-AC-3", "FR-075-AC-14")]
fn production_takeback_ordinary_requires_native_input_or_verified_removal() {
    for case in [
        TakebackCase::ExternalRemoval,
        TakebackCase::ConcurrentRemoval,
        TakebackCase::LostDeleteAnswer,
        TakebackCase::PartialQueue,
        TakebackCase::RejectedHistory,
        TakebackCase::DequeueRace,
        TakebackCase::VerifiedRemoval,
    ] {
        if takeback_observation_case(Kind::Notice, case).is_none() {
            return;
        }
    }
}

#[test]
#[trace("FR-082-AC-4", "FR-1581-AC-4", "FR-1583-AC-4")]
fn production_takeback_managed_keeps_unknown_custody_and_fails_verified_removal() {
    for case in [
        TakebackCase::ExternalRemoval,
        TakebackCase::ConcurrentRemoval,
        TakebackCase::LostDeleteAnswer,
        TakebackCase::PartialQueue,
        TakebackCase::RejectedHistory,
        TakebackCase::DequeueRace,
        TakebackCase::VerifiedRemoval,
    ] {
        if takeback_observation_case(Kind::Order, case).is_none() {
            return;
        }
    }
}
