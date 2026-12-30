//! Registers a managed OpenShell lead from the handle SPAWN writes.

mod support;

use std::time::Duration;

use ix_trace_rs::trace;
use relay_core::{
    AgentName, MachineName, Message, OpenShellRecipient, Place, Registration, Relay, Target,
};
use support::{Scratch, base_cmd, run};

#[test]
#[trace("FR-19430-AC-1", "FR-19430-AC-3", "FR-19430-AC-4", "FR-19430-AC-7")]
fn spawn_handle_registers_a_native_recipient_at_its_verified_lane() {
    let Some(url) = std::env::var("IX_RELAY_TEST_URL").ok() else {
        eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
        return;
    };
    let scratch = Scratch::new("ix-relay-openshell-handle-");
    let prefix = format!("test:{}:openshell-register:", std::process::id());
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
            "model_endpoint": "https://127.0.0.1:19465/v1",
            "fixture": {
                "ca_file": "/sandbox/.aidlc/fixture/cert.pem",
                "token_env": "SWM1465_FIXTURE_TOKEN",
                "synthetic_token": "synthetic-only-token"
            }
        }))
        .unwrap(),
    )
    .unwrap();
    let exec_env_path = scratch.path().join("native-exec-fixture-env.json");
    std::fs::write(
        &exec_env_path,
        serde_json::to_vec(&serde_json::json!({
            "SSL_CERT_FILE": "/sandbox/.aidlc/fixture/cert.pem",
            "SWM1465_FIXTURE_TOKEN": "synthetic-only-token",
            "NO_PROXY": "127.0.0.1,localhost",
            "no_proxy": "127.0.0.1,localhost"
        }))
        .unwrap(),
    )
    .unwrap();
    let client_bin = scratch.path().join("profile-bin");
    let xdg_config = scratch.path().join("profile-config");
    let xdg_data = scratch.path().join("profile-data");
    let xdg_state = scratch.path().join("profile-state");
    std::fs::create_dir_all(&client_bin).unwrap();
    std::fs::create_dir_all(&xdg_config).unwrap();
    std::fs::create_dir_all(&xdg_data).unwrap();
    std::fs::create_dir_all(&xdg_state).unwrap();
    let openshell_path = client_bin.join("openshell");
    std::fs::write(&openshell_path, b"fixture executable path only").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&openshell_path, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::set_permissions(&handle_path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let denied_handle = run(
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
        assert_ne!(denied_handle.status, 0);
        std::fs::set_permissions(&handle_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::set_permissions(&manifest_path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let denied_manifest = run(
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
        assert_ne!(denied_manifest.status, 0);
        std::fs::set_permissions(&manifest_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::set_permissions(&exec_env_path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }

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
        .env("IX_RELAY_PREFIX", &prefix)
        .env("PATH", &client_bin)
        .env("HOME", scratch.path())
        .env("XDG_CONFIG_HOME", &xdg_config)
        .env("XDG_DATA_HOME", &xdg_data)
        .env("XDG_STATE_HOME", &xdg_state);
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
                .env("IX_RELAY_PREFIX", &prefix)
                .env("PATH", &client_bin)
                .env("HOME", scratch.path())
                .env("XDG_CONFIG_HOME", &xdg_config)
                .env("XDG_DATA_HOME", &xdg_data)
                .env("XDG_STATE_HOME", &xdg_state);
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
    assert_eq!(
        relay.openshell_exec_env(&name).unwrap(),
        Some(vec![
            relay_core::OpenShellExecEnv {
                name: "NO_PROXY".into(),
                value: "127.0.0.1,localhost".into(),
            },
            relay_core::OpenShellExecEnv {
                name: "SSL_CERT_FILE".into(),
                value: "/sandbox/.aidlc/fixture/cert.pem".into(),
            },
            relay_core::OpenShellExecEnv {
                name: "SWM1465_FIXTURE_TOKEN".into(),
                value: "synthetic-only-token".into(),
            },
            relay_core::OpenShellExecEnv {
                name: "no_proxy".into(),
                value: "127.0.0.1,localhost".into(),
            },
        ])
    );
    assert_eq!(
        relay.openshell_client_profile(&handle).unwrap(),
        Some(relay_core::OpenShellClientProfile {
            executable: openshell_path
                .canonicalize()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            home: scratch.path().to_string_lossy().into_owned(),
            xdg_config_home: xdg_config.to_string_lossy().into_owned(),
            xdg_data_home: xdg_data.to_string_lossy().into_owned(),
            xdg_state_home: xdg_state.to_string_lossy().into_owned(),
        })
    );
    let token_artifact_path = handle_path.with_file_name("lead-handle.json.run-token");
    let token_artifact: serde_json::Value =
        serde_json::from_slice(&std::fs::read(token_artifact_path).unwrap()).unwrap();
    assert_eq!(
        token_artifact["client_profile"]["executable"],
        openshell_path
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .as_ref()
    );
    assert_eq!(
        token_artifact["client_profile"]["xdg_config_home"],
        xdg_config.to_string_lossy().as_ref()
    );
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
        codex_home: None,
        herdr_pane: None,
        place: Some(Place {
            workspace: "dev".into(),
            tab: "aidlc-sandbox".into(),
            herdr_ids: None,
        }),
        last_seen_ms: 1,
    };
    assert!(relay.register(&ordinary).is_err());
    assert_eq!(
        relay.openshell_recipient(&name).unwrap(),
        Some(handle.clone())
    );
    relay
        .send(&Message {
            from: name.clone(),
            to: Target::Agent(name.clone()),
            text: "old queue survives binding replacement".into(),
            sent_at_ms: 1,
            forwarded: false,
            assignment: None,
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
                codex_home: None,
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
    assert!(relay.retired_openshell_names().unwrap().contains(&name));
    assert_eq!(
        relay.openshell_recipient(&replacement_name).unwrap(),
        Some(replacement)
    );
    let changed_old_handle = OpenShellRecipient {
        sandbox_id: "changed-old-sandbox".into(),
        ..handle.clone()
    };
    let old_registration = Registration {
        name: name.clone(),
        machine: ordinary_machine.clone(),
        kind: relay_core::OPENSHELL_KIND.into(),
        session_id: Some(session),
        cwd: None,
        codex_home: None,
        herdr_pane: None,
        place: Some(Place {
            workspace: "dev".into(),
            tab: "aidlc-sandbox".into(),
            herdr_ids: None,
        }),
        last_seen_ms: 3,
    };
    assert!(
        relay
            .register_openshell(&old_registration, &changed_old_handle, &[])
            .is_err()
    );
    let reply = Message {
        from: replacement_name.clone(),
        to: Target::Agent(replacement_name.clone()),
        text: "correlated reply".into(),
        sent_at_ms: 2,
        forwarded: false,
        assignment: None,
    };
    let reply_key = "native-thread:batch-1:message-0";
    assert!(relay.send_once(&reply, reply_key).unwrap());
    assert!(!relay.send_once(&reply, reply_key).unwrap());
    let second_reply = Message {
        text: "correlated reply".into(),
        sent_at_ms: 2,
        ..reply
    };
    let second_reply_key = "native-thread:batch-2:message-0";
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
