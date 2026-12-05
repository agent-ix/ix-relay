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
    /// The daemon refused an operation before acceptance.
    Rejected,
    /// Submission may have been accepted; reconciliation is required.
    AcceptanceUnknown,
    /// Native queue acceptance was confirmed, not consumption.
    Queued,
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
    pub sessions: std::collections::BTreeMap<String, CodexCode>,
}
