---
id: FR-19430
title: "Relay messages to an exact managed OpenShell lead"
type: FR
relationships:
  - target: "ix://agent-ix/ix-relay/FR-010"
    type: "extends"
  - target: "ix://agent-ix/ix-relay/FR-031"
    type: "extends"
  - target: "ix://agent-ix/ix-relay/FR-075"
    type: "extends"
---
# FR-19430: Relay messages to an exact managed OpenShell lead

## Description

The relay can address a managed Codex lead from the immutable handle emitted by
`aidlc lead spawn`. Native delivery uses the existing relay and stock OpenShell
commands. A lane address never authorizes a different sandbox or thread, and a
failed native transport never falls through to Herdr terminal input.

## Acceptance Criteria

| ID | Criteria | Verification |
|----|----------|--------------|
| FR-19430-AC-1 | Registration validates the complete spawn handle and routes the exact native generation through M16 admission; only the owning watcher publishes an eligible M16 binding through M15. Repeating the exact handle preserves its original business disposition. Changed handle/native generation or conflicting ownership cannot create a second Live holder. | Test |
| FR-19430-AC-2 | Before possible exec persist the exact original operation correlation, gateway, workspace, immutable sandbox, thread and source receipt. Scoped gets before/after stock name-scoped exec compare the saved handle. Authoritative absent/stopped/replaced identity before exec is undeliverable with no operation; after possible exec it records recipient unavailability separately and preserves ambiguous original custody. Uncertain reads remain in flight. | Test |
| FR-19430-AC-3 | Native exec receives only values explicitly approved by the launch manifest. It does not inherit host environment or credentials. Fixture inputs are passed explicitly and are not included in ordinary registrations. | Test |
| FR-19430-AC-4 | Parse and preserve attributable completed original thread/turn output even when the subsequent identity check sees retirement. One original message uses one native turn; retain one durable reply intent to its original sender across retirement before reply commit, restart and duplicate settlement. Atomic reply enqueue/idempotency is keyed by pinned original thread/source receipt and never sends to a replacement sandbox/thread. Late managed proof is historical under original P4 and cannot acknowledge current consumption. | Test |
| FR-19430-AC-5 | Authoritative absence/stopped/replaced identity before possible exec is undeliverable. After possible exec, retirement and lost answers retain original operation evidence, ambiguity and possible-effect fence until authoritative reconciliation; no replacement or automatic resend follows. Original managed P4 failure is logical and does not prove physical nonexecution. | Test |
| FR-19430-AC-6 | Native commands run on one bounded in-process worker outside the shared watcher tick. The watcher retains the popped batch in the existing in-flight lease and commits settlement only after worker completion. At most one native task is active, and a recipient with an outstanding task is not popped again. | Test |
| FR-19430-AC-7 | One native binding is current. Qualified M16 replacement/retirement retains its exact handle/run-unique lane as a non-routable tombstone and durably requests M22 recovery. Retirement itself neither settles nor deletes queued, in-flight, Fleet, native-operation or wake originals. Stopped/deleted/absent sandbox after possible exec cannot prove no-effect; preserve its correlation, custody and original reply intent. Old directory proofs cannot enqueue after retirement. | Test |
| FR-19430-AC-8 | Registration returns a unique run token to the registering run and retains its verifier only in the established private Relay native credential store. The run stages the token in an owner-only local artifact before that store's commit and promotes it after commit, preserving interrupted-commit recovery. Exact-handle retry preserves the original verifier; rotation requires the exact old token and a CAS against the original credential record and current native binding. Read-only owner qualification supplies a nonsecret scoped reference; unavailable qualification refuses the credential write. Exact client executable, HOME/XDG profile and approved native environment remain only in that private store. New registration observations, replay receipts, outbox and Debug diagnostics contain only the nonsecret native recipient projection, never verifier, credential or credential-bearing native environment/manifest values. Withdrawal credentials pass transiently to their owner verifier. Withdrawal consent, gateway unreachability and token possession establish neither M26 generation nor provider termination, lane retirement or final M22 acknowledgement. Qualified retirement still needs its independent declared evidence. | Private Redis and CLI tests |
| FR-19430-AC-9 | The durable original-operation journal admits at most 10,000 retained operations and one unresolved operation per exact recipient; output is bounded at 1 MiB and reply at existing MAX_MESSAGE_BYTES. Full, oversized or unreadable evidence retains original custody and refuses admission, never fabricates no-execution. Unresolved operations and pending replies survive receipt retention and cannot be pruned by the seven-day receipt age. | Test |

## Operating Notes

The original-operation journal is bounded by the existing receipt cap of 10,000
retained operations, with one unresolved operation per exact recipient. Retained
output is at most 1 MiB and a reply respects existing `MAX_MESSAGE_BYTES`.
Full, oversized or unreadable evidence holds the original and refuses new
admission. Unresolved operations and pending replies are never pruned; existing
seven-day receipt retention cannot delete them or establish no-execution.


R11 recipient availability and original operation outcome are distinct. Before
possible exec, authoritative exact stopped/absent/replaced identity is
undeliverable with no operation. Before exec persist the original gateway,
workspace, immutable sandbox, thread, source receipt and operation correlation.
After possible exec, retirement/unregister records unavailability separately and
retains ambiguous original custody until reconciliation; it cannot prove no
effect or authorize a replacement send. Attributable completed-turn output is
parsed and retained even if the subsequent identity check observes retirement.
Its late evidence may be historical. Preserve one durable reply intent to the
original sender across consumption, retirement before reply commit and restart;
idempotent reply settlement never forwards to a replacement sandbox/thread.
These post-exec custody rules qualify AC-2, AC-4, AC-5 and AC-7: a registration
fence prevents a new execution, not recovery of the original reply intent.

`agent-msg send` reports enqueue separately from watcher delivery. The watcher
records a confirmed native delivery or a typed undeliverable result; an
ambiguous exec is not retried as though it were absent. `CODEX_THREAD_ID` is
derived only from the validated spawn handle for the resumed process. The
handle/manifest registration contract trusts the owner-only file emitted by
SPAWN; it is not cryptographic same-user authentication.

The private Relay native credential store retains only the run-token digest,
the exact provider/client coordinates and its qualified nonsecret owner reference.
It cannot publish a lane, admit Live or settle custody. Its old-token CAS remains
separate from M16 lifecycle selection. The registering run keeps the token in
the owner-only sidecar next to its handle. The observation/replay projection is
only the exact nonsecret recipient handle. Unknown owner qualification, a stale
native binding or a credential CAS conflict preserves the existing private
record. Runtime may implement the same read-only qualification interface only
under its actual approved owner contract; no provider is inferred from its name.

## Dependencies

- FR-1581, FR-1582 and FR-1583 own original custody, R11 route disposition and
  immutable managed deadline/failure. FR-081 owns ordinary validity preparation.
