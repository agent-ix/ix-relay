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
    let deadline = Instant::now() + Duration::from_secs(3);
    let relay = loop {
        match Relay::connect(&url, Duration::from_millis(100)) {
            Ok(relay) => break relay,
            Err(error) => assert!(
                Instant::now() < deadline,
                "isolated Redis unavailable: {error}"
            ),
        }
        thread::sleep(Duration::from_millis(10));
    };
    let raw = redis::Client::open(url.as_str())
        .unwrap()
        .get_connection()
        .unwrap();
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

fn receive_placement(listener: UnixListener) -> NativeChallengeReply {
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
                "native_session_id": PARENT,
                "agent_id": null
            }
        })
    )
    .unwrap();
    let mut reader = BufReader::new(peer);
    let mut receipt = String::new();
    reader.read_line(&mut receipt).unwrap();
    assert!(receipt.ends_with('\n'), "{receipt:?}");
    assert_eq!(reader.read_line(&mut String::new()).unwrap(), 0);
    serde_json::from_str(&receipt).unwrap()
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

    let ready = dir.join("ready.sock");
    let listener = UnixListener::bind(&ready).unwrap();
    fs::set_permissions(&ready, fs::Permissions::from_mode(0o600)).unwrap();
    let controller = thread::spawn(move || receive_placement(listener));
    let cli = herdr.cmd(&[
        "hook",
        "codex",
        "--managed-native-socket",
        ready.to_str().unwrap(),
        "--managed-native-evidence-only",
    ]);
    let result = support::run(
        cli,
        &format!(" \n{{\"hook_event_name\":\"Stop\",\"session_id\":\"{PARENT}\"}}\n\t"),
    );
    assert_eq!(result.status, 0, "{}", result.stderr);
    assert_eq!(
        result.stdout,
        "{\"schema\":1,\"status\":\"live_placement_sent\"}\n"
    );
    let reply = controller.join().unwrap();
    assert_eq!(reply.schema, 1);
    assert_eq!(reply.challenge, CHALLENGE);
    assert_eq!(reply.event, NativeSource::LivePlacement);
    assert_eq!(reply.harness, relay_core::Harness::Codex);
    assert_eq!(reply.native_session_id.as_str(), PARENT);
    assert_eq!(reply.agent_id, None);
    assert_eq!(reply.lane, LANE);
    assert_eq!(reply.herdr_pane.as_str(), PANE);
    assert_eq!(reply.herdr_state_change_seq, 17);
    assert_eq!(reply.target, serde_json::json!({"revision":5}));
    assert_eq!(reply.target_nonce, ASSIGNMENT);
    assert!(reply.expires_at_ms > reply.observed_at_ms);
    assert_eq!(snapshot(&mut bus), before);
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
