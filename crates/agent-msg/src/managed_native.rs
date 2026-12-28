//! The optional local control channel for managed native hook evidence.

use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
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
    SessionId,
    native_start::{NativeChallenge, NativeStart, NativeStartReceipt},
};

use crate::hook::HookInput;

const MAX_CHALLENGE_BYTES: u64 = 4_096;

#[implements("FR-033-AC-5", "FR-033-AC-6")]
pub(crate) fn event(input: &HookInput) -> Option<(&SessionId, NativeStart)> {
    let session = input.session_id.as_ref()?;
    let event = match (input.hook_event_name.as_str(), &input.agent_id) {
        ("SessionStart", None) => NativeStart::SessionStart,
        ("SubagentStart", Some(agent_id)) => NativeStart::SubagentStart {
            agent_id: agent_id.clone(),
        },
        ("Stop", None) => NativeStart::LivePlacement { agent_id: None },
        ("SubagentStop", Some(agent_id)) => NativeStart::LivePlacement {
            agent_id: Some(agent_id.clone()),
        },
        _ => return None,
    };
    Some((session, event))
}

/// Opens an endpoint confined to a private, controller-owned socket directory.
/// The controller must still authenticate the hook client and the challenge.
#[implements("FR-033-AC-5", "FR-033-AC-6")]
pub(crate) fn send(path: &Path, receipt: NativeStartReceipt, budget: Duration) -> io::Result<()> {
    let path = path.to_owned();
    let deadline = Instant::now() + budget;
    let (send, receive) = mpsc::sync_channel(1);
    // A saturated local listener can block connect. Keep its whole exchange
    // inside the hook deadline even on platforms without a connect timeout.
    std::thread::Builder::new().spawn(move || {
        let _ = send.send(exchange(&path, receipt, deadline));
    })?;
    receive.recv_timeout(budget).map_err(io::Error::other)?
}

fn exchange(path: &Path, receipt: NativeStartReceipt, deadline: Instant) -> io::Result<()> {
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
    let mut stream = UnixStream::connect(path)?;
    let left = || {
        deadline
            .checked_duration_since(Instant::now())
            .filter(|duration| !duration.is_zero())
            .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "native challenge expired"))
    };
    stream.set_read_timeout(Some(left()?))?;
    let mut line = Vec::new();
    BufReader::new((&mut stream).take(MAX_CHALLENGE_BYTES)).read_until(b'\n', &mut line)?;
    if line.last() != Some(&b'\n') {
        return Err(io::Error::other("invalid native challenge framing"));
    }
    let challenge: NativeChallenge = serde_json::from_slice(&line)?;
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
    stream.set_write_timeout(Some(left()?))?;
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
    #[expect(clippy::unwrap_used, reason = "fixture hook inputs are well formed")]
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
            let found = event(&parsed).map(|(session, observed)| (session.as_str(), observed));
            assert_eq!(found, expected.map(|wanted| ("parent-session", wanted)));
        }
    }
}
