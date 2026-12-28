//! The optional local control channel for managed native hook evidence.

use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    net::Shutdown,
    os::unix::{
        fs::{FileTypeExt, MetadataExt},
        net::UnixStream,
    },
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};

use ix_trace_rs::implements;
use relay_core::{
    Error, Harness, Relay, SessionId,
    handoff_grant::{
        HandoffBrokerResponse, HandoffChallenge, HandoffIntent as GrantIntent, MAX_HANDOFF_FRAME,
    },
    native_start::{NativeChallenge, NativeStart, NativeStartReceipt},
    receipts::{
        HANDOFF_BROKER_SCHEMA, HandoffBrokerReply, HandoffBrokerRequest, HandoffIntent,
        ReceiptEvent,
    },
};
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    io::Errno,
};

use crate::{BoxError, hook::HookInput};

const MAX_CHALLENGE_BYTES: u64 = 4_096;

#[implements("FR-033-AC-5", "FR-033-AC-6", "FR-033-AC-7")]
pub(crate) fn event(harness: Harness, input: &HookInput) -> Option<(&SessionId, NativeStart)> {
    let session = input.session_id.as_ref()?;
    let event = match (harness, input.hook_event_name.as_str(), &input.agent_id) {
        (_, "SessionStart", None) => NativeStart::SessionStart,
        (_, "SubagentStart", Some(agent_id)) => NativeStart::SubagentStart {
            agent_id: agent_id.clone(),
        },
        (_, "Stop", None) => NativeStart::LivePlacement { agent_id: None },
        (Harness::Codex, "Stop", Some(agent_id)) | (_, "SubagentStop", Some(agent_id)) => {
            NativeStart::LivePlacement {
                agent_id: Some(agent_id.clone()),
            }
        }
        _ => return None,
    };
    Some((session, event))
}

/// Opens an endpoint confined to a private, controller-owned socket directory.
/// The controller must still authenticate the hook client and the challenge.
#[implements("FR-033-AC-5", "FR-033-AC-6")]
pub(crate) fn send(path: &Path, receipt: NativeStartReceipt, budget: Duration) -> io::Result<()> {
    let path = path.to_owned();
    bounded(budget, move |deadline| exchange(&path, receipt, deadline))
}

/// Submit an exact intent for broker execution. The reply only supplies an id
/// to read back from relay. This client never performs the scoped write.
#[implements("FR-067-AC-13")]
pub(crate) fn broker(
    path: &Path,
    intent: HandoffIntent,
    budget: Duration,
) -> io::Result<HandoffBrokerReply> {
    let path = path.to_owned();
    bounded(budget, move |deadline| {
        let mut stream = private_connect(&path)?;
        stream.set_write_timeout(Some(remaining(deadline)?))?;
        let mut frame = serde_json::to_vec(&HandoffBrokerRequest {
            schema: HANDOFF_BROKER_SCHEMA,
            intent,
        })?;
        frame.push(b'\n');
        stream.write_all(&frame)?;
        stream.set_read_timeout(Some(remaining(deadline)?))?;
        let reply: HandoffBrokerReply = read_frame(&mut stream)?;
        if reply.schema != HANDOFF_BROKER_SCHEMA {
            return Err(io::Error::other("invalid handoff broker response"));
        }
        if reply.event_id.is_none() || reply.native_session_id.is_none() {
            return Err(io::Error::other(
                "the protected controller did not return a committed handoff receipt",
            ));
        }
        Ok(reply)
    })
}

/// Answer the protected controller's grant and verify the retained result independently.
#[implements("FR-067-AC-13")]
pub(crate) fn granted_receipt(
    relay: &mut Relay,
    path: &Path,
    intent: GrantIntent,
    budget: Duration,
) -> Result<ReceiptEvent, BoxError> {
    let now = relay.relay_now_ms()?;
    let path = path.to_owned();
    let (grant, response) = bounded(budget, move |deadline| {
        grant_exchange(&path, intent, now, deadline)
    })?;
    match response {
        Ok(HandoffBrokerResponse::Committed { reply }) => {
            if let Ok(event) = relay.read_granted_handoff(&grant, &reply) {
                return Ok(event);
            }
        }
        Ok(HandoffBrokerResponse::Refused { operation_id })
            if operation_id == grant.operation_id =>
        {
            return Err(Error::HandoffRejected("protected controller refused the grant").into());
        }
        _ => {}
    }
    // A missing or unusable reply cannot prove the broker did not commit.
    let reply = relay.recover_granted_handoff(&grant)?;
    relay.read_granted_handoff(&grant, &reply).map_err(|cause| {
        Error::HandoffOutcomeUnknown {
            operation_id: grant.operation_id,
            cause: Box::new(cause),
        }
        .into()
    })
}

#[implements("FR-067-AC-13")]
fn grant_exchange(
    path: &Path,
    intent: GrantIntent,
    now: i64,
    deadline: Instant,
) -> io::Result<(HandoffChallenge, io::Result<HandoffBrokerResponse>)> {
    let mut stream = BufReader::new(private_connect(path)?);
    let grant: HandoffChallenge = read_grant_frame(&mut stream, deadline)?;
    if !stream.buffer().is_empty() {
        return Err(io::Error::other(
            "unexpected data after the managed handoff challenge",
        ));
    }
    let request = grant.request(intent, now).map_err(io::Error::other)?;
    let response = (|| {
        let channel = stream.get_mut();
        channel.set_write_timeout(Some(remaining(deadline)?))?;
        let mut frame = serde_json::to_vec(&request)?;
        frame.push(b'\n');
        if frame.len() > MAX_HANDOFF_FRAME {
            return Err(io::Error::other(
                "managed handoff request exceeded its frame budget",
            ));
        }
        channel.write_all(&frame)?;
        channel.flush()?;
        channel.shutdown(Shutdown::Write)?;
        let result = read_grant_frame(&mut stream, deadline)?;
        if !fill_grant_buffer(&mut stream, deadline)?.is_empty() {
            return Err(io::Error::other("unexpected trailing managed handoff data"));
        }
        Ok(result)
    })();
    Ok((grant, response))
}

fn read_grant_frame<T: serde::de::DeserializeOwned>(
    stream: &mut BufReader<UnixStream>,
    deadline: Instant,
) -> io::Result<T> {
    let mut line = Vec::new();
    while line.len() < MAX_HANDOFF_FRAME {
        let chunk = fill_grant_buffer(stream, deadline)?;
        if chunk.is_empty() {
            break;
        }
        let chunk = &chunk[..chunk.len().min(MAX_HANDOFF_FRAME - line.len())];
        let end = chunk.iter().position(|byte| *byte == b'\n');
        let count = end.map_or(chunk.len(), |index| index + 1);
        line.extend_from_slice(&chunk[..count]);
        stream.consume(count);
        if end.is_some() {
            return Ok(serde_json::from_slice(&line)?);
        }
    }
    Err(io::Error::other("invalid managed handoff response framing"))
}

fn fill_grant_buffer(stream: &mut BufReader<UnixStream>, deadline: Instant) -> io::Result<&[u8]> {
    if stream.buffer().is_empty() {
        let mut ready = [PollFd::new(stream.get_ref(), PollFlags::IN)];
        loop {
            let budget = remaining(deadline)?;
            let timeout = Timespec {
                tv_sec: i64::try_from(budget.as_secs()).map_err(io::Error::other)?,
                tv_nsec: i64::from(budget.subsec_nanos()),
            };
            match poll(&mut ready, Some(&timeout)) {
                Ok(0) => {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "managed exchange expired",
                    ));
                }
                Ok(_) => break,
                Err(Errno::INTR) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
    stream.fill_buf()
}

fn bounded<T: Send + 'static>(
    budget: Duration,
    exchange: impl FnOnce(Instant) -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    let deadline = Instant::now() + budget;
    let (send, receive) = mpsc::sync_channel(1);
    // A saturated local listener can block connect. Keep its whole exchange
    // inside the hook deadline even on platforms without a connect timeout.
    std::thread::Builder::new().spawn(move || {
        let _ = send.send(exchange(deadline));
    })?;
    receive.recv_timeout(budget).map_err(io::Error::other)?
}

fn private_connect(path: &Path) -> io::Result<UnixStream> {
    let denied = || io::Error::other("managed native endpoint is not private");
    if !path.is_absolute() {
        return Err(denied());
    }
    let parent = fs::symlink_metadata(path.parent().ok_or_else(denied)?)?;
    let endpoint = fs::symlink_metadata(path)?;
    if !parent.is_dir()
        || parent.mode() & 0o077 != 0
        || !endpoint.file_type().is_socket()
        || endpoint.uid() != parent.uid()
        || endpoint.mode() & 0o077 != 0
    {
        return Err(denied());
    }
    UnixStream::connect(path)
}

fn remaining(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|duration| !duration.is_zero())
        .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "managed exchange expired"))
}

fn read_frame<T: serde::de::DeserializeOwned>(stream: &mut UnixStream) -> io::Result<T> {
    let mut line = Vec::new();
    BufReader::new(stream.take(MAX_CHALLENGE_BYTES)).read_until(b'\n', &mut line)?;
    if line.last() != Some(&b'\n') {
        return Err(io::Error::other("invalid managed response framing"));
    }
    Ok(serde_json::from_slice(&line)?)
}

fn exchange(path: &Path, receipt: NativeStartReceipt, deadline: Instant) -> io::Result<()> {
    let mut stream = private_connect(path)?;
    stream.set_read_timeout(Some(remaining(deadline)?))?;
    let challenge: NativeChallenge = read_frame(&mut stream)?;
    if challenge.schema != 1
        || challenge.challenge.is_empty()
        || challenge.challenge.len() > 256
        || !challenge
            .challenge
            .bytes()
            .all(|byte| byte.is_ascii_graphic())
    {
        return Err(io::Error::other("invalid native challenge"));
    }
    stream.set_write_timeout(Some(remaining(deadline)?))?;
    let event_id = format!(
        "{:x}-{:x}-{:x}",
        std::process::id(),
        receipt.observed_at_ms,
        receipt.directory_revision
    );
    let reply = receipt
        .reply(challenge, event_id)
        .ok_or_else(|| io::Error::other("controller challenge does not match native event"))?;
    let mut reply = serde_json::to_vec(&reply)?;
    reply.push(b'\n');
    stream.write_all(&reply)
}

#[cfg(test)]
mod tests {
    use ix_trace_rs::trace;

    use super::*;

    #[test]
    #[trace("FR-033-AC-5", "FR-033-AC-6", "FR-033-AC-7")]
    #[allow(clippy::unwrap_used, reason = "fixture hook inputs are well formed")]
    fn native_child_events_keep_the_exact_parent_and_child_fields() {
        for (name, agent, expected) in [
            ("SessionStart", None, Some(NativeStart::SessionStart)),
            ("SessionStart", Some("child-a"), None),
            ("SubagentStart", None, None),
            (
                "SubagentStart",
                Some("child-a"),
                Some(NativeStart::SubagentStart {
                    agent_id: "child-a".into(),
                }),
            ),
            (
                "SubagentStop",
                Some("child-b"),
                Some(NativeStart::LivePlacement {
                    agent_id: Some("child-b".into()),
                }),
            ),
        ] {
            let raw = serde_json::json!({"hook_event_name": name, "session_id": "parent-session", "agent_id": agent});
            let parsed: HookInput = serde_json::from_value(raw).unwrap();
            let found = event(Harness::Codex, &parsed)
                .map(|(session, observed)| (session.as_str(), observed));
            assert_eq!(found, expected.map(|wanted| ("parent-session", wanted)));
        }
    }

    #[test]
    #[trace("FR-033-AC-7")]
    #[allow(
        clippy::unwrap_used,
        reason = "runtime payload and controller challenge fixtures"
    )]
    fn managed_native_codex_child_stop_requires_its_exact_parent_and_child() {
        use relay_core::native_start::NativeSource;

        let input: HookInput = serde_json::from_slice(
            br#"{ "hook_event_name":"Stop", "session_id":"native-session", "agent_id":"worker", "turn_id":"real-turn" }"#,
        )
        .unwrap();
        assert!(event(Harness::Claude, &input).is_none());
        let (parent, start) = event(Harness::Codex, &input).unwrap();
        let receipt = NativeStartReceipt {
            harness: Harness::Codex,
            session_id: parent.clone(),
            pane: "w1:p1".parse().unwrap(),
            address: "hub:delivery:lead".into(),
            directory_revision: 4,
            registration_epoch: "current-parent-registration".into(),
            herdr_state_change_seq: 2,
            observed_at_ms: 100,
            expires_at_ms: 200,
            start,
        };
        let challenge = |parent: Option<&str>, child: Option<&str>| {
            serde_json::from_value(serde_json::json!({
                "schema": 1,
                "challenge": "current-socket",
                "request": "live_placement",
                "expected": {
                    "target": {"revision": 5},
                    "target_nonce": "this-assignment",
                    "harness": "codex",
                    "lane": "hub:delivery:lead",
                    "native_session_id": parent,
                    "agent_id": child
                }
            }))
            .unwrap()
        };
        for (parent, child) in [
            (Some("other-session"), Some("worker")),
            (Some("native-session"), Some("Worker")),
            (None, Some("worker")),
            (Some("native-session"), None),
        ] {
            assert!(
                receipt
                    .clone()
                    .reply(challenge(parent, child), "refused".into())
                    .is_none()
            );
        }
        let reply = receipt
            .reply(
                challenge(Some("native-session"), Some("worker")),
                "accepted".into(),
            )
            .unwrap();
        assert_eq!(reply.event, NativeSource::LivePlacement);
        assert_eq!(reply.native_session_id.as_str(), "native-session");
        assert_eq!(reply.agent_id.as_deref(), Some("worker"));
    }

    #[test]
    #[trace("FR-033-AC-5", "FR-033-AC-7", "FR-067-AC-13")]
    #[allow(clippy::unwrap_used, reason = "protected socket fixture assertions")]
    fn managed_socket_returns_the_current_native_challenge_and_carries_only_broker_intent() {
        use std::os::unix::{fs::PermissionsExt, net::UnixListener};

        use relay_core::native_start::{NativeChallengeReply, NativeSource};

        let directory = tempfile::tempdir().unwrap();
        fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let open = |name: &str| {
            let path = directory.path().join(name);
            let listener = UnixListener::bind(&path).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
            (path, listener)
        };
        let (path, listener) = open("native");
        let native = std::thread::spawn(move || {
            let (mut peer, _) = listener.accept().unwrap();
            serde_json::to_writer(&mut peer, &serde_json::json!({
                "schema": 1, "challenge": "current-socket", "request": "bind",
                "expected": {"target": {"revision": 5}, "target_nonce": "this-assignment", "harness": "codex", "lane": "hub:delivery:lead", "native_session_id": "s1", "agent_id": null}
            })).unwrap();
            peer.write_all(b"\n").unwrap();
            read_frame::<NativeChallengeReply>(&mut peer).unwrap()
        });
        send(
            &path,
            NativeStartReceipt {
                harness: relay_core::Harness::Codex,
                session_id: "s1".parse().unwrap(),
                pane: "w1:p1".parse().unwrap(),
                address: "hub:delivery:lead".into(),
                directory_revision: 4,
                registration_epoch: "current-registration".into(),
                herdr_state_change_seq: 2,
                observed_at_ms: 100,
                expires_at_ms: 200,
                start: NativeStart::SessionStart,
            },
            Duration::from_secs(2),
        )
        .unwrap();
        let receipt = native.join().unwrap();
        assert_eq!(receipt.challenge, "current-socket");
        assert_eq!(receipt.target_nonce, "this-assignment");
        assert_eq!(receipt.event, NativeSource::SessionStart);

        let (path, listener) = open("handoff");
        let intent = HandoffIntent::Send {
            operation_id: "8dcfc114332c4c539a9048c2fbc231b0".into(),
            ticket: "QA-42".into(),
            recipient: "hub:delivery:receiver".into(),
            text: "handover facts".into(),
        };
        let expected = intent.clone();
        let controller = std::thread::spawn(move || {
            let (mut peer, _) = listener.accept().unwrap();
            let request: HandoffBrokerRequest = read_frame(&mut peer).unwrap();
            assert_eq!(request.schema, HANDOFF_BROKER_SCHEMA);
            assert_eq!(request.intent, expected);
            serde_json::to_writer(
                &mut peer,
                &HandoffBrokerReply {
                    schema: HANDOFF_BROKER_SCHEMA,
                    event_id: Some("retained-queued-id".into()),
                    native_session_id: Some("s1".parse().unwrap()),
                },
            )
            .unwrap();
            peer.write_all(b"\n").unwrap();
        });
        let reply = broker(&path, intent, Duration::from_secs(2)).unwrap();
        assert_eq!(reply.event_id.as_deref(), Some("retained-queued-id"));
        assert_eq!(reply.native_session_id.unwrap().as_str(), "s1");
        controller.join().unwrap();
    }

    #[test]
    #[trace("FR-067-AC-13")]
    #[allow(clippy::unwrap_used, reason = "protected socket fixture assertions")]
    fn managed_grant_socket_binds_arguments_and_half_closes_without_a_second_frame() {
        use std::os::unix::{fs::PermissionsExt, net::UnixListener};

        use relay_core::handoff_grant::{HandoffOutcome, HandoffReply, HandoffRequest};

        let operation_id = "8dcfc114332c4c539a9048c2fbc231b0";
        let grant: HandoffChallenge = serde_json::from_value(serde_json::json!({
            "schema": 4,
            "operation_id": operation_id,
            "challenge": "0123456789abcdef0123456789abcdef",
            "expires_at_ms": 3000,
            "expected": {
                "origin": {
                    "harness": "codex", "native_session_id": "sender", "agent_id": null,
                    "execution": {"kind": "codex_turn", "id": "turn-1"}, "tool_use_id": "tool-1",
                    "binding_id": "sender-binding", "lane": "hub:delivery:sender",
                    "registration_epoch": "sender-epoch", "scope_revision": 1
                },
                "assignment": {
                    "tenant": "tenant", "case": "case", "case_revision": 1, "plan_revision": "plan",
                    "assignment_generation": 1, "controller_session": "controller",
                    "controller_generation": 1, "issue_id": "issue", "ticket": "QA-42",
                    "repository_id": "repo", "pr_id": "pr",
                    "candidate": "0123456789abcdef0123456789abcdef01234567"
                },
                "recipient": {
                    "binding_id": "recipient-binding", "lane": "hub:delivery:receiver",
                    "native_session_id": "receiver", "agent_id": null,
                    "registration_epoch": "receiver-epoch", "assignment_generation": 1,
                    "scope_revision": 0
                },
                "intent": {
                    "operation": "send", "ticket": "QA-42", "recipient_lane": "hub:delivery:receiver",
                    "text": "handover facts"
                }
            }
        }))
        .unwrap();
        let directory = tempfile::tempdir().unwrap();
        fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700)).unwrap();
        for (name, text, trailing_data) in [
            ("exact", "handover facts", false),
            ("mismatched", "altered facts", false),
            ("trailing", "handover facts", true),
        ] {
            let path = directory.path().join(name);
            let listener = UnixListener::bind(&path).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
            let offered = grant.clone();
            let server = std::thread::spawn(move || {
                let (mut peer, _) = listener.accept().unwrap();
                peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                serde_json::to_writer(&mut peer, &offered).unwrap();
                peer.write_all(b"\n").unwrap();
                let mut supplied = String::new();
                peer.read_to_string(&mut supplied).unwrap();
                if text != "handover facts" {
                    assert!(supplied.is_empty(), "a mismatched intent cannot answer");
                    return;
                }
                assert_eq!(supplied.lines().count(), 1);
                assert_eq!(
                    serde_json::from_str::<HandoffRequest>(&supplied).unwrap(),
                    offered
                        .request(offered.expected.intent.clone(), 1_000)
                        .unwrap(),
                );
                serde_json::to_writer(
                    &mut peer,
                    &HandoffBrokerResponse::Committed {
                        reply: HandoffReply {
                            schema: offered.schema,
                            operation_id: offered.operation_id,
                            event_id: "123-1/1/enqueue/queued".into(),
                            outcome: HandoffOutcome::Queued,
                        },
                    },
                )
                .unwrap();
                peer.write_all(if trailing_data { b"\n{}\n" } else { b"\n" })
                    .unwrap();
            });

            let supplied = GrantIntent::Send {
                ticket: "QA-42".into(),
                recipient_lane: "hub:delivery:receiver".into(),
                text: text.into(),
            };
            let receipt = grant_exchange(
                &path,
                supplied,
                1_000,
                Instant::now() + Duration::from_secs(2),
            );
            match name {
                "exact" => {
                    let (challenge, response) = receipt.unwrap();
                    assert_eq!(challenge, grant);
                    let HandoffBrokerResponse::Committed { reply } = response.unwrap() else {
                        panic!("the fixture returns the committed result");
                    };
                    challenge.check_reply(&reply).unwrap();
                }
                "trailing" => assert!(receipt.unwrap().1.is_err()),
                _ => assert!(receipt.is_err()),
            }
            server.join().unwrap();
        }
    }

    #[test]
    #[trace("FR-067-AC-13")]
    fn schema_four_send_and_acted_require_one_explicit_protected_socket() {
        use clap::Parser;

        for args in [
            vec![
                "send",
                "hub:delivery:receiver",
                "--file",
                "-",
                "--expect-ticket",
                "QA-42",
                "--managed-handoff-grant-socket",
                "/protected/socket",
            ],
            vec![
                "acted",
                "--delivery-id",
                "old/delivered",
                "--expect-ticket",
                "QA-42",
                "--managed-handoff-grant-socket",
                "/protected/socket",
            ],
        ] {
            let mut full = vec!["agent-msg"];
            full.extend(args);
            assert!(crate::Cli::try_parse_from(&full).is_ok());
            full.extend(["--managed-handoff-socket", "/protected/legacy"]);
            assert!(crate::Cli::try_parse_from(&full).is_err());
            full.truncate(full.len() - 4);
            assert!(crate::Cli::try_parse_from(&full).is_err());
        }
    }
}
