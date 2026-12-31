---
id: FR-081
title: "Show delivery age and suppress proven managed replacements"
type: FR
relationships:
  - target: "ix://agent-ix/ix-relay/US-002"
    type: "implements"
  - target: "ix://agent-ix/ix-relay/FR-072"
    type: "depends_on"
  - target: "ix://agent-ix/ix-relay/FR-067"
    type: "depends_on"
---
# FR-081: Show delivery age and suppress proven managed replacements

## Description

When a consumer delivers queued text, the relay SHALL show the existing envelope
send time and age at its final preparation boundary. When a later managed
assignment proves replacement for the same authority and native recipient, the
relay SHALL suppress the earlier assignment without claiming delivery.

## Behavior

- The shared delivery renderer SHALL show UTC send time, age and checked-at time
  before neutralized sender text, preserving verified sender identity,
  broadcast, redelivery and prior-session notices.
- At age at least one hour, the renderer SHALL mark the message stale and direct
  the recipient to verify current scope before acting. The renderer SHALL include
  that verification instruction for every managed assignment, even when fresh.
- When the sender clock is ahead by at most five minutes, the renderer SHALL
  show zero age and explicit skew. If the future clock exceeds that tolerance,
  its calendar timestamp is invalid or current time is unavailable, then the
  renderer SHALL show unknown age and the verification instruction. If a required
  timestamp is missing or malformed, then the stored reader SHALL reject it with
  visible diagnostics. The relay SHALL NOT manufacture or duplicate timestamps.
- Only `Relay::assign` SHALL mint a typed managed-assignment stamp internally,
  after its existing validations, using the existing atomic scope revision and
  idempotency claim. A supplied stamp SHALL NOT become trusted assignment input.
- Every public non-assignment enqueue accepting a message or stored entry SHALL
  reject supplied managed stamps before any write. This includes both send
  shapes, directory send and broadcast, ticket handoff and the original stored
  bytes of every `requeue_front` entry. Claimed restoration SHALL preserve exact
  original stored rows under existing consumer/attempt ownership checks.
- The shared preparation checker SHALL suppress only a strictly newer typed
  assignment whose active claim and current revision agree, with the same exact
  canonical authority, recipient lane and immutable recipient session.
- Legacy/untyped messages, opaque claims, different authors, unrelated scope
  changes, clock order, absent proof and revision rollback SHALL NOT prove
  supersession. Uncertain authority SHALL be visibly marked; an uncertain native
  recipient SHALL retain the typed instruction without sending it.
- A withheld assignment SHALL preserve its original identity and causal order.
  Unrelated ordinary mail may progress while it is held; dependent ordered work
  SHALL remain behind its predecessor. An all-withheld batch SHALL NOT starve
  unrelated mail or rotate an ordered managed dependency blindly.
- Ordinary mail SHALL have a default validity duration of 12 hours, overridable
  by sender `--valid-for`. First admitted enqueue SHALL use the Relay clock to
  persist one immutable deadline and policy version. Public send inputs accept
  duration, never a caller-minted admission/deadline stamp. Malformed, zero,
  negative or overflowing durations SHALL fail before writes. Direct, broadcast,
  directory and handoff producers SHALL use an explicit validated policy path.
- The one-hour inclusive stale warning SHALL NOT expire mail. At Relay time
  before the deadline ordinary mail remains eligible after a long turn. At or
  after equality, definitely-unsent ordinary mail SHALL be atomically removed
  with a `Removed` receipt, typed `validity_expired` reason, exact deadline and
  one durable notification intent to the original sender. No delivered/ack receipt,
  empty send or recursive expiry notice is permitted. Retry, forward, pop,
  requeue and restart SHALL NOT refresh validity; sender skew affects age only.
- Possibly accepted input SHALL retain its original custody/evidence when validity
  elapses; take-back requires the owning route's no-late-application proof. It
  SHALL NOT be claimed unseen or automatically replayed. Legacy rows without
  trustworthy Relay admission clock evidence remain explicitly warning-only;
  migration SHALL NOT derive expiry from body text, sender time or upgrade time.
- Suppression SHALL remove only the exact owned original/attempt rows and append
  a `Removed` receipt with reason `superseded_assignment` atomically, preserving
  mixed-batch survivors and never emitting delivery or acknowledgement for a
  suppressed entry. All-suppressed SHALL be an explicit no-send outcome.
- Hook output, terminal, Claude socket, native/scoped Codex, OpenShell worker and plain/JSON inbox
  delivery SHALL share preparation immediately before their irreversible send
  boundary, after slow preflight. Failure or inadequate budget SHALL preserve
  definitely-unsent entries without a false ack. Pending/held/ambiguous accepted
  content SHALL retain its original evidence without a freshness-update replay.
- The OpenShell worker SHALL revalidate its saved native recipient and run the
  shared preparation after sandbox preflight. Supported managed assignments SHALL
  use the same revision policy. Handoff/recovery fences that the worker cannot
  freshly validate SHALL retain their lease without exec, reply or acknowledgement.
- Peek SHALL remain read-only. The byte budget SHALL include the longest notice.

## Acceptance Criteria

| ID | Criteria | Verification |
| --- | --- | --- |
| FR-081-AC-1 | Delivery text shows stored sent time, age and checked-at time, including the one-hour boundary, next-day waits, clock skew, invalid clocks, redelivery, forwarding, broadcasts and hostile text within the rendered byte bound. | Test |
| FR-081-AC-2 | Every non-assignment enqueue refuses copied/fabricated stamps before any queue, scope, claim, receipt, grant or log write; requeue_front checks stored bytes despite mutable public message fields. Assign alone mints deterministic stamps and identical retries enqueue once. | Test |
| FR-081-AC-3 | A newer same-authority/native-recipient typed claim suppresses only the earlier managed entry; ties or backward sender clocks do not alter revision ordering. Legacy, different-authority/session, clear/append, missing/malformed claim and rollback cases never fabricate replacement. | Test |
| FR-081-AC-4 | Mixed/all-suppressed batches preserve order and original/attempt identity, withheld assignments permit unrelated ordinary mail to progress while causal dependents wait, emit removal-only receipts for suppression, make no empty transport call, and remain truthful on WATCH conflict or unknown transaction outcome. | Test |
| FR-081-AC-5 | Every final delivery route rechecks after slow preflight; a replacement after pop is suppressed before send, preparation failure/budget exhaustion never acknowledges unsent text, and pending/held/ambiguous attempts are not replayed. | Test |
| FR-081-AC-6 | Actual ordinary send producers admit the default 12-hour duration and explicit shorter/longer `--valid-for` using Relay time once; malformed, zero, negative, overflow and fabricated internal clock inputs fail before writes across direct, broadcast, directory and handoff paths. Sender skew, retry, forward, pop, requeue and restart never extend the original deadline. | Test |
| FR-081-AC-7 | Actual final preparation delivers ordinary mail after a long turn before its deadline, including a one-hour stale warning; equality and later atomically remove definitely-unsent mail with only `Removed`/`validity_expired`, exact deadline and one durable original-sender notification intent. A mixed valid/expired/obsolete/current batch preserves exact survivor order, identity, counts and rendering; all-expired makes no empty send or notice recursion. WATCH conflict and lost transaction reply preserve one decision. | Test |
| FR-081-AC-8 | Validity elapsed after possible acceptance preserves evidence and the original-effect fence, with no false unseen/ack claim or automatic replay. Legacy rows lacking trustworthy Relay admission evidence remain explicitly warning-only across reader-first upgrade/restart; migration never starts a new validity clock. | Test |

## Dependencies

- [FR-072](./FR-072-assignment-sends-the-message-and-sets-the-lane-scope.md)
  supplies authority, atomic revision and opaque claim.
- [FR-067](./FR-067-persistent-delivery-receipts.md) supplies truthful lifecycle evidence.
- [FR-078](./FR-078-work-recovery.md) retains independent recovery fences.

New stamped envelopes require reader-first adoption because old strict readers
reject added members. Existing installed ix-board must adopt the new relay-core
writer separately. Source merge alone does not establish live protection.
After any stamped envelope has been written, rolling a reader back to an old
strict decoder is unsafe, including queued, in-flight, dead-letter and log raw
records. Adoption requires retained new readers and a forward-fix plan.
Redis validation cannot atomically include external harness acceptance; accepted
native input may wait behind a long turn. Checked-at evidence and the instruction
to verify scope expose this unavoidable post-acceptance limit.
