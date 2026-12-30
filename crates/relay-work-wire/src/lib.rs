// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Work history contract (events version 1, snapshot version 3) shared by the relay producer and metrics readers.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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
pub const SNAPSHOT_VERSION: u32 = 3;

/// Verified current report used to bootstrap a collector without inventing history.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    /// Protocol version: 3 since the lane scope record.
    pub version: u32,
    /// Observation instant; this is not a historical assignment start.
    pub observed_at_ms: i64,
    /// Live verified process incarnation.
    pub binding: Binding,
    /// Current assignments, which may predate transition instrumentation.
    pub assignments: Vec<Assignment>,
    /// The scope of the binding's lane, absent when none is set.
    pub scope: Option<LaneScope>,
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
    /// Who paused the lane: the operator's lane address or `operator@<machine>`, or the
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

/// What kind of work a scope ref names.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "lowercase")]
pub enum ScopeRefKind {
    /// A tracker initiative, by UUID.
    Initiative,
    /// A tracker project, by UUID.
    Project,
    /// A tracker ticket, by identifier such as `SWM-753`.
    Ticket,
}

impl ScopeRefKind {
    /// The stable lowercase name used in JSON and text output.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Initiative => "initiative",
            Self::Project => "project",
            Self::Ticket => "ticket",
        }
    }
}

/// One resolved piece of work a scope covers.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ScopeRef {
    /// Which kind of work `id` names.
    pub kind: ScopeRefKind,
    /// Stable id: the initiative or project UUID, or the ticket identifier.
    pub id: String,
    /// Display name from the tracker; absent when the writer had none.
    #[serde(default)]
    pub label: Option<String>,
}

/// The work one lane covers: ordered refs plus an optional description, written by
/// `ix-board scope set` and read by every reader of the relay.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LaneScope {
    /// The refs, in the writer's order; never empty.
    pub refs: Vec<ScopeRef>,
    /// Optional free-text description of the work.
    #[serde(default)]
    pub description: Option<String>,
    /// Who set the scope.
    pub set_by: String,
    /// Relay time when the scope was set, in Unix milliseconds.
    pub set_at_ms: i64,
}

/// Persisted assignment generation shared by scope writers and verified readers.
///
/// Unknown fields remain accepted for compatibility with existing epoch readers.
/// Every known field is required; readers separately verify it against the current scope.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct AssignmentEpochs {
    /// Exact scope revision at the assignment commit.
    pub revision: String,
    /// Stored scope commit time in Unix milliseconds.
    pub set_at_ms: i64,
    /// Assignment time for each explicit ticket, retained across approved appends.
    pub tickets: BTreeMap<String, i64>,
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
