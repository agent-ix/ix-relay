// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Agent-IX
//! Delivery to Codex through its local app-server control socket.
//!
//! The daemon owns the durable queue and wakes loaded idle threads. The watcher
//! never resumes or loads a thread; it addresses only the verified session id
//! supplied by Herdr.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, ErrorKind, Write},
    os::unix::{
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
        net::UnixStream,
    },
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicI64, Ordering},
    },
    time::{Duration, Instant, UNIX_EPOCH},
};

use ix_trace_rs::implements;
use relay_core::{
    codex_status::{CodexCode, CodexReason, CodexSession, CodexStatus},
    receipts::{CodexQueueAcceptance, CodexTurn},
};

#[derive(Debug, thiserror::Error)]
#[error("{code:?}: {source}")]
struct CodexError {
    code: CodexCode,
    #[source]
    source: Box<dyn std::error::Error + Send + Sync>,
}

use relay_core::{BatchId, SessionId};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

mod fleet;
mod link;
mod off_tick;
mod order_floor;
mod orders;
pub(crate) mod queue_admin;
mod queue_server;
mod readiness;
mod unread;
mod wire;
use link::Opened;
use off_tick::{OffTick, Ran, TickWait};
use order_floor::OrderFloor;
use orders::{OrderAttempt, Panes};
#[cfg(target_os = "linux")]
pub(crate) use queue_server::uses_queue_home;
use queue_server::{Launch, QueueServer};
use readiness::Probe;
use serde_json::Value;
use tungstenite::{
    Message, WebSocket,
    client::{IntoClientRequest, client_with_config},
    protocol::WebSocketConfig,
};
use unread::{Fate, Note};
use uuid::Uuid;
use wire::{
    ClientCapabilities, ClientInfo, InitializeParams, InitializeResult, QueueAddParams,
    QueueAddResult, QueueDeleteParams, QueueDeleteResult, QueueInput, QueuedSubmission, RowsResult,
    RpcRequest, RpcResponse, ThreadParams, TurnRow, TurnSteerParams, TurnSteerResult,
};

use crate::deliver::{
    BatchTarget, DeliverError, FleetReserve, FleetSettlement, SettleAction, Settlement,
};

const RPC_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_FRAME_BYTES: usize = 1024 * 1024;
/// Rows requested per queue or history page.
const PAGE_LIMIT: u32 = 100;
/// How long one reconciliation search keeps starting requests. A request
/// started before the budget ends may take one more [`RPC_TIMEOUT`].
const SEARCH_BUDGET: Duration = Duration::from_secs(2);
/// Allowance between the attempt record's write time and Codex turn
/// timestamps, both read from this host's wall clock, for a clock step between
/// the two.
const CLOCK_TOLERANCE_MS: i64 = 5 * 60 * 1000;
const MAX_PENDING_ATTEMPTS: usize = 256;
const MAX_ATTEMPT_RECORD_BYTES: u64 = 20 * 1024;
const PENDING_RENEW_LEASE: Duration = Duration::from_secs(120);
const CLIENT_NAMESPACE: Uuid = Uuid::from_u128(0x66d7_0f4d_a9d4_4d34_9dce_2d7f_11e3_a508);

/// Native Codex app-server transport. Its endpoint follows this process's
/// `CODEX_HOME`, or the standard `~/.codex` directory.
#[derive(Debug, Clone)]
pub(crate) struct CodexDeliverer {
    delivery_observer: Option<relay_core::delivery_observation::DeliveryObserver>,
    /// The home the shared daemon serves.
    home: PathBuf,
    /// How a server for any other home is started.
    launch: Launch,
    socket_path: PathBuf,
    state_dir: PathBuf,
    client_namespace: Uuid,
    search_budget: Duration,
    next_health_ms: Arc<AtomicI64>,
    observations: Arc<Mutex<BTreeMap<String, CodexSession>>>,
    /// History cursor an unfinished search resumes from, by client message id.
    cursors: Arc<Mutex<BTreeMap<String, String>>>,
    /// Item cursor per turn that a search for an order reads on from, by client message id.
    item_cursors: Arc<Mutex<BTreeMap<String, BTreeMap<String, String>>>>,
    /// Whether an accepted batch stays in flight until Codex takes it for a turn.
    until_read: bool,
    tick_wait: TickWait,
    probes: OffTick<Result<Probe, String>>,
    /// Connections that a readiness check of this tick opened, by session and home.
    kept: Arc<Mutex<BTreeMap<String, (Instant, Opened)>>>,
    /// Submissions on their way, by client message id.
    sends: OffTick<Result<(), Refusal>>,
    /// Whether an order may be typed into a lane's terminal, by pane and session.
    typeables: OffTick<Result<(), String>>,
    /// Codex homes read from live processes, by pane and session.
    homes: OffTick<Result<Option<PathBuf>, DeliverError>>,
    fates: OffTick<Fate>,
    healths: OffTick<()>,
    /// Sessions whose queue holds assignments no delivery record accounts for.
    order_leftovers: Arc<Mutex<BTreeSet<String>>>,
    floor: Arc<OrderFloor>,
}

/// A delivery that did not reach confirmed acceptance, and the session
/// observation it leaves for doctor.
#[derive(Debug)]
struct Refusal {
    error: DeliverError,
    observed: Option<(CodexCode, Option<CodexReason>)>,
}

impl Refusal {
    fn new(error: DeliverError, code: CodexCode, reason: Option<CodexReason>) -> Self {
        Self {
            error,
            observed: Some((code, reason)),
        }
    }

    #[implements("FR-075-AC-10")]
    fn role_socket_start(error: io::Error) -> Self {
        let (code, reason) = if error.kind() == ErrorKind::TimedOut {
            (CodexCode::EndpointMissing, Some(CodexReason::NoResponse))
        } else {
            (CodexCode::ConnectionFailed, None)
        };
        Self::new(DeliverError::NotSent(error.to_string()), code, reason)
    }

    /// The batch may have been accepted: it stays in flight for reconciliation.
    fn ambiguous(why: impl Into<String>, reason: CodexReason) -> Self {
        Self::new(
            DeliverError::Ambiguous(why.into()),
            CodexCode::AcceptanceUnknown,
            Some(reason),
        )
    }

    /// The batch certainly was not accepted: its mail returns to the inbox.
    fn refused(why: impl Into<String>, reason: CodexReason) -> Self {
        Self::new(
            DeliverError::NotSent(why.into()),
            CodexCode::Rejected,
            Some(reason),
        )
    }

    fn pending_turn() -> Self {
        Self {
            error: DeliverError::Pending(
                "Fleet assignment awaits its exact native Codex turn".into(),
            ),
            observed: None,
        }
    }
}

/// What reading a thread's queue for one item established.
#[derive(Debug, PartialEq, Eq)]
enum Scan {
    /// This item is the attempt.
    Found(QueuedSubmission),
    /// The whole queue was read without it.
    Absent,
    /// The budget ran out first.
    Cut,
}

/// What a search for a recorded attempt established.
#[derive(Debug, PartialEq, Eq)]
enum Search {
    /// It is in the queue, or in a turn not older than the attempt, whose id is given.
    Found(Option<String>),
    /// The whole queue and every turn that could hold the attempt were read
    /// without a match.
    Absent,
    /// The budget ran out first. History resumes from this cursor next time,
    /// or from the newest turn when there is none.
    Unfinished(Option<String>),
}

impl CodexDeliverer {
    #[cfg(test)]
    pub(crate) fn with_delivery_observer(
        mut self,
        observer: relay_core::delivery_observation::DeliveryObserver,
    ) -> Self {
        self.delivery_observer = Some(observer);
        self
    }

    fn observe_delivery_phase(
        &self,
        attempt: &CodexAttempt,
        phase: relay_core::delivery_observation::DeliveryPhase,
    ) {
        if let Some(observer) = &self.delivery_observer {
            observer.observe(relay_core::delivery_observation::DeliveryObservation {
                batch: BatchId::new(attempt.batch),
                phase,
                claims: attempt
                    .fleet
                    .as_ref()
                    .map_or_else(Vec::new, |fleet| fleet.claims.clone()),
            });
        }
    }
    /// Resolves the local app-server socket path from `CODEX_HOME`.
    pub(crate) fn from_env() -> Result<Self, String> {
        let home = codex_home()?;
        let state_dir = relay_core::config::state_dir()
            .ok_or_else(|| "ix-relay state directory is unavailable".to_owned())?;
        Ok(Self::with_dirs(&home, state_dir, TickWait::default()))
    }

    fn with_dirs(home: &Path, state_dir: PathBuf, tick_wait: TickWait) -> Self {
        Self {
            delivery_observer: None,
            home: home.to_owned(),
            launch: queue_server::stock,
            socket_path: control_socket(home),
            floor: Arc::new(OrderFloor::new(&state_dir)),
            state_dir,
            client_namespace: CLIENT_NAMESPACE,
            search_budget: SEARCH_BUDGET,
            next_health_ms: Arc::new(AtomicI64::new(0)),
            observations: Arc::default(),
            cursors: Arc::default(),
            item_cursors: Arc::default(),
            until_read: true,
            probes: OffTick::new(&tick_wait, readiness::FRESH),
            kept: Arc::default(),
            sends: OffTick::new(&tick_wait, Duration::MAX),
            typeables: OffTick::new(&tick_wait, readiness::FRESH),
            homes: OffTick::new(&tick_wait, readiness::FRESH),
            fates: OffTick::new(&tick_wait, Duration::MAX),
            healths: OffTick::new(&tick_wait, Duration::MAX),
            tick_wait,
            order_leftovers: Arc::default(),
        }
    }

    /// Use the dedicated queue's batch-ID domain and private reconciliation directory.
    #[cfg(target_os = "linux")]
    #[implements("FR-078-AC-6")]
    pub(crate) fn scoped(state_dir: PathBuf, prefix: &str) -> Self {
        let mut transport = Self::with_dirs(&state_dir, state_dir.clone(), TickWait::default());
        transport.client_namespace = Uuid::new_v5(&CLIENT_NAMESPACE, prefix.as_bytes());
        transport.until_read = false;
        transport
    }

    pub(crate) fn home(&self) -> &Path {
        &self.home
    }

    fn client_message_id(&self, lead: &str, batch: BatchId) -> String {
        scoped_client_message_id(&self.client_namespace, lead, batch)
    }

    /// Creates a transport for tests and callers with a known Codex home.
    #[cfg(test)]
    pub(crate) fn at_home(home: PathBuf) -> Self {
        Self::with_dirs(&home, home.join("ix-relay-state"), TickWait::patient())
    }

    /// [`CodexDeliverer::at_home`] after a restart with `CODEX_HOME` set to `home`: what it
    /// kept is still where it was.
    #[cfg(test)]
    pub(crate) fn moved_to(home: &Path, kept: &Path) -> Self {
        Self::with_dirs(home, kept.join("ix-relay-state"), TickWait::patient())
    }

    /// The same transport with `launch` instead of the stock app server.
    #[cfg(test)]
    pub(crate) fn launching(mut self, launch: fn(&Path, &Path) -> std::process::Command) -> Self {
        self.launch = launch;
        self
    }

    /// [`CodexDeliverer::at_home`] with the waiting time a real watcher has.
    #[cfg(test)]
    pub(crate) fn hurried(home: PathBuf) -> Self {
        Self::with_dirs(&home, home.join("ix-relay-state"), TickWait::default())
    }

    #[implements("FR-075-AC-6")]
    fn health(&self) {
        let now = crate::now_ms();
        let next = self.next_health_ms.load(Ordering::Relaxed);
        if now < next
            || self
                .next_health_ms
                .compare_exchange(
                    next,
                    now.saturating_add(30_000),
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                )
                .is_err()
        {
            return;
        }
        let asked = self.clone();
        // The answer goes to the status file; an unanswered question ends by itself.
        let _: Option<()> = self
            .healths
            .ask("daemon", Duration::ZERO, move || asked.look());
    }

    fn look(&self) {
        match self.connect(&self.socket_path, MAX_FRAME_BYTES) {
            Ok(mut socket) => match initialize(&mut socket, None) {
                Ok(()) => self.report(CodexCode::Ready, None, None),
                Err(_) => self.report(CodexCode::ProtocolIncompatible, None, None),
            },
            Err(error) => self.report(error.code, None, None),
        }
    }

    fn lock_order_leftovers(&self) -> std::sync::MutexGuard<'_, BTreeSet<String>> {
        self.order_leftovers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    #[implements("FR-075-AC-17")]
    pub(crate) fn order_due(&self, lead: &str) -> bool {
        self.floor.due(lead, crate::now_ms())
    }

    #[implements("FR-075-AC-17")]
    pub(crate) fn order_unsent(&self, lead: &str) {
        self.floor.unsent(lead);
    }

    #[implements("FR-075-AC-6")]
    fn report(&self, code: CodexCode, reason: Option<CodexReason>, session: Option<&SessionId>) {
        let mut observations = self
            .observations
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(session) = session {
            if observations.len() >= MAX_PENDING_ATTEMPTS
                && !observations.contains_key(session.as_str())
            {
                observations.pop_first();
            }
            observations.insert(
                session.to_string(),
                CodexSession {
                    code,
                    reason,
                    observed_at_ms: crate::now_ms(),
                },
            );
        }
        let status = relay_core::socket_status::SocketStatus {
            pid: std::process::id(),
            start_time: relay_core::socket_status::proc_start_time(std::process::id()),
            updated_at_ms: crate::now_ms(),
            codex: Some(CodexStatus {
                endpoint: self.socket_path.display().to_string(),
                code,
                session: session.map(ToString::to_string),
                pending_attempts: self.pending_attempts().len(),
                sessions: observations.clone(),
            }),
            ..Default::default()
        };
        let path = relay_core::socket_status::path_for(
            &self.state_dir.join("codex-status"),
            std::process::id(),
        );
        if let Err(error) = status.write(&path) {
            eprintln!("relay-watcher: cannot write Codex health: {error}");
        }
    }

    #[implements("FR-075-AC-2", "FR-075-AC-3", "FR-075-AC-4", "FR-075-AC-6")]
    pub(crate) fn deliver(&self, target: &BatchTarget<'_>, text: &str) -> Result<(), DeliverError> {
        self.deliver_to_home(target, text, None)
    }

    #[implements("FR-075-AC-10")]
    pub(crate) fn deliver_to_home(
        &self,
        target: &BatchTarget<'_>,
        text: &str,
        home: Option<&Path>,
    ) -> Result<(), DeliverError> {
        self.deliver_inner(target, text, home, None, None)
    }

    #[cfg(any(test, target_os = "linux"))]
    #[implements("FR-081-AC-5")]
    pub(crate) fn deliver_prepared(
        &self,
        target: &BatchTarget<'_>,
        home: Option<&Path>,
        prepare: &mut crate::deliver::Preparation<'_>,
    ) -> Result<(), DeliverError> {
        self.deliver_inner(target, "", home, Some(prepare), None)
    }

    pub(crate) fn deliver_with_fleet_reservation(
        &self,
        target: &BatchTarget<'_>,
        home: Option<&Path>,
        prepare: &mut crate::deliver::Preparation<'_>,
        reserve: &mut FleetReserve<'_>,
    ) -> Result<(), DeliverError> {
        self.deliver_inner(target, "", home, Some(prepare), Some(reserve))
    }

    fn deliver_inner(
        &self,
        target: &BatchTarget<'_>,
        text: &str,
        home: Option<&Path>,
        prepare: Option<&mut crate::deliver::Preparation<'_>>,
        reserve: Option<&mut FleetReserve<'_>>,
    ) -> Result<(), DeliverError> {
        match self.submit(target, text, home, prepare, reserve) {
            Ok(()) => {
                self.report(CodexCode::Queued, None, target.session);
                Ok(())
            }
            Err(Refusal { error, observed }) => {
                if let Some((code, reason)) = observed {
                    self.report(code, reason, target.session);
                }
                Err(error)
            }
        }
    }

    /// Enqueues one rendered batch on the exact Codex thread. A stable client
    /// id derived from the relay batch lets the watcher recognize an accepted
    /// copy after it has left the queue and entered thread history.
    ///
    /// Every `thread/queue/add` is preceded by a durable attempt record, and a
    /// record is removed only once the daemon refused the item or Redis
    /// acknowledged the batch, whose id is then never popped again. A batch
    /// without a record was therefore never submitted and is sent without a
    /// queue or history read; a batch with one is only ever searched for.
    #[implements("FR-075-AC-2", "FR-075-AC-3", "FR-075-AC-4", "FR-081-AC-5")]
    fn submit(
        &self,
        target: &BatchTarget<'_>,
        text: &str,
        home: Option<&Path>,
        prepare: Option<&mut crate::deliver::Preparation<'_>>,
        reserve: Option<&mut FleetReserve<'_>>,
    ) -> Result<(), Refusal> {
        let home = self.lane_home(home);
        let session = target.session.ok_or_else(|| Refusal {
            error: DeliverError::NotSent(
                "Codex registration has no verified session id".to_owned(),
            ),
            observed: None,
        })?;
        let client_id = self.client_message_id(target.lead, target.batch);
        let marker = self.attempt_path(target.lead, target.batch);
        let prior_attempt = read_attempt(&marker, target, session, &client_id)
            .map_err(|why| Refusal::ambiguous(why, CodexReason::AttemptRecord))?;
        if prior_attempt {
            let (asked, session) = (self.clone(), session.clone());
            return match self.off_tick(&client_id, move || asked.resolve_prior(&session, &marker)) {
                Ran::Done(resolved) => resolved,
                Ran::Unknown | Ran::NotStarted => Err(Refusal {
                    error: DeliverError::Pending(
                        "looking for an earlier submission of the batch".into(),
                    ),
                    observed: None,
                }),
            };
        }
        let pending = self.pending_attempts();
        if pending.iter().any(|(_, attempt)| {
            !attempt.late_only && attempt.lead == target.lead && attempt.order.is_none()
        }) {
            return Err(Refusal::ambiguous(
                "another Codex batch for this lead still needs reconciliation",
                CodexReason::LeadHeld,
            ));
        }
        if pending
            .iter()
            .filter(|(_, attempt)| !attempt.late_only)
            .count()
            >= MAX_PENDING_ATTEMPTS
        {
            return Err(Refusal::refused(
                "Codex reconciliation state reached its pending-batch limit",
                CodexReason::AttemptLimit,
            ));
        }
        let opened = self.opened(session, &home)?;
        let prepared = prepare
            .map(|prepare| prepare())
            .transpose()
            .map_err(|error| Refusal {
                error,
                observed: None,
            })?;
        if matches!(prepared, Some(None)) {
            return Err(Refusal {
                error: DeliverError::NotSent("delivery preparation withheld every entry".into()),
                observed: None,
            });
        }
        let prepared = prepared.flatten();
        let text = prepared
            .as_ref()
            .map_or(text, |prepared| prepared.text.as_str());
        let mut attempt = CodexAttempt::new(target, session, &client_id, &home, false);
        if let Some(prepared) = &prepared {
            attempt.route_claims = prepared.route_claims.clone();
        }
        if let Some(claims) = prepared
            .as_ref()
            .and_then(|value| value.fleet_claims.as_ref())
        {
            attempt.fleet = Some(FleetAttempt {
                claims: claims.clone(),
                input_sha256: Sha256::digest(text.as_bytes()).into(),
                ..FleetAttempt::new()
            });
        }
        if let Err(why) = write_attempt(&marker, &attempt) {
            return Err(match read_attempt(&marker, target, session, &client_id) {
                Ok(true) | Err(_) => Refusal::ambiguous(why, CodexReason::AttemptRecord),
                Ok(false) => Refusal::refused(why, CodexReason::AttemptRecord),
            });
        }
        if let Some(fleet) = &mut attempt.fleet {
            let submission = relay_core::receipts::CodexSubmission {
                client_message: client_id.parse().map_err(|_| {
                    Refusal::refused(
                        "native client reference is malformed",
                        CodexReason::ResponseMalformed,
                    )
                })?,
                input_sha256: fleet.input_sha256,
                home: home.clone(),
            };
            if reserve.is_none_or(|reserve| reserve(&fleet.claims, &submission).is_err()) {
                return Err(Refusal::pending_turn());
            }
            fleet.started_at_ms = crate::now_ms();
            fleet.armed = true;
            replace_attempt(&marker, &attempt)
                .map_err(|why| Refusal::ambiguous(why, CodexReason::AttemptRecord))?;
        }
        let submission = Submission {
            asked: self.clone(),
            opened,
            session: session.clone(),
            client_id: client_id.clone(),
            marker: marker.clone(),
            attempt,
            text: text.to_owned(),
        };
        let fleet = submission.attempt.fleet.is_some();
        let refusal = match self.off_tick(&client_id, move || submission.send()) {
            Ran::Done(Ok(())) => return Ok(()),
            Ran::Done(Err(refusal)) => refusal,
            Ran::Unknown => {
                return Err(Refusal {
                    error: DeliverError::Pending("the batch is being sent to Codex".into()),
                    observed: None,
                });
            }
            Ran::NotStarted if fleet => {
                disarm(&marker, self.read_pending_attempt(&marker))?;
                return Err(Refusal::pending_turn());
            }
            Ran::NotStarted => Refusal::refused(
                "too many Codex submissions run at once",
                CodexReason::AttemptLimit,
            ),
        };
        if !fleet && matches!(refusal.error, DeliverError::NotSent(_)) {
            remove_attempt(&marker)
                .map_err(|why| Refusal::ambiguous(why, CodexReason::AttemptRecord))?;
        }
        Err(refusal)
    }

    /// Runs `job` outside the tick; a caller that is not the watcher's loop waits for it.
    #[implements("FR-075-AC-15")]
    fn off_tick(
        &self,
        key: &str,
        job: impl FnOnce() -> Result<(), Refusal> + Send + 'static,
    ) -> Ran<Result<(), Refusal>> {
        if self.until_read {
            self.sends.run(key, job)
        } else {
            Ran::Done(job())
        }
    }

    /// Settles a batch that already has an attempt record without sending it
    /// again: confirmed acceptance succeeds, anything else stays in flight.
    #[implements("FR-075-AC-3", "FR-075-AC-4")]
    fn resolve_prior(&self, session: &SessionId, marker: &Path) -> Result<(), Refusal> {
        let attempt = self.read_pending_attempt(marker).ok_or_else(|| {
            Refusal::ambiguous(
                "Codex attempt record is unavailable",
                CodexReason::AttemptRecord,
            )
        })?;
        if attempt.fleet.is_some() {
            return Err(Refusal::pending_turn());
        }
        match self.reconcile(session, &attempt, marker) {
            Ok(Search::Found(_)) => Ok(()),
            Ok(Search::Absent) => Err(Refusal::ambiguous(
                "a previous Codex queue attempt is not yet visible in queue or history",
                CodexReason::NotFound,
            )),
            Ok(Search::Unfinished(_)) => Err(Refusal::ambiguous(
                "the search for a previous Codex queue attempt continues next tick",
                CodexReason::SearchUnfinished,
            )),
            Err(reason) => Err(Refusal::ambiguous(
                format!(
                    "cannot reconcile a previous Codex queue attempt: {}",
                    reason.describe()
                ),
                reason,
            )),
        }
    }

    /// Connects and searches for one recorded attempt, resuming the history
    /// cursor an earlier unfinished search left, and keeps the new cursor
    /// while the search stays unfinished.
    #[implements("FR-075-AC-3")]
    fn reconcile(
        &self,
        session: &SessionId,
        attempt: &CodexAttempt,
        marker: &Path,
    ) -> Result<Search, CodexReason> {
        let client_id = attempt.client_message_id.as_str();
        let mut opened = self.attempt_link(attempt)?;
        let socket = &mut opened.socket;
        let deadline = Instant::now() + self.search_budget;
        let scan = find_queued(socket, session, client_id, deadline).map_err(|why| why.reason())?;
        if matches!(scan, Scan::Found(_)) {
            self.forget(client_id);
            return Ok(Search::Found(None));
        }
        self.history(
            socket,
            session,
            client_id,
            recorded_ms(marker),
            scan == Scan::Absent,
            deadline,
            &|item| has_client_message_id(item, client_id),
        )
        .map_err(|why| why.reason())
    }

    fn remember(&self, client_id: &str, result: &Result<Search, RpcError>) {
        let mut cursors = self.cursors.lock().unwrap_or_else(PoisonError::into_inner);
        match result {
            Ok(Search::Unfinished(Some(cursor))) => {
                if cursors.len() >= MAX_PENDING_ATTEMPTS && !cursors.contains_key(client_id) {
                    cursors.pop_first();
                }
                cursors.insert(client_id.to_owned(), cursor.clone());
            }
            // A transient failure keeps the progress made so far.
            Err(RpcError::Uncertain { .. }) => {}
            Ok(_) | Err(RpcError::Rejected(_)) => {
                cursors.remove(client_id);
            }
        }
    }

    fn forget(&self, client_id: &str) {
        self.item_cursors
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(client_id);
        self.cursors
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(client_id);
    }

    #[implements("FR-075-AC-3")]
    pub(crate) fn acknowledged(&self, target: &BatchTarget<'_>, confirmed: bool) {
        if confirmed {
            let path = self.attempt_path(target.lead, target.batch);
            if let Err(error) = remove_attempt(&path) {
                eprintln!(
                    "relay-watcher: {}: acknowledged Codex batch {} but could not clear its reconciliation record: {error}",
                    target.lead, target.batch
                );
            }
            self.forget(&self.client_message_id(target.lead, target.batch));
            self.report(CodexCode::Queued, None, target.session);
        }
    }

    /// A live submission call remains serialized. Legacy unqualified managed attempts
    /// stay quarantined; other originals retain their own custody and do not silence mail.
    #[implements("FR-075-AC-3", "FR-075-AC-17")]
    pub(crate) fn holds(&self, lead: &str) -> bool {
        self.pending_attempts().iter().any(|(_, attempt)| {
            !attempt.late_only
                && attempt.lead == lead
                && (attempt.order.is_some() || self.sends.running(&attempt.client_message_id))
        })
    }

    /// Whether anything sent to the lead is not settled yet.
    pub(crate) fn unsettled(&self, lead: &str) -> bool {
        self.pending_attempts()
            .iter()
            .any(|(_, attempt)| !attempt.late_only && attempt.lead == lead)
    }

    #[cfg(test)]
    pub(crate) fn settle(&self) -> Vec<Settlement> {
        self.settle_with(&|_| None)
    }

    /// Keeps every recorded attempt in flight until its fate is known. An
    /// unfinished search renews the batch; it is never a refusal. Called first in every
    /// tick; `panes` makes the terminal calls for a lane's pane.
    #[implements("FR-075-AC-3", "FR-075-AC-6")]
    pub(crate) fn settle_with(&self, panes: Panes<'_>) -> Vec<Settlement> {
        self.tick_wait.begin_tick();
        self.drop_unused();
        let attempts = self.pending_attempts();
        if attempts.is_empty() {
            self.health();
        }
        self.settle_submitted(attempts, panes)
    }

    /// Reconcile only this currently verified session and its own native queue.
    #[cfg(target_os = "linux")]
    #[implements("FR-078-AC-6")]
    pub(crate) fn settle_scoped(&self, lead: &str, home: &Path) -> Vec<Settlement> {
        let home = self.lane_home(Some(home));
        self.pending_attempts()
            .into_iter()
            .filter(|(_, attempt)| {
                attempt.lead == lead
                    && self.lane_home(attempt.home.as_deref()) == home
                    && attempt.fleet.is_none()
            })
            .filter_map(|(path, attempt)| self.settle_accepted(&path, &attempt))
            .collect()
    }

    /// Settles one attempt as soon as Codex accepted it.
    #[cfg(target_os = "linux")]
    #[implements("FR-078-AC-6")]
    fn settle_accepted(&self, path: &Path, attempt: &CodexAttempt) -> Option<Settlement> {
        let session = attempt.session.parse::<SessionId>().ok()?;
        let reason = match self.reconcile(&session, attempt, path) {
            Ok(Search::Found(_)) => None,
            Ok(Search::Absent) => Some(CodexReason::NotFound),
            Ok(Search::Unfinished(_)) => Some(CodexReason::SearchUnfinished),
            Err(reason) => Some(reason),
        };
        let (code, action, why) = match reason {
            None => (
                CodexCode::Queued,
                SettleAction::AckQueued,
                "Codex queue/history confirms the batch was accepted".to_owned(),
            ),
            Some(reason) => (
                CodexCode::AcceptanceUnknown,
                SettleAction::Renew(PENDING_RENEW_LEASE),
                format!(
                    "Codex queue acceptance remains unresolved ({}); retaining the batch",
                    reason.describe()
                ),
            ),
        };
        self.report(code, reason, Some(&session));
        Some(Settlement {
            lead: attempt.lead.clone(),
            batch: BatchId::new(attempt.batch),
            action,
            why,
            notice: None,
            dead_letter_reason: None,
            route_claims: attempt.route_claims.clone(),
            route_state: None,
            late_proof_observed: false,
        })
    }

    /// Clears the record of a confirmed attempt once Redis answered its
    /// acknowledgment. Zero rows moved means the batch already left flight (its
    /// lease expired and the store reaped it for marked redelivery), so keeping
    /// the record would only hold the lead. A failed acknowledgment keeps it.
    #[implements("FR-075-AC-3")]
    pub(crate) fn applied(&self, settlement: &Settlement, result: &Result<usize, String>) {
        let marker = self.attempt_path(&settlement.lead, settlement.batch);
        if settlement.action == SettleAction::ObserveLateProof {
            if settlement.late_proof_observed && result.is_ok() && remove_attempt(&marker).is_ok() {
                self.forget(&self.client_message_id(&settlement.lead, settlement.batch));
            }
            return;
        }
        if settlement.action == SettleAction::Requeue
            && settlement.route_state == Some(relay_core::route::RouteAttemptState::Expired)
        {
            if !matches!(result, Ok(moved) if *moved > 0) {
                return;
            }
            if let Some(mut attempt) = self.read_pending_attempt(&marker) {
                attempt.late_only = true;
                if let Err(why) = replace_attempt(&marker, &attempt) {
                    eprintln!("relay-watcher: {why}");
                }
            }
            return;
        }
        let moved = match result {
            Ok(moved) => *moved > 0,
            Err(_) => return,
        };
        match settlement.action {
            SettleAction::AckQueued
            | SettleAction::AckPrompt
            | SettleAction::Requeue
            | SettleAction::Redeliver
            | SettleAction::ReleaseFleet(_) => {}
            SettleAction::AckCodexTurn(_) if moved => {}
            SettleAction::RecordFleetAcceptance(_) if moved => {
                if let Some(mut attempt) = self.read_pending_attempt(&marker)
                    && let Some(accepted) = attempt
                        .fleet
                        .as_mut()
                        .and_then(|fleet| fleet.accepted.as_mut())
                {
                    accepted.published = true;
                    if let Err(why) = replace_attempt(&marker, &attempt) {
                        eprintln!("relay-watcher: {why}");
                    }
                }
                return;
            }
            _ => return,
        }
        if remove_attempt(&marker).is_ok() {
            self.forget(&self.client_message_id(&settlement.lead, settlement.batch));
        }
    }

    fn connect(
        &self,
        endpoint: &Path,
        max_frame: usize,
    ) -> Result<WebSocket<UnixStream>, CodexError> {
        open(endpoint, max_frame).inspect_err(|error| {
            if error.code != CodexCode::ProtocolIncompatible {
                self.report(error.code, None, None);
            }
        })
    }

    fn attempt_path(&self, lead: &str, batch: BatchId) -> PathBuf {
        self.state_dir
            .join("codex")
            .join(format!("{}.json", self.client_message_id(lead, batch)))
    }

    fn pending_attempts(&self) -> Vec<(PathBuf, CodexAttempt)> {
        self.private_attempt_directory()
            .and_then(|dir| fs::read_dir(dir).ok())
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "json")
            })
            .take(MAX_PENDING_ATTEMPTS)
            .filter_map(|path| {
                self.read_pending_attempt(&path)
                    .map(|attempt| (path, attempt))
            })
            .collect()
    }

    fn private_attempt_directory(&self) -> Option<PathBuf> {
        let dir = self.state_dir.join("codex");
        let metadata = fs::symlink_metadata(&dir).ok()?;
        (metadata.is_dir()
            && metadata.uid() == nix::unistd::geteuid().as_raw()
            && metadata.permissions().mode() & 0o077 == 0)
            .then_some(dir)
    }

    fn read_pending_attempt(&self, path: &Path) -> Option<CodexAttempt> {
        let metadata = fs::symlink_metadata(path).ok()?;
        if !metadata.file_type().is_file()
            || metadata.uid() != nix::unistd::geteuid().as_raw()
            || metadata.permissions().mode() & 0o077 != 0
            || metadata.len() > MAX_ATTEMPT_RECORD_BYTES
        {
            return None;
        }
        let attempt: CodexAttempt = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
        let expected = self.client_message_id(&attempt.lead, BatchId::new(attempt.batch));
        (attempt.client_message_id == expected && path.file_stem()?.to_str()? == expected)
            .then_some(attempt)
    }
}

/// `CODEX_HOME`, or the standard `~/.codex`.
fn codex_home() -> Result<PathBuf, String> {
    std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".codex")))
        .ok_or_else(|| "neither CODEX_HOME nor HOME is set".to_owned())
}

fn control_socket(home: &Path) -> PathBuf {
    home.join("app-server-control")
        .join("app-server-control.sock")
}

/// Opens the app-server WebSocket; every read and write is bounded by
/// [`RPC_TIMEOUT`], and every answer by `max_frame` bytes.
fn open(endpoint: &Path, max_frame: usize) -> Result<WebSocket<UnixStream>, CodexError> {
    let failed = |code| {
        move |error: io::Error| CodexError {
            code,
            source: Box::new(error),
        }
    };
    let stream = UnixStream::connect(endpoint).map_err(|error| {
        let code = if error.kind() == ErrorKind::NotFound {
            CodexCode::EndpointMissing
        } else {
            CodexCode::ConnectionFailed
        };
        failed(code)(error)
    })?;
    stream
        .set_read_timeout(Some(RPC_TIMEOUT))
        .and_then(|()| stream.set_write_timeout(Some(RPC_TIMEOUT)))
        .map_err(failed(CodexCode::ConnectionFailed))?;
    let request = "ws://localhost/"
        .into_client_request()
        .map_err(|error| CodexError {
            code: CodexCode::ProtocolIncompatible,
            source: Box::new(error),
        })?;
    let config = WebSocketConfig::default()
        .max_message_size(Some(max_frame))
        .max_frame_size(Some(max_frame));
    client_with_config(request, stream, Some(config))
        .map(|(socket, _response)| socket)
        .map_err(|error| CodexError {
            code: CodexCode::ProtocolIncompatible,
            source: Box::new(error),
        })
}

/// One batch on its way into a Codex queue, with its attempt record already durable.
struct Submission {
    asked: CodexDeliverer,
    opened: Opened,
    session: SessionId,
    client_id: String,
    marker: PathBuf,
    attempt: CodexAttempt,
    text: String,
}

impl Submission {
    /// Queues the batch and records what is known of it, so that a tick that stopped
    /// waiting finds it in the settlement.
    #[implements("FR-075-AC-3", "FR-075-AC-4", "FR-075-AC-15")]
    fn send(mut self) -> Result<(), Refusal> {
        self.asked.observe_delivery_phase(
            &self.attempt,
            relay_core::delivery_observation::DeliveryPhase::Submitted,
        );
        let queued_id = match queue_add(
            &mut self.opened.socket,
            &self.session,
            &self.client_id,
            &self.text,
            self.attempt.fleet.as_ref().map(|fleet| &fleet.input_sha256),
        ) {
            Ok(queued) => queued,
            Err(refusal) if matches!(refusal.error, DeliverError::NotSent(_)) => {
                if self.attempt.fleet.is_some() {
                    disarm(&self.marker, Some(self.attempt))?;
                    return Err(Refusal::pending_turn());
                }
                Note::unsent().write(&self.marker).map_err(|why| {
                    Refusal::ambiguous(why.to_string(), CodexReason::AttemptRecord)
                })?;
                return Err(refusal);
            }
            Err(refusal) => {
                self.asked.observe_delivery_phase(
                    &self.attempt,
                    relay_core::delivery_observation::DeliveryPhase::Unconfirmed,
                );
                return Err(refusal);
            }
        };
        self.asked.observe_delivery_phase(
            &self.attempt,
            relay_core::delivery_observation::DeliveryPhase::Accepted,
        );
        if let Some(fleet) = &mut self.attempt.fleet {
            if queued_id.parse::<Uuid>().is_err() {
                return Err(Refusal::ambiguous(
                    "Codex Fleet queue item ID is not a native UUID",
                    CodexReason::ResponseMalformed,
                ));
            }
            let observed = crate::now_ms();
            fleet.accepted = Some(FleetAcceptance::new(queued_id, observed, observed));
            replace_attempt(&self.marker, &self.attempt)
                .map_err(|why| Refusal::ambiguous(why, CodexReason::AttemptRecord))?;
            self.asked
                .report(CodexCode::Queued, None, Some(&self.session));
            return Err(Refusal::pending_turn());
        }
        if !self.asked.until_read {
            return Ok(());
        }
        if let Err(error) = Note::queued().write(&self.marker) {
            // History decides instead.
            eprintln!("relay-watcher: cannot note a queued Codex batch: {error}");
        }
        Err(Refusal {
            error: DeliverError::Pending("Codex queued the batch and has not read it yet".into()),
            observed: Some((CodexCode::Queued, None)),
        })
    }
}

/// Records that a Fleet attempt certainly was not queued.
fn disarm(marker: &Path, attempt: Option<CodexAttempt>) -> Result<(), Refusal> {
    let unusable = |why: String| Refusal::ambiguous(why, CodexReason::AttemptRecord);
    let mut attempt =
        attempt.ok_or_else(|| unusable("Codex attempt record is unavailable".into()))?;
    if let Some(fleet) = &mut attempt.fleet {
        fleet.armed = false;
    }
    replace_attempt(marker, &attempt).map_err(unusable)
}

/// Removes one item from a thread's queue. `false` means it had already left:
/// the daemon started it or somebody else removed it.
#[implements("FR-075-AC-12")]
fn queue_delete(
    socket: &mut WebSocket<UnixStream>,
    thread: &str,
    item: &str,
) -> Result<bool, RpcError> {
    let params = QueueDeleteParams {
        thread_id: thread,
        queued_submission_id: item,
    };
    rpc::<_, QueueDeleteResult>(socket, "thread/queue/delete", &params).map(|r| r.deleted)
}

/// Whether a queued item was put there by a relay watcher: it carries the
/// relay's client id shape (UUID version 5; Codex's own clients use others)
/// and nothing but relay-rendered text.
#[implements("FR-075-AC-12")]
fn relay_text(item: &QueuedSubmission) -> Option<&str> {
    let id = Uuid::parse_str(&item.client_user_message_id).ok()?;
    let [input] = item.input.as_slice() else {
        return None;
    };
    let text = input.get("text").and_then(Value::as_str)?;
    (id.get_version_num() == 5
        && input.get("type").and_then(Value::as_str) == Some("text")
        && !relay_core::rendered_messages(text).is_empty())
    .then_some(text)
}

/// When Codex queued an item, from its time-ordered (version 7) id.
#[implements("FR-075-AC-12")]
fn queued_at_ms(item: &str) -> Option<i64> {
    let (seconds, nanos) = Uuid::parse_str(item).ok()?.get_timestamp()?.to_unix();
    i64::try_from(seconds)
        .ok()?
        .checked_mul(1000)?
        .checked_add(i64::from(nanos / 1_000_000))
}

/// Sends the batch to the daemon queue after its attempt record is durable.
#[implements("FR-075-AC-2", "FR-075-AC-4")]
fn queue_add(
    socket: &mut WebSocket<UnixStream>,
    session: &SessionId,
    client_id: &str,
    text: &str,
    fleet_digest: Option<&[u8; 32]>,
) -> Result<String, Refusal> {
    let request = QueueAddParams {
        thread_id: session.as_str(),
        input: [QueueInput::Text {
            text,
            text_elements: [],
        }],
        client_user_message_id: client_id,
    };
    match rpc::<_, QueueAddResult>(socket, "thread/queue/add", &request) {
        Ok(result)
            if result.queued_submission.client_user_message_id == client_id
                && !result.queued_submission.id.is_empty()
                && fleet_digest.is_none_or(|expected| {
                    exact_native_text(&result.queued_submission.input, expected)
                }) =>
        {
            Ok(result.queued_submission.id)
        }
        Ok(_) => Err(Refusal::ambiguous(
            "Codex app-server accepted a queue item with an unexpected client id",
            CodexReason::ClientIdMismatch,
        )),
        Err(RpcError::Rejected(why)) => Err(Refusal::refused(why, CodexReason::RequestRefused)),
        Err(error @ RpcError::Uncertain { .. }) => {
            Err(Refusal::ambiguous(error.to_string(), error.reason()))
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CodexAttempt {
    lead: String,
    batch: u64,
    session: String,
    client_message_id: String,
    /// Exact M19 claims selected at final preparation, retained through P9 reconciliation.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    route_claims: Vec<relay_core::delivery::DeliveryClaim>,
    /// Expired attempt retained only to record an exact late proof; it never holds a lane.
    #[serde(default)]
    late_only: bool,
    /// Original attempt timestamp, preserved when the proof-only tombstone is rewritten.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    started_at_ms: Option<i64>,
    /// The home whose queue holds the batch; a record without it is of the shared daemon's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    home: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fleet: Option<FleetAttempt>,
    /// The batch is an order put into a running turn, not into the queue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    order: Option<OrderAttempt>,
}

impl CodexAttempt {
    /// The home that held the batch does not exist any more, and nobody can read it there.
    fn home_is_gone(&self) -> bool {
        let gone = |home: &PathBuf| matches!(home.try_exists(), Ok(false));
        self.home.as_ref().is_some_and(gone)
    }

    fn new(
        target: &BatchTarget<'_>,
        session: &SessionId,
        client_id: &str,
        home: &Path,
        fleet: bool,
    ) -> Self {
        Self {
            lead: target.lead.to_owned(),
            batch: target.batch.get(),
            session: session.as_str().to_owned(),
            client_message_id: client_id.to_owned(),
            route_claims: Vec::new(),
            late_only: false,
            started_at_ms: Some(crate::now_ms()),
            home: Some(home.to_owned()),
            fleet: fleet.then(FleetAttempt::new),
            order: None,
        }
    }

    /// The queue acceptance Redis has not recorded yet.
    fn fleet_acceptance(&self) -> Option<Settlement> {
        let accepted = self.fleet.as_ref()?.accepted.as_ref()?;
        if accepted.published {
            return None;
        }
        let evidence = CodexQueueAcceptance {
            session: self.session.parse().ok()?,
            queued_submission: accepted.queued_id.parse().ok()?,
            client_message: self.client_message_id.parse().ok()?,
            first_observed_at_ms: accepted.observed_ms,
        };
        Some(self.settlement(
            SettleAction::RecordFleetAcceptance(evidence),
            "Fleet native queue acceptance observed",
        ))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FleetAttempt {
    started_at_ms: i64,
    accepted: Option<FleetAcceptance>,
    claims: Vec<relay_core::delivery::DeliveryClaim>,
    input_sha256: [u8; 32],
    armed: bool,
    /// Since when the item is in neither queue nor history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    absent_since_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    outcome: Option<FleetOutcome>,
    /// Positive removal observation; it supplies no take-back proof until readback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    takeback_removed_at_ms: Option<i64>,
}

impl FleetAttempt {
    fn new() -> Self {
        Self {
            started_at_ms: crate::now_ms(),
            accepted: None,
            claims: Vec::new(),
            input_sha256: [0; 32],
            armed: false,
            absent_since_ms: None,
            outcome: None,
            takeback_removed_at_ms: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FleetAcceptance {
    queued_id: String,
    at_ms: i64,
    observed_ms: i64,
    published: bool,
}

impl FleetAcceptance {
    fn new(queued_id: String, at_ms: i64, observed_ms: i64) -> Self {
        Self {
            queued_id,
            at_ms,
            observed_ms,
            published: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum FleetOutcome {
    /// The exact native turn that holds the assignment.
    Consumed(CodexTurn),
    /// The item left the queue and no turn holds it.
    Unread,
    /// Exact positive removal and authoritative no-late-application readback.
    TakenBack(relay_core::receipts::CodexQueueTakeBack),
}

fn read_attempt(
    path: &std::path::Path,
    target: &BatchTarget<'_>,
    session: &SessionId,
    client_id: &str,
) -> Result<bool, String> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(format!("cannot inspect Codex attempt record: {error}")),
    };
    if !metadata.file_type().is_file()
        || metadata.uid() != nix::unistd::geteuid().as_raw()
        || metadata.permissions().mode() & 0o077 != 0
        || metadata.len() > MAX_ATTEMPT_RECORD_BYTES
    {
        return Err("Codex attempt record is not a private file owned by this user".into());
    }
    let bytes =
        fs::read(path).map_err(|error| format!("cannot read Codex attempt record: {error}"))?;
    let attempt: CodexAttempt = serde_json::from_slice(&bytes)
        .map_err(|error| format!("Codex attempt record is malformed: {error}"))?;
    if attempt.lead != target.lead
        || attempt.batch != target.batch.get()
        || attempt.session != session.as_str()
        || attempt.client_message_id != client_id
    {
        return Err("Codex attempt record does not match this verified batch".into());
    }
    Ok(true)
}

/// When an ordinary attempt record was written. Fleet attempts carry their own
/// start timestamp because their record is updated with provider acceptance.
fn recorded_ms(path: &Path) -> Option<i64> {
    let modified = fs::symlink_metadata(path).ok()?.modified().ok()?;
    i64::try_from(modified.duration_since(UNIX_EPOCH).ok()?.as_millis()).ok()
}

#[implements("FR-075-AC-3")]
fn write_attempt(path: &std::path::Path, attempt: &CodexAttempt) -> Result<(), String> {
    let dir = path
        .parent()
        .ok_or_else(|| "Codex attempt record has no parent directory".to_owned())?;
    if fs::symlink_metadata(dir).is_err() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(|error| format!("cannot create private Codex state directory: {error}"))?;
    }
    let metadata = fs::symlink_metadata(dir)
        .map_err(|error| format!("cannot inspect Codex state directory: {error}"))?;
    if !metadata.is_dir()
        || metadata.uid() != nix::unistd::geteuid().as_raw()
        || metadata.permissions().mode() & 0o077 != 0
    {
        return Err("Codex state directory is not private and owned by this user".into());
    }
    let bytes = serde_json::to_vec(attempt)
        .map_err(|error| format!("cannot encode Codex attempt record: {error}"))?;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|error| format!("cannot create Codex attempt record: {error}"))?;
    file.write_all(&bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::File::open(dir)?.sync_all())
        .map_err(|error| format!("cannot persist Codex attempt record: {error}"))
}

fn replace_attempt(path: &Path, attempt: &CodexAttempt) -> Result<(), String> {
    let persist = || -> io::Result<()> {
        let dir = path
            .parent()
            .ok_or_else(|| io::Error::other("attempt has no parent"))?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(&mut tmp, attempt)?;
        tmp.as_file().sync_all()?;
        tmp.persist(path).map_err(|error| error.error)?;
        fs::File::open(dir)?.sync_all()
    };
    persist().map_err(|error| format!("cannot persist Codex queue acceptance: {error}"))
}

fn remove_attempt(path: &std::path::Path) -> Result<(), String> {
    // Without its record a note means nothing; a later note replaces it.
    let _ = fs::remove_file(Note::path(path));
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("cannot remove Codex attempt record: {error}")),
    }
}

#[implements("FR-075-AC-7")]
fn initialize(socket: &mut WebSocket<UnixStream>, home: Option<&Path>) -> Result<(), RpcError> {
    let params = InitializeParams {
        client_info: ClientInfo {
            name: "ix_relay",
            title: "ix-relay",
            version: env!("CARGO_PKG_VERSION"),
        },
        capabilities: ClientCapabilities {
            experimental_api: true,
        },
    };
    let result = rpc::<_, InitializeResult>(socket, "initialize", &params)?;
    if home.is_some_and(|expected| result._codex_home != expected) {
        return Err(RpcError::Rejected(
            "Codex app server opened a different queue home".into(),
        ));
    }
    socket
        .send(Message::Text(
            serde_json::json!({"method":"initialized"})
                .to_string()
                .into(),
        ))
        .map_err(|error| RpcError::Uncertain {
            reason: CodexReason::NoResponse,
            why: format!("Codex app-server initialize notification failed: {error}"),
        })
}

/// Reads the whole queue for the item with `client_id`, unless `deadline` passes first.
#[implements("FR-075-AC-3")]
fn find_queued(
    socket: &mut WebSocket<UnixStream>,
    session: &SessionId,
    client_id: &str,
    deadline: Instant,
) -> Result<Scan, RpcError> {
    let mut cursor: Option<String> = None;
    loop {
        let params = ThreadParams {
            thread_id: session.as_str(),
            limit: PAGE_LIMIT,
            items_view: None,
            cursor: cursor.as_deref(),
        };
        let page: RowsResult<QueuedSubmission> = rpc(socket, "thread/queue/list", &params)?;
        if let Some(entry) = page
            .data
            .into_iter()
            .find(|entry| entry.client_user_message_id == client_id)
        {
            return Ok(Scan::Found(entry));
        }
        match page.next_cursor {
            None => return Ok(Scan::Absent),
            Some(next) if Instant::now() < deadline => cursor = Some(next),
            Some(_) => return Ok(Scan::Cut),
        }
    }
}

/// Searches history newest first for the turn with an item that `is_it` accepts;
/// `queue_read` says whether the whole queue was read without it. It asks for the short
/// form of the turns, which keeps the input that started each turn: the full form of a few
/// turns can exceed [`MAX_FRAME_BYTES`].
///
/// History ends at its last page or at the first turn that completed before
/// the attempt was recorded: Codex runs one turn at a time per thread and lists
/// turns newest first, so every turn after that one completed earlier still,
/// and no turn that completed before the attempt can hold it. A turn without a
/// completion time gives no bound, so the search goes on to the end of history.
///
/// Requests start only while `deadline` has not passed, except the first
/// history page, which is always read so that a resumed search moves on.
#[implements("FR-075-AC-3")]
fn search_history(
    socket: &mut WebSocket<UnixStream>,
    session: &SessionId,
    recorded_ms: Option<i64>,
    resume: Option<String>,
    queue_read: bool,
    deadline: Instant,
    is_it: &dyn Fn(&Value) -> bool,
) -> Result<Search, RpcError> {
    let exhausted = |queue_read: bool| {
        if queue_read {
            Search::Absent
        } else {
            Search::Unfinished(None)
        }
    };
    let mut cursor = resume;
    loop {
        let params = ThreadParams {
            thread_id: session.as_str(),
            limit: PAGE_LIMIT,
            items_view: Some("summary"),
            cursor: cursor.as_deref(),
        };
        let page: RowsResult<TurnRow> = rpc(socket, "thread/turns/list", &params)?;
        for turn in page.data {
            if recorded_ms.is_some_and(|recorded| completed_before(&turn, recorded)) {
                return Ok(exhausted(queue_read));
            }
            if turn.items.iter().any(is_it) {
                return Ok(Search::Found(turn.id));
            }
        }
        cursor = page.next_cursor;
        if cursor.is_none() {
            return Ok(exhausted(queue_read));
        }
        if Instant::now() >= deadline {
            return Ok(Search::Unfinished(cursor));
        }
    }
}

fn native_user_message(item: &Value, client_id: &str, digest: &[u8; 32]) -> bool {
    item.get("type").and_then(Value::as_str) == Some("userMessage")
        && item.get("clientId").and_then(Value::as_str) == Some(client_id)
        && item
            .get("id")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.is_empty())
        && item
            .get("content")
            .and_then(Value::as_array)
            .is_some_and(|content| exact_native_text(content, digest))
}

fn exact_native_text(content: &[Value], digest: &[u8; 32]) -> bool {
    let [input] = content else {
        return false;
    };
    input.get("type").and_then(Value::as_str) == Some("text")
        && input
            .get("text_elements")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
        && input
            .get("text")
            .and_then(Value::as_str)
            .is_some_and(|text| <[u8; 32]>::from(Sha256::digest(text.as_bytes())) == *digest)
}

/// Whether `turn` completed before `recorded_ms`, allowing for the one-second
/// resolution of Codex timestamps and [`CLOCK_TOLERANCE_MS`].
#[implements("FR-075-AC-3")]
fn completed_before(turn: &TurnRow, recorded_ms: i64) -> bool {
    turn.completed_at.is_some_and(|seconds| {
        seconds
            .saturating_add(1)
            .saturating_mul(1000)
            .saturating_add(CLOCK_TOLERANCE_MS)
            <= recorded_ms
    })
}

#[implements("FR-075-AC-3")]
fn has_client_message_id(value: &Value, client_id: &str) -> bool {
    let queued = value.get("id").is_some_and(Value::is_string)
        && value.get("input").is_some_and(Value::is_array)
        && value.get("clientUserMessageId").and_then(Value::as_str) == Some(client_id);
    let consumed = value.get("type").and_then(Value::as_str) == Some("userMessage")
        && value.get("clientId").and_then(Value::as_str) == Some(client_id);
    queued
        || consumed
        || value
            .get("queuedSubmission")
            .is_some_and(|entry| has_client_message_id(entry, client_id))
        || value
            .get("items")
            .and_then(Value::as_array)
            .is_some_and(|items| {
                items
                    .iter()
                    .any(|item| has_client_message_id(item, client_id))
            })
}

#[implements("FR-075-AC-7")]
fn rpc<P: Serialize, T: for<'de> Deserialize<'de>>(
    socket: &mut WebSocket<UnixStream>,
    method: &str,
    params: &P,
) -> Result<T, RpcError> {
    let no_response = |why: String| RpcError::Uncertain {
        reason: CodexReason::NoResponse,
        why,
    };
    let malformed = |why: String| RpcError::Uncertain {
        reason: CodexReason::ResponseMalformed,
        why,
    };
    let body = serde_json::to_string(&RpcRequest {
        id: 1,
        method,
        params,
    })
    .map_err(|error| RpcError::Rejected(format!("cannot encode app-server request: {error}")))?;
    socket
        .send(Message::Text(body.into()))
        .map_err(|error| no_response(format!("cannot write app-server request: {error}")))?;
    let deadline = Instant::now() + RPC_TIMEOUT;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(no_response("RPC deadline expired".into()));
        }
        socket
            .get_mut()
            .set_read_timeout(Some(remaining))
            .map_err(|error| no_response(error.to_string()))?;
        let message = socket.read().map_err(|error| {
            no_response(format!("app-server response was interrupted: {error}"))
        })?;
        match message {
            Message::Text(text) => {
                let value: Value = serde_json::from_str(text.as_str()).map_err(|error| {
                    malformed(format!("app-server returned malformed JSON: {error}"))
                })?;
                if value.get("id").and_then(Value::as_u64) != Some(1) {
                    continue;
                }
                let response: RpcResponse<T> = serde_json::from_value(value).map_err(|error| {
                    malformed(format!("app-server response shape changed: {error}"))
                })?;
                if let Some(error) = response.error {
                    return Err(RpcError::Rejected(error.message));
                }
                return response
                    .result
                    .ok_or_else(|| malformed("app-server omitted result".into()));
            }
            Message::Ping(data) => socket
                .send(Message::Pong(data))
                .map_err(|error| no_response(error.to_string()))?,
            Message::Close(_) => {
                return Err(no_response("app-server closed the WebSocket".into()));
            }
            Message::Binary(_) | Message::Pong(_) | Message::Frame(_) => {}
        }
    }
}

#[derive(Debug, thiserror::Error)]
enum RpcError {
    /// The daemon answered with an error, or the request could not be encoded:
    /// nothing was accepted.
    #[error("app-server rejected request: {0}")]
    Rejected(String),
    /// The request may have been acted on.
    #[error("app-server acceptance unknown: {why}")]
    Uncertain { reason: CodexReason, why: String },
}

impl RpcError {
    fn reason(&self) -> CodexReason {
        match self {
            Self::Rejected(_) => CodexReason::RequestRefused,
            Self::Uncertain { reason, .. } => *reason,
        }
    }
}

fn scoped_client_message_id(namespace: &Uuid, lead: &str, batch: BatchId) -> String {
    Uuid::new_v5(namespace, format!("{lead}:{}", batch.get()).as_bytes()).to_string()
}

#[cfg(test)]
mod tests {
    use std::{os::unix::net::UnixListener, thread};

    use ix_trace_rs::trace;

    use super::{wire::RpcFailure, *};
    use crate::deliver::Deliverer;

    fn client_message_id(lead: &str, batch: BatchId) -> String {
        scoped_client_message_id(&CLIENT_NAMESPACE, lead, batch)
    }

    #[test]
    #[cfg(target_os = "linux")]
    #[trace("FR-078-AC-6")]
    fn scoped_wake_batch_does_not_share_the_normal_codex_client_id() {
        let batch = BatchId::new(1);
        let factory = |prefix| CodexDeliverer::scoped(PathBuf::from("/fixture"), prefix);
        let first = factory("relay:codex-build-wake:AIDLC:");
        let replay = factory("relay:codex-build-wake:AIDLC:");
        let other = factory("relay:codex-build-wake:SWM:");
        let scoped_id = first.client_message_id("lead", batch);
        assert_ne!(scoped_id, client_message_id("lead", batch));
        assert_ne!(scoped_id, other.client_message_id("lead", batch));
        assert_eq!(scoped_id, replay.client_message_id("lead", batch));
    }

    fn request(socket: &mut WebSocket<UnixStream>) -> Value {
        loop {
            let message = socket.read().unwrap();
            let Message::Text(text) = message else {
                continue;
            };
            let value: Value = serde_json::from_str(text.as_str()).unwrap();
            if value.get("method").and_then(Value::as_str).is_some() {
                return value;
            }
        }
    }

    fn respond(socket: &mut WebSocket<UnixStream>, id: u64, result: Value) {
        socket
            .send(Message::Text(
                serde_json::json!({"id": id, "result": result})
                    .to_string()
                    .into(),
            ))
            .unwrap();
    }

    #[test]
    #[trace("FR-075-AC-10")]
    fn a_role_socket_readiness_timeout_is_reported_as_unsent() {
        let refusal = Refusal::role_socket_start(io::Error::new(
            ErrorKind::TimedOut,
            "role app server did not publish its queue",
        ));

        assert!(matches!(refusal.error, DeliverError::NotSent(_)));
        assert_eq!(
            refusal.observed,
            Some((CodexCode::EndpointMissing, Some(CodexReason::NoResponse)))
        );
    }

    #[test]
    #[trace("FR-075-AC-3")]
    /// Tracing: TC-075-03
    /// ACs: FR-075-AC-3
    fn a_relay_batch_always_maps_to_one_codex_client_id() {
        let first = client_message_id("lead-a", BatchId::new(42));
        assert_eq!(first, client_message_id("lead-a", BatchId::new(42)));
        assert_ne!(first, client_message_id("lead-b", BatchId::new(42)));
        assert_ne!(first, client_message_id("lead-a", BatchId::new(43)));
        assert!(Uuid::parse_str(&first).is_ok());
    }

    #[test]
    #[trace("FR-075-AC-3")]
    /// Tracing: TC-075-03
    /// ACs: FR-075-AC-3
    fn reconciliation_finds_ids_in_queue_and_turn_item_shapes() {
        let value = serde_json::json!({
            "queuedSubmission": {"id":"q1", "input":[], "clientUserMessageId":"id-1"},
            "items": [{"type":"userMessage", "clientId":"id-2"}]
        });
        assert!(has_client_message_id(&value, "id-1"));
        assert!(has_client_message_id(&value, "id-2"));
        assert!(!has_client_message_id(&value, "id-3"));
        assert!(!has_client_message_id(
            &serde_json::json!({"type":"toolCall", "output":{"clientId":"id-2"}}),
            "id-2"
        ));
    }

    #[test]
    #[trace("FR-075-AC-2")]
    /// Tracing: TC-075-02
    /// ACs: FR-075-AC-2
    fn socket_path_uses_codex_home() {
        let deliverer = CodexDeliverer::at_home(PathBuf::from("/tmp/codex-home"));
        assert_eq!(
            deliverer.socket_path,
            PathBuf::from("/tmp/codex-home/app-server-control/app-server-control.sock")
        );
    }

    #[test]
    #[trace("FR-075-AC-2")]
    /// Tracing: TC-075-02
    /// ACs: FR-075-AC-2, FR-075-AC-5
    fn daemon_delivery_uses_queue_add_without_touching_terminal_input() {
        let directory = tempfile::tempdir().unwrap();
        let control_dir = directory.path().join("app-server-control");
        std::fs::create_dir(&control_dir).unwrap();
        let socket_path = control_dir.join("app-server-control.sock");
        let listener = UnixListener::bind(&socket_path).unwrap();
        let session: SessionId = "11111111-2222-4333-8444-555555555555".parse().unwrap();
        let target = BatchTarget {
            lead: "lead-a",
            kind: "codex",
            batch: BatchId::new(91),
            session: Some(&session),
            senders: "sender-a",
        };
        let body = "first line\nsecond line";
        let expected_client_id = client_message_id(target.lead, target.batch);
        let server_session = session.clone();
        let server_client_id = expected_client_id.clone();

        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();

            let initialize = request(&mut socket);
            assert_eq!(initialize["method"], "initialize");
            assert_eq!(
                initialize["params"]["capabilities"]["experimentalApi"],
                true
            );
            respond(
                &mut socket,
                1,
                serde_json::json!({"userAgent":"codex-test", "codexHome":"/test", "platformFamily":"unix", "platformOs":"macos"}),
            );

            let initialized = request(&mut socket);
            assert_eq!(initialized["method"], "initialized");

            let add = request(&mut socket);
            assert_eq!(add["method"], "thread/queue/add");
            assert_eq!(add["params"]["threadId"], server_session.as_str());
            assert_eq!(add["params"]["clientUserMessageId"], server_client_id);
            assert_eq!(add["params"]["input"][0]["type"], "text");
            assert_eq!(add["params"]["input"][0]["text"], body);
            respond(
                &mut socket,
                1,
                serde_json::json!({
                    "queuedSubmission": {
                        "id":"queue-1",
                        "input":[{"type":"text", "text":body, "text_elements":[]}],
                        "clientUserMessageId":server_client_id,
                        "responsesapiClientMetadata":null
                    }
                }),
            );
        });

        let delivery = CodexDeliverer::at_home(directory.path().to_owned());
        let marker = delivery.attempt_path(target.lead, target.batch);
        let routed = crate::socket::Routed::herdr_only(crate::herdr::RealHerdr::default())
            .with_codex(Some(delivery));
        let result = routed.post_codex(&target, body);
        assert!(
            matches!(result, Err(DeliverError::Pending(_))),
            "{result:?}"
        );
        assert!(read_attempt(&marker, &target, &session, &expected_client_id).unwrap());
        routed.acknowledged(&target, false);
        assert!(
            marker.exists(),
            "Redis acknowledgement failure must retain the durable attempt"
        );
        routed.acknowledged(&target, true);
        assert!(!marker.exists());
        assert!(!routed.holds(target.lead, target.session));
        server.join().unwrap();
    }

    #[test]
    #[trace("FR-075-AC-3", "FR-075-AC-4")]
    /// Tracing: TC-075-03
    /// ACs: FR-075-AC-3, FR-075-AC-4
    fn a_restarted_watcher_keeps_an_unresolved_attempt_in_flight() {
        let directory = tempfile::tempdir().unwrap();
        let control_dir = directory.path().join("app-server-control");
        std::fs::create_dir(&control_dir).unwrap();
        let socket_path = control_dir.join("app-server-control.sock");
        let listener = UnixListener::bind(&socket_path).unwrap();
        let session: SessionId = "11111111-2222-4333-8444-555555555555".parse().unwrap();
        let target = BatchTarget {
            lead: "lead-a",
            kind: "codex",
            batch: BatchId::new(92),
            session: Some(&session),
            senders: "sender-a",
        };
        let client_id = client_message_id(target.lead, target.batch);
        let delivery = CodexDeliverer::at_home(directory.path().to_owned());
        let marker = delivery.attempt_path(target.lead, target.batch);
        write_attempt(
            &marker,
            &CodexAttempt::new(&target, &session, &client_id, delivery.home(), false),
        )
        .unwrap();
        let server_session = session.clone();

        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            let _ = request(&mut socket);
            respond(
                &mut socket,
                1,
                serde_json::json!({"userAgent":"codex-test", "codexHome":"/test", "platformFamily":"unix", "platformOs":"macos"}),
            );
            let _ = request(&mut socket);
            let queue = request(&mut socket);
            assert_eq!(queue["method"], "thread/queue/list");
            respond(
                &mut socket,
                1,
                serde_json::json!({"data":[],"nextCursor":null}),
            );
            let history = request(&mut socket);
            assert_eq!(history["method"], "thread/turns/list");
            assert_eq!(history["params"]["threadId"], server_session.as_str());
            respond(
                &mut socket,
                1,
                serde_json::json!({"data":[],"nextCursor":null}),
            );
        });

        let routed = crate::socket::Routed::herdr_only(crate::herdr::RealHerdr::default())
            .with_codex(Some(delivery));
        assert!(routed.holds(target.lead, target.session));
        assert!(matches!(
            routed.post_codex(&target, "message"),
            Err(DeliverError::Ambiguous(_))
        ));
        assert!(routed.holds(target.lead, target.session));
        assert!(
            marker.exists(),
            "unresolved send record must remain durable"
        );
        server.join().unwrap();
        let settlements = routed.settle();
        assert!(matches!(
            settlements.as_slice(),
            [Settlement {
                action: SettleAction::Renew(_),
                ..
            }]
        ));
    }
    #[test]
    #[trace("FR-075-AC-7")]
    fn initialization_matches_the_installed_codex_schema() {
        let response = include_str!("../tests/fixtures/codex-0.174-initialize.json");
        let parsed: InitializeResult = serde_json::from_str(response).unwrap();
        assert!(parsed._codex_home.is_absolute());
        assert_eq!(parsed._platform_family, "unix");
        let mut value: Value = serde_json::from_str(response).unwrap();
        value["platformOs"] = Value::Bool(false);
        assert!(serde_json::from_value::<InitializeResult>(value.clone()).is_err());
        value["platformOs"] = Value::String("macos".into());
        value["unexpected"] = Value::Null;
        assert!(serde_json::from_value::<InitializeResult>(value.clone()).is_ok());
        value.as_object_mut().unwrap().remove("codexHome");
        assert!(serde_json::from_value::<InitializeResult>(value).is_err());
    }
    /// Real queue submission to an explicitly selected disposable receiving session.
    #[test]
    #[ignore = "live acceptance: set RELAY_CODEX_TEST_SESSION to an owned disposable session"]
    #[trace("FR-075-AC-2", "FR-075-AC-7", "FR-075-AC-8")]
    fn installed_daemon_delivers_to_disposable_session() {
        let session: SessionId = std::env::var("RELAY_CODEX_TEST_SESSION")
            .unwrap()
            .parse()
            .unwrap();
        let delivery = CodexDeliverer::from_env().unwrap();
        let batch = BatchId::new(u64::try_from(crate::now_ms()).unwrap());
        let target = BatchTarget {
            lead: "relay-101-live-acceptance",
            kind: "codex",
            session: Some(&session),
            batch,
            senders: "acceptance",
        };
        let message = std::env::var("RELAY_CODEX_TEST_MESSAGE").unwrap_or_else(|_| "Relay acceptance test: reply exactly RELAY101-NATIVE-RECEIVED. Do not use tools or change files.".into());
        delivery.deliver(&target, &message).unwrap();
        delivery.acknowledged(&target, true);
        println!(
            "native queue accepted for original session {session}; client_id={}",
            client_message_id(target.lead, batch)
        );
    }
    #[test]
    #[trace("FR-075-AC-4", "FR-075-AC-6")]
    fn missing_and_dangling_endpoints_are_reported_without_submission() {
        for dangling in [false, true] {
            let directory = tempfile::tempdir().unwrap();
            let delivery = CodexDeliverer::at_home(directory.path().to_owned());
            if dangling {
                fs::create_dir_all(delivery.socket_path.parent().unwrap()).unwrap();
                std::os::unix::fs::symlink(directory.path().join("missing"), &delivery.socket_path)
                    .unwrap();
            }
            let session = "11111111-2222-4333-8444-555555555555".parse().unwrap();
            let target = BatchTarget {
                lead: "lead",
                kind: "codex",
                session: Some(&session),
                batch: BatchId::new(1),
                senders: "sender",
            };
            assert!(matches!(
                delivery.deliver(&target, "keep queued"),
                Err(DeliverError::NotSent(_))
            ));
            assert!(delivery.pending_attempts().is_empty());
            let path = relay_core::socket_status::path_for(
                &delivery.state_dir.join("codex-status"),
                std::process::id(),
            );
            let status = relay_core::socket_status::SocketStatus::read(&path)
                .unwrap()
                .codex
                .unwrap();
            assert_eq!(status.code, CodexCode::EndpointMissing);
            assert_eq!(status.session.as_deref(), Some(session.as_str()));
        }
    }
    #[test]
    #[trace("FR-075-AC-3", "FR-075-AC-6")]
    fn restart_reconciles_consumed_input_without_resending_and_clears_unknown_health() {
        let dir = tempfile::tempdir().unwrap();
        let original = CodexDeliverer::at_home(dir.path().to_owned());
        fs::create_dir_all(original.socket_path.parent().unwrap()).unwrap();
        let listener = UnixListener::bind(&original.socket_path).unwrap();
        let session = "11111111-2222-4333-8444-555555555555".parse().unwrap();
        let target = BatchTarget {
            lead: "lead",
            kind: "codex",
            session: Some(&session),
            batch: BatchId::new(1),
            senders: "sender",
        };
        let client_id = client_message_id(target.lead, target.batch);
        let marker = original.attempt_path(target.lead, target.batch);
        write_attempt(
            &marker,
            &CodexAttempt::new(&target, &session, &client_id, original.home(), false),
        )
        .unwrap();
        drop(original);
        let restarted = CodexDeliverer::at_home(dir.path().to_owned());
        restarted.report(
            CodexCode::AcceptanceUnknown,
            Some(CodexReason::NoResponse),
            Some(&session),
        );
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            assert_eq!(request(&mut socket)["method"], "initialize");
            respond(
                &mut socket,
                1,
                serde_json::from_str(include_str!(
                    "../tests/fixtures/codex-0.174-initialize.json"
                ))
                .unwrap(),
            );
            assert_eq!(request(&mut socket)["method"], "initialized");
            assert_eq!(request(&mut socket)["method"], "thread/queue/list");
            respond(
                &mut socket,
                1,
                serde_json::json!({"data":[],"nextCursor":null}),
            );
            assert_eq!(request(&mut socket)["method"], "thread/turns/list");
            respond(
                &mut socket,
                1,
                serde_json::json!({"data":[{"items":[{"type":"userMessage","clientId":client_id}]}],"nextCursor":null,"backwardsCursor":null}),
            );
        });
        let settlements = restarted.settle();
        assert_eq!(settlements.len(), 1);
        assert!(matches!(settlements[0].action, SettleAction::AckQueued));
        assert!(
            marker.exists(),
            "acceptance must retain the record until Redis acknowledges it"
        );
        restarted.applied(&settlements[0], &Ok(1));
        assert!(!marker.exists());
        assert_eq!(
            restarted
                .observations
                .lock()
                .unwrap()
                .get(session.as_str())
                .map(|observed| observed.code),
            Some(CodexCode::Queued)
        );
        server.join().unwrap();
    }

    const QUEUE_0178: &str = include_str!("../tests/fixtures/codex-0.178-queue-list.json");
    const FIXTURE_QUEUE_ID: &str = "99999999-2222-4333-8444-555555555555";
    const TURNS_0178: [&str; 3] = [
        include_str!("../tests/fixtures/codex-0.178-turns-page-1.json"),
        include_str!("../tests/fixtures/codex-0.178-turns-page-2.json"),
        include_str!("../tests/fixtures/codex-0.178-turns-page-3.json"),
    ];
    /// Before every fixture turn completed.
    const BEFORE_FIXTURE_TURNS: u64 = 1_796_900_000;
    /// More than the clock tolerance after every fixture turn completed.
    const AFTER_FIXTURE_TURNS: u64 = 1_797_100_000;

    /// A Codex daemon that answers from the 0.178 replay fixtures over
    /// `connections` connections and returns every request it was sent.
    fn replay_daemon(
        listener: UnixListener,
        connections: usize,
        client_id: String,
        pages: Vec<String>,
    ) -> thread::JoinHandle<Vec<Value>> {
        replay_daemon_with_queue(
            listener,
            connections,
            client_id,
            pages,
            serde_json::from_str(QUEUE_0178).unwrap(),
        )
    }

    fn replay_daemon_with_queue(
        listener: UnixListener,
        connections: usize,
        client_id: String,
        pages: Vec<String>,
        queue: Value,
    ) -> thread::JoinHandle<Vec<Value>> {
        thread::spawn(move || {
            let mut log = Vec::new();
            for _ in 0..connections {
                let (stream, _) = listener.accept().unwrap();
                let mut socket = tungstenite::accept(stream).unwrap();
                loop {
                    let Ok(Message::Text(text)) = socket.read() else {
                        break;
                    };
                    let value: Value = serde_json::from_str(text.as_str()).unwrap();
                    let result = match value["method"].as_str().unwrap() {
                        "initialize" => serde_json::from_str(include_str!(
                            "../tests/fixtures/codex-0.174-initialize.json"
                        ))
                        .unwrap(),
                        "thread/queue/list" => queue.clone(),
                        "thread/turns/list" => {
                            let page = match value["params"]["cursor"].as_str() {
                                None => 0,
                                Some("page-2") => 1,
                                Some("page-3") => 2,
                                Some(other) => panic!("unexpected cursor {other}"),
                            };
                            serde_json::from_str(
                                &pages[page].replace("RELAY_CLIENT_ID", &client_id),
                            )
                            .unwrap()
                        }
                        "thread/queue/add" => serde_json::json!({
                            "queuedSubmission": {
                                "id": FIXTURE_QUEUE_ID,
                                "input": value["params"]["input"].clone(),
                                "clientUserMessageId": value["params"]["clientUserMessageId"].clone(),
                                "responsesapiClientMetadata": null,
                                "addedByLaterRelease": true
                            },
                            "itemsRevision": 8
                        }),
                        _ => Value::Null,
                    };
                    let answers = !result.is_null();
                    log.push(value);
                    if answers {
                        respond(&mut socket, 1, result);
                    }
                }
            }
            log
        })
    }

    fn replay_target(session: &SessionId) -> BatchTarget<'_> {
        BatchTarget {
            lead: "lead-replay",
            kind: "codex",
            batch: BatchId::new(933),
            session: Some(session),
            senders: "sender",
        }
    }

    #[test]
    #[trace("FR-075-AC-11")]
    fn fleet_queue_acceptance_waits_for_exact_native_turn_across_restart() {
        let directory = tempfile::tempdir().unwrap();
        let delivery = CodexDeliverer::at_home(directory.path().to_owned());
        fs::create_dir_all(delivery.socket_path.parent().unwrap()).unwrap();
        let listener = UnixListener::bind(&delivery.socket_path).unwrap();
        let session: SessionId = "11111111-2222-4333-8444-555555555555".parse().unwrap();
        let replacement: SessionId = "22222222-2222-4333-8444-555555555555".parse().unwrap();
        let turn = "22222222-2222-4333-8444-666666666666";
        let target = replay_target(&session);
        let client_id = delivery.client_message_id(target.lead, target.batch);
        let claim = relay_core::delivery::DeliveryClaim {
            original_id: "original".into(),
            attempt_id: "claimed".into(),
        };
        let text = "Fleet assignment";
        let pages = vec![
            serde_json::json!({"data": [{
                "id": "22222222-2222-4333-8444-666666666667",
                "items": [{"type":"userMessage", "id":"item-edited", "clientId":"RELAY_CLIENT_ID",
                    "content":[{"type":"text","text":"Fleet assignment edited","text_elements":[]}]}]
            },{
                "id": turn,
                "items": [
                    {"type":"toolCall", "id":"item-0", "clientId":"RELAY_CLIENT_ID"},
                    {"type":"userMessage", "id":"item-1", "clientId":"RELAY_CLIENT_ID",
                        "content":[{"type":"text","text":text,"text_elements":[]}]}
                ]
            }]})
            .to_string(),
        ];
        let daemon = replay_daemon(listener, 2, client_id.clone(), pages);
        let marker = delivery.attempt_path(target.lead, target.batch);
        assert!(matches!(
            delivery.deliver_with_fleet_reservation(
                &target,
                None,
                &mut || Ok(Some(crate::deliver::PreparedDelivery {
                    text: text.into(),
                    fleet_claims: Some(vec![claim.clone()]),
                    route_claims: Vec::new(),
                })),
                &mut |claims, _submission| {
                    assert_eq!(claims, std::slice::from_ref(&claim));
                    assert!(
                        !delivery
                            .read_pending_attempt(&marker)
                            .unwrap()
                            .fleet
                            .unwrap()
                            .armed
                    );
                    Ok(())
                }
            ),
            Err(DeliverError::Pending(_))
        ));
        let saved = delivery.read_pending_attempt(&marker).unwrap();
        assert_eq!(
            saved.fleet.unwrap().accepted.unwrap().queued_id,
            FIXTURE_QUEUE_ID
        );
        drop(delivery);

        let restarted = CodexDeliverer::at_home(directory.path().to_owned());
        let mut rebound = target;
        rebound.session = Some(&replacement);
        assert!(matches!(
            restarted.deliver(&rebound, "same batch"),
            Err(DeliverError::Ambiguous(_))
        ));
        assert!(matches!(
            restarted.deliver(&target, "same batch"),
            Err(DeliverError::Pending(_))
        ));
        let acceptance = restarted.settle().remove(0);
        let SettleAction::RecordFleetAcceptance(evidence) = acceptance.action else {
            panic!("unpublished queue acceptance")
        };
        assert_eq!(evidence.queued_submission.to_string(), FIXTURE_QUEUE_ID);
        restarted.applied(&acceptance, &Ok(1));
        let settlements = restarted.settle();
        let settlement = &settlements[0];
        let SettleAction::AckCodexTurn(native) = settlement.action else {
            panic!("missing native consumption")
        };
        assert_eq!(native.session.to_string(), session.as_str());
        assert_eq!(native.turn.to_string(), turn);
        assert_eq!(native.client_message.to_string(), client_id);
        assert!(native.first_observed_at_ms > 0);
        restarted.applied(settlement, &Ok(0));
        assert!(
            marker.exists(),
            "a missing Redis claim must not permit a second native add"
        );
        assert_eq!(
            restarted.settle()[0].action,
            settlement.action,
            "retry must replay the persisted result without another provider read"
        );
        restarted.applied(settlement, &Ok(1));
        assert!(!marker.exists());
        let calls = daemon.join().unwrap();
        assert_eq!(
            methods(&calls)
                .iter()
                .filter(|method| **method == "thread/queue/add")
                .count(),
            1
        );
        assert!(
            calls
                .iter()
                .filter(|call| call["params"]["threadId"].is_string())
                .all(|call| call["params"]["threadId"] == session.as_str())
        );
    }

    /// A recorded Fleet attempt that was submitted `age_ms` ago.
    fn fleet_attempt(
        delivery: &CodexDeliverer,
        session: &SessionId,
        text: &str,
        age_ms: i64,
    ) -> (PathBuf, CodexAttempt) {
        let target = replay_target(session);
        let client_id = delivery.client_message_id(target.lead, target.batch);
        let mut attempt = CodexAttempt::new(&target, session, &client_id, delivery.home(), true);
        let fleet = attempt.fleet.as_mut().unwrap();
        fleet.armed = true;
        fleet.started_at_ms = crate::now_ms() - age_ms;
        fleet.input_sha256 = Sha256::digest(text.as_bytes()).into();
        fleet.claims.push(relay_core::delivery::DeliveryClaim {
            original_id: "native-original".into(),
            attempt_id: "native-claim".into(),
        });
        let marker = delivery.attempt_path(target.lead, target.batch);
        write_attempt(&marker, &attempt).unwrap();
        (marker, attempt)
    }

    fn fleet_home() -> (tempfile::TempDir, CodexDeliverer, SessionId) {
        let directory = tempfile::tempdir().unwrap();
        let delivery = CodexDeliverer::at_home(directory.path().to_owned());
        fs::create_dir_all(delivery.socket_path.parent().unwrap()).unwrap();
        let session = "11111111-2222-4333-8444-555555555555".parse().unwrap();
        (directory, delivery, session)
    }

    /// Whatever the watcher could not learn for how long, a Fleet assignment ends only on
    /// evidence: its native turn, or complete reads that show it is nowhere.
    #[test]
    #[trace("FR-075-AC-11")]
    fn a_fleet_assignment_is_never_given_up_because_a_check_timed_out() {
        const HOUR: i64 = 3_600_000;
        let (_directory, delivery, session) = fleet_home();
        let (marker, _) = fleet_attempt(&delivery, &session, "order", HOUR);
        // Nothing listens: every check fails.
        for _ in 0..3 {
            assert!(matches!(
                delivery.settle().remove(0).action,
                SettleAction::Renew(_)
            ));
        }
        let empty = serde_json::json!({"data":[]}).to_string();
        let daemon = replay_daemon_with_queue(
            UnixListener::bind(&delivery.socket_path).unwrap(),
            3,
            String::new(),
            vec![empty],
            serde_json::json!({"data":[]}),
        );
        for _ in 0..2 {
            assert!(matches!(
                delivery.settle().remove(0).action,
                SettleAction::Renew(_)
            ));
        }
        // It has now been nowhere for the whole period.
        let mut saved = delivery.read_pending_attempt(&marker).unwrap();
        let fleet = saved.fleet.as_mut().unwrap();
        *fleet.absent_since_ms.as_mut().unwrap() -= fleet::GONE_AFTER_MS;
        replace_attempt(&marker, &saved).unwrap();
        let gone = delivery.settle().remove(0);
        assert_eq!(
            gone.action,
            SettleAction::ReleaseFleet(relay_core::receipts::FleetRelease::Unread)
        );
        assert_eq!(
            delivery.fleet_settlement(&gone).unwrap().claims,
            saved.fleet.unwrap().claims
        );
        delivery.applied(&gone, &Err("Redis is away".into()));
        assert!(marker.exists(), "an unsaved decision is returned again");
        delivery.applied(&gone, &Ok(1));
        assert!(!marker.exists());
        daemon.join().unwrap();
    }

    #[test]
    #[trace("FR-075-AC-11")]
    fn a_fleet_turn_found_after_a_lost_reply_a_restart_and_a_long_wait_is_consumption() {
        let (directory, delivery, session) = fleet_home();
        let text = "original exact Fleet body";
        let input = serde_json::json!([{"type":"text","text":text,"text_elements":[]}]);
        let (marker, attempt) = fleet_attempt(&delivery, &session, text, 5_000);
        let client = attempt.client_message_id;
        let daemon = replay_daemon_with_queue(
            UnixListener::bind(&delivery.socket_path).unwrap(),
            1,
            client.clone(),
            Vec::new(),
            serde_json::json!({"data":[{"id":FIXTURE_QUEUE_ID, "clientUserMessageId":client, "input":input}]}),
        );
        let accepted = delivery.settle().remove(0);
        let SettleAction::RecordFleetAcceptance(evidence) = accepted.action else {
            panic!("the queued item proves acceptance")
        };
        assert_eq!(evidence.queued_submission.to_string(), FIXTURE_QUEUE_ID);
        delivery.applied(&accepted, &Ok(1));
        assert!(!methods(&daemon.join().unwrap()).contains(&"thread/queue/add"));
        let mut saved = delivery.read_pending_attempt(&marker).unwrap();
        let fleet = saved.fleet.as_mut().unwrap();
        fleet.started_at_ms -= 3_600_000;
        fleet.accepted.as_mut().unwrap().at_ms -= 3_600_000;
        replace_attempt(&marker, &saved).unwrap();
        fs::remove_file(&delivery.socket_path).unwrap();
        drop(delivery);

        let mut restarted = CodexDeliverer::at_home(directory.path().to_owned());
        // Each check may read one page: the turn is on the second.
        restarted.search_budget = Duration::ZERO;
        let turn = "22222222-2222-4333-8444-666666666666";
        let daemon = replay_daemon_with_queue(
            UnixListener::bind(&restarted.socket_path).unwrap(),
            2,
            client,
            vec![
                serde_json::json!({"data":[], "nextCursor":"page-2"}).to_string(),
                serde_json::json!({"data":[{"id":turn, "items":[{
                    "id":"native-item", "type":"userMessage", "clientId":"RELAY_CLIENT_ID", "content":input
                }]}]})
                .to_string(),
            ],
            serde_json::json!({"data":[]}),
        );
        assert!(matches!(
            restarted.settle().remove(0).action,
            SettleAction::Renew(_)
        ));
        let SettleAction::AckCodexTurn(native) = restarted.settle().remove(0).action else {
            panic!("missing native consumption")
        };
        assert_eq!(native.turn.to_string(), turn);
        assert_eq!(
            history_cursors(&daemon.join().unwrap()),
            [None, Some("page-2")]
        );
    }

    /// The full form of this thread's turns is over the largest answer the watcher takes.
    #[test]
    #[trace("FR-075-AC-3", "FR-075-AC-11")]
    fn a_fleet_turn_is_found_in_a_history_whose_full_form_is_over_one_mebibyte() {
        let (_directory, delivery, session) = fleet_home();
        let (_, attempt) = fleet_attempt(&delivery, &session, "order", 5_000);
        let client = attempt.client_message_id;
        let turn = "22222222-2222-4333-8444-666666666666";
        let listener = UnixListener::bind(&delivery.socket_path).unwrap();
        let daemon = thread::spawn(move || {
            let mut socket = tungstenite::accept(listener.accept().unwrap().0).unwrap();
            let _ = socket.get_mut().set_write_timeout(Some(RPC_TIMEOUT));
            while let Ok(Message::Text(text)) = socket.read() {
                let call: Value = serde_json::from_str(text.as_str()).unwrap();
                let result = match call["method"].as_str().unwrap() {
                    "initialize" => serde_json::from_str(include_str!(
                        "../tests/fixtures/codex-0.174-initialize.json"
                    ))
                    .unwrap(),
                    "thread/queue/list" => serde_json::json!({"data":[]}),
                    "thread/turns/list" => {
                        let mut items = vec![serde_json::json!({
                            "id":"native-item", "type":"userMessage", "clientId":client,
                            "content":[{"type":"text","text":"order","text_elements":[]}]
                        })];
                        if call["params"]["itemsView"] != "summary" {
                            items.push(serde_json::json!({
                                "type":"commandExecution", "output":"x".repeat(MAX_FRAME_BYTES)
                            }));
                        }
                        serde_json::json!({"data":[{"id":turn, "items":items}]})
                    }
                    _ => continue,
                };
                let answer = serde_json::json!({"id":1, "result":result}).to_string();
                if socket.send(Message::Text(answer.into())).is_err() {
                    break;
                }
            }
        });
        let SettleAction::AckCodexTurn(native) = delivery.settle().remove(0).action else {
            panic!("the lane read this order")
        };
        assert_eq!(native.turn.to_string(), turn);
        daemon.join().unwrap();
    }

    #[test]
    #[trace("FR-075-AC-11")]
    fn only_a_user_message_with_the_exact_client_id_is_the_assignment() {
        let digest: [u8; 32] = Sha256::digest(b"order").into();
        let content = serde_json::json!([{"type":"text","text":"order","text_elements":[]}]);
        let item = |kind: &str, client: &str| serde_json::json!({"type":kind, "id":"x", "clientId":client, "content":content});
        assert!(native_user_message(
            &item("userMessage", "client"),
            "client",
            &digest
        ));
        assert!(!native_user_message(
            &item("toolCall", "client"),
            "client",
            &digest
        ));
        assert!(!native_user_message(
            &item("userMessage", "wrong"),
            "client",
            &digest
        ));
    }

    #[test]
    #[trace("FR-081-AC-5")]
    fn final_preparation_follows_native_initialize_and_precedes_attempt_marker_and_queue_add() {
        for failed in [false, true] {
            let directory = tempfile::tempdir().unwrap();
            let control = directory.path().join("app-server-control");
            fs::create_dir(&control).unwrap();
            let listener = UnixListener::bind(control.join("app-server-control.sock")).unwrap();
            let delivery = CodexDeliverer::at_home(directory.path().to_owned());
            let session: SessionId = "11111111-2222-4333-8444-555555555555".parse().unwrap();
            let target = replay_target(&session);
            let server = replay_daemon(
                listener,
                1,
                delivery.client_message_id(target.lead, target.batch),
                Vec::new(),
            );
            let marker = delivery.attempt_path(target.lead, target.batch);
            let mut called = false;
            let mut prepare = || {
                called = true;
                assert!(
                    !marker.exists(),
                    "no durable attempt before successful preparation"
                );
                if failed {
                    Err(DeliverError::NotSent("injected authority failure".into()))
                } else {
                    Ok(None)
                }
            };
            assert!(matches!(
                delivery.deliver_prepared(&target, None, &mut prepare),
                Err(DeliverError::NotSent(_))
            ));
            assert!(called);
            assert!(!marker.exists());
            assert_eq!(
                methods(&server.join().unwrap()),
                ["initialize", "initialized"]
            );
        }
    }

    fn record_attempt_at(
        delivery: &CodexDeliverer,
        target: &BatchTarget<'_>,
        session: &SessionId,
        unix_seconds: u64,
    ) -> PathBuf {
        let marker = delivery.attempt_path(target.lead, target.batch);
        let client_id = client_message_id(target.lead, target.batch);
        write_attempt(
            &marker,
            &CodexAttempt::new(target, session, &client_id, delivery.home(), false),
        )
        .unwrap();
        fs::File::options()
            .write(true)
            .open(&marker)
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_secs(unix_seconds))
            .unwrap();
        marker
    }

    fn methods(log: &[Value]) -> Vec<&str> {
        log.iter()
            .map(|request| request["method"].as_str().unwrap())
            .collect()
    }

    fn history_cursors(log: &[Value]) -> Vec<Option<&str>> {
        log.iter()
            .filter(|request| request["method"] == "thread/turns/list")
            .map(|request| request["params"]["cursor"].as_str())
            .collect()
    }

    fn observed(delivery: &CodexDeliverer, session: &SessionId) -> Option<CodexSession> {
        delivery
            .observations
            .lock()
            .unwrap()
            .get(session.as_str())
            .copied()
    }

    fn fixture_pages() -> Vec<String> {
        TURNS_0178.iter().map(|page| (*page).to_owned()).collect()
    }

    #[test]
    #[trace("FR-075-AC-7")]
    fn no_codex_response_type_rejects_an_added_field() {
        fn added<T: for<'de> Deserialize<'de>>(sample: Value) {
            let mut value = sample;
            value.as_object_mut().unwrap().insert(
                "addedByLaterRelease".into(),
                serde_json::json!({"any": [1]}),
            );
            let parsed = serde_json::from_value::<T>(value);
            assert!(parsed.is_ok(), "{}", std::any::type_name::<T>());
        }
        fn rejected<T: for<'de> Deserialize<'de>>(sample: &Value, field: &str, bad: Value) {
            let mut missing = sample.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert!(
                serde_json::from_value::<T>(missing).is_err(),
                "missing {field}"
            );
            let mut malformed = sample.clone();
            malformed[field] = bad;
            assert!(
                serde_json::from_value::<T>(malformed).is_err(),
                "malformed {field}"
            );
        }
        let initialize: Value = serde_json::from_str(include_str!(
            "../tests/fixtures/codex-0.174-initialize.json"
        ))
        .unwrap();
        let submission = serde_json::json!({"id":"q", "clientUserMessageId":"c", "input":[]});
        let queue_add = serde_json::json!({"queuedSubmission": submission.clone()});
        let failure = serde_json::json!({"code": -32600, "message": "refused"});
        let response = serde_json::json!({"id": 1, "result": {}});
        let queue: Value = serde_json::from_str(QUEUE_0178).unwrap();
        let turns: Value = serde_json::from_str(TURNS_0178[0]).unwrap();
        let turn = turns["data"][0].clone();

        added::<RpcResponse<Value>>(response.clone());
        added::<RpcFailure>(failure.clone());
        added::<InitializeResult>(initialize.clone());
        added::<QueueAddResult>(queue_add.clone());
        added::<QueuedSubmission>(submission.clone());
        added::<RowsResult<QueuedSubmission>>(queue.clone());
        added::<RowsResult<TurnRow>>(turns.clone());
        added::<TurnRow>(turn.clone());

        rejected::<RpcResponse<Value>>(&response, "id", Value::Null);
        rejected::<RpcFailure>(&failure, "message", Value::Bool(false));
        rejected::<InitializeResult>(&initialize, "platformOs", Value::Bool(false));
        rejected::<QueueAddResult>(&queue_add, "queuedSubmission", Value::Null);
        rejected::<QueuedSubmission>(&submission, "clientUserMessageId", Value::Null);
        rejected::<RowsResult<QueuedSubmission>>(&queue, "data", Value::Null);
        rejected::<RowsResult<TurnRow>>(&turns, "data", serde_json::json!([{"items": 5}]));
        rejected::<TurnRow>(&turn, "items", Value::Null);
        let mut late = turn;
        late["completedAt"] = Value::String("yesterday".into());
        assert!(serde_json::from_value::<TurnRow>(late).is_err());
    }

    #[test]
    #[trace("FR-075-AC-3", "FR-075-AC-7")]
    fn a_batch_without_an_attempt_record_is_sent_without_reading_a_long_history() {
        let directory = tempfile::tempdir().unwrap();
        let delivery = CodexDeliverer::at_home(directory.path().to_owned());
        fs::create_dir_all(delivery.socket_path.parent().unwrap()).unwrap();
        let listener = UnixListener::bind(&delivery.socket_path).unwrap();
        let session: SessionId = "11111111-2222-4333-8444-555555555555".parse().unwrap();
        let target = replay_target(&session);
        let client_id = client_message_id(target.lead, target.batch);
        let daemon = replay_daemon(listener, 1, client_id.clone(), fixture_pages());

        assert!(matches!(
            delivery.deliver(&target, "wake up"),
            Err(DeliverError::Pending(_))
        ));
        let marker = delivery.attempt_path(target.lead, target.batch);
        assert!(read_attempt(&marker, &target, &session, &client_id).unwrap());
        drop(delivery);
        let log = daemon.join().unwrap();
        assert_eq!(
            methods(&log),
            ["initialize", "initialized", "thread/queue/add"],
            "a never-submitted batch is sent without a queue or history read"
        );
        assert_eq!(log[2]["params"]["clientUserMessageId"], client_id.as_str());
    }

    #[test]
    #[trace("FR-075-AC-3", "FR-075-AC-7")]
    fn a_prior_attempt_found_on_a_late_history_page_is_not_submitted_twice() {
        let directory = tempfile::tempdir().unwrap();
        let delivery = CodexDeliverer::at_home(directory.path().to_owned());
        fs::create_dir_all(delivery.socket_path.parent().unwrap()).unwrap();
        let listener = UnixListener::bind(&delivery.socket_path).unwrap();
        let session: SessionId = "11111111-2222-4333-8444-555555555555".parse().unwrap();
        let target = replay_target(&session);
        let client_id = client_message_id(target.lead, target.batch);
        let marker = record_attempt_at(&delivery, &target, &session, BEFORE_FIXTURE_TURNS);
        let daemon = replay_daemon(listener, 1, client_id, fixture_pages());

        assert!(delivery.deliver(&target, "wake up").is_ok());
        assert!(marker.exists(), "the record stays until Redis acknowledges");
        assert_eq!(
            observed(&delivery, &session).map(|o| o.code),
            Some(CodexCode::Queued)
        );
        drop(delivery);
        let log = daemon.join().unwrap();
        assert!(
            !methods(&log).contains(&"thread/queue/add"),
            "a recorded attempt is never submitted again"
        );
        assert_eq!(
            history_cursors(&log),
            [None, Some("page-2"), Some("page-3")]
        );
    }

    #[test]
    #[trace("FR-075-AC-3", "FR-075-AC-6")]
    fn an_unfinished_search_is_retained_and_resumes_until_it_resolves() {
        let directory = tempfile::tempdir().unwrap();
        let mut delivery = CodexDeliverer::at_home(directory.path().to_owned());
        delivery.search_budget = Duration::ZERO;
        fs::create_dir_all(delivery.socket_path.parent().unwrap()).unwrap();
        let listener = UnixListener::bind(&delivery.socket_path).unwrap();
        let session: SessionId = "11111111-2222-4333-8444-555555555555".parse().unwrap();
        let target = replay_target(&session);
        let client_id = client_message_id(target.lead, target.batch);
        let marker = record_attempt_at(&delivery, &target, &session, BEFORE_FIXTURE_TURNS);
        let daemon = replay_daemon(listener, 3, client_id, fixture_pages());

        for tick in 0..2 {
            let settlements = delivery.settle();
            assert!(
                matches!(
                    settlements.as_slice(),
                    [Settlement {
                        action: SettleAction::Renew(_),
                        ..
                    }]
                ),
                "tick {tick}: {settlements:?}"
            );
            let observation = observed(&delivery, &session).unwrap();
            assert_eq!(observation.code, CodexCode::AcceptanceUnknown);
            assert_eq!(observation.reason, Some(CodexReason::SearchUnfinished));
        }
        let settlements = delivery.settle();
        assert_eq!(settlements.len(), 1);
        assert_eq!(settlements[0].action, SettleAction::AckQueued);
        delivery.applied(&settlements[0], &Ok(1));
        assert!(!marker.exists());
        assert!(delivery.cursors.lock().unwrap().is_empty());
        drop(delivery);
        let log = daemon.join().unwrap();
        assert!(!methods(&log).contains(&"thread/queue/add"));
        assert_eq!(
            history_cursors(&log),
            [None, Some("page-2"), Some("page-3")],
            "each tick reads the next history page"
        );
    }

    #[test]
    #[trace("FR-075-AC-3")]
    fn history_older_than_the_attempt_ends_the_search_and_never_matches() {
        let directory = tempfile::tempdir().unwrap();
        let delivery = CodexDeliverer::at_home(directory.path().to_owned());
        fs::create_dir_all(delivery.socket_path.parent().unwrap()).unwrap();
        let listener = UnixListener::bind(&delivery.socket_path).unwrap();
        let session: SessionId = "11111111-2222-4333-8444-555555555555".parse().unwrap();
        let target = replay_target(&session);
        let client_id = client_message_id(target.lead, target.batch);
        let marker = record_attempt_at(&delivery, &target, &session, AFTER_FIXTURE_TURNS);
        let pages = vec![TURNS_0178[2].to_owned()];
        let daemon = replay_daemon(listener, 1, client_id, pages);

        let settlements = delivery.settle();
        assert!(matches!(
            settlements.as_slice(),
            [Settlement {
                action: SettleAction::Renew(_),
                ..
            }]
        ));
        assert_eq!(
            observed(&delivery, &session).and_then(|o| o.reason),
            Some(CodexReason::NotFound),
            "a turn that completed before the attempt cannot hold it"
        );
        assert!(marker.exists());
        drop(delivery);
        let log = daemon.join().unwrap();
        assert_eq!(history_cursors(&log), [None]);
        assert!(!methods(&log).contains(&"thread/queue/add"));
    }

    #[test]
    #[trace("FR-075-AC-3")]
    fn a_completed_turn_bounds_the_search_only_once_older_than_the_attempt() {
        let turn = |completed_at: Option<i64>| TurnRow {
            id: None,
            items: Vec::new(),
            completed_at,
        };
        let recorded = 1_797_000_000_000;
        assert!(!completed_before(&turn(None), recorded));
        assert!(!completed_before(&turn(Some(1_797_000_000)), recorded));
        assert!(!completed_before(&turn(Some(1_796_999_700)), recorded));
        assert!(completed_before(&turn(Some(1_796_999_699)), recorded));
    }

    /// Settles the recorded attempt of [`replay_target`] once against a daemon
    /// whose history holds it, and applies `acknowledgment` as Redis's answer.
    fn settle_found_attempt(
        connections: usize,
        acknowledgment: &Result<usize, String>,
    ) -> (
        tempfile::TempDir,
        CodexDeliverer,
        PathBuf,
        thread::JoinHandle<Vec<Value>>,
    ) {
        let directory = tempfile::tempdir().unwrap();
        let delivery = CodexDeliverer::at_home(directory.path().to_owned());
        fs::create_dir_all(delivery.socket_path.parent().unwrap()).unwrap();
        let listener = UnixListener::bind(&delivery.socket_path).unwrap();
        let session: SessionId = "11111111-2222-4333-8444-555555555555".parse().unwrap();
        let target = replay_target(&session);
        let client_id = client_message_id(target.lead, target.batch);
        let marker = record_attempt_at(&delivery, &target, &session, BEFORE_FIXTURE_TURNS);
        let daemon = replay_daemon(
            listener,
            connections,
            client_id,
            vec![TURNS_0178[2].to_owned()],
        );
        let settlements = delivery.settle();
        assert_eq!(settlements.len(), 1);
        assert_eq!(settlements[0].action, SettleAction::AckQueued);
        delivery.applied(&settlements[0], acknowledgment);
        (directory, delivery, marker, daemon)
    }

    #[test]
    #[trace("FR-075-AC-3")]
    fn a_found_attempt_whose_batch_was_reaped_releases_the_lead() {
        // The watcher was down past the lease, so the store reaped the batch to
        // the inbox for marked redelivery: acknowledging the old id moves 0 rows.
        let (_directory, delivery, marker, daemon) = settle_found_attempt(2, &Ok(0));
        assert!(!marker.exists(), "an acknowledged attempt leaves no record");
        assert!(!delivery.holds("lead-replay"));

        let session: SessionId = "11111111-2222-4333-8444-555555555555".parse().unwrap();
        let following = BatchTarget {
            batch: BatchId::new(934),
            ..replay_target(&session)
        };
        assert!(matches!(
            delivery.deliver(&following, "redelivered mail"),
            Err(DeliverError::Pending(_))
        ));
        drop(delivery);
        let log = daemon.join().unwrap();
        let adds: Vec<&Value> = log
            .iter()
            .filter(|request| request["method"] == "thread/queue/add")
            .collect();
        assert_eq!(adds.len(), 1, "only the following batch is submitted");
        assert_eq!(
            adds[0]["params"]["clientUserMessageId"],
            client_message_id(following.lead, following.batch).as_str()
        );
    }

    #[test]
    #[trace("FR-075-AC-3")]
    fn a_failed_acknowledgment_keeps_the_found_attempt_recorded() {
        let (_directory, delivery, marker, daemon) =
            settle_found_attempt(1, &Err("redis unavailable".to_owned()));
        assert!(marker.exists(), "a failed acknowledgment keeps the record");
        assert!(delivery.holds("lead-replay"));
        drop(delivery);
        let log = daemon.join().unwrap();
        assert!(!methods(&log).contains(&"thread/queue/add"));
    }
}
