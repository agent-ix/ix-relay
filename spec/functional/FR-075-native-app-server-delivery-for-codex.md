---
id: FR-075
title: "Codex messages use the daemon's native session queue"
type: FR
relationships:
  - target: "ix://agent-ix/ix-relay/FR-020"
    type: "constrains"
  - target: "ix://agent-ix/ix-relay/FR-044"
    type: "extends"
---
# FR-075: Codex messages use the daemon's native session queue

## Description

When native socket delivery is enabled, the watcher SHALL deliver to a verified Codex
session through the Codex app-server queue. This lets the daemon wake an idle loaded
thread and queue messages for a working thread without typing into its chat input.
The existing Herdr path remains the fallback only when the app-server definitely did
not accept a batch.

## Acceptance Criteria

| ID | Criteria | Verification |
|----|----------|--------------|
| FR-075-AC-1 | An absent `[watcher] delivery` setting enables socket-first routing. Explicit `herdr` disables the Codex app-server adapter. When the Codex socket is definitely unavailable before submission, the watcher may use the existing Herdr delivery path. | Configuration and route tests |
| FR-075-AC-2 | A Codex batch is submitted over the app-server WebSocket using `thread/queue/add` and the registration's exact verified session id; the watcher records queue acceptance as distinct delivery evidence. It does not load, resume, or restart a thread. A loaded session started with or without `--no-daemon` can receive while the app-server is available. | Adapter, receipt, and live acceptance tests |
| FR-075-AC-3 | Before queue submission the watcher durably records the relay batch and stable client message id. On retry or watcher restart it checks the Codex queue and recent thread history. A confirmed accepted batch is not submitted twice; unresolved attempts renew their in-flight lease and hold newer batches for that lead. | Unit, restart, and Redis integration tests |
| FR-075-AC-4 | Only a definite pre-acceptance absence or explicit queue rejection may fall back to `herdr agent prompt`. A timeout, lost response, or other ambiguous result never triggers a second transport; the batch stays in flight until acceptance can be reconciled. | Transport and route tests |
| FR-075-AC-5 | The watcher selects the Codex app-server adapter from the verified registration's harness kind. Claude's inbox-socket, receipt, and settlement behavior remains available independently. | Route and Claude regression tests |

## Operating Notes

The Codex daemon app-server must already be running and accepting connections. The
watcher does not start, load, resume, or restart Codex threads. `CODEX_HOME` selects the
app-server control socket; when unset, the standard `~/.codex` home is used. A session
started with `--no-daemon` can receive through the shared daemon when its thread is
loaded there.
