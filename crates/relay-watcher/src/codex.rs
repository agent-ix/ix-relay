// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Agent-IX
//! Delivery to Codex through its local app-server control socket.
//!
//! The daemon owns the durable queue and wakes loaded idle threads. The watcher
//! never resumes or loads a thread; it addresses only the verified session id
//! supplied by Herdr.

use std::{
    collections::BTreeMap,
    fs,
    io::{self, ErrorKind, Write},
    os::unix::{
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
        net::UnixStream,
    },
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicI64, AtomicUsize, Ordering},
    },
    time::{Duration, Instant, UNIX_EPOCH},
};

use ix_trace_rs::implements;
use relay_core::{
    codex_status::{CodexCode, CodexReason, CodexSession, CodexStatus},
    receipts::{CodexQueueAcceptance, CodexTurn, DeadLetterReason},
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
mod queue_server;
mod wire;
use queue_server::QueueServer;
#[cfg(target_os = "linux")]
pub(crate) use queue_server::uses_queue_home;
use serde_json::Value;
use tungstenite::{
    Message, WebSocket,
    client::{IntoClientRequest, client_with_config},
    protocol::WebSocketConfig,
};
use uuid::Uuid;
use wire::{
    ClientCapabilities, ClientInfo, InitializeParams, InitializeResult, QueueAddParams,
    QueueAddResult, QueueInput, QueuedSubmission, RowsResult, RpcRequest, RpcResponse,
    ThreadParams, TurnRow,
};

use crate::deliver::{
    BatchTarget, DeliverError, FleetReserve, FleetSettlement, SettleAction, Settlement,
};

const RPC_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_FRAME_BYTES: usize = 1024 * 1024;
/// Rows requested per queue or history page.
const PAGE_LIMIT: u32 = 100;
/// Full history includes all native items, so request smaller Fleet pages.
const FLEET_TURN_PAGE_LIMIT: u32 = 8;
/// How long one reconciliation search keeps starting requests. A request
/// started before the budget ends may take one more [`RPC_TIMEOUT`].
const SEARCH_BUDGET: Duration = Duration::from_secs(2);
/// Allowance between the attempt record's write time and Codex turn
/// timestamps, both read from this host's wall clock, for a clock step between
/// the two.
const CLOCK_TOLERANCE_MS: i64 = 5 * 60 * 1000;
const MAX_PENDING_ATTEMPTS: usize = 256;
const MAX_ATTEMPT_RECORD_BYTES: u64 = 20 * 1024;
const MAX_FLEET_CURSOR_BYTES: usize = 512;
const MAX_RECONCILE_PER_TICK: usize = 1;
const PENDING_RENEW_LEASE: Duration = Duration::from_secs(120);
const FLEET_TURN_TIMEOUT_MS: i64 = 45_000;
const CLIENT_NAMESPACE: Uuid = Uuid::from_u128(0x66d7_0f4d_a9d4_4d34_9dce_2d7f_11e3_a508);

/// Native Codex app-server transport. Its endpoint follows this process's
/// `CODEX_HOME`, or the standard `~/.codex` directory.
#[derive(Debug, Clone)]
pub(crate) struct CodexDeliverer {
    socket_path: PathBuf,
    state_dir: PathBuf,
    client_namespace: Uuid,
    search_budget: Duration,
    next_reconcile: Arc<AtomicUsize>,
    next_late_entry: Arc<Mutex<Option<fs::ReadDir>>>,
    next_health_ms: Arc<AtomicI64>,
    observations: Arc<Mutex<BTreeMap<String, CodexSession>>>,
    /// History cursor an unfinished search resumes from, by client message id.
    cursors: Arc<Mutex<BTreeMap<String, String>>>,
}

/// A delivery that did not reach confirmed acceptance, and the session
/// observation it leaves for doctor.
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

/// What a search for a recorded attempt established.
#[derive(Debug, PartialEq, Eq)]
enum Search {
    /// The client id is in the queue, or in a turn not older than the attempt.
    Accepted,
    /// The exact Fleet client user message and its native turn.
    Consumed(Uuid),
    /// The whole queue and every turn that could hold the attempt were read
    /// without a match.
    Absent { queued: Option<String> },
    /// The budget ran out first. History resumes from this cursor next time,
    /// or from the newest turn when there is none.
    Unfinished {
        cursor: Option<String>,
        queued: Option<String>,
    },
}

struct FleetSearch<'a> {
    digest: &'a [u8; 32],
    verify_queue: &'a mut dyn FnMut(&str) -> Result<(), RpcError>,
}

impl CodexDeliverer {
    /// Resolves the local app-server socket path from `CODEX_HOME`.
    pub(crate) fn from_env() -> Result<Self, String> {
        let home = std::env::var_os("CODEX_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".codex")))
            .ok_or_else(|| "neither CODEX_HOME nor HOME is set".to_owned())?;
        let state_dir = relay_core::config::state_dir()
            .ok_or_else(|| "ix-relay state directory is unavailable".to_owned())?;
        Ok(Self::with_dirs(&home, state_dir))
    }

    fn with_dirs(home: &Path, state_dir: PathBuf) -> Self {
        Self {
            socket_path: home
                .join("app-server-control")
                .join("app-server-control.sock"),
            state_dir,
            client_namespace: CLIENT_NAMESPACE,
            search_budget: SEARCH_BUDGET,
            next_reconcile: Arc::new(AtomicUsize::new(0)),
            next_late_entry: Arc::default(),
            next_health_ms: Arc::new(AtomicI64::new(0)),
            observations: Arc::default(),
            cursors: Arc::default(),
        }
    }

    /// Use the dedicated queue's batch-ID domain and private reconciliation directory.
    #[cfg(target_os = "linux")]
    #[implements("FR-078-AC-6")]
    pub(crate) fn scoped(state_dir: PathBuf, prefix: &str) -> Self {
        let mut transport = Self::with_dirs(&state_dir, state_dir.clone());
        transport.client_namespace = Uuid::new_v5(&CLIENT_NAMESPACE, prefix.as_bytes());
        transport
    }

    fn client_message_id(&self, lead: &str, batch: BatchId) -> String {
        scoped_client_message_id(&self.client_namespace, lead, batch)
    }

    /// Creates a transport for tests and callers with a known Codex home.
    #[cfg(test)]
    fn at_home(home: PathBuf) -> Self {
        Self::with_dirs(&home, home.join("ix-relay-state"))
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
        match self.connect(&self.socket_path) {
            Ok(mut socket) => match initialize(&mut socket, None) {
                Ok(()) => self.report(CodexCode::Ready, None, None),
                Err(_) => self.report(CodexCode::ProtocolIncompatible, None, None),
            },
            Err(error) => self.report(error.code, None, None),
        }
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
            return self.resolve_prior(session, &marker);
        }
        let pending = self.pending_attempts();
        if pending
            .iter()
            .any(|(_, attempt)| attempt.lead == target.lead)
        {
            return Err(Refusal::ambiguous(
                "another Codex batch for this lead still needs reconciliation",
                CodexReason::LeadHeld,
            ));
        }
        if pending.len() >= MAX_PENDING_ATTEMPTS {
            return Err(Refusal::refused(
                "Codex reconciliation state reached its pending-batch limit",
                CodexReason::AttemptLimit,
            ));
        }
        let server = home
            .map(QueueServer::start)
            .transpose()
            .map_err(Refusal::role_socket_start)?;
        let endpoint = server
            .as_ref()
            .map_or(self.socket_path.as_path(), QueueServer::socket);
        let mut socket = self
            .connect(endpoint)
            .map_err(|why| Refusal::new(DeliverError::NotSent(why.to_string()), why.code, None))?;
        initialize(&mut socket, home).map_err(|why| {
            Refusal::new(
                DeliverError::NotSent(why.to_string()),
                CodexCode::ProtocolIncompatible,
                Some(why.reason()),
            )
        })?;
        if home.is_some_and(|home| !QueueServer::matches_home(socket.get_ref(), home)) {
            return Err(Refusal::new(
                DeliverError::NotSent("role app server opened a different queue database".into()),
                CodexCode::ProtocolIncompatible,
                None,
            ));
        }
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
        let mut attempt = CodexAttempt::new(target, session, &client_id, home, false);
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
            if reserve.is_none_or(|reserve| reserve(&fleet.claims).is_err()) {
                return Err(Refusal::pending_turn());
            }
            fleet.started_at_ms = crate::now_ms();
            fleet.armed = true;
            replace_attempt(&marker, &attempt)
                .map_err(|why| Refusal::ambiguous(why, CodexReason::AttemptRecord))?;
        }
        let result = queue_add(
            &mut socket,
            session,
            &client_id,
            text,
            attempt.fleet.as_ref().map(|fleet| &fleet.input_sha256),
        );
        let queued_id = match result {
            Ok(queued) => queued,
            Err(refusal) if matches!(refusal.error, DeliverError::NotSent(_)) => {
                if let Some(fleet) = &mut attempt.fleet {
                    fleet.armed = false;
                    replace_attempt(&marker, &attempt)
                        .map_err(|why| Refusal::ambiguous(why, CodexReason::AttemptRecord))?;
                    return Err(Refusal::pending_turn());
                }
                remove_attempt(&marker)
                    .map_err(|why| Refusal::ambiguous(why, CodexReason::AttemptRecord))?;
                return Err(refusal);
            }
            Err(refusal) => return Err(refusal),
        };
        if let Some(fleet) = &mut attempt.fleet {
            if queued_id.parse::<Uuid>().is_err() {
                return Err(Refusal::ambiguous(
                    "Codex Fleet queue item ID is not a native UUID",
                    CodexReason::ResponseMalformed,
                ));
            }
            let observed = crate::now_ms();
            fleet.accepted = Some(FleetAcceptance::new(queued_id, observed, observed));
            replace_attempt(&marker, &attempt)
                .map_err(|why| Refusal::ambiguous(why, CodexReason::AttemptRecord))?;
            self.report(CodexCode::Queued, None, Some(session));
            return Err(Refusal::pending_turn());
        }
        Ok(())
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
            Ok(Search::Accepted) => Ok(()),
            Ok(Search::Absent { .. }) => Err(Refusal::ambiguous(
                "a previous Codex queue attempt is not yet visible in queue or history",
                CodexReason::NotFound,
            )),
            Ok(Search::Unfinished { .. }) => Err(Refusal::ambiguous(
                "the search for a previous Codex queue attempt continues next tick",
                CodexReason::SearchUnfinished,
            )),
            Ok(Search::Consumed(_)) => Err(Refusal::ambiguous(
                "unexpected native turn evidence for ordinary Codex delivery",
                CodexReason::ResponseMalformed,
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
        let client_id = &attempt.client_message_id;
        let home = attempt.home.as_deref();
        let server = home
            .map(QueueServer::start)
            .transpose()
            .map_err(|_| CodexReason::NoResponse)?;
        let endpoint = server
            .as_ref()
            .map_or(self.socket_path.as_path(), QueueServer::socket);
        let mut socket = self
            .connect(endpoint)
            .map_err(|_| CodexReason::NoResponse)?;
        initialize(&mut socket, home).map_err(|why| why.reason())?;
        if home.is_some_and(|home| !QueueServer::matches_home(socket.get_ref(), home)) {
            return Err(CodexReason::ResponseMalformed);
        }
        let resume = if let Some(fleet) = &attempt.fleet {
            fleet.positive_cursor.clone()
        } else {
            self.cursors
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(client_id)
                .cloned()
        };
        let deadline = Instant::now() + self.search_budget;
        let mut verify_queue = |id: &str| {
            let Some(fleet) = &attempt.fleet else {
                return Ok(());
            };
            if let Some(known) = &fleet.accepted {
                if known.queued_id != id {
                    return Err(RpcError::Uncertain {
                        reason: CodexReason::ClientIdMismatch,
                        why: "Fleet client ID appeared under a different queue item".into(),
                    });
                }
                return Ok(());
            }
            let mut saved = attempt.clone();
            saved.fleet = Some(FleetAttempt {
                accepted: Some(FleetAcceptance::new(
                    id.into(),
                    fleet.started_at_ms,
                    crate::now_ms(),
                )),
                ..fleet.clone()
            });
            replace_attempt(marker, &saved).map_err(|why| RpcError::Uncertain {
                reason: CodexReason::AttemptRecord,
                why,
            })
        };
        let result = search(
            &mut socket,
            session,
            client_id,
            if attempt.fleet.is_none() {
                recorded_ms(marker)
            } else {
                None
            },
            resume,
            deadline,
            attempt.fleet.as_ref().map(|fleet| FleetSearch {
                digest: &fleet.input_sha256,
                verify_queue: &mut verify_queue,
            }),
        );
        if attempt.fleet.is_some() {
            if let Ok(search) = &result {
                self.write_fleet_cursor(marker, search)?;
            }
            return result.map_err(|why| why.reason());
        }
        let mut cursors = self.cursors.lock().unwrap_or_else(PoisonError::into_inner);
        match &result {
            Ok(Search::Unfinished {
                cursor: Some(cursor),
                ..
            }) => {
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
        result.map_err(|why| why.reason())
    }

    fn write_fleet_cursor(&self, marker: &Path, search: &Search) -> Result<(), CodexReason> {
        // Preserve the discovery path until the caller saves exact turn evidence.
        if matches!(search, Search::Consumed(_)) {
            return Ok(());
        }
        let mut saved = self
            .read_pending_attempt(marker)
            .ok_or(CodexReason::AttemptRecord)?;
        let fleet = saved.fleet.as_mut().ok_or(CodexReason::AttemptRecord)?;
        let wanted = match search {
            Search::Unfinished {
                cursor: Some(cursor),
                ..
            } if !cursor.is_empty() && cursor.len() <= MAX_FLEET_CURSOR_BYTES => {
                Some(cursor.as_str())
            }
            _ => None,
        };
        if fleet.positive_cursor.as_deref() != wanted {
            fleet.positive_cursor = wanted.map(str::to_owned);
            replace_attempt(marker, &saved).map_err(|_| CodexReason::AttemptRecord)?;
        }
        Ok(())
    }

    fn forget(&self, client_id: &str) {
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

    pub(crate) fn holds(&self, lead: &str, _session: Option<&SessionId>) -> bool {
        self.pending_attempts()
            .iter()
            .any(|(_, attempt)| attempt.lead == lead)
    }

    /// Keeps every recorded attempt in flight and searches for one of them per
    /// tick, in turn. An unfinished search renews the batch; it is never a
    /// refusal.
    #[implements("FR-075-AC-3", "FR-075-AC-6")]
    pub(crate) fn settle(&self) -> Vec<Settlement> {
        let attempts = self.pending_attempts();
        if attempts.is_empty() {
            self.health();
        }
        let mut settlements = self.settle_attempts(&attempts);
        settlements.extend(self.settle_late_fleet());
        settlements
    }

    /// Reconcile only this currently verified session and its own native queue.
    #[cfg(target_os = "linux")]
    #[implements("FR-078-AC-6")]
    pub(crate) fn settle_scoped(&self, lead: &str, home: &Path) -> Vec<Settlement> {
        let attempts: Vec<_> = self
            .pending_attempts()
            .into_iter()
            .filter(|(_, attempt)| attempt.lead == lead && attempt.home.as_deref() == Some(home))
            .collect();
        self.settle_attempts(&attempts)
    }

    fn settle_attempts(&self, attempts: &[(PathBuf, CodexAttempt)]) -> Vec<Settlement> {
        if attempts.is_empty() {
            return Vec::new();
        }
        let start = self.next_reconcile.fetch_add(1, Ordering::Relaxed) % attempts.len();
        let mut settlements: Vec<Settlement> = attempts
            .iter()
            .map(|(_, attempt)| Settlement {
                lead: attempt.lead.clone(),
                batch: BatchId::new(attempt.batch),
                action: SettleAction::Renew(PENDING_RENEW_LEASE),
                why: "Codex queue acceptance remains unresolved; retaining the batch".into(),
                notice: None,
                dead_letter_reason: None,
            })
            .collect();

        for offset in 0..MAX_RECONCILE_PER_TICK.min(attempts.len()) {
            let index = (start + offset) % attempts.len();
            let Some((path, attempt)) = attempts.get(index) else {
                continue;
            };
            let Ok(session) = attempt.session.parse::<SessionId>() else {
                continue;
            };
            let Some(settlement) = settlements.get_mut(index) else {
                continue;
            };
            if let Some(fleet) = &attempt.fleet {
                if !fleet.armed {
                    settlement.action = SettleAction::ReleaseUnsentFleet;
                    settlement.why = "Fleet preflight never submitted a native queue item".into();
                } else if let Some(disposition) = &fleet.disposition {
                    self.apply_fleet_disposition(settlement, &session, disposition);
                } else {
                    let observed = self.reconcile(&session, attempt, path);
                    if let Some(recorded) = self.read_pending_attempt(path) {
                        self.settle_fleet(settlement, &recorded, &session, path, observed);
                    }
                }
                if let Some(recorded) = self.read_pending_attempt(path)
                    && let Some(acceptance) = recorded.fleet_acceptance(false)
                {
                    *settlement = acceptance;
                }
                continue;
            }
            let reason = match self.reconcile(&session, attempt, path) {
                Ok(Search::Accepted) => {
                    self.report(CodexCode::Queued, None, Some(&session));
                    settlement.action = SettleAction::AckQueued;
                    settlement.why = "Codex queue/history confirms the batch was accepted".into();
                    continue;
                }
                Ok(Search::Absent { .. }) => CodexReason::NotFound,
                Ok(Search::Unfinished { .. }) => CodexReason::SearchUnfinished,
                Ok(Search::Consumed(_)) => CodexReason::ResponseMalformed,
                Err(reason) => reason,
            };
            self.report(CodexCode::AcceptanceUnknown, Some(reason), Some(&session));
            settlement.why = format!(
                "Codex queue acceptance remains unresolved ({}); retaining the batch",
                reason.describe()
            );
        }
        settlements
    }

    fn settle_fleet(
        &self,
        settlement: &mut Settlement,
        attempt: &CodexAttempt,
        session: &SessionId,
        path: &Path,
        observed: Result<Search, CodexReason>,
    ) {
        let Some(mut fleet) = attempt.fleet.clone() else {
            return;
        };
        let queued = match &observed {
            Ok(Search::Absent { queued } | Search::Unfinished { queued, .. }) => queued.as_ref(),
            _ => None,
        };
        let acceptance_discovered = fleet.accepted.is_none() && queued.is_some();
        if acceptance_discovered {
            fleet.accepted = queued.map(|queued_id| {
                FleetAcceptance::new(queued_id.clone(), fleet.started_at_ms, crate::now_ms())
            });
        }
        let deadline = fleet
            .accepted
            .as_ref()
            .map_or(fleet.started_at_ms, |accepted| accepted.at_ms)
            .saturating_add(FLEET_TURN_TIMEOUT_MS);
        let observed_at = crate::now_ms();
        let before_deadline = observed_at < deadline;
        fleet.disposition = if let Ok(Search::Consumed(turn)) = observed
            && let Ok(session_id) = session.as_str().parse()
            && let Ok(client_message) = attempt.client_message_id.parse()
        {
            let evidence = CodexTurn {
                session: session_id,
                turn,
                client_message,
                first_observed_at_ms: observed_at,
            };
            if !before_deadline {
                fleet.late_turn = Some(evidence);
                Some(FleetDisposition::TurnObservedLate(turn.to_string()))
            } else {
                Some(FleetDisposition::Consumed(evidence))
            }
        } else if before_deadline {
            settlement.why = "Fleet assignment awaits its exact native Codex turn".into();
            if fleet.accepted.is_some() {
                self.report(CodexCode::Queued, None, Some(session));
            }
            None
        } else {
            Some(match observed {
                _ if fleet.accepted.is_none() => FleetDisposition::AcceptanceUnverified,
                Ok(Search::Absent { .. }) => FleetDisposition::AcceptedNotConsumed,
                _ => FleetDisposition::ConsumptionUnverified,
            })
        };
        if fleet.disposition.is_some() || acceptance_discovered {
            let mut saved = attempt.clone();
            saved.fleet = Some(fleet.clone());
            if let Err(error) = replace_attempt(path, &saved) {
                self.report(
                    CodexCode::AcceptanceUnknown,
                    Some(CodexReason::AttemptRecord),
                    Some(session),
                );
                settlement.why = error;
                return;
            }
        }
        if let Some(disposition) = &fleet.disposition {
            self.apply_fleet_disposition(settlement, session, disposition);
        }
    }

    fn apply_fleet_disposition(
        &self,
        settlement: &mut Settlement,
        session: &SessionId,
        disposition: &FleetDisposition,
    ) {
        let (reason, status) = match disposition {
            FleetDisposition::Consumed(turn) => {
                self.report(CodexCode::Consumed, None, Some(session));
                settlement.action = SettleAction::AckCodexTurn(*turn);
                settlement.why = format!(
                    "Codex native turn {} contains the Fleet assignment",
                    turn.turn
                );
                return;
            }
            FleetDisposition::AcceptedNotConsumed => (
                DeadLetterReason::CodexAcceptedNotConsumed,
                CodexReason::AcceptedNotConsumed,
            ),
            FleetDisposition::AcceptanceUnverified => (
                DeadLetterReason::CodexAcceptanceUnverified,
                CodexReason::FleetAcceptanceUnverified,
            ),
            FleetDisposition::TurnObservedLate(turn) => {
                settlement.why = format!("{} ({turn})", CodexReason::TurnObservedLate.describe());
                (
                    DeadLetterReason::CodexTurnObservedLate,
                    CodexReason::TurnObservedLate,
                )
            }
            FleetDisposition::ConsumptionUnverified => (
                DeadLetterReason::CodexConsumptionUnverified,
                CodexReason::ConsumptionUnverified,
            ),
        };
        self.report(CodexCode::AcceptanceUnknown, Some(status), Some(session));
        settlement.action = SettleAction::DeadLetter;
        settlement.dead_letter_reason = Some(reason);
        if reason != DeadLetterReason::CodexTurnObservedLate {
            settlement.why = status.describe().into();
        }
    }

    /// Clears the record of a confirmed attempt once Redis answered its
    /// acknowledgment. Zero rows moved means the batch already left flight (its
    /// lease expired and the store reaped it for marked redelivery), so keeping
    /// the record would only hold the lead. A failed acknowledgment keeps it.
    #[implements("FR-075-AC-3")]
    pub(crate) fn applied(&self, settlement: &Settlement, result: &Result<usize, String>) {
        let marker = self.attempt_path(&settlement.lead, settlement.batch);
        if result.is_err() {
            return;
        }
        match settlement.action {
            SettleAction::RecordFleetAcceptance { late, .. }
                if result.as_ref().is_ok_and(|count| *count > 0) =>
            {
                let path = if late {
                    marker.with_extension("late")
                } else {
                    marker
                };
                if let Some(mut attempt) = self.read_pending_attempt(&path)
                    && let Some(accepted) = attempt
                        .fleet
                        .as_mut()
                        .and_then(|fleet| fleet.accepted.as_mut())
                {
                    accepted.published = true;
                    if let Err(why) = replace_attempt(&path, &attempt) {
                        eprintln!("relay-watcher: {why}");
                    }
                }
                return;
            }
            SettleAction::AckQueued | SettleAction::ReleaseUnsentFleet => {}
            SettleAction::AckCodexTurn(_) if result.as_ref().is_ok_and(|count| *count > 0) => {}
            SettleAction::DeadLetter
                if settlement
                    .dead_letter_reason
                    .is_some_and(DeadLetterReason::codex_fleet)
                    && result.as_ref().is_ok_and(|count| *count > 0) =>
            {
                if let Err(error) = self.retain_late_fleet(&marker) {
                    eprintln!("relay-watcher: could not retain late Fleet readback: {error}");
                    return;
                }
            }
            SettleAction::RecordLateFleetTurn(_)
                if result.as_ref().is_ok_and(|count| *count > 0) =>
            {
                let _ = remove_attempt(&marker.with_extension("late"));
                self.forget(&self.client_message_id(&settlement.lead, settlement.batch));
                return;
            }
            _ => return,
        }
        if remove_attempt(&marker).is_ok() {
            self.forget(&self.client_message_id(&settlement.lead, settlement.batch));
        }
    }

    fn connect(&self, endpoint: &Path) -> Result<WebSocket<UnixStream>, CodexError> {
        let stream = UnixStream::connect(endpoint).map_err(|error| {
            let code = if error.kind() == std::io::ErrorKind::NotFound {
                CodexCode::EndpointMissing
            } else {
                CodexCode::ConnectionFailed
            };
            self.report(code, None, None);
            CodexError {
                code,
                source: Box::new(error),
            }
        })?;
        stream
            .set_read_timeout(Some(RPC_TIMEOUT))
            .map_err(|error| CodexError {
                code: CodexCode::ConnectionFailed,
                source: Box::new(error),
            })?;
        stream
            .set_write_timeout(Some(RPC_TIMEOUT))
            .map_err(|error| CodexError {
                code: CodexCode::ConnectionFailed,
                source: Box::new(error),
            })?;
        let request = "ws://localhost/"
            .into_client_request()
            .map_err(|error| CodexError {
                code: CodexCode::ProtocolIncompatible,
                source: Box::new(error),
            })?;
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_FRAME_BYTES))
            .max_frame_size(Some(MAX_FRAME_BYTES));
        client_with_config(request, stream, Some(config))
            .map(|(socket, _response)| socket)
            .map_err(|error| CodexError {
                code: CodexCode::ProtocolIncompatible,
                source: Box::new(error),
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    home: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fleet: Option<FleetAttempt>,
}

impl CodexAttempt {
    fn new(
        target: &BatchTarget<'_>,
        session: &SessionId,
        client_id: &str,
        home: Option<&Path>,
        fleet: bool,
    ) -> Self {
        Self {
            lead: target.lead.to_owned(),
            batch: target.batch.get(),
            session: session.as_str().to_owned(),
            client_message_id: client_id.to_owned(),
            home: home.map(Path::to_path_buf),
            fleet: fleet.then(FleetAttempt::new),
        }
    }

    fn fleet_acceptance(&self, late: bool) -> Option<Settlement> {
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
        Some(Settlement {
            lead: self.lead.clone(),
            batch: BatchId::new(self.batch),
            action: SettleAction::RecordFleetAcceptance { evidence, late },
            why: "Fleet native queue acceptance observed".into(),
            notice: None,
            dead_letter_reason: None,
        })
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
    settled_at_ms: Option<i64>,
    late_turn: Option<CodexTurn>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    positive_cursor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    disposition: Option<FleetDisposition>,
}

impl FleetAttempt {
    fn new() -> Self {
        Self {
            started_at_ms: crate::now_ms(),
            accepted: None,
            claims: Vec::new(),
            input_sha256: [0; 32],
            armed: false,
            settled_at_ms: None,
            late_turn: None,
            positive_cursor: None,
            disposition: None,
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
enum FleetDisposition {
    Consumed(CodexTurn),
    AcceptedNotConsumed,
    AcceptanceUnverified,
    ConsumptionUnverified,
    TurnObservedLate(String),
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

/// Searches the queue, then history newest first, for `client_id`.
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
fn search(
    socket: &mut WebSocket<UnixStream>,
    session: &SessionId,
    client_id: &str,
    recorded_ms: Option<i64>,
    resume: Option<String>,
    deadline: Instant,
    mut fleet: Option<FleetSearch<'_>>,
) -> Result<Search, RpcError> {
    let requires_native_turn = fleet.is_some();
    let mut queue_read = false;
    let mut queued = None;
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
            if !requires_native_turn {
                return Ok(Search::Accepted);
            }
            if entry.id.parse::<Uuid>().is_err() {
                return Err(RpcError::Uncertain {
                    reason: CodexReason::ResponseMalformed,
                    why: "Codex listed a Fleet queue item with an invalid ID".into(),
                });
            }
            if let Some(fleet) = &mut fleet
                && exact_native_text(&entry.input, fleet.digest)
            {
                (fleet.verify_queue)(&entry.id)?;
                queued = Some(entry.id);
            }
            queue_read = true;
            break;
        }
        match page.next_cursor {
            None => {
                queue_read = true;
                break;
            }
            Some(next) if Instant::now() < deadline => cursor = Some(next),
            Some(_) => break,
        }
    }

    let exhausted = |queue_read: bool, queued| {
        if queue_read {
            Search::Absent { queued }
        } else {
            Search::Unfinished {
                cursor: None,
                queued,
            }
        }
    };
    // A saved Fleet cursor can prove a positive on an older page. Only a fresh,
    // contiguous walk from the head can establish absence.
    let mut positive_cursor = None;
    if let (Some(fleet), Some(saved)) = (&fleet, resume.as_deref()) {
        let params = ThreadParams {
            thread_id: session.as_str(),
            limit: FLEET_TURN_PAGE_LIMIT,
            items_view: Some("full"),
            cursor: Some(saved),
        };
        if let Ok(page) = rpc::<_, RowsResult<TurnRow>>(socket, "thread/turns/list", &params) {
            if let Some(turn) = fleet_turn(&page.data, client_id, fleet.digest)? {
                return Ok(Search::Consumed(turn));
            }
            positive_cursor = page.next_cursor.filter(|cursor| cursor != saved);
        }
    }
    let mut cursor = if requires_native_turn { None } else { resume };
    let mut fleet_head = None;
    loop {
        let params = ThreadParams {
            thread_id: session.as_str(),
            limit: if requires_native_turn {
                FLEET_TURN_PAGE_LIMIT
            } else {
                PAGE_LIMIT
            },
            items_view: Some(if requires_native_turn {
                "full"
            } else {
                "summary"
            }),
            cursor: cursor.as_deref(),
        };
        let page: RowsResult<TurnRow> = rpc(socket, "thread/turns/list", &params)?;
        if let Some(fleet) = &fleet {
            if let Some(turn) = fleet_turn(&page.data, client_id, fleet.digest)? {
                return Ok(Search::Consumed(turn));
            }
        } else {
            for turn in &page.data {
                if recorded_ms.is_some_and(|recorded| completed_before(turn, recorded)) {
                    return Ok(exhausted(queue_read, queued));
                }
                if turn
                    .items
                    .iter()
                    .any(|item| has_client_message_id(item, client_id))
                {
                    return Ok(Search::Accepted);
                }
            }
        }
        let next = page.next_cursor.clone();
        if requires_native_turn && cursor.is_none() {
            fleet_head = Some((page.data, page.next_cursor));
        }
        if next.is_none() {
            if let Some(head) = fleet_head {
                if Instant::now() >= deadline {
                    return Ok(Search::Unfinished {
                        cursor: positive_cursor,
                        queued,
                    });
                }
                let params = ThreadParams {
                    cursor: None,
                    ..params
                };
                let current: RowsResult<TurnRow> = rpc(socket, "thread/turns/list", &params)?;
                if (current.data, current.next_cursor) != head {
                    return Ok(Search::Unfinished {
                        cursor: positive_cursor,
                        queued,
                    });
                }
            }
            return Ok(exhausted(queue_read, queued));
        }
        cursor = next;
        if Instant::now() >= deadline {
            return Ok(Search::Unfinished {
                cursor: positive_cursor.or(cursor),
                queued,
            });
        }
    }
}

fn fleet_turn(
    turns: &[TurnRow],
    client_id: &str,
    digest: &[u8; 32],
) -> Result<Option<Uuid>, RpcError> {
    let matched = turns.iter().find(|turn| {
        turn.items
            .iter()
            .any(|item| native_user_message(item, client_id, digest))
    });
    matched
        .map(|turn| {
            turn.id
                .as_deref()
                .and_then(|id| id.parse().ok())
                .ok_or_else(|| RpcError::Uncertain {
                    reason: CodexReason::ResponseMalformed,
                    why: "Codex listed the exact Fleet user item without a native turn ID".into(),
                })
        })
        .transpose()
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
        assert!(result.is_ok(), "{result:?}");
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
            &CodexAttempt::new(&target, &session, &client_id, None, false),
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
            &CodexAttempt::new(&target, &session, &client_id, None, false),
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
                    fleet_claims: Some(vec![claim.clone()])
                })),
                &mut |claims| {
                    assert_eq!(claims, [claim.clone()]);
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
        let SettleAction::RecordFleetAcceptance {
            evidence,
            late: false,
        } = acceptance.action
        else {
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

    #[test]
    #[trace("FR-075-AC-11")]
    fn fleet_timeout_distinguishes_queue_acceptance_unverified_and_late_turn() {
        for (observed, accepted, expected) in [
            (
                Ok(Search::Absent {
                    queued: Some(FIXTURE_QUEUE_ID.into()),
                }),
                false,
                DeadLetterReason::CodexAcceptedNotConsumed,
            ),
            (
                Ok(Search::Absent { queued: None }),
                true,
                DeadLetterReason::CodexAcceptedNotConsumed,
            ),
            (
                Ok(Search::Absent { queued: None }),
                false,
                DeadLetterReason::CodexAcceptanceUnverified,
            ),
            (
                Err(CodexReason::NoResponse),
                true,
                DeadLetterReason::CodexConsumptionUnverified,
            ),
            (
                Ok(Search::Consumed(Uuid::from_u128(49))),
                true,
                DeadLetterReason::CodexTurnObservedLate,
            ),
        ] {
            let directory = tempfile::tempdir().unwrap();
            let delivery = CodexDeliverer::at_home(directory.path().to_owned());
            let session: SessionId = "11111111-2222-4333-8444-555555555555".parse().unwrap();
            let target = replay_target(&session);
            let client_id = delivery.client_message_id(target.lead, target.batch);
            let mut attempt = CodexAttempt::new(&target, &session, &client_id, None, true);
            let expired = crate::now_ms() - FLEET_TURN_TIMEOUT_MS;
            attempt.fleet = Some(FleetAttempt {
                started_at_ms: expired,
                accepted: accepted
                    .then(|| FleetAcceptance::new(FIXTURE_QUEUE_ID.into(), expired, expired)),
                disposition: None,
                armed: true,
                ..FleetAttempt::new()
            });
            let marker = delivery.attempt_path(target.lead, target.batch);
            write_attempt(&marker, &attempt).unwrap();
            let mut settlement = Settlement {
                lead: target.lead.into(),
                batch: target.batch,
                action: SettleAction::Renew(PENDING_RENEW_LEASE),
                why: String::new(),
                notice: None,
                dead_letter_reason: None,
            };
            delivery.settle_fleet(&mut settlement, &attempt, &session, &marker, observed);
            assert_eq!(settlement.action, SettleAction::DeadLetter);
            assert_eq!(settlement.dead_letter_reason, Some(expected));
            let decision = delivery.settle().remove(0);
            if matches!(decision.action, SettleAction::RecordFleetAcceptance { .. }) {
                delivery.applied(&decision, &Ok(1));
            }
            assert_eq!(delivery.settle()[0].dead_letter_reason, Some(expected));
        }
        let digest: [u8; 32] = Sha256::digest(b"Fleet assignment").into();
        assert!(!native_user_message(
            &serde_json::json!({"type":"toolCall", "id":"x", "clientId":"client"}),
            "client",
            &digest
        ));
        assert!(!native_user_message(
            &serde_json::json!({"type":"userMessage", "id":"x", "clientId":"wrong"}),
            "client",
            &digest
        ));
    }

    #[test]
    #[trace("FR-075-AC-11")]
    fn fleet_lost_reply_queue_proof_and_late_receipt_survive_restart_without_holding_new_mail() {
        let directory = tempfile::tempdir().unwrap();
        let mut delivery = CodexDeliverer::at_home(directory.path().to_owned());
        delivery.search_budget = Duration::ZERO;
        fs::create_dir_all(delivery.socket_path.parent().unwrap()).unwrap();
        let session: SessionId = "11111111-2222-4333-8444-555555555555".parse().unwrap();
        let target = replay_target(&session);
        let client = delivery.client_message_id(target.lead, target.batch);
        let marker = delivery.attempt_path(target.lead, target.batch);
        let text = "original exact Fleet body";
        let input = serde_json::json!([{"type":"text","text":text,"text_elements":[]}]);
        let mut attempt = CodexAttempt::new(&target, &session, &client, None, true);
        let fleet = attempt.fleet.as_mut().unwrap();
        fleet.armed = true;
        fleet.input_sha256 = Sha256::digest(text.as_bytes()).into();
        fleet.claims.push(relay_core::delivery::DeliveryClaim {
            original_id: "native-original".into(),
            attempt_id: "native-claim".into(),
        });
        fleet.positive_cursor = Some("page-3".into());
        write_attempt(&marker, &attempt).unwrap();
        let daemon = replay_daemon_with_queue(
            UnixListener::bind(&delivery.socket_path).unwrap(),
            1,
            client.clone(),
            vec![
                serde_json::json!({"data":[], "nextCursor":"page-2"}).to_string(),
                "{\"data\":[]}".into(),
                "{\"data\":[]}".into(),
            ],
            serde_json::json!({"data":[{"id":FIXTURE_QUEUE_ID, "clientUserMessageId":client, "input":input}]}),
        );
        let queue_observed = delivery.settle().remove(0);
        assert!(matches!(
            queue_observed.action,
            SettleAction::RecordFleetAcceptance { .. }
        ));
        delivery.applied(&queue_observed, &Ok(1));
        let calls = daemon.join().unwrap();
        assert_eq!(
            history_cursors(&calls),
            [Some("page-3"), None],
            "positive cursor discovery cannot replace a fresh head"
        );
        let mut durable = delivery.read_pending_attempt(&marker).unwrap();
        let accepted = durable.fleet.as_mut().unwrap().accepted.as_mut().unwrap();
        assert_eq!(accepted.queued_id, FIXTURE_QUEUE_ID);
        accepted.at_ms = crate::now_ms() - FLEET_TURN_TIMEOUT_MS;
        replace_attempt(&marker, &durable).unwrap();
        fs::remove_file(&delivery.socket_path).unwrap();
        drop(delivery);

        let restarted = CodexDeliverer::at_home(directory.path().to_owned());
        let daemon = replay_daemon_with_queue(
            UnixListener::bind(&restarted.socket_path).unwrap(),
            1,
            client.clone(),
            vec![serde_json::json!({"data":[]}).to_string(); 2],
            serde_json::json!({"data":[]}),
        );
        let expired = restarted.settle().remove(0);
        assert_eq!(
            expired.dead_letter_reason,
            Some(DeadLetterReason::CodexAcceptedNotConsumed)
        );
        restarted.applied(&expired, &Ok(1));
        assert!(!restarted.holds(target.lead, target.session));
        assert!(marker.with_extension("late").exists());
        assert!(!methods(&daemon.join().unwrap()).contains(&"thread/queue/add"));
        fs::remove_file(&restarted.socket_path).unwrap();
        drop(restarted);

        let restarted = CodexDeliverer::at_home(directory.path().to_owned());
        let turn = "22222222-2222-4333-8444-666666666666";
        let daemon = replay_daemon_with_queue(
            UnixListener::bind(&restarted.socket_path).unwrap(), 2, client.clone(),
            vec![serde_json::json!({"data":[{"id":turn, "items":[{
                "id":"native-item", "type":"userMessage", "clientId":"RELAY_CLIENT_ID", "content":input
            }]}]}).to_string()], serde_json::json!({"data":[]}),
        );
        let new = BatchTarget {
            batch: BatchId::new(target.batch.get() + 1),
            ..target
        };
        assert!(restarted.deliver(&new, "unrelated mail").is_ok());
        let late = restarted.settle_late_fleet().unwrap();
        let SettleAction::RecordLateFleetTurn(native) = late.action else {
            panic!("missing late native consumption")
        };
        assert_eq!(native.session.to_string(), session.as_str());
        assert_eq!(native.turn.to_string(), turn);
        assert_eq!(native.client_message.to_string(), client);
        assert!(native.first_observed_at_ms > 0);
        assert_eq!(
            restarted.fleet_settlement(&late).unwrap().claims,
            durable.fleet.unwrap().claims
        );
        restarted.applied(&late, &Ok(1));
        assert!(!marker.with_extension("late").exists());
        let calls = daemon.join().unwrap();
        let adds: Vec<_> = calls
            .iter()
            .filter(|call| call["method"] == "thread/queue/add")
            .collect();
        assert_eq!(adds.len(), 1);
        assert_ne!(adds[0]["params"]["clientUserMessageId"], client);
    }

    #[test]
    #[trace("FR-075-AC-11")]
    fn fleet_positive_discovery_crosses_history_pages_without_claiming_absence() {
        let directory = tempfile::tempdir().unwrap();
        let mut delivery = CodexDeliverer::at_home(directory.path().to_owned());
        delivery.search_budget = Duration::ZERO;
        fs::create_dir_all(delivery.socket_path.parent().unwrap()).unwrap();
        let session: SessionId = "11111111-2222-4333-8444-555555555555".parse().unwrap();
        let target = replay_target(&session);
        let client = delivery.client_message_id(target.lead, target.batch);
        let marker = delivery
            .attempt_path(target.lead, target.batch)
            .with_extension("late");
        let mut attempt = CodexAttempt::new(&target, &session, &client, None, true);
        let fleet = attempt.fleet.as_mut().unwrap();
        fleet.armed = true;
        fleet.settled_at_ms = Some(crate::now_ms());
        fleet.input_sha256 = Sha256::digest(b"exact Fleet work").into();
        write_attempt(&marker, &attempt).unwrap();
        let turn = "22222222-2222-4333-8444-666666666666";
        let pages = vec![
            serde_json::json!({"data":[], "nextCursor":"page-2"}).to_string(),
            serde_json::json!({"data":[], "nextCursor":"page-3"}).to_string(),
            serde_json::json!({"data":[{"id":turn, "items":[{
                "id":"older-item", "type":"userMessage", "clientId":"RELAY_CLIENT_ID",
                "content":[{"type":"text", "text":"exact Fleet work", "text_elements":[]}]
            }]}]})
            .to_string(),
        ];
        let daemon = replay_daemon_with_queue(
            UnixListener::bind(&delivery.socket_path).unwrap(),
            4,
            client,
            pages,
            serde_json::json!({"data":[]}),
        );
        for cursor in ["page-2", "page-3"] {
            let mut restarted = CodexDeliverer::at_home(directory.path().to_owned());
            restarted.search_budget = Duration::ZERO;
            let durable = restarted.read_pending_attempt(&marker).unwrap();
            let search = restarted.reconcile(&session, &durable, &marker).unwrap();
            assert_eq!(
                search,
                Search::Unfinished {
                    cursor: Some(cursor.into()),
                    queued: None
                }
            );
            assert_eq!(
                restarted
                    .read_pending_attempt(&marker)
                    .unwrap()
                    .fleet
                    .unwrap()
                    .positive_cursor
                    .as_deref(),
                Some(cursor)
            );
            assert!(restarted.cursors.lock().unwrap().is_empty());
        }
        for _ in 0..2 {
            // Restart after exact observation, before the disposition reaches disk.
            let mut restarted = CodexDeliverer::at_home(directory.path().to_owned());
            restarted.search_budget = Duration::ZERO;
            let durable = restarted.read_pending_attempt(&marker).unwrap();
            assert_eq!(
                durable.fleet.as_ref().unwrap().positive_cursor.as_deref(),
                Some("page-3")
            );
            assert_eq!(
                restarted.reconcile(&session, &durable, &marker).unwrap(),
                Search::Consumed(turn.parse().unwrap())
            );
        }
        assert_eq!(
            history_cursors(&daemon.join().unwrap()),
            [None, Some("page-2"), None, Some("page-3"), Some("page-3")]
        );
    }

    #[test]
    #[trace("FR-075-AC-11")]
    fn late_fleet_cursor_visits_every_marker_past_active_attempt_limit() {
        let directory = tempfile::tempdir().unwrap();
        let delivery = CodexDeliverer::at_home(directory.path().to_owned());
        let session: SessionId = "11111111-2222-4333-8444-555555555555".parse().unwrap();
        let count = (MAX_PENDING_ATTEMPTS + 2) as u64;
        for index in 0..count {
            let target = BatchTarget {
                batch: BatchId::new(index + 1),
                ..replay_target(&session)
            };
            let id = delivery.client_message_id(target.lead, target.batch);
            let mut attempt = CodexAttempt::new(&target, &session, &id, None, true);
            let fleet = attempt.fleet.as_mut().unwrap();
            fleet.armed = true;
            fleet.settled_at_ms = Some(crate::now_ms());
            fleet.disposition = Some(FleetDisposition::AcceptedNotConsumed);
            let path = delivery
                .attempt_path(target.lead, target.batch)
                .with_extension("late");
            write_attempt(&path, &attempt).unwrap();
        }
        let seen: std::collections::BTreeSet<_> = (0..count)
            .map(|_| delivery.next_late_attempt().unwrap().1.batch)
            .collect();
        assert_eq!(seen, (1..=count).collect());
        assert!(delivery.next_late_attempt().is_none());
        assert!(delivery.next_late_attempt().is_some());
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
            &CodexAttempt::new(target, session, &client_id, None, false),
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

        assert!(delivery.deliver(&target, "wake up").is_ok());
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
        assert!(!delivery.holds("lead-replay", None));

        let session: SessionId = "11111111-2222-4333-8444-555555555555".parse().unwrap();
        let following = BatchTarget {
            batch: BatchId::new(934),
            ..replay_target(&session)
        };
        assert!(delivery.deliver(&following, "redelivered mail").is_ok());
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
        assert!(delivery.holds("lead-replay", None));
        drop(delivery);
        let log = daemon.join().unwrap();
        assert!(!methods(&log).contains(&"thread/queue/add"));
    }
}
