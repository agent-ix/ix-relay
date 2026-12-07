---
id: FR-076
title: "An operator pauses a lane until a set time"
type: FR
relationships:
  - target: "ix://agent-ix/ix-relay/US-009"
    type: "implements"
  - target: "ix://agent-ix/ix-relay/FR-072"
    type: "depends_on"
---
# FR-076: An operator pauses a lane until a set time

## Description

A lane that is out (quota-exhausted, gone, or held by the operator) cannot pause itself.
The relay SHALL let a caller holding the orchestrator role pause another lane until a set
time, so that one record says the lane is out. A session can still pause itself.

## Inputs

- `agent-msg work pause --lane <server:workspace:tab> --until <time|duration> --reason
  <text>` from a caller holding `[assign] orchestrator = true`
  ([FR-072](./FR-072-ordered-lane-assignment-list.md)). `<time>` is an RFC 3339 time;
  `<duration>` is an integer followed by `s`, `m`, `h` or `d`, counted from now.
- `agent-msg work resume --lane <server:workspace:tab>` from such a caller.
- `agent-msg work pause` and `agent-msg work resume` without `--lane`, from the session
  itself.

## Outputs

- One operator pause per lane: `{until_ms, reason, by, at_ms}`, where `by` is the
  operator's lane address or `orchestrator@<machine>`.
- The pause in force, in `agent-msg who`, in the `pauses` list of `agent-msg who --json`
  and in the `paused` field of `agent-msg work snapshot`.

## Behavior

- The relay SHALL key an operator pause by the full lane address and SHALL NOT need the
  lane's session or pane: the lane may be gone.
- The relay library SHALL refuse an operator pause or resume from a writer without the
  orchestrator role, naming `not_orchestrator`, and an operator pause of the writer's own
  lane, naming `own_lane`, and write nothing. The guard lives in the library, as for
  FR-072, so every caller has it. It is a guard against accidental writes, not
  authentication.
- An operator pause SHALL require `--until` and `--reason`. The relay SHALL take `at_ms`,
  count a duration end, and check the end against the relay clock (Redis `TIME`), not the
  writer's clock, and readers SHALL judge whether a pause is in force by the relay clock.
  The relay SHALL refuse an end that is not after now or that is more than 14 days away, and an empty, unsafe or
  oversized reason, and write nothing.
- An operator pause SHALL record who set it and when. A second pause of the same lane
  replaces the first.
- Readers SHALL treat a pause whose `until_ms` is at or before the time of reading as not
  in force. No process has to remove it.
- `work resume --lane` SHALL end the lane's operator pause at once.
- A session's own pause SHALL keep working: `work pause` records `{until_ms: null,
  reason: null, by: <its address>, at_ms}` for its session incarnation and `work resume`
  ends it, each with its activity transition of [FR-066](./FR-066-bounded-work-history.md).
  A session's own resume SHALL NOT end an operator pause of its lane.
- `agent-msg who` SHALL mark a lane with an operator pause in force: `PAUSED until <time>
  by <by> at <time>: <reason>`.
- `agent-msg who --json` SHALL print `{registrations, pauses}`: the stored registrations,
  and every operator pause in force as `{lane, until_ms, reason, by, at_ms}`, sorted by
  lane, including lanes that have no registration or live binding.- The `paused` field of the work snapshot SHALL be the lane's operator pause in force at
  the snapshot's observation time, else the session's own pause, else `null`, with the
  stable field names `until_ms`, `reason`, `by` and `at_ms`.

## Acceptance Criteria

| ID | Criteria | Verification |
|----|----------|--------------|
| FR-076-AC-1 | An orchestrator caller pauses another lane by address with an end and a reason; a caller without the role is refused as `not_orchestrator` and an operator pause of the caller's own lane as `own_lane`, by the relay library; `--lane` needs `--until` and `--reason`. | Test |
| FR-076-AC-2 | `--until` takes an RFC 3339 time or a duration counted from the relay clock; `at_ms` is relay time; an end at or before now, more than 14 days away, or without a safe reason is refused and nothing is written. | Test |
| FR-076-AC-3 | `work resume --lane` ends an operator pause early; a second resume reports there was none. | Test |
| FR-076-AC-4 | `who` and the work snapshot show the operator pause in force with who set it and when; at or after `until_ms` readers treat it as ended. | Test |
| FR-076-AC-5 | A session's own pause and resume still work, are recorded with the session's address, and show in the snapshot when no operator pause is in force; a session's own resume leaves an operator pause of its lane in force. | Test |
| FR-076-AC-6 | `who --json` lists every operator pause in force by lane with `until_ms`, `reason`, `by` and `at_ms`, including a lane with no registration. | Test |

## Dependencies

- **Upstream**: [US-009](../usecase/US-009-know-what-each-lane-is-doing-from-its-own-reports.md)
- The orchestrator role is the one of [FR-072](./FR-072-ordered-lane-assignment-list.md).
- The work snapshot and activity transitions are those of
  [FR-066](./FR-066-bounded-work-history.md).
