// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Program documents (FR-077): one hash per program and an index of names.

use std::collections::BTreeMap;

use ix_trace_rs::implements;
use redis::Commands;

use super::{Relay, Result};
use crate::{
    error::Error,
    program::{
        ProgramDoc, ProgramDocError, ProgramDocReadError, decode_program_record, is_program_name,
        validate_program_write,
    },
};

/// Creates or compare-and-sets one program document.
/// KEYS: 1 document, 2 name index, 3 coordination stream. ARGV: 1 name, 2 expected revision
/// (empty to create), 3 body JSON, 4 updated_by, 5 active approval fields.
/// Replies `{0, revision, at_ms}` when written; `{-1, current, 0}` exists; `{-2, 0, 0}` not
/// found; `{-3, current, 0}` revision mismatch.
const PUT_PROGRAM: &str = concat!(
    include_str!("lua/coord.lua"),
    r"
local current = redis.call('HGET', KEYS[1], 'revision')
local rev
if ARGV[2] == '' then
  if current then return {-1, tonumber(current) or -1, 0} end
  rev = 1
else
  if not current then return {-2, 0, 0} end
  if current ~= ARGV[2] then return {-3, tonumber(current) or -1, 0} end
  rev = tonumber(current) + 1
end
local t = redis.call('TIME')
local ms = tonumber(t[1]) * 1000 + math.floor(tonumber(t[2]) / 1000)
redis.call('HSET', KEYS[1], 'body', ARGV[3], 'revision', string.format('%d', rev),
  'updated_by', ARGV[4], 'updated_at_ms', string.format('%d', ms))
redis.call('SADD', KEYS[2], ARGV[1])
-- Retain spent tickets only for live, immutable approval IDs.
local keep = cjson.decode(ARGV[5])
for _, field in ipairs(redis.call('HKEYS', KEYS[1])) do
  if string.sub(field, 1, 6) == 'spent:' and not keep[field] then
    redis.call('HDEL', KEYS[1], field)
  end
end
invalidate(KEYS[3], 'program', '', ARGV[1], 'set', string.format('%d', rev))
return {0, rev, ms}
"
);

/// Deletes one program document at the expected revision.
/// KEYS: 1 document, 2 name index, 3 coordination stream. ARGV: 1 name, 2 expected revision.
/// Replies `{1, 0}` deleted; `{0, 0}` absent; `{-3, current}` revision mismatch.
const DELETE_PROGRAM: &str = concat!(
    include_str!("lua/coord.lua"),
    r"
local current = redis.call('HGET', KEYS[1], 'revision')
if not current then
  redis.call('SREM', KEYS[2], ARGV[1])
  return {0, 0}
end
if current ~= ARGV[2] then return {-3, tonumber(current) or -1} end
redis.call('DEL', KEYS[1])
redis.call('SREM', KEYS[2], ARGV[1])
invalidate(KEYS[3], 'program', '', ARGV[1], 'delete', ARGV[2])
return {1, 0}
"
);

/// Removes one program record only while its fields equal the ones the caller read, or an
/// index name whose record is gone.
/// KEYS: 1 the document hash, 2 the name index. ARGV: 1 name, then the field/value pairs read.
/// Replies 2 removed the record; 1 removed only the index name; 0 nothing to remove; -1 the
/// record differs from the one read.
const DELETE_UNDECODABLE_PROGRAM: &str = r"
local now = redis.call('HGETALL', KEYS[1])
if #now ~= #ARGV - 1 then return -1 end
if #now == 0 then return redis.call('SREM', KEYS[2], ARGV[1]) end
local seen = {}
for i = 1, #now, 2 do seen[now[i]] = now[i + 1] end
for i = 2, #ARGV, 2 do
  if seen[ARGV[i]] ~= ARGV[i + 1] then return -1 end
end
redis.call('DEL', KEYS[1])
redis.call('SREM', KEYS[2], ARGV[1])
return 2
";

fn revision(reply: i64) -> u64 {
    u64::try_from(reply).unwrap_or(0)
}

impl Relay {
    /// One program's stored record, as its hash fields; empty when there is none.
    fn program_record(&mut self, name: &str) -> Result<BTreeMap<Vec<u8>, Vec<u8>>> {
        Ok(self.conn.hgetall(self.keys.program_doc_key(name))?)
    }

    /// One program's document, if it has one. Changes nothing.
    ///
    /// # Errors
    /// [`ProgramDocError::InvalidName`]; [`Error::ProgramDocRead`] for a stored record that
    /// does not decode; Redis failures.
    #[implements("FR-077-AC-1")]
    pub fn program_doc(&mut self, name: &str) -> Result<Option<ProgramDoc>> {
        if !is_program_name(name) {
            return Err(ProgramDocError::InvalidName.into());
        }
        match decode_program_record(name, &self.program_record(name)?) {
            Ok(doc) => Ok(Some(doc)),
            Err(ProgramDocReadError::Missing) => Ok(None),
            Err(source) => Err(Error::ProgramDocRead {
                name: name.to_owned(),
                source,
            }),
        }
    }

    /// The name of every program that has a document, from the index, sorted. Reads no
    /// document. Changes nothing.
    ///
    /// # Errors
    /// Redis failures.
    #[implements("FR-077-AC-7")]
    pub fn program_names(&mut self) -> Result<Vec<String>> {
        let mut names: Vec<String> = self.conn.smembers(self.keys.program_index_key())?;
        names.sort();
        Ok(names)
    }

    /// Every indexed program with its own read result, sorted by name: a record that does
    /// not decode, an index name with no record and an index name that is not a program name
    /// each fail alone. Changes nothing.
    ///
    /// # Errors
    /// Redis failures only.
    #[implements("FR-077-AC-7")]
    pub fn program_doc_results(
        &mut self,
    ) -> Result<Vec<(String, std::result::Result<ProgramDoc, ProgramDocReadError>)>> {
        let names = self.program_names()?;
        let mut results = Vec::with_capacity(names.len());
        for name in names {
            let result = if is_program_name(&name) {
                decode_program_record(&name, &self.program_record(&name)?)
            } else {
                Err(ProgramDocReadError::InvalidName)
            };
            results.push((name, result));
        }
        Ok(results)
    }

    /// Every program document, sorted by name. Changes nothing.
    ///
    /// # Errors
    /// [`Error::ProgramDocRead`] for the first stored record that does not decode (see
    /// [`Relay::program_doc_results`] to read the others), and Redis failures.
    #[implements("FR-077-AC-5")]
    pub fn program_docs(&mut self) -> Result<Vec<ProgramDoc>> {
        let mut docs = Vec::new();
        for (name, result) in self.program_doc_results()? {
            match result {
                Ok(doc) => docs.push(doc),
                Err(ProgramDocReadError::Missing | ProgramDocReadError::InvalidName) => {}
                Err(source) => return Err(Error::ProgramDocRead { name, source }),
            }
        }
        Ok(docs)
    }

    /// Creates a program document (`expected_revision` `None`) at revision 1, or replaces one
    /// whose current revision is `expected_revision` at the next revision. The check and the
    /// write are one atomic step. The relay stamps `updated_at_ms`; `updated_by` is stored
    /// as given and `body` as its JSON serialization, which reads back equal to `body`.
    /// Returns the document as stored.
    ///
    /// # Errors
    /// [`ProgramDocError`] with nothing written: a bad name, body or writer, a body over
    /// [`crate::program::MAX_PROGRAM_DOC_BYTES`], [`ProgramDocError::Exists`] for a create of
    /// a present name, [`ProgramDocError::NotFound`] or
    /// [`ProgramDocError::RevisionMismatch`] for a replace; Redis failures.
    #[implements(
        "FR-077-AC-1",
        "FR-077-AC-2",
        "FR-077-AC-3",
        "FR-077-AC-6",
        "FR-079-AC-2",
        "FR-079-AC-4"
    )]
    pub fn put_program_doc(
        &mut self,
        name: &str,
        expected_revision: Option<u64>,
        body: &serde_json::Value,
        updated_by: &str,
    ) -> Result<ProgramDoc> {
        let text = validate_program_write(name, body, updated_by)?;
        let keep: BTreeMap<_, _> = body
            .pointer("/automation/queues")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|q| q["approval_id"].as_str())
            .map(|id| (format!("spent:{id}"), true))
            .collect();
        let (status, rev, at_ms): (i64, i64, i64) = redis::Script::new(PUT_PROGRAM)
            .key(self.keys.program_doc_key(name))
            .key(self.keys.program_index_key())
            .key(self.keys.coord_events_key())
            .arg(name)
            .arg(expected_revision.map_or_else(String::new, |r| r.to_string()))
            .arg(&text)
            .arg(updated_by)
            .arg(super::encode(&keep))
            .invoke(&mut self.conn)?;
        match status {
            0 => Ok(ProgramDoc {
                name: name.to_owned(),
                revision: revision(rev),
                body: body.clone(),
                updated_by: updated_by.to_owned(),
                updated_at_ms: at_ms,
            }),
            -1 => Err(ProgramDocError::Exists.into()),
            -2 => Err(ProgramDocError::NotFound.into()),
            _ => Err(ProgramDocError::RevisionMismatch {
                current: revision(rev),
            }
            .into()),
        }
    }

    /// Removes a program document whose current revision is `expected_revision`; returns
    /// `false` when the program has no document.
    ///
    /// # Errors
    /// [`ProgramDocError::InvalidName`]; [`ProgramDocError::RevisionMismatch`] with nothing
    /// removed; Redis failures.
    #[implements("FR-077-AC-4", "FR-079-AC-2")]
    pub fn delete_program_doc(&mut self, name: &str, expected_revision: u64) -> Result<bool> {
        if !is_program_name(name) {
            return Err(ProgramDocError::InvalidName.into());
        }
        let (status, current): (i64, i64) = redis::Script::new(DELETE_PROGRAM)
            .key(self.keys.program_doc_key(name))
            .key(self.keys.program_index_key())
            .key(self.keys.coord_events_key())
            .arg(name)
            .arg(expected_revision.to_string())
            .invoke(&mut self.conn)?;
        match status {
            1 => Ok(true),
            0 => Ok(false),
            _ => Err(ProgramDocError::RevisionMismatch {
                current: revision(current),
            }
            .into()),
        }
    }

    /// Removes a program record that does not decode as a [`ProgramDoc`], or an index name
    /// with no record; returns whether anything was removed. The record is read, checked here,
    /// and removed only if every field still holds the value read, so a valid record is never
    /// removed without its revision.
    ///
    /// # Errors
    /// [`ProgramDocError::InvalidName`]; [`ProgramDocError::Decodable`] for a record that
    /// decodes (use [`Relay::delete_program_doc`]); [`ProgramDocError::Changed`] when the
    /// record changed between the read and the removal; Redis failures. Nothing is removed on
    /// an error.
    #[implements("FR-077-AC-8")]
    pub fn delete_undecodable_program_doc(&mut self, name: &str) -> Result<bool> {
        if !is_program_name(name) {
            return Err(ProgramDocError::InvalidName.into());
        }
        let record = self.program_record(name)?;
        if !record.is_empty() && decode_program_record(name, &record).is_ok() {
            return Err(ProgramDocError::Decodable.into());
        }
        let delete = redis::Script::new(DELETE_UNDECODABLE_PROGRAM);
        let mut script = delete.prepare_invoke();
        script
            .key(self.keys.program_doc_key(name))
            .key(self.keys.program_index_key())
            .arg(name);
        for (field, value) in &record {
            script.arg(field).arg(value);
        }
        let status: i64 = script.invoke(&mut self.conn)?;
        match status {
            0 => Ok(false),
            -1 => Err(ProgramDocError::Changed.into()),
            _ => Ok(true),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use ix_trace_rs::trace;
    use redis::Commands;

    use super::DELETE_UNDECODABLE_PROGRAM;
    use crate::Relay;

    fn relay(test: &str) -> Option<Relay> {
        let Ok(url) = std::env::var("IX_RELAY_TEST_URL") else {
            eprintln!("skipping {test}: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return None;
        };
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        Some(
            Relay::connect(&url, Duration::from_secs(5))
                .expect("connect to test redis")
                .with_prefix(format!("test:{}:{test}:{nonce}:", std::process::id())),
        )
    }

    /// Runs the guarded removal with `snapshot` as the field/value pairs the caller read.
    fn remove(relay: &mut Relay, name: &str, snapshot: &[(&str, &str)]) -> i64 {
        let script = redis::Script::new(DELETE_UNDECODABLE_PROGRAM);
        let mut invocation = script.prepare_invoke();
        invocation
            .key(relay.keys.program_doc_key(name))
            .key(relay.keys.program_index_key())
            .arg(name);
        for (field, value) in snapshot {
            invocation.arg(*field).arg(*value);
        }
        invocation.invoke(&mut relay.conn).expect("script runs")
    }

    #[trace("FR-077-AC-8")]
    #[test]
    fn the_guarded_removal_keeps_a_record_that_differs_from_the_one_read() {
        let Some(mut relay) = relay("program-guard") else {
            return;
        };
        let (key, index) = (
            relay.keys.program_doc_key("QSL"),
            relay.keys.program_index_key(),
        );
        let read = [
            ("body", "{"),
            ("revision", "1"),
            ("updated_at_ms", "5"),
            ("updated_by", "a"),
        ];
        for (field, value) in read {
            let _: () = relay.conn.hset(&key, field, value).unwrap();
        }
        let _: () = relay.conn.sadd(&index, "QSL").unwrap();
        // Another writer changed `body` after the read: the stale snapshot is refused.
        let _: () = relay.conn.hset(&key, "body", "{}").unwrap();
        assert_eq!(remove(&mut relay, "QSL", &read), -1);
        // A snapshot that saw no record is refused against a record that now exists.
        assert_eq!(remove(&mut relay, "QSL", &[]), -1);
        let body: Option<String> = relay.conn.hget(&key, "body").unwrap();
        assert_eq!(body.as_deref(), Some("{}"));
        let indexed: bool = relay.conn.sismember(&index, "QSL").unwrap();
        assert!(indexed);
        let _: () = relay.conn.del(&[&key, &index]).unwrap();
    }
}
