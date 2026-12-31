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
thread without typing into its chat input.
Codex reads one queued item per finished turn, so an item queued for a working
thread can be read hours later. The watcher SHALL therefore keep mail in the relay
inbox until the thread can read it next, where its age is still computed and a
replaced assignment is still suppressed.
Socket mode SHALL NOT write relay messages into Codex terminal input, with one
exception. An embedded Codex process has no control socket, so nothing but its
terminal reaches a turn it is running. An assignment order that waited for the end
of that turn would leave the lane working on a replaced order, so a managed
assignment order, and no other event, may be typed into such a turn
(FR-075-AC-17). The states of a message, the events that move it and the choice of the
Codex home are in [FR-082](./FR-082-codex-lane-delivery-state-machine.md). Explicit
`delivery = "herdr"` remains an operator-selected terminal transport. Resolve
an authenticated Board wake for an embedded process into its own queue home,
which can differ from the shared daemon's home.

## Acceptance Criteria

| ID | Criteria | Verification |
|----|----------|--------------|
| FR-075-AC-1 | An absent `[watcher] delivery` setting enables socket-first routing. Explicit `herdr` disables the Codex app-server adapter. Unavailable native delivery retains queued mail and never selects terminal input; the only terminal input is the assignment order of FR-075-AC-17. | Test |
| FR-075-AC-2 | A Codex batch is submitted over the app-server WebSocket using `thread/queue/add` and the registration's exact verified session id; the watcher acknowledges the batch with distinct Codex delivery evidence once the item has left the queue for a turn. It does not load, resume, or restart a thread. The watcher never loads a duplicate server-side thread. | Test |
| FR-075-AC-3 | Before queue submission the watcher durably records the relay batch and stable client message id, syncing the record and its directory. A batch without an attempt record was never submitted, so the watcher submits it without reading the Codex queue or history. A batch with an attempt record is never submitted again. The watcher searches the Codex queue, then thread history newest first, until it finds the client id, history ends, or it reaches a turn that completed more than five minutes before the record was written; a turn that completed that early is never taken as a match. Each search stops at a fixed per-tick time budget after reading at least one history page and resumes from its history cursor on the next tick, so a long history is eventually searched to its end. An unfinished search keeps the batch in flight and is never a refusal. A confirmed accepted batch is not submitted twice; unresolved attempts renew their in-flight lease and hold newer batches for that lead, except an order put into a running turn (FR-075-AC-17), which holds nothing. The record names the Codex home whose queue holds the batch, also when the shared daemon serves it, and the attempt is reconciled only in that home, by whichever server reaches it, after a restart under another home too. A batch that complete reads find in neither the queue nor the history for 45 seconds was lost and returns marked as a redelivery. When a search confirms an attempt and its acknowledgment succeeds, the watcher clears the record even if the batch is no longer in flight, so mail reaped after its lease expired returns through the store's marked redelivery; a failed acknowledgment keeps the record. | Test |
| FR-075-AC-4 | Definite pre-submission failures and explicit rejections return mail to the queue. A timeout, lost response, or other ambiguous result retains the batch in flight for reconciliation. Neither case types into Codex; an unsent composer draft remains unchanged. A refused FR-075-AC-17 order returns to the inbox. One whose answer was lost, or whose typing Herdr did not confirm in time, is settled by what the thread's full history shows: it was read when a turn holds it, and lost when the turn it was put into is over and complete reads find it nowhere for 45 seconds. It is not sent again before that, and no elapsed time alone returns or dead-letters it. | Test |
| FR-075-AC-5 | The watcher selects the Codex app-server adapter from the verified registration's harness kind. Claude's inbox-socket, receipt, and settlement behavior remains available independently. | Test |
| FR-075-AC-6 | The watcher reports the effective Codex endpoint, observation time, transport condition, exact session when known, and unresolved attempt count without message content. For each session it reports the condition of the last native delivery, a typed reason when that delivery was not confirmed, and when it was observed. Doctor distinguishes absent or stale observations, transport failures, and queue acceptance; acceptance is never described as consumption. Doctor names the reason for a session whose last native delivery was refused or not sent, and reports a failure, never a healthy relay, while that observation is at most five minutes old. | Test |
| FR-075-AC-7 | The adapter accepts the supported installed Codex initialization, queue, and history schemas, including fields a later Codex release adds to any response. It rejects a missing required field or a malformed field before claiming acceptance. The watcher's own requests and on-disk records keep rejecting unknown fields. | Test |
| FR-075-AC-8 | Real-session acceptance verifies idle and working delivery, unchanged composer drafts, exact recipient identity and per-terminal environment isolation for the selected launch mode. A claim about the selected launch mode requires consumption in the original receiving terminal. | Demonstration |
| FR-075-AC-9 | When the supplied startup unit is enabled, the host requests idempotent daemon start at login and every 30 seconds after each start job finishes. The unit never invokes restart or bootstrap and leaves an already-running daemon in place. | Demonstration |
| FR-075-AC-10 | A Codex lane's mail goes to the queue of the home the lane works in: the home its registration names; without one, the home the verified live process in its registered pane works in; and the home of the shared daemon when this host cannot read the home of a process. The live process is asked once per delivery attempt, and an answer that comes after its tick is used by the next one. When the process or its session cannot be verified, its home is unknown and the mail stays in the inbox. What was learned about a thread, and a connection opened for it, serve only the home they came from: a lane that registers another home is asked about again. The lane's process is the one Codex process among the pane's foreground processes; two are ambiguous. A process without `CODEX_HOME` works in, and registers, the standard `~/.codex`. A home that the shared daemon serves is reached through that daemon. For an authenticated Board recovery wake to an embedded Codex session with a dedicated home, verify the exact foreground process and Herdr session before using that home's queue. Start a short-lived stock app server with an owner-only socket directory under any supported host umask. Its published path is ready when it resolves to a Unix socket, including when Codex publishes an alias. Verify the peer and its queue home before submission, and retain the home with the attempt for reconciliation. Report a readiness timeout as `endpoint_missing` with `no_response` in the session observation and requeue the unsent wake. Treat queue acceptance and native consumption as separate evidence. | Test |
| FR-075-AC-11 | Managed Fleet consumption requires the exact attributed native input and full original binding/current scope strictly before original P4. Acceptance, absence, deleted thread/home and delete alone do not consume or restore. Verified take-back and original deadline expiry produce one Failed with evidence/quarantine and possible-effect fence; late proof is historical with no ack or resend. Bounded paged/per-turn reads preserve unknown on cuts, failures or lost answers. | Test |
| FR-075-AC-12 | `relay-watcher codex-queue list` shows every thread of this host with unread queued input: thread, addressed lane when a queued assignment names one, item counts, oldest and newest age, and each queued assignment. It enumerates threads from the queue store read-only and reads the items through the daemon. `codex-queue prune` deletes only through `thread/queue/delete`, and only input that carries both the relay's signed header and a relay client id; any other queued input is counted and left. `--older-than` selects by queue age and `--superseded-assignments` selects every queued assignment that a later one for the same lane follows on the same thread; an item that also carries other text is not selected as superseded. A run without a selector is refused. `--dry-run` deletes nothing. A real run writes each item to an owner-only record before deleting it, prints it and ends with totals. Each request has the adapter's time limit, and a thread that fails is reported without stopping the others. | Test |
| FR-075-AC-13 | The watcher submits a batch only when the recipient's thread is not in a turn and no relay item waits unread in that thread's Codex queue. Until then the mail stays in the relay inbox, where the Codex hook also reads it at the end of the turn. The operator is told once when the oldest message waits longer than FR-044-AC-21 allows, whatever holds it. The thread is in a turn when the daemon reports it active, or, for a thread the daemon has not loaded, when its newest turn has no completion time and Herdr does not show the registered session idle or done. Age, checked-at time and supersession are computed at that hand-over, so a message sent at T to a recipient busy until T+2h is read with an age of about two hours, and an assignment replaced in between is not read at all. The stored sent time never changes. | Test |
| FR-075-AC-14 | Accepted input retains original in-flight custody until exact consumption or an owning terminal disposition. Ordinary unread input may be probed at 10 seconds during a turn or 60 seconds otherwise; restoration requires positive removal plus authoritative no-longer-executable proof. Lost delete answers or 45-second absence never suffice. Managed probes stay within original 45-second P4; verified take-back yields Failed, not Inbox. Unknown legacy operations are retained/quarantined rather than minted a new clock. Queue-admin removal records exact selected relay input first under AC-12 and never removes non-relay input. | Test |
| FR-075-AC-15 | Every Codex and Herdr call that reads a thread's state or a lane's home, submits a batch, puts an order into a turn or settles either runs outside the watcher tick, at most once at a time per lead or batch. A tick waits at most 250 ms for one answer and one second for all of them together. A submission that takes longer goes on, and its batch stays in flight until its result is known. A daemon or Herdr that is slow or silent delays only the leads it serves. | Test |
| FR-075-AC-16 | Every message has an event kind read from its typed envelope, never from its text, sender text or a priority. The kinds that may enter a running turn are one explicit list in the watcher that holds only the managed assignment order (`managed_assignment_v1`), which `Relay::assign` alone can write. Every other kind, including an assignment written as plain text, waits as in FR-075-AC-13. No code path calls `turn/interrupt` or sends an interrupt key. | Test |
| FR-075-AC-17 | Managed direct steering/terminal assignment holds absent qualified Runtime M34 R04 authorization and original reservation/readback. This Block does not qualify that route. Exact process/home, roster authority, empty terminal input and typed kind are necessary observations but do not grant it. Eligible R03 queue delivery remains separate. Unsettled possible original effects retain their fence; unrelated ordinary mail may progress while causal dependents wait. Ordinary Herdr controls retain ordinary route behavior. No route interrupts a turn. | Test |

## Fleet Consumption

This route projects M18/M19/M20 custody and disposition. For this Block their
single original P4 deadline and managed failure rules govern AC-11/14/17:
managed acceptance never acknowledges, resets the clock or authorizes restoration.
Consumption must bind exact original client ID and input digest, attempt,
registered home/session/generation and current scope before the original
45-second Relay deadline. At equality or later proof is historical. Verified
take-back (positive removal plus authoritative no-late-application readback)
yields one managed `Failed`, never Inbox. Missing thread/home, queue absence,
delete alone, rejected/partial reads and lost answers retain uncertainty and the
possible-effect fence. Ordinary take-back may restore only with affirmative
no-longer-executable proof under its route policy.

Managed direct `turn/steer` and terminal assignment routes remain held unless
qualified Runtime M34 operation/capability and original reservation/readback
authorize R04; this Block does not qualify R04. Typed assignment input alone
grants no route authority. Ordinary Herdr retains its declared ordinary route.
Bounded queue/history pagination must enumerate summary turns then read per-turn
items when summaries omit steered input, reset cursors after provider restart
and search from the original attempt time. A cut/unreadable page is unknown.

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
thread's native history for a user item with both the original client message ID
and the exact input fingerprint. It asks for the short form of each turn, which keeps
the input that started the turn; the full form of a few turns can be larger than the
adapter's limit for one response. The success receipt records the native session, turn,
and client message ID on the original Relay receipt and attempt. A scan that stops
before the end of the history it needs cannot prove absence. `agent-msg fleet-receipt --recipient
AGENT --original ID --attempt ID` returns the separate schema 1 record. It shows
queue acceptance and native consumption independently. The recorded time is the
watcher's first verified observation, which may be later than the provider event.
The legacy receipt stream uses its existing `codex_queued` evidence for verified
queue acceptance and retains its existing wire format.

An unread item may be probed/taken back under FR-075-AC-14 within the original
submission deadline; discovered acceptance never resets it. Exact matching queue
input establishes acceptance only. Positive removal and authoritative
no-late-application readback commit managed Failed with removal proof, never
Inbox restoration. Absence alone retains ambiguity until original P4 failure.
The exact original operation evidence and possible-effect fence survive logical
failure; later Fleet work cannot compete with the possible original effect.

Redis commits settlement, receipt changes, and release of Fleet custody in the same
transaction. A repeated settlement reads back the exact committed decision after a
lost response.

## Operating Notes

The Codex daemon app-server must already be running and accepting connections. The
watcher does not start, load, resume, or restart Codex threads. `CODEX_HOME` selects the
app-server control socket; when unset, the standard `~/.codex` home is used, for the
watcher and for every lane. Embedded and shared servers can have separate loaded-thread
lists and separate queues. The home of a live process is read on Linux only.
Absence from thread/loaded/list alone is not a delivery
failure. Real-session acceptance requires consumption in the original terminal.

## Dependencies

Native routing extends [FR-044](./FR-044-watcher-delivers-through-claude-codes-inbox-socket.md) and requires an available managed Codex endpoint sharing the receiving server's durable queue.
