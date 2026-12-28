---
id: FR-078
title: Fence Stop claims and post-turn reminders
type: FR
relationships:
  - target: "ix://agent-ix/ix-relay/FR-057"
    type: depends_on
  - target: "ix://agent-ix/ix-relay/FR-067"
    type: depends_on
---
# FR-078. Fence Stop claims and post-turn reminders

## Description

The relay SHALL verify the intended recipient and arbitrate one claim per
assignment and obligation transition across Stop, watcher and tick callers.
The board evaluates actionable evidence. A reminder only requests a fresh check.

An explicitly enabled Codex recovery watcher can register an independently
observed running build with an expiring lease for one recipient, ticket and
attempt. Relay verifies the coordinator, recipient, program and assignment
before issuing the lease. A wake requires terminal evidence for that same
attempt and spends the existing recovery claim in the guarded enqueue.

## Acceptance Criteria

| ID | Criteria | Verification |
|----|----------|--------------|
| FR-078-AC-1 | `agent-msg work recover` accepts one version 1 request. Require a matching live Herdr process, pane, session, unambiguous registration, program revision, ordered tickets and scope timestamp. Reject paused, stale, conflicting or intervening evidence. A post-turn request additionally requires an idle observation and closed-turn activity for the same session. | Test |
| FR-078-AC-2 | Observe spends nothing. Claim permits one local Stop response. Wake commits one reminder and its receipt with the same budget, without changing scope. A duplicate returns spent fingerprints so the board can check a different duty. Queue backlog, in-flight messages or another claim in the preceding ten seconds suppress a new effect. | Test |
| FR-078-AC-3 | At each budgeted or plain pop, suppress a reminder past thirty seconds, aimed at another queue, with a new session, worker change, changed activity, changed scope, updated program or active pause. Keep unrelated messages in order. Record removal without claiming delivery. | Test |
| FR-078-AC-4 | Advertise version 1 support in the expiring watcher heartbeat. A missing or legacy watcher must never receive a queue entry with private recovery metadata. A local claim needs no post-turn transport. | Test |
