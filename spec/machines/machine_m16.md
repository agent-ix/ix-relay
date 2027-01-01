---
id: machine_m16
title: "M16 registration operating model"
type: state_machine
object: state_machine
relationships:
  - type: references
    target: ix://agent-ix/ix-relay/subject_m16
operating_contract:
  owner: ix://agent-ix/ix-relay/FR-1576
  subject: ix://agent-ix/ix-relay/subject_m16
  common_contract: ix://agent-ix/dev-team/FR-020
  common_revision: "aba3ce767b18eb268c1bbbb18876d9297d0da7a9"
  initial_state: pending
  terminal_states: ["replaced","retired","pruned"]
  actors:
    - id: native_hook
      authority: ix://agent-ix/ix-relay/FR-1576
    - id: launcher
      authority: ix://agent-ix/ix-relay/FR-1576
    - id: watcher
      authority: ix://agent-ix/ix-relay/FR-1576
    - id: clock
      authority: ix://agent-ix/ix-relay/FR-1576
    - id: native_owner
      authority: ix://agent-ix/ix-relay/FR-1576
    - id: operator
      authority: ix://agent-ix/ix-relay/FR-1576
    - id: retention
      authority: ix://agent-ix/ix-relay/FR-1576
---

# [machine_m16] M16 registration operating model

[FR-1576](FR-1576.md) owns the evidence, actors, effects and clocks. The closed executable row source is [m16-operating.json](m16-operating.json). This projection does not add permissions. Every normalized variant below retains its source-row identity; input kind names are local typed inputs, and catalogue emissions retain their declared schemas.

## Properties

| Field | Type | Multiplicity | Constraints | Description |
|---|---|---|---|---|
| subject | JsonObject | 1..1 |  | Exact issuer-qualified subject and generation |
| revision | Integer | 1..1 |  | Nonnegative expected revision |
| event | JsonObject | 1..1 |  | Authenticated origin and immutable original identity |
| evidence | JsonObject | 1..1 |  | Attributable typed source records, not self-reported guard flags |
| policy | JsonObject | 1..1 |  | Exact approved model, clock and provider bindings |

## Invariants

Selection evaluates all applicable guards with the FR-020 truth algebra. Unknown or conflicting evidence grants no effect. All writes compare expected subject/address/custody revisions; original disposition, deadline and outbox survive restart. Effects are those named by the selected JSON row and verified through the owning adapters.

## Replacement producer binding

T18's replacement_observed variant produces the exact fence/admission hold before successor T05 can become Live. Final T18/T15 consume actual successor Live and the same intent/fence; cancellation and original revalidation preserve the address reservation until atomic safe admission. FR-1576 defines the complete original-intent and negative/recovery contract.

## Operations

### request

Source `M16-T01`. Actors native_hook, launcher; inputs registration_requested, policy_resolved; guard actor_authorized and genuine_start and exact_identity and current_generation and new_request and verification_policy; target pending; effects persist_request, start_verification_deadline; emitted none. Attributable source records are defined by FR-1576.

### request_invalid

Source `M16-T02`. Actors native_hook, launcher; inputs registration_requested; guard actor_authorized and request_invalid; target unchanged; effects refuse_request; emitted none. Attributable source records are defined by FR-1576.

### verify

Source `M16-T03`. Actors watcher; inputs registration_verified; guard actor_authorized and topology_verified and current_generation and home_verified; target verified; effects bind_registration, cancel_verification_deadline; emitted registration_verified. Attributable source records are defined by FR-1576.

### verification_expired

Source `M16-T04`. Actors clock; inputs verification_deadline_elapsed; guard actor_authorized and verification_deadline_current and deadline_elapsed; target pruned; effects remove_request, consume_deadline; emitted registration_pruned. Attributable source records are defined by FR-1576.

### first_heartbeat

Source `M16-T05`. Actors watcher, native_owner; inputs registration_renewed, native_session_started; guard actor_authorized and current_generation and heartbeat_current and heartbeat_policy and live_admission_available; target live; effects admit_live, renew_registration_lease, mark_publication_dirty; emitted none. Attributable source records are defined by FR-1576.

### heartbeat

Source `M16-T06`. Actors watcher; inputs registration_renewed; guard actor_authorized and current_generation and heartbeat_current and heartbeat_policy; target live; effects renew_registration_lease; emitted none. Attributable source records are defined by FR-1576.

### topology_lost

Source `M16-T07`. Actors watcher, clock; inputs directory_refresh_failed, publication_deadline_elapsed; guard actor_authorized and topology_loss_current; target unverified; effects hold_new_attempts; emitted none. Attributable source records are defined by FR-1576.

### reverify

Source `M16-T08`. Actors watcher; inputs registration_verified; guard actor_authorized and topology_verified and current_generation and home_verified and live_admission_available and unfenced_registration and heartbeat_current and heartbeat_policy; target live; effects admit_live, renew_registration_lease; emitted registration_verified. Attributable source records are defined by FR-1576.

### registration_expired

Source `M16-T09`. Actors clock; inputs registration_deadline_elapsed; guard actor_authorized and registration_deadline_current and deadline_elapsed; target stale; effects hold_new_attempts, request_open_custody_recovery, start_stale_age; emitted registration_expired. Attributable source records are defined by FR-1576.

### stale_reverify

Source `M16-T10`. Actors watcher; inputs registration_verified; guard actor_authorized and topology_verified and current_generation and home_verified and same_session and live_admission_available and unfenced_registration and heartbeat_current and heartbeat_policy; target live; effects admit_live, renew_registration_lease; emitted registration_verified. Attributable source records are defined by FR-1576.

### move_observed

Source `M16-T11`. Actors watcher; inputs directory_published; guard actor_authorized and same_session_moved and current_generation and relink_policy; target relinking; effects hold_new_attempts, start_relink_deadline; emitted none. Attributable source records are defined by FR-1576.

### relink

Source `M16-T12`. Actors watcher; inputs registration_relinked; guard actor_authorized and topology_verified and same_session_moved and current_generation and live_admission_available and heartbeat_current and heartbeat_policy and unfenced_registration; target live; effects update_place, cancel_relink_deadline, admit_live, renew_registration_lease; emitted registration_relinked. Attributable source records are defined by FR-1576.

### relink_expired

Source `M16-T13`. Actors clock; inputs relink_deadline_elapsed; guard actor_authorized and relink_deadline_current and deadline_elapsed; target unverified; effects hold_new_attempts, consume_deadline; emitted none. Attributable source records are defined by FR-1576.

### claim

Source `M16-T14`. Actors operator; inputs registration_claimed; guard actor_authorized and claim_authorized and claim_other_session and claim_successor_qualified; target displaced; effects fence_generation, reserve_replacement_admission, hold_new_attempts, request_open_custody_recovery; emitted registration_claimed. Attributable source records are defined by FR-1576.

### displaced_replaced

Source `M16-T15`. Actors watcher; inputs registration_replaced; guard actor_authorized and successor_verified and prior_fenced and replacement_intent_current; target replaced; effects fence_generation, cancel_registration_deadlines, request_successor_custody, complete_replacement_intent; emitted registration_replaced. Attributable source records are defined by FR-1576.

### reclaim

Source `M16-T16`. Actors operator; inputs registration_claimed; guard actor_authorized and claim_authorized and not claim_other_session and current_generation and live_admission_available and replacement_reclaim_authorized and heartbeat_current and heartbeat_policy and topology_verified and home_verified; target live; effects remove_fence, admit_live, renew_registration_lease, finish_replacement_cancellation; emitted registration_claimed. Attributable source records are defined by FR-1576.

### displaced_ended

Source `M16-T17`. Actors clock; inputs displaced_deadline_elapsed; guard actor_authorized and native_end_verified and displaced_deadline_current and deadline_elapsed and no_successor; target stale; effects hold_new_attempts, request_open_custody_recovery, start_stale_age; emitted registration_expired. Attributable source records are defined by FR-1576.

### replacement_observed

Source `M16-T18`. Actors watcher; inputs replacement_observed; guard actor_authorized and replacement_observation_verified and no_active_replacement; target unverified; effects fence_generation, hold_new_attempts, reserve_replacement_admission, cancel_relink_deadline; emitted none. Attributable source records are defined by FR-1576.

### replace

Source `M16-T18`. Actors watcher; inputs registration_replaced; guard actor_authorized and successor_verified and prior_fenced and replacement_intent_current; target replaced; effects fence_generation, cancel_registration_deadlines, request_successor_custody, complete_replacement_intent; emitted registration_replaced. Attributable source records are defined by FR-1576.

### retire

Source `M16-T19`. Actors watcher, launcher; inputs registration_retired; guard actor_authorized and retirement_verified and replacement_retirement_finality; target retired; effects fence_generation, finalize_replacement_admission, cancel_registration_deadlines, request_retired_custody; emitted registration_retired. Attributable source records are defined by FR-1576.

### native_ended

Source `M16-T20`. Actors native_owner; inputs native_session_ended; guard actor_authorized and native_end_verified and current_generation; target unverified; effects hold_new_attempts; emitted none. Attributable source records are defined by FR-1576.

### prune

Source `M16-T21`. Actors retention; inputs prune_requested; guard actor_authorized and stale_age_elapsed and custody_accounted and replacement_obligations_final; target pruned; effects remove_binding; emitted registration_pruned. Attributable source records are defined by FR-1576.

### prune_refused

Source `M16-T22`. Actors retention; inputs prune_requested; guard actor_authorized and stale_age_elapsed and not custody_accounted and replacement_obligations_final; target unchanged; effects refuse_custody; emitted none. Attributable source records are defined by FR-1576.

### request_duplicate

Source `M16-T23`. Actors native_hook, launcher; inputs registration_requested; guard actor_authorized and same_business_request; target unchanged; effects return_original_disposition; emitted none. Attributable source records are defined by FR-1576.

### stale_evidence

Source `M16-T24`. Actors watcher; inputs registration_verified, registration_renewed, registration_relinked; guard actor_authorized and old_generation; target unchanged; effects none; emitted none. Attributable source records are defined by FR-1576.

### replacement_cancel_authorized

Source `M16-T18`. Actors operator; inputs replacement_cancelled; guard actor_authorized and claim_authorized and replacement_cancellation_verified; target unchanged; effects cancel_replacement_admission; emitted none. Attributable source records are defined by FR-1576.

### replacement_reverified

Source `M16-T08`. Actors watcher; inputs registration_verified; guard actor_authorized and topology_verified and current_generation and home_verified and replacement_reclaim_authorized and live_admission_available and heartbeat_current and heartbeat_policy; target live; effects remove_fence, admit_live, renew_registration_lease, finish_replacement_cancellation; emitted registration_verified. Attributable source records are defined by FR-1576.

### stale_replacement_reverified

Source `M16-T10`. Actors watcher; inputs registration_verified; guard actor_authorized and topology_verified and current_generation and home_verified and same_session and replacement_reclaim_authorized and live_admission_available and heartbeat_current and heartbeat_policy; target live; effects remove_fence, admit_live, renew_registration_lease, finish_replacement_cancellation; emitted registration_verified. Attributable source records are defined by FR-1576.

## States

| State | Description |
|---|---|
| absent | Absent subject is a creation input, not a persisted registration state. |
| pending | Declared subject state with the conditional continuations below. |
| verified | Declared subject state with the conditional continuations below. |
| pruned | Terminal subject outcome. |
| live | Declared subject state with the conditional continuations below. |
| unverified | Declared subject state with the conditional continuations below. |
| stale | Declared subject state with the conditional continuations below. |
| relinking | Declared subject state with the conditional continuations below. |
| displaced | Declared subject state with the conditional continuations below. |
| replaced | Terminal subject outcome. |
| retired | Terminal subject outcome. |

## Transitions

| From | To | Trigger | Guard | Emits |
|---|---|---|---|---|
| absent | pending | request | actor_authorized and genuine_start and exact_identity and current_generation and new_request and verification_policy |  |
| absent | absent | request_invalid | actor_authorized and request_invalid |  |
| pending | verified | verify | actor_authorized and topology_verified and current_generation and home_verified | registration_verified |
| pending | pruned | verification_expired | actor_authorized and verification_deadline_current and deadline_elapsed | registration_pruned |
| verified | live | first_heartbeat | actor_authorized and current_generation and heartbeat_current and heartbeat_policy and live_admission_available |  |
| live | live | heartbeat | actor_authorized and current_generation and heartbeat_current and heartbeat_policy |  |
| live | unverified | topology_lost | actor_authorized and topology_loss_current |  |
| unverified | live | reverify | actor_authorized and topology_verified and current_generation and home_verified and live_admission_available and unfenced_registration and heartbeat_current and heartbeat_policy | registration_verified |
| live | stale | registration_expired | actor_authorized and registration_deadline_current and deadline_elapsed | registration_expired |
| unverified | stale | registration_expired | actor_authorized and registration_deadline_current and deadline_elapsed | registration_expired |
| stale | live | stale_reverify | actor_authorized and topology_verified and current_generation and home_verified and same_session and live_admission_available and unfenced_registration and heartbeat_current and heartbeat_policy | registration_verified |
| live | relinking | move_observed | actor_authorized and same_session_moved and current_generation and relink_policy |  |
| relinking | live | relink | actor_authorized and topology_verified and same_session_moved and current_generation and live_admission_available and heartbeat_current and heartbeat_policy and unfenced_registration | registration_relinked |
| relinking | unverified | relink_expired | actor_authorized and relink_deadline_current and deadline_elapsed |  |
| live | displaced | claim | actor_authorized and claim_authorized and claim_other_session and claim_successor_qualified | registration_claimed |
| displaced | replaced | displaced_replaced | actor_authorized and successor_verified and prior_fenced and replacement_intent_current | registration_replaced |
| displaced | live | reclaim | actor_authorized and claim_authorized and not claim_other_session and current_generation and live_admission_available and replacement_reclaim_authorized and heartbeat_current and heartbeat_policy and topology_verified and home_verified | registration_claimed |
| displaced | stale | displaced_ended | actor_authorized and native_end_verified and displaced_deadline_current and deadline_elapsed and no_successor | registration_expired |
| live | unverified | replacement_observed | actor_authorized and replacement_observation_verified and no_active_replacement |  |
| verified | unverified | replacement_observed | actor_authorized and replacement_observation_verified and no_active_replacement |  |
| unverified | unverified | replacement_observed | actor_authorized and replacement_observation_verified and no_active_replacement |  |
| relinking | unverified | replacement_observed | actor_authorized and replacement_observation_verified and no_active_replacement |  |
| stale | unverified | replacement_observed | actor_authorized and replacement_observation_verified and no_active_replacement |  |
| unverified | replaced | replace | actor_authorized and successor_verified and prior_fenced and replacement_intent_current | registration_replaced |
| stale | replaced | replace | actor_authorized and successor_verified and prior_fenced and replacement_intent_current | registration_replaced |
| live | retired | retire | actor_authorized and retirement_verified and replacement_retirement_finality | registration_retired |
| unverified | retired | retire | actor_authorized and retirement_verified and replacement_retirement_finality | registration_retired |
| stale | retired | retire | actor_authorized and retirement_verified and replacement_retirement_finality | registration_retired |
| displaced | retired | retire | actor_authorized and retirement_verified and replacement_retirement_finality | registration_retired |
| live | unverified | native_ended | actor_authorized and native_end_verified and current_generation |  |
| stale | pruned | prune | actor_authorized and stale_age_elapsed and custody_accounted and replacement_obligations_final | registration_pruned |
| stale | stale | prune_refused | actor_authorized and stale_age_elapsed and not custody_accounted and replacement_obligations_final |  |
| pending | pending | request_duplicate | actor_authorized and same_business_request |  |
| verified | verified | request_duplicate | actor_authorized and same_business_request |  |
| live | live | request_duplicate | actor_authorized and same_business_request |  |
| unverified | unverified | request_duplicate | actor_authorized and same_business_request |  |
| stale | stale | request_duplicate | actor_authorized and same_business_request |  |
| relinking | relinking | request_duplicate | actor_authorized and same_business_request |  |
| displaced | displaced | request_duplicate | actor_authorized and same_business_request |  |
| absent | absent | stale_evidence | actor_authorized and old_generation |  |
| pending | pending | stale_evidence | actor_authorized and old_generation |  |
| verified | verified | stale_evidence | actor_authorized and old_generation |  |
| live | live | stale_evidence | actor_authorized and old_generation |  |
| unverified | unverified | stale_evidence | actor_authorized and old_generation |  |
| stale | stale | stale_evidence | actor_authorized and old_generation |  |
| relinking | relinking | stale_evidence | actor_authorized and old_generation |  |
| displaced | displaced | stale_evidence | actor_authorized and old_generation |  |
| replaced | replaced | stale_evidence | actor_authorized and old_generation |  |
| retired | retired | stale_evidence | actor_authorized and old_generation |  |
| pruned | pruned | stale_evidence | actor_authorized and old_generation |  |
| unverified | unverified | replacement_cancel_authorized | actor_authorized and claim_authorized and replacement_cancellation_verified |  |
| stale | stale | replacement_cancel_authorized | actor_authorized and claim_authorized and replacement_cancellation_verified |  |
| displaced | displaced | replacement_cancel_authorized | actor_authorized and claim_authorized and replacement_cancellation_verified |  |
| unverified | live | replacement_reverified | actor_authorized and topology_verified and current_generation and home_verified and replacement_reclaim_authorized and live_admission_available and heartbeat_current and heartbeat_policy | registration_verified |
| stale | live | stale_replacement_reverified | actor_authorized and topology_verified and current_generation and home_verified and same_session and replacement_reclaim_authorized and live_admission_available and heartbeat_current and heartbeat_policy | registration_verified |
## Source completeness

All source rows in this projection are normalized. T01 registration creation, T02 refusal and the distinct verification/relink elapsed inputs are explicit. Current actor, identity, policy and custody evidence remain required; absence of production approval is an unknown outcome rather than an omitted row.
