// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! The Claude and Codex plugin hook manifests (FR-068).
#![expect(clippy::unwrap_used, reason = "test assertion failures")]

use ix_trace_rs::trace;
use serde_json::Value;

const CLAUDE: &str = include_str!("../../../plugins/claude/hooks/hooks.json");
const CODEX: &str = include_str!("../../../plugins/codex/hooks.json");

/// Every registered command of `manifest`, by event.
fn commands(manifest: &Value) -> Vec<(&str, &Value)> {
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
                    .map(move |hook| (event.as_str(), hook))
            })
        })
        .collect()
}

/// Each plugin registers the relay hook, and only it, for every event of the input list its
/// harness supports, with a timeout of at least the event's budget plus one second.
#[trace("FR-068-AC-13", "FR-068-AC-16")]
#[test]
fn each_plugin_registers_only_the_relay_hook_for_every_supported_event() {
    for (source, command, events) in [
        (
            CLAUDE,
            "agent-msg hook claude",
            vec![
                "Notification",
                "PostToolUse",
                "PreToolUse",
                "SessionEnd",
                "SessionStart",
                "Stop",
                "UserPromptSubmit",
            ],
        ),
        (
            CODEX,
            "agent-msg hook codex",
            vec![
                "PostToolUse",
                "PreToolUse",
                "SessionStart",
                "Stop",
                "UserPromptSubmit",
            ],
        ),
    ] {
        let manifest: Value = serde_json::from_str(source).unwrap();
        let mut hooks = commands(&manifest);
        hooks.sort_by_key(|(event, _)| *event);
        assert_eq!(
            hooks.iter().map(|(event, _)| *event).collect::<Vec<_>>(),
            events,
            "{command}: one hook per supported event"
        );
        for (event, hook) in hooks {
            assert_eq!(hook["type"], "command", "{event}");
            assert_eq!(
                hook["command"], command,
                "{event}: nothing but the relay hook"
            );
            let floor = if event == "SessionStart" { 5 } else { 2 };
            assert!(hook["timeout"].as_u64().unwrap() >= floor, "{event}");
        }
    }
}
