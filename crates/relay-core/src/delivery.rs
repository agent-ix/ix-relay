// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Shared delivery preparation and age policy (FR-081).

use ix_trace_rs::implements;
use serde::{Deserialize, Serialize};

use crate::{Address, AgentName, Message, SessionId};

/// Inclusive age at which delivered text requires a stale warning.
pub const STALE_AFTER_MS: i64 = 3_600_000;
/// Maximum positive sender skew that can be represented as zero age.
pub const CLOCK_SKEW_MS: i64 = 300_000;
/// Conservative byte allowance reserved for the shared age/authority notice.
pub const DELIVERY_NOTICE_MAX_BYTES: usize = 384;

/// Closed version of the managed assignment envelope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AssignmentSchema {
    /// The FR-072 scope revision and opaque claim contract.
    #[serde(rename = "managed_assignment_v1")]
    V1,
}

/// One internally minted FR-072 claim, shared with its message envelope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManagedAssignmentStamp {
    /// Explicit format, never inferred from text or sender aliases.
    pub schema: AssignmentSchema,
    /// Canonical authorizing lane; absent for a legacy noncanonical set_by.
    pub authority: Option<Address>,
    /// Original verified recipient address.
    pub lane: Address,
    /// Immutable recipient queue.
    pub recipient: AgentName,
    /// Original native recipient session.
    pub session: SessionId,
    /// Committed scope revision, independent of sender time.
    pub revision: u64,
    /// Existing FR-072 idempotency digest, excluding this stamp.
    pub digest: String,
}

impl ManagedAssignmentStamp {
    /// Whether the stamp has bounded, internally consistent identities.
    #[must_use]
    #[implements("FR-081-AC-3")]
    pub fn valid(&self) -> bool {
        self.revision > 0
            && self.revision < 9_007_199_254_740_992
            && self.digest.len() == 64
            && self.digest.bytes().all(|b| b.is_ascii_hexdigit())
            && self.lane.server().parse().is_ok_and(|machine| {
                AgentName::for_session(&machine, &self.session) == self.recipient
            })
    }
}

/// What current evidence proves about an envelope's assignment authority.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssignmentState {
    /// Ordinary or historical text has no replacement identity.
    Unmanaged,
    /// The original claim is still current.
    Current,
    /// A newer typed claim proves same-authority/native-recipient replacement.
    Superseded,
    /// Available evidence cannot establish current authority or replacement.
    AuthorityUncertain,
    /// The original native recipient cannot currently be verified.
    RecipientUncertain,
}

/// The surviving contents of one final preparation, with explicit no-send counts.
#[derive(Debug, Default)]
pub struct DeliverySnapshot {
    /// Messages still eligible for this transport attempt, in original order.
    pub messages: Vec<Message>,
    /// Redelivery markers aligned with messages.
    pub redelivered: Vec<bool>,
    /// Authority evidence aligned with messages.
    pub states: Vec<AssignmentState>,
    /// Whether each prepared message carries a typed Relay recovery fence.
    pub recovery_orders: Vec<bool>,
    /// Receipt identities aligned with the remaining prepared messages.
    pub claims: Vec<Option<DeliveryClaim>>,
    /// Entries removed with a supersession receipt, never a delivery receipt.
    pub suppressed: usize,
    /// Ordinary entries removed after their immutable validity deadline.
    pub expired: usize,
    /// Uncertain-recipient entries retained for later verification.
    pub withheld: usize,
    /// Relay observation clock; absence is explicitly unknown.
    pub checked_at_ms: Option<i64>,
}

/// Exact inbound receipt and attempt selected at the final send boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeliveryClaim {
    /// Stable original enqueue identity.
    pub original_id: String,
    /// Exact in-flight claim identity.
    pub attempt_id: String,
}

impl DeliverySnapshot {
    /// Render exactly this snapshot, preserving the shared identity renderer.
    #[must_use]
    #[implements("FR-081-AC-1", "FR-081-AC-4")]
    pub fn render(&self, book: &crate::AddressBook) -> String {
        self.messages
            .iter()
            .enumerate()
            .map(|(index, message)| {
                book.render_delivery_at(
                    message,
                    self.redelivered.get(index).copied().unwrap_or(false),
                    self.states
                        .get(index)
                        .copied()
                        .unwrap_or(AssignmentState::AuthorityUncertain),
                    self.checked_at_ms,
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Compare only internally consistent active claims; time never proves ordering.
#[must_use]
#[implements("FR-081-AC-3")]
pub fn assignment_state(
    stamp: &ManagedAssignmentStamp,
    active: Option<&ManagedAssignmentStamp>,
    current_revision: u64,
    current_authority: Option<&Address>,
    recipient_verified: bool,
) -> AssignmentState {
    if !recipient_verified {
        return AssignmentState::RecipientUncertain;
    }
    let Some(active) = active else {
        return AssignmentState::AuthorityUncertain;
    };
    if !stamp.valid()
        || !active.valid()
        || active.revision != current_revision
        || active.authority.is_none()
        || active.authority.as_ref() != current_authority
        || active.authority != stamp.authority
        || active.lane != stamp.lane
        || active.recipient != stamp.recipient
        || active.session != stamp.session
    {
        return AssignmentState::AuthorityUncertain;
    }
    if active == stamp {
        AssignmentState::Current
    } else if active.revision > stamp.revision {
        AssignmentState::Superseded
    } else {
        AssignmentState::AuthorityUncertain
    }
}

pub(crate) fn utc(at: i64) -> Option<String> {
    jiff::Timestamp::from_millisecond(at)
        .ok()
        .map(|t| t.strftime("%Y-%m-%dT%H:%M:%SZ").to_string())
}

#[implements("FR-081-AC-1")]
pub(crate) fn notice(message: &Message, state: AssignmentState, now: Option<i64>) -> String {
    let sent = utc(message.sent_at_ms);
    let checked = now.and_then(utc);
    let (age, warning) = match (sent.as_ref(), checked.as_ref(), now) {
        (Some(_), Some(_), Some(now)) if message.sent_at_ms > 0 && now > 0 => {
            let age = i128::from(now) - i128::from(message.sent_at_ms);
            if age < -i128::from(CLOCK_SKEW_MS) {
                (
                    "unknown".to_owned(),
                    "; clock uncertain; verify current scope before acting",
                )
            } else if age < 0 {
                ("0s".to_owned(), "; sender clock ahead")
            } else if age >= i128::from(STALE_AFTER_MS) {
                (
                    format!("{}s", age / 1000),
                    "; STALE; verify current scope before acting",
                )
            } else {
                (format!("{}s", age / 1000), "")
            }
        }
        _ => (
            "unknown".to_owned(),
            "; clock uncertain; verify current scope before acting",
        ),
    };
    let authority = match state {
        AssignmentState::Unmanaged => "",
        AssignmentState::Current => "; managed assignment; verify current scope before acting",
        AssignmentState::Superseded => "; SUPERSEDED; do not act",
        AssignmentState::AuthorityUncertain => {
            "; authority unknown; verify current scope before acting"
        }
        AssignmentState::RecipientUncertain => "; recipient unknown; do not act",
    };
    format!(
        " (sent {}; age {age}; checked at {}{warning}{authority})",
        sent.as_deref().unwrap_or("unknown"),
        checked.as_deref().unwrap_or("unknown")
    )
}
