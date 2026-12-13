// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Assigning work to a lane (FR-072): the lane gets its message and its lane scope
//! ([`crate::scope`]) in one call, and the defects a refused or unfollowed assignment leaves.

use serde::{Deserialize, Serialize};

use crate::{Address, AgentName, LaneScope};

/// What [`crate::Relay::assign`] did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Assigned {
    /// The lane as the fleet registry spells it.
    pub lane: String,
    /// The leads the message was queued for.
    pub recipients: Vec<AgentName>,
    /// The lane scope as stored, with relay time as `set_at_ms`.
    pub scope: LaneScope,
}

/// A host whose stale lanes were assigned to: the probe defect of FR-070 that FR-072
/// raises. It ends when the host publishes its lane list again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProbeDefect {
    /// The stale host.
    pub host: String,
    /// Refused assignments since the defect began.
    pub refused: u64,
    /// Relay server time of the latest refusal.
    pub last_ms: i64,
}

/// A lane scope that did not follow its lane to the lane's new address, and why. It stands
/// until the scope is no longer under `from` or a scope is set for the lane at `to`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveDefect {
    /// The address the scope is still under.
    pub from: String,
    /// The address the lane has now.
    pub to: String,
    /// `target_occupied`, or the store error.
    pub reason: String,
    /// Relay server time, Unix milliseconds.
    pub at_ms: i64,
}

/// What [`crate::Relay::lane_scope_follow`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FollowOutcome {
    /// The scope now sits under the new address.
    Moved,
    /// The old address held no scope.
    NoScope,
    /// The two addresses are the same text.
    Unchanged,
    /// The scope stayed where it was, for this reason; a [`MoveDefect`] was recorded when
    /// the store could take it.
    Failed(String),
}

/// A refused assignment or conflicting scope mutation.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AssignError {
    /// The address is not a lane address `server:workspace:tab`.
    #[error("invalid_lane: expected server:workspace:tab")]
    InvalidLane,
    /// The lane is in no registry the relay holds.
    #[error("unknown_lane: {0} is not in the fleet registry")]
    UnknownLane(String),
    /// The lane's host has an expired registry lease.
    #[error("host_registry_stale: the registry lease of the host of {0} has expired")]
    HostRegistryStale(String),
    /// Another writer changed or cleared the lane after the caller read it.
    #[error("stale_scope: read the lane scope again")]
    StaleScope,
    /// An explicit ticket is already assigned to another lane.
    #[error("ticket_reserved: {0}")]
    Reserved(String),
    /// The target is no longer the single verified session on the lane.
    #[error("session_changed: {0}")]
    SessionChanged(String),
    /// An operator pause is in force.
    #[error("lane_paused: {0}")]
    Paused(String),
    /// A queue revision, authorizing lane or explicit ticket list did not match.
    #[error("approval_changed: refresh the program, queue and lane")]
    ApprovalChanged,
    /// Moving the scope revision could invalidate an undelivered reminder.
    #[error("delivery_pending: retry after the lane has acknowledged its mail")]
    DeliveryPending,
}

/// The lane as stored: a full `server:workspace:tab` address, nothing more.
///
/// # Errors
/// [`AssignError::InvalidLane`] when `lane` names no tab or names a pane.
pub fn lane_address(lane: &str) -> Result<Address, AssignError> {
    let address: Address = lane.parse().map_err(|_| AssignError::InvalidLane)?;
    if address.tab().is_none() || address.pane().is_some() {
        return Err(AssignError::InvalidLane);
    }
    Ok(address)
}
