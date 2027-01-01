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

## Operations

### request

Source `M16-T01`. Actors: native_hook, launcher. Inputs: registration_requested, policy_resolved. Guard: actor_authorized and genuine_start and exact_identity and current_generation and new_request and verification_policy. Target: pending. Permitted effects: persist_request, start_verification_deadline. Emitted kinds: none. Concrete evidence and exact effect payload construction are defined by FR-1576, not anonymous Boolean properties.

### request_invalid

Source `M16-T02`. Actors: native_hook, launcher. Inputs: registration_requested. Guard: actor_authorized and request_invalid. Target: unchanged. Permitted effects: refuse_request. Emitted kinds: none. Concrete evidence and exact effect payload construction are defined by FR-1576, not anonymous Boolean properties.

### verify

Source `M16-T03`. Actors: watcher. Inputs: registration_verified. Guard: actor_authorized and topology_verified and current_generation and home_verified. Target: verified. Permitted effects: bind_registration, cancel_verification_deadline. Emitted kinds: registration_verified. Concrete evidence and exact effect payload construction are defined by FR-1576, not anonymous Boolean properties.

### verification_expired

Source `M16-T04`. Actors: clock. Inputs: verification_deadline_elapsed. Guard: actor_authorized and verification_deadline_current and deadline_elapsed. Target: pruned. Permitted effects: remove_request, consume_deadline. Emitted kinds: registration_pruned. Concrete evidence and exact effect payload construction are defined by FR-1576, not anonymous Boolean properties.

### first_heartbeat

Source `M16-T05`. Actors: watcher, native_owner. Inputs: registration_renewed, native_session_started. Guard: actor_authorized and current_generation and heartbeat_current and heartbeat_policy. Target: live. Permitted effects: admit_live, renew_registration_lease, mark_publication_dirty. Emitted kinds: none. Concrete evidence and exact effect payload construction are defined by FR-1576, not anonymous Boolean properties.

### heartbeat

Source `M16-T06`. Actors: watcher. Inputs: registration_renewed. Guard: actor_authorized and current_generation and heartbeat_current and heartbeat_policy. Target: live. Permitted effects: renew_registration_lease. Emitted kinds: none. Concrete evidence and exact effect payload construction are defined by FR-1576, not anonymous Boolean properties.

### topology_lost

Source `M16-T07`. Actors: watcher, clock. Inputs: directory_refresh_failed, publication_deadline_elapsed. Guard: actor_authorized and topology_loss_current. Target: unverified. Permitted effects: hold_new_attempts. Emitted kinds: none. Concrete evidence and exact effect payload construction are defined by FR-1576, not anonymous Boolean properties.

### reverify

Source `M16-T08`. Actors: watcher. Inputs: registration_verified. Guard: actor_authorized and topology_verified and current_generation and home_verified. Target: live. Permitted effects: admit_live. Emitted kinds: registration_verified. Concrete evidence and exact effect payload construction are defined by FR-1576, not anonymous Boolean properties.

### registration_expired

Source `M16-T09`. Actors: clock. Inputs: registration_deadline_elapsed. Guard: actor_authorized and registration_deadline_current and deadline_elapsed. Target: stale. Permitted effects: hold_new_attempts, request_open_custody_recovery, start_stale_age. Emitted kinds: registration_expired. Concrete evidence and exact effect payload construction are defined by FR-1576, not anonymous Boolean properties.

### stale_reverify

Source `M16-T10`. Actors: watcher. Inputs: registration_verified. Guard: actor_authorized and topology_verified and current_generation and home_verified and same_session. Target: live. Permitted effects: admit_live. Emitted kinds: registration_verified. Concrete evidence and exact effect payload construction are defined by FR-1576, not anonymous Boolean properties.

### move_observed

Source `M16-T11`. Actors: watcher. Inputs: directory_published. Guard: actor_authorized and same_session_moved and current_generation and relink_policy. Target: relinking. Permitted effects: hold_new_attempts, start_relink_deadline. Emitted kinds: none. Concrete evidence and exact effect payload construction are defined by FR-1576, not anonymous Boolean properties.

### relink

Source `M16-T12`. Actors: watcher. Inputs: registration_relinked. Guard: actor_authorized and topology_verified and same_session_moved and current_generation. Target: live. Permitted effects: update_place, cancel_relink_deadline, admit_live. Emitted kinds: registration_relinked. Concrete evidence and exact effect payload construction are defined by FR-1576, not anonymous Boolean properties.

### relink_expired

Source `M16-T13`. Actors: clock. Inputs: relink_deadline_elapsed. Guard: actor_authorized and relink_deadline_current and deadline_elapsed. Target: unverified. Permitted effects: hold_new_attempts, consume_deadline. Emitted kinds: none. Concrete evidence and exact effect payload construction are defined by FR-1576, not anonymous Boolean properties.

### claim

Source `M16-T14`. Actors: operator. Inputs: registration_claimed. Guard: actor_authorized and claim_authorized and claim_other_session. Target: displaced. Permitted effects: fence_generation, hold_new_attempts, request_open_custody_recovery. Emitted kinds: registration_claimed. Concrete evidence and exact effect payload construction are defined by FR-1576, not anonymous Boolean properties.

### displaced_replaced

Source `M16-T15`. Actors: watcher. Inputs: registration_replaced. Guard: actor_authorized and successor_verified and prior_fenced. Target: replaced. Permitted effects: fence_generation, cancel_registration_deadlines, request_successor_custody. Emitted kinds: registration_replaced. Concrete evidence and exact effect payload construction are defined by FR-1576, not anonymous Boolean properties.

### reclaim

Source `M16-T16`. Actors: operator. Inputs: registration_claimed. Guard: actor_authorized and claim_authorized and not claim_other_session and current_generation. Target: live. Permitted effects: remove_fence, admit_live. Emitted kinds: registration_claimed. Concrete evidence and exact effect payload construction are defined by FR-1576, not anonymous Boolean properties.

### displaced_ended

Source `M16-T17`. Actors: clock. Inputs: displaced_deadline_elapsed. Guard: actor_authorized and native_end_verified and displaced_deadline_current and deadline_elapsed and no_successor. Target: stale. Permitted effects: hold_new_attempts, request_open_custody_recovery, start_stale_age. Emitted kinds: registration_expired. Concrete evidence and exact effect payload construction are defined by FR-1576, not anonymous Boolean properties.

### replace

Source `M16-T18`. Actors: watcher. Inputs: registration_replaced. Guard: actor_authorized and successor_verified and prior_fenced. Target: replaced. Permitted effects: fence_generation, cancel_registration_deadlines, request_successor_custody. Emitted kinds: registration_replaced. Concrete evidence and exact effect payload construction are defined by FR-1576, not anonymous Boolean properties.

### retire

Source `M16-T19`. Actors: watcher, launcher. Inputs: registration_retired. Guard: actor_authorized and retirement_verified. Target: retired. Permitted effects: fence_generation, cancel_registration_deadlines, request_retired_custody. Emitted kinds: registration_retired. Concrete evidence and exact effect payload construction are defined by FR-1576, not anonymous Boolean properties.

### native_ended

Source `M16-T20`. Actors: native_owner. Inputs: native_session_ended. Guard: actor_authorized and native_end_verified and current_generation. Target: unverified. Permitted effects: hold_new_attempts. Emitted kinds: none. Concrete evidence and exact effect payload construction are defined by FR-1576, not anonymous Boolean properties.

### prune

Source `M16-T21`. Actors: retention. Inputs: prune_requested. Guard: actor_authorized and stale_age_elapsed and custody_accounted. Target: pruned. Permitted effects: remove_binding. Emitted kinds: registration_pruned. Concrete evidence and exact effect payload construction are defined by FR-1576, not anonymous Boolean properties.

### prune_refused

Source `M16-T22`. Actors: retention. Inputs: prune_requested. Guard: actor_authorized and stale_age_elapsed and not custody_accounted. Target: unchanged. Permitted effects: refuse_custody. Emitted kinds: none. Concrete evidence and exact effect payload construction are defined by FR-1576, not anonymous Boolean properties.

### request_duplicate

Source `M16-T23`. Actors: native_hook, launcher. Inputs: registration_requested. Guard: actor_authorized and same_business_request. Target: unchanged. Permitted effects: return_original_disposition. Emitted kinds: none. Concrete evidence and exact effect payload construction are defined by FR-1576, not anonymous Boolean properties.

### stale_evidence

Source `M16-T24`. Actors: watcher. Inputs: registration_verified, registration_renewed, registration_relinked. Guard: actor_authorized and old_generation. Target: unchanged. Permitted effects: none. Emitted kinds: none. Concrete evidence and exact effect payload construction are defined by FR-1576, not anonymous Boolean properties.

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
| verified | live | first_heartbeat | actor_authorized and current_generation and heartbeat_current and heartbeat_policy |  |
| live | live | heartbeat | actor_authorized and current_generation and heartbeat_current and heartbeat_policy |  |
| live | unverified | topology_lost | actor_authorized and topology_loss_current |  |
| unverified | live | reverify | actor_authorized and topology_verified and current_generation and home_verified | registration_verified |
| live | stale | registration_expired | actor_authorized and registration_deadline_current and deadline_elapsed | registration_expired |
| unverified | stale | registration_expired | actor_authorized and registration_deadline_current and deadline_elapsed | registration_expired |
| stale | live | stale_reverify | actor_authorized and topology_verified and current_generation and home_verified and same_session | registration_verified |
| live | relinking | move_observed | actor_authorized and same_session_moved and current_generation and relink_policy |  |
| relinking | live | relink | actor_authorized and topology_verified and same_session_moved and current_generation | registration_relinked |
| relinking | unverified | relink_expired | actor_authorized and relink_deadline_current and deadline_elapsed |  |
| live | displaced | claim | actor_authorized and claim_authorized and claim_other_session | registration_claimed |
| displaced | replaced | displaced_replaced | actor_authorized and successor_verified and prior_fenced | registration_replaced |
| displaced | live | reclaim | actor_authorized and claim_authorized and not claim_other_session and current_generation | registration_claimed |
| displaced | stale | displaced_ended | actor_authorized and native_end_verified and displaced_deadline_current and deadline_elapsed and no_successor | registration_expired |
| live | replaced | replace | actor_authorized and successor_verified and prior_fenced | registration_replaced |
| unverified | replaced | replace | actor_authorized and successor_verified and prior_fenced | registration_replaced |
| relinking | replaced | replace | actor_authorized and successor_verified and prior_fenced | registration_replaced |
| stale | replaced | replace | actor_authorized and successor_verified and prior_fenced | registration_replaced |
| verified | replaced | replace | actor_authorized and successor_verified and prior_fenced | registration_replaced |
| live | retired | retire | actor_authorized and retirement_verified | registration_retired |
| unverified | retired | retire | actor_authorized and retirement_verified | registration_retired |
| stale | retired | retire | actor_authorized and retirement_verified | registration_retired |
| displaced | retired | retire | actor_authorized and retirement_verified | registration_retired |
| live | unverified | native_ended | actor_authorized and native_end_verified and current_generation |  |
| stale | pruned | prune | actor_authorized and stale_age_elapsed and custody_accounted | registration_pruned |
| stale | stale | prune_refused | actor_authorized and stale_age_elapsed and not custody_accounted |  |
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

## Source completeness

All source rows in this projection are normalized. T01 registration creation, T02 refusal and the distinct verification/relink elapsed inputs are explicit. Current actor, identity, policy and custody evidence remain required; absence of production approval is an unknown outcome rather than an omitted row.
