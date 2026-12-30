// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! The Codex home of the process in a pane, read from that process.

use std::path::{Path, PathBuf};

use herdr_cli::{ProcessRunner, call};
use ix_trace_rs::implements;
#[cfg(target_os = "linux")]
use relay_core::work::WorkBinding;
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

/// A foreground Codex process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Foreground {
    pid: u32,
    /// Whether it runs its own app server and not the shared daemon's.
    embedded: bool,
}

/// The home a Codex process works in.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ProcessHome {
    path: PathBuf,
    /// Whether the process names it in `CODEX_HOME`; without that variable Codex uses the
    /// standard `~/.codex`.
    declared: bool,
}

fn deferred(reason: &str) -> DeliverError {
    DeliverError::Deferred(reason.into())
}

fn foreground(runner: &impl ProcessRunner, pane: &PaneId) -> Result<Foreground, DeliverError> {
    let result: ProcessResult = call(
        runner,
        "herdr",
        &["pane", "process-info", "--pane", pane.as_str()],
        HERDR_CALL_TIMEOUT,
    )
    .map_err(|_| deferred("Codex recovery could not read the foreground process"))?;
    let is_codex = |argv: &Vec<String>| {
        argv.first().is_some_and(|arg| {
            Path::new(arg)
                .file_name()
                .is_some_and(|name| name == "codex")
        })
    };
    // Codex may share the foreground with the launcher that started it.
    let mut codexes = result
        .process_info
        .foreground_processes
        .into_iter()
        .filter_map(|process| {
            let argv = process.argv.or_else(|| arguments(process.pid))?;
            is_codex(&argv).then_some((process.pid, argv))
        });
    let (pid, argv) = codexes
        .next()
        .ok_or_else(|| deferred("Codex recovery could not verify the foreground executable"))?;
    if codexes.next().is_some() {
        return Err(deferred(
            "Codex recovery found ambiguous foreground processes",
        ));
    }
    if result.process_info.pane_id != *pane || pid == 0 {
        return Err(deferred(
            "Codex recovery could not verify the foreground pane",
        ));
    }
    Ok(Foreground {
        pid,
        embedded: argv
            .iter()
            .skip(1)
            .take_while(|arg| *arg != "--")
            .any(|arg| arg == "--no-daemon"),
    })
}

/// The arguments of a process, for a Herdr that does not report them.
fn arguments(pid: u32) -> Option<Vec<String>> {
    let line = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    Some(
        line.split(|&byte| byte == 0)
            .map(|arg| String::from_utf8_lossy(arg).into_owned())
            .collect(),
    )
}

/// Verifies the foreground Codex process and Herdr session of a registered recipient and
/// returns the home that process works in, or `None` on a host where the home of a process
/// cannot be read.
///
/// # Errors
///
/// [`DeliverError::Deferred`] when the process or its session is not verified: that says
/// nothing about its home.
#[implements("FR-075-AC-10")]
pub(crate) fn resolve_registered(
    runner: &impl ProcessRunner,
    pane: &PaneId,
    session: &SessionId,
) -> Result<Option<PathBuf>, DeliverError> {
    let home = resolve_with(runner, pane, session, None, process_home, || false)?;
    Ok(home.map(|home| home.path))
}

/// Rechecks the exact idle embedded process named by a scoped queue's lease.
#[cfg(target_os = "linux")]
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
    .filter(|home| home.declared)
    .map(|home| home.path)
    .ok_or_else(|| deferred("scoped wake requires a verified embedded Codex queue home"))
}

fn resolve_with(
    runner: &impl ProcessRunner,
    pane: &PaneId,
    session: &SessionId,
    expected: Option<(u32, bool)>,
    observe_home: impl FnOnce(Foreground) -> Result<Option<ProcessHome>, DeliverError>,
    same_declared_resume: impl FnOnce() -> bool,
) -> Result<Option<ProcessHome>, DeliverError> {
    let process = foreground(runner, pane)?;
    if expected.is_some_and(|(expected_pid, _)| expected_pid != process.pid || !process.embedded) {
        return Err(deferred("scoped wake recipient process changed"));
    }
    let home = observe_home(process)?;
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
    if !matches || foreground(runner, pane)? != process {
        return Err(deferred(
            "Codex recovery session or foreground process changed",
        ));
    }
    Ok(home)
}

#[cfg(not(target_os = "linux"))]
fn process_home(_process: Foreground) -> Result<Option<ProcessHome>, DeliverError> {
    Ok(None)
}

#[cfg(target_os = "linux")]
fn process_home(process: Foreground) -> Result<Option<ProcessHome>, DeliverError> {
    use std::{fs::File, io::Read};
    const LIMIT: u64 = 64 * 1024;
    let mut environment = Vec::new();
    File::open(format!("/proc/{}/environ", process.pid))
        .and_then(|file| file.take(LIMIT + 1).read_to_end(&mut environment))
        .map_err(|_| {
            deferred("Codex recovery could not read the foreground process's queue home")
        })?;
    if environment.len() as u64 > LIMIT {
        return Err(deferred(
            "Codex recovery process environment exceeds the read bound",
        ));
    }
    let home = home_in(&environment)?;
    if process.embedded && home.declared && !crate::codex::uses_queue_home(process.pid, &home.path)
    {
        return Err(deferred(
            "Codex recovery process has no verified queue in its declared home",
        ));
    }
    Ok(Some(home))
}

/// The Codex home that a process with this environment uses.
#[cfg(any(target_os = "linux", test))]
#[implements("FR-075-AC-10")]
fn home_in(environment: &[u8]) -> Result<ProcessHome, DeliverError> {
    use std::os::unix::ffi::OsStrExt;
    let values = |name: &'static [u8]| {
        environment
            .split(|&byte| byte == 0)
            .filter_map(move |entry| entry.strip_prefix(name))
            .map(|value| Path::new(std::ffi::OsStr::from_bytes(value)))
    };
    let mut homes = values(b"CODEX_HOME=");
    let declared = homes.next();
    let path = match declared {
        Some(home) => home.to_owned(),
        None => values(b"HOME=")
            .next()
            .map(|home| home.join(".codex"))
            .ok_or_else(|| deferred("Codex recovery process has no home directory"))?,
    };
    if !path.is_absolute() || homes.next().is_some() {
        return Err(deferred("Codex recovery queue home is ambiguous"));
    }
    Ok(ProcessHome {
        path: path
            .canonicalize()
            .map_err(|_| deferred("Codex recovery queue home cannot be resolved"))?,
        declared: declared.is_some(),
    })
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
        let home = ProcessHome {
            path: PathBuf::from("/fixture/coder-home"),
            declared: true,
        };
        let observe = |process: Foreground| {
            assert_eq!(process.pid, 2610599);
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
    #[trace("FR-075-AC-10")]
    fn the_one_codex_among_the_foreground_processes_is_the_lanes_process() {
        struct Processes(Value);
        impl ProcessRunner for Processes {
            fn run(&self, _: &str, _: &[&str], _: Duration) -> Result<Output, ProcessError> {
                let result = json!({"process_info": {
                    "pane_id": "w1:p1", "foreground_processes": self.0
                }});
                Ok(Output {
                    status_code: 0,
                    success: true,
                    stdout: serde_json::to_vec(&json!({"id": "fixture", "result": result}))
                        .unwrap(),
                    stderr: vec![],
                })
            }
        }
        let pane: PaneId = "w1:p1".parse().unwrap();
        let codex = json!({"pid": 7, "argv": ["/opt/bin/codex", "--no-daemon"]});
        let launcher = json!({"pid": 6, "argv": ["node", "/opt/bin/codex", "--no-daemon"]});
        let found = |processes: Value| foreground(&Processes(processes), &pane).ok();
        let lane = Foreground {
            pid: 7,
            embedded: true,
        };
        assert_eq!(found(json!([codex, launcher])), Some(lane));
        assert_eq!(found(json!([launcher])), None);
        assert_eq!(found(json!([])), None);
        let second = json!({"pid": 8, "argv": ["codex", "exec"]});
        assert_eq!(found(json!([codex, second])), None);
        // A Herdr that gives no arguments: they are read from the process itself, and this
        // test is not Codex.
        assert_eq!(found(json!([{"pid": std::process::id()}])), None);
        #[cfg(target_os = "linux")]
        assert!(arguments(std::process::id()).is_some_and(|args| args.len() > 1));
    }

    #[test]
    #[trace("FR-075-AC-10")]
    fn a_process_without_a_declared_home_works_in_the_standard_one() {
        let user = tempfile::tempdir().unwrap();
        let standard = user.path().join(".codex");
        let own = user.path().join("own");
        std::fs::create_dir(&standard).unwrap();
        std::fs::create_dir(&own).unwrap();
        let environment = |codex: &str| {
            format!("PATH=/bin\0HOME={}\0{codex}", user.path().display()).into_bytes()
        };
        assert_eq!(
            home_in(&environment("")).unwrap(),
            ProcessHome {
                path: standard.canonicalize().unwrap(),
                declared: false,
            }
        );
        let declared = format!("CODEX_HOME={}\0", own.display());
        assert_eq!(
            home_in(&environment(&declared)).unwrap(),
            ProcessHome {
                path: own.canonicalize().unwrap(),
                declared: true,
            }
        );
        assert!(home_in(&environment("CODEX_HOME=relative\0")).is_err());
        assert!(home_in(b"PATH=/bin\0").is_err());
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
                |_| Ok(None),
                || false
            )
            .is_err()
        );
    }
}
