// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

use std::path::{Path, PathBuf};

use herdr_cli::{ProcessRunner, call};
use ix_trace_rs::implements;
use relay_core::{PaneId, SessionId};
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

#[implements("FR-075-AC-10")]
pub(super) fn resolve(
    runner: &impl ProcessRunner,
    pane: &PaneId,
    session: &SessionId,
) -> Result<Option<PathBuf>, DeliverError> {
    resolve_with(runner, pane, session, process_home)
}

fn resolve_with(
    runner: &impl ProcessRunner,
    pane: &PaneId,
    session: &SessionId,
    observe_home: impl FnOnce(u32) -> Result<Option<PathBuf>, DeliverError>,
) -> Result<Option<PathBuf>, DeliverError> {
    let Some(pid) = process_id(runner, pane)? else {
        return Ok(None);
    };
    let home = observe_home(pid)?;
    let result: GetResult = call(
        runner,
        "herdr",
        &["agent", "get", pane.as_str()],
        HERDR_CALL_TIMEOUT,
    )
    .map_err(|_| deferred("Codex recovery could not verify the session"))?;
    if result.agent.pane_id.as_ref() != Some(pane)
        || result
            .agent
            .agent_session
            .and_then(|state| state.session_id())
            .as_ref()
            != Some(session)
        || process_id(runner, pane)? != Some(pid)
    {
        return Err(deferred(
            "Codex recovery session or foreground process changed",
        ));
    }
    Ok(home)
}

#[cfg(target_os = "linux")]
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
    let descriptors = std::fs::read_dir(format!("/proc/{pid}/fd"))
        .map_err(|_| deferred("Codex recovery could not verify the open queue"))?;
    let mut queues = descriptors.take(256).flatten().filter_map(|entry| {
        let path = std::fs::read_link(entry.path()).ok()?;
        let name = path.file_name()?.to_str()?;
        (name.starts_with("queue_") && name.ends_with(".sqlite")).then_some(path)
    });
    if !queues
        .next()
        .is_some_and(|queue| queue.parent() == Some(home.as_path()))
        || queues.any(|queue| queue.parent() != Some(home.as_path()))
    {
        return Err(deferred(
            "Codex recovery process has no verified queue in its declared home",
        ));
    }
    Ok(Some(home))
}

#[cfg(not(target_os = "linux"))]
fn process_home(_pid: u32) -> Result<Option<PathBuf>, DeliverError> {
    Err(deferred(
        "Codex recovery cannot verify the embedded queue home on this host",
    ))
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
                resolve_with(&replies, &pane, &session, observe)
                    .ok()
                    .flatten(),
                accepted.then(|| home.clone())
            );
        }
    }
}
