// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Plugin hook contracts for local lane-event emission (ix-board FR-052).
#![expect(clippy::unwrap_used, reason = "test assertion failures")]

use std::{
    fs,
    process::{Command, Stdio},
};

use ix_trace_rs::trace;
use serde_json::Value;

const CLAUDE: &str = include_str!("../../../plugins/claude/hooks/hooks.json");
const CODEX: &str = include_str!("../../../plugins/codex/hooks.json");

// Hand-written upstream payloads: prompt/tool contents must pass through stdin,
// never be interpolated into the command. Names follow ix-board's FR-052 schema.
const FIXTURES: [(&str, &str); 6] = [
    (
        "UserPromptSubmit",
        r#"{"hook_event_name":"UserPromptSubmit","session_id":"session-a","prompt":"a prompt"}"#,
    ),
    (
        "PreToolUse",
        r#"{"hook_event_name":"PreToolUse","session_id":"session-a","tool_name":"Bash"}"#,
    ),
    (
        "PostToolUse",
        r#"{"hook_event_name":"PostToolUse","session_id":"session-a","tool_name":"Bash"}"#,
    ),
    (
        "SubagentStop",
        r#"{"hook_event_name":"SubagentStop","session_id":"session-a","agent_id":"child-a"}"#,
    ),
    (
        "Stop",
        r#"{"hook_event_name":"Stop","session_id":"session-a"}"#,
    ),
    (
        "Notification",
        r#"{"hook_event_name":"Notification","session_id":"session-a","notification_type":"permission_prompt"}"#,
    ),
];

fn lane_hooks(manifest: &Value) -> Vec<(&str, &Value)> {
    manifest["hooks"]
        .as_object()
        .unwrap()
        .iter()
        .flat_map(|(event, groups)| {
            groups.as_array().unwrap().iter().flat_map(move |group| {
                group["hooks"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(move |hook| {
                        hook["command"]
                            .as_str()
                            .unwrap()
                            .contains("lane-event")
                            .then_some((event.as_str(), hook))
                    })
            })
        })
        .collect()
}

/// Provenance: SWM-466; event normalization belongs to ix-board FR-052.
#[trace("FR-068-AC-16")]
#[test]
fn plugin_lane_hooks_cover_supported_events_and_fail_silently() {
    for (source, expected) in [
        (
            CLAUDE,
            vec![
                "Notification",
                "PostToolUse",
                "PreToolUse",
                "Stop",
                "SubagentStop",
                "UserPromptSubmit",
            ],
        ),
        (CODEX, vec!["PostToolUse", "Stop", "UserPromptSubmit"]),
    ] {
        let manifest: Value = serde_json::from_str(source).unwrap();
        let hooks = lane_hooks(&manifest);
        assert_eq!(
            hooks.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
            expected
        );
        // Real executables at the external CLI boundary: false rejects every
        // call; tee records stdin into files named after the two CLI arguments.
        for mode in ["missing", "failure", "capture"] {
            let bin = tempfile::tempdir().unwrap();
            match mode {
                "failure" => {
                    std::os::unix::fs::symlink("/usr/bin/false", bin.path().join("ix-board"))
                        .unwrap()
                }
                "capture" => {
                    std::os::unix::fs::symlink("/usr/bin/tee", bin.path().join("ix-board")).unwrap()
                }
                _ => (),
            }
            for (event, hook) in &hooks {
                assert_eq!(hook["type"], "command");
                assert_eq!(hook["timeout"], 2);
                let (_, input) = FIXTURES.iter().find(|(name, _)| name == event).unwrap();
                let input_path = bin.path().join("input.json");
                fs::write(&input_path, input).unwrap();
                let output = Command::new("/bin/sh")
                    .args(["-c", hook["command"].as_str().unwrap()])
                    .env_clear()
                    .env("PATH", bin.path())
                    .env("HOME", bin.path())
                    .current_dir(bin.path())
                    .stdin(Stdio::from(fs::File::open(input_path).unwrap()))
                    .output()
                    .unwrap();
                assert_eq!(output.status.code(), Some(0), "{event}, mode={mode}");
                assert!(output.stdout.is_empty(), "{event}: stdout must be silent");
                assert!(output.stderr.is_empty(), "{event}: stderr must be silent");
                if mode == "capture" {
                    for argument in ["lane-event", "emit"] {
                        assert_eq!(
                            fs::read_to_string(bin.path().join(argument)).unwrap(),
                            *input
                        );
                    }
                }
            }
        }
        // Lane telemetry is a separate hook: existing relay commands retain
        // their stdin and Stop blocking behavior.
        for event in ["SessionStart", "PostToolUse", "UserPromptSubmit", "Stop"] {
            let command = if source == CLAUDE {
                "agent-msg hook claude"
            } else {
                "agent-msg hook codex"
            };
            assert!(
                manifest["hooks"][event]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|group| {
                        group["hooks"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|hook| hook["command"] == command)
                    }),
                "{event}: relay hook preserved"
            );
        }
    }
}
