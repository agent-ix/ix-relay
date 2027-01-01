---
id: FR-033
title: "A registration is keyed to its session and records herdr's stable ids"
type: FR
relationships:
  - target: "ix://agent-ix/ix-relay/US-007"
    type: "implements"
---
# FR-033: A registration is keyed to its session and records herdr's stable ids

## Description

When a lead registers from a herdr pane, the store shall record, in addition to
the labels of [FR-006](./FR-006-registration-records-place.md), herdr's stable
workspace id, tab id and pane id and the harness session id, and shall hold at
most one registration per harness session id.

## Behavior

[FR-1576](../machines/FR-1576.md) owns the sole registration lifecycle.
Queue identity is canonical for the native session, never a nickname or alias.
M26-issued generation and current M16 revision distinguish new generations
and historical custody; retained old records grant no Live authority. Moves
and replacements require qualified owning events, original clocks and current
CAS. Native challenge schema1 retains its existing registration-epoch meaning;
that epoch cannot supply M26 generation.

- When the watcher sees a registered session id in a pane other than the
  registered one (a pane moved to another tab or workspace), the watcher shall
  update that registration's herdr ids and place within one place-refresh
  period, keeping its bus name.
- A session observation under a noncanonical queue is refused; it cannot create
  an alias, replace another generation or transfer original custody.
- The store shall never re-link a registration by labels alone.

## Acceptance Criteria

| ID | Criteria | Verification |
|----|----------|--------------|
| FR-033-AC-1 | Given a lead registered from pane `wB:p3` whose pane is moved to another tab, within 30 s plus one poll interval its registration records the new tab id and place and the same bus name. | Test |
| FR-033-AC-2 | For every sequence of registrations, no two registrations in the registry carry the same harness session id. | Test |
| FR-033-AC-3 | Given two panes with identical workspace and tab labels on one machine, a registration moves between them only when the registered session id is seen in the other pane. | Test |
| FR-033-AC-4 | Given a registration with no session id, the watcher never re-links it to another pane. | Test |
| FR-033-AC-5 | When a protected managed launch runs its native SessionStart hook, the hook forwards a bounded start receipt only after committing the event's exact session registration and verifying the same unique live Herdr pane and full lane address against the current relay directory lease. A missing or mismatched observation produces no receipt. | Test |
| FR-033-AC-6 | When a protected managed launch runs its native SubagentStart hook, the hook forwards the exact native agent ID under the verified parent session. The protected controller binds this identity to its current child assignment generation. Refuse a missing or mismatched parent or child identity. A child cannot enroll as a lead or inherit inbox access. | Test |
| FR-033-AC-7 | When a managed Stop or SubagentStop hook receives a current controller challenge, return a fresh placement receipt for the exact native identity and lease. A Codex Stop carrying an agent ID must match both the parent session and the child agent ID in the challenge. A cached observation or a receipt from a different event, lane, parent or child cannot answer the challenge. The opt-in evidence-only hook requires bounded stdin to reach EOF and contain exactly one Stop or SubagentStop JSON object, with optional surrounding JSON whitespace. It sends the receipt through the protected socket without touching registration, startup state, activity or the mailbox. After successfully sending the receipt, it exits zero and writes exactly one stdout line `{"schema":1,"status":"live_placement_sent"}`. Failure exits nonzero without a completion line. | Test |

## Dependencies

- **Upstream**: [US-007](../usecase/US-007-never-reach-the-wrong-lead-after-a-move.md)
- **Gap on `main`** (AGE-2033): partly built by
  [FR-043](./FR-043-moves-and-renames-are-followed-and-recorded.md). The watcher follows a
  session to the pane that hosts it and never by labels alone, and never relinks a
  registration with no session id (FR-033-AC-3 and AC-4). Not built: a registration
  records the pane and the place, not herdr's workspace and tab ids, so FR-033-AC-1's
  tab id is not recorded, and nothing enforces one registration per session id
  (FR-033-AC-2).
