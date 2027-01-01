// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Disposable Linux/OpenShell qualification with a synthetic Responses provider.
//!
//! `relay-managed-qualification run CONFIG.json` provisions only run-owned resources.
//! `run-acceptance CONFIG.json` checks send/reply and stopped-sandbox acceptance only.
//! `fixture RUN_ID` serves the image-local HTTPS model without contacting a provider.
//! The run config is owner-private JSON; every executable and OCI input is explicit.

#![forbid(unsafe_code)]

use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io::{BufReader, Read, Write},
    net::{SocketAddr, TcpListener},
    num::NonZeroUsize,
    os::unix::{
        fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, ExitCode, Stdio},
    sync::Arc,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use ix_trace_rs::implements;
use relay_core::{
    AgentName, Message, OpenShellFixtureLaunch, OpenShellRecipient, Registration, Relay, Target,
    native_operation::{
        MAX_NATIVE_OUTPUT_BYTES, NATIVE_DIAGNOSTIC_RECORD_BYTES, NativeDeliveryDiagnostic,
        NativeOperation, NativeOutcome,
    },
    receipts::{DeliveryEvidence, OrderedReceipt, ReceiptOutcome, ReceiptRequest},
};
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[path = "qualification/native_matrix.rs"]
mod native_matrix;

const MODEL_PORT: u16 = 18465;
const MAX_BODY: usize = 2 * 1024 * 1024;
const WAIT: Duration = Duration::from_secs(90);
const FIXTURE_ROOT: &str = "/opt/relay-fixture";
const FIXTURE_CA: &str = "/sandbox/fixture-tls/ca.crt";
const NATIVE_NAMESPACE_LABEL: &str = "openshell.ai/sandbox-namespace";
const NATIVE_CODEX_HOME: &str = "/sandbox/.aidlc/codex";
const NATIVE_LOG_FILES: [&str; 5] = [
    "codex-logs.log",
    "codex-logs-legacy.log",
    "codex-tui.log",
    "warmup-history-native.stderr",
    "warmup-history-rpc.jsonl",
];

#[derive(Debug, thiserror::Error)]
enum Error {
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Relay: {0}")]
    Relay(#[from] relay_core::Error),
    #[error("Redis: {0}")]
    Redis(#[from] redis::RedisError),
    #[error("TLS: {0}")]
    Tls(#[from] rustls::Error),
    #[error("owned process group: {0}")]
    Process(#[from] nix::errno::Errno),
    #[error("invalid qualification input: {0}")]
    Input(&'static str),
    #[error("qualification assertion failed: {0}")]
    Assertion(&'static str),
    #[error("command {name} failed; see retained stdout/stderr (status {status:?})")]
    Command { name: String, status: Option<i32> },
    #[error("command {0} exceeded its bound; see retained output")]
    Timeout(String),
    #[error(
        "native {method} RPC channel closed; child_exited={child_exited}, exit_code={exit_code:?}; see retained native diagnostics"
    )]
    NativeRpcClosed {
        method: String,
        child_exited: bool,
        exit_code: Option<i32>,
    },
}

type Result<T> = std::result::Result<T, Error>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    run_id: String,
    evidence_dir: PathBuf,
    redis_url: String,
    redis_container: String,
    network: String,
    prefix: String,
    gateway: String,
    gateway_port: u16,
    gateway_image: String,
    sandbox_runtime_image: String,
    supervisor_image: String,
    base_image: String,
    docker: PathBuf,
    openssl: PathBuf,
    openshell: PathBuf,
    codex: PathBuf,
    watcher: PathBuf,
    agent_msg: PathBuf,
    herdr: PathBuf,
    launcher: PathBuf,
    source_revision: String,
    codex_version: String,
}

#[derive(Serialize)]
struct RunSummary<'a> {
    schema: u8,
    run_id: &'a str,
    source_revision: &'a str,
    model: &'static str,
    platform: &'static str,
    qualification_mode: &'static str,
    native_result: &'a str,
    herdr_control: &'static str,
    macos: &'static str,
    cleanup_errors: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum QualificationMode {
    Extended,
    Acceptance,
}

impl QualificationMode {
    fn from_command(command: &OsStr) -> Option<Self> {
        if command == "run" {
            Some(Self::Extended)
        } else if command == "run-acceptance" {
            Some(Self::Acceptance)
        } else {
            None
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Extended => "extended",
            Self::Acceptance => "send_reply_and_stopped_sandbox",
        }
    }

    fn herdr_control(self, passed: bool) -> &'static str {
        match (self, passed) {
            (Self::Acceptance, _) => "not run; outside send/reply and stopped-sandbox acceptance",
            (Self::Extended, true) => "observed ordinary CLI send and native hook consumption",
            (Self::Extended, false) => "failed_or_incomplete; inspect retained evidence",
        }
    }
}

struct Lab {
    config: Config,
    sequence: usize,
    env: BTreeMap<String, String>,
    gateway_process: Option<Child>,
    watcher_process: Option<Child>,
    watcher_stderr: Vec<PathBuf>,
    native_original: Option<Message>,
    sandbox_created: bool,
    sandbox_id: Option<String>,
    native_recipient: Option<OpenShellRecipient>,
    image_created: bool,
    extraction_created: bool,
    control_created: bool,
}

fn private_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(bytes)?;
    Ok(())
}

fn save_json(path: &Path, value: &impl Serialize) -> Result<()> {
    private_write(path, &serde_json::to_vec_pretty(value)?)
}

fn now_ms() -> Result<i64> {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Error::Input("host clock predates Unix epoch"))?;
    i64::try_from(elapsed.as_millis()).map_err(|_| Error::Input("host clock overflow"))
}

fn stop_owned_group(child: &mut Child) -> Result<()> {
    if child.try_wait()?.is_none() {
        let pid =
            i32::try_from(child.id()).map_err(|_| Error::Input("owned child PID overflow"))?;
        match nix::sys::signal::killpg(
            nix::unistd::Pid::from_raw(pid),
            nix::sys::signal::Signal::SIGKILL,
        ) {
            Ok(()) | Err(nix::errno::Errno::ESRCH) => {}
            Err(error) => return Err(error.into()),
        }
    }
    child.wait()?;
    Ok(())
}

fn safe_name(value: &str, max: usize) -> bool {
    !value.is_empty()
        && value.len() <= max
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn pinned_image(value: &str) -> bool {
    value.split_once("@sha256:").is_some_and(|(name, digest)| {
        !name.is_empty() && digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

fn native_namespace_filter(gateway: &str) -> String {
    format!("label={NATIVE_NAMESPACE_LABEL}={gateway}")
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct NativeCaptureBinding {
    run_id: String,
    workload_id: String,
    recipient: OpenShellRecipient,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum NativeCaptureStatus {
    Captured,
    Absent,
    Excluded,
    Refused,
    Incomplete,
    Malformed,
    Error,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct NativeCapturedArtifact {
    source: PathBuf,
    status: NativeCaptureStatus,
    bound_thread: bool,
    artifact: Option<String>,
    original_bytes: Option<u64>,
    retained_bytes: u64,
    redacted: bool,
    withheld_records: u64,
    detail: Option<String>,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct NativeCaptureLimits {
    file_bytes: u64,
    total_bytes: u64,
    entries: usize,
    depth: usize,
}

const NATIVE_CAPTURE_LIMITS: NativeCaptureLimits = NativeCaptureLimits {
    file_bytes: 16 * 1024 * 1024,
    total_bytes: 64 * 1024 * 1024,
    entries: 256,
    depth: 8,
};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct NativeCaptureManifest {
    schema: u8,
    binding: NativeCaptureBinding,
    diagnostics_only: bool,
    capture_complete: bool,
    limits: NativeCaptureLimits,
    artifacts: Vec<NativeCapturedArtifact>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct WatcherDiagnosticBinding {
    operation: String,
    attempt_id: u64,
    original_id: String,
    recipient: OpenShellRecipient,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct WatcherDiagnosticCapture {
    run_id: String,
    diagnostics_only: bool,
    status: NativeCaptureStatus,
    bindings: Vec<WatcherDiagnosticBinding>,
    records: Vec<NativeDeliveryDiagnostic>,
    withheld_records: u64,
}

#[implements("FR-19430-AC-2", "FR-19430-AC-4")]
fn watcher_diagnostic_bindings(
    operations: &[NativeOperation],
    recipient: &OpenShellRecipient,
    original: &Message,
) -> Result<Vec<WatcherDiagnosticBinding>> {
    let machine = recipient.validate()?.server().parse()?;
    let session = recipient.thread_id.parse()?;
    let lead = AgentName::for_session(&machine, &session);
    let mut bindings = Vec::new();
    for operation in operations {
        if operation.recipient != *recipient || operation.lead != lead {
            continue;
        }
        if let [saved] = operation.originals.as_slice()
            && saved.message == *original
        {
            bindings.push(WatcherDiagnosticBinding {
                operation: operation.key(),
                attempt_id: operation.attempt_id,
                original_id: saved.original_id.clone(),
                recipient: recipient.clone(),
            });
        }
    }
    if bindings.len() > 1 {
        return Err(Error::Assertion(
            "ambiguous watcher diagnostic original binding",
        ));
    }
    Ok(bindings)
}

#[implements("FR-19430-AC-4")]
fn capture_watcher_diagnostics(
    run_id: &str,
    paths: &[PathBuf],
    bindings: Vec<WatcherDiagnosticBinding>,
) -> Result<WatcherDiagnosticCapture> {
    let mut capture = WatcherDiagnosticCapture {
        run_id: run_id.into(),
        diagnostics_only: true,
        status: NativeCaptureStatus::Absent,
        bindings,
        records: Vec::new(),
        withheld_records: 0,
    };
    if capture.bindings.is_empty() {
        return Ok(capture);
    }
    let mut remaining = MAX_NATIVE_OUTPUT_BYTES;
    for path in paths {
        native_evidence_home_is_unlinked(
            path.parent()
                .ok_or(Error::Input("watcher log parent absent"))?,
        )?;
        let descriptor = rustix::fs::open(
            path,
            rustix::fs::OFlags::RDONLY
                | rustix::fs::OFlags::NOFOLLOW
                | rustix::fs::OFlags::NONBLOCK
                | rustix::fs::OFlags::CLOEXEC,
            rustix::fs::Mode::empty(),
        )
        .map_err(std::io::Error::from)?;
        let file = File::from(descriptor);
        let metadata = file.metadata()?;
        if !metadata.is_file()
            || metadata.uid() != nix::unistd::geteuid().as_raw()
            || metadata.permissions().mode() & 0o077 != 0
        {
            return Err(Error::Input("watcher diagnostic file authority refused"));
        }
        let mut bytes = Vec::new();
        file.take(
            u64::try_from(remaining).map_err(|_| Error::Input("diagnostic limit overflow"))? + 1,
        )
        .read_to_end(&mut bytes)?;
        if bytes.len() > remaining {
            return Err(Error::Input("watcher diagnostic total bound exceeded"));
        }
        remaining -= bytes.len();
        for line in bytes.split_inclusive(|byte| *byte == b'\n') {
            if !line.ends_with(b"\n") || line.len() > NATIVE_DIAGNOSTIC_RECORD_BYTES {
                return Err(Error::Input(
                    "partial or oversized watcher diagnostic record",
                ));
            }
            let text = std::str::from_utf8(line)
                .map_err(|_| Error::Input("watcher diagnostic is not UTF-8"))?;
            let Some(record) = NativeDeliveryDiagnostic::from_log_line(text)? else {
                continue;
            };
            if !capture.bindings.iter().any(|binding| {
                binding.operation == record.operation && binding.attempt_id == record.attempt_id
            }) {
                continue;
            }
            let mut encoded = serde_json::to_vec(&record)?;
            encoded.push(b'\n');
            let (_, withheld) = redact_native_records(&encoded);
            capture.withheld_records += withheld;
            if withheld == 0 {
                if capture.records.len() >= 128 {
                    return Err(Error::Input("watcher diagnostic record count exceeded"));
                }
                capture.records.push(record);
            }
        }
    }
    capture.status = if capture.records.is_empty() {
        NativeCaptureStatus::Absent
    } else {
        NativeCaptureStatus::Captured
    };
    if serde_json::to_vec(&capture)?.len() > MAX_NATIVE_OUTPUT_BYTES {
        return Err(Error::Input("retained watcher diagnostic bound exceeded"));
    }
    Ok(capture)
}

#[implements("FR-19430-AC-4")]
fn cleanup_with_diagnostics<T>(
    state: &mut T,
    stop: impl FnOnce(&mut T) -> Result<()>,
    capture: impl FnOnce(&mut T, bool) -> Result<()>,
    dispose: impl FnOnce(&mut T) -> Vec<String>,
) -> Vec<String> {
    let mut errors = Vec::new();
    let stopped = match stop(state) {
        Ok(()) => true,
        Err(error) => {
            errors.push(error.to_string());
            false
        }
    };
    if capture(state, stopped).is_err() {
        errors.push("watcher diagnostic retention failed; inspect typed capture".into());
    }
    errors.extend(dispose(state));
    errors
}

#[implements("FR-19430-AC-2", "FR-19430-AC-4")]
fn classify_native_transcript(
    bytes: &[u8],
    thread: &str,
    truncated: bool,
) -> (NativeCaptureStatus, bool, Option<String>) {
    let Some(end) = bytes.iter().position(|byte| *byte == b'\n') else {
        return (
            NativeCaptureStatus::Incomplete,
            false,
            Some("session metadata is incomplete; content withheld".into()),
        );
    };
    let meta: Value = match serde_json::from_slice(&bytes[..end]) {
        Ok(meta) => meta,
        Err(error) => {
            return (
                NativeCaptureStatus::Malformed,
                false,
                Some(format!(
                    "session metadata unreadable; content withheld: {error}"
                )),
            );
        }
    };
    if meta["type"] != "session_meta"
        || meta["payload"]["id"] != thread
        || meta["payload"]["session_id"] != thread
    {
        return (
            NativeCaptureStatus::Excluded,
            false,
            Some(format!(
                "content withheld: session_meta={}, id_present={}, session_id_present={}, id_matches={}, session_id_matches={}",
                meta["type"] == "session_meta",
                meta["payload"]["id"].is_string(),
                meta["payload"]["session_id"].is_string(),
                meta["payload"]["id"] == thread,
                meta["payload"]["session_id"] == thread
            )),
        );
    }
    let mut malformed = None;
    for line in bytes[end + 1..]
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
    {
        match serde_json::from_slice::<Value>(line) {
            Ok(record) if record["type"] == "session_meta" => {
                return (
                    NativeCaptureStatus::Refused,
                    false,
                    Some("repeated/conflicting session metadata; content withheld".into()),
                );
            }
            Ok(_) => {}
            Err(error) => malformed = Some(error.to_string()),
        }
    }
    if truncated || !bytes.ends_with(b"\n") {
        return (
            NativeCaptureStatus::Incomplete,
            true,
            Some("bounded or still-partial original-thread artifact".into()),
        );
    }
    if let Some(error) = malformed {
        return (
            NativeCaptureStatus::Malformed,
            true,
            Some(format!("malformed original-thread record: {error}")),
        );
    }
    (NativeCaptureStatus::Captured, true, None)
}

fn native_evidence_home_is_unlinked(home: &Path) -> Result<()> {
    let mut current = PathBuf::new();
    for component in home.components() {
        current.push(component.as_os_str());
        if fs::symlink_metadata(&current)?.file_type().is_symlink() {
            return Err(Error::Input("linked native evidence home; not followed"));
        }
    }
    Ok(())
}

fn native_record_is_sensitive(text: &str) -> bool {
    fn sensitive_text(text: &str) -> bool {
        let lower = text.to_ascii_lowercase();
        if [
            "synthetic-",
            "auth",
            "bearer",
            "password",
            "credential",
            "login",
            "cookie",
            "api_key",
            "api-key",
            "api key",
            "apikey",
            "token",
            "secret",
            "private key",
            "environment",
            "env dump",
            "env_dump",
            "env:",
            "sk-",
            "ghp_",
            "xoxb-",
        ]
        .iter()
        .any(|marker| lower.contains(marker))
        {
            return true;
        }
        if text.split_ascii_whitespace().any(|word| {
            word.trim_matches(&['\'', '"', '[', ']', '{', '}', '(', ')'][..])
                .split_once('=')
                .is_some_and(|(key, _)| {
                    !key.is_empty()
                        && key
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
                        && key.bytes().any(|byte| byte.is_ascii_alphabetic())
                })
        }) {
            return true;
        }
        lower
            .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '.' | '-' | '_'))
            .any(|part| part.starts_with("eyj"))
    }
    fn sensitive_value(value: &Value) -> bool {
        match value {
            Value::Object(fields) => fields.iter().any(|(key, value)| {
                let key: String = key
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric())
                    .map(|c| c.to_ascii_lowercase())
                    .collect();
                key.contains("auth")
                    || key.contains("credential")
                    || key.contains("password")
                    || key.contains("secret")
                    || key.contains("environ")
                    || key.ends_with("token")
                    || key.ends_with("apikey")
                    || matches!(
                        key.as_str(),
                        "env"
                            | "envvars"
                            | "envdump"
                            | "processenv"
                            | "cookie"
                            | "login"
                            | "home"
                            | "path"
                            | "user"
                            | "shell"
                            | "codexhome"
                    )
                    || sensitive_value(value)
            }),
            Value::Array(values) => values.iter().any(sensitive_value),
            Value::String(text) => sensitive_text(text),
            _ => false,
        }
    }
    match serde_json::from_str::<Value>(text) {
        Ok(value) => sensitive_value(&value),
        Err(_) if text.trim_start().starts_with(&['{', '['][..]) => true,
        Err(_) => sensitive_text(text),
    }
}

fn redact_native_records(bytes: &[u8]) -> (Vec<u8>, u64) {
    let mut output = Vec::new();
    let mut withheld = 0u64;
    for record in bytes.split_inclusive(|byte| *byte == b'\n') {
        if !record.ends_with(b"\n") {
            withheld += 1;
            output.extend_from_slice(b"{\"diagnostic_record_withheld\":\"partial_tail\"}\n");
        } else if std::str::from_utf8(record).is_ok_and(|text| !native_record_is_sensitive(text)) {
            output.extend_from_slice(record);
        } else {
            withheld += 1;
            output.extend_from_slice(
                b"{\"diagnostic_record_withheld\":\"credential_auth_environment_or_unreadable\"}\n",
            );
        }
    }
    (output, withheld)
}

#[implements("FR-19430-AC-2", "FR-19430-AC-4")]
fn capture_native_artifacts(
    home: &Path,
    output: &Path,
    binding: NativeCaptureBinding,
    limits: NativeCaptureLimits,
) -> Result<NativeCaptureManifest> {
    fs::create_dir(output)?;
    let mut observations = Vec::new();
    if let Err(error) = native_evidence_home_is_unlinked(home) {
        let status = if matches!(&error, Error::Io(io) if io.kind() == std::io::ErrorKind::NotFound)
        {
            NativeCaptureStatus::Absent
        } else {
            NativeCaptureStatus::Refused
        };
        let manifest = NativeCaptureManifest {
            schema: 1,
            binding,
            diagnostics_only: true,
            capture_complete: false,
            limits,
            artifacts: vec![NativeCapturedArtifact {
                source: home.into(),
                status,
                bound_thread: false,
                artifact: None,
                original_bytes: None,
                retained_bytes: 0,
                redacted: false,
                withheld_records: 0,
                detail: Some(error.to_string()),
            }],
        };
        save_json(&output.join("manifest.json"), &manifest)?;
        return Ok(manifest);
    }
    let mut candidates = Vec::new();
    let mut entries = 0usize;
    fn walk(
        path: &Path,
        files: &mut Vec<(PathBuf, bool)>,
        observations: &mut Vec<NativeCapturedArtifact>,
        entries: &mut usize,
        depth: usize,
        limits: NativeCaptureLimits,
    ) {
        let refusal = |source: &Path, status, detail: String| NativeCapturedArtifact {
            source: source.into(),
            status,
            bound_thread: false,
            artifact: None,
            original_bytes: None,
            retained_bytes: 0,
            redacted: false,
            withheld_records: 0,
            detail: Some(detail),
        };
        if depth > limits.depth || *entries >= limits.entries {
            observations.push(refusal(
                path,
                NativeCaptureStatus::Refused,
                "transcript selection entry/depth bound exceeded".into(),
            ));
            return;
        }
        match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                observations.push(refusal(
                    path,
                    NativeCaptureStatus::Refused,
                    "linked native evidence path; not followed".into(),
                ));
            }
            Ok(metadata) if metadata.is_dir() => match fs::read_dir(path) {
                Ok(directory) => {
                    for entry in directory {
                        if *entries >= limits.entries {
                            observations.push(refusal(
                                path,
                                NativeCaptureStatus::Refused,
                                "transcript selection entry bound exceeded".into(),
                            ));
                            break;
                        }
                        *entries += 1;
                        match entry {
                            Ok(entry) => walk(
                                &entry.path(),
                                files,
                                observations,
                                entries,
                                depth + 1,
                                limits,
                            ),
                            Err(error) => observations.push(refusal(
                                path,
                                NativeCaptureStatus::Error,
                                error.to_string(),
                            )),
                        }
                    }
                }
                Err(error) => {
                    observations.push(refusal(path, NativeCaptureStatus::Error, error.to_string()))
                }
            },
            Ok(metadata)
                if metadata.is_file()
                    && path
                        .extension()
                        .is_some_and(|extension| extension == "jsonl") =>
            {
                if files.len() >= 128 {
                    observations.push(refusal(
                        path,
                        NativeCaptureStatus::Refused,
                        "native transcript file bound exceeded".into(),
                    ));
                } else {
                    files.push((path.into(), true));
                }
            }
            Ok(_) => observations.push(refusal(
                path,
                NativeCaptureStatus::Excluded,
                "not a native JSONL transcript".into(),
            )),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                observations.push(refusal(
                    path,
                    NativeCaptureStatus::Absent,
                    "native transcript location absent".into(),
                ))
            }
            Err(error) => {
                observations.push(refusal(path, NativeCaptureStatus::Error, error.to_string()))
            }
        }
    }
    let walk_limits = NativeCaptureLimits {
        entries: limits.entries.saturating_sub(NATIVE_LOG_FILES.len()),
        ..limits
    };
    walk(
        &home.join("sessions"),
        &mut candidates,
        &mut observations,
        &mut entries,
        0,
        walk_limits,
    );
    let log_root = home.join("log");
    if fs::symlink_metadata(&log_root).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        observations.push(NativeCapturedArtifact {
            source: log_root,
            status: NativeCaptureStatus::Refused,
            bound_thread: false,
            artifact: None,
            original_bytes: None,
            retained_bytes: 0,
            redacted: false,
            withheld_records: 0,
            detail: Some("linked log directory; not followed".into()),
        });
    } else {
        for name in NATIVE_LOG_FILES {
            candidates.push((log_root.join(name), false));
        }
    }
    candidates.sort_by(|(left, left_transcript), (right, right_transcript)| {
        right_transcript
            .cmp(left_transcript)
            .then_with(|| left.cmp(right))
    });
    let mut loaded = Vec::new();
    let mut total = 0u64;
    for (path, transcript) in candidates {
        let mut observation = NativeCapturedArtifact {
            source: path.clone(),
            status: NativeCaptureStatus::Error,
            bound_thread: false,
            artifact: None,
            original_bytes: None,
            retained_bytes: 0,
            redacted: false,
            withheld_records: 0,
            detail: None,
        };
        let read = (|| {
            let metadata = fs::symlink_metadata(&path)?;
            observation.original_bytes = Some(metadata.len());
            if !metadata.is_file() {
                observation.status = NativeCaptureStatus::Refused;
                return Err(Error::Input(
                    "non-file or linked native artifact; not followed",
                ));
            }
            let remaining = limits.total_bytes.saturating_sub(total);
            let bound = limits.file_bytes.min(remaining);
            if bound == 0 {
                observation.status = NativeCaptureStatus::Refused;
                return Err(Error::Input(
                    "native evidence aggregate byte bound exceeded",
                ));
            }
            let mut bytes = Vec::new();
            File::open(&path)?.take(bound + 1).read_to_end(&mut bytes)?;
            let bound = usize::try_from(bound)
                .map_err(|_| Error::Input("native evidence bound conversion"))?;
            let truncated = bytes.len() > bound
                || metadata.len()
                    > u64::try_from(bytes.len())
                        .map_err(|_| Error::Input("native evidence length conversion"))?;
            total += u64::try_from(bytes.len().min(bound))
                .map_err(|_| Error::Input("native evidence length conversion"))?;
            if transcript {
                (
                    observation.status,
                    observation.bound_thread,
                    observation.detail,
                ) = classify_native_transcript(&bytes, &binding.recipient.thread_id, truncated);
            } else {
                observation.status = if truncated {
                    NativeCaptureStatus::Incomplete
                } else {
                    NativeCaptureStatus::Captured
                };
                observation.detail =
                    Some("workload log only; no native execution outcome inferred".into());
            }
            let (redacted, withheld) = redact_native_records(&bytes);
            observation.redacted = withheld > 0;
            observation.withheld_records = withheld;
            Ok::<_, Error>(redacted)
        })();
        match read {
            Ok(bytes) => loaded.push((observation, transcript, bytes)),
            Err(error) => {
                if observation.status != NativeCaptureStatus::Refused {
                    observation.status = NativeCaptureStatus::Error;
                }
                if let Error::Io(io) = &error
                    && io.kind() == std::io::ErrorKind::NotFound
                {
                    observation.status = NativeCaptureStatus::Absent;
                }
                observation.detail = Some(error.to_string());
                observations.push(observation);
            }
        }
    }
    let matching = loaded
        .iter()
        .filter(|(observation, transcript, _)| *transcript && observation.bound_thread)
        .count();
    let mut exported = 0u64;
    for (mut observation, transcript, bytes) in loaded {
        if transcript && observation.bound_thread && matching > 1 {
            observation.status = NativeCaptureStatus::Refused;
            observation.bound_thread = false;
            observation.detail =
                Some("multiple artifacts claim the original thread; content withheld".into());
        }
        if (!transcript || observation.bound_thread)
            && matches!(
                observation.status,
                NativeCaptureStatus::Captured
                    | NativeCaptureStatus::Malformed
                    | NativeCaptureStatus::Incomplete
            )
        {
            let text = std::str::from_utf8(&bytes)
                .map_err(|_| Error::Input("redacted native artifact is not UTF8"))?;
            let bound = usize::try_from(
                limits
                    .file_bytes
                    .min(limits.total_bytes.saturating_sub(exported)),
            )
            .map_err(|_| Error::Input("native export bound overflow"))?;
            let mut retained = bytes.len().min(bound);
            while !text.is_char_boundary(retained) {
                retained -= 1;
            }
            if retained < bytes.len() {
                observation.status = NativeCaptureStatus::Incomplete;
                observation.detail =
                    Some("redacted native evidence reached export byte bound".into());
            }
            let artifact = format!(
                "artifact-{}.{}",
                observations.len(),
                if transcript { "jsonl" } else { "log" }
            );
            private_write(&output.join(&artifact), &bytes[..retained])?;
            observation.retained_bytes = u64::try_from(retained)
                .map_err(|_| Error::Input("retained native bytes overflow"))?;
            exported += observation.retained_bytes;
            observation.artifact = Some(artifact);
        }
        observations.push(observation);
    }
    if matching == 0 {
        observations.push(NativeCapturedArtifact {
            source: home.join("sessions"),
            status: NativeCaptureStatus::Absent,
            bound_thread: false,
            artifact: None,
            original_bytes: None,
            retained_bytes: 0,
            redacted: false,
            withheld_records: 0,
            detail: Some("no artifact bound to the original registered thread".into()),
        });
    }
    let capture_complete = observations
        .iter()
        .filter(|item| item.bound_thread && item.status == NativeCaptureStatus::Captured)
        .count()
        == 1
        && !observations.iter().any(|item| {
            matches!(
                item.status,
                NativeCaptureStatus::Error
                    | NativeCaptureStatus::Refused
                    | NativeCaptureStatus::Incomplete
                    | NativeCaptureStatus::Malformed
            )
        });
    let manifest = NativeCaptureManifest {
        schema: 1,
        binding,
        diagnostics_only: true,
        capture_complete,
        limits,
        artifacts: observations,
    };
    save_json(&output.join("manifest.json"), &manifest)?;
    Ok(manifest)
}

#[implements("FR-19430-AC-2", "FR-19430-AC-4")]
fn collect_owned_native_artifacts(binding_json: &str, stage: &str) -> Result<()> {
    if binding_json.len() > 16 * 1024 || !matches!(stage, "before-stop" | "cleanup") {
        return Err(Error::Input("invalid native capture binding or stage"));
    }
    let binding: NativeCaptureBinding = serde_json::from_str(binding_json)?;
    binding.recipient.validate()?;
    if !safe_name(&binding.run_id, 12)
        || binding.workload_id.len() != 64
        || !binding
            .workload_id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
        || binding.recipient.gateway != format!("factory-relay-{}", binding.run_id)
        || binding.recipient.sandbox_name != format!("relay-{}", binding.run_id)
        || read_bounded(Path::new("/sandbox/fixture-ready"), 64)? != binding.run_id.as_bytes()
    {
        return Err(Error::Assertion(
            "native capture is not the exact run-owned fixture",
        ));
    }
    capture_native_artifacts(
        Path::new(NATIVE_CODEX_HOME),
        &PathBuf::from(format!("/sandbox/native-artifacts-{stage}")),
        binding,
        NATIVE_CAPTURE_LIMITS,
    )?;
    Ok(())
}

#[implements("FR-19430-AC-2", "FR-19430-AC-7")]
fn native_cleanup_complete(
    bytes: &[u8],
    name: &str,
    id: Option<&str>,
    elapsed: Duration,
    bound: Duration,
) -> Result<bool> {
    if elapsed >= bound {
        return Err(Error::Timeout("exact sandbox cleanup".into()));
    }
    let value: Value = serde_json::from_slice(bytes)?;
    if value["next_page_token"] != "" {
        return Err(Error::Assertion("sandbox cleanup list is incomplete"));
    }
    let sandboxes = value["sandboxes"]
        .as_array()
        .ok_or(Error::Input("sandbox cleanup list omitted sandboxes"))?;
    let mut pending = false;
    for sandbox in sandboxes {
        let current_name = sandbox["name"]
            .as_str()
            .ok_or(Error::Input("sandbox cleanup name missing"))?;
        let current_id = sandbox["id"]
            .as_str()
            .ok_or(Error::Input("sandbox cleanup immutable ID missing"))?;
        if current_name == name || id == Some(current_id) {
            if pending || current_name != name || id.is_some_and(|id| id != current_id) {
                return Err(Error::Assertion(
                    "sandbox cleanup identity changed or duplicated",
                ));
            }
            if !matches!(
                sandbox["phase"].as_str(),
                Some("Deleting" | "Ready" | "Stopped" | "Error")
            ) {
                return Err(Error::Assertion("unknown sandbox cleanup phase"));
            }
            pending = true;
        }
    }
    Ok(!pending)
}

#[implements("FR-19430-AC-2")]
fn owns_fixture_workload(
    labels: &BTreeMap<String, String>,
    run_id: &str,
    gateway: &str,
    sandbox: &str,
    sandbox_id: Option<&str>,
) -> bool {
    labels
        .get("aidlc.owner")
        .is_some_and(|owner| owner == "FACTORY-RELAY")
        && labels.get("aidlc.run").is_some_and(|run| run == run_id)
        && labels
            .get(NATIVE_NAMESPACE_LABEL)
            .is_some_and(|scope| scope == gateway)
        && labels
            .get("openshell.ai/sandbox-name")
            .is_some_and(|name| name == sandbox)
        && sandbox_id.is_none_or(|expected| {
            labels
                .get("openshell.ai/sandbox-id")
                .is_some_and(|id| id == expected)
        })
}

fn codex_package_root(binary: &Path, version: &str) -> Result<PathBuf> {
    let root = binary
        .parent()
        .and_then(Path::parent)
        .ok_or(Error::Input("Codex package root unavailable"))?;
    let manifest: Value = serde_json::from_slice(&fs::read(root.join("codex-package.json"))?)?;
    if manifest["layoutVersion"] != 1
        || manifest["version"] != version
        || manifest["target"] != "x86_64-unknown-linux-musl"
        || manifest["entrypoint"] != "bin/codex"
        || manifest["resourcesDir"] != "codex-resources"
        || manifest["pathDir"] != "codex-path"
        || binary.canonicalize()? != root.join("bin/codex").canonicalize()?
        || !root.join("bin/codex-code-mode-host").is_file()
    {
        return Err(Error::Input(
            "Codex requires its matching official Linux package layout",
        ));
    }
    Ok(root.to_owned())
}

fn copy_artifact_tree(
    source: &Path,
    target: &Path,
    depth: usize,
    files: &mut Vec<PathBuf>,
) -> Result<()> {
    if depth > 8 || files.len() >= 256 {
        return Err(Error::Input("native package artifact bound exceeded"));
    }
    fs::create_dir(target)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            return Err(Error::Input(
                "native package contains a symlink; resolve artifact source explicitly",
            ));
        }
        if kind.is_dir() {
            copy_artifact_tree(
                &entry.path(),
                &target.join(entry.file_name()),
                depth + 1,
                files,
            )?;
        } else if kind.is_file() {
            if files.len() >= 256 {
                return Err(Error::Input("native package file bound exceeded"));
            }
            fs::copy(entry.path(), target.join(entry.file_name()))?;
            files.push(entry.path());
        } else {
            return Err(Error::Input("native package contains a non-file artifact"));
        }
    }
    Ok(())
}

impl Lab {
    fn new(config: Config) -> Result<Self> {
        if std::env::consts::OS != "linux" {
            return Err(Error::Input(
                "real qualification is Linux Docker only; no Docker on Draco",
            ));
        }
        if !safe_name(&config.run_id, 12)
            || !safe_name(&config.gateway, 48)
            || !config.gateway.starts_with("factory-relay-")
            || config.gateway_port == 0
            || config.prefix != format!("factory-relay:{}:", config.run_id)
            || !config.network.starts_with("factory-relay-")
            || !config.redis_container.starts_with("factory-relay-")
            || !config.evidence_dir.is_absolute()
            || config.source_revision.len() != 40
            || !config
                .source_revision
                .bytes()
                .all(|b| b.is_ascii_hexdigit())
        {
            return Err(Error::Input(
                "fresh Relay names, full source revision and absolute evidence path required",
            ));
        }
        for image in [
            &config.gateway_image,
            &config.sandbox_runtime_image,
            &config.supervisor_image,
            &config.base_image,
        ] {
            if !pinned_image(image) {
                return Err(Error::Input("every OCI input must be digest pinned"));
            }
        }
        for executable in [
            &config.docker,
            &config.openssl,
            &config.openshell,
            &config.codex,
            &config.watcher,
            &config.agent_msg,
            &config.herdr,
            &config.launcher,
        ] {
            if !executable.is_absolute() || !executable.is_file() {
                return Err(Error::Input(
                    "every executable must be an existing absolute path",
                ));
            }
        }
        fs::create_dir(&config.evidence_dir)?;
        fs::set_permissions(&config.evidence_dir, fs::Permissions::from_mode(0o700))?;
        let mut env = BTreeMap::new();
        for key in ["HOME", "USER", "AGENT_MSG_NAME"] {
            if let Ok(value) = std::env::var(key) {
                env.insert(key.to_owned(), value);
            }
        }
        let path = std::env::join_paths([
            config
                .openshell
                .parent()
                .ok_or(Error::Input("OpenShell path has no parent"))?,
            config
                .herdr
                .parent()
                .ok_or(Error::Input("Herdr path has no parent"))?,
            Path::new("/usr/bin"),
            Path::new("/bin"),
        ])
        .map_err(|_| Error::Input("invalid executable directories"))?;
        env.insert("PATH".into(), path.to_string_lossy().into_owned());
        for (key, directory) in [
            ("XDG_CONFIG_HOME", "config"),
            ("XDG_DATA_HOME", "data"),
            ("XDG_STATE_HOME", "state"),
        ] {
            let directory = config.evidence_dir.join(directory);
            fs::create_dir(&directory)?;
            env.insert(key.into(), directory.to_string_lossy().into_owned());
        }
        env.insert(
            "IX_RELAY_CONFIG".into(),
            config
                .evidence_dir
                .join("relay.toml")
                .to_string_lossy()
                .into_owned(),
        );
        env.insert(
            "IX_RELAY_MACHINE".into(),
            format!("relay-{}", config.run_id),
        );
        env.insert("IX_RELAY_URL".into(), config.redis_url.clone());
        env.insert("IX_RELAY_PREFIX".into(), config.prefix.clone());
        env.insert(
            "OPENSHELL_LOCAL_TLS_DIR".into(),
            config
                .evidence_dir
                .join("tls")
                .to_string_lossy()
                .into_owned(),
        );
        // Native delivery does not need host Herdr. Fence every incidental discovery
        // to an absent run-private socket rather than inheriting the host topology.
        env.insert(
            "HERDR_HOME".into(),
            config
                .evidence_dir
                .join("native-herdr")
                .to_string_lossy()
                .into_owned(),
        );
        env.insert(
            "HERDR_SESSION".into(),
            format!("relay-native-{}", config.run_id),
        );
        env.insert(
            "HERDR_SOCKET_PATH".into(),
            config
                .evidence_dir
                .join("native-herdr.sock")
                .to_string_lossy()
                .into_owned(),
        );
        env.insert(
            "HERDR_CONFIG_PATH".into(),
            config
                .evidence_dir
                .join("native-herdr.toml")
                .to_string_lossy()
                .into_owned(),
        );
        private_write(
            &config.evidence_dir.join("relay.toml"),
            b"[watcher]\ndelivery = \"herdr\"\n",
        )?;
        Ok(Self {
            config,
            sequence: 0,
            env,
            gateway_process: None,
            watcher_process: None,
            watcher_stderr: Vec::new(),
            native_original: None,
            sandbox_created: false,
            sandbox_id: None,
            native_recipient: None,
            image_created: false,
            extraction_created: false,
            control_created: false,
        })
    }

    fn sandbox(&self) -> String {
        format!("relay-{}", self.config.run_id)
    }
    fn image(&self) -> String {
        format!("factory-relay-fixture:{}", self.config.run_id)
    }
    fn extraction(&self) -> String {
        format!("factory-relay-extract-{}", self.config.run_id)
    }
    fn control(&self) -> String {
        format!("factory-relay-control-{}", self.config.run_id)
    }
    fn lane(&self) -> String {
        format!("relay-{}:qualification:recipient", self.config.run_id)
    }

    fn command(&self, program: &Path) -> Command {
        let mut command = Command::new(program);
        command
            .env_clear()
            .envs(&self.env)
            .stdin(Stdio::null())
            .process_group(0);
        command
    }

    fn execute(
        &mut self,
        name: &str,
        program: &Path,
        args: &[String],
        bound: Duration,
    ) -> Result<Vec<u8>> {
        self.sequence += 1;
        let stem = format!("{:03}-{name}", self.sequence);
        let stdout_path = self.config.evidence_dir.join(format!("{stem}.stdout"));
        let stderr_path = self.config.evidence_dir.join(format!("{stem}.stderr"));
        let mut command = self.command(program);
        command
            .args(args)
            .stdout(
                OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(&stdout_path)?,
            )
            .stderr(
                OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(&stderr_path)?,
            );
        let mut child = command.spawn()?;
        let started = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if started.elapsed() >= bound {
                stop_owned_group(&mut child)?;
                return Err(Error::Timeout(name.to_owned()));
            }
            thread::sleep(Duration::from_millis(50));
        };
        save_json(
            &self.config.evidence_dir.join(format!("{stem}.status.json")),
            &json!({"name":name,"exit_code":status.code(),"elapsed_ms":started.elapsed().as_millis()}),
        )?;
        if !status.success() {
            return Err(Error::Command {
                name: name.to_owned(),
                status: status.code(),
            });
        }
        Ok(fs::read(stdout_path)?)
    }

    fn docker(&mut self, name: &str, args: &[String]) -> Result<Vec<u8>> {
        self.execute(
            name,
            &self.config.docker.clone(),
            args,
            Duration::from_secs(300),
        )
    }

    fn shell(&mut self, name: &str, args: &[String]) -> Result<Vec<u8>> {
        self.shell_bounded(name, args, Duration::from_secs(300))
    }

    fn shell_bounded(&mut self, name: &str, args: &[String], bound: Duration) -> Result<Vec<u8>> {
        let mut scoped = vec![
            "--gateway".into(),
            self.config.gateway.clone(),
            "--workspace".into(),
            "default".into(),
        ];
        scoped.extend_from_slice(args);
        self.execute(name, &self.config.openshell.clone(), &scoped, bound)
    }

    fn agent(&mut self, name: &str, args: &[String]) -> Result<Vec<u8>> {
        self.execute(name, &self.config.agent_msg.clone(), args, WAIT)
    }

    fn start(&mut self, name: &str, program: &Path, args: &[String]) -> Result<Child> {
        let stdout = self.config.evidence_dir.join(format!("{name}.stdout"));
        let stderr = self.config.evidence_dir.join(format!("{name}.stderr"));
        Ok(self
            .command(program)
            .args(args)
            .stdout(
                OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(stdout)?,
            )
            .stderr(
                OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(stderr)?,
            )
            .spawn()?)
    }

    fn preflight(&mut self) -> Result<Relay> {
        for name in [self.extraction(), self.control()] {
            let existing = self.docker(
                "run-name-preflight",
                &[
                    "ps".into(),
                    "--all".into(),
                    "--quiet".into(),
                    "--filter".into(),
                    format!("name=^{name}$"),
                ],
            )?;
            if !existing.iter().all(u8::is_ascii_whitespace) {
                return Err(Error::Input(
                    "a selected disposable container name already exists",
                ));
            }
        }
        let existing = self.docker(
            "image-name-preflight",
            &[
                "image".into(),
                "ls".into(),
                "--quiet".into(),
                "--filter".into(),
                format!("reference={}", self.image()),
            ],
        )?;
        if !existing.iter().all(u8::is_ascii_whitespace) {
            return Err(Error::Input("selected run image tag already exists"));
        }
        let network: Value = serde_json::from_slice(&self.docker(
            "network",
            &[
                "network".into(),
                "inspect".into(),
                self.config.network.clone(),
            ],
        )?)?;
        let entry = network
            .get(0)
            .ok_or(Error::Input("network inspect omitted network"))?;
        if entry["Internal"] != true || entry["Labels"]["aidlc.owner"] != "FACTORY-RELAY" {
            return Err(Error::Input(
                "Redis network is not the owned internal Relay network",
            ));
        }
        let redis: Value = serde_json::from_slice(&self.docker(
            "redis-container",
            &["inspect".into(), self.config.redis_container.clone()],
        )?)?;
        let entry = redis
            .get(0)
            .ok_or(Error::Input("Redis inspect omitted container"))?;
        let networks = entry["NetworkSettings"]["Networks"]
            .as_object()
            .ok_or(Error::Input("Redis networks omitted"))?;
        let ip = networks
            .get(&self.config.network)
            .and_then(|v| v["IPAddress"].as_str())
            .ok_or(Error::Input("Redis is outside selected network"))?;
        if networks.len() != 1
            || entry["Config"]["Labels"]["aidlc.owner"] != "FACTORY-RELAY"
            || self.config.redis_url != format!("redis://{ip}:6379/")
            || entry["HostConfig"]["PortBindings"]
                .as_object()
                .is_some_and(|ports| !ports.is_empty())
        {
            return Err(Error::Input(
                "Redis must be unexposed and match the exact owned private IP",
            ));
        }
        let mut connection =
            redis::Client::open(self.config.redis_url.as_str())?.get_connection()?;
        let (_, keys): (u64, Vec<String>) = redis::cmd("SCAN")
            .arg(0)
            .arg("MATCH")
            .arg(format!("{}*", self.config.prefix))
            .arg("COUNT")
            .arg(1000)
            .query(&mut connection)?;
        // Fresh dedicated Redis plus the exact prefix is required, not an empty first scan page.
        let count: u64 = redis::cmd("DBSIZE").query(&mut connection)?;
        if !keys.is_empty() || count != 0 {
            return Err(Error::Input("qualification Redis is not fresh"));
        }
        let version = self.execute(
            "openshell-version",
            &self.config.openshell.clone(),
            &["--version".into()],
            WAIT,
        )?;
        if !String::from_utf8_lossy(&version)
            .split_whitespace()
            .any(|word| word == "0.1.9")
        {
            return Err(Error::Input("OpenShell 0.1.9 required"));
        }
        let version = self.execute(
            "codex-version",
            &self.config.codex.clone(),
            &["--version".into()],
            WAIT,
        )?;
        if !String::from_utf8_lossy(&version)
            .split_whitespace()
            .any(|word| word == self.config.codex_version)
        {
            return Err(Error::Input(
                "Codex differs from the selected exact version",
            ));
        }
        codex_package_root(&self.config.codex, &self.config.codex_version)?;
        let artifacts = [
            self.config.openshell.clone(),
            self.config.codex.clone(),
            self.config.watcher.clone(),
            self.config.agent_msg.clone(),
            self.config.herdr.clone(),
            self.config.launcher.clone(),
            std::env::current_exe()?,
        ];
        for (index, artifact) in artifacts.iter().enumerate() {
            self.execute(
                &format!("artifact-{index}"),
                Path::new("/usr/bin/sha256sum"),
                &[artifact.to_string_lossy().into_owned()],
                WAIT,
            )?;
        }
        for image in [
            self.config.gateway_image.clone(),
            self.config.sandbox_runtime_image.clone(),
            self.config.supervisor_image.clone(),
            self.config.base_image.clone(),
        ] {
            self.docker("image-source", &["image".into(), "inspect".into(), image])?;
        }
        Ok(
            Relay::connect(&self.config.redis_url, Duration::from_secs(3))?
                .with_prefix(self.config.prefix.clone()),
        )
    }

    fn provision_gateway(&mut self) -> Result<()> {
        let extraction = self.extraction();
        self.extraction_created = true;
        self.docker(
            "extract-create",
            &[
                "create".into(),
                "--name".into(),
                extraction.clone(),
                "--network".into(),
                "none".into(),
                "--label".into(),
                "aidlc.owner=FACTORY-RELAY".into(),
                "--label".into(),
                format!("aidlc.run={}", self.config.run_id),
                self.config.gateway_image.clone(),
            ],
        )?;
        let gateway = self.config.evidence_dir.join("openshell-gateway");
        self.docker(
            "extract-gateway",
            &[
                "cp".into(),
                format!("{extraction}:/usr/local/bin/openshell-gateway"),
                gateway.to_string_lossy().into_owned(),
            ],
        )?;
        self.docker("extract-remove", &["rm".into(), extraction])?;
        self.extraction_created = false;
        fs::set_permissions(&gateway, fs::Permissions::from_mode(0o700))?;
        let version = self.execute("gateway-version", &gateway, &["--version".into()], WAIT)?;
        if !String::from_utf8_lossy(&version)
            .split_whitespace()
            .any(|word| word == "0.1.9")
        {
            return Err(Error::Input("extracted gateway is not 0.1.9"));
        }
        self.execute(
            "gateway-artifact",
            Path::new("/usr/bin/sha256sum"),
            &[gateway.to_string_lossy().into_owned()],
            WAIT,
        )?;
        self.execute(
            "gateway-certs",
            &gateway,
            &[
                "generate-certs".into(),
                "--output-dir".into(),
                self.config
                    .evidence_dir
                    .join("tls")
                    .to_string_lossy()
                    .into_owned(),
                "--server-san".into(),
                "127.0.0.1".into(),
                "--server-san".into(),
                "localhost".into(),
            ],
            WAIT,
        )?;
        let config = format!(
            "[openshell]\nversion = 2\n[openshell.gateway]\nname = {:?}\nbind_address = {:?}\ncompute_driver = \"docker\"\nguest_tls_ca = {:?}\n[openshell.drivers.docker]\nsocket_path = \"/var/run/docker.sock\"\nimage_pull_policy = \"never\"\nsandbox_label = {:?}\nsupervisor_network_mode = \"host\"\nenable_bind_mounts = false\nsandbox_runtime_image = {:?}\nsupervisor_image = {:?}\n",
            self.config.gateway,
            format!("127.0.0.1:{}", self.config.gateway_port),
            self.config
                .evidence_dir
                .join("tls/ca.crt")
                .to_string_lossy(),
            self.config.gateway,
            self.config.sandbox_runtime_image,
            self.config.supervisor_image
        );
        let config_path = self.config.evidence_dir.join("gateway.toml");
        private_write(&config_path, config.as_bytes())?;
        self.execute(
            "gateway-preflight",
            &gateway,
            &[
                "config".into(),
                "preflight".into(),
                "--path".into(),
                config_path.to_string_lossy().into_owned(),
            ],
            WAIT,
        )?;
        self.gateway_process = Some(self.start(
            "gateway",
            &gateway,
            &[
                "--config".into(),
                config_path.to_string_lossy().into_owned(),
            ],
        )?);
        let deadline = Instant::now() + WAIT;
        loop {
            if std::net::TcpStream::connect(("127.0.0.1", self.config.gateway_port)).is_ok() {
                break;
            }
            if deadline <= Instant::now() {
                return Err(Error::Timeout("gateway readiness".into()));
            }
            if self
                .gateway_process
                .as_mut()
                .is_some_and(|child| child.try_wait().ok().flatten().is_some())
            {
                return Err(Error::Assertion("gateway exited before readiness"));
            }
            thread::sleep(Duration::from_millis(100));
        }
        self.execute(
            "gateway-add",
            &self.config.openshell.clone(),
            &[
                "gateway".into(),
                "add".into(),
                format!("https://127.0.0.1:{}", self.config.gateway_port),
                "--local".into(),
                "--name".into(),
                self.config.gateway.clone(),
            ],
            WAIT,
        )?;
        self.shell(
            "gateway-info",
            &["gateway".into(), "info".into(), "-o".into(), "json".into()],
        )?;
        Ok(())
    }

    #[implements("FR-19430-AC-3")]
    fn provision_image(&mut self) -> Result<()> {
        let context = self.config.evidence_dir.join("image");
        fs::create_dir(&context)?;
        let package = codex_package_root(&self.config.codex, &self.config.codex_version)?;
        let mut package_files = Vec::new();
        copy_artifact_tree(
            &package,
            &context.join("codex-package"),
            0,
            &mut package_files,
        )?;
        package_files.sort();
        self.execute(
            "codex-package-artifacts",
            Path::new("/usr/bin/sha256sum"),
            &package_files
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect::<Vec<_>>(),
            WAIT,
        )?;
        for directory in ["sandbox/work", "sandbox/home", "sandbox/.aidlc/codex"] {
            fs::create_dir_all(context.join(directory))?;
            private_write(
                &context.join(directory).join(".qualification-owned"),
                self.config.run_id.as_bytes(),
            )?;
        }
        for (source, name) in [
            (std::env::current_exe()?, "relay-managed-qualification"),
            (self.config.agent_msg.clone(), "agent-msg"),
            (self.config.watcher.clone(), "relay-watcher"),
            (self.config.herdr.clone(), "herdr"),
            (self.config.launcher.clone(), "codex-herdr-launcher"),
        ] {
            fs::copy(source, context.join(name))?;
        }
        let uid = nix::unistd::geteuid().as_raw();
        let gid = nix::unistd::getegid().as_raw();
        let dockerfile = format!(
            "FROM {}\nUSER 0\nRUN [\"apt-get\", \"update\"]\nRUN [\"apt-get\", \"install\", \"--yes\", \"--no-install-recommends\", \"bash\", \"ca-certificates\", \"git\", \"openssl\", \"python3\", \"libgcc-s1\", \"libstdc++6\", \"libssl3t64\"]\nCOPY --chmod=0755 relay-managed-qualification /opt/relay-fixture/runner\nCOPY --chown={uid}:{gid} codex-package/ /usr/local/\nCOPY --chmod=0755 agent-msg relay-watcher herdr codex-herdr-launcher /usr/local/bin/\nCOPY --chmod=0755 codex-herdr-launcher /opt/relay-launcher/codex\nCOPY --chown={uid}:{gid} sandbox /sandbox\nUSER {uid}:{gid}\nWORKDIR /sandbox/work\nENTRYPOINT [\"/opt/relay-fixture/runner\"]\n",
            self.config.base_image
        );
        private_write(&context.join("Dockerfile"), dockerfile.as_bytes())?;
        self.image_created = true;
        self.docker(
            "fixture-build",
            &[
                "build".into(),
                "--network".into(),
                "default".into(),
                "--label".into(),
                "aidlc.owner=FACTORY-RELAY".into(),
                "--label".into(),
                format!("aidlc.run={}", self.config.run_id),
                "-t".into(),
                self.image(),
                context.to_string_lossy().into_owned(),
            ],
        )?;
        self.docker(
            "fixture-image",
            &["image".into(), "inspect".into(), self.image()],
        )?;
        let policy = b"version: 1\nlandlock:\n  compatibility: hard_requirement\nfilesystem_policy:\n  include_workdir: true\n  read_only:\n    - /opt/relay-fixture\n    - /usr\n    - /bin\n    - /lib\n    - /etc\n    - /proc\n    - /dev/urandom\n  read_write:\n    - /sandbox\n    - /tmp\n    - /dev/null\nnetwork_policies: {}\n";
        private_write(&self.config.evidence_dir.join("policy.yaml"), policy)?;
        Ok(())
    }

    #[implements("FR-19430-AC-3")]
    fn exec_native(&mut self, name: &str, args: &[String]) -> Result<Vec<u8>> {
        let mut command = vec![
            "sandbox".into(),
            "exec".into(),
            self.sandbox(),
            "--tty".into(),
            "--no-login-shell".into(),
            "--workdir".into(),
            "/sandbox/work".into(),
        ];
        command.extend(["--env".into(), format!("CODEX_HOME={NATIVE_CODEX_HOME}")]);
        for (key, value) in fixture_launch(&self.config.run_id).environment()? {
            command.extend(["--env".into(), format!("{key}={value}")]);
        }
        command.push("--".into());
        command.extend_from_slice(args);
        self.shell(name, &command)
    }

    fn exec_codex(&mut self, name: &str, args: &[String]) -> Result<Vec<u8>> {
        let mut command = vec!["codex".into()];
        command.extend_from_slice(args);
        self.exec_native(name, &command)
    }

    #[implements("FR-19430-AC-1", "FR-19430-AC-2", "FR-19430-AC-3", "FR-19430-AC-4")]
    fn spawn_native(&mut self, relay: &mut Relay) -> Result<(OpenShellRecipient, AgentName)> {
        self.sandbox_created = true;
        self.shell(
            "sandbox-create",
            &[
                "sandbox".into(),
                "create".into(),
                "--name".into(),
                self.sandbox(),
                "--from".into(),
                self.image(),
                "--policy".into(),
                self.config
                    .evidence_dir
                    .join("policy.yaml")
                    .to_string_lossy()
                    .into_owned(),
                "--no-auto-providers".into(),
                "--no-tty".into(),
                "--detach".into(),
                "--label".into(),
                "aidlc.owner=FACTORY-RELAY".into(),
                "--label".into(),
                format!("aidlc.run={}", self.config.run_id),
                "--".into(),
                format!("{FIXTURE_ROOT}/runner"),
                "fixture".into(),
                self.config.run_id.clone(),
            ],
        )?;
        let state: Value = serde_json::from_slice(&self.shell(
            "sandbox-get",
            &[
                "sandbox".into(),
                "get".into(),
                self.sandbox(),
                "-o".into(),
                "json".into(),
            ],
        )?)?;
        if state["name"] != self.sandbox()
            || state["workspace"] != "default"
            || state["phase"] != "Ready"
        {
            return Err(Error::Assertion(
                "fresh sandbox identity or Ready state mismatch",
            ));
        }
        self.sandbox_id = Some(
            state["id"]
                .as_str()
                .ok_or(Error::Assertion("sandbox omitted immutable ID"))?
                .to_owned(),
        );
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let ready = self.shell(
                "fixture-readiness",
                &[
                    "sandbox".into(),
                    "exec".into(),
                    self.sandbox(),
                    "--no-tty".into(),
                    "--no-login-shell".into(),
                    "--timeout".into(),
                    "5".into(),
                    "--".into(),
                    "/bin/cat".into(),
                    "/sandbox/fixture-ready".into(),
                ],
            );
            match ready {
                Ok(bytes) if bytes == self.config.run_id.as_bytes() => break,
                Ok(_) => {
                    return Err(Error::Assertion(
                        "native fixture ready marker belongs to another run",
                    ));
                }
                Err(_) if Instant::now() < deadline => thread::sleep(Duration::from_millis(100)),
                Err(error) => return Err(error),
            }
        }
        let initial = self.exec_codex(
            "thread-create",
            &[
                "exec".into(),
                "--color".into(),
                "never".into(),
                "--json".into(),
                "--skip-git-repo-check".into(),
                "--sandbox".into(),
                "workspace-write".into(),
                format!("RELAY_INITIALIZE:{}", self.config.run_id),
            ],
        )?;
        let thread = initial
            .split(|b| *b == b'\n')
            .filter(|line| !line.is_empty())
            .map(serde_json::from_slice::<Value>)
            .collect::<std::result::Result<Vec<_>, _>>()?
            .into_iter()
            .find(|event| event["type"] == "thread.started")
            .and_then(|event| event["thread_id"].as_str().map(str::to_owned))
            .ok_or(Error::Assertion("native Codex emitted no thread.started"))?;
        let recipient = OpenShellRecipient {
            gateway: self.config.gateway.clone(),
            workspace: "default".into(),
            sandbox_name: self.sandbox(),
            sandbox_id: state["id"]
                .as_str()
                .ok_or(Error::Assertion("sandbox omitted immutable ID"))?
                .to_owned(),
            thread_id: thread.clone(),
            lane: self.lane(),
        };
        recipient.validate()?;
        // Diagnostics bind the observed warmup even when preflight prevents registration.
        self.native_recipient = Some(recipient.clone());
        let history: FixtureWarmupHistory = serde_json::from_slice(&self.exec_native(
            "warmup-history-preflight",
            &[
                format!("{FIXTURE_ROOT}/runner"),
                "verify-warmup-history".into(),
                self.config.run_id.clone(),
                thread.clone(),
            ],
        )?)?;
        if history.run_id != self.config.run_id || history.thread_id != thread {
            return Err(Error::Assertion(
                "native warmup history readback belongs to another run or thread",
            ));
        }
        save_json(
            &self.config.evidence_dir.join("warmup-history.json"),
            &history,
        )?;
        let handle = self.config.evidence_dir.join("recipient.handle.json");
        save_json(&handle, &recipient)?;
        let manifest = self.config.evidence_dir.join("launch.json");
        let fixture = fixture_launch(&self.config.run_id);
        save_json(
            &manifest,
            &json!({"gateway":recipient.gateway,"workspace":recipient.workspace,"sandbox_name":recipient.sandbox_name,"lane":recipient.lane,
            "handle_file":handle,"model_endpoint":format!("https://127.0.0.1:{MODEL_PORT}/v1"),"providers":[],
            "fixture":fixture}),
        )?;
        save_json(
            &self
                .config
                .evidence_dir
                .join("native-exec-fixture-env.json"),
            &fixture.environment()?,
        )?;
        self.agent(
            "recipient-register",
            &[
                "register".into(),
                "--kind".into(),
                "openshell-codex".into(),
                "--openshell-handle".into(),
                handle.to_string_lossy().into_owned(),
                "--openshell-launch-manifest".into(),
                manifest.to_string_lossy().into_owned(),
            ],
        )?;
        let machine = recipient.validate()?.server().parse()?;
        let session = recipient.thread_id.parse()?;
        let name = AgentName::for_session(&machine, &session);
        if relay.openshell_recipient(&name)?.as_ref() != Some(&recipient) {
            return Err(Error::Assertion(
                "CLI registration did not retain the exact native handle",
            ));
        }
        Ok((recipient, name))
    }

    #[implements("FR-19430-AC-4")]
    fn start_watcher(&mut self, suffix: &str) -> Result<()> {
        self.watcher_process = Some(self.start(
            &format!("watcher-{suffix}"),
            &self.config.watcher.clone(),
            &[
                "--interval-secs".into(),
                "1".into(),
                "--sweep-secs".into(),
                "1".into(),
            ],
        )?);
        self.watcher_stderr.push(
            self.config
                .evidence_dir
                .join(format!("watcher-{suffix}.stderr")),
        );
        Ok(())
    }

    fn original_receipts(
        &self,
        relay: &mut Relay,
        file: &str,
        since: i64,
        original_id: &str,
    ) -> Result<Vec<OrderedReceipt>> {
        let now = now_ms()?;
        let receipts = relay.receipt_export(&ReceiptRequest {
            since_ms: since,
            until_ms: now,
            now_ms: now,
            page_size: 1000,
            after: None,
        })?;
        if receipts.has_more {
            return Err(Error::Assertion("fresh original receipt read is truncated"));
        }
        let original = receipts
            .events
            .iter()
            .filter(|entry| entry.event.original_id == original_id)
            .cloned()
            .collect();
        save_json(&self.config.evidence_dir.join(file), &receipts)?;
        Ok(original)
    }

    fn stop_watcher(&mut self) -> Result<()> {
        if let Some(mut child) = self.watcher_process.take() {
            stop_owned_group(&mut child)?;
        }
        Ok(())
    }

    fn control_prompt(&mut self, name: &str, prompt: &str) -> Result<()> {
        self.docker(
            name,
            &[
                "exec".into(),
                self.control(),
                format!("{FIXTURE_ROOT}/runner"),
                "control-prompt".into(),
                self.config.run_id.clone(),
                prompt.to_owned(),
            ],
        )?;
        Ok(())
    }

    #[implements("FR-19430-AC-3", "FR-19430-AC-7")]
    fn provision_control(&mut self, relay: &mut Relay) -> Result<Registration> {
        self.control_created = true;
        let mut args = vec![
            "run".into(),
            "--detach".into(),
            "--name".into(),
            self.control(),
            "--network".into(),
            self.config.network.clone(),
            "--label".into(),
            "aidlc.owner=FACTORY-RELAY".into(),
            "--label".into(),
            format!("aidlc.run={}", self.config.run_id),
            "--env".into(),
            "HOME=/sandbox/home".into(),
            "--env".into(),
            "IX_RELAY_CONTROL_FIXTURE=1".into(),
            "--env".into(),
            "PATH=/opt/relay-launcher:/usr/local/bin:/usr/bin:/bin".into(),
            "--env".into(),
            "SHELL=/bin/bash".into(),
            "--env".into(),
            "TERM=xterm-256color".into(),
            "--env".into(),
            "CODEX_HOME=/sandbox/.aidlc/codex".into(),
        ];
        for (key, value) in fixture_launch(&self.config.run_id).environment()? {
            args.extend(["--env".into(), format!("{key}={value}")]);
        }
        args.extend([
            "--env".into(),
            format!("IX_RELAY_URL={}", self.config.redis_url),
            "--env".into(),
            format!("IX_RELAY_PREFIX={}", self.config.prefix),
            "--env".into(),
            format!("IX_RELAY_MACHINE=relay-control-{}", self.config.run_id),
            "--env".into(),
            "IX_RELAY_CONFIG=/sandbox/relay.toml".into(),
            self.image(),
            "control".into(),
            self.config.run_id.clone(),
        ]);
        self.docker("control-create", &args)?;
        let deadline = Instant::now() + WAIT;
        loop {
            let registrations = relay.agents()?;
            let machine = format!("relay-control-{}", self.config.run_id);
            let candidates: Vec<_> = registrations
                .registrations
                .into_iter()
                .filter(|registration| {
                    registration.machine.as_str() == machine
                        && registration.full_address().is_some()
                        && registration.herdr_pane.is_some()
                        && registration.session_id.is_some()
                })
                .collect();
            if let [registration] = candidates.as_slice() {
                save_json(
                    &self.config.evidence_dir.join("origin-registration.json"),
                    registration,
                )?;
                // Readiness includes the first settled native turn, not registration alone.
                self.docker(
                    "control-initial-settle",
                    &[
                        "exec".into(),
                        self.control(),
                        format!("{FIXTURE_ROOT}/runner"),
                        "control-ready".into(),
                        self.config.run_id.clone(),
                    ],
                )?;
                let live: Value = serde_json::from_slice(&self.docker(
                    "genuine-source-agent",
                    &[
                        "exec".into(),
                        self.control(),
                        "/usr/local/bin/herdr".into(),
                        "--session".into(),
                        format!("relay-{}", self.config.run_id),
                        "agent".into(),
                        "get".into(),
                        "relay-origin".into(),
                    ],
                )?)?;
                let capture = self.docker(
                    "genuine-source-session-start",
                    &[
                        "exec".into(),
                        self.control(),
                        "/bin/cat".into(),
                        "/sandbox/control-evidence/session-start.jsonl".into(),
                    ],
                )?;
                let session = registration
                    .session_id
                    .as_ref()
                    .ok_or(Error::Assertion("source session missing"))?;
                let pane = registration
                    .herdr_pane
                    .as_ref()
                    .ok_or(Error::Assertion("source pane missing"))?;
                let captured = capture
                    .split(|byte| *byte == b'\n')
                    .filter(|line| !line.is_empty())
                    .map(serde_json::from_slice::<Value>)
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                if live
                    .pointer("/result/agent/agent_session/value")
                    .and_then(Value::as_str)
                    != Some(session.as_str())
                    || live
                        .pointer("/result/agent/pane_id")
                        .and_then(Value::as_str)
                        != Some(pane.as_str())
                    || !captured.iter().any(|event| {
                        event["session_id"] == session.as_str()
                            && event["context"]["HERDR_ENV"] == "1"
                            && event["context"]["HERDR_PANE_ID"] == pane.as_str()
                    })
                {
                    return Err(Error::Assertion(
                        "real SessionStart, Herdr association and Relay source registration do not agree",
                    ));
                }
                return Ok(registration.clone());
            }
            if candidates.len() > 1 {
                return Err(Error::Assertion(
                    "private Herdr source association is ambiguous",
                ));
            }
            if Instant::now() >= deadline {
                return Err(Error::Timeout(
                    "genuine private Herdr SessionStart registration".into(),
                ));
            }
            thread::sleep(Duration::from_millis(100));
        }
    }

    #[implements("FR-19430-AC-4", "FR-19430-AC-5", "FR-19430-AC-7")]
    fn qualify_native(
        &mut self,
        relay: &mut Relay,
        recipient: &OpenShellRecipient,
        target: &AgentName,
        origin: &Registration,
        mode: QualificationMode,
    ) -> Result<()> {
        // Publish the exact native lane before the genuine caller's ordinary CLI send.
        self.execute(
            "publish-native-directory",
            &self.config.watcher.clone(),
            &["--once".into()],
            WAIT,
        )?;
        self.control_prompt(
            "ordinary-native-send",
            &format!("RELAY_SEND:{}", recipient.lane),
        )?;
        let pending = relay.peek_inbox(
            target,
            NonZeroUsize::new(2).ok_or(Error::Input("nonzero read bound"))?,
        )?;
        if pending.messages.len() != 1 || !pending.rejected.is_empty() {
            return Err(Error::Assertion(
                "ordinary CLI send did not queue one exact original",
            ));
        }
        let message = pending
            .messages
            .first()
            .ok_or(Error::Assertion("ordinary original missing"))?
            .message
            .clone();
        let origin_address = origin
            .full_address()
            .ok_or(Error::Assertion("origin lost genuine address"))?
            .to_string();
        if message.from.as_str() != origin_address
            || message.text != format!("RELAY_PROBE:{}", self.config.run_id)
        {
            return Err(Error::Assertion(
                "ordinary producer did not authenticate the genuine Herdr source",
            ));
        }
        save_json(
            &self
                .config
                .evidence_dir
                .join("ordinary-producer-message.json"),
            &message,
        )?;
        self.native_original = Some(message.clone());
        self.start_watcher("first")?;
        let deadline = Instant::now() + WAIT;
        let operation = loop {
            let operations = relay.native_operations()?;
            if let Some(operation) = operations
                .into_iter()
                .find(|op| op.recipient == *recipient && op.settled)
            {
                break operation;
            }
            if Instant::now() >= deadline {
                return Err(Error::Timeout("exact native reply settlement".into()));
            }
            thread::sleep(Duration::from_millis(100));
        };
        self.stop_watcher()?;
        verify_completed(&operation, recipient, &message)?;
        let original_id = operation
            .originals
            .first()
            .ok_or(Error::Assertion("native original missing"))?
            .original_id
            .clone();
        let original_before = self.original_receipts(
            relay,
            "original-receipts-before-restart.json",
            message.sent_at_ms,
            &original_id,
        )?;
        if original_before
            .iter()
            .filter(|entry| entry.event.outcome == ReceiptOutcome::Delivered)
            .count()
            != 1
            || original_before
                .iter()
                .filter(|entry| entry.event.outcome == ReceiptOutcome::Acknowledged)
                .count()
                != 1
        {
            return Err(Error::Assertion(
                "the exact native original lacks one delivery and acknowledgement receipt",
            ));
        }
        save_json(
            &self.config.evidence_dir.join("native-operation.json"),
            &operation,
        )?;
        let before = reply_snapshot(relay, origin, recipient, &self.config.run_id)?;
        save_json(
            &self.config.evidence_dir.join("reply-before-restart.json"),
            &before,
        )?;
        if mode == QualificationMode::Extended {
            // Re-enter the production settlement API twice against its persisted original.
            relay.settle_native_operation(&operation.key())?;
            relay.settle_native_operation(&operation.key())?;
            self.start_watcher("restart")?;
            thread::sleep(Duration::from_secs(3));
            self.stop_watcher()?;
            let after = reply_snapshot(relay, origin, recipient, &self.config.run_id)?;
            if before != after {
                return Err(Error::Assertion(
                    "restart or repeated original settlement changed the sole reply",
                ));
            }
            let original_after = self.original_receipts(
                relay,
                "original-receipts-after-restart.json",
                message.sent_at_ms,
                &original_id,
            )?;
            if original_before != original_after {
                return Err(Error::Assertion(
                    "duplicate settlement or restart changed exact original receipt events",
                ));
            }
            save_json(
                &self.config.evidence_dir.join("reply-after-restart.json"),
                &after,
            )?;
        }
        let trace = self.shell(
            "fixture-producer-trace",
            &[
                "sandbox".into(),
                "exec".into(),
                self.sandbox(),
                "--no-tty".into(),
                "--no-login-shell".into(),
                "--".into(),
                "/bin/cat".into(),
                "/sandbox/fixture-requests.jsonl".into(),
            ],
        )?;
        let requests = trace
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.is_empty())
            .map(serde_json::from_slice::<Value>)
            .collect::<std::result::Result<Vec<_>, _>>()?;
        if requests.len() != 2
            || !requests.iter().any(|request| {
                request["request"]
                    .to_string()
                    .contains(&format!("RELAY_PROBE:{}", self.config.run_id))
            })
        {
            return Err(Error::Assertion(
                "native Responses producer trace does not contain exactly initial and original input",
            ));
        }
        self.retain_fixture_diagnostics("before-stop")?;
        self.shell(
            "sandbox-stop",
            &["sandbox".into(), "stop".into(), self.sandbox()],
        )?;
        let stopped: Value = serde_json::from_slice(&self.shell(
            "sandbox-stopped",
            &[
                "sandbox".into(),
                "get".into(),
                self.sandbox(),
                "-o".into(),
                "json".into(),
            ],
        )?)?;
        if stopped["id"] != recipient.sandbox_id || stopped["phase"] != "Stopped" {
            return Err(Error::Assertion(
                "stop did not preserve exact stopped sandbox identity",
            ));
        }
        // Keep the reply snapshot retained before the next real source turn may consume it.
        let stopped_at = now_ms()?;
        self.control_prompt(
            "ordinary-stopped-send",
            &format!("RELAY_SEND_STOPPED:{}", recipient.lane),
        )?;
        self.start_watcher("stopped")?;
        let deadline = Instant::now() + WAIT;
        loop {
            let now = now_ms()?;
            let receipts = relay.receipt_export(&ReceiptRequest {
                since_ms: stopped_at,
                until_ms: now,
                now_ms: now,
                page_size: 1000,
                after: None,
            })?;
            if receipts.has_more {
                return Err(Error::Assertion(
                    "receipt page truncated in fresh isolated run",
                ));
            }
            if receipts.events.iter().any(|event| {
                event.event.target == target.as_str()
                    && event.event.outcome == ReceiptOutcome::DeadLettered
                    && event.event.reason.as_deref() == Some("undeliverable")
            }) {
                save_json(
                    &self.config.evidence_dir.join("stopped-receipts.json"),
                    &receipts,
                )?;
                break;
            }
            if Instant::now() >= deadline {
                return Err(Error::Timeout(
                    "stopped recipient undeliverable receipt".into(),
                ));
            }
            thread::sleep(Duration::from_millis(100));
        }
        self.stop_watcher()?;
        let operations = relay.native_operations()?;
        if operations.len() != 1 {
            return Err(Error::Assertion(
                "stopped recipient crossed possible-exec boundary",
            ));
        }
        save_json(
            &self
                .config
                .evidence_dir
                .join("final-native-operations.json"),
            &operations,
        )?;
        if mode == QualificationMode::Acceptance {
            return Ok(());
        }
        let control_at = now_ms()?;
        self.control_prompt(
            "ordinary-herdr-control-send",
            &format!("RELAY_CONTROL:{origin_address}"),
        )?;
        self.control_prompt(
            "ordinary-herdr-control-read",
            &format!("RELAY_INITIALIZE:{}", self.config.run_id),
        )?;
        let now = now_ms()?;
        let control = relay.receipt_export(&ReceiptRequest {
            since_ms: control_at,
            until_ms: now,
            now_ms: now,
            page_size: 1000,
            after: None,
        })?;
        let control_originals: Vec<_> = control
            .events
            .iter()
            .filter(|entry| {
                entry.event.target == origin.name.as_str()
                    && entry.event.sender == origin_address
                    && entry.event.outcome == ReceiptOutcome::Queued
            })
            .collect();
        let control_original = match control_originals.as_slice() {
            [queued] => queued.event.original_id.as_str(),
            _ => {
                return Err(Error::Assertion(
                    "ordinary Herdr control did not enqueue one exact original",
                ));
            }
        };
        if control.has_more
            || !control.events.iter().any(|entry| {
                entry.event.original_id == control_original
                    && entry.event.outcome == ReceiptOutcome::Delivered
                    && entry.event.evidence == Some(DeliveryEvidence::HookStdout)
            })
            || !control.events.iter().any(|entry| {
                entry.event.original_id == control_original
                    && entry.event.outcome == ReceiptOutcome::Acknowledged
            })
        {
            return Err(Error::Assertion(
                "ordinary Herdr control has no observed consumer receipt",
            ));
        }
        save_json(
            &self.config.evidence_dir.join("herdr-control-receipts.json"),
            &control,
        )?;
        Ok(())
    }

    fn retain_fixture_diagnostics(&mut self, stage: &str) -> Result<()> {
        let prefix = if stage == "cleanup" {
            String::new()
        } else {
            format!("{stage}-")
        };
        let mut selectors = vec![
            "ps".into(),
            "--all".into(),
            "--no-trunc".into(),
            "--quiet".into(),
            "--filter".into(),
            native_namespace_filter(&self.config.gateway),
            "--filter".into(),
            "label=openshell.ai/isolation-role=sandbox".into(),
            "--filter".into(),
            format!("label=openshell.ai/sandbox-name={}", self.sandbox()),
        ];
        if let Some(id) = &self.sandbox_id {
            selectors.extend([
                "--filter".into(),
                format!("label=openshell.ai/sandbox-id={id}"),
            ]);
        }
        let bytes = self.docker("fixture-owned-workload", &selectors)?;
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| Error::Assertion("Docker workload identity is not UTF-8"))?;
        let ids: Vec<_> = text.split_whitespace().collect();
        let id = match ids.as_slice() {
            [] => {
                save_json(
                    &self
                        .config
                        .evidence_dir
                        .join(format!("native-capture-{stage}-selection.json")),
                    &json!({"status":NativeCaptureStatus::Absent,"run_id":self.config.run_id,"recipient":self.native_recipient,
                        "detail":"exact owned workload absent; no native files read"}),
                )?;
                return Ok(());
            }
            [id] if id.len() == 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit()) => {
                (*id).to_owned()
            }
            _ => {
                return Err(Error::Assertion(
                    "run-owned native workload identity is ambiguous",
                ));
            }
        };
        let labels: BTreeMap<String, String> = serde_json::from_slice(&self.docker(
            "fixture-owned-labels",
            &[
                "inspect".into(),
                "--format".into(),
                "{{json .Config.Labels}}".into(),
                id.clone(),
            ],
        )?)?;
        let owned = owns_fixture_workload(
            &labels,
            &self.config.run_id,
            &self.config.gateway,
            &self.sandbox(),
            self.sandbox_id.as_deref(),
        );
        if !owned {
            return Err(Error::Assertion(
                "native diagnostic target is not the exact owned workload",
            ));
        }
        save_json(
            &self
                .config
                .evidence_dir
                .join(format!("{prefix}fixture-workload-identity.json")),
            &labels,
        )?;
        self.docker(
            "fixture-workload-logs",
            &["logs".into(), "--timestamps".into(), id.clone()],
        )?;
        for name in ["fixture-http.jsonl", "fixture-requests.jsonl"] {
            self.docker(
                "fixture-diagnostic-copy",
                &[
                    "cp".into(),
                    format!("{id}:/sandbox/{name}"),
                    self.config
                        .evidence_dir
                        .join(format!("{prefix}{name}"))
                        .to_string_lossy()
                        .into_owned(),
                ],
            )?;
        }
        self.retain_target_native_files(&id, stage)?;
        Ok(())
    }

    #[implements("FR-19430-AC-2", "FR-19430-AC-4")]
    fn retain_target_native_files(&mut self, id: &str, stage: &str) -> Result<()> {
        let selection = self
            .config
            .evidence_dir
            .join(format!("native-capture-{stage}-selection.json"));
        let Some(recipient) = self.native_recipient.clone() else {
            save_json(
                &selection,
                &json!({"status":NativeCaptureStatus::Absent,"run_id":self.config.run_id,
                "workload_id":id,"detail":"no registered original thread; native home not read"}),
            )?;
            return Ok(());
        };
        let binding = NativeCaptureBinding {
            run_id: self.config.run_id.clone(),
            workload_id: id.into(),
            recipient,
        };
        if self.sandbox_id.as_deref() != Some(binding.recipient.sandbox_id.as_str()) {
            return Err(Error::Assertion(
                "native capture does not match original registered sandbox",
            ));
        }
        let running = self.docker(
            "native-capture-running",
            &[
                "inspect".into(),
                "--format".into(),
                "{{.State.Running}}".into(),
                id.into(),
            ],
        )?;
        if running != b"true\n" {
            save_json(
                &selection,
                &json!({"status":NativeCaptureStatus::Absent,"binding":binding,
                "detail":"owned workload is not running; no full-home fallback or native execution attempted"}),
            )?;
            return Ok(());
        }
        let executed = self.docker(
            "native-capture-read-only",
            &[
                "exec".into(),
                id.into(),
                format!("{FIXTURE_ROOT}/runner"),
                "capture-native-artifacts".into(),
                serde_json::to_string(&binding)?,
                stage.into(),
            ],
        );
        if let Err(error) = executed {
            save_json(
                &selection,
                &json!({"status":NativeCaptureStatus::Error,"binding":binding,"detail":error.to_string()}),
            )?;
            return Err(error);
        }
        let output = self
            .config
            .evidence_dir
            .join(format!("native-artifacts-{stage}"));
        self.docker(
            "native-capture-export",
            &[
                "cp".into(),
                format!("{id}:/sandbox/native-artifacts-{stage}"),
                output.to_string_lossy().into_owned(),
            ],
        )?;
        let manifest: NativeCaptureManifest =
            serde_json::from_slice(&read_bounded(&output.join("manifest.json"), MAX_BODY)?)?;
        if manifest.binding != binding || !manifest.diagnostics_only {
            return Err(Error::Assertion(
                "native capture manifest does not match immutable original binding",
            ));
        }
        save_json(
            &selection,
            &json!({"binding":binding,"diagnostics_only":true,"capture_complete":manifest.capture_complete,
            "manifest":output.join("manifest.json")}),
        )?;
        if !manifest.capture_complete {
            return Err(Error::Assertion(
                "native diagnostic capture incomplete; inspect typed manifest",
            ));
        }
        Ok(())
    }

    #[implements("FR-19430-AC-4")]
    fn retain_watcher_diagnostics(&mut self, watcher_stopped: bool) -> Result<()> {
        let captured = (|| {
            if !watcher_stopped {
                return Err(Error::Assertion(
                    "watcher writer was not reaped; log not read",
                ));
            }
            let bindings = match (&self.native_recipient, &self.native_original) {
                (Some(recipient), Some(original)) => {
                    let mut relay = Relay::connect(&self.config.redis_url, Duration::from_secs(3))?
                        .with_prefix(self.config.prefix.clone());
                    watcher_diagnostic_bindings(&relay.native_operations()?, recipient, original)?
                }
                _ => Vec::new(),
            };
            capture_watcher_diagnostics(&self.config.run_id, &self.watcher_stderr, bindings)
        })();
        let failed = captured.is_err();
        let capture = captured.unwrap_or_else(|_| WatcherDiagnosticCapture {
            run_id: self.config.run_id.clone(),
            diagnostics_only: true,
            status: NativeCaptureStatus::Refused,
            bindings: Vec::new(),
            records: Vec::new(),
            withheld_records: 0,
        });
        private_write(
            &self
                .config
                .evidence_dir
                .join("watcher-native-diagnostics.json"),
            &serde_json::to_vec(&capture)?,
        )?;
        if failed {
            return Err(Error::Assertion("watcher diagnostic capture refused"));
        }
        Ok(())
    }

    #[implements("FR-19430-AC-4")]
    fn cleanup(&mut self) -> Vec<String> {
        let cleanup_started = Instant::now();
        cleanup_with_diagnostics(
            self,
            Self::stop_watcher,
            Self::retain_watcher_diagnostics,
            |lab| lab.cleanup_runtime(cleanup_started),
        )
    }

    fn cleanup_runtime(&mut self, cleanup_started: Instant) -> Vec<String> {
        let mut errors = Vec::new();
        if self.control_created {
            // A failed actor has already retained its diagnostics; a live actor must do so now.
            let running = self.docker(
                "control-running",
                &[
                    "inspect".into(),
                    "--format".into(),
                    "{{.State.Running}}".into(),
                    self.control(),
                ],
            );
            match running {
                Ok(bytes) if bytes == b"true\n" => {
                    if let Err(error) = self.docker(
                        "control-retain-diagnostics",
                        &[
                            "exec".into(),
                            self.control(),
                            format!("{FIXTURE_ROOT}/runner"),
                            "control-diagnostics".into(),
                            self.config.run_id.clone(),
                        ],
                    ) {
                        errors.push(format!("source diagnostic retention failed: {error}"));
                    }
                }
                Ok(bytes) if bytes == b"false\n" => {}
                Ok(_) => errors.push("unknown source container running state".into()),
                Err(error) => errors.push(error.to_string()),
            }
            for (name, args) in [
                ("control-final-logs", vec!["logs".into(), self.control()]),
                (
                    "control-final-evidence",
                    vec![
                        "cp".into(),
                        format!("{}:/sandbox/control-evidence", self.control()),
                        self.config
                            .evidence_dir
                            .join("herdr-control")
                            .to_string_lossy()
                            .into_owned(),
                    ],
                ),
                (
                    "control-model-trace",
                    vec![
                        "cp".into(),
                        format!("{}:/sandbox/fixture-requests.jsonl", self.control()),
                        self.config
                            .evidence_dir
                            .join("herdr-fixture-requests.jsonl")
                            .to_string_lossy()
                            .into_owned(),
                    ],
                ),
                (
                    "control-remove",
                    vec!["rm".into(), "--force".into(), self.control()],
                ),
            ] {
                if let Err(error) = self.docker(name, &args) {
                    errors.push(error.to_string());
                }
            }
        }
        if self.sandbox_created {
            if let Err(error) = self.retain_fixture_diagnostics("cleanup") {
                errors.push(format!("native diagnostic retention failed: {error}"));
            }
            let cleaned = (|| {
                let remaining = || {
                    WAIT.checked_sub(cleanup_started.elapsed())
                        .filter(|left| !left.is_zero())
                        .ok_or_else(|| Error::Timeout("exact sandbox cleanup".into()))
                };
                self.shell_bounded(
                    "cleanup-sandbox",
                    &["sandbox".into(), "delete".into(), self.sandbox()],
                    remaining()?,
                )?;
                loop {
                    let bytes = self.shell_bounded(
                        "cleanup-sandbox-list",
                        &["sandbox".into(), "list".into(), "-o".into(), "json".into()],
                        remaining()?,
                    )?;
                    if native_cleanup_complete(
                        &bytes,
                        &self.sandbox(),
                        self.sandbox_id.as_deref(),
                        cleanup_started.elapsed(),
                        WAIT,
                    )? {
                        return Ok::<(), Error>(());
                    }
                    thread::sleep(Duration::from_millis(100).min(remaining()?));
                }
            })();
            if let Err(error) = cleaned {
                errors.push(error.to_string());
            }
        }
        if let Some(mut child) = self.gateway_process.take()
            && let Err(error) = stop_owned_group(&mut child)
        {
            errors.push(error.to_string());
        }
        if self.extraction_created
            && let Err(error) = self.docker("cleanup-extract", &["rm".into(), self.extraction()])
        {
            errors.push(error.to_string());
        }
        if self.image_created
            && let Err(error) = self.docker(
                "cleanup-image",
                &["image".into(), "rm".into(), self.image()],
            )
        {
            errors.push(error.to_string());
        }
        for (name, args) in [
            (
                "cleanup-owned-containers",
                vec![
                    "ps".into(),
                    "--all".into(),
                    "--quiet".into(),
                    "--filter".into(),
                    format!("label=aidlc.run={}", self.config.run_id),
                ],
            ),
            (
                "cleanup-native-containers",
                vec![
                    "ps".into(),
                    "--all".into(),
                    "--quiet".into(),
                    "--filter".into(),
                    native_namespace_filter(&self.config.gateway),
                ],
            ),
            (
                "cleanup-native-volumes",
                vec![
                    "volume".into(),
                    "ls".into(),
                    "--quiet".into(),
                    "--filter".into(),
                    native_namespace_filter(&self.config.gateway),
                ],
            ),
        ] {
            match self.docker(name, &args) {
                Ok(bytes) => {
                    if !bytes.iter().all(u8::is_ascii_whitespace) {
                        errors.push(format!(
                            "{name}: run-owned resources remain; see retained output"
                        ));
                    }
                }
                Err(error) => errors.push(error.to_string()),
            }
        }
        match std::net::TcpStream::connect_timeout(
            &SocketAddr::from(([127, 0, 0, 1], self.config.gateway_port)),
            Duration::from_millis(100),
        ) {
            Ok(_) => errors.push("run-owned gateway listener remains after cleanup".into()),
            Err(error) if error.kind() == std::io::ErrorKind::ConnectionRefused => {}
            Err(error) => errors.push(format!("gateway listener absence is uncertain: {error}")),
        }
        if cleanup_started.elapsed() >= WAIT {
            errors.push("original cleanup deadline exceeded".into());
        }
        if errors.is_empty() {
            for directory in [
                self.config.evidence_dir.join("tls"),
                self.config.evidence_dir.join("config/openshell"),
            ] {
                if directory.exists()
                    && let Err(error) = fs::remove_dir_all(directory)
                {
                    errors.push(error.to_string());
                }
            }
        }
        // Redis/network predate this runner and remain for the owning lead's exact teardown.
        errors
    }
}

fn verify_completed(
    operation: &NativeOperation,
    recipient: &OpenShellRecipient,
    message: &Message,
) -> Result<()> {
    if operation.recipient != *recipient
        || operation.originals.len() != 1
        || !operation.receipts_committed
        || !operation.settled
    {
        return Err(Error::Assertion(
            "settled operation lost exact handle/original identity",
        ));
    }
    let original = operation
        .originals
        .first()
        .ok_or(Error::Assertion("original missing"))?;
    if original.message != *message
        || original.original_id.is_empty()
        || original.receipt_attempt.is_empty()
        || original.row.is_empty()
    {
        return Err(Error::Assertion(
            "operation did not retain exact producer original and receipts",
        ));
    }
    let NativeOutcome::Completed { output, reply } = &operation.outcome else {
        return Err(Error::Assertion("native operation is not Completed"));
    };
    if !reply.contains("RELAY_REPLY:") || output.is_empty() {
        return Err(Error::Assertion(
            "completed provider output lacks the synthetic reply",
        ));
    }
    Ok(())
}

fn reply_snapshot(
    relay: &mut Relay,
    origin: &Registration,
    recipient: &OpenShellRecipient,
    run_id: &str,
) -> Result<Value> {
    let max = NonZeroUsize::new(100).ok_or(Error::Input("nonzero read limit"))?;
    let snapshot = relay.peek_inbox(&origin.name, max)?;
    if !snapshot.rejected.is_empty() || snapshot.messages.len() != 1 {
        return Err(Error::Assertion(
            "original sender does not hold exactly one decodable reply",
        ));
    }
    let reply = snapshot
        .messages
        .first()
        .ok_or(Error::Assertion("reply absent"))?;
    let public_origin = origin
        .full_address()
        .ok_or(Error::Assertion("original source address missing"))?
        .to_string()
        .parse()?;
    if reply.to != Target::Agent(public_origin)
        || !reply.text.contains(&format!("RELAY_REPLY:{run_id}"))
        || !reply.text.contains(&recipient.thread_id)
    {
        return Err(Error::Assertion(
            "reply does not bind the original sender and exact native thread",
        ));
    }
    Ok(serde_json::to_value(&snapshot.messages)?)
}

fn codex_config() -> String {
    format!(
        "model = \"relay-synthetic\"\nmodel_provider = \"relay_fixture\"\napproval_policy = \"never\"\nsandbox_mode = \"workspace-write\"\n[features]\nhooks = true\n[projects.\"/sandbox/work\"]\ntrust_level = \"trusted\"\n[model_providers.relay_fixture]\nname = \"Relay synthetic Responses fixture\"\nbase_url = \"https://127.0.0.1:{MODEL_PORT}/v1\"\nwire_api = \"responses\"\nenv_key = \"SWM1465_RELAY_FIXTURE_TOKEN\"\nrequires_openai_auth = false\nsupports_websockets = false\nrequest_max_retries = 0\nstream_max_retries = 0\n"
    )
}

#[implements("FR-19430-AC-3")]
fn fixture_launch(run_id: &str) -> OpenShellFixtureLaunch {
    OpenShellFixtureLaunch {
        ca_file: FIXTURE_CA.into(),
        token_env: "SWM1465_RELAY_FIXTURE_TOKEN".into(),
        synthetic_token: format!("synthetic-relay-{run_id}"),
        temp_dir: Some(OpenShellFixtureLaunch::TEMP_DIR.into()),
    }
}

#[implements("FR-19430-AC-3")]
fn create_fixture_home(home: &Path) -> Result<()> {
    let mut current = PathBuf::new();
    for component in home.components() {
        current.push(component.as_os_str());
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(Error::Input("linked fixture home; not followed"));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
            Err(error) => return Err(error.into()),
        }
    }
    fs::create_dir_all(home)?;
    native_evidence_home_is_unlinked(home)
}

#[implements("FR-19430-AC-3", "FR-19430-AC-4")]
fn configure_fixture_history(home: &Path) -> Result<()> {
    create_fixture_home(home)?;
    fs::DirBuilder::new().mode(0o700).create(home.join("tmp"))?;
    let sqlite_home = home.join("history-state");
    fs::DirBuilder::new().mode(0o700).create(&sqlite_home)?;
    let sqlite_home = sqlite_home
        .to_str()
        .ok_or(Error::Input("fixture SQLite home is not UTF-8"))?;
    let config = format!(
        "sqlite_home = {}\n{}",
        serde_json::to_string(sqlite_home)?,
        codex_config()
    );
    private_write(&home.join("config.toml"), config.as_bytes())
}

#[derive(Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
struct FixtureWarmupHistory {
    run_id: String,
    thread_id: String,
    turn_id: String,
}

#[implements("FR-19430-AC-2", "FR-19430-AC-4")]
fn fixture_warmup_history(
    run_id: &str,
    thread_id: &str,
    thread: &Value,
    page: &Value,
) -> Result<FixtureWarmupHistory> {
    if thread["thread"]["id"] != thread_id || page.get("nextCursor") != Some(&Value::Null) {
        return Err(Error::Assertion(
            "native warmup history has a different thread or incomplete page",
        ));
    }
    let turns = page["data"]
        .as_array()
        .ok_or(Error::Input("native warmup history omitted turns"))?;
    let [turn] = turns.as_slice() else {
        return Err(Error::Assertion(
            "fresh native history must contain exactly one warmup turn",
        ));
    };
    let turn_id = turn["id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or(Error::Input("native warmup turn omitted its identity"))?;
    if turn["rootTurnId"] != turn_id
        || turn["status"] != "completed"
        || turn.get("error") != Some(&Value::Null)
        || !turn["completedAt"].as_i64().is_some_and(|at| at > 0)
    {
        return Err(Error::Assertion(
            "native warmup history does not prove a completed original turn",
        ));
    }
    Ok(FixtureWarmupHistory {
        run_id: run_id.into(),
        thread_id: thread_id.into(),
        turn_id: turn_id.into(),
    })
}

#[implements("FR-19430-AC-2", "FR-19430-AC-4")]
fn verify_fixture_warmup_history(run_id: &str, thread_id: &str) -> Result<()> {
    if !safe_name(run_id, 12)
        || thread_id.is_empty()
        || read_bounded(Path::new("/sandbox/fixture-ready"), 64)? != run_id.as_bytes()
        || std::env::var_os("CODEX_HOME").as_deref() != Some(OsStr::new(NATIVE_CODEX_HOME))
    {
        return Err(Error::Input(
            "warmup readback requires the exact private fixture",
        ));
    }
    let log_root = Path::new(NATIVE_CODEX_HOME).join("log");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&log_root)?;
    native_evidence_home_is_unlinked(&log_root)?;
    let private_output = |name| {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(log_root.join(name))
    };
    let stderr = private_output("warmup-history-native.stderr")?;
    let trace = private_output("warmup-history-rpc.jsonl")?;
    let mut command = Command::new("/usr/local/bin/codex");
    command.arg("app-server");
    let mut rpc = native_matrix::NativeRpc::start_command(command, stderr, trace)?;
    let result = (|| {
        let thread = rpc.call("thread/read", json!({"threadId":thread_id}))?;
        let page = rpc.call(
            "thread/turns/list",
            json!({"threadId":thread_id,"limit":2,"itemsView":"notLoaded"}),
        )?;
        fixture_warmup_history(run_id, thread_id, &thread, &page)
    })();
    let stopped = rpc.stop();
    let history = result.and_then(|history| stopped.map(|()| history))?;
    serde_json::to_writer(std::io::stdout().lock(), &history)?;
    Ok(())
}

#[derive(Serialize)]
struct FixtureTrace<'a> {
    synthetic: bool,
    run_id: &'a str,
    request_number: u64,
    request: &'a Value,
    reply: &'a str,
}

fn fixture_crypto_command(name: &str, args: &[String]) -> Result<()> {
    let root = Path::new("/sandbox/fixture-tls");
    let mut child = Command::new("/usr/bin/openssl")
        .args(args)
        .stdin(Stdio::null())
        .stdout(
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(root.join(format!("{name}.stdout")))?,
        )
        .stderr(
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(root.join(format!("{name}.stderr")))?,
        )
        .process_group(0)
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(status) = child.try_wait()? {
            if !status.success() {
                return Err(Error::Command {
                    name: name.to_owned(),
                    status: status.code(),
                });
            }
            return Ok(());
        }
        if Instant::now() >= deadline {
            stop_owned_group(&mut child)?;
            return Err(Error::Timeout(name.to_owned()));
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn fixture_tls(run_id: &str) -> Result<()> {
    let root = Path::new("/sandbox/fixture-tls");
    fs::create_dir(root)?;
    fs::set_permissions(root, fs::Permissions::from_mode(0o700))?;
    let path = |name: &str| root.join(name).to_string_lossy().into_owned();
    fixture_crypto_command(
        "ca",
        &[
            "req".into(),
            "-x509".into(),
            "-newkey".into(),
            "rsa:2048".into(),
            "-nodes".into(),
            "-days".into(),
            "1".into(),
            "-subj".into(),
            format!("/CN=relay-ca-{run_id}"),
            "-addext".into(),
            "basicConstraints=critical,CA:TRUE".into(),
            "-addext".into(),
            "keyUsage=critical,keyCertSign,cRLSign".into(),
            "-keyout".into(),
            path("ca.key"),
            "-out".into(),
            path("ca.crt"),
        ],
    )?;
    fixture_crypto_command(
        "leaf-request",
        &[
            "req".into(),
            "-new".into(),
            "-newkey".into(),
            "rsa:2048".into(),
            "-nodes".into(),
            "-subj".into(),
            "/CN=localhost".into(),
            "-keyout".into(),
            path("server.key"),
            "-out".into(),
            path("server.csr"),
        ],
    )?;
    private_write(&root.join("server.ext"), b"basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\nsubjectAltName=IP:127.0.0.1,DNS:localhost\n")?;
    fixture_crypto_command(
        "leaf-sign",
        &[
            "x509".into(),
            "-req".into(),
            "-in".into(),
            path("server.csr"),
            "-CA".into(),
            path("ca.crt"),
            "-CAkey".into(),
            path("ca.key"),
            "-CAcreateserial".into(),
            "-days".into(),
            "1".into(),
            "-extfile".into(),
            path("server.ext"),
            "-out".into(),
            path("server.crt"),
        ],
    )?;
    fixture_crypto_command(
        "leaf-verify",
        &[
            "verify".into(),
            "-CAfile".into(),
            path("ca.crt"),
            path("server.crt"),
        ],
    )?;
    fs::remove_file(root.join("ca.key"))?;
    Ok(())
}

#[implements("FR-19430-AC-3", "FR-19430-AC-4")]
fn fixture(run_id: &str) -> Result<()> {
    if !safe_name(run_id, 12) {
        return Err(Error::Input("invalid fixture run ID"));
    }
    configure_fixture_history(Path::new(NATIVE_CODEX_HOME))?;
    fixture_tls(run_id)?;
    let initialized = Command::new("/usr/bin/git")
        .args(["init", "--quiet", "/sandbox/work"])
        .stdin(Stdio::null())
        .output()?;
    if !initialized.status.success() {
        return Err(Error::Assertion(
            "fresh fixture repository could not be initialized",
        ));
    }
    let cert = File::open("/sandbox/fixture-tls/server.crt")?;
    let certs =
        rustls_pemfile::certs(&mut BufReader::new(cert)).collect::<std::io::Result<Vec<_>>>()?;
    let key = rustls_pemfile::private_key(&mut BufReader::new(File::open(
        "/sandbox/fixture-tls/server.key",
    )?))?
    .ok_or(Error::Input("fixture TLS key missing"))?;
    let config =
        ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()?
            .with_no_client_auth()
            .with_single_cert(certs, key)?;
    let config = Arc::new(config);
    let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], MODEL_PORT)))?;
    let mut trace = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open("/sandbox/fixture-requests.jsonl")?;
    let mut http = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open("/sandbox/fixture-http.jsonl")?;
    private_write(Path::new("/sandbox/fixture-ready"), run_id.as_bytes())?;
    for (index, stream) in listener.incoming().enumerate() {
        if index >= 64 {
            return Err(Error::Assertion("fixture request bound exceeded"));
        }
        let stream = stream?;
        stream.set_read_timeout(Some(Duration::from_secs(15)))?;
        stream.set_write_timeout(Some(Duration::from_secs(15)))?;
        let mut tls = StreamOwned::new(ServerConnection::new(Arc::clone(&config))?, stream);
        let number = u64::try_from(index).map_err(|_| Error::Input("request count overflow"))? + 1;
        if let Err(error) = serve_fixture_http(&mut tls, run_id, number, &mut trace, &mut http) {
            write_jsonl(
                &mut http,
                &FixtureHttpTrace {
                    synthetic: true,
                    run_id,
                    connection: number,
                    method: None,
                    target: None,
                    status: None,
                    disposition: FixtureHttpDisposition::ResponseError,
                    error: Some(error.to_string()),
                },
            )?;
        }
    }
    Ok(())
}

fn latest_user_text(request: &Value) -> Option<(usize, String)> {
    let input = request.get("input")?.as_array()?;
    input.iter().enumerate().rev().find_map(|(index, item)| {
        if item["role"] != "user" {
            return None;
        }
        let content = item.get("content")?;
        let text = if let Some(text) = content.as_str() {
            text.to_owned()
        } else {
            content
                .as_array()?
                .iter()
                .filter_map(|part| part["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        };
        Some((index, text))
    })
}

struct FixtureAction {
    command: String,
    call_id: String,
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}

#[implements("FR-19430-AC-3", "FR-19430-AC-4")]
fn fixture_title_reply(request: &Value) -> Result<Option<String>> {
    let Some(format) = request.pointer("/text/format") else {
        return Ok(None);
    };
    if format["type"] == "text" {
        return Ok(None);
    }
    let observed_schema = json!({
        "additionalProperties":false,
        "properties":{"title":{"maxLength":36,"minLength":1,"type":"string"}},
        "required":["title"],"type":"object"
    });
    if format["type"] != "json_schema"
        || format["name"] != "codex_output_schema"
        || format["strict"] != true
        || format["schema"] != observed_schema
        || request["tools"]
            .as_array()
            .is_none_or(|tools| !tools.is_empty())
    {
        return Err(Error::Input(
            "unobserved auxiliary response schema or tools",
        ));
    }
    // Title generation can quote a send prompt, but cannot drive its tool call.
    Ok(Some(serde_json::to_string(
        &json!({"title":"Validate Relay smoke"}),
    )?))
}

fn fixture_action(request: &Value, run_id: &str) -> Result<Option<FixtureAction>> {
    if fixture_title_reply(request)?.is_some() {
        return Ok(None);
    }
    let Some((index, text)) = latest_user_text(request) else {
        return Ok(None);
    };
    let (target, body, action_name) = if let Some(target) = text.strip_prefix("RELAY_SEND:") {
        (target.trim(), format!("RELAY_PROBE:{run_id}"), "send")
    } else if let Some(target) = text.strip_prefix("RELAY_SEND_STOPPED:") {
        (target.trim(), format!("RELAY_STOPPED:{run_id}"), "stopped")
    } else if let Some(target) = text.strip_prefix("RELAY_CONTROL:") {
        (
            target.trim(),
            format!("RELAY_CONTROL_BODY:{run_id}"),
            "control",
        )
    } else {
        return Ok(None);
    };
    let address: relay_core::Address = target.parse()?;
    if address.tab().is_none()
        || (!target.starts_with(&format!("relay-{run_id}:"))
            && !target.starts_with(&format!("relay-control-{run_id}:")))
    {
        return Err(Error::Input(
            "fixture send target is outside the two run-private machines",
        ));
    }
    let call_id = format!("call_relay_{run_id}_{action_name}");
    let input = request["input"]
        .as_array()
        .ok_or(Error::Input("fixture input is not an array"))?;
    if input
        .iter()
        .skip(index + 1)
        .any(|item| item["type"] == "function_call_output" && item["call_id"] == call_id)
    {
        return Ok(None);
    }
    Ok(Some(FixtureAction {
        call_id,
        command: format!(
            "/usr/local/bin/agent-msg send {} {}",
            shell_quote(target),
            shell_quote(&body)
        ),
    }))
}

fn write_tool_response(
    stream: &mut impl Write,
    run_id: &str,
    number: u64,
    request: &Value,
    action: &FixtureAction,
) -> Result<()> {
    let tools = request["tools"]
        .as_array()
        .ok_or(Error::Input("source model has no declared tools"))?;
    let tool = tools
        .iter()
        .find(|tool| {
            matches!(
                tool["name"].as_str(),
                Some("exec_command" | "shell_command")
            )
        })
        .ok_or(Error::Input(
            "source model exposes neither exec_command nor shell_command",
        ))?;
    let name = tool["name"]
        .as_str()
        .ok_or(Error::Input("source tool has no name"))?;
    let arguments = if name == "exec_command" {
        json!({"cmd":action.command,"workdir":"/sandbox/work","max_output_tokens":2000})
    } else {
        json!({"command":action.command,"workdir":"/sandbox/work"})
    };
    let arguments = serde_json::to_string(&arguments)?;
    let item_id = format!("fc_{run_id}_{number}");
    let item = json!({"id":item_id,"type":"function_call","name":name,"call_id":action.call_id,
        "arguments":arguments,"status":"completed"});
    let response_id = format!("resp_{run_id}_{number}");
    let events = [
        json!({"type":"response.created","response":{"id":response_id,"object":"response","status":"in_progress","output":[]}}),
        json!({"type":"response.output_item.added","output_index":0,"item":{"id":item_id,"type":"function_call","name":name,
            "call_id":action.call_id,"arguments":"","status":"in_progress"}}),
        json!({"type":"response.function_call_arguments.delta","item_id":item_id,"output_index":0,"delta":arguments}),
        json!({"type":"response.function_call_arguments.done","item_id":item_id,"output_index":0,"arguments":arguments}),
        json!({"type":"response.output_item.done","output_index":0,"item":item}),
        json!({"type":"response.completed","response":{"id":response_id,"object":"response","status":"completed","output":[item],
            "usage":{"input_tokens":1,"output_tokens":1,"total_tokens":2}}}),
    ];
    write_events(stream, &events)
}

fn control_command(run_id: &str, name: &str, args: &[&str]) -> Result<Vec<u8>> {
    scoped_control_command(run_id, name, args, WAIT)
}

fn scoped_control_command(
    run_id: &str,
    name: &str,
    args: &[&str],
    bound: Duration,
) -> Result<Vec<u8>> {
    let session = format!("relay-{run_id}");
    let mut scoped = vec!["--session", session.as_str()];
    scoped.extend_from_slice(args);
    actor_command(name, Path::new("/usr/local/bin/herdr"), &scoped, bound)
}

fn actor_command(name: &str, program: &Path, args: &[&str], bound: Duration) -> Result<Vec<u8>> {
    let stem = format!(
        "{name}-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| Error::Input("invalid host clock"))?
            .as_nanos()
    );
    let output = Path::new("/sandbox/control-evidence").join(format!("{stem}.stdout"));
    let error = Path::new("/sandbox/control-evidence").join(format!("{stem}.stderr"));
    save_json(
        &Path::new("/sandbox/control-evidence").join(format!("{stem}.command.json")),
        &json!({"program":program,"args":args,"bound_ms":bound.as_millis()}),
    )?;
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&output)?,
        )
        .stderr(
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(error)?,
        );
    let mut child = command.spawn()?;
    let started = Instant::now();
    let deadline = started + bound;
    loop {
        if let Some(status) = child.try_wait()? {
            save_json(
                &Path::new("/sandbox/control-evidence").join(format!("{stem}.status.json")),
                &json!({"exit_code":status.code(),"elapsed_ms":started.elapsed().as_millis(),"timed_out":false}),
            )?;
            if !status.success() {
                return Err(Error::Command {
                    name: name.into(),
                    status: status.code(),
                });
            }
            return Ok(fs::read(output)?);
        }
        if Instant::now() >= deadline {
            child.kill()?;
            let status = child.wait()?;
            save_json(
                &Path::new("/sandbox/control-evidence").join(format!("{stem}.status.json")),
                &json!({"exit_code":status.code(),"elapsed_ms":started.elapsed().as_millis(),"timed_out":true}),
            )?;
            return Err(Error::Timeout(name.into()));
        }
        thread::sleep(Duration::from_millis(50));
    }
}

// The installed protocol22 API owns this response; no shared readiness type exists in this tree.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PrivateHerdrSnapshotReply {
    id: String,
    result: PrivateHerdrSnapshotResult,
    #[serde(default)]
    error: Option<Value>,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum PrivateHerdrSnapshotResult {
    SessionSnapshot { snapshot: PrivateHerdrSnapshot },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PrivateHerdrSnapshot {
    protocol: u32,
    version: String,
    agents: Vec<Value>,
    workspaces: Vec<Value>,
    tabs: Vec<Value>,
    panes: Vec<Value>,
    layouts: Vec<Value>,
    focused_pane_id: Option<String>,
    focused_tab_id: Option<String>,
    focused_workspace_id: Option<String>,
}

#[implements("FR-19430-AC-7")]
fn private_herdr_snapshot(bytes: &[u8]) -> Result<PrivateHerdrSnapshotReply> {
    let value: PrivateHerdrSnapshotReply = serde_json::from_slice(bytes)?;
    let PrivateHerdrSnapshotResult::SessionSnapshot { snapshot } = &value.result;
    if value.error.is_some()
        || value.id != "cli:api:snapshot"
        || snapshot.protocol != 22
        || snapshot.version.is_empty()
        || [
            &snapshot.agents,
            &snapshot.workspaces,
            &snapshot.tabs,
            &snapshot.panes,
            &snapshot.layouts,
        ]
        .iter()
        .any(|items| items.len() > 1024)
    {
        return Err(Error::Input(
            "private Herdr API did not return a protocol22 session snapshot",
        ));
    }
    Ok(value)
}
#[implements("FR-19430-AC-7")]
fn wait_private_herdr(run_id: &str, child: &mut Child, name: &str) -> Result<()> {
    let started = Instant::now();
    let bound = Duration::from_secs(15);
    loop {
        let left = bound
            .checked_sub(started.elapsed())
            .filter(|left| !left.is_zero())
            .ok_or_else(|| Error::Timeout("private Herdr API readiness".into()))?;
        if let Ok(bytes) = scoped_control_command(
            run_id,
            name,
            &["api", "snapshot"],
            left.min(Duration::from_secs(2)),
        ) && let Ok(snapshot) = private_herdr_snapshot(&bytes)
        {
            let socket = PathBuf::from(format!(
                "/sandbox/home/.config/herdr/sessions/relay-{run_id}/herdr.sock"
            ));
            if !fs::symlink_metadata(&socket)?.file_type().is_socket() {
                return Err(Error::Assertion(
                    "private Herdr API endpoint is not its exact session socket",
                ));
            }
            save_json(
                &Path::new("/sandbox/control-evidence").join(format!("{name}.ready.json")),
                &json!({"session_selector":format!("relay-{run_id}"),"socket":socket,"api":snapshot}),
            )?;
            return Ok(());
        }
        if child.try_wait()?.is_some() {
            return Err(Error::Assertion(
                "private Herdr exited before API readiness",
            ));
        }
        thread::sleep(Duration::from_millis(50).min(left));
    }
}

#[implements("FR-19430-AC-3", "FR-19430-AC-7")]
fn control_preflight() -> Result<()> {
    let helper = Path::new("/sandbox/.aidlc/codex/herdr-agent-state.sh");
    let metadata = fs::symlink_metadata(helper)?;
    if !metadata.is_file() || metadata.len() > 64 * 1024 {
        return Err(Error::Input(
            "official Herdr helper is absent, linked or oversized",
        ));
    }
    private_write(
        Path::new("/sandbox/control-evidence/official-herdr-helper.observed"),
        &fs::read(helper)?,
    )?;
    for (name, program) in [
        ("python3", "/usr/bin/python3"),
        ("bash", "/usr/bin/bash"),
        ("herdr", "/usr/local/bin/herdr"),
        ("codex", "/usr/local/bin/codex"),
        ("launcher", "/opt/relay-launcher/codex"),
        ("agent-msg", "/usr/local/bin/agent-msg"),
    ] {
        let path = Path::new(program);
        let resolved = actor_executable(path)?;
        save_json(
            &Path::new("/sandbox/control-evidence").join(format!("{name}.executable.json")),
            &json!({"requested_path":path,"resolved_path":resolved}),
        )?;
        actor_command(
            &format!("preflight-{name}"),
            path,
            &["--version"],
            Duration::from_secs(5),
        )?;
    }
    actor_command(
        "official-helper-identity",
        Path::new("/usr/bin/sha256sum"),
        &["/sandbox/.aidlc/codex/herdr-agent-state.sh"],
        Duration::from_secs(5),
    )?;
    Ok(())
}

#[implements("FR-19430-AC-3")]
fn actor_executable(path: &Path) -> Result<PathBuf> {
    let resolved = path.canonicalize()?;
    if !resolved.is_file() || fs::metadata(&resolved)?.permissions().mode() & 0o111 == 0 {
        return Err(Error::Input(
            "official helper runtime or candidate executable is unavailable",
        ));
    }
    Ok(resolved)
}

fn retain_actor_diagnostics(run_id: &str, homes: &[PathBuf]) -> Result<()> {
    if !safe_name(run_id, 12) || std::env::var("HOME").ok().as_deref() != Some("/sandbox/home") {
        return Err(Error::Input(
            "diagnostic capture requires the exact private actor",
        ));
    }
    fn copy(
        source: &Path,
        target: &Path,
        count: &mut usize,
        bytes: &mut u64,
        depth: usize,
    ) -> Result<()> {
        let metadata = fs::symlink_metadata(source)?;
        if metadata.file_type().is_symlink() || depth > 12 || *count >= 256 {
            return Err(Error::Input(
                "source diagnostic tree is linked or exceeds its bound",
            ));
        }
        *count += 1;
        if metadata.is_dir() {
            fs::create_dir(target)?;
            for entry in fs::read_dir(source)? {
                let entry = entry?;
                copy(
                    &entry.path(),
                    &target.join(entry.file_name()),
                    count,
                    bytes,
                    depth + 1,
                )?;
            }
        } else if metadata.is_file() {
            let mut content = Vec::new();
            File::open(source)?
                .take(16 * 1024 * 1024 + 1)
                .read_to_end(&mut content)?;
            let length = u64::try_from(content.len())
                .map_err(|_| Error::Input("source diagnostic size overflow"))?;
            *bytes = bytes
                .checked_add(length)
                .ok_or(Error::Input("source diagnostic size overflow"))?;
            if length > 16 * 1024 * 1024 || *bytes > 64 * 1024 * 1024 {
                return Err(Error::Input("source diagnostic bytes exceed their bound"));
            }
            private_write(target, &content)?;
        } else {
            return Err(Error::Input("source diagnostic is not an ordinary file"));
        }
        Ok(())
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Error::Input("invalid diagnostic clock"))?
        .as_nanos();
    let root = Path::new("/sandbox/control-evidence").join(format!("diagnostics-{stamp}"));
    fs::create_dir(&root)?;
    let mut sources = vec![
        PathBuf::from("/sandbox/fixture-http.jsonl"),
        PathBuf::from(format!(
            "/sandbox/home/.config/herdr/sessions/relay-{run_id}/herdr-server.log"
        )),
        PathBuf::from("/sandbox/.aidlc/codex/herdr-agent-state.sh"),
    ];
    for home in homes {
        if !home.starts_with("/sandbox") {
            return Err(Error::Input(
                "source transcript home is outside its private actor",
            ));
        }
        let sessions = home.join("sessions");
        if !sources.contains(&sessions) {
            sources.push(sessions);
        }
    }
    let mut count = 0;
    let mut bytes = 0;
    let mut retained = Vec::new();
    for (index, source) in sources.iter().enumerate() {
        let present = source.try_exists()?;
        retained.push(json!({"source":source,"present":present,"artifact":index}));
        if present {
            copy(
                source,
                &root.join(format!("artifact-{index}")),
                &mut count,
                &mut bytes,
                0,
            )?;
        }
    }
    save_json(
        &root.join("manifest.json"),
        &json!({"run_id":run_id,"sources":retained,"entries":count,"bytes":bytes}),
    )
}

#[implements("FR-19430-AC-7")]
fn merge_control_hooks(consume_on_stop: bool) -> Result<()> {
    let path = Path::new("/sandbox/.aidlc/codex/hooks.json");
    let mut hooks: Value = serde_json::from_slice(&fs::read(path)?)?;
    let groups = hooks
        .get_mut("hooks")
        .and_then(Value::as_object_mut)
        .ok_or(Error::Input("Herdr installer omitted hooks object"))?;
    let session = groups
        .get_mut("SessionStart")
        .and_then(Value::as_array_mut)
        .ok_or(Error::Input(
            "Herdr installer omitted genuine SessionStart association hook",
        ))?;
    if session.is_empty() || !serde_json::to_string(session)?.contains("herdr") {
        return Err(Error::Input(
            "installed startup hook is not Herdr's association producer",
        ));
    }
    fs::copy(path, "/sandbox/control-evidence/installed-herdr-hooks.json")?;
    let mut helper_hooks = 0;
    for group in session.iter() {
        for hook in group["hooks"]
            .as_array()
            .ok_or(Error::Input("invalid installed Herdr hook group"))?
        {
            if hook["command"] == "bash '/sandbox/.aidlc/codex/herdr-agent-state.sh' session" {
                helper_hooks += 1;
            }
        }
    }
    if helper_hooks != 1 {
        return Err(Error::Input(
            "unobserved official Herdr SessionStart helper invocation",
        ));
    }
    *session = vec![json!({"matcher":"*","hooks":[{"type":"command",
        "command":"/opt/relay-fixture/runner capture-session-start","timeout":12}]})];
    if consume_on_stop {
        groups.entry("Stop").or_insert_with(|| json!([])).as_array_mut().ok_or(Error::Input("invalid Stop hooks"))?
            .push(json!({"hooks":[{"type":"command","command":"/opt/relay-fixture/runner capture-relay-hook","timeout":5}]}));
    }
    // Replace only the new container's just-installed hook file, after retaining it.
    fs::write(path, serde_json::to_vec_pretty(&hooks)?)?;
    fs::copy(path, "/sandbox/control-evidence/qualified-hooks.json")?;
    Ok(())
}

#[implements("FR-19430-AC-7")]
fn control(run_id: &str) -> Result<()> {
    if !safe_name(run_id, 12) || std::env::var("HOME").ok().as_deref() != Some("/sandbox/home") {
        return Err(Error::Input(
            "control is permitted only inside the newly owned fixture container",
        ));
    }
    fs::create_dir_all("/sandbox/home")?;
    fs::create_dir_all("/sandbox/control-evidence")?;
    let result = control_inner(run_id);
    if result.is_err() {
        for (name, args) in [
            ("failure-agent-get", vec!["agent", "get", "relay-origin"]),
            (
                "failure-agent-read",
                vec![
                    "agent",
                    "read",
                    "relay-origin",
                    "--source",
                    "recent-unwrapped",
                    "--lines",
                    "120",
                ],
            ),
            ("failure-api-snapshot", vec!["api", "snapshot"]),
        ] {
            let _ = scoped_control_command(run_id, name, &args, Duration::from_secs(2));
        }
    }
    let diagnostic = retain_actor_diagnostics(run_id, &[PathBuf::from("/sandbox/.aidlc/codex")]);
    if let Err(error) = &diagnostic {
        eprintln!("source diagnostic retention failed: {error}");
    }
    result.and(diagnostic)
}

fn control_inner(run_id: &str) -> Result<()> {
    private_write(
        Path::new("/sandbox/relay.toml"),
        b"[watcher]\ndelivery = \"herdr\"\n",
    )?;
    // This bootstrap controls only its explicitly named, new container-private TEST session.
    save_json(
        Path::new("/sandbox/control-evidence/bootstrap-context.json"),
        &json!({
        "inherited_herdr":std::env::var("HERDR_ENV").ok().as_deref()==Some("1"),
        "scope":"explicitly authorized fresh named headless TEST session", "run_id":run_id}),
    )?;
    let fixture_run = run_id.to_owned();
    let fixture_task = thread::spawn(move || fixture(&fixture_run));
    let deadline = Instant::now() + Duration::from_secs(15);
    while !Path::new("/sandbox/fixture-ready").is_file() {
        if fixture_task.is_finished() {
            return fixture_task
                .join()
                .map_err(|_| Error::Assertion("fixture thread panicked"))?;
        }
        if Instant::now() >= deadline {
            return Err(Error::Timeout("private source model readiness".into()));
        }
        thread::sleep(Duration::from_millis(20));
    }
    control_command(
        run_id,
        "install-herdr-codex",
        &["integration", "install", "codex"],
    )?;
    merge_control_hooks(true)?;
    control_preflight()?;
    let mut server = Command::new("/usr/local/bin/herdr")
        .args(["--session", &format!("relay-{run_id}"), "server"])
        .stdin(Stdio::null())
        .stdout(File::create("/sandbox/control-evidence/server.stdout")?)
        .stderr(File::create("/sandbox/control-evidence/server.stderr")?)
        .spawn()?;
    wait_private_herdr(run_id, &mut server, "server-ready")?;
    let workspace: Value = serde_json::from_slice(&control_command(
        run_id,
        "workspace-create",
        &[
            "workspace",
            "create",
            "--cwd",
            "/sandbox/work",
            "--label",
            "relay-source",
            "--no-focus",
        ],
    )?)?;
    let pane = workspace
        .pointer("/result/root_pane/pane_id")
        .and_then(Value::as_str)
        .ok_or(Error::Input(
            "Herdr workspace create omitted returned pane ID",
        ))?;
    let tab = workspace
        .pointer("/result/tab/tab_id")
        .and_then(Value::as_str)
        .ok_or(Error::Input(
            "Herdr workspace create omitted returned tab ID",
        ))?;
    control_command(run_id, "tab-label", &["tab", "rename", tab, "origin"])?;
    control_command(
        run_id,
        "agent-start",
        &[
            "agent",
            "start",
            "relay-origin",
            "--kind",
            "codex",
            "--pane",
            pane,
            "--",
            "--no-daemon",
            "--dangerously-bypass-hook-trust",
            "--no-alt-screen",
            "-a",
            "never",
            "-s",
            "danger-full-access",
        ],
    )?;
    // The first real prompt produces the real SessionStart payload and association.
    submit_native_prompt(
        run_id,
        "first-prompt",
        Path::new("/sandbox/.aidlc/codex"),
        &format!("RELAY_INITIALIZE:{run_id}"),
        Instant::now() + WAIT,
    )?;
    control_command(
        run_id,
        "genuine-agent-get",
        &["agent", "get", "relay-origin"],
    )?;
    private_write(Path::new("/sandbox/control-ready"), run_id.as_bytes())?;
    loop {
        if let Some(status) = server.try_wait()? {
            return Err(Error::Command {
                name: "private Herdr server".into(),
                status: status.code(),
            });
        }
        if fixture_task.is_finished() {
            return fixture_task
                .join()
                .map_err(|_| Error::Assertion("fixture thread panicked"))?;
        }
        thread::sleep(Duration::from_secs(1));
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PromptRequest {
    pane: String,
    prompt: String,
}

#[implements("FR-19430-AC-4")]
fn reserve_prompt(root: &Path, pane: &str, prompt: &str) -> Result<usize> {
    private_write(
        &root.join("prompt-submission.lock"),
        b"one native prompt outstanding",
    )?;
    let path = root.join("prompt-submissions.jsonl");
    let previous = if path.try_exists()? {
        read_bounded(&path, MAX_BODY)?
    } else {
        Vec::new()
    };
    if previous.len() > MAX_BODY || prompt.len() > 4096 {
        return Err(Error::Input("prompt submission history exceeded its bound"));
    }
    let entries: Vec<PromptRequest> = previous
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .map(serde_json::from_slice)
        .collect::<std::result::Result<_, _>>()?;
    if entries.len() >= 128
        || entries
            .iter()
            .any(|entry| entry.pane == pane && entry.prompt == prompt)
    {
        return Err(Error::Assertion(
            "duplicate native prompt submission refused",
        ));
    }
    let mut log = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(path)?;
    write_jsonl(
        &mut log,
        &PromptRequest {
            pane: pane.into(),
            prompt: prompt.into(),
        },
    )?;
    Ok(entries.len())
}

fn read_bounded(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(u64::try_from(limit).map_err(|_| Error::Input("file limit overflow"))? + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(Error::Input("private evidence file exceeded its bound"));
    }
    Ok(bytes)
}

fn prompt_remaining(deadline: Instant, now: Instant) -> Result<Duration> {
    deadline
        .checked_duration_since(now)
        .filter(|left| !left.is_zero())
        .ok_or_else(|| Error::Timeout("exact native prompt completion".into()))
}

#[derive(Clone, Serialize)]
struct TranscriptBoundary {
    path: PathBuf,
    device: u64,
    inode: u64,
    length: usize,
    last_ordinal: Option<u64>,
    #[serde(skip)]
    prefix: Vec<u8>,
}

#[implements("FR-19430-AC-4")]
fn verify_transcript_boundaries(
    before: &[TranscriptBoundary],
    current: &[TranscriptBoundary],
) -> Result<()> {
    for old in before {
        let file = current
            .iter()
            .find(|file| file.path == old.path)
            .ok_or(Error::Assertion("observed native transcript disappeared"))?;
        if old.device != file.device
            || old.inode != file.inode
            || !file.prefix.starts_with(&old.prefix)
        {
            return Err(Error::Assertion(
                "native transcript rotated, truncated or rewrote its boundary",
            ));
        }
    }
    Ok(())
}

fn transcript_inventory(home: &Path) -> Result<Vec<TranscriptBoundary>> {
    fn collect(path: &Path, paths: &mut Vec<PathBuf>, depth: usize) -> Result<()> {
        if depth > 8 || paths.len() >= 128 {
            return Err(Error::Input("native transcript inventory bound exceeded"));
        }
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                return Err(Error::Input("native transcript path is linked"));
            }
            if kind.is_dir() {
                collect(&entry.path(), paths, depth + 1)?;
            } else if kind.is_file()
                && entry
                    .path()
                    .extension()
                    .is_some_and(|extension| extension == "jsonl")
            {
                if paths.len() >= 128 {
                    return Err(Error::Input("native transcript inventory bound exceeded"));
                }
                paths.push(entry.path());
            }
        }
        Ok(())
    }
    let root = home.join("sessions");
    let mut paths = Vec::new();
    if root.try_exists()? {
        if fs::symlink_metadata(&root)?.file_type().is_symlink() {
            return Err(Error::Input("native transcript root is linked"));
        }
        collect(&root, &mut paths, 0)?;
    }
    paths.sort();
    let mut total = 0usize;
    let mut files = Vec::new();
    for path in paths {
        let metadata = fs::symlink_metadata(&path)?;
        let mut bytes = Vec::new();
        File::open(&path)?
            .take(16 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)?;
        total = total
            .checked_add(bytes.len())
            .ok_or(Error::Input("native inventory bytes overflow"))?;
        if bytes.len() > 16 * 1024 * 1024 || total > 64 * 1024 * 1024 {
            return Err(Error::Input("native transcript inventory bytes exceeded"));
        }
        let records = transcript_records(&bytes)?;
        let last_ordinal = records.last().and_then(|record| record["ordinal"].as_u64());
        files.push(TranscriptBoundary {
            path,
            device: metadata.dev(),
            inode: metadata.ino(),
            length: bytes.len(),
            last_ordinal,
            prefix: bytes,
        });
    }
    Ok(files)
}

fn transcript_records(bytes: &[u8]) -> Result<Vec<Value>> {
    let complete = bytes
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(&[][..], |end| &bytes[..=end]);
    let records: Vec<Value> = complete
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .map(serde_json::from_slice)
        .collect::<std::result::Result<_, _>>()?;
    let mut last = None;
    for record in &records {
        let ordinal = record["ordinal"]
            .as_u64()
            .ok_or(Error::Input("native transcript ordinal missing"))?;
        if last.is_some_and(|last| ordinal <= last) {
            return Err(Error::Assertion("native transcript ordinals conflict"));
        }
        last = Some(ordinal);
    }
    Ok(records)
}

#[derive(Debug, PartialEq, Eq, Serialize)]
struct NativePromptCompletion {
    session: String,
    turn: String,
    user_item: String,
    client_id: String,
    start_ordinal: u64,
    user_ordinal: u64,
    complete_ordinal: u64,
}

#[implements("FR-19430-AC-4", "FR-19430-AC-7")]
fn native_prompt_completion(
    records: &[Value],
    session: &str,
    prompt: &str,
    after: Option<u64>,
) -> Result<Option<NativePromptCompletion>> {
    let Some(meta) = records.first() else {
        return Ok(None);
    };
    if meta["type"] != "session_meta"
        || meta["payload"]["id"] != session
        || meta["payload"]["session_id"] != session
    {
        return Err(Error::Assertion(
            "native transcript does not belong to the genuine source session",
        ));
    }
    let mut last = None;
    for (index, record) in records.iter().enumerate() {
        let ordinal = record["ordinal"]
            .as_u64()
            .ok_or(Error::Input("native transcript ordinal missing"))?;
        if last.is_some_and(|last| ordinal <= last)
            || (index > 0 && record["type"] == "session_meta")
        {
            return Err(Error::Assertion(
                "native transcript identity or ordinal conflicts",
            ));
        }
        last = Some(ordinal);
    }
    let mut turn: Option<(String, u64)> = None;
    let mut user: Option<(String, String, u64)> = None;
    for record in records.iter().filter(|record| {
        after.is_none_or(|after| {
            record["ordinal"]
                .as_u64()
                .is_some_and(|ordinal| ordinal > after)
        })
    }) {
        if record["type"] != "event_msg" {
            continue;
        }
        let payload = &record["payload"];
        let ordinal = record["ordinal"]
            .as_u64()
            .ok_or(Error::Input("new native ordinal missing"))?;
        match payload["type"].as_str() {
            Some("task_started") => {
                let id = payload["turn_id"]
                    .as_str()
                    .filter(|id| !id.is_empty())
                    .ok_or(Error::Input("native started turn missing"))?;
                if turn.is_some()
                    || payload["root_turn_id"] != id
                    || payload["turn_attribution"]["turn_id"] != id
                    || payload["turn_attribution"]["root_turn_id"] != id
                    || payload["turn_attribution"]["turn_trigger"] != "user"
                {
                    return Err(Error::Assertion(
                        "new native turn has conflicting or auxiliary attribution",
                    ));
                }
                turn = Some((id.to_owned(), ordinal));
            }
            Some("item_completed") if payload["item"]["type"] == "UserMessage" => {
                let Some((id, _)) = &turn else {
                    return Err(Error::Assertion(
                        "native user input has no new started turn",
                    ));
                };
                let content = payload["item"]["content"]
                    .as_array()
                    .ok_or(Error::Input("native user content missing"))?;
                if user.is_some()
                    || payload["thread_id"] != session
                    || payload["turn_id"] != id.as_str()
                    || !matches!(content.as_slice(), [part] if part["type"] == "text" && part["text"] == prompt)
                {
                    return Err(Error::Assertion(
                        "native input belongs to a different session, turn or prompt",
                    ));
                }
                let item = payload["item"]["id"]
                    .as_str()
                    .filter(|id| !id.is_empty())
                    .ok_or(Error::Input("native user item ID missing"))?;
                let client = payload["item"]["client_id"]
                    .as_str()
                    .filter(|id| !id.is_empty())
                    .ok_or(Error::Input("native client input ID missing"))?;
                user = Some((item.to_owned(), client.to_owned(), ordinal));
            }
            Some("task_complete") => {
                let (Some((turn, start_ordinal)), Some((user_item, client_id, user_ordinal))) =
                    (turn, user)
                else {
                    return Err(Error::Assertion(
                        "native completion has no attributable new user input",
                    ));
                };
                if payload["turn_id"] != turn || payload["root_turn_id"] != turn {
                    return Err(Error::Assertion("native completion is from another turn"));
                }
                return Ok(Some(NativePromptCompletion {
                    session: session.into(),
                    turn,
                    user_item,
                    client_id,
                    start_ordinal,
                    user_ordinal,
                    complete_ordinal: ordinal,
                }));
            }
            _ => {}
        }
    }
    Ok(None)
}

fn source_identity(bytes: &[u8]) -> Result<(String, Option<String>)> {
    let value: Value = serde_json::from_slice(bytes)?;
    let agent = &value["result"]["agent"];
    let pane = agent["pane_id"]
        .as_str()
        .filter(|pane| !pane.is_empty())
        .ok_or(Error::Input("actual Herdr source pane missing"))?;
    if agent["agent"] != "codex" {
        return Err(Error::Assertion("private source is not actual Codex"));
    }
    let session = match agent.get("agent_session").filter(|value| !value.is_null()) {
        Some(session) if session["kind"] == "id" && session["agent"] == "codex" => Some(
            session["value"]
                .as_str()
                .filter(|id| !id.is_empty())
                .ok_or(Error::Input("actual native session ID missing"))?
                .to_owned(),
        ),
        Some(_) => {
            return Err(Error::Assertion(
                "actual Herdr source session kind is unsupported",
            ));
        }
        None => None,
    };
    Ok((pane.into(), session))
}

#[implements("FR-19430-AC-4", "FR-19430-AC-7")]
fn submit_native_prompt(
    run_id: &str,
    name: &str,
    home: &Path,
    prompt: &str,
    deadline: Instant,
) -> Result<()> {
    let remaining = || prompt_remaining(deadline, Instant::now());
    let before_identity = scoped_control_command(
        run_id,
        &format!("{name}-before"),
        &["agent", "get", "relay-origin"],
        remaining()?.min(Duration::from_secs(2)),
    )?;
    let (pane, known_session) = source_identity(&before_identity)?;
    let root = Path::new("/sandbox/control-evidence");
    let sequence = reserve_prompt(root, &pane, prompt)?;
    let before = transcript_inventory(home)?;
    if before
        .iter()
        .any(|file| !file.prefix.is_empty() && !file.prefix.ends_with(b"\n"))
    {
        return Err(Error::Assertion(
            "native record was incomplete before prompt submission",
        ));
    }
    let qualified_path = root.join("session-start-qualified.jsonl");
    let (qualified_before, mut qualified_identity, mut qualified_prefix) =
        if qualified_path.try_exists()? {
            let metadata = fs::symlink_metadata(&qualified_path)?;
            let bytes = read_bounded(&qualified_path, MAX_BODY)?;
            (
                metadata.len(),
                Some((metadata.dev(), metadata.ino())),
                bytes,
            )
        } else {
            (0, None, Vec::new())
        };
    let mut seen = before.clone();
    save_json(
        &root.join(format!("prompt-{sequence}.boundary.json")),
        &json!({"pane":pane,"known_session":known_session,
        "prompt":prompt,"transcripts":before,"qualified_bytes":qualified_before,"submission_count":1}),
    )?;
    scoped_control_command(
        run_id,
        name,
        &["agent", "prompt", "relay-origin", prompt],
        remaining()?,
    )?;
    loop {
        remaining()?;
        if root.join("session-start-active.lock").try_exists()? {
            thread::sleep(Duration::from_millis(50).min(remaining()?));
            continue;
        }
        if qualified_path.try_exists()? {
            let bytes = read_bounded(&qualified_path, MAX_BODY)?;
            let metadata = fs::symlink_metadata(&qualified_path)?;
            let identity = (metadata.dev(), metadata.ino());
            if !metadata.is_file()
                || qualified_identity.is_some_and(|old| old != identity)
                || !bytes.starts_with(&qualified_prefix)
            {
                return Err(Error::Assertion(
                    "qualified startup evidence rotated or rewrote its boundary",
                ));
            }
            if bytes.len() > MAX_BODY {
                return Err(Error::Input(
                    "qualified startup evidence exceeded its bound",
                ));
            }
            qualified_identity = Some(identity);
            qualified_prefix = bytes.clone();
            let mut position = 0usize;
            let mut matching = Vec::new();
            for line in bytes
                .split_inclusive(|byte| *byte == b'\n')
                .filter(|line| line.ends_with(b"\n"))
            {
                let qualified: QualifiedSession = serde_json::from_slice(line)?;
                let fresh = u64::try_from(position)
                    .map_err(|_| Error::Input("qualified evidence offset overflow"))?
                    >= qualified_before;
                if qualified.pane.as_str() == pane
                    && known_session
                        .as_ref()
                        .is_none_or(|session| qualified.session_id.as_str() == session)
                    && (known_session.is_some() || fresh)
                {
                    matching.push(qualified);
                }
                position += line.len();
            }
            if matching.iter().any(|record| {
                matching
                    .first()
                    .is_some_and(|first| record.session_id != first.session_id)
            }) {
                return Err(Error::Assertion(
                    "genuine startup source identity is ambiguous",
                ));
            }
            matching.sort_by_key(|record| record.completed_ms);
            if matching
                .windows(2)
                .any(|pair| pair[0].completed_ms == pair[1].completed_ms)
            {
                return Err(Error::Assertion(
                    "genuine startup qualification order is ambiguous",
                ));
            }
            if let Some(qualified) = matching.last() {
                if !startup_qualified(
                    qualified.session_id.as_str(),
                    &pane,
                    std::slice::from_ref(qualified),
                ) {
                    return Err(Error::Assertion(
                        "retained startup qualifier does not prove its exact enrollment",
                    ));
                }
                if !qualified.transcript_path.starts_with(home.join("sessions")) {
                    return Err(Error::Assertion(
                        "genuine transcript is outside its source home",
                    ));
                }
                if qualified.registration.codex_home.as_deref() != Some(home) {
                    return Err(Error::Assertion(
                        "genuine startup qualification belongs to another native home",
                    ));
                }
                let files = transcript_inventory(home)?;
                verify_transcript_boundaries(&seen, &files)?;
                seen = files.clone();
                let mut same_session_files = 0;
                for file in &files {
                    if transcript_records(&file.prefix)?
                        .first()
                        .is_some_and(|meta| {
                            meta["payload"]["session_id"] == qualified.session_id.as_str()
                        })
                    {
                        same_session_files += 1;
                    }
                }
                if same_session_files > 1 {
                    return Err(Error::Assertion(
                        "native session has conflicting transcript paths",
                    ));
                }
                if let Some(file) = files
                    .iter()
                    .find(|file| file.path == qualified.transcript_path)
                {
                    let after = before
                        .iter()
                        .find(|old| old.path == file.path)
                        .and_then(|old| old.last_ordinal);
                    if let Some(completion) = native_prompt_completion(
                        &transcript_records(&file.prefix)?,
                        qualified.session_id.as_str(),
                        prompt,
                        after,
                    )? {
                        let live = scoped_control_command(
                            run_id,
                            &format!("{name}-after"),
                            &["agent", "get", "relay-origin"],
                            remaining()?.min(Duration::from_secs(2)),
                        )?;
                        if source_identity(&live)?
                            != (pane.clone(), Some(qualified.session_id.to_string()))
                        {
                            return Err(Error::Assertion(
                                "genuine source changed before native completion readback",
                            ));
                        }
                        remaining()?;
                        save_json(
                            &root.join(format!("prompt-{sequence}.completion.json")),
                            &completion,
                        )?;
                        fs::remove_file(root.join("prompt-submission.lock"))?;
                        return Ok(());
                    }
                }
            }
        } else if qualified_identity.is_some() {
            return Err(Error::Assertion("qualified startup evidence disappeared"));
        }
        thread::sleep(Duration::from_millis(50).min(remaining()?));
    }
}

fn wait_control_ready(run_id: &str, deadline: Instant) -> Result<()> {
    if !safe_name(run_id, 12) {
        return Err(Error::Input("invalid private Herdr run"));
    }
    while !Path::new("/sandbox/control-ready").is_file() {
        if Instant::now() >= deadline {
            return Err(Error::Timeout("private Herdr source readiness".into()));
        }
        thread::sleep(Duration::from_millis(50));
    }
    if fs::read("/sandbox/control-ready")? != run_id.as_bytes() {
        return Err(Error::Assertion("source readiness belongs to another run"));
    }
    Ok(())
}

#[implements("FR-19430-AC-7")]
fn control_prompt(run_id: &str, prompt: &str) -> Result<()> {
    let deadline = Instant::now() + WAIT;
    wait_control_ready(run_id, deadline)?;
    submit_native_prompt(
        run_id,
        "prompt",
        Path::new("/sandbox/.aidlc/codex"),
        prompt,
        deadline,
    )?;
    control_command(
        run_id,
        "read",
        &[
            "agent",
            "read",
            "relay-origin",
            "--source",
            "recent-unwrapped",
            "--lines",
            "120",
        ],
    )?;
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SessionHook {
    Herdr,
    Relay,
}

#[implements("FR-19430-AC-7")]
fn ordered_session_hooks(
    input: &[u8],
    mut invoke: impl FnMut(SessionHook, &[u8]) -> Result<()>,
) -> Result<()> {
    invoke(SessionHook::Herdr, input)?;
    invoke(SessionHook::Relay, input)
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct QualifiedSession {
    session_id: relay_core::SessionId,
    pane: relay_core::PaneId,
    transcript_path: PathBuf,
    registration: Registration,
    started_ms: i64,
    completed_ms: i64,
}

#[implements("FR-19430-AC-7")]
fn startup_qualified(session: &str, pane: &str, records: &[QualifiedSession]) -> bool {
    records.iter().any(|record| {
        record.session_id.as_str() == session
            && record.pane.as_str() == pane
            && record.registration.kind == "codex"
            && record.registration.session_id.as_ref() == Some(&record.session_id)
            && record.registration.herdr_pane.as_ref() == Some(&record.pane)
            && record.registration.full_address().is_some()
            && record.registration.last_seen_ms >= record.started_ms
            && record.completed_ms >= record.started_ms
    })
}

#[implements("FR-19430-AC-7")]
fn record_session_start(bytes: &[u8]) -> Result<()> {
    let event: Value = serde_json::from_slice(bytes)?;
    if event["hook_event_name"] != "SessionStart"
        || event.get("agent_id").is_some_and(|value| !value.is_null())
        || std::env::var("HERDR_ENV").ok().as_deref() != Some("1")
    {
        return Err(Error::Input("capture requires a genuine lead SessionStart"));
    }
    let mut context = BTreeMap::new();
    for name in [
        "HERDR_ENV",
        "HERDR_SESSION",
        "HERDR_SESSION_NAME",
        "HERDR_SOCKET_PATH",
        "HERDR_WORKSPACE_ID",
        "HERDR_TAB_ID",
        "HERDR_PANE_ID",
        "CODEX_THREAD_ID",
        "CODEX_HOME",
    ] {
        if let Ok(value) = std::env::var(name) {
            context.insert(name, value);
        }
    }
    let mut output = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open("/sandbox/control-evidence/session-start.jsonl")?;
    serde_json::to_writer(
        &mut output,
        &json!({"hook_event_name":event["hook_event_name"],"session_id":event["session_id"],"transcript_path":event["transcript_path"],"context":context}),
    )?;
    output.write_all(b"\n")?;
    Ok(())
}

struct FixtureHttpHead {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
}

impl FixtureHttpHead {
    fn is_responses(&self) -> bool {
        self.method == "POST" && self.target.split('?').next() == Some("/v1/responses")
    }

    fn authorized(&self, token: &str) -> bool {
        let mut values = self
            .headers
            .iter()
            .filter(|(key, _)| key == "authorization");
        match (values.next(), values.next()) {
            (Some((_, value)), None) => value.strip_prefix("Bearer ") == Some(token),
            _ => false,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum FixtureHttpDisposition {
    Received,
    UnsupportedRoute,
    Unauthorized,
    Malformed,
    Responses,
    ResponseError,
}

#[derive(Serialize)]
struct FixtureHttpTrace<'a> {
    synthetic: bool,
    run_id: &'a str,
    connection: u64,
    method: Option<&'a str>,
    target: Option<&'a str>,
    status: Option<u16>,
    disposition: FixtureHttpDisposition,
    error: Option<String>,
}

fn write_jsonl(output: &mut impl Write, value: &impl Serialize) -> Result<()> {
    serde_json::to_writer(&mut *output, value)?;
    output.write_all(b"\n")?;
    output.flush()?;
    Ok(())
}

fn read_http_head(stream: &mut impl Read) -> Result<FixtureHttpHead> {
    let mut bytes = Vec::new();
    loop {
        let mut byte = [0];
        stream.read_exact(&mut byte)?;
        bytes.push(byte[0]);
        if bytes.ends_with(b"\r\n\r\n") {
            break;
        }
        if bytes.len() >= 32 * 1024 {
            return Err(Error::Input("fixture HTTP headers exceeded bound"));
        }
    }
    let header = std::str::from_utf8(&bytes).map_err(|_| Error::Input("non UTF-8 HTTP header"))?;
    let mut lines = header.split("\r\n");
    let request = lines
        .next()
        .ok_or(Error::Input("HTTP request line missing"))?;
    let parts: Vec<_> = request.split_ascii_whitespace().collect();
    let [method, target, version] = parts.as_slice() else {
        return Err(Error::Input("malformed HTTP request line"));
    };
    if !matches!(*version, "HTTP/1.0" | "HTTP/1.1")
        || !method.bytes().all(|byte| byte.is_ascii_uppercase())
        || !target.starts_with('/')
        || target.len() > 4096
        || target.chars().any(char::is_control)
    {
        return Err(Error::Input("unsupported HTTP request line"));
    }
    let mut headers = Vec::new();
    for line in lines.filter(|line| !line.is_empty()) {
        let (key, value) = line
            .split_once(':')
            .ok_or(Error::Input("malformed HTTP header"))?;
        if key.is_empty()
            || !key
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return Err(Error::Input("unsupported HTTP header name"));
        }
        headers.push((key.to_ascii_lowercase(), value.trim().to_owned()));
    }
    Ok(FixtureHttpHead {
        method: (*method).to_owned(),
        target: (*target).to_owned(),
        headers,
    })
}

fn read_http_body(stream: &mut impl Read, head: &FixtureHttpHead) -> Result<Vec<u8>> {
    let mut length = None;
    for (key, value) in &head.headers {
        match key.as_str() {
            "content-length" => {
                if length.is_some() {
                    return Err(Error::Input("duplicate content-length"));
                }
                length = Some(
                    value
                        .parse::<usize>()
                        .map_err(|_| Error::Input("invalid content-length"))?,
                );
            }
            "transfer-encoding" => {
                return Err(Error::Input("chunked fixture requests unsupported"));
            }
            _ => {}
        }
    }
    let length = match length {
        Some(length) if length <= MAX_BODY => length,
        None if head.method == "GET" || head.method == "HEAD" => 0,
        _ => return Err(Error::Input("missing or oversized content-length")),
    };
    let mut body = vec![0; length];
    stream.read_exact(&mut body)?;
    Ok(body)
}

fn responses_payload(head: &FixtureHttpHead, body: &[u8], token: &str) -> Result<Value> {
    if !head.is_responses() {
        return Err(Error::Input("not a Responses request"));
    }
    if !head.authorized(token) {
        return Err(Error::Input("fixture synthetic token mismatch"));
    }
    Ok(serde_json::from_slice(body)?)
}

fn write_http_status(
    stream: &mut impl Write,
    status: u16,
    reason: &str,
    head_only: bool,
) -> Result<()> {
    #[derive(Serialize)]
    struct StatusBody<'a> {
        error: StatusError<'a>,
    }
    #[derive(Serialize)]
    struct StatusError<'a> {
        message: &'a str,
        kind: &'static str,
    }
    let body = serde_json::to_vec(&StatusBody {
        error: StatusError {
            message: reason,
            kind: "synthetic_fixture_status",
        },
    })?;
    write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    if !head_only {
        stream.write_all(&body)?;
    }
    stream.flush()?;
    Ok(())
}

#[implements("FR-19430-AC-3")]
fn serve_fixture_http(
    stream: &mut (impl Read + Write),
    run_id: &str,
    number: u64,
    requests: &mut impl Write,
    http: &mut impl Write,
) -> Result<()> {
    let head = match read_http_head(stream) {
        Ok(head) => head,
        Err(error) => {
            write_jsonl(
                http,
                &FixtureHttpTrace {
                    synthetic: true,
                    run_id,
                    connection: number,
                    method: None,
                    target: None,
                    status: Some(400),
                    disposition: FixtureHttpDisposition::Malformed,
                    error: Some(error.to_string()),
                },
            )?;
            return write_http_status(stream, 400, "Bad Request", false);
        }
    };
    let mut observation = FixtureHttpTrace {
        synthetic: true,
        run_id,
        connection: number,
        method: Some(&head.method),
        target: Some(&head.target),
        status: None,
        disposition: FixtureHttpDisposition::Received,
        error: None,
    };
    // This is written before body parsing or route decisions, including catalog/upgrade probes.
    write_jsonl(http, &observation)?;
    let body = match read_http_body(stream, &head) {
        Ok(body) => body,
        Err(error) => {
            observation.status = Some(400);
            observation.disposition = FixtureHttpDisposition::Malformed;
            observation.error = Some(error.to_string());
            write_jsonl(http, &observation)?;
            return write_http_status(stream, 400, "Bad Request", head.method == "HEAD");
        }
    };
    if !head.is_responses() {
        // Unknown catalog/auxiliary traffic is recorded and refused without ending the actor.
        // No successful model catalog is invented for an unobserved stock contract.
        observation.status = Some(404);
        observation.disposition = FixtureHttpDisposition::UnsupportedRoute;
        write_jsonl(http, &observation)?;
        return write_http_status(stream, 404, "Not Found", head.method == "HEAD");
    }
    let token = format!("synthetic-relay-{run_id}");
    if !head.authorized(&token) {
        observation.status = Some(401);
        observation.disposition = FixtureHttpDisposition::Unauthorized;
        write_jsonl(http, &observation)?;
        return write_http_status(stream, 401, "Unauthorized", false);
    }
    let request = match responses_payload(&head, &body, &token) {
        Ok(request) => request,
        Err(error) => {
            observation.status = Some(400);
            observation.disposition = FixtureHttpDisposition::Malformed;
            observation.error = Some(error.to_string());
            write_jsonl(http, &observation)?;
            return write_http_status(stream, 400, "Bad Request", false);
        }
    };
    let title = fixture_title_reply(&request);
    let reply = if let Ok(Some(title)) = &title {
        title.clone()
    } else if latest_user_text(&request)
        .is_some_and(|(_, text)| text == format!("RELAY_HISTORY_LARGE:{run_id}"))
    {
        format!("RELAY_HISTORY:{run_id}:{}", "x".repeat(1_500_000))
    } else if request
        .to_string()
        .contains(&format!("RELAY_PROBE:{run_id}"))
    {
        format!("RELAY_REPLY:{run_id}")
    } else {
        format!("RELAY_READY:{run_id}")
    };
    let mut response = Vec::new();
    let prepared = title
        .and_then(|_| fixture_action(&request, run_id))
        .and_then(|action| {
            if let Some(action) = action {
                write_tool_response(&mut response, run_id, number, &request, &action)
            } else {
                write_response(&mut response, run_id, number, &reply)
            }
        });
    if let Err(error) = prepared {
        observation.status = Some(500);
        observation.disposition = FixtureHttpDisposition::ResponseError;
        observation.error = Some(error.to_string());
        write_jsonl(http, &observation)?;
        return write_http_status(stream, 500, "Internal Server Error", false);
    }
    write_jsonl(
        requests,
        &FixtureTrace {
            synthetic: true,
            run_id,
            request_number: number,
            request: &request,
            reply: &reply,
        },
    )?;
    stream.write_all(&response)?;
    stream.flush()?;
    observation.status = Some(200);
    observation.disposition = FixtureHttpDisposition::Responses;
    write_jsonl(http, &observation)
}

#[derive(Serialize)]
struct Response {
    id: String,
    object: &'static str,
    status: &'static str,
    model: &'static str,
    output: Vec<ResponseMessage>,
    usage: Usage,
}

#[derive(Clone, Serialize)]
struct ResponseMessage {
    id: String,
    #[serde(rename = "type")]
    kind: &'static str,
    role: &'static str,
    status: &'static str,
    content: Vec<ResponseText>,
}

#[derive(Clone, Serialize)]
struct ResponseText {
    #[serde(rename = "type")]
    kind: &'static str,
    text: String,
    annotations: Vec<Value>,
}

#[derive(Serialize)]
struct Usage {
    input_tokens: u64,
    output_tokens: u64,
    total_tokens: u64,
}

fn write_response(stream: &mut impl Write, run_id: &str, number: u64, reply: &str) -> Result<()> {
    let message = ResponseMessage {
        id: format!("msg_{run_id}_{number}"),
        kind: "message",
        role: "assistant",
        status: "completed",
        content: vec![ResponseText {
            kind: "output_text",
            text: reply.to_owned(),
            annotations: Vec::new(),
        }],
    };
    let response = Response {
        id: format!("resp_{run_id}_{number}"),
        object: "response",
        status: "completed",
        model: "relay-synthetic",
        output: vec![message.clone()],
        usage: Usage {
            input_tokens: 1,
            output_tokens: 1,
            total_tokens: 2,
        },
    };
    // A completed response carries the authoritative assistant item; no generated tools run.
    let events = [
        json!({"type":"response.created","response":{"id":response.id,"object":"response","status":"in_progress","output":[]}}),
        json!({"type":"response.output_item.added","output_index":0,"item":{"id":message.id,"type":"message","role":"assistant","status":"in_progress","content":[]}}),
        json!({"type":"response.content_part.added","item_id":message.id,"output_index":0,"content_index":0,"part":{"type":"output_text","text":"","annotations":[]}}),
        json!({"type":"response.output_text.delta","item_id":message.id,"output_index":0,"content_index":0,"delta":reply}),
        json!({"type":"response.output_text.done","item_id":message.id,"output_index":0,"content_index":0,"text":reply}),
        json!({"type":"response.content_part.done","item_id":message.id,"output_index":0,"content_index":0,"part":{"type":"output_text","text":reply,"annotations":[]}}),
        json!({"type":"response.output_item.done","output_index":0,"item":message}),
        json!({"type":"response.completed","response":response}),
    ];
    write_events(stream, &events)
}

fn write_events(stream: &mut impl Write, events: &[Value]) -> Result<()> {
    let mut body = Vec::new();
    for event in events {
        body.extend_from_slice(b"data: ");
        serde_json::to_writer(&mut body, event)?;
        body.extend_from_slice(b"\n\n");
    }
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(&body)?;
    stream.flush()?;
    Ok(())
}

#[implements("FR-19430-AC-4", "FR-19430-AC-5")]
fn run(path: &Path, mode: QualificationMode) -> Result<bool> {
    let metadata = fs::metadata(path)?;
    if metadata.permissions().mode() & 0o077 != 0 || metadata.len() > 64 * 1024 {
        return Err(Error::Input("config must be owner-private and bounded"));
    }
    let config = serde_json::from_slice(&fs::read(path)?)?;
    let mut lab = Lab::new(config)?;
    let result = (|| {
        let mut relay = lab.preflight()?;
        lab.provision_gateway()?;
        lab.provision_image()?;
        let (recipient, target) = lab.spawn_native(&mut relay)?;
        let origin = lab.provision_control(&mut relay)?;
        lab.qualify_native(&mut relay, &recipient, &target, &origin, mode)?;
        Ok::<(), Error>(())
    })();
    let cleanup_errors = lab.cleanup();
    let passed = result.is_ok() && cleanup_errors.is_empty();
    let native_result = match &result {
        Ok(()) => "pass",
        Err(_) => "failed_or_incomplete",
    };
    if let Err(error) = &result {
        private_write(
            &lab.config.evidence_dir.join("failure.txt"),
            error.to_string().as_bytes(),
        )?;
    }
    save_json(
        &lab.config.evidence_dir.join("summary.json"),
        &RunSummary {
            schema: 1,
            run_id: &lab.config.run_id,
            source_revision: &lab.config.source_revision,
            model: "synthetic HTTPS Responses only",
            platform: "Linux Docker/OpenShell 0.1.9",
            qualification_mode: mode.name(),
            native_result,
            herdr_control: mode.herdr_control(passed),
            macos: "not exercised",
            cleanup_errors,
        },
    )?;
    result?;
    Ok(passed)
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let run_mode = args
        .first()
        .and_then(|mode| QualificationMode::from_command(mode));
    let report_run = run_mode.is_some();
    let result = match args.as_slice() {
        [_, config] if run_mode.is_some() => run_mode
            .ok_or(Error::Input("qualification mode is missing"))
            .and_then(|mode| run(Path::new(config), mode)),
        [mode, config] if mode == "native-matrix" => native_matrix::run(Path::new(config)),
        [mode] if mode == "native-matrix-hook" => native_matrix::hook_capture().map(|()| true),
        [mode] if mode == "capture-relay-hook" => native_matrix::hook_capture().map(|()| true),
        [mode, run_id, tuple] if mode == "native-matrix-row" => run_id
            .to_str()
            .zip(tuple.to_str())
            .ok_or(Error::Input("native matrix row arguments are not UTF-8"))
            .and_then(|(run_id, tuple)| native_matrix::row(run_id, tuple).map(|()| true)),
        [mode, run_id] if mode == "fixture" => run_id
            .to_str()
            .ok_or(Error::Input("fixture run ID is not UTF-8"))
            .and_then(|run_id| fixture(run_id).map(|()| true)),
        [mode, run_id, thread_id] if mode == "verify-warmup-history" => run_id
            .to_str()
            .zip(thread_id.to_str())
            .ok_or(Error::Input("warmup readback arguments are not UTF-8"))
            .and_then(|(run_id, thread_id)| {
                verify_fixture_warmup_history(run_id, thread_id).map(|()| true)
            }),
        [mode, binding, stage] if mode == "capture-native-artifacts" => binding
            .to_str()
            .zip(stage.to_str())
            .ok_or(Error::Input("native capture arguments are not UTF8"))
            .and_then(|(binding, stage)| {
                collect_owned_native_artifacts(binding, stage).map(|()| true)
            }),
        [mode, run_id] if mode == "control" => run_id
            .to_str()
            .ok_or(Error::Input("control run ID is not UTF-8"))
            .and_then(|run_id| control(run_id).map(|()| true)),
        [mode, run_id] if mode == "control-diagnostics" => run_id
            .to_str()
            .ok_or(Error::Input("control diagnostics ID is not UTF-8"))
            .and_then(|run_id| {
                retain_actor_diagnostics(run_id, &[PathBuf::from("/sandbox/.aidlc/codex")])
                    .map(|()| true)
            }),
        [mode, run_id, prompt] if mode == "control-prompt" => run_id
            .to_str()
            .zip(prompt.to_str())
            .ok_or(Error::Input("control prompt is not UTF-8"))
            .and_then(|(run_id, prompt)| control_prompt(run_id, prompt).map(|()| true)),
        [mode, run_id] if mode == "control-ready" => run_id
            .to_str()
            .ok_or(Error::Input("source readiness ID is not UTF-8"))
            .and_then(|run_id| wait_control_ready(run_id, Instant::now() + WAIT).map(|()| true)),
        [mode] if mode == "capture-session-start" => {
            native_matrix::session_start_capture().map(|()| true)
        }
        _ => Err(Error::Input(
            "usage: relay-managed-qualification run|run-acceptance CONFIG.json | fixture RUN_ID",
        )),
    };
    match result {
        Ok(true) if report_run => {
            println!(
                "native qualification passed; inspect summary.json for unqualified boundaries"
            );
            ExitCode::SUCCESS
        }
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, reason = "bounded fixture contract assertions")]

    use std::io::Cursor;

    use ix_trace_rs::trace;

    use super::*;

    fn watcher_observation() -> NativeDeliveryDiagnostic {
        use relay_core::native_operation::{
            NativeDiagnosticOutput, NativeFailureCategory, NativeFailureDiagnostic,
        };
        NativeDeliveryDiagnostic {
            operation: "recipient/1/7".into(),
            attempt_id: 7,
            diagnostic: NativeFailureDiagnostic {
                category: NativeFailureCategory::IncompleteOutput,
                status: Some(0),
                timeout_secs: None,
                detail: NativeDiagnosticOutput {
                    bytes: 4,
                    text: "safe reason".into(),
                    truncated: false,
                },
                stdout: None,
                stderr: None,
            },
        }
    }

    fn watcher_binding() -> WatcherDiagnosticBinding {
        WatcherDiagnosticBinding {
            operation: "recipient/1/7".into(),
            attempt_id: 7,
            original_id: "original/1".into(),
            recipient: native_capture_binding().recipient,
        }
    }

    #[test]
    #[trace("FR-19430-AC-2", "FR-19430-AC-4")]
    fn watcher_capture_keeps_only_exact_operation_and_redacts_sensitive_records() {
        let root = tempfile::tempdir().unwrap();
        let canonical = root.path().canonicalize().unwrap();
        let path = canonical.join("watcher-first.stderr");
        let safe = watcher_observation();
        let mut other = safe.clone();
        other.operation = "different/1/7".into();
        let mut other_attempt = safe.clone();
        other_attempt.operation = "recipient/1/8".into();
        other_attempt.attempt_id = 8;
        let mut sensitive = safe.clone();
        sensitive.diagnostic.detail.text = "AUTH_TOKEN=opaque-value".into();
        private_write(
            &path,
            format!(
                "unrelated log\n{}\n{}\n{}\n{}\n",
                other.to_log_line().unwrap(),
                other_attempt.to_log_line().unwrap(),
                safe.to_log_line().unwrap(),
                sensitive.to_log_line().unwrap()
            )
            .as_bytes(),
        )
        .unwrap();
        let ignored = canonical.join("not-started-by-runner.stderr");
        private_write(&ignored, b"never read this unrelated file").unwrap();
        let captured =
            capture_watcher_diagnostics("q-test", &[path], vec![watcher_binding()]).unwrap();
        assert_eq!(captured.status, NativeCaptureStatus::Captured);
        assert!(captured.diagnostics_only);
        assert_eq!(captured.records, [safe]);
        assert_eq!(captured.withheld_records, 1);
        assert_eq!(captured.bindings[0].original_id, "original/1");
        assert!(
            !serde_json::to_string(&captured)
                .unwrap()
                .contains("opaque-value")
        );
    }

    #[test]
    #[trace("FR-19430-AC-4")]
    fn watcher_capture_refuses_links_modes_partial_records_and_bounds() {
        let root = tempfile::tempdir().unwrap();
        let canonical = root.path().canonicalize().unwrap();
        let path = canonical.join("watcher-first.stderr");
        let safe = watcher_observation().to_log_line().unwrap();
        for bytes in [
            safe.as_bytes().to_vec(),
            vec![b'x'; NATIVE_DIAGNOSTIC_RECORD_BYTES + 1],
            vec![b'x'; MAX_NATIVE_OUTPUT_BYTES + 1],
            b"native delivery diagnostic {invalid}\n".to_vec(),
            format!("{}\n", vec![safe.clone(); 129].join("\n")).into_bytes(),
        ] {
            private_write(&path, &bytes).unwrap();
            assert!(
                capture_watcher_diagnostics(
                    "q-test",
                    std::slice::from_ref(&path),
                    vec![watcher_binding()]
                )
                .is_err()
            );
            fs::remove_file(&path).unwrap();
        }
        private_write(&path, format!("{safe}\n").as_bytes()).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(
            capture_watcher_diagnostics(
                "q-test",
                std::slice::from_ref(&path),
                vec![watcher_binding()]
            )
            .is_err()
        );
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let linked = canonical.join("linked.stderr");
        std::os::unix::fs::symlink(&path, &linked).unwrap();
        assert!(capture_watcher_diagnostics("q-test", &[linked], vec![watcher_binding()]).is_err());
        assert!(
            capture_watcher_diagnostics("q-test", &[canonical.clone()], vec![watcher_binding()])
                .is_err()
        );
        let absent =
            capture_watcher_diagnostics("q-test", &[canonical.join("absent")], Vec::new()).unwrap();
        assert_eq!(
            absent.status,
            NativeCaptureStatus::Absent,
            "missing exact binding cannot read a file"
        );
    }

    #[test]
    #[trace("FR-19430-AC-2", "FR-19430-AC-4")]
    fn watcher_capture_binding_requires_the_saved_original_and_recipient() {
        use relay_core::native_operation::NativeOriginal;
        let mut recipient = native_capture_binding().recipient;
        recipient.thread_id = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into();
        let machine = recipient.validate().unwrap().server().parse().unwrap();
        let session = recipient.thread_id.parse().unwrap();
        let message = Message {
            from: "source:work:origin".parse().unwrap(),
            to: Target::Agent("target".parse().unwrap()),
            text: "probe".into(),
            sent_at_ms: 1,
            forwarded: false,
            assignment: None,
        };
        let mut operation = NativeOperation {
            schema: 1,
            lead: AgentName::for_session(&machine, &session),
            batch: 1,
            attempt_id: 7,
            recipient: recipient.clone(),
            originals: vec![NativeOriginal {
                row: vec![1],
                message: message.clone(),
                original_id: "original/1".into(),
                receipt_attempt: "claim/1".into(),
                sender_queue: None,
            }],
            prepared_at_ms: 1,
            managed: None,
            outcome: NativeOutcome::Ambiguous,
            recipient_unavailable: None,
            receipts_committed: false,
            settled: false,
        };
        let binding =
            watcher_diagnostic_bindings(std::slice::from_ref(&operation), &recipient, &message)
                .unwrap();
        assert_eq!(binding[0].operation, operation.key());
        assert_eq!(binding[0].original_id, "original/1");
        assert!(
            watcher_diagnostic_bindings(
                &[operation.clone(), operation.clone()],
                &recipient,
                &message
            )
            .is_err()
        );
        operation.originals[0].message.text = "other original".into();
        assert!(
            watcher_diagnostic_bindings(std::slice::from_ref(&operation), &recipient, &message)
                .unwrap()
                .is_empty()
        );
        operation.originals[0].message = message.clone();
        operation.recipient.thread_id = "different".into();
        assert!(
            watcher_diagnostic_bindings(&[operation], &recipient, &message)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    #[trace("FR-19430-AC-4")]
    fn watcher_capture_cleanup_reaps_then_captures_before_disposal_even_on_capture_failure() {
        let mut events = Vec::new();
        let errors = cleanup_with_diagnostics(
            &mut events,
            |events| {
                events.push("reaped");
                Ok(())
            },
            |events, stopped| {
                assert!(stopped);
                events.push("captured");
                Err(Error::Input("capture refused"))
            },
            |events| {
                events.push("disposed");
                Vec::new()
            },
        );
        assert_eq!(events, ["reaped", "captured", "disposed"]);
        assert_eq!(errors.len(), 1);
        events.clear();
        let errors = cleanup_with_diagnostics(
            &mut events,
            |events| {
                events.push("reap failed");
                Err(Error::Input("still running"))
            },
            |events, stopped| {
                assert!(!stopped);
                events.push("capture refused without reading");
                Err(Error::Input("not reaped"))
            },
            |events| {
                events.push("disposed");
                Vec::new()
            },
        );
        assert_eq!(
            events,
            ["reap failed", "capture refused without reading", "disposed"]
        );
        assert_eq!(errors.len(), 2);
    }

    #[test]
    #[trace("FR-19430-AC-3", "FR-19430-AC-4")]
    fn fixture_history_home_is_private_writable_and_keeps_hook_config() {
        let root = tempfile::tempdir().expect("fresh fixture root");
        let home = root.path().join("codex");
        configure_fixture_history(&home).expect("configure the fresh fixture");
        let temporary = home.join("tmp");
        let metadata = fs::symlink_metadata(&temporary).expect("fixture temporary directory");
        assert!(metadata.is_dir() && !metadata.file_type().is_symlink());
        assert_eq!(metadata.permissions().mode() & 0o777, 0o700);
        assert_eq!(metadata.uid(), nix::unistd::geteuid().as_raw());
        assert_eq!(metadata.gid(), nix::unistd::getegid().as_raw());
        private_write(&temporary.join("write-check"), b"private temp")
            .expect("temporary directory writable");
        assert_eq!(
            fs::read(temporary.join("write-check")).unwrap(),
            b"private temp"
        );
        let sqlite_home = home.join("history-state");
        assert_eq!(
            fs::symlink_metadata(&sqlite_home)
                .expect("fixture history directory")
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        let state = sqlite_home.join("write-check");
        private_write(&state, b"fixture-owned history").expect("history must be writable");
        assert_eq!(
            fs::read(state).expect("read history"),
            b"fixture-owned history"
        );
        let config = fs::read_to_string(home.join("config.toml")).expect("fixture config");
        let setting = format!(
            "sqlite_home = {}\n",
            serde_json::to_string(&sqlite_home).expect("SQLite path")
        );
        assert!(config.starts_with(&setting));
        assert!(config.contains("[features]\nhooks = true\n"));
        assert!(config.contains("model_provider = \"relay_fixture\"\n"));
        assert!(config.contains("requires_openai_auth = false\n"));
        assert_eq!(
            fs::metadata(home.join("config.toml"))
                .expect("private fixture config")
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }

    #[test]
    #[trace("FR-19430-AC-3", "FR-19430-AC-4")]
    fn fixture_history_home_refuses_reuse_and_linked_state() {
        let root = tempfile::tempdir().expect("fresh fixture root");
        let home = root.path().join("codex");
        configure_fixture_history(&home).expect("configure the fresh fixture");
        let config = fs::read(home.join("config.toml")).expect("original config");
        assert!(matches!(
            configure_fixture_history(&home),
            Err(Error::Io(error)) if error.kind() == std::io::ErrorKind::AlreadyExists
        ));
        assert_eq!(
            fs::read(home.join("config.toml")).expect("retained config"),
            config
        );
        let linked_home = root.path().join("linked-codex");
        fs::create_dir(&linked_home).expect("new actor home");
        let external = root.path().join("external-state");
        fs::create_dir(&external).expect("other state");
        std::os::unix::fs::symlink(&external, linked_home.join("history-state"))
            .expect("linked fixture path");
        assert!(configure_fixture_history(&linked_home).is_err());
        assert!(!linked_home.join("config.toml").exists());
        assert_eq!(
            fs::read_dir(external)
                .expect("other state unchanged")
                .count(),
            0
        );
    }

    #[test]
    #[trace("FR-19430-AC-3")]
    fn fixture_history_home_refuses_temp_reuse_links_and_linked_ancestors() {
        let root = tempfile::tempdir().unwrap();
        let external = root.path().join("external");
        fs::create_dir(&external).unwrap();
        let home = root.path().join("codex");
        fs::create_dir(&home).unwrap();
        std::os::unix::fs::symlink(&external, home.join("tmp")).unwrap();
        assert!(configure_fixture_history(&home).is_err());
        assert_eq!(fs::read_dir(&external).unwrap().count(), 0);
        assert!(!home.join("config.toml").exists());
        fs::remove_file(home.join("tmp")).unwrap();
        fs::create_dir(home.join("tmp")).unwrap();
        assert!(configure_fixture_history(&home).is_err());
        assert!(!home.join("history-state").exists());
        let linked = root.path().join("linked");
        std::os::unix::fs::symlink(&external, &linked).unwrap();
        assert!(configure_fixture_history(&linked.join("codex")).is_err());
        assert_eq!(fs::read_dir(external).unwrap().count(), 0);
    }

    #[test]
    #[trace("FR-19430-AC-3")]
    fn fixture_environment_reaches_a_real_child_without_host_temp_inheritance() {
        let declaration = fixture_launch("fixture-test");
        let environment = declaration.environment().unwrap();
        let sidecar = serde_json::to_vec(&environment).unwrap();
        let approved = declaration.approved_exec_env(&sidecar).unwrap();
        let output = Command::new("/usr/bin/printenv")
            .args(["TMPDIR", "SQLITE_TMPDIR"])
            .env_clear()
            .env("TMPDIR", "/host-temp-must-not-survive")
            .env("SQLITE_TMPDIR", "/host-sqlite-temp-must-not-survive")
            .envs(approved.iter().map(|value| (&value.name, &value.value)))
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            format!("{0}\n{0}\n", OpenShellFixtureLaunch::TEMP_DIR)
        );
    }

    #[test]
    #[trace("FR-19430-AC-2", "FR-19430-AC-4")]
    fn fixture_history_readback_requires_exact_thread_and_completed_only_turn() {
        let thread = json!({"thread":{"id":"fresh-thread"}});
        let page = json!({"data":[{"id":"warmup-turn","rootTurnId":"warmup-turn",
            "status":"completed","error":null,"completedAt":1}],"nextCursor":null});
        assert_eq!(
            fixture_warmup_history("fresh-run", "fresh-thread", &thread, &page)
                .expect("the exact fresh warmup was read"),
            FixtureWarmupHistory {
                run_id: "fresh-run".into(),
                thread_id: "fresh-thread".into(),
                turn_id: "warmup-turn".into(),
            }
        );
        assert!(fixture_warmup_history("fresh-run", "other-thread", &thread, &page).is_err());
        for bad in [
            json!({"data":[],"nextCursor":null}),
            json!({"data":[page["data"][0].clone(),page["data"][0].clone()],"nextCursor":null}),
            json!({"data":page["data"],"nextCursor":"older-history"}),
            json!({"data":page["data"]}),
            json!({"data":null,"nextCursor":null}),
        ] {
            assert!(
                fixture_warmup_history("fresh-run", "fresh-thread", &thread, &bad).is_err(),
                "unreadable, unexpected or incomplete history must stop before enqueue: {bad}"
            );
        }
        for (field, value) in [
            ("id", json!("")),
            ("rootTurnId", json!("other-turn")),
            ("status", json!("inProgress")),
            ("error", json!({"message":"failed warmup"})),
            ("completedAt", Value::Null),
        ] {
            let mut bad = page.clone();
            bad["data"][0][field] = value;
            assert!(
                fixture_warmup_history("fresh-run", "fresh-thread", &thread, &bad).is_err(),
                "a completed warmup needs trustworthy {field}"
            );
        }
    }

    #[test]
    #[trace("FR-19430-AC-4", "FR-19430-AC-5")]
    fn acceptance_command_selects_two_cases_and_marks_herdr_unrun() {
        let mode = QualificationMode::from_command(OsStr::new("run-acceptance"))
            .expect("acceptance command selects a mode");
        assert_eq!(mode, QualificationMode::Acceptance);
        let summary = serde_json::to_value(RunSummary {
            schema: 1,
            run_id: "test-run",
            source_revision: "test-source",
            model: "synthetic HTTPS Responses only",
            platform: "Linux Docker/OpenShell 0.1.9",
            qualification_mode: mode.name(),
            native_result: "pass",
            herdr_control: mode.herdr_control(true),
            macos: "not exercised",
            cleanup_errors: Vec::new(),
        })
        .expect("summary serializes");
        assert_eq!(
            summary["qualification_mode"],
            "send_reply_and_stopped_sandbox"
        );
        assert_eq!(
            summary["herdr_control"],
            "not run; outside send/reply and stopped-sandbox acceptance"
        );
        assert_eq!(mode.herdr_control(false), mode.herdr_control(true));
        let extended = QualificationMode::from_command(OsStr::new("run"))
            .expect("existing run command remains available");
        assert_eq!(extended, QualificationMode::Extended);
        assert_eq!(
            extended.herdr_control(true),
            "observed ordinary CLI send and native hook consumption"
        );
        assert_ne!(extended.herdr_control(false), extended.herdr_control(true));
        assert_eq!(
            QualificationMode::from_command(OsStr::new("run-unknown")),
            None
        );
    }

    fn read_http(stream: &mut impl Read, token: &str) -> Result<Value> {
        let head = read_http_head(stream)?;
        let body = read_http_body(stream, &head)?;
        responses_payload(&head, &body, token)
    }

    fn request_bytes(route: &str, authorization: &str, body: &Value) -> Vec<u8> {
        let body = serde_json::to_vec(body).expect("fixture request JSON");
        let mut bytes = format!(
            "POST {route} HTTP/1.1\r\nAuthorization: {authorization}\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        bytes.extend(body);
        bytes
    }

    struct HttpConnection {
        input: Cursor<Vec<u8>>,
        output: Vec<u8>,
    }

    impl Read for HttpConnection {
        fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
            self.input.read(bytes)
        }
    }

    impl Write for HttpConnection {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.output.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn http_exchange(
        input: Vec<u8>,
        number: u64,
        requests: &mut Vec<u8>,
        http: &mut Vec<u8>,
    ) -> Vec<u8> {
        let mut connection = HttpConnection {
            input: Cursor::new(input),
            output: Vec::new(),
        };
        serve_fixture_http(&mut connection, "q1", number, requests, http)
            .expect("bounded fixture exchange");
        connection.output
    }

    fn title_request() -> Value {
        json!({"input":[{"role":"user","content":"RELAY_SEND:relay-q1:qualification:recipient"}],
            "tools":[],"text":{"format":{"name":"codex_output_schema","type":"json_schema","strict":true,
                "schema":{"additionalProperties":false,"properties":{"title":{"maxLength":36,"minLength":1,"type":"string"}},
                    "required":["title"],"type":"object"}}}})
    }

    fn snapshot_reply() -> Value {
        json!({"id":"cli:api:snapshot","result":{"type":"session_snapshot","snapshot":{
            "version":"0.9.1","protocol":22,"agents":[],"workspaces":[],"tabs":[],"panes":[],"layouts":[],
            "focused_pane_id":null,"focused_tab_id":null,"focused_workspace_id":null}}})
    }

    fn native_capture_binding() -> NativeCaptureBinding {
        NativeCaptureBinding {
            run_id: "q1".into(),
            workload_id: "1".repeat(64),
            recipient: OpenShellRecipient {
                gateway: "factory-relay-q1".into(),
                workspace: "default".into(),
                sandbox_name: "relay-q1".into(),
                sandbox_id: "immutable".into(),
                thread_id: "original".into(),
                lane: "relay-q1:qualification:recipient".into(),
            },
        }
    }

    fn native_capture_home() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let root = tempfile::tempdir().expect("private capture fixture");
        let canonical = root.path().canonicalize().expect("unlinked private root");
        let home = canonical.join("home");
        fs::create_dir_all(home.join("sessions/day")).expect("native transcript root");
        fs::create_dir(home.join("log")).expect("native log root");
        (root, home, canonical.join("export"))
    }

    fn native_capture_transcript(thread: &str) -> Vec<u8> {
        format!(
            "{}\n{}\n",
            json!({"type":"session_meta","ordinal":0,"payload":{"id":thread,"session_id":thread}}),
            json!({"type":"event_msg","ordinal":1,"payload":{"type":"task_started"}})
        )
        .into_bytes()
    }

    #[test]
    #[trace("FR-19430-AC-2", "FR-19430-AC-4")]
    fn native_capture_keeps_bound_preflight_stderr_and_rpc_with_redaction() {
        let (_root, home, output) = native_capture_home();
        private_write(
            &home.join("sessions/day/warmup.jsonl"),
            &native_capture_transcript("original"),
        )
        .expect("observed warmup thread");
        private_write(
            &home.join("log/warmup-history-native.stderr"),
            b"child startup refused\nTOKEN=DO_NOT_EXPORT\n",
        )
        .expect("private child stderr");
        private_write(
            &home.join("log/warmup-history-rpc.jsonl"),
            b"{\"direction\":\"request\",\"value\":{\"id\":1,\"method\":\"initialize\"}}\n{\"env\":{\"NAME\":\"DO_NOT_EXPORT\"}}\n",
        )
        .expect("private RPC trace");
        let binding = native_capture_binding();
        let manifest =
            capture_native_artifacts(&home, &output, binding.clone(), NATIVE_CAPTURE_LIMITS)
                .expect("bounded redacted preflight capture");
        assert!(manifest.diagnostics_only && manifest.capture_complete);
        assert_eq!(manifest.binding, binding);
        for name in ["warmup-history-native.stderr", "warmup-history-rpc.jsonl"] {
            let record = manifest
                .artifacts
                .iter()
                .find(|record| record.source == home.join("log").join(name))
                .expect("allowlisted preflight artifact");
            assert_eq!(record.status, NativeCaptureStatus::Captured);
            assert!(record.redacted);
            assert_eq!(record.withheld_records, 1);
            let bytes = fs::read_to_string(
                output.join(record.artifact.as_ref().expect("retained safe artifact")),
            )
            .expect("retained diagnostic text");
            assert!(!bytes.contains("DO_NOT_EXPORT"));
            assert!(bytes.contains("diagnostic_record_withheld"));
            assert!(bytes.contains(if name.ends_with("stderr") {
                "child startup refused"
            } else {
                "initialize"
            }));
        }
    }

    #[test]
    #[trace("FR-19430-AC-2", "FR-19430-AC-4")]
    fn native_capture_selects_original_metadata_and_exact_log_allowlist_only() {
        let (_root, home, output) = native_capture_home();
        private_write(
            &home.join("sessions/day/original.jsonl"),
            &native_capture_transcript("original"),
        )
        .expect("original history");
        private_write(
            &home.join("sessions/day/other.jsonl"),
            &native_capture_transcript("unrelated"),
        )
        .expect("unrelated history");
        for name in ["auth.json", "config.toml", "logs_2.sqlite", "run-token"] {
            private_write(&home.join(name), b"must never be exported")
                .expect("excluded home artifact");
        }
        private_write(
            &home.join("log/codex-login.log"),
            b"login material must not be exported",
        )
        .expect("excluded login log");
        private_write(&home.join("log/codex-logs.log"), b"native diagnostic\n")
            .expect("allowlisted log");
        let binding = native_capture_binding();
        let manifest =
            capture_native_artifacts(&home, &output, binding.clone(), NATIVE_CAPTURE_LIMITS)
                .expect("bounded capture");
        assert!(manifest.diagnostics_only && manifest.capture_complete);
        assert_eq!(manifest.binding, binding);
        assert_eq!(
            manifest
                .artifacts
                .iter()
                .filter(|item| item.bound_thread)
                .count(),
            1
        );
        assert!(
            manifest
                .artifacts
                .iter()
                .any(|item| item.status == NativeCaptureStatus::Excluded
                    && item.source.ends_with("other.jsonl")
                    && item.artifact.is_none())
        );
        for name in [
            "auth.json",
            "config.toml",
            "logs_2.sqlite",
            "run-token",
            "codex-login.log",
        ] {
            assert!(
                !manifest
                    .artifacts
                    .iter()
                    .any(|item| item.source.ends_with(name))
            );
        }
        assert_eq!(fs::read_dir(output).expect("export directory").count(), 3);
    }

    #[test]
    #[trace("FR-19430-AC-4")]
    fn native_capture_keeps_malformed_and_partial_observations_without_claiming_credit() {
        let mut malformed = native_capture_transcript("original");
        malformed.extend_from_slice(b"{broken}\n");
        assert_eq!(
            classify_native_transcript(&malformed, "original", false).0,
            NativeCaptureStatus::Malformed
        );
        assert!(classify_native_transcript(&malformed, "original", false).1);
        assert_eq!(
            classify_native_transcript(b"{unfinished", "original", false).0,
            NativeCaptureStatus::Incomplete
        );
        assert!(!classify_native_transcript(b"{unfinished", "original", false).1);
        let mut partial = native_capture_transcript("original");
        partial.extend_from_slice(b"{unfinished");
        assert_eq!(
            classify_native_transcript(&partial, "original", false).0,
            NativeCaptureStatus::Incomplete
        );
        assert_eq!(
            classify_native_transcript(&native_capture_transcript("other"), "original", false).0,
            NativeCaptureStatus::Excluded
        );
    }

    #[test]
    #[trace("FR-19430-AC-2", "FR-19430-AC-4")]
    fn native_capture_refuses_duplicate_original_identity_before_export() {
        let (_root, home, output) = native_capture_home();
        for name in ["one.jsonl", "two.jsonl"] {
            private_write(
                &home.join("sessions/day").join(name),
                &native_capture_transcript("original"),
            )
            .expect("duplicate metadata fixture");
        }
        let manifest = capture_native_artifacts(
            &home,
            &output,
            native_capture_binding(),
            NATIVE_CAPTURE_LIMITS,
        )
        .expect("refusal manifest");
        assert!(!manifest.capture_complete);
        assert_eq!(
            manifest
                .artifacts
                .iter()
                .filter(|item| item.status == NativeCaptureStatus::Refused)
                .count(),
            2
        );
        assert!(
            manifest
                .artifacts
                .iter()
                .all(|item| item.artifact.is_none())
        );
        assert_eq!(fs::read_dir(output).expect("manifest only").count(), 1);
    }

    #[test]
    #[trace("FR-19430-AC-2", "FR-19430-AC-4")]
    fn native_capture_does_not_follow_links_into_other_homes_or_logs() {
        let (root, home, output) = native_capture_home();
        let outside = root
            .path()
            .canonicalize()
            .expect("private root")
            .join("outside");
        fs::create_dir(&outside).expect("outside test directory");
        private_write(
            &outside.join("private.jsonl"),
            &native_capture_transcript("original"),
        )
        .expect("outside artifact");
        std::os::unix::fs::symlink(
            outside.join("private.jsonl"),
            home.join("sessions/day/link.jsonl"),
        )
        .expect("linked transcript");
        fs::remove_dir(home.join("log")).expect("replace log root");
        std::os::unix::fs::symlink(&outside, home.join("log")).expect("linked log root");
        let manifest = capture_native_artifacts(
            &home,
            &output,
            native_capture_binding(),
            NATIVE_CAPTURE_LIMITS,
        )
        .expect("explicit refusal");
        assert!(!manifest.capture_complete);
        assert!(
            manifest
                .artifacts
                .iter()
                .any(|item| item.status == NativeCaptureStatus::Refused)
        );
        assert!(
            manifest
                .artifacts
                .iter()
                .all(|item| item.artifact.is_none())
        );
        let linked_home = root
            .path()
            .canonicalize()
            .expect("root")
            .join("linked-home");
        std::os::unix::fs::symlink(&home, &linked_home).expect("linked home");
        let second = capture_native_artifacts(
            &linked_home,
            &output.with_file_name("second-export"),
            native_capture_binding(),
            NATIVE_CAPTURE_LIMITS,
        )
        .expect("home refusal manifest");
        assert_eq!(second.artifacts[0].status, NativeCaptureStatus::Refused);
    }

    #[test]
    #[trace("FR-19430-AC-4")]
    fn native_capture_bounds_and_redacts_before_artifacts_leave_the_actor() {
        let (_root, home, output) = native_capture_home();
        let mut bytes = native_capture_transcript("original");
        bytes.extend(std::iter::repeat_n(b'x', 2048));
        private_write(&home.join("sessions/day/original.jsonl"), &bytes).expect("bounded original");
        private_write(
            &home.join("log/codex-logs.log"),
            "synthetic-relay-q1 ".repeat(128).as_bytes(),
        )
        .expect("redaction fixture bytes");
        let limits = NativeCaptureLimits {
            file_bytes: 256,
            total_bytes: 512,
            entries: 256,
            depth: 8,
        };
        let manifest = capture_native_artifacts(&home, &output, native_capture_binding(), limits)
            .expect("bounded partial capture");
        assert!(!manifest.capture_complete);
        assert!(
            manifest
                .artifacts
                .iter()
                .any(|item| item.status == NativeCaptureStatus::Incomplete)
        );
        assert!(manifest.artifacts.iter().any(|item| item.redacted));
        assert!(
            manifest
                .artifacts
                .iter()
                .map(|item| item.retained_bytes)
                .sum::<u64>()
                <= limits.total_bytes
        );
        for item in &manifest.artifacts {
            assert!(item.retained_bytes <= limits.file_bytes);
            if let Some(artifact) = &item.artifact {
                let bytes = fs::read(output.join(artifact)).expect("retained artifact");
                assert!(
                    !String::from_utf8(bytes)
                        .expect("redacted UTF8")
                        .contains("synthetic-relay-q1")
                );
            }
        }
    }

    #[test]
    #[trace("FR-19430-AC-4")]
    fn native_capture_withholds_every_partial_token_prefix_crossing_the_read_bound() {
        let safe = "safe diagnostic\n";
        for crossing in 0.."synthetic-relay-q1-hidden".len() {
            let (_root, home, output) = native_capture_home();
            let body = format!("{safe}boundary synthetic-relay-q1-hidden\n");
            private_write(&home.join("log/codex-logs.log"), body.as_bytes())
                .expect("crossing-bound fixture");
            let limit = u64::try_from(safe.len() + "boundary ".len() + crossing)
                .expect("bounded read limit");
            let manifest = capture_native_artifacts(
                &home,
                &output,
                native_capture_binding(),
                NativeCaptureLimits {
                    file_bytes: limit,
                    ..NATIVE_CAPTURE_LIMITS
                },
            )
            .expect("partial record withheld");
            assert!(
                manifest
                    .artifacts
                    .iter()
                    .any(|item| item.withheld_records > 0)
            );
            for entry in fs::read_dir(&output).expect("bounded export") {
                let text =
                    fs::read_to_string(entry.expect("export entry").path()).expect("redacted text");
                assert!(!text.contains("synthetic-"));
                assert!(!text.contains("boundary s"));
                assert!(!text.contains("hidden"));
            }
        }
    }

    #[test]
    #[trace("FR-19430-AC-4")]
    fn native_capture_withholds_auth_credentials_and_environment_records_without_known_token_values()
     {
        let (_root, home, output) = native_capture_home();
        let mut transcript = native_capture_transcript("original");
        transcript.extend_from_slice(
            b"{\"type\":\"response_item\",\"payload\":{\"api_key\":\"OPAQUE_A\"}}\n",
        );
        transcript.extend_from_slice(b"{\"type\":\"response_item\",\"payload\":{\"text\":\"Authorization: Bearer OPAQUE_B\"}}\n");
        transcript.extend_from_slice(
            b"{\"type\":\"response_item\",\"payload\":{\"environment\":{\"NAME\":\"OPAQUE_C\"}}}\n",
        );
        private_write(&home.join("sessions/day/original.jsonl"), &transcript)
            .expect("credential-bearing records");
        private_write(&home.join("log/codex-logs.log"), b"safe native error\nauth: OPAQUE_D\nACCESS_KEY=OPAQUE_E OTHER=value\nCookie: OPAQUE_F\n{\"env\":{\"NAME\":\"OPAQUE_G\"}}\n").expect("auth and environment dump fixture");
        let manifest = capture_native_artifacts(
            &home,
            &output,
            native_capture_binding(),
            NATIVE_CAPTURE_LIMITS,
        )
        .expect("record withholding");
        assert!(
            manifest
                .artifacts
                .iter()
                .map(|item| item.withheld_records)
                .sum::<u64>()
                >= 7
        );
        for entry in fs::read_dir(&output).expect("redacted exports") {
            let text =
                fs::read_to_string(entry.expect("export entry").path()).expect("redacted text");
            assert!(!text.contains("OPAQUE_"));
            assert!(!text.contains("ACCESS_KEY="));
            assert!(!text.contains("Bearer"));
        }
        let retained = manifest
            .artifacts
            .iter()
            .filter_map(|item| item.artifact.as_ref())
            .map(|name| fs::read_to_string(output.join(name)).expect("retained diagnostic text"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(retained.contains("safe native error"));
        assert!(retained.contains("diagnostic_record_withheld"));
    }

    #[test]
    #[trace("FR-19430-AC-4")]
    fn native_capture_records_absence_as_diagnostics_only_not_completion() {
        let (_root, home, output) = native_capture_home();
        let manifest = capture_native_artifacts(
            &home,
            &output,
            native_capture_binding(),
            NATIVE_CAPTURE_LIMITS,
        )
        .expect("absence manifest");
        assert!(manifest.diagnostics_only && !manifest.capture_complete);
        assert!(
            manifest
                .artifacts
                .iter()
                .all(|item| item.status == NativeCaptureStatus::Absent)
        );
        assert!(
            manifest
                .artifacts
                .iter()
                .all(|item| item.artifact.is_none())
        );
    }

    fn native_prompt_records() -> Vec<Value> {
        vec![
            json!({"ordinal":0,"type":"session_meta","payload":{"id":"source","session_id":"source"}}),
            json!({"ordinal":1,"type":"event_msg","timestamp":"2027-01-01T01:31:11.834Z","payload":{
                "type":"task_started","turn_id":"new","root_turn_id":"new",
                "turn_attribution":{"turn_id":"new","root_turn_id":"new","turn_trigger":"user"}}}),
            json!({"ordinal":8,"type":"event_msg","payload":{"type":"item_completed","thread_id":"source","turn_id":"new",
                "item":{"type":"UserMessage","id":"user-item","client_id":"native-client","content":[{"type":"text","text":"probe","text_elements":[]}]}}}),
            json!({"ordinal":13,"type":"event_msg","timestamp":"2027-01-01T01:31:11.976Z","payload":{
                "type":"task_complete","turn_id":"new","root_turn_id":"new","last_agent_message":"not the completion oracle"}}),
        ]
    }

    #[test]
    #[trace("FR-19430-AC-7")]
    fn stop_cannot_supply_missing_stale_or_different_startup_qualification() {
        assert!(!startup_qualified("source", "w1:p1", &[]));
        let machine: relay_core::MachineName = "private".parse().expect("private machine");
        let session: relay_core::SessionId = "source".parse().expect("native session");
        let pane: relay_core::PaneId = "w1:p1".parse().expect("actual pane shape");
        let registration = Registration {
            name: AgentName::for_session(&machine, &session),
            machine,
            kind: "codex".into(),
            session_id: Some(session.clone()),
            cwd: None,
            codex_home: None,
            herdr_pane: Some(pane.clone()),
            place: Some(relay_core::Place {
                workspace: "fixture".into(),
                tab: "origin".into(),
                herdr_ids: Some(relay_core::HerdrPlaceIds {
                    workspace: "w1".parse().expect("workspace"),
                    tab: "w1:t1".parse().expect("tab"),
                    pane: pane.clone(),
                    session_id: session.clone(),
                    verified_at_ms: 2,
                }),
            }),
            last_seen_ms: 2,
        };
        let mut qualified = QualifiedSession {
            session_id: session,
            pane,
            transcript_path: "/sandbox/source.jsonl".into(),
            registration,
            started_ms: 1,
            completed_ms: 3,
        };
        assert!(startup_qualified(
            "source",
            "w1:p1",
            std::slice::from_ref(&qualified)
        ));
        assert!(!startup_qualified(
            "other-session",
            "w1:p1",
            std::slice::from_ref(&qualified)
        ));
        assert!(!startup_qualified(
            "source",
            "w2:p2",
            std::slice::from_ref(&qualified)
        ));
        qualified.registration.last_seen_ms = 0;
        assert!(!startup_qualified("source", "w1:p1", &[qualified]));
    }

    #[test]
    #[trace("FR-19430-AC-7")]
    fn startup_producers_run_in_order_on_identical_actual_payload_bytes() {
        let input = br#"{"hook_event_name":"SessionStart","session_id":"native"}"#;
        let mut calls = Vec::new();
        ordered_session_hooks(input, |stage, bytes| {
            calls.push((stage, bytes.to_vec()));
            Ok(())
        })
        .expect("ordered real invocation port");
        assert_eq!(
            calls,
            vec![
                (SessionHook::Herdr, input.to_vec()),
                (SessionHook::Relay, input.to_vec())
            ]
        );
    }

    #[test]
    #[trace("FR-19430-AC-7")]
    fn failed_startup_producer_cannot_be_replaced_by_a_later_or_successful_stage() {
        let mut calls = Vec::new();
        assert!(
            ordered_session_hooks(b"same native payload", |stage, _| {
                calls.push(stage);
                Err(Error::Assertion("actual helper refused"))
            })
            .is_err()
        );
        assert_eq!(calls, vec![SessionHook::Herdr]);
        calls.clear();
        assert!(
            ordered_session_hooks(b"same native payload", |stage, _| {
                calls.push(stage);
                match stage {
                    SessionHook::Herdr => Ok(()),
                    SessionHook::Relay => Err(Error::Assertion("actual Relay refused")),
                }
            })
            .is_err()
        );
        assert_eq!(calls, vec![SessionHook::Herdr, SessionHook::Relay]);
    }

    #[test]
    #[trace("FR-19430-AC-4", "FR-19430-AC-7")]
    fn exact_fast_native_user_turn_completes_without_a_ui_busy_edge() {
        let completion =
            native_prompt_completion(&native_prompt_records(), "source", "probe", Some(0))
                .expect("actual observed event shapes")
                .expect("exact 142ms native completion");
        assert_eq!(completion.turn, "new");
        assert_eq!(completion.client_id, "native-client");
        assert_eq!(
            (
                completion.start_ordinal,
                completion.user_ordinal,
                completion.complete_ordinal
            ),
            (1, 8, 13)
        );
    }

    #[test]
    #[trace("FR-19430-AC-4", "FR-19430-AC-7")]
    fn stale_wrong_auxiliary_and_missing_native_completion_never_authorize_progress() {
        let records = native_prompt_records();
        assert!(
            native_prompt_completion(&records, "source", "probe", Some(13))
                .expect("stale history")
                .is_none()
        );
        assert!(
            native_prompt_completion(&records[..3], "source", "probe", Some(0))
                .expect("still running")
                .is_none()
        );
        let mut adversarial = Vec::new();
        let mut value = records.clone();
        value[0]["payload"]["session_id"] = json!("other");
        adversarial.push(value);
        let mut value = records.clone();
        value[2]["payload"]["thread_id"] = json!("title-session");
        adversarial.push(value);
        let mut value = records.clone();
        value[2]["payload"]["item"]["content"][0]["text"] = json!("old prompt");
        adversarial.push(value);
        let mut value = records.clone();
        value[1]["payload"]["turn_attribution"]["turn_trigger"] = json!("thread_title");
        adversarial.push(value);
        let mut value = records.clone();
        value[3]["payload"]["turn_id"] = json!("old-turn");
        adversarial.push(value);
        let mut value = records.clone();
        value[2]["payload"]["item"]["type"] = json!("AgentMessage");
        adversarial.push(value);
        let mut value = records.clone();
        value[3]["ordinal"] = json!(8);
        adversarial.push(value);
        let mut value = records.clone();
        value.remove(1);
        adversarial.push(value);
        for value in adversarial {
            assert!(native_prompt_completion(&value, "source", "probe", Some(0)).is_err());
        }
    }

    #[test]
    #[trace("FR-19430-AC-4")]
    fn native_rotation_truncation_and_rewritten_prefix_keep_the_original_boundary() {
        let before = TranscriptBoundary {
            path: "owned.jsonl".into(),
            device: 1,
            inode: 2,
            length: 4,
            last_ordinal: Some(0),
            prefix: b"old\n".to_vec(),
        };
        let mut append = before.clone();
        append.prefix.extend_from_slice(b"next\n");
        append.length = append.prefix.len();
        assert!(verify_transcript_boundaries(std::slice::from_ref(&before), &[append]).is_ok());
        let mut rotated = before.clone();
        rotated.inode = 3;
        let mut truncated = before.clone();
        truncated.prefix.clear();
        let mut rewritten = before.clone();
        rewritten.prefix = b"new\n".to_vec();
        for current in [rotated, truncated, rewritten] {
            assert!(
                verify_transcript_boundaries(std::slice::from_ref(&before), &[current]).is_err()
            );
        }
        assert!(verify_transcript_boundaries(&[before], &[]).is_err());
    }

    #[test]
    #[trace("FR-19430-AC-4", "FR-19430-AC-7")]
    fn duplicate_prompt_guard_survives_ambiguous_submission_and_completed_lock_release() {
        let root = tempfile::tempdir().expect("private actor guard");
        assert_eq!(
            reserve_prompt(root.path(), "actual-pane", "one prompt").expect("first reservation"),
            0
        );
        assert!(reserve_prompt(root.path(), "actual-pane", "one prompt").is_err());
        assert!(
            reserve_prompt(
                root.path(),
                "actual-pane",
                "different prompt while uncertain"
            )
            .is_err()
        );
        fs::remove_file(root.path().join("prompt-submission.lock"))
            .expect("simulate only an observed completion");
        assert!(reserve_prompt(root.path(), "actual-pane", "one prompt").is_err());
    }

    #[test]
    #[trace("FR-19430-AC-4")]
    fn native_prompt_deadline_is_fixed_even_if_completion_is_late() {
        let start = Instant::now();
        let deadline = start + Duration::from_secs(3);
        assert_eq!(
            prompt_remaining(deadline, start + Duration::from_secs(1)).expect("same deadline"),
            Duration::from_secs(2)
        );
        assert!(prompt_remaining(deadline, deadline).is_err());
        assert!(prompt_remaining(deadline, deadline + Duration::from_millis(1)).is_err());
    }

    #[test]
    #[trace("FR-19430-AC-3", "FR-19430-AC-4")]
    fn title_schema_interleaving_never_emits_or_settles_the_main_send() {
        let mut main = json!({"input":[{"role":"user","content":"RELAY_SEND:relay-q1:qualification:recipient"}],
            "tools":[{"type":"function","name":"exec_command"}]});
        let original = fixture_action(&main, "q1")
            .expect("main action")
            .expect("send tool");
        let title = title_request();
        assert!(
            fixture_action(&title, "q1")
                .expect("title is auxiliary")
                .is_none()
        );
        let mut requests = Vec::new();
        let mut http = Vec::new();
        let reply = http_exchange(
            request_bytes("/v1/responses", "Bearer synthetic-relay-q1", &title),
            2,
            &mut requests,
            &mut http,
        );
        let text = String::from_utf8(reply).expect("SSE UTF-8");
        let completed: Value = text
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .map(|line| serde_json::from_str::<Value>(line).expect("SSE event"))
            .find(|event| event["type"] == "response.completed")
            .expect("completed title response");
        let title_text = completed["response"]["output"][0]["content"][0]["text"]
            .as_str()
            .expect("title JSON text");
        let title_value: Value = serde_json::from_str(title_text).expect("valid title object");
        assert_eq!(title_value.as_object().expect("title object").len(), 1);
        let title = title_value["title"].as_str().expect("bounded title");
        assert!(!title.is_empty() && title.chars().count() <= 36);
        assert!(!text.contains("function_call"));
        let after = fixture_action(&main, "q1")
            .expect("main remains eligible")
            .expect("send tool");
        assert_eq!(after.call_id, original.call_id);
        assert_eq!(after.command, original.command);
        main["input"]
            .as_array_mut()
            .expect("main input")
            .push(json!({"type":"function_call_output",
            "call_id":original.call_id,"output":"actual CLI error retained in native input"}));
        assert!(
            fixture_action(&main, "q1")
                .expect("completed native tool call")
                .is_none()
        );
        let observed: Value = serde_json::from_slice(
            requests
                .split(|byte| *byte == b'\n')
                .next()
                .expect("request trace"),
        )
        .expect("trace JSON");
        assert_eq!(
            observed["request"]["text"]["format"]["schema"],
            title_request()["text"]["format"]["schema"]
        );
    }

    #[test]
    #[trace("FR-19430-AC-3", "FR-19430-AC-4")]
    fn unobserved_auxiliary_schema_or_tools_cannot_fall_through_to_a_send() {
        let mut wrong_schema = title_request();
        wrong_schema["text"]["format"]["schema"]["properties"]["title"]["maxLength"] = json!(37);
        let mut with_tools = title_request();
        with_tools["tools"] = json!([{"type":"function","name":"exec_command"}]);
        let mut requests = Vec::new();
        let mut http = Vec::new();
        for (index, request) in [wrong_schema, with_tools].iter().enumerate() {
            assert!(fixture_action(request, "q1").is_err());
            let reply = http_exchange(
                request_bytes("/v1/responses", "Bearer synthetic-relay-q1", request),
                u64::try_from(index).expect("bounded index") + 1,
                &mut requests,
                &mut http,
            );
            assert!(reply.starts_with(b"HTTP/1.1 500 Internal Server Error\r\n"));
        }
        assert!(requests.is_empty());
        let main = json!({"input":[{"role":"user","content":"RELAY_SEND:relay-q1:qualification:recipient"}],
            "tools":[{"type":"function","name":"exec_command"}]});
        let reply = http_exchange(
            request_bytes("/v1/responses", "Bearer synthetic-relay-q1", &main),
            3,
            &mut requests,
            &mut http,
        );
        assert!(reply.starts_with(b"HTTP/1.1 200 OK\r\n"));
        assert!(
            String::from_utf8(reply)
                .expect("tool JSONL")
                .contains("function_call")
        );
    }

    #[test]
    #[trace("FR-19430-AC-7")]
    fn private_readiness_requires_the_typed_live_api_snapshot() {
        assert!(
            private_herdr_snapshot(b"status: not running\nsocket: /private/herdr.sock\n").is_err()
        );
        let bytes = serde_json::to_vec(&snapshot_reply()).expect("observed snapshot shape");
        assert!(private_herdr_snapshot(&bytes).is_ok());
        let mut value = snapshot_reply();
        value["error"] = Value::Null;
        assert!(private_herdr_snapshot(&serde_json::to_vec(&value).expect("null error")).is_ok());
        value["error"] = json!({"code":"not_running","message":"not running"});
        assert!(
            private_herdr_snapshot(&serde_json::to_vec(&value).expect("error envelope")).is_err()
        );
        value = snapshot_reply();
        value["result"]["type"] = json!("status");
        assert!(
            private_herdr_snapshot(&serde_json::to_vec(&value).expect("wrong result")).is_err()
        );
        value = snapshot_reply();
        value["result"]["snapshot"]["protocol"] = json!(23);
        assert!(
            private_herdr_snapshot(&serde_json::to_vec(&value).expect("unknown protocol")).is_err()
        );
    }

    #[test]
    #[trace("FR-19430-AC-2", "FR-19430-AC-7")]
    fn accepted_deletion_waits_for_exact_authoritative_absence() {
        let pending = json!({"next_page_token":"","sandboxes":[{"name":"relay-q1","id":"original","phase":"Deleting"}]});
        assert!(
            !native_cleanup_complete(
                &serde_json::to_vec(&pending).expect("Deleting"),
                "relay-q1",
                Some("original"),
                Duration::from_secs(1),
                Duration::from_secs(3)
            )
            .expect("accepted pending")
        );
        let absent = br#"{"next_page_token":"","sandboxes":[]}"#;
        assert!(
            native_cleanup_complete(
                absent,
                "relay-q1",
                Some("original"),
                Duration::from_secs(2),
                Duration::from_secs(3)
            )
            .expect("authoritative absence")
        );
    }

    #[test]
    #[trace("FR-19430-AC-2", "FR-19430-AC-7")]
    fn cleanup_unknown_identity_and_original_deadline_cannot_become_success() {
        let absent = br#"{"next_page_token":"","sandboxes":[]}"#;
        assert!(matches!(
            native_cleanup_complete(absent, "relay-q1", Some("original"), WAIT, WAIT),
            Err(Error::Timeout(_))
        ));
        for observation in [
            json!({"next_page_token":"more","sandboxes":[]}),
            json!({"next_page_token":"","sandboxes":[{"name":"relay-q1","id":"replacement","phase":"Deleting"}]}),
            json!({"next_page_token":"","sandboxes":[{"name":"relay-q1","id":"original","phase":"future-phase"}]}),
            json!({"next_page_token":""}),
        ] {
            assert!(
                native_cleanup_complete(
                    &serde_json::to_vec(&observation).expect("readback"),
                    "relay-q1",
                    Some("original"),
                    Duration::ZERO,
                    WAIT
                )
                .is_err()
            );
        }
    }

    #[test]
    #[trace("FR-19430-AC-3")]
    fn actor_preflight_rejects_missing_and_nonexecutable_dependencies() {
        let directory = tempfile::tempdir().expect("private dependency fixture");
        assert!(actor_executable(&directory.path().join("missing-python3")).is_err());
        let file = directory.path().join("not-executable");
        private_write(&file, b"dependency observation").expect("ordinary private file");
        assert!(actor_executable(&file).is_err());
        let native = std::env::current_exe().expect("real test executable");
        assert_eq!(
            actor_executable(&native).expect("actual executable"),
            native.canonicalize().expect("canonical executable")
        );
    }

    #[test]
    #[trace("FR-19430-AC-3")]
    fn unknown_http_route_is_recorded_without_preventing_the_next_responses_request() {
        let mut requests = Vec::new();
        let mut http = Vec::new();
        let reply = http_exchange(
            b"GET /native-unimplemented?probe=1 HTTP/1.1\r\nHost: localhost\r\n\r\n".to_vec(),
            1,
            &mut requests,
            &mut http,
        );
        assert!(reply.starts_with(b"HTTP/1.1 404 Not Found\r\n"));
        assert!(requests.is_empty());
        let traces: Vec<Value> = http
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.is_empty())
            .map(|line| serde_json::from_slice(line).expect("HTTP observation"))
            .collect();
        assert_eq!(traces[0]["method"], "GET");
        assert_eq!(traces[0]["target"], "/native-unimplemented?probe=1");
        assert_eq!(traces[1]["status"], 404);
        let reply = http_exchange(
            request_bytes(
                "/v1/responses",
                "Bearer synthetic-relay-q1",
                &json!({"input":[]}),
            ),
            2,
            &mut requests,
            &mut http,
        );
        assert!(reply.starts_with(b"HTTP/1.1 200 OK\r\n"));
        assert!(
            String::from_utf8(reply)
                .expect("SSE UTF-8")
                .contains("response.completed")
        );
        assert_eq!(
            requests
                .split(|byte| *byte == b'\n')
                .filter(|line| !line.is_empty())
                .count(),
            1
        );
    }

    #[test]
    #[trace("FR-19430-AC-3")]
    fn refused_authentication_and_malformed_json_leave_the_fixture_available() {
        let mut requests = Vec::new();
        let mut http = Vec::new();
        let wrong = request_bytes(
            "/v1/responses",
            "Bearer synthetic-relay-other",
            &json!({"input":[]}),
        );
        assert!(
            http_exchange(wrong, 1, &mut requests, &mut http)
                .starts_with(b"HTTP/1.1 401 Unauthorized\r\n")
        );
        let malformed = b"POST /v1/responses HTTP/1.1\r\nAuthorization: Bearer synthetic-relay-q1\r\nContent-Length: 1\r\n\r\n[".to_vec();
        assert!(
            http_exchange(malformed, 2, &mut requests, &mut http)
                .starts_with(b"HTTP/1.1 400 Bad Request\r\n")
        );
        assert!(requests.is_empty());
        let valid = request_bytes(
            "/v1/responses",
            "Bearer synthetic-relay-q1",
            &json!({"input":[]}),
        );
        assert!(
            http_exchange(valid, 3, &mut requests, &mut http).starts_with(b"HTTP/1.1 200 OK\r\n")
        );
    }

    #[test]
    #[trace("FR-19430-AC-2")]
    fn diagnostic_copy_requires_real_namespace_labels_and_the_exact_owned_sandbox() {
        let mut labels = BTreeMap::from([
            ("aidlc.owner".into(), "FACTORY-RELAY".into()),
            ("aidlc.run".into(), "q1".into()),
            (
                "openshell.ai/sandbox-namespace".into(),
                "factory-relay-q1".into(),
            ),
            ("openshell.ai/sandbox-name".into(), "relay-q1".into()),
            (
                "openshell.ai/sandbox-id".into(),
                "immutable-original".into(),
            ),
        ]);
        assert!(owns_fixture_workload(
            &labels,
            "q1",
            "factory-relay-q1",
            "relay-q1",
            Some("immutable-original")
        ));
        assert!(!owns_fixture_workload(
            &labels,
            "q1",
            "factory-relay-q1",
            "relay-q1",
            Some("replacement")
        ));
        assert!(!owns_fixture_workload(
            &labels,
            "other-run",
            "factory-relay-q1",
            "relay-q1",
            Some("immutable-original")
        ));
        let namespace = labels
            .remove("openshell.ai/sandbox-namespace")
            .expect("observed stock label");
        labels.insert("openshell.sandbox_namespace".into(), namespace);
        assert!(!owns_fixture_workload(
            &labels,
            "q1",
            "factory-relay-q1",
            "relay-q1",
            Some("immutable-original")
        ));
    }

    #[test]
    #[trace("FR-19430-AC-3")]
    fn responses_fixture_requires_the_run_token_and_exact_responses_route() {
        let body = json!({"input":[]});
        let valid = request_bytes("/v1/responses", "Bearer synthetic-relay-q1", &body);
        assert_eq!(
            read_http(&mut Cursor::new(valid), "synthetic-relay-q1").expect("authorized request"),
            body
        );
        let foreign = request_bytes("/v1/responses", "Bearer synthetic-relay-q2", &body);
        assert!(matches!(
            read_http(&mut Cursor::new(foreign), "synthetic-relay-q1"),
            Err(Error::Input(_))
        ));
        let route = request_bytes("/v1/chat/completions", "Bearer synthetic-relay-q1", &body);
        assert!(matches!(
            read_http(&mut Cursor::new(route), "synthetic-relay-q1"),
            Err(Error::Input(_))
        ));
    }

    #[test]
    #[trace("FR-19430-AC-3")]
    fn responses_fixture_refuses_ambiguous_or_unbounded_http_framing() {
        let duplicate = b"POST /v1/responses HTTP/1.1\r\nContent-Length: 2\r\nContent-Length: 2\r\nAuthorization: Bearer synthetic-relay-q1\r\n\r\n{}";
        assert!(matches!(
            read_http(&mut Cursor::new(duplicate), "synthetic-relay-q1"),
            Err(Error::Input(_))
        ));
        let oversized = format!(
            "POST /v1/responses HTTP/1.1\r\nContent-Length: {}\r\nAuthorization: Bearer synthetic-relay-q1\r\n\r\n",
            MAX_BODY + 1
        );
        assert!(matches!(
            read_http(&mut Cursor::new(oversized), "synthetic-relay-q1"),
            Err(Error::Input(_))
        ));
    }

    #[test]
    #[trace("FR-19430-AC-4")]
    fn synthetic_source_issues_one_cli_call_for_the_current_original() {
        let mut request = json!({"input":[{"role":"user","content":[{"type":"input_text","text":"RELAY_SEND:relay-q1:qualification:recipient"}]}]});
        let action = fixture_action(&request, "q1")
            .expect("valid action")
            .expect("first send");
        assert!(action.command.contains(
            "/usr/local/bin/agent-msg send 'relay-q1:qualification:recipient' 'RELAY_PROBE:q1'"
        ));
        request["input"].as_array_mut().expect("input array").push(json!({"type":"function_call_output","call_id":action.call_id,"output":"queued for relay-q1:qualification:recipient"}));
        assert!(
            fixture_action(&request, "q1")
                .expect("completed action")
                .is_none()
        );
        let foreign =
            json!({"input":[{"role":"user","content":"RELAY_SEND:titan:production:code"}]});
        assert!(matches!(
            fixture_action(&foreign, "q1"),
            Err(Error::Input(_))
        ));
    }

    #[test]
    #[trace("FR-19430-AC-4")]
    fn synthetic_completed_response_has_one_final_attributed_assistant_item() {
        let mut bytes = Vec::new();
        write_response(&mut bytes, "q1", 2, "RELAY_REPLY:q1").expect("response stream");
        let text = String::from_utf8(bytes).expect("UTF-8 response");
        let events: Vec<Value> = text
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .map(|line| serde_json::from_str(line).expect("SSE event JSON"))
            .collect();
        let completed: Vec<_> = events
            .iter()
            .filter(|event| event["type"] == "response.completed")
            .collect();
        assert_eq!(completed.len(), 1);
        assert_eq!(
            completed[0]["response"]["output"]
                .as_array()
                .expect("output array")
                .len(),
            1
        );
        assert_eq!(
            completed[0]["response"]["output"][0]["content"][0]["text"],
            "RELAY_REPLY:q1"
        );
        assert!(
            !events
                .iter()
                .any(|event| event["item"]["type"] == "function_call")
        );
    }
}
