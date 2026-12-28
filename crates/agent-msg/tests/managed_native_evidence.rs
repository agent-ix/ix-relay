//! CLI contract checks for the managed evidence-only hook.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

mod support;

use std::{
    collections::BTreeMap,
    fs,
    io::{self, BufRead, BufReader, Write},
    os::unix::{fs::PermissionsExt, net::UnixListener},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use ix_trace_rs::trace;
use relay_core::{
    AgentName, Message, Relay, Target,
    native_start::{NativeChallengeReply, NativeSource},
};
use relay_test_support::{Bus, canonical_dump};

const PARENT: &str = "native-session";
const LANE: &str = "host-a:delivery:review";
const PANE: &str = "w1:p1";
const CHALLENGE: &str = "ready-fixture-challenge";
const ASSIGNMENT: &str = "current-assignment";

enum RedisProcess {
    Local(Child),
    Docker(String),
}

impl Drop for RedisProcess {
    fn drop(&mut self) {
        match self {
            Self::Local(child) => {
                let _ = child.kill();
                let _ = child.wait();
            }
            Self::Docker(id) => {
                let _ = Command::new("docker").args(["rm", "-f", id]).output();
            }
        }
    }
}

fn private_redis(dir: &std::path::Path) -> (RedisProcess, Bus) {
    let socket = dir.join("redis.sock");
    let local = Command::new("redis-server")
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
    let (process, url) = match local {
        Ok(child) => (
            RedisProcess::Local(child),
            format!("redis+unix://{}", socket.display()),
        ),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let output = Command::new("docker")
                .args([
                    "run",
                    "-d",
                    "--rm",
                    "--pull=never",
                    "-p",
                    "127.0.0.1::6379",
                    "redis:7",
                ])
                .output()
                .expect("redis-server or a locally available redis:7 Docker image");
            assert!(output.status.success(), "{output:?}");
            let id = String::from_utf8(output.stdout).unwrap().trim().to_owned();
            let container = RedisProcess::Docker(id.clone());
            let output = Command::new("docker")
                .args(["port", &id, "6379/tcp"])
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            let address = String::from_utf8(output.stdout).unwrap();
            (container, format!("redis://{}", address.trim()))
        }
        Err(error) => panic!("could not start isolated Redis: {error}"),
    };
    let client = redis::Client::open(url.as_str()).unwrap();
    let timeout = Duration::from_millis(100);
    let deadline = Instant::now() + Duration::from_secs(3);
    let raw = loop {
        // Docker can accept TCP connections before Redis can answer commands.
        let ready = client
            .get_connection_with_timeout(timeout)
            .and_then(|mut raw| {
                raw.set_read_timeout(Some(timeout))?;
                raw.set_write_timeout(Some(timeout))?;
                redis::cmd("PING").exec(&mut raw)?;
                Ok(raw)
            });
        match ready {
            Ok(raw) => break raw,
            Err(error) => assert!(
                Instant::now() < deadline,
                "isolated Redis unavailable: {error}"
            ),
        }
        thread::sleep(Duration::from_millis(10));
    };
    let relay = Relay::connect(&url, Duration::from_secs(2)).unwrap();
    (
        process,
        Bus {
            relay,
            raw,
            url,
            prefix: relay_core::DEFAULT_PREFIX.into(),
        },
    )
}

fn snapshot(bus: &mut Bus) -> BTreeMap<String, Vec<u8>> {
    bus.keys()
        .into_iter()
        .map(|key| {
            let value = canonical_dump(&mut bus.raw, &key);
            (key, value)
        })
        .collect()
}

fn receive_placement(
    listener: UnixListener,
    expected_parent: &str,
    expected_child: Option<&str>,
) -> Option<NativeChallengeReply> {
    listener.set_nonblocking(true).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut peer = loop {
        match listener.accept() {
            Ok((peer, _)) => break peer,
            Err(error)
                if error.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline =>
            {
                thread::sleep(Duration::from_millis(5));
            }
            Err(error) => panic!("no agent-msg connection to the Ready socket: {error}"),
        }
    };
    peer.set_nonblocking(false).unwrap();
    peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    peer.set_write_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    writeln!(
        peer,
        "{}",
        serde_json::json!({
            "schema": 1,
            "challenge": CHALLENGE,
            "request": "live_placement",
            "expected": {
                "target": {"revision": 5},
                "target_nonce": ASSIGNMENT,
                "harness": "codex",
                "lane": LANE,
                "native_session_id": expected_parent,
                "agent_id": expected_child
            }
        })
    )
    .unwrap();
    let mut reader = BufReader::new(peer);
    let mut receipt = String::new();
    if reader.read_line(&mut receipt).unwrap() == 0 {
        return None;
    }
    assert!(receipt.ends_with('\n'), "{receipt:?}");
    assert_eq!(reader.read_line(&mut String::new()).unwrap(), 0);
    Some(serde_json::from_str(&receipt).unwrap())
}

fn assert_placement(reply: NativeChallengeReply, child: Option<&str>) {
    assert_eq!(reply.schema, 1);
    assert_eq!(reply.challenge, CHALLENGE);
    assert_eq!(reply.event, NativeSource::LivePlacement);
    assert_eq!(reply.harness, relay_core::Harness::Codex);
    assert_eq!(reply.native_session_id.as_str(), PARENT);
    assert_eq!(reply.agent_id.as_deref(), child);
    assert_eq!(reply.lane, LANE);
    assert_eq!(reply.herdr_pane.as_str(), PANE);
    assert_eq!(reply.herdr_state_change_seq, 17);
    assert_eq!(reply.target, serde_json::json!({"revision":5}));
    assert_eq!(reply.target_nonce, ASSIGNMENT);
    assert!(reply.expires_at_ms > reply.observed_at_ms);
}

#[test]
#[trace("FR-033-AC-7")]
fn managed_native_evidence_only_cli_sends_one_receipt_and_preserves_relay_state() {
    let dir = support::Scratch::new("relay-native-");
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let (_redis, mut bus) = private_redis(dir.path());
    let mut herdr = support::location::Fixture::with_url("managed-native", bus.url.clone());
    herdr.prefix.clone_from(&bus.prefix);
    let agent = serde_json::json!({
        "agent":"codex", "pane_id":PANE, "tab_id":"w1:t1", "workspace_id":"w1",
        "agent_status":"idle", "state_change_seq":17,
        "agent_session":{"kind":"id", "value":PARENT}
    });
    herdr.write_state(&serde_json::json!({"host-a":{
        "agents":[agent],
        "workspaces":[{"workspace_id":"w1","label":"delivery"}],
        "tabs":[{"tab_id":"w1:t1","label":"review"}]
    }}));
    // The shared Herdr stand-in reads the same file for agent list and get.
    fs::write(
        herdr.dir.join("host-a.agent.json"),
        serde_json::json!({"result":{"agents":[agent],"agent":agent}}).to_string(),
    )
    .unwrap();
    herdr.publish("host-a");
    let queue = AgentName::for_session(&"host-a".parse().unwrap(), &PARENT.parse().unwrap());
    bus.relay
        .send(&Message {
            from: "host-a:delivery:sender".parse().unwrap(),
            to: Target::Agent(queue.clone()),
            text: "queued for the ordinary hook".into(),
            sent_at_ms: 1,
            forwarded: false,
        })
        .unwrap();
    assert_eq!(bus.relay.inbox_len(&queue).unwrap(), 1);
    let before = snapshot(&mut bus);

    let worker = Some("worker");
    for (case, child, expected_parent, expected_child, accepted) in [
        ("lead", None, PARENT, None, true),
        ("child", worker, PARENT, worker, true),
        ("wrong-parent", worker, "other-session", worker, false),
        ("wrong-child", worker, PARENT, Some("other-worker"), false),
    ] {
        let ready = dir.join(format!("{case}.sock"));
        let listener = UnixListener::bind(&ready).unwrap();
        fs::set_permissions(&ready, fs::Permissions::from_mode(0o600)).unwrap();
        let controller =
            thread::spawn(move || receive_placement(listener, expected_parent, expected_child));
        let cli = herdr.cmd(&[
            "hook",
            "codex",
            "--managed-native-socket",
            ready.to_str().unwrap(),
            "--managed-native-evidence-only",
        ]);
        let mut event = serde_json::json!({"hook_event_name":"Stop", "session_id":PARENT});
        if let Some(child) = child {
            event["agent_id"] = child.into();
        }
        let result = support::run(cli, &format!(" \n{event}\n\t"));
        if accepted {
            assert_eq!(result.status, 0, "{case}: {}", result.stderr);
            assert_eq!(
                result.stdout, "{\"schema\":1,\"status\":\"live_placement_sent\"}\n",
                "{case}"
            );
            let reply = controller.join().unwrap().expect("one placement receipt");
            assert_placement(reply, child);
        } else {
            assert_eq!(result.status, 1, "{case}: {}", result.stderr);
            assert!(
                result
                    .stderr
                    .contains("controller challenge does not match native event"),
                "{case}: {}",
                result.stderr
            );
            assert!(result.stdout.is_empty(), "{case}: {:?}", result.stdout);
            assert!(
                controller.join().unwrap().is_none(),
                "{case}: sent a receipt"
            );
        }
        assert_eq!(snapshot(&mut bus), before, "{case}: relay state changed");
    }
}

#[test]
#[trace("FR-033-AC-7")]
fn managed_native_evidence_only_cli_refuses_unconfigured_launches_without_stdout() {
    for arguments in [
        vec!["hook", "codex", "--managed-native-evidence-only"],
        vec![
            "hook",
            "claude",
            "--managed-native-socket",
            "/private/controller/read",
            "--managed-native-evidence-only",
        ],
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_agent-msg"))
            .args(arguments)
            .env_remove("HERDR_ENV")
            .output()
            .unwrap();
        assert!(!result.status.success(), "{result:?}");
        assert!(result.stdout.is_empty(), "{result:?}");
    }
}
