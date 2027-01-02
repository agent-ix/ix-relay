---
id: machine_m15_lookup
title: "M15 lookup operating model"
type: state_machine
object: state_machine
relationships:
  - type: references
    target: ix://agent-ix/ix-relay/subject_m15_lookup
  - type: consumes
    target: ix://agent-ix/ix-relay/E131
  - type: consumes
    target: ix://agent-ix/ix-relay/E133
  - type: raises
    target: ix://agent-ix/ix-relay/E134
  - type: raises
    target: ix://agent-ix/ix-relay/E132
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
  transitions:
    - id: M15-T12_lookup_unique__lookup_started__lookup_requested__resolver
      operation: lookup_unique__lookup_started__lookup_requested__resolver
      event: ix://agent-ix/ix-relay/m15_lookup_requested
      actor: resolver
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_return_binding"]
      emitted_events: ["ix://agent-ix/ix-relay/E134"]
    - id: M15-T12_lookup_unique__lookup_started__directory_published__resolver
      operation: lookup_unique__lookup_started__directory_published__resolver
      event: ix://agent-ix/ix-relay/E131
      actor: resolver
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_return_binding"]
      emitted_events: ["ix://agent-ix/ix-relay/E134"]
    - id: M15-T12_lookup_unique__awaiting_refresh__lookup_requested__resolver
      operation: lookup_unique__awaiting_refresh__lookup_requested__resolver
      event: ix://agent-ix/ix-relay/m15_lookup_requested
      actor: resolver
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_return_binding"]
      emitted_events: ["ix://agent-ix/ix-relay/E134"]
    - id: M15-T12_lookup_unique__awaiting_refresh__directory_published__resolver
      operation: lookup_unique__awaiting_refresh__directory_published__resolver
      event: ix://agent-ix/ix-relay/E131
      actor: resolver
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_return_binding"]
      emitted_events: ["ix://agent-ix/ix-relay/E134"]
    - id: M15-T13_lookup_absent__lookup_started__lookup_requested__resolver
      operation: lookup_absent__lookup_started__lookup_requested__resolver
      event: ix://agent-ix/ix-relay/m15_lookup_requested
      actor: resolver
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_return_absent"]
      emitted_events: ["ix://agent-ix/ix-relay/E134"]
    - id: M15-T13_lookup_absent__lookup_started__directory_published__resolver
      operation: lookup_absent__lookup_started__directory_published__resolver
      event: ix://agent-ix/ix-relay/E131
      actor: resolver
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_return_absent"]
      emitted_events: ["ix://agent-ix/ix-relay/E134"]
    - id: M15-T13_lookup_absent__awaiting_refresh__lookup_requested__resolver
      operation: lookup_absent__awaiting_refresh__lookup_requested__resolver
      event: ix://agent-ix/ix-relay/m15_lookup_requested
      actor: resolver
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_return_absent"]
      emitted_events: ["ix://agent-ix/ix-relay/E134"]
    - id: M15-T13_lookup_absent__awaiting_refresh__directory_published__resolver
      operation: lookup_absent__awaiting_refresh__directory_published__resolver
      event: ix://agent-ix/ix-relay/E131
      actor: resolver
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_return_absent"]
      emitted_events: ["ix://agent-ix/ix-relay/E134"]
    - id: M15-T14_lookup_ambiguous__lookup_started__lookup_requested__resolver
      operation: lookup_ambiguous__lookup_started__lookup_requested__resolver
      event: ix://agent-ix/ix-relay/m15_lookup_requested
      actor: resolver
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_return_ambiguous"]
      emitted_events: ["ix://agent-ix/ix-relay/E134"]
    - id: M15-T14_lookup_ambiguous__lookup_started__directory_published__resolver
      operation: lookup_ambiguous__lookup_started__directory_published__resolver
      event: ix://agent-ix/ix-relay/E131
      actor: resolver
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_return_ambiguous"]
      emitted_events: ["ix://agent-ix/ix-relay/E134"]
    - id: M15-T14_lookup_ambiguous__awaiting_refresh__lookup_requested__resolver
      operation: lookup_ambiguous__awaiting_refresh__lookup_requested__resolver
      event: ix://agent-ix/ix-relay/m15_lookup_requested
      actor: resolver
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_return_ambiguous"]
      emitted_events: ["ix://agent-ix/ix-relay/E134"]
    - id: M15-T14_lookup_ambiguous__awaiting_refresh__directory_published__resolver
      operation: lookup_ambiguous__awaiting_refresh__directory_published__resolver
      event: ix://agent-ix/ix-relay/E131
      actor: resolver
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_return_ambiguous"]
      emitted_events: ["ix://agent-ix/ix-relay/E134"]
    - id: M15-T15_lookup_unverified__lookup_started__lookup_requested__resolver
      operation: lookup_unverified__lookup_started__lookup_requested__resolver
      event: ix://agent-ix/ix-relay/m15_lookup_requested
      actor: resolver
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_return_unavailable"]
      emitted_events: ["ix://agent-ix/ix-relay/E134"]
    - id: M15-T15_lookup_unverified__lookup_started__directory_published__resolver
      operation: lookup_unverified__lookup_started__directory_published__resolver
      event: ix://agent-ix/ix-relay/E131
      actor: resolver
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_return_unavailable"]
      emitted_events: ["ix://agent-ix/ix-relay/E134"]
    - id: M15-T15_lookup_unverified__awaiting_refresh__lookup_requested__resolver
      operation: lookup_unverified__awaiting_refresh__lookup_requested__resolver
      event: ix://agent-ix/ix-relay/m15_lookup_requested
      actor: resolver
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_return_unavailable"]
      emitted_events: ["ix://agent-ix/ix-relay/E134"]
    - id: M15-T15_lookup_unverified__awaiting_refresh__directory_published__resolver
      operation: lookup_unverified__awaiting_refresh__directory_published__resolver
      event: ix://agent-ix/ix-relay/E131
      actor: resolver
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_return_unavailable"]
      emitted_events: ["ix://agent-ix/ix-relay/E134"]
    - id: M15-T16_lookup_refresh_start__lookup_started__lookup_requested__resolver
      operation: lookup_refresh_start__lookup_started__lookup_requested__resolver
      event: ix://agent-ix/ix-relay/m15_lookup_requested
      actor: resolver
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_request_refresh","ix://agent-ix/ix-relay/m15_effect_start_refresh_deadline"]
      emitted_events: ["ix://agent-ix/ix-relay/E132"]
    - id: M15-T16_lookup_refresh_join__lookup_started__lookup_requested__resolver
      operation: lookup_refresh_join__lookup_started__lookup_requested__resolver
      event: ix://agent-ix/ix-relay/m15_lookup_requested
      actor: resolver
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_join_refresh"]
      emitted_events: []
    - id: M15-T17_lookup_failed__awaiting_refresh__directory_refresh_failed__resolver
      operation: lookup_failed__awaiting_refresh__directory_refresh_failed__resolver
      event: ix://agent-ix/ix-relay/E133
      actor: resolver
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_return_unavailable"]
      emitted_events: ["ix://agent-ix/ix-relay/E134"]
    - id: M15-T17_lookup_failed__awaiting_refresh__lookup_deadline_elapsed__resolver
      operation: lookup_failed__awaiting_refresh__lookup_deadline_elapsed__resolver
      event: ix://agent-ix/ix-relay/m15_lookup_deadline_elapsed
      actor: resolver
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_return_unavailable"]
      emitted_events: ["ix://agent-ix/ix-relay/E134"]
    - id: M15-T18_invalid_address__lookup_started__lookup_requested__resolver
      operation: invalid_address__lookup_started__lookup_requested__resolver
      event: ix://agent-ix/ix-relay/m15_lookup_requested
      actor: resolver
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_refuse_invalid_address"]
      emitted_events: []
  guards:
    - clause: lookup_unique_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m15_evidence
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
        - fact: ix://agent-ix/ix-relay/m15_policy
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
        - fact: ix://agent-ix/ix-relay/m15_lookup_requested
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
        - fact: ix://agent-ix/ix-relay/E131
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
      on_unknown: refuse
    - clause: lookup_absent_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m15_evidence
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
        - fact: ix://agent-ix/ix-relay/m15_policy
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
        - fact: ix://agent-ix/ix-relay/m15_lookup_requested
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
        - fact: ix://agent-ix/ix-relay/E131
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
      on_unknown: refuse
    - clause: lookup_ambiguous_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m15_evidence
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
        - fact: ix://agent-ix/ix-relay/m15_policy
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
        - fact: ix://agent-ix/ix-relay/m15_lookup_requested
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
        - fact: ix://agent-ix/ix-relay/E131
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
      on_unknown: refuse
    - clause: lookup_unverified_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m15_evidence
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
        - fact: ix://agent-ix/ix-relay/m15_policy
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
        - fact: ix://agent-ix/ix-relay/m15_lookup_requested
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
        - fact: ix://agent-ix/ix-relay/E131
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
      on_unknown: refuse
    - clause: lookup_refresh_start_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m15_evidence
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
        - fact: ix://agent-ix/ix-relay/m15_policy
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
        - fact: ix://agent-ix/ix-relay/m15_lookup_requested
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
      on_unknown: refuse
    - clause: lookup_refresh_join_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m15_evidence
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
        - fact: ix://agent-ix/ix-relay/m15_policy
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
        - fact: ix://agent-ix/ix-relay/m15_lookup_requested
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
      on_unknown: refuse
    - clause: lookup_failed_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m15_evidence
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
        - fact: ix://agent-ix/ix-relay/m15_policy
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
        - fact: ix://agent-ix/ix-relay/E133
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
        - fact: ix://agent-ix/ix-relay/m15_lookup_deadline_elapsed
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
      on_unknown: refuse
    - clause: invalid_address_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m15_evidence
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
        - fact: ix://agent-ix/ix-relay/m15_policy
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
        - fact: ix://agent-ix/ix-relay/m15_lookup_requested
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
      on_unknown: refuse
  clocks:
    - id: caller_lookup
      authority: ix://agent-ix/ix-relay/FR-1575
      starts_on: ix://agent-ix/ix-relay/m15_lookup_requested
      expires_as: ix://agent-ix/ix-relay/m15_lookup_deadline_elapsed
      duration_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      cancel_on: ["ix://agent-ix/ix-relay/E134"]
    - id: shared_refresh_from_lookup
      authority: ix://agent-ix/ix-relay/FR-1575
      starts_on: ix://agent-ix/ix-relay/m15_lookup_requested
      expires_as: ix://agent-ix/ix-relay/E133
      duration_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      cancel_on: ["ix://agent-ix/ix-relay/E131","ix://agent-ix/ix-relay/E133"]
---

# [machine_m15_lookup] M15 lookup operating model

[FR-1575](FR-1575.md) owns the evidence, actors, effects and clocks. The closed executable row source is [m15-operating.json](m15-operating.json). This projection does not add permissions. Every normalized variant below retains its source-row identity; input kind names are local typed inputs, and catalogue emissions retain their declared schemas.

## Properties

| Field | Type | Multiplicity | Constraints |
|---|---|---|---|
| subject | JsonObject | 1..1 | |
| revision | Integer | 1..1 | |
| event | JsonObject | 1..1 | |
| evidence | m15_evidence | 1..1 | |
| policy | m15_policy | 1..1 | |

## Property meanings

| Field | Meaning |
|---|---|
| subject | Exact issuer-qualified subject and generation |
| revision | Nonnegative expected revision |
| event | Authenticated origin and immutable original identity |
| evidence | Attributable typed source records, not self-reported guard flags |
| policy | Exact approved model, clock and provider bindings |

## Invariants

Selection evaluates all applicable guards with the FR-020 strong-Kleene truth algebra. Unknown or conflicting evidence grants no effect. All writes compare exact expected subject/address/custody revisions; original disposition, deadline and outbox survive restart. Predicate names below are the existing closed `fact` identifiers in the executable table, applied to the typed subject, input, attributable evidence and approved policy. Their meanings are the existing guard/effect contracts in FR-1575. These are predicate bindings, not caller-supplied Boolean fields. Quire carries the Filament clause text; structural validation does not evaluate or qualify its source records.

### lookup_unique_guard

Source `M15-T12`, normalized variant `lookup_unique`; exact source record requirements remain in [FR-1575](FR-1575.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
exact_address(self.subject, self.event, self.evidence, self.policy) and
publication_fresh(self.subject, self.event, self.evidence, self.policy) and
coverage_complete(self.subject, self.event, self.evidence, self.policy) and
one_match(self.subject, self.event, self.evidence, self.policy) and
recipient_live(self.subject, self.event, self.evidence, self.policy)
```

### lookup_absent_guard

Source `M15-T13`, normalized variant `lookup_absent`; exact source record requirements remain in [FR-1575](FR-1575.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
exact_address(self.subject, self.event, self.evidence, self.policy) and
publication_fresh(self.subject, self.event, self.evidence, self.policy) and
coverage_complete(self.subject, self.event, self.evidence, self.policy) and
zero_matches(self.subject, self.event, self.evidence, self.policy)
```

### lookup_ambiguous_guard

Source `M15-T14`, normalized variant `lookup_ambiguous`; exact source record requirements remain in [FR-1575](FR-1575.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
exact_address(self.subject, self.event, self.evidence, self.policy) and
publication_fresh(self.subject, self.event, self.evidence, self.policy) and
coverage_complete(self.subject, self.event, self.evidence, self.policy) and
several_matches(self.subject, self.event, self.evidence, self.policy)
```

### lookup_unverified_guard

Source `M15-T15`, normalized variant `lookup_unverified`; exact source record requirements remain in [FR-1575](FR-1575.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
exact_address(self.subject, self.event, self.evidence, self.policy) and
publication_fresh(self.subject, self.event, self.evidence, self.policy) and
coverage_complete(self.subject, self.event, self.evidence, self.policy) and
one_match(self.subject, self.event, self.evidence, self.policy) and
not recipient_live(self.subject, self.event, self.evidence, self.policy)
```

### lookup_refresh_start_guard

Source `M15-T16`, normalized variant `lookup_refresh_start`; exact source record requirements remain in [FR-1575](FR-1575.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
exact_address(self.subject, self.event, self.evidence, self.policy) and
not publication_fresh(self.subject, self.event, self.evidence, self.policy) and
refresh_policy(self.subject, self.event, self.evidence, self.policy) and
caller_deadline_current(self.subject, self.event, self.evidence, self.policy) and
refresh_allowed(self.subject, self.event, self.evidence, self.policy)
```

### lookup_refresh_join_guard

Source `M15-T16`, normalized variant `lookup_refresh_join`; exact source record requirements remain in [FR-1575](FR-1575.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
exact_address(self.subject, self.event, self.evidence, self.policy) and
not publication_fresh(self.subject, self.event, self.evidence, self.policy) and
refresh_policy(self.subject, self.event, self.evidence, self.policy) and
caller_deadline_current(self.subject, self.event, self.evidence, self.policy) and
refresh_current(self.subject, self.event, self.evidence, self.policy)
```

### lookup_failed_guard

Source `M15-T17`, normalized variant `lookup_failed`; exact source record requirements remain in [FR-1575](FR-1575.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
lookup_failure_current(self.subject, self.event, self.evidence, self.policy)
```

### invalid_address_guard

Source `M15-T18`, normalized variant `invalid_address`; exact source record requirements remain in [FR-1575](FR-1575.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
not exact_address(self.subject, self.event, self.evidence, self.policy)
```

## Operations

Each operation below is one existing runtime row expanded for its declared source state, input kind and actor. Expansion adds no source row, guard, effect or permission. The source/variant identity remains explicit; the row's target and guard are unchanged.

### lookup_unique__lookup_started__lookup_requested__resolver

Source `M15-T12`, variant `lookup_unique`. From `lookup_started`; input `lookup_requested`; actor `resolver`; target `unique`. Exact permitted effects: `return_binding`. Catalogue emissions: `directory_resolved`.

Pre: lookup_unique_guard

### lookup_unique__lookup_started__directory_published__resolver

Source `M15-T12`, variant `lookup_unique`. From `lookup_started`; input `directory_published`; actor `resolver`; target `unique`. Exact permitted effects: `return_binding`. Catalogue emissions: `directory_resolved`.

Pre: lookup_unique_guard

### lookup_unique__awaiting_refresh__lookup_requested__resolver

Source `M15-T12`, variant `lookup_unique`. From `awaiting_refresh`; input `lookup_requested`; actor `resolver`; target `unique`. Exact permitted effects: `return_binding`. Catalogue emissions: `directory_resolved`.

Pre: lookup_unique_guard

### lookup_unique__awaiting_refresh__directory_published__resolver

Source `M15-T12`, variant `lookup_unique`. From `awaiting_refresh`; input `directory_published`; actor `resolver`; target `unique`. Exact permitted effects: `return_binding`. Catalogue emissions: `directory_resolved`.

Pre: lookup_unique_guard

### lookup_absent__lookup_started__lookup_requested__resolver

Source `M15-T13`, variant `lookup_absent`. From `lookup_started`; input `lookup_requested`; actor `resolver`; target `lookup_absent`. Exact permitted effects: `return_absent`. Catalogue emissions: `directory_resolved`.

Pre: lookup_absent_guard

### lookup_absent__lookup_started__directory_published__resolver

Source `M15-T13`, variant `lookup_absent`. From `lookup_started`; input `directory_published`; actor `resolver`; target `lookup_absent`. Exact permitted effects: `return_absent`. Catalogue emissions: `directory_resolved`.

Pre: lookup_absent_guard

### lookup_absent__awaiting_refresh__lookup_requested__resolver

Source `M15-T13`, variant `lookup_absent`. From `awaiting_refresh`; input `lookup_requested`; actor `resolver`; target `lookup_absent`. Exact permitted effects: `return_absent`. Catalogue emissions: `directory_resolved`.

Pre: lookup_absent_guard

### lookup_absent__awaiting_refresh__directory_published__resolver

Source `M15-T13`, variant `lookup_absent`. From `awaiting_refresh`; input `directory_published`; actor `resolver`; target `lookup_absent`. Exact permitted effects: `return_absent`. Catalogue emissions: `directory_resolved`.

Pre: lookup_absent_guard

### lookup_ambiguous__lookup_started__lookup_requested__resolver

Source `M15-T14`, variant `lookup_ambiguous`. From `lookup_started`; input `lookup_requested`; actor `resolver`; target `ambiguous`. Exact permitted effects: `return_ambiguous`. Catalogue emissions: `directory_resolved`.

Pre: lookup_ambiguous_guard

### lookup_ambiguous__lookup_started__directory_published__resolver

Source `M15-T14`, variant `lookup_ambiguous`. From `lookup_started`; input `directory_published`; actor `resolver`; target `ambiguous`. Exact permitted effects: `return_ambiguous`. Catalogue emissions: `directory_resolved`.

Pre: lookup_ambiguous_guard

### lookup_ambiguous__awaiting_refresh__lookup_requested__resolver

Source `M15-T14`, variant `lookup_ambiguous`. From `awaiting_refresh`; input `lookup_requested`; actor `resolver`; target `ambiguous`. Exact permitted effects: `return_ambiguous`. Catalogue emissions: `directory_resolved`.

Pre: lookup_ambiguous_guard

### lookup_ambiguous__awaiting_refresh__directory_published__resolver

Source `M15-T14`, variant `lookup_ambiguous`. From `awaiting_refresh`; input `directory_published`; actor `resolver`; target `ambiguous`. Exact permitted effects: `return_ambiguous`. Catalogue emissions: `directory_resolved`.

Pre: lookup_ambiguous_guard

### lookup_unverified__lookup_started__lookup_requested__resolver

Source `M15-T15`, variant `lookup_unverified`. From `lookup_started`; input `lookup_requested`; actor `resolver`; target `unavailable`. Exact permitted effects: `return_unavailable`. Catalogue emissions: `directory_resolved`.

Pre: lookup_unverified_guard

### lookup_unverified__lookup_started__directory_published__resolver

Source `M15-T15`, variant `lookup_unverified`. From `lookup_started`; input `directory_published`; actor `resolver`; target `unavailable`. Exact permitted effects: `return_unavailable`. Catalogue emissions: `directory_resolved`.

Pre: lookup_unverified_guard

### lookup_unverified__awaiting_refresh__lookup_requested__resolver

Source `M15-T15`, variant `lookup_unverified`. From `awaiting_refresh`; input `lookup_requested`; actor `resolver`; target `unavailable`. Exact permitted effects: `return_unavailable`. Catalogue emissions: `directory_resolved`.

Pre: lookup_unverified_guard

### lookup_unverified__awaiting_refresh__directory_published__resolver

Source `M15-T15`, variant `lookup_unverified`. From `awaiting_refresh`; input `directory_published`; actor `resolver`; target `unavailable`. Exact permitted effects: `return_unavailable`. Catalogue emissions: `directory_resolved`.

Pre: lookup_unverified_guard

### lookup_refresh_start__lookup_started__lookup_requested__resolver

Source `M15-T16`, variant `lookup_refresh_start`. From `lookup_started`; input `lookup_requested`; actor `resolver`; target `awaiting_refresh`. Exact permitted effects: `request_refresh`, `start_refresh_deadline`. Catalogue emissions: `directory_refresh_requested`.

Pre: lookup_refresh_start_guard

### lookup_refresh_join__lookup_started__lookup_requested__resolver

Source `M15-T16`, variant `lookup_refresh_join`. From `lookup_started`; input `lookup_requested`; actor `resolver`; target `awaiting_refresh`. Exact permitted effects: `join_refresh`. Catalogue emissions: none.

Pre: lookup_refresh_join_guard

### lookup_failed__awaiting_refresh__directory_refresh_failed__resolver

Source `M15-T17`, variant `lookup_failed`. From `awaiting_refresh`; input `directory_refresh_failed`; actor `resolver`; target `unavailable`. Exact permitted effects: `return_unavailable`. Catalogue emissions: `directory_resolved`.

Pre: lookup_failed_guard

### lookup_failed__awaiting_refresh__lookup_deadline_elapsed__resolver

Source `M15-T17`, variant `lookup_failed`. From `awaiting_refresh`; input `lookup_deadline_elapsed`; actor `resolver`; target `unavailable`. Exact permitted effects: `return_unavailable`. Catalogue emissions: `directory_resolved`.

Pre: lookup_failed_guard

### invalid_address__lookup_started__lookup_requested__resolver

Source `M15-T18`, variant `invalid_address`. From `lookup_started`; input `lookup_requested`; actor `resolver`; target `lookup_started`. Exact permitted effects: `refuse_invalid_address`. Catalogue emissions: none.

Pre: invalid_address_guard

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
| lookup_started | unique | lookup_unique__lookup_started__lookup_requested__resolver | lookup_unique_guard | E134 |
| lookup_started | unique | lookup_unique__lookup_started__directory_published__resolver | lookup_unique_guard | E134 |
| awaiting_refresh | unique | lookup_unique__awaiting_refresh__lookup_requested__resolver | lookup_unique_guard | E134 |
| awaiting_refresh | unique | lookup_unique__awaiting_refresh__directory_published__resolver | lookup_unique_guard | E134 |
| lookup_started | lookup_absent | lookup_absent__lookup_started__lookup_requested__resolver | lookup_absent_guard | E134 |
| lookup_started | lookup_absent | lookup_absent__lookup_started__directory_published__resolver | lookup_absent_guard | E134 |
| awaiting_refresh | lookup_absent | lookup_absent__awaiting_refresh__lookup_requested__resolver | lookup_absent_guard | E134 |
| awaiting_refresh | lookup_absent | lookup_absent__awaiting_refresh__directory_published__resolver | lookup_absent_guard | E134 |
| lookup_started | ambiguous | lookup_ambiguous__lookup_started__lookup_requested__resolver | lookup_ambiguous_guard | E134 |
| lookup_started | ambiguous | lookup_ambiguous__lookup_started__directory_published__resolver | lookup_ambiguous_guard | E134 |
| awaiting_refresh | ambiguous | lookup_ambiguous__awaiting_refresh__lookup_requested__resolver | lookup_ambiguous_guard | E134 |
| awaiting_refresh | ambiguous | lookup_ambiguous__awaiting_refresh__directory_published__resolver | lookup_ambiguous_guard | E134 |
| lookup_started | unavailable | lookup_unverified__lookup_started__lookup_requested__resolver | lookup_unverified_guard | E134 |
| lookup_started | unavailable | lookup_unverified__lookup_started__directory_published__resolver | lookup_unverified_guard | E134 |
| awaiting_refresh | unavailable | lookup_unverified__awaiting_refresh__lookup_requested__resolver | lookup_unverified_guard | E134 |
| awaiting_refresh | unavailable | lookup_unverified__awaiting_refresh__directory_published__resolver | lookup_unverified_guard | E134 |
| lookup_started | awaiting_refresh | lookup_refresh_start__lookup_started__lookup_requested__resolver | lookup_refresh_start_guard | E132 |
| lookup_started | awaiting_refresh | lookup_refresh_join__lookup_started__lookup_requested__resolver | lookup_refresh_join_guard |  |
| awaiting_refresh | unavailable | lookup_failed__awaiting_refresh__directory_refresh_failed__resolver | lookup_failed_guard | E134 |
| awaiting_refresh | unavailable | lookup_failed__awaiting_refresh__lookup_deadline_elapsed__resolver | lookup_failed_guard | E134 |
| lookup_started | lookup_started | invalid_address__lookup_started__lookup_requested__resolver | invalid_address_guard |  |

## Clock binding scope

Clock entries name the existing source and consuming input; they create neither an event nor a policy approval. Cancellation is conditional on the selected exact generation/purpose effect, not receipt of a kind alone. Retries, joins, old generations, failed commits and restart retain the original clock identity and start. The individual caller deadline remains its admitted original; no join or late publication resets it. A lookup-started shared refresh is the same host/publication P14 authority declared by the publication projection, not a second refresh timer. T16 join preserves the original shared identity/deadline and caller ordering. T17 consumes only the exact lookup failure/deadline; terminal E134 outcomes remain immutable.

## Source completeness

This projection binds all 8 existing normalized variants in its M15 lookup radius to 21 exact state/input/actor table entries. The source table, accepted owning requirement and actual typed evidence determine authority; this document and its structural validation supply no runtime, provider, policy-approval or coverage evidence.
