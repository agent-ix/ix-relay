//! Native hook evidence for a protected managed launch.

use ix_trace_rs::implements;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{DirectoryRecipient, Harness, PaneId, Registration, SessionId};

/// Identity carried by a native start event. Child events use the parent
/// session from the common hook envelope and a separate opaque agent ID.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", deny_unknown_fields)]
pub enum NativeStart {
    /// Start or resume of a native lead.
    SessionStart,
    /// Start of a direct child under a managed lead.
    SubagentStart {
        /// The exact identifier emitted by the harness for this child.
        agent_id: String,
    },
    /// A fresh observation at the native Stop boundary.
    LivePlacement {
        /// The exact child identity from the native event, or absent for lead Stop.
        agent_id: Option<String>,
    },
}

/// An observation the managed hook sends over the protected launch channel.
/// The controller owns replay protection and the case assignment generation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeStartReceipt {
    /// The source harness.
    pub harness: Harness,
    /// The session from the event, which is the parent session for a child.
    pub session_id: SessionId,
    /// The Herdr pane verified for the lead or parent.
    pub pane: PaneId,
    /// The full, unique lane address from the current directory observation.
    pub address: String,
    /// Revision of the current directory lease.
    pub directory_revision: u64,
    /// Stable identity of the exact native enrollment and Herdr location.
    pub registration_epoch: String,
    /// Live Herdr pane state sequence from the same session observation.
    pub herdr_state_change_seq: u64,
    /// Time in Unix milliseconds when the matching evidence was observed.
    pub observed_at_ms: i64,
    /// Expiry of the matching directory publication on the controller's clock.
    pub expires_at_ms: i64,
    /// The exact native event identity.
    pub start: NativeStart,
}

impl NativeStartReceipt {
    /// Match the event to the durable registration, a live local topology
    /// observation and the current unique directory lease. A launch channel
    /// must separately authenticate the hook and correlate the assignment.
    #[must_use]
    #[implements("FR-033-AC-5", "FR-033-AC-6", "FR-033-AC-7")]
    pub fn from_verified(
        harness: Harness,
        session_id: &SessionId,
        start: NativeStart,
        registered: &Registration,
        live: &Registration,
        directory: &DirectoryRecipient,
        (herdr_state_change_seq, observed_at_ms, expires_at_ms): (u64, i64, i64),
    ) -> Option<Self> {
        if expires_at_ms <= observed_at_ms {
            return None;
        }
        let agent_id = match &start {
            NativeStart::SessionStart => None,
            NativeStart::SubagentStart { agent_id } => Some(agent_id),
            NativeStart::LivePlacement { agent_id } => agent_id.as_ref(),
        };
        if agent_id.is_some_and(|agent_id| {
            agent_id.trim().is_empty()
                || agent_id.len() > crate::MAX_ID_BYTES
                || agent_id != &crate::text::sanitise_line(agent_id)
        }) {
            return None;
        }
        let address = live.full_address()?;
        let pane = live.herdr_pane.as_ref()?;
        let live_ids = live.verified_place()?.herdr_ids.as_ref()?;
        let kind = match harness {
            Harness::Claude => "claude",
            Harness::Codex => "codex",
        };
        for record in [live, registered, &directory.registration] {
            let ids = record.verified_place()?.herdr_ids.as_ref()?;
            if record.session_id.as_ref() != Some(session_id)
                || &ids.session_id != session_id
                || ids.tab != live_ids.tab
                || ids.workspace != live_ids.workspace
                || record.herdr_pane.as_ref() != Some(pane)
                || record.full_address().as_ref() != Some(&address)
                || !record.kind.eq_ignore_ascii_case(kind)
            {
                return None;
            }
        }
        let mut digest = Sha256::new();
        for id in [
            live.machine.as_str(),
            session_id.as_str(),
            live_ids.workspace.as_str(),
            live_ids.tab.as_str(),
            pane.as_str(),
        ] {
            digest.update(id.as_bytes());
            digest.update([0]);
        }
        Some(Self {
            harness,
            session_id: session_id.clone(),
            pane: pane.clone(),
            address: address.to_string(),
            directory_revision: directory.revision(),
            registration_epoch: format!("{:x}", digest.finalize()),
            herdr_state_change_seq,
            observed_at_ms,
            expires_at_ms,
            start,
        })
    }
}

#[cfg(test)]
mod tests {
    use ix_trace_rs::trace;

    use super::*;

    #[expect(clippy::unwrap_used, reason = "fixture ids are well formed")]
    fn observed(start: NativeStart) -> NativeStartReceipt {
        NativeStartReceipt {
            harness: Harness::Codex,
            session_id: "real-parent".parse().unwrap(),
            pane: "w1:p1".parse().unwrap(),
            address: "titan:dev:delivery".into(),
            directory_revision: 17,
            registration_epoch: "registered-parent".into(),
            herdr_state_change_seq: 6,
            observed_at_ms: 10_000,
            expires_at_ms: 20_000,
            start,
        }
    }

    fn challenge() -> NativeChallenge {
        NativeChallenge {
            schema: 1,
            challenge: "one-use".into(),
            request: NativeRequest::Bind,
            expected: NativeExpected {
                harness: Harness::Codex,
                lane: "titan:dev:delivery".into(),
                target: serde_json::json!({"generation": 2}),
                target_nonce: "controller-assignment".into(),
                native_session_id: None,
                agent_id: None,
            },
        }
    }

    #[test]
    #[trace("FR-033-AC-5", "FR-033-AC-7")]
    #[expect(clippy::unwrap_used, reason = "fixture identity matches")]
    fn lead_session_start_matches_the_controller_challenge() {
        let mut wrong_lane = challenge();
        wrong_lane.expected.lane = "titan:dev:other".into();
        assert!(
            observed(NativeStart::SessionStart)
                .reply(wrong_lane, "e1".into())
                .is_none()
        );
        let mut wrong_request = challenge();
        wrong_request.request = NativeRequest::LivePlacement;
        assert!(
            observed(NativeStart::SessionStart)
                .reply(wrong_request, "e2".into())
                .is_none()
        );
        let reply = observed(NativeStart::SessionStart)
            .reply(challenge(), "e3".into())
            .unwrap();
        assert_eq!(reply.native_session_id.as_str(), "real-parent");
        assert_eq!(reply.registration_epoch, "registered-parent");
        assert_eq!(reply.herdr_state_change_seq, 6);
        assert_eq!(reply.event, NativeSource::SessionStart);
        assert_eq!(reply.target, serde_json::json!({"generation": 2}));
    }

    #[test]
    #[trace("FR-033-AC-7")]
    #[expect(
        clippy::unwrap_used,
        reason = "the runtime challenge fixture is well formed"
    )]
    fn native_placement_matches_the_controller_wire() {
        let request: NativeChallenge = serde_json::from_value(serde_json::json!({
            "schema": 1,
            "challenge": "fresh-read",
            "request": "live_placement",
            "expected": {
                "target": {"case": "sample", "assignment_generation": 4},
                "target_nonce": "exact-assignment",
                "harness": "codex",
                "lane": "titan:dev:delivery",
                "native_session_id": "real-parent",
                "agent_id": null
            }
        }))
        .unwrap();
        let response = observed(NativeStart::LivePlacement { agent_id: None })
            .reply(request, "e4".into())
            .unwrap();
        let value = serde_json::to_value(response).unwrap();
        assert_eq!(value["registration_epoch"], "registered-parent");
        assert_eq!(value["herdr_state_change_seq"], 6);
        assert_eq!(value["challenge"], "fresh-read");
        assert_eq!(value["target_nonce"], "exact-assignment");
        assert_eq!(value["event"], "live_placement");
        assert!(value.get("agent_id").is_none());
    }

    #[test]
    #[trace("FR-033-AC-6")]
    #[expect(clippy::unwrap_used, reason = "fixture ids are well formed")]
    fn child_event_cannot_supply_a_sibling_or_parent_identity() {
        let child = observed(NativeStart::SubagentStart {
            agent_id: "child-a".into(),
        });
        for (parent, agent) in [("other-parent", "child-a"), ("real-parent", "child-b")] {
            let mut request = challenge();
            request.expected.native_session_id = Some(parent.parse().unwrap());
            request.expected.agent_id = Some(agent.into());
            assert!(child.clone().reply(request, "refused".into()).is_none());
        }
        let mut request = challenge();
        request.expected.native_session_id = Some("real-parent".parse().unwrap());
        request.expected.agent_id = Some("child-a".into());
        let reply = child.reply(request, "accepted".into()).unwrap();
        assert_eq!(reply.native_session_id.as_str(), "real-parent");
        assert_eq!(reply.agent_id.as_deref(), Some("child-a"));
        assert_eq!(reply.event, NativeSource::SubagentStart);
    }
}

/// One challenge from the protected local controller for this hook invocation.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeChallenge {
    /// Protocol schema version.
    pub schema: u32,
    /// One-use identifier issued by the controller.
    pub challenge: String,
    /// Which native event the controller expects.
    pub request: NativeRequest,
    /// The controller's assignment and expected identity.
    pub expected: NativeExpected,
}

/// Native operation associated with this challenge.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeRequest {
    /// A lead or child start may establish a binding.
    Bind,
    /// An exact Stop requires a fresh placement observation.
    LivePlacement,
}

/// Controller expectations used to refuse events on another assignment.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeExpected {
    /// Native harness of the assignment.
    pub harness: Harness,
    /// Verified full lane for the lead or parent.
    pub lane: String,
    /// Opaque assignment identity, echoed for the issuing controller to verify.
    pub target: serde_json::Value,
    /// Controller-issued identity of the exact assignment reservation.
    pub target_nonce: String,
    /// Exact native session when already known, including the parent for a child.
    pub native_session_id: Option<SessionId>,
    /// Exact native child ID, or absent for a lead.
    pub agent_id: Option<String>,
}

/// Native source event on the controller wire.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeSource {
    /// Lead SessionStart.
    SessionStart,
    /// Direct SubagentStart under an exact parent.
    SubagentStart,
    /// Current placement during Stop or SubagentStop.
    LivePlacement,
}

/// A typed response sent only over the managed launch's private channel.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeChallengeReply {
    /// Protocol schema version.
    pub schema: u32,
    /// The exact challenge issued on this connection.
    pub challenge: String,
    /// Identity of the hook observation.
    pub event_id: String,
    /// Native source event.
    pub event: NativeSource,
    /// The native harness.
    pub harness: Harness,
    /// Native lead or parent session.
    pub native_session_id: SessionId,
    /// Native child agent ID when the event belongs to a direct child.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    /// Verified full lane address.
    pub lane: String,
    /// Exact live Herdr pane.
    pub herdr_pane: PaneId,
    /// Stable identity of the exact native enrollment and Herdr location.
    pub registration_epoch: String,
    /// Live Herdr pane state sequence from the same session observation.
    pub herdr_state_change_seq: u64,
    /// Time of observation in local Unix milliseconds.
    pub observed_at_ms: i64,
    /// Lease expiry in local Unix milliseconds.
    pub expires_at_ms: i64,
    /// The opaque assignment identity received from the controller.
    pub target: serde_json::Value,
    /// The controller's assignment nonce, echoed without modification.
    pub target_nonce: String,
}

impl NativeStartReceipt {
    /// Join the native observation to the protected controller challenge.
    #[must_use]
    #[implements("FR-033-AC-5", "FR-033-AC-6", "FR-033-AC-7")]
    pub fn reply(
        self,
        challenge: NativeChallenge,
        event_id: String,
    ) -> Option<NativeChallengeReply> {
        let (event, request, agent_id) = match self.start {
            NativeStart::SessionStart => (NativeSource::SessionStart, NativeRequest::Bind, None),
            NativeStart::SubagentStart { agent_id } => (
                NativeSource::SubagentStart,
                NativeRequest::Bind,
                Some(agent_id),
            ),
            NativeStart::LivePlacement { agent_id } => (
                NativeSource::LivePlacement,
                NativeRequest::LivePlacement,
                agent_id,
            ),
        };
        let expected = challenge.expected;
        if challenge.schema != 1
            || challenge.request != request
            || expected.harness != self.harness
            || !expected.lane.eq_ignore_ascii_case(&self.address)
            || expected.agent_id != agent_id
            || expected
                .native_session_id
                .as_ref()
                .is_some_and(|session| session != &self.session_id)
            || (agent_id.is_some() && expected.native_session_id.is_none())
        {
            return None;
        }
        Some(NativeChallengeReply {
            schema: 1,
            challenge: challenge.challenge,
            event_id,
            event,
            harness: self.harness,
            native_session_id: self.session_id,
            agent_id,
            lane: self.address,
            herdr_pane: self.pane,
            registration_epoch: self.registration_epoch,
            herdr_state_change_seq: self.herdr_state_change_seq,
            observed_at_ms: self.observed_at_ms,
            expires_at_ms: self.expires_at_ms,
            target: expected.target,
            target_nonce: expected.target_nonce,
        })
    }
}
