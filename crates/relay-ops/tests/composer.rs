// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Composer inspection fixtures for long-running Codex turns (SWM-565).
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "isolated test fixtures"
)]

use ix_trace_rs::trace;
use relay_core::{AgentName, HerdrPlaceIds, MachineName, Place, Registration, SessionId};
use relay_ops::composer::{RecipientInput, observe};
use std::{cell::RefCell, collections::VecDeque, time::Duration};

struct Fixture {
    replies: RefCell<VecDeque<Vec<u8>>>,
    calls: RefCell<Vec<Vec<String>>>,
}
impl herdr_cli::ProcessRunner for Fixture {
    fn run(
        &self,
        _: &str,
        args: &[&str],
        _: Duration,
    ) -> Result<herdr_cli::Output, herdr_cli::ProcessError> {
        self.calls
            .borrow_mut()
            .push(args.iter().map(|arg| (*arg).to_owned()).collect());
        Ok(herdr_cli::Output {
            status_code: 0,
            success: true,
            stdout: self
                .replies
                .borrow_mut()
                .pop_front()
                .expect("fixture command"),
            stderr: Vec::new(),
        })
    }
}
fn get(session: &str) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({"result": {"agent": {"pane_id":"pane-a", "agent_status":"working", "state_change_seq":1, "agent_session":{"kind":"id","value":session}}}})).unwrap()
}
fn registration() -> Registration {
    let machine: MachineName = "host-a".parse().unwrap();
    let session: SessionId = "session-a".parse().unwrap();
    Registration {
        name: AgentName::for_session(&machine, &session),
        machine,
        kind: "codex".into(),
        session_id: Some(session.clone()),
        cwd: None,
        codex_home: None,
        herdr_pane: Some("pane-a".parse().unwrap()),
        last_seen_ms: 1,
        place: Some(Place {
            workspace: "workspace-a".into(),
            tab: "code".into(),
            herdr_ids: Some(HerdrPlaceIds {
                workspace: "workspace-a".parse().unwrap(),
                tab: "tab-a".parse().unwrap(),
                pane: "pane-a".parse().unwrap(),
                session_id: session,
                verified_at_ms: 1,
            }),
        }),
    }
}

#[test]
#[trace("FR-041-AC-7")]
fn long_running_turn_with_queued_followup_is_distinct_from_transport_consumption() {
    let tail = "• Working (13h 0m 0s • esc to interrupt)\n›\n  76% left · ? for shortcuts\nQueued follow-up inputs\n[ix-relay] from host-b:workspace-a:plan: order\n⇧← edit last queued message";
    let fixture = Fixture {
        replies: RefCell::new(VecDeque::from([
            get("session-a"),
            tail.as_bytes().to_vec(),
            get("session-a"),
        ])),
        calls: RefCell::default(),
    };
    let reg = registration();
    assert_eq!(
        observe(&fixture, &reg, &reg.machine, Duration::from_secs(1)),
        RecipientInput::QueuedFollowup
    );
    assert_eq!(
        fixture.calls.borrow()[1],
        ["pane", "read", "pane-a", "--lines", "80"]
    );
    let fixture = Fixture {
        replies: RefCell::new(VecDeque::from([
            get("session-a"),
            "• Working (1s • esc to interrupt)\n›".as_bytes().to_vec(),
            get("session-a"),
        ])),
        calls: RefCell::default(),
    };
    assert_eq!(
        observe(&fixture, &reg, &reg.machine, Duration::from_secs(1)),
        RecipientInput::NoQueuedFollowup
    );
    // NoQueuedFollowup is only pane evidence, never a message's read receipt.
}

#[test]
#[trace("FR-041-AC-7")]
fn changed_session_and_fenced_historical_queue_cannot_prove_current_queued_input() {
    let tail = "```\nQueued follow-up inputs\norder\n⇧← edit last queued message\n```\n›";
    let reg = registration();
    for (after, expected) in [
        ("session-a", RecipientInput::Unknown),
        ("session-b", RecipientInput::Unknown),
    ] {
        let fixture = Fixture {
            replies: RefCell::new(VecDeque::from([
                get("session-a"),
                tail.as_bytes().to_vec(),
                get(after),
            ])),
            calls: RefCell::default(),
        };
        assert_eq!(
            observe(&fixture, &reg, &reg.machine, Duration::from_secs(1)),
            expected
        );
    }
}

#[test]
#[trace("FR-041-AC-7")]
fn truncated_header_or_unmatched_payload_fence_never_proves_a_clear_composer() {
    let reg = registration();
    for tail in [
        "old payload outside capture\n⇧← edit last queued message",
        "Queued follow-up inputs\n```rust\nmore than 80 lines\n⇧← edit last queued message",
    ] {
        let fixture = Fixture {
            replies: RefCell::new(VecDeque::from([
                get("session-a"),
                tail.as_bytes().to_vec(),
                get("session-a"),
            ])),
            calls: RefCell::default(),
        };
        assert_eq!(
            observe(&fixture, &reg, &reg.machine, Duration::from_secs(1)),
            RecipientInput::QueuedFollowup
        );
    }
}
