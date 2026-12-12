---
id: FR-057
title: "Lane scope is one explicit record, written by ix-board and visible"
type: FR
relationships:
  - target: "ix://agent-ix/ix-relay/US-008"
    type: "implements"
---
# FR-057: Lane scope is one explicit record, written by ix-board and visible

## Description

A scope is the work a program or lane covers: initiative, project and ticket refs plus an
optional description. The relay SHALL hold one scope per lane, written only by `ix-board
scope set` through `relay-core`, and readable by every reader of the bus. A program's scope
lives in ix-board, not here. The system SHALL show a lane scope only after one is
explicitly set.

## Inputs

- A lane address `server:workspace:tab` and a scope `{refs, description, set_by,
  set_at_ms}` from ix-board. Each ref is `{kind, id, label}`: `kind` is `initiative`,
  `project` or `ticket`; `id` is the initiative or project UUID or the ticket identifier,
  already resolved by ix-board; `label` is an optional display name.
- A request to clear one lane's scope, or to read one lane's scope or every lane's.
- A caller-selected age threshold for marking a scope stale.

## Outputs

- One record per lane: `{refs: [{kind, id, label}], description, set_by, set_at_ms}`,
  with `set_at_ms` the relay's time of the write.
- `agent-msg who --scope`: every registered lane with its scope, who set it and when, or an
  explicit unset state, with a stale marker; `agent-msg who --scope --json`: every stored
  record by lane.

## Behavior

- `Relay::set_lane_scope` SHALL store the record for the named lane only, keyed by its full
  `server:workspace:tab` address as the fleet registry spells it (else its canonical text),
  replacing any earlier record of that lane, with the relay's time as `set_at_ms`.
- The relay SHALL check only the shape of a scope; it SHALL NOT read the tracker. It SHALL
  refuse, writing nothing: a lane that is not a full address; no refs or more than 50; a
  ticket id that does not match `^[A-Z][A-Z0-9]*-\d+$`; an initiative or project id that
  is not a hyphenated UUID; the same ref twice (UUIDs compared without case); and an empty,
  unsafe or oversized label (256 bytes), description (1,024 bytes) or `set_by` (256
  bytes). It SHALL keep the refs in the order given.
- `Relay::clear_lane_scope` SHALL remove the named lane's scope only, and say whether there
  was one.
- `Relay::lane_scope` and `Relay::lane_scopes` SHALL read one lane's scope or every lane's,
  by lane, without changing anything.
- `agent-msg` SHALL only read scopes. It SHALL have no command that writes one: `ix-board
  scope set` is the one writer.
- `agent-msg who --scope` SHALL show every registered lane, its scope (each ref as `kind id
  (label)`, then the description), who set it and when, or `scope unset`.
- `agent-msg who --scope --stale-after <age>` SHALL use the supplied age as its stale
  threshold (default 7 days). `<age>` SHALL be a nonnegative integer followed immediately
  by one suffix: `s` (seconds), `m` (minutes), `h` (hours), or `d` (days), as in `30s`,
  `15m`, `1h`, or `7d`. Fractions, signs, whitespace, other suffixes, and values that
  overflow seconds are refused.
- The CLI SHALL mark a scope stale only when its age in milliseconds is strictly greater
  than the threshold; equality and future timestamps are fresh. A stale scope remains
  visible.
- The system SHALL show a lane without an explicit scope as unset even when its open
  tickets or observed activity could suggest one.
- A scope belongs to its lane, not to the session there. The session work report of
  [FR-048](./FR-048-session-work-monitor.md) and the work snapshot (`agent-msg work
  snapshot`, version 3) SHALL carry the lane's scope as `scope`, using the shared record of
  `relay-work-wire`; with no scope the field is `null`. The scope's refs name the monitor's
  selection; no scope leaves the whole team.
- A lane replaced, moved or renamed under
  [FR-043](./FR-043-moves-and-renames-are-followed-and-recorded.md), a case-only rename
  included, SHALL keep its scope under the new address. A scope that cannot follow, because
  the new address already holds one or the store fails, SHALL stay where it is and SHALL
  NOT overwrite another scope; the relay SHALL record a defect naming both addresses and
  the reason, which `agent-msg doctor` reports until a scope is set for the new address or
  the old address holds no scope.
- Stored records of earlier shapes (`lane:focus`, the named focus store, the assignment
  lists) are not read; an operator deletes them by hand.

## Acceptance Criteria

| ID | Criteria | Verification |
|----|----------|--------------|
| FR-057-AC-1 | Setting a lane's scope stores `{refs, description, set_by, set_at_ms}` in order with relay time, without changing another lane's value; reading one lane and every lane returns it with those JSON field names and `{kind, id, label}` refs. | Test |
| FR-057-AC-2 | A lane that is not a full address, no refs, more than 50 refs, a malformed ticket id or UUID, a repeated ref, and an unsafe or oversized label, description or `set_by` are each refused and nothing is written. | Test |
| FR-057-AC-3 | Clearing a lane's scope removes only that lane's value and reports whether there was one. | Test |
| FR-057-AC-4 | `agent-msg who --scope` lists each registered lane with its refs, description, writer and set time, or says the scope is unset; with `--stale-after 1s` a scope older than that is marked stale and remains visible; `--json` prints every stored record by lane. | Test |
| FR-057-AC-5 | With `--stale-after 30s`, scope ages of exactly 30,000 ms and future timestamps are not marked stale. | Test |
| FR-057-AC-6 | `--stale-after` accepts integer durations using only `s`, `m`, `h`, or `d` (for example `30s`); fractional, signed, unitless, unknown-unit, whitespace, and overflowing values are refused. | Test |
| FR-057-AC-7 | A registered lane with no explicit scope remains unset even when its open tickets or observed activity could suggest one, and reading scopes consumes no mail. | Test |
| FR-057-AC-8 | The work report and the version 3 work snapshot carry the lane's scope for every session at the lane, `null` without one; the dashboard shows it, and its refs name the monitor's selection while no scope leaves the whole team. | Test |
| FR-057-AC-9 | `agent-msg scope set`, `agent-msg focus`, `agent-msg focuses`, `agent-msg assign`, `agent-msg who --focus`, `agent-msg work scope` and `agent-msg work focus` are refused by the CLI. | Test |
| FR-057-AC-10 | Given a lane moved or renamed (including a case-only rename), its scope is readable under the new address; given a new address that already holds a scope, no scope is overwritten and a doctor-reported defect stands until a scope is set for the new address or the old address holds none. | Test |
| FR-057-AC-11 | A snapshot reads the scopes and lane revisions together. Set, clear and assignment compare the expected revision, initially zero. Writes, clears and moves advance affected revisions, including absent lanes after a clear. Competing explicit ticket reservations cannot overwrite one another. | Test |

## Dependencies

- **Upstream**: [US-008](../usecase/US-008-review-program-status-from-reported-lane-facts.md)
- The writer is ix-board `scope set`, outside this repository; assignment writes the scope
  too ([FR-072](./FR-072-assignment-sends-the-message-and-sets-the-lane-scope.md)).
- The session work report and dashboard scope are [FR-048](./FR-048-session-work-monitor.md).
