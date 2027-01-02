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

/// Exact native observation of the already submitted Fleet input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CodexTurn {
    /// Native thread that owns the turn.
    pub session: uuid::Uuid,
    /// Native turn containing the original user input.
    pub turn: uuid::Uuid,
    /// Relay client ID joined to the native user item.
    pub client_message: uuid::Uuid,
    /// Watcher observation time. The time the turn started can differ.
    pub first_observed_at_ms: i64,
    /// Verified original native input digest; absent legacy evidence is historical only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_sha256: Option<[u8; 32]>,
}

/// Original native submission identity bound by the store before provider entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CodexSubmission {
    /// Stable original client reference, never replaced after an uncertain answer.
    pub client_message: uuid::Uuid,
    /// Fingerprint of the exact prepared native input.
    pub input_sha256: [u8; 32],
    /// Original verified native home used for submission and every readback.
    pub home: std::path::PathBuf,
}

/// Exact native queue evidence independent of turn consumption.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CodexQueueAcceptance {
    /// Native thread that owns the queue item.
    pub session: uuid::Uuid,
    /// Native queue submission ID.
    pub queued_submission: uuid::Uuid,
    /// Relay client ID sent with the queue addition.
    pub client_message: uuid::Uuid,
    /// Watcher observation time. The provider acceptance time is unknown.
    pub first_observed_at_ms: i64,
}

/// Owning adapter proof that the exact original queue item was removed and cannot act.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CodexQueueTakeBack {
    /// Original native thread, never a replacement.
    pub session: uuid::Uuid,
    /// Exact positively deleted queue operation.
    pub queued_submission: uuid::Uuid,
    /// Original stable Relay submission reference.
    pub client_message: uuid::Uuid,
    /// Positive deletion observation before authoritative absence readback.
    pub removed_at_ms: i64,
    /// Complete queue and relevant native-history readback after deletion.
    pub readback_at_ms: i64,
}

/// Versioned Fleet readback carried separately from legacy Relay receipts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CodexFleetReceipt {
    /// Exact supplemental receipt schema version.
    pub schema: u8,
    /// Immutable Relay recipient.
    pub recipient: crate::AgentName,
    /// Verified native thread assigned the work.
    pub session: crate::SessionId,
    /// Exact Relay claim batch.
    pub batch: u64,
    /// Original Relay enqueue and claim identities.
    pub claim: crate::delivery::DeliveryClaim,
    /// Exact queue acceptance, when verified.
    pub acceptance: Option<CodexQueueAcceptance>,
    /// Exact native turn that holds the assignment, when known.
    pub consumed: Option<CodexTurn>,
    /// Why this attempt ended without a native turn, when it did.
    pub failure: Option<String>,
    /// Authoritative original proof clock and managed disposition.
    /// Legacy records without this evidence remain quarantined.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub managed: Option<ManagedDelivery>,
    /// Exact affirmative pre-submission restoration already committed.
    #[serde(default)]
    pub restored_unsent: bool,
    /// Verified no-late-application take-back, independent of managed disposition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub takeback: Option<CodexQueueTakeBack>,
    /// Immutable native input binding captured before possible submission.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub submission: Option<CodexSubmission>,
}

/// One managed result, retained with the original custody record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ManagedDisposition {
    /// An affirmative pre-submission refusal released this exact reservation.
    NotSubmitted,
    /// The original submission still awaits current native consumption proof.
    ConsumptionPending,
    /// Exact, timely and current native consumption was committed.
    Consumed,
    /// No current consumption authority remains; possible original effects stay fenced.
    Failed,
}

/// Stable reason for terminal managed failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ManagedFailure {
    /// The original P4 deadline elapsed without current consumption proof.
    ProofDeadlineElapsed,
    /// The adapter positively removed the original and proved no late application.
    VerifiedTakeBack,
}

/// Shared M20 projection stored once alongside the original Fleet receipt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManagedDelivery {
    /// Relay time persisted before possible original submission.
    pub submitted_at_ms: i64,
    /// One immutable P4 deadline; acceptance and probes never replace it.
    pub deadline_ms: i64,
    /// The current logical result.
    pub disposition: ManagedDisposition,
    /// Typed failure, independent of rendered diagnostics.
    pub reason: Option<ManagedFailure>,
    /// A failed original can still act until authoritative no-effect proof exists.
    pub may_still_execute: bool,
    /// Bounded exact native proof observed after failure or scope loss.
    pub historical_turn: Option<CodexTurn>,
}

impl ManagedDelivery {
    /// Create the original conservative 45-second proof clock.
    #[implements("FR-1583-AC-2")]
    pub fn submitted(now_ms: i64) -> Option<Self> {
        Some(Self {
            submitted_at_ms: now_ms,
            deadline_ms: now_ms.checked_add(45_000)?,
            disposition: ManagedDisposition::ConsumptionPending,
            reason: None,
            may_still_execute: true,
            historical_turn: None,
        })
    }

    /// Whether current proof can still commit at this Relay cut.
    #[must_use]
    #[implements("FR-1583-AC-2")]
    pub fn proof_live(&self, now_ms: i64) -> bool {
        self.disposition == ManagedDisposition::ConsumptionPending && now_ms < self.deadline_ms
    }
}

/// Why a Fleet submission returns to the inbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FleetRelease {
    /// It never reached the Codex queue.
    Unsent,
    /// Its item left the Codex queue and no turn holds it.
    Unread,
    /// Positive deletion plus owning-adapter authoritative no-late-application proof.
    VerifiedTakeBack(CodexQueueTakeBack),
}

impl FleetRelease {
    #[implements("FR-075-AC-11")]
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Unsent => "codex_submission_not_sent",
            Self::Unread => "codex_item_left_unread",
            Self::VerifiedTakeBack(_) => "codex_item_taken_back_verified",
        }
    }
}

/// A transport observation, never evidence that a recipient read the content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryEvidence {
    /// Hook output was written and flushed.
    HookStdout,
    /// Herdr reported successful input submission.
    HerdrPrompt,
    /// Codex app-server accepted the message into the verified thread queue.
    CodexQueued,
    /// The socket receiver's transcript confirmed consumption.
    SocketConfirmed,
    /// The socket receiver reported delivery without transcript confirmation.
    SocketUnconfirmed,
    /// The recipient took the message with a plain inbox read.
    InboxRead,
}

impl DeliveryEvidence {
    #[implements("FR-075-AC-2")]
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::HookStdout => "hook_stdout",
            Self::HerdrPrompt => "herdr_prompt",
            Self::CodexQueued => "codex_queued",
            Self::SocketConfirmed => "socket_confirmed",
            Self::SocketUnconfirmed => "socket_unconfirmed",
            Self::InboxRead => "inbox_read",
        }
    }
}

/// Source-reported cause of an explicit batch dead-letter decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeadLetterReason {
    /// The receiver explicitly denied the delivery.
    ReceiverDenied,
    /// The exact native target no longer exists or was replaced.
    Undeliverable,
    /// The stored entry could not be decoded and its raw bytes were retained.
    Undecodable,
    /// The recipient did not answer the approval hold within its cycle bound.
    ApprovalUnanswered,
    /// Delivery could not be confirmed after the route's bounded attempt.
    DeliveryUnconfirmed,
    /// A managed order did not receive current consumption proof.
    ManagedNotConsumed,
    /// The original exhausted its permitted redelivery count.
    RedeliveryExhausted,
    /// M22 proved the original recipient was pruned and had no remaining holder.
    RecipientPruned,
    /// M22 proved the original recipient was retired and had no remaining holder.
    RecipientRetired,
    /// M22 exhausted the bounded wait for an eligible route.
    RouteWaitExhausted,
    /// M22 could not resolve managed authority before its custody wait expired.
    ManagedAuthorityUnresolved,
    /// M22 could not resolve the original sender to make its one notice attempt.
    SenderUnreachable,
    /// Persisted settlement evidence did not retain a more specific cause.
    Unknown,
}

impl DeadLetterReason {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::ReceiverDenied => "receiver_denied",
            Self::Undeliverable => "undeliverable",
            Self::Undecodable => "undecodable",
            Self::ApprovalUnanswered => "approval_unanswered",
            Self::DeliveryUnconfirmed => "delivery_unconfirmed",
            Self::ManagedNotConsumed => "managed_not_consumed",
            Self::RedeliveryExhausted => "redelivery_exhausted",
            Self::RecipientPruned => "recipient_pruned",
            Self::RecipientRetired => "recipient_retired",
            Self::RouteWaitExhausted => "route_wait_exhausted",
            Self::ManagedAuthorityUnresolved => "managed_authority_unresolved",
            Self::SenderUnreachable => "sender_unreachable",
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

#[cfg(test)]
mod dead_letter_reason_tests {
    use ix_trace_rs::trace;

    use super::DeadLetterReason as Reason;

    #[test]
    #[trace("FR-1581-AC-1", "FR-1585-AC-1")]
    fn accepted_dead_letter_reasons_have_stable_closed_codes() {
        let rows = [
            (Reason::ReceiverDenied, "receiver_denied"),
            (Reason::Undeliverable, "undeliverable"),
            (Reason::Undecodable, "undecodable"),
            (Reason::ApprovalUnanswered, "approval_unanswered"),
            (Reason::DeliveryUnconfirmed, "delivery_unconfirmed"),
            (Reason::ManagedNotConsumed, "managed_not_consumed"),
            (Reason::RedeliveryExhausted, "redelivery_exhausted"),
            (Reason::RecipientPruned, "recipient_pruned"),
            (Reason::RecipientRetired, "recipient_retired"),
            (Reason::RouteWaitExhausted, "route_wait_exhausted"),
            (
                Reason::ManagedAuthorityUnresolved,
                "managed_authority_unresolved",
            ),
            (Reason::SenderUnreachable, "sender_unreachable"),
            (Reason::Unknown, "unknown"),
        ];
        for (reason, expected) in rows {
            assert_eq!(reason.code(), expected);
        }
    }
}
