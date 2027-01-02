//! Relay's durable receipt boundary for Panel M65 answer commands.
//!
//! This module stores the exact Panel command binding and its M23 disposition.
//! Positive command application is crate-private until an authenticated Panel
//! handoff is available; the public handoff records a durable refusal while
//! caller-supplied identities alone are not authority.

#![expect(
    missing_docs,
    reason = "public schema fields mirror the accepted Panel M65 wire contract"
)]

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// M65 owner identifiers used by this Relay adapter.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum M65Owner {
    Panel,
    M03,
    M08,
    M16,
    M17,
    M23,
    M50,
    M51,
    M55,
    M56,
    M64,
}

/// An issuer-qualified M65 reference.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct M65Reference {
    pub owner: M65Owner,
    pub id: String,
    pub revision: u64,
}

/// An immutable original command occurrence.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct M65Occurrence {
    pub owner: M65Owner,
    pub id: Uuid,
}

/// Stable key independently assigned by the Panel M65 adapter.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct M65LookupKey(pub Uuid);

/// Exact command variants accepted by Panel M65.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum M65Command {
    Message {
        recipient: M65Reference,
        text: String,
    },
    Answer {
        escalation: M65Reference,
        expected_status: String,
        decision: String,
    },
}

/// Exact M65 invocation binding for one owner command.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct M65OwnerCommand {
    pub original: M65Occurrence,
    pub view: Uuid,
    pub fence: u64,
    pub principal: M65Reference,
    pub lookup: M65LookupKey,
    pub command: M65Command,
}

/// Original owner readback with the same two shapes as Panel `owners::Readback`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum M65OwnerReadback {
    Command {
        lookup: M65LookupKey,
        original: M65Occurrence,
        command: M65Command,
        receipt: M65Reference,
    },
    Refused {
        lookup: M65LookupKey,
        original: M65Occurrence,
        reason: M65Reason,
    },
}

/// Owner reason shape used by Panel's M65 owner readback.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct M65Reason {
    pub cause: M65Cause,
    pub owner: M65Owner,
    pub retry_at: Option<M65Time>,
}

/// Owner time field used by Panel M65 refusal readback.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct M65Time {
    pub domain: M65Reference,
    pub milliseconds: u64,
}

/// Named fail-closed owner causes available at this Relay boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum M65Cause {
    Absent,
    Ambiguous,
    Aged,
    Busy,
    Closed,
    Deferred,
    Forbidden,
    Invalidated,
    InvalidChoice,
    MissingAuthority,
    SourceFailed,
    Superseded,
    UnknownEvidence,
    WrongBinding,
}

/// Readback and whether this call won the first M23 commit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct M65OwnerCommit {
    pub readback: M65OwnerReadback,
    pub committed_now: bool,
}
