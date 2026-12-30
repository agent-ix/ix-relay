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
| FR-19430-AC-2 | The watcher performs a scoped sandbox get immediately before and after stock name-scoped exec and compares gateway scope, workspace, name, immutable sandbox ID, and Ready state against the saved handle. A changed or absent target is undeliverable; an uncertain read remains in flight. The installed CLI does not expose an exec-by-ID selector, so the pre/post checks are the accepted available binding. | Test |
| FR-19430-AC-3 | Native exec receives only values explicitly approved by the launch manifest. It does not inherit host environment or credentials. Fixture inputs are passed explicitly and are not included in ordinary registrations. | Test |
| FR-19430-AC-4 | A completed resume is accepted only when its thread and completed turn evidence match the handle. One original relay message is sent per native turn, and its final assistant message returns only to that original sender. Reply enqueue and its idempotency marker are atomic in Redis, keyed by the pinned thread and immutable source receipt identity; enqueue is fenced by the exact current native registration, so a late completion cannot enqueue after unregister. Repeated settlement after restart or lease reap does not duplicate the reply. | Test |
| FR-19430-AC-5 | Only authoritative absence, stopped state, or exact identity replacement is terminal and reported as undeliverable. A temporary or uncertain OpenShell result remains queued or in flight for reconciliation. | Test |
| FR-19430-AC-6 | Native commands run on one bounded in-process worker outside the shared watcher tick. The watcher retains the popped batch in the existing in-flight lease and commits settlement only after worker completion. At most one native task is active, and a recipient with an outstanding task is not popped again. | Test |
| FR-19430-AC-7 | At most one native binding for a lane is current. Replacing or explicitly unregistering a native binding preserves its exact handle and run-unique lane as a non-routable tombstone; unregister accepts only the matching owner-only handle and exact provider readback. Queued messages are settled undeliverable. In-flight messages are settled only when exact provider readback proves the sandbox stopped, deleted or absent; an active sandbox with in-flight mail is refused atomically. The current directory lease is filtered so old directory proofs cannot enqueue after unregister. Ordinary Herdr delivery behavior is unchanged. | Test |
| FR-19430-AC-8 | Registration mints a unique run token, returns it to the registering run, and persists only a verifier with the exact native registration. The run stages the token in an owner-only local artifact before the Redis verifier commit and promotes the staged token after commit, so retries can recover either side of an interrupted commit. Re-registering an exact handle preserves the current verifier unless its current token is presented to authorize rotation. Each registration records the exact OpenShell executable and HOME/XDG roots used by its client; unregister uses those recorded values instead of ambient PATH/XDG settings. When the registered gateway is unreachable, unregister is refused without that registration's exact token and succeeds with it only when no native delivery is in flight; uncertain in-flight receipts remain untouched. Reachable gateways still require the existing exact provider readback. | Private Redis and CLI tests |

## Operating Notes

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
