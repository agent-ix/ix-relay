//! CLI contract checks for the managed evidence-only hook.

use std::process::Command;

use ix_trace_rs::trace;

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
