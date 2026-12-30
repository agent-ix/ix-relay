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
`delivery = "herdr"` remains an operator-selected terminal transport. Resolve
an authenticated Board wake for an embedded process into its own queue home,
which can differ from the shared daemon's home.

## Acceptance Criteria

| ID | Criteria | Verification |
|----|----------|--------------|
| FR-075-AC-1 | An absent `[watcher] delivery` setting enables socket-first routing. Explicit `herdr` disables the Codex app-server adapter. Unavailable native delivery retains queued mail and never selects terminal input. | Test |
| FR-075-AC-2 | A Codex batch is submitted over the app-server WebSocket using `thread/queue/add` and the registration's exact verified session id; the watcher records queue acceptance as distinct delivery evidence. It does not load, resume, or restart a thread. The watcher never loads a duplicate server-side thread. | Test |
| FR-075-AC-3 | Before queue submission the watcher durably records the relay batch and stable client message id, syncing the record and its directory. A batch without an attempt record was never submitted, so the watcher submits it without reading the Codex queue or history. A batch with an attempt record is never submitted again. The watcher searches the Codex queue, then thread history newest first, until it finds the client id, history ends, or it reaches a turn that completed more than five minutes before the record was written; a turn that completed that early is never taken as a match. Each search stops at a fixed per-tick time budget after reading at least one history page and resumes from its history cursor on the next tick, so a long history is eventually searched to its end. An unfinished search keeps the batch in flight and is never a refusal. A confirmed accepted batch is not submitted twice; unresolved attempts renew their in-flight lease and hold newer batches for that lead. When a search confirms an attempt and its acknowledgment succeeds, the watcher clears the record even if the batch is no longer in flight, so mail reaped after its lease expired returns through the store's marked redelivery; a failed acknowledgment keeps the record. | Test |
| FR-075-AC-4 | Definite pre-submission failures and explicit rejections return mail to the queue. A timeout, lost response, or other ambiguous result retains the batch in flight for reconciliation. Neither case types into Codex; an unsent composer draft remains unchanged. | Test |
| FR-075-AC-5 | The watcher selects the Codex app-server adapter from the verified registration's harness kind. Claude's inbox-socket, receipt, and settlement behavior remains available independently. | Test |
| FR-075-AC-6 | The watcher reports the effective Codex endpoint, observation time, transport condition, exact session when known, and unresolved attempt count without message content. For each session it reports the condition of the last native delivery, a typed reason when that delivery was not confirmed, and when it was observed. Doctor distinguishes absent or stale observations, transport failures, and queue acceptance; acceptance is never described as consumption. Doctor names the reason for a session whose last native delivery was refused or not sent, and reports a failure, never a healthy relay, while that observation is at most five minutes old. | Test |
| FR-075-AC-7 | The adapter accepts the supported installed Codex initialization, queue, and history schemas, including fields a later Codex release adds to any response. It rejects a missing required field or a malformed field before claiming acceptance. The watcher's own requests and on-disk records keep rejecting unknown fields. | Test |
| FR-075-AC-8 | Real-session acceptance verifies idle and working delivery, unchanged composer drafts, exact recipient identity and per-terminal environment isolation for the selected launch mode. A claim about the selected launch mode requires consumption in the original receiving terminal. | Demonstration |
| FR-075-AC-9 | When the supplied startup unit is enabled, the host requests idempotent daemon start at login and every 30 seconds after each start job finishes. The unit never invokes restart or bootstrap and leaves an already-running daemon in place. | Demonstration |
| FR-075-AC-10 | For an authenticated Board recovery wake to an embedded Codex session with a dedicated home, verify the exact foreground process and Herdr session before using that home's queue. Start a short-lived stock app server with an owner-only socket directory under any supported host umask. Its published path is ready when it resolves to a Unix socket, including when Codex publishes an alias. Verify the peer and its queue home before submission, and retain the home with the attempt for reconciliation. Report a readiness timeout as `endpoint_missing` with `no_response` in the session observation and requeue the unsent wake. Treat queue acceptance and native consumption as separate evidence. | Test |
| FR-075-AC-11 | A managed Fleet assignment sent through the Codex queue is acknowledged only when its exact native turn is verified within the Fleet consumption window. | Test |

## Fleet Consumption

The watcher selects this settlement path from an internally minted managed assignment
that survives final delivery preparation and names the verified recipient and native
session. Before submission the watcher durably records the original claims and a
SHA-256 fingerprint of the exact native text input. Redis moves the original claim
rows atomically into exclusive Fleet custody after verifying the current assignment.
Ordinary pops and reaping can only reach inbox and in-flight rows. Deploy the new
Hook and watcher together for managed Codex lanes. The Hook lets the watcher handle
Fleet originals and continues delivering unrelated mail. Redis reserves the same
native session against later Fleet input when it takes custody. The watcher can
defer other deliveries to that lead while settling the active submission. The Hook
and plain inbox can continue handling unrelated mail.

Queue acceptance preserves Fleet custody. The watcher reads the assigned
thread's full native history for a user item with both the original client message ID
and the exact input fingerprint. The success receipt records the native session, turn,
and client message ID on the original Relay receipt and attempt. A scan that stops
before reading a contiguous history interval cannot prove absence. The watcher also
persists each original's older-history cursor for exact positive evidence. `agent-msg fleet-receipt --recipient
AGENT --original ID --attempt ID` returns the separate schema 1 record. It shows
queue acceptance and native consumption independently. The recorded time is the
watcher's first verified observation, which may be later than the provider event.
The legacy receipt stream uses its existing `codex_queued` evidence for verified
queue acceptance and retains its existing wire format.

The window is 45 seconds, the controlled gate's observation period. It starts at the
watcher's verified queue acceptance. If the add response is unavailable, it starts at
the persisted submission attempt, with acceptance still unverified. An exact matching
queue item establishes acceptance for that lost-reply path. Complete native history
with known acceptance and no exact turn by the deadline yields
`codex_accepted_not_consumed`. The reasons `codex_acceptance_unverified` and
`codex_consumption_unverified` identify evidence gaps. The `observed_late` receipt
field records a matching turn first verified after the deadline. Until the old
submission is shown to have reached its native turn, Redis withholds later Fleet
assignments for that same native session. After the active attempt ends, this hold
applies only to managed Fleet mail.

Redis commits settlement, receipt changes, and release of Fleet custody in the same
transaction. A repeated settlement reads back the exact committed decision after a
lost response. Events observed after the deadline never resubmit the native item.

## Operating Notes

The Codex daemon app-server must already be running and accepting connections. The
watcher does not start, load, resume, or restart Codex threads. `CODEX_HOME` selects the
app-server control socket; when unset, the standard `~/.codex` home is used. Embedded and shared servers can have separate loaded-thread lists and separate
queues. The embedded recovery path reads the foreground process's home on Linux.
Absence from thread/loaded/list alone is not a delivery
failure. Real-session acceptance requires consumption in the original terminal.

## Dependencies

Native routing extends [FR-044](./FR-044-watcher-delivers-through-claude-codes-inbox-socket.md) and requires an available managed Codex endpoint sharing the receiving server's durable queue.
