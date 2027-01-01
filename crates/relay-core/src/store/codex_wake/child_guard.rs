// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Agent-IX

use std::{collections::BTreeMap, fmt};

use super::{Relay, Result, WorkBinding, revision_key};
use crate::{Address, LaneScope, ScopeRefKind, scope};
use ix_trace_rs::implements;
use redis::Commands;
use relay_work_wire::{AssignmentEpochs, Binding};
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
#[serde(deny_unknown_fields)]
struct Journal {
    schema: u64,
    revision: u64,
    coverage: Coverage,
    #[serde(rename = "calls")]
    _calls: Vec<IgnoredAny>,
    #[serde(default, rename = "repairs")]
    _repairs: Vec<IgnoredAny>,
    #[serde(default, rename = "conflicting")]
    _conflicting: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Coverage {
    program: String,
    binding: Binding,
    #[serde(rename = "hook_digest")]
    _hook_digest: String,
    #[serde(rename = "established_at_ms")]
    _established_at_ms: i64,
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

#[implements("FR-078-AC-14")]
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
            && journal.coverage.binding.session == recipient.session.as_str()
    })
}

#[cfg(test)]
mod tests {
    use ix_trace_rs::trace;
    use serde_json::{Value, json};

    use super::*;

    type TestResult<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

    fn fixture() -> TestResult<(Value, WorkBinding, AssignmentEpochs)> {
        let binding = Binding {
            machine: "titan".into(),
            pane: "w1:p1".into(),
            session: "01a2b3c4-d5e6-47f8-9012-3456789abcdf".into(),
            process_id: 7,
            kind: "codex".into(),
            address: "titan:factory:fixture".into(),
        };
        let recipient = serde_json::from_value(serde_json::to_value(&binding)?)?;
        let scope = AssignmentEpochs {
            revision: "1".into(),
            set_at_ms: 1,
            tickets: [("SWM-1389".into(), 1)].into(),
        };
        let journal = json!({"schema":2,"revision":1,
            "coverage":{"program":"FACTORY","binding":binding,"hook_digest":"a".repeat(64),"established_at_ms":1},
            "calls":[],"repairs":[],"conflicting":false});
        Ok((journal, recipient, scope))
    }

    fn remove(journal: &mut Value, field: &str) -> TestResult {
        let object = journal
            .as_object_mut()
            .ok_or("fixture journal is not an object")?;
        assert!(object.remove(field).is_some(), "fixture omitted {field}");
        Ok(())
    }

    fn accepts(journal: &Value, recipient: &WorkBinding, scope: &AssignmentEpochs) -> bool {
        valid_cut(
            &CodexWakeChildGuard {
                journal_json: &journal.to_string(),
                scope,
            },
            "FACTORY",
            recipient,
        )
    }

    #[test]
    #[trace("FR-078-AC-14")]
    fn paired_frame_accepts_shared_binding_and_producer_defaults() -> TestResult {
        let (mut journal, recipient, scope) = fixture()?;
        assert!(accepts(&journal, &recipient, &scope));
        remove(&mut journal, "repairs")?;
        remove(&mut journal, "conflicting")?;
        assert!(accepts(&journal, &recipient, &scope));
        journal["revision"] = json!(2);
        journal["repairs"] = json!([{"schema":1,
            "parent":{"program":"FACTORY","binding":journal["coverage"]["binding"],"assignment":scope},
            "child_id":"aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa","kind":"delivery","tickets":["SWM-1389"],
            "source":"declared_repair","call":null,"envelope_sha256":"b".repeat(64),"committed_at_ms":2}]);
        assert!(accepts(&journal, &recipient, &scope));
        Ok(())
    }

    #[test]
    #[trace("FR-078-AC-14")]
    fn pending_and_recovered_receipts_are_opaque_wire_evidence() -> TestResult {
        let (mut journal, recipient, scope) = fixture()?;
        let observation = json!({"outcome":{"outcome":"spawned","child":"aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"},"observed_at_ms":3});
        let parent = json!({"program":"FACTORY","binding":journal["coverage"]["binding"],"assignment":scope});
        for recovered in [false, true] {
            journal["revision"] = json!(if recovered { 4 } else { 3 });
            journal["calls"] = json!([{"parent":parent,
                "call":{"session_id":recipient.session,"turn_id":"turn-1","tool_use_id":"spawn-1"},
                "operation":{"operation":"spawn","dispatch":{"kind":"delivery","tickets":["SWM-1389"]},"envelope_digest":"b".repeat(64)},
                "reserved_at_ms":2,"result":if recovered { observation.clone() } else { Value::Null },
                "process_generation":7,"provider_outcome":observation,"recovered":recovered}]);
            // Frame acceptance supplies neither a Board occupancy result nor an effect.
            assert!(accepts(&journal, &recipient, &scope));
        }
        Ok(())
    }

    #[test]
    #[trace("FR-078-AC-14")]
    fn paired_frame_refuses_legacy_malformed_and_wrong_parent_headers() -> TestResult {
        let (journal, recipient, scope) = fixture()?;
        let mut invalid = Vec::new();
        for (field, value) in [
            ("schema", json!(3)),
            ("revision", json!(0)),
            ("calls", Value::Null),
            ("repairs", Value::Null),
            ("conflicting", json!("false")),
        ] {
            let mut changed = journal.clone();
            changed[field] = value;
            invalid.push(changed);
        }
        for (field, value) in [
            ("program", json!("OTHER")),
            ("hook_digest", json!(3)),
            ("established_at_ms", json!("one")),
        ] {
            let mut changed = journal.clone();
            changed["coverage"][field] = value;
            invalid.push(changed);
        }
        for (field, value) in [
            ("address", json!("titan:factory:foreign")),
            ("session", json!("another-thread")),
            ("process_id", json!(-1)),
        ] {
            let mut changed = journal.clone();
            changed["coverage"]["binding"][field] = value;
            invalid.push(changed);
        }
        for field in ["calls", "coverage"] {
            let mut changed = journal.clone();
            remove(&mut changed, field)?;
            invalid.push(changed);
        }
        let mut legacy = journal.clone();
        remove(&mut legacy, "calls")?;
        legacy["attempts"] = json!([]);
        legacy["children"] = json!([]);
        invalid.push(legacy);
        let mut ambiguous = journal.clone();
        ambiguous["attempts"] = json!([]);
        invalid.push(ambiguous);
        let mut wrong_binding = journal.clone();
        wrong_binding["coverage"]["binding"]["unknown"] = json!(true);
        invalid.push(wrong_binding);
        for changed in invalid {
            assert!(
                !accepts(&changed, &recipient, &scope),
                "invalid frame accepted: {changed}"
            );
        }
        let encoded = journal.to_string();
        let duplicate = encoded.replacen("\"revision\":1", "\"revision\":1,\"revision\":1", 1);
        assert_ne!(duplicate, encoded);
        for raw in [
            duplicate,
            "{partial".into(),
            format!("{}{}", " ".repeat(MAX_JOURNAL_BYTES), encoded),
        ] {
            assert!(!valid_cut(
                &CodexWakeChildGuard {
                    journal_json: &raw,
                    scope: &scope
                },
                "FACTORY",
                &recipient
            ));
        }
        Ok(())
    }

    #[test]
    #[trace("FR-078-AC-8", "FR-078-AC-14")]
    fn original_coverage_pid_does_not_replace_successor_identity_guards() -> TestResult {
        let (journal, mut successor, scope) = fixture()?;
        successor.process_id += 1;
        assert!(accepts(&journal, &successor, &scope));
        successor.session = "another-thread".parse()?;
        assert!(!accepts(&journal, &successor, &scope));
        Ok(())
    }
}
