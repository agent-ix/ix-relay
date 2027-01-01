// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Durable custody and original outcome of one exact OpenShell operation.

use ix_trace_rs::implements;
use serde::{Deserialize, Deserializer, Serialize};

use crate::{AgentName, Message, OpenShellRecipient};

/// Maximum native operations retained without policy-authorized pruning.
pub const MAX_NATIVE_OPERATIONS: usize = crate::receipts::RECEIPT_EVENT_CAP;
/// Maximum attributable completed JSONL retained for one original operation.
pub const MAX_NATIVE_OUTPUT_BYTES: usize = 1024 * 1024;

/// Maximum redacted detail text in a native failure observation.
pub const NATIVE_DIAGNOSTIC_DETAIL_BYTES: usize = 512;
/// Maximum redacted text from each native output stream.
pub const NATIVE_DIAGNOSTIC_STREAM_BYTES: usize = 4096;
/// Maximum encoded native diagnostic record, including JSON escaping.
pub const NATIVE_DIAGNOSTIC_RECORD_BYTES: usize = 64 * 1024;
/// Marker shared by the watcher writer and qualification reader.
pub const NATIVE_DIAGNOSTIC_PREFIX: &str = "native delivery diagnostic ";

/// Process/output failure observed at the native boundary; never retry authority.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NativeFailureCategory {
    /// The process could not be spawned.
    Spawn,
    /// The process deadline expired.
    Timeout,
    /// The process runner reported a failure.
    Reported,
    /// The runner rejected an exit status.
    UnexpectedExit,
    /// The runner rejected output.
    BadOutput,
    /// A returned process exited unsuccessfully without complete evidence.
    NonzeroExit,
    /// Returned output did not prove a complete original turn.
    IncompleteOutput,
}

/// Bounded, producer-redacted diagnostic text, without settlement authority.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct NativeDiagnosticOutput {
    /// Size before redaction; saturated only on an unsupported wider address space.
    pub bytes: u64,
    /// Text already redacted by the native producer.
    pub text: String,
    /// Whether the producer withheld a partial tail or reached its text limit.
    pub truncated: bool,
}

/// Observed native failure; output streams may be unavailable on process errors.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct NativeFailureDiagnostic {
    /// Failure boundary actually observed.
    pub category: NativeFailureCategory,
    /// Exit status, when a process result was available.
    #[serde(deserialize_with = "required_nullable")]
    pub status: Option<i32>,
    /// Process timeout, when that was the observed failure.
    #[serde(deserialize_with = "required_nullable")]
    pub timeout_secs: Option<u64>,
    /// Bounded redacted reason, not an original outcome.
    pub detail: NativeDiagnosticOutput,
    /// Redacted standard output, if available.
    #[serde(deserialize_with = "required_nullable")]
    pub stdout: Option<NativeDiagnosticOutput>,
    /// Redacted standard error, if available.
    #[serde(deserialize_with = "required_nullable")]
    pub stderr: Option<NativeDiagnosticOutput>,
}

#[implements("FR-19430-AC-4")]
fn required_nullable<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    Option::deserialize(deserializer)
}

/// One failure observation bound to the original native operation and attempt.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct NativeDeliveryDiagnostic {
    /// Exact `NativeOperation::key`, never a lane lookup.
    pub operation: String,
    /// Original worker attempt, also present in the operation key.
    pub attempt_id: u64,
    /// Producer-redacted observation, granting no completion or retry authority.
    pub diagnostic: NativeFailureDiagnostic,
}

impl NativeDeliveryDiagnostic {
    #[implements("FR-19430-AC-4")]
    fn bounded(&self) -> bool {
        !self.operation.is_empty()
            && self.operation.len() <= 1024
            && !self.operation.chars().any(char::is_control)
            && self
                .operation
                .rsplit_once('/')
                .is_some_and(|(_, attempt)| attempt.parse::<u64>() == Ok(self.attempt_id))
            && self.diagnostic.detail.text.len() <= NATIVE_DIAGNOSTIC_DETAIL_BYTES
            && [&self.diagnostic.stdout, &self.diagnostic.stderr]
                .into_iter()
                .flatten()
                .all(|output| output.text.len() <= NATIVE_DIAGNOSTIC_STREAM_BYTES)
    }

    /// Encode the existing log shape; no state or receipt is changed.
    #[implements("FR-19430-AC-4")]
    pub fn to_log_line(&self) -> Result<String, serde_json::Error> {
        if !self.bounded() {
            return Err(serde::ser::Error::custom("unbounded native diagnostic"));
        }
        Ok(format!(
            "{NATIVE_DIAGNOSTIC_PREFIX}{}",
            serde_json::to_string(self)?
        ))
    }

    /// Decode only a current native diagnostic, with the watcher's optional timestamp.
    /// Other log lines are absent, rather than interpreted as another format.
    #[implements("FR-19430-AC-4")]
    pub fn from_log_line(line: &str) -> Result<Option<Self>, serde_json::Error> {
        let line = line.trim_end_matches(['\r', '\n']);
        let payload = line.strip_prefix(NATIVE_DIAGNOSTIC_PREFIX).or_else(|| {
            let (timestamp, rest) = line.strip_prefix('[')?.split_once("] ")?;
            (timestamp.len() <= 40 && timestamp.ends_with('Z'))
                .then(|| rest.strip_prefix(NATIVE_DIAGNOSTIC_PREFIX))
                .flatten()
        });
        let Some(payload) = payload else {
            return Ok(None);
        };
        if line.len() > NATIVE_DIAGNOSTIC_RECORD_BYTES {
            return Err(serde::de::Error::custom("oversized native diagnostic"));
        }
        let record: Self = serde_json::from_str(payload)?;
        if !record.bounded() {
            return Err(serde::de::Error::custom(
                "invalid native diagnostic bounds or attempt",
            ));
        }
        Ok(Some(record))
    }
}

/// An original moved out of expiring transport custody before possible execution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeOriginal {
    /// Exact claimed row, retained for reconciliation rather than reconstructed.
    pub row: Vec<u8>,
    /// Exact original public envelope and sender.
    pub message: Message,
    /// Immutable receipt identity.
    pub original_id: String,
    /// Original receipt attempt, never replaced on restart.
    pub receipt_attempt: String,
    /// Immutable original sender queue captured at admission, never a replacement lane.
    #[serde(default)]
    pub sender_queue: Option<AgentName>,
}

/// Provider outcome, independent of whether the recipient is still registered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "state", rename_all = "snake_case")]
pub enum NativeOutcome {
    /// Provider entry is possible; no retry is safe without original reconciliation.
    PossibleExec,
    /// Attributable completed output and its durable original reply intent.
    Completed {
        /// Full original JSONL output, including exact thread and turn evidence.
        output: Vec<u8>,
        /// Final assistant reply to the original sender.
        reply: String,
    },
    /// Affirmative no-execution result; ordinary policy may restore this original.
    NotSent {
        /// Authoritative stopped/absent/replaced pre-exec target.
        undeliverable: bool,
    },
    /// Possible execution whose result is unavailable; retains exclusive custody.
    Ambiguous,
}

/// Versioned original-operation record; no lease expiry authorizes another execution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeOperation {
    /// Exact persisted format version.
    pub schema: u8,
    /// Immutable Relay recipient of the original.
    pub lead: AgentName,
    /// Original batch and worker correlation.
    pub batch: u64,
    /// Original worker attempt, not a new attempt after restart.
    pub attempt_id: u64,
    /// Exact gateway/workspace/sandbox/thread selected before possible execution.
    pub recipient: OpenShellRecipient,
    /// Exclusive retained original custody.
    pub originals: Vec<NativeOriginal>,
    /// Relay-clock observation persisted before possible execution.
    pub prepared_at_ms: i64,
    /// The same original managed deadline/disposition used by the custody owner.
    #[serde(default)]
    pub managed: Option<crate::receipts::ManagedDelivery>,
    /// Original operation result and reply intent.
    pub outcome: NativeOutcome,
    /// Availability observation is never an original-operation outcome.
    pub recipient_unavailable: Option<String>,
    /// Atomic receipt settlement has committed.
    pub receipts_committed: bool,
    /// Original settlement and every original reply have committed.
    pub settled: bool,
}

impl NativeOperation {
    /// Stable hash field for this original operation, independent of process lifetime.
    pub fn key(&self) -> String {
        Self::binding_key(&self.lead, self.batch, self.attempt_id)
    }

    /// Stable lookup using the original worker correlation.
    pub fn binding_key(lead: &AgentName, batch: u64, attempt_id: u64) -> String {
        format!("{lead}/{batch}/{attempt_id}")
    }
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;
    use ix_trace_rs::trace;

    fn observation() -> NativeDeliveryDiagnostic {
        NativeDeliveryDiagnostic {
            operation: "recipient/1/7".into(),
            attempt_id: 7,
            diagnostic: NativeFailureDiagnostic {
                category: NativeFailureCategory::IncompleteOutput,
                status: Some(0),
                timeout_secs: None,
                detail: NativeDiagnosticOutput {
                    bytes: 4,
                    text: "safe".into(),
                    truncated: false,
                },
                stdout: None,
                stderr: None,
            },
        }
    }

    #[test]
    #[trace("FR-19430-AC-4")]
    fn native_diagnostic_current_record_round_trips_with_original_attempt() {
        let expected = observation();
        let line = expected.to_log_line().unwrap();
        assert_eq!(
            NativeDeliveryDiagnostic::from_log_line(&line).unwrap(),
            Some(expected.clone())
        );
        assert_eq!(
            NativeDeliveryDiagnostic::from_log_line(&format!(
                "[2027-01-01T11:15:03.000Z] {line}\n"
            ))
            .unwrap(),
            Some(expected)
        );
        assert_eq!(
            NativeDeliveryDiagnostic::from_log_line("unrelated private log").unwrap(),
            None
        );
    }

    #[test]
    #[trace("FR-19430-AC-4")]
    fn native_diagnostic_refuses_unknown_duplicate_invalid_and_unbounded_records() {
        let line = observation().to_log_line().unwrap();
        for invalid in [
            line.replacen('{', "{\"unknown\":1,", 1),
            line.replacen('{', "{\"attempt_id\":7,", 1),
            line.replace("\"attempt_id\":7", "\"attempt_id\":8"),
            line.replace("\"status\":0,", ""),
            line.replace("\"incomplete_output\"", "\"invented\""),
            line.replace("\"bytes\":4", "\"bytes\":-1"),
            line.replace("\"detail\":{", "\"detail\":{\"unknown\":1,"),
            line.replace(
                "\"safe\"",
                &format!("\"{}\"", "x".repeat(NATIVE_DIAGNOSTIC_DETAIL_BYTES + 1)),
            ),
            format!(
                "{NATIVE_DIAGNOSTIC_PREFIX}{}",
                " ".repeat(NATIVE_DIAGNOSTIC_RECORD_BYTES)
            ),
        ] {
            assert!(
                NativeDeliveryDiagnostic::from_log_line(&invalid).is_err(),
                "invalid current observation accepted"
            );
        }
    }
}
