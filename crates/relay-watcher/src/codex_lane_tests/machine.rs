// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! The delivery state machine and the home tables of FR-082, read from the specification and
//! run: every transition and every row happens in whole watcher ticks over a real Redis,
//! against the shared daemon's socket and, for another home, a server process of its own.

use std::{fs, path::Path, process::Command};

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
    happened: BTreeSet<&'static str>,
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
        Self {
            allowed,
            happened: BTreeSet::new(),
        }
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
        self.happened.extend(path);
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

impl Fleet {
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
        let read = self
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

    /// Registers the first lane again, in `home` or without one.
    fn works_in(&mut self, home: Option<&Path>) {
        self.lanes[0].codex_home = home.map(Path::to_owned);
        self.relay.register(&self.lanes[0]).unwrap();
        let revision = self
            .relay
            .begin_directory_observation(&self.machine)
            .unwrap();
        let published = self
            .relay
            .publish_directory(&self.machine, revision, &self.lanes);
        assert!(published.unwrap());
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
    let runs = if kind == Kind::Typed {
        Runs::Embedded
    } else {
        Runs::Loaded
    };
    let mut fleet = Fleet::new(&format!("machine-{test}-{kind:?}"), &[runs])?;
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
    let lead = fleet.lanes[0].name.clone();
    machine.step(&mut fleet, &["T2"], "Read", |fleet| {
        let batch = fleet.popped_by(Popper::Hook);
        assert!(fleet.relay.ack(&lead, batch, Popper::Hook).unwrap());
        // What the hook printed enters the turn.
        fleet.thread(0).reads.push((Read::MidTurn, BODY.into()));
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
#[trace(
    "FR-075-AC-3",
    "FR-075-AC-4",
    "FR-075-AC-14",
    "FR-082-AC-1",
    "FR-082-AC-4"
)]
fn every_transition_of_the_specified_machine_happens_and_no_other() {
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
    let specified: BTreeSet<_> = machine.allowed.iter().map(|(id, ..)| *id).collect();
    assert_eq!(machine.happened, specified);
}

#[test]
#[trace("FR-082-AC-1")]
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
    fn of(fleet: &Fleet) -> Self {
        let home = Self(tempfile::tempdir().unwrap());
        let session = fleet.lanes[0].session_id.clone().unwrap().to_string();
        let daemon = Daemon {
            home: Some(home.path()),
            threads: BTreeMap::from([(
                session,
                Thread {
                    runs: Runs::Embedded,
                    turns: vec![("turn-0".into(), Some(now_ms() / 1000 - 60), Vec::new())],
                    queue: Vec::new(),
                    reads: Vec::new(),
                    human_first: false,
                },
            )]),
            ..Daemon::default()
        };
        fs::write(
            home.0.path().join("threads.json"),
            serde_json::to_vec(&daemon).unwrap(),
        )
        .unwrap();
        home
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
    let mut fleet = sent(&format!("{id}-{shared}"), kind)?;
    let other = OtherHome::of(&fleet);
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
    match registered {
        "yes" => fleet.works_in(Some(&named)),
        "no" => fleet.works_in(None),
        other => panic!("{other}"),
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
    if cfg!(target_os = "linux") {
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
    let other = OtherHome::of(&fleet);
    fleet.works_in(Some(&other.path()));
    fleet.restart();
    fleet.ticks(2);
    assert_eq!(fleet.state(), "Read", "{:#?}", fleet.log);
    assert!(other.reads().is_empty());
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
    let elsewhere = if cfg!(target_os = "linux") {
        "S3"
    } else {
        "S2"
    };
    let specified: BTreeSet<_> = rows('S')
        .iter()
        .map(|row| row[0])
        .filter(|id| *id != elsewhere)
        .collect();
    assert_eq!(servers, specified);
}
