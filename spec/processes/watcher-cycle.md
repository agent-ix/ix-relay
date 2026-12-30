---
id: watcher-cycle
title: "Relay watcher cycle"
type: process
object: process
relationships:
  - type: consumes
    target: ix://agent-ix/dev-team/E246
  - type: emits
    target: ix://agent-ix/ix-relay/E378
  - type: emits
    target: ix://agent-ix/ix-relay/E379
---
# [watcher-cycle] Relay watcher cycle

The ix-relay watcher owns this process under one M57 scheduled duty. It invokes the existing machine transitions with their declared authorities and evidence. The process grants no delivery, provider, custody or health authority. [SWM-1708](https://linear.app/agent-ix/issue/SWM-1708).

## Properties

| Field | Type | Multiplicity | Constraints |
|---|---|---|---|
| cycle_key | String | 1..1 | identity |
| run_binding | JsonObject | 1..1 | |
| execution_allotment | Duration | 1..1 | |
| snapshot | JsonObject | 0..1 | |
| step_results | JsonObject | 0..* ordered | |

## Trigger

M57 admits the exact job, schedule revision and period through its exclusive run claim and authenticated E246. M57-T04/T26 can record a due period under M57's invariant of at most one live claim per job across periods. Bind the watcher host, declared instance and generation, job, revision, period, original claim and run to `cycle_key`. Each of the 14 step kinds below has a stable ordinal and a key scoped to this cycle. Compare the live claim before any fresh work. Wake hints, overlapping ticks, another instance's claim and receipt replay cannot start competing cycles. A replay of the original run reads its durable disposition. A lost worker stays under M57's original custody until qualified owner settlement.

## Specification

**Cadence and budget.** Keep the existing immediate wake on new messages, occupied-lead revisit interval (default 2 seconds), and backup sweep (default 15 seconds) unchanged. Record the effective watcher configuration and source when known. These cadence values do not determine the execution budget. M57 must pin a finite per-run execution allotment `B > 2 s` and the clock/rounding policy to the admitted schedule revision. Reserve 2 seconds for step 1. Compute each later cap from the fixed remainder `B − 2 s` using its share below, rounding down to the declared clock quantum. Leave any rounding remainder and unused time unallocated. Never borrow time or extend the absolute run deadline. A late step receives at most its cap and the time still available in the original run. With no time left, record skipped for work that never started. Refuse process activation if the execution policy is missing, incompatible, or rounds any required step to zero. [Existing cadence](https://github.com/agent-ix/ix-relay/blob/549928aa4c14bde37d1cb344cf8bc2301755fe9a/docs/cli-reference.md#L586).

**Snapshot handoff.** Step 3 seals one immutable, explicitly passed registration and local topology snapshot, with its cycle/step identity, registry revision and verified coverage, original time/domain, and exact host/session/generation bindings. Only steps 4–9 can consume it, and only for their exact dependencies. An old or incomplete snapshot cannot authorize delivery. If no qualified snapshot is available, skip 4, 8 and 9; let M16-T07 record Unverified for attributable affected registrations under its own guard, or retain the named M16 evidence hold when scope or readback is unavailable. Steps 5–7 can proceed only on their own independent authoritative inputs and must record absent coverage otherwise. Steps 10–14 use their own sources. No step may substitute cached topology or perform rescue delivery. Recheck current owner guards immediately before protected effects.

**Boundaries and replay.** Each step reads the authoritative owners afresh, apart from the explicit step-3 handoff. Check the budget before a new message, registration or owner-item boundary. Preserve committed steps and per-item dispositions. If an effect can be outstanding at the boundary, persist its exact original identity, attempt, owner scope, custody and checkpoint, and stop issuing work. Reconcile through the owning machine before any new effect, including on the next cycle. Advance a checkpoint only over independently verified dispositions; retain pending items and original deadlines. No blind resend, acknowledgement, rollback, expiry, retirement or cleanup follows a timeout, missing reply or lost worker. The owner alone can prove no submission; possible submission retains the original custody and receipt/key and uses exact readback or an owner-qualified no-new-effect replay. A transport receipt supplies neither consumption nor native resume. Prior completed effects survive later failure. Replay retrieves the original immutable step and cycle outcomes by key, with changed content treated as a conflict.

## Workflow

| Step | Kind | Consumes | Emits | Description |
|---|---|---|---|---|
| step_01_connect | command | | | On exact E246 admission, connect and ping Relay store, up to 2 s. Require verified success for any later step. When failure is verified or success cannot be verified, end the cycle and skip 02–14 without changing delivery, registries or custody. Record the applicable evidence gap if the connection result is unknown. |
| step_02_settle_native_proofs | command | | | 15%. Read exact native queues, turns and transcripts via M19-T18/T19/T23, M20-T12/T15 and M24-T15. On failure leave unproved attempts and deadlines intact, without acknowledgement. |
| step_03_snapshot_registry_topology | command | | | 10%. Collect registry and local Herdr topology. Seal the one snapshot for 04–09. Failure or unavailable coverage skips 04/08/09 and routes the scoped M16 hold. |
| step_04_refresh_places | command | | | 10%. Verify, renew, relink or replace via M16-T03/T06/T08/T11/T12/T18. Keep unsettled bindings; affected new attempts wait. |
| step_05_publish_directory | command | | | 5%. Use M15-T01/T02. Failure retains the existing publication lease; M15 supplies E133 when applicable to a refresh request. |
| step_06_evaluate_deadlines | command | | | 10%. Read exact E103/E138 and apply M18-T15/T16/T24/T25/T29/T30/T32/T33 and M20-T13/T16 where qualified. Defer unexamined items, retaining their original deadline. |
| step_07_flush_activity | command | | | 5%. Flush owner activity E128–E130 for M10. Retain unacknowledged spool items for exact original append/readback, without duplicate facts. |
| step_08_deliver_mail | command | | | 25%. Visit verified Live leads in address order. M18-T01–T11, M19 and M20-T01–T09 own claim, managed authority, route and submission. Requeue only through the applicable M18-T09/T20 path with its exact owner-qualified evidence, including E368 when required. Ambiguous or accepted submissions retain custody. Continue independent leads within budget. |
| step_09_submit_wakes | command | | | 5%. Use M24-T11/T13 and R14/R15 for due scoped wakes and recovery orders. Unclaimed work remains due; retain a claimed or accepted original and E376. Apply M24's exact E368/P1 and one-use Runtime T34 rules for a fresh claim and P19 reconciliation for accepted custody. |
| step_10_recover_retained_mail | command | | | 5%. M22-T02–T09 and M18-T35 handle stranded mail, custody checks and forwards. Reconcile the original item, with no second send on missing proof. |
| step_11_read_retired_native_leads | command | | | 3%. Use M16-T19 and R11 for native OpenShell readback and owner-qualified retirement. Unresolved identity and ambiguous attempts remain retained. |
| step_12_prune_and_retain | command | | | 3%. M16-T21, M22-T12 and M23-T11 qualify stale registrations, dead letters and resolved decisions. Unproved removal is refused; preserve verified effects already committed. |
| step_13_notify_waiting | command | | | 2%. M22-T10 notices and waiting alarms read exact M18/M19 states. Held or unresolved work does not count as delivered. Preserve the original notice receipt or pending custody on failure. |
| step_14_publish_metrics_heartbeat | command | | | 2%. Send qualified observations to M64 and use M16-T06 for the own-host heartbeat. Record gap or failure without claiming coverage or healthy heartbeat. |

## Receipts, health and coverage

E378 binds the original host and cycle and exactly 14 ordered `WatcherStepResult` entries. Each has its declared step, outcome (`done`, `partial`, `failed`, `skipped`) and observed monotonic duration in the clock domain; an unstarted skip has zero duration and a recorded cause. `done` requires witnessed completion of the scoped step, including a verified empty workset when applicable. `partial` preserves verified progress or an evidenced budget/coverage boundary and names what remains. `failed` records attributable failure with cause and consequence even if some items had already committed. A missing outcome or duration leaves the cycle receipt pending, with no fabricated entries. Emit one E379 per failed step, keyed by cycle and step, and one E378 once the original receipts are durable. Preserve the published v1 schemas. M57 alone derives its E247 run disposition from the declared acceptance and original receipt; complete reporting is not automatically a successful run.

On verified step-1 outage use a declared durable watcher journal or supervisor path independent of the unavailable Redis store. Capture the original failure, skip reasons, monotonic duration and stable event IDs there. Relay the same E379/E378 after reconnect, preserving observed timestamps, order and scope. An independent declared supervisor/check can supply positive attributed M58 failure evidence even before receipt delivery. If no durable path is available, expose the coverage gap through the declared supervisor; never reconstruct a healthy sample or issue a fresh cycle identity for the lost result. A missing receipt alone proves no failure.

M58 owns health using qualified E464 and its original service identity, and M14 owns resulting intervention. A verified step failure is evidence for degraded evaluation. The draft escalation rule proposes immediate delivery-failed evaluation on verified step 01 or 03 failure, or on three consecutive cycles with verified failure of the same step. Three and the immediate-failure classification require an activated owner policy revision. A step 01/03 failure still enforces the process skips without that policy. On activated criteria the owning checker/supervisor qualifies failure and M58 routes the scoped `InvestigateSource` for M14. A same-step verified success resets that step's streak. A skipped, partial, missing, stale or foreign sample cannot advance the streak, bridge an unknown cycle for a consecutive count, clear degraded/failed health, or prove recovery. Retain last verified health and its age, with the intervening gap visible. A qualified current E464 can clear degradation under M58. After an owned E465 recovery start, E466 needs an independent observer, exact instance and a fresh qualified E131 after that start as M58 G9 requires. Recheck the affected service contract before marking Healthy. Neither a successful ping nor a clean-looking receipt grants recovery, takeover or permission over another worker's claims. [M58 owning guards](https://github.com/agent-ix/ix-build/blob/2408530832b9e8f123aa9081e3f33c414a8a34e8/spec/machines/M58-build-service-health.md#L4007-L4020).

Qualify each M58 operation under the owner's `OperationAuthorityQualified` rule. A declared autonomous service or supervisor operation uses its verified native credential, capability and exact service scope without a case. Fresh assignment-backed recovery or stop under G8 requires the current exact assignment and its declared role, task kind and case revisions, the independent scoped operation grant and applicable native/profile proof. M58-T22 compares the exact independent observer's original credentials, E466 operation and immutable service revision and generation against owner evidence at the original `authority_cut`, including the original assignment binding where applicable. [M58-T22](https://github.com/agent-ix/ix-build/blob/2408530832b9e8f123aa9081e3f33c414a8a34e8/spec/machines/M58-build-service-health.md#L3727-L3736), [M58 owner profiles](https://github.com/agent-ix/ix-build/blob/2408530832b9e8f123aa9081e3f33c414a8a34e8/spec/machines/M58-build-service-health.md#L4851), [Build assignment authority](https://github.com/agent-ix/ix-build/blob/2408530832b9e8f123aa9081e3f33c414a8a34e8/spec/contracts/BUILD-ASSIGNMENT-AUTHORITY.md).

M64 receives evidence qualified by declared series, period and M57 run, producer, observation time and coverage. Use the exact planned scope as the coverage denominator. Cycle-step reporting covers 14 planned steps, with separate known skip/failure/partial counts; a skip is covered as a receipt but supplies no work measurement. For work metrics disclose eligible messages, registrations or wakes and the observed/settled subset under the actual scope. Partial throughput uses the verified subset with its missing scope disclosed. Failed, skipped and unknown counters are distinct and never count as successful work or measured zero. When the underlying denominator is unknown, report the gap. Deduplicate by original observation; OTLP loss has no custody consequence.

## Owning sources and verification

The Relay operating sources are [M15–M24 on 549928aa](https://github.com/agent-ix/ix-relay/tree/549928aa4c14bde37d1cb344cf8bc2301755fe9a/spec/machines) and [E378/E379 v1](https://github.com/agent-ix/ix-relay/tree/549928aa4c14bde37d1cb344cf8bc2301755fe9a/spec/events). The Board owning sources are [M57](https://github.com/agent-ix/ix-board/blob/041c28f96b86c3e49c43445ff35160bb88818cd3/spec/machines/M57-cadence-and-scheduled-execution.md) and [M64](https://github.com/agent-ix/ix-board/blob/041c28f96b86c3e49c43445ff35160bb88818cd3/spec/machines/M64-measurement-and-publishing.md). The common envelope is pinned to `aba3ce767b18eb268c1bbbb18876d9297d0da7a9` and business types to `e8dc67c2fc852e5a40e6972e90e30474cb48d043`.

The bounded witness checks a complete cycle, step-1 outage, missing snapshot, exact resumed custody, duplicate and ambiguous receipts, timer allocation, escalation gaps and independent recovery. The owner must qualify the live schedule allotment, durable failure path, watcher health policy and provider evidence. Independent design review and Quoin assessment remain separate acceptance evidence. [Bounded request](../formal/watcher-cycle.run.json).
