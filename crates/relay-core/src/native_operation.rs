// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Durable custody and original outcome of one exact OpenShell operation.

use serde::{Deserialize, Serialize};

use crate::{AgentName, Message, OpenShellRecipient};

/// Maximum native operations retained without policy-authorized pruning.
pub const MAX_NATIVE_OPERATIONS: usize = crate::receipts::RECEIPT_EVENT_CAP;
/// Maximum attributable completed JSONL retained for one original operation.
pub const MAX_NATIVE_OUTPUT_BYTES: usize = 1024 * 1024;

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
