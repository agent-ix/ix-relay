---
id: NFR-004
title: "Prerelease: no compatibility layers for stored formats"
type: NFR
quality_attribute: maintainability
relationships:
  - target: "ix://agent-ix/ix-relay/FR-008"
    type: "constrains"
---
# NFR-004: Prerelease: no compatibility layers for stored formats

## Statement

The ix-relay codebase shall contain no migration, compatibility reader, shim or
fallback path that promotes an earlier stored format of a message, registration,
alias, cache key or escalation into current authority.

An owning FR-020 machine codec may explicitly name its current schema and exact
model revision. Its one shared writer/reader rejects an unsupported codec/model
as unavailable; it never selects an older decoder, invents missing evidence or
upgrades old diagnostic data into current authority. This declaration identifies
the current format and does not authorize a legacy-version compatibility layer.

## Scope

- Every type stored in Redis and every key layout under the bus prefix.

## Rationale

ix-relay is prerelease software with one operator and three machines. Every
stored record is rewritten by its owner within a session (registrations at
`SessionStart`, cache keys at their next write) or drains within minutes (inbox
entries). A compatibility layer would cost more to build and keep correct than the
state it preserves. Forward tolerance is limited to what
[FR-008](../functional/FR-008-tolerant-registry-decoding.md) states: unknown fields
are ignored and undecodable records are skipped and reported.

## Measurement and Evaluation

| Metric | Target | Threshold | Method |
|--------|--------|-----------|--------|
| Migration functions, alternate legacy decoders or authority fallback paths in the source | 0 | 0 | inspection |

## Verification

Review of a stored-codec change confirms one shared current writer/reader,
explicit unsupported-model refusal and no migration, alternate legacy decoder
or authority fallback. Immutable original custody remains accounted for when
current authority is unavailable.

## Acceptance Criteria

| ID | Criteria | Verification |
|----|----------|--------------|
| NFR-004-AC-1 | Each authoritative stored machine codec has one current writer/reader. An explicit schema/model identifier may select current validation or refusal only; no code path decodes an older version or converts record age/version into authority. | Inspection |
| NFR-004-AC-2 | A change to a stored type ships without a data migration; records the new code cannot decode are handled only by [FR-008](../functional/FR-008-tolerant-registry-decoding.md)'s skip-and-report rule. | Inspection |

## Dependencies

- **Upstream**: [FR-008](../functional/FR-008-tolerant-registry-decoding.md)
- AGE-2027 phase A audited the source for legacy readers and found none. The
  paths that are tolerant on purpose, and are not compatibility layers, are:
  - `Registration` and `Place` ignore unknown members
    ([FR-008](../functional/FR-008-tolerant-registry-decoding.md)), and
    `Relay::set_place` splices the place into the stored JSON as an untyped
    `Value` so a member another binary added survives the rewrite. Removing it
    drops those members on the next place refresh and fails FR-008-AC-1.
  - `SpoolRecord` ignores unknown members, so an older binary ships a newer
    binary's record instead of dropping it.
  - `HookInput` and the herdr and `linear` outputs are owned by other programs.
  - The escalation `meta` blob ignores unknown members.
  - `MachineName` normalises a stored machine name as it decodes, and the id
    types refuse a value outside their shape rule (AGE-2027 phase B). Neither reads
    an earlier format: the machine rule is the comparison every reader already
    made, now made in one place. The id rules are stricter than `main`'s writers
    were (the hook stored a session id unchecked), so a record `main` could have
    written may now be refused: the registry read skips and reports it (FR-008),
    a single-record read treats its name as held, and the watcher prunes it when
    stale. That is tolerance for an undecodable record, not a reader of an old
    format. Per type: [spec.md section 15.2](../spec.md#152-typed-ids-and-the-tolerance-rule-per-type).

  The wire-format inventory is [spec.md section 15](../spec.md#15-wire-format-inventory).
