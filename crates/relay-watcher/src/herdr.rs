//! The slice of herdr's CLI `relay-watcher` needs, behind a trait.
//!
//! [`RealHerdr`] shells out to the real `herdr` binary via `herdr_cli`. A fake
//! implementing [`Herdr`] lets `watch`'s delivery decision be unit-tested
//! without a live herdr session.
//!
//! The process-running and JSON-envelope plumbing (typed errors, run with a
//! timeout and kill) lives in `herdr-cli`, shared with `agent-msg`'s own
//! `Herdr` trait for the different slice of commands it needs. This module
//! keeps only what's specific to `relay-watcher`: which three herdr commands
//! it calls, and how to decode their results. Typing a batch in is the
//! [`Deliverer`] seam ([`crate::deliver`]), which [`RealHerdr`] implements.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

pub use herdr_cli::ProcessError;
use ix_trace_rs::implements;
use relay_core::native_operation::{
    NATIVE_DIAGNOSTIC_DETAIL_BYTES, NATIVE_DIAGNOSTIC_STREAM_BYTES, NativeDiagnosticOutput,
    NativeFailureCategory, NativeFailureDiagnostic,
};
use relay_core::{Address, MachineName, PaneId, Place, SessionId};
use relay_ops::{
    find::{AgentGetResult as GetResult, MachineView},
    herdr_check::HerdrCheck,
    work::WorkObservation,
};

use crate::deliver::{DeliverError, Deliverer};

pub(crate) mod codex_home;
mod composer;
pub use composer::Composer;

/// How long to wait for one `herdr` invocation before killing it and
/// reporting [`herdr_cli::ProcessError::Timeout`]. A hung herdr call would
/// otherwise block every other lead this process watches, forever.
const HERDR_CALL_TIMEOUT: Duration = Duration::from_secs(10);

/// A lead's state as herdr's `agent_status` reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentStatus {
    /// Ready for input; the agent has not produced output since its last turn.
    Idle,
    /// Ready for input; the agent finished a turn and is waiting.
    Done,
    /// Mid-turn.
    Working,
    /// Waiting on an approval or question dialog.
    Blocked,
    /// Present but herdr could not classify it confidently.
    Unknown,
}

impl AgentStatus {
    fn parse(raw: &str) -> Self {
        match raw {
            "idle" => Self::Idle,
            "done" => Self::Done,
            "working" => Self::Working,
            "blocked" => Self::Blocked,
            // A future herdr version could add a status we don't know yet;
            // treat it like `unknown` rather than fail the tick.
            _ => Self::Unknown,
        }
    }
}

/// What `herdr agent get` reported for one pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentGet {
    /// The lead's current state.
    pub status: AgentStatus,
    /// herdr's monotonic counter for this pane; bumps on every state change.
    /// Used to detect a lead starting a turn between the readiness check and
    /// the prompt.
    pub state_change_seq: u64,
    /// The harness session id occupying the pane right now
    /// (`agent_session.value`; for Claude this equals the hook's
    /// `session_id`), when herdr reports one. Compared against the
    /// registration's own `session_id` before typing anything in, so a pane
    /// whose agent was restarted under a stale registration is never typed
    /// into (AGE-2013's PR review, finding 4).
    pub session_id: Option<SessionId>,
}

/// What one read of herdr's layout shows for this machine.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Layout {
    /// The place of every live agent whose workspace and tab herdr named.
    pub places: HashMap<PaneId, Place>,
    /// Every pane herdr lists an agent in, with the session its harness reported
    /// (`None`: none yet).
    pub sessions: HashMap<PaneId, Option<SessionId>>,
    /// The whole read, for the metrics snapshot (FR-045): the same herdr answer
    /// the two maps above come from, so publishing it costs no herdr call.
    /// `None` from an implementation with no real herdr behind it.
    pub view: Option<MachineView>,
}

/// Reads herdr's layout through `runner`: the [`Layout`] and how many list
/// entries this binary could not decode and left out. The one place herdr's three
/// listings become a [`Layout`], so a test can replay a real herdr's output
/// through the same code the watcher runs.
pub(crate) fn read_layout(
    runner: impl herdr_cli::ProcessRunner,
    machine: &MachineName,
    timeout: Duration,
) -> Result<(Layout, usize), ProcessError> {
    let view = relay_ops::find::gather_machine_view(
        &relay_ops::find::RealFindHerdr::with_runner(runner),
        None,
        machine,
        timeout,
    )?;
    Ok((
        Layout {
            places: relay_ops::find::places(&view),
            sessions: relay_ops::find::sessions(&view),
            view: Some(view.clone()),
        },
        view.dropped,
    ))
}

/// The herdr operations `relay-watcher` needs.
pub trait Herdr {
    /// Whether the operator explicitly disabled inbox sockets for this watcher.
    /// This is route evidence, not a substitute for session ownership.
    fn forced_herdr_delivery(&self) -> bool {
        false
    }
    /// Actual local source capability, absent for layout-only adapters.
    fn directory_owner(
        &self,
        _policy: &relay_core::directory::Policy,
    ) -> Option<Arc<dyn relay_core::directory_observation::DirectoryObservationOwner>> {
        None
    }
    /// One exact source read for this admitted observation attempt.
    fn acquire_directory(
        &self,
        attempt: &relay_core::directory_observation::ObservationAttempt,
    ) -> crate::directory_source::Acquisition {
        crate::directory_source::Acquisition {
            layout: self.layout(&attempt.local.host),
            source: None,
        }
    }
    /// Whether this adapter supplies complete topology for directory publication.
    /// Delivery-only adapters must not allocate observation fences or renew leases.
    fn directory_observations(&self) -> bool {
        false
    }
    /// Reads a pane's agent state. `Ok(None)` means herdr reports no agent in
    /// that pane (exited, replaced, or never one there).
    fn get(&self, pane: &PaneId) -> Result<Option<AgentGet>, ProcessError>;
    /// [`Herdr::get`] as a job for another thread. The default reads the pane now.
    fn get_job(&self, pane: &PaneId) -> PaneJob {
        let read = self.get(pane);
        Box::new(move || read)
    }
    /// Verifies the current Codex process and session of a pane and names the home that
    /// process works in, or `None` when this host cannot tell. A registration that names a
    /// home is still delivered through that home only.
    fn codex_home(
        &self,
        _pane: &PaneId,
        _session: &SessionId,
    ) -> Result<Option<PathBuf>, DeliverError> {
        Err(DeliverError::Deferred(
            "Codex recovery cannot verify the current foreground process".into(),
        ))
    }
    /// [`Herdr::codex_home`] as a job for another thread. The default reads it now.
    fn codex_home_job(&self, pane: &PaneId, session: &SessionId) -> HomeJob {
        let home = self.codex_home(pane, session);
        Box::new(move || home)
    }
    /// Shows a desktop notification so the operator notices something needs them.
    fn notify(&self, title: &str, body: &str) -> Result<(), ProcessError>;
    /// Where every live agent on this machine sits and which session it hosts,
    /// keyed by pane id, so the watcher can keep registered
    /// `server:workspace[:tab[:pane]]` addresses true and follow a session to the pane
    /// it moved to. The default reports none: an implementation that cannot say
    /// leaves every registration as it is.
    fn layout(&self, _machine: &MachineName) -> Result<Layout, ProcessError> {
        Ok(Layout::default())
    }
    /// Fresh local work observation for a declared resumed lead awaiting its
    /// native Herdr session report. A consumer must separately verify the lease.
    fn codex_resume(&self, _lane: &Address, _machine: &MachineName) -> Option<WorkObservation> {
        None
    }
    /// Whether `session` is known, apart from anything herdr answers, to be held by a
    /// live process that receives through its inbox socket or waits for it. Asked only
    /// while herdr's answer cannot be relied on. The default knows of none.
    fn session_alive(&self, _session: &relay_core::SessionId) -> bool {
        false
    }
    /// Whether this herdr is a version, and answers in a shape, ix-relay can
    /// work with (FR-036). The default does not look: an implementation with no
    /// real herdr behind it has nothing to check.
    fn check(&self) -> HerdrCheck {
        HerdrCheck::NotChecked
    }
    /// The check as a job the caller may run on another thread, so a hung herdr
    /// costs the watcher's loop nothing. The default runs [`Herdr::check`] now
    /// and hands back its answer: right for an implementation with no real herdr.
    fn check_job(&self) -> CheckJob {
        let found = self.check();
        Box::new(move || found)
    }
    /// Whether a herdr call's output failed to decode since this was last asked,
    /// clearing the answer: the cue to run [`Herdr::check`] again. The default
    /// has no herdr to fail.
    fn take_decode_failure(&self) -> bool {
        false
    }
    /// How many entries of herdr's last layout listing this binary could not
    /// decode (see [`Herdr::layout`]): a typed count, not a log line, for the
    /// watcher to report once per episode. The default has no herdr to drop any.
    fn dropped_entries(&self) -> usize {
        0
    }
}

/// A herdr check to run off the watcher's loop.
pub type CheckJob = Box<dyn FnOnce() -> HerdrCheck + Send>;

/// A read of one pane to run off the watcher's loop.
pub type PaneJob = Box<dyn FnOnce() -> Result<Option<AgentGet>, ProcessError> + Send>;

/// A read of the Codex home of a pane's process, to run off the watcher's loop.
pub type HomeJob = Box<dyn FnOnce() -> Result<Option<PathBuf>, DeliverError> + Send>;

/// The calls that put an order into the running turn of one Codex terminal, for a thread
/// of their own.
pub trait OrderPane: Send {
    /// The pane's agent state, as [`Herdr::get`] gives it.
    ///
    /// # Errors
    ///
    /// As [`Herdr::get`].
    fn state(&self) -> Result<Option<AgentGet>, ProcessError>;
    /// What the input line of the terminal holds.
    fn composer(&self) -> Composer;
    /// Types `text` and submits it.
    ///
    /// # Errors
    ///
    /// As [`Deliverer::deliver`].
    fn type_order(&self, text: &str) -> Result<(), DeliverError>;
}

/// How long each look at a pane before an order is typed may take: what it shows must
/// still be true when the order is typed.
const ORDER_CALL_TIMEOUT: Duration = Duration::from_secs(2);

/// How long each herdr call of the version and shape check may take. Shorter
/// than [`HERDR_CALL_TIMEOUT`]: the check makes up to three, and runs on the
/// watcher's own thread.
const CHECK_CALL_TIMEOUT: Duration = Duration::from_secs(5);

/// How long the whole check may take: it runs on its own thread, so this only
/// bounds how long a hung herdr keeps a check outstanding.
const CHECK_BUDGET: Duration = Duration::from_secs(10);

/// Shells out to the real `herdr` binary on `PATH`. Clones share what they have
/// noticed: the watcher's delivery side and its check side are one herdr.
#[derive(Debug, Clone, Default)]
pub struct RealHerdr {
    source: Arc<crate::directory_source::LocalDirectorySource>,
    /// Set when a call's output did not decode; read by [`Herdr::take_decode_failure`].
    decode_failed: Arc<AtomicBool>,
    /// The entries the last layout listing dropped; read by [`Herdr::dropped_entries`].
    dropped: Arc<AtomicUsize>,
}

impl RealHerdr {
    /// `result`, after remembering that a call's output did not decode, for the
    /// herdr check to re-run on.
    fn note_if_undecodable<T>(&self, result: Result<T, ProcessError>) -> Result<T, ProcessError> {
        if matches!(result, Err(ProcessError::BadOutput { .. })) {
            self.decode_failed.store(true, Ordering::Relaxed);
        }
        result
    }

    fn pane_state(
        &self,
        result: Result<GetResult, ProcessError>,
    ) -> Result<Option<AgentGet>, ProcessError> {
        match self.note_if_undecodable(result) {
            Ok(GetResult { agent }) => Ok(Some(AgentGet {
                status: AgentStatus::parse(&agent.agent_status),
                state_change_seq: agent.state_change_seq,
                // A value that is not a session id cannot be the registered one.
                session_id: agent.agent_session.and_then(|s| s.session_id()),
            })),
            Err(ProcessError::Reported { code, .. }) if code == AGENT_NOT_FOUND => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// herdr's code for "no agent in that pane" (`herdr agent get`). Reported as
/// `Ok(None)`, not an error, per AGE-2013: it means skip the lead, not fail
/// the tick.
const AGENT_NOT_FOUND: &str = "agent_not_found";

impl Herdr for RealHerdr {
    fn directory_owner(
        &self,
        policy: &relay_core::directory::Policy,
    ) -> Option<Arc<dyn relay_core::directory_observation::DirectoryObservationOwner>> {
        self.source.bind(policy);
        Some(self.source.clone())
    }
    fn acquire_directory(
        &self,
        attempt: &relay_core::directory_observation::ObservationAttempt,
    ) -> crate::directory_source::Acquisition {
        let result = self.layout(&attempt.local.host);
        self.source.capture(
            attempt,
            result,
            Err(crate::directory_source::native_coverage_unknown(
                &attempt.subject,
            )),
        )
    }
    fn directory_observations(&self) -> bool {
        true
    }
    fn get(&self, pane: &PaneId) -> Result<Option<AgentGet>, ProcessError> {
        let result = herdr_cli::call::<GetResult>(
            &herdr_cli::RealProcessRunner,
            "herdr",
            &["agent", "get", pane.as_str()],
            HERDR_CALL_TIMEOUT,
        );
        self.pane_state(result)
    }

    fn get_job(&self, pane: &PaneId) -> PaneJob {
        let (herdr, pane) = (self.clone(), pane.clone());
        Box::new(move || herdr.get(&pane))
    }

    fn codex_home_job(&self, pane: &PaneId, session: &SessionId) -> HomeJob {
        let (herdr, pane, session) = (self.clone(), pane.clone(), session.clone());
        Box::new(move || herdr.codex_home(&pane, &session))
    }

    #[implements("FR-075-AC-10")]
    fn codex_home(
        &self,
        pane: &PaneId,
        session: &SessionId,
    ) -> Result<Option<PathBuf>, DeliverError> {
        codex_home::resolve_registered(&herdr_cli::RealProcessRunner, pane, session)
    }

    fn layout(&self, machine: &MachineName) -> Result<Layout, ProcessError> {
        let (layout, dropped) = self.note_if_undecodable(read_layout(
            herdr_cli::RealProcessRunner,
            machine,
            HERDR_CALL_TIMEOUT,
        ))?;
        self.dropped.store(dropped, Ordering::Relaxed);
        Ok(layout)
    }

    fn codex_resume(&self, lane: &Address, machine: &MachineName) -> Option<WorkObservation> {
        relay_ops::work::resolve_work_snapshot_target(
            &herdr_cli::RealProcessRunner,
            Some(&lane.to_string()),
            machine,
        )
        .ok()
        .filter(|observed| observed.declared_resume.is_some())
    }

    fn check(&self) -> HerdrCheck {
        relay_ops::herdr_check::check_within(
            &herdr_cli::RealProcessRunner,
            CHECK_CALL_TIMEOUT,
            CHECK_BUDGET,
        )
    }

    fn check_job(&self) -> CheckJob {
        Box::new(|| {
            relay_ops::herdr_check::check_within(
                &herdr_cli::RealProcessRunner,
                CHECK_CALL_TIMEOUT,
                CHECK_BUDGET,
            )
        })
    }

    fn take_decode_failure(&self) -> bool {
        self.decode_failed.swap(false, Ordering::Relaxed)
    }

    fn dropped_entries(&self) -> usize {
        self.dropped.load(Ordering::Relaxed)
    }

    fn notify(&self, title: &str, body: &str) -> Result<(), ProcessError> {
        herdr_cli::call::<serde_json::Value>(
            &herdr_cli::RealProcessRunner,
            "herdr",
            &["notification", "show", title, "--body", body],
            HERDR_CALL_TIMEOUT,
        )
        .map(|_| ())
    }
}

struct RealOrderPane {
    herdr: RealHerdr,
    pane: PaneId,
}

#[implements("FR-075-AC-17")]
impl OrderPane for RealOrderPane {
    fn state(&self) -> Result<Option<AgentGet>, ProcessError> {
        self.herdr.pane_state(herdr_cli::call::<GetResult>(
            &herdr_cli::RealProcessRunner,
            "herdr",
            &["agent", "get", self.pane.as_str()],
            ORDER_CALL_TIMEOUT,
        ))
    }

    fn composer(&self) -> Composer {
        composer::read(
            &herdr_cli::RealProcessRunner,
            &self.pane,
            ORDER_CALL_TIMEOUT,
        )
    }

    fn type_order(&self, text: &str) -> Result<(), DeliverError> {
        self.herdr.deliver(&self.pane, text)
    }
}

/// The one transport today: `herdr agent prompt`.
impl Deliverer for RealHerdr {
    #[implements("FR-014-AC-5")]
    fn accepts_midturn_input(&self, kind: &str) -> bool {
        // Measured with Codex 0.171.0 and Claude Code 2.1.332: ordinary input
        // is consumed at a tool boundary without cancelling the running tool.
        matches!(kind, "codex" | "claude")
    }

    fn deliver(&self, pane: &PaneId, text: &str) -> Result<(), DeliverError> {
        herdr_cli::call::<serde_json::Value>(
            &herdr_cli::RealProcessRunner,
            "herdr",
            &["agent", "prompt", pane.as_str(), text],
            HERDR_CALL_TIMEOUT,
        )
        .map(|_| ())
        .map_err(DeliverError::from)
    }

    fn order_pane(&self, pane: &PaneId) -> Option<Box<dyn OrderPane>> {
        Some(Box::new(RealOrderPane {
            herdr: self.clone(),
            pane: pane.clone(),
        }))
    }

    #[cfg(test)]
    fn deliver_openshell(
        &self,
        recipient: &relay_core::OpenShellRecipient,
        exec_env: &[relay_core::OpenShellExecEnv],
        text: &str,
    ) -> Result<crate::deliver::OpenShellDelivery, DeliverError> {
        deliver_openshell_with_runner(&herdr_cli::RealProcessRunner, recipient, exec_env, text)
    }

    #[cfg(test)]
    #[implements("FR-081-AC-5")]
    fn deliver_openshell_prepared(
        &self,
        recipient: &relay_core::OpenShellRecipient,
        exec_env: &[relay_core::OpenShellExecEnv],
        prepare: &mut crate::deliver::Preparation<'_>,
    ) -> Result<crate::deliver::OpenShellDelivery, DeliverError> {
        deliver_openshell_prepared_with_runner(
            &herdr_cli::RealProcessRunner,
            recipient,
            exec_env,
            prepare,
        )
    }
}

#[cfg(test)]
#[implements("FR-19430-AC-2", "FR-19430-AC-5")]
pub(super) fn deliver_openshell_with_runner(
    runner: &impl herdr_cli::ProcessRunner,
    recipient: &relay_core::OpenShellRecipient,
    exec_env: &[relay_core::OpenShellExecEnv],
    text: &str,
) -> Result<crate::deliver::OpenShellDelivery, DeliverError> {
    deliver_openshell_prepared_with_runner(runner, recipient, exec_env, &mut || {
        Ok(Some(text.to_owned().into()))
    })
}

#[cfg(test)]
#[implements("FR-081-AC-5", "FR-19430-AC-2", "FR-19430-AC-5")]
pub(super) fn deliver_openshell_prepared_with_runner(
    runner: &impl herdr_cli::ProcessRunner,
    recipient: &relay_core::OpenShellRecipient,
    exec_env: &[relay_core::OpenShellExecEnv],
    prepare: &mut crate::deliver::Preparation<'_>,
) -> Result<crate::deliver::OpenShellDelivery, DeliverError> {
    deliver_openshell_recorded_with_runner(
        runner,
        recipient,
        exec_env,
        prepare,
        &mut |_| Ok(()),
        &mut |_| Ok(()),
        &mut |_| {},
    )
}

#[implements("FR-19430-AC-4")]
fn native_diagnostic_record_is_sensitive(text: &str, withheld: &[&str], depth: usize) -> bool {
    if depth >= 16 || withheld.iter().any(|value| text.contains(value)) {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    if [
        "auth",
        "token",
        "login",
        "synthetic-",
        "bearer",
        "api_key",
        "api-key",
        "apikey",
        "password",
        "credential",
        "secret",
        "cookie",
        "private key",
        "environment",
        "env_vars",
        "envvars",
        "env_dump",
        "process.env",
        "sk-",
        "ghp_",
        "xoxb-",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
    {
        return true;
    }
    let assignment = text.match_indices('=').any(|(index, _)| {
        let prefix =
            text[..index].trim_end_matches(|c: char| c.is_whitespace() || c == '\'' || c == '"');
        let key = prefix
            .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .next()
            .unwrap_or("");
        key.bytes()
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic() || first == b'_')
            && key
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    });
    if assignment
        || lower
            .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '.' | '-' | '_'))
            .any(|word| word.starts_with("eyj"))
    {
        return true;
    }
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(serde_json::Value::String(value)) => {
            native_diagnostic_record_is_sensitive(&value, withheld, depth + 1)
        }
        Ok(value) => native_diagnostic_value_is_sensitive(&value, withheld, depth + 1),
        Err(_) => text.trim_start().starts_with(&['{', '[', '"'][..]),
    }
}

#[implements("FR-19430-AC-4")]
fn native_diagnostic_value_is_sensitive(
    value: &serde_json::Value,
    withheld: &[&str],
    depth: usize,
) -> bool {
    if depth >= 16 {
        return true;
    }
    match value {
        serde_json::Value::Object(fields) => fields.iter().any(|(key, value)| {
            let normalized: String = key
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .map(|c| c.to_ascii_lowercase())
                .collect();
            let environment_key = key
                .bytes()
                .next()
                .is_some_and(|first| first.is_ascii_uppercase() || first == b'_')
                && key
                    .bytes()
                    .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_');
            environment_key
                || [
                    "auth",
                    "token",
                    "login",
                    "password",
                    "credential",
                    "secret",
                    "cookie",
                    "apikey",
                    "privatekey",
                ]
                .iter()
                .any(|marker| normalized.contains(marker))
                || normalized.starts_with("env")
                || normalized.starts_with("processenv")
                || native_diagnostic_value_is_sensitive(value, withheld, depth + 1)
        }),
        serde_json::Value::Array(values) => values
            .iter()
            .any(|value| native_diagnostic_value_is_sensitive(value, withheld, depth + 1)),
        serde_json::Value::String(value) => {
            native_diagnostic_record_is_sensitive(value, withheld, depth + 1)
        }
        _ => false,
    }
}

#[implements("FR-19430-AC-4")]
fn native_diagnostic_output(
    bytes: &[u8],
    text: &str,
    env: &[relay_core::OpenShellExecEnv],
    limit: usize,
) -> NativeDiagnosticOutput {
    let mut withheld: Vec<&str> = text.lines().filter(|line| !line.is_empty()).collect();
    withheld.extend(
        env.iter()
            .map(|value| value.value.as_str())
            .filter(|value| !value.is_empty()),
    );
    let mut safe = String::new();
    let mut truncated = false;
    for record in bytes.split_inclusive(|byte| *byte == b'\n') {
        let filtered = if !record.ends_with(b"\n") {
            truncated = true;
            "[incomplete output record withheld]"
        } else {
            match std::str::from_utf8(record) {
                Ok(record)
                    if !native_diagnostic_record_is_sensitive(
                        record.trim_end_matches(['\r', '\n']),
                        &withheld,
                        0,
                    ) =>
                {
                    record.trim_end_matches(['\r', '\n'])
                }
                _ => "[sensitive or unreadable output record withheld]",
            }
        };
        if !safe.is_empty() {
            safe.push('\n');
        }
        safe.push_str(filtered);
        if safe.len() > limit {
            let mut end = limit;
            while !safe.is_char_boundary(end) {
                end -= 1;
            }
            safe.truncate(end);
            truncated = true;
            break;
        }
    }
    NativeDiagnosticOutput {
        bytes: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
        text: safe,
        truncated,
    }
}

#[implements("FR-19430-AC-4")]
fn native_diagnostic_detail(
    message: &str,
    text: &str,
    env: &[relay_core::OpenShellExecEnv],
) -> NativeDiagnosticOutput {
    let record = match serde_json::to_string(message) {
        Ok(record) => format!("{record}\n"),
        Err(_) => "\"[diagnostic detail encoding unavailable]\"\n".into(),
    };
    let mut diagnostic =
        native_diagnostic_output(record.as_bytes(), text, env, NATIVE_DIAGNOSTIC_DETAIL_BYTES);
    diagnostic.bytes = u64::try_from(message.len()).unwrap_or(u64::MAX);
    diagnostic
}

#[implements("FR-19430-AC-4")]
pub(super) fn native_process_diagnostic(
    error: &ProcessError,
    text: &str,
    env: &[relay_core::OpenShellExecEnv],
) -> NativeFailureDiagnostic {
    let (category, status, timeout_secs) = match error {
        ProcessError::Spawn { .. } => (NativeFailureCategory::Spawn, None, None),
        ProcessError::Timeout { secs, .. } => (NativeFailureCategory::Timeout, None, Some(*secs)),
        ProcessError::Reported { .. } => (NativeFailureCategory::Reported, None, None),
        ProcessError::UnexpectedExit { status, .. } => {
            (NativeFailureCategory::UnexpectedExit, Some(*status), None)
        }
        ProcessError::BadOutput { .. } => (NativeFailureCategory::BadOutput, None, None),
    };
    NativeFailureDiagnostic {
        category,
        status,
        timeout_secs,
        detail: native_diagnostic_detail(&error.to_string(), text, env),
        stdout: None,
        stderr: None,
    }
}

#[implements("FR-19430-AC-4")]
fn native_output_diagnostic(
    output: &herdr_cli::Output,
    detail: &DeliverError,
    text: &str,
    env: &[relay_core::OpenShellExecEnv],
) -> NativeFailureDiagnostic {
    NativeFailureDiagnostic {
        category: if output.success {
            NativeFailureCategory::IncompleteOutput
        } else {
            NativeFailureCategory::NonzeroExit
        },
        status: Some(output.status_code),
        timeout_secs: None,
        detail: native_diagnostic_detail(&detail.to_string(), text, env),
        stdout: Some(native_diagnostic_output(
            &output.stdout,
            text,
            env,
            NATIVE_DIAGNOSTIC_STREAM_BYTES,
        )),
        stderr: Some(native_diagnostic_output(
            &output.stderr,
            text,
            env,
            NATIVE_DIAGNOSTIC_STREAM_BYTES,
        )),
    }
}

/// Record attributable completed output before querying recipient availability.
#[implements("FR-19430-AC-2", "FR-19430-AC-4", "FR-19430-AC-5", "FR-19430-AC-7")]
pub(super) fn deliver_openshell_recorded_with_runner(
    runner: &impl herdr_cli::ProcessRunner,
    recipient: &relay_core::OpenShellRecipient,
    exec_env: &[relay_core::OpenShellExecEnv],
    prepare: &mut crate::deliver::Preparation<'_>,
    record: &mut dyn FnMut(&crate::deliver::OpenShellDelivery) -> Result<(), DeliverError>,
    availability: &mut dyn FnMut(&str) -> Result<(), DeliverError>,
    diagnostic: &mut dyn FnMut(&NativeFailureDiagnostic),
) -> Result<crate::deliver::OpenShellDelivery, DeliverError> {
    recipient
        .validate()
        .map_err(|error| DeliverError::Undeliverable(error.to_string()))?;
    for value in exec_env {
        value
            .validate()
            .map_err(|error| DeliverError::NotSent(error.to_string()))?;
    }
    let scope = [
        "--gateway",
        recipient.gateway.as_str(),
        "--workspace",
        recipient.workspace.as_str(),
    ];
    let mut get = vec![
        "sandbox".to_owned(),
        "get".to_owned(),
        recipient.sandbox_name.clone(),
        "-o".to_owned(),
        "json".to_owned(),
    ];
    get.extend(scope.iter().map(|arg| (*arg).to_owned()));
    let get_args = get.iter().map(String::as_str).collect::<Vec<_>>();
    let require_identity = |check_phase: bool| -> Result<(), DeliverError> {
        let state_output = runner
            .run("openshell", &get_args, Duration::from_secs(8))
            .map_err(|error| DeliverError::NotSent(error.to_string()))?;
        if !state_output.success {
            let detail = String::from_utf8_lossy(&state_output.stderr).into_owned();
            let lower = detail.to_ascii_lowercase();
            if (lower.contains("status: notfound") || lower.contains("code = notfound"))
                && lower.contains("sandbox not found")
                && lower.contains(&recipient.sandbox_name.to_ascii_lowercase())
            {
                return Err(DeliverError::Undeliverable(format!(
                    "OpenShell reports the exact sandbox absent; recipient is undeliverable: {detail}"
                )));
            }
            return Err(DeliverError::NotSent(format!(
                "OpenShell sandbox get failed: {detail}"
            )));
        }
        let state: serde_json::Value =
            serde_json::from_slice(&state_output.stdout).map_err(|error| {
                DeliverError::NotSent(format!("invalid OpenShell sandbox get: {error}"))
            })?;
        let (Some(id), Some(name), Some(workspace)) = (
            state.get("id").and_then(serde_json::Value::as_str),
            state.get("name").and_then(serde_json::Value::as_str),
            state.get("workspace").and_then(serde_json::Value::as_str),
        ) else {
            return Err(DeliverError::NotSent(
                "OpenShell sandbox get omitted valid ID, name, or workspace; message remains queued"
                    .into(),
            ));
        };
        if id != recipient.sandbox_id
            || name != recipient.sandbox_name
            || workspace != recipient.workspace
        {
            return Err(DeliverError::Undeliverable(
                "OpenShell sandbox identity changed; recipient is undeliverable".into(),
            ));
        }
        if check_phase {
            match state["phase"].as_str() {
                Some("Ready") => {}
                Some("Stopped" | "Deleted" | "Failed") => {
                    return Err(DeliverError::Undeliverable(
                        "OpenShell sandbox is stopped; recipient is undeliverable".into(),
                    ));
                }
                phase => {
                    return Err(DeliverError::NotSent(format!(
                        "OpenShell sandbox is not Ready (phase {phase:?}); message remains queued"
                    )));
                }
            }
        }
        Ok(())
    };
    require_identity(true)?;
    let text = crate::deliver::prepared_text(prepare)?;

    let mut exec = vec![
        "sandbox".to_owned(),
        "exec".to_owned(),
        recipient.sandbox_name.clone(),
        "--tty".to_owned(),
        "--no-login-shell".to_owned(),
        "--workdir".to_owned(),
        "/sandbox/work".to_owned(),
        "--env".to_owned(),
        "CODEX_HOME=/sandbox/.aidlc/codex".to_owned(),
        "--env".to_owned(),
        format!("IX_AIDLC_STOP_LANE={}", recipient.lane),
        "--env".to_owned(),
        format!("CODEX_THREAD_ID={}", recipient.thread_id),
        "--gateway".to_owned(),
        recipient.gateway.clone(),
        "--workspace".to_owned(),
        recipient.workspace.clone(),
        "--".to_owned(),
        "codex".to_owned(),
        "exec".to_owned(),
        "--color".to_owned(),
        "never".to_owned(),
        "resume".to_owned(),
        "--json".to_owned(),
        recipient.thread_id.clone(),
        text.clone(),
    ];
    let env_insert_at = exec
        .iter()
        .position(|arg| arg == "--gateway")
        .ok_or_else(|| {
            DeliverError::NotSent("OpenShell exec gateway scope is unavailable".into())
        })?;
    for value in exec_env.iter().rev() {
        exec.splice(
            env_insert_at..env_insert_at,
            [
                "--env".to_owned(),
                format!("{}={}", value.name, value.value),
            ],
        );
    }
    let exec_args = exec.iter().map(String::as_str).collect::<Vec<_>>();
    let output = runner
        .run("openshell", &exec_args, Duration::from_secs(30))
        .map_err(|error| {
            diagnostic(&native_process_diagnostic(&error, &text, exec_env));
            if matches!(error, ProcessError::Spawn { .. }) {
                DeliverError::NotSent(error.to_string())
            } else {
                DeliverError::Ambiguous(error.to_string())
            }
        })?;
    // The output belongs to the original operation even if its recipient retires
    // between completion and this separate availability read.
    let completed = parse_completed_codex_turn(&output.stdout, &recipient.thread_id);
    if !output.success && completed.is_err() {
        if let Err(error) = &completed {
            diagnostic(&native_output_diagnostic(&output, error, &text, exec_env));
        }
        if let Err(error) = require_identity(true) {
            availability(&error.to_string())?;
        }
        let detail = String::from_utf8_lossy(&output.stderr).into_owned();
        return Err(DeliverError::Ambiguous(format!(
            "OpenShell Codex resume exited {}: {detail}",
            output.status_code
        )));
    }
    let reply = match completed {
        Ok(reply) => reply,
        Err(error) => {
            diagnostic(&native_output_diagnostic(&output, &error, &text, exec_env));
            if let Err(identity) = require_identity(true) {
                availability(&identity.to_string())?;
            }
            return Err(error);
        }
    };
    let mut delivery = crate::deliver::OpenShellDelivery {
        evidence: relay_core::receipts::DeliveryEvidence::CodexQueued,
        reply,
        output: output.stdout,
        recipient_unavailable: None,
    };
    record(&delivery)?;
    delivery.recipient_unavailable = require_identity(true).err().map(|error| error.to_string());
    if let Some(detail) = &delivery.recipient_unavailable {
        availability(detail)?;
    }
    Ok(delivery)
}

#[implements("FR-19430-AC-4", "FR-19430-AC-9")]
fn parse_completed_codex_turn(output: &[u8], thread_id: &str) -> Result<String, DeliverError> {
    #[derive(PartialEq, Eq)]
    enum Stage {
        Thread,
        Turn,
        Active,
        Complete,
    }
    #[derive(PartialEq, Eq)]
    enum Phase {
        Unphased,
        Commentary,
        Final,
    }
    let refuse = |reason: &str| DeliverError::Ambiguous(reason.to_owned());
    if output.len() > relay_core::native_operation::MAX_NATIVE_OUTPUT_BYTES {
        return Err(refuse("Codex output exceeds original evidence bound"));
    }
    let text = std::str::from_utf8(output)
        .map_err(|error| DeliverError::Ambiguous(format!("Codex output is not UTF-8: {error}")))?;
    let mut stage = Stage::Thread;
    let mut last_message: Option<(String, Phase)> = None;
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let event: serde_json::Value = serde_json::from_str(line).map_err(|error| {
            DeliverError::Ambiguous(format!("Codex emitted invalid JSONL: {error}"))
        })?;
        let event_type = event.get("type").and_then(serde_json::Value::as_str);
        if event
            .get("thread_id")
            .is_some_and(|observed| observed.as_str() != Some(thread_id))
        {
            return Err(DeliverError::Ambiguous(
                "Codex output included an event for a different thread".into(),
            ));
        }
        if stage == Stage::Complete {
            return Err(refuse("Codex emitted events after the completed turn"));
        }
        match event_type {
            Some("thread.started") => {
                if stage != Stage::Thread
                    || event.get("thread_id").and_then(serde_json::Value::as_str) != Some(thread_id)
                {
                    return Err(DeliverError::Ambiguous(
                        "Codex thread start did not match the registered handle or event order"
                            .into(),
                    ));
                }
                stage = Stage::Turn;
            }
            Some("turn.started") => {
                if stage != Stage::Turn {
                    return Err(DeliverError::Ambiguous(
                        "Codex turn start was missing its thread or duplicated".into(),
                    ));
                }
                stage = Stage::Active;
            }
            Some("turn.completed") => {
                if stage != Stage::Active || last_message.is_none() {
                    return Err(DeliverError::Ambiguous(
                        "Codex turn completed without one active turn and final answer".into(),
                    ));
                }
                stage = Stage::Complete;
            }
            Some("error" | "turn.failed") => {
                return Err(refuse("Codex reported an error or failed turn"));
            }
            Some("item.started" | "item.updated" | "item.completed") => {
                let item = event
                    .get("item")
                    .ok_or_else(|| refuse("Codex item missing"))?;
                if item
                    .get("thread_id")
                    .is_some_and(|observed| observed.as_str() != Some(thread_id))
                {
                    return Err(refuse("Codex item has a conflicting thread identity"));
                }
                match item.get("type").and_then(serde_json::Value::as_str) {
                    Some("error") => {
                        if stage == Stage::Thread
                            || event_type != Some("item.completed")
                            || item.get("severity").and_then(serde_json::Value::as_str)
                                != Some("warning")
                            || !item
                                .get("message")
                                .is_some_and(serde_json::Value::is_string)
                        {
                            return Err(refuse(
                                "Codex error item is not an attributable nonfatal warning",
                            ));
                        }
                    }
                    Some("agent_message") => {
                        if stage != Stage::Active || event_type != Some("item.completed") {
                            return Err(refuse("Codex agent message is outside the active turn"));
                        }
                        let phase = match item.get("phase") {
                            None => Phase::Unphased,
                            Some(value) if value.as_str() == Some("commentary") => {
                                Phase::Commentary
                            }
                            Some(value) if value.as_str() == Some("final_answer") => Phase::Final,
                            Some(_) => {
                                return Err(refuse("Codex agent message has an invalid phase"));
                            }
                        };
                        let reply = item
                            .get("text")
                            .and_then(serde_json::Value::as_str)
                            .ok_or_else(|| refuse("Codex agent message has no text"))?;
                        if last_message
                            .as_ref()
                            .is_some_and(|(_, phase)| *phase == Phase::Final)
                        {
                            return Err(refuse("Codex emitted conflicting final answers"));
                        }
                        last_message = Some((reply.to_owned(), phase));
                    }
                    Some(
                        "reasoning"
                        | "command_execution"
                        | "file_change"
                        | "mcp_tool_call"
                        | "tool_call"
                        | "function_call_output"
                        | "hook_prompt"
                        | "sub_agent_activity"
                        | "collab_tool_call"
                        | "web_search"
                        | "todo_list",
                    ) if stage == Stage::Active => {}
                    _ => return Err(refuse("Codex emitted an unknown or out-of-order item")),
                }
            }
            _ => return Err(refuse("Codex emitted an unknown lifecycle event")),
        }
    }
    if stage != Stage::Complete {
        return Err(DeliverError::Ambiguous(
            "Codex output lacks one complete thread and turn lifecycle".into(),
        ));
    }
    let (reply, phase) = last_message.ok_or_else(|| refuse("Codex completed without an answer"))?;
    if phase == Phase::Commentary
        || reply.trim().is_empty()
        || reply.len() > relay_core::MAX_MESSAGE_BYTES
    {
        return Err(refuse("Codex completed without one bounded final answer"));
    }
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use ix_trace_rs::trace;

    struct OpenshellRunner {
        outputs: RefCell<Vec<herdr_cli::Output>>,
        calls: RefCell<Vec<Vec<String>>>,
    }

    impl herdr_cli::ProcessRunner for OpenshellRunner {
        fn run(
            &self,
            program: &str,
            args: &[&str],
            _timeout: Duration,
        ) -> Result<herdr_cli::Output, ProcessError> {
            assert_eq!(program, "openshell");
            self.calls
                .borrow_mut()
                .push(args.iter().map(|arg| (*arg).to_owned()).collect());
            Ok(self.outputs.borrow_mut().remove(0))
        }
    }

    fn runner(state: &str) -> OpenshellRunner {
        OpenshellRunner {
            outputs: RefCell::new(vec![
                herdr_cli::Output {
                    status_code: 0,
                    success: true,
                    stdout: state.as_bytes().to_vec(),
                    stderr: Vec::new(),
                },
                herdr_cli::Output {
                    status_code: 0,
                    success: true,
                stdout: br#"{"thread_id":"01a2c006-b93d-7671-b427-f0970a5fc1c3","type":"thread.started"}
{"type":"turn.started"}
{"item":{"text":"acknowledged","type":"agent_message","phase":"final_answer"},"type":"item.completed"}
{"type":"turn.completed"}"#.to_vec(),
                    stderr: Vec::new(),
                },
                herdr_cli::Output {
                    status_code: 0,
                    success: true,
                    stdout: state.as_bytes().to_vec(),
                    stderr: Vec::new(),
                },
            ]),
            calls: RefCell::default(),
        }
    }

    fn openshell_recipient() -> relay_core::OpenShellRecipient {
        relay_core::OpenShellRecipient {
            gateway: "swm1363-b".into(),
            workspace: "default".into(),
            sandbox_name: "swm1458-assigned".into(),
            sandbox_id: "sandbox-123".into(),
            thread_id: "01a2c006-b93d-7671-b427-f0970a5fc1c3".into(),
            lane: "titan:dev:aidlc-sandbox".into(),
        }
    }

    #[test]
    #[trace("FR-19430-AC-2", "FR-19430-AC-3")]
    fn openshell_resume_pins_saved_sandbox_and_thread_identity() {
        let recipient = openshell_recipient();
        let exec_env = [
            relay_core::OpenShellExecEnv {
                name: "SSL_CERT_FILE".into(),
                value: "/sandbox/.aidlc/fixture/cert.pem".into(),
            },
            relay_core::OpenShellExecEnv {
                name: "SWM1465_FIXTURE_TOKEN".into(),
                value: "synthetic-only-token".into(),
            },
            relay_core::OpenShellExecEnv {
                name: "NO_PROXY".into(),
                value: "127.0.0.1,localhost".into(),
            },
            relay_core::OpenShellExecEnv {
                name: "no_proxy".into(),
                value: "127.0.0.1,localhost".into(),
            },
            relay_core::OpenShellExecEnv {
                name: "SQLITE_TMPDIR".into(),
                value: relay_core::OpenShellFixtureLaunch::TEMP_DIR.into(),
            },
            relay_core::OpenShellExecEnv {
                name: "TMPDIR".into(),
                value: relay_core::OpenShellFixtureLaunch::TEMP_DIR.into(),
            },
        ];
        let runner = runner(
            r#"{"id":"sandbox-123","name":"swm1458-assigned","workspace":"default","phase":"Ready"}"#,
        );
        let result =
            deliver_openshell_with_runner(&runner, &recipient, &exec_env, "please report back")
                .unwrap();
        assert_eq!(
            result.evidence,
            relay_core::receipts::DeliveryEvidence::CodexQueued
        );
        assert_eq!(result.reply, "acknowledged");
        let calls = runner.calls.borrow();
        assert_eq!(calls.len(), 3);
        let thread_env = calls[1]
            .iter()
            .position(|arg| arg == "CODEX_THREAD_ID=01a2c006-b93d-7671-b427-f0970a5fc1c3")
            .unwrap();
        let gateway_scope = calls[1].iter().position(|arg| arg == "--gateway").unwrap();
        assert!(thread_env < gateway_scope);
        assert!(calls[1].iter().any(|arg| arg == "--tty"));
        assert!(!calls[1].iter().any(|arg| arg == "--no-tty"));
        assert!(
            calls[1]
                .windows(4)
                .any(|args| args == ["exec", "--color", "never", "resume"])
        );
        assert!(
            calls[1]
                .windows(2)
                .any(|pair| pair[0] == "resume" && pair[1] == "--json")
        );
        assert!(!calls[1].iter().any(|arg| arg == "--sandbox-id"));
        assert!(calls[1].iter().any(|arg| arg == &recipient.thread_id));
        assert!(calls[1].iter().any(|arg| arg == "please report back"));
        for value in &exec_env {
            assert!(
                calls[1]
                    .iter()
                    .any(|arg| arg == &format!("{}={}", value.name, value.value))
            );
        }
        assert!(calls[0].iter().any(|arg| arg == "get"));
        assert!(calls[2].iter().any(|arg| arg == "get"));
    }

    #[test]
    #[trace("FR-19430-AC-2", "FR-19430-AC-4", "FR-19430-AC-7")]
    fn openshell_completed_original_is_recorded_before_retired_identity_read() {
        let recipient = openshell_recipient();
        let runner = runner(
            r#"{"id":"sandbox-123","name":"swm1458-assigned","workspace":"default","phase":"Ready"}"#,
        );
        runner.outputs.borrow_mut()[2].stdout = br#"{"id":"replacement","name":"swm1458-assigned","workspace":"default","phase":"Ready"}"#.to_vec();
        let mut recorded = None;
        let mut record = |delivery: &crate::deliver::OpenShellDelivery| {
            assert_eq!(
                runner.calls.borrow().len(),
                2,
                "completed output must be durable before post-exec get"
            );
            recorded = Some(delivery.clone());
            Ok(())
        };
        let result = deliver_openshell_recorded_with_runner(
            &runner,
            &recipient,
            &[],
            &mut || Ok(Some("original message".to_owned().into())),
            &mut record,
            &mut |_| Ok(()),
            &mut |_| {},
        )
        .unwrap();
        let recorded = recorded.unwrap();
        assert_eq!(recorded.reply, "acknowledged");
        assert!(!recorded.output.is_empty());
        assert!(recorded.recipient_unavailable.is_none());
        assert_eq!(result.reply, recorded.reply);
        assert_eq!(result.output, recorded.output);
        assert!(result.recipient_unavailable.is_some());
        assert_eq!(runner.calls.borrow().len(), 3);
    }

    #[test]
    #[trace("FR-19430-AC-2", "FR-19430-AC-5", "FR-19430-AC-7")]
    fn openshell_incomplete_original_after_exec_never_becomes_undeliverable() {
        let recipient = openshell_recipient();
        let runner = runner(
            r#"{"id":"sandbox-123","name":"swm1458-assigned","workspace":"default","phase":"Ready"}"#,
        );
        runner.outputs.borrow_mut()[1].stdout =
            br#"{"thread_id":"01a2c006-b93d-7671-b427-f0970a5fc1c3","type":"thread.started"}"#
                .to_vec();
        runner.outputs.borrow_mut()[2].stdout = br#"{"id":"replacement","name":"swm1458-assigned","workspace":"default","phase":"Ready"}"#.to_vec();
        let result = deliver_openshell_with_runner(&runner, &recipient, &[], "original message");
        assert!(
            matches!(result, Err(DeliverError::Ambiguous(_))),
            "post-exec identity replacement cannot prove no execution: {result:?}"
        );
        assert_eq!(runner.calls.borrow().len(), 3);
    }

    #[test]
    #[trace("FR-19430-AC-4", "FR-19430-AC-5")]
    fn openshell_failure_diagnostic_preserves_status_and_redacts_before_output_bounds() {
        let recipient = openshell_recipient();
        let prompt = "private prompt first line\nprivate prompt second line";
        let env = [relay_core::OpenShellExecEnv {
            name: "SWM1465_FIXTURE_TOKEN".into(),
            value: "synthetic-private-value".into(),
        }];
        for success in [false, true] {
            let runner = runner(
                r#"{"id":"sandbox-123","name":"swm1458-assigned","workspace":"default","phase":"Ready"}"#,
            );
            {
                let mut outputs = runner.outputs.borrow_mut();
                outputs[1].status_code = if success { 0 } else { 23 };
                outputs[1].success = success;
                outputs[1].stdout = format!(
                    "not JSON {prompt} synthetic-private-value\n{}",
                    "x".repeat(5000)
                )
                .into_bytes();
                outputs[1].stderr = b"Authorization: Bearer undisclosed\nPATH=/private/environment\nactual native failure\n".to_vec();
            }
            let mut observations = Vec::new();
            let result = deliver_openshell_recorded_with_runner(
                &runner,
                &recipient,
                &env,
                &mut || Ok(Some(prompt.to_owned().into())),
                &mut |_| Ok(()),
                &mut |_| Ok(()),
                &mut |diagnostic| observations.push(serde_json::to_value(diagnostic).unwrap()),
            );
            assert!(
                matches!(result, Err(DeliverError::Ambiguous(_))),
                "diagnostics cannot change possible-exec custody"
            );
            assert_eq!(observations.len(), 1);
            let observed = &observations[0];
            assert_eq!(
                observed["category"],
                if success {
                    "incomplete_output"
                } else {
                    "nonzero_exit"
                }
            );
            assert_eq!(observed["status"], if success { 0 } else { 23 });
            assert_eq!(observed["stdout"]["truncated"], true);
            assert!(observed["stdout"]["text"].as_str().unwrap().len() <= 4096);
            assert!(
                observed["stderr"]["text"]
                    .as_str()
                    .unwrap()
                    .contains("actual native failure")
            );
            let encoded = serde_json::to_string(observed).unwrap();
            for withheld in [
                "private prompt",
                "synthetic-private-value",
                "undisclosed",
                "/private/environment",
            ] {
                assert!(
                    !encoded.contains(withheld),
                    "sensitive input leaked: {withheld}"
                );
            }
        }
        let crossing = native_diagnostic_output(
            format!("{}synthetic-private-value\n", "x".repeat(4090)).as_bytes(),
            prompt,
            &env,
            4096,
        );
        assert_eq!(
            crossing.text,
            "[sensitive or unreadable output record withheld]"
        );
        assert!(
            !crossing.text.contains("synthe"),
            "a secret crossing the byte limit must be redacted before truncation"
        );
    }

    #[test]
    #[trace("FR-19430-AC-4")]
    fn openshell_diagnostic_withholds_embedded_and_escaped_environment_records() {
        let records = [
            serde_json::json!({"type":"item.completed","item":{"type":"command_execution","aggregated_output":"SERVICE_KEY=OPAQUE_VALUE"}}).to_string(),
            "[2027-01-01T00:00:00Z] SERVICE_KEY=OPAQUE_VALUE".into(),
            serde_json::json!({"env_vars":{"arbitrary_service_setting":"OPAQUE_VALUE"}}).to_string(),
            serde_json::json!({"output":serde_json::json!({"aggregated_output":"SERVICE_KEY=OPAQUE_VALUE"}).to_string()}).to_string(),
            r#"{"aggregated_output":"SERVICE\u005fKEY\u003dOPAQUE_VALUE"}"#.into(),
            serde_json::json!({"aggregated_output":"first safe-looking line\nSERVICE_KEY=OPAQUE_VALUE\nlast line"}).to_string(),
            serde_json::json!({"payload":{"environmentVariables":{"unknown_name":"OPAQUE_VALUE"}}}).to_string(),
            serde_json::json!({"SERVICE_SETTING":"OPAQUE_VALUE"}).to_string(),
        ];
        for record in records {
            let bytes = format!("{record}\nsafe native failure\n");
            let full = native_diagnostic_output(bytes.as_bytes(), "", &[], 4096);
            assert_eq!(
                full.text, "[sensitive or unreadable output record withheld]\nsafe native failure",
                "embedded record was not withheld"
            );
            for limit in [1, 8, 24, 48, 128, 4096] {
                let bounded = native_diagnostic_output(bytes.as_bytes(), "", &[], limit);
                assert!(bounded.text.len() <= limit);
                assert!(!bounded.text.contains("OPAQUE"));
                assert!(!bounded.text.contains("SERVICE"));
            }
        }
        let malformed =
            native_diagnostic_output(b"{\"aggregated_output\":\"OPAQUE_VALUE\n", "", &[], 4096);
        assert_eq!(
            malformed.text,
            "[sensitive or unreadable output record withheld]"
        );
        let detail = native_diagnostic_detail("SERVICE_KEY=\nOPAQUE_VALUE", "", &[]);
        assert_eq!(
            detail.text, "[sensitive or unreadable output record withheld]",
            "one multiline error must remain one filtered logical record"
        );
    }

    #[test]
    #[trace("FR-19430-AC-4")]
    fn openshell_diagnostic_withholds_incomplete_tails_and_filters_whole_records_before_caps() {
        let value = "synthetic-private-value";
        let env = [relay_core::OpenShellExecEnv {
            name: "SWM1465_FIXTURE_TOKEN".into(),
            value: value.into(),
        }];
        for length in 1..=value.len() {
            let bytes = format!("safe native failure\n{}", &value[..length]);
            let observed = native_diagnostic_output(bytes.as_bytes(), "", &env, 4096);
            assert_eq!(
                observed.text, "safe native failure\n[incomplete output record withheld]",
                "partial tail length {length}"
            );
            assert!(observed.truncated);
        }
        for tail in [
            "SERVICE_KEY=OPA",
            "{\"env_vars\":{\"name\":\"OPAQUE",
            "unlabelled opaque tail",
        ] {
            let observed = native_diagnostic_output(tail.as_bytes(), "", &[], 4096);
            assert_eq!(observed.text, "[incomplete output record withheld]");
        }
        let long_record = serde_json::json!({"aggregated_output":format!("{} SERVICE_KEY=OPAQUE_VALUE", "x".repeat(4090))}).to_string();
        for limit in [8, 32, 4096, long_record.len() - 2] {
            let observed =
                native_diagnostic_output(format!("{long_record}\n").as_bytes(), "", &[], limit);
            assert!("[sensitive or unreadable output record withheld]".starts_with(&observed.text));
            assert!(!observed.text.contains("OPAQUE"));
            assert!(observed.text.len() <= limit);
        }
        let safe =
            native_diagnostic_output(format!("{}\n", "x".repeat(5000)).as_bytes(), "", &[], 4096);
        assert_eq!(safe.text.len(), 4096);
        assert!(safe.truncated);
    }

    #[test]
    #[trace("FR-19430-AC-4", "FR-19430-AC-5")]
    fn openshell_timeout_diagnostic_reports_observed_category_without_invented_streams() {
        struct TimeoutRunner(std::cell::Cell<usize>);
        impl herdr_cli::ProcessRunner for TimeoutRunner {
            fn run(
                &self,
                _: &str,
                _: &[&str],
                _: Duration,
            ) -> Result<herdr_cli::Output, ProcessError> {
                let call = self.0.get();
                self.0.set(call + 1);
                if call == 0 {
                    Ok(herdr_cli::Output { status_code: 0, success: true,
                        stdout: br#"{"id":"sandbox-123","name":"swm1458-assigned","workspace":"default","phase":"Ready"}"#.to_vec(), stderr: Vec::new() })
                } else {
                    Err(ProcessError::Timeout {
                        program: "openshell".into(),
                        secs: 30,
                    })
                }
            }
        }
        let runner = TimeoutRunner(std::cell::Cell::new(0));
        let mut observations = Vec::new();
        let result = deliver_openshell_recorded_with_runner(
            &runner,
            &openshell_recipient(),
            &[],
            &mut || Ok(Some("original prompt".to_owned().into())),
            &mut |_| Ok(()),
            &mut |_| Ok(()),
            &mut |diagnostic| observations.push(serde_json::to_value(diagnostic).unwrap()),
        );
        assert!(matches!(result, Err(DeliverError::Ambiguous(_))));
        assert_eq!(runner.0.get(), 2);
        assert_eq!(observations.len(), 1);
        assert_eq!(observations[0]["category"], "timeout");
        assert_eq!(observations[0]["timeout_secs"], 30);
        assert!(observations[0]["status"].is_null());
        assert!(observations[0]["stdout"].is_null() && observations[0]["stderr"].is_null());
    }

    #[test]
    #[trace("FR-081-AC-1", "FR-081-AC-5")]
    fn openshell_final_preparation_follows_sandbox_preflight_and_withholding_never_executes() {
        let recipient = openshell_recipient();
        let state = r#"{"id":"sandbox-123","name":"swm1458-assigned","workspace":"default","phase":"Ready"}"#;
        for failed in [false, true] {
            let runner = runner(state);
            let result =
                deliver_openshell_prepared_with_runner(&runner, &recipient, &[], &mut || {
                    assert_eq!(
                        runner.calls.borrow().len(),
                        1,
                        "sandbox preflight precedes callback"
                    );
                    if failed {
                        Err(DeliverError::Deferred("authority read failed".into()))
                    } else {
                        Ok(None)
                    }
                });
            assert!(result.is_err());
            assert_eq!(
                runner.calls.borrow().len(),
                1,
                "no provider exec or postcheck after withholding/failure"
            );
        }
        let runner = runner(state);
        let message = relay_core::Message {
            from: "fixture:work:plan".parse().unwrap(),
            to: relay_core::Target::Agent("recipient".parse().unwrap()),
            text: "left behind a long preflight".into(),
            sent_at_ms: 1_800_000_000_000,
            forwarded: false,
            assignment: None,
        };
        let result = deliver_openshell_prepared_with_runner(&runner, &recipient, &[], &mut || {
            assert_eq!(runner.calls.borrow().len(), 1);
            Ok(Some(
                relay_core::AddressBook::default()
                    .render_delivery_at(
                        &message,
                        true,
                        relay_core::delivery::AssignmentState::Unmanaged,
                        Some(message.sent_at_ms + 86_400_000),
                    )
                    .into(),
            ))
        });
        assert!(result.is_ok());
        let calls = runner.calls.borrow();
        assert_eq!(calls.len(), 3);
        assert!(calls[1].iter().any(|arg| arg.contains("age 86400s")
            && arg.contains("STALE")
            && arg.contains("(redelivered)")));
    }

    #[test]
    #[trace("FR-19430-AC-4")]
    fn openshell_resume_requires_completed_evidence_for_the_registered_thread() {
        let thread = "01a2c006-b93d-7671-b427-f0970a5fc1c3";
        let complete = format!(
            "{{\"thread_id\":\"{thread}\",\"type\":\"thread.started\"}}\n{{\"type\":\"turn.started\"}}\n{{\"item\":{{\"text\":\"reply\",\"type\":\"agent_message\",\"phase\":\"final_answer\"}},\"type\":\"item.completed\"}}\n{{\"type\":\"turn.completed\"}}"
        );
        assert_eq!(
            parse_completed_codex_turn(complete.as_bytes(), thread).unwrap(),
            "reply"
        );
        assert!(
            parse_completed_codex_turn(complete.as_bytes(), "00000000-0000-0000-0000-000000000000")
                .is_err()
        );
        assert!(parse_completed_codex_turn(b"{}\n", thread).is_err());
        let out_of_order = format!(
            "{{\"type\":\"turn.started\"}}\n{{\"thread_id\":\"{thread}\",\"type\":\"thread.started\"}}\n"
        );
        assert!(parse_completed_codex_turn(out_of_order.as_bytes(), thread).is_err());
        let duplicate_turn = format!(
            "{{\"thread_id\":\"{thread}\",\"type\":\"thread.started\"}}\n{{\"type\":\"turn.started\"}}\n{{\"type\":\"turn.started\"}}\n"
        );
        assert!(parse_completed_codex_turn(duplicate_turn.as_bytes(), thread).is_err());
    }

    fn stock_exec_stream(items: &[serde_json::Value]) -> Vec<u8> {
        let mut events = vec![
            serde_json::json!({"type":"thread.started","thread_id":openshell_recipient().thread_id}),
            serde_json::json!({"type":"item.completed","item":{"id":"warning","type":"error","severity":"warning","message":"nonfatal metadata warning"}}),
            serde_json::json!({"type":"turn.started"}),
        ];
        events.extend_from_slice(items);
        events.push(serde_json::json!({"type":"turn.completed","usage":{"input_tokens":1,"cached_input_tokens":0,"output_tokens":1,"reasoning_output_tokens":0}}));
        events
            .into_iter()
            .map(|event| format!("{event}\n"))
            .collect::<String>()
            .into_bytes()
    }

    #[test]
    #[trace("FR-19430-AC-4")]
    fn openshell_stock_exec_optional_phase_selects_last_message_after_success_only() {
        use serde_json::json;
        let thread = openshell_recipient().thread_id;
        for items in [
            vec![
                json!({"type":"item.completed","item":{"id":"reply","type":"agent_message","text":"stock final"}}),
            ],
            vec![
                json!({"type":"item.completed","item":{"id":"progress","type":"agent_message","text":"working"}}),
                json!({"type":"item.completed","item":{"id":"reply","type":"agent_message","text":"stock final"}}),
            ],
            vec![
                json!({"type":"item.completed","item":{"id":"progress","type":"agent_message","phase":"commentary","text":"working"}}),
                json!({"type":"item.completed","item":{"id":"reply","type":"agent_message","phase":"final_answer","text":"stock final"}}),
            ],
        ] {
            let output = stock_exec_stream(&items);
            assert_eq!(
                parse_completed_codex_turn(&output, &thread).unwrap(),
                "stock final"
            );
            let runner = runner(
                r#"{"id":"sandbox-123","name":"swm1458-assigned","workspace":"default","phase":"Ready"}"#,
            );
            runner.outputs.borrow_mut()[1].stdout = output;
            let mut recorded = Vec::new();
            let delivered = deliver_openshell_recorded_with_runner(
                &runner,
                &openshell_recipient(),
                &[],
                &mut || Ok(Some("original".to_owned().into())),
                &mut |delivery| {
                    recorded.push(delivery.reply.clone());
                    Ok(())
                },
                &mut |_| Ok(()),
                &mut |_| panic!("valid stock output cannot be a diagnostic"),
            )
            .unwrap();
            assert_eq!(delivered.reply, "stock final");
            assert_eq!(recorded, ["stock final"]);
            assert_eq!(
                runner.calls.borrow().len(),
                3,
                "one exec between scoped identity reads"
            );
        }
    }

    #[test]
    #[trace("FR-19430-AC-4", "FR-19430-AC-5", "FR-19430-AC-9")]
    fn openshell_stock_exec_refuses_warnings_errors_conflicts_and_incomplete_evidence() {
        use serde_json::json;
        let thread = openshell_recipient().thread_id;
        let reply = json!({"type":"item.completed","item":{"type":"agent_message","text":"reply"}});
        let base = String::from_utf8(stock_exec_stream(std::slice::from_ref(&reply))).unwrap();
        let mut invalid = vec![
            stock_exec_stream(&[]),
            base.replace("\"severity\":\"warning\"", "\"severity\":\"fatal\"")
                .into_bytes(),
            base.replace("\"severity\":\"warning\",", "").into_bytes(),
            base.replace("\"turn.completed\"", "\"turn.failed\"")
                .into_bytes(),
            base.replace("\"turn.completed\"", "\"error\"").into_bytes(),
            base.replace("\"turn.started\"", "\"unknown\"").into_bytes(),
            base.replace(&thread, "different-thread").into_bytes(),
            base.replace(&format!("\"thread_id\":\"{thread}\""), "\"thread_id\":null")
                .into_bytes(),
            base.replace(
                "\"text\":\"reply\"",
                "\"text\":\"reply\",\"thread_id\":\"different-thread\"",
            )
            .into_bytes(),
            format!("{base}{{\"type\":\"turn.started\"}}\n").into_bytes(),
            base.lines()
                .filter(|line| !line.contains("turn.completed"))
                .collect::<Vec<_>>()
                .join("\n")
                .into_bytes(),
            format!("{base}{{").into_bytes(),
            vec![0xff],
            vec![b' '; relay_core::native_operation::MAX_NATIVE_OUTPUT_BYTES + 1],
        ];
        for item in [
            json!({"type":"agent_message","text":"reply","phase":null}),
            json!({"type":"agent_message","text":"reply","phase":"invented"}),
            json!({"type":"agent_message","text":17}),
            json!({"type":"agent_message","text":"only commentary","phase":"commentary"}),
            json!({"type":"agent_message","text":"  "}),
            json!({"type":"agent_message","text":"x".repeat(relay_core::MAX_MESSAGE_BYTES + 1)}),
        ] {
            invalid.push(stock_exec_stream(&[
                json!({"type":"item.completed","item":item}),
            ]));
        }
        invalid.push(stock_exec_stream(&[
            reply.clone(),
            json!({"type":"error","message":"fatal"}),
        ]));
        let explicit = json!({"type":"item.completed","item":{"type":"agent_message","text":"final","phase":"final_answer"}});
        invalid.push(stock_exec_stream(&[explicit.clone(), explicit.clone()]));
        invalid.push(stock_exec_stream(&[explicit, reply.clone()]));
        invalid.push(stock_exec_stream(&[
            reply,
            json!({"type":"item.completed","item":{"type":"agent_message","text":""}}),
        ]));
        for output in invalid {
            assert!(
                matches!(
                    parse_completed_codex_turn(&output, &thread),
                    Err(DeliverError::Ambiguous(_))
                ),
                "invalid evidence granted completion"
            );
            let runner = runner(
                r#"{"id":"sandbox-123","name":"swm1458-assigned","workspace":"default","phase":"Ready"}"#,
            );
            runner.outputs.borrow_mut()[1].stdout = output;
            let mut observations = 0;
            let result = deliver_openshell_recorded_with_runner(
                &runner,
                &openshell_recipient(),
                &[],
                &mut || Ok(Some("original".to_owned().into())),
                &mut |_| panic!("refused completion cannot record or settle the original"),
                &mut |_| Ok(()),
                &mut |_| observations += 1,
            );
            assert!(matches!(result, Err(DeliverError::Ambiguous(_))));
            assert_eq!(observations, 1);
            assert_eq!(
                runner.calls.borrow().len(),
                3,
                "no second provider exec on ambiguous output"
            );
        }
    }

    #[test]
    fn openshell_replacement_is_dead_lettered_before_exec() {
        let recipient = openshell_recipient();
        let runner = runner(
            r#"{"id":"replacement-id","name":"swm1458-assigned","workspace":"default","phase":"Ready"}"#,
        );
        let error =
            deliver_openshell_with_runner(&runner, &recipient, &[], "do not forward").unwrap_err();
        assert!(matches!(error, DeliverError::Undeliverable(_)));
        assert_eq!(runner.calls.borrow().len(), 1);
    }

    #[test]
    #[trace("FR-19430-AC-5")]
    fn openshell_get_without_identity_is_uncertain_and_not_terminal() {
        let recipient = openshell_recipient();
        for state in [
            r#"{"name":"swm1458-assigned","workspace":"default","phase":"Ready"}"#,
            r#"{"id":17,"name":"swm1458-assigned","workspace":"default","phase":"Ready"}"#,
            r#"{"id":"sandbox-123","name":"swm1458-assigned","workspace":null,"phase":"Ready"}"#,
        ] {
            let runner = runner(state);
            assert!(matches!(
                deliver_openshell_with_runner(&runner, &recipient, &[], "message"),
                Err(DeliverError::NotSent(_))
            ));
            assert_eq!(runner.calls.borrow().len(), 1);
        }
    }

    #[test]
    #[trace("FR-19430-AC-5")]
    fn openshell_exact_not_found_is_terminal_but_uncertain_get_is_not() {
        let recipient = openshell_recipient();
        let absent = OpenshellRunner {
            outputs: RefCell::new(vec![herdr_cli::Output {
                status_code: 1,
                success: false,
                stdout: Vec::new(),
                stderr: format!(
                    "rpc error: code = NotFound desc = sandbox not found: {}",
                    recipient.sandbox_name
                )
                .into_bytes(),
            }]),
            calls: RefCell::default(),
        };
        assert!(matches!(
            deliver_openshell_with_runner(&absent, &recipient, &[], "message"),
            Err(DeliverError::Undeliverable(_))
        ));
        assert_eq!(absent.calls.borrow().len(), 1);

        let uncertain = OpenshellRunner {
            outputs: RefCell::new(vec![herdr_cli::Output {
                status_code: 1,
                success: false,
                stdout: Vec::new(),
                stderr: b"rpc error: code = Unavailable desc = gateway timeout".to_vec(),
            }]),
            calls: RefCell::default(),
        };
        assert!(matches!(
            deliver_openshell_with_runner(&uncertain, &recipient, &[], "message"),
            Err(DeliverError::NotSent(_))
        ));
        assert_eq!(uncertain.calls.borrow().len(), 1);
    }

    use super::*;

    #[test]
    #[trace("FR-014-AC-5")]
    fn only_verified_harness_kinds_accept_native_midturn_input() {
        let herdr = RealHerdr::default();
        assert!(herdr.accepts_midturn_input("codex"));
        assert!(herdr.accepts_midturn_input("claude"));
        for kind in ["", "unknown", "opencode", "future-harness"] {
            assert!(!herdr.accepts_midturn_input(kind));
        }
    }

    #[test]
    fn parses_all_known_statuses_and_falls_back_on_unknown() {
        for (raw, expect) in [
            ("idle", AgentStatus::Idle),
            ("done", AgentStatus::Done),
            ("working", AgentStatus::Working),
            ("blocked", AgentStatus::Blocked),
            ("unknown", AgentStatus::Unknown),
            ("something-future-herdr-adds", AgentStatus::Unknown),
        ] {
            assert_eq!(AgentStatus::parse(raw), expect);
        }
    }

    #[test]
    fn decodes_a_real_agent_get_result_including_session_id() {
        let raw = br#"{"result":{"agent":{"agent":"claude",
            "agent_session":{"agent":"claude","kind":"id","source":"herdr:claude",
            "value":"32eb5177-ab07-44ea-8363-7a93ad06b7a2"},
            "agent_status":"blocked","state_change_seq":251,"pane_id":"wE:p1"},
            "type":"agent_info"}}"#;
        let result: GetResult = herdr_cli::decode("herdr", raw, b"", true).unwrap();
        assert_eq!(result.agent.agent_status, "blocked");
        assert_eq!(result.agent.state_change_seq, 251);
        assert_eq!(
            result.agent.agent_session.map(|s| s.value),
            Some("32eb5177-ab07-44ea-8363-7a93ad06b7a2".to_owned())
        );
    }

    #[test]
    fn decodes_a_real_agent_get_result_with_no_session() {
        // Some agent kinds/states may not report agent_session at all.
        let raw = br#"{"result":{"agent":{"agent_status":"idle","state_change_seq":1}}}"#;
        let result: GetResult = herdr_cli::decode("herdr", raw, b"", true).unwrap();
        assert!(result.agent.agent_session.is_none());
    }

    /// Captured live: `herdr agent get w999:p999`, which exits 1 and writes
    /// the error envelope to *stderr*, not stdout (AGE-2013's PR review,
    /// finding 2).
    #[test]
    fn decodes_a_real_agent_not_found_stderr_envelope() {
        let stderr = br#"{"error":{"code":"agent_not_found","message":"agent target w999:p999 not found"},"id":"cli:agent:get"}"#;
        let err = herdr_cli::decode::<GetResult>("herdr", b"", stderr, false).unwrap_err();
        assert!(matches!(&err, ProcessError::Reported { code, .. } if code == AGENT_NOT_FOUND));
    }

    /// herdr reports a session as `id` or `path`: only an id is a session id, so
    /// a pane that reports a path shows no session (AGE-2033 review, finding 3).
    ///
    /// Tracing: TC-043-02
    /// ACs: FR-043-AC-2
    #[test]
    fn tc_043_02_a_path_session_in_agent_get_is_no_session() {
        let get = |kind: &str| {
            let raw = format!(
                r#"{{"result":{{"agent":{{"agent_session":{{"kind":"{kind}","value":"sess-1"}},
                "agent_status":"idle","state_change_seq":1}}}}}}"#
            );
            let result: GetResult = herdr_cli::decode("herdr", raw.as_bytes(), b"", true).unwrap();
            result.agent.agent_session.and_then(|s| s.session_id())
        };
        assert_eq!(get("id"), Some("sess-1".parse().unwrap()));
        assert_eq!(get("path"), None);
    }
}
