// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Focused Redis producer checks for durable original OpenShell custody.
#![expect(clippy::unwrap_used, reason = "test assertions")]

use std::num::NonZeroUsize;

use ix_trace_rs::trace;
use relay_core::{
    AgentName, Claim, Message, Now, OpenShellLifecycleProof, OpenShellLifecycleState,
    OpenShellRecipient, Place, Popper, Registration, Target, native_operation::NativeOutcome,
};
use relay_test_support::Bus;

fn registration(thread: &str, tab: &str) -> (Registration, OpenShellRecipient) {
    let machine = "fixture".parse().unwrap();
    let session: relay_core::SessionId = thread.parse().unwrap();
    let recipient = OpenShellRecipient {
        gateway: "fixture-gateway".into(),
        workspace: "default".into(),
        sandbox_name: format!("native-{tab}"),
        sandbox_id: format!("immutable-{tab}"),
        thread_id: thread.into(),
        lane: format!("fixture:work:{tab}"),
    };
    let registration = Registration {
        name: AgentName::for_session(&machine, &session),
        machine,
        kind: relay_core::OPENSHELL_KIND.into(),
        session_id: Some(session),
        cwd: None,
        codex_home: None,
        herdr_pane: None,
        place: Some(Place {
            workspace: "work".into(),
            tab: tab.into(),
            herdr_ids: None,
        }),
        last_seen_ms: 1,
    };
    (registration, recipient)
}

fn setup(test: &str) -> Option<(Bus, Registration, OpenShellRecipient, Registration)> {
    let mut bus = Bus::connect(test)?;
    let (receiver, recipient) = registration("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", "code");
    let (sender, sender_recipient) = registration("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb", "plan");
    bus.relay
        .register_openshell(&receiver, &recipient, &[])
        .unwrap();
    bus.relay
        .register_openshell(&sender, &sender_recipient, &[])
        .unwrap();
    let now = bus.relay.relay_now_ms().unwrap();
    bus.relay
        .send(&Message {
            from: sender.name.clone(),
            to: Target::Agent(receiver.name.clone()),
            text: "original native question".into(),
            sent_at_ms: now,
            forwarded: false,
            assignment: None,
        })
        .unwrap();
    Some((bus, receiver, recipient, sender))
}

#[test]
#[trace("FR-19430-AC-2", "FR-19430-AC-5", "FR-19430-AC-7")]
fn native_possible_exec_retains_exact_original_across_restart_reap_and_retirement() {
    let Some((mut bus, receiver, recipient, _sender)) = setup("native-original-restart") else {
        return;
    };
    let popped = bus
        .relay
        .pop_inbox_budget(
            &receiver.name,
            NonZeroUsize::new(1).unwrap(),
            32768,
            Claim::new(Popper::Watcher),
        )
        .unwrap();
    let batch = popped.batch.unwrap();
    assert!(
        bus.relay
            .reserve_native_operation(&receiver.name, batch, 17, &recipient)
            .unwrap()
    );
    let original = bus.relay.native_operations().unwrap().remove(0);
    assert_eq!(
        original.originals[0].original_id,
        popped.original_ids[0].clone().unwrap()
    );
    assert_eq!(original.originals[0].message, popped.messages[0]);
    assert!(!original.originals[0].row.is_empty());
    assert!(
        !bus.relay
            .batch_is_inflight(&receiver.name, batch, Popper::Watcher)
            .unwrap()
    );
    assert!(
        !bus.relay
            .reserve_native_operation(&receiver.name, batch, 17, &recipient)
            .unwrap()
    );
    let mut restarted = bus.another_connection();
    let reaped = restarted
        .reap_expired(&receiver.name, Now::AtMs(i64::MAX))
        .unwrap();
    assert_eq!(reaped.requeued, 0);
    assert_eq!(restarted.inbox_len(&receiver.name).unwrap(), 0);
    assert!(!restarted.settle_native_operation(&original.key()).unwrap());
    let proof = OpenShellLifecycleProof {
        gateway: recipient.gateway.clone(),
        workspace: recipient.workspace.clone(),
        sandbox_name: recipient.sandbox_name.clone(),
        sandbox_id: recipient.sandbox_id.clone(),
        state: OpenShellLifecycleState::Stopped,
    };
    restarted.unregister_openshell(&recipient, &proof).unwrap();
    assert_eq!(restarted.native_operations().unwrap()[0], original);
    assert!(!restarted.settle_native_operation(&original.key()).unwrap());
    assert_eq!(restarted.inbox_len(&receiver.name).unwrap(), 0);
}

#[test]
#[trace("FR-19430-AC-2", "FR-19430-AC-4", "FR-19430-AC-7")]
fn native_completed_original_reply_survives_retirement_before_commit_and_restart() {
    let Some((mut bus, receiver, recipient, sender)) = setup("native-completed-reply-restart")
    else {
        return;
    };
    let popped = bus
        .relay
        .pop_inbox_budget(
            &receiver.name,
            NonZeroUsize::new(1).unwrap(),
            32768,
            Claim::new(Popper::Watcher),
        )
        .unwrap();
    let batch = popped.batch.unwrap();
    assert!(
        bus.relay
            .reserve_native_operation(&receiver.name, batch, 23, &recipient)
            .unwrap()
    );
    let operation = bus.relay.native_operations().unwrap().remove(0);
    let output = b"original attributable completed output".to_vec();
    let outcome = NativeOutcome::Completed {
        output: output.clone(),
        reply: "original answer".into(),
    };
    bus.relay
        .complete_native_operation(&operation.key(), &outcome, None)
        .unwrap();
    let proof = OpenShellLifecycleProof {
        gateway: recipient.gateway.clone(),
        workspace: recipient.workspace.clone(),
        sandbox_name: recipient.sandbox_name.clone(),
        sandbox_id: recipient.sandbox_id.clone(),
        state: OpenShellLifecycleState::Stopped,
    };
    bus.relay.unregister_openshell(&recipient, &proof).unwrap();
    let mut restarted = bus.another_connection();
    assert!(restarted.settle_native_operation(&operation.key()).unwrap());
    assert!(restarted.settle_native_operation(&operation.key()).unwrap());
    let completed = restarted.native_operations().unwrap().remove(0);
    assert_eq!(completed.outcome, outcome);
    assert!(completed.receipts_committed);
    assert!(completed.settled);
    assert_eq!(restarted.inbox_len(&sender.name).unwrap(), 1);
    let reply = restarted
        .pop_inbox(&sender.name, NonZeroUsize::new(2).unwrap())
        .unwrap();
    assert_eq!(reply.messages.len(), 1);
    assert_eq!(reply.messages[0].from, receiver.name);
    assert_eq!(reply.messages[0].to, Target::Agent(sender.name));
    assert!(reply.messages[0].text.ends_with("original answer"));
    assert_eq!(restarted.inbox_len(&receiver.name).unwrap(), 0);
}
