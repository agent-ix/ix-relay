---
id: machine_m15_lookup
title: "M15 lookup operating model"
type: state_machine
object: state_machine
relationships:
  - type: references
    target: ix://agent-ix/ix-relay/subject_m15_lookup
operating_contract:
  owner: ix://agent-ix/ix-relay/FR-1575
  subject: ix://agent-ix/ix-relay/subject_m15_lookup
  common_contract: ix://agent-ix/dev-team/FR-020
  common_revision: "aba3ce767b18eb268c1bbbb18876d9297d0da7a9"
  initial_state: lookup_started
  terminal_states: ["lookup_absent","unique","ambiguous","unavailable"]
  actors:
    - id: resolver
      authority: ix://agent-ix/ix-relay/FR-1575
---

# [machine_m15_lookup] M15 lookup operating model

[FR-1575](FR-1575.md) owns the evidence, actors, effects and clocks. The closed executable row source is [m15-operating.json](m15-operating.json). This projection does not add permissions. Every normalized variant below retains its source-row identity; input kind names are local typed inputs, and catalogue emissions retain their declared schemas.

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

### lookup_unique

Source `M15-T12`. Actors: resolver. Inputs: lookup_requested, directory_published. Guard: actor_authorized and exact_address and publication_fresh and coverage_complete and one_match and recipient_live. Target: unique. Permitted effects: return_binding. Emitted kinds: directory_resolved. Concrete evidence and exact effect payload construction are defined by FR-1575, not anonymous Boolean properties.

### lookup_absent

Source `M15-T13`. Actors: resolver. Inputs: lookup_requested, directory_published. Guard: actor_authorized and exact_address and publication_fresh and coverage_complete and zero_matches. Target: lookup_absent. Permitted effects: return_absent. Emitted kinds: directory_resolved. Concrete evidence and exact effect payload construction are defined by FR-1575, not anonymous Boolean properties.

### lookup_ambiguous

Source `M15-T14`. Actors: resolver. Inputs: lookup_requested, directory_published. Guard: actor_authorized and exact_address and publication_fresh and coverage_complete and several_matches. Target: ambiguous. Permitted effects: return_ambiguous. Emitted kinds: directory_resolved. Concrete evidence and exact effect payload construction are defined by FR-1575, not anonymous Boolean properties.

### lookup_unverified

Source `M15-T15`. Actors: resolver. Inputs: lookup_requested, directory_published. Guard: actor_authorized and exact_address and publication_fresh and coverage_complete and one_match and not recipient_live. Target: unavailable. Permitted effects: return_unavailable. Emitted kinds: directory_resolved. Concrete evidence and exact effect payload construction are defined by FR-1575, not anonymous Boolean properties.

### lookup_refresh_start

Source `M15-T16`. Actors: resolver. Inputs: lookup_requested. Guard: actor_authorized and exact_address and not publication_fresh and refresh_policy and caller_deadline_current and refresh_allowed. Target: awaiting_refresh. Permitted effects: request_refresh, start_refresh_deadline. Emitted kinds: directory_refresh_requested. Concrete evidence and exact effect payload construction are defined by FR-1575, not anonymous Boolean properties.

### lookup_refresh_join

Source `M15-T16`. Actor resolver. Input lookup_requested. Guard: actor_authorized and exact_address and not publication_fresh and refresh_policy and caller_deadline_current and refresh_current. Target awaiting_refresh. Permitted effect join_refresh; no new E132 dispatch. The original refresh identity/deadline and the individual caller deadline remain unchanged.

### lookup_failed

Source `M15-T17`. Actors: resolver. Inputs: directory_refresh_failed, lookup_deadline_elapsed. Guard: actor_authorized and lookup_failure_current. Target: unavailable. Permitted effects: return_unavailable. Emitted kinds: directory_resolved. Concrete evidence and exact effect payload construction are defined by FR-1575, not anonymous Boolean properties.

### invalid_address

Source `M15-T18`. Actors: resolver. Inputs: lookup_requested. Guard: actor_authorized and not exact_address. Target: unchanged. Permitted effects: refuse_invalid_address. Emitted kinds: none. Concrete evidence and exact effect payload construction are defined by FR-1575, not anonymous Boolean properties.

## States

| State | Description |
|---|---|
| lookup_started | Declared subject state with the conditional continuations below. |
| awaiting_refresh | Declared subject state with the conditional continuations below. |
| unique | Terminal subject outcome. |
| lookup_absent | Terminal subject outcome. |
| ambiguous | Terminal subject outcome. |
| unavailable | Terminal subject outcome. |

## Transitions

| From | To | Trigger | Guard | Emits |
|---|---|---|---|---|
| lookup_started | unique | lookup_unique | actor_authorized and exact_address and publication_fresh and coverage_complete and one_match and recipient_live | directory_resolved |
| awaiting_refresh | unique | lookup_unique | actor_authorized and exact_address and publication_fresh and coverage_complete and one_match and recipient_live | directory_resolved |
| lookup_started | lookup_absent | lookup_absent | actor_authorized and exact_address and publication_fresh and coverage_complete and zero_matches | directory_resolved |
| awaiting_refresh | lookup_absent | lookup_absent | actor_authorized and exact_address and publication_fresh and coverage_complete and zero_matches | directory_resolved |
| lookup_started | ambiguous | lookup_ambiguous | actor_authorized and exact_address and publication_fresh and coverage_complete and several_matches | directory_resolved |
| awaiting_refresh | ambiguous | lookup_ambiguous | actor_authorized and exact_address and publication_fresh and coverage_complete and several_matches | directory_resolved |
| lookup_started | unavailable | lookup_unverified | actor_authorized and exact_address and publication_fresh and coverage_complete and one_match and not recipient_live | directory_resolved |
| awaiting_refresh | unavailable | lookup_unverified | actor_authorized and exact_address and publication_fresh and coverage_complete and one_match and not recipient_live | directory_resolved |
| lookup_started | awaiting_refresh | lookup_refresh_start | actor_authorized and exact_address and not publication_fresh and refresh_policy and caller_deadline_current and refresh_allowed | directory_refresh_requested |
| lookup_started | awaiting_refresh | lookup_refresh_join | actor_authorized and exact_address and not publication_fresh and refresh_policy and caller_deadline_current and refresh_current | |
| awaiting_refresh | unavailable | lookup_failed | actor_authorized and lookup_failure_current | directory_resolved |
| lookup_started | lookup_started | invalid_address | actor_authorized and not exact_address |  |

## Source completeness

All source rows in this projection are normalized. T01 registration creation, T02 refusal and the distinct verification/relink elapsed inputs are explicit. Current actor, identity, policy and custody evidence remain required; absence of production approval is an unknown outcome rather than an omitted row.
