---
id: FR-079
title: Invalidate fleet observations and reserve approved tickets
type: FR
relationships:
  - target: "ix://agent-ix/ix-relay/FR-072"
    type: depends_on
  - target: "ix://agent-ix/ix-relay/FR-078"
    type: depends_on
---
# FR-079. Invalidate fleet observations and reserve approved tickets

## Description

Fresh unique recipient authority is the exact current M15 result and Live M16
generation, address index, fence and original approved P15 lease from
[FR-1575](../machines/FR-1575.md) and [FR-1576](../machines/FR-1576.md).
Assignment and replenishment compare that owning cut and Relay clock before
writing scope or mail. A legacy registration or independent fixed age check
cannot authorize the write.

The relay SHALL publish bounded, redacted hints for deterministic coordination and provide atomic consumption of planner-approved ticket lists. The trusted ix-board orchestrator validates its own identity, process, policy, inventory and eligibility against current tracker evidence before submitting a change.

## Acceptance Criteria

| ID | Criteria | Verification |
|----|----------|--------------|
| FR-079-AC-1 | Emit versioned lane activity invalidations for lead lifecycle events and recognized worker tools through the existing watcher spool. Omit ordinary tool activity and private payloads. Retain capture and observation times, trim at 4,096 records and one day, and keep activity functional if invalidations fail. | Test |
| FR-079-AC-2 | Successful scope, move, pause, resume and program changes invalidate the affected address or program. A repeated claim creates no additional invalidation. Consumers re-read authority and periodically reconcile. | Test |
| FR-079-AC-3 | Check the exact stored program, planner approval, orchestrator, queue, roster, fresh unique session, pauses and scope revision. Only append explicitly approved ticket IDs in order. Preserve prior references and description. Reject competing reservations and changes to the references used for membership expansion. | Test |
| FR-079-AC-4 | Atomically consume appended tickets once per live approval. Keep them spent across lane clears and unrelated program edits. Drop spent records on approval retirement. Refused writes consume nothing. | Test |
| FR-079-AC-5 | Appends send no ordinary mail. Defer while the recipient has queued or in-flight ordinary mail, a valid scoped wake, or a scoped wake with a live delivery lease so a pending reminder can be acknowledged against its original revision. A stale scoped wake with no live delivery lease cannot prevent an append, even if the consumer has stopped. Carry prior ticket timestamps and recovery claims forward, and assign new tickets the append time. Every actual change still advances the scope revision. | Test |

The versioned field `epoch:<folded address>` in `lane:scope-versions` stores the decimal string `revision`, numeric `set_at_ms` and `tickets` map of ticket ID to original assignment time. Use only for the matching lane revision and scope timestamp. Direct lane-scope replacement, clear and move invalidate this field. Ordinary `Relay::assign` replacements follow the assignment-epoch rule in [FR-072](./FR-072-assignment-sends-the-message-and-sets-the-lane-scope.md).

## Dependencies

- [FR-072](./FR-072-assignment-sends-the-message-and-sets-the-lane-scope.md) owns ordinary assignment commits.
- [FR-078](./FR-078-work-recovery.md) owns the recovery claims carried across approved appends.
