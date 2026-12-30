// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Agent-IX

use super::{Relay, Result, WorkBinding, revision_key};
use crate::SessionId;
use ix_trace_rs::implements;
use redis::Commands;
use relay_work_wire::AssignmentEpochs;
use serde::{Deserialize, de::IgnoredAny};

const MAX_JOURNAL_BYTES: usize = 2 * 1024 * 1024;

/// The exact protected child journal and assignment Board verified for this wake.
/// Board interprets the journal. Relay only accepts version 2 for the wake's
/// parent thread and compares the same bytes and assignment at commit.
#[derive(Clone, Copy)]
pub struct CodexWakeChildGuard<'a> {
    /// Exact bytes read from the protected journal.
    pub journal_json: &'a str,
    /// Current lane revision and complete per-ticket assignment epochs.
    pub scope: &'a AssignmentEpochs,
}

#[derive(Deserialize)]
struct Journal {
    schema: u64,
    revision: u64,
    coverage: Coverage,
    #[serde(rename = "attempts")]
    _attempts: Vec<IgnoredAny>,
    #[serde(rename = "children")]
    _children: Vec<IgnoredAny>,
}

#[derive(Deserialize)]
struct Coverage {
    program: String,
    binding: Parent,
}

#[derive(Deserialize)]
struct Parent {
    address: String,
    session: SessionId,
}

impl Relay {
    /// Run the existing wake transaction with the Board journal added to its
    /// WATCH set. The caller supplies the same lane-scope and revision watches
    /// as for an ordinary wake. The operation must use that connection for EXEC.
    #[implements("FR-078-AC-14")]
    pub(super) fn watched_child_wake<T>(
        &mut self,
        mut keys: Vec<String>,
        program: &str,
        recipient: &WorkBinding,
        guard: Option<CodexWakeChildGuard<'_>>,
        refused: T,
        operation: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        let Some(guard) = guard else {
            return self.watched_handoff(&keys, operation);
        };
        if !valid_cut(&guard, program, recipient) {
            return Ok(refused);
        }
        let lane = crate::assignment::lane_address(&recipient.address)?;
        let journal_key = self
            .keys
            .declared_child_journal_key(program, &lane, &recipient.session);
        keys.push(journal_key.clone());
        self.watched_handoff(&keys, |relay| {
            // GETRANGE has an inclusive end. One extra byte makes an oversized
            // stored journal differ without reading its unbounded contents.
            let stored: Vec<u8> = redis::cmd("GETRANGE")
                .arg(&journal_key)
                .arg(0)
                .arg(guard.journal_json.len())
                .query(&mut relay.conn)?;
            if stored != guard.journal_json.as_bytes() {
                return Ok(refused);
            }
            let lane = relay.scope_lane(&recipient.address)?;
            let raw: Option<Vec<u8>> = relay.conn.hget(
                relay.keys.scope_versions_key(),
                format!("epoch:{}", revision_key(&lane)),
            )?;
            let epochs = raw
                .as_deref()
                .and_then(|raw| serde_json::from_slice::<AssignmentEpochs>(raw).ok());
            if epochs.as_ref() != Some(guard.scope) {
                return Ok(refused);
            }
            operation(relay)
        })
    }
}

fn valid_cut(guard: &CodexWakeChildGuard<'_>, program: &str, recipient: &WorkBinding) -> bool {
    if guard.journal_json.len() > MAX_JOURNAL_BYTES
        || !crate::program::is_program_name(program)
        || recipient.kind != "codex"
    {
        return false;
    }
    serde_json::from_str::<Journal>(guard.journal_json).is_ok_and(|journal| {
        journal.schema == 2
            && journal.revision > 0
            && journal.coverage.program == program
            && journal
                .coverage
                .binding
                .address
                .eq_ignore_ascii_case(&recipient.address)
            && journal.coverage.binding.session == recipient.session
    })
}
