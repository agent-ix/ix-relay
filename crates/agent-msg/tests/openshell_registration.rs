//! Registers a managed OpenShell lead from the handle SPAWN writes.
#![expect(
    clippy::unwrap_used,
    reason = "test code: a failed unwrap is the failure signal"
)]

mod support;

use std::time::Duration;

use relay_core::{AgentName, OpenShellRecipient, Relay};
use support::{Scratch, base_cmd, run};

#[test]
fn spawn_handle_registers_a_native_recipient_at_its_verified_lane() {
    let Some(url) = std::env::var("IX_RELAY_TEST_URL").ok() else {
        eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
        return;
    };
    let scratch = Scratch::new("ix-relay-openshell-handle-");
    let handle_path = scratch.path().join("lead-handle.json");
    let handle = OpenShellRecipient {
        gateway: "swm1363-b".into(),
        workspace: "default".into(),
        sandbox_name: "swm1458-assigned".into(),
        sandbox_id: "sandbox-id".into(),
        thread_id: "01a2c006-b93d-7671-b427-f0970a5fc1c3".into(),
        lane: "titan:dev:aidlc-sandbox".into(),
    };
    std::fs::write(&handle_path, serde_json::to_vec(&handle).unwrap()).unwrap();

    let prefix = format!("test:{}:openshell-register:", std::process::id());
    let run_result = run(
        base_cmd(
            &[
                "register",
                "--kind",
                relay_core::OPENSHELL_KIND,
                "--openshell-handle",
                handle_path.to_str().unwrap(),
            ],
            None,
        )
        .env("IX_RELAY_URL", &url)
        .env("IX_RELAY_PREFIX", &prefix),
        "",
    );
    assert_eq!(run_result.status, 0, "{}", run_result.stderr);
    assert_eq!(
        run_result.stdout.trim(),
        "registered titan:dev:aidlc-sandbox"
    );

    let mut relay = Relay::connect(&url, Duration::from_secs(2))
        .unwrap()
        .with_prefix(prefix);
    let session = handle.thread_id.parse().unwrap();
    let name = AgentName::for_session(&"titan".parse().unwrap(), &session);
    assert_eq!(relay.openshell_recipient(&name).unwrap(), Some(handle));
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
