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
| FR-19430-AC-1 | Registration validates the complete spawn handle and publishes its lane and native target atomically. Repeating the exact handle is idempotent. A same-name handle conflict or an ordinary Herdr registration at the lane is refused before either record is changed. | Test |
| FR-19430-AC-2 | Before possible exec persist the exact original operation correlation, gateway, workspace, immutable sandbox, thread and source receipt. Scoped gets before/after stock name-scoped exec compare the saved handle. Authoritative absent/stopped/replaced identity before exec is undeliverable with no operation; after possible exec it records recipient unavailability separately and preserves ambiguous original custody. Uncertain reads remain in flight. | Test |
| FR-19430-AC-3 | Native exec receives only values explicitly approved by the launch manifest. It does not inherit host environment or credentials. Fixture inputs are passed explicitly and are not included in ordinary registrations. | Test |
| FR-19430-AC-4 | Parse and preserve attributable completed original thread/turn output even when the subsequent identity check sees retirement. One original message uses one native turn; retain one durable reply intent to its original sender across retirement before reply commit, restart and duplicate settlement. Atomic reply enqueue/idempotency is keyed by pinned original thread/source receipt and never sends to a replacement sandbox/thread. Late managed proof is historical under original P4 and cannot acknowledge current consumption. | Test |
| FR-19430-AC-5 | Authoritative absence/stopped/replaced identity before possible exec is undeliverable. After possible exec, retirement and lost answers retain original operation evidence, ambiguity and possible-effect fence until authoritative reconciliation; no replacement or automatic resend follows. Original managed P4 failure is logical and does not prove physical nonexecution. | Test |
| FR-19430-AC-6 | Native commands run on one bounded in-process worker outside the shared watcher tick. The watcher retains the popped batch in the existing in-flight lease and commits settlement only after worker completion. At most one native task is active, and a recipient with an outstanding task is not popped again. | Test |
| FR-19430-AC-7 | One native binding is current. Replacement/unregister retains exact handle/run-unique lane as a non-routable tombstone with owner-only authorization and exact provider readback. Definitely-unsubmitted queued mail may settle undeliverable. Stopped/deleted/absent sandbox after possible exec cannot settle the original operation as no-effect; preserve its correlation, custody and original reply intent. Active in-flight unregister is refused atomically. Old directory proofs cannot enqueue after unregister; ordinary Herdr remains functional. | Test |
| FR-19430-AC-8 | Registration mints a unique run token, returns it to the registering run, and persists only a verifier with the exact native registration. The run stages the token in an owner-only local artifact before the Redis verifier commit and promotes the staged token after commit, so retries can recover either side of an interrupted commit. Re-registering an exact handle preserves the current verifier unless its current token is presented to authorize rotation. Each registration records the exact OpenShell executable and HOME/XDG roots used by its client; unregister uses those recorded values instead of ambient PATH/XDG settings. When the registered gateway is unreachable, unregister is refused without that registration's exact token and succeeds with it only when no native delivery is in flight; uncertain in-flight receipts remain untouched. Reachable gateways still require the existing exact provider readback. | Private Redis and CLI tests |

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

Registration stores only a digest of its run token in Redis. The registering
run persists the returned token in the owner-only sidecar next to its handle;
unregister uses it only when provider readback proves the recorded gateway
unreachable.

## Dependencies

- FR-1581, FR-1582 and FR-1583 own original custody, R11 route disposition and
  immutable managed deadline/failure. FR-081 owns ordinary validity preparation.
