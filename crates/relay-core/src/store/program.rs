// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Program documents (FR-077): one hash per program and an index of names.

use std::collections::BTreeMap;

use ix_trace_rs::implements;
use redis::Commands;

use super::{Relay, Result};
use crate::{
    error::Error,
    program::{ProgramDoc, ProgramDocError, is_program_name, validate_program_write},
};

/// Creates or compare-and-sets one program document.
/// KEYS: 1 the document hash, 2 the name index. ARGV: 1 name, 2 expected revision (empty to
/// create), 3 body JSON, 4 updated_by.
/// Replies `{0, revision, at_ms}` when written; `{-1, current, 0}` exists; `{-2, 0, 0}` not
/// found; `{-3, current, 0}` revision mismatch.
const PUT_PROGRAM: &str = r"
local current = redis.call('HGET', KEYS[1], 'revision')
local rev
if ARGV[2] == '' then
  if current then return {-1, tonumber(current), 0} end
  rev = 1
else
  if not current then return {-2, 0, 0} end
  if current ~= ARGV[2] then return {-3, tonumber(current), 0} end
  rev = tonumber(current) + 1
end
local t = redis.call('TIME')
local ms = tonumber(t[1]) * 1000 + math.floor(tonumber(t[2]) / 1000)
redis.call('HSET', KEYS[1], 'body', ARGV[3], 'revision', string.format('%d', rev),
  'updated_by', ARGV[4], 'updated_at_ms', string.format('%d', ms))
redis.call('SADD', KEYS[2], ARGV[1])
return {0, rev, ms}
";

/// Deletes one program document at the expected revision.
/// KEYS: 1 the document hash, 2 the name index. ARGV: 1 name, 2 expected revision.
/// Replies `{1, 0}` deleted; `{0, 0}` absent; `{-3, current}` revision mismatch.
const DELETE_PROGRAM: &str = r"
local current = redis.call('HGET', KEYS[1], 'revision')
if not current then
  redis.call('SREM', KEYS[2], ARGV[1])
  return {0, 0}
end
if current ~= ARGV[2] then return {-3, tonumber(current)} end
redis.call('DEL', KEYS[1])
redis.call('SREM', KEYS[2], ARGV[1])
return {1, 0}
";

fn revision(reply: i64) -> u64 {
    u64::try_from(reply).unwrap_or(0)
}

impl Relay {
    /// One program's document, if it has one. Changes nothing.
    ///
    /// # Errors
    /// [`ProgramDocError::InvalidName`], a stored record that does not decode, and Redis
    /// failures.
    #[implements("FR-077-AC-1")]
    pub fn program_doc(&mut self, name: &str) -> Result<Option<ProgramDoc>> {
        if !is_program_name(name) {
            return Err(ProgramDocError::InvalidName.into());
        }
        let key = self.keys.program_doc_key(name);
        let fields: BTreeMap<String, String> = self.conn.hgetall(&key)?;
        if fields.is_empty() {
            return Ok(None);
        }
        let field = |f: &str| fields.get(f).map_or("", String::as_str);
        let decode = |source| Error::Decode {
            key: key.clone(),
            source,
        };
        Ok(Some(ProgramDoc {
            name: name.to_owned(),
            revision: serde_json::from_str(field("revision")).map_err(decode)?,
            body: serde_json::from_str(field("body")).map_err(decode)?,
            updated_by: field("updated_by").to_owned(),
            updated_at_ms: serde_json::from_str(field("updated_at_ms")).map_err(decode)?,
        }))
    }

    /// Every program document, sorted by name. Changes nothing.
    ///
    /// # Errors
    /// A stored record that does not decode, and Redis failures.
    #[implements("FR-077-AC-5")]
    pub fn program_docs(&mut self) -> Result<Vec<ProgramDoc>> {
        let mut names: Vec<String> = self.conn.smembers(self.keys.program_index_key())?;
        names.sort();
        let mut docs = Vec::with_capacity(names.len());
        for name in names.iter().filter(|n| is_program_name(n)) {
            if let Some(doc) = self.program_doc(name)? {
                docs.push(doc);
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
    #[implements("FR-077-AC-1", "FR-077-AC-2", "FR-077-AC-3", "FR-077-AC-6")]
    pub fn put_program_doc(
        &mut self,
        name: &str,
        expected_revision: Option<u64>,
        body: &serde_json::Value,
        updated_by: &str,
    ) -> Result<ProgramDoc> {
        let text = validate_program_write(name, body, updated_by)?;
        let (status, rev, at_ms): (i64, i64, i64) = redis::Script::new(PUT_PROGRAM)
            .key(self.keys.program_doc_key(name))
            .key(self.keys.program_index_key())
            .arg(name)
            .arg(expected_revision.map_or_else(String::new, |r| r.to_string()))
            .arg(&text)
            .arg(updated_by)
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
    #[implements("FR-077-AC-4")]
    pub fn delete_program_doc(&mut self, name: &str, expected_revision: u64) -> Result<bool> {
        if !is_program_name(name) {
            return Err(ProgramDocError::InvalidName.into());
        }
        let (status, current): (i64, i64) = redis::Script::new(DELETE_PROGRAM)
            .key(self.keys.program_doc_key(name))
            .key(self.keys.program_index_key())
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
}
