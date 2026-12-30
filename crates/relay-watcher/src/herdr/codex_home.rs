// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

use std::path::{Path, PathBuf};

use herdr_cli::{ProcessRunner, call};
use ix_trace_rs::implements;
use relay_core::{PaneId, SessionId, work::WorkBinding};
use serde::Deserialize;

use super::{GetResult, HERDR_CALL_TIMEOUT};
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

fn deferred(reason: &str) -> DeliverError {
    DeliverError::Deferred(reason.into())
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
        .filter(|args| {
            args.first().is_some_and(|arg| {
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

/// Verifies the currently foreground embedded process, Herdr session, and its
/// queue home for a registered Codex recipient. The returned home is evidence
/// for the caller to compare with the persisted registration; it is not a
/// fallback routing home.
#[implements("FR-075-AC-10")]
pub(crate) fn resolve_registered(
    runner: &impl ProcessRunner,
    pane: &PaneId,
    session: &SessionId,
) -> Result<PathBuf, DeliverError> {
    resolve_with(runner, pane, session, None, process_home, || false)?.ok_or_else(|| {
        deferred("Codex recovery found no dedicated embedded queue home for the foreground process")
    })
}

/// Rechecks the exact idle embedded process named by a scoped queue's lease.
#[implements("FR-078-AC-6")]
pub(crate) fn resolve_scoped(
    runner: &impl ProcessRunner,
    binding: &WorkBinding,
    program: &str,
    idle_only: bool,
) -> Result<PathBuf, DeliverError> {
    resolve_with(
        runner,
        &binding.pane,
        &binding.session,
        Some((binding.process_id, idle_only)),
        process_home,
        || {
            relay_ops::work::resolve_work_snapshot_target(
                runner,
                Some(&binding.address),
                &binding.machine,
            )
            .is_ok_and(|current| {
                current.binding == *binding
                    && (!idle_only || matches!(current.status.as_str(), "idle" | "done"))
                    && (current
                        .declared_resume
                        .as_ref()
                        .is_some_and(|proof| proof.program == program)
                        || current.panes.iter().any(|pane| {
                            pane.pane == binding.pane
                                && pane.session.as_ref() == Some(&binding.session)
                        }))
            })
        },
    )?
    .ok_or_else(|| deferred("scoped wake requires a verified embedded Codex queue home"))
}

fn resolve_with(
    runner: &impl ProcessRunner,
    pane: &PaneId,
    session: &SessionId,
    expected: Option<(u32, bool)>,
    observe_home: impl FnOnce(u32) -> Result<Option<PathBuf>, DeliverError>,
    same_declared_resume: impl FnOnce() -> bool,
) -> Result<Option<PathBuf>, DeliverError> {
    let Some(pid) = process_id(runner, pane)? else {
        return Ok(None);
    };
    if expected.is_some_and(|(expected_pid, _)| expected_pid != pid) {
        return Err(deferred("scoped wake recipient process changed"));
    }
    let home = observe_home(pid)?;
    let result: GetResult = call(
        runner,
        "herdr",
        &["agent", "get", pane.as_str()],
        HERDR_CALL_TIMEOUT,
    )
    .map_err(|_| deferred("Codex recovery could not verify the session"))?;
    if result.agent.pane_id.as_ref() != Some(pane)
        || (expected.is_some_and(|(_, idle_only)| idle_only)
            && !matches!(result.agent.agent_status.as_str(), "idle" | "done"))
    {
        return Err(deferred(
            "Codex recovery session or foreground process changed",
        ));
    }
    let matches = match result.agent.agent_session {
        Some(state) => state.session_id().as_ref() == Some(session),
        None => expected.is_some() && same_declared_resume(),
    };
    if !matches || process_id(runner, pane)? != Some(pid) {
        return Err(deferred(
            "Codex recovery session or foreground process changed",
        ));
    }
    Ok(home)
}

fn process_home(pid: u32) -> Result<Option<PathBuf>, DeliverError> {
    use std::{fs::File, io::Read, os::unix::ffi::OsStrExt};
    const LIMIT: u64 = 64 * 1024;
    let mut environment = Vec::new();
    File::open(format!("/proc/{pid}/environ"))
        .and_then(|file| file.take(LIMIT + 1).read_to_end(&mut environment))
        .map_err(|_| {
            deferred("Codex recovery could not read the foreground process's queue home")
        })?;
    if environment.len() as u64 > LIMIT {
        return Err(deferred(
            "Codex recovery process environment exceeds the read bound",
        ));
    }
    let mut homes = environment
        .split(|&byte| byte == 0)
        .filter_map(|entry| entry.strip_prefix(b"CODEX_HOME="));
    let Some(home) = homes.next() else {
        return Ok(None);
    };
    let home = Path::new(std::ffi::OsStr::from_bytes(home));
    if !home.is_absolute() || homes.next().is_some() {
        return Err(deferred("Codex recovery queue home is ambiguous"));
    }
    let home = home
        .canonicalize()
        .map_err(|_| deferred("Codex recovery queue home cannot be resolved"))?;
    if !crate::codex::uses_queue_home(pid, &home) {
        return Err(deferred(
            "Codex recovery process has no verified queue in its declared home",
        ));
    }
    Ok(Some(home))
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, collections::VecDeque, time::Duration};

    use herdr_cli::{Output, ProcessError};
    use ix_trace_rs::trace;
    use serde_json::{Value, json};

    use super::*;

    #[test]
    #[trace("FR-075-AC-10")]
    fn native_queue_home_requires_the_same_registered_pane_and_foreground_process() {
        struct Replies(RefCell<VecDeque<Value>>);
        impl ProcessRunner for Replies {
            fn run(&self, _: &str, _: &[&str], _: Duration) -> Result<Output, ProcessError> {
                let result = self.0.borrow_mut().pop_front().unwrap();
                Ok(Output {
                    status_code: 0,
                    success: true,
                    stdout: serde_json::to_vec(&json!({"id":"fixture","result":result})).unwrap(),
                    stderr: vec![],
                })
            }
        }
        let pane: PaneId = "w11:p4P".parse().unwrap();
        let session: SessionId = "01a2c3b2-2b55-7583-813a-72189606510d".parse().unwrap();
        let proc = |pid| {
            json!({"process_info":{"pane_id":pane,"foreground_processes":[
                {"pid":pid,"argv":["/usr/bin/codex","--no-daemon"]}
            ]}})
        };
        let agent = |session: &str| {
            json!({"agent":{"agent":"codex","pane_id":pane,"agent_status":"done","state_change_seq":8943,
            "agent_session":{"agent":"codex","kind":"id","value":session}}})
        };
        let home = PathBuf::from("/fixture/coder-home");
        let observe = |pid| {
            assert_eq!(pid, 2610599);
            Ok(Some(home.clone()))
        };
        for (observed, process, accepted) in [
            (session.as_str(), 2610599, true),
            (session.as_str(), 2610600, false),
            ("a-different-session", 2610599, false),
        ] {
            let replies = Replies(RefCell::new(VecDeque::from([
                proc(2610599),
                agent(observed),
                proc(process),
            ])));
            assert_eq!(
                resolve_with(&replies, &pane, &session, None, observe, || false)
                    .ok()
                    .flatten(),
                accepted.then(|| home.clone())
            );
        }
    }

    #[test]
    #[trace("FR-078-AC-6")]
    fn scoped_home_refuses_pid_reuse_and_active_recipient_turn() {
        struct Replies(RefCell<VecDeque<Value>>);
        impl ProcessRunner for Replies {
            fn run(&self, _: &str, _: &[&str], _: Duration) -> Result<Output, ProcessError> {
                let result = self.0.borrow_mut().pop_front().unwrap();
                Ok(Output {
                    status_code: 0,
                    success: true,
                    stdout: serde_json::to_vec(&json!({"id":"fixture","result":result})).unwrap(),
                    stderr: vec![],
                })
            }
        }
        let pane = "w11:p4P".parse().unwrap();
        let session: SessionId = "01a2c3b2-2b55-7583-813a-72189606510d".parse().unwrap();
        let process = json!({"process_info":{"pane_id":pane,"foreground_processes":[
            {"pid":2610599,"argv":["/usr/bin/codex","--no-daemon"]}
        ]}});
        let working = json!({"agent":{"agent":"codex","pane_id":pane,
            "agent_status":"working","state_change_seq":8943,
            "agent_session":{"agent":"codex","kind":"id","value":session}}});
        let replies = Replies(RefCell::new(VecDeque::from([process.clone()])));
        assert!(
            resolve_with(
                &replies,
                &pane,
                &session,
                Some((2610600, true)),
                |_| { unreachable!("replaced process home must not be read") },
                || false
            )
            .is_err()
        );
        let replies = Replies(RefCell::new(VecDeque::from([process, working])));
        assert!(
            resolve_with(
                &replies,
                &pane,
                &session,
                Some((2610599, true)),
                |_| { Ok(Some(PathBuf::from("/fixture/coder-home"))) },
                || false
            )
            .is_err()
        );
    }
}
