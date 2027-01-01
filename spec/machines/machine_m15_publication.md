---
id: machine_m15_publication
title: "M15 publication operating model"
type: state_machine
object: state_machine
relationships:
  - type: references
    target: ix://agent-ix/ix-relay/subject_m15_publication
operating_contract:
  owner: ix://agent-ix/ix-relay/FR-1575
  subject: ix://agent-ix/ix-relay/subject_m15_publication
  common_contract: ix://agent-ix/dev-team/FR-020
  common_revision: "aba3ce767b18eb268c1bbbb18876d9297d0da7a9"
  initial_state: unknown
  terminal_states: []
  actors:
    - id: watcher
      authority: ix://agent-ix/ix-relay/FR-1575
    - id: clock
      authority: ix://agent-ix/ix-relay/FR-1575
    - id: resolver
      authority: ix://agent-ix/ix-relay/FR-1575
---

# [machine_m15_publication] M15 publication operating model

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

### publish_initial

Source `M15-T01`. Actors: watcher. Inputs: directory_published. Guard: actor_authorized and genuine_topology and newer_publication. Target: fresh. Permitted effects: write_publication, start_publication_lease. Emitted kinds: none. Concrete evidence and exact effect payload construction are defined by FR-1575, not anonymous Boolean properties.

### publish_replace

Source `M15-T02`. Actors: watcher. Inputs: directory_published. Guard: actor_authorized and genuine_topology and newer_publication. Target: fresh. Permitted effects: write_publication, start_publication_lease. Emitted kinds: none. Concrete evidence and exact effect payload construction are defined by FR-1575, not anonymous Boolean properties.

### publish_stale

Source `M15-T03`. Actors: watcher. Inputs: directory_published. Guard: actor_authorized and known_old_publication. Target: unchanged. Permitted effects: none. Emitted kinds: none. Concrete evidence and exact effect payload construction are defined by FR-1575, not anonymous Boolean properties.

### publication_expired

Source `M15-T04`. Actors: clock. Inputs: publication_deadline_elapsed. Guard: actor_authorized and publication_deadline_current and deadline_elapsed. Target: expired. Permitted effects: invalidate_publication. Emitted kinds: none. Concrete evidence and exact effect payload construction are defined by FR-1575, not anonymous Boolean properties.

### refresh_start

Source `M15-T05`. Actors: resolver. Inputs: directory_refresh_requested. Guard: actor_authorized and refresh_allowed and refresh_policy. Target: refresh_requested. Permitted effects: request_refresh, start_refresh_deadline. Emitted kinds: directory_refresh_requested. Concrete evidence and exact effect payload construction are defined by FR-1575, not anonymous Boolean properties.

### refresh_published

Source `M15-T06`. Actors: watcher. Inputs: directory_published. Guard: actor_authorized and genuine_topology and newer_publication. Target: fresh. Permitted effects: write_publication, start_publication_lease, complete_refresh. Emitted kinds: none. Concrete evidence and exact effect payload construction are defined by FR-1575, not anonymous Boolean properties.

### refresh_failed_previous

Source `M15-T07`. Actors: watcher, resolver. Inputs: directory_refresh_failed. Guard: actor_authorized and refresh_current and had_publication. Target: expired. Permitted effects: finish_refresh. Emitted kinds: directory_refresh_failed. Concrete evidence and exact effect payload construction are defined by FR-1575, not anonymous Boolean properties.

### refresh_failed_initial

Source `M15-T07`. Actors: watcher, resolver. Inputs: directory_refresh_failed. Guard: actor_authorized and refresh_current and not had_publication. Target: unknown. Permitted effects: finish_refresh. Emitted kinds: directory_refresh_failed. Concrete evidence and exact effect payload construction are defined by FR-1575, not anonymous Boolean properties.

### refresh_join

Source `M15-T08`. Actors: resolver. Inputs: directory_refresh_requested. Guard: actor_authorized and refresh_current. Target: unchanged. Permitted effects: join_refresh. Emitted kinds: none. Concrete evidence and exact effect payload construction are defined by FR-1575, not anonymous Boolean properties.

### refresh_failure_diagnostic

Source `M15-T09`. Actors: watcher, resolver. Inputs: directory_refresh_failed. Guard: actor_authorized and refresh_current. Target: unchanged. Permitted effects: none. Emitted kinds: none. Concrete evidence and exact effect payload construction are defined by FR-1575, not anonymous Boolean properties.

### publish_after_expiry

Source `M15-T10`. Actors: watcher. Inputs: directory_published. Guard: actor_authorized and genuine_topology and newer_publication. Target: fresh. Permitted effects: write_publication, start_publication_lease. Emitted kinds: none. Concrete evidence and exact effect payload construction are defined by FR-1575, not anonymous Boolean properties.

### registration_change

Source `M15-T11`. Actors: watcher. Inputs: registration_verified, registration_expired, registration_replaced, registration_relinked, registration_retired, registration_pruned. Guard: actor_authorized and registration_change_current. Target: unchanged. Permitted effects: mark_publication_dirty. Emitted kinds: none. Concrete evidence and exact effect payload construction are defined by FR-1575, not anonymous Boolean properties.

## States

| State | Description |
|---|---|
| unknown | Declared subject state with the conditional continuations below. |
| fresh | Declared subject state with the conditional continuations below. |
| expired | Declared subject state with the conditional continuations below. |
| refresh_requested | Declared subject state with the conditional continuations below. |

## Transitions

| From | To | Trigger | Guard | Emits |
|---|---|---|---|---|
| unknown | fresh | publish_initial | actor_authorized and genuine_topology and newer_publication |  |
| fresh | fresh | publish_replace | actor_authorized and genuine_topology and newer_publication |  |
| fresh | fresh | publish_stale | actor_authorized and known_old_publication |  |
| expired | expired | publish_stale | actor_authorized and known_old_publication |  |
| refresh_requested | refresh_requested | publish_stale | actor_authorized and known_old_publication |  |
| fresh | expired | publication_expired | actor_authorized and publication_deadline_current and deadline_elapsed |  |
| expired | refresh_requested | refresh_start | actor_authorized and refresh_allowed and refresh_policy | directory_refresh_requested |
| unknown | refresh_requested | refresh_start | actor_authorized and refresh_allowed and refresh_policy | directory_refresh_requested |
| refresh_requested | fresh | refresh_published | actor_authorized and genuine_topology and newer_publication |  |
| refresh_requested | expired | refresh_failed_previous | actor_authorized and refresh_current and had_publication | directory_refresh_failed |
| refresh_requested | unknown | refresh_failed_initial | actor_authorized and refresh_current and not had_publication | directory_refresh_failed |
| refresh_requested | refresh_requested | refresh_join | actor_authorized and refresh_current |  |
| fresh | fresh | refresh_failure_diagnostic | actor_authorized and refresh_current |  |
| expired | fresh | publish_after_expiry | actor_authorized and genuine_topology and newer_publication |  |
| unknown | unknown | registration_change | actor_authorized and registration_change_current |  |
| fresh | fresh | registration_change | actor_authorized and registration_change_current |  |
| expired | expired | registration_change | actor_authorized and registration_change_current |  |
| refresh_requested | refresh_requested | registration_change | actor_authorized and registration_change_current |  |

## Source completeness

All source rows in this projection are normalized. T01 registration creation, T02 refusal and the distinct verification/relink elapsed inputs are explicit. Current actor, identity, policy and custody evidence remain required; absence of production approval is an unknown outcome rather than an omitted row.
