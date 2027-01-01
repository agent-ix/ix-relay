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
use relay_core::delivery_observation::{DeliveryObservation, DeliveryObserver};
use relay_core::directory_observation::{SourceAssociation, SourceDomain};
use relay_core::{
    AgentName, BatchId, HerdrPlaceIds, LaneScope, MachineName, Message, PaneId, Place,
    Registration, Relay, ScopeRef, ScopeRefKind, SessionId, Target,
};
use relay_test_support::registration::{NativeRecord, QualifiedRegistry};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    Wake, WatcherState,
    codex::CodexDeliverer,
    deliver::{BatchTarget, DeliverError, Deliverer, Readiness},
    herdr::{
        AgentGet, AgentStatus, Composer, Herdr, HomeJob, Layout, OrderPane, PaneJob, ProcessError,
    },
    now_ms,
    socket::Routed,
    tick,
};

mod machine;

const COORDINATOR: &str = "fixture:work:plan";
const HOUR_MS: i64 = 3_600_000;
/// Longer than a tick of a real watcher waits, and shorter than a call may take.
const SLOW: Duration = Duration::from_millis(600);

/// How a message reached the recipient.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Read {
    /// As the input of a turn of its own.
    Turn,
    /// Inside a turn that was already running.
    MidTurn,
}

/// Which process runs the lane's turns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Runs {
    /// The daemon.
    Loaded,
    /// A Codex terminal of its own.
    Embedded,
}

#[derive(Debug, Serialize, Deserialize)]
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
        let mut message = user_message(&item);
        message["start"] = json!(true);
        self.begin(vec![message]);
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

#[derive(Debug, Default, Serialize, Deserialize)]
struct Daemon {
    threads: BTreeMap<String, Thread>,
    methods: BTreeSet<String>,
    without_steer: bool,
    silent: bool,
    /// The home a server of its own says that it serves.
    home: Option<PathBuf>,
    /// The running turn ends just before an item is removed from the queue.
    turn_ends_first: bool,
    /// Another remover wins after listing, without consuming the input.
    remove_before_delete: bool,
    /// A partial queue row is not a complete absence observation.
    partial_queue: bool,
    /// Requests of these methods are carried out, but nobody hears the answer.
    #[serde(skip)]
    unanswered: BTreeSet<&'static str>,
    /// Requests of these methods get lost before they are carried out.
    #[serde(skip)]
    lost: BTreeSet<&'static str>,
    /// Requests of these methods are refused.
    #[serde(skip)]
    refused: BTreeSet<&'static str>,
    /// Answers to these methods take longer than a tick waits.
    #[serde(skip)]
    slow: BTreeSet<&'static str>,
}

impl Daemon {
    fn answer(&mut self, method: &str, params: &Value) -> Result<Value, &'static str> {
        self.methods.insert(method.to_owned());
        if method == "initialize" {
            return Ok(
                json!({"userAgent": "codex-test", "codexHome": self.home.as_deref().unwrap_or(Path::new("/test")), "platformFamily": "unix", "platformOs": "linux"}),
            );
        }
        if self.refused.contains(method) {
            return Err("refused");
        }
        let without_steer = self.without_steer;
        let turn_ends_first = self.turn_ends_first;
        let remove_before_delete = self.remove_before_delete;
        let partial_queue = self.partial_queue;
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
            // The short form holds nothing but the input that started each turn.
            "thread/turns/list" => {
                assert_eq!(params["itemsView"], "summary");
                let rows: Vec<Value> = thread
                    .turns
                    .iter()
                    .rev()
                    .map(|(id, completed, messages)| {
                        let started_by = messages.first().filter(|item| item["start"] == true);
                        let items: Vec<&Value> = started_by.into_iter().collect();
                        json!({"id": id, "items": items, "completedAt": completed})
                    })
                    .collect();
                Ok(json!({"data": rows, "nextCursor": null}))
            }
            "thread/items/list" => {
                let turn = thread
                    .turns
                    .iter()
                    .find(|(id, ..)| params["turnId"] == id.as_str())
                    .ok_or("no such turn")?;
                let from: usize = params["cursor"]
                    .as_str()
                    .map_or(0, |cursor| cursor.parse().unwrap());
                let size = usize::try_from(params["limit"].as_u64().unwrap()).unwrap();
                let rows: Vec<Value> = turn.2[from..]
                    .iter()
                    .take(size)
                    .map(|item| json!({"turnId": turn.0, "item": item}))
                    .collect();
                let next = from + rows.len();
                let more = (next < turn.2.len()).then(|| next.to_string());
                Ok(json!({"data": rows, "nextCursor": more}))
            }
            "thread/queue/list" if partial_queue => {
                Ok(json!({"data": [{"id": "partial-row"}], "nextCursor": null}))
            }
            "thread/queue/list" => Ok(json!({"data": thread.queue, "nextCursor": null})),
            "thread/queue/delete" => {
                if turn_ends_first {
                    thread.end_turn();
                }
                if remove_before_delete {
                    thread.queue.clear();
                }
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

/// The shared daemon of `home`.
fn serve(home: &Path) -> Shared {
    let dir = home.join("app-server-control");
    std::fs::create_dir_all(&dir).unwrap();
    let listener = UnixListener::bind(dir.join("app-server-control.sock")).unwrap();
    let daemon = Shared::default();
    let served = Arc::clone(&daemon);
    thread::spawn(move || answer_all(&listener, &served, &|_| {}));
    daemon
}

/// Answers every connection to `listener`, and shows `kept` what each request changed.
fn answer_all(listener: &UnixListener, served: &Shared, kept: &(dyn Fn(&Daemon) + Sync)) {
    thread::scope(|scope| {
        for stream in listener.incoming() {
            let daemon = Arc::clone(served);
            scope.spawn(move || {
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
                        let method = request["method"].as_str().unwrap();
                        if daemon.silent || daemon.lost.contains(method) {
                            continue;
                        }
                        let answer = daemon.answer(method, &request["params"]);
                        kept(&daemon);
                        if daemon.unanswered.contains(method) {
                            continue;
                        }
                        (answer, daemon.slow.contains(method))
                    };
                    let (answer, slow) = answer;
                    if slow {
                        thread::sleep(SLOW);
                    }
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
}

/// Herdr's view of the lanes' panes.
struct Panes {
    daemon: Shared,
    sessions: BTreeMap<PaneId, SessionId>,
    places: BTreeMap<PaneId, Place>,
    typing: Arc<Mutex<Typing>>,
    notified: RefCell<Vec<(String, String)>>,
    live: RefCell<Live>,
    /// How long Herdr takes to name a pane's process.
    home_takes: Cell<Duration>,
}

/// What a look at the process in a lane's pane tells.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Live {
    /// It is the lane's, and this host cannot read its home.
    HomeNotReadable,
    /// It is the lane's and works in this home.
    In(PathBuf),
    NotVerified,
}

/// The lanes' terminals.
struct Typing {
    composer: Composer,
    /// What Herdr says a pane does while its turn runs.
    working: AgentStatus,
    /// What was typed and submitted, and what Herdr answers about it.
    typed: Vec<(PaneId, String)>,
    answer: Typed,
    /// Every look at a pane and every order typed into one, in order.
    calls: Vec<&'static str>,
}

/// How a prompt typed through Herdr ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Typed {
    Submitted,
    /// As `Submitted`, after longer than a tick waits.
    Slow,
    /// Herdr says that it submitted the prompt, and nothing reached Codex.
    SubmittedAndLost,
    /// Herdr did not answer, and nothing reached Codex.
    LateAndLost,
    /// The call does not return for a long time.
    Hangs,
}

impl Default for Typing {
    fn default() -> Self {
        Self {
            composer: Composer::Empty,
            working: AgentStatus::Working,
            typed: Vec::new(),
            answer: Typed::Submitted,
            calls: Vec::new(),
        }
    }
}

/// One terminal, for calls outside the tick.
struct Terminal {
    daemon: Shared,
    typing: Arc<Mutex<Typing>>,
    pane: PaneId,
    session: SessionId,
}

impl Terminal {
    fn seen(&self) -> AgentGet {
        let running = self.daemon.lock().unwrap().threads[self.session.as_str()]
            .running()
            .is_some();
        AgentGet {
            status: if running {
                self.typing.lock().unwrap().working
            } else {
                AgentStatus::Idle
            },
            state_change_seq: 1,
            session_id: Some(self.session.clone()),
        }
    }
}

impl OrderPane for Terminal {
    fn state(&self) -> Result<Option<AgentGet>, ProcessError> {
        self.typing.lock().unwrap().calls.push("state");
        Ok(Some(self.seen()))
    }

    fn composer(&self) -> Composer {
        let mut typing = self.typing.lock().unwrap();
        typing.calls.push("composer");
        typing.composer
    }

    fn type_order(&self, text: &str) -> Result<(), DeliverError> {
        let answer = {
            let mut typing = self.typing.lock().unwrap();
            typing.calls.push("type");
            typing.typed.push((self.pane.clone(), text.to_owned()));
            typing.answer
        };
        if answer == Typed::Hangs {
            thread::sleep(Duration::from_secs(20));
        }
        if answer == Typed::Slow {
            thread::sleep(SLOW);
        }
        if matches!(answer, Typed::Submitted | Typed::Slow) {
            let mut daemon = self.daemon.lock().unwrap();
            let thread = daemon.threads.get_mut(self.session.as_str()).unwrap();
            thread.reads.push((Read::MidTurn, text.to_owned()));
            // The terminal gives its input an id of its own.
            let item = queued(now_ms(), &Uuid::new_v4().to_string(), text);
            thread.turns.last_mut().unwrap().2.push(user_message(&item));
        }
        match answer {
            Typed::Submitted | Typed::Slow | Typed::SubmittedAndLost => Ok(()),
            _ => Err(DeliverError::Ambiguous("herdr did not answer".into())),
        }
    }
}

impl Panes {
    fn new(fleet: &Shared, lanes: &[Registration]) -> Self {
        let panes = || lanes.iter().map(|lane| lane.herdr_pane.clone().unwrap());
        Self {
            daemon: Arc::clone(fleet),
            sessions: panes()
                .zip(lanes.iter().map(|lane| lane.session_id.clone().unwrap()))
                .collect(),
            places: panes()
                .zip(lanes.iter().map(|lane| lane.place.clone().unwrap()))
                .collect(),
            typing: Arc::default(),
            notified: RefCell::default(),
            live: RefCell::new(Live::HomeNotReadable),
            home_takes: Cell::new(Duration::ZERO),
        }
    }

    fn typing(&self) -> MutexGuard<'_, Typing> {
        self.typing.lock().unwrap()
    }

    fn terminal(&self, pane: &PaneId) -> Option<Terminal> {
        Some(Terminal {
            daemon: Arc::clone(&self.daemon),
            typing: Arc::clone(&self.typing),
            pane: pane.clone(),
            session: self.sessions.get(pane)?.clone(),
        })
    }
}

impl Herdr for Panes {
    fn codex_home(
        &self,
        _pane: &PaneId,
        _session: &SessionId,
    ) -> Result<Option<PathBuf>, DeliverError> {
        match &*self.live.borrow() {
            Live::HomeNotReadable => Ok(None),
            Live::In(home) => Ok(Some(home.clone())),
            Live::NotVerified => Err(DeliverError::Deferred(
                "ambiguous foreground processes".into(),
            )),
        }
    }

    fn codex_home_job(&self, pane: &PaneId, session: &SessionId) -> HomeJob {
        let (home, takes) = (self.codex_home(pane, session), self.home_takes.get());
        Box::new(move || {
            thread::sleep(takes);
            home
        })
    }

    fn get(&self, pane: &PaneId) -> Result<Option<AgentGet>, ProcessError> {
        Ok(self.terminal(pane).map(|terminal| terminal.seen()))
    }

    fn notify(&self, title: &str, body: &str) -> Result<(), ProcessError> {
        self.notified
            .borrow_mut()
            .push((title.to_owned(), body.to_owned()));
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
}

impl Deliverer for Panes {
    fn deliver(&self, _pane: &PaneId, _text: &str) -> Result<(), DeliverError> {
        unreachable!("nothing but an order is typed to a Codex lane")
    }

    fn order_pane(&self, pane: &PaneId) -> Option<Box<dyn OrderPane>> {
        Some(Box::new(self.terminal(pane)?))
    }
}

/// Codex lanes go through the daemon; no lead here has an inbox socket.
fn routed(panes: Panes, home: &Path) -> Routed<Panes> {
    Routed::socket_unavailable(panes, "none in this test", Some(home.to_owned()), None)
        .with_codex(Some(CodexDeliverer::at_home(home.to_owned())))
}

/// The same with the waits of a real watcher; [`routed`] waits for every answer.
fn impatient(panes: Panes, home: &Path) -> Routed<Panes> {
    Routed::socket_unavailable(panes, "none in this test", Some(home.to_owned()), None)
        .with_codex(Some(CodexDeliverer::hurried(home.to_owned())))
}

struct Fleet {
    relay: Relay,
    native: Vec<NativeRecord>,
    herdr: Routed<Panes>,
    daemon: Shared,
    state: WatcherState,
    machine: MachineName,
    lanes: Vec<Registration>,
    log: Vec<String>,
    home: tempfile::TempDir,
    prefix: String,
    observations: Arc<Mutex<Vec<DeliveryObservation>>>,
    hook_output: Vec<String>,
}

/// Recipient metadata is fixed before its independently qualified admission.
enum InitialHome {
    Own,
    External(PathBuf),
    Unknown,
}

struct EnrollmentTopology<'a>(&'a [Registration]);

impl herdr_cli::ProcessRunner for EnrollmentTopology<'_> {
    fn run(
        &self,
        program: &str,
        args: &[&str],
        _: Duration,
    ) -> Result<herdr_cli::Output, ProcessError> {
        assert_eq!(program, "herdr");
        let result = match args {
            ["agent", "list"] => json!({"agents":self.0.iter().map(|lane| {
                let place = lane.verified_place().unwrap();
                let ids = place.herdr_ids.as_ref().unwrap();
                json!({"agent":"codex", "pane_id":ids.pane, "tab_id":ids.tab,
                    "workspace_id":ids.workspace, "agent_status":"idle",
                    "agent_session":{"kind":"id", "value":lane.session_id}})
            }).collect::<Vec<_>>()}),
            ["workspace", "list"] => json!({"workspaces":[{
                "workspace_id":"w1", "label":"work", "tab_count":self.0.len()}]}),
            ["tab", "list"] => json!({"tabs":self.0.iter().map(|lane| {
                let place = lane.verified_place().unwrap();
                json!({"tab_id":place.herdr_ids.as_ref().unwrap().tab, "label":place.tab})
            }).collect::<Vec<_>>()}),
            other => panic!("unexpected enrollment call {other:?}"),
        };
        Ok(herdr_cli::Output {
            status_code: 0,
            success: true,
            stdout: serde_json::to_vec(&json!({"result":result})).unwrap(),
            stderr: Vec::new(),
        })
    }
}

impl Fleet {
    /// One Codex lane per entry of `runs`, `fixture:work:code-<n>`, all idle.
    fn new(test: &str, runs: &[Runs]) -> Option<Self> {
        Self::registered(test, runs, true)
    }

    /// Lanes registered with their Codex home, or without one.
    fn registered(test: &str, runs: &[Runs], homes: bool) -> Option<Self> {
        Self::registered_home(
            test,
            runs,
            if homes {
                InitialHome::Own
            } else {
                InitialHome::Unknown
            },
            true,
        )
    }

    fn registered_home(
        test: &str,
        runs: &[Runs],
        recipient_home: InitialHome,
        explicit: bool,
    ) -> Option<Self> {
        let Ok(url) = std::env::var("IX_RELAY_TEST_URL") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return None;
        };
        let prefix = format!(
            "test:{}:codex-{test}:{}:",
            std::process::id(),
            Uuid::new_v4()
        );
        let mut relay = Relay::connect(&url, Duration::from_secs(2))
            .unwrap()
            .with_prefix(&prefix);
        let home = tempfile::tempdir().unwrap();
        let daemon = serve(home.path());
        let machine: MachineName = "fixture".parse().unwrap();
        let now = relay.relay_now_ms().unwrap();
        let register = |tab: &str, serial: usize| {
            let session: SessionId = format!("019b0000-0000-7000-8000-{serial:012}")
                .parse()
                .unwrap();
            let pane: PaneId = format!("w1:p{serial}").parse().unwrap();
            let association = SourceAssociation {
                domain: SourceDomain::Herdr,
                session: session.clone(),
                address: format!("fixture:work:{tab}").parse().unwrap(),
                pane: Some(relay_core::registration::PaneLocator {
                    machine: machine.clone(),
                    workspace: "w1".parse().unwrap(),
                    tab: format!("w1:t-{tab}").parse().unwrap(),
                    pane: pane.clone(),
                }),
            };
            let registration = Registration {
                name: AgentName::for_session(&machine, &session),
                machine: machine.clone(),
                kind: "codex".into(),
                session_id: Some(session.clone()),
                cwd: None,
                codex_home: None,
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
            };
            (registration, association)
        };
        let source_facts: Vec<_> = (0..runs.len())
            .map(|at| register(&format!("code-{at}"), at))
            .collect();
        let mut lanes: Vec<_> = source_facts
            .iter()
            .map(|(registration, _)| registration.clone())
            .collect();
        let chosen_home = match recipient_home {
            InitialHome::Own => Some(home.path().canonicalize().unwrap()),
            InitialHome::External(path) => Some(path.canonicalize().unwrap()),
            InitialHome::Unknown => None,
        };
        if let Some(chosen_home) = &chosen_home {
            let user = tempfile::tempdir().unwrap();
            if !explicit {
                std::os::unix::fs::symlink(chosen_home, user.path().join(".codex")).unwrap();
            }
            let topology = relay_ops::find::RealFindHerdr::with_runner(EnrollmentTopology(&lanes));
            lanes = lanes
                .iter()
                .map(|lane| {
                    relay_ops::enrollment::current_with(
                        &topology,
                        &machine,
                        lane.session_id.as_ref().unwrap(),
                        Duration::from_secs(2),
                        explicit.then(|| chosen_home.as_os_str().to_owned()),
                        (!explicit).then(|| user.path().as_os_str().to_owned()),
                    )
                    .unwrap()
                })
                .collect();
        }
        let registry = QualifiedRegistry::new(machine.clone());
        relay = registry.configure(relay);
        // Native generations and source associations are held independently
        // before any normal T01/T03/T05 call or directory acquisition.
        let native: Vec<_> = lanes
            .iter()
            .zip(source_facts.into_iter().map(|(_, association)| association))
            .map(|(lane, association)| {
                if let Some(home) = &chosen_home {
                    registry.admit_with_home(
                        lane.clone(),
                        association,
                        None,
                        home.to_str().unwrap().to_owned(),
                    )
                } else {
                    registry.admit(lane.clone(), association, None)
                }
            })
            .collect();
        for record in &native {
            registry.enroll(&mut relay, record);
        }
        registry.publish(&mut relay, &lanes);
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
        }
        let observations = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&observations);
        let observer = DeliveryObserver::new(move |observation| {
            recorded.lock().unwrap().push(observation);
        });
        let relay = relay.with_delivery_observer(observer.clone());
        let panes = Panes::new(&daemon, &lanes);
        let herdr = Routed::socket_unavailable(panes, "none", Some(home.path().to_owned()), None)
            .with_codex(Some(
                CodexDeliverer::at_home(home.path().to_owned()).with_delivery_observer(observer),
            ));
        Some(Self {
            relay,
            native,
            herdr,
            daemon,
            state: WatcherState::default(),
            machine,
            lanes,
            log: Vec::new(),
            home,
            prefix,
            observations,
            hook_output: Vec::new(),
        })
    }

    /// Replaces the watcher by a new one, which knows only what is on disk and in Redis.
    fn restart(&mut self) {
        self.herdr = routed(Panes::new(&self.daemon, &self.lanes), self.home.path());
        self.state = WatcherState::default();
    }

    /// Ticks until `done`, as often as the watcher would retry within `limit`.
    fn ticks_until(&mut self, limit: Duration, done: impl Fn(&mut Self) -> bool) {
        let deadline = Instant::now() + limit;
        while !done(self) {
            assert!(Instant::now() < deadline, "it did not happen in time");
            self.tick();
            thread::sleep(Duration::from_millis(50));
        }
    }

    /// Whether something handed to the lane is not settled yet.
    fn open(&self, lane: usize) -> bool {
        self.herdr.open(self.lanes[lane].name.as_str())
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
        fleet.herdr.herdr().typing().working = AgentStatus::Blocked;
        fleet.daemon.lock().unwrap().without_steer = true;
        fleet.thread(0).begin(Vec::new());
        fleet.order(0, now_ms());
        fleet.tick();
        assert_eq!(fleet.thread(0).queue.len(), 0, "managed R04 stays held");
        fleet.ticks(4);
        assert_eq!(fleet.thread(0).queue.len(), 0);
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
fn a_busy_lane_holds_orders_until_idle_then_reads_only_the_newest() {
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
            assert!(
                thread.reads.is_empty(),
                "unqualified R04 must hold: {runs:?}"
            );
            assert_eq!(thread.queue.len(), 0, "no notice was handed over");
        }

        fleet.order(5, now_ms());
        fleet.ticks(3);
        fleet.order(6, now_ms());
        fleet.ticks(3);
        assert!(fleet.thread(0).reads.is_empty());

        for _ in 0..3 {
            fleet.thread(0).end_turn();
            fleet.ticks(3);
        }
        let thread = fleet.thread(0);
        let later: Vec<&str> = bodies(&thread.reads)
            .into_iter()
            .flat_map(|(_, bodies)| bodies)
            .collect();
        assert_eq!(
            later
                .iter()
                .filter(|body| body.starts_with("notice "))
                .count(),
            20,
            "{later:?}"
        );
        assert_eq!(
            later
                .iter()
                .filter(|body| body.starts_with("take "))
                .copied()
                .collect::<Vec<_>>(),
            ["take T-6"]
        );
        drop(thread);
        assert_eq!(
            fleet.herdr.herdr().typing().typed.len(),
            0,
            "managed terminal routing is unqualified"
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
fn an_empty_input_line_does_not_qualify_managed_terminal_delivery() {
    let Some(mut fleet) = Fleet::new("typing", &[Runs::Embedded]) else {
        return;
    };
    fleet.orchestrated_by(COORDINATOR);
    fleet.thread(0).begin(Vec::new());
    fleet.order(0, now_ms());
    let restart = Fleet::restart;
    for composer in [Composer::Draft, Composer::Unreadable] {
        restart(&mut fleet);
        fleet.herdr.herdr().typing().composer = composer;
        fleet.ticks(2);
        assert_eq!(fleet.waiting(0), 1, "{composer:?}");
    }
    for status in [AgentStatus::Blocked, AgentStatus::Unknown] {
        restart(&mut fleet);
        fleet.herdr.herdr().typing().working = status;
        fleet.ticks(2);
        assert_eq!(fleet.waiting(0), 1, "{status:?}");
    }
    assert!(fleet.thread(0).reads.is_empty());
    restart(&mut fleet);
    fleet.ticks(2);
    assert!(fleet.thread(0).reads.is_empty());
    assert!(fleet.herdr.herdr().typing().typed.is_empty());
    assert_eq!(fleet.waiting(0), 1);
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
    fleet.herdr = impatient(Panes::new(&fleet.daemon, &fleet.lanes), fleet.home.path());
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

/// What one home's queue and history say about a batch, another home's never decide.
#[test]
#[trace("FR-075-AC-3", "FR-075-AC-10")]
fn a_batch_is_settled_in_the_home_it_was_sent_to_after_a_restart_under_another() {
    let Some(mut fleet) = Fleet::new("moved-home", &[Runs::Loaded]) else {
        return;
    };
    fleet.thread(0).human_first = true;
    fleet.order(0, now_ms());
    fleet.tick();
    assert_eq!(fleet.thread(0).queue.len(), 1);

    let other = tempfile::tempdir().unwrap();
    let stranger = serve(other.path());
    let session = fleet.lanes[0].session_id.clone().unwrap().to_string();
    stranger.lock().unwrap().threads.insert(
        session,
        Thread {
            runs: Runs::Loaded,
            turns: Vec::new(),
            queue: Vec::new(),
            reads: Vec::new(),
            human_first: false,
        },
    );
    let panes = Panes::new(&fleet.daemon, &fleet.lanes);
    fleet.herdr =
        Routed::socket_unavailable(panes, "none", Some(other.path().to_owned()), None).with_codex(
            Some(CodexDeliverer::moved_to(other.path(), fleet.home.path())),
        );
    fleet.files_back("codex", Duration::from_secs(60 * 60));
    fleet.ticks(2);
    fleet.files_back("codex", Duration::from_secs(60 * 60));
    fleet.ticks(2);
    assert!(fleet.open(0), "the other home says nothing about it");
    assert_eq!(fleet.waiting(0), 0, "and does not bring it back");
    let asked = stranger.lock().unwrap().methods.clone();
    assert!(!asked.contains("thread/queue/list"), "{asked:?}");

    fleet.restart();
    fleet.ticks(2);
    assert_eq!(fleet.thread(0).queue.len(), 0, "taken back from its queue");
    fleet.thread(0).end_turn();
    fleet.ticks(2);
    assert_eq!(
        bodies(&fleet.thread(0).reads),
        [(Read::Turn, vec!["take T-0"])]
    );
}

/// The live process is asked once per attempt, so an answer that always needs longer than
/// a tick waits is used by the next one.
#[test]
#[trace("FR-075-AC-10", "FR-075-AC-15")]
fn an_assignment_arrives_although_every_home_read_outlasts_its_tick() {
    for homes in [false, true] {
        let test = format!("slow-home-{homes}");
        let Some(mut fleet) = Fleet::registered(&test, &[Runs::Loaded], homes) else {
            return;
        };
        fleet.herdr = impatient(Panes::new(&fleet.daemon, &fleet.lanes), fleet.home.path());
        let slow = &fleet.herdr.herdr().home_takes;
        slow.set(Duration::from_millis(600));
        fleet.order(0, now_ms());
        fleet.ticks_until(Duration::from_secs(20), |fleet| {
            fleet.tick();
            !fleet.thread(0).reads.is_empty()
        });
        assert_eq!(
            bodies(&fleet.thread(0).reads),
            [(Read::Turn, vec!["take T-0"])],
            "registered with a home: {homes}"
        );
    }
}

/// A lane registers another home while the question about its thread is on its way: the
/// answer, and the connection it came on, are of the old home.
#[test]
#[trace("FR-075-AC-3", "FR-075-AC-10")]
fn an_answer_from_the_home_a_lane_left_hands_nothing_over() {
    let home = tempfile::tempdir().unwrap();
    let daemon = serve(home.path());
    let session: SessionId = Uuid::new_v4().to_string().parse().unwrap();
    daemon.lock().unwrap().threads.insert(
        session.to_string(),
        Thread {
            runs: Runs::Loaded,
            turns: Vec::new(),
            queue: Vec::new(),
            reads: Vec::new(),
            human_first: true,
        },
    );
    let codex = CodexDeliverer::hurried(home.path().to_owned());
    // No server can start in the new home.
    let moved = home.path().join("moved");
    let ask = |home: &Path| {
        codex.settle();
        let pane = || -> PaneJob { Box::new(|| Ok(None)) };
        codex.readiness(&session, Some(home), &pane, &mut || false)
    };
    let submit = |home: &Path, batch: u64| {
        let target = BatchTarget {
            lead: "lane",
            kind: "codex",
            session: Some(&session),
            batch: BatchId::new(batch),
            senders: "sender",
        };
        codex.deliver_prepared(&target, Some(home), &mut || {
            Ok(Some("mail".to_owned().into()))
        })
    };
    let queued = || daemon.lock().unwrap().threads[session.as_str()].queue.len();

    let held_up = daemon.lock().unwrap();
    assert!(matches!(ask(home.path()), Readiness::Held(_)));
    drop(held_up);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !daemon.lock().unwrap().methods.contains("thread/read") {
        assert!(Instant::now() < deadline, "the question arrives late");
        thread::sleep(Duration::from_millis(10));
    }
    thread::sleep(Duration::from_millis(300));
    let answer = ask(&moved);
    assert_ne!(answer, Readiness::Ready, "that was the old home's answer");

    // The check and the submission of one tick, with the change between them.
    assert_eq!(ask(home.path()), Readiness::Ready);
    let sent = submit(&moved, 1);
    assert!(sent.is_err(), "{sent:?}");
    assert_eq!(queued(), 0, "the old connection was used for the new home");

    assert_eq!(ask(home.path()), Readiness::Ready);
    let sent = submit(home.path(), 2);
    assert_eq!(queued(), 1, "{sent:?}");
}

/// The bodies the first lane read inside a turn.
fn read_midturn(fleet: &Fleet) -> Vec<String> {
    bodies(&fleet.thread(0).reads)
        .into_iter()
        .filter(|(read, _)| *read == Read::MidTurn)
        .flat_map(|(_, bodies)| bodies)
        .map(str::to_owned)
        .collect()
}

/// An idle queue submission whose answer nobody heard; protocol fixture only.
fn unanswered_order(test: &str, runs: Runs) -> Option<Fleet> {
    let mut fleet = Fleet::new(&format!("{test}-{runs:?}"), &[runs])?;
    fleet.orchestrated_by(COORDINATOR);
    fleet
        .daemon
        .lock()
        .unwrap()
        .unanswered
        .insert("thread/queue/add");
    fleet.order(0, now_ms());
    fleet.tick();
    assert_eq!(
        bodies(&fleet.thread(0).reads),
        [(Read::Turn, vec!["take T-0"])],
        "{runs:?}"
    );
    assert!(fleet.open(0), "nobody confirmed it: {runs:?}");
    Some(fleet)
}

#[test]
#[trace("FR-075-AC-4", "FR-075-AC-17")]
fn an_order_whose_answer_was_lost_is_confirmed_by_the_running_turn_that_shows_it() {
    for runs in [Runs::Loaded, Runs::Embedded] {
        let Some(mut fleet) = unanswered_order("lost-during", runs) else {
            return;
        };
        fleet.ticks(2);
        assert!(!fleet.open(0), "the running turn shows it: {runs:?}");
        assert!(fleet.thread(0).running().is_some());
        fleet.thread(0).end_turn();
        fleet.ticks(3);
        assert_eq!(fleet.thread(0).reads.len(), 1, "read once: {runs:?}");
        assert_eq!(fleet.waiting(0), 0);
        assert!(fleet.herdr.herdr().typing().typed.is_empty());
        assert!(fleet.herdr.herdr().notified.borrow().is_empty());
    }
}

#[test]
#[trace("FR-075-AC-4", "FR-075-AC-17")]
fn an_order_whose_answer_was_lost_is_confirmed_after_its_turn_and_a_restart() {
    for runs in [Runs::Loaded, Runs::Embedded] {
        let Some(mut fleet) = unanswered_order("lost-after", runs) else {
            return;
        };
        // Many items later the turn ends, and only then somebody looks.
        for _ in 0..70 {
            let item = json!({"type": "commandExecution", "id": "x"});
            fleet.thread(0).turns.last_mut().unwrap().2.push(item);
        }
        fleet.thread(0).end_turn();
        fleet.restart();
        fleet.ticks(3);
        assert!(!fleet.open(0), "{runs:?}");
        assert_eq!(fleet.thread(0).reads.len(), 1, "read once: {runs:?}");
        assert_eq!(fleet.waiting(0), 0);
    }
}

/// While nobody can say what became of an order, the one that replaces it still arrives.
#[test]
#[trace("FR-075-AC-17")]
#[ignore = "SWM-1465: original-effect fence replaces historical competing R04 submissions; native route held"]
fn an_unresolved_order_never_holds_the_mail_after_it() {
    for runs in [Runs::Loaded, Runs::Embedded] {
        let Some(mut fleet) = unanswered_order("newer-waits", runs) else {
            return;
        };
        fleet
            .daemon
            .lock()
            .unwrap()
            .unanswered
            .insert("thread/items/list");
        fleet.order(1, now_ms());
        fleet.tick();
        assert_eq!(fleet.thread(0).reads.len(), 1, "inside the floor");
        fleet.files_back("codex-orders", Duration::from_secs(11 * 60));
        fleet.tick();
        assert_eq!(read_midturn(&fleet), ["take T-0", "take T-1"], "{runs:?}");
        fleet.order(2, now_ms());
        fleet.tick();
        fleet.thread(0).end_turn();
        fleet.ticks(2);
        let reads = fleet.thread(0).reads.clone();
        assert_eq!(
            bodies(&reads)[2],
            (Read::Turn, vec!["take T-2"]),
            "{runs:?}"
        );
        assert!(fleet.open(0), "the first two are still unresolved");
        fleet.daemon.lock().unwrap().unanswered.clear();
        fleet.thread(0).end_turn();
        fleet.ticks(3);
        assert!(!fleet.open(0));
        assert_eq!(fleet.thread(0).reads.len(), 3, "nothing twice: {runs:?}");
    }
}

/// An order that never reached Codex is handed over again, once that is certain.
#[test]
#[trace("FR-075-AC-4", "FR-075-AC-17")]
#[ignore = "SWM-1465: disabled R04 cannot create this historical ambiguous steer attempt"]
fn an_order_that_never_arrived_is_delivered_again_only_after_its_turn() {
    for runs in [Runs::Loaded, Runs::Embedded] {
        let Some(mut fleet) = Fleet::new(&format!("never-arrived-{runs:?}"), &[runs]) else {
            return;
        };
        fleet.orchestrated_by(COORDINATOR);
        fleet.thread(0).begin(Vec::new());
        fleet.daemon.lock().unwrap().lost.insert("turn/steer");
        fleet.herdr.herdr().typing().answer = Typed::LateAndLost;
        fleet.order(0, now_ms());
        fleet.tick();
        fleet.files_back("codex", Duration::from_secs(60 * 60));
        fleet.files_back("codex-orders", Duration::from_secs(60 * 60));
        fleet.ticks(3);
        assert!(
            fleet.open(0),
            "the running turn may still take it: {runs:?}"
        );
        fleet.thread(0).end_turn();
        fleet.ticks(2);
        assert!(fleet.open(0), "not gone for long yet: {runs:?}");
        fleet.files_back("codex", Duration::from_secs(46));
        fleet.ticks(4);
        assert_eq!(
            bodies(&fleet.thread(0).reads),
            [(Read::Turn, vec!["take T-0"])],
            "{runs:?}"
        );
        fleet.ticks(2);
        assert!(!fleet.open(0));
        let expected = usize::from(runs == Runs::Embedded);
        assert_eq!(fleet.herdr.herdr().typing().typed.len(), expected);
        let lane = fleet.lanes[0].name.clone();
        let dead = fleet.relay.dead_letters(&lane, NonZeroUsize::MIN).unwrap();
        assert!(dead.messages.is_empty());
    }
}

#[test]
#[trace("FR-075-AC-17")]
fn an_empty_terminal_input_does_not_grant_managed_route_authority() {
    let Some(mut fleet) = Fleet::new("read-last", &[Runs::Embedded]) else {
        return;
    };
    fleet.orchestrated_by(COORDINATOR);
    fleet.thread(0).begin(Vec::new());
    fleet.order(0, now_ms());
    fleet.tick();
    let calls = fleet.herdr.herdr().typing().calls.clone();
    assert!(!calls.contains(&"type"), "{calls:?}");
    assert_eq!(fleet.waiting(0), 1);
}

/// The daemon answers every question, but never a submission.
#[test]
#[trace("FR-075-AC-15")]
fn submissions_that_get_no_answer_do_not_hold_the_tick() {
    let Some(mut fleet) = Fleet::new("stalled-sends", &[Runs::Loaded; 12]) else {
        return;
    };
    fleet.herdr = impatient(Panes::new(&fleet.daemon, &fleet.lanes), fleet.home.path());
    fleet.orchestrated_by(COORDINATOR);
    fleet.thread(0).begin(Vec::new());
    fleet.order(0, now_ms());
    for lane in 1..12 {
        fleet.notice(lane, "a notice", now_ms());
    }
    {
        let mut daemon = fleet.daemon.lock().unwrap();
        daemon.lost = BTreeSet::from(["thread/queue/add", "turn/steer"]);
    }
    fleet.ticks_until(Duration::from_secs(30), |fleet| {
        let took = fleet.tick();
        assert!(took < Duration::from_secs(3), "{took:?}");
        (1..12).all(|lane| fleet.open(lane))
    });
    assert_eq!(
        fleet.waiting(0),
        1,
        "unqualified managed route remains held"
    );
    assert!((0..12).all(|lane| fleet.thread(lane).reads.is_empty()));
}

#[test]
#[trace("FR-075-AC-15")]
fn a_herdr_that_does_not_return_does_not_hold_the_tick() {
    let Some(mut fleet) = Fleet::new("hung-herdr", &[Runs::Embedded, Runs::Loaded]) else {
        return;
    };
    fleet.herdr = impatient(Panes::new(&fleet.daemon, &fleet.lanes), fleet.home.path());
    fleet.orchestrated_by(COORDINATOR);
    fleet.thread(0).begin(Vec::new());
    fleet.herdr.herdr().typing().answer = Typed::Hangs;
    fleet.order(0, now_ms());
    fleet.notice(1, "a notice", now_ms());
    fleet.ticks_until(Duration::from_secs(15), |fleet| {
        let took = fleet.tick();
        assert!(took < Duration::from_secs(3), "{took:?}");
        !fleet.thread(1).reads.is_empty()
    });
    assert!(fleet.herdr.herdr().typing().typed.is_empty());
    assert_eq!(
        fleet.waiting(0),
        1,
        "unqualified terminal route remains held"
    );
}

#[test]
#[trace("FR-044-AC-21", "FR-075-AC-13")]
fn the_operator_hears_once_about_mail_that_a_silent_daemon_holds() {
    let Some(mut fleet) = Fleet::new("silent-alert", &[Runs::Loaded, Runs::Embedded]) else {
        return;
    };
    fleet.daemon.lock().unwrap().silent = true;
    fleet.notice(0, "a notice", now_ms() - 6 * 60_000);
    fleet.notice(1, "a notice", now_ms());
    fleet.ticks(4);
    let told = fleet.herdr.herdr().notified.borrow().clone();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].1.contains("has waited 6 minute(s)"), "{told:?}");
    // The daemon is back, and the lane is in a turn: the same message, no second notice.
    fleet.daemon.lock().unwrap().silent = false;
    fleet.thread(0).begin(Vec::new());
    fleet.ticks(4);
    assert_eq!(fleet.herdr.herdr().notified.borrow().len(), 1);
    fleet.thread(0).end_turn();
    fleet.ticks(4);
    assert_eq!(fleet.waiting(0), 0);
}

/// A lane registered without a home: its live process is asked, and when that process
/// cannot be verified the mail waits, because it may be in a home of its own.
#[test]
#[trace("FR-075-AC-10")]
fn mail_of_a_lane_whose_home_cannot_be_verified_waits() {
    let Some(mut fleet) = Fleet::registered("unverified-home", &[Runs::Loaded], false) else {
        return;
    };
    *fleet.herdr.herdr().live.borrow_mut() = Live::NotVerified;
    fleet.notice(0, "a notice", now_ms() - 6 * 60_000);
    fleet.ticks(3);
    assert_eq!(fleet.waiting(0), 1);
    assert!(fleet.thread(0).queue.is_empty() && fleet.thread(0).reads.is_empty());
    let told = fleet.herdr.herdr().notified.borrow().clone();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].1.contains("Codex home is not known"), "{told:?}");
    *fleet.herdr.herdr().live.borrow_mut() = Live::HomeNotReadable;
    fleet.ticks(2);
    assert_eq!(
        bodies(&fleet.thread(0).reads),
        [(Read::Turn, vec!["a notice"])]
    );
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
