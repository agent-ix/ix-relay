//! Shared operator-set lane metadata used by `agent-msg who`: focus, pause and capacity.

use ix_trace_rs::implements;
use serde::{Deserialize, Serialize};

use crate::{MachineName, SessionId};

/// Safe, fixed diagnostics for a capacity-store failure. Raw Redis replies and
/// stored JSON are never copied into telemetry or doctor output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapacityFailure {
    /// The store did not answer within the read budget.
    Timeout,
    /// The capacity key is not a Redis hash.
    WrongType,
    /// A stored capacity record cannot be decoded.
    Parse,
    /// Another store read failure.
    Unreadable,
}

impl CapacityFailure {
    /// Every supported class, for fixed-cardinality diagnostic series.
    pub const ALL: [Self; 4] = [
        Self::Timeout,
        Self::WrongType,
        Self::Parse,
        Self::Unreadable,
    ];

    /// Classifies the typed store error without inspecting its display text.
    #[implements("FR-070-AC-5")]
    pub fn from_error(error: &crate::Error) -> Self {
        match error {
            crate::Error::Decode { .. } => Self::Parse,
            crate::Error::Redis(error) if error.is_timeout() => Self::Timeout,
            crate::Error::Redis(error) if error.code() == Some("WRONGTYPE") => Self::WrongType,
            _ => Self::Unreadable,
        }
    }

    /// Stable diagnostic class, also used as a telemetry label.
    #[implements("FR-070-AC-5")]
    pub fn class(self) -> &'static str {
        match self {
            Self::Timeout => "timeout",
            Self::WrongType => "wrong_type",
            Self::Parse => "parse",
            Self::Unreadable => "unreadable",
        }
    }

    /// Bounded explanation that contains no input, key, endpoint or credentials.
    #[implements("FR-070-AC-5")]
    pub fn message(self) -> &'static str {
        match self {
            Self::Timeout => "capacity store read exceeded its time budget",
            Self::WrongType => "capacity store key must be a Redis hash",
            Self::Parse => "capacity record does not match the stored JSON schema",
            Self::Unreadable => "capacity store read failed",
        }
    }
}

/// A server capacity value violates a storage or display bound.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ServerCapacityError {
    /// CPU core count must be positive.
    #[error("cores must be greater than zero")]
    ZeroCores,
    /// RAM amount must be positive.
    #[error("ram_mib must be greater than zero")]
    ZeroRam,
    /// An explicit max-agent limit must be positive.
    #[error("max_agents must be greater than zero when set")]
    ZeroMaxAgents,
    /// An owner rule is empty.
    #[error("owner rule must not be empty")]
    OwnerRuleLength,
    /// An owner rule contains a character that is unsafe to display.
    #[error("owner rule contains unsafe display text")]
    UnsafeOwnerRule,
}

/// Longest operator pause: 14 days, in milliseconds.
pub const MAX_OPERATOR_PAUSE_MS: i64 = 14 * 24 * 60 * 60 * 1_000;
/// Longest pause reason, in bytes.
pub const MAX_PAUSE_REASON_BYTES: usize = 512;
/// Longest focus summary, in bytes.
pub const MAX_FOCUS_SUMMARY_BYTES: usize = 512;
/// Longest focus target id or label, in bytes.
pub const MAX_FOCUS_TARGET_BYTES: usize = 256;

/// A lane pause, shared with the work snapshot contract.
pub use relay_work_wire::Pause as LanePause;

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
    /// ID. When the tracker could not be read, the selector as given.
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
    pub session: SessionId,
    /// What the lane is on.
    pub target: FocusTarget,
    /// Optional plain-language summary of the work on the target.
    pub summary: Option<String>,
    /// Relay time when the focus was set, in Unix milliseconds.
    pub set_at_ms: i64,
}

/// A lane focus or lane pause value violates its bounds or the caller's role.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LaneError {
    /// The lane is not a full `server:workspace:tab` address.
    #[error("invalid lane: expected a full server:workspace:tab address")]
    InvalidLane,
    /// A field is empty, unsafe to display, or too long.
    #[error("invalid {field}: empty, too long, or unsafe to display")]
    InvalidField {
        /// The rejected field.
        field: &'static str,
    },
    /// The caller does not hold the orchestrator role.
    #[error(
        "not_orchestrator: set `[assign] orchestrator = true` in config.toml to pause another lane"
    )]
    NotOrchestrator,
    /// An operator pause needs an end time later than now.
    #[error("pause end is not in the future")]
    PauseEnded,
    /// An operator pause may last at most 14 days.
    #[error("pause end is more than 14 days away")]
    PauseTooLong,
}

fn bounded_text(value: &str, field: &'static str, max: usize) -> Result<(), LaneError> {
    if value.trim().is_empty() || value.len() > max || value != crate::text::sanitise_line(value) {
        return Err(LaneError::InvalidField { field });
    }
    Ok(())
}

/// The canonical text of a lane address: a full `server:workspace:tab`, no pane.
///
/// # Errors
/// [`LaneError::InvalidLane`] for anything else.
pub fn canonical_lane(lane: &str) -> Result<String, LaneError> {
    crate::assignment::lane_address(lane)
        .map(|address| address.to_string())
        .map_err(|_| LaneError::InvalidLane)
}

impl FocusTarget {
    /// Checks the id and label bounds.
    ///
    /// # Errors
    /// [`LaneError::InvalidField`] for an empty, unsafe or oversized id or label.
    pub fn validate(&self) -> Result<(), LaneError> {
        bounded_text(&self.id, "focus target id", MAX_FOCUS_TARGET_BYTES)?;
        if let Some(label) = &self.label {
            bounded_text(label, "focus target label", MAX_FOCUS_TARGET_BYTES)?;
        }
        Ok(())
    }
}

impl LaneFocus {
    /// Checks the lane, target and summary bounds.
    ///
    /// # Errors
    /// [`LaneError`] for a lane that is not canonical or a field out of bounds.
    #[implements("FR-057-AC-1")]
    pub fn validate(&self) -> Result<(), LaneError> {
        if canonical_lane(&self.lane)? != self.lane {
            return Err(LaneError::InvalidLane);
        }
        self.target.validate()?;
        if let Some(summary) = &self.summary {
            bounded_text(summary, "focus summary", MAX_FOCUS_SUMMARY_BYTES)?;
        }
        Ok(())
    }

    /// The tracker selection a ticket, project or initiative focus names, for the monitor's
    /// scope. A named focus has none here: its definition carries its own selection.
    #[must_use]
    #[implements("FR-048-AC-9")]
    pub fn scope(&self) -> Option<crate::work::WorkScope> {
        let id = vec![self.target.id.clone()];
        let mut scope = crate::work::WorkScope {
            reported_at_ms: self.set_at_ms,
            ..Default::default()
        };
        match self.target.kind {
            FocusTargetKind::Ticket => scope.tickets = id,
            FocusTargetKind::Project => scope.projects = id,
            FocusTargetKind::Initiative => scope.initiatives = id,
            FocusTargetKind::Named => return None,
        }
        Some(scope)
    }
}

/// Checks an operator pause at `now_ms`: an end within 14 days, a reason, and a writer.
///
/// # Errors
/// [`LaneError`] for a missing or past end, an end more than 14 days away, or an empty,
/// unsafe or oversized reason or writer.
#[implements("FR-076-AC-2")]
pub fn validate_operator_pause(pause: &LanePause, now_ms: i64) -> Result<(), LaneError> {
    let until = pause.until_ms.ok_or(LaneError::PauseEnded)?;
    if until <= now_ms {
        return Err(LaneError::PauseEnded);
    }
    if until.saturating_sub(now_ms) > MAX_OPERATOR_PAUSE_MS {
        return Err(LaneError::PauseTooLong);
    }
    bounded_text(
        pause.reason.as_deref().unwrap_or_default(),
        "pause reason",
        MAX_PAUSE_REASON_BYTES,
    )?;
    bounded_text(&pause.by, "pause writer", 256)
}

/// Explicit capacity entered by an operator for one relay server.
///
/// RAM is measured in mebibytes (MiB). Capacity is never inferred from host
/// telemetry: it is a planning annotation, not a live resource measurement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerCapacity {
    /// Server identity as used in relay addresses.
    pub machine: MachineName,
    /// Number of CPU cores the operator allocates to agent work.
    pub cores: u32,
    /// Allocated memory in mebibytes (MiB).
    pub ram_mib: u64,
    /// Maximum number of agent lanes the operator plans to run here.
    pub max_agents: Option<u32>,
    /// Operator-entered constraints for work on this server.
    pub owner_rules: Vec<String>,
    /// Unix milliseconds when this capacity was set.
    pub set_at_ms: i64,
}

impl ServerCapacity {
    /// Build a capacity record after checking that its numbers and display text
    /// fit the relay's documented bounds. `max_agents: None` means no stated
    /// maximum; it does not cause a capacity estimate to be inferred.
    pub fn try_new(
        machine: MachineName,
        cores: u32,
        ram_mib: u64,
        max_agents: Option<u32>,
        owner_rules: Vec<String>,
        set_at_ms: i64,
    ) -> Result<Self, ServerCapacityError> {
        let record = Self {
            machine,
            cores,
            ram_mib,
            max_agents,
            owner_rules,
            set_at_ms,
        };
        record.validate()?;
        Ok(record)
    }

    /// Validate a record after construction or deserialization.
    pub fn validate(&self) -> Result<(), ServerCapacityError> {
        if self.cores == 0 {
            return Err(ServerCapacityError::ZeroCores);
        }
        if self.ram_mib == 0 {
            return Err(ServerCapacityError::ZeroRam);
        }
        if self.max_agents == Some(0) {
            return Err(ServerCapacityError::ZeroMaxAgents);
        }
        for rule in &self.owner_rules {
            if rule.is_empty() {
                return Err(ServerCapacityError::OwnerRuleLength);
            }
            if rule
                .chars()
                .any(|ch| crate::text::is_unsafe_char(ch) || ch == '\n' || ch == '\t')
            {
                return Err(ServerCapacityError::UnsafeOwnerRule);
            }
        }
        Ok(())
    }
}

/// Whether a focus record is older than the configured freshness window.
/// Future timestamps are considered fresh, accommodating small clock skew.
#[must_use]
pub fn focus_is_stale(now_ms: i64, set_at_ms: i64, max_age_ms: u64) -> bool {
    now_ms
        .checked_sub(set_at_ms)
        .is_some_and(|age| age >= 0 && u64::try_from(age).is_ok_and(|age| age > max_age_ms))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ix_trace_rs::trace;

    #[trace("FR-070-AC-5")]
    #[test]
    fn capacity_failure_classes_are_fixed_and_do_not_include_raw_errors() {
        use std::io;
        for (error, expected) in [
            (io::ErrorKind::TimedOut, CapacityFailure::Timeout),
            (
                io::ErrorKind::ConnectionRefused,
                CapacityFailure::Unreadable,
            ),
        ] {
            let error = crate::Error::Redis(redis::RedisError::from(io::Error::new(
                error,
                "secret-token",
            )));
            let failure = CapacityFailure::from_error(&error);
            assert_eq!(failure, expected);
            assert!(failure.message().len() <= 80);
            assert!(!failure.message().contains("secret-token"));
            let json = serde_json::to_string(&failure).unwrap();
            assert_eq!(
                serde_json::from_str::<CapacityFailure>(&json).unwrap(),
                failure
            );
        }
    }

    /// Trace: FR-057-AC-4, FR-057-AC-5
    #[test]
    fn focus_staleness_marks_old_records_without_hiding_future_records() {
        assert!(!focus_is_stale(10_000, 9_000, 1_000));
        assert!(focus_is_stale(10_001, 9_000, 1_000));
        assert!(!focus_is_stale(9_000, 10_000, 1_000));
    }

    #[test]
    fn capacity_json_names_ram_unit_explicitly() {
        let capacity = ServerCapacity {
            machine: "node-a".parse().expect("valid machine name"),
            cores: 8,
            ram_mib: 16_384,
            max_agents: Some(12),
            owner_rules: vec!["Kani-only".to_owned()],
            set_at_ms: 42,
        };
        let value = serde_json::to_value(capacity).expect("serialize capacity");
        assert_eq!(value["ram_mib"], 16_384);
        assert_eq!(value["max_agents"], 12);
        assert_eq!(value["owner_rules"][0], "Kani-only");
    }

    #[test]
    fn capacity_constructor_accepts_unbounded_agent_limit_and_rules() {
        let long_rule = "r".repeat(501);
        let many_rules = std::iter::repeat_n(long_rule, 33).collect::<Vec<_>>();
        let capacity = ServerCapacity::try_new(
            "node-a".parse().expect("valid machine name"),
            8,
            16_384,
            None,
            many_rules,
            42,
        )
        .expect("valid operator capacity");
        assert_eq!(capacity.max_agents, None);
        assert_eq!(capacity.owner_rules.len(), 33);
        assert!(capacity.owner_rules.iter().all(|rule| rule.len() == 501));
    }

    #[test]
    fn capacity_rejects_unsafe_or_empty_owner_rules() {
        let make = |rule: &str| {
            ServerCapacity::try_new(
                "node-a".parse().expect("valid machine name"),
                8,
                16_384,
                None,
                vec![rule.to_owned()],
                42,
            )
        };
        assert_eq!(make(""), Err(ServerCapacityError::OwnerRuleLength));
        assert_eq!(
            make("hidden\u{202e}rule"),
            Err(ServerCapacityError::UnsafeOwnerRule)
        );
    }
}
