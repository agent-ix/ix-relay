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
Socket mode SHALL NOT write relay messages into Codex terminal input. Explicit
`delivery = "herdr"` remains an operator-selected terminal transport.

## Acceptance Criteria

| ID | Criteria | Verification |
|----|----------|--------------|
| FR-075-AC-1 | An absent `[watcher] delivery` setting enables socket-first routing. Explicit `herdr` disables the Codex app-server adapter. Unavailable native delivery retains queued mail and never selects terminal input. | Test |
| FR-075-AC-2 | A Codex batch is submitted over the app-server WebSocket using `thread/queue/add` and the registration's exact verified session id; the watcher records queue acceptance as distinct delivery evidence. It does not load, resume, or restart a thread. The durable queue addresses the exact registered session even when its active embedded server uses --no-daemon. The watcher never loads a duplicate server-side thread. | Test |
| FR-075-AC-3 | Before queue submission the watcher durably records the relay batch and stable client message id. On retry or watcher restart it checks the Codex queue and recent thread history. A confirmed accepted batch is not submitted twice; unresolved attempts renew their in-flight lease and hold newer batches for that lead. | Test |
| FR-075-AC-4 | Definite pre-submission failures and explicit rejections return mail to the queue. A timeout, lost response, or other ambiguous result retains the batch in flight for reconciliation. Neither case types into Codex; an unsent composer draft remains unchanged. | Test |
| FR-075-AC-5 | The watcher selects the Codex app-server adapter from the verified registration's harness kind. Claude's inbox-socket, receipt, and settlement behavior remains available independently. | Test |
| FR-075-AC-6 | The watcher reports the effective Codex endpoint, observation time, transport condition, exact session when known, and unresolved attempt count without message content. Doctor distinguishes absent or stale observations, transport failures, and queue acceptance; acceptance is never described as consumption. | Test |
| FR-075-AC-7 | The adapter accepts the supported installed Codex initialization, queue, and history schemas and rejects malformed fields or unsupported shapes before claiming acceptance. | Test |
| FR-075-AC-8 | Real-session acceptance verifies idle and working delivery, unchanged composer drafts, exact recipient identity and per-terminal environment isolation for the selected launch mode. A claim about the selected launch mode requires consumption in the original receiving terminal. | Demonstration |

| FR-075-AC-9 | When the supplied startup unit is enabled, the host requests idempotent daemon start at login and every 30 seconds after each start job finishes. The unit never invokes restart or bootstrap and leaves an already-running daemon in place. | Demonstration |

## Operating Notes

The Codex daemon app-server must already be running and accepting connections. The
watcher does not start, load, resume, or restart Codex threads. `CODEX_HOME` selects the
app-server control socket; when unset, the standard `~/.codex` home is used. Embedded and shared servers can have separate loaded-thread lists while consuming
the same durable queue. Absence from thread/loaded/list alone is not a delivery
failure. Real-session acceptance requires consumption in the original terminal.

## Dependencies

Native routing extends [FR-044](./FR-044-watcher-delivers-through-claude-codes-inbox-socket.md) and requires an available managed Codex endpoint sharing the receiving server's durable queue.
