---
id: FR-077
title: "Program records are versioned documents in the relay"
type: FR
relationships:
  - target: "ix://agent-ix/ix-relay/US-008"
    type: "implements"
---
# FR-077: Program records are versioned documents in the relay

## Description

A program record (its roles, lanes, repositories and scope) SHALL be one document in the
relay, the store every host already shares, so that every host reads the same record. The
relay SHALL store each program document as an opaque JSON object with a revision; it SHALL
NOT read or check the document's fields. ix-board owns the document's schema and is its only
reader and writer, through `relay-core`.

## Inputs

- A program name, matching `^[A-Za-z][A-Za-z0-9_-]{0,63}$`.
- For a write: the expected revision (none to create), a JSON object body, and the writer
  (`updated_by`).
- For a delete: the program name and the expected revision.

## Outputs

- A program document `{name, revision, body, updated_by, updated_at_ms}`, with
  `updated_at_ms` the relay's time of the write.
- Every program document, sorted by name.

## Behavior

- `Relay::put_program_doc` with no expected revision SHALL create the document at revision
  1, and SHALL refuse with `Exists`, writing nothing, when the name already holds one.
- `Relay::put_program_doc` with an expected revision SHALL replace the document only when its
  current revision equals the expected one, and SHALL then store it at the next revision. It
  SHALL refuse with `RevisionMismatch` naming the current revision when they differ, and
  with `NotFound` when no document has that name, writing nothing in both cases.
- The relay SHALL stamp `updated_at_ms` from its own clock, store `updated_by` as given and
  store `body` as its JSON serialization, which SHALL read back equal to the value written,
  floating-point numbers included. The check and the write SHALL be one atomic step, so
  that of two writers with the same expected revision exactly one succeeds.
- The relay SHALL refuse, writing nothing: a name that does not match the pattern
  (`InvalidName`); a body that is not a JSON object (`InvalidBody`); a body larger than
  262,144 bytes as serialized JSON (`TooLarge`); and an `updated_by` that is empty, longer
  than 256 bytes or holds a control character (`InvalidUpdatedBy`).
- `Relay::delete_program_doc` SHALL remove the document when its current revision equals
  the expected one and report `true`; it SHALL report `false` when no document has that
  name, and refuse with `RevisionMismatch` naming the current revision otherwise, removing
  nothing.
- `Relay::program_doc` SHALL read one document by name, or none; `Relay::program_docs`
  SHALL read every document, sorted by name. Reads change nothing.
- A stored record decodes when its `body` is JSON, its `revision` a nonnegative integer and
  its `updated_at_ms` an integer, each in canonical decimal text (no `+`, no leading zero,
  no whitespace, as the relay writes them), and its `updated_by` present, all as UTF-8. `Relay::program_doc`
  and `Relay::program_docs` SHALL fail on a record that does not decode, naming the program.
- `Relay::program_names` SHALL read the names in the index, sorted, without reading any
  document. `Relay::program_doc_results` SHALL read every indexed name, sorted, each with
  its own result: the document, or why it cannot be read (`invalid_name`, `missing`, or
  `undecodable` naming the field). One record that cannot be read SHALL NOT fail the others;
  only a store failure fails the whole read.
- `Relay::delete_undecodable_program_doc` SHALL remove a record that does not decode, or an
  index name with no record, and report whether it removed anything. It SHALL refuse with
  `Decodable` a record that decodes, which only `Relay::delete_program_doc` with its
  revision removes, and with `Changed` a record that changed after it was checked; it SHALL
  remove nothing when it refuses. A record with an undecodable `revision` never matches an
  expected revision, so `delete_program_doc` refuses it with `RevisionMismatch`.
- Names are compared exactly, case included.

## Acceptance Criteria

| ID | Criteria | Verification |
|----|----------|--------------|
| FR-077-AC-1 | Creating a program document stores the body and writer at revision 1 with relay time; reading it by name returns the same document; a body of floating-point numbers reads back equal to the value written; a second create of the name is refused as `Exists` and changes nothing. | Test |
| FR-077-AC-2 | A write with the current revision stores the new body at the next revision; a write with any other revision is refused as `RevisionMismatch` with the current revision, and a write naming an absent document as `NotFound`; neither changes anything. | Test |
| FR-077-AC-3 | Of two writers that read the same revision, the first write succeeds and the second is refused as `RevisionMismatch`. | Test |
| FR-077-AC-4 | A delete with the current revision removes the document and reports true; with another revision it is refused as `RevisionMismatch` and the document stays; for an absent name it reports false. | Test |
| FR-077-AC-5 | Listing returns every program document sorted by name, and an empty list when there are none. | Test |
| FR-077-AC-6 | A name outside `^[A-Za-z][A-Za-z0-9_-]{0,63}$`, a body that is not a JSON object, a body over 262,144 serialized bytes and an empty, oversized or control-character `updated_by` are each refused and nothing is written; a body of exactly 262,144 bytes is stored. | Test |
| FR-077-AC-7 | Given an index with two valid records, one whose `revision` does not decode and one name with no record, the names read back sorted; the per-program results hold both documents, `undecodable` naming `revision` and `missing`; reading the bad program alone, or all documents, fails naming it. A record decodes only with every field present and well formed, a revision such as ` 1`, `1\n` or `01` included as undecodable. | Test |
| FR-077-AC-8 | The repair delete is refused as `Decodable` for a valid record, which stays; it removes the undecodable record and the index-only name and reports true, reports false for an absent name, refuses a bad name, and leaves the valid documents readable; the revision delete refuses the undecodable record as `RevisionMismatch`. | Test |

## Dependencies

- **Upstream**: [US-008](../usecase/US-008-review-program-status-from-reported-lane-facts.md)
- The document's schema and its only reader and writer are ix-board, outside this
  repository.
