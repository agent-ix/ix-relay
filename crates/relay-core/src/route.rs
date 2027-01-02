// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! M19's ordered route decision. The watcher supplies observations and carries
//! out the selected adapter; it does not choose a competing route.

use ix_trace_rs::implements;

use crate::{Message, delivery::AssignmentState, machine::RegistrationBindingRef};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
/// The prepared message class used by the M19 route table.
pub enum MessageRouteKind {
    /// A scoped wake carrying the current wake fence.
    ScopedWake,
    /// A recovery order carrying current recovery authority.
    RecoveryOrder,
    /// A typed managed assignment order.
    ManagedAssignment,
    /// Ordinary mail or another message without a special route class.
    Ordinary,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
/// The current recipient adapter class.
pub enum RecipientRouteKind {
    /// The OpenShell native socket adapter.
    OpenShell,
    /// The OpenCode plugin consumer, whose receipt adapter is not yet qualified.
    OpenCode,
    /// Any other recipient kind.
    Other,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
/// The harness adapter class observed for the recipient.
pub enum HarnessRouteKind {
    /// A Claude Code socket recipient.
    Claude,
    /// A Codex application server recipient.
    Codex,
    /// Any other harness.
    Other,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
/// The result of checking prepared assignment authority.
pub enum ManagedAuthority {
    /// The prepared batch has verified unmanaged rows only.
    Ordinary,
    /// Every prepared assignment is current for this recipient.
    ExactCurrent,
    /// The batch is empty or at least one authority input is unknown.
    Unknown,
    /// At least one prepared assignment is superseded or mismatched.
    Mismatch,
}

/// Projects the M20/M18 preparation result into the only route authority the
/// watcher may use. No messages or an unresolved component grants no authority.
#[implements("FR-1581-AC-4", "FR-1583-AC-4")]
pub fn managed_authority(states: &[AssignmentState]) -> ManagedAuthority {
    if states.is_empty() {
        return ManagedAuthority::Unknown;
    }
    if states
        .iter()
        .all(|state| *state == AssignmentState::Unmanaged)
    {
        return ManagedAuthority::Ordinary;
    }
    if states
        .iter()
        .any(|state| *state == AssignmentState::Superseded)
    {
        return ManagedAuthority::Mismatch;
    }
    if states
        .iter()
        .all(|state| *state == AssignmentState::Current)
    {
        return ManagedAuthority::ExactCurrent;
    }
    ManagedAuthority::Unknown
}

/// Whether a prepared group contains typed managed assignment work that needs
/// M20 custody before a native Codex submission.
#[implements("FR-1582-AC-1", "FR-1583-AC-4")]
pub fn requires_managed_custody(messages: &[Message]) -> bool {
    messages
        .iter()
        .any(|message| message.event_kind() == crate::EventKind::AssignmentOrder)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
/// Observations available to the accepted route decision after preparation.
pub struct RouteFacts {
    /// Typed kind of the prepared message batch.
    pub message: MessageRouteKind,
    /// Recipient kind resolved from current registration.
    pub recipient: RecipientRouteKind,
    /// Harness type resolved from current registration.
    pub harness: HarnessRouteKind,
    /// Whether the Claude socket adapter can accept this delivery.
    pub socket_connected: bool,
    /// Whether Codex application-server access has been verified.
    pub codex_app_server_reachable: bool,
    /// Whether the exact Codex home is resolved.
    pub codex_home_resolved: bool,
    /// Whether the exact native R04 adapter and matching Runtime M34 grant are qualified.
    pub r04_qualified: bool,
    /// Whether the caller explicitly requested Herdr delivery.
    pub forced_herdr: bool,
    /// Whether the exact Herdr pane is ready for input.
    pub pane_ready: bool,
    /// Exact plugin-side receipt that the OpenCode consumer claimed this prepared message.
    pub opencode_plugin_receipt: bool,
    /// Authority derived from the final prepared message snapshot.
    pub managed_authority: ManagedAuthority,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
/// Stable identifier of an accepted M19 route row.
pub enum RouteId {
    /// Claude socket.
    R01,
    /// Reserved M19 route row.
    R02,
    /// Codex application server.
    R03,
    /// Codex managed route qualified by matching Runtime M34 evidence.
    R04,
    /// Reserved M19 route row.
    R05,
    /// Herdr terminal adapter.
    R06,
    /// Reserved M19 route row.
    R07,
    /// Reserved M19 route row.
    R08,
    /// Reserved M19 route row.
    R09,
    /// Reserved M19 route row.
    R10,
    /// OpenShell native adapter.
    R11,
    /// Reserved M19 route row.
    R12,
    /// OpenCode plugin consumer; currently lacks a claim/receipt handshake.
    R13,
    /// Scoped wake route.
    R14,
    /// Recovery order route.
    R15,
    /// Deferred generic route.
    R16,
}

/// Persisted lifecycle state for one exact M19 delivery attempt.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteAttemptState {
    /// No eligible route is ready; the original remains queued for readiness.
    WaitingForRoute,
    /// Exact message, route and recipient binding are pinned before submit.
    Prepared,
    /// The adapter crossed its possible-submission boundary.
    Submitting,
    /// The route returned an attributable acceptance result.
    Accepted,
    /// Submission may have happened; original custody remains unresolved.
    Ambiguous,
    /// Accepted route requires separate consumption proof.
    AwaitingProof,
    /// Exact current consumption evidence was committed.
    Consumed,
    /// Route proved no submission occurred.
    NotSent,
    /// Receiver explicitly denied the attempt.
    Denied,
    /// The exact route deadline elapsed.
    Expired,
    /// Authoritative provider or recipient evidence proved the destination unusable.
    Undeliverable,
    /// This route's declared contract ends at acceptance.
    AcceptedTerminal,
}

/// Durable E135 binding plus the latest accepted M19 lifecycle projection.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouteAttempt {
    /// Record schema version.
    pub schema: u8,
    /// Exact original enqueue and in-flight claim.
    pub claim: crate::delivery::DeliveryClaim,
    /// Exact M18 batch that owns this claim.
    pub batch: u64,
    /// Owning M19 route; R15 may name its selected native delegate separately.
    pub route: RouteId,
    /// Native route selected by a delegating route, if present.
    pub delegate: Option<RouteId>,
    /// Exact current M16 recipient generation pinned by E135.
    pub destination: RegistrationBindingRef,
    /// Latest accepted lifecycle status.
    pub state: RouteAttemptState,
    /// Time an exact late consumption proof was observed after expiry; observation only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub late_proof_observed_at_ms: Option<i64>,
    /// Relay time at exact route selection.
    pub selected_at_ms: i64,
    /// Relay time of the latest lifecycle transition.
    pub updated_at_ms: i64,
}

/// An M19 terminal transition that must commit with its M18 custody action.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RouteAttemptSettlement {
    /// Exact original enqueue and delivery claim.
    pub claim: crate::delivery::DeliveryClaim,
    /// Exact terminal M19 state proved by the adapter.
    pub state: RouteAttemptState,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
/// A route result that must wait for missing evidence or capability.
pub enum RouteHold {
    /// Prepared assignment authority is incomplete.
    ManagedAuthorityUnknown,
    /// No installed transport can carry this managed message.
    ManagedRouteUnavailable,
    /// OpenCode has no typed claim/consume receipt for this prepared message.
    OpenCodeReceiptUnavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
/// A route refusal caused by contradictory assignment evidence.
pub enum RouteRefusal {
    /// Prepared assignment scope differs from the current recipient binding.
    ManagedScopeMismatch,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
/// The route selector’s result for one prepared batch.
pub enum RouteDecision {
    /// Select the named accepted route.
    Select(RouteId),
    /// Select an accepted route which submits through a core-selected native route.
    SelectDelegate {
        /// Route which owns the attempt lifecycle.
        route: RouteId,
        /// Native route which carries the submission.
        delegate: RouteId,
    },
    /// Defer delivery until the missing authority or adapter is available.
    Hold(RouteHold),
    /// Refuse delivery without submitting the message.
    Refuse(RouteRefusal),
}

/// Applies the accepted M19 route order to watcher observations.
#[implements("FR-1582-AC-1", "FR-1582-AC-4")]
pub fn select_route(facts: RouteFacts) -> RouteDecision {
    use RouteDecision::{Hold, Select};
    use RouteHold::*;
    use RouteId::*;

    if facts.managed_authority == ManagedAuthority::Mismatch {
        return RouteDecision::Refuse(RouteRefusal::ManagedScopeMismatch);
    }
    if facts.managed_authority == ManagedAuthority::Unknown {
        return Hold(ManagedAuthorityUnknown);
    }
    match facts.message {
        MessageRouteKind::ScopedWake => return Select(R14),
        MessageRouteKind::RecoveryOrder => {
            let delegate = match facts.recipient {
                RecipientRouteKind::OpenShell => Some(R11),
                RecipientRouteKind::OpenCode => None,
                RecipientRouteKind::Other
                    if facts.harness == HarnessRouteKind::Claude
                        && facts.socket_connected
                        && !facts.forced_herdr =>
                {
                    Some(R01)
                }
                RecipientRouteKind::Other
                    if facts.harness == HarnessRouteKind::Codex && facts.r04_qualified =>
                {
                    Some(R04)
                }
                RecipientRouteKind::Other
                    if facts.harness == HarnessRouteKind::Codex
                        && facts.codex_app_server_reachable
                        && facts.codex_home_resolved =>
                {
                    Some(R03)
                }
                _ => None,
            };
            return delegate.map_or(Hold(ManagedRouteUnavailable), |delegate| {
                RouteDecision::SelectDelegate {
                    route: R15,
                    delegate,
                }
            });
        }
        MessageRouteKind::ManagedAssignment | MessageRouteKind::Ordinary => {}
    }
    let managed = facts.managed_authority == ManagedAuthority::ExactCurrent;
    match facts.recipient {
        RecipientRouteKind::OpenShell => return Select(R11),
        RecipientRouteKind::OpenCode => {
            return if managed {
                Hold(ManagedRouteUnavailable)
            } else if facts.opencode_plugin_receipt {
                Select(R13)
            } else {
                Hold(OpenCodeReceiptUnavailable)
            };
        }
        RecipientRouteKind::Other => {}
    }
    if facts.harness == HarnessRouteKind::Claude && facts.socket_connected && !facts.forced_herdr {
        return Select(R01);
    }
    if facts.harness == HarnessRouteKind::Codex {
        if facts.codex_app_server_reachable && facts.codex_home_resolved {
            return Select(R03);
        }
        if managed {
            return Hold(ManagedRouteUnavailable);
        }
        return Select(R16);
    }
    if managed {
        return Hold(ManagedRouteUnavailable);
    }
    if facts.forced_herdr || facts.pane_ready {
        return Select(R06);
    }
    Select(R16)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ordinary() -> RouteFacts {
        RouteFacts {
            message: MessageRouteKind::Ordinary,
            recipient: RecipientRouteKind::Other,
            harness: HarnessRouteKind::Other,
            socket_connected: false,
            codex_app_server_reachable: false,
            codex_home_resolved: false,
            r04_qualified: false,
            forced_herdr: false,
            pane_ready: false,
            opencode_plugin_receipt: false,
            managed_authority: ManagedAuthority::Ordinary,
        }
    }

    #[test]
    fn accepted_route_rows_keep_priority_and_hold_unknown_managed_authority() {
        let mut facts = ordinary();
        let rows = [
            (
                MessageRouteKind::ScopedWake,
                RouteDecision::Select(RouteId::R14),
            ),
            (
                MessageRouteKind::RecoveryOrder,
                RouteDecision::Hold(RouteHold::ManagedRouteUnavailable),
            ),
        ];
        for (message, expected) in rows {
            facts.message = message;
            assert_eq!(select_route(facts), expected);
        }
        facts = ordinary();
        facts.message = MessageRouteKind::RecoveryOrder;
        facts.recipient = RecipientRouteKind::OpenShell;
        assert_eq!(
            select_route(facts),
            RouteDecision::SelectDelegate {
                route: RouteId::R15,
                delegate: RouteId::R11,
            }
        );
        facts.recipient = RecipientRouteKind::Other;
        facts.harness = HarnessRouteKind::Codex;
        facts.codex_app_server_reachable = true;
        facts.codex_home_resolved = true;
        assert_eq!(
            select_route(facts),
            RouteDecision::SelectDelegate {
                route: RouteId::R15,
                delegate: RouteId::R03,
            }
        );
        facts.r04_qualified = true;
        assert_eq!(
            select_route(facts),
            RouteDecision::SelectDelegate {
                route: RouteId::R15,
                delegate: RouteId::R04,
            }
        );
        facts.message = MessageRouteKind::ScopedWake;
        facts.managed_authority = ManagedAuthority::Unknown;
        assert_eq!(
            select_route(facts),
            RouteDecision::Hold(RouteHold::ManagedAuthorityUnknown)
        );

        facts = ordinary();
        facts.recipient = RecipientRouteKind::OpenShell;
        assert_eq!(select_route(facts), RouteDecision::Select(RouteId::R11));
        facts.managed_authority = ManagedAuthority::Mismatch;
        assert_eq!(
            select_route(facts),
            RouteDecision::Refuse(RouteRefusal::ManagedScopeMismatch)
        );
        facts.managed_authority = ManagedAuthority::Ordinary;
        facts.recipient = RecipientRouteKind::OpenCode;
        assert_eq!(
            select_route(facts),
            RouteDecision::Hold(RouteHold::OpenCodeReceiptUnavailable)
        );
        facts.opencode_plugin_receipt = true;
        assert_eq!(select_route(facts), RouteDecision::Select(RouteId::R13));
        facts.managed_authority = ManagedAuthority::ExactCurrent;
        assert_eq!(
            select_route(facts),
            RouteDecision::Hold(RouteHold::ManagedRouteUnavailable)
        );

        facts = ordinary();
        facts.harness = HarnessRouteKind::Claude;
        facts.socket_connected = true;
        assert_eq!(select_route(facts), RouteDecision::Select(RouteId::R01));
        facts.forced_herdr = true;
        assert_eq!(select_route(facts), RouteDecision::Select(RouteId::R06));

        facts = ordinary();
        facts.harness = HarnessRouteKind::Codex;
        facts.codex_app_server_reachable = true;
        facts.codex_home_resolved = true;
        assert_eq!(select_route(facts), RouteDecision::Select(RouteId::R03));
        facts.codex_home_resolved = false;
        assert_eq!(select_route(facts), RouteDecision::Select(RouteId::R16));

        facts = ordinary();
        facts.harness = HarnessRouteKind::Codex;
        facts.codex_app_server_reachable = true;
        facts.codex_home_resolved = true;
        facts.managed_authority = ManagedAuthority::ExactCurrent;
        assert_eq!(select_route(facts), RouteDecision::Select(RouteId::R03));
        facts.codex_app_server_reachable = false;
        assert_eq!(
            select_route(facts),
            RouteDecision::Hold(RouteHold::ManagedRouteUnavailable)
        );
        facts.managed_authority = ManagedAuthority::Unknown;
        assert_eq!(
            select_route(facts),
            RouteDecision::Hold(RouteHold::ManagedAuthorityUnknown)
        );
        facts.managed_authority = ManagedAuthority::Mismatch;
        assert_eq!(
            select_route(facts),
            RouteDecision::Refuse(RouteRefusal::ManagedScopeMismatch)
        );

        assert_eq!(managed_authority(&[]), ManagedAuthority::Unknown);
        assert_eq!(
            managed_authority(&[AssignmentState::Current, AssignmentState::Current]),
            ManagedAuthority::ExactCurrent
        );
        assert_eq!(
            managed_authority(&[AssignmentState::Unmanaged]),
            ManagedAuthority::Ordinary
        );
        assert_eq!(
            managed_authority(&[AssignmentState::AuthorityUncertain]),
            ManagedAuthority::Unknown
        );
        assert_eq!(
            managed_authority(&[AssignmentState::RecipientUncertain]),
            ManagedAuthority::Unknown
        );
        assert_eq!(
            managed_authority(&[AssignmentState::Current, AssignmentState::Unmanaged]),
            ManagedAuthority::Unknown
        );
        let ordinary = Message {
            from: "fixture:work:sender".parse().unwrap(),
            to: crate::Target::Agent("fixture:work:recipient".parse().unwrap()),
            text: "ordinary".into(),
            sent_at_ms: 1,
            forwarded: false,
            assignment: None,
        };
        assert!(!requires_managed_custody(std::slice::from_ref(&ordinary)));
        let mut managed = ordinary.clone();
        managed.assignment = Some(Box::new(crate::delivery::ManagedAssignmentStamp {
            schema: crate::delivery::AssignmentSchema::V1,
            authority: None,
            lane: "fixture:work:code".parse().unwrap(),
            recipient: "fixture:work:recipient".parse().unwrap(),
            session: "recipient".parse().unwrap(),
            revision: 1,
            digest: "a".repeat(64),
        }));
        assert!(requires_managed_custody(&[managed]));
        assert_eq!(
            managed_authority(&[AssignmentState::Superseded]),
            ManagedAuthority::Mismatch
        );
    }
}
