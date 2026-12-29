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
use herdr_cli::ProcessRunner;
use ix_trace_rs::implements;
use relay_core::{MachineName, PaneId, Place, SessionId};
use relay_ops::{
    find::{AgentGetResult as GetResult, MachineView},
    herdr_check::HerdrCheck,
};

use crate::deliver::{DeliverError, Deliverer};

#[cfg(target_os = "linux")]
pub(crate) mod codex_home;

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
    /// Whether this adapter supplies complete topology for directory publication.
    /// Delivery-only adapters must not allocate observation fences or renew leases.
    fn directory_observations(&self) -> bool {
        false
    }
    /// Reads a pane's agent state. `Ok(None)` means herdr reports no agent in
    /// that pane (exited, replaced, or never one there).
    fn get(&self, pane: &PaneId) -> Result<Option<AgentGet>, ProcessError>;
    /// Resolve a verified embedded Codex session's own queue home before a recovery submission.
    fn codex_home(
        &self,
        _pane: &PaneId,
        _session: &SessionId,
    ) -> Result<Option<PathBuf>, DeliverError> {
        Ok(None)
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
}

/// herdr's code for "no agent in that pane" (`herdr agent get`). Reported as
/// `Ok(None)`, not an error, per AGE-2013: it means skip the lead, not fail
/// the tick.
const AGENT_NOT_FOUND: &str = "agent_not_found";

impl Herdr for RealHerdr {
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

    #[cfg(target_os = "linux")]
    fn codex_home(
        &self,
        pane: &PaneId,
        session: &SessionId,
    ) -> Result<Option<PathBuf>, DeliverError> {
        codex_home::resolve(&herdr_cli::RealProcessRunner, pane, session)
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

    fn deliver_openshell(
        &self,
        recipient: &relay_core::OpenShellRecipient,
        text: &str,
    ) -> Result<relay_core::receipts::DeliveryEvidence, DeliverError> {
        deliver_openshell_with_runner(&herdr_cli::RealProcessRunner, recipient, text)
    }
}

fn deliver_openshell_with_runner(
    runner: &impl herdr_cli::ProcessRunner,
    recipient: &relay_core::OpenShellRecipient,
    text: &str,
) -> Result<relay_core::receipts::DeliveryEvidence, DeliverError> {
    recipient
        .validate()
        .map_err(|error| DeliverError::Undeliverable(error.to_string()))?;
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
    let state_output = runner
        .run("openshell", &get_args, Duration::from_secs(8))
        .map_err(|error| DeliverError::NotSent(error.to_string()))?;
    if !state_output.success {
        let detail = String::from_utf8_lossy(&state_output.stderr).into_owned();
        if detail.to_ascii_lowercase().contains("not found") {
            return Err(DeliverError::Undeliverable(format!(
                "OpenShell sandbox is stopped; recipient is undeliverable: {detail}"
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
    if state["id"] != recipient.sandbox_id
        || state["name"] != recipient.sandbox_name
        || state["workspace"] != recipient.workspace
    {
        return Err(DeliverError::Undeliverable(
            "OpenShell sandbox identity changed; recipient is undeliverable".into(),
        ));
    }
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

    let exec = vec![
        "sandbox".to_owned(),
        "exec".to_owned(),
        recipient.sandbox_name.clone(),
        "--no-tty".to_owned(),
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
        "resume".to_owned(),
        "--json".to_owned(),
        recipient.thread_id.clone(),
        text.to_owned(),
    ];
    let exec_args = exec.iter().map(String::as_str).collect::<Vec<_>>();
    let output = runner
        .run("openshell", &exec_args, Duration::from_secs(30))
        .map_err(|error| {
            if matches!(error, ProcessError::Spawn { .. }) {
                DeliverError::NotSent(error.to_string())
            } else {
                DeliverError::Ambiguous(error.to_string())
            }
        })?;
    if !output.success {
        let detail = String::from_utf8_lossy(&output.stderr).into_owned();
        let lower = detail.to_ascii_lowercase();
        if ["not found", "not running", "stopped"]
            .iter()
            .any(|marker| lower.contains(marker))
        {
            return Err(DeliverError::Undeliverable(format!(
                "OpenShell sandbox is stopped; recipient is undeliverable: {detail}"
            )));
        }
        return Err(DeliverError::Ambiguous(format!(
            "OpenShell Codex resume exited {}: {detail}",
            output.status_code
        )));
    }
    Ok(relay_core::receipts::DeliveryEvidence::CodexQueued)
}

#[cfg(test)]
mod tests {
    use ix_trace_rs::trace;
    use std::cell::RefCell;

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
            outputs: RefCell::new(vec![herdr_cli::Output {
                status_code: 0,
                success: true,
                stdout: state.as_bytes().to_vec(),
                stderr: Vec::new(),
            }]),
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
    fn openshell_resume_pins_saved_sandbox_and_thread_identity() {
        let recipient = openshell_recipient();
        let runner = runner(
            r#"{"id":"sandbox-123","name":"swm1458-assigned","workspace":"default","phase":"Ready"}"#,
        );
        // Return a successful second command after the identity readback.
        runner.outputs.borrow_mut().push(herdr_cli::Output {
            status_code: 0,
            success: true,
            stdout: Vec::new(),
            stderr: Vec::new(),
        });

        assert_eq!(
            deliver_openshell_with_runner(&runner, &recipient, "please report back").unwrap(),
            relay_core::receipts::DeliveryEvidence::CodexQueued
        );
        let calls = runner.calls.borrow();
        assert_eq!(calls.len(), 2);
        assert!(
            calls[0]
                .windows(2)
                .any(|pair| pair[0] == "--gateway" && pair[1] == "swm1363-b")
        );
        assert!(calls[1].windows(2).any(|pair| {
            pair[0] == "CODEX_THREAD_ID=01a2c006-b93d-7671-b427-f0970a5fc1c3"
                && pair[1] == "--gateway"
        }));
        assert!(
            calls[1]
                .windows(2)
                .any(|pair| pair[0] == "resume" && pair[1] == "--json")
        );
        assert!(calls[1].iter().any(|arg| arg == &recipient.thread_id));
        assert!(calls[1].iter().any(|arg| arg == "please report back"));
    }

    #[test]
    fn openshell_replacement_is_dead_lettered_before_exec() {
        let recipient = openshell_recipient();
        let runner = runner(
            r#"{"id":"replacement-id","name":"swm1458-assigned","workspace":"default","phase":"Ready"}"#,
        );
        let error =
            deliver_openshell_with_runner(&runner, &recipient, "do not forward").unwrap_err();
        assert!(matches!(error, DeliverError::Undeliverable(_)));
        assert_eq!(runner.calls.borrow().len(), 1);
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
