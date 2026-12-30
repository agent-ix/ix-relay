---
id: FR-082
title: "A message for a Codex lane follows one delivery state machine"
type: FR
relationships:
  - target: "ix://agent-ix/ix-relay/FR-075"
    type: "constrains"
  - target: "ix://agent-ix/ix-relay/FR-020"
    type: "extends"
---
# FR-082: A message for a Codex lane follows one delivery state machine

## Description

The relay SHALL move a message for a Codex lane only by the transitions listed here.
[FR-075](./FR-075-native-app-server-delivery-for-codex.md) says how each route works,
and this requirement says which state a message is in, which event moves it and what
guards that event. The watcher SHALL choose the Codex home for a message by the
decision table below.

## Process

```mermaid
flowchart TD
  send["agent-msg send or assign"] --> inbox["Relay inbox"]
  inbox --> hook["Codex hook pops at a prompt or at the end of a turn"]
  hook --> read["Read and acknowledged"]
  inbox --> tick["Watcher tick"]
  tick --> home{"Home known?"}
  home -- no --> inbox
  home -- yes --> turn{"Thread in a turn?"}
  turn -- no --> pop["Pop a batch"]
  turn -- yes --> order{"Current order, floor passed, process verified?"}
  order -- no --> inbox
  order -- yes --> poporder["Pop the newest order alone"]
  pop --> prepare["Judge age and authority again"]
  poporder --> prepare
  prepare -- replaced --> removed["Removed"]
  prepare -- idle thread --> queue["thread/queue/add"]
  prepare -- turn in the daemon --> steer["turn/steer"]
  prepare -- turn in its own process --> type["herdr agent prompt"]
  queue --> settle["Settle by queue and history, every tick"]
  steer --> settle
  type --> settle
  settle -- a turn holds it --> read
  settle -- not read --> inbox
```

## States

| State | Meaning | Where it is kept |
|---|---|---|
| Inbox | It waits in the relay inbox. Its age and authority are not judged yet. | inbox |
| Popped | The watcher took it for one hand-over that has not ended. | in flight, 60 s lease |
| Queued | The Codex queue accepted it and still holds it. | in flight, attempt record |
| Steered | `turn/steer` confirmed it as input of the running turn. | in flight, attempt record |
| Typed | Herdr said that it submitted the order to the terminal. | in flight, attempt record |
| Unconfirmed | It may have reached Codex, and no evidence says yet whether it did. | in flight, attempt record |
| TakingBack | `thread/queue/delete` was sent, and its answer is not known. | in flight, attempt record |
| Redelivered | It waits in the relay inbox with the redelivery mark ([FR-040](./FR-040-redelivery-is-marked-bounded-and-dead-lettered.md)). | inbox |
| Read | It was read and is acknowledged. | receipt |
| Removed | A later assignment replaced it ([FR-081](./FR-081-delivery-age-and-managed-supersession.md)), or the operator pruned it. | receipt or prune record |
| DeadLettered | Its lease expired after 3 redeliveries. | dead-letter list |

Queued, Steered, Typed, Unconfirmed and TakingBack are together called WithCodex. A message
that has the redelivery mark keeps it in every transition to Inbox.

A managed assignment sent through the queue is in flight in Fleet custody. No hook, pop or
lease expiry moves it.

```mermaid
stateDiagram-v2
  [*] --> Inbox: send
  Inbox --> Inbox: T1 held
  Inbox --> Read: T2 hook delivered
  Inbox --> Popped: T3 thread ready
  Inbox --> Popped: T4 order due
  Redelivered --> Redelivered: T1 held
  Redelivered --> Read: T2 hook delivered
  Redelivered --> Popped: T3 thread ready
  Redelivered --> Popped: T4 order due
  Popped --> Removed: T5 replaced
  Popped --> Inbox: T6 not sent
  Popped --> Queued: T7 queue accepted
  Popped --> Steered: T8 steer confirmed
  Popped --> Typed: T9 typing confirmed
  Popped --> Unconfirmed: T10 no answer
  Popped --> Redelivered: T11 lease expired
  state WithCodex {
    Unconfirmed --> Queued: T12 found in queue
    Unconfirmed --> Unconfirmed: T15 no evidence
    Queued --> TakingBack: T19 unread too long
    TakingBack --> TakingBack: T23 no evidence
    Queued --> Unconfirmed: T31 assignment left the queue
    Unconfirmed --> Queued: T32 late answer
    Unconfirmed --> Steered: T32 late answer
    Unconfirmed --> Typed: T32 late answer
    Typed --> Typed: T26 not found yet
    Steered
  }
  Unconfirmed --> Read: T13 found in a turn
  Unconfirmed --> Inbox: T14 send refused
  Unconfirmed --> Redelivered: T16 lost
  Unconfirmed --> Inbox: T17 assignment lost
  Queued --> Read: T18 left for a turn
  Queued --> Removed: T20 pruned
  TakingBack --> Inbox: T21 removal confirmed
  TakingBack --> Read: T22 a turn took it
  TakingBack --> Redelivered: T30 lost
  Steered --> Read: T24 settled
  Typed --> Read: T25 found in a turn
  Typed --> Redelivered: T27 lost
  WithCodex --> Redelivered: T28 lease expired
  Popped --> DeadLettered: T29 redeliveries used up
  WithCodex --> DeadLettered: T29 redeliveries used up
  Read --> [*]
  Removed --> [*]
  DeadLettered --> [*]
```

## Events

| ID | Event | From | To | Guard |
|---|---|---|---|---|
| T1 | A tick holds the mail. | Inbox, Redelivered | same | The home is not known, the daemon does not answer, the thread is in a turn, a relay item is unread in its queue, or an ordinary batch of the lane is unsettled. One notification says so when the oldest message is 5 minutes old. |
| T2 | The hook wrote the message and flushed it. | Inbox, Redelivered | Read | [FR-018](./FR-018-hook-delivers-per-event.md). The hook does not pop for a prompt that the relay wrote. |
| T3 | The watcher pops the oldest batch. | Inbox, Redelivered | Popped | The home is known, the thread is not in a turn, and no relay item is unread in its queue. |
| T4 | The watcher pops the lane's newest order alone. | Inbox, Redelivered | Popped | The thread is in a turn, the message is a managed assignment order from the orchestrator of the lane's program, 10 minutes have passed since the last such order, and the lane's live process is verified. |
| T5 | Preparation finds a later assignment. | Popped | Removed | FR-081 proves the replacement. |
| T6 | The hand-over ends and nothing was sent. | Popped | Inbox | The home table gives no home, the home has no server, Codex or Herdr refused it before taking it, or the tick's time is spent. The batch returns in its order and without a mark. |
| T7 | `thread/queue/add` answers. | Popped | Queued | The answer names the queued item. |
| T8 | `turn/steer` answers. | Popped | Steered | The answer names the turn that was asked for. |
| T9 | `herdr agent prompt` succeeds. | Popped | Typed | The registered session worked in the pane, and its input line, read last, was empty. |
| T10 | The send gets no usable answer. | Popped | Unconfirmed | It timed out, the connection failed, it still runs when the tick ends, or Codex named another turn. |
| T11 | The lease expires. | Popped | Redelivered | The watcher ended before it wrote an attempt record. |
| T12 | A check finds the item in the queue. | Unconfirmed | Queued | The client id is equal. |
| T13 | A check finds the message in a turn. | Unconfirmed | Read | The client id is equal. For a typed order the relay header is equal. For a managed assignment in the queue the input fingerprint is equal too. |
| T14 | The send ends after its tick with a refusal. | Unconfirmed | Inbox | Codex or Herdr refused it before taking it. |
| T15 | A check gives no evidence. | Unconfirmed | same | It failed, it was cut short, it found nothing for less than 45 seconds, or the turn an order was put into still runs. The lease is renewed. |
| T16 | Complete checks find it nowhere for 45 seconds. | Unconfirmed | Redelivered | An order also needs its turn to be over. |
| T17 | Complete checks find a queued managed assignment nowhere for 45 seconds. | Unconfirmed | Inbox | Its receipt records `codex_item_left_unread`. |
| T18 | A check finds the item gone from the queue. | Queued | Read | The watcher did not ask for its removal. A managed assignment needs the evidence of T13 too, and T31 applies without it. |
| T19 | The watcher asks for the item's removal. | Queued | TakingBack | It is unread for 10 seconds while the thread is in a turn, or for 60 seconds. A managed assignment stays Queued until the answer comes. |
| T20 | The operator runs `codex-queue prune`. | Queued | Removed | The item matches a selector (FR-075-AC-12). |
| T21 | `thread/queue/delete` confirms the removal. | TakingBack | Inbox | The receipt of a managed assignment records `codex_item_left_unread`. |
| T22 | `thread/queue/delete` finds no item, or a check finds the message in a turn. | TakingBack | Read | The item was listed just before, so a turn took it. T18 holds for a managed assignment. |
| T23 | The answer to the removal is lost, or a check gives no evidence. | TakingBack | same | An item that is still in the queue is removed again. |
| T24 | The watcher sees the confirmed steer. | Steered | Read | In the same tick when it still waits for the answer. |
| T25 | A check finds the typed order in a turn. | Typed | Read | The relay header is equal. When Codex keeps no history of the thread, Herdr's confirmation is enough. |
| T26 | A check finds the typed order nowhere. | Typed | same | Its turn still runs, or it is missing for less than 45 seconds. |
| T27 | Complete checks find the typed order nowhere for 45 seconds. | Typed | Redelivered | Its turn is over. |
| T28 | The lease expires. | WithCodex | Redelivered | No watcher renewed it for 120 seconds. A message in Fleet custody stays. |
| T29 | The lease expires. | Popped, WithCodex | DeadLettered | As T11 or T28, and the message was redelivered 3 times already. |
| T30 | Complete checks find it nowhere for 45 seconds. | TakingBack | Redelivered | None. |
| T31 | A check finds a managed assignment gone from the queue and in no turn. | Queued | Unconfirmed | None. |
| T32 | The send ends after its tick with the answer of T7, T8 or T9. | Unconfirmed | Queued, Steered, Typed | The guard of that transition. |

A message leaves WithCodex by evidence. The only
other way out is a lease that no watcher renews. An unsettled order holds no other mail.

## Home Resolution

The registered home was verified when the lane enrolled. **Exact-process work** is a
managed assignment or a Board recovery wake, on every route: queue, steering and typing.
The live process is verified when it is the one Codex process in the lane's registered
pane and Herdr shows the registered session there.

| ID | Message | Registered home | Live process | Home used | State change |
|---|---|---|---|---|---|
| H1 | ordinary | yes | not asked | registered home | T3 |
| H2 | exact-process work | yes | verified, same home | registered home | T3 or T4 |
| H3 | exact-process work | yes | verified, home not readable on this host | registered home | T3 or T4 |
| H4 | exact-process work | yes | verified, another home | none | T1 or T6 |
| H5 | exact-process work | yes | not verified | none | T1 or T6 |
| H6 | exact-process work | yes | no answer in this tick | none | T1 or T6 |
| H7 | any | no | verified, home readable | home of the process | T3 or T4 |
| H8 | any | no | verified, home not readable on this host | home of the shared daemon | T3 or T4 |
| H9 | any | no | not verified | none | T1 |
| H10 | any | no | no answer in this tick | none | T1 |

An answer that comes after its tick is used by the next one, so H6 and H10 end by
themselves. The home that was chosen selects the server:

| ID | Home | Server | Result |
|---|---|---|---|
| S1 | the shared daemon serves it | the shared daemon | the message goes there |
| S2 | another home, and a server of its own starts and is verified | that server | the message goes there |
| S3 | another home, and no server can be started or verified, as on macOS | none | named refusal; T1 or T6 |
| S4 | the home does not hold the registered thread | refuses the message | T6 |
| S5 | an attempt is open | the server of the home in its record, also after a restart or a move | the attempt is settled there only |

The size of the history never decides. A history of more than 1 MiB is read in pages, and
a search that is not finished is T15.

## Acceptance Criteria

| ID | Criteria | Verification |
|----|----------|--------------|
| FR-082-AC-1 | Each transition T1 to T32 has a test that starts in its first state, causes its event under its guard and ends in its last state. A test compares the transitions of this document with the tested ones and with the diagram, and fails when one is missing from either. | Test |
| FR-082-AC-2 | Each row of the home tables gives its home, its server and its state change in a whole watcher tick against a Redis store and an app-server socket. No message is offered to a second home. | Test |
| FR-082-AC-3 | Exact-process work reaches no queue, no running turn and no terminal unless the live process was verified in the same delivery attempt. This holds when the former home of the lane still shows a running turn. | Test |
| FR-082-AC-4 | A removal whose answer was lost returns the message only after complete checks find it nowhere for 45 seconds. | Test |

## Dependencies

- [FR-075](./FR-075-native-app-server-delivery-for-codex.md) defines the Codex routes and their evidence.
- [FR-012](./FR-012-inbox-pops-are-atomic-and-budgeted.md), [FR-013](./FR-013-failed-delivery-is-requeued-in-order.md),
  [FR-020](./FR-020-hook-never-loses-popped-messages.md) and [FR-040](./FR-040-redelivery-is-marked-bounded-and-dead-lettered.md)
  define the inbox, the lease, the redelivery mark and the dead-letter list.
- [FR-081](./FR-081-delivery-age-and-managed-supersession.md) defines age and replacement.
