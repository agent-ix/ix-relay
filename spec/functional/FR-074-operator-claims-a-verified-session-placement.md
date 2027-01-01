---
id: FR-074
title: "An operator can bind a socket-verified session to a named Herdr pane"
type: FR
relationships:
  - target: "ix://agent-ix/ix-relay/FR-033"
    type: "depends_on"
  - target: "ix://agent-ix/ix-relay/FR-044"
    type: "depends_on"
  - target: "ix://agent-ix/ix-relay/FR-047"
    type: "depends_on"
  - target: "ix://agent-ix/ix-relay/FR-053"
    type: "depends_on"
---
# FR-074: An operator can bind a socket-verified session to a named Herdr pane

## Description

An operator may repair a session placement after a harness hands a conversation to a
background job that Herdr does not associate with the pane. The operator names the exact
three-part relay address and pane. ix-relay verifies the caller from its own live session
socket record and verifies the pane exists in the local Herdr topology. The explicit
claim requests the owning M16 operator/native authority; it does not itself prove
native generation or authorize attachment. ix-relay infers no window-to-job link.

## Behavior

[FR-1576](../machines/FR-1576.md) owns claim, displacement, cancellation,
successor admission and finality. An observation identifies the exact old
binding and proposed successor separately. Qualified operator, M26 generation,
topology and role/home evidence alone select T14. Its committed result is a
held replacement intent; the command reports the hold without announcing
a new Live registration or completed replacement. The actual successor must
independently reach T05 Live under that hold before T15/T18 emits success.
M22 retains original mail disposition and final acknowledgement. Empty lists
and kind strings grant no claim, forwarding, fence-clear or prune authority.

- `agent-msg register --claim <server:workspace:tab> --pane <pane-id>` shall be available only
  to an interactive command and shall require both options together.
- The command shall derive the caller session from its own process ancestry and validate the
  same live pid and start time against that session's Claude Code record, including its usable
  inbox socket. Inherited pane variables and job metadata shall not establish caller identity.
- The command shall read local Herdr and require the exact named pane to exist, with one
  addressable three-part location, without requiring Herdr to claim that the pane hosts the
  caller session. These checks supply endpoint observations for the owning
  operator/native decision, not the attachment authority.
- The command shall refuse when another live registration already owns the requested address,
  when the named pane or caller session is ambiguous, or when either verification fails.
- The command shall submit the old binding and proposed session to M16 and
  return its exact admitted held intent. T14 fences the old holder without
  promoting the successor or moving mail. T05 and T15/T18 separately establish
  actual successor Live and final replacement. Cache hints grant no authority;
  original custody remains until M22 final acknowledgement and M16 pruning.
- The new registration shall preserve socket-only delivery and session-bound queue identity
  from FR-033, FR-044 and FR-047. The command shall not type into the pane.
- When a session is live and verified by its socket but has no matching Herdr session
  association, `agent-msg doctor` shall identify the stale placement.
- When `agent-msg doctor` identifies a stale placement, it shall print the claim command form
  without choosing a pane or address.

## Acceptance Criteria

| ID | Criteria | Verification |
|----|----------|--------------|
| FR-074-AC-1 | Given exact live socket/native and pane observations plus independently qualified operator, M26, topology and role/home evidence, the claim command returns the exact M16 held intent, fences the old holder and preserves queues/deadlines without promoting a successor. Missing, reused, inherited, unqualified or ambiguous observations change no lifecycle or custody. | Test |
| FR-074-AC-2 | Given an admitted claim, only actual T05 successor Live and T15/T18 final replacement enable its current M15 resolution; M22 retains old queued/in-flight originals until its exact acknowledgement. The claim command neither forwards mail nor types into a pane nor reports replacement success during the hold. | Test |
| FR-074-AC-3 | Given a live socket-verified caller with a stale launcher registration and no matching Herdr session association, `agent-msg doctor` names the recovery command form but does not guess the address or pane. | Test |

## Dependencies

- Builds on [FR-033](./FR-033-registration-keyed-to-session-and-herdr-ids.md) for immutable
  session queues, [FR-044](./FR-044-watcher-delivers-through-claude-codes-inbox-socket.md) for
  socket delivery, and [FR-047](./FR-047-herdr-placement-must-be-verified.md) for verified
  pane identity. FR-074 adds only the explicit operator assertion when Herdr does not expose
  the session-to-pane relationship.
