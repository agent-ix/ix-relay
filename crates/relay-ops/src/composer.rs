// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Read-only recipient composer evidence, separate from transport acknowledgments.

use crate::find::AgentGetResult as AgentGet;
use ix_trace_rs::implements;
use relay_core::{MachineName, Registration};
use serde::Serialize;
use std::time::{Duration, Instant};

/// Current recipient-level input evidence; it never attributes unseen input to a message ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecipientInput {
    /// The recipient uses another harness.
    NotCodex,
    /// The verified live pane shows queued follow-up inputs.
    QueuedFollowup,
    /// No queued editor is visible; this is not proof that any message was consumed.
    NoQueuedFollowup,
    /// The pane/session or source could not be verified.
    Unknown,
}

/// Inspect the pane only between two reads verifying the same genuine session.
/// Every call shares one total timeout; no pane text is retained or returned.
#[implements("FR-041-AC-7")]
pub fn observe<R: herdr_cli::ProcessRunner>(
    runner: &R,
    reg: &Registration,
    local: &MachineName,
    bound: Duration,
) -> RecipientInput {
    if !reg.kind.eq_ignore_ascii_case("codex") {
        return RecipientInput::NotCodex;
    }
    if reg.full_address().is_none() || bound.is_zero() {
        return RecipientInput::Unknown;
    }
    let (Some(pane), Some(session)) = (reg.herdr_pane.as_ref(), reg.session_id.as_ref()) else {
        return RecipientInput::Unknown;
    };
    let mut prefix = Vec::new();
    if reg.machine != *local {
        prefix.extend(["--machine", reg.machine.as_str()]);
    }
    let mut get_args = prefix.clone();
    get_args.extend(["agent", "get", pane.as_str()]);
    let verified = |agent: &AgentGet| {
        agent.agent.pane_id.as_ref() == Some(pane)
            && agent
                .agent
                .agent_session
                .as_ref()
                .and_then(|value| value.session_id())
                .as_ref()
                == Some(session)
    };
    let began = Instant::now();
    let Ok(before) = herdr_cli::call::<AgentGet>(runner, "herdr", &get_args, bound) else {
        return RecipientInput::Unknown;
    };
    if !verified(&before) {
        return RecipientInput::Unknown;
    }
    let mut read_args = prefix;
    read_args.extend(["pane", "read", pane.as_str(), "--lines", "80"]);
    let remaining = bound.saturating_sub(began.elapsed());
    if remaining.is_zero() {
        return RecipientInput::Unknown;
    }
    let Ok(tail) = runner.run("herdr", &read_args, remaining) else {
        return RecipientInput::Unknown;
    };
    if !tail.success || tail.stdout.len() > 16 * 1024 {
        return RecipientInput::Unknown;
    }
    let remaining = bound.saturating_sub(began.elapsed());
    if remaining.is_zero() {
        return RecipientInput::Unknown;
    }
    let Ok(after) = herdr_cli::call::<AgentGet>(runner, "herdr", &get_args, remaining) else {
        return RecipientInput::Unknown;
    };
    if !verified(&after) {
        return RecipientInput::Unknown;
    }
    let Ok(tail) = std::str::from_utf8(&tail.stdout) else {
        return RecipientInput::Unknown;
    };
    if relay_core::activity::codex_followup_queued(tail) {
        RecipientInput::QueuedFollowup
    } else if tail.trim_end().ends_with('›')
        && !tail.contains("Queued follow-up inputs")
        && !tail.contains("edit last queued message")
    {
        RecipientInput::NoQueuedFollowup
    } else {
        RecipientInput::Unknown
    }
}
