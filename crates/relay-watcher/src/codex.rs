// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Agent-IX
//! Delivery to Codex through its local app-server control socket.
//!
//! The daemon owns the durable queue and wakes loaded idle threads. The watcher
//! never resumes or loads a thread; it addresses only the verified session id
//! supplied by Herdr.

use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::{fs, io::Write};
use std::{
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    sync::Arc,
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

use ix_trace_rs::implements;
use relay_core::codex_status::{CodexCode, CodexStatus};

#[derive(Debug, thiserror::Error)]
#[error("{code:?}: {source}")]
struct CodexError {
    code: CodexCode,
    #[source]
    source: Box<dyn std::error::Error + Send + Sync>,
}

use relay_core::{BatchId, SessionId};
use serde::{Deserialize, Serialize};

mod wire;
use serde_json::Value;
use tungstenite::{
    Message, WebSocket, client::IntoClientRequest, client::client_with_config,
    protocol::WebSocketConfig,
};
use uuid::Uuid;
use wire::{
    ClientCapabilities, ClientInfo, InitializeParams, InitializeResult, QueueAddParams,
    QueueAddResult, QueueInput, RowsResult, RpcRequest, RpcResponse, ThreadParams,
};

use crate::deliver::{BatchTarget, DeliverError, SettleAction, Settlement};

const RPC_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_FRAME_BYTES: usize = 1024 * 1024;
const HISTORY_LIMIT: u32 = 100;
const HISTORY_PAGES: usize = 2;
const MAX_PENDING_ATTEMPTS: usize = 256;
const MAX_RECONCILE_PER_TICK: usize = 1;
const PENDING_RENEW_LEASE: Duration = Duration::from_secs(120);
const CLIENT_NAMESPACE: Uuid = Uuid::from_u128(0x66d7_0f4d_a9d4_4d34_9dce_2d7f_11e3_a508);

/// Native Codex app-server transport. Its endpoint follows this process's
/// `CODEX_HOME`, or the standard `~/.codex` directory.
#[derive(Debug, Clone)]
pub(crate) struct CodexDeliverer {
    socket_path: PathBuf,
    state_dir: PathBuf,
    next_reconcile: Arc<AtomicUsize>,
    next_health_ms: Arc<std::sync::atomic::AtomicI64>,
    observations: Arc<std::sync::Mutex<std::collections::BTreeMap<String, CodexCode>>>,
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
        Ok(Self {
            socket_path: home
                .join("app-server-control")
                .join("app-server-control.sock"),
            state_dir,
            next_reconcile: Arc::new(AtomicUsize::new(0)),
            next_health_ms: Arc::new(std::sync::atomic::AtomicI64::new(0)),
            observations: Arc::default(),
        })
    }

    /// Creates a transport for tests and callers with a known Codex home.
    #[cfg(test)]
    fn at_home(home: PathBuf) -> Self {
        Self {
            socket_path: home
                .join("app-server-control")
                .join("app-server-control.sock"),
            state_dir: home.join("ix-relay-state"),
            observations: Arc::default(),
            next_health_ms: Arc::new(std::sync::atomic::AtomicI64::new(0)),
            next_reconcile: Arc::new(AtomicUsize::new(0)),
        }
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
        match self.connect() {
            Ok(mut socket) => match initialize(&mut socket) {
                Ok(()) => self.report(CodexCode::Ready, None),
                Err(_) => self.report(CodexCode::ProtocolIncompatible, None),
            },
            Err(error) => self.report(error.code, None),
        }
    }

    #[implements("FR-075-AC-6")]
    fn report(&self, code: CodexCode, session: Option<&SessionId>) {
        let mut observations = self
            .observations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(session) = session {
            if observations.len() >= MAX_PENDING_ATTEMPTS
                && !observations.contains_key(session.as_str())
            {
                observations.pop_first();
            }
            observations.insert(session.to_string(), code);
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
        let result = self.submit(target, text);
        let code = match &result {
            Ok(()) => CodexCode::Queued,
            Err(DeliverError::Ambiguous(_)) => CodexCode::AcceptanceUnknown,
            Err(_) => return result,
        };
        self.report(code, target.session);
        result
    }

    /// Enqueues one rendered batch on the exact Codex thread. A stable client
    /// id derived from the relay batch lets the watcher recognize an accepted
    /// copy after it has left the queue and entered thread history.
    #[implements("FR-075-AC-2", "FR-075-AC-3", "FR-075-AC-4")]
    fn submit(&self, target: &BatchTarget<'_>, text: &str) -> Result<(), DeliverError> {
        let session = target.session.ok_or_else(|| {
            DeliverError::NotSent("Codex registration has no verified session id".to_owned())
        })?;
        let client_id = client_message_id(target.lead, target.batch);
        let marker = self.attempt_path(target.lead, target.batch);
        let prior_attempt =
            read_attempt(&marker, target, session, &client_id).map_err(DeliverError::Ambiguous)?;
        if !prior_attempt
            && self
                .pending_attempts()
                .iter()
                .any(|(_, attempt)| attempt.lead == target.lead)
        {
            return Err(DeliverError::Ambiguous(
                "another Codex batch for this lead still needs reconciliation".into(),
            ));
        }
        if !prior_attempt && self.pending_attempts().len() >= MAX_PENDING_ATTEMPTS {
            return Err(DeliverError::NotSent(
                "Codex reconciliation state reached its pending-batch limit".into(),
            ));
        }
        let mut socket = self.connect().map_err(|why| {
            self.report(why.code, target.session);
            if prior_attempt {
                DeliverError::Ambiguous(format!(
                    "Codex app-server unavailable after a prior attempt: {why}"
                ))
            } else {
                DeliverError::NotSent(why.to_string())
            }
        })?;
        initialize(&mut socket).map_err(|why| {
            self.report(CodexCode::ProtocolIncompatible, target.session);
            if prior_attempt {
                DeliverError::Ambiguous(format!(
                    "Codex app-server unavailable after a prior attempt: {why}"
                ))
            } else {
                DeliverError::NotSent(why)
            }
        })?;

        match find_existing(&mut socket, session, &client_id) {
            Ok(true) => return Ok(()),
            Ok(false) if prior_attempt => {
                return Err(DeliverError::Ambiguous(
                    "a previous Codex queue attempt is not yet visible in queue or history".into(),
                ));
            }
            Ok(false) => {}
            Err(ProbeError::BeforeSend(why)) if prior_attempt => {
                return Err(DeliverError::Ambiguous(format!(
                    "cannot reconcile a previous Codex queue attempt: {why}"
                )));
            }
            Err(ProbeError::BeforeSend(why)) => {
                self.report(CodexCode::Rejected, target.session);
                return Err(DeliverError::NotSent(why));
            }
        }

        if let Err(why) = write_attempt(&marker, target, session, &client_id) {
            return match read_attempt(&marker, target, session, &client_id) {
                Ok(true) | Err(_) => Err(DeliverError::Ambiguous(why)),
                Ok(false) => Err(DeliverError::NotSent(why)),
            };
        }

        let request = QueueAddParams {
            thread_id: session.as_str(),
            input: [QueueInput::Text {
                text,
                text_elements: [],
            }],
            client_user_message_id: &client_id,
        };
        match rpc::<_, QueueAddResult>(&mut socket, "thread/queue/add", &request) {
            Ok(result)
                if result.queued_submission.client_user_message_id == client_id
                    && !result.queued_submission.id.is_empty() =>
            {
                Ok(())
            }
            Ok(_) => Err(DeliverError::Ambiguous(
                "Codex app-server accepted a queue item with an unexpected client id".into(),
            )),
            Err(RpcError::Rejected(why)) => match remove_attempt(&marker) {
                Ok(()) => {
                    self.report(CodexCode::Rejected, target.session);
                    Err(DeliverError::NotSent(why))
                }
                Err(error) => Err(DeliverError::Ambiguous(format!(
                    "Codex rejected the queue item but its attempt record could not be cleared: {error}"
                ))),
            },
            Err(RpcError::Uncertain(why)) => Err(DeliverError::Ambiguous(why)),
        }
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
            self.report(CodexCode::Queued, target.session);
        }
    }

    pub(crate) fn holds(&self, lead: &str, _session: Option<&SessionId>) -> bool {
        self.pending_attempts()
            .iter()
            .any(|(_, attempt)| attempt.lead == lead)
    }

    #[implements("FR-075-AC-3")]
    pub(crate) fn settle(&self) -> Vec<Settlement> {
        let attempts = self.pending_attempts();
        if attempts.is_empty() {
            self.health();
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
            let (_, attempt) = &attempts[index];
            let Ok(session) = attempt.session.parse::<SessionId>() else {
                continue;
            };
            let Some(settlement) = settlements.get_mut(index) else {
                continue;
            };
            if let Ok(mut socket) = self.connect()
                && initialize(&mut socket).is_ok()
                && matches!(
                    find_existing(&mut socket, &session, &attempt.client_message_id),
                    Ok(true)
                )
            {
                self.report(CodexCode::Queued, Some(&session));
                settlement.action = SettleAction::AckQueued;
                settlement.why = "Codex queue/history confirms the batch was accepted".into();
            }
        }
        settlements
    }

    #[implements("FR-075-AC-3")]
    pub(crate) fn applied(&self, settlement: &Settlement, result: &Result<usize, String>) {
        if settlement.action == SettleAction::AckQueued && matches!(result, Ok(moved) if *moved > 0)
        {
            let _ = remove_attempt(&self.attempt_path(&settlement.lead, settlement.batch));
        }
    }

    fn connect(&self) -> Result<WebSocket<UnixStream>, CodexError> {
        let stream = UnixStream::connect(&self.socket_path).map_err(|error| {
            let code = if error.kind() == std::io::ErrorKind::NotFound {
                CodexCode::EndpointMissing
            } else {
                CodexCode::ConnectionFailed
            };
            self.report(code, None);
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
            .join(format!("{}.json", client_message_id(lead, batch)))
    }

    fn pending_attempts(&self) -> Vec<(PathBuf, CodexAttempt)> {
        let dir = self.state_dir.join("codex");
        let Ok(metadata) = fs::symlink_metadata(&dir) else {
            return Vec::new();
        };
        if !metadata.is_dir()
            || metadata.uid() != nix::unistd::geteuid().as_raw()
            || metadata.permissions().mode() & 0o077 != 0
        {
            return Vec::new();
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            return Vec::new();
        };
        entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "json")
            })
            .take(MAX_PENDING_ATTEMPTS)
            .filter_map(|path| read_pending_attempt(&path).map(|attempt| (path, attempt)))
            .collect()
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CodexAttempt {
    lead: String,
    batch: u64,
    session: String,
    client_message_id: String,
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
        || metadata.len() > 4096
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

fn read_pending_attempt(path: &Path) -> Option<CodexAttempt> {
    let metadata = fs::symlink_metadata(path).ok()?;
    if !metadata.file_type().is_file()
        || metadata.uid() != nix::unistd::geteuid().as_raw()
        || metadata.permissions().mode() & 0o077 != 0
        || metadata.len() > 4096
    {
        return None;
    }
    let attempt: CodexAttempt = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    let expected = format!(
        "{}.json",
        client_message_id(&attempt.lead, BatchId::new(attempt.batch))
    );
    (path.file_name()?.to_str()? == expected).then_some(attempt)
}

fn write_attempt(
    path: &std::path::Path,
    target: &BatchTarget<'_>,
    session: &SessionId,
    client_id: &str,
) -> Result<(), String> {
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
    let attempt = CodexAttempt {
        lead: target.lead.to_owned(),
        batch: target.batch.get(),
        session: session.as_str().to_owned(),
        client_message_id: client_id.to_owned(),
    };
    let bytes = serde_json::to_vec(&attempt)
        .map_err(|error| format!("cannot encode Codex attempt record: {error}"))?;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|error| format!("cannot create Codex attempt record: {error}"))?;
    file.write_all(&bytes)
        .and_then(|()| file.sync_all())
        .map_err(|error| format!("cannot persist Codex attempt record: {error}"))
}

fn remove_attempt(path: &std::path::Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("cannot remove Codex attempt record: {error}")),
    }
}

#[derive(Debug)]
enum ProbeError {
    BeforeSend(String),
}

#[implements("FR-075-AC-7")]
fn initialize(socket: &mut WebSocket<UnixStream>) -> Result<(), String> {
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
    rpc::<_, InitializeResult>(socket, "initialize", &params).map_err(|error| error.to_string())?;
    socket
        .send(Message::Text(
            serde_json::json!({"method":"initialized"})
                .to_string()
                .into(),
        ))
        .map_err(|error| format!("Codex app-server initialize notification failed: {error}"))
}

#[implements("FR-075-AC-3")]
fn find_existing(
    socket: &mut WebSocket<UnixStream>,
    session: &SessionId,
    client_id: &str,
) -> Result<bool, ProbeError> {
    let queue: RowsResult = rpc(
        socket,
        "thread/queue/list",
        &ThreadParams {
            thread_id: session.as_str(),
            limit: HISTORY_LIMIT,
            items_view: None,
            cursor: None,
        },
    )
    .map_err(|error| ProbeError::BeforeSend(error.to_string()))?;
    if queue
        .data
        .iter()
        .any(|entry| has_client_message_id(entry, client_id))
    {
        return Ok(true);
    }

    let mut cursor: Option<String> = None;
    for _ in 0..HISTORY_PAGES {
        let params = ThreadParams {
            thread_id: session.as_str(),
            limit: HISTORY_LIMIT,
            items_view: Some("summary"),
            cursor: cursor.as_deref(),
        };
        let page: RowsResult = rpc(socket, "thread/turns/list", &params)
            .map_err(|error| ProbeError::BeforeSend(error.to_string()))?;
        if page
            .data
            .iter()
            .any(|entry| has_client_message_id(entry, client_id))
        {
            return Ok(true);
        }
        cursor = page.next_cursor;
        if cursor.is_none() {
            return Ok(false);
        }
    }
    Err(ProbeError::BeforeSend(
        "Codex history exceeded the reconciliation page limit; refusing an unverified send".into(),
    ))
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

fn rpc<P: Serialize, T: for<'de> Deserialize<'de>>(
    socket: &mut WebSocket<UnixStream>,
    method: &str,
    params: &P,
) -> Result<T, RpcError> {
    let body = serde_json::to_string(&RpcRequest {
        id: 1,
        method,
        params,
    })
    .map_err(|error| RpcError::Rejected(format!("cannot encode app-server request: {error}")))?;
    socket.send(Message::Text(body.into())).map_err(|error| {
        RpcError::Uncertain(format!("cannot write app-server request: {error}"))
    })?;
    let deadline = std::time::Instant::now() + RPC_TIMEOUT;
    loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return Err(RpcError::Uncertain("RPC deadline expired".into()));
        }
        socket
            .get_mut()
            .set_read_timeout(Some(remaining))
            .map_err(|error| RpcError::Uncertain(error.to_string()))?;
        let message = socket.read().map_err(|error| {
            RpcError::Uncertain(format!("app-server response was interrupted: {error}"))
        })?;
        match message {
            Message::Text(text) => {
                let value: Value = serde_json::from_str(text.as_str()).map_err(|error| {
                    RpcError::Uncertain(format!("app-server returned malformed JSON: {error}"))
                })?;
                if value.get("id").and_then(Value::as_u64) != Some(1) {
                    continue;
                }
                let response: RpcResponse<T> = serde_json::from_value(value).map_err(|error| {
                    RpcError::Uncertain(format!("app-server response shape changed: {error}"))
                })?;
                if let Some(error) = response.error {
                    return Err(RpcError::Rejected(error.message));
                }
                return response
                    .result
                    .ok_or_else(|| RpcError::Uncertain("app-server omitted result".into()));
            }
            Message::Ping(data) => socket
                .send(Message::Pong(data))
                .map_err(|error| RpcError::Uncertain(error.to_string()))?,
            Message::Close(_) => {
                return Err(RpcError::Uncertain(
                    "app-server closed the WebSocket".into(),
                ));
            }
            Message::Binary(_) | Message::Pong(_) | Message::Frame(_) => {}
        }
    }
}

#[derive(Debug, thiserror::Error)]
enum RpcError {
    #[error("app-server rejected request: {0}")]
    Rejected(String),
    #[error("app-server acceptance unknown: {0}")]
    Uncertain(String),
}

fn client_message_id(lead: &str, batch: BatchId) -> String {
    Uuid::new_v5(
        &CLIENT_NAMESPACE,
        format!("{lead}:{}", batch.get()).as_bytes(),
    )
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deliver::Deliverer;
    use ix_trace_rs::trace;
    use std::{os::unix::net::UnixListener, thread};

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

            let queue = request(&mut socket);
            assert_eq!(queue["method"], "thread/queue/list");
            assert_eq!(queue["params"]["threadId"], server_session.as_str());
            respond(
                &mut socket,
                1,
                serde_json::json!({"data":[],"nextCursor":null}),
            );

            let history = request(&mut socket);
            assert_eq!(history["method"], "thread/turns/list");
            assert_eq!(history["params"]["itemsView"], "summary");
            respond(
                &mut socket,
                1,
                serde_json::json!({"data":[],"nextCursor":null}),
            );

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
        write_attempt(&marker, &target, &session, &client_id).unwrap();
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
        write_attempt(&marker, &target, &session, &client_id).unwrap();
        drop(original);
        let restarted = CodexDeliverer::at_home(dir.path().to_owned());
        restarted.report(CodexCode::AcceptanceUnknown, Some(&session));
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
            restarted.observations.lock().unwrap().get(session.as_str()),
            Some(&CodexCode::Queued)
        );
        server.join().unwrap();
    }
}
