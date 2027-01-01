---
id: machine_m15_publication
title: "M15 publication operating model"
type: state_machine
object: state_machine
relationships:
  - type: references
    target: ix://agent-ix/ix-relay/subject_m15_publication
  - type: consumes
    target: ix://agent-ix/ix-relay/E131
  - type: consumes
    target: ix://agent-ix/ix-relay/E363
  - type: consumes
    target: ix://agent-ix/ix-relay/E132
  - type: consumes
    target: ix://agent-ix/ix-relay/E133
  - type: consumes
    target: ix://agent-ix/ix-relay/E113
  - type: consumes
    target: ix://agent-ix/ix-relay/E115
  - type: consumes
    target: ix://agent-ix/ix-relay/E116
  - type: consumes
    target: ix://agent-ix/ix-relay/E117
  - type: consumes
    target: ix://agent-ix/ix-relay/E119
  - type: consumes
    target: ix://agent-ix/ix-relay/E120
  - type: raises
    target: ix://agent-ix/ix-relay/E132
  - type: raises
    target: ix://agent-ix/ix-relay/E133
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
  transitions:
    - id: M15-T01_publish_initial__unknown__directory_published__watcher
      operation: publish_initial__unknown__directory_published__watcher
      event: ix://agent-ix/ix-relay/E131
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_write_publication","ix://agent-ix/ix-relay/m15_effect_start_publication_lease"]
      emitted_events: []
    - id: M15-T02_publish_replace__fresh__directory_published__watcher
      operation: publish_replace__fresh__directory_published__watcher
      event: ix://agent-ix/ix-relay/E131
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_write_publication","ix://agent-ix/ix-relay/m15_effect_start_publication_lease"]
      emitted_events: []
    - id: M15-T03_publish_stale__fresh__directory_published__watcher
      operation: publish_stale__fresh__directory_published__watcher
      event: ix://agent-ix/ix-relay/E131
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M15-T03_publish_stale__expired__directory_published__watcher
      operation: publish_stale__expired__directory_published__watcher
      event: ix://agent-ix/ix-relay/E131
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M15-T03_publish_stale__refresh_requested__directory_published__watcher
      operation: publish_stale__refresh_requested__directory_published__watcher
      event: ix://agent-ix/ix-relay/E131
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M15-T04_publication_expired__fresh__publication_deadline_elapsed__clock
      operation: publication_expired__fresh__publication_deadline_elapsed__clock
      event: ix://agent-ix/ix-relay/E363
      actor: clock
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_invalidate_publication"]
      emitted_events: []
    - id: M15-T05_refresh_start__expired__directory_refresh_requested__resolver
      operation: refresh_start__expired__directory_refresh_requested__resolver
      event: ix://agent-ix/ix-relay/E132
      actor: resolver
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_request_refresh","ix://agent-ix/ix-relay/m15_effect_start_refresh_deadline"]
      emitted_events: ["ix://agent-ix/ix-relay/E132"]
    - id: M15-T05_refresh_start__unknown__directory_refresh_requested__resolver
      operation: refresh_start__unknown__directory_refresh_requested__resolver
      event: ix://agent-ix/ix-relay/E132
      actor: resolver
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_request_refresh","ix://agent-ix/ix-relay/m15_effect_start_refresh_deadline"]
      emitted_events: ["ix://agent-ix/ix-relay/E132"]
    - id: M15-T06_refresh_published__refresh_requested__directory_published__watcher
      operation: refresh_published__refresh_requested__directory_published__watcher
      event: ix://agent-ix/ix-relay/E131
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_write_publication","ix://agent-ix/ix-relay/m15_effect_start_publication_lease","ix://agent-ix/ix-relay/m15_effect_complete_refresh"]
      emitted_events: []
    - id: M15-T07_refresh_failed_previous__refresh_requested__directory_refresh_failed__watcher
      operation: refresh_failed_previous__refresh_requested__directory_refresh_failed__watcher
      event: ix://agent-ix/ix-relay/E133
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_finish_refresh"]
      emitted_events: ["ix://agent-ix/ix-relay/E133"]
    - id: M15-T07_refresh_failed_previous__refresh_requested__directory_refresh_failed__resolver
      operation: refresh_failed_previous__refresh_requested__directory_refresh_failed__resolver
      event: ix://agent-ix/ix-relay/E133
      actor: resolver
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_finish_refresh"]
      emitted_events: ["ix://agent-ix/ix-relay/E133"]
    - id: M15-T07_refresh_failed_initial__refresh_requested__directory_refresh_failed__watcher
      operation: refresh_failed_initial__refresh_requested__directory_refresh_failed__watcher
      event: ix://agent-ix/ix-relay/E133
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_finish_refresh"]
      emitted_events: ["ix://agent-ix/ix-relay/E133"]
    - id: M15-T07_refresh_failed_initial__refresh_requested__directory_refresh_failed__resolver
      operation: refresh_failed_initial__refresh_requested__directory_refresh_failed__resolver
      event: ix://agent-ix/ix-relay/E133
      actor: resolver
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_finish_refresh"]
      emitted_events: ["ix://agent-ix/ix-relay/E133"]
    - id: M15-T08_refresh_join__refresh_requested__directory_refresh_requested__resolver
      operation: refresh_join__refresh_requested__directory_refresh_requested__resolver
      event: ix://agent-ix/ix-relay/E132
      actor: resolver
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_join_refresh"]
      emitted_events: []
    - id: M15-T09_refresh_failure_diagnostic__fresh__directory_refresh_failed__watcher
      operation: refresh_failure_diagnostic__fresh__directory_refresh_failed__watcher
      event: ix://agent-ix/ix-relay/E133
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M15-T09_refresh_failure_diagnostic__fresh__directory_refresh_failed__resolver
      operation: refresh_failure_diagnostic__fresh__directory_refresh_failed__resolver
      event: ix://agent-ix/ix-relay/E133
      actor: resolver
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M15-T10_publish_after_expiry__expired__directory_published__watcher
      operation: publish_after_expiry__expired__directory_published__watcher
      event: ix://agent-ix/ix-relay/E131
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_write_publication","ix://agent-ix/ix-relay/m15_effect_start_publication_lease"]
      emitted_events: []
    - id: M15-T11_registration_change__unknown__registration_verified__watcher
      operation: registration_change__unknown__registration_verified__watcher
      event: ix://agent-ix/ix-relay/E113
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_mark_publication_dirty"]
      emitted_events: []
    - id: M15-T11_registration_change__unknown__registration_expired__watcher
      operation: registration_change__unknown__registration_expired__watcher
      event: ix://agent-ix/ix-relay/E115
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_mark_publication_dirty"]
      emitted_events: []
    - id: M15-T11_registration_change__unknown__registration_replaced__watcher
      operation: registration_change__unknown__registration_replaced__watcher
      event: ix://agent-ix/ix-relay/E116
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_mark_publication_dirty"]
      emitted_events: []
    - id: M15-T11_registration_change__unknown__registration_relinked__watcher
      operation: registration_change__unknown__registration_relinked__watcher
      event: ix://agent-ix/ix-relay/E117
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_mark_publication_dirty"]
      emitted_events: []
    - id: M15-T11_registration_change__unknown__registration_retired__watcher
      operation: registration_change__unknown__registration_retired__watcher
      event: ix://agent-ix/ix-relay/E119
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_mark_publication_dirty"]
      emitted_events: []
    - id: M15-T11_registration_change__unknown__registration_pruned__watcher
      operation: registration_change__unknown__registration_pruned__watcher
      event: ix://agent-ix/ix-relay/E120
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_mark_publication_dirty"]
      emitted_events: []
    - id: M15-T11_registration_change__fresh__registration_verified__watcher
      operation: registration_change__fresh__registration_verified__watcher
      event: ix://agent-ix/ix-relay/E113
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_mark_publication_dirty"]
      emitted_events: []
    - id: M15-T11_registration_change__fresh__registration_expired__watcher
      operation: registration_change__fresh__registration_expired__watcher
      event: ix://agent-ix/ix-relay/E115
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_mark_publication_dirty"]
      emitted_events: []
    - id: M15-T11_registration_change__fresh__registration_replaced__watcher
      operation: registration_change__fresh__registration_replaced__watcher
      event: ix://agent-ix/ix-relay/E116
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_mark_publication_dirty"]
      emitted_events: []
    - id: M15-T11_registration_change__fresh__registration_relinked__watcher
      operation: registration_change__fresh__registration_relinked__watcher
      event: ix://agent-ix/ix-relay/E117
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_mark_publication_dirty"]
      emitted_events: []
    - id: M15-T11_registration_change__fresh__registration_retired__watcher
      operation: registration_change__fresh__registration_retired__watcher
      event: ix://agent-ix/ix-relay/E119
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_mark_publication_dirty"]
      emitted_events: []
    - id: M15-T11_registration_change__fresh__registration_pruned__watcher
      operation: registration_change__fresh__registration_pruned__watcher
      event: ix://agent-ix/ix-relay/E120
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_mark_publication_dirty"]
      emitted_events: []
    - id: M15-T11_registration_change__expired__registration_verified__watcher
      operation: registration_change__expired__registration_verified__watcher
      event: ix://agent-ix/ix-relay/E113
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_mark_publication_dirty"]
      emitted_events: []
    - id: M15-T11_registration_change__expired__registration_expired__watcher
      operation: registration_change__expired__registration_expired__watcher
      event: ix://agent-ix/ix-relay/E115
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_mark_publication_dirty"]
      emitted_events: []
    - id: M15-T11_registration_change__expired__registration_replaced__watcher
      operation: registration_change__expired__registration_replaced__watcher
      event: ix://agent-ix/ix-relay/E116
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_mark_publication_dirty"]
      emitted_events: []
    - id: M15-T11_registration_change__expired__registration_relinked__watcher
      operation: registration_change__expired__registration_relinked__watcher
      event: ix://agent-ix/ix-relay/E117
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_mark_publication_dirty"]
      emitted_events: []
    - id: M15-T11_registration_change__expired__registration_retired__watcher
      operation: registration_change__expired__registration_retired__watcher
      event: ix://agent-ix/ix-relay/E119
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_mark_publication_dirty"]
      emitted_events: []
    - id: M15-T11_registration_change__expired__registration_pruned__watcher
      operation: registration_change__expired__registration_pruned__watcher
      event: ix://agent-ix/ix-relay/E120
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_mark_publication_dirty"]
      emitted_events: []
    - id: M15-T11_registration_change__refresh_requested__registration_verified__watcher
      operation: registration_change__refresh_requested__registration_verified__watcher
      event: ix://agent-ix/ix-relay/E113
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_mark_publication_dirty"]
      emitted_events: []
    - id: M15-T11_registration_change__refresh_requested__registration_expired__watcher
      operation: registration_change__refresh_requested__registration_expired__watcher
      event: ix://agent-ix/ix-relay/E115
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_mark_publication_dirty"]
      emitted_events: []
    - id: M15-T11_registration_change__refresh_requested__registration_replaced__watcher
      operation: registration_change__refresh_requested__registration_replaced__watcher
      event: ix://agent-ix/ix-relay/E116
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_mark_publication_dirty"]
      emitted_events: []
    - id: M15-T11_registration_change__refresh_requested__registration_relinked__watcher
      operation: registration_change__refresh_requested__registration_relinked__watcher
      event: ix://agent-ix/ix-relay/E117
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_mark_publication_dirty"]
      emitted_events: []
    - id: M15-T11_registration_change__refresh_requested__registration_retired__watcher
      operation: registration_change__refresh_requested__registration_retired__watcher
      event: ix://agent-ix/ix-relay/E119
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_mark_publication_dirty"]
      emitted_events: []
    - id: M15-T11_registration_change__refresh_requested__registration_pruned__watcher
      operation: registration_change__refresh_requested__registration_pruned__watcher
      event: ix://agent-ix/ix-relay/E120
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m15_effect_mark_publication_dirty"]
      emitted_events: []
  guards:
    - clause: publish_initial_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m15_evidence
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
        - fact: ix://agent-ix/ix-relay/m15_policy
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
        - fact: ix://agent-ix/ix-relay/E131
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
      on_unknown: refuse
    - clause: publish_replace_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m15_evidence
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
        - fact: ix://agent-ix/ix-relay/m15_policy
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
        - fact: ix://agent-ix/ix-relay/E131
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
      on_unknown: refuse
    - clause: publish_stale_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m15_evidence
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
        - fact: ix://agent-ix/ix-relay/m15_policy
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
        - fact: ix://agent-ix/ix-relay/E131
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
      on_unknown: refuse
    - clause: publication_expired_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m15_evidence
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
        - fact: ix://agent-ix/ix-relay/m15_policy
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
        - fact: ix://agent-ix/ix-relay/E363
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
      on_unknown: refuse
    - clause: refresh_start_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m15_evidence
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
        - fact: ix://agent-ix/ix-relay/m15_policy
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
        - fact: ix://agent-ix/ix-relay/E132
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
      on_unknown: refuse
    - clause: refresh_published_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m15_evidence
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
        - fact: ix://agent-ix/ix-relay/m15_policy
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
        - fact: ix://agent-ix/ix-relay/E131
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
      on_unknown: refuse
    - clause: refresh_failed_previous_guard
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
      on_unknown: refuse
    - clause: refresh_failed_initial_guard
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
      on_unknown: refuse
    - clause: refresh_join_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m15_evidence
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
        - fact: ix://agent-ix/ix-relay/m15_policy
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
        - fact: ix://agent-ix/ix-relay/E132
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
      on_unknown: refuse
    - clause: refresh_failure_diagnostic_guard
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
      on_unknown: refuse
    - clause: publish_after_expiry_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m15_evidence
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
        - fact: ix://agent-ix/ix-relay/m15_policy
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
        - fact: ix://agent-ix/ix-relay/E131
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
      on_unknown: refuse
    - clause: registration_change_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m15_evidence
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
        - fact: ix://agent-ix/ix-relay/m15_policy
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
        - fact: ix://agent-ix/ix-relay/E113
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
        - fact: ix://agent-ix/ix-relay/E115
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
        - fact: ix://agent-ix/ix-relay/E116
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
        - fact: ix://agent-ix/ix-relay/E117
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
        - fact: ix://agent-ix/ix-relay/E119
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
        - fact: ix://agent-ix/ix-relay/E120
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-1
      on_unknown: refuse
  clocks:
    - id: publication
      authority: ix://agent-ix/ix-relay/FR-1575
      starts_on: ix://agent-ix/ix-relay/E131
      expires_as: ix://agent-ix/ix-relay/E363
      duration_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      cancel_on: ["ix://agent-ix/ix-relay/E131"]
    - id: shared_refresh_from_request
      authority: ix://agent-ix/ix-relay/FR-1575
      starts_on: ix://agent-ix/ix-relay/E132
      expires_as: ix://agent-ix/ix-relay/E133
      duration_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      cancel_on: ["ix://agent-ix/ix-relay/E131","ix://agent-ix/ix-relay/E133"]
---

# [machine_m15_publication] M15 publication operating model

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

### publish_initial_guard

Source `M15-T01`, normalized variant `publish_initial`; exact source record requirements remain in [FR-1575](FR-1575.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
genuine_topology(self.subject, self.event, self.evidence, self.policy) and
newer_publication(self.subject, self.event, self.evidence, self.policy)
```

### publish_replace_guard

Source `M15-T02`, normalized variant `publish_replace`; exact source record requirements remain in [FR-1575](FR-1575.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
genuine_topology(self.subject, self.event, self.evidence, self.policy) and
newer_publication(self.subject, self.event, self.evidence, self.policy)
```

### publish_stale_guard

Source `M15-T03`, normalized variant `publish_stale`; exact source record requirements remain in [FR-1575](FR-1575.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
known_old_publication(self.subject, self.event, self.evidence, self.policy)
```

### publication_expired_guard

Source `M15-T04`, normalized variant `publication_expired`; exact source record requirements remain in [FR-1575](FR-1575.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
publication_deadline_current(self.subject, self.event, self.evidence, self.policy) and
deadline_elapsed(self.subject, self.event, self.evidence, self.policy)
```

### refresh_start_guard

Source `M15-T05`, normalized variant `refresh_start`; exact source record requirements remain in [FR-1575](FR-1575.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
refresh_allowed(self.subject, self.event, self.evidence, self.policy) and
refresh_policy(self.subject, self.event, self.evidence, self.policy)
```

### refresh_published_guard

Source `M15-T06`, normalized variant `refresh_published`; exact source record requirements remain in [FR-1575](FR-1575.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
genuine_topology(self.subject, self.event, self.evidence, self.policy) and
newer_publication(self.subject, self.event, self.evidence, self.policy)
```

### refresh_failed_previous_guard

Source `M15-T07`, normalized variant `refresh_failed_previous`; exact source record requirements remain in [FR-1575](FR-1575.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
refresh_current(self.subject, self.event, self.evidence, self.policy) and
had_publication(self.subject, self.event, self.evidence, self.policy)
```

### refresh_failed_initial_guard

Source `M15-T07`, normalized variant `refresh_failed_initial`; exact source record requirements remain in [FR-1575](FR-1575.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
refresh_current(self.subject, self.event, self.evidence, self.policy) and
not had_publication(self.subject, self.event, self.evidence, self.policy)
```

### refresh_join_guard

Source `M15-T08`, normalized variant `refresh_join`; exact source record requirements remain in [FR-1575](FR-1575.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
refresh_current(self.subject, self.event, self.evidence, self.policy)
```

### refresh_failure_diagnostic_guard

Source `M15-T09`, normalized variant `refresh_failure_diagnostic`; exact source record requirements remain in [FR-1575](FR-1575.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
refresh_current(self.subject, self.event, self.evidence, self.policy)
```

### publish_after_expiry_guard

Source `M15-T10`, normalized variant `publish_after_expiry`; exact source record requirements remain in [FR-1575](FR-1575.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
genuine_topology(self.subject, self.event, self.evidence, self.policy) and
newer_publication(self.subject, self.event, self.evidence, self.policy)
```

### registration_change_guard

Source `M15-T11`, normalized variant `registration_change`; exact source record requirements remain in [FR-1575](FR-1575.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
registration_change_current(self.subject, self.event, self.evidence, self.policy)
```

## Operations

Each operation below is one existing runtime row expanded for its declared source state, input kind and actor. Expansion adds no source row, guard, effect or permission. The source/variant identity remains explicit; the row's target and guard are unchanged.

### publish_initial__unknown__directory_published__watcher

Source `M15-T01`, variant `publish_initial`. From `unknown`; input `directory_published`; actor `watcher`; target `fresh`. Exact permitted effects: `write_publication`, `start_publication_lease`. Catalogue emissions: none.

Pre: publish_initial_guard

### publish_replace__fresh__directory_published__watcher

Source `M15-T02`, variant `publish_replace`. From `fresh`; input `directory_published`; actor `watcher`; target `fresh`. Exact permitted effects: `write_publication`, `start_publication_lease`. Catalogue emissions: none.

Pre: publish_replace_guard

### publish_stale__fresh__directory_published__watcher

Source `M15-T03`, variant `publish_stale`. From `fresh`; input `directory_published`; actor `watcher`; target `fresh`. Exact permitted effects: none. Catalogue emissions: none.

Pre: publish_stale_guard

### publish_stale__expired__directory_published__watcher

Source `M15-T03`, variant `publish_stale`. From `expired`; input `directory_published`; actor `watcher`; target `expired`. Exact permitted effects: none. Catalogue emissions: none.

Pre: publish_stale_guard

### publish_stale__refresh_requested__directory_published__watcher

Source `M15-T03`, variant `publish_stale`. From `refresh_requested`; input `directory_published`; actor `watcher`; target `refresh_requested`. Exact permitted effects: none. Catalogue emissions: none.

Pre: publish_stale_guard

### publication_expired__fresh__publication_deadline_elapsed__clock

Source `M15-T04`, variant `publication_expired`. From `fresh`; input `publication_deadline_elapsed`; actor `clock`; target `expired`. Exact permitted effects: `invalidate_publication`. Catalogue emissions: none.

Pre: publication_expired_guard

### refresh_start__expired__directory_refresh_requested__resolver

Source `M15-T05`, variant `refresh_start`. From `expired`; input `directory_refresh_requested`; actor `resolver`; target `refresh_requested`. Exact permitted effects: `request_refresh`, `start_refresh_deadline`. Catalogue emissions: `directory_refresh_requested`.

Pre: refresh_start_guard

### refresh_start__unknown__directory_refresh_requested__resolver

Source `M15-T05`, variant `refresh_start`. From `unknown`; input `directory_refresh_requested`; actor `resolver`; target `refresh_requested`. Exact permitted effects: `request_refresh`, `start_refresh_deadline`. Catalogue emissions: `directory_refresh_requested`.

Pre: refresh_start_guard

### refresh_published__refresh_requested__directory_published__watcher

Source `M15-T06`, variant `refresh_published`. From `refresh_requested`; input `directory_published`; actor `watcher`; target `fresh`. Exact permitted effects: `write_publication`, `start_publication_lease`, `complete_refresh`. Catalogue emissions: none.

Pre: refresh_published_guard

### refresh_failed_previous__refresh_requested__directory_refresh_failed__watcher

Source `M15-T07`, variant `refresh_failed_previous`. From `refresh_requested`; input `directory_refresh_failed`; actor `watcher`; target `expired`. Exact permitted effects: `finish_refresh`. Catalogue emissions: `directory_refresh_failed`.

Pre: refresh_failed_previous_guard

### refresh_failed_previous__refresh_requested__directory_refresh_failed__resolver

Source `M15-T07`, variant `refresh_failed_previous`. From `refresh_requested`; input `directory_refresh_failed`; actor `resolver`; target `expired`. Exact permitted effects: `finish_refresh`. Catalogue emissions: `directory_refresh_failed`.

Pre: refresh_failed_previous_guard

### refresh_failed_initial__refresh_requested__directory_refresh_failed__watcher

Source `M15-T07`, variant `refresh_failed_initial`. From `refresh_requested`; input `directory_refresh_failed`; actor `watcher`; target `unknown`. Exact permitted effects: `finish_refresh`. Catalogue emissions: `directory_refresh_failed`.

Pre: refresh_failed_initial_guard

### refresh_failed_initial__refresh_requested__directory_refresh_failed__resolver

Source `M15-T07`, variant `refresh_failed_initial`. From `refresh_requested`; input `directory_refresh_failed`; actor `resolver`; target `unknown`. Exact permitted effects: `finish_refresh`. Catalogue emissions: `directory_refresh_failed`.

Pre: refresh_failed_initial_guard

### refresh_join__refresh_requested__directory_refresh_requested__resolver

Source `M15-T08`, variant `refresh_join`. From `refresh_requested`; input `directory_refresh_requested`; actor `resolver`; target `refresh_requested`. Exact permitted effects: `join_refresh`. Catalogue emissions: none.

Pre: refresh_join_guard

### refresh_failure_diagnostic__fresh__directory_refresh_failed__watcher

Source `M15-T09`, variant `refresh_failure_diagnostic`. From `fresh`; input `directory_refresh_failed`; actor `watcher`; target `fresh`. Exact permitted effects: none. Catalogue emissions: none.

Pre: refresh_failure_diagnostic_guard

### refresh_failure_diagnostic__fresh__directory_refresh_failed__resolver

Source `M15-T09`, variant `refresh_failure_diagnostic`. From `fresh`; input `directory_refresh_failed`; actor `resolver`; target `fresh`. Exact permitted effects: none. Catalogue emissions: none.

Pre: refresh_failure_diagnostic_guard

### publish_after_expiry__expired__directory_published__watcher

Source `M15-T10`, variant `publish_after_expiry`. From `expired`; input `directory_published`; actor `watcher`; target `fresh`. Exact permitted effects: `write_publication`, `start_publication_lease`. Catalogue emissions: none.

Pre: publish_after_expiry_guard

### registration_change__unknown__registration_verified__watcher

Source `M15-T11`, variant `registration_change`. From `unknown`; input `registration_verified`; actor `watcher`; target `unknown`. Exact permitted effects: `mark_publication_dirty`. Catalogue emissions: none.

Pre: registration_change_guard

### registration_change__unknown__registration_expired__watcher

Source `M15-T11`, variant `registration_change`. From `unknown`; input `registration_expired`; actor `watcher`; target `unknown`. Exact permitted effects: `mark_publication_dirty`. Catalogue emissions: none.

Pre: registration_change_guard

### registration_change__unknown__registration_replaced__watcher

Source `M15-T11`, variant `registration_change`. From `unknown`; input `registration_replaced`; actor `watcher`; target `unknown`. Exact permitted effects: `mark_publication_dirty`. Catalogue emissions: none.

Pre: registration_change_guard

### registration_change__unknown__registration_relinked__watcher

Source `M15-T11`, variant `registration_change`. From `unknown`; input `registration_relinked`; actor `watcher`; target `unknown`. Exact permitted effects: `mark_publication_dirty`. Catalogue emissions: none.

Pre: registration_change_guard

### registration_change__unknown__registration_retired__watcher

Source `M15-T11`, variant `registration_change`. From `unknown`; input `registration_retired`; actor `watcher`; target `unknown`. Exact permitted effects: `mark_publication_dirty`. Catalogue emissions: none.

Pre: registration_change_guard

### registration_change__unknown__registration_pruned__watcher

Source `M15-T11`, variant `registration_change`. From `unknown`; input `registration_pruned`; actor `watcher`; target `unknown`. Exact permitted effects: `mark_publication_dirty`. Catalogue emissions: none.

Pre: registration_change_guard

### registration_change__fresh__registration_verified__watcher

Source `M15-T11`, variant `registration_change`. From `fresh`; input `registration_verified`; actor `watcher`; target `fresh`. Exact permitted effects: `mark_publication_dirty`. Catalogue emissions: none.

Pre: registration_change_guard

### registration_change__fresh__registration_expired__watcher

Source `M15-T11`, variant `registration_change`. From `fresh`; input `registration_expired`; actor `watcher`; target `fresh`. Exact permitted effects: `mark_publication_dirty`. Catalogue emissions: none.

Pre: registration_change_guard

### registration_change__fresh__registration_replaced__watcher

Source `M15-T11`, variant `registration_change`. From `fresh`; input `registration_replaced`; actor `watcher`; target `fresh`. Exact permitted effects: `mark_publication_dirty`. Catalogue emissions: none.

Pre: registration_change_guard

### registration_change__fresh__registration_relinked__watcher

Source `M15-T11`, variant `registration_change`. From `fresh`; input `registration_relinked`; actor `watcher`; target `fresh`. Exact permitted effects: `mark_publication_dirty`. Catalogue emissions: none.

Pre: registration_change_guard

### registration_change__fresh__registration_retired__watcher

Source `M15-T11`, variant `registration_change`. From `fresh`; input `registration_retired`; actor `watcher`; target `fresh`. Exact permitted effects: `mark_publication_dirty`. Catalogue emissions: none.

Pre: registration_change_guard

### registration_change__fresh__registration_pruned__watcher

Source `M15-T11`, variant `registration_change`. From `fresh`; input `registration_pruned`; actor `watcher`; target `fresh`. Exact permitted effects: `mark_publication_dirty`. Catalogue emissions: none.

Pre: registration_change_guard

### registration_change__expired__registration_verified__watcher

Source `M15-T11`, variant `registration_change`. From `expired`; input `registration_verified`; actor `watcher`; target `expired`. Exact permitted effects: `mark_publication_dirty`. Catalogue emissions: none.

Pre: registration_change_guard

### registration_change__expired__registration_expired__watcher

Source `M15-T11`, variant `registration_change`. From `expired`; input `registration_expired`; actor `watcher`; target `expired`. Exact permitted effects: `mark_publication_dirty`. Catalogue emissions: none.

Pre: registration_change_guard

### registration_change__expired__registration_replaced__watcher

Source `M15-T11`, variant `registration_change`. From `expired`; input `registration_replaced`; actor `watcher`; target `expired`. Exact permitted effects: `mark_publication_dirty`. Catalogue emissions: none.

Pre: registration_change_guard

### registration_change__expired__registration_relinked__watcher

Source `M15-T11`, variant `registration_change`. From `expired`; input `registration_relinked`; actor `watcher`; target `expired`. Exact permitted effects: `mark_publication_dirty`. Catalogue emissions: none.

Pre: registration_change_guard

### registration_change__expired__registration_retired__watcher

Source `M15-T11`, variant `registration_change`. From `expired`; input `registration_retired`; actor `watcher`; target `expired`. Exact permitted effects: `mark_publication_dirty`. Catalogue emissions: none.

Pre: registration_change_guard

### registration_change__expired__registration_pruned__watcher

Source `M15-T11`, variant `registration_change`. From `expired`; input `registration_pruned`; actor `watcher`; target `expired`. Exact permitted effects: `mark_publication_dirty`. Catalogue emissions: none.

Pre: registration_change_guard

### registration_change__refresh_requested__registration_verified__watcher

Source `M15-T11`, variant `registration_change`. From `refresh_requested`; input `registration_verified`; actor `watcher`; target `refresh_requested`. Exact permitted effects: `mark_publication_dirty`. Catalogue emissions: none.

Pre: registration_change_guard

### registration_change__refresh_requested__registration_expired__watcher

Source `M15-T11`, variant `registration_change`. From `refresh_requested`; input `registration_expired`; actor `watcher`; target `refresh_requested`. Exact permitted effects: `mark_publication_dirty`. Catalogue emissions: none.

Pre: registration_change_guard

### registration_change__refresh_requested__registration_replaced__watcher

Source `M15-T11`, variant `registration_change`. From `refresh_requested`; input `registration_replaced`; actor `watcher`; target `refresh_requested`. Exact permitted effects: `mark_publication_dirty`. Catalogue emissions: none.

Pre: registration_change_guard

### registration_change__refresh_requested__registration_relinked__watcher

Source `M15-T11`, variant `registration_change`. From `refresh_requested`; input `registration_relinked`; actor `watcher`; target `refresh_requested`. Exact permitted effects: `mark_publication_dirty`. Catalogue emissions: none.

Pre: registration_change_guard

### registration_change__refresh_requested__registration_retired__watcher

Source `M15-T11`, variant `registration_change`. From `refresh_requested`; input `registration_retired`; actor `watcher`; target `refresh_requested`. Exact permitted effects: `mark_publication_dirty`. Catalogue emissions: none.

Pre: registration_change_guard

### registration_change__refresh_requested__registration_pruned__watcher

Source `M15-T11`, variant `registration_change`. From `refresh_requested`; input `registration_pruned`; actor `watcher`; target `refresh_requested`. Exact permitted effects: `mark_publication_dirty`. Catalogue emissions: none.

Pre: registration_change_guard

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
| unknown | fresh | publish_initial__unknown__directory_published__watcher | publish_initial_guard |  |
| fresh | fresh | publish_replace__fresh__directory_published__watcher | publish_replace_guard |  |
| fresh | fresh | publish_stale__fresh__directory_published__watcher | publish_stale_guard |  |
| expired | expired | publish_stale__expired__directory_published__watcher | publish_stale_guard |  |
| refresh_requested | refresh_requested | publish_stale__refresh_requested__directory_published__watcher | publish_stale_guard |  |
| fresh | expired | publication_expired__fresh__publication_deadline_elapsed__clock | publication_expired_guard |  |
| expired | refresh_requested | refresh_start__expired__directory_refresh_requested__resolver | refresh_start_guard | E132 |
| unknown | refresh_requested | refresh_start__unknown__directory_refresh_requested__resolver | refresh_start_guard | E132 |
| refresh_requested | fresh | refresh_published__refresh_requested__directory_published__watcher | refresh_published_guard |  |
| refresh_requested | expired | refresh_failed_previous__refresh_requested__directory_refresh_failed__watcher | refresh_failed_previous_guard | E133 |
| refresh_requested | expired | refresh_failed_previous__refresh_requested__directory_refresh_failed__resolver | refresh_failed_previous_guard | E133 |
| refresh_requested | unknown | refresh_failed_initial__refresh_requested__directory_refresh_failed__watcher | refresh_failed_initial_guard | E133 |
| refresh_requested | unknown | refresh_failed_initial__refresh_requested__directory_refresh_failed__resolver | refresh_failed_initial_guard | E133 |
| refresh_requested | refresh_requested | refresh_join__refresh_requested__directory_refresh_requested__resolver | refresh_join_guard |  |
| fresh | fresh | refresh_failure_diagnostic__fresh__directory_refresh_failed__watcher | refresh_failure_diagnostic_guard |  |
| fresh | fresh | refresh_failure_diagnostic__fresh__directory_refresh_failed__resolver | refresh_failure_diagnostic_guard |  |
| expired | fresh | publish_after_expiry__expired__directory_published__watcher | publish_after_expiry_guard |  |
| unknown | unknown | registration_change__unknown__registration_verified__watcher | registration_change_guard |  |
| unknown | unknown | registration_change__unknown__registration_expired__watcher | registration_change_guard |  |
| unknown | unknown | registration_change__unknown__registration_replaced__watcher | registration_change_guard |  |
| unknown | unknown | registration_change__unknown__registration_relinked__watcher | registration_change_guard |  |
| unknown | unknown | registration_change__unknown__registration_retired__watcher | registration_change_guard |  |
| unknown | unknown | registration_change__unknown__registration_pruned__watcher | registration_change_guard |  |
| fresh | fresh | registration_change__fresh__registration_verified__watcher | registration_change_guard |  |
| fresh | fresh | registration_change__fresh__registration_expired__watcher | registration_change_guard |  |
| fresh | fresh | registration_change__fresh__registration_replaced__watcher | registration_change_guard |  |
| fresh | fresh | registration_change__fresh__registration_relinked__watcher | registration_change_guard |  |
| fresh | fresh | registration_change__fresh__registration_retired__watcher | registration_change_guard |  |
| fresh | fresh | registration_change__fresh__registration_pruned__watcher | registration_change_guard |  |
| expired | expired | registration_change__expired__registration_verified__watcher | registration_change_guard |  |
| expired | expired | registration_change__expired__registration_expired__watcher | registration_change_guard |  |
| expired | expired | registration_change__expired__registration_replaced__watcher | registration_change_guard |  |
| expired | expired | registration_change__expired__registration_relinked__watcher | registration_change_guard |  |
| expired | expired | registration_change__expired__registration_retired__watcher | registration_change_guard |  |
| expired | expired | registration_change__expired__registration_pruned__watcher | registration_change_guard |  |
| refresh_requested | refresh_requested | registration_change__refresh_requested__registration_verified__watcher | registration_change_guard |  |
| refresh_requested | refresh_requested | registration_change__refresh_requested__registration_expired__watcher | registration_change_guard |  |
| refresh_requested | refresh_requested | registration_change__refresh_requested__registration_replaced__watcher | registration_change_guard |  |
| refresh_requested | refresh_requested | registration_change__refresh_requested__registration_relinked__watcher | registration_change_guard |  |
| refresh_requested | refresh_requested | registration_change__refresh_requested__registration_retired__watcher | registration_change_guard |  |
| refresh_requested | refresh_requested | registration_change__refresh_requested__registration_pruned__watcher | registration_change_guard |  |

## Clock binding scope

Clock entries name the existing source and consuming input; they create neither an event nor a policy approval. Cancellation is conditional on the selected exact generation/purpose effect, not receipt of a kind alone. Retries, joins, old generations, failed commits and restart retain the original clock identity and start. P13 starts only for committed new complete publication generations; an equal/older input cannot restart it. The shared P14 refresh belongs to the exact host/publication scope and requires an actual approved policy. E133 timeout consumes that original refresh; a watcher failure and a resolver timeout retain their distinct authority.

## Source completeness

This projection binds all 12 existing normalized variants in its M15 publication radius to 41 exact state/input/actor table entries. The source table, accepted owning requirement and actual typed evidence determine authority; this document and its structural validation supply no runtime, provider, policy-approval or coverage evidence.
