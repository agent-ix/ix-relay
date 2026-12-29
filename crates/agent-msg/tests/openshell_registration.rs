//! Registers a managed OpenShell lead from the handle SPAWN writes.
#![expect(
    clippy::unwrap_used,
    reason = "test code: a failed unwrap is the failure signal"
)]

mod support;

use std::time::Duration;

use ix_trace_rs::trace;
use relay_core::{
    AgentName, MachineName, Message, OpenShellRecipient, Place, Registration, Relay, Target,
};
use support::{Scratch, base_cmd, run};

#[test]
#[trace("FR-19430-AC-1", "FR-19430-AC-4", "FR-19430-AC-7")]
fn spawn_handle_registers_a_native_recipient_at_its_verified_lane() {
    let Some(url) = std::env::var("IX_RELAY_TEST_URL").ok() else {
        eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
        return;
    };
    let scratch = Scratch::new("ix-relay-openshell-handle-");
    let handle_path = scratch.path().join("lead-handle.json");
    let manifest_path = scratch.path().join("launch.json");
    let handle = OpenShellRecipient {
        gateway: "swm1363-b".into(),
        workspace: "default".into(),
        sandbox_name: "swm1458-assigned".into(),
        sandbox_id: "sandbox-id".into(),
        thread_id: "01a2c006-b93d-7671-b427-f0970a5fc1c3".into(),
        lane: "titan:dev:aidlc-sandbox".into(),
    };
    std::fs::write(&handle_path, serde_json::to_vec(&handle).unwrap()).unwrap();
    std::fs::write(
        &manifest_path,
        serde_json::to_vec(&serde_json::json!({
            "gateway": handle.gateway,
            "workspace": handle.workspace,
            "sandbox_name": handle.sandbox_name,
            "lane": handle.lane,
            "handle_file": handle_path,
        }))
        .unwrap(),
    )
    .unwrap();

    let prefix = format!("test:{}:openshell-register:", std::process::id());
    let mut command = base_cmd(
        &[
            "register",
            "--kind",
            relay_core::OPENSHELL_KIND,
            "--openshell-handle",
            handle_path.to_str().unwrap(),
            "--openshell-launch-manifest",
            manifest_path.to_str().unwrap(),
        ],
        None,
    );
    command
        .env("IX_RELAY_URL", &url)
        .env("IX_RELAY_PREFIX", &prefix);
    let run_result = run(command, "");
    assert_eq!(run_result.status, 0, "{}", run_result.stderr);
    assert_eq!(
        run_result.stdout.trim(),
        "registered titan:dev:aidlc-sandbox"
    );
    let repeated = run(
        {
            let mut command = base_cmd(
                &[
                    "register",
                    "--kind",
                    relay_core::OPENSHELL_KIND,
                    "--openshell-handle",
                    handle_path.to_str().unwrap(),
                    "--openshell-launch-manifest",
                    manifest_path.to_str().unwrap(),
                ],
                None,
            );
            command
                .env("IX_RELAY_URL", &url)
                .env("IX_RELAY_PREFIX", &prefix);
            command
        },
        "",
    );
    assert_eq!(repeated.status, 0, "{}", repeated.stderr);

    let mut relay = Relay::connect(&url, Duration::from_secs(2))
        .unwrap()
        .with_prefix(prefix.clone());
    let session = handle.thread_id.parse().unwrap();
    let name = AgentName::for_session(&"titan".parse().unwrap(), &session);
    assert_eq!(
        relay.openshell_recipient(&name).unwrap(),
        Some(handle.clone())
    );
    assert_eq!(relay.openshell_exec_env(&name).unwrap(), Some(Vec::new()));
    assert_eq!(
        relay
            .agent(&name)
            .unwrap()
            .unwrap()
            .full_address()
            .unwrap()
            .to_string(),
        "titan:dev:aidlc-sandbox"
    );
    let ordinary_session = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".parse().unwrap();
    let ordinary_machine: MachineName = "titan".parse().unwrap();
    let ordinary = Registration {
        name: AgentName::for_session(&ordinary_machine, &ordinary_session),
        machine: ordinary_machine.clone(),
        kind: "codex".into(),
        session_id: Some(ordinary_session),
        cwd: None,
        herdr_pane: None,
        place: Some(Place {
            workspace: "dev".into(),
            tab: "aidlc-sandbox".into(),
            herdr_ids: None,
        }),
        last_seen_ms: 1,
    };
    assert!(relay.register(&ordinary).is_err());
    assert_eq!(relay.openshell_recipient(&name).unwrap(), Some(handle));
    relay
        .send(&Message {
            from: name.clone(),
            to: Target::Agent(name.clone()),
            text: "old queue survives binding replacement".into(),
            sent_at_ms: 1,
            forwarded: false,
        })
        .unwrap();
    let replacement = OpenShellRecipient {
        gateway: "swm1363-b".into(),
        workspace: "default".into(),
        sandbox_name: "swm1465-relay".into(),
        sandbox_id: "sandbox-new".into(),
        thread_id: "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb".into(),
        lane: "titan:dev:aidlc-sandbox".into(),
    };
    let replacement_session = replacement.thread_id.parse().unwrap();
    let replacement_name = AgentName::for_session(&ordinary_machine, &replacement_session);
    relay
        .register_openshell(
            &Registration {
                name: replacement_name.clone(),
                machine: ordinary_machine.clone(),
                kind: relay_core::OPENSHELL_KIND.into(),
                session_id: Some(replacement_session),
                cwd: None,
                herdr_pane: None,
                place: Some(Place {
                    workspace: "dev".into(),
                    tab: "aidlc-sandbox".into(),
                    herdr_ids: None,
                }),
                last_seen_ms: 2,
            },
            &replacement,
            &[],
        )
        .unwrap();
    assert!(relay.agent(&name).unwrap().is_none());
    assert_eq!(relay.inbox_len(&name).unwrap(), 1);
    assert_eq!(
        relay.openshell_recipient(&replacement_name).unwrap(),
        Some(replacement)
    );
    let reply = Message {
        from: replacement_name.clone(),
        to: Target::Agent(replacement_name.clone()),
        text: "correlated reply".into(),
        sent_at_ms: 2,
        forwarded: false,
    };
    let reply_key = "native-thread:turn-1:batch-1:sender-1";
    assert!(relay.send_once(&reply, reply_key).unwrap());
    assert!(!relay.send_once(&reply, reply_key).unwrap());
    let second_reply = Message {
        text: "second original message from same sender".into(),
        sent_at_ms: 3,
        ..reply
    };
    let second_reply_key = "native-thread:turn-1:message-2:sender-1";
    assert!(relay.send_once(&second_reply, second_reply_key).unwrap());
    assert_eq!(relay.inbox_len(&replacement_name).unwrap(), 2);
    drop(relay);
    let mut connection = redis::Client::open(url.as_str())
        .unwrap()
        .get_connection()
        .unwrap();
    let keys: Vec<String> = redis::cmd("KEYS")
        .arg(format!("{prefix}*"))
        .query(&mut connection)
        .unwrap();
    if !keys.is_empty() {
        redis::cmd("DEL").arg(keys).exec(&mut connection).unwrap();
    }
}
