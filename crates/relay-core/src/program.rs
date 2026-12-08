// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Program documents (FR-077): one versioned, opaque JSON object per program, shared by
//! every host through the relay. ix-board owns the schema; the relay checks only the name,
//! the size and that the body is an object.

use ix_trace_rs::implements;
use serde::{Deserialize, Serialize};

/// Most bytes a program document body may take as serialized JSON.
pub const MAX_PROGRAM_DOC_BYTES: usize = 256 * 1024;
/// Most bytes of a program name.
pub const MAX_PROGRAM_NAME_BYTES: usize = 64;
/// Most bytes of `updated_by`.
pub const MAX_PROGRAM_UPDATED_BY_BYTES: usize = 256;

/// One program's document as stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProgramDoc {
    /// The program name, `^[A-Za-z][A-Za-z0-9_-]{0,63}$`.
    pub name: String,
    /// Starts at 1 and grows by one on every write.
    pub revision: u64,
    /// The document, a JSON object whose schema ix-board owns.
    pub body: serde_json::Value,
    /// Who wrote this revision, as the writer gave it.
    pub updated_by: String,
    /// The relay's time of the write, in Unix milliseconds.
    pub updated_at_ms: i64,
}

/// Why a program document write was refused. Nothing was written.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProgramDocError {
    /// The name does not match `^[A-Za-z][A-Za-z0-9_-]{0,63}$`.
    #[error("invalid_name: a program name matches ^[A-Za-z][A-Za-z0-9_-]{{0,63}}$")]
    InvalidName,
    /// The body is larger than [`MAX_PROGRAM_DOC_BYTES`] as serialized JSON.
    #[error("too_large: a program document body is at most {MAX_PROGRAM_DOC_BYTES} bytes")]
    TooLarge,
    /// A create named a program that already has a document.
    #[error("exists: the program already has a document")]
    Exists,
    /// A write expected a revision of a program that has no document.
    #[error("not_found: the program has no document")]
    NotFound,
    /// The expected revision is not the current one.
    #[error("revision_mismatch: the current revision is {current}")]
    RevisionMismatch {
        /// The document's current revision.
        current: u64,
    },
    /// The body is not a JSON object.
    #[error("invalid_body: a program document body is a JSON object")]
    InvalidBody,
    /// `updated_by` is empty, longer than [`MAX_PROGRAM_UPDATED_BY_BYTES`] or holds a
    /// control character.
    #[error(
        "invalid_updated_by: a nonempty single line of at most {MAX_PROGRAM_UPDATED_BY_BYTES} bytes"
    )]
    InvalidUpdatedBy,
    /// A repair delete named a record that decodes; delete it with its revision.
    #[error("decodable: the record is a valid program document; delete it with its revision")]
    Decodable,
    /// The record changed while a repair delete checked it; nothing was removed.
    #[error("changed: the record changed while it was checked; read it again")]
    Changed,
}

/// Why one stored program record could not be read as a [`ProgramDoc`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProgramDocReadError {
    /// The index holds a name that is not a program name.
    #[error("invalid_name: the index holds a name that is not a program name")]
    InvalidName,
    /// The index names a program that has no stored record.
    #[error("missing: the index names a program with no stored record")]
    Missing,
    /// A field of the stored record is missing or does not decode.
    #[error("undecodable: field {field}: {reason}")]
    Undecodable {
        /// The field: `body`, `revision`, `updated_by` or `updated_at_ms`.
        field: &'static str,
        /// Why it does not decode.
        reason: String,
    },
}

/// Reads a stored program record, its hash fields, as a [`ProgramDoc`]. Every field must be
/// present; `revision` must be a `u64` and `updated_at_ms` an `i64`, each in canonical decimal
/// text (no sign but a leading `-`, no leading zero, no whitespace), and `body` JSON.
///
/// # Errors
/// [`ProgramDocReadError::Missing`] for no fields, else
/// [`ProgramDocReadError::Undecodable`] naming the first bad field.
#[implements("FR-077-AC-7")]
pub fn decode_program_record(
    name: &str,
    fields: &std::collections::BTreeMap<Vec<u8>, Vec<u8>>,
) -> Result<ProgramDoc, ProgramDocReadError> {
    if fields.is_empty() {
        return Err(ProgramDocReadError::Missing);
    }
    let field = |field: &'static str| {
        let bytes =
            fields
                .get(field.as_bytes())
                .ok_or_else(|| ProgramDocReadError::Undecodable {
                    field,
                    reason: "missing".into(),
                })?;
        std::str::from_utf8(bytes).map_err(|_| ProgramDocReadError::Undecodable {
            field,
            reason: "not UTF-8".into(),
        })
    };
    fn json<T: serde::de::DeserializeOwned>(
        field: &'static str,
        text: &str,
    ) -> Result<T, ProgramDocReadError> {
        serde_json::from_str(text).map_err(|e| ProgramDocReadError::Undecodable {
            field,
            reason: e.to_string(),
        })
    }
    /// An integer as the canonical decimal text the store scripts compare exactly.
    fn integer<T: std::str::FromStr + ToString>(
        field: &'static str,
        text: &str,
    ) -> Result<T, ProgramDocReadError> {
        text.parse::<T>()
            .ok()
            .filter(|value| value.to_string() == text)
            .ok_or_else(|| ProgramDocReadError::Undecodable {
                field,
                reason: format!("not a canonical decimal integer: {text:?}"),
            })
    }
    Ok(ProgramDoc {
        name: name.to_owned(),
        revision: integer("revision", field("revision")?)?,
        body: json("body", field("body")?)?,
        updated_by: field("updated_by")?.to_owned(),
        updated_at_ms: integer("updated_at_ms", field("updated_at_ms")?)?,
    })
}

/// Whether `name` is a program name: `^[A-Za-z][A-Za-z0-9_-]{0,63}$`.
#[must_use]
#[implements("FR-077-AC-6")]
pub fn is_program_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes.next().is_some_and(|b| b.is_ascii_alphabetic())
        && name.len() <= MAX_PROGRAM_NAME_BYTES
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Checks a write and returns the body as the JSON text to store.
///
/// # Errors
/// [`ProgramDocError::InvalidName`], [`ProgramDocError::InvalidBody`],
/// [`ProgramDocError::TooLarge`] or [`ProgramDocError::InvalidUpdatedBy`].
#[implements("FR-077-AC-6")]
pub fn validate_program_write(
    name: &str,
    body: &serde_json::Value,
    updated_by: &str,
) -> Result<String, ProgramDocError> {
    if !is_program_name(name) {
        return Err(ProgramDocError::InvalidName);
    }
    if !body.is_object() {
        return Err(ProgramDocError::InvalidBody);
    }
    if updated_by.is_empty()
        || updated_by.len() > MAX_PROGRAM_UPDATED_BY_BYTES
        || updated_by.chars().any(char::is_control)
    {
        return Err(ProgramDocError::InvalidUpdatedBy);
    }
    let text = body.to_string();
    if text.len() > MAX_PROGRAM_DOC_BYTES {
        return Err(ProgramDocError::TooLarge);
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use ix_trace_rs::trace;
    use serde_json::json;

    use super::*;

    fn record(fields: &[(&str, &[u8])]) -> std::collections::BTreeMap<Vec<u8>, Vec<u8>> {
        fields
            .iter()
            .map(|(f, v)| (f.as_bytes().to_vec(), v.to_vec()))
            .collect()
    }

    #[trace("FR-077-AC-7")]
    #[test]
    fn a_record_decodes_only_with_every_field_well_formed() {
        let good: &[(&str, &[u8])] = &[
            ("body", br#"{"a":1}"#),
            ("revision", b"3"),
            ("updated_by", b"w"),
            ("updated_at_ms", b"17"),
        ];
        let doc = decode_program_record("QSL", &record(good)).unwrap();
        assert_eq!((doc.revision, doc.updated_at_ms), (3, 17));
        assert_eq!(
            decode_program_record("QSL", &record(&[])),
            Err(ProgramDocReadError::Missing)
        );
        for (field, bad) in [
            ("revision", &b"-1"[..]),
            ("revision", b"x"),
            ("revision", b" 1"),
            ("revision", b"1\n"),
            ("revision", b"01"),
            ("revision", b"+1"),
            ("updated_at_ms", b"-0"),
            ("updated_at_ms", b"017"),
            ("body", b"{"),
            ("updated_at_ms", b"1.5"),
            ("updated_by", b"\xff"),
        ] {
            let mut fields = record(good);
            fields.insert(field.as_bytes().to_vec(), bad.to_vec());
            assert!(
                matches!(
                    decode_program_record("QSL", &fields),
                    Err(ProgramDocReadError::Undecodable { field: f, .. }) if f == field
                ),
                "{field}"
            );
            fields.remove(field.as_bytes());
            assert!(
                matches!(
                    decode_program_record("QSL", &fields),
                    Err(ProgramDocReadError::Undecodable { field: f, ref reason }) if f == field && reason == "missing"
                ),
                "{field}"
            );
        }
    }

    #[trace("FR-077-AC-6")]
    #[test]
    fn names_follow_the_pattern() {
        for good in ["a", "QSL", "fsl-alpha_2", &format!("p{}", "x".repeat(63))] {
            assert!(is_program_name(good), "{good}");
        }
        for bad in [
            "",
            "1abc",
            "-a",
            "_a",
            "a b",
            "a.b",
            "a:b",
            "ä",
            &format!("p{}", "x".repeat(64)),
        ] {
            assert!(!is_program_name(bad), "{bad}");
        }
    }

    #[trace("FR-077-AC-6")]
    #[test]
    fn a_write_needs_an_object_body_in_bounds_and_a_one_line_writer() {
        let body = json!({"roles": {}});
        assert_eq!(
            validate_program_write("QSL", &body, "host:QSL:plan").unwrap(),
            r#"{"roles":{}}"#
        );
        assert_eq!(
            validate_program_write("9", &body, "w"),
            Err(ProgramDocError::InvalidName)
        );
        for not_object in [json!([]), json!("x"), json!(1), json!(null)] {
            assert_eq!(
                validate_program_write("QSL", &not_object, "w"),
                Err(ProgramDocError::InvalidBody)
            );
        }
        for writer in ["", "a\nb", &"w".repeat(257)] {
            assert_eq!(
                validate_program_write("QSL", &body, writer),
                Err(ProgramDocError::InvalidUpdatedBy),
                "{writer:?}"
            );
        }
        // `{"a":"…"}` is 8 bytes plus the string.
        let exact = json!({"a": "x".repeat(MAX_PROGRAM_DOC_BYTES - 8)});
        assert_eq!(
            validate_program_write("QSL", &exact, "w").unwrap().len(),
            MAX_PROGRAM_DOC_BYTES
        );
        let over = json!({"a": "x".repeat(MAX_PROGRAM_DOC_BYTES - 7)});
        assert_eq!(
            validate_program_write("QSL", &over, "w"),
            Err(ProgramDocError::TooLarge)
        );
    }
}
