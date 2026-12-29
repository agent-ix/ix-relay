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
An authenticated Board recovery wake for a verified embedded Codex process uses
the settled Herdr prompt described in FR-075-AC-10. Explicit `delivery = "herdr"`
remains an operator-selected terminal transport.

## Acceptance Criteria

| ID | Criteria | Verification |
|----|----------|--------------|
| FR-075-AC-1 | An absent `[watcher] delivery` setting enables socket-first routing. Explicit `herdr` disables the Codex app-server adapter. Unavailable native delivery retains queued mail and never selects terminal input. | Test |
| FR-075-AC-2 | On the app-server route the watcher submits the registration's exact verified session id over the WebSocket with `thread/queue/add` and records queue acceptance as distinct delivery evidence. It does not load, resume, restart or create a duplicate server-side thread. | Test |
| FR-075-AC-3 | Before queue submission the watcher durably records the relay batch and stable client message id, syncing the record and its directory. A batch without an attempt record was never submitted, so the watcher submits it without reading the Codex queue or history. A batch with an attempt record is never submitted again. The watcher searches the Codex queue, then thread history newest first, until it finds the client id, history ends, or it reaches a turn that completed more than five minutes before the record was written; a turn that completed that early is never taken as a match. Each search stops at a fixed per-tick time budget after reading at least one history page and resumes from its history cursor on the next tick, so a long history is eventually searched to its end. An unfinished search keeps the batch in flight and is never a refusal. A confirmed accepted batch is not submitted twice; unresolved attempts renew their in-flight lease and hold newer batches for that lead. When a search confirms an attempt and its acknowledgment succeeds, the watcher clears the record even if the batch is no longer in flight, so mail reaped after its lease expired returns through the store's marked redelivery; a failed acknowledgment keeps the record. | Test |
| FR-075-AC-4 | Definite pre-submission failures and explicit rejections return mail to the queue. A timeout, lost response, or other ambiguous result retains the batch in flight for reconciliation. Neither case types into Codex; an unsent composer draft remains unchanged. | Test |
| FR-075-AC-5 | The watcher selects the Codex app-server adapter from the verified registration's harness kind. Claude's inbox-socket, receipt, and settlement behavior remains available independently. | Test |
| FR-075-AC-6 | The watcher reports the effective Codex endpoint, observation time, transport condition, exact session when known, and unresolved attempt count without message content. For each session it reports the condition of the last native delivery, a typed reason when that delivery was not confirmed, and when it was observed. Doctor distinguishes absent or stale observations, transport failures, and queue acceptance; acceptance is never described as consumption. Doctor names the reason for a session whose last native delivery was refused or not sent, and reports a failure, never a healthy relay, while that observation is at most five minutes old. | Test |
| FR-075-AC-7 | The adapter accepts the supported installed Codex initialization, queue, and history schemas, including fields a later Codex release adds to any response. It rejects a missing required field or a malformed field before claiming acceptance. The watcher's own requests and on-disk records keep rejecting unknown fields. | Test |
| FR-075-AC-8 | Real-session acceptance verifies idle and working delivery, unchanged composer drafts, exact recipient identity and per-terminal environment isolation for the selected launch mode. A claim about the selected launch mode requires consumption in the original receiving terminal. | Demonstration |

| FR-075-AC-9 | When the supplied startup unit is enabled, the host requests idempotent daemon start at login and every 30 seconds after each start job finishes. The unit never invokes restart or bootstrap and leaves an already-running daemon in place. | Demonstration |
| FR-075-AC-10 | Before submitting an authenticated Board recovery wake to the daemon, verify the foreground Codex process and exact Herdr session. For `--no-daemon`, use the settled, empty Codex composer. Recheck its process, session and state sequence immediately before prompting and wait for Herdr to observe work starting. Report a deferred or ambiguous attempt without recording successful transport when the prompt cannot be verified or work does not start. Leave a user draft intact. Never use this route to retry an earlier daemon submission. | Test |

## Operating Notes

The Codex daemon app-server must already be running and accepting connections. The
watcher does not start, load, resume, or restart Codex threads. `CODEX_HOME` selects the
app-server control socket; when unset, the standard `~/.codex` home is used. Embedded and shared servers may share a durable queue. A dedicated role home can
instead have its own queue. Absence from thread/loaded/list alone is not a delivery
failure. Real-session acceptance requires consumption in the original terminal.

## Dependencies

Native routing extends [FR-044](./FR-044-watcher-delivers-through-claude-codes-inbox-socket.md) and requires an available managed Codex endpoint sharing the receiving server's durable queue.
