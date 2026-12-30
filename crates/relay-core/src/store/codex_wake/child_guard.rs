// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Agent-IX

use std::{collections::BTreeMap, fmt};

use super::{Relay, Result, WorkBinding, revision_key};
use crate::{Address, LaneScope, ScopeRefKind, SessionId, scope};
use ix_trace_rs::implements;
use redis::Commands;
use relay_work_wire::AssignmentEpochs;
use serde::{
    Deserialize, Deserializer,
    de::{self, IgnoredAny, MapAccess, Visitor},
};

const MAX_JOURNAL_BYTES: usize = 2 * 1024 * 1024;
// The whole scope can contain 50 labels plus a description and writer. Allow
// for JSON escaping of each bounded field as well as the structural bytes.
const MAX_SCOPE_BYTES: usize = 128 * 1024;
// There are at most 50 bounded ASCII ticket IDs and one i64 per ticket.
const MAX_EPOCH_BYTES: usize = 16 * 1024;
// Decimal u64 scope revision.
const MAX_REVISION_BYTES: usize = 20;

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

#[derive(Deserialize)]
struct GuardedEpochs {
    revision: String,
    set_at_ms: i64,
    #[serde(deserialize_with = "unique_epochs")]
    tickets: BTreeMap<String, i64>,
}

fn unique_epochs<'de, D>(decoder: D) -> std::result::Result<BTreeMap<String, i64>, D::Error>
where
    D: Deserializer<'de>,
{
    struct UniqueEpochs;

    impl<'de> Visitor<'de> for UniqueEpochs {
        type Value = BTreeMap<String, i64>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a bounded map of unique canonical ticket IDs to assignment epochs")
        }

        fn visit_map<A: MapAccess<'de>>(
            self,
            mut map: A,
        ) -> std::result::Result<Self::Value, A::Error> {
            let mut tickets = BTreeMap::new();
            while let Some((id, epoch)) = map.next_entry::<String, i64>()? {
                if tickets.len() == scope::MAX_SCOPE_REFS || !scope::is_ticket_id(&id) {
                    return Err(de::Error::custom("invalid guarded assignment ticket set"));
                }
                if tickets.insert(id, epoch).is_some() {
                    return Err(de::Error::custom("duplicate guarded assignment ticket"));
                }
            }
            Ok(tickets)
        }
    }

    decoder.deserialize_map(UniqueEpochs)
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
            if !relay.current_guarded_assignment(&lane, guard.scope)? {
                return Ok(refused);
            }
            operation(relay)
        })
    }

    /// Resolve and read the assignment under the existing scope hash watches.
    fn current_guarded_assignment(
        &mut self,
        lane: &Address,
        expected: &AssignmentEpochs,
    ) -> Result<bool> {
        let scope_key = self.keys.lane_scope_key();
        let fields: Vec<String> = self.conn.hkeys(&scope_key)?;
        let mut matches = fields.iter().filter(|field| {
            crate::assignment::lane_address(field).is_ok_and(|address| address == *lane)
        });
        let Some(field) = matches.next() else {
            return Ok(false);
        };
        if matches.next().is_some() {
            return Ok(false);
        }

        let Some(scope) = self.bounded_assignment_field(&scope_key, field, MAX_SCOPE_BYTES)? else {
            return Ok(false);
        };
        let Ok(current) = serde_json::from_slice::<LaneScope>(&scope) else {
            return Ok(false);
        };
        if current.set_at_ms != expected.set_at_ms
            || scope::validate_lane_scope(&current).is_err()
            || current.refs.len() != expected.tickets.len()
            || !current.refs.iter().all(|reference| {
                reference.kind == ScopeRefKind::Ticket
                    && expected.tickets.contains_key(&reference.id)
            })
        {
            return Ok(false);
        }

        let versions = self.keys.scope_versions_key();
        let revision = revision_key(field);
        if self
            .bounded_assignment_field(&versions, &revision, MAX_REVISION_BYTES)?
            .as_deref()
            != Some(expected.revision.as_bytes())
        {
            return Ok(false);
        }
        let epochs = self.bounded_assignment_field(
            &versions,
            &format!("epoch:{revision}"),
            MAX_EPOCH_BYTES,
        )?;
        Ok(epochs.is_some_and(|raw| {
            serde_json::from_slice::<GuardedEpochs>(&raw).is_ok_and(|epochs| {
                epochs.revision == expected.revision
                    && epochs.set_at_ms == expected.set_at_ms
                    && epochs.tickets == expected.tickets
            })
        }))
    }

    fn bounded_assignment_field(
        &mut self,
        key: &str,
        field: &str,
        max_bytes: usize,
    ) -> Result<Option<Vec<u8>>> {
        let len: usize = redis::cmd("HSTRLEN")
            .arg(key)
            .arg(field)
            .query(&mut self.conn)?;
        if !(1..=max_bytes).contains(&len) {
            return Ok(None);
        }
        // The field can change after HSTRLEN. Recheck before decoding; WATCH
        // still rejects any intervening write even if it restores the old bytes.
        let raw: Option<Vec<u8>> = self.conn.hget(key, field)?;
        Ok(raw.filter(|raw| (1..=max_bytes).contains(&raw.len())))
    }
}

fn valid_cut(guard: &CodexWakeChildGuard<'_>, program: &str, recipient: &WorkBinding) -> bool {
    if guard.journal_json.len() > MAX_JOURNAL_BYTES
        || !crate::program::is_program_name(program)
        || recipient.kind != "codex"
        || !(1..=scope::MAX_SCOPE_REFS).contains(&guard.scope.tickets.len())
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
