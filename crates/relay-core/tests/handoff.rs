//! Isolated Redis coverage for ticket-bound transport evidence.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

use std::{
    num::NonZeroUsize,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use ix_trace_rs::trace;
use redis::Commands;
use relay_core::{
    AgentName, Claim, DirectoryRead, DirectoryRecipient, Error, HerdrPlaceIds, LaneScope, Message,
    Place, Popper, Registration, Relay, ScopeRef, ScopeRefKind, Target,
    directory_observation::{SourceAssociation, SourceDomain},
    handoff_grant::{
        HandoffAssignment, HandoffChallenge, HandoffExecution, HandoffExpected,
        HandoffIntent as GrantIntent, HandoffOrigin, HandoffOutcome, HandoffRecipient,
    },
    native_start::{NativeStart, NativeStartReceipt},
    receipts::{
        DeliveryEvidence, HANDOFF_BROKER_SCHEMA, HandoffBrokerReply, HandoffIntent, ReceiptExport,
        ReceiptOutcome, ReceiptRequest,
    },
};
use relay_test_support::registration::{QualifiedRegistry, policies};

#[path = "fixtures/redis_fault.rs"]
mod redis_fault;

const TICKET: &str = "QA-42";
const OPERATION: &str = "8dcfc114332c4c539a9048c2fbc231b0";

fn broker_reply(id: &str, caller: &Registration) -> HandoffBrokerReply {
    HandoffBrokerReply {
        schema: HANDOFF_BROKER_SCHEMA,
        event_id: Some(id.into()),
        native_session_id: caller.session_id.clone(),
    }
}

struct Fixture {
    child: Option<Child>,
    _dir: Option<tempfile::TempDir>,
    _external: Option<relay_test_support::Bus>,
    relay: Relay,
    url: String,
    prefix: String,
    authority: QualifiedRegistry,
}

impl Fixture {
    fn start() -> Option<Self> {
        let authority = QualifiedRegistry::new("handoff-host".parse().unwrap());
        if std::env::var_os("IX_RELAY_TEST_URL").is_some() {
            let bus = relay_test_support::Bus::connect("handoff")?;
            let relay = authority.configure(bus.another_connection());
            return Some(Self {
                child: None,
                _dir: None,
                relay,
                url: bus.url.clone(),
                prefix: bus.prefix.clone(),
                _external: Some(bus),
                authority,
            });
        }
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("redis.sock");
        let child = Command::new("redis-server")
            .args([
                "--port",
                "0",
                "--save",
                "",
                "--appendonly",
                "no",
                "--unixsocket",
            ])
            .arg(&socket)
            .args(["--unixsocketperm", "700"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        let mut child = match child {
            Ok(child) => child,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                eprintln!("skipping handoff fixture: redis-server is not installed");
                return None;
            }
            Err(error) => panic!("could not start isolated Redis: {error}"),
        };
        let url = format!("redis+unix://{}", socket.display());
        let deadline = Instant::now() + Duration::from_secs(3);
        let relay = loop {
            if let Ok(connected) = Relay::connect(url.as_str(), Duration::from_millis(200)) {
                break connected;
            }
            if child.try_wait().unwrap().is_some() || Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("isolated Redis did not start");
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        Some(Self {
            child: Some(child),
            _dir: Some(dir),
            _external: None,
            relay: authority.configure(relay),
            url,
            prefix: relay_core::DEFAULT_PREFIX.into(),
            authority,
        })
    }
}

#[test]
#[trace("FR-067-AC-10", "FR-067-AC-12")]
fn handoff_waits_for_scope_and_survives_receiver_reconnect() {
    let Some(mut fixture) = Fixture::start() else {
        return;
    };
    let relay = &mut fixture.relay;
    let (sender, receiver, _) = register(relay, &fixture.authority);
    assign(relay, &sender, TICKET, 0);
    let sender_proof = proof(relay, &sender);
    let receiver_proof = proof(relay, &receiver);
    let original = relay
        .send_handoff(
            &message(&sender, &receiver),
            &sender_proof,
            &receiver_proof,
            TICKET,
            1,
            OPERATION,
        )
        .unwrap();
    let mut ordinary = message(&sender, &receiver);
    ordinary.text = "ordinary mail".into();
    relay.send_directory(&ordinary, &receiver_proof).unwrap();
    let request = || Claim::new(Popper::Watcher);
    let first = relay
        .pop_inbox_budget(
            &receiver.name,
            NonZeroUsize::new(2).unwrap(),
            4096,
            request(),
        )
        .unwrap();
    assert_eq!(first.messages.len(), 1);
    assert_eq!(first.messages[0].text, "ordinary mail");
    relay
        .ack_delivered(
            &receiver.name,
            first.batch.unwrap(),
            Popper::Watcher,
            DeliveryEvidence::SocketConfirmed,
        )
        .unwrap();
    let still_held = relay.pop_inbox(&receiver.name, NonZeroUsize::MIN).unwrap();
    assert!(still_held.messages.is_empty());
    assert_eq!(relay.inbox_len(&receiver.name).unwrap(), 1);
    assert!(
        read(relay)
            .events
            .iter()
            .any(|row| row.event.original_id == original
                && row.event.reason.as_deref() == Some("handoff_scope_pending"))
    );
    release(relay, &sender, 1);
    assign(relay, &receiver, TICKET, 0);
    let received = relay
        .pop_inbox_budget(&receiver.name, NonZeroUsize::MIN, 4096, request())
        .unwrap();
    assert_eq!(received.messages.len(), 1);
    let batch = received.batch.unwrap();
    let mut reconnected = Relay::connect(&fixture.url, Duration::from_secs(1))
        .unwrap()
        .with_prefix(&fixture.prefix)
        .with_machine_policies(policies());
    assert_eq!(
        reconnected
            .observe_delivery(
                &receiver.name,
                batch,
                Popper::Watcher,
                DeliveryEvidence::SocketConfirmed,
                relay_core::Now::Server
            )
            .unwrap(),
        1
    );
    assert!(
        reconnected
            .ack(&receiver.name, batch, Popper::Watcher)
            .unwrap()
    );
    let events = read(&mut reconnected);
    let delivery = events
        .events
        .iter()
        .find(|row| {
            row.event.original_id == original && row.event.outcome == ReceiptOutcome::Delivered
        })
        .unwrap();
    assert!(delivery.event.handoff.is_some());
    assert_eq!(
        reconnected
            .accept_handoff(&receiver_proof, &delivery.event.event_id, TICKET, 1)
            .unwrap()
            .outcome,
        ReceiptOutcome::Acted
    );
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(child) = self.child.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn registration(session: &str, number: u32) -> Registration {
    let machine = "handoff-host".parse().unwrap();
    let native_session = session.parse().unwrap();
    let pane: relay_core::PaneId = format!("w1:p{number}").parse().unwrap();
    let verified_at_ms = 1;
    Registration {
        name: AgentName::for_session(&machine, &native_session),
        machine,
        kind: "codex".into(),
        session_id: Some(native_session.clone()),
        cwd: None,
        codex_home: None,
        herdr_pane: Some(pane.clone()),
        place: Some(Place {
            workspace: "handoff".into(),
            tab: session.into(),
            herdr_ids: Some(HerdrPlaceIds {
                workspace: "w1".parse().unwrap(),
                tab: format!("w1:t{number}").parse().unwrap(),
                pane,
                session_id: native_session,
                verified_at_ms,
            }),
        }),
        last_seen_ms: verified_at_ms,
    }
}

#[test]
#[trace("FR-1576-AC-1", "FR-1576-AC-4", "FR-1575-AC-4")]
fn qualified_fixture_refuses_unissued_native_metadata_and_unacquired_directory_frames() {
    let Some(mut fixture) = Fixture::start() else {
        return;
    };
    let unissued = registration("unissued", 9);
    assert!(
        matches!(fixture.relay.register(&unissued), Err(Error::Machine(ref refusal))
        if refusal.code == relay_core::machine::RejectionCode::EvidenceUnknown)
    );
    assert!(
        fixture
            .relay
            .registration_for_queue(&unissued.name)
            .unwrap()
            .is_none()
    );
    let held = fixture
        .authority
        .admit(unissued.clone(), association("unissued", 9), None);
    let mut changed = unissued.clone();
    changed.codex_home = Some("/caller/invented/home".into());
    assert!(
        matches!(fixture.relay.register(&changed), Err(Error::Machine(ref refusal))
        if refusal.code == relay_core::machine::RejectionCode::EvidenceUnknown)
    );
    assert!(
        fixture
            .relay
            .registration_state(&held.subject)
            .unwrap()
            .is_none()
    );
    let attempt = fixture
        .relay
        .begin_directory_observation(&unissued.machine)
        .unwrap();
    assert!(
        matches!(fixture.relay.publish_directory(&attempt, &attempt.event, &[]), Err(Error::Machine(ref refusal))
        if refusal.code == relay_core::machine::RejectionCode::EvidenceUnknown)
    );
    assert!(
        fixture
            .relay
            .directory_state(&attempt.subject)
            .unwrap()
            .is_none()
    );
    assert_eq!(fixture.relay.inbox_len(&unissued.name).unwrap(), 0);
    assert!(read(&mut fixture.relay).events.is_empty());
}

fn association(session: &str, number: u32) -> SourceAssociation {
    SourceAssociation {
        domain: SourceDomain::Herdr,
        session: session.parse().unwrap(),
        address: format!("handoff-host:handoff:{session}").parse().unwrap(),
        pane: Some(relay_core::registration::PaneLocator {
            machine: "handoff-host".parse().unwrap(),
            workspace: "w1".parse().unwrap(),
            tab: format!("w1:t{number}").parse().unwrap(),
            pane: format!("w1:p{number}").parse().unwrap(),
        }),
    }
}

fn register(
    relay: &mut Relay,
    authority: &QualifiedRegistry,
) -> (Registration, Registration, Registration) {
    let sender = registration("sender", 1);
    let receiver = registration("receiver", 2);
    let other = registration("other", 3);
    let registrations = [sender.clone(), receiver.clone(), other.clone()];
    let sources = [
        association("sender", 1),
        association("receiver", 2),
        association("other", 3),
    ];
    for (reg, source) in registrations.iter().zip(sources) {
        let record = authority.admit(reg.clone(), source, None);
        authority.enroll(relay, &record);
    }
    authority.publish(relay, &registrations);
    (sender, receiver, other)
}

fn proof(relay: &mut Relay, registration: &Registration) -> DirectoryRecipient {
    let DirectoryRead::Unique(proof) = relay
        .directory_recipient(&registration.full_address().unwrap())
        .unwrap()
    else {
        panic!("expected unique current recipient");
    };
    *proof
}

fn scope(ticket: &str) -> LaneScope {
    LaneScope {
        refs: vec![ScopeRef {
            kind: ScopeRefKind::Ticket,
            id: ticket.into(),
            label: None,
        }],
        description: None,
        set_by: "test".into(),
        set_at_ms: 0,
    }
}

fn assign(relay: &mut Relay, registration: &Registration, ticket: &str, revision: u64) {
    relay
        .set_lane_scope(
            &registration.full_address().unwrap().to_string(),
            &scope(ticket),
            revision,
        )
        .unwrap();
}

fn release(relay: &mut Relay, registration: &Registration, revision: u64) {
    assert!(
        relay
            .clear_lane_scope(&registration.full_address().unwrap().to_string(), revision)
            .unwrap()
    );
}

fn message(sender: &Registration, receiver: &Registration) -> Message {
    Message {
        from: sender.full_address().unwrap().to_string().parse().unwrap(),
        to: Target::Agent(receiver.name.clone()),
        text: "handover facts".into(),
        sent_at_ms: 1,
        forwarded: false,
        assignment: None,
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "keeps this test grant fixture explicit"
)]
fn grant_challenge(
    origin: &Registration,
    recipient: &Registration,
    origin_proof: &DirectoryRecipient,
    recipient_proof: &DirectoryRecipient,
    origin_scope_revision: u64,
    recipient_scope_revision: u64,
    intent: GrantIntent,
    operation_id: &str,
    challenge_id: &str,
    now: i64,
) -> HandoffChallenge {
    let expires_at_ms = now + 30_000;
    let enrollment = |record: &Registration, proof: &DirectoryRecipient| {
        NativeStartReceipt::from_verified(
            relay_core::Harness::Codex,
            record.session_id.as_ref().unwrap(),
            NativeStart::SessionStart,
            record,
            record,
            proof,
            (1, now, expires_at_ms),
        )
        .unwrap()
        .registration_epoch
    };
    HandoffChallenge {
        schema: 4,
        operation_id: operation_id.into(),
        challenge: challenge_id.into(),
        expires_at_ms,
        expected: HandoffExpected {
            origin: HandoffOrigin {
                harness: relay_core::Harness::Codex,
                native_session_id: origin.session_id.as_ref().unwrap().to_string(),
                agent_id: None,
                execution: HandoffExecution::CodexTurn {
                    id: "turn-1".into(),
                },
                tool_use_id: "tool-1".into(),
                binding_id: format!("binding-{}", origin.session_id.as_ref().unwrap()),
                lane: origin.full_address().unwrap().to_string(),
                registration_epoch: enrollment(origin, origin_proof),
                scope_revision: origin_scope_revision,
            },
            assignment: HandoffAssignment {
                tenant: "tenant-1".into(),
                case: "case-1".into(),
                case_revision: 7,
                plan_revision: "plan-1".into(),
                assignment_generation: 1,
                controller_session: "controller-session".into(),
                controller_generation: 1,
                controller_binding_id: Some("case-lead-binding".into()),
                issue_id: "issue-1".into(),
                ticket: TICKET.into(),
                repository_id: "repository-1".into(),
                pr_id: "pr-1".into(),
                candidate: "0123456789abcdef0123456789abcdef01234567".into(),
            },
            recipient: HandoffRecipient {
                binding_id: format!("binding-{}", recipient.session_id.as_ref().unwrap()),
                lane: recipient.full_address().unwrap().to_string(),
                native_session_id: recipient.session_id.as_ref().unwrap().to_string(),
                agent_id: None,
                registration_epoch: enrollment(recipient, recipient_proof),
                assignment_generation: 1,
                scope_revision: recipient_scope_revision,
            },
            intent,
        },
    }
}

fn protected_send_fixture(
    relay: &mut Relay,
    authority: &QualifiedRegistry,
) -> (Registration, Registration, HandoffChallenge) {
    let (sender, recipient, _) = register(relay, authority);
    assign(relay, &sender, TICKET, 0);
    let challenge = grant_challenge(
        &sender,
        &recipient,
        &proof(relay, &sender),
        &proof(relay, &recipient),
        1,
        0,
        GrantIntent::Send {
            ticket: TICKET.into(),
            recipient_lane: recipient.full_address().unwrap().to_string(),
            text: "handover facts".into(),
        },
        OPERATION,
        "0123456789abcdef0123456789abcdef",
        relay.relay_now_ms().unwrap(),
    );
    (sender, recipient, challenge)
}

#[test]
#[trace("FR-067-AC-11", "FR-067-AC-13")]
fn protected_handoff_recovers_the_original_grant_after_lost_exec_or_cleanup_reply() {
    for command in ["EXEC", "UNWATCH"] {
        let Some(mut fixture) = Fixture::start() else {
            return;
        };
        let relay = &mut fixture.relay;
        let (_, recipient, challenge) = protected_send_fixture(relay, &fixture.authority);
        let request = challenge
            .request(
                challenge.expected.intent.clone(),
                relay.relay_now_ms().unwrap(),
            )
            .unwrap();
        let (mut proxy, worker) =
            redis_fault::intercept(&fixture.url, &fixture.prefix, command, || true);
        proxy = proxy.with_machine_policies(policies());
        let error = proxy
            .commit_granted_handoff(&challenge, &request)
            .unwrap_err();
        assert!(
            matches!(error, Error::HandoffOutcomeUnknown { ref operation_id, .. } if operation_id == OPERATION),
            "{command}: {error:?}"
        );
        drop(proxy);
        worker.join().unwrap();

        let reply = relay.recover_granted_handoff(&challenge).unwrap();
        assert_eq!(reply.outcome, HandoffOutcome::Queued);
        let receipt = relay.read_granted_handoff(&challenge, &reply).unwrap();
        assert_eq!(receipt.event_id, reply.event_id);
        let rows = read(relay);
        let mut queued = rows
            .events
            .iter()
            .filter(|row| row.event.outcome == ReceiptOutcome::Queued);
        assert_eq!(queued.next().map(|row| &row.event), Some(&receipt));
        assert!(queued.next().is_none());
        assert_eq!(relay.inbox_len(&recipient.name).unwrap(), 1);
    }
}

#[test]
#[trace("FR-067-AC-11", "FR-067-AC-13")]
fn protected_handoff_watch_refuses_an_expired_reservation_or_competing_scope_at_exec() {
    for expires in [false, true] {
        let Some(mut fixture) = Fixture::start() else {
            return;
        };
        let relay = &mut fixture.relay;
        let (sender, recipient, mut challenge) = protected_send_fixture(relay, &fixture.authority);
        let now = relay.relay_now_ms().unwrap();
        if expires {
            challenge.expires_at_ms = now + 1_500;
        }
        let request = challenge
            .request(challenge.expected.intent.clone(), now)
            .unwrap();
        let mut alternate = Relay::connect(&fixture.url, Duration::from_secs(1))
            .unwrap()
            .with_prefix(&fixture.prefix)
            .with_machine_policies(policies());
        let client = redis::Client::open(fixture.url.as_str()).unwrap();
        let mut redis = client.get_connection().unwrap();
        let key = format!("{}handoff-operation:{OPERATION}", fixture.prefix);
        let watch_key = key.clone();
        let expires_at_ms = challenge.expires_at_ms;
        let expected_marker = format!("pending:{}", challenge.challenge);
        let (mut proxy, worker) =
            redis_fault::intercept(&fixture.url, &fixture.prefix, "EXEC", move || {
                let reservation: String = redis.get(&watch_key).unwrap();
                assert_eq!(reservation, expected_marker);
                if expires {
                    let remaining = expires_at_ms
                        .saturating_add(1)
                        .saturating_sub(alternate.relay_now_ms().unwrap());
                    if let Ok(remaining) = u64::try_from(remaining) {
                        std::thread::sleep(Duration::from_millis(remaining));
                    }
                    let marker: Option<String> = redis.get(&watch_key).unwrap();
                    assert!(marker.is_none(), "reservation must expire before EXEC");
                } else {
                    assign(&mut alternate, &sender, TICKET, 1);
                }
                false
            });
        proxy = proxy.with_machine_policies(policies());
        assert!(matches!(
            proxy.commit_granted_handoff(&challenge, &request),
            Err(Error::HandoffRejected(_))
        ));
        drop(proxy);
        worker.join().unwrap();

        let marker: Option<String> = client.get_connection().unwrap().get(key).unwrap();
        if expires {
            assert!(marker.is_none());
        } else {
            assert_eq!(marker, Some(format!("pending:{}", challenge.challenge)));
        }
        assert!(relay.recover_granted_handoff(&challenge).is_err());
        assert_eq!(relay.inbox_len(&recipient.name).unwrap(), 0);
        assert!(read(relay).events.is_empty());
    }
}

fn read(relay: &mut Relay) -> ReceiptExport {
    let now = relay.relay_now_ms().unwrap();
    relay
        .receipt_export(&ReceiptRequest {
            since_ms: now - 5_000,
            until_ms: now,
            now_ms: now,
            page_size: 200,
            after: None,
        })
        .unwrap()
}

fn delivered_handoff(
    relay: &mut Relay,
    authority: &QualifiedRegistry,
) -> (Registration, DirectoryRecipient, String) {
    let (sender, receiver, _) = register(relay, authority);
    assign(relay, &sender, TICKET, 0);
    let sender_proof = proof(relay, &sender);
    let receiver_proof = proof(relay, &receiver);
    let original = relay
        .send_handoff(
            &message(&sender, &receiver),
            &sender_proof,
            &receiver_proof,
            TICKET,
            1,
            OPERATION,
        )
        .unwrap();
    release(relay, &sender, 1);
    assign(relay, &receiver, TICKET, 0);
    let claimed = relay
        .pop_inbox_budget(
            &receiver.name,
            NonZeroUsize::MIN,
            4096,
            Claim::new(Popper::Hook),
        )
        .unwrap()
        .batch
        .unwrap();
    assert!(
        relay
            .ack_delivered(
                &receiver.name,
                claimed,
                Popper::Hook,
                DeliveryEvidence::HookStdout
            )
            .unwrap()
    );
    let delivery = read(relay)
        .events
        .into_iter()
        .find(|row| {
            row.event.original_id == original && row.event.outcome == ReceiptOutcome::Delivered
        })
        .unwrap()
        .event;
    (receiver, receiver_proof, delivery.event_id)
}

#[test]
#[trace("FR-067-AC-11", "FR-067-AC-13")]
fn handoff_watch_rejects_a_scope_change_between_read_and_exec() {
    let Some(mut fixture) = Fixture::start() else {
        return;
    };
    let (receiver, proof, delivery) = delivered_handoff(&mut fixture.relay, &fixture.authority);
    let mut writer = Relay::connect(&fixture.url, Duration::from_secs(1))
        .unwrap()
        .with_prefix(&fixture.prefix)
        .with_machine_policies(policies());
    let (mut proxy, worker) =
        redis_fault::intercept(&fixture.url, &fixture.prefix, "EXEC", move || {
            assign(&mut writer, &receiver, TICKET, 1);
            false
        });
    proxy = proxy.with_machine_policies(policies());
    assert!(proxy.accept_handoff(&proof, &delivery, TICKET, 1).is_err());
    drop(proxy);
    worker.join().unwrap();
    assert!(
        read(&mut fixture.relay)
            .events
            .iter()
            .all(|row| row.event.outcome != ReceiptOutcome::Acted)
    );
}

#[test]
#[trace("FR-067-AC-11", "FR-067-AC-13")]
fn handoff_commit_with_lost_exec_reply_reads_back_one_acted_event() {
    let Some(mut fixture) = Fixture::start() else {
        return;
    };
    let (receiver, proof, delivery) = delivered_handoff(&mut fixture.relay, &fixture.authority);
    let (mut proxy, worker) =
        redis_fault::intercept(&fixture.url, &fixture.prefix, "EXEC", || true);
    proxy = proxy.with_machine_policies(policies());
    let lost = proxy
        .accept_handoff(&proof, &delivery, TICKET, 1)
        .unwrap_err();
    assert!(lost.is_connection(), "{lost:?}");
    drop(proxy);
    worker.join().unwrap();
    let committed = fixture
        .relay
        .accept_handoff(&proof, &delivery, TICKET, 1)
        .unwrap();
    let exact = relay_core::receipts::HandoffIntent::Acted {
        ticket: TICKET.into(),
        delivery_id: delivery.clone(),
    };
    assert_eq!(
        fixture
            .relay
            .handoff_readback(&exact, &broker_reply(&committed.event_id, &receiver))
            .unwrap(),
        committed
    );
    assert_eq!(
        read(&mut fixture.relay)
            .events
            .iter()
            .filter(|row| row.event.outcome == ReceiptOutcome::Acted)
            .count(),
        1
    );
    let mut writer = Relay::connect(&fixture.url, Duration::from_secs(1))
        .unwrap()
        .with_prefix(&fixture.prefix)
        .with_machine_policies(policies());
    let (mut readback, worker) =
        redis_fault::intercept(&fixture.url, &fixture.prefix, "EXEC", move || {
            assign(&mut writer, &receiver, TICKET, 1);
            false
        });
    readback = readback.with_machine_policies(policies());
    assert!(
        readback
            .accept_handoff(&proof, &delivery, TICKET, 1)
            .is_err()
    );
    drop(readback);
    worker.join().unwrap();
}

#[test]
#[trace("FR-067-AC-13")]
fn protected_ticket_grant_commits_once_and_reads_back_exact_send() {
    let Some(mut fixture) = Fixture::start() else {
        return;
    };
    let relay = &mut fixture.relay;
    let (sender, receiver, _) = register(relay, &fixture.authority);
    assign(relay, &sender, TICKET, 0);
    let sender_proof = proof(relay, &sender);
    let receiver_proof = proof(relay, &receiver);
    let sender_lane = sender.full_address().unwrap().to_string();
    let recipient_lane = receiver.full_address().unwrap().to_string();
    let (_, sender_scope_revision) = relay.lane_scope_versioned(&sender_lane).unwrap();
    let (_, recipient_scope_revision) = relay.lane_scope_versioned(&recipient_lane).unwrap();
    let now = relay.relay_now_ms().unwrap();
    let expires_at_ms = now + 30_000;
    let enrollment = |record: &Registration, proof: &DirectoryRecipient| {
        NativeStartReceipt::from_verified(
            relay_core::Harness::Codex,
            record.session_id.as_ref().unwrap(),
            NativeStart::SessionStart,
            record,
            record,
            proof,
            (1, now, expires_at_ms),
        )
        .unwrap()
        .registration_epoch
    };
    let sender_epoch = enrollment(&sender, &sender_proof);
    let receiver_epoch = enrollment(&receiver, &receiver_proof);
    let challenge = HandoffChallenge {
        schema: 4,
        operation_id: OPERATION.into(),
        challenge: "0123456789abcdef0123456789abcdef".into(),
        expires_at_ms,
        expected: HandoffExpected {
            origin: HandoffOrigin {
                harness: relay_core::Harness::Codex,
                native_session_id: sender.session_id.as_ref().unwrap().to_string(),
                agent_id: None,
                execution: HandoffExecution::CodexTurn {
                    id: "turn-1".into(),
                },
                tool_use_id: "tool-1".into(),
                binding_id: "sender-binding".into(),
                lane: sender_lane,
                registration_epoch: sender_epoch,
                scope_revision: sender_scope_revision,
            },
            assignment: HandoffAssignment {
                tenant: "tenant-1".into(),
                case: "case-1".into(),
                case_revision: 7,
                plan_revision: "plan-1".into(),
                assignment_generation: 1,
                controller_session: "controller-session".into(),
                controller_generation: 1,
                controller_binding_id: None,
                issue_id: "issue-1".into(),
                ticket: TICKET.into(),
                repository_id: "repository-1".into(),
                pr_id: "pr-1".into(),
                candidate: "0123456789abcdef0123456789abcdef01234567".into(),
            },
            recipient: HandoffRecipient {
                binding_id: "receiver-binding".into(),
                lane: recipient_lane.clone(),
                native_session_id: receiver.session_id.as_ref().unwrap().to_string(),
                agent_id: None,
                registration_epoch: receiver_epoch,
                assignment_generation: 1,
                scope_revision: recipient_scope_revision,
            },
            intent: GrantIntent::Send {
                ticket: TICKET.into(),
                recipient_lane,
                text: "handover facts".into(),
            },
        },
    };
    let request = challenge
        .request(challenge.expected.intent.clone(), now)
        .unwrap();
    let reply = relay.commit_granted_handoff(&challenge, &request).unwrap();
    assert_eq!(reply.outcome, HandoffOutcome::Queued);
    let receipt = relay.read_granted_handoff(&challenge, &reply).unwrap();
    assert_eq!(receipt.outcome, ReceiptOutcome::Queued);
    assert_eq!(
        receipt.handoff.unwrap().send_operation_id.as_deref(),
        Some(format!("v4-{OPERATION}").as_str())
    );
    assert_eq!(relay.recover_granted_handoff(&challenge).unwrap(), reply);
    assert!(relay.commit_granted_handoff(&challenge, &request).is_err());
}

#[test]
#[trace("FR-067-AC-10", "FR-067-AC-13", "FR-067-AC-14")]
fn protected_acted_grant_is_bound_to_the_retained_delivery_attempt() {
    let Some(mut fixture) = Fixture::start() else {
        return;
    };
    let relay = &mut fixture.relay;
    let (sender, receiver, _) = register(relay, &fixture.authority);
    assign(relay, &sender, TICKET, 0);
    let sender_proof = proof(relay, &sender);
    let receiver_proof = proof(relay, &receiver);
    let sender_lane = sender.full_address().unwrap().to_string();
    let recipient_lane = receiver.full_address().unwrap().to_string();
    let (_, sender_revision) = relay.lane_scope_versioned(&sender_lane).unwrap();
    let (_, recipient_revision) = relay.lane_scope_versioned(&recipient_lane).unwrap();
    let now = relay.relay_now_ms().unwrap();
    let send = grant_challenge(
        &sender,
        &receiver,
        &sender_proof,
        &receiver_proof,
        sender_revision,
        recipient_revision,
        GrantIntent::Send {
            ticket: TICKET.into(),
            recipient_lane,
            text: "handover facts".into(),
        },
        OPERATION,
        "0123456789abcdef0123456789abcdef",
        now,
    );
    let send_request = send.request(send.expected.intent.clone(), now).unwrap();
    let sent = relay.commit_granted_handoff(&send, &send_request).unwrap();
    let original = sent
        .event_id
        .strip_suffix("/enqueue/queued")
        .unwrap()
        .to_owned();

    release(relay, &sender, sender_revision);
    assign(relay, &receiver, TICKET, 0);
    let receiver_proof = proof(relay, &receiver);
    let claimed = relay
        .pop_inbox_budget(
            &receiver.name,
            NonZeroUsize::MIN,
            4096,
            Claim::new(Popper::Hook),
        )
        .unwrap()
        .batch
        .unwrap();
    assert!(
        relay
            .ack_delivered(
                &receiver.name,
                claimed,
                Popper::Hook,
                DeliveryEvidence::HookStdout,
            )
            .unwrap()
    );
    let delivery = read(relay)
        .events
        .into_iter()
        .find(|row| {
            row.event.original_id == original && row.event.outcome == ReceiptOutcome::Delivered
        })
        .unwrap()
        .event;
    let (_, receiver_revision) = relay
        .lane_scope_versioned(&receiver.full_address().unwrap().to_string())
        .unwrap();
    let acted = grant_challenge(
        &receiver,
        &receiver,
        &receiver_proof,
        &receiver_proof,
        receiver_revision,
        receiver_revision,
        GrantIntent::Acted {
            ticket: TICKET.into(),
            delivery_id: delivery.event_id,
        },
        "abcdef0123456789abcdef0123456789",
        "abcdef0123456789abcdef0123456789",
        now,
    );
    for revision in 0..7 {
        let mut changed = acted.clone();
        changed.operation_id = format!("{revision:032x}");
        let assignment = &mut changed.expected.assignment;
        match revision {
            0 => assignment.case_revision += 1,
            1 => assignment.plan_revision.push_str("-new"),
            2 => {
                assignment.assignment_generation += 1;
                changed.expected.recipient.assignment_generation = assignment.assignment_generation;
            }
            3 => assignment.controller_generation += 1,
            4 => assignment.controller_session.push_str("-new"),
            5 => assignment.controller_binding_id = Some("replacement-lead-binding".into()),
            _ => assignment.controller_binding_id = None,
        }
        let request = changed
            .request(changed.expected.intent.clone(), now)
            .unwrap();
        assert!(matches!(
            relay.commit_granted_handoff(&changed, &request),
            Err(Error::HandoffRejected(
                "grant does not match the retained delivery"
            ))
        ));
    }
    assert!(
        read(relay)
            .events
            .iter()
            .all(|row| row.event.outcome != ReceiptOutcome::Acted)
    );
    let acted_request = acted.request(acted.expected.intent.clone(), now).unwrap();
    let accepted = relay
        .commit_granted_handoff(&acted, &acted_request)
        .unwrap();
    assert_eq!(accepted.outcome, HandoffOutcome::Acted);
    let receipt = relay.read_granted_handoff(&acted, &accepted).unwrap();
    assert_eq!(receipt.outcome, ReceiptOutcome::Acted);
    assert_eq!(relay.recover_granted_handoff(&acted).unwrap(), accepted);
    assert!(
        relay
            .commit_granted_handoff(&acted, &acted_request)
            .is_err()
    );
}

#[test]
#[trace("FR-067-AC-13")]
fn protected_send_grant_fences_a_durably_relinked_recipient()
-> Result<(), Box<dyn std::error::Error>> {
    let Some(mut fixture) = Fixture::start() else {
        return Ok(());
    };
    let relay = &mut fixture.relay;
    let (sender, receiver, _) = register(relay, &fixture.authority);
    assign(relay, &sender, TICKET, 0);
    let sender_proof = proof(relay, &sender);
    let receiver_proof = proof(relay, &receiver);
    let sender_lane = sender.full_address().unwrap().to_string();
    let recipient_lane = receiver.full_address().unwrap().to_string();
    let (_, sender_revision) = relay.lane_scope_versioned(&sender_lane).unwrap();
    let (_, recipient_revision) = relay.lane_scope_versioned(&recipient_lane).unwrap();
    let now = relay.relay_now_ms().unwrap();
    let challenge = grant_challenge(
        &sender,
        &receiver,
        &sender_proof,
        &receiver_proof,
        sender_revision,
        recipient_revision,
        GrantIntent::Send {
            ticket: TICKET.into(),
            recipient_lane,
            text: "handover facts".into(),
        },
        OPERATION,
        "0123456789abcdef0123456789abcdef",
        now,
    );
    let request = challenge
        .request(challenge.expected.intent.clone(), now)
        .unwrap();
    relay.commit_granted_handoff(&challenge, &request).unwrap();
    release(relay, &sender, sender_revision);
    assign(relay, &receiver, TICKET, 0);

    let mut relinked = receiver.clone();
    let tab: relay_core::TabId = "w1:t4".parse()?;
    let mut observed = association("receiver", 2);
    observed.pane.as_mut().unwrap().tab = tab.clone();
    relinked
        .place
        .as_mut()
        .and_then(|place| place.herdr_ids.as_mut())
        .ok_or("receiver has no verified Herdr placement")?
        .tab = tab;
    fixture.authority.relocate(relay, relinked, observed);

    let deferred = relay
        .pop_inbox_budget(
            &receiver.name,
            NonZeroUsize::MIN,
            4096,
            Claim::new(Popper::Hook),
        )
        .unwrap();
    assert!(deferred.messages.is_empty());
    assert!(deferred.batch.is_none());
    assert_eq!(relay.inbox_len(&receiver.name).unwrap(), 1);
    assert!(!read(relay).events.iter().any(|row| {
        row.event.outcome == ReceiptOutcome::Delivered && row.event.target == receiver.name.as_str()
    }));
    Ok(())
}

#[test]
#[trace("FR-067-AC-9", "FR-067-AC-10", "FR-067-AC-11", "FR-067-AC-13")]
fn handoff_can_act_only_on_the_scoped_delivered_attempt() {
    let Some(mut fixture) = Fixture::start() else {
        return;
    };
    let relay = &mut fixture.relay;
    let (sender, receiver, other) = register(relay, &fixture.authority);
    assign(relay, &sender, TICKET, 0);
    let sender_proof = proof(relay, &sender);
    let receiver_proof = proof(relay, &receiver);
    let other_proof = proof(relay, &other);
    assert!(
        relay
            .send_handoff(
                &message(&sender, &receiver),
                &sender_proof,
                &receiver_proof,
                TICKET,
                2,
                OPERATION,
            )
            .is_err()
    );
    assert!(
        relay
            .send_handoff(
                &message(&other, &receiver),
                &sender_proof,
                &receiver_proof,
                TICKET,
                1,
                OPERATION,
            )
            .is_err()
    );
    assert!(
        relay
            .send_handoff(
                &message(&sender, &receiver),
                &sender_proof,
                &receiver_proof,
                "QA-43",
                1,
                OPERATION,
            )
            .is_err()
    );
    let original = relay
        .send_handoff(
            &message(&sender, &receiver),
            &sender_proof,
            &receiver_proof,
            TICKET,
            1,
            OPERATION,
        )
        .unwrap();
    let exact = HandoffIntent::Send {
        operation_id: OPERATION.into(),
        ticket: TICKET.into(),
        recipient: receiver.full_address().unwrap().to_string(),
        text: "handover facts".into(),
    };
    let queued_event = format!("{original}/enqueue/queued");
    let reply = broker_reply(&queued_event, &sender);
    assert_eq!(
        relay.handoff_readback(&exact, &reply).unwrap().outcome,
        ReceiptOutcome::Queued
    );
    let altered = HandoffIntent::Send {
        operation_id: OPERATION.into(),
        ticket: TICKET.into(),
        recipient: receiver.full_address().unwrap().to_string(),
        text: "different payload".into(),
    };
    assert!(relay.handoff_readback(&altered, &reply).is_err());
    assert!(
        relay
            .handoff_readback(&exact, &broker_reply("fabricated-receipt", &sender))
            .is_err()
    );
    assert_eq!(relay.inbox_len(&receiver.name).unwrap(), 1);
    assert!(
        relay
            .accept_handoff(
                &receiver_proof,
                &format!("{original}/enqueue/queued"),
                TICKET,
                1
            )
            .is_err()
    );
    release(relay, &sender, 1);
    assign(relay, &receiver, TICKET, 0);
    let claimed = relay
        .pop_inbox_budget(
            &receiver.name,
            NonZeroUsize::MIN,
            4096,
            Claim::new(Popper::Hook),
        )
        .unwrap();
    let batch = claimed.batch.unwrap();
    assert_eq!(claimed.messages.len(), 1);
    assert!(
        relay
            .ack_delivered(
                &receiver.name,
                batch,
                Popper::Hook,
                DeliveryEvidence::HookStdout
            )
            .unwrap()
    );
    let rows = read(relay);
    let delivered = rows
        .events
        .iter()
        .find(|row| row.event.outcome == ReceiptOutcome::Delivered)
        .unwrap();
    let delivered = &delivered.event;
    assert_eq!(delivered.original_id, original);
    assert!(
        relay
            .accept_handoff(&receiver_proof, &delivered.event_id, "QA-43", 1)
            .is_err()
    );
    assert!(
        relay
            .accept_handoff(&receiver_proof, &delivered.event_id, TICKET, 2)
            .is_err()
    );
    assert!(
        relay
            .accept_handoff(&other_proof, &delivered.event_id, TICKET, 1)
            .is_err()
    );
    let acted = relay
        .accept_handoff(&receiver_proof, &delivered.event_id, TICKET, 1)
        .unwrap();
    let binding = acted.handoff.as_ref().unwrap();
    let exact_act = HandoffIntent::Acted {
        ticket: TICKET.into(),
        delivery_id: delivered.event_id.clone(),
    };
    assert_eq!(
        relay
            .handoff_readback(&exact_act, &broker_reply(&acted.event_id, &receiver))
            .unwrap(),
        acted
    );
    assert!(relay.handoff_readback(&exact_act, &reply).is_err());
    assert_eq!(acted.outcome, ReceiptOutcome::Acted);
    assert_eq!(
        binding.delivery_id.as_deref(),
        Some(delivered.event_id.as_str())
    );
    assert_eq!(binding.recipient_scope_revision, Some(1));
    assert!(acted.observed_at_ms >= binding.delivered_at_ms.unwrap());
    assert_eq!(
        relay
            .accept_handoff(&receiver_proof, &delivered.event_id, TICKET, 1)
            .unwrap(),
        acted
    );
    assign(relay, &receiver, TICKET, 1);
    assert!(
        relay
            .accept_handoff(&receiver_proof, &delivered.event_id, TICKET, 2)
            .is_err()
    );
}

#[test]
#[trace("FR-067-AC-10", "FR-067-AC-11")]
fn handoff_refuses_scope_change_during_transport_and_unscoped_mail() {
    let Some(mut fixture) = Fixture::start() else {
        return;
    };
    let relay = &mut fixture.relay;
    let (sender, receiver, _) = register(relay, &fixture.authority);
    assign(relay, &sender, TICKET, 0);
    let sender_proof = proof(relay, &sender);
    let receiver_proof = proof(relay, &receiver);
    relay
        .send_handoff(
            &message(&sender, &receiver),
            &sender_proof,
            &receiver_proof,
            TICKET,
            1,
            OPERATION,
        )
        .unwrap();
    release(relay, &sender, 1);
    assign(relay, &receiver, TICKET, 0);
    let claimed = relay
        .pop_inbox_budget(
            &receiver.name,
            NonZeroUsize::MIN,
            4096,
            Claim::new(Popper::Watcher),
        )
        .unwrap();
    let batch = claimed.batch.unwrap();
    assign(relay, &receiver, TICKET, 1);
    assert!(
        relay
            .observe_delivery(
                &receiver.name,
                batch,
                Popper::Watcher,
                DeliveryEvidence::SocketConfirmed,
                relay_core::Now::Server
            )
            .is_err()
    );
    assert!(
        read(relay)
            .events
            .iter()
            .all(|row| row.event.outcome != ReceiptOutcome::Delivered)
    );
    relay
        .send_directory(&message(&sender, &receiver), &receiver_proof)
        .unwrap();
    let ordinary = relay
        .pop_inbox_budget(
            &receiver.name,
            NonZeroUsize::MIN,
            4096,
            Claim::new(Popper::Watcher),
        )
        .unwrap()
        .batch
        .unwrap();
    assert!(
        relay
            .ack_delivered(
                &receiver.name,
                ordinary,
                Popper::Watcher,
                DeliveryEvidence::SocketConfirmed
            )
            .unwrap()
    );
    let ordinary_receipt = read(relay)
        .events
        .into_iter()
        .find(|row| row.event.outcome == ReceiptOutcome::Delivered)
        .unwrap()
        .event;
    assert!(ordinary_receipt.handoff.is_none());
    assert!(
        relay
            .accept_handoff(&receiver_proof, &ordinary_receipt.event_id, TICKET, 1)
            .is_err()
    );
}

#[test]
#[trace("FR-067-AC-9", "FR-067-AC-13")]
fn handoff_readback_distinguishes_identical_sends_and_native_callers() {
    let Some(mut fixture) = Fixture::start() else {
        return;
    };
    let relay = &mut fixture.relay;
    let (sender, receiver, other) = register(relay, &fixture.authority);
    assign(relay, &sender, TICKET, 0);
    let sender_proof = proof(relay, &sender);
    let recipient = proof(relay, &receiver);
    let text = message(&sender, &receiver);
    let current = "d6b6b23d21b44773ac9876565a016bef";
    let earlier_id = relay
        .send_handoff(&text, &sender_proof, &recipient, TICKET, 1, OPERATION)
        .unwrap();
    let intent = HandoffIntent::Send {
        operation_id: current.into(),
        ticket: TICKET.into(),
        recipient: receiver.full_address().unwrap().to_string(),
        text: text.text.clone(),
    };
    let earlier_reply = broker_reply(&format!("{earlier_id}/enqueue/queued"), &sender);
    assert!(relay.handoff_readback(&intent, &earlier_reply).is_err());
    let current_id = relay
        .send_handoff(&text, &sender_proof, &recipient, TICKET, 1, current)
        .unwrap();
    let queued = format!("{current_id}/enqueue/queued");
    assert!(relay.handoff_readback(&intent, &earlier_reply).is_err());
    assert!(
        relay
            .handoff_readback(&intent, &broker_reply(&queued, &other))
            .is_err()
    );
    assert_eq!(
        relay
            .handoff_readback(&intent, &broker_reply(&queued, &sender))
            .unwrap()
            .original_id,
        current_id
    );
}

#[test]
#[trace("FR-067-AC-8", "FR-067-AC-10", "FR-067-AC-12")]
fn handoff_mixed_batch_acknowledges_ordinary_delivery_after_ticket_scope_changes() {
    let Some(mut fixture) = Fixture::start() else {
        return;
    };
    let relay = &mut fixture.relay;
    let (sender, receiver, _) = register(relay, &fixture.authority);
    assign(relay, &sender, TICKET, 0);
    let sender_proof = proof(relay, &sender);
    let receiver_proof = proof(relay, &receiver);
    let mut ordinary = message(&sender, &receiver);
    ordinary.text = "ordinary first".into();
    relay.send_directory(&ordinary, &receiver_proof).unwrap();
    let ticketed_id = relay
        .send_handoff(
            &message(&sender, &receiver),
            &sender_proof,
            &receiver_proof,
            TICKET,
            1,
            OPERATION,
        )
        .unwrap();
    ordinary.text = "ordinary last".into();
    relay.send_directory(&ordinary, &receiver_proof).unwrap();
    release(relay, &sender, 1);
    assign(relay, &receiver, TICKET, 0);
    let claimed = relay
        .pop_inbox_budget(
            &receiver.name,
            NonZeroUsize::new(3).unwrap(),
            4096,
            Claim::new(Popper::Watcher),
        )
        .unwrap();
    assert_eq!(claimed.messages.len(), 3);
    let batch = claimed.batch.unwrap();
    assign(relay, &receiver, TICKET, 1);
    let mut reconnected = Relay::connect(&fixture.url, Duration::from_secs(1))
        .unwrap()
        .with_prefix(&fixture.prefix)
        .with_machine_policies(policies());
    assert!(
        reconnected
            .ack_delivered(
                &receiver.name,
                batch,
                Popper::Watcher,
                DeliveryEvidence::SocketConfirmed
            )
            .is_err()
    );
    assert!(
        reconnected
            .ack(&receiver.name, batch, Popper::Watcher)
            .is_err()
    );
    let events = read(&mut reconnected).events;
    for outcome in [ReceiptOutcome::Delivered, ReceiptOutcome::Acknowledged] {
        let matching: Vec<_> = events
            .iter()
            .filter(|row| row.event.outcome == outcome)
            .collect();
        assert_eq!(matching.len(), 2);
        assert!(
            matching
                .iter()
                .all(|row| row.event.original_id != ticketed_id)
        );
    }
    assert_eq!(
        reconnected
            .requeue_batch(&receiver.name, batch, Popper::Watcher)
            .unwrap(),
        1
    );
    assert_eq!(reconnected.inbox_len(&receiver.name).unwrap(), 1);
}

#[test]
#[trace("FR-033-AC-5", "FR-033-AC-6", "FR-033-AC-7")]
fn handoff_native_receipt_requires_exact_live_and_durable_session() {
    use relay_core::{
        Harness,
        native_start::{NativeStart, NativeStartReceipt},
    };

    let Some(mut fixture) = Fixture::start() else {
        return;
    };
    let relay = &mut fixture.relay;
    let (sender, receiver, other) = register(relay, &fixture.authority);
    let leased = proof(relay, &sender);
    let (registered, observed, expires) = relay.directory_proof_times(&leased).unwrap().unwrap();
    let session = sender.session_id.as_ref().unwrap();
    let make = |live: &Registration, durable: &Registration| {
        NativeStartReceipt::from_verified(
            Harness::Codex,
            session,
            NativeStart::SessionStart,
            durable,
            live,
            &leased,
            (8, observed, expires),
        )
    };
    assert!(make(&receiver, &registered).is_none());
    assert!(make(&sender, &receiver).is_none());
    let current = make(&sender, &registered).unwrap();
    assert_eq!(current.session_id, *session);
    assert_eq!(current.pane, sender.herdr_pane.clone().unwrap());
    fixture
        .authority
        .publish(relay, &[sender.clone(), receiver, other]);
    assert!(relay.directory_proof_times(&leased).unwrap().is_none());
    let refreshed = proof(relay, &sender);
    let (registered, observed, expires) = relay.directory_proof_times(&refreshed).unwrap().unwrap();
    let later = NativeStartReceipt::from_verified(
        Harness::Codex,
        session,
        NativeStart::LivePlacement { agent_id: None },
        &registered,
        &sender,
        &refreshed,
        (9, observed, expires),
    )
    .unwrap();
    assert_ne!(later.directory_revision, current.directory_revision);
    assert_eq!(later.registration_epoch, current.registration_epoch);
}

#[test]
#[trace("FR-067-AC-9", "FR-067-AC-11")]
fn handoff_refuses_replaced_directory_without_queuing() {
    let Some(mut fixture) = Fixture::start() else {
        return;
    };
    let relay = &mut fixture.relay;
    let (sender, receiver, other) = register(relay, &fixture.authority);
    assign(relay, &sender, TICKET, 0);
    let sender_proof = proof(relay, &sender);
    let receiver_proof = proof(relay, &receiver);
    fixture
        .authority
        .publish(relay, &[sender.clone(), receiver.clone(), other]);
    assert!(
        relay
            .send_handoff(
                &message(&sender, &receiver),
                &sender_proof,
                &receiver_proof,
                TICKET,
                1,
                OPERATION,
            )
            .is_err()
    );
    assert_eq!(relay.inbox_len(&receiver.name).unwrap(), 0);
    assert!(read(relay).events.is_empty());
}
