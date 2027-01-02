// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2027 Agent-IX
//! M24's Relay-owned claim, delivery, and Runtime E126 return path.
#![expect(clippy::unwrap_used, reason = "test assertions")]

use ix_trace_rs::trace;
use relay_core::{
    AgentName, DirectoryRead, HerdrPlaceIds, M24WakeRequest, Message, Place, Registration,
    RuntimeM24DueSource, RuntimeM24Resume, Target, machine::IdentityRef,
};
use relay_test_support::{Bus, registration::QualifiedRegistry};

const RUNTIME_M24: &str = "ix://agent-ix/ix-runtime/M24";
const RELAY_M24: &str = "ix://agent-ix/ix-relay/M24";
const E121: &str = "ix://agent-ix/ix-runtime/E121";
const E124: &str = "ix://agent-ix/dev-team/E124";
const E126: &str = "ix://agent-ix/ix-runtime/E126";
const E165: &str = "ix://agent-ix/ix-build/E165";
const E376: &str = "ix://agent-ix/ix-relay/E376";
const NATIVE_RESUME: &str = "ix://agent-ix/ix-runtime/m24_native_resume_receipt";

fn identity(kind: &str, issuer: &str, id: &str) -> IdentityRef {
    IdentityRef {
        kind: kind.into(),
        issuer: issuer.into(),
        id: id.into(),
    }
}

fn association(
    session: &str,
    tab: &str,
    pane: &str,
) -> relay_core::directory_observation::SourceAssociation {
    relay_core::directory_observation::SourceAssociation {
        domain: relay_core::directory_observation::SourceDomain::Herdr,
        session: session.parse().unwrap(),
        address: format!("fixture:work:{tab}").parse().unwrap(),
        pane: Some(relay_core::registration::PaneLocator {
            machine: "fixture".parse().unwrap(),
            workspace: "w1".parse().unwrap(),
            tab: format!("w1:t-{tab}").parse().unwrap(),
            pane: pane.parse().unwrap(),
        }),
    }
}

fn registration(session: &str, tab: &str, pane: &str, now: i64) -> Registration {
    let machine = "fixture".parse().unwrap();
    let session_id = session.parse().unwrap();
    let pane_id: relay_core::PaneId = pane.parse().unwrap();
    Registration {
        name: AgentName::for_session(&machine, &session_id),
        machine,
        kind: "codex".into(),
        session_id: Some(session_id.clone()),
        cwd: None,
        codex_home: None,
        herdr_pane: Some(pane_id.clone()),
        place: Some(Place {
            workspace: "work".into(),
            tab: tab.into(),
            herdr_ids: Some(HerdrPlaceIds {
                workspace: "w1".parse().unwrap(),
                tab: format!("w1:t-{tab}").parse().unwrap(),
                pane: pane_id,
                session_id,
                verified_at_ms: now,
            }),
        }),
        last_seen_ms: now,
    }
}

fn resume_for(
    request: &M24WakeRequest,
    claim: IdentityRef,
    receipt: IdentityRef,
) -> RuntimeM24Resume {
    RuntimeM24Resume {
        event: identity(
            E126,
            RUNTIME_M24,
            &format!(
                "{}:{}{}:8",
                request.original_wait.issuer.len(),
                request.original_wait.issuer,
                request.original_wait.id
            ),
        ),
        input: identity(NATIVE_RESUME, RUNTIME_M24, "native-resume-01"),
        wait: request.wait.clone(),
        evidence: [
            identity("native-turn", "native-owner", "turn-01"),
            claim,
            receipt,
            identity("runtime-read", RUNTIME_M24, "read-01"),
        ],
        target: request.binding.native.clone(),
    }
}

#[test]
#[trace("FR-1587-AC-5", "FR-1587-AC-7")]
fn m24_t13_delivery_and_t15_resume_keep_one_original_custody() {
    let Some(mut bus) = Bus::connect("m24-t13-t15-original") else {
        return;
    };
    let now = bus.relay.relay_now_ms().unwrap();
    let recipient = registration("recipient", "code", "w1:p1", now);
    let sender = registration("sender", "plan", "w1:p2", now);
    let authority = QualifiedRegistry::new(recipient.machine.clone());
    bus.relay = authority.configure(bus.another_connection());
    for (registration, source) in [
        (&recipient, association("recipient", "code", "w1:p1")),
        (&sender, association("sender", "plan", "w1:p2")),
    ] {
        let record = authority.admit(registration.clone(), source, None);
        authority.enroll(&mut bus.relay, &record);
    }
    authority.publish(&mut bus.relay, &[recipient.clone(), sender.clone()]);
    let DirectoryRead::Unique(directory) = bus
        .relay
        .directory_recipient(&recipient.full_address().unwrap())
        .unwrap()
    else {
        panic!("fixture has one current recipient binding");
    };
    let binding = directory.proof.binding.clone().unwrap();
    let original_wait = identity(E121, "ix://agent-ix/ix-board/M24", "wait-01");
    let wait = identity(
        "wait",
        RUNTIME_M24,
        &format!(
            "{}:{}{}:original",
            original_wait.issuer.len(),
            original_wait.issuer,
            original_wait.id
        ),
    );
    let request = M24WakeRequest {
        original_wait: original_wait.clone(),
        wait: wait.clone(),
        due: identity(
            E124,
            RUNTIME_M24,
            &format!(
                "{}:{}{}:7",
                original_wait.issuer.len(),
                original_wait.issuer,
                original_wait.id
            ),
        ),
        due_input: identity(E165, "ix-build", "terminal-01"),
        due_evidence: [
            identity("runtime-read", RUNTIME_M24, "due-read-01"),
            identity("terminal-selector", RUNTIME_M24, "selector-01"),
        ],
        due_source: RuntimeM24DueSource::Build {
            terminal_selector: identity("terminal-selector", RUNTIME_M24, "selector-01"),
            terminal_event: identity(E165, "ix-build", "terminal-01"),
        },
        binding: binding.clone(),
        message: Message {
            from: sender.name.clone(),
            to: Target::Agent(recipient.name.clone()),
            text: "continue the exact waiting operation".into(),
            sent_at_ms: now,
            forwarded: false,
            assignment: None,
        },
    };

    let mut mismatched_due = request.clone();
    mismatched_due.due.id.push_str("-another-wait");
    assert!(bus.relay.deliver_m24_wake(&mismatched_due).is_err());
    assert_eq!(bus.relay.inbox_len(&recipient.name).unwrap(), 0);

    let custody = bus.relay.deliver_m24_wake(&request).unwrap();
    assert_eq!(custody.claim_event.kind, "ix://agent-ix/ix-relay/E125");
    assert_eq!(custody.claim.kind, "wake_claim");
    assert_eq!(custody.claim.issuer, RELAY_M24);
    let receipt = custody.receipt.clone().unwrap();
    assert_eq!(receipt.kind, E376);
    assert_eq!(receipt.issuer, RELAY_M24);
    assert_eq!(receipt.id, custody.message_id.as_deref().unwrap());
    assert_eq!(bus.relay.inbox_len(&recipient.name).unwrap(), 1);
    assert_eq!(
        bus.relay.latest_receipt_outcome(&receipt.id).unwrap(),
        Some(relay_core::receipts::ReceiptOutcome::Queued)
    );

    let retry = bus.relay.deliver_m24_wake(&request).unwrap();
    assert_eq!(retry, custody);
    assert_eq!(bus.relay.inbox_len(&recipient.name).unwrap(), 1);

    let mut wrong_claim = resume_for(&request, custody.claim.clone(), receipt.clone());
    wrong_claim.evidence[1].id.push_str("-wrong");
    assert!(bus.relay.consume_m24_resume(&wrong_claim).is_err());
    assert_eq!(bus.relay.inbox_len(&recipient.name).unwrap(), 1);

    let mut wrong_target = resume_for(&request, custody.claim.clone(), receipt.clone());
    wrong_target.target.generation.id.push_str("-wrong");
    assert!(bus.relay.consume_m24_resume(&wrong_target).is_err());
    assert_eq!(bus.relay.inbox_len(&recipient.name).unwrap(), 1);

    let resume = resume_for(&request, custody.claim.clone(), receipt);
    let first = bus.relay.consume_m24_resume(&resume).unwrap();
    assert!(!first.replayed);
    assert_eq!(first.custody.resumed.as_ref(), Some(&resume));
    let replay = bus.relay.consume_m24_resume(&resume).unwrap();
    assert!(replay.replayed);
    assert_eq!(replay.custody, first.custody);
    assert_eq!(bus.relay.inbox_len(&recipient.name).unwrap(), 1);

    let mut different_event = resume;
    different_event.event.id.push_str("-different");
    assert!(bus.relay.consume_m24_resume(&different_event).is_err());
}
