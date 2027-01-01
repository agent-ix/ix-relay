// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Bounded Linux observations from genuine Codex/Herdr processes and native histories.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Read, Write},
    num::NonZeroUsize,
    os::unix::fs::{FileTypeExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

use ix_trace_rs::implements;
use nix::{
    sys::signal::{Signal, kill},
    unistd::Pid,
};
use relay_core::{
    Registration, Relay,
    receipts::{ReceiptExport, ReceiptOutcome, ReceiptRequest},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Config, Error, Lab, Result, WAIT, now_ms, private_write, save_json};

const ROW_SECONDS: u64 = 240;
const PROBE_SECONDS: u64 = 30;
const MAX_NATIVE_LINE: usize = 8 * 1024 * 1024;
const MAX_NATIVE_PAGES: usize = 256;
const ROOT: &str = "/sandbox/control-evidence";

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Verification {
    Ok,
    Error,
    Slow,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum NativeServer {
    Shared,
    Private,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum RestartHome {
    Unchanged,
    Changed,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum HistorySize {
    Small,
    Large,
}

/// The same closed tuple is written by the host and read inside the disposable image.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct NativeTuple {
    codex_home_set: bool,
    registration_home_present: bool,
    verification: Verification,
    server: NativeServer,
    restart_home: RestartHome,
    history: HistorySize,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum RowStatus {
    Consumed,
    Refused,
    AlternateRoute,
    Failed,
    Incomplete,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct NativeRow {
    schema: u8,
    run_id: String,
    platform: String,
    evidence_kind: String,
    tuple: NativeTuple,
    status: RowStatus,
    reason: String,
    native_executed: bool,
    axes_sustained: bool,
    original_registration: Option<Registration>,
    final_registration: Option<Registration>,
    original_message: Option<relay_core::Message>,
    original_id: Option<String>,
    first_admission_registration: Option<Registration>,
    source_home: Option<PathBuf>,
    watcher_home: Option<PathBuf>,
    thread: Option<String>,
    native_history_bytes: usize,
    attempt_records: Vec<Value>,
    process_observations: Vec<Value>,
    native_input: Option<Value>,
    receipts: Option<ReceiptExport>,
    restart_observations: BTreeMap<String, Value>,
    cleanup_errors: Vec<String>,
}

impl NativeRow {
    fn new(run_id: &str, tuple: NativeTuple) -> Self {
        Self {
            schema: 1,
            run_id: run_id.into(),
            platform: std::env::consts::OS.into(),
            evidence_kind: "native_stock_codex".into(),
            tuple,
            status: RowStatus::Incomplete,
            reason: "native execution has not completed".into(),
            native_executed: false,
            axes_sustained: false,
            original_registration: None,
            final_registration: None,
            original_message: None,
            original_id: None,
            first_admission_registration: None,
            source_home: None,
            watcher_home: None,
            thread: None,
            native_history_bytes: 0,
            attempt_records: Vec::new(),
            process_observations: Vec::new(),
            native_input: None,
            receipts: None,
            restart_observations: BTreeMap::new(),
            cleanup_errors: Vec::new(),
        }
    }
}

fn tuples() -> Vec<NativeTuple> {
    let mut rows = Vec::with_capacity(96);
    for codex_home_set in [false, true] {
        for registration_home_present in [false, true] {
            for verification in [Verification::Ok, Verification::Error, Verification::Slow] {
                for server in [NativeServer::Shared, NativeServer::Private] {
                    for restart_home in [RestartHome::Unchanged, RestartHome::Changed] {
                        for history in [HistorySize::Small, HistorySize::Large] {
                            rows.push(NativeTuple {
                                codex_home_set,
                                registration_home_present,
                                verification,
                                server,
                                restart_home,
                                history,
                            });
                        }
                    }
                }
            }
        }
    }
    rows
}

fn row_id(run_id: &str, index: usize) -> String {
    format!("m{index:02}{}", run_id.chars().take(8).collect::<String>())
}

fn acceptance_met(row: &NativeRow) -> bool {
    row.native_executed
        && row.axes_sustained
        && row.cleanup_errors.is_empty()
        && match row.tuple.verification {
            Verification::Ok => row.status == RowStatus::Consumed,
            Verification::Error | Verification::Slow => row.status == RowStatus::Refused,
        }
}

/// Run all 96 Linux tuples, retaining a refusal or incomplete result for every failed phase.
pub(super) fn run(path: &Path) -> Result<bool> {
    let metadata = fs::metadata(path)?;
    if metadata.permissions().mode() & 0o077 != 0 || metadata.len() > 64 * 1024 {
        return Err(Error::Input(
            "matrix config must be owner-private and bounded",
        ));
    }
    let config: Config = serde_json::from_slice(&fs::read(path)?)?;
    let mut lab = Lab::new(config)?;
    let result = (|| {
        lab.preflight()?;
        lab.provision_image()?;
        let mut rows = Vec::with_capacity(96);
        for (index, tuple) in tuples().into_iter().enumerate() {
            let id = row_id(&lab.config.run_id, index);
            rows.push(run_container(&mut lab, &id, tuple)?);
        }
        Ok::<_, Error>(rows)
    })();
    let cleanup_errors = lab.cleanup();
    let mut complete = cleanup_errors.is_empty();
    match &result {
        Ok(rows) => {
            complete &= rows.len() == 96 && rows.iter().all(acceptance_met);
            save_json(
                &lab.config.evidence_dir.join("native-matrix-summary.json"),
                &json!({
                "schema":1,"run_id":lab.config.run_id,"source_revision":lab.config.source_revision,
                "actual_platform":std::env::consts::OS,"requested_tuples":96,"observed_tuples":rows.len(),
                "qualified_tuples":rows.iter().filter(|row| acceptance_met(row)).count(),
                "ordinary_alternate_route_tuples":rows.iter().filter(|row|row.status==RowStatus::AlternateRoute).count(),
                "complete":complete,"darwin":"not exercised","rows":rows,"cleanup_errors":cleanup_errors}),
            )?;
        }
        Err(error) => {
            save_json(
                &lab.config.evidence_dir.join("native-matrix-summary.json"),
                &json!({
                "schema":1,"run_id":lab.config.run_id,"actual_platform":std::env::consts::OS,
                "complete":false,"darwin":"not exercised","error":error.to_string(),"cleanup_errors":cleanup_errors}),
            )?;
        }
    }
    result?;
    Ok(complete)
}

fn run_container(lab: &mut Lab, id: &str, tuple: NativeTuple) -> Result<NativeRow> {
    let name = format!("factory-relay-matrix-{id}");
    let directory = lab.config.evidence_dir.join(id);
    fs::create_dir(&directory)?;
    let existing = lab.docker(
        "matrix-name-preflight",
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
            "selected matrix container name already exists",
        ));
    }
    let mut args = vec![
        "run".into(),
        "--detach".into(),
        "--name".into(),
        name.clone(),
        "--network".into(),
        lab.config.network.clone(),
        "--label".into(),
        "aidlc.owner=FACTORY-RELAY".into(),
        "--label".into(),
        format!("aidlc.run={}", lab.config.run_id),
        "--label".into(),
        format!("aidlc.tuple={id}"),
    ];
    for (key, value) in [
        ("HOME", "/sandbox/home".to_owned()),
        (
            "PATH",
            "/opt/relay-launcher:/usr/local/bin:/usr/bin:/bin".into(),
        ),
        ("SHELL", "/bin/bash".into()),
        ("TERM", "xterm-256color".into()),
        ("SSL_CERT_FILE", super::FIXTURE_CA.to_owned()),
        (
            "SWM1465_RELAY_FIXTURE_TOKEN",
            format!("synthetic-relay-{id}"),
        ),
        ("NO_PROXY", "127.0.0.1,localhost".into()),
        ("no_proxy", "127.0.0.1,localhost".into()),
        ("IX_RELAY_URL", lab.config.redis_url.clone()),
        (
            "IX_RELAY_PREFIX",
            format!("{}matrix:{id}:", lab.config.prefix),
        ),
        ("IX_RELAY_MACHINE", format!("relay-control-{id}")),
        ("IX_RELAY_CONFIG", "/sandbox/relay.toml".into()),
        ("IX_RELAY_NATIVE_MATRIX", "1".into()),
        ("HERDR_CONFIG_PATH", "/sandbox/herdr.toml".into()),
    ] {
        args.extend(["--env".into(), format!("{key}={value}")]);
    }
    args.extend([
        lab.image(),
        "native-matrix-row".into(),
        id.into(),
        serde_json::to_string(&tuple)?,
    ]);
    let execution = (|| {
        lab.docker("matrix-create", &args)?;
        let output = lab.execute(
            "matrix-wait",
            &lab.config.docker.clone(),
            &["wait".into(), name.clone()],
            Duration::from_secs(ROW_SECONDS),
        )?;
        save_json(
            &directory.join("container-exit.json"),
            &json!({"native_container_exit":String::from_utf8_lossy(&output).trim()}),
        )?;
        Ok::<(), Error>(())
    })();
    let logs = lab.docker("matrix-logs", &["logs".into(), name.clone()]);
    let copied = lab.docker(
        "matrix-copy",
        &[
            "cp".into(),
            format!("{name}:/sandbox/control-evidence"),
            directory.join("native").to_string_lossy().into_owned(),
        ],
    );
    let native = (|| {
        let row: NativeRow = serde_json::from_slice(&fs::read(directory.join("native/row.json"))?)?;
        if row.run_id != id || row.tuple != tuple || row.platform != "linux" {
            return Err(Error::Assertion(
                "matrix artifact does not match its actual requested native tuple",
            ));
        }
        Ok(row)
    })();
    let removal = lab.docker("matrix-remove", &["rm".into(), "--force".into(), name]);
    let mut row = match native {
        Ok(row) => row,
        Err(error) => {
            let mut row = NativeRow::new(id, tuple);
            row.reason = format!("native container phase incomplete: {error}");
            row
        }
    };
    for result in [execution, logs.map(|_| ()), copied.map(|_| ())] {
        if let Err(error) = result {
            row.status = RowStatus::Incomplete;
            row.reason
                .push_str(&format!("; retained container phase failed: {error}"));
        }
    }
    if let Err(error) = removal {
        row.cleanup_errors.push(error.to_string());
    }
    save_json(&directory.join("observed-row.json"), &row)?;
    Ok(row)
}

struct Processes {
    herdr: Option<Child>,
    watcher: Option<Child>,
    servers: Vec<Child>,
    herdr_stopped: bool,
}

impl Processes {
    fn new() -> Self {
        Self {
            herdr: None,
            watcher: None,
            servers: Vec::new(),
            herdr_stopped: false,
        }
    }

    fn stop_watcher(&mut self) -> Result<()> {
        if let Some(mut child) = self.watcher.take() {
            stop_child(&mut child)?;
        }
        Ok(())
    }

    fn cleanup(&mut self) -> Vec<String> {
        let mut errors = Vec::new();
        if let Err(error) = self.stop_watcher() {
            errors.push(error.to_string());
        }
        if let Some(mut child) = self.herdr.take() {
            if self.herdr_stopped
                && let Err(error) = signal(&child, Signal::SIGCONT)
            {
                errors.push(error.to_string());
            }
            if let Err(error) = stop_child(&mut child) {
                errors.push(error.to_string());
            }
        }
        for child in &mut self.servers {
            if let Err(error) = stop_child(child) {
                errors.push(error.to_string());
            }
        }
        errors
    }
}

fn stop_child(child: &mut Child) -> Result<()> {
    if child.try_wait()?.is_none() {
        child.kill()?;
    }
    child.wait()?;
    Ok(())
}

fn signal(child: &Child, signal: Signal) -> Result<()> {
    let pid = i32::try_from(child.id()).map_err(|_| Error::Input("native PID overflow"))?;
    kill(Pid::from_raw(pid), signal).map_err(std::io::Error::from)?;
    Ok(())
}

fn private_output(name: &str) -> Result<(File, PathBuf)> {
    let path = Path::new(ROOT).join(name);
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)?;
    Ok((file, path))
}

#[derive(Serialize)]
struct CommandEvidence {
    program: String,
    args: Vec<String>,
    environment_overrides: Vec<(String, Option<String>)>,
}

fn retain_command(name: &str, command: &Command) -> Result<()> {
    let evidence = CommandEvidence {
        program: command.get_program().to_string_lossy().into_owned(),
        args: command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect(),
        environment_overrides: command
            .get_envs()
            .filter_map(|(key, value)| {
                let key = key.to_str()?;
                matches!(key, "CODEX_HOME" | "CODEX_SQLITE_HOME" | "HERDR_SESSION").then(|| {
                    (
                        key.to_owned(),
                        value.map(|value| value.to_string_lossy().into_owned()),
                    )
                })
            })
            .collect(),
    };
    save_json(
        &Path::new(ROOT).join(format!("{name}.command.json")),
        &evidence,
    )
}

fn command_output(name: &str, mut command: Command, bound: Duration) -> Result<Vec<u8>> {
    retain_command(name, &command)?;
    let (stdout, path) = private_output(&format!("{name}.stdout"))?;
    let (stderr, _) = private_output(&format!("{name}.stderr"))?;
    command.stdin(Stdio::null()).stdout(stdout).stderr(stderr);
    let mut child = command.spawn()?;
    let deadline = Instant::now() + bound;
    loop {
        if let Some(status) = child.try_wait()? {
            save_json(
                &Path::new(ROOT).join(format!("{name}.status.json")),
                &json!({"exit":status.code()}),
            )?;
            if !status.success() {
                return Err(Error::Command {
                    name: name.into(),
                    status: status.code(),
                });
            }
            return Ok(fs::read(path)?);
        }
        if Instant::now() >= deadline {
            stop_child(&mut child)?;
            return Err(Error::Timeout(name.into()));
        }
        thread::sleep(Duration::from_millis(25));
    }
}

fn spawn_logged(name: &str, mut command: Command) -> Result<Child> {
    retain_command(name, &command)?;
    let (stdout, _) = private_output(&format!("{name}.stdout"))?;
    let (stderr, _) = private_output(&format!("{name}.stderr"))?;
    Ok(command
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr)
        .spawn()?)
}

fn codex_command(home: &Path, home_set: bool) -> Command {
    let mut command = Command::new("/usr/local/bin/codex");
    if home_set {
        command.env("CODEX_HOME", home);
    } else {
        command.env_remove("CODEX_HOME");
    }
    command
}

fn seed(
    home: &Path,
    home_set: bool,
    run_id: &str,
    history: HistorySize,
    name: &str,
) -> Result<String> {
    fs::create_dir_all(home)?;
    if !home.join("config.toml").exists() {
        private_write(&home.join("config.toml"), super::codex_config().as_bytes())?;
    }
    let prompt = match history {
        HistorySize::Small => format!("RELAY_HISTORY_SMALL:{run_id}"),
        HistorySize::Large => format!("RELAY_HISTORY_LARGE:{run_id}"),
    };
    let mut command = codex_command(home, home_set);
    command
        .args([
            "exec",
            "--json",
            "--skip-git-repo-check",
            "--sandbox",
            "danger-full-access",
            &prompt,
        ])
        .current_dir("/sandbox/work");
    let output = command_output(name, command, WAIT)?;
    let events: Vec<Value> = output
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .map(serde_json::from_slice)
        .collect::<std::result::Result<_, _>>()?;
    let thread = events
        .iter()
        .find(|event| event["type"] == "thread.started")
        .and_then(|event| event["thread_id"].as_str())
        .ok_or(Error::Assertion(
            "real native seed emitted no thread.started",
        ))?;
    if !events.iter().any(|event| event["type"] == "turn.completed") {
        return Err(Error::Assertion("native history seed did not complete"));
    }
    Ok(thread.into())
}

fn start_server(home: &Path, name: &str) -> Result<Child> {
    let directory = home.join("app-server-control");
    fs::create_dir_all(&directory)?;
    let socket = directory.join("app-server-control.sock");
    let mut command = codex_command(home, true);
    command.env("CODEX_SQLITE_HOME", home).args([
        "app-server",
        "--listen",
        &format!("unix://{}", socket.display()),
    ]);
    let mut child = spawn_logged(name, command)?;
    let deadline = Instant::now() + Duration::from_secs(15);
    while !fs::metadata(&socket).is_ok_and(|metadata| metadata.file_type().is_socket()) {
        if child.try_wait()?.is_some() {
            return Err(Error::Assertion(
                "stock native app server exited before its real socket",
            ));
        }
        if Instant::now() >= deadline {
            stop_child(&mut child)?;
            return Err(Error::Timeout(name.into()));
        }
        thread::sleep(Duration::from_millis(25));
    }
    let descriptors: Vec<_> = fs::read_dir(format!("/proc/{}/fd", child.id()))?
        .take(256)
        .filter_map(|entry| {
            entry
                .ok()
                .and_then(|entry| fs::read_link(entry.path()).ok())
        })
        .collect();
    save_json(
        &Path::new(ROOT).join(format!("{name}.identity.json")),
        &json!({"pid":child.id(),"home":home,"socket":socket,"open_descriptors":descriptors}),
    )?;
    Ok(child)
}

fn genuine_registration(relay: &mut Relay, run_id: &str, thread_id: &str) -> Result<Registration> {
    let deadline = Instant::now() + WAIT;
    loop {
        let registrations = relay.agents()?.registrations;
        let matching: Vec<_> = registrations
            .into_iter()
            .filter(|registration| {
                registration.machine.as_str() == format!("relay-control-{run_id}")
                    && registration
                        .session_id
                        .as_ref()
                        .is_some_and(|session| session.as_str() == thread_id)
                    && registration.full_address().is_some()
                    && registration.herdr_pane.is_some()
            })
            .collect();
        if let [registration] = matching.as_slice() {
            let get: Value = serde_json::from_slice(&super::control_command(
                run_id,
                "matrix-genuine-agent",
                &["agent", "get", "relay-origin"],
            )?)?;
            let pane = registration
                .herdr_pane
                .as_ref()
                .ok_or(Error::Assertion("genuine source pane absent"))?;
            let capture: Vec<Value> = fs::read(Path::new(ROOT).join("session-start.jsonl"))?
                .split(|byte| *byte == b'\n')
                .filter(|line| !line.is_empty())
                .map(serde_json::from_slice)
                .collect::<std::result::Result<_, _>>()?;
            if get
                .pointer("/result/agent/agent_session/value")
                .and_then(Value::as_str)
                != Some(thread_id)
                || get.pointer("/result/agent/pane_id").and_then(Value::as_str)
                    != Some(pane.as_str())
                || !capture.iter().any(|event| {
                    event["session_id"] == thread_id
                        && event["context"]["HERDR_ENV"] == "1"
                        && event["context"]["HERDR_PANE_ID"] == pane.as_str()
                })
            {
                return Err(Error::Assertion(
                    "matrix SessionStart, genuine Herdr session and exact registration differ",
                ));
            }
            return Ok(registration.clone());
        }
        if matching.len() > 1 {
            return Err(Error::Assertion("genuine matrix enrollment is ambiguous"));
        }
        if Instant::now() >= deadline {
            return Err(Error::Timeout("genuine matrix enrollment".into()));
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn start_source(
    run_id: &str,
    home: &Path,
    home_set: bool,
    thread_id: &str,
    suffix: &str,
) -> Result<()> {
    let mut args = vec![
        "workspace".to_owned(),
        "create".into(),
        "--cwd".into(),
        "/sandbox/work".into(),
        "--label".into(),
        format!("relay-{suffix}"),
        "--no-focus".into(),
    ];
    if home_set {
        args.extend(["--env".into(), format!("CODEX_HOME={}", home.display())]);
    } else if home != Path::new("/sandbox/home/.codex") {
        let parent = home
            .parent()
            .ok_or(Error::Input("changed default home has no parent"))?;
        args.extend(["--env".into(), format!("HOME={}", parent.display())]);
    }
    let borrowed: Vec<_> = args.iter().map(String::as_str).collect();
    let created: Value = serde_json::from_slice(&super::control_command(
        run_id,
        &format!("matrix-{suffix}-workspace"),
        &borrowed,
    )?)?;
    let pane = created
        .pointer("/result/root_pane/pane_id")
        .and_then(Value::as_str)
        .ok_or(Error::Assertion("native workspace omitted returned pane"))?;
    let tab = created
        .pointer("/result/tab/tab_id")
        .and_then(Value::as_str)
        .ok_or(Error::Assertion("native workspace omitted returned tab"))?;
    super::control_command(
        run_id,
        &format!("matrix-{suffix}-tab"),
        &["tab", "rename", tab, "origin"],
    )?;
    super::control_command(
        run_id,
        &format!("matrix-{suffix}-start"),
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
            "-s",
            "danger-full-access",
            "resume",
            thread_id,
        ],
    )?;
    super::submit_native_prompt(
        run_id,
        &format!("matrix-{suffix}-warmup"),
        home,
        &format!("RELAY_MATRIX_WARMUP:{run_id}:{suffix}"),
        Instant::now() + WAIT,
    )?;
    Ok(())
}

fn install_hooks(run_id: &str, source_home: &Path) -> Result<()> {
    let mut command = Command::new("/usr/local/bin/herdr");
    command.env("CODEX_HOME", "/sandbox/.aidlc/codex").args([
        "--session",
        &format!("relay-{run_id}"),
        "integration",
        "install",
        "codex",
    ]);
    command_output("matrix-install-hooks", command, WAIT)?;
    super::merge_control_hooks(false)?;
    let path = Path::new("/sandbox/.aidlc/codex/hooks.json");
    let mut hooks: Value = serde_json::from_slice(&fs::read(path)?)?;
    let sessions = hooks
        .pointer_mut("/hooks/SessionStart")
        .and_then(Value::as_array_mut)
        .ok_or(Error::Input("qualified source hooks omitted SessionStart"))?;
    let mut changed = 0usize;
    for group in sessions {
        for hook in group["hooks"]
            .as_array_mut()
            .ok_or(Error::Input("invalid qualified SessionStart hook group"))?
        {
            if hook["command"] == "/opt/relay-fixture/runner capture-session-start" {
                changed += 1;
            }
        }
    }
    if changed != 1 {
        return Err(Error::Assertion(
            "qualified source does not contain exactly one Relay SessionStart producer",
        ));
    }
    fs::write(path, serde_json::to_vec_pretty(&hooks)?)?;
    save_json(&Path::new(ROOT).join("matrix-hooks.json"), &hooks)?;
    fs::copy(
        "/sandbox/.aidlc/codex/hooks.json",
        source_home.join("hooks.json"),
    )?;
    super::control_preflight()?;
    Ok(())
}

fn receipt_snapshot(relay: &mut Relay, since: i64) -> Result<ReceiptExport> {
    let now = now_ms()?;
    let export = relay.receipt_export(&ReceiptRequest {
        since_ms: since,
        until_ms: now,
        now_ms: now,
        page_size: 1000,
        after: None,
    })?;
    if export.has_more {
        return Err(Error::Assertion(
            "fresh native tuple receipt page was truncated",
        ));
    }
    Ok(export)
}

fn capture_attempts(kept: &mut Vec<Value>) -> Result<()> {
    let directory = Path::new("/sandbox/state/codex");
    if !directory.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(directory)?.take(256) {
        let entry = entry?;
        if entry
            .path()
            .extension()
            .is_none_or(|extension| extension != "json")
        {
            continue;
        }
        let Ok(bytes) = fs::read(entry.path()) else {
            continue;
        };
        if bytes.len() > 20 * 1024 {
            return Err(Error::Assertion(
                "native attempt exceeds adapter's retained record bound",
            ));
        }
        let attempt: Value = serde_json::from_slice(&bytes)?;
        if !kept.contains(&attempt) {
            private_write(
                &Path::new(ROOT).join(format!("attempt-{}.json", kept.len())),
                &bytes,
            )?;
            kept.push(attempt);
        }
    }
    Ok(())
}

fn native_processes(kept: &mut Vec<Value>) -> Result<()> {
    for entry in fs::read_dir("/proc")?.take(4096) {
        let entry = entry?;
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        let Ok(exe) = fs::read_link(entry.path().join("exe")) else {
            continue;
        };
        let Some(name) = exe.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if name != "codex" && name != "codex-code-mode-host" {
            continue;
        }
        let Ok(environ) = fs::read(entry.path().join("environ")) else {
            continue;
        };
        let value = |key: &[u8]| {
            environ.split(|byte| *byte == 0).find_map(|field| {
                field
                    .strip_prefix(key)
                    .map(|value| String::from_utf8_lossy(value).into_owned())
            })
        };
        let args = fs::read(entry.path().join("cmdline"))
            .map(|bytes| {
                bytes
                    .split(|byte| *byte == 0)
                    .filter(|part| !part.is_empty())
                    .map(|part| String::from_utf8_lossy(part).into_owned())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let descriptors = fs::read_dir(entry.path().join("fd"))
            .map(|entries| {
                entries
                    .take(256)
                    .filter_map(|entry| {
                        entry
                            .ok()
                            .and_then(|entry| fs::read_link(entry.path()).ok())
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let observation = json!({"pid":pid,"executable":exe,"args":args,"codex_home":value(b"CODEX_HOME="),"home":value(b"HOME="),"open_descriptors":descriptors});
        if !kept.iter().any(|known| {
            known["pid"] == pid && known["open_descriptors"] == observation["open_descriptors"]
        }) {
            if kept.len() >= 256 {
                return Err(Error::Assertion(
                    "native process observation bound exceeded",
                ));
            }
            kept.push(observation);
        }
    }
    Ok(())
}

fn start_watcher(run_id: &str, home: &Path, name: &str) -> Result<Child> {
    let mut command = Command::new("/usr/local/bin/relay-watcher");
    command
        .env("CODEX_HOME", home)
        .env("HERDR_SESSION", format!("relay-{run_id}"))
        .args(["--interval-secs", "1", "--sweep-secs", "1"]);
    spawn_logged(name, command)
}

fn launch_herdr(run_id: &str, name: &str) -> Result<Child> {
    let mut command = Command::new("/usr/local/bin/herdr");
    command.args(["--session", &format!("relay-{run_id}"), "server"]);
    let mut child = spawn_logged(name, command)?;
    if let Err(error) = super::wait_private_herdr(run_id, &mut child, &format!("{name}-ready")) {
        stop_child(&mut child)?;
        return Err(error);
    }
    Ok(child)
}

/// Execute one tuple inside the newly owned fixture container, never on the host.
pub(super) fn row(run_id: &str, tuple_json: &str) -> Result<()> {
    if std::env::consts::OS != "linux"
        || !super::safe_name(run_id, 12)
        || std::env::var("HOME").ok().as_deref() != Some("/sandbox/home")
        || std::env::var("IX_RELAY_NATIVE_MATRIX").ok().as_deref() != Some("1")
    {
        return Err(Error::Input(
            "native matrix row requires its fresh Linux fixture container",
        ));
    }
    let tuple: NativeTuple = serde_json::from_str(tuple_json)?;
    fs::create_dir_all(ROOT)?;
    let mut result = NativeRow::new(run_id, tuple);
    let mut processes = Processes::new();
    let observed = row_inner(run_id, &mut result, &mut processes);
    result.cleanup_errors = processes.cleanup();
    let homes: Vec<_> = result
        .source_home
        .iter()
        .chain(result.watcher_home.iter())
        .chain(
            result
                .final_registration
                .as_ref()
                .and_then(|registration| registration.codex_home.as_ref()),
        )
        .cloned()
        .collect();
    if let Err(error) = super::retain_actor_diagnostics(run_id, &homes) {
        result
            .cleanup_errors
            .push(format!("source diagnostic retention: {error}"));
    }
    for name in ["fixture-http.jsonl", "fixture-requests.jsonl"] {
        let source = Path::new("/sandbox").join(name);
        if source.exists()
            && let Err(error) = fs::copy(source, Path::new(ROOT).join(name))
        {
            result
                .cleanup_errors
                .push(format!("fixture diagnostic retention: {error}"));
        }
    }
    if let Err(error) = observed {
        result.status = RowStatus::Incomplete;
        result.reason = error.to_string();
    }
    if !result.cleanup_errors.is_empty() {
        result.status = RowStatus::Incomplete;
    }
    save_json(&Path::new(ROOT).join("row.json"), &result)?;
    Ok(())
}

#[derive(Serialize)]
struct HookObservation {
    event: Option<String>,
    session: Option<String>,
    codex_home: Option<String>,
    input: Value,
    context: BTreeMap<String, String>,
    started_ms: i64,
    completed_ms: i64,
    stdout: String,
    stderr: String,
    status: Option<i32>,
    timed_out: bool,
}

/// Preserve a genuine source hook's actual output while forwarding its unchanged native payload.
#[implements("FR-19430-AC-7")]
pub(super) fn hook_capture() -> Result<()> {
    let input = hook_input()?;
    let event: Value = serde_json::from_slice(&input)?;
    if event["hook_event_name"] == "Stop" {
        let session = event["session_id"]
            .as_str()
            .ok_or(Error::Input("actual Stop session missing"))?;
        let pane =
            std::env::var("HERDR_PANE_ID").map_err(|_| Error::Input("actual Stop pane missing"))?;
        let path = Path::new(ROOT).join("session-start-qualified.jsonl");
        let records: Vec<super::QualifiedSession> = if path.try_exists()? {
            super::read_bounded(&path, super::MAX_BODY)?
                .split(|byte| *byte == b'\n')
                .filter(|line| !line.is_empty())
                .map(serde_json::from_slice)
                .collect::<std::result::Result<_, _>>()?
        } else {
            Vec::new()
        };
        if !super::startup_qualified(session, &pane, &records)
            || Path::new(ROOT)
                .join("session-start-active.lock")
                .try_exists()?
        {
            let mut held = OpenOptions::new()
                .create(true)
                .append(true)
                .mode(0o600)
                .open(Path::new(ROOT).join("withheld-stop-hooks.jsonl"))?;
            super::write_jsonl(
                &mut held,
                &json!({"event":event,"pane":pane,"invoked":false,
                "reason":"exact SessionStart qualification is still absent"}),
            )?;
            return Err(Error::Assertion(
                "fixture Stop cannot supply missing SessionStart enrollment",
            ));
        }
    }
    capture_hook(
        "relay",
        "/usr/local/bin/agent-msg",
        &["hook", "codex"],
        &input,
    )
}

/// Run actual startup producers sequentially on the same native event and inherited context.
#[implements("FR-19430-AC-7")]
pub(super) fn session_start_capture() -> Result<()> {
    let input = hook_input()?;
    super::record_session_start(&input)?;
    let active = Path::new(ROOT).join("session-start-active.lock");
    private_write(&active, &input)?;
    let started = now_ms()?;
    super::ordered_session_hooks(&input, |stage, bytes| match stage {
        super::SessionHook::Herdr => capture_hook(
            "herdr",
            "/usr/bin/bash",
            &["/sandbox/.aidlc/codex/herdr-agent-state.sh", "session"],
            bytes,
        ),
        super::SessionHook::Relay => {
            capture_hook(
                "relay",
                "/usr/local/bin/agent-msg",
                &["hook", "codex"],
                bytes,
            )?;
            let event: Value = serde_json::from_slice(bytes)?;
            let session: relay_core::SessionId = event["session_id"]
                .as_str()
                .ok_or(Error::Input("actual startup session missing"))?
                .parse()?;
            let machine: relay_core::MachineName = std::env::var("IX_RELAY_MACHINE")
                .map_err(|_| Error::Input("actual startup machine missing"))?
                .parse()?;
            let url =
                std::env::var("IX_RELAY_URL").map_err(|_| Error::Input("startup Redis missing"))?;
            let prefix = std::env::var("IX_RELAY_PREFIX")
                .map_err(|_| Error::Input("startup prefix missing"))?;
            let mut relay = Relay::connect(&url, Duration::from_secs(2))?.with_prefix(prefix);
            let registration = relay
                .agent(&relay_core::AgentName::for_session(&machine, &session))?
                .ok_or(Error::Assertion(
                    "actual Relay SessionStart did not enroll its source",
                ))?;
            let pane =
                std::env::var("HERDR_PANE_ID").map_err(|_| Error::Input("startup pane missing"))?;
            if registration.kind != "codex"
                || registration.session_id.as_ref() != Some(&session)
                || registration.herdr_pane.as_ref().map(|id| id.as_str()) != Some(pane.as_str())
                || registration.full_address().is_none()
                || registration.last_seen_ms < started
            {
                return Err(Error::Assertion(
                    "actual startup enrollment is stale or belongs to another source",
                ));
            }
            let mut log = OpenOptions::new()
                .create(true)
                .append(true)
                .mode(0o600)
                .open(Path::new(ROOT).join("session-start-qualified.jsonl"))?;
            super::write_jsonl(
                &mut log,
                &super::QualifiedSession {
                    session_id: session,
                    pane: pane.parse()?,
                    transcript_path: PathBuf::from(
                        event["transcript_path"]
                            .as_str()
                            .ok_or(Error::Input("actual startup transcript missing"))?,
                    ),
                    registration,
                    started_ms: started,
                    completed_ms: now_ms()?,
                },
            )
        }
    })?;
    fs::remove_file(active)?;
    Ok(())
}

fn hook_input() -> Result<Vec<u8>> {
    if (std::env::var("IX_RELAY_NATIVE_MATRIX").ok().as_deref() != Some("1")
        && std::env::var("IX_RELAY_CONTROL_FIXTURE").ok().as_deref() != Some("1"))
        || std::env::var_os("HOME").is_none_or(|home| !Path::new(&home).starts_with("/sandbox"))
        || !Path::new(ROOT).is_dir()
    {
        return Err(Error::Input(
            "hook capture requires the owned native fixture actor",
        ));
    }
    let mut input = Vec::new();
    std::io::stdin()
        .take(64 * 1024 + 1)
        .read_to_end(&mut input)?;
    if input.len() > 64 * 1024 {
        return Err(Error::Input(
            "genuine fixture hook exceeds capture input bound",
        ));
    }
    Ok(input)
}

fn capture_hook(kind: &str, program: &str, args: &[&str], input: &[u8]) -> Result<()> {
    let event: Value = serde_json::from_slice(input)?;
    let started_ms = now_ms()?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| Error::Input("hook capture clock predates Unix epoch"))?
        .as_nanos();
    let (stdout, stdout_path) = private_output(&format!("{kind}-hook-{stamp}.stdout"))?;
    let (stderr, stderr_path) = private_output(&format!("{kind}-hook-{stamp}.stderr"))?;
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(stdout)
        .stderr(stderr)
        .spawn()?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or(Error::Assertion("real fixture hook stdin absent"))?;
    stdin.write_all(input)?;
    drop(stdin);
    let deadline = Instant::now() + Duration::from_secs(4);
    let (status, timed_out) = loop {
        if let Some(status) = child.try_wait()? {
            break (status, false);
        }
        if Instant::now() >= deadline {
            child.kill()?;
            break (child.wait()?, true);
        }
        thread::sleep(Duration::from_millis(10));
    };
    if fs::metadata(&stdout_path)?.len() > 512 * 1024
        || fs::metadata(&stderr_path)?.len() > 512 * 1024
    {
        return Err(Error::Assertion(
            "real fixture hook exceeds bounded output capture",
        ));
    }
    let stdout = fs::read(stdout_path)?;
    let stderr = fs::read(stderr_path)?;
    let context = [
        "HOME",
        "CODEX_HOME",
        "HERDR_ENV",
        "HERDR_SESSION",
        "HERDR_SOCKET_PATH",
        "HERDR_PANE_ID",
    ]
    .into_iter()
    .filter_map(|name| {
        std::env::var(name)
            .ok()
            .map(|value| (name.to_owned(), value))
    })
    .collect();
    let observation = HookObservation {
        event: event["hook_event_name"].as_str().map(str::to_owned),
        session: event["session_id"].as_str().map(str::to_owned),
        codex_home: std::env::var("CODEX_HOME").ok(),
        input: event.clone(),
        context,
        started_ms,
        completed_ms: now_ms()?,
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
        status: status.code(),
        timed_out,
    };
    let mut log = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(Path::new(ROOT).join(format!("actual-{kind}-hooks.jsonl")))?;
    serde_json::to_writer(&mut log, &observation)?;
    log.write_all(b"\n")?;
    log.flush()?;
    std::io::stdout().write_all(&stdout)?;
    std::io::stderr().write_all(&stderr)?;
    if timed_out {
        return Err(Error::Timeout(format!("real fixture {kind} hook")));
    }
    if !status.success() {
        return Err(Error::Command {
            name: format!("real fixture {kind} hook"),
            status: status.code(),
        });
    }
    Ok(())
}

fn row_inner(run_id: &str, observed: &mut NativeRow, processes: &mut Processes) -> Result<()> {
    fs::create_dir_all("/sandbox/home")?;
    private_write(
        Path::new("/sandbox/relay.toml"),
        b"[watcher]\ndelivery = \"herdr\"\n",
    )?;
    private_write(Path::new("/sandbox/herdr.toml"),b"onboarding = false\n[update]\nversion_check = false\nmanifest_check = false\n[session]\nresume_agents_on_restore = false\n")?;
    let url = std::env::var("IX_RELAY_URL").map_err(|_| Error::Input("matrix Redis URL absent"))?;
    let prefix =
        std::env::var("IX_RELAY_PREFIX").map_err(|_| Error::Input("matrix Redis prefix absent"))?;
    if !prefix.starts_with("factory-relay:") || !prefix.ends_with(&format!(":matrix:{run_id}:")) {
        return Err(Error::Input(
            "native tuple Redis prefix is outside its exact run",
        ));
    }
    let mut relay = Relay::connect(&url, Duration::from_secs(3))?.with_prefix(prefix);
    let fixture_id = run_id.to_owned();
    let fixture = thread::spawn(move || super::fixture(&fixture_id));
    let deadline = Instant::now() + Duration::from_secs(15);
    while !Path::new("/sandbox/fixture-ready").exists() {
        if fixture.is_finished() {
            return fixture
                .join()
                .map_err(|_| Error::Assertion("matrix model fixture panicked"))?;
        }
        if Instant::now() >= deadline {
            return Err(Error::Timeout("matrix synthetic model readiness".into()));
        }
        thread::sleep(Duration::from_millis(25));
    }
    let source_home = if observed.tuple.codex_home_set {
        PathBuf::from("/sandbox/native/source")
    } else {
        PathBuf::from("/sandbox/home/.codex")
    };
    let watcher_home = match observed.tuple.server {
        NativeServer::Shared => source_home.clone(),
        NativeServer::Private => PathBuf::from("/sandbox/native/watcher"),
    };
    observed.source_home = Some(source_home.clone());
    observed.watcher_home = Some(watcher_home.clone());
    let thread_id = seed(
        &source_home,
        observed.tuple.codex_home_set,
        run_id,
        observed.tuple.history,
        "source-seed",
    )?;
    observed.native_executed = true;
    observed.thread = Some(thread_id.clone());
    let other_thread = if watcher_home != source_home {
        Some(seed(
            &watcher_home,
            true,
            run_id,
            HistorySize::Small,
            "watcher-seed",
        )?)
    } else {
        None
    };
    processes
        .servers
        .push(start_server(&watcher_home, "shared-native-server")?);
    install_hooks(run_id, &source_home)?;
    processes.herdr = Some(launch_herdr(run_id, "private-herdr-server")?);
    start_source(
        run_id,
        &source_home,
        observed.tuple.codex_home_set,
        &thread_id,
        "initial",
    )?;
    let registration = genuine_registration(&mut relay, run_id, &thread_id)?;
    if registration.codex_home.as_ref() != Some(&source_home) {
        return Err(Error::Assertion(
            "genuine enrolled home differs from actual source home",
        ));
    }
    save_json(
        &Path::new(ROOT).join("genuine-registration.json"),
        &registration,
    )?;
    observed.original_registration = Some(registration.clone());
    let lane = registration
        .full_address()
        .ok_or(Error::Assertion("matrix source lost verified address"))?
        .to_string();
    let since = now_ms()?;
    super::submit_native_prompt(
        run_id,
        "matrix-ordinary-cli-send",
        &source_home,
        &format!("RELAY_SEND:{lane}"),
        Instant::now() + WAIT,
    )?;
    let pending = relay.peek_inbox(
        &registration.name,
        NonZeroUsize::new(2).ok_or(Error::Input("nonzero matrix inbox bound"))?,
    )?;
    if pending.messages.len() != 1 || !pending.rejected.is_empty() {
        return Err(Error::Assertion(
            "genuine native tuple CLI send did not queue exactly one original",
        ));
    }
    save_json(
        &Path::new(ROOT).join("ordinary-cli-original.json"),
        &pending.messages,
    )?;
    observed.original_message = pending.messages.first().map(|entry| entry.message.clone());
    let queued = receipt_snapshot(&mut relay, since)?;
    let originals: Vec<_> = queued
        .events
        .iter()
        .filter(|entry| {
            entry.event.outcome == ReceiptOutcome::Queued
                && entry.event.target == registration.name.as_str()
        })
        .collect();
    if let [original] = originals.as_slice() {
        observed.original_id = Some(original.event.original_id.clone());
    } else {
        return Err(Error::Assertion(
            "ordinary source original has no unique receipt identity",
        ));
    }
    let mut admitted = registration.clone();
    if !observed.tuple.registration_home_present {
        admitted.codex_home = None;
        relay.register(&admitted)?;
    }
    save_json(
        &Path::new(ROOT).join("intentional-admission-registration.json"),
        &admitted,
    )?;
    match observed.tuple.verification {
        Verification::Ok => {}
        Verification::Error => {
            let child = processes
                .herdr
                .as_mut()
                .ok_or(Error::Assertion("private Herdr child absent"))?;
            stop_child(child)?;
        }
        Verification::Slow => {
            let child = processes
                .herdr
                .as_ref()
                .ok_or(Error::Assertion("private Herdr child absent"))?;
            signal(child, Signal::SIGSTOP)?;
            processes.herdr_stopped = true;
        }
    }
    processes.watcher = Some(start_watcher(run_id, &watcher_home, "watcher-initial")?);
    let deadline = Instant::now() + Duration::from_secs(PROBE_SECONDS);
    let mut first = None;
    loop {
        capture_attempts(&mut observed.attempt_records)?;
        native_processes(&mut observed.process_observations)?;
        if first.is_none() && !observed.attempt_records.is_empty() {
            first = relay.agent(&registration.name)?;
        }
        let receipts = receipt_snapshot(&mut relay, since)?;
        let settled = receipts
            .events
            .iter()
            .any(|event| event.event.outcome == ReceiptOutcome::Acknowledged);
        observed.receipts = Some(receipts);
        if settled || Instant::now() >= deadline {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    if first.is_none() {
        first = relay.agent(&registration.name)?;
    }
    observed.first_admission_registration = first;
    processes.stop_watcher()?;
    let bound = observed.attempt_records.iter().all(|attempt| {
        attempt["lead"] == registration.name.as_str()
            && attempt["session"] == thread_id
            && attempt["home"] == source_home.to_string_lossy().as_ref()
            && attempt["client_message_id"]
                .as_str()
                .is_some_and(|id| !id.is_empty())
    });
    if !bound {
        observed.status = RowStatus::Failed;
        observed.reason =
            "retained native attempt changed the original recipient, session or home binding"
                .into();
        return Ok(());
    }
    if processes.herdr_stopped {
        signal(
            processes
                .herdr
                .as_ref()
                .ok_or(Error::Assertion("stopped Herdr child absent"))?,
            Signal::SIGCONT,
        )?;
        processes.herdr_stopped = false;
    }
    let mut original_history = read_history(&source_home, &thread_id, "original-history")?;
    observed.native_history_bytes = original_history.bytes;
    let native = matching_native_input(&original_history.items, &observed.attempt_records, run_id)?;
    observed.native_input = native.clone();
    let history_matches = match observed.tuple.history {
        HistorySize::Small => original_history.bytes < 1024 * 1024,
        HistorySize::Large => original_history.bytes > 1024 * 1024,
    };
    let legacy_sustained = observed.tuple.registration_home_present
        || observed
            .first_admission_registration
            .as_ref()
            .is_some_and(|entry| entry.codex_home.is_none());
    let restart_sustained = restart(
        run_id,
        &source_home,
        &watcher_home,
        &thread_id,
        &registration,
        observed,
        processes,
        &mut relay,
        since,
    )?;
    original_history = read_history(&source_home, &thread_id, "original-history-after-restart")?;
    let after = matching_native_input(&original_history.items, &observed.attempt_records, run_id)?;
    if after != native {
        observed.status = RowStatus::Failed;
        observed.reason = "native restart changed the original attributed input".into();
        return Ok(());
    }
    let other_empty = if let Some(other_thread) = other_thread {
        let other = read_history(&watcher_home, &other_thread, "other-home-history")?;
        !other
            .items
            .iter()
            .any(|item| item.to_string().contains(&format!("RELAY_PROBE:{run_id}")))
    } else {
        true
    };
    let private_server_observed = observed.tuple.server == NativeServer::Shared
        || observed.process_observations.iter().any(|process| {
            process["codex_home"] == source_home.to_string_lossy().as_ref()
                && process["args"]
                    .as_array()
                    .is_some_and(|args| args.iter().any(|arg| arg == "app-server"))
        });
    // A refused verification has no native admission and therefore does not require a server start.
    let route_observed = observed.tuple.verification != Verification::Ok || private_server_observed;
    observed.axes_sustained =
        history_matches && legacy_sustained && restart_sustained && other_empty && route_observed;
    save_json(
        &Path::new(ROOT).join("native-process-observations.json"),
        &observed.process_observations,
    )?;
    observed.final_registration = relay.agent(&registration.name)?;
    let acknowledged = observed.receipts.as_ref().is_some_and(|receipts| {
        receipts.events.iter().any(|entry| {
            entry.event.outcome == ReceiptOutcome::Acknowledged
                && observed.original_id.as_deref() == Some(entry.event.original_id.as_str())
        })
    });
    let hook_consumed = observed.receipts.as_ref().is_some_and(|receipts| {
        receipts.events.iter().any(|entry| {
            observed.original_id.as_deref() == Some(entry.event.original_id.as_str())
                && entry.event.outcome == ReceiptOutcome::Delivered
                && entry.event.evidence == Some(relay_core::receipts::DeliveryEvidence::HookStdout)
        })
    });
    if hook_consumed && acknowledged {
        if observed
            .original_message
            .as_ref()
            .is_some_and(|message| message.assignment.is_some())
        {
            observed.status = RowStatus::Failed;
            observed.reason="managed stamped original was consumed through HookStdout; retained exact original, attempt, registration and hook evidence requires immediate disposition".into();
        } else {
            observed.status = RowStatus::AlternateRoute;
            observed.reason="ordinary original was delivered through genuine HookStdout during source resume; no native-client consumption is claimed".into();
        }
        return Ok(());
    }
    match (observed.tuple.verification, native.is_some(), acknowledged) {
        (Verification::Ok, true, true) => {
            observed.status = RowStatus::Consumed;
            observed.reason =
                "real native input joined to retained original client ID and acknowledgement"
                    .into();
        }
        (Verification::Error | Verification::Slow, false, false) => {
            let inbox = relay.inbox_len(&registration.name)?;
            if inbox != 1 {
                observed.status = RowStatus::Incomplete;
                observed.reason =
                    "unavailable verifier did not leave the exact original in Inbox".into();
            } else {
                observed.status = RowStatus::Refused;
                observed.reason =
                    "actual stopped/suspended private Herdr verifier retained the unsent original"
                        .into();
            }
        }
        (_, true, _) => {
            observed.status = RowStatus::Failed;
            observed.reason =
                "native input appeared outside the required verified/acknowledged disposition"
                    .into();
        }
        _ => {
            observed.status = RowStatus::Incomplete;
            observed.reason="real native route did not establish attributed consumption within the bounded probe".into();
        }
    }
    if !observed.axes_sustained {
        observed.status = RowStatus::Incomplete;
        observed.reason.push_str("; one or more requested axes were not sustained (see actual registration/history/restart evidence)");
    }
    Ok(())
}

#[allow(
    clippy::too_many_arguments,
    reason = "the restart cut retains explicit original and current native bindings"
)]
fn restart(
    run_id: &str,
    source_home: &Path,
    watcher_home: &Path,
    thread_id: &str,
    registration: &Registration,
    observed: &mut NativeRow,
    processes: &mut Processes,
    relay: &mut Relay,
    since: i64,
) -> Result<bool> {
    let mut current_home = source_home.to_path_buf();
    let provider_exited = processes
        .herdr
        .as_mut()
        .ok_or(Error::Assertion("matrix Herdr process missing"))?
        .try_wait()?
        .is_some();
    if provider_exited || observed.tuple.restart_home == RestartHome::Changed {
        stop_native_home(source_home)?;
        for child in &mut processes.servers {
            stop_child(child)?;
        }
        processes.servers.clear();
        if provider_exited {
            processes.herdr = Some(launch_herdr(run_id, "private-herdr-restarted")?);
        }
        if observed.tuple.restart_home == RestartHome::Changed {
            current_home = if observed.tuple.codex_home_set {
                PathBuf::from("/sandbox/native/changed")
            } else {
                PathBuf::from("/sandbox/changed-user/.codex")
            };
            copy_quiescent_home(source_home, &current_home)?;
        }
        start_source(
            run_id,
            &current_home,
            observed.tuple.codex_home_set,
            thread_id,
            "restarted",
        )?;
        let changed = genuine_registration(relay, run_id, thread_id)?;
        if changed.codex_home.as_ref() != Some(&current_home) {
            return Ok(false);
        }
        observed.restart_observations.insert(
            "changed_registration".into(),
            serde_json::to_value(changed)?,
        );
        processes.servers.push(start_server(
            watcher_home,
            "shared-native-server-after-restart",
        )?);
    }
    match observed.tuple.verification {
        Verification::Ok => {}
        Verification::Error => stop_child(
            processes
                .herdr
                .as_mut()
                .ok_or(Error::Assertion("restarted Herdr process missing"))?,
        )?,
        Verification::Slow => {
            signal(
                processes
                    .herdr
                    .as_ref()
                    .ok_or(Error::Assertion("restarted Herdr process missing"))?,
                Signal::SIGSTOP,
            )?;
            processes.herdr_stopped = true;
        }
    }
    processes.watcher = Some(start_watcher(run_id, watcher_home, "watcher-restarted")?);
    thread::sleep(Duration::from_secs(3));
    capture_attempts(&mut observed.attempt_records)?;
    native_processes(&mut observed.process_observations)?;
    processes.stop_watcher()?;
    if processes.herdr_stopped {
        signal(
            processes.herdr.as_ref().ok_or(Error::Assertion(
                "suspended restarted Herdr process missing",
            ))?,
            Signal::SIGCONT,
        )?;
        processes.herdr_stopped = false;
    }
    observed.receipts = Some(receipt_snapshot(relay, since)?);
    observed
        .restart_observations
        .insert("current_home".into(), serde_json::to_value(&current_home)?);
    observed
        .restart_observations
        .insert("original_queue".into(), json!(registration.name));
    if current_home != source_home {
        let replacement = read_history(&current_home, thread_id, "replacement-home-history")?;
        let initial = observed
            .native_input
            .as_ref()
            .and_then(|item| item["clientId"].as_str());
        let originals: Vec<_> = replacement
            .items
            .iter()
            .filter(|item| {
                item["type"] == "userMessage"
                    && item.to_string().contains(&format!("RELAY_PROBE:{run_id}"))
            })
            .collect();
        let baseline = usize::from(initial.is_some());
        let newly_applied = originals.len() > baseline
            || originals
                .iter()
                .any(|item| item["clientId"].as_str() != initial);
        observed.restart_observations.insert(
            "replacement_has_new_original_application".into(),
            json!(newly_applied),
        );
        if newly_applied {
            return Ok(false);
        }
    }
    Ok(true)
}

fn stop_native_home(home: &Path) -> Result<()> {
    let mut observations = Vec::new();
    native_processes(&mut observations)?;
    let matching: Vec<u32> = observations
        .iter()
        .filter(|process| {
            process["codex_home"].as_str() == Some(home.to_string_lossy().as_ref())
                || (process["codex_home"].is_null()
                    && home
                        .parent()
                        .is_some_and(|parent| process["home"] == parent.to_string_lossy().as_ref()))
        })
        .filter_map(|process| {
            process["pid"]
                .as_u64()
                .and_then(|pid| u32::try_from(pid).ok())
        })
        .collect();
    save_json(
        &Path::new(ROOT).join("restart-quiesced-native-processes.json"),
        &json!({"home":home,"processes":observations,"terminated_pids":matching}),
    )?;
    for pid in &matching {
        let pid = i32::try_from(*pid).map_err(|_| Error::Input("native source PID overflow"))?;
        if let Err(error) = kill(Pid::from_raw(pid), Signal::SIGTERM)
            && error != nix::errno::Errno::ESRCH
        {
            return Err(std::io::Error::from(error).into());
        }
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let mut live = Vec::new();
        native_processes(&mut live)?;
        if !live.iter().any(|process| {
            process["pid"]
                .as_u64()
                .is_some_and(|pid| matching.iter().any(|known| u64::from(*known) == pid))
        }) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(Error::Timeout(
                "exact source processes did not quiesce before native home copy".into(),
            ));
        }
        thread::sleep(Duration::from_millis(25));
    }
}

fn copy_quiescent_home(source: &Path, target: &Path) -> Result<()> {
    if target.exists() {
        return Err(Error::Input("changed native home already exists"));
    }
    fs::create_dir_all(target)?;
    fn copy(source: &Path, target: &Path, depth: usize) -> Result<()> {
        if depth > 16 {
            return Err(Error::Input("native home exceeds bounded copy depth"));
        }
        for (count, entry) in fs::read_dir(source)?.enumerate() {
            if count >= 2048 {
                return Err(Error::Input("native home exceeds bounded copy entries"));
            }
            let entry = entry?;
            let kind = entry.file_type()?;
            let next = target.join(entry.file_name());
            let name = entry.file_name();
            let name = name.to_string_lossy();
            // A new home receives genuine historical records, never the original
            // queue, live listener aliases, or their journals and locks.
            if name == "app-server-control" || name.starts_with("queue_") {
                continue;
            }
            if kind.is_dir() {
                fs::create_dir(&next)?;
                copy(&entry.path(), &next, depth + 1)?;
            } else if kind.is_file() {
                fs::copy(entry.path(), next)?;
            } else if !kind.is_socket() {
                return Err(Error::Input(
                    "native home contains an unsupported linked or special file",
                ));
            }
        }
        Ok(())
    }
    copy(source, target, 0)
}

pub(super) struct NativeRpc {
    child: Child,
    input: Option<ChildStdin>,
    lines: Receiver<std::io::Result<Vec<u8>>>,
    reader: Option<thread::JoinHandle<()>>,
    trace: File,
    next: u64,
}

impl NativeRpc {
    fn start(home: &Path, name: &str) -> Result<Self> {
        let mut command = codex_command(home, true);
        command.args(["app-server", "--stdio"]);
        let (stderr, _) = private_output(&format!("{name}.native-server.stderr"))?;
        let (trace, _) = private_output(&format!("{name}.native-rpc.jsonl"))?;
        Self::start_command(command, stderr, trace)
    }

    pub(super) fn start_command(mut command: Command, stderr: File, trace: File) -> Result<Self> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(stderr)
            .spawn()?;
        let input = child
            .stdin
            .take()
            .ok_or(Error::Assertion("native diagnostic stdin absent"))?;
        let output = child
            .stdout
            .take()
            .ok_or(Error::Assertion("native diagnostic stdout absent"))?;
        let (send, lines) = mpsc::sync_channel(32);
        let reader = thread::spawn(move || {
            let mut output = BufReader::new(output);
            loop {
                let mut line = Vec::new();
                let result = output
                    .by_ref()
                    .take(u64::try_from(MAX_NATIVE_LINE + 1).unwrap_or(u64::MAX))
                    .read_until(b'\n', &mut line);
                match result {
                    Ok(0) => break,
                    Ok(_) if line.len() <= MAX_NATIVE_LINE => {
                        if send.try_send(Ok(line)).is_err() {
                            break;
                        }
                    }
                    Ok(_) => {
                        let _ = send.try_send(Err(std::io::Error::other(
                            "native JSONL exceeded diagnostic bound",
                        )));
                        break;
                    }
                    Err(error) => {
                        let _ = send.try_send(Err(error));
                        break;
                    }
                }
            }
        });
        let mut rpc = Self {
            child,
            input: Some(input),
            lines,
            reader: Some(reader),
            trace,
            next: 0,
        };
        let initialized=rpc.call("initialize",json!({"clientInfo":{"name":"relay_native_qualification","title":"Relay qualification","version":"1"},"capabilities":{"experimentalApi":true}}))
            .and_then(|_|rpc.write(&json!({"method":"initialized","params":{}})));
        if let Err(error) = initialized {
            let _cleanup = rpc.stop();
            return Err(error);
        }
        Ok(rpc)
    }
    fn write(&mut self, value: &Value) -> Result<()> {
        serde_json::to_writer(
            &mut self.trace,
            &json!({"direction":"request","value":value}),
        )?;
        self.trace.write_all(b"\n")?;
        let input = self
            .input
            .as_mut()
            .ok_or(Error::Assertion("native diagnostic input closed"))?;
        serde_json::to_writer(&mut *input, value)?;
        input.write_all(b"\n")?;
        input.flush()?;
        Ok(())
    }
    pub(super) fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.next = self
            .next
            .checked_add(1)
            .ok_or(Error::Input("native request ID overflow"))?;
        let id = self.next;
        self.write(&json!({"id":id,"method":method,"params":params}))?;
        let deadline = Instant::now() + Duration::from_secs(15);
        for _ in 0..1024 {
            let bytes = self.receive_line(method, deadline)?;
            let value: Value = serde_json::from_slice(&bytes)?;
            serde_json::to_writer(
                &mut self.trace,
                &json!({"direction":"response","value":value}),
            )?;
            self.trace.write_all(b"\n")?;
            self.trace.flush()?;
            if value["id"] == id {
                if value.get("error").is_some() {
                    return Err(Error::Assertion(
                        "stock native diagnostic request was refused; see native RPC artifact",
                    ));
                }
                return value
                    .get("result")
                    .cloned()
                    .ok_or(Error::Assertion("stock native diagnostic omitted result"));
            }
        }
        Err(Error::Assertion(
            "native diagnostic notification bound exceeded",
        ))
    }

    fn receive_line(&mut self, method: &str, deadline: Instant) -> Result<Vec<u8>> {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or_else(|| Error::Timeout(format!("native {method}")))?;
        match self.lines.recv_timeout(remaining) {
            Ok(line) => Ok(line?),
            Err(RecvTimeoutError::Timeout) => Err(Error::Timeout(format!("native {method}"))),
            Err(RecvTimeoutError::Disconnected) => {
                let status = self.child.try_wait()?;
                Err(Error::NativeRpcClosed {
                    method: method.into(),
                    child_exited: status.is_some(),
                    exit_code: status.and_then(|status| status.code()),
                })
            }
        }
    }

    pub(super) fn stop(&mut self) -> Result<()> {
        self.input.take();
        stop_child(&mut self.child)?;
        if let Some(reader) = self.reader.take() {
            reader
                .join()
                .map_err(|_| Error::Assertion("native diagnostic reader panicked"))?;
        }
        Ok(())
    }
}

struct NativeHistory {
    bytes: usize,
    items: Vec<Value>,
}

fn read_history(home: &Path, thread_id: &str, name: &str) -> Result<NativeHistory> {
    let mut rpc = NativeRpc::start(home, name)?;
    let result = (|| {
        rpc.call("thread/read", json!({"threadId":thread_id}))?;
        let mut cursor = None::<String>;
        let mut items = Vec::new();
        let mut bytes = 0usize;
        let mut complete = false;
        for _ in 0..MAX_NATIVE_PAGES {
            let page = rpc.call(
                "thread/turns/list",
                json!({"threadId":thread_id,"limit":1,"itemsView":"summary","cursor":cursor}),
            )?;
            let turns = page["data"]
                .as_array()
                .ok_or(Error::Assertion("native turns page omitted data"))?;
            for turn in turns {
                let turn_id = turn["id"]
                    .as_str()
                    .ok_or(Error::Assertion("native turn omitted ID"))?;
                let mut item_cursor = None::<String>;
                let mut turn_complete = false;
                for _ in 0..MAX_NATIVE_PAGES {
                    let page=rpc.call("thread/items/list",json!({"threadId":thread_id,"turnId":turn_id,"limit":16,"cursor":item_cursor}))?;
                    for item in page["data"]
                        .as_array()
                        .ok_or(Error::Assertion("native items page omitted data"))?
                    {
                        let item = item
                            .get("item")
                            .ok_or(Error::Assertion("native item row omitted item"))?
                            .clone();
                        bytes = bytes
                            .checked_add(serde_json::to_vec(&item)?.len())
                            .ok_or(Error::Input("native history byte count overflow"))?;
                        if bytes > 16 * 1024 * 1024 {
                            return Err(Error::Input(
                                "native tuple history exceeds diagnostic total bound",
                            ));
                        }
                        items.push(item);
                    }
                    item_cursor = page["nextCursor"].as_str().map(str::to_owned);
                    if item_cursor.is_none() {
                        turn_complete = true;
                        break;
                    }
                }
                if !turn_complete {
                    return Err(Error::Assertion("native item pagination did not finish"));
                }
            }
            cursor = page["nextCursor"].as_str().map(str::to_owned);
            if cursor.is_none() {
                complete = true;
                break;
            }
        }
        if !complete {
            return Err(Error::Assertion("native turn pagination did not finish"));
        }
        save_json(
            &Path::new(ROOT).join(format!("{name}.items.json")),
            &json!({"home":home,"thread":thread_id,"native_bytes":bytes,"items":items}),
        )?;
        Ok::<_, Error>(NativeHistory { bytes, items })
    })();
    let stopped = rpc.stop();
    result.and_then(|history| stopped.map(|()| history))
}

fn matching_native_input(
    items: &[Value],
    attempts: &[Value],
    run_id: &str,
) -> Result<Option<Value>> {
    let clients: BTreeSet<_> = attempts
        .iter()
        .filter_map(|attempt| attempt["client_message_id"].as_str())
        .collect();
    let matches: Vec<_> = items
        .iter()
        .filter(|item| {
            item["type"] == "userMessage"
                && item["clientId"]
                    .as_str()
                    .is_some_and(|client| clients.contains(client))
                && item["id"].as_str().is_some_and(|id| !id.is_empty())
                && item.to_string().contains(&format!("RELAY_PROBE:{run_id}"))
        })
        .collect();
    match matches.as_slice() {
        [] => Ok(None),
        [item] => Ok(Some((*item).clone())),
        _ => Err(Error::Assertion(
            "original native client appeared in more than one real user input",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ix_trace_rs::trace;
    use std::collections::BTreeSet;

    fn exited_native_rpc(lines: Receiver<std::io::Result<Vec<u8>>>) -> NativeRpc {
        let mut child = Command::new("/usr/bin/false")
            .env_clear()
            .spawn()
            .expect("non-model child");
        assert_eq!(child.wait().expect("reap child").code(), Some(1));
        NativeRpc {
            child,
            input: None,
            lines,
            reader: None,
            trace: tempfile::tempfile().expect("private trace"),
            next: 0,
        }
    }

    #[test]
    #[trace("FR-19430-AC-4")]
    fn native_rpc_closed_channel_reports_child_exit_without_deadline_claim() {
        let (send, lines) = mpsc::sync_channel(1);
        drop(send);
        let mut rpc = exited_native_rpc(lines);
        let result = rpc.receive_line("initialize", Instant::now() + Duration::from_secs(15));
        assert!(matches!(result, Err(Error::NativeRpcClosed {
            method, child_exited: true, exit_code: Some(1),
        }) if method == "initialize"));
    }

    #[test]
    #[trace("FR-19430-AC-4")]
    fn native_rpc_expired_deadline_still_refuses_without_wait_extension() {
        let (_send, lines) = mpsc::sync_channel(1);
        let mut rpc = exited_native_rpc(lines);
        assert!(matches!(
            rpc.receive_line("initialize", Instant::now()),
            Err(Error::Timeout(method)) if method == "native initialize"
        ));
    }

    #[test]
    #[trace("FR-082-AC-2")]
    fn native_matrix_enumerates_exactly_the_96_unique_linux_requests() {
        let rows = tuples();
        assert_eq!(rows.len(), 96);
        let unique: BTreeSet<_> = rows
            .iter()
            .filter_map(|tuple| serde_json::to_string(tuple).ok())
            .collect();
        assert_eq!(unique.len(), 96);
        assert_eq!(
            rows.iter()
                .filter(|row| row.verification == Verification::Slow)
                .count(),
            32
        );
        assert!(
            rows.iter()
                .enumerate()
                .all(|(index, _)| super::super::safe_name(&row_id("q1465abc", index), 12))
        );
    }

    #[test]
    #[trace("FR-075-AC-3")]
    fn native_consumption_requires_the_retained_attempt_client_and_rejects_duplicate_inputs() {
        let item = json!({"type":"userMessage","id":"actual-native-item","clientId":"client-a","content":[{"type":"text","text":"RELAY_PROBE:m00q1"}]});
        let attempt = json!({"client_message_id":"client-a"});
        assert!(matches!(
            matching_native_input(std::slice::from_ref(&item), &[], "m00q1"),
            Ok(None)
        ));
        assert!(matches!(
            matching_native_input(
                std::slice::from_ref(&item),
                std::slice::from_ref(&attempt),
                "m00q1"
            ),
            Ok(Some(_))
        ));
        assert!(matching_native_input(&[item.clone(), item], &[attempt], "m00q1").is_err());
    }
}
