// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Work history contract (events version 1, snapshot version 2) shared by the relay producer and metrics readers.
use serde::{Deserialize, Serialize};

/// Verified source session incarnation; pane names never substitute for session identity.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    /// Native host identity.
    pub machine: String,
    /// Native pane identity.
    pub pane: String,
    /// Harness session identity.
    pub session: String,
    /// Process incarnation.
    pub process_id: u32,
    /// Harness kind.
    pub kind: String,
    /// Canonical reporting address.
    pub address: String,
}
impl Binding {
    /// Stable process-incarnation identity, distinct from display address.
    pub fn key(&self) -> String {
        format!("{}:{}:{}", self.machine, self.session, self.process_id)
    }
}
/// Lead-reported assignment state; distinct from observed execution.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AssignmentStatus {
    /// Reported active assignment.
    Running,
    /// Reported wait.
    Waiting,
    /// Stage completed, not necessarily its ticket.
    Done,
    /// Stage failed.
    Failed,
    /// Stage canceled.
    Canceled,
}
/// An explicit assignment; names and identities are never Prometheus labels.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Assignment {
    /// Native assignment identity.
    pub agent_id: String,
    /// Display name retained only in the bounded journal.
    pub name: String,
    /// Native ticket identifier.
    pub ticket: String,
    /// Reported stage/role; reduced to a bounded stage enum for export.
    pub role: String,
    /// Reported state.
    pub status: AssignmentStatus,
    /// Separate pane, if present.
    pub pane: Option<String>,
    /// Separate pane's verified session, required when pane is present.
    pub session: Option<String>,
    /// Original producer timestamp.
    pub reported_at_ms: i64,
}
/// Immutable transition emitted atomically with current work state.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Change {
    /// Assignment/stage update.
    Agent {
        /// Explicit assignment.
        agent: Assignment,
    },
    /// Removal never proves ticket completion.
    Remove {
        /// Removed native ID.
        agent_id: String,
    },
    /// Explicit pause/resume correction.
    Activity {
        /// True for a pause.
        paused: bool,
    },
}
/// Transition with stable source event identity and server timestamp.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Event {
    /// Stable Redis stream ID.
    pub id: String,
    /// Source server time.
    pub at_ms: i64,
    /// Verified reporting incarnation.
    pub binding: Binding,
    /// Typed transition.
    pub change: Change,
}
/// Read-only history page; same schema as relay-core WorkEventPage.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EventPage {
    /// Protocol version.
    pub version: u32,
    /// Retained complete-history lower bound.
    pub available_from_ms: Option<i64>,
    /// Redis server observation instant.
    pub observed_at_ms: i64,
    /// Cursor preceded retained history.
    pub truncated: bool,
    /// Next exclusive cursor.
    pub next_cursor: String,
    /// More events remain.
    pub has_more: bool,
    /// Ordered transitions.
    pub events: Vec<Event>,
}

/// The [`Snapshot`] protocol version.
pub const SNAPSHOT_VERSION: u32 = 2;

/// Verified current report used to bootstrap a collector without inventing history.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    /// Protocol version: 2 since the lane focus and pause record.
    pub version: u32,
    /// Observation instant; this is not a historical assignment start.
    pub observed_at_ms: i64,
    /// Live verified process incarnation.
    pub binding: Binding,
    /// Current assignments, which may predate transition instrumentation.
    pub assignments: Vec<Assignment>,
    /// The lane focus set by this session, absent when it set none. Its summary is private
    /// text and is always absent here.
    pub focus: Option<LaneFocus>,
    /// The pause in force at `observed_at_ms`: an unexpired operator pause of the lane, else
    /// the session's own pause. Absent when the lane is not paused.
    pub paused: Option<Pause>,
}

/// One lane pause. An operator pause names the lane by address and always expires; a
/// session's own pause has no expiry and no reason.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Pause {
    /// Unix milliseconds when the pause ends; readers treat a pause at or past it as ended.
    /// Absent for a session's own pause, which lasts until the session resumes.
    pub until_ms: Option<i64>,
    /// Why the lane is paused; required for an operator pause.
    pub reason: Option<String>,
    /// Who paused the lane: the operator's lane address or `orchestrator@<machine>`, or the
    /// paused session's own address.
    pub by: String,
    /// Unix milliseconds when the pause was set.
    pub at_ms: i64,
}

impl Pause {
    /// Whether the pause is in force at `now_ms`: one without an end always is.
    #[must_use]
    pub fn in_force(&self, now_ms: i64) -> bool {
        self.until_ms.is_none_or(|until| now_ms < until)
    }
}

/// What kind of thing a lane focus names.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum FocusTargetKind {
    /// A tracker ticket, such as `SWM-753`.
    Ticket,
    /// A tracker project.
    Project,
    /// A tracker initiative.
    Initiative,
    /// A named focus definition of `agent-msg focuses`.
    Named,
}

impl FocusTargetKind {
    /// The stable lowercase name used in JSON and text output.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ticket => "ticket",
            Self::Project => "project",
            Self::Initiative => "initiative",
            Self::Named => "named",
        }
    }
}

/// The typed thing a lane focus names.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FocusTarget {
    /// Which kind of thing `id` names.
    pub kind: FocusTargetKind,
    /// Stable id: the ticket identifier, the project or initiative UUID, or the named focus
    /// ID.
    pub id: String,
    /// Display name from the tracker or the named focus definition; absent when it could not
    /// be read.
    pub label: Option<String>,
}

/// What one lane is on now, set by `agent-msg focus`.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LaneFocus {
    /// The lane, as a full `server:workspace:tab` address.
    pub lane: String,
    /// The native session that set the focus.
    pub session: String,
    /// What the lane is on.
    pub target: FocusTarget,
    /// Optional plain-language summary of the work on the target.
    pub summary: Option<String>,
    /// Relay time when the focus was set, in Unix milliseconds.
    pub set_at_ms: i64,
}

impl LaneFocus {
    /// Whether the focus belongs to `session`, the session now registered at its lane. A
    /// focus set by an earlier session of the lane is not current.
    #[must_use]
    pub fn is_current(&self, session: Option<&str>) -> bool {
        session == Some(self.session.as_str())
    }
}

/// One operator pause in force, named by its lane: the `pauses` entries of `agent-msg who
/// --json`, listed whether or not the lane has a live binding.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LanePauseRecord {
    /// The paused lane, a full `server:workspace:tab` address.
    pub lane: String,
    /// Unix milliseconds, by the relay clock, when the pause ends.
    pub until_ms: Option<i64>,
    /// Why the lane is paused.
    pub reason: Option<String>,
    /// Who paused the lane.
    pub by: String,
    /// Unix milliseconds, by the relay clock, when the pause was set.
    pub at_ms: i64,
}

impl LanePauseRecord {
    /// The record of `pause` on `lane`.
    #[must_use]
    pub fn new(lane: String, pause: Pause) -> Self {
        Self {
            lane,
            until_ms: pause.until_ms,
            reason: pause.reason,
            by: pause.by,
            at_ms: pause.at_ms,
        }
    }
}
