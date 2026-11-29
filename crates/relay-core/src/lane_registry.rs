//! Shared operator-set lane metadata used by `agent-msg who`.

use ix_trace_rs::implements;
use serde::{Deserialize, Serialize};

use crate::{AgentName, MachineName};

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

/// A lead's explicitly reported current focus.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FocusRecord {
    /// The registered lead whose focus was reported.
    pub agent: AgentName,
    /// Short plain-language focus supplied by the operator.
    pub focus: String,
    /// Unix milliseconds when this focus was set.
    pub set_at_ms: i64,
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
