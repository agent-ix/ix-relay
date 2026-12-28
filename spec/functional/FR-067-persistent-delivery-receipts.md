---
id: FR-067
title: "Retain bounded delivery receipts without message content"
type: FR
relationships:
  - target: "ix://agent-ix/ix-relay/US-006"
    type: "implements"
---
# FR-067: Retain bounded delivery receipts without message content

## Description

The relay SHALL retain bounded lifecycle receipts so a monitoring consumer can
distinguish queued messages, observed transport delivery, and committed delivery
acknowledgement without reading message content.

## Inputs

- Successful enqueue, delivery attempts, transport observations, acknowledgement,
  requeue, lease expiry and dead-letter transitions.
- An export request identifying a time interval and an optional continuation cursor.

## Outputs

- An ordered, paginated receipt export with coverage and source-availability metadata.
- Explicit receipt-recording failures without a fabricated successful outcome.

## Behavior

- When a send successfully enqueues a message, the store SHALL assign that original
  message a stable identity distinct from every other successful enqueue, including
  an enqueue with byte-identical message content.
- The relay SHALL preserve the original identity through claims, requeues,
  redelivery, dead-lettering and watcher or consumer restart for as long as that
  message remains queued, in flight or dead-lettered.
- For each delivery attempt, the relay SHALL assign an attempt identity associated
  with the original message identity.
- Each retained receipt SHALL contain a unique event identity, the original message
  identity, the applicable attempt identity, the recorded outcome, the source-native
  sender and target identities, the event time and the receipt observation time in
  Unix milliseconds.
- The relay SHALL mark an event time unknown when its source cannot establish it.
- The export SHALL preserve recorded event order independently of wall-clock ties
  or backwards clock movement.
- When an enqueue commits, the store SHALL commit its queued receipt in the same
  atomic operation as the inbox and message-history entries required by
  [FR-010](./FR-010-send-queues-one-copy-to-the-addressed-lead.md).
- When a transport reports delivery success, the relay SHALL record a delivered
  receipt naming that observation's evidence kind,
  including whether socket delivery remains unconfirmed.
- When the store commits a valid acknowledgement, the store SHALL commit the
  acknowledged receipt atomically with removal of that attempt's in-flight state.
- If an acknowledgement is stale, repeated or belongs to another attempt, then the
  store SHALL NOT create an acknowledged receipt for the current attempt.
- The relay SHALL interpret delivered as the transport observation and acknowledged
  as the relay's committed settlement, without asserting that a human or agent has
  read or understood the message, or acted on it. An `acted` receipt records the
  verified recipient session's explicit acceptance of a ticket handoff. It provides
  no evidence of a subsequent change or completion.
- A plain inbox read of a message SHALL record `Delivered` (evidence `inbox_read`) beside
  `Removed`.
- If delivery is failed, ambiguous, held or timed out, then the relay SHALL NOT
  record delivered or acknowledged solely because the send was queued or a lease
  elapsed.
- When an attempt times out, is requeued, is redelivered or is dead-lettered, the
  relay SHALL record that distinct outcome under the same original identity with
  the applicable attempt identity and source-reported reason.
- When the same transition observation or settlement is retried, the relay SHALL
  retain the same event identity rather than count it as another transition.
- The receipt store SHALL retain at most 10,000 receipt events, evicting the oldest
  events when that bound is reached.
- The export SHALL exclude receipt events older than seven days at the read time.
- Receipt eviction SHALL NOT remove identity metadata still needed by a queued,
  in-flight or dead-lettered message.
- The relay SHALL export receipts through the existing message-history JSON command
  family, using an explicit receipt selection that does not change the ordinary
  message-history result or append requeues as new sent messages under
  [FR-038](./FR-038-watcher-wakes-when-a-message-is-sent.md).
- The export SHALL accept a bounded page size of at most 1,000 events and return a
  continuation cursor when more retained events match the requested interval.
- The export SHALL identify the requested interval, the covered interval, the
  instrumentation start, the retention boundary, and whether further pages remain.
- If any requested history is unavailable because instrumentation had not begun,
  retention evicted events, a cursor was evicted, recording failed or the source
  cannot be read, then the export SHALL report incomplete or unavailable coverage
  with that reason rather than claim a complete empty result.
- If a delivery observation cannot be persisted, then the relay SHALL surface the
  recording failure and preserve unavailable coverage for the affected interval
  after recovery rather than invent the missing receipt.
- The export SHALL perform no inbox pop, acknowledgement, requeue, retention trim,
  receipt mutation or delivery attempt.
- The export SHALL exclude message bodies, transcript content and credentials.
- The receipt collector SHALL NOT infer correction, status, order or planner-audit
  classifications from message text.
- Receipt collection SHALL preserve the existing delivery, lease, recovery,
  dead-letter and acknowledgement decisions, including the at-most-once plain-inbox
  path described by [FR-020](./FR-020-hook-never-loses-popped-messages.md).
- If receipt persistence fails during a transition, then the relay SHALL preserve
  the original message under the existing recovery rules without silently losing
  it or creating a second original enqueue.

## Acceptance Criteria

| ID | Criteria | Verification |
|----|----------|--------------|
| FR-067-AC-1 | In an isolated Redis fixture, enqueue, deliver and acknowledge one message, then export its receipts. Queued, delivered and acknowledged events have distinct stable event identities in recorded order, one original identity, the applicable attempt identity, source-native sender/target, event/observation times and delivery evidence kind. A queued-only message has no delivered or acknowledged event. | Test |
| FR-067-AC-2 | Enqueue two byte-identical messages, expire the first attempt of one, restart the watcher or consumer, redeliver and acknowledge it. The two originals remain distinct; the recovered message retains its original identity with distinct attempt identities and timeout/redelivery outcomes. Repeating the same export or settlement does not create or count another event. | Test |
| FR-067-AC-3 | With equal or backwards source times, export order remains stable. An unavailable source event time is explicitly unknown. A held or ambiguous transport observation produces no fabricated delivery; socket delivery acknowledged as unconfirmed retains that evidence kind and never claims recipient reading or action. | Test |
| FR-067-AC-4 | Drop the connection around enqueue and acknowledgement transactions. After recovery, each committed enqueue has its queued receipt, and each committed valid acknowledgement has its acknowledged receipt; an uncommitted or stale acknowledgement does not manufacture a success. Inject a delivery-observation recording failure and verify that the failure and incomplete interval remain visible after recovery while existing recovery retains the original message. | Test |
| FR-067-AC-5 | Advance the fixture clock beyond seven days and separately append 10,001 events. Retained history obeys both bounds; evicted history and an evicted continuation cursor report incomplete coverage with a reason. A message still waiting across receipt expiry retains its original identity on later delivery. | Test |
| FR-067-AC-6 | Request an interval before instrumentation, an interval with a known recording gap, a source that cannot be read, and a covered interval with no events. Only the last is complete empty history. A request with more than 1,000 matching events returns bounded pages and continuation metadata without silently dropping the remainder. | Test |
| FR-067-AC-7 | Snapshot inbox, in-flight and receipt state, export all pages twice and compare state byte for byte. Reads leave all three unchanged, including events past their retention age that have not yet been trimmed by a writer. Exported data contains none of a seeded secret message body, transcript or credential value and no prose-derived semantic classification. | Test |
| FR-067-AC-8 | Exercise successful delivery, definite failure, ambiguous failure, lease recovery, exhausted redelivery, stale acknowledgement and a plain-inbox pop with receipt collection enabled. Existing ordering, markings and recovery outcomes remain unchanged; ordinary message-history JSON still contains each original send once and no requeue entry. | Test |
| FR-067-AC-9 | When a verified sender asks to hand off an explicit ticket in its current lane scope to one verified recipient session, atomically enqueue the message and record the expected ticket, sender assignment revision and exact recipient session in its queued receipt. Refuse ambiguous or unavailable authority and changes to the checked state. | Test |
| FR-067-AC-10 | When the verified recipient accepts a ticket handoff, record `acted` only for the same original send and its delivered attempt and only while the exact recipient session and its explicit ticket assignment revision from delivery are still current. Include the delivery ID, its observation time and the explicit acceptance time. Refuse stale or missing evidence. | Test |
| FR-067-AC-11 | An ordinary message, free-text reply, enqueue without delivery, or delivery with no verified ticket assignment cannot produce `acted` evidence. A competing change refuses the transition. A lost transaction reply remains an uncertain outcome until it is verified by readback. | Test |
| FR-067-AC-12 | While the recipient's current scope has no explicit reservation of the ticket, keep the handoff pending and continue delivering ordinary mail. A plain inbox read does not consume a ticketed row. A later qualified claim supplies the exact recipient revision before transport. Settlement after reconnect uses the persisted attempt and revision. If a handoff loses authority during shared transport, leave it leased and acknowledge the other rows whose delivery qualified. | Test |
| FR-067-AC-13 | The protected controller authenticates the exact native tool invocation and issues one expiring schema-4 handoff challenge for its immutable assignment, recipient and intent. The CLI echoes the challenge and operation ID with its exact Send or Acted arguments. The protected writer matches current enrollment and scope in the Redis transaction and uses Redis expiry to prevent a late or repeated mutation. An Acted grant names the retained Delivered event and matches the Send grant's case and plan revisions, assignment generation, and issuing controller session and generation. The recipient's current scope revision comes from the authorized transfer recorded at delivery. A change to a pinned revision or controller identity requires a fresh Send. The controller and CLI verify the retained outcome. If the commit reply is missing, recover the receipt by the original grant without resubmitting the mutation. A parent mailbox cannot prove delivery to a child. | Test |
| FR-067-AC-14 | For a protected handoff with an exact case lead binding, accept Send only to a distinct top-level recipient lane, session and binding. Accept Acted only from that exact recipient after a delivered attempt with current ticket scope. Match the issuing case lead binding on Send and Acted, even when the actor and ticket scope revision change. A changed or missing issuing binding on only one grant requires a fresh Send. | Test |

A deferred claim returns the undelivered row to the recipient inbox and records
`handoff_scope_pending` for that attempt. A later claim can qualify after the
planner transfers scope. Delivery or Acted without matching retained original
and attempt evidence stays unavailable and requires operator reconciliation.
On an unknown send outcome, reconcile the current operation in the retained
receipts. A new CLI send creates a new operation ID, and the CLI never retries
an uncertain request automatically.
For Acted, compare the delivered receipt observation time with the current
Redis server clock. Evidence outside the seven-day retained receipt window or
evicted by the event cap cannot authorize current acceptance or retry.

## Dependencies

- **Upstream**: [US-006](../usecase/US-006-see-when-the-relay-is-failing.md).
- Existing outcome semantics: [FR-010](./FR-010-send-queues-one-copy-to-the-addressed-lead.md),
  [FR-020](./FR-020-hook-never-loses-popped-messages.md),
  [FR-038](./FR-038-watcher-wakes-when-a-message-is-sent.md),
  [FR-040](./FR-040-redelivery-is-marked-bounded-and-dead-lettered.md) and
  [FR-044](./FR-044-watcher-delivers-through-claude-codes-inbox-socket.md).
- Consumer: department monitoring receipt evidence; popup/reply UI, semantic message
  classification and retrospective reconstruction are outside this requirement.
