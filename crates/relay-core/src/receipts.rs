//! Content-free, bounded transport lifecycle evidence (FR-067).

use ix_trace_rs::implements;
use serde::{Deserialize, Serialize};

use crate::SessionId;

/// One plain inbox entry, retaining its storage identity for an explicit requeue.
/// Serialization and dereferencing expose only the public message content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InboxEntry {
    /// Recipient content; receipt metadata never appears in this object.
    #[serde(flatten)]
    pub message: crate::Message,
    #[serde(skip)]
    pub(crate) stored: Vec<u8>,
}

impl std::ops::Deref for InboxEntry {
    type Target = crate::Message;

    fn deref(&self) -> &Self::Target {
        &self.message
    }
}

impl PartialEq<crate::Message> for InboxEntry {
    fn eq(&self, other: &crate::Message) -> bool {
        self.message == *other
    }
}

impl TryFrom<&[u8]> for InboxEntry {
    type Error = serde_json::Error;

    fn try_from(stored: &[u8]) -> Result<Self, Self::Error> {
        Ok(Self {
            message: crate::store::receipts::decode_message(stored)?,
            stored: stored.to_vec(),
        })
    }
}

/// Maximum retained receipt events for one relay namespace.
pub const RECEIPT_EVENT_CAP: usize = 10_000;
/// Maximum events returned in one export page.
pub const RECEIPT_PAGE_CAP: usize = 1_000;
/// Export age bound, measured using receipt observation time.
pub const RECEIPT_WINDOW_MS: i64 = 7 * 24 * 60 * 60 * 1_000;

/// A transport observation, never evidence that a recipient read the content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum DeliveryEvidence {
    /// Hook output was written and flushed.
    HookStdout,
    /// Herdr reported successful input submission.
    HerdrPrompt,
    /// Codex app-server accepted the message into the verified thread queue.
    CodexQueued,
    /// The exact Fleet submission is durably accepted in the native queue.
    CodexQueueAccepted(CodexQueueAcceptance),
    /// The exact Codex user message appears in this native turn.
    CodexTurn(CodexTurn),
    /// The socket receiver's transcript confirmed consumption.
    SocketConfirmed,
    /// The socket receiver reported delivery without transcript confirmation.
    SocketUnconfirmed,
    /// The recipient took the message with a plain inbox read.
    InboxRead,
}

/// Content-free join from a claimed Relay delivery to native Codex history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodexTurn {
    /// Native thread that owns the turn.
    pub session: uuid::Uuid,
    /// Native turn containing the exact user item.
    pub turn: uuid::Uuid,
    /// Client ID originally sent with the queue submission.
    pub client_message: uuid::Uuid,
}

/// Source-native evidence of a queued Fleet submission, before turn consumption.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodexQueueAcceptance {
    /// Native thread that owns the queue item.
    pub session: uuid::Uuid,
    /// Native queue submission ID.
    pub queued_submission: uuid::Uuid,
    /// Client ID originally sent with the queue addition.
    pub client_message: uuid::Uuid,
    /// Watcher clock at first verified observation of the queue item.
    pub first_observed_at_ms: i64,
}

impl DeliveryEvidence {
    #[implements("FR-075-AC-2")]
    pub(crate) fn code(self) -> std::borrow::Cow<'static, str> {
        let code = match self {
            Self::HookStdout => "hook_stdout",
            Self::HerdrPrompt => "herdr_prompt",
            Self::CodexQueued => "codex_queued",
            Self::CodexQueueAccepted(CodexQueueAcceptance {
                session,
                queued_submission,
                client_message,
                first_observed_at_ms,
            }) => {
                return format!("codex_queue_accepted:{session}:{queued_submission}:{client_message}:{first_observed_at_ms}").into();
            }
            Self::CodexTurn(CodexTurn {
                session,
                turn,
                client_message,
            }) => {
                return format!("codex_turn:{session}:{turn}:{client_message}").into();
            }
            Self::SocketConfirmed => "socket_confirmed",
            Self::SocketUnconfirmed => "socket_unconfirmed",
            Self::InboxRead => "inbox_read",
        };
        code.into()
    }
}

impl From<DeliveryEvidence> for String {
    fn from(value: DeliveryEvidence) -> Self {
        value.code().into_owned()
    }
}

impl TryFrom<String> for DeliveryEvidence {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Ok(match value.as_str() {
            "hook_stdout" => Self::HookStdout,
            "herdr_prompt" => Self::HerdrPrompt,
            "codex_queued" => Self::CodexQueued,
            "socket_confirmed" => Self::SocketConfirmed,
            "socket_unconfirmed" => Self::SocketUnconfirmed,
            "inbox_read" => Self::InboxRead,
            other => {
                let parse = |value: &str| value.parse().map_err(|_| "invalid Codex turn evidence");
                match other.splitn(6, ':').collect::<Vec<_>>()[..] {
                    ["codex_turn", session, turn, client_message] => Self::CodexTurn(CodexTurn {
                        session: parse(session)?,
                        turn: parse(turn)?,
                        client_message: parse(client_message)?,
                    }),
                    [
                        "codex_queue_accepted",
                        session,
                        submission,
                        client_message,
                        observed,
                    ] => Self::CodexQueueAccepted(CodexQueueAcceptance {
                        session: parse(session)?,
                        queued_submission: parse(submission)?,
                        client_message: parse(client_message)?,
                        first_observed_at_ms: observed
                            .parse()
                            .map_err(|_| "invalid Codex observation time")?,
                    }),
                    _ => return Err("unknown delivery evidence"),
                }
            }
        })
    }
}

/// Source-reported cause of an explicit batch dead-letter decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeadLetterReason {
    /// The receiver explicitly denied the delivery.
    ReceiverDenied,
    /// The exact native target no longer exists or was replaced.
    Undeliverable,
    /// The receiver's approval hold expired unanswered.
    HoldExpired,
    /// Codex accepted the Fleet item, and complete native history did not show its turn by the deadline.
    CodexAcceptedNotConsumed,
    /// Codex queue acceptance was not verified by the Fleet deadline.
    CodexAcceptanceUnverified,
    /// Codex turn consumption could not be verified by the deadline.
    CodexConsumptionUnverified,
    /// The matching native turn first appeared after the Fleet delivery deadline.
    CodexTurnObservedLate,
    /// Persisted settlement evidence did not retain a more specific cause.
    Unknown,
}

impl DeadLetterReason {
    /// Whether this reason requires a protected Fleet settlement.
    pub fn codex_fleet(self) -> bool {
        matches!(
            self,
            Self::CodexAcceptedNotConsumed
                | Self::CodexAcceptanceUnverified
                | Self::CodexConsumptionUnverified
                | Self::CodexTurnObservedLate
        )
    }

    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::ReceiverDenied => "receiver_denied",
            Self::Undeliverable => "undeliverable",
            Self::HoldExpired => "hold_expired",
            Self::CodexAcceptedNotConsumed => "codex_accepted_not_consumed",
            Self::CodexAcceptanceUnverified => "codex_acceptance_unverified",
            Self::CodexConsumptionUnverified => "codex_consumption_unverified",
            Self::CodexTurnObservedLate => "codex_turn_observed_late",
            Self::Unknown => "unknown",
        }
    }
}

/// The actual transition recorded by the relay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReceiptOutcome {
    /// Original send committed to a recipient's inbox.
    Queued,
    /// A consumer claimed a batch for delivery.
    AttemptStarted,
    /// A transport reported successful submission.
    Delivered,
    /// An exact Fleet submission was observed in the native Codex queue.
    CodexQueueAccepted,
    /// Codex consumed the exact Fleet assignment after the delivery deadline.
    CodexTurnObservedLate,
    /// The relay committed settlement of a valid in-flight attempt.
    Acknowledged,
    /// The verified recipient explicitly accepted a ticket-bound handoff.
    Acted,
    /// An attempt's lease expired.
    TimedOut,
    /// A definitely unsent attempt returned to its inbox.
    Requeued,
    /// A previously expired message was claimed again.
    Redelivered,
    /// A message moved to retained dead letters.
    DeadLettered,
    /// A plain at-most-once inbox read removed the entry.
    Removed,
}

/// One stable, content-free lifecycle event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptEvent {
    /// Stable identity of this transition, unchanged by repeated settlement.
    pub event_id: String,
    /// Stable identity of the original enqueue, including across redeliveries.
    pub original_id: String,
    /// Claimed attempt, absent on enqueue and plain inbox removal.
    pub attempt_id: Option<String>,
    /// The observed transition.
    pub outcome: ReceiptOutcome,
    /// Source-native sender identity at enqueue.
    pub sender: String,
    /// Source-native immutable recipient queue identity at enqueue.
    pub target: String,
    /// Source event time, unknown when it cannot be established.
    pub event_time_ms: Option<i64>,
    /// Time the relay recorded the evidence.
    pub observed_at_ms: i64,
    /// Evidence supporting a delivered outcome.
    pub evidence: Option<DeliveryEvidence>,
    /// Source-owned reason code, never message content or arbitrary error text.
    pub reason: Option<String>,
    /// Ticket handoff evidence, present only on the scoped Rust transaction path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff: Option<HandoffBinding>,
}

/// The authority and delivery links identified by one ticket-bound receipt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HandoffBinding {
    /// The explicit tracker ticket in the sending lane's current scope.
    pub expect_ticket: String,
    /// The native sender session verified at enqueue.
    pub sender_session: SessionId,
    /// Sender lane scope revision at enqueue.
    pub sender_scope_revision: u64,
    /// One invocation's request identity, recorded at enqueue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send_operation_id: Option<String>,
    /// Exact receiver's native session, immutable across the handoff.
    pub session: SessionId,
    /// Full receiver lane address verified at enqueue and delivery.
    pub recipient_lane: String,
    /// The receiver's lane scope revision at enqueue, before any transfer.
    pub recipient_scope_at_enqueue: u64,
    /// Recipient scope revision observed before transport and checked at delivery.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipient_scope_revision: Option<u64>,
    /// Identity of the exact transport delivery retained for explicit acceptance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_id: Option<String>,
    /// Time transport reported delivery, in Redis server Unix milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivered_at_ms: Option<i64>,
}

/// A handoff intent sent to the managed controller on its invocation channel.
/// The controller authenticates the caller and supplies its assignment separately.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum HandoffIntent {
    /// Send to the exact lane resolved by the protected broker.
    Send {
        /// A fresh identity for this send invocation, even for identical text.
        operation_id: String,
        /// Exact tracker ticket.
        ticket: String,
        /// Full recipient lane address.
        recipient: String,
        /// Message to enqueue if the authorized assignment still governs.
        text: String,
    },
    /// Accept one exact delivered handoff from the protected recipient invocation.
    Acted {
        /// Exact tracker ticket.
        ticket: String,
        /// Event identity of the delivered attempt being accepted.
        delivery_id: String,
    },
}

/// Request to the protected, per-invocation handoff broker.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HandoffBrokerRequest {
    /// Protocol version.
    pub schema: u8,
    /// Exact intent to validate against the authenticated invocation.
    pub intent: HandoffIntent,
}

/// Controller response. An event id locates existing evidence and grants no write permission.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HandoffBrokerReply {
    /// Protocol version.
    pub schema: u8,
    /// Retained relay event id, absent if the controller refused the operation.
    pub event_id: Option<String>,
    /// Native caller authenticated by the controller, absent on refusal.
    pub native_session_id: Option<SessionId>,
}

/// Version of the operation-bound broker request and response.
pub const HANDOFF_BROKER_SCHEMA: u8 = 2;

/// A receipt together with its ordering position in the retained stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrderedReceipt {
    /// Redis stream position, monotonic even if source time moves backwards.
    pub cursor: String,
    /// Transport lifecycle evidence.
    pub event: ReceiptEvent,
}

/// Why the requested interval cannot be reported as complete.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReceiptCoverageReason {
    /// The request predates receipt instrumentation.
    BeforeInstrumentation,
    /// A seven-day or event-count boundary excluded requested evidence.
    Retention,
    /// A continuation's position has already been evicted.
    CursorEvicted,
    /// The supplied position is not part of the available source history.
    CursorUnavailable,
    /// A recorded observation may be missing after an interrupted attempt.
    RecordingGap,
    /// A current attempt has not yet persisted its transport observation.
    ObservationPending,
    /// The Redis source or its stored receipt representation cannot be read.
    SourceUnavailable,
}

/// A read-only, bounded receipt history request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiptRequest {
    /// Inclusive observation-time lower bound.
    pub since_ms: i64,
    /// Inclusive observation-time upper bound.
    pub until_ms: i64,
    /// Read time used for the age bound; production passes its current clock.
    pub now_ms: i64,
    /// Maximum number of events; must be in `1..=RECEIPT_PAGE_CAP`.
    pub page_size: usize,
    /// Last ordering position from the preceding page.
    pub after: Option<String>,
}

/// A page of read-only history and explicit coverage limits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptExport {
    /// Requested inclusive interval.
    pub requested_since_ms: i64,
    /// Requested inclusive interval.
    pub requested_until_ms: i64,
    /// Earliest interval boundary for which retained evidence may be complete.
    pub covered_since_ms: Option<i64>,
    /// Upper bound actually considered, excluding future time.
    pub covered_until_ms: Option<i64>,
    /// First instrumented transition, absent if no instrumentation is available.
    pub instrumentation_start_ms: Option<i64>,
    /// Age/count retention boundary.
    pub retention_boundary_ms: i64,
    /// First potentially missing observation, when recording was interrupted.
    #[serde(default)]
    pub recording_gap_start_ms: Option<i64>,
    /// Last potentially missing observation, when recording was interrupted.
    #[serde(default)]
    pub recording_gap_end_ms: Option<i64>,
    /// Attempts awaiting an observation in the requested interval.
    #[serde(default)]
    pub pending_observations: u64,
    /// True only when the entire requested interval has available evidence.
    pub complete: bool,
    /// The limitations that prevent complete coverage.
    pub reasons: Vec<ReceiptCoverageReason>,
    /// Ordered content-free events in this page.
    pub events: Vec<OrderedReceipt>,
    /// Resume after this position when another page remains.
    pub next_cursor: Option<String>,
    /// Whether additional retained matching events remain.
    pub has_more: bool,
}

impl ReceiptExport {
    /// Reports an unavailable source for a validated interval without claiming
    /// that the missing history is empty or disclosing connection credentials.
    pub fn source_unavailable(request: &ReceiptRequest) -> crate::Result<Self> {
        crate::store::receipts::validate_request(request)?;
        let mut report = crate::store::receipts::empty_export(request);
        report
            .reasons
            .push(ReceiptCoverageReason::SourceUnavailable);
        Ok(report)
    }
}
