// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! What a busy Codex lane reads, and when: whole watcher ticks over a real Redis, against
//! a daemon that keeps threads, queues and turns as Codex does.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    num::NonZeroUsize,
    os::unix::net::UnixListener,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    thread,
    time::{Duration, Instant},
};

use ix_trace_rs::trace;
use relay_core::{
    AgentName, HerdrPlaceIds, LaneScope, MachineName, Message, PaneId, Place, Registration, Relay,
    ScopeRef, ScopeRefKind, SessionId, Target,
};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    Wake, WatcherState,
    codex::CodexDeliverer,
    deliver::{DeliverError, Deliverer},
    herdr::{AgentGet, AgentStatus, Composer, Herdr, Layout, ProcessError},
    now_ms,
    socket::Routed,
    tick,
};

const COORDINATOR: &str = "fixture:work:plan";
const HOUR_MS: i64 = 3_600_000;

/// How a message reached the recipient.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Read {
    /// As the input of a turn of its own.
    Turn,
    /// Inside a turn that was already running.
    MidTurn,
}

/// Which process runs the lane's turns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Runs {
    /// The daemon.
    Loaded,
    /// A Codex terminal of its own.
    Embedded,
}

#[derive(Debug)]
struct Thread {
    runs: Runs,
    /// Newest last: id, completion time (`None` while it runs) and user messages.
    turns: Vec<(String, Option<i64>, Vec<Value>)>,
    queue: Vec<Value>,
    reads: Vec<(Read, String)>,
    /// The person at the terminal starts a turn just before the next item is queued.
    human_first: bool,
}

impl Thread {
    fn running(&self) -> Option<&str> {
        self.turns
            .last()
            .filter(|turn| turn.1.is_none())
            .map(|turn| turn.0.as_str())
    }

    fn begin(&mut self, messages: Vec<Value>) {
        self.turns
            .push((Uuid::new_v4().to_string(), None, messages));
    }

    /// Codex starts a turn on the first queued item once none runs.
    fn feed(&mut self) {
        if self.running().is_some() || self.queue.is_empty() {
            return;
        }
        let item = self.queue.remove(0);
        self.reads.push((Read::Turn, text_of(&item["input"])));
        self.begin(vec![user_message(&item)]);
    }

    fn end_turn(&mut self) {
        if let Some(turn) = self.turns.last_mut() {
            turn.1.get_or_insert(now_ms() / 1000);
        }
        self.feed();
    }
}

/// How history shows submitted input.
fn user_message(submitted: &Value) -> Value {
    json!({
        "type": "userMessage",
        "id": Uuid::new_v4().to_string(),
        "clientId": submitted["clientUserMessageId"],
        "content": submitted["input"],
    })
}

fn text_of(input: &Value) -> String {
    input[0]["text"].as_str().unwrap().to_owned()
}

#[derive(Debug, Default)]
struct Daemon {
    threads: BTreeMap<String, Thread>,
    methods: BTreeSet<String>,
    without_steer: bool,
    silent: bool,
}

impl Daemon {
    fn answer(&mut self, method: &str, params: &Value) -> Result<Value, &'static str> {
        self.methods.insert(method.to_owned());
        if method == "initialize" {
            return Ok(
                json!({"userAgent": "codex-test", "codexHome": "/test", "platformFamily": "unix", "platformOs": "linux"}),
            );
        }
        let without_steer = self.without_steer;
        let thread = self
            .threads
            .get_mut(params["threadId"].as_str().unwrap())
            .ok_or("no such thread")?;
        match method {
            "thread/read" => {
                let status = match (thread.runs, thread.running()) {
                    (Runs::Embedded, _) => json!({"type": "notLoaded"}),
                    (Runs::Loaded, None) => json!({"type": "idle"}),
                    (Runs::Loaded, Some(_)) => json!({"type": "active", "activeFlags": []}),
                };
                Ok(json!({"thread": {"status": status}}))
            }
            "thread/turns/list" => {
                let rows: Vec<Value> = thread
                    .turns
                    .iter()
                    .rev()
                    .map(|(id, completed, messages)| {
                        json!({"id": id, "items": messages, "completedAt": completed})
                    })
                    .collect();
                Ok(json!({"data": rows, "nextCursor": null}))
            }
            "thread/queue/list" => Ok(json!({"data": thread.queue, "nextCursor": null})),
            "thread/queue/delete" => {
                let before = thread.queue.len();
                thread
                    .queue
                    .retain(|item| item["id"] != params["queuedSubmissionId"]);
                Ok(json!({"deleted": thread.queue.len() < before}))
            }
            "thread/queue/add" => {
                let item = queued(
                    now_ms(),
                    params["clientUserMessageId"].as_str().unwrap(),
                    &text_of(&params["input"]),
                );
                if std::mem::take(&mut thread.human_first) {
                    thread.begin(Vec::new());
                }
                thread.queue.push(item.clone());
                thread.feed();
                Ok(json!({"queuedSubmission": item}))
            }
            "turn/steer" if !without_steer => {
                if thread.running() != params["expectedTurnId"].as_str() {
                    return Err("no active turn to steer");
                }
                thread
                    .reads
                    .push((Read::MidTurn, text_of(&params["input"])));
                let turn = thread.turns.last_mut().unwrap();
                turn.2.push(user_message(params));
                Ok(json!({"turnId": turn.0}))
            }
            _ => Err("unknown method"),
        }
    }
}

/// A queued item as Codex stores it: its id carries the time it was queued.
fn queued(at_ms: i64, client_id: &str, text: &str) -> Value {
    let at = u64::try_from(at_ms).unwrap();
    let serial = Uuid::new_v4().simple().to_string();
    json!({
        "id": format!("{:08x}-{:04x}-7000-8000-{}", at >> 16, at & 0xffff, &serial[..12]),
        "input": [{"type": "text", "text": text, "text_elements": []}],
        "clientUserMessageId": client_id,
    })
}

type Shared = Arc<Mutex<Daemon>>;

fn serve(home: &Path) -> Shared {
    let dir = home.join("app-server-control");
    std::fs::create_dir_all(&dir).unwrap();
    let listener = UnixListener::bind(dir.join("app-server-control.sock")).unwrap();
    let daemon = Shared::default();
    let served = Arc::clone(&daemon);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let daemon = Arc::clone(&served);
            thread::spawn(move || {
                let Ok(mut socket) = tungstenite::accept(stream.unwrap()) else {
                    return;
                };
                while let Ok(frame) = socket.read() {
                    let Ok(text) = frame.into_text() else { return };
                    let Ok(request) = serde_json::from_str::<Value>(&text) else {
                        return;
                    };
                    let Some(id) = request.get("id").filter(|id| !id.is_null()) else {
                        continue;
                    };
                    let answer = {
                        let mut daemon = daemon.lock().unwrap();
                        if daemon.silent {
                            continue;
                        }
                        daemon.answer(request["method"].as_str().unwrap(), &request["params"])
                    };
                    let reply = match answer {
                        Ok(result) => json!({"id": id, "result": result}),
                        Err(why) => json!({"id": id, "error": {"code": -32600, "message": why}}),
                    };
                    if socket.send(reply.to_string().into()).is_err() {
                        return;
                    }
                }
            });
        }
    });
    daemon
}

/// Herdr's view of the lanes' panes.
struct Panes {
    daemon: Shared,
    sessions: BTreeMap<PaneId, SessionId>,
    places: BTreeMap<PaneId, Place>,
    composer: Cell<Composer>,
    /// What Herdr says a pane does while its turn runs.
    working: Cell<AgentStatus>,
    typed: RefCell<Vec<(PaneId, String)>>,
}

impl Herdr for Panes {
    fn codex_home(
        &self,
        _pane: &PaneId,
        _session: &SessionId,
    ) -> Result<Option<PathBuf>, DeliverError> {
        Ok(None)
    }

    fn get(&self, pane: &PaneId) -> Result<Option<AgentGet>, ProcessError> {
        Ok(self.sessions.get(pane).map(|session| {
            let running = self
                .daemon
                .lock()
                .unwrap()
                .threads
                .get(session.as_str())
                .is_some_and(|thread| thread.running().is_some());
            AgentGet {
                status: if running {
                    self.working.get()
                } else {
                    AgentStatus::Idle
                },
                state_change_seq: 1,
                session_id: Some(session.clone()),
            }
        }))
    }

    fn notify(&self, _title: &str, _body: &str) -> Result<(), ProcessError> {
        Ok(())
    }

    fn layout(&self, _machine: &MachineName) -> Result<Layout, ProcessError> {
        Ok(Layout {
            places: self.places.clone().into_iter().collect(),
            sessions: self
                .sessions
                .iter()
                .map(|(pane, session)| (pane.clone(), Some(session.clone())))
                .collect(),
            view: None,
        })
    }

    fn composer(&self, _pane: &PaneId) -> Composer {
        self.composer.get()
    }
}

impl Deliverer for Panes {
    fn deliver(&self, pane: &PaneId, text: &str) -> Result<(), DeliverError> {
        self.typed
            .borrow_mut()
            .push((pane.clone(), text.to_owned()));
        Ok(())
    }

    fn type_order(&self, pane: &PaneId, text: &str) -> Result<(), DeliverError> {
        let session = self.sessions.get(pane).unwrap();
        self.daemon
            .lock()
            .unwrap()
            .threads
            .get_mut(session.as_str())
            .unwrap()
            .reads
            .push((Read::MidTurn, text.to_owned()));
        self.deliver(pane, text)
    }
}

/// Codex lanes go through the daemon; no lead here has an inbox socket.
fn routed(panes: Panes, home: &Path) -> Routed<Panes> {
    Routed::socket_unavailable(panes, "none in this test", Some(home.to_owned()), None)
        .with_codex(Some(CodexDeliverer::at_home(home.to_owned())))
}

struct Fleet {
    relay: Relay,
    herdr: Routed<Panes>,
    daemon: Shared,
    state: WatcherState,
    machine: MachineName,
    lanes: Vec<Registration>,
    log: Vec<String>,
    home: tempfile::TempDir,
}

impl Fleet {
    /// One Codex lane per entry of `runs`, `fixture:work:code-<n>`, all idle.
    fn new(test: &str, runs: &[Runs]) -> Option<Self> {
        let Ok(url) = std::env::var("IX_RELAY_TEST_URL") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return None;
        };
        let mut relay = Relay::connect(&url, Duration::from_secs(2))
            .unwrap()
            .with_prefix(format!("test:{}:codex-{test}:", std::process::id()));
        let home = tempfile::tempdir().unwrap();
        let daemon = serve(home.path());
        let machine: MachineName = "fixture".parse().unwrap();
        let now = relay.relay_now_ms().unwrap();
        let register = |tab: &str, serial: usize| {
            let session: SessionId = format!("019b0000-0000-7000-8000-{serial:012}")
                .parse()
                .unwrap();
            let pane: PaneId = format!("w1:p{serial}").parse().unwrap();
            Registration {
                name: AgentName::for_session(&machine, &session),
                machine: machine.clone(),
                kind: "codex".into(),
                session_id: Some(session.clone()),
                cwd: None,
                codex_home: Some(home.path().canonicalize().unwrap()),
                herdr_pane: Some(pane.clone()),
                place: Some(Place {
                    workspace: "work".into(),
                    tab: tab.into(),
                    herdr_ids: Some(HerdrPlaceIds {
                        workspace: "w1".parse().unwrap(),
                        tab: format!("w1:t-{tab}").parse().unwrap(),
                        pane,
                        session_id: session,
                        verified_at_ms: now,
                    }),
                }),
                last_seen_ms: now,
            }
        };
        let lanes: Vec<Registration> = (0..runs.len())
            .map(|at| register(&format!("code-{at}"), at))
            .collect();
        for lane in &lanes {
            relay.register(lane).unwrap();
        }
        let revision = relay.begin_directory_observation(&machine).unwrap();
        assert!(relay.publish_directory(&machine, revision, &lanes).unwrap());
        let mut sessions = BTreeMap::new();
        for (lane, runs) in lanes.iter().zip(runs) {
            let session = lane.session_id.clone().unwrap();
            daemon.lock().unwrap().threads.insert(
                session.to_string(),
                Thread {
                    runs: *runs,
                    turns: vec![("turn-0".into(), Some(now / 1000 - 60), Vec::new())],
                    queue: Vec::new(),
                    reads: Vec::new(),
                    human_first: false,
                },
            );
            sessions.insert(lane.herdr_pane.clone().unwrap(), session);
        }
        let panes = Panes {
            daemon: Arc::clone(&daemon),
            sessions,
            places: lanes
                .iter()
                .map(|lane| {
                    (
                        lane.herdr_pane.clone().unwrap(),
                        lane.place.clone().unwrap(),
                    )
                })
                .collect(),
            composer: Cell::new(Composer::Empty),
            working: Cell::new(AgentStatus::Working),
            typed: RefCell::default(),
        };
        let herdr = routed(panes, home.path());
        Some(Self {
            relay,
            herdr,
            daemon,
            state: WatcherState::default(),
            machine,
            lanes,
            log: Vec::new(),
            home,
        })
    }

    fn address(lane: usize) -> String {
        format!("fixture:work:code-{lane}")
    }

    /// Makes `orchestrator` the coordinator of a program that holds the first lane.
    fn orchestrated_by(&mut self, orchestrator: &str) {
        self.relay
            .put_program_doc(
                "PROGRAM",
                None,
                &json!({"orchestrator": orchestrator, "lanes": [{"address": Self::address(0)}]}),
                COORDINATOR,
            )
            .unwrap();
    }

    fn thread(&self, lane: usize) -> SharedThread<'_> {
        SharedThread {
            daemon: self.daemon.lock().unwrap(),
            session: self.lanes[lane].session_id.clone().unwrap().to_string(),
        }
    }

    fn message(&self, lane: usize, text: &str, sent_at_ms: i64) -> Message {
        Message {
            from: COORDINATOR.parse().unwrap(),
            to: Target::Agent(self.lanes[lane].name.clone()),
            text: text.into(),
            sent_at_ms,
            forwarded: false,
            assignment: None,
        }
    }

    fn notice(&mut self, lane: usize, text: &str, sent_at_ms: i64) {
        let message = self.message(lane, text, sent_at_ms);
        self.relay.send(&message).unwrap();
    }

    /// Assigns the first lane a ticket; the order replaces every earlier one.
    fn order(&mut self, ticket: u64, sent_at_ms: i64) {
        let message = self.message(0, &format!("take T-{ticket}"), sent_at_ms);
        let scope = LaneScope {
            refs: vec![ScopeRef {
                kind: ScopeRefKind::Ticket,
                id: format!("T-{ticket}"),
                label: None,
            }],
            description: None,
            set_by: COORDINATOR.into(),
            set_at_ms: 0,
        };
        self.relay
            .assign(&Self::address(0), &scope, &message, ticket)
            .unwrap();
    }

    fn tick(&mut self) -> Duration {
        self.state.wake = Wake::Sweep;
        let begun = Instant::now();
        let log = &mut self.log;
        tick(
            &mut self.relay,
            &self.herdr,
            &self.machine,
            &mut self.state,
            &mut |line| log.push(line),
        )
        .unwrap();
        begun.elapsed()
    }

    fn ticks(&mut self, count: usize) {
        for _ in 0..count {
            self.tick();
        }
    }

    fn waiting(&mut self, lane: usize) -> usize {
        self.relay.inbox_len(&self.lanes[lane].name).unwrap()
    }

    /// Moves every recorded time of the kept state `by` into the past.
    fn files_back(&self, dir: &str, by: Duration) {
        let dir = self.home.path().join("ix-relay-state").join(dir);
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let at = std::fs::metadata(&path).unwrap().modified().unwrap();
            let mut kept: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            times_back(&mut kept, i64::try_from(by.as_millis()).unwrap());
            std::fs::write(&path, kept.to_string()).unwrap();
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(at - by).unwrap();
        }
    }
}

fn times_back(kept: &mut Value, by_ms: i64) {
    for (name, value) in kept.as_object_mut().into_iter().flatten() {
        if let Some(at) = value.as_i64().filter(|_| name.ends_with("_ms")) {
            *value = json!(at - by_ms);
        }
        times_back(value, by_ms);
    }
}

impl Drop for Fleet {
    fn drop(&mut self) {
        if thread::panicking() {
            eprintln!("log: {:#?}", self.log);
            return;
        }
        let methods = &self.daemon.lock().unwrap().methods;
        assert!(
            !methods.iter().any(|method| method.contains("interrupt")),
            "a turn is never interrupted: {methods:?}"
        );
    }
}

/// One thread of the locked daemon.
struct SharedThread<'a> {
    daemon: MutexGuard<'a, Daemon>,
    session: String,
}

impl std::ops::Deref for SharedThread<'_> {
    type Target = Thread;
    fn deref(&self) -> &Thread {
        &self.daemon.threads[&self.session]
    }
}

impl std::ops::DerefMut for SharedThread<'_> {
    fn deref_mut(&mut self) -> &mut Thread {
        self.daemon.threads.get_mut(&self.session).unwrap()
    }
}

/// The age a rendered message states, in seconds.
fn stated_age(text: &str) -> i64 {
    let rest = text.split_once("; age ").unwrap().1;
    rest.split_once("s;").unwrap().0.parse().unwrap()
}

/// The text of the message a rendered delivery holds, when it holds one.
fn bodies(reads: &[(Read, String)]) -> Vec<(Read, Vec<&str>)> {
    reads
        .iter()
        .map(|(read, text)| {
            let bodies = relay_core::rendered_messages(text)
                .iter()
                .map(|message| message.first_line)
                .collect();
            (*read, bodies)
        })
        .collect()
}

#[test]
#[trace("FR-075-AC-13", "FR-075-AC-14")]
fn an_order_left_unread_in_the_queue_is_never_read_once_another_replaced_it() {
    for runs in [Runs::Loaded, Runs::Embedded] {
        let Some(mut fleet) = Fleet::new(&format!("replaced-{runs:?}"), &[runs]) else {
            return;
        };
        fleet.thread(0).human_first = true;
        fleet.order(0, now_ms());
        fleet.tick();
        assert_eq!(fleet.thread(0).queue.len(), 1, "order 0 was handed over");
        assert!(fleet.thread(0).running().is_some());
        fleet.order(1, now_ms() - 2 * HOUR_MS);
        fleet.ticks(2);
        assert_eq!(fleet.thread(0).queue.len(), 1, "not unread for long yet");
        fleet.files_back("codex", Duration::from_secs(11));
        fleet.ticks(3);
        assert_eq!(fleet.thread(0).queue.len(), 0, "taken back from the queue");
        fleet.thread(0).end_turn();
        fleet.ticks(3);
        fleet.thread(0).end_turn();
        fleet.ticks(3);
        let thread = fleet.thread(0);
        assert_eq!(
            bodies(&thread.reads),
            [(Read::Turn, vec!["take T-1"])],
            "{runs:?}"
        );
        let age = stated_age(&thread.reads[0].1);
        assert!((7200..7230).contains(&age), "{age}");
        drop(thread);
        assert_eq!(fleet.waiting(0), 0);
    }
}

/// The lane works on for hours after it got an order it could not read yet.
#[test]
#[trace("FR-075-AC-11", "FR-075-AC-14")]
fn an_order_outlives_a_turn_that_is_longer_than_every_wait() {
    for runs in [Runs::Loaded, Runs::Embedded] {
        let Some(mut fleet) = Fleet::new(&format!("long-turn-{runs:?}"), &[runs]) else {
            return;
        };
        // The terminal takes no input during this turn, so the order must wait for its end.
        fleet.herdr.herdr().working.set(AgentStatus::Blocked);
        fleet.daemon.lock().unwrap().without_steer = true;
        fleet.thread(0).human_first = true;
        fleet.order(0, now_ms());
        fleet.tick();
        assert_eq!(fleet.thread(0).queue.len(), 1, "it was handed over");
        fleet.files_back("codex", Duration::from_secs(2 * 60 * 60));
        fleet.ticks(4);
        assert_eq!(fleet.thread(0).queue.len(), 0, "taken back");
        assert_eq!(fleet.waiting(0), 1, "it waits in the inbox");
        for _ in 0..2 {
            fleet.thread(0).end_turn();
            fleet.ticks(3);
        }
        assert_eq!(
            bodies(&fleet.thread(0).reads),
            [(Read::Turn, vec!["take T-0"])],
            "{runs:?}"
        );
        let lane = fleet.lanes[0].name.clone();
        let dead = fleet.relay.dead_letters(&lane, NonZeroUsize::MIN).unwrap();
        assert!(dead.messages.is_empty());
        assert_eq!(fleet.waiting(0), 0);
        assert!(!fleet.herdr.open(lane.as_str()), "the turn settled it");
    }
}

#[test]
#[trace("FR-075-AC-13")]
fn mail_for_a_busy_lane_waits_in_the_inbox_and_states_its_true_age_when_read() {
    for runs in [Runs::Loaded, Runs::Embedded] {
        let Some(mut fleet) = Fleet::new(&format!("held-{runs:?}"), &[runs]) else {
            return;
        };
        fleet.thread(0).begin(Vec::new());
        let sent = now_ms() - 2 * HOUR_MS;
        fleet.order(0, sent);
        fleet.notice(0, "a notice", sent);
        fleet.order(1, sent);
        fleet.ticks(4);
        assert_eq!(fleet.thread(0).queue.len(), 0);
        assert!(fleet.thread(0).reads.is_empty());
        assert_eq!(fleet.waiting(0), 3, "{runs:?}");
        fleet.thread(0).end_turn();
        for _ in 0..3 {
            fleet.ticks(3);
            fleet.thread(0).end_turn();
        }
        let thread = fleet.thread(0);
        let read: Vec<&str> = bodies(&thread.reads)
            .into_iter()
            .flat_map(|(_, bodies)| bodies)
            .collect();
        assert_eq!(read, ["a notice", "take T-1"], "{runs:?}");
        for (_, text) in &thread.reads {
            let age = stated_age(text);
            assert!((7200..7230).contains(&age), "{text}");
        }
    }
}

#[test]
#[trace("FR-075-AC-16", "FR-075-AC-17")]
fn a_busy_lane_reads_only_the_newest_order_in_its_turn_and_one_per_floor() {
    for runs in [Runs::Loaded, Runs::Embedded] {
        let Some(mut fleet) = Fleet::new(&format!("burst-{runs:?}"), &[runs]) else {
            return;
        };
        fleet.orchestrated_by(COORDINATOR);
        fleet.thread(0).begin(Vec::new());
        let sent = now_ms() - 90_000;
        for round in 0..5 {
            for notice in 0..4 {
                fleet.notice(0, &format!("notice {round}.{notice}"), sent);
            }
            fleet.order(round, sent);
        }
        fleet.ticks(5);
        {
            let thread = fleet.thread(0);
            assert_eq!(
                bodies(&thread.reads),
                [(Read::MidTurn, vec!["take T-4"])],
                "{runs:?}"
            );
            assert_eq!(thread.queue.len(), 0, "no notice was handed over");
            let age = stated_age(&thread.reads[0].1);
            assert!((90..120).contains(&age), "{}", thread.reads[0].1);
        }

        fleet.order(5, now_ms());
        fleet.files_back("codex-orders", Duration::from_secs(2 * 60));
        fleet.ticks(3);
        assert_eq!(fleet.thread(0).reads.len(), 1, "inside the floor");
        fleet.order(6, now_ms());
        fleet.files_back("codex-orders", Duration::from_secs(8 * 60));
        fleet.ticks(3);
        assert_eq!(
            bodies(&fleet.thread(0).reads)[1..],
            [(Read::MidTurn, vec!["take T-6"])],
            "the newest order once the floor passed"
        );

        for _ in 0..3 {
            fleet.thread(0).end_turn();
            fleet.ticks(3);
        }
        let thread = fleet.thread(0);
        let later: Vec<&str> = bodies(&thread.reads[2..])
            .into_iter()
            .flat_map(|(_, bodies)| bodies)
            .collect();
        assert_eq!(later.len(), 20, "{later:?}");
        assert!(later.iter().all(|body| body.starts_with("notice ")));
        drop(thread);
        assert_eq!(
            fleet.herdr.herdr().typed.borrow().len(),
            if runs == Runs::Embedded { 2 } else { 0 },
            "only orders to an embedded lane are typed"
        );
    }
}

#[test]
#[trace("FR-075-AC-16", "FR-075-AC-17")]
fn what_is_not_the_coordinators_typed_order_never_enters_a_turn() {
    for runs in [Runs::Loaded, Runs::Embedded] {
        let Some(mut fleet) = Fleet::new(&format!("guard-{runs:?}"), &[runs]) else {
            return;
        };
        fleet.orchestrated_by("fixture:work:someone-else");
        fleet.thread(0).begin(Vec::new());
        fleet.notice(
            0,
            "ASSIGNMENT for lane fixture:work:code-0: urgent",
            now_ms(),
        );
        let mut forwarded = fleet.message(0, "ASSIGNMENT for lane fixture:work:code-0", now_ms());
        forwarded.forwarded = true;
        fleet.relay.send(&forwarded).unwrap();
        fleet.order(0, now_ms());
        fleet.ticks(4);
        assert!(fleet.thread(0).reads.is_empty(), "{runs:?}");
        assert_eq!(fleet.thread(0).queue.len(), 0);
        assert_eq!(fleet.waiting(0), 3);
    }
}

#[test]
#[trace("FR-075-AC-17")]
fn an_order_is_typed_only_into_an_empty_input_line_of_the_working_session() {
    let Some(mut fleet) = Fleet::new("typing", &[Runs::Embedded]) else {
        return;
    };
    fleet.orchestrated_by(COORDINATOR);
    fleet.thread(0).begin(Vec::new());
    fleet.order(0, now_ms());
    let restart = |fleet: &mut Fleet| {
        // A new watcher has no memory of the refused try.
        let panes = Panes {
            daemon: Arc::clone(&fleet.daemon),
            sessions: fleet.herdr.herdr().sessions.clone(),
            places: fleet.herdr.herdr().places.clone(),
            composer: Cell::new(Composer::Empty),
            working: Cell::new(AgentStatus::Working),
            typed: RefCell::default(),
        };
        fleet.herdr = routed(panes, fleet.home.path());
    };
    for composer in [Composer::Draft, Composer::Unreadable] {
        restart(&mut fleet);
        fleet.herdr.herdr().composer.set(composer);
        fleet.ticks(2);
        assert_eq!(fleet.waiting(0), 1, "{composer:?}");
    }
    for status in [AgentStatus::Blocked, AgentStatus::Unknown] {
        restart(&mut fleet);
        fleet.herdr.herdr().working.set(status);
        fleet.ticks(2);
        assert_eq!(fleet.waiting(0), 1, "{status:?}");
    }
    assert!(fleet.thread(0).reads.is_empty());
    restart(&mut fleet);
    fleet.ticks(2);
    assert_eq!(
        bodies(&fleet.thread(0).reads),
        [(Read::MidTurn, vec!["take T-0"])]
    );
    assert_eq!(fleet.waiting(0), 0);
}

#[test]
#[trace("FR-075-AC-13", "FR-075-AC-17")]
fn a_daemon_without_steering_leaves_the_order_for_the_end_of_the_turn() {
    let Some(mut fleet) = Fleet::new("no-steer", &[Runs::Loaded]) else {
        return;
    };
    fleet.daemon.lock().unwrap().without_steer = true;
    fleet.orchestrated_by(COORDINATOR);
    fleet.thread(0).begin(Vec::new());
    fleet.order(0, now_ms());
    fleet.ticks(3);
    assert!(fleet.thread(0).reads.is_empty());
    assert_eq!(fleet.waiting(0), 1);
    fleet.thread(0).end_turn();
    fleet.ticks(2);
    assert_eq!(
        bodies(&fleet.thread(0).reads),
        [(Read::Turn, vec!["take T-0"])]
    );
}

#[test]
#[trace("FR-075-AC-15")]
fn a_silent_daemon_holds_its_lanes_mail_without_holding_the_tick() {
    let Some(mut fleet) = Fleet::new("silent", &[Runs::Loaded; 12]) else {
        return;
    };
    for lane in 0..12 {
        fleet.notice(lane, "a notice", now_ms());
    }
    fleet.daemon.lock().unwrap().silent = true;
    for _ in 0..3 {
        let took = fleet.tick();
        assert!(took < Duration::from_secs(3), "{took:?}");
    }
    assert!((0..12).all(|lane| fleet.waiting(lane) == 1));
    fleet.daemon.lock().unwrap().silent = false;
    let deadline = Instant::now() + Duration::from_secs(30);
    while (0..12).any(|lane| fleet.thread(lane).reads.is_empty()) && Instant::now() < deadline {
        fleet.tick();
        thread::sleep(Duration::from_millis(100));
    }
    for lane in 0..12 {
        assert_eq!(
            bodies(&fleet.thread(lane).reads),
            [(Read::Turn, vec!["a notice"])]
        );
    }
}

#[test]
#[trace("FR-075-AC-14")]
fn what_an_earlier_watcher_left_unread_is_cleared_and_recorded_but_never_a_persons_input() {
    let Some(mut fleet) = Fleet::new("leftovers", &[Runs::Loaded]) else {
        return;
    };
    fleet.thread(0).begin(Vec::new());
    let now = now_ms();
    let relay_item = |age_ms: i64, text: &str| {
        let id = Uuid::new_v5(&Uuid::NAMESPACE_OID, text.as_bytes()).to_string();
        let rendered = format!(
            "[ix-relay] from fixture:work:plan (sent 2026-12-30T10:24:32Z; age 0s; checked at \
             2026-12-30T10:24:32Z): {text}"
        );
        queued(now - age_ms, &id, &rendered)
    };
    let person = queued(
        now - 9 * HOUR_MS,
        &Uuid::new_v4().to_string(),
        "my own note",
    );
    fleet.thread(0).queue = vec![
        relay_item(9 * HOUR_MS, "an old notice"),
        person.clone(),
        relay_item(
            60_000,
            "ASSIGNMENT for lane fixture:work:code-0: ticket:T-1",
        ),
        relay_item(
            30_000,
            "ASSIGNMENT for lane fixture:work:code-0: ticket:T-2",
        ),
    ];
    fleet.notice(0, "a notice", now);
    fleet.ticks(2);
    let texts = |fleet: &Fleet| -> Vec<String> {
        fleet
            .thread(0)
            .queue
            .iter()
            .map(|item| text_of(&item["input"]))
            .collect()
    };
    let left = texts(&fleet);
    assert_eq!(left.len(), 2, "{left:?}");
    assert_eq!(left[0], "my own note");
    assert!(left[1].ends_with("ticket:T-2"));

    fleet.order(0, now);
    fleet.ticks(3);
    assert_eq!(texts(&fleet), ["my own note"], "the inbox holds the order");
    let record = std::fs::read_to_string(
        fleet
            .home
            .path()
            .join("ix-relay-state/codex-queue-pruned.jsonl"),
    )
    .unwrap();
    assert_eq!(record.lines().count(), 3, "{record}");
}
