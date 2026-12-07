---
id: FR-057
title: "Lane focus is one typed target, explicit and visible"
type: FR
relationships:
  - target: "ix://agent-ix/ix-relay/US-008"
    type: "implements"
  - target: "ix://agent-ix/ix-relay/FR-061"
    type: "depends_on"
---
# FR-057: Lane focus is one typed target, explicit and visible

## Description

`agent-msg focus` sets what this lane is on now: one typed target and an optional
summary. It is the one focus command. The system SHALL show a lane focus only after the
lane's lead explicitly sets it.

## Inputs

- A focus target supplied by the current registered lead: a ticket id such as `SWM-753`,
  `project:<id|name>`, `initiative:<id|name>`, or `focus:<id|name>` naming a named focus of
  [FR-061](./FR-061-named-focus-definitions.md); and an optional summary.
- A request to clear the caller's focus, or to show a lane's focus.
- A caller-selected age threshold for marking a focus stale.

## Outputs

- One record per lane: `{lane, session, target: {kind, id, label}, summary, set_at_ms}`.
  `kind` is `ticket`, `project`, `initiative` or `named`.
- The explicitly set focus and its set time, or an explicit unset state, for each
  registered lane, with a stale marker when the focus is older than the threshold.

## Behavior

- `agent-msg focus <TARGET> [--summary <text>]` SHALL store the record only for the
  caller's lane, keyed by its full `server:workspace:tab` address, with the caller's native
  session and the relay's time.
- The CLI SHALL type the target by its syntax alone: the `project:`, `initiative:` and
  `focus:` prefixes, else the ticket-id pattern (uppercase team key, `-`, digits). Any
  other target SHALL be refused and nothing written.
- The CLI SHALL resolve a ticket, project or initiative against Linear through the shared
  ix-board read service (bounded as in FR-048-AC-3): a ticket to its identifier and
  title, a project or initiative to its UUID and name. It SHALL resolve a named focus
  against the relay's definitions to its focus ID and name. A target that matches nothing
  or more than one thing SHALL be refused and nothing written.
- When the Linear read is refused specifically by a typed server-reserve hold, the CLI
  SHALL store the target by its syntax (the selector as given for `id`, no `label`) and
  say that target details are unrefreshed, with the reserve reevaluation time in readable
  local time when the decision provides it and budget consumer attribution only when it
  provides it. This applies only to a target whose syntax is already its stable id: a
  ticket identifier, or a project or initiative UUID. A project or initiative given by name
  SHALL be refused during the hold. Every other read failure SHALL refuse the focus.
- `agent-msg focus --clear` SHALL remove the caller's focus only.
- `agent-msg focus --show [--lane <addr>] [--json]` SHALL print one lane's focus (the
  caller's by default) or its unset state; `--json` prints `{lane, focus, current}` with
  `focus` the record or `null`.
- `agent-msg who --focus` SHALL show every registered lane, its focus or an explicit
  unset state, and the time the focus was set.
- A focus is current only when the session that set it is the session registered at its
  lane now (for `focus --show` without `--lane`, the caller's session). The work report,
  `who --focus` and `focus --show` SHALL use this one rule: the work report omits a focus
  that is not current, and `who --focus` and `focus --show` show it marked
  `stale (previous session)`, with `current: false` in JSON.
- `agent-msg who --focus --stale-after <age>` SHALL use the supplied age as its
  stale threshold. `<age>` SHALL be a nonnegative integer followed immediately
  by one suffix: `s` (seconds), `m` (minutes), `h` (hours), or `d` (days), as in
  `30s`, `15m`, `1h`, or `7d`. Fractions, signs, whitespace, other suffixes, and
  values that overflow seconds are refused.
- The CLI SHALL mark a focus stale only when its age in milliseconds is strictly
  greater than the threshold converted to milliseconds; equality and future
  timestamps are fresh. A stale focus remains visible.
- The system SHALL show a lane without an explicit focus as unset even when its
  open tickets or observed activity could suggest a focus.
- The session work report of [FR-048](./FR-048-session-work-monitor.md) SHALL include the
  lane focus only when the reporting session set it; a ticket, project or initiative focus
  names the monitor's scope, and no focus or a named focus leaves the whole team.
- The work snapshot (`agent-msg work snapshot`, version 2) SHALL carry the same current
  focus as the work report, using the shared record of `relay-work-wire`, without its
  summary, which is private text ([FR-066](./FR-066-bounded-work-history.md)).
- There SHALL be no other focus-setting command: free-text `agent-msg focus <text>`,
  `agent-msg work focus` and per-lane `agent-msg work scope` do not exist. Stored records
  of the earlier shapes are not read; an operator resets them by hand.

## Acceptance Criteria

| ID | Criteria | Verification |
|----|----------|--------------|
| FR-057-AC-1 | A lead's set command stores `{lane, session, target, summary, set_at_ms}` for its registered lane without changing another lane's value; an unsafe or oversized id, label or summary, or a lane that is not a full address, is refused. | Test |
| FR-057-AC-2 | A lead's clear command removes its registered lane's focus without changing another lane's value. | Test |
| FR-057-AC-3 | `agent-msg who --focus` lists each registered lane with its focus (kind, id, label, summary) and set time, or says the focus is unset. | Test |
| FR-057-AC-4 | With `--stale-after 30s`, a focus age of 30,001 ms is marked stale and remains visible. | Test |
| FR-057-AC-5 | With `--stale-after 30s`, focus ages of exactly 30,000 ms and future timestamps are not marked stale. | Test |
| FR-057-AC-6 | `--stale-after` accepts integer durations using only `s`, `m`, `h`, or `d` (for example `30s`); fractional, signed, unitless, unknown-unit, whitespace, and overflowing values are refused. | Test |
| FR-057-AC-7 | A registered lane with no explicit focus remains unset even when its open tickets or observed activity could suggest a focus. | Test |
| FR-057-AC-8 | A target is typed by prefix or ticket-id pattern; tickets resolve to identifier and title, projects and initiatives to UUID and name, named focuses to focus ID and name; an untyped, unknown or ambiguous target is refused and nothing is written. | Test |
| FR-057-AC-9 | `focus --show [--lane] [--json]` prints the record or its unset state with the stable field names; the session work report, the work snapshot (without the summary) and the dashboard carry the focus only for the session that set it, and a ticket, project or initiative focus names the monitor's scope. | Test |
| FR-057-AC-10 | Free-text `agent-msg focus <text>`, `agent-msg work focus` and `agent-msg work scope` are refused by the CLI. | Test |
| FR-057-AC-11 | A Linear read refused by a typed server-reserve hold stores the target by its syntax when that syntax is its stable id (ticket identifier, project or initiative UUID) and reports target details unrefreshed, with the reevaluation time in readable local time and consumer attribution only when the decision provides them; a project or initiative given by name, and every other read failure, refuses the focus. | Test |
| FR-057-AC-12 | A focus set by a session other than the one registered at its lane now is omitted from the work report and shown marked `stale (previous session)` by `who --focus` and `focus --show` (`current: false` in JSON); the registered session's focus is shown unmarked (`current: true`). | Test |

## Dependencies

- **Upstream**: [US-008](../usecase/US-008-review-program-status-from-reported-lane-facts.md)
- Named focus definitions are [FR-061](./FR-061-named-focus-definitions.md); a named focus is
  one kind of target.
- The session work report and dashboard scope are [FR-048](./FR-048-session-work-monitor.md).
