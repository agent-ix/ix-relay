//! The protected controller's one-use handoff protocol.

use ix_trace_rs::implements;
use serde::{Deserialize, Serialize};

use crate::{Address, Error, Harness, Result, SessionId, scope::is_ticket_id};

/// The exact native invocation protocol version.
pub const HANDOFF_SCHEMA: u8 = 4;
/// Maximum wire frame bytes, including the terminating newline.
pub const MAX_HANDOFF_FRAME: usize = 65_536;

/// One bounded grant sent by the protected controller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HandoffChallenge {
    /// Exact protocol version.
    pub schema: u8,
    /// One-use operation ID minted by the controller.
    pub operation_id: String,
    /// Random identity of this challenge.
    pub challenge: String,
    /// Latest valid time in Redis Unix milliseconds.
    pub expires_at_ms: i64,
    /// Authority and arguments captured by the protected controller.
    pub expected: HandoffExpected,
}

/// The controller's expected operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HandoffExpected {
    /// Protected native origin.
    pub origin: HandoffOrigin,
    /// Protected assignment.
    pub assignment: HandoffAssignment,
    /// Exact native recipient.
    pub recipient: HandoffRecipient,
    /// Exact native tool arguments.
    pub intent: HandoffIntent,
}

/// Identity of the exact native invocation, supplied by the controller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HandoffOrigin {
    /// Calling harness.
    pub harness: Harness,
    /// Lead or parent native session.
    pub native_session_id: String,
    /// Direct child when the tool is running in one.
    pub agent_id: Option<String>,
    /// Current turn or prompt.
    pub execution: HandoffExecution,
    /// Exact native tool-use ID.
    pub tool_use_id: String,
    /// Protected native binding ID.
    pub binding_id: String,
    /// Verified full relay lane.
    pub lane: String,
    /// Verified native registration epoch.
    pub registration_epoch: String,
    /// Relay scope revision authorized for this invocation.
    pub scope_revision: u64,
}

/// Harness-specific execution identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum HandoffExecution {
    /// A Codex invocation's turn.
    CodexTurn {
        /// Exact native turn ID.
        id: String,
    },
    /// A Claude invocation's prompt.
    ClaudePrompt {
        /// Exact native prompt ID.
        id: String,
    },
}

/// Protected case and immutable source-control target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HandoffAssignment {
    /// Case tenant.
    pub tenant: String,
    /// Exact case.
    pub case: String,
    /// Protected case revision.
    pub case_revision: u64,
    /// Protected plan revision.
    pub plan_revision: String,
    /// Current assignment generation.
    pub assignment_generation: u16,
    /// Issuing controller session.
    pub controller_session: String,
    /// Issuing controller generation.
    pub controller_generation: u16,
    /// Exact case lead binding shared by separately enrolled handoff participants.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub controller_binding_id: Option<String>,
    /// Immutable tracker issue ID.
    pub issue_id: String,
    /// Display ticket identifier also reserved in relay scope.
    pub ticket: String,
    /// Immutable repository ID.
    pub repository_id: String,
    /// Immutable pull request ID.
    pub pr_id: String,
    /// Full candidate commit hash.
    pub candidate: String,
}

/// Protected native recipient of the handoff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HandoffRecipient {
    /// Exact protected binding.
    pub binding_id: String,
    /// Verified full relay lane.
    pub lane: String,
    /// Lead or parent native session.
    pub native_session_id: String,
    /// Direct child, when applicable.
    pub agent_id: Option<String>,
    /// Exact native registration epoch.
    pub registration_epoch: String,
    /// Target assignment generation.
    pub assignment_generation: u16,
    /// Observed relay scope revision.
    pub scope_revision: u64,
}

/// The CLI arguments the authenticated invocation actually supplied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum HandoffIntent {
    /// Queue a ticket-bound handoff.
    Send {
        /// Exact tracker ticket.
        ticket: String,
        /// Exact full recipient lane.
        recipient_lane: String,
        /// Exact message, with no rewriting.
        text: String,
    },
    /// Accept one exact confirmed delivery.
    Acted {
        /// Exact tracker ticket.
        ticket: String,
        /// Retained Delivered event ID.
        delivery_id: String,
    },
}

/// One reply from the CLI to the protected challenge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HandoffRequest {
    /// Exact protocol version.
    pub schema: u8,
    /// Echo of the challenged operation ID.
    pub operation_id: String,
    /// Echo of the challenge.
    pub challenge: String,
    /// Parsed arguments of this CLI invocation.
    pub intent: HandoffIntent,
}

/// A success echoed only after the controller reads the committed receipt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HandoffReply {
    /// Exact protocol version.
    pub schema: u8,
    /// Exact authorized operation ID.
    pub operation_id: String,
    /// Committed relay receipt ID.
    pub event_id: String,
    /// Exact terminal outcome of this operation.
    pub outcome: HandoffOutcome,
}

/// The protected broker's response to a schema-4 handoff request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum HandoffBrokerResponse {
    /// The broker has read back the committed receipt.
    Committed {
        /// Exact committed operation and receipt references.
        reply: HandoffReply,
    },
    /// The protected broker definitively refused before mutation.
    Refused {
        /// Exact protected operation ID.
        operation_id: String,
    },
    /// The broker cannot determine the result without historical readback.
    Unknown {
        /// Exact protected operation ID.
        operation_id: String,
    },
}

/// The two outcomes managed handoff operations can produce.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandoffOutcome {
    /// A message was queued.
    Queued,
    /// The verified recipient recorded acceptance.
    Acted,
}

/// Content-free grant provenance retained alongside the handoff receipt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HandoffAuthority {
    /// Exact protected operation ID.
    pub operation_id: String,
    /// Authenticated native invocation.
    pub origin: HandoffOrigin,
    /// Immutable assignment at the mutation.
    pub assignment: HandoffAssignment,
    /// Native recipient at the mutation.
    pub recipient: HandoffRecipient,
}

impl HandoffChallenge {
    /// Bind exact CLI arguments to this challenge without granting mutation authority.
    #[implements("FR-067-AC-13")]
    pub fn request(&self, intent: HandoffIntent, now_ms: i64) -> Result<HandoffRequest> {
        self.validate()?;
        if self.expires_at_ms <= now_ms || self.expected.intent != intent {
            return Err(Error::HandoffRejected("grant expired or intent mismatched"));
        }
        Ok(HandoffRequest {
            schema: HANDOFF_SCHEMA,
            operation_id: self.operation_id.clone(),
            challenge: self.challenge.clone(),
            intent,
        })
    }

    /// Check the challenge DTO's bounded and internally consistent identity fields.
    #[implements("FR-067-AC-13")]
    pub fn validate(&self) -> Result<()> {
        let HandoffExpected {
            origin,
            assignment,
            recipient,
            intent,
        } = &self.expected;
        let execution_id = match (origin.harness, &origin.execution) {
            (Harness::Codex, HandoffExecution::CodexTurn { id })
            | (Harness::Claude, HandoffExecution::ClaudePrompt { id }) => id,
            _ => {
                return Err(Error::HandoffRejected(
                    "execution kind does not match its harness",
                ));
            }
        };
        let ids = [
            execution_id,
            &origin.tool_use_id,
            &origin.binding_id,
            &origin.registration_epoch,
            &assignment.tenant,
            &assignment.case,
            &assignment.plan_revision,
            &assignment.controller_session,
            &assignment.issue_id,
            &assignment.repository_id,
            &assignment.pr_id,
            &recipient.binding_id,
            &recipient.registration_epoch,
        ];
        if self.schema != HANDOFF_SCHEMA
            || !lower_hex(&self.operation_id, &[32])
            || !lower_hex(&self.challenge, &[32])
            || self.expires_at_ms <= 0
            || ids.into_iter().any(|id| !valid_id(id))
            || origin
                .agent_id
                .iter()
                .chain(recipient.agent_id.iter())
                .any(|id| !valid_id(id))
            || origin.native_session_id.parse::<SessionId>().is_err()
            || recipient.native_session_id.parse::<SessionId>().is_err()
            || !full_lane(&origin.lane)
            || !full_lane(&recipient.lane)
            || origin.scope_revision == 0
            || !lower_hex(&assignment.candidate, &[40, 64])
            || !is_ticket_id(&assignment.ticket)
            || assignment.case_revision == 0
            || assignment.assignment_generation == 0
            || assignment.controller_generation == 0
            || assignment
                .controller_binding_id
                .as_deref()
                .is_some_and(|id| !valid_id(id))
            || assignment.assignment_generation != recipient.assignment_generation
        {
            return Err(Error::HandoffRejected("invalid handoff challenge"));
        }
        let matches = match intent {
            HandoffIntent::Send {
                ticket,
                recipient_lane,
                text,
            } => {
                ticket == &assignment.ticket
                    && recipient_lane == &recipient.lane
                    && !text.trim().is_empty()
                    && text.len() <= crate::MAX_MESSAGE_BYTES
                    && crate::text::first_unsafe(text).is_none()
            }
            HandoffIntent::Acted {
                ticket,
                delivery_id,
            } => ticket == &assignment.ticket && valid_event_id(delivery_id),
        };
        if !matches {
            return Err(Error::HandoffRejected(
                "intent is outside the expected assignment",
            ));
        }
        self.validate_independent_recipient()?;
        Ok(())
    }

    #[implements("FR-067-AC-14")]
    fn validate_independent_recipient(&self) -> Result<()> {
        let HandoffExpected {
            origin,
            assignment,
            recipient,
            intent,
        } = &self.expected;
        if let Some(lead_binding) = &assignment.controller_binding_id
            && (recipient.agent_id.is_some()
                || &recipient.binding_id == lead_binding
                || (matches!(intent, HandoffIntent::Send { .. })
                    && (origin.lane.eq_ignore_ascii_case(&recipient.lane)
                        || origin.native_session_id == recipient.native_session_id
                        || origin.binding_id == recipient.binding_id)))
        {
            return Err(Error::HandoffRejected(
                "handoff requires an independently enrolled recipient",
            ));
        }
        Ok(())
    }

    pub(crate) fn authority(&self) -> HandoffAuthority {
        HandoffAuthority {
            operation_id: self.operation_id.clone(),
            origin: self.expected.origin.clone(),
            assignment: self.expected.assignment.clone(),
            recipient: self.expected.recipient.clone(),
        }
    }

    /// Check that a success frame names this operation and the requested outcome.
    #[implements("FR-067-AC-13")]
    pub fn check_reply(&self, reply: &HandoffReply) -> Result<()> {
        let outcome = match self.expected.intent {
            HandoffIntent::Send { .. } => HandoffOutcome::Queued,
            HandoffIntent::Acted { .. } => HandoffOutcome::Acted,
        };
        if reply.schema != HANDOFF_SCHEMA
            || reply.operation_id != self.operation_id
            || reply.outcome != outcome
            || !valid_event_id(&reply.event_id)
        {
            return Err(Error::HandoffRejected(
                "receipt reply does not match the handoff challenge",
            ));
        }
        Ok(())
    }
}

impl HandoffAuthority {
    /// Check immutable target and recipient across the sender and receiver roles.
    #[implements("FR-067-AC-14")]
    pub(crate) fn same_target(&self, other: &Self) -> bool {
        let (x, y) = (&self.recipient, &other.recipient);
        self.assignment == other.assignment
            && x.binding_id == y.binding_id
            && x.lane == y.lane
            && x.native_session_id == y.native_session_id
            && x.agent_id == y.agent_id
            && x.registration_epoch == y.registration_epoch
            && x.assignment_generation == y.assignment_generation
    }
}

fn valid_id(id: &str) -> bool {
    !id.trim().is_empty() && id.len() <= 1_024 && !id.chars().any(char::is_control)
}

fn valid_event_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 1_024 && id.bytes().all(|byte| byte.is_ascii_graphic())
}

fn full_lane(lane: &str) -> bool {
    lane.parse::<Address>()
        .is_ok_and(|address| address.tab().is_some() && address.pane().is_none())
}

fn lower_hex(value: &str, lengths: &[usize]) -> bool {
    lengths.contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Validated Redis key component for a protected operation.
pub(crate) struct HandoffOperationId<'a>(&'a str);

impl<'a> HandoffOperationId<'a> {
    pub(crate) fn new(value: &'a str) -> Option<Self> {
        lower_hex(value, &[32]).then_some(Self(value))
    }

    pub(crate) fn as_str(&self) -> &str {
        self.0
    }
}
