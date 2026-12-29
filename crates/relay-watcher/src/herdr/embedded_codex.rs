// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! A recovery prompt for a Codex process that owns its embedded app server.

use std::path::Path;

use herdr_cli::{ProcessRunner, call};
use ix_trace_rs::implements;
use relay_core::{PaneId, SessionId};
use serde::Deserialize;

use super::{AgentStatus, GetResult, HERDR_CALL_TIMEOUT};
use crate::deliver::DeliverError;

#[derive(Deserialize)]
struct ProcessResult {
    process_info: ProcessInfo,
}

#[derive(Deserialize)]
struct ProcessInfo {
    pane_id: PaneId,
    foreground_processes: Vec<ForegroundProcess>,
}

#[derive(Deserialize)]
struct ForegroundProcess {
    pid: u32,
    argv: Option<Vec<String>>,
}

fn process_id(runner: &impl ProcessRunner, pane: &PaneId) -> Result<Option<u32>, DeliverError> {
    let result: ProcessResult = call(
        runner,
        "herdr",
        &["pane", "process-info", "--pane", pane.as_str()],
        HERDR_CALL_TIMEOUT,
    )
    .map_err(|_| deferred("Codex recovery could not read the foreground process"))?;
    let [process] = result.process_info.foreground_processes.as_slice() else {
        return Err(deferred(
            "Codex recovery found ambiguous foreground processes",
        ));
    };
    let argv = process
        .argv
        .as_deref()
        .filter(|argv| {
            argv.first().is_some_and(|arg| {
                Path::new(arg)
                    .file_name()
                    .is_some_and(|name| name == "codex")
            })
        })
        .ok_or_else(|| deferred("Codex recovery could not verify the foreground executable"))?;
    if result.process_info.pane_id != *pane || process.pid == 0 {
        return Err(deferred(
            "Codex recovery could not verify the foreground pane",
        ));
    }
    Ok(argv
        .iter()
        .skip(1)
        .take_while(|arg| *arg != "--")
        .any(|arg| arg == "--no-daemon")
        .then_some(process.pid))
}

fn ready(
    runner: &impl ProcessRunner,
    pane: &PaneId,
    session: &SessionId,
) -> Result<(u64, AgentStatus), DeliverError> {
    let result: GetResult = call(
        runner,
        "herdr",
        &["agent", "get", pane.as_str()],
        HERDR_CALL_TIMEOUT,
    )
    .map_err(|_| deferred("Codex recovery could not read the pane"))?;
    let agent = result.agent;
    let status = AgentStatus::parse(&agent.agent_status);
    if agent.pane_id.as_ref() != Some(pane)
        || agent
            .agent_session
            .and_then(|state| state.session_id())
            .as_ref()
            != Some(session)
        || !matches!(status, AgentStatus::Idle | AgentStatus::Done)
    {
        return Err(deferred(
            "Codex recovery session is no longer settled in the verified pane",
        ));
    }
    Ok((agent.state_change_seq, status))
}

fn deferred(reason: &str) -> DeliverError {
    DeliverError::Deferred(reason.into())
}

/// Use the foreground route only before the batch has been submitted to a daemon.
#[implements("FR-075-AC-10")]
pub(super) fn wake(
    runner: &impl ProcessRunner,
    pane: &PaneId,
    session: &SessionId,
    text: &str,
) -> Option<Result<(), DeliverError>> {
    let pid = match process_id(runner, pane) {
        Ok(Some(pid)) => pid,
        Ok(None) => return None,
        Err(error) => return Some(Err(error)),
    };
    Some(prompt(runner, pane, session, pid, text))
}

#[implements("FR-075-AC-10")]
fn prompt(
    runner: &impl ProcessRunner,
    pane: &PaneId,
    session: &SessionId,
    pid: u32,
    text: &str,
) -> Result<(), DeliverError> {
    let before = ready(runner, pane, session)?;
    let view = runner
        .run(
            "herdr",
            &[
                "pane",
                "read",
                pane.as_str(),
                "--source",
                "visible",
                "--format",
                "ansi",
                "--lines",
                "12",
            ],
            HERDR_CALL_TIMEOUT,
        )
        .map_err(|_| deferred("Codex recovery could not inspect the prompt"))?;
    if !view.success || !std::str::from_utf8(&view.stdout).is_ok_and(empty_composer) {
        return Err(deferred("Codex recovery did not find an empty prompt"));
    }
    if process_id(runner, pane)? != Some(pid) || ready(runner, pane, session)? != before {
        return Err(deferred(
            "Codex recovery pane changed before prompt submission",
        ));
    }
    call::<serde_json::Value>(
        runner,
        "herdr",
        &[
            "agent",
            "prompt",
            pane.as_str(),
            text,
            "--wait",
            "--until",
            "working",
            "--timeout",
            "5500",
        ],
        HERDR_CALL_TIMEOUT,
    )
    .map(|_| ())
    .map_err(DeliverError::from)
}

fn empty_composer(view: &str) -> bool {
    let Some((_, prompt)) = view.rsplit_once('›') else {
        return false;
    };
    let Some((style, rest)) = prompt
        .lines()
        .next()
        .and_then(|line| line.split_once("Ask Codex to do anything"))
    else {
        return false;
    };
    // The placeholder is dim even if a draft contains the exact same words.
    blank_sgr(style) && style.contains("\x1b[2m") && blank_sgr(rest)
}

fn blank_sgr(segment: &str) -> bool {
    let mut parts = segment.split('\x1b');
    parts.next().is_some_and(|plain| plain.trim().is_empty())
        && parts.all(|code| {
            code.strip_prefix('[')
                .and_then(|code| code.split_once('m'))
                .is_some_and(|(params, plain)| {
                    params.bytes().all(|b| b.is_ascii_digit() || b == b';')
                        && plain.trim().is_empty()
                })
        })
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, collections::VecDeque, time::Duration};

    use herdr_cli::{Output, ProcessError};
    use ix_trace_rs::trace;
    use serde_json::{Value, json};

    use super::*;

    const EMPTY: &str = include_str!("../../fixtures/codex-recovery/empty-prompt.ansi");
    const DRAFT: &str =
        include_str!("../../fixtures/codex-recovery/draft-with-placeholder-text.ansi");
    const MESSAGE: &str = include_str!("../../fixtures/codex-recovery/board-wake.txt");
    const PANE: &str = "w11:p4P";
    const SESSION: &str = "01a2c3b2-2b55-7583-813a-72189606510d";

    struct Herdr(RefCell<VecDeque<(Vec<&'static str>, String)>>);

    impl ProcessRunner for Herdr {
        fn run(&self, program: &str, args: &[&str], _: Duration) -> Result<Output, ProcessError> {
            assert_eq!(program, "herdr");
            let (expected, stdout) = self.0.borrow_mut().pop_front().unwrap();
            assert_eq!(args, expected.as_slice());
            Ok(Output {
                status_code: 0,
                success: true,
                stdout: stdout.into_bytes(),
                stderr: Vec::new(),
            })
        }
    }

    fn envelope(result: Value) -> String {
        json!({"id":"fixture","result":result}).to_string()
    }

    fn process(decoupled: bool) -> (Vec<&'static str>, String) {
        let argv = if decoupled {
            vec!["/usr/bin/codex", "--no-daemon"]
        } else {
            vec!["/usr/bin/codex"]
        };
        (
            vec!["pane", "process-info", "--pane", PANE],
            envelope(
                json!({"process_info":{"pane_id":PANE,"foreground_processes":[{"pid":2610599,"argv":argv}]}}),
            ),
        )
    }

    fn get(session: &str, seq: u64) -> (Vec<&'static str>, String) {
        (
            vec!["agent", "get", PANE],
            envelope(json!({"agent":{
                "agent":"codex","pane_id":PANE,"agent_status":"done","state_change_seq":seq,
                "agent_session":{"agent":"codex","kind":"id","value":session}
            }})),
        )
    }

    fn view(contents: &str) -> (Vec<&'static str>, String) {
        (
            vec![
                "pane", "read", PANE, "--source", "visible", "--format", "ansi", "--lines", "12",
            ],
            contents.into(),
        )
    }

    fn simulate(
        steps: impl IntoIterator<Item = (Vec<&'static str>, String)>,
    ) -> Option<Result<(), DeliverError>> {
        let herdr = Herdr(RefCell::new(steps.into_iter().collect()));
        let result = wake(
            &herdr,
            &PANE.parse().unwrap(),
            &SESSION.parse().unwrap(),
            MESSAGE.trim_end(),
        );
        assert!(herdr.0.into_inner().is_empty());
        result
    }

    #[test]
    #[trace("FR-075-AC-10")]
    fn real_board_wake_submits_to_the_verified_idle_embedded_process_and_waits_for_working() {
        assert_eq!(
            simulate([
                process(true),
                get(SESSION, 8943),
                view(EMPTY),
                process(true),
                get(SESSION, 8943),
                (
                    vec![
                        "agent",
                        "prompt",
                        PANE,
                        MESSAGE.trim_end(),
                        "--wait",
                        "--until",
                        "working",
                        "--timeout",
                        "5500"
                    ],
                    envelope(json!({"type":"agent_prompted","agent":{"agent_status":"working"}}))
                ),
            ]),
            Some(Ok(()))
        );
    }

    #[test]
    #[trace("FR-075-AC-10")]
    fn refuses_a_draft_or_a_pane_change_and_leaves_daemon_sessions_to_the_daemon() {
        assert!(matches!(
            simulate([process(true), get(SESSION, 8943), view(DRAFT)]),
            Some(Err(DeliverError::Deferred(_)))
        ));
        assert!(matches!(
            simulate([
                process(true),
                get(SESSION, 8943),
                view(EMPTY),
                process(true),
                get(SESSION, 8944)
            ]),
            Some(Err(DeliverError::Deferred(_)))
        ));
        assert!(matches!(
            simulate([
                process(true),
                get("01a2c3b9-70a5-7b81-aa0d-c3cdd400c37e", 8943)
            ]),
            Some(Err(DeliverError::Deferred(_)))
        ));
        assert_eq!(simulate([process(false)]), None);
    }
}
