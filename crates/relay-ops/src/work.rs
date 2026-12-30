// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Measured session binding for work reports.

use crate::{OpsError, Result};
use herdr_cli::{ProcessRunner, call, with_machine};
use relay_core::codex_resume::{self, ResumeSite, VerifiedResume};
use relay_core::{
    Address, HerdrPlaceIds, MachineName, PaneId, Place, SessionId, TabId, WorkspaceId,
    work::WorkBinding,
};
use serde::Deserialize;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

// These are selected fields of Herdr's externally owned payload, as in find.rs.
// Unknown fields are not a version negotiation or a second wire schema.
#[derive(Debug, Deserialize)]
struct SnapshotResult {
    snapshot: Snapshot,
}
#[derive(Debug, Deserialize)]
struct Snapshot {
    panes: Vec<Pane>,
    workspaces: Vec<Workspace>,
    tabs: Vec<Tab>,
}
#[derive(Debug, Deserialize)]
struct Workspace {
    workspace_id: WorkspaceId,
    label: String,
}
#[derive(Debug, Deserialize)]
struct Tab {
    tab_id: TabId,
    label: String,
}
#[derive(Debug, Deserialize)]
struct Pane {
    pane_id: PaneId,
    workspace_id: WorkspaceId,
    tab_id: TabId,
    agent: Option<String>,
    agent_status: String,
    agent_session: Option<NativeSession>,
}
#[derive(Debug, Deserialize)]
struct NativeSession {
    agent: String,
    kind: String,
    value: String,
}
#[derive(Debug, Deserialize)]
struct ProcessResult {
    process_info: ProcessInfo,
}
#[derive(Debug, Deserialize)]
struct ProcessInfo {
    pane_id: Option<PaneId>,
    // Protocol 22 permits omission; no process evidence cannot establish a binding.
    #[serde(default)]
    foreground_processes: Vec<ForegroundProcess>,
}
#[derive(Debug, Deserialize)]
struct ForegroundProcess {
    name: String,
    pid: u32,
    // Native binaries may set their process name to a version string.
    argv0: Option<String>,
    // Protocol 22 makes argument details optional and nullable.
    argv: Option<Vec<String>>,
}

/// One observation of the bound lead and other pane agents on its machine.
#[derive(Clone, Debug)]
pub struct WorkObservation {
    /// Exact session incarnation observed.
    pub binding: WorkBinding,
    /// The native report was absent and the local launch proof supplied the thread.
    /// The caller must require the existing canonical scoped lease before use.
    pub declared_resume: Option<DeclaredResume>,
    /// Herdr's lead lifecycle state, distinct from ticket workflow.
    pub status: String,
    /// Other observable pane agent states, paired with verified native sessions.
    pub panes: Vec<PaneActivity>,
}

/// Supplemental placement tied to one generated role's exact scoped program.
#[derive(Clone, Debug)]
pub struct DeclaredResume {
    /// Exact protected program proved by the role files.
    pub program: String,
    /// Local place freshly corroborated by Herdr's process and topology.
    pub place: Place,
}

/// Session-qualified runtime activity of one pane agent.
#[derive(Clone, Debug)]
pub struct PaneActivity {
    /// Pane hosting the agent.
    pub pane: PaneId,
    /// Native session, when Herdr reports it.
    pub session: Option<SessionId>,
    /// Observed lifecycle state.
    pub status: String,
}

fn snapshot(runner: &impl ProcessRunner, remote: Option<&str>) -> Result<Snapshot> {
    let response: SnapshotResult = call(
        runner,
        "herdr",
        &with_machine(remote, &["api", "snapshot"]),
        Duration::from_secs(5),
    )?;
    Ok(response.snapshot)
}

fn foreground(
    runner: &impl ProcessRunner,
    remote: Option<&str>,
    pane: &Pane,
) -> Result<(ForegroundProcess, Option<PaneId>)> {
    let response: ProcessResult = call(
        runner,
        "herdr",
        &with_machine(
            remote,
            &["pane", "process-info", "--pane", pane.pane_id.as_str()],
        ),
        Duration::from_secs(5),
    )?;
    let kind = pane.agent.as_deref().ok_or(OpsError::WorkAgentAbsent)?;
    let mut processes = response
        .process_info
        .foreground_processes
        .into_iter()
        .filter(|p| {
            [Some(p.name.as_str()), p.argv0.as_deref()]
                .into_iter()
                .flatten()
                .any(|candidate| {
                    Path::new(candidate)
                        .file_name()
                        .is_some_and(|name| name == kind)
                })
        });
    let Some(process) = processes.next() else {
        return Err(OpsError::WorkProcessAmbiguous);
    };
    if process.pid == 0 || processes.next().is_some() {
        return Err(OpsError::WorkProcessAmbiguous);
    }
    Ok((process, response.process_info.pane_id))
}

fn process_session(pane: &Pane, process: &ForegroundProcess, kind: &str) -> Result<SessionId> {
    if pane.agent_session.as_ref().is_some_and(|s| s.agent != kind) {
        return Err(OpsError::WorkIdentityConflict);
    }
    let observed = pane
        .agent_session
        .as_ref()
        .filter(|s| s.kind == "id")
        .map(|s| s.value.parse())
        .transpose()?;
    // Only this measured direct invocation exposes an explicit native ID.
    // Flag values, profiles, prompts and --last are not identity evidence.
    let resumed = if kind == "codex" {
        process
            .argv
            .as_deref()
            .filter(|argv| argv.get(1).is_some_and(|a| a == "resume"))
            .and_then(|argv| argv.get(2))
            .filter(|id| !id.starts_with('-'))
            .map(|id| id.parse())
            .transpose()?
    } else {
        None
    };
    if observed.is_some() && resumed.is_some() && observed != resumed {
        return Err(OpsError::WorkIdentityConflict);
    }
    observed.or(resumed).ok_or(OpsError::WorkSessionUnavailable)
}

fn local_socket(runner: &impl ProcessRunner) -> Result<PathBuf> {
    #[derive(Deserialize)]
    struct ServerStatus {
        running: bool,
        compatible: bool,
        socket: PathBuf,
    }
    let output = runner.run(
        "herdr",
        &["status", "server", "--json"],
        Duration::from_millis(500),
    )?;
    let status: ServerStatus =
        serde_json::from_slice(&output.stdout).map_err(|_| OpsError::WorkSessionUnavailable)?;
    if !output.success || !status.running || !status.compatible || !status.socket.is_absolute() {
        return Err(OpsError::WorkSessionUnavailable);
    }
    Ok(status.socket)
}

fn declared_session(
    runner: &impl ProcessRunner,
    site: &ResumeSite<'_>,
    pane: &Pane,
) -> Result<VerifiedResume> {
    let proof = codex_resume::verify(site)
        .map_err(|_| OpsError::WorkSessionUnavailable)?
        .ok_or(OpsError::WorkSessionUnavailable)?;
    let current = snapshot(runner, None)?;
    let mut occupants = current.panes.iter().filter(|candidate| {
        candidate.agent.is_some()
            && candidate.workspace_id == pane.workspace_id
            && candidate.tab_id == pane.tab_id
    });
    let Some(here) = occupants.next() else {
        return Err(OpsError::WorkSessionReplaced);
    };
    let current_lane = current
        .workspaces
        .iter()
        .find(|workspace| workspace.workspace_id == here.workspace_id)
        .and_then(|workspace| {
            current
                .tabs
                .iter()
                .find(|tab| tab.tab_id == here.tab_id)
                .map(|tab| Address::new(site.machine.as_str(), &workspace.label, Some(&tab.label)))
        });
    if occupants.next().is_some()
        || here.pane_id != pane.pane_id
        || here.agent.as_deref() != Some("codex")
        || current_lane.is_none_or(|address| address.to_string() != site.lane)
        || here.agent_session.as_ref().is_some_and(|native| {
            native.agent != "codex" || native.kind != "id" || native.value != proof.session.as_str()
        })
        || current.panes.iter().any(|other| {
            other.pane_id != pane.pane_id
                && other.agent_session.as_ref().is_some_and(|native| {
                    native.kind == "id" && native.value == proof.session.as_str()
                })
        })
    {
        return Err(OpsError::WorkIdentityConflict);
    }
    let (foreground, reported_pane) = foreground(runner, None, here)?;
    if foreground.pid != site.process_id || reported_pane.as_ref() != Some(site.pane) {
        return Err(OpsError::WorkSessionReplaced);
    }
    codex_resume::verify(site)
        .map_err(|_| OpsError::WorkSessionUnavailable)?
        .filter(|confirmed| {
            confirmed.session == proof.session
                && confirmed.turn_id == proof.turn_id
                && confirmed.home == proof.home
                && confirmed.program == proof.program
        })
        .ok_or(OpsError::WorkSessionUnavailable)
}

fn observe_pane(
    runner: &impl ProcessRunner,
    remote: Option<&str>,
    view: &Snapshot,
    pane: &Pane,
    machine: MachineName,
    allow_declared_resume: bool,
) -> Result<WorkObservation> {
    let workspace = view
        .workspaces
        .iter()
        .find(|w| w.workspace_id == pane.workspace_id)
        .ok_or(OpsError::WorkTargetUnavailable)?;
    let tab = view
        .tabs
        .iter()
        .find(|t| t.tab_id == pane.tab_id)
        .ok_or(OpsError::WorkTargetUnavailable)?;
    let address = Address::new(machine.as_str(), &workspace.label, Some(&tab.label)).to_string();
    let (process, reported_pane) = foreground(runner, remote, pane)?;
    let kind = pane.agent.as_deref().ok_or(OpsError::WorkAgentAbsent)?;
    let declared_lead = remote.is_none()
        && kind == "codex"
        && pane
            .agent_session
            .as_ref()
            .is_none_or(|native| native.kind != "id")
        && codex_resume::requires_resume_proof(process.pid)
            .map_err(|_| OpsError::WorkSessionUnavailable)?;
    let declared_resume = declared_lead && pane.agent_session.is_none();
    if declared_lead
        && pane
            .agent_session
            .as_ref()
            .is_some_and(|native| native.kind != "id")
    {
        return Err(OpsError::WorkIdentityConflict);
    }
    let (session, program) = if declared_resume {
        if !allow_declared_resume || reported_pane.as_ref() != Some(&pane.pane_id) {
            return Err(OpsError::WorkSessionUnavailable);
        }
        let socket = local_socket(runner)?;
        let proof = declared_session(
            runner,
            &ResumeSite {
                machine: &machine,
                lane: &address,
                pane: &pane.pane_id,
                socket: &socket,
                process_id: process.pid,
            },
            pane,
        )?;
        (proof.session, Some(proof.program))
    } else {
        (process_session(pane, &process, kind)?, None)
    };
    let declared_resume = program.map(|program| DeclaredResume {
        program,
        place: Place {
            workspace: workspace.label.clone(),
            tab: tab.label.clone(),
            herdr_ids: Some(HerdrPlaceIds {
                workspace: workspace.workspace_id.clone(),
                tab: tab.tab_id.clone(),
                pane: pane.pane_id.clone(),
                session_id: session.clone(),
                verified_at_ms: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |duration| {
                        i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
                    }),
            }),
        },
    });
    Ok(WorkObservation {
        binding: WorkBinding {
            machine,
            pane: pane.pane_id.clone(),
            session,
            process_id: process.pid,
            kind: kind.to_owned(),
            address,
        },
        declared_resume,
        status: pane.agent_status.clone(),
        panes: view
            .panes
            .iter()
            .filter(|p| p.agent.is_some())
            .map(|p| PaneActivity {
                pane: p.pane_id.clone(),
                session: p
                    .agent_session
                    .as_ref()
                    .filter(|s| s.kind == "id" && p.agent.as_deref() == Some(s.agent.as_str()))
                    .and_then(|s| s.value.parse().ok()),
                status: p.agent_status.clone(),
            })
            .collect(),
    })
}

/// Resolves an explicit Herdr address, or the calling pane when omitted.
/// Refuses multiple occupants and unavailable native identity; never uses titles.
pub fn resolve_work_target(
    runner: &impl ProcessRunner,
    target: Option<&str>,
    local_machine: &MachineName,
) -> Result<WorkObservation> {
    resolve_work_target_inner(runner, target, local_machine, false)
}

/// Resolve a work snapshot or scoped wake recipient. A declared resume can
/// establish the native thread only locally, and only when Herdr lacks the
/// attachment. Callers must match its existing scoped registration.
pub fn resolve_work_snapshot_target(
    runner: &impl ProcessRunner,
    target: Option<&str>,
    local_machine: &MachineName,
) -> Result<WorkObservation> {
    resolve_work_target_inner(runner, target, local_machine, true)
}

fn resolve_work_target_inner(
    runner: &impl ProcessRunner,
    target: Option<&str>,
    local_machine: &MachineName,
    allow_declared_resume: bool,
) -> Result<WorkObservation> {
    let address = target.map(str::parse::<Address>).transpose()?;
    let machine: MachineName = address
        .as_ref()
        .map_or(local_machine.as_str(), Address::server)
        .parse()?;
    let remote = (machine != *local_machine).then_some(machine.as_str());
    let view = snapshot(runner, remote)?;
    let caller = if address.is_none() {
        Some(
            std::env::var("HERDR_PANE_ID")
                .map_err(|_| OpsError::WorkTargetUnavailable)?
                .parse::<PaneId>()?,
        )
    } else {
        None
    };
    let candidates: Vec<_> = view
        .panes
        .iter()
        .filter(|pane| {
            if pane.agent.is_none() {
                return false;
            }
            if let Some(caller) = &caller {
                return &pane.pane_id == caller;
            }
            let Some(workspace) = view
                .workspaces
                .iter()
                .find(|w| w.workspace_id == pane.workspace_id)
            else {
                return false;
            };
            let Some(tab) = view.tabs.iter().find(|t| t.tab_id == pane.tab_id) else {
                return false;
            };
            address.as_ref().is_some_and(|a| {
                a.selects(&Address::with_pane(
                    machine.as_str(),
                    &workspace.label,
                    &tab.label,
                    pane.pane_id.as_str(),
                ))
            })
        })
        .collect();
    let [pane] = candidates.as_slice() else {
        return Err(OpsError::WorkTargetCardinality {
            matches: candidates.len(),
        });
    };
    observe_pane(
        runner,
        remote,
        &view,
        pane,
        machine.clone(),
        allow_declared_resume,
    )
}

/// Observes the original pane and refuses to inherit another session's reports.
pub fn observe_work_binding(
    runner: &impl ProcessRunner,
    binding: &WorkBinding,
    local_machine: &MachineName,
) -> Result<WorkObservation> {
    let remote = (binding.machine != *local_machine).then_some(binding.machine.as_str());
    let view = snapshot(runner, remote)?;
    let pane = view
        .panes
        .iter()
        .find(|p| p.pane_id == binding.pane)
        .ok_or(OpsError::WorkSessionReplaced)?;
    let observation = observe_pane(runner, remote, &view, pane, binding.machine.clone(), false)?;
    if observation.binding.session != binding.session
        || observation.binding.process_id != binding.process_id
        || observation.binding.kind != binding.kind
    {
        return Err(OpsError::WorkSessionReplaced);
    }
    Ok(observation)
}
