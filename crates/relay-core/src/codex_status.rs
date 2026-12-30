//! Content-free Codex native transport diagnostics shared by watcher and doctor.
use serde::{Deserialize, Serialize};

/// The last observed native transport condition, never inferred from error text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodexCode {
    /// A daemon answered the supported initialization handshake.
    Ready,
    /// The endpoint (including a dangling symlink target) is absent.
    EndpointMissing,
    /// A local connection could not be established.
    ConnectionFailed,
    /// The daemon does not speak the supported protocol.
    ProtocolIncompatible,
    /// Delivery was refused before acceptance, by the daemon or by the
    /// watcher's own limits; the mail returned to the inbox.
    Rejected,
    /// Submission may have been accepted; reconciliation is required.
    AcceptanceUnknown,
    /// Native queue acceptance was confirmed, not consumption.
    Queued,
    /// The exact Fleet delivery appeared in native history.
    Consumed,
}

impl CodexCode {
    /// Whether mail for the session was returned unsent: the lane is not woken.
    #[must_use]
    pub fn not_sent(self) -> bool {
        match self {
            Self::EndpointMissing
            | Self::ConnectionFailed
            | Self::ProtocolIncompatible
            | Self::Rejected => true,
            Self::Ready | Self::AcceptanceUnknown | Self::Queued | Self::Consumed => false,
        }
    }
}

/// Why the last native delivery to a session was not confirmed. Never carries
/// daemon or message text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodexReason {
    /// The daemon answered the request with an error, or it could not be sent.
    RequestRefused,
    /// The daemon did not answer in time or the connection broke.
    NoResponse,
    /// A response lacked a required field or carried a malformed one.
    ResponseMalformed,
    /// The daemon accepted a queue item under another client id.
    ClientIdMismatch,
    /// The local attempt record could not be written, read or cleared.
    AttemptRecord,
    /// Another batch for the same lead still awaits reconciliation.
    LeadHeld,
    /// The watcher holds its maximum number of unresolved attempts.
    AttemptLimit,
    /// The search for a recorded attempt has not reached its end yet; it
    /// resumes on the next tick.
    SearchUnfinished,
    /// A complete search of queue and history did not find the recorded attempt.
    NotFound,
    /// A complete authenticated read showed acceptance without the native turn by the deadline.
    AcceptedNotConsumed,
    /// Available evidence did not establish acceptance of the Fleet submission.
    FleetAcceptanceUnverified,
    /// Available evidence did not establish Fleet native turn consumption by the deadline.
    ConsumptionUnverified,
    /// The exact Fleet native turn was first observed after the deadline.
    TurnObservedLate,
}

impl CodexReason {
    /// A short operator-facing description.
    #[must_use]
    pub fn describe(self) -> &'static str {
        match self {
            Self::RequestRefused => "the daemon refused the request",
            Self::NoResponse => "the daemon did not answer in time",
            Self::ResponseMalformed => {
                "a daemon response lacked a required field or carried a malformed one"
            }
            Self::ClientIdMismatch => "the daemon queued an item under another client id",
            Self::AttemptRecord => "the local attempt record could not be written, read or cleared",
            Self::LeadHeld => "another batch for this lead still awaits reconciliation",
            Self::AttemptLimit => "the watcher holds its maximum number of unresolved attempts",
            Self::SearchUnfinished => {
                "the queue and history search for a recorded attempt continues next tick"
            }
            Self::NotFound => "a recorded attempt is not yet visible in queue or history",
            Self::AcceptedNotConsumed => {
                "Codex accepted the Fleet assignment but no exact native turn was observed by the deadline"
            }
            Self::FleetAcceptanceUnverified => {
                "Fleet queue acceptance could not be verified by the deadline"
            }
            Self::ConsumptionUnverified => {
                "Fleet consumption could not be verified by the deadline"
            }
            Self::TurnObservedLate => {
                "the exact Fleet native turn was first observed after the deadline"
            }
        }
    }
}

/// The last native delivery observation for one session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CodexSession {
    /// Condition of the last delivery or reconciliation.
    pub code: CodexCode,
    /// Why it was not confirmed; absent for confirmed acceptance.
    pub reason: Option<CodexReason>,
    /// When it was observed, in Unix milliseconds.
    pub observed_at_ms: i64,
}

/// One watcher's latest Codex transport observation. Contains no prompt text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CodexStatus {
    /// Effective control socket, after selecting CODEX_HOME.
    pub endpoint: String,
    /// Last condition observed by the transport.
    pub code: CodexCode,
    /// Exact session for a delivery observation; absent for endpoint health.
    pub session: Option<String>,
    /// Number of durable attempts still awaiting acknowledgement/reconciliation.
    pub pending_attempts: usize,
    /// Last delivery observation per session; endpoint probes do not erase failures.
    #[serde(default)]
    pub sessions: std::collections::BTreeMap<String, CodexSession>,
}
