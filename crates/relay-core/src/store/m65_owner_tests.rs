#![expect(
    clippy::unwrap_used,
    reason = "test code: unwrap is the failure signal"
)]

use std::time::Duration;

use ix_trace_rs::trace;
use redis::Commands;
use uuid::Uuid;

use crate::{
    AgentName, EscalationFiling, EscalationStatus, MachineName, SessionId, TicketId,
    m65_owner::{
        M65Cause, M65Command, M65LookupKey, M65Occurrence, M65Owner, M65OwnerCommand,
        M65OwnerReadback, M65Reason, M65Reference,
    },
    store::Relay,
};

fn relay(test: &str) -> Option<Relay> {
    let url = std::env::var("IX_RELAY_TEST_URL").ok()?;
    Some(
        Relay::connect(&url, Duration::from_secs(2))
            .unwrap()
            .with_prefix(format!("test:m65-owner:{test}:{}:", Uuid::new_v4())),
    )
}

fn filing() -> EscalationFiling {
    EscalationFiling {
        ticket: "AGE-1".parse::<TicketId>().unwrap(),
        lead: "qsl-lead".parse::<AgentName>().unwrap(),
        machine: "node-a".parse::<MachineName>().unwrap(),
        session_id: "sid-1".parse::<SessionId>().unwrap(),
        cwd: None,
        kind: "claude".to_owned(),
        context: "choose a policy".to_owned(),
        options: vec!["a".to_owned(), "b".to_owned()],
        recommendation: "a".to_owned(),
        created_at_ms: 1,
    }
}

fn answer(lookup: Uuid, id: &str, revision: u64, status: EscalationStatus) -> M65OwnerCommand {
    M65OwnerCommand {
        original: M65Occurrence {
            owner: M65Owner::Panel,
            id: Uuid::new_v4(),
        },
        lookup: M65LookupKey(lookup),
        view: Uuid::new_v4(),
        fence: 7,
        principal: M65Reference {
            owner: M65Owner::Panel,
            id: "operator-1".to_owned(),
            revision: 3,
        },
        command: M65Command::Answer {
            escalation: M65Reference {
                owner: M65Owner::M23,
                id: id.to_owned(),
                revision,
            },
            expected_status: status.as_str().to_owned(),
            decision: "approved".to_owned(),
        },
    }
}

#[test]
#[trace("FR-1586-AC-4")]
fn m65_answer_lookup_returns_the_original_atomic_receipt_on_exact_replay() {
    let Some(mut relay) = relay("answer-replay") else {
        return;
    };
    let escalation = relay.escalate(filing()).unwrap();
    let command = answer(
        Uuid::new_v4(),
        escalation.id.as_str(),
        escalation.revision,
        EscalationStatus::Waiting,
    );

    let first = relay.apply_m65_owner_command(command.clone()).unwrap();
    assert!(first.committed_now);
    assert!(matches!(
        &first.readback,
        M65OwnerReadback::Command {
            command: persisted,
            receipt: M65Reference {
                owner: M65Owner::M23,
                revision,
                ..
            },
            ..
        } if persisted == &command.command && *revision == escalation.revision + 1
    ));
    assert_eq!(
        relay.get(&escalation.id).unwrap().revision,
        escalation.revision + 1
    );

    let replay = relay.apply_m65_owner_command(command.clone()).unwrap();
    assert!(!replay.committed_now);
    assert_eq!(replay.readback, first.readback);

    let mut changed = command;
    if let M65Command::Answer { decision, .. } = &mut changed.command {
        *decision = "changed answer".to_owned();
    }
    assert!(matches!(
        relay.apply_m65_owner_command(changed),
        Err(crate::Error::M65OwnerLookupConflict(_))
    ));
}

#[test]
#[trace("FR-1586-AC-4")]
fn m65_stale_revision_refusal_is_durable_and_does_not_change_m23() {
    let Some(mut relay) = relay("stale-revision") else {
        return;
    };
    let escalation = relay.escalate(filing()).unwrap();
    relay.set_investigating(&escalation.id).unwrap();
    let command = answer(
        Uuid::new_v4(),
        escalation.id.as_str(),
        escalation.revision,
        EscalationStatus::Investigating,
    );

    let first = relay.apply_m65_owner_command(command.clone()).unwrap();
    assert!(matches!(
        &first.readback,
        M65OwnerReadback::Refused {
            reason: M65Reason {
                cause: M65Cause::WrongBinding,
                owner: M65Owner::M23,
                ..
            },
            ..
        }
    ));
    assert_eq!(
        relay.get(&escalation.id).unwrap().status,
        EscalationStatus::Investigating
    );
    let replay = relay.apply_m65_owner_command(command).unwrap();
    assert!(!replay.committed_now);
    assert_eq!(replay.readback, first.readback);
}

#[test]
#[trace("FR-1586-AC-4")]
fn m65_stale_status_with_current_revision_is_refused_without_mutation() {
    let Some(mut relay) = relay("stale-status") else {
        return;
    };
    let escalation = relay.escalate(filing()).unwrap();
    let command = answer(
        Uuid::new_v4(),
        escalation.id.as_str(),
        escalation.revision,
        EscalationStatus::Investigating,
    );
    let result = relay.apply_m65_owner_command(command).unwrap();
    assert!(matches!(
        result.readback,
        M65OwnerReadback::Refused {
            reason: M65Reason {
                cause: M65Cause::WrongBinding,
                owner: M65Owner::M23,
                ..
            },
            ..
        }
    ));
    let stored = relay.get(&escalation.id).unwrap();
    assert_eq!(stored.status, EscalationStatus::Waiting);
    assert_eq!(stored.decision, None);
    assert_eq!(stored.revision, escalation.revision);
}

#[test]
#[trace("FR-1586-AC-4")]
fn m65_revision_strings_distinguish_adjacent_large_values_and_increment_exactly() {
    let Some(mut relay) = relay("adjacent-large-revisions") else {
        return;
    };
    let exact = relay.escalate(filing()).unwrap();
    let exact_key = relay.keys.esc_key(&exact.id);
    let _: () = relay
        .conn
        .hset(&exact_key, "revision", "9007199254740992")
        .unwrap();
    let exact_command = answer(
        Uuid::new_v4(),
        exact.id.as_str(),
        9_007_199_254_740_992,
        EscalationStatus::Waiting,
    );
    let applied = relay.apply_m65_owner_command(exact_command).unwrap();
    assert!(applied.committed_now);
    assert!(matches!(
        applied.readback,
        M65OwnerReadback::Command {
            receipt: M65Reference {
                revision: 9_007_199_254_740_993,
                ..
            },
            ..
        }
    ));

    let adjacent = relay.escalate(filing()).unwrap();
    let adjacent_key = relay.keys.esc_key(&adjacent.id);
    let _: () = relay
        .conn
        .hset(&adjacent_key, "revision", "9007199254740993")
        .unwrap();
    let stale_command = answer(
        Uuid::new_v4(),
        adjacent.id.as_str(),
        9_007_199_254_740_992,
        EscalationStatus::Waiting,
    );
    let refused = relay.apply_m65_owner_command(stale_command).unwrap();
    assert!(matches!(
        refused.readback,
        M65OwnerReadback::Refused {
            reason: M65Reason {
                cause: M65Cause::WrongBinding,
                ..
            },
            ..
        }
    ));
    let stored = relay.get(&adjacent.id).unwrap();
    assert_eq!(stored.revision, 9_007_199_254_740_993);
    assert_eq!(stored.status, EscalationStatus::Waiting);
    assert_eq!(stored.decision, None);
}

#[test]
#[trace("FR-1586-AC-4")]
fn m65_zero_malformed_and_i64_max_revisions_never_change_escalation_state() {
    let Some(mut relay) = relay("revision-boundaries") else {
        return;
    };
    for (stored_revision, request_revision) in [
        ("0", 0),
        ("1x", 1),
        ("9223372036854775807", 9_223_372_036_854_775_807),
    ] {
        let escalation = relay.escalate(filing()).unwrap();
        let key = relay.keys.esc_key(&escalation.id);
        let _: () = relay.conn.hset(&key, "revision", stored_revision).unwrap();
        let command = answer(
            Uuid::new_v4(),
            escalation.id.as_str(),
            request_revision,
            EscalationStatus::Waiting,
        );
        let outcome = relay.apply_m65_owner_command(command).unwrap();
        assert!(matches!(
            outcome.readback,
            M65OwnerReadback::Refused {
                reason: M65Reason {
                    cause: M65Cause::UnknownEvidence,
                    owner: M65Owner::M23,
                    ..
                },
                ..
            }
        ));
        let stored = relay.get(&escalation.id).unwrap();
        assert_eq!(stored.status, EscalationStatus::Waiting);
        assert_eq!(stored.decision, None);
        if stored_revision == "1x" {
            assert_eq!(stored.revision, 0);
        } else {
            assert_eq!(stored.revision, request_revision);
        }
    }
}

#[test]
#[trace("FR-1586-AC-4")]
fn m65_direct_transition_validates_revision_before_status_or_decision_write() {
    let Some(mut relay) = relay("transition-revision-boundaries") else {
        return;
    };
    let malformed = relay.escalate(filing()).unwrap();
    let malformed_key = relay.keys.esc_key(&malformed.id);
    let _: () = relay.conn.hset(&malformed_key, "revision", "1x").unwrap();
    assert!(matches!(
        relay.resolve(&malformed.id, "decision"),
        Err(crate::Error::CorruptEscalation { .. })
    ));
    let stored = relay.get(&malformed.id).unwrap();
    assert_eq!(stored.status, EscalationStatus::Waiting);
    assert_eq!(stored.decision, None);
    assert_eq!(stored.revision, 0);

    let exhausted = relay.escalate(filing()).unwrap();
    let exhausted_key = relay.keys.esc_key(&exhausted.id);
    let _: () = relay
        .conn
        .hset(&exhausted_key, "revision", "9223372036854775807")
        .unwrap();
    assert!(matches!(
        relay.resolve(&exhausted.id, "decision"),
        Err(crate::Error::EscalationRevisionExhausted(id)) if id == exhausted.id.as_str()
    ));
    let stored = relay.get(&exhausted.id).unwrap();
    assert_eq!(stored.status, EscalationStatus::Waiting);
    assert_eq!(stored.decision, None);
    assert_eq!(stored.revision, 9_223_372_036_854_775_807);
}

#[test]
#[trace("FR-1586-AC-4")]
fn legacy_escalation_without_revision_remains_readable_but_refuses_m65() {
    let Some(mut relay) = relay("legacy-revision") else {
        return;
    };
    let escalation = relay.escalate(filing()).unwrap();
    let key = relay.keys.esc_key(&escalation.id);
    let _: usize = relay.conn.hdel(&key, "revision").unwrap();
    assert_eq!(relay.get(&escalation.id).unwrap().revision, 0);

    let command = answer(
        Uuid::new_v4(),
        escalation.id.as_str(),
        1,
        EscalationStatus::Waiting,
    );
    let outcome = relay.apply_m65_owner_command(command).unwrap();
    assert!(matches!(
        &outcome.readback,
        M65OwnerReadback::Refused {
            reason: M65Reason {
                cause: M65Cause::UnknownEvidence,
                owner: M65Owner::M23,
                ..
            },
            ..
        }
    ));
    assert_eq!(
        relay.get(&escalation.id).unwrap().status,
        EscalationStatus::Waiting
    );
    let resolved = relay.resolve(&escalation.id, "operator decision").unwrap();
    assert_eq!(resolved.status, EscalationStatus::Resolved);
    assert_eq!(resolved.revision, 1);
}

#[test]
#[trace("FR-1586-AC-4")]
fn public_m65_handoff_records_refusal_until_authenticated_panel_source_exists() {
    let Some(mut relay) = relay("public-refusal") else {
        return;
    };
    let escalation = relay.escalate(filing()).unwrap();
    let command = answer(
        Uuid::new_v4(),
        escalation.id.as_str(),
        escalation.revision,
        EscalationStatus::Waiting,
    );
    let first = relay.forward_panel_owner_command(command.clone()).unwrap();
    assert!(matches!(
        &first,
        M65OwnerReadback::Refused {
            reason: M65Reason {
                cause: M65Cause::MissingAuthority,
                owner: M65Owner::M23,
                ..
            },
            ..
        }
    ));
    let wire = serde_json::to_value(&first).unwrap();
    assert!(wire.get("Refused").is_some());
    assert_eq!(wire["Refused"]["original"]["owner"], "panel");
    assert_eq!(wire["Refused"]["reason"]["owner"], "m23");
    assert_eq!(
        relay.get(&escalation.id).unwrap().status,
        EscalationStatus::Waiting
    );

    let replay = relay.forward_panel_owner_command(command.clone()).unwrap();
    assert_eq!(replay, first);
    let mut changed = command;
    changed.fence += 1;
    assert!(matches!(
        relay.forward_panel_owner_command(changed),
        Err(crate::Error::M65OwnerLookupConflict(_))
    ));
}

#[test]
#[trace("FR-1580-AC-4")]
fn m65_message_lookup_refuses_without_verified_m16_sender_binding() {
    let Some(mut relay) = relay("message-no-binding") else {
        return;
    };
    let command = M65OwnerCommand {
        original: M65Occurrence {
            owner: M65Owner::Panel,
            id: Uuid::new_v4(),
        },
        lookup: M65LookupKey(Uuid::new_v4()),
        view: Uuid::new_v4(),
        fence: 2,
        principal: M65Reference {
            owner: M65Owner::Panel,
            id: "operator-1".to_owned(),
            revision: 1,
        },
        command: M65Command::Message {
            recipient: M65Reference {
                owner: M65Owner::M16,
                id: "qsl-lead".to_owned(),
                revision: 1,
            },
            text: "message".to_owned(),
        },
    };
    let first = relay.forward_panel_owner_command(command.clone()).unwrap();
    assert!(matches!(
        &first,
        M65OwnerReadback::Refused {
            reason: M65Reason {
                cause: M65Cause::MissingAuthority,
                owner: M65Owner::M17,
                ..
            },
            ..
        }
    ));
    let replay = relay.forward_panel_owner_command(command).unwrap();
    assert_eq!(replay, first);
}
