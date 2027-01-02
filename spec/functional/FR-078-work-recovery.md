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

An explicitly enabled Codex recovery watcher can register a build with an
expiring lease. Version 1 binds a verified running attempt. Version 2 binds
an accepted, nonterminal request from an exact provider host and store to its
case, ticket, assignment epoch, and native thread. The versions share one
slot per lane. An existing version 1 wait uses its original lease and claim
through settlement. Once its claim is spent and its scoped mailbox for that
recipient has drained, Board can release the exact settled lease.

A verified Claude Code or Codex coordinator can opt into a separate build-wake
queue for an explicit list of local Codex recipient lanes. The scoped consumer
uses the same relay authority and Codex native delivery protocol. It owns its
queue independently of the shared watcher's regular session inbox.

Board can continue a declared scoped wait when the same Codex thread resumes
in a replacement process. Before asking Relay to rebind, Board verifies the
original accepted Stop and case, that the original process is fenced, and that
native evidence identifies the replacement. Relay checks the exact stored
registration, current coordinator, recipient, readiness, and assignment before
changing the recipient process. Subsequent recovery requires current native
evidence from the replacement and terminal evidence for the original attempt.

A declared local code lead can have an established native Codex thread before
Herdr reports its session. Its pinned launcher's one-use challenge ties the
actual native shell and protected completed command to the exact role, pane,
thread, protected program and live kernel process incarnation. The supplemental
evidence is an authorized M16 request/verification input for the current scoped lease.
M16 checks the exact current native generation, home, role and provider proof; its
committed change reaches M15 through watcher-owned publication. The launcher and
work-recovery writer never mutate a directory entry. A competing OpenShell owner,
contrary Herdr report, missing approved policy or unverified identity refuses or
holds that original request. The supplement cannot independently enroll a Live
session or authorize ordinary inbox delivery. Under the supported stock Herdr/Codex launch, a native session report
for this process supplies the concrete thread ID. The native attachment persists
through ordinary agent state transitions in that process. A changed native ID
refuses the supplemental association. A scoped consumer names the exact
original native thread. Queue acceptance and the receiving process's subsequent
result readback are separate observations.

On a later observation of the same still-running attempt, Board may renew the
rebound lease. Relay compares the exact live lease, verifies current authority
and confirms that no terminal claim was spent. Renewal changes observation and
expiry fields only. An expired lease cannot be recreated by renewal. Version 2
can renew while the exact request remains queued, admitted, or running.

For version 2, Relay binds the job and attempt handles together after Board
verifies admission. An identical binding retains the first admission evidence.
Board verifies the original accepted Stop and the terminal event's order in
the same provider log. Relay compares the exact current lease, request, scope,
program, native recipient, and readiness at claim time. A terminal result from
an admitted request must match the bound pair. A proved pre-admission
cancellation or refusal must have no pair. The delivery claim belongs to the
original request, so changes to admission, process, or reported outcome do not
grant a second delivery. The scoped reminder carries the exact lease selector
for Board readback.

Board interprets the declared parent's protected child journal. When it uses
that journal to authorize rebind or a recovery claim, Relay compares the exact
supported journal version and bytes for the lease's program, lane and parent
thread, and the complete current assignment, in the same transaction that
updates the lease or queues the wake. The assignment must have one matching
lane scope, unique canonical ticket IDs and bounded scope and epoch records.
Relay leaves the lease, claim and queue unchanged when the evidence is missing,
malformed, mismatched or changed before commit. Board interprets the child
journal. The existing wake path for other callers keeps its own guards.

The supported version-2 frame is Board's paired journal: revision, coverage,
calls, repairs and conflicting. Repairs and conflicting use Board's empty/false
defaults when absent. Coverage uses the shared native binding, hook digest and
establishment time. Relay SHALL treat call and repair contents as opaque Board
evidence, including process_generation, provider_outcome and recovered. A
retained provider outcome with a null result does not grant occupancy,
quiescence or settlement authority. Board qualifies the cut before requesting
the guarded effect; Relay SHALL NOT infer those decisions from receipt fields
or accept the obsolete attempts/children frame as a paired journal.

Relay compares the original coverage address and parent thread without requiring
the coverage process ID to equal a verified same-thread replacement's new PID.
The existing lease, native identity and readiness guards still govern that
replacement. The protected journal is compared as raw bytes, without
normalization; a competing write remains a conflict even if it restores those
bytes before the effect commits.

## Acceptance Criteria

| ID | Criteria | Verification |
|----|----------|--------------|
| FR-078-AC-1 | `agent-msg work recover` accepts one version 1 request. Require a matching live Herdr process, pane, session, unambiguous registration, program revision, ordered tickets and scope timestamp. Reject paused, stale, conflicting or intervening evidence. A post-turn request additionally requires an idle observation and closed-turn activity for the same session. | Test |
| FR-078-AC-2 | Observe spends nothing. Claim permits one local Stop response. Wake commits one reminder and its receipt with the same budget, without changing scope. A duplicate returns spent fingerprints so the board can check a different duty. Queue backlog, in-flight messages or another claim in the preceding ten seconds suppress a new effect. | Test |
| FR-078-AC-3 | At each budgeted or plain pop, suppress a reminder past thirty seconds, aimed at another queue, with a new session, worker change, changed activity, changed scope, updated program or active pause. Keep unrelated messages in order. Record removal without claiming delivery. | Test |
| FR-078-AC-4 | Advertise version 1 support in the expiring watcher heartbeat. A missing or legacy watcher must never receive a queue entry with private recovery metadata. A local claim needs no post-turn transport. | Test |
| FR-078-AC-5 | A scoped build wake requires an explicit producer opt-in and current consumer readiness for the exact program and lane. Bind readiness to the genuine, verified Claude Code or Codex program coordinator and restrict the consumer to its requested local Codex recipient lanes. Missing, expired or mismatched readiness prevents the scoped effect. Keep the route fixed for an accepted wait. | Test |
| FR-078-AC-6 | Commit a scoped wake and its receipt to the separate queue using the existing recovery claim, identity and stale-message fences. The shared watcher continues to own every regular inbox. Defer a valid wake at the head of the scoped queue while ordinary mail is queued or in flight. Remove a stale or malformed wake with an observable removal receipt and no delivery claim. The scoped consumer uses the verified recipient's native Codex queue and its durable attempt and acknowledgement protocol. Readiness and delivery evidence omit message content. | Test |
| FR-078-AC-7 | With the existing shared watcher and the scoped consumer both running, record an accepted waiting Stop for a short build and for a build that finishes beyond the Stop readback window. For each build, verify the receiving pane stays idle until the build finishes, the scoped queue records delivery and acknowledgement, and the original Codex thread starts a new turn and reads the result. | Demonstration |
| FR-078-AC-8 | Rebind a live declared scoped wait only from the exact current lease to a different verified Codex process of the same machine, lane, pane and thread, with the same coordinator, scoped readiness, scope revision and ticket epoch. Compare those sources and commit the recipient replacement atomically. Preserve the lease ID, attempt, delivery claim and expiration. Reject a stale lease, changed authority or scope, missing assignment epoch, and an intervening update. | Test |
| FR-078-AC-9 | When the local declared lead has no Herdr session report, require its short-lived, single-use native shell challenge, exact successful completion in the protected native history, and current kernel process and role placement. While the original scoped lease remains current, submit its exact existing canonical session proof to M16, with M15 publication performed only by the owning watcher; the work snapshot cannot write a supplemental directory entry. Refuse competing placement and recheck native identity and scoped authority before delivery. | Test and demonstration |
| FR-078-AC-10 | Renew the exact live scoped lease with current coordinator, recipient and assignment authority and an unspent claim. Require a fresh observation of the same running attempt for v1 or the same accepted queued, admitted or running request for v2. Preserve the lease ID, assignment, native ownership, claim and, once bound, the admission pair. Refuse an expired lease and authority changing before commit. | Test |
| FR-078-AC-11 | Register v2 from an accepted nonterminal provider record for the exact case, raw request ID, provider host and store, ticket, native thread and assignment epoch. Repeated observations retain one registration in the lane slot. While a v1 wait is live, retain its original registration and claim and refuse v2 registration. Release the exact settled scoped registration only after its claim is spent and the scoped mailbox for its recipient drains. | Test |
| FR-078-AC-12 | Bind both job and attempt handles atomically after Board proves admission for the exact request. Preserve the first compatible evidence, lease ID, expiry and delivery claim. Refuse partial or conflicting handles, changed authority and stale expected records. | Test |
| FR-078-AC-13 | Enqueue at most one scoped wake for the exact v2 request with Board's proof of the original accepted Stop and the terminal event's ordering in the same provider log. Require the bound pair after admission or explicit proof of pre-admission cancellation or refusal and an empty pair. Compare expiry, current recipient, scope and readiness at enqueue. A result correction grants no additional claim. Keep the route scoped for a verified same-thread successor awaiting PID rebind, and include the exact lease selector in the wake. | Test |
| FR-078-AC-14 | A guarded scoped Codex wake accepts the bounded Board paired version-2 frame with opaque calls and repairs, without interpreting pending or recovered outcomes. Unsupported, malformed or wrong-parent frames and a child-journal or current-assignment change before commit leave the lease, claim and queue unchanged. The effect compares the exact qualified journal bytes; a write-and-restore conflict cannot authorize it. | Test |

## Identity ownership

[FR-1576](../machines/FR-1576.md) owns registration and [FR-1575](../machines/FR-1575.md) owns directory publication. Native challenge, scoped lease and kernel readbacks remain required evidence; none substitutes for M26-issued generation or approved clock/home policy. Work recovery does not own a second registration writer.

For AC-9, submitting the exact existing canonical proof at an unchanged location
is a read-only qualification, not a new registration move or heartbeat. Require
the exact current eligible M16 revision, native subject/generation, address,
pane and qualified home; independently qualify current native process/thread
and complete topology through the owning source. Reuse M16's existing actor,
generation, topology and pane guards. Compare the exact state, metadata, sole
ownership and original unexpired lease at the final watched/CAS cut, using the
actual Relay clock. Missing, foreign, stale or changed proof refuses. An
unchanged qualification creates no row, event, effect, eligibility, deadline
renewal or publication authority; a generic NoApplicable result is not success.
Moved or unverified observations still use the existing T11/T12/T08 producers.
Only the owning watcher may subsequently publish the independently acquired
complete M15 source cut; protected wake/delivery reads still require that proof.

## Dependencies

- [FR-057](./FR-057-lane-scope-is-explicit-and-visible.md) supplies explicit lane scope.
- [FR-067](./FR-067-persistent-delivery-receipts.md) supplies delivery receipts.
