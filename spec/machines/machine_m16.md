---
id: machine_m16
title: "M16 registration operating model"
type: state_machine
object: state_machine
relationships:
  - type: references
    target: ix://agent-ix/ix-relay/subject_m16
  - type: consumes
    target: ix://agent-ix/ix-relay/E112
  - type: consumes
    target: ix://agent-ix/ix-relay/E113
  - type: consumes
    target: ix://agent-ix/ix-relay/E114
  - type: consumes
    target: ix://agent-ix/ix-runtime/E065
  - type: consumes
    target: ix://agent-ix/ix-relay/E133
  - type: consumes
    target: ix://agent-ix/ix-relay/E363
  - type: consumes
    target: ix://agent-ix/ix-relay/E131
  - type: consumes
    target: ix://agent-ix/ix-relay/E117
  - type: consumes
    target: ix://agent-ix/ix-relay/E118
  - type: consumes
    target: ix://agent-ix/ix-relay/E116
  - type: consumes
    target: ix://agent-ix/ix-relay/E119
  - type: consumes
    target: ix://agent-ix/ix-runtime/E066
  - type: raises
    target: ix://agent-ix/ix-relay/E113
  - type: raises
    target: ix://agent-ix/ix-relay/E120
  - type: raises
    target: ix://agent-ix/ix-relay/E115
  - type: raises
    target: ix://agent-ix/ix-relay/E117
  - type: raises
    target: ix://agent-ix/ix-relay/E118
  - type: raises
    target: ix://agent-ix/ix-relay/E116
  - type: raises
    target: ix://agent-ix/ix-relay/E119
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
  transitions:
    - id: M16-T01_request__absent__registration_requested__native_hook
      operation: request__absent__registration_requested__native_hook
      event: ix://agent-ix/ix-relay/E112
      actor: native_hook
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_persist_request","ix://agent-ix/ix-relay/m16_effect_start_verification_deadline"]
      emitted_events: []
    - id: M16-T01_request__absent__registration_requested__launcher
      operation: request__absent__registration_requested__launcher
      event: ix://agent-ix/ix-relay/E112
      actor: launcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_persist_request","ix://agent-ix/ix-relay/m16_effect_start_verification_deadline"]
      emitted_events: []
    - id: M16-T01_request__absent__policy_resolved__native_hook
      operation: request__absent__policy_resolved__native_hook
      event: ix://agent-ix/ix-relay/m16_policy_resolved
      actor: native_hook
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_persist_request","ix://agent-ix/ix-relay/m16_effect_start_verification_deadline"]
      emitted_events: []
    - id: M16-T01_request__absent__policy_resolved__launcher
      operation: request__absent__policy_resolved__launcher
      event: ix://agent-ix/ix-relay/m16_policy_resolved
      actor: launcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_persist_request","ix://agent-ix/ix-relay/m16_effect_start_verification_deadline"]
      emitted_events: []
    - id: M16-T02_request_invalid__absent__registration_requested__native_hook
      operation: request_invalid__absent__registration_requested__native_hook
      event: ix://agent-ix/ix-relay/E112
      actor: native_hook
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_refuse_request"]
      emitted_events: []
    - id: M16-T02_request_invalid__absent__registration_requested__launcher
      operation: request_invalid__absent__registration_requested__launcher
      event: ix://agent-ix/ix-relay/E112
      actor: launcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_refuse_request"]
      emitted_events: []
    - id: M16-T03_verify__pending__registration_verified__watcher
      operation: verify__pending__registration_verified__watcher
      event: ix://agent-ix/ix-relay/E113
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_bind_registration","ix://agent-ix/ix-relay/m16_effect_cancel_verification_deadline"]
      emitted_events: ["ix://agent-ix/ix-relay/E113"]
    - id: M16-T04_verification_expired__pending__verification_deadline_elapsed__clock
      operation: verification_expired__pending__verification_deadline_elapsed__clock
      event: ix://agent-ix/ix-relay/m16_verification_deadline_elapsed
      actor: clock
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_remove_request","ix://agent-ix/ix-relay/m16_effect_consume_deadline"]
      emitted_events: ["ix://agent-ix/ix-relay/E120"]
    - id: M16-T05_first_heartbeat__verified__registration_renewed__watcher
      operation: first_heartbeat__verified__registration_renewed__watcher
      event: ix://agent-ix/ix-relay/E114
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_admit_live","ix://agent-ix/ix-relay/m16_effect_renew_registration_lease","ix://agent-ix/ix-relay/m16_effect_mark_publication_dirty"]
      emitted_events: []
    - id: M16-T05_first_heartbeat__verified__registration_renewed__native_owner
      operation: first_heartbeat__verified__registration_renewed__native_owner
      event: ix://agent-ix/ix-relay/E114
      actor: native_owner
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_admit_live","ix://agent-ix/ix-relay/m16_effect_renew_registration_lease","ix://agent-ix/ix-relay/m16_effect_mark_publication_dirty"]
      emitted_events: []
    - id: M16-T05_first_heartbeat__verified__native_session_started__watcher
      operation: first_heartbeat__verified__native_session_started__watcher
      event: ix://agent-ix/ix-runtime/E065
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_admit_live","ix://agent-ix/ix-relay/m16_effect_renew_registration_lease","ix://agent-ix/ix-relay/m16_effect_mark_publication_dirty"]
      emitted_events: []
    - id: M16-T05_first_heartbeat__verified__native_session_started__native_owner
      operation: first_heartbeat__verified__native_session_started__native_owner
      event: ix://agent-ix/ix-runtime/E065
      actor: native_owner
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_admit_live","ix://agent-ix/ix-relay/m16_effect_renew_registration_lease","ix://agent-ix/ix-relay/m16_effect_mark_publication_dirty"]
      emitted_events: []
    - id: M16-T06_heartbeat__live__registration_renewed__watcher
      operation: heartbeat__live__registration_renewed__watcher
      event: ix://agent-ix/ix-relay/E114
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_renew_registration_lease"]
      emitted_events: []
    - id: M16-T07_topology_lost__live__directory_refresh_failed__watcher
      operation: topology_lost__live__directory_refresh_failed__watcher
      event: ix://agent-ix/ix-relay/E133
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_hold_new_attempts"]
      emitted_events: []
    - id: M16-T07_topology_lost__live__directory_refresh_failed__clock
      operation: topology_lost__live__directory_refresh_failed__clock
      event: ix://agent-ix/ix-relay/E133
      actor: clock
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_hold_new_attempts"]
      emitted_events: []
    - id: M16-T07_topology_lost__live__publication_deadline_elapsed__watcher
      operation: topology_lost__live__publication_deadline_elapsed__watcher
      event: ix://agent-ix/ix-relay/E363
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_hold_new_attempts"]
      emitted_events: []
    - id: M16-T07_topology_lost__live__publication_deadline_elapsed__clock
      operation: topology_lost__live__publication_deadline_elapsed__clock
      event: ix://agent-ix/ix-relay/E363
      actor: clock
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_hold_new_attempts"]
      emitted_events: []
    - id: M16-T08_reverify__unverified__registration_verified__watcher
      operation: reverify__unverified__registration_verified__watcher
      event: ix://agent-ix/ix-relay/E113
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_admit_live","ix://agent-ix/ix-relay/m16_effect_renew_registration_lease"]
      emitted_events: ["ix://agent-ix/ix-relay/E113"]
    - id: M16-T09_registration_expired__live__registration_deadline_elapsed__clock
      operation: registration_expired__live__registration_deadline_elapsed__clock
      event: ix://agent-ix/ix-relay/m16_registration_deadline_elapsed
      actor: clock
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_hold_new_attempts","ix://agent-ix/ix-relay/m16_effect_request_open_custody_recovery","ix://agent-ix/ix-relay/m16_effect_start_stale_age"]
      emitted_events: ["ix://agent-ix/ix-relay/E115"]
    - id: M16-T09_registration_expired__unverified__registration_deadline_elapsed__clock
      operation: registration_expired__unverified__registration_deadline_elapsed__clock
      event: ix://agent-ix/ix-relay/m16_registration_deadline_elapsed
      actor: clock
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_hold_new_attempts","ix://agent-ix/ix-relay/m16_effect_request_open_custody_recovery","ix://agent-ix/ix-relay/m16_effect_start_stale_age"]
      emitted_events: ["ix://agent-ix/ix-relay/E115"]
    - id: M16-T10_stale_reverify__stale__registration_verified__watcher
      operation: stale_reverify__stale__registration_verified__watcher
      event: ix://agent-ix/ix-relay/E113
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_admit_live","ix://agent-ix/ix-relay/m16_effect_renew_registration_lease"]
      emitted_events: ["ix://agent-ix/ix-relay/E113"]
    - id: M16-T11_move_observed__live__directory_published__watcher
      operation: move_observed__live__directory_published__watcher
      event: ix://agent-ix/ix-relay/E131
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_hold_new_attempts","ix://agent-ix/ix-relay/m16_effect_start_relink_deadline"]
      emitted_events: []
    - id: M16-T12_relink__relinking__registration_relinked__watcher
      operation: relink__relinking__registration_relinked__watcher
      event: ix://agent-ix/ix-relay/E117
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_update_place","ix://agent-ix/ix-relay/m16_effect_cancel_relink_deadline","ix://agent-ix/ix-relay/m16_effect_admit_live","ix://agent-ix/ix-relay/m16_effect_renew_registration_lease"]
      emitted_events: ["ix://agent-ix/ix-relay/E117"]
    - id: M16-T13_relink_expired__relinking__relink_deadline_elapsed__clock
      operation: relink_expired__relinking__relink_deadline_elapsed__clock
      event: ix://agent-ix/ix-relay/m16_relink_deadline_elapsed
      actor: clock
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_hold_new_attempts","ix://agent-ix/ix-relay/m16_effect_consume_deadline"]
      emitted_events: []
    - id: M16-T14_claim__live__registration_claimed__operator
      operation: claim__live__registration_claimed__operator
      event: ix://agent-ix/ix-relay/E118
      actor: operator
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_fence_generation","ix://agent-ix/ix-relay/m16_effect_reserve_replacement_admission","ix://agent-ix/ix-relay/m16_effect_hold_new_attempts","ix://agent-ix/ix-relay/m16_effect_request_open_custody_recovery"]
      emitted_events: ["ix://agent-ix/ix-relay/E118"]
    - id: M16-T15_displaced_replaced__displaced__registration_replaced__watcher
      operation: displaced_replaced__displaced__registration_replaced__watcher
      event: ix://agent-ix/ix-relay/E116
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_fence_generation","ix://agent-ix/ix-relay/m16_effect_cancel_registration_deadlines","ix://agent-ix/ix-relay/m16_effect_request_successor_custody","ix://agent-ix/ix-relay/m16_effect_complete_replacement_intent"]
      emitted_events: ["ix://agent-ix/ix-relay/E116"]
    - id: M16-T16_reclaim__displaced__registration_claimed__operator
      operation: reclaim__displaced__registration_claimed__operator
      event: ix://agent-ix/ix-relay/E118
      actor: operator
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_remove_fence","ix://agent-ix/ix-relay/m16_effect_admit_live","ix://agent-ix/ix-relay/m16_effect_renew_registration_lease","ix://agent-ix/ix-relay/m16_effect_finish_replacement_cancellation"]
      emitted_events: ["ix://agent-ix/ix-relay/E118"]
    - id: M16-T17_displaced_ended__displaced__displaced_deadline_elapsed__clock
      operation: displaced_ended__displaced__displaced_deadline_elapsed__clock
      event: ix://agent-ix/ix-relay/m16_displaced_deadline_elapsed
      actor: clock
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_hold_new_attempts","ix://agent-ix/ix-relay/m16_effect_request_open_custody_recovery","ix://agent-ix/ix-relay/m16_effect_start_stale_age"]
      emitted_events: ["ix://agent-ix/ix-relay/E115"]
    - id: M16-T18_replacement_observed__live__replacement_observed__watcher
      operation: replacement_observed__live__replacement_observed__watcher
      event: ix://agent-ix/ix-relay/m16_replacement_observed
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_fence_generation","ix://agent-ix/ix-relay/m16_effect_hold_new_attempts","ix://agent-ix/ix-relay/m16_effect_reserve_replacement_admission","ix://agent-ix/ix-relay/m16_effect_cancel_relink_deadline"]
      emitted_events: []
    - id: M16-T18_replacement_observed__verified__replacement_observed__watcher
      operation: replacement_observed__verified__replacement_observed__watcher
      event: ix://agent-ix/ix-relay/m16_replacement_observed
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_fence_generation","ix://agent-ix/ix-relay/m16_effect_hold_new_attempts","ix://agent-ix/ix-relay/m16_effect_reserve_replacement_admission","ix://agent-ix/ix-relay/m16_effect_cancel_relink_deadline"]
      emitted_events: []
    - id: M16-T18_replacement_observed__unverified__replacement_observed__watcher
      operation: replacement_observed__unverified__replacement_observed__watcher
      event: ix://agent-ix/ix-relay/m16_replacement_observed
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_fence_generation","ix://agent-ix/ix-relay/m16_effect_hold_new_attempts","ix://agent-ix/ix-relay/m16_effect_reserve_replacement_admission","ix://agent-ix/ix-relay/m16_effect_cancel_relink_deadline"]
      emitted_events: []
    - id: M16-T18_replacement_observed__relinking__replacement_observed__watcher
      operation: replacement_observed__relinking__replacement_observed__watcher
      event: ix://agent-ix/ix-relay/m16_replacement_observed
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_fence_generation","ix://agent-ix/ix-relay/m16_effect_hold_new_attempts","ix://agent-ix/ix-relay/m16_effect_reserve_replacement_admission","ix://agent-ix/ix-relay/m16_effect_cancel_relink_deadline"]
      emitted_events: []
    - id: M16-T18_replacement_observed__stale__replacement_observed__watcher
      operation: replacement_observed__stale__replacement_observed__watcher
      event: ix://agent-ix/ix-relay/m16_replacement_observed
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_fence_generation","ix://agent-ix/ix-relay/m16_effect_hold_new_attempts","ix://agent-ix/ix-relay/m16_effect_reserve_replacement_admission","ix://agent-ix/ix-relay/m16_effect_cancel_relink_deadline"]
      emitted_events: []
    - id: M16-T18_replace__unverified__registration_replaced__watcher
      operation: replace__unverified__registration_replaced__watcher
      event: ix://agent-ix/ix-relay/E116
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_fence_generation","ix://agent-ix/ix-relay/m16_effect_cancel_registration_deadlines","ix://agent-ix/ix-relay/m16_effect_request_successor_custody","ix://agent-ix/ix-relay/m16_effect_complete_replacement_intent"]
      emitted_events: ["ix://agent-ix/ix-relay/E116"]
    - id: M16-T18_replace__stale__registration_replaced__watcher
      operation: replace__stale__registration_replaced__watcher
      event: ix://agent-ix/ix-relay/E116
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_fence_generation","ix://agent-ix/ix-relay/m16_effect_cancel_registration_deadlines","ix://agent-ix/ix-relay/m16_effect_request_successor_custody","ix://agent-ix/ix-relay/m16_effect_complete_replacement_intent"]
      emitted_events: ["ix://agent-ix/ix-relay/E116"]
    - id: M16-T19_retire__live__registration_retired__watcher
      operation: retire__live__registration_retired__watcher
      event: ix://agent-ix/ix-relay/E119
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_fence_generation","ix://agent-ix/ix-relay/m16_effect_finalize_replacement_admission","ix://agent-ix/ix-relay/m16_effect_cancel_registration_deadlines","ix://agent-ix/ix-relay/m16_effect_request_retired_custody"]
      emitted_events: ["ix://agent-ix/ix-relay/E119"]
    - id: M16-T19_retire__live__registration_retired__launcher
      operation: retire__live__registration_retired__launcher
      event: ix://agent-ix/ix-relay/E119
      actor: launcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_fence_generation","ix://agent-ix/ix-relay/m16_effect_finalize_replacement_admission","ix://agent-ix/ix-relay/m16_effect_cancel_registration_deadlines","ix://agent-ix/ix-relay/m16_effect_request_retired_custody"]
      emitted_events: ["ix://agent-ix/ix-relay/E119"]
    - id: M16-T19_retire__unverified__registration_retired__watcher
      operation: retire__unverified__registration_retired__watcher
      event: ix://agent-ix/ix-relay/E119
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_fence_generation","ix://agent-ix/ix-relay/m16_effect_finalize_replacement_admission","ix://agent-ix/ix-relay/m16_effect_cancel_registration_deadlines","ix://agent-ix/ix-relay/m16_effect_request_retired_custody"]
      emitted_events: ["ix://agent-ix/ix-relay/E119"]
    - id: M16-T19_retire__unverified__registration_retired__launcher
      operation: retire__unverified__registration_retired__launcher
      event: ix://agent-ix/ix-relay/E119
      actor: launcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_fence_generation","ix://agent-ix/ix-relay/m16_effect_finalize_replacement_admission","ix://agent-ix/ix-relay/m16_effect_cancel_registration_deadlines","ix://agent-ix/ix-relay/m16_effect_request_retired_custody"]
      emitted_events: ["ix://agent-ix/ix-relay/E119"]
    - id: M16-T19_retire__stale__registration_retired__watcher
      operation: retire__stale__registration_retired__watcher
      event: ix://agent-ix/ix-relay/E119
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_fence_generation","ix://agent-ix/ix-relay/m16_effect_finalize_replacement_admission","ix://agent-ix/ix-relay/m16_effect_cancel_registration_deadlines","ix://agent-ix/ix-relay/m16_effect_request_retired_custody"]
      emitted_events: ["ix://agent-ix/ix-relay/E119"]
    - id: M16-T19_retire__stale__registration_retired__launcher
      operation: retire__stale__registration_retired__launcher
      event: ix://agent-ix/ix-relay/E119
      actor: launcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_fence_generation","ix://agent-ix/ix-relay/m16_effect_finalize_replacement_admission","ix://agent-ix/ix-relay/m16_effect_cancel_registration_deadlines","ix://agent-ix/ix-relay/m16_effect_request_retired_custody"]
      emitted_events: ["ix://agent-ix/ix-relay/E119"]
    - id: M16-T19_retire__displaced__registration_retired__watcher
      operation: retire__displaced__registration_retired__watcher
      event: ix://agent-ix/ix-relay/E119
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_fence_generation","ix://agent-ix/ix-relay/m16_effect_finalize_replacement_admission","ix://agent-ix/ix-relay/m16_effect_cancel_registration_deadlines","ix://agent-ix/ix-relay/m16_effect_request_retired_custody"]
      emitted_events: ["ix://agent-ix/ix-relay/E119"]
    - id: M16-T19_retire__displaced__registration_retired__launcher
      operation: retire__displaced__registration_retired__launcher
      event: ix://agent-ix/ix-relay/E119
      actor: launcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_fence_generation","ix://agent-ix/ix-relay/m16_effect_finalize_replacement_admission","ix://agent-ix/ix-relay/m16_effect_cancel_registration_deadlines","ix://agent-ix/ix-relay/m16_effect_request_retired_custody"]
      emitted_events: ["ix://agent-ix/ix-relay/E119"]
    - id: M16-T20_native_ended__live__native_session_ended__native_owner
      operation: native_ended__live__native_session_ended__native_owner
      event: ix://agent-ix/ix-runtime/E066
      actor: native_owner
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_hold_new_attempts"]
      emitted_events: []
    - id: M16-T21_prune__stale__prune_requested__retention
      operation: prune__stale__prune_requested__retention
      event: ix://agent-ix/ix-relay/m16_prune_requested
      actor: retention
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_remove_binding"]
      emitted_events: ["ix://agent-ix/ix-relay/E120"]
    - id: M16-T22_prune_refused__stale__prune_requested__retention
      operation: prune_refused__stale__prune_requested__retention
      event: ix://agent-ix/ix-relay/m16_prune_requested
      actor: retention
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_refuse_custody"]
      emitted_events: []
    - id: M16-T23_request_duplicate__pending__registration_requested__native_hook
      operation: request_duplicate__pending__registration_requested__native_hook
      event: ix://agent-ix/ix-relay/E112
      actor: native_hook
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_return_original_disposition"]
      emitted_events: []
    - id: M16-T23_request_duplicate__pending__registration_requested__launcher
      operation: request_duplicate__pending__registration_requested__launcher
      event: ix://agent-ix/ix-relay/E112
      actor: launcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_return_original_disposition"]
      emitted_events: []
    - id: M16-T23_request_duplicate__verified__registration_requested__native_hook
      operation: request_duplicate__verified__registration_requested__native_hook
      event: ix://agent-ix/ix-relay/E112
      actor: native_hook
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_return_original_disposition"]
      emitted_events: []
    - id: M16-T23_request_duplicate__verified__registration_requested__launcher
      operation: request_duplicate__verified__registration_requested__launcher
      event: ix://agent-ix/ix-relay/E112
      actor: launcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_return_original_disposition"]
      emitted_events: []
    - id: M16-T23_request_duplicate__live__registration_requested__native_hook
      operation: request_duplicate__live__registration_requested__native_hook
      event: ix://agent-ix/ix-relay/E112
      actor: native_hook
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_return_original_disposition"]
      emitted_events: []
    - id: M16-T23_request_duplicate__live__registration_requested__launcher
      operation: request_duplicate__live__registration_requested__launcher
      event: ix://agent-ix/ix-relay/E112
      actor: launcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_return_original_disposition"]
      emitted_events: []
    - id: M16-T23_request_duplicate__unverified__registration_requested__native_hook
      operation: request_duplicate__unverified__registration_requested__native_hook
      event: ix://agent-ix/ix-relay/E112
      actor: native_hook
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_return_original_disposition"]
      emitted_events: []
    - id: M16-T23_request_duplicate__unverified__registration_requested__launcher
      operation: request_duplicate__unverified__registration_requested__launcher
      event: ix://agent-ix/ix-relay/E112
      actor: launcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_return_original_disposition"]
      emitted_events: []
    - id: M16-T23_request_duplicate__stale__registration_requested__native_hook
      operation: request_duplicate__stale__registration_requested__native_hook
      event: ix://agent-ix/ix-relay/E112
      actor: native_hook
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_return_original_disposition"]
      emitted_events: []
    - id: M16-T23_request_duplicate__stale__registration_requested__launcher
      operation: request_duplicate__stale__registration_requested__launcher
      event: ix://agent-ix/ix-relay/E112
      actor: launcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_return_original_disposition"]
      emitted_events: []
    - id: M16-T23_request_duplicate__relinking__registration_requested__native_hook
      operation: request_duplicate__relinking__registration_requested__native_hook
      event: ix://agent-ix/ix-relay/E112
      actor: native_hook
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_return_original_disposition"]
      emitted_events: []
    - id: M16-T23_request_duplicate__relinking__registration_requested__launcher
      operation: request_duplicate__relinking__registration_requested__launcher
      event: ix://agent-ix/ix-relay/E112
      actor: launcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_return_original_disposition"]
      emitted_events: []
    - id: M16-T23_request_duplicate__displaced__registration_requested__native_hook
      operation: request_duplicate__displaced__registration_requested__native_hook
      event: ix://agent-ix/ix-relay/E112
      actor: native_hook
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_return_original_disposition"]
      emitted_events: []
    - id: M16-T23_request_duplicate__displaced__registration_requested__launcher
      operation: request_duplicate__displaced__registration_requested__launcher
      event: ix://agent-ix/ix-relay/E112
      actor: launcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_return_original_disposition"]
      emitted_events: []
    - id: M16-T24_stale_evidence__absent__registration_verified__watcher
      operation: stale_evidence__absent__registration_verified__watcher
      event: ix://agent-ix/ix-relay/E113
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__absent__registration_renewed__watcher
      operation: stale_evidence__absent__registration_renewed__watcher
      event: ix://agent-ix/ix-relay/E114
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__absent__registration_relinked__watcher
      operation: stale_evidence__absent__registration_relinked__watcher
      event: ix://agent-ix/ix-relay/E117
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__pending__registration_verified__watcher
      operation: stale_evidence__pending__registration_verified__watcher
      event: ix://agent-ix/ix-relay/E113
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__pending__registration_renewed__watcher
      operation: stale_evidence__pending__registration_renewed__watcher
      event: ix://agent-ix/ix-relay/E114
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__pending__registration_relinked__watcher
      operation: stale_evidence__pending__registration_relinked__watcher
      event: ix://agent-ix/ix-relay/E117
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__verified__registration_verified__watcher
      operation: stale_evidence__verified__registration_verified__watcher
      event: ix://agent-ix/ix-relay/E113
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__verified__registration_renewed__watcher
      operation: stale_evidence__verified__registration_renewed__watcher
      event: ix://agent-ix/ix-relay/E114
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__verified__registration_relinked__watcher
      operation: stale_evidence__verified__registration_relinked__watcher
      event: ix://agent-ix/ix-relay/E117
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__live__registration_verified__watcher
      operation: stale_evidence__live__registration_verified__watcher
      event: ix://agent-ix/ix-relay/E113
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__live__registration_renewed__watcher
      operation: stale_evidence__live__registration_renewed__watcher
      event: ix://agent-ix/ix-relay/E114
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__live__registration_relinked__watcher
      operation: stale_evidence__live__registration_relinked__watcher
      event: ix://agent-ix/ix-relay/E117
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__unverified__registration_verified__watcher
      operation: stale_evidence__unverified__registration_verified__watcher
      event: ix://agent-ix/ix-relay/E113
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__unverified__registration_renewed__watcher
      operation: stale_evidence__unverified__registration_renewed__watcher
      event: ix://agent-ix/ix-relay/E114
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__unverified__registration_relinked__watcher
      operation: stale_evidence__unverified__registration_relinked__watcher
      event: ix://agent-ix/ix-relay/E117
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__stale__registration_verified__watcher
      operation: stale_evidence__stale__registration_verified__watcher
      event: ix://agent-ix/ix-relay/E113
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__stale__registration_renewed__watcher
      operation: stale_evidence__stale__registration_renewed__watcher
      event: ix://agent-ix/ix-relay/E114
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__stale__registration_relinked__watcher
      operation: stale_evidence__stale__registration_relinked__watcher
      event: ix://agent-ix/ix-relay/E117
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__relinking__registration_verified__watcher
      operation: stale_evidence__relinking__registration_verified__watcher
      event: ix://agent-ix/ix-relay/E113
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__relinking__registration_renewed__watcher
      operation: stale_evidence__relinking__registration_renewed__watcher
      event: ix://agent-ix/ix-relay/E114
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__relinking__registration_relinked__watcher
      operation: stale_evidence__relinking__registration_relinked__watcher
      event: ix://agent-ix/ix-relay/E117
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__displaced__registration_verified__watcher
      operation: stale_evidence__displaced__registration_verified__watcher
      event: ix://agent-ix/ix-relay/E113
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__displaced__registration_renewed__watcher
      operation: stale_evidence__displaced__registration_renewed__watcher
      event: ix://agent-ix/ix-relay/E114
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__displaced__registration_relinked__watcher
      operation: stale_evidence__displaced__registration_relinked__watcher
      event: ix://agent-ix/ix-relay/E117
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__replaced__registration_verified__watcher
      operation: stale_evidence__replaced__registration_verified__watcher
      event: ix://agent-ix/ix-relay/E113
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__replaced__registration_renewed__watcher
      operation: stale_evidence__replaced__registration_renewed__watcher
      event: ix://agent-ix/ix-relay/E114
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__replaced__registration_relinked__watcher
      operation: stale_evidence__replaced__registration_relinked__watcher
      event: ix://agent-ix/ix-relay/E117
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__retired__registration_verified__watcher
      operation: stale_evidence__retired__registration_verified__watcher
      event: ix://agent-ix/ix-relay/E113
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__retired__registration_renewed__watcher
      operation: stale_evidence__retired__registration_renewed__watcher
      event: ix://agent-ix/ix-relay/E114
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__retired__registration_relinked__watcher
      operation: stale_evidence__retired__registration_relinked__watcher
      event: ix://agent-ix/ix-relay/E117
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__pruned__registration_verified__watcher
      operation: stale_evidence__pruned__registration_verified__watcher
      event: ix://agent-ix/ix-relay/E113
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__pruned__registration_renewed__watcher
      operation: stale_evidence__pruned__registration_renewed__watcher
      event: ix://agent-ix/ix-relay/E114
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T24_stale_evidence__pruned__registration_relinked__watcher
      operation: stale_evidence__pruned__registration_relinked__watcher
      event: ix://agent-ix/ix-relay/E117
      actor: watcher
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: M16-T18_replacement_cancel_authorized__unverified__replacement_cancelled__operator
      operation: replacement_cancel_authorized__unverified__replacement_cancelled__operator
      event: ix://agent-ix/ix-relay/m16_replacement_cancelled
      actor: operator
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_cancel_replacement_admission"]
      emitted_events: []
    - id: M16-T18_replacement_cancel_authorized__stale__replacement_cancelled__operator
      operation: replacement_cancel_authorized__stale__replacement_cancelled__operator
      event: ix://agent-ix/ix-relay/m16_replacement_cancelled
      actor: operator
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_cancel_replacement_admission"]
      emitted_events: []
    - id: M16-T18_replacement_cancel_authorized__displaced__replacement_cancelled__operator
      operation: replacement_cancel_authorized__displaced__replacement_cancelled__operator
      event: ix://agent-ix/ix-relay/m16_replacement_cancelled
      actor: operator
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_cancel_replacement_admission"]
      emitted_events: []
    - id: M16-T08_replacement_reverified__unverified__registration_verified__watcher
      operation: replacement_reverified__unverified__registration_verified__watcher
      event: ix://agent-ix/ix-relay/E113
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_remove_fence","ix://agent-ix/ix-relay/m16_effect_admit_live","ix://agent-ix/ix-relay/m16_effect_renew_registration_lease","ix://agent-ix/ix-relay/m16_effect_finish_replacement_cancellation"]
      emitted_events: ["ix://agent-ix/ix-relay/E113"]
    - id: M16-T10_stale_replacement_reverified__stale__registration_verified__watcher
      operation: stale_replacement_reverified__stale__registration_verified__watcher
      event: ix://agent-ix/ix-relay/E113
      actor: watcher
      guard_mode: clause
      permitted_effects: ["ix://agent-ix/ix-relay/m16_effect_remove_fence","ix://agent-ix/ix-relay/m16_effect_admit_live","ix://agent-ix/ix-relay/m16_effect_renew_registration_lease","ix://agent-ix/ix-relay/m16_effect_finish_replacement_cancellation"]
      emitted_events: ["ix://agent-ix/ix-relay/E113"]
  guards:
    - clause: request_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m16_evidence
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
        - fact: ix://agent-ix/ix-relay/m16_policy
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/E112
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/m16_policy_resolved
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
      on_unknown: refuse
    - clause: request_invalid_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m16_evidence
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
        - fact: ix://agent-ix/ix-relay/m16_policy
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/E112
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
      on_unknown: refuse
    - clause: verify_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m16_evidence
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
        - fact: ix://agent-ix/ix-relay/m16_policy
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/E113
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
      on_unknown: refuse
    - clause: verification_expired_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m16_evidence
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
        - fact: ix://agent-ix/ix-relay/m16_policy
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/m16_verification_deadline_elapsed
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
      on_unknown: refuse
    - clause: first_heartbeat_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m16_evidence
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
        - fact: ix://agent-ix/ix-relay/m16_policy
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/E114
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-runtime/E065
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
      on_unknown: refuse
    - clause: heartbeat_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m16_evidence
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
        - fact: ix://agent-ix/ix-relay/m16_policy
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/E114
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
      on_unknown: refuse
    - clause: topology_lost_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m16_evidence
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
        - fact: ix://agent-ix/ix-relay/m16_policy
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/E133
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/E363
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
      on_unknown: refuse
    - clause: reverify_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m16_evidence
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
        - fact: ix://agent-ix/ix-relay/m16_policy
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/E113
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
      on_unknown: refuse
    - clause: registration_expired_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m16_evidence
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
        - fact: ix://agent-ix/ix-relay/m16_policy
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/m16_registration_deadline_elapsed
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
      on_unknown: refuse
    - clause: stale_reverify_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m16_evidence
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
        - fact: ix://agent-ix/ix-relay/m16_policy
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/E113
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
      on_unknown: refuse
    - clause: move_observed_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m16_evidence
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
        - fact: ix://agent-ix/ix-relay/m16_policy
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/E131
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
      on_unknown: refuse
    - clause: relink_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m16_evidence
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
        - fact: ix://agent-ix/ix-relay/m16_policy
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/E117
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
      on_unknown: refuse
    - clause: relink_expired_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m16_evidence
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
        - fact: ix://agent-ix/ix-relay/m16_policy
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/m16_relink_deadline_elapsed
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
      on_unknown: refuse
    - clause: claim_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m16_evidence
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
        - fact: ix://agent-ix/ix-relay/m16_policy
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/E118
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
      on_unknown: refuse
    - clause: displaced_replaced_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m16_evidence
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
        - fact: ix://agent-ix/ix-relay/m16_policy
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/E116
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
      on_unknown: refuse
    - clause: reclaim_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m16_evidence
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
        - fact: ix://agent-ix/ix-relay/m16_policy
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/E118
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
      on_unknown: refuse
    - clause: displaced_ended_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m16_evidence
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
        - fact: ix://agent-ix/ix-relay/m16_policy
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/m16_displaced_deadline_elapsed
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
      on_unknown: refuse
    - clause: replacement_observed_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m16_evidence
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
        - fact: ix://agent-ix/ix-relay/m16_policy
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/m16_replacement_observed
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
      on_unknown: refuse
    - clause: replace_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m16_evidence
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
        - fact: ix://agent-ix/ix-relay/m16_policy
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/E116
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
      on_unknown: refuse
    - clause: retire_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m16_evidence
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
        - fact: ix://agent-ix/ix-relay/m16_policy
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/E119
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
      on_unknown: refuse
    - clause: native_ended_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m16_evidence
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
        - fact: ix://agent-ix/ix-relay/m16_policy
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-runtime/E066
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
      on_unknown: refuse
    - clause: prune_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m16_evidence
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
        - fact: ix://agent-ix/ix-relay/m16_policy
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/m16_prune_requested
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
      on_unknown: refuse
    - clause: prune_refused_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m16_evidence
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
        - fact: ix://agent-ix/ix-relay/m16_policy
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/m16_prune_requested
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
      on_unknown: refuse
    - clause: request_duplicate_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m16_evidence
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
        - fact: ix://agent-ix/ix-relay/m16_policy
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/E112
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
      on_unknown: refuse
    - clause: stale_evidence_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m16_evidence
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
        - fact: ix://agent-ix/ix-relay/m16_policy
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/E113
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/E114
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/E117
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
      on_unknown: refuse
    - clause: replacement_cancel_authorized_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m16_evidence
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
        - fact: ix://agent-ix/ix-relay/m16_policy
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/m16_replacement_cancelled
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
      on_unknown: refuse
    - clause: replacement_reverified_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m16_evidence
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
        - fact: ix://agent-ix/ix-relay/m16_policy
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/E113
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
      on_unknown: refuse
    - clause: stale_replacement_reverified_guard
      evidence:
        - fact: ix://agent-ix/ix-relay/m16_evidence
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
        - fact: ix://agent-ix/ix-relay/m16_policy
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
        - fact: ix://agent-ix/ix-relay/E113
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-1
      on_unknown: refuse
  clocks:
    - id: verification
      authority: ix://agent-ix/ix-relay/FR-1576
      starts_on: ix://agent-ix/ix-relay/E112
      expires_as: ix://agent-ix/ix-relay/m16_verification_deadline_elapsed
      duration_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      cancel_on: ["ix://agent-ix/ix-relay/E113","ix://agent-ix/ix-relay/E116","ix://agent-ix/ix-relay/E119"]
    - id: relink
      authority: ix://agent-ix/ix-relay/FR-1576
      starts_on: ix://agent-ix/ix-relay/E131
      expires_as: ix://agent-ix/ix-relay/m16_relink_deadline_elapsed
      duration_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      cancel_on: ["ix://agent-ix/ix-relay/E117","ix://agent-ix/ix-relay/m16_replacement_observed","ix://agent-ix/ix-relay/E116","ix://agent-ix/ix-relay/E119"]
    - id: registration_from_registration_renewed
      authority: ix://agent-ix/ix-relay/FR-1576
      starts_on: ix://agent-ix/ix-relay/E114
      expires_as: ix://agent-ix/ix-relay/m16_registration_deadline_elapsed
      duration_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      cancel_on: ["ix://agent-ix/ix-relay/E114","ix://agent-ix/ix-runtime/E065","ix://agent-ix/ix-relay/E113","ix://agent-ix/ix-relay/E117","ix://agent-ix/ix-relay/E118","ix://agent-ix/ix-relay/E116","ix://agent-ix/ix-relay/E119"]
    - id: registration_from_native_session_started
      authority: ix://agent-ix/ix-relay/FR-1576
      starts_on: ix://agent-ix/ix-runtime/E065
      expires_as: ix://agent-ix/ix-relay/m16_registration_deadline_elapsed
      duration_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      cancel_on: ["ix://agent-ix/ix-relay/E114","ix://agent-ix/ix-runtime/E065","ix://agent-ix/ix-relay/E113","ix://agent-ix/ix-relay/E117","ix://agent-ix/ix-relay/E118","ix://agent-ix/ix-relay/E116","ix://agent-ix/ix-relay/E119"]
    - id: registration_from_registration_verified
      authority: ix://agent-ix/ix-relay/FR-1576
      starts_on: ix://agent-ix/ix-relay/E113
      expires_as: ix://agent-ix/ix-relay/m16_registration_deadline_elapsed
      duration_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      cancel_on: ["ix://agent-ix/ix-relay/E114","ix://agent-ix/ix-runtime/E065","ix://agent-ix/ix-relay/E113","ix://agent-ix/ix-relay/E117","ix://agent-ix/ix-relay/E118","ix://agent-ix/ix-relay/E116","ix://agent-ix/ix-relay/E119"]
    - id: registration_from_registration_relinked
      authority: ix://agent-ix/ix-relay/FR-1576
      starts_on: ix://agent-ix/ix-relay/E117
      expires_as: ix://agent-ix/ix-relay/m16_registration_deadline_elapsed
      duration_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      cancel_on: ["ix://agent-ix/ix-relay/E114","ix://agent-ix/ix-runtime/E065","ix://agent-ix/ix-relay/E113","ix://agent-ix/ix-relay/E117","ix://agent-ix/ix-relay/E118","ix://agent-ix/ix-relay/E116","ix://agent-ix/ix-relay/E119"]
    - id: registration_from_registration_claimed
      authority: ix://agent-ix/ix-relay/FR-1576
      starts_on: ix://agent-ix/ix-relay/E118
      expires_as: ix://agent-ix/ix-relay/m16_registration_deadline_elapsed
      duration_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      cancel_on: ["ix://agent-ix/ix-relay/E114","ix://agent-ix/ix-runtime/E065","ix://agent-ix/ix-relay/E113","ix://agent-ix/ix-relay/E117","ix://agent-ix/ix-relay/E118","ix://agent-ix/ix-relay/E116","ix://agent-ix/ix-relay/E119"]
    - id: stale_age
      authority: ix://agent-ix/ix-relay/FR-1576
      starts_on: ix://agent-ix/ix-relay/E115
      expires_as: ix://agent-ix/ix-relay/m16_prune_requested
      duration_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      cancel_on: ["ix://agent-ix/ix-relay/E113","ix://agent-ix/ix-relay/E116","ix://agent-ix/ix-relay/E119","ix://agent-ix/ix-relay/E120"]
    - id: displaced_wait
      authority: ix://agent-ix/ix-relay/FR-1576
      starts_on: ix://agent-ix/ix-runtime/E066
      expires_as: ix://agent-ix/ix-relay/m16_displaced_deadline_elapsed
      duration_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      cancel_on: ["ix://agent-ix/ix-relay/E118","ix://agent-ix/ix-relay/E116","ix://agent-ix/ix-relay/E119"]
---

# [machine_m16] M16 registration operating model

[FR-1576](FR-1576.md) owns the evidence, actors, effects and clocks. The closed executable row source is [m16-operating.json](m16-operating.json). This projection does not add permissions. Every normalized variant below retains its source-row identity; input kind names are local typed inputs, and catalogue emissions retain their declared schemas.

## Properties

| Field | Type | Multiplicity | Constraints |
|---|---|---|---|
| subject | JsonObject | 1..1 | |
| revision | Integer | 1..1 | |
| event | JsonObject | 1..1 | |
| evidence | m16_evidence | 1..1 | |
| policy | m16_policy | 1..1 | |

## Property meanings

| Field | Meaning |
|---|---|
| subject | Exact issuer-qualified subject and generation |
| revision | Nonnegative expected revision |
| event | Authenticated origin and immutable original identity |
| evidence | Attributable typed source records, not self-reported guard flags |
| policy | Exact approved model, clock and provider bindings |

## Invariants

Selection evaluates all applicable guards with the FR-020 strong-Kleene truth algebra. Unknown or conflicting evidence grants no effect. All writes compare exact expected subject/address/custody revisions; original disposition, deadline and outbox survive restart. Predicate names below are the existing closed `fact` identifiers in the executable table, applied to the typed subject, input, attributable evidence and approved policy. Their meanings are the existing guard/effect contracts in FR-1576. These are predicate bindings, not caller-supplied Boolean fields. Quire carries the Filament clause text; structural validation does not evaluate or qualify its source records.

### request_guard

Source `M16-T01`, normalized variant `request`; exact source record requirements remain in [FR-1576](FR-1576.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
genuine_start(self.subject, self.event, self.evidence, self.policy) and
exact_identity(self.subject, self.event, self.evidence, self.policy) and
current_generation(self.subject, self.event, self.evidence, self.policy) and
new_request(self.subject, self.event, self.evidence, self.policy) and
verification_policy(self.subject, self.event, self.evidence, self.policy)
```

### request_invalid_guard

Source `M16-T02`, normalized variant `request_invalid`; exact source record requirements remain in [FR-1576](FR-1576.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
request_invalid(self.subject, self.event, self.evidence, self.policy)
```

### verify_guard

Source `M16-T03`, normalized variant `verify`; exact source record requirements remain in [FR-1576](FR-1576.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
topology_verified(self.subject, self.event, self.evidence, self.policy) and
current_generation(self.subject, self.event, self.evidence, self.policy) and
home_verified(self.subject, self.event, self.evidence, self.policy)
```

### verification_expired_guard

Source `M16-T04`, normalized variant `verification_expired`; exact source record requirements remain in [FR-1576](FR-1576.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
verification_deadline_current(self.subject, self.event, self.evidence, self.policy) and
deadline_elapsed(self.subject, self.event, self.evidence, self.policy)
```

### first_heartbeat_guard

Source `M16-T05`, normalized variant `first_heartbeat`; exact source record requirements remain in [FR-1576](FR-1576.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
current_generation(self.subject, self.event, self.evidence, self.policy) and
heartbeat_current(self.subject, self.event, self.evidence, self.policy) and
heartbeat_policy(self.subject, self.event, self.evidence, self.policy) and
live_admission_available(self.subject, self.event, self.evidence, self.policy)
```

### heartbeat_guard

Source `M16-T06`, normalized variant `heartbeat`; exact source record requirements remain in [FR-1576](FR-1576.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
current_generation(self.subject, self.event, self.evidence, self.policy) and
heartbeat_current(self.subject, self.event, self.evidence, self.policy) and
heartbeat_policy(self.subject, self.event, self.evidence, self.policy)
```

### topology_lost_guard

Source `M16-T07`, normalized variant `topology_lost`; exact source record requirements remain in [FR-1576](FR-1576.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
topology_loss_current(self.subject, self.event, self.evidence, self.policy)
```

### reverify_guard

Source `M16-T08`, normalized variant `reverify`; exact source record requirements remain in [FR-1576](FR-1576.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
topology_verified(self.subject, self.event, self.evidence, self.policy) and
current_generation(self.subject, self.event, self.evidence, self.policy) and
home_verified(self.subject, self.event, self.evidence, self.policy) and
live_admission_available(self.subject, self.event, self.evidence, self.policy) and
unfenced_registration(self.subject, self.event, self.evidence, self.policy) and
heartbeat_current(self.subject, self.event, self.evidence, self.policy) and
heartbeat_policy(self.subject, self.event, self.evidence, self.policy)
```

### registration_expired_guard

Source `M16-T09`, normalized variant `registration_expired`; exact source record requirements remain in [FR-1576](FR-1576.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
registration_deadline_current(self.subject, self.event, self.evidence, self.policy) and
deadline_elapsed(self.subject, self.event, self.evidence, self.policy)
```

### stale_reverify_guard

Source `M16-T10`, normalized variant `stale_reverify`; exact source record requirements remain in [FR-1576](FR-1576.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
topology_verified(self.subject, self.event, self.evidence, self.policy) and
current_generation(self.subject, self.event, self.evidence, self.policy) and
home_verified(self.subject, self.event, self.evidence, self.policy) and
same_session(self.subject, self.event, self.evidence, self.policy) and
live_admission_available(self.subject, self.event, self.evidence, self.policy) and
unfenced_registration(self.subject, self.event, self.evidence, self.policy) and
heartbeat_current(self.subject, self.event, self.evidence, self.policy) and
heartbeat_policy(self.subject, self.event, self.evidence, self.policy)
```

### move_observed_guard

Source `M16-T11`, normalized variant `move_observed`; exact source record requirements remain in [FR-1576](FR-1576.md). A missing source or policy remains unknown before any protected effect.

`same_session_moved` compares the exact current native holder's canonical address and qualified [pane locator](m16_pane_locator.md) with committed M16 State. Equal labels/address do not prevent a move when independently qualified locator ids differ. Missing old/current [pane evidence](m16_pane_evidence.md) is unknown for that same-address branch. T11 retains the prior locator and original approved deadline.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
same_session_moved(self.subject, self.event, self.evidence, self.policy) and
current_generation(self.subject, self.event, self.evidence, self.policy) and
relink_policy(self.subject, self.event, self.evidence, self.policy)
```

### relink_guard

Source `M16-T12`, normalized variant `relink`; exact source record requirements remain in [FR-1576](FR-1576.md). A missing source or policy remains unknown before any protected effect.

The same qualified location relation is rechecked against the committed old locator/revision, native generation, sole-Live address index and exact metadata at the actual CAS. T12 commits the qualified current locator with UpdatePlace, preserving original queue/generation and consuming the original relink deadline. Labels, diagnostic timestamps and stored metadata do not independently satisfy the location guard.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
topology_verified(self.subject, self.event, self.evidence, self.policy) and
same_session_moved(self.subject, self.event, self.evidence, self.policy) and
current_generation(self.subject, self.event, self.evidence, self.policy) and
live_admission_available(self.subject, self.event, self.evidence, self.policy) and
heartbeat_current(self.subject, self.event, self.evidence, self.policy) and
heartbeat_policy(self.subject, self.event, self.evidence, self.policy) and
unfenced_registration(self.subject, self.event, self.evidence, self.policy)
```

### relink_expired_guard

Source `M16-T13`, normalized variant `relink_expired`; exact source record requirements remain in [FR-1576](FR-1576.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
relink_deadline_current(self.subject, self.event, self.evidence, self.policy) and
deadline_elapsed(self.subject, self.event, self.evidence, self.policy)
```

### claim_guard

Source `M16-T14`, normalized variant `claim`; exact source record requirements remain in [FR-1576](FR-1576.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
claim_authorized(self.subject, self.event, self.evidence, self.policy) and
claim_other_session(self.subject, self.event, self.evidence, self.policy) and
claim_successor_qualified(self.subject, self.event, self.evidence, self.policy)
```

### displaced_replaced_guard

Source `M16-T15`, normalized variant `displaced_replaced`; exact source record requirements remain in [FR-1576](FR-1576.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
successor_verified(self.subject, self.event, self.evidence, self.policy) and
prior_fenced(self.subject, self.event, self.evidence, self.policy) and
replacement_intent_current(self.subject, self.event, self.evidence, self.policy)
```

### reclaim_guard

Source `M16-T16`, normalized variant `reclaim`; exact source record requirements remain in [FR-1576](FR-1576.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
claim_authorized(self.subject, self.event, self.evidence, self.policy) and
not claim_other_session(self.subject, self.event, self.evidence, self.policy) and
current_generation(self.subject, self.event, self.evidence, self.policy) and
live_admission_available(self.subject, self.event, self.evidence, self.policy) and
replacement_reclaim_authorized(self.subject, self.event, self.evidence, self.policy) and
heartbeat_current(self.subject, self.event, self.evidence, self.policy) and
heartbeat_policy(self.subject, self.event, self.evidence, self.policy) and
topology_verified(self.subject, self.event, self.evidence, self.policy) and
home_verified(self.subject, self.event, self.evidence, self.policy)
```

### displaced_ended_guard

Source `M16-T17`, normalized variant `displaced_ended`; exact source record requirements remain in [FR-1576](FR-1576.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
native_end_verified(self.subject, self.event, self.evidence, self.policy) and
displaced_deadline_current(self.subject, self.event, self.evidence, self.policy) and
deadline_elapsed(self.subject, self.event, self.evidence, self.policy) and
no_successor(self.subject, self.event, self.evidence, self.policy)
```

### replacement_observed_guard

Source `M16-T18`, normalized variant `replacement_observed`; exact source record requirements remain in [FR-1576](FR-1576.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
replacement_observation_verified(self.subject, self.event, self.evidence, self.policy) and
no_active_replacement(self.subject, self.event, self.evidence, self.policy)
```

### replace_guard

Source `M16-T18`, normalized variant `replace`; exact source record requirements remain in [FR-1576](FR-1576.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
successor_verified(self.subject, self.event, self.evidence, self.policy) and
prior_fenced(self.subject, self.event, self.evidence, self.policy) and
replacement_intent_current(self.subject, self.event, self.evidence, self.policy)
```

### retire_guard

Source `M16-T19`, normalized variant `retire`; exact source record requirements remain in [FR-1576](FR-1576.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
retirement_verified(self.subject, self.event, self.evidence, self.policy) and
replacement_retirement_finality(self.subject, self.event, self.evidence, self.policy)
```

### native_ended_guard

Source `M16-T20`, normalized variant `native_ended`; exact source record requirements remain in [FR-1576](FR-1576.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
native_end_verified(self.subject, self.event, self.evidence, self.policy) and
current_generation(self.subject, self.event, self.evidence, self.policy)
```

### prune_guard

Source `M16-T21`, normalized variant `prune`; exact source record requirements remain in [FR-1576](FR-1576.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
stale_age_elapsed(self.subject, self.event, self.evidence, self.policy) and
custody_accounted(self.subject, self.event, self.evidence, self.policy) and
replacement_obligations_final(self.subject, self.event, self.evidence, self.policy)
```

### prune_refused_guard

Source `M16-T22`, normalized variant `prune_refused`; exact source record requirements remain in [FR-1576](FR-1576.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
stale_age_elapsed(self.subject, self.event, self.evidence, self.policy) and
not custody_accounted(self.subject, self.event, self.evidence, self.policy) and
replacement_obligations_final(self.subject, self.event, self.evidence, self.policy)
```

### request_duplicate_guard

Source `M16-T23`, normalized variant `request_duplicate`; exact source record requirements remain in [FR-1576](FR-1576.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
same_business_request(self.subject, self.event, self.evidence, self.policy)
```

### stale_evidence_guard

Source `M16-T24`, normalized variant `stale_evidence`; exact source record requirements remain in [FR-1576](FR-1576.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
old_generation(self.subject, self.event, self.evidence, self.policy)
```

### replacement_cancel_authorized_guard

Source `M16-T18`, normalized variant `replacement_cancel_authorized`; exact source record requirements remain in [FR-1576](FR-1576.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
claim_authorized(self.subject, self.event, self.evidence, self.policy) and
replacement_cancellation_verified(self.subject, self.event, self.evidence, self.policy)
```

### replacement_reverified_guard

Source `M16-T08`, normalized variant `replacement_reverified`; exact source record requirements remain in [FR-1576](FR-1576.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
topology_verified(self.subject, self.event, self.evidence, self.policy) and
current_generation(self.subject, self.event, self.evidence, self.policy) and
home_verified(self.subject, self.event, self.evidence, self.policy) and
replacement_reclaim_authorized(self.subject, self.event, self.evidence, self.policy) and
live_admission_available(self.subject, self.event, self.evidence, self.policy) and
heartbeat_current(self.subject, self.event, self.evidence, self.policy) and
heartbeat_policy(self.subject, self.event, self.evidence, self.policy)
```

### stale_replacement_reverified_guard

Source `M16-T10`, normalized variant `stale_replacement_reverified`; exact source record requirements remain in [FR-1576](FR-1576.md). A missing source or policy remains unknown before any protected effect.

```filament
actor_authorized(self.subject, self.event, self.evidence, self.policy) and
topology_verified(self.subject, self.event, self.evidence, self.policy) and
current_generation(self.subject, self.event, self.evidence, self.policy) and
home_verified(self.subject, self.event, self.evidence, self.policy) and
same_session(self.subject, self.event, self.evidence, self.policy) and
replacement_reclaim_authorized(self.subject, self.event, self.evidence, self.policy) and
live_admission_available(self.subject, self.event, self.evidence, self.policy) and
heartbeat_current(self.subject, self.event, self.evidence, self.policy) and
heartbeat_policy(self.subject, self.event, self.evidence, self.policy)
```

## Replacement producer binding

T18's replacement_observed variant produces the exact fence/admission hold before successor T05 can become Live. Final T18/T15 consume actual successor Live and the same intent/fence; cancellation and original revalidation preserve the address reservation until atomic safe admission. FR-1576 defines the complete original-intent and negative/recovery contract.

## Operations

Each operation below is one existing runtime row expanded for its declared source state, input kind and actor. Expansion adds no source row, guard, effect or permission. The source/variant identity remains explicit; the row's target and guard are unchanged.

### request__absent__registration_requested__native_hook

Source `M16-T01`, variant `request`. From `absent`; input `registration_requested`; actor `native_hook`; target `pending`. Exact permitted effects: `persist_request`, `start_verification_deadline`. Catalogue emissions: none.

Pre: request_guard

### request__absent__registration_requested__launcher

Source `M16-T01`, variant `request`. From `absent`; input `registration_requested`; actor `launcher`; target `pending`. Exact permitted effects: `persist_request`, `start_verification_deadline`. Catalogue emissions: none.

Pre: request_guard

### request__absent__policy_resolved__native_hook

Source `M16-T01`, variant `request`. From `absent`; input `policy_resolved`; actor `native_hook`; target `pending`. Exact permitted effects: `persist_request`, `start_verification_deadline`. Catalogue emissions: none.

Pre: request_guard

### request__absent__policy_resolved__launcher

Source `M16-T01`, variant `request`. From `absent`; input `policy_resolved`; actor `launcher`; target `pending`. Exact permitted effects: `persist_request`, `start_verification_deadline`. Catalogue emissions: none.

Pre: request_guard

### request_invalid__absent__registration_requested__native_hook

Source `M16-T02`, variant `request_invalid`. From `absent`; input `registration_requested`; actor `native_hook`; target `absent`. Exact permitted effects: `refuse_request`. Catalogue emissions: none.

Pre: request_invalid_guard

### request_invalid__absent__registration_requested__launcher

Source `M16-T02`, variant `request_invalid`. From `absent`; input `registration_requested`; actor `launcher`; target `absent`. Exact permitted effects: `refuse_request`. Catalogue emissions: none.

Pre: request_invalid_guard

### verify__pending__registration_verified__watcher

Source `M16-T03`, variant `verify`. From `pending`; input `registration_verified`; actor `watcher`; target `verified`. Exact permitted effects: `bind_registration`, `cancel_verification_deadline`. Catalogue emissions: `registration_verified`.

Pre: verify_guard

### verification_expired__pending__verification_deadline_elapsed__clock

Source `M16-T04`, variant `verification_expired`. From `pending`; input `verification_deadline_elapsed`; actor `clock`; target `pruned`. Exact permitted effects: `remove_request`, `consume_deadline`. Catalogue emissions: `registration_pruned`.

Pre: verification_expired_guard

### first_heartbeat__verified__registration_renewed__watcher

Source `M16-T05`, variant `first_heartbeat`. From `verified`; input `registration_renewed`; actor `watcher`; target `live`. Exact permitted effects: `admit_live`, `renew_registration_lease`, `mark_publication_dirty`. Catalogue emissions: none.

Pre: first_heartbeat_guard

### first_heartbeat__verified__registration_renewed__native_owner

Source `M16-T05`, variant `first_heartbeat`. From `verified`; input `registration_renewed`; actor `native_owner`; target `live`. Exact permitted effects: `admit_live`, `renew_registration_lease`, `mark_publication_dirty`. Catalogue emissions: none.

Pre: first_heartbeat_guard

### first_heartbeat__verified__native_session_started__watcher

Source `M16-T05`, variant `first_heartbeat`. From `verified`; input `native_session_started`; actor `watcher`; target `live`. Exact permitted effects: `admit_live`, `renew_registration_lease`, `mark_publication_dirty`. Catalogue emissions: none.

Pre: first_heartbeat_guard

### first_heartbeat__verified__native_session_started__native_owner

Source `M16-T05`, variant `first_heartbeat`. From `verified`; input `native_session_started`; actor `native_owner`; target `live`. Exact permitted effects: `admit_live`, `renew_registration_lease`, `mark_publication_dirty`. Catalogue emissions: none.

Pre: first_heartbeat_guard

### heartbeat__live__registration_renewed__watcher

Source `M16-T06`, variant `heartbeat`. From `live`; input `registration_renewed`; actor `watcher`; target `live`. Exact permitted effects: `renew_registration_lease`. Catalogue emissions: none.

Pre: heartbeat_guard

### topology_lost__live__directory_refresh_failed__watcher

Source `M16-T07`, variant `topology_lost`. From `live`; input `directory_refresh_failed`; actor `watcher`; target `unverified`. Exact permitted effects: `hold_new_attempts`. Catalogue emissions: none.

Pre: topology_lost_guard

### topology_lost__live__directory_refresh_failed__clock

Source `M16-T07`, variant `topology_lost`. From `live`; input `directory_refresh_failed`; actor `clock`; target `unverified`. Exact permitted effects: `hold_new_attempts`. Catalogue emissions: none.

Pre: topology_lost_guard

### topology_lost__live__publication_deadline_elapsed__watcher

Source `M16-T07`, variant `topology_lost`. From `live`; input `publication_deadline_elapsed`; actor `watcher`; target `unverified`. Exact permitted effects: `hold_new_attempts`. Catalogue emissions: none.

Pre: topology_lost_guard

### topology_lost__live__publication_deadline_elapsed__clock

Source `M16-T07`, variant `topology_lost`. From `live`; input `publication_deadline_elapsed`; actor `clock`; target `unverified`. Exact permitted effects: `hold_new_attempts`. Catalogue emissions: none.

Pre: topology_lost_guard

### reverify__unverified__registration_verified__watcher

Source `M16-T08`, variant `reverify`. From `unverified`; input `registration_verified`; actor `watcher`; target `live`. Exact permitted effects: `admit_live`, `renew_registration_lease`. Catalogue emissions: `registration_verified`.

Pre: reverify_guard

### registration_expired__live__registration_deadline_elapsed__clock

Source `M16-T09`, variant `registration_expired`. From `live`; input `registration_deadline_elapsed`; actor `clock`; target `stale`. Exact permitted effects: `hold_new_attempts`, `request_open_custody_recovery`, `start_stale_age`. Catalogue emissions: `registration_expired`.

Pre: registration_expired_guard

### registration_expired__unverified__registration_deadline_elapsed__clock

Source `M16-T09`, variant `registration_expired`. From `unverified`; input `registration_deadline_elapsed`; actor `clock`; target `stale`. Exact permitted effects: `hold_new_attempts`, `request_open_custody_recovery`, `start_stale_age`. Catalogue emissions: `registration_expired`.

Pre: registration_expired_guard

### stale_reverify__stale__registration_verified__watcher

Source `M16-T10`, variant `stale_reverify`. From `stale`; input `registration_verified`; actor `watcher`; target `live`. Exact permitted effects: `admit_live`, `renew_registration_lease`. Catalogue emissions: `registration_verified`.

Pre: stale_reverify_guard

### move_observed__live__directory_published__watcher

Source `M16-T11`, variant `move_observed`. From `live`; input `directory_published`; actor `watcher`; target `relinking`. Exact permitted effects: `hold_new_attempts`, `start_relink_deadline`. Catalogue emissions: none.

Pre: move_observed_guard

### relink__relinking__registration_relinked__watcher

Source `M16-T12`, variant `relink`. From `relinking`; input `registration_relinked`; actor `watcher`; target `live`. Exact permitted effects: `update_place`, `cancel_relink_deadline`, `admit_live`, `renew_registration_lease`. Catalogue emissions: `registration_relinked`.

Pre: relink_guard

### relink_expired__relinking__relink_deadline_elapsed__clock

Source `M16-T13`, variant `relink_expired`. From `relinking`; input `relink_deadline_elapsed`; actor `clock`; target `unverified`. Exact permitted effects: `hold_new_attempts`, `consume_deadline`. Catalogue emissions: none.

Pre: relink_expired_guard

### claim__live__registration_claimed__operator

Source `M16-T14`, variant `claim`. From `live`; input `registration_claimed`; actor `operator`; target `displaced`. Exact permitted effects: `fence_generation`, `reserve_replacement_admission`, `hold_new_attempts`, `request_open_custody_recovery`. Catalogue emissions: `registration_claimed`.

Pre: claim_guard

### displaced_replaced__displaced__registration_replaced__watcher

Source `M16-T15`, variant `displaced_replaced`. From `displaced`; input `registration_replaced`; actor `watcher`; target `replaced`. Exact permitted effects: `fence_generation`, `cancel_registration_deadlines`, `request_successor_custody`, `complete_replacement_intent`. Catalogue emissions: `registration_replaced`.

Pre: displaced_replaced_guard

### reclaim__displaced__registration_claimed__operator

Source `M16-T16`, variant `reclaim`. From `displaced`; input `registration_claimed`; actor `operator`; target `live`. Exact permitted effects: `remove_fence`, `admit_live`, `renew_registration_lease`, `finish_replacement_cancellation`. Catalogue emissions: `registration_claimed`.

Pre: reclaim_guard

### displaced_ended__displaced__displaced_deadline_elapsed__clock

Source `M16-T17`, variant `displaced_ended`. From `displaced`; input `displaced_deadline_elapsed`; actor `clock`; target `stale`. Exact permitted effects: `hold_new_attempts`, `request_open_custody_recovery`, `start_stale_age`. Catalogue emissions: `registration_expired`.

Pre: displaced_ended_guard

### replacement_observed__live__replacement_observed__watcher

Source `M16-T18`, variant `replacement_observed`. From `live`; input `replacement_observed`; actor `watcher`; target `unverified`. Exact permitted effects: `fence_generation`, `hold_new_attempts`, `reserve_replacement_admission`, `cancel_relink_deadline`. Catalogue emissions: none.

Pre: replacement_observed_guard

### replacement_observed__verified__replacement_observed__watcher

Source `M16-T18`, variant `replacement_observed`. From `verified`; input `replacement_observed`; actor `watcher`; target `unverified`. Exact permitted effects: `fence_generation`, `hold_new_attempts`, `reserve_replacement_admission`, `cancel_relink_deadline`. Catalogue emissions: none.

Pre: replacement_observed_guard

### replacement_observed__unverified__replacement_observed__watcher

Source `M16-T18`, variant `replacement_observed`. From `unverified`; input `replacement_observed`; actor `watcher`; target `unverified`. Exact permitted effects: `fence_generation`, `hold_new_attempts`, `reserve_replacement_admission`, `cancel_relink_deadline`. Catalogue emissions: none.

Pre: replacement_observed_guard

### replacement_observed__relinking__replacement_observed__watcher

Source `M16-T18`, variant `replacement_observed`. From `relinking`; input `replacement_observed`; actor `watcher`; target `unverified`. Exact permitted effects: `fence_generation`, `hold_new_attempts`, `reserve_replacement_admission`, `cancel_relink_deadline`. Catalogue emissions: none.

Pre: replacement_observed_guard

### replacement_observed__stale__replacement_observed__watcher

Source `M16-T18`, variant `replacement_observed`. From `stale`; input `replacement_observed`; actor `watcher`; target `unverified`. Exact permitted effects: `fence_generation`, `hold_new_attempts`, `reserve_replacement_admission`, `cancel_relink_deadline`. Catalogue emissions: none.

Pre: replacement_observed_guard

### replace__unverified__registration_replaced__watcher

Source `M16-T18`, variant `replace`. From `unverified`; input `registration_replaced`; actor `watcher`; target `replaced`. Exact permitted effects: `fence_generation`, `cancel_registration_deadlines`, `request_successor_custody`, `complete_replacement_intent`. Catalogue emissions: `registration_replaced`.

Pre: replace_guard

### replace__stale__registration_replaced__watcher

Source `M16-T18`, variant `replace`. From `stale`; input `registration_replaced`; actor `watcher`; target `replaced`. Exact permitted effects: `fence_generation`, `cancel_registration_deadlines`, `request_successor_custody`, `complete_replacement_intent`. Catalogue emissions: `registration_replaced`.

Pre: replace_guard

### retire__live__registration_retired__watcher

Source `M16-T19`, variant `retire`. From `live`; input `registration_retired`; actor `watcher`; target `retired`. Exact permitted effects: `fence_generation`, `finalize_replacement_admission`, `cancel_registration_deadlines`, `request_retired_custody`. Catalogue emissions: `registration_retired`.

Pre: retire_guard

### retire__live__registration_retired__launcher

Source `M16-T19`, variant `retire`. From `live`; input `registration_retired`; actor `launcher`; target `retired`. Exact permitted effects: `fence_generation`, `finalize_replacement_admission`, `cancel_registration_deadlines`, `request_retired_custody`. Catalogue emissions: `registration_retired`.

Pre: retire_guard

### retire__unverified__registration_retired__watcher

Source `M16-T19`, variant `retire`. From `unverified`; input `registration_retired`; actor `watcher`; target `retired`. Exact permitted effects: `fence_generation`, `finalize_replacement_admission`, `cancel_registration_deadlines`, `request_retired_custody`. Catalogue emissions: `registration_retired`.

Pre: retire_guard

### retire__unverified__registration_retired__launcher

Source `M16-T19`, variant `retire`. From `unverified`; input `registration_retired`; actor `launcher`; target `retired`. Exact permitted effects: `fence_generation`, `finalize_replacement_admission`, `cancel_registration_deadlines`, `request_retired_custody`. Catalogue emissions: `registration_retired`.

Pre: retire_guard

### retire__stale__registration_retired__watcher

Source `M16-T19`, variant `retire`. From `stale`; input `registration_retired`; actor `watcher`; target `retired`. Exact permitted effects: `fence_generation`, `finalize_replacement_admission`, `cancel_registration_deadlines`, `request_retired_custody`. Catalogue emissions: `registration_retired`.

Pre: retire_guard

### retire__stale__registration_retired__launcher

Source `M16-T19`, variant `retire`. From `stale`; input `registration_retired`; actor `launcher`; target `retired`. Exact permitted effects: `fence_generation`, `finalize_replacement_admission`, `cancel_registration_deadlines`, `request_retired_custody`. Catalogue emissions: `registration_retired`.

Pre: retire_guard

### retire__displaced__registration_retired__watcher

Source `M16-T19`, variant `retire`. From `displaced`; input `registration_retired`; actor `watcher`; target `retired`. Exact permitted effects: `fence_generation`, `finalize_replacement_admission`, `cancel_registration_deadlines`, `request_retired_custody`. Catalogue emissions: `registration_retired`.

Pre: retire_guard

### retire__displaced__registration_retired__launcher

Source `M16-T19`, variant `retire`. From `displaced`; input `registration_retired`; actor `launcher`; target `retired`. Exact permitted effects: `fence_generation`, `finalize_replacement_admission`, `cancel_registration_deadlines`, `request_retired_custody`. Catalogue emissions: `registration_retired`.

Pre: retire_guard

### native_ended__live__native_session_ended__native_owner

Source `M16-T20`, variant `native_ended`. From `live`; input `native_session_ended`; actor `native_owner`; target `unverified`. Exact permitted effects: `hold_new_attempts`. Catalogue emissions: none.

Pre: native_ended_guard

### prune__stale__prune_requested__retention

Source `M16-T21`, variant `prune`. From `stale`; input `prune_requested`; actor `retention`; target `pruned`. Exact permitted effects: `remove_binding`. Catalogue emissions: `registration_pruned`.

Pre: prune_guard

### prune_refused__stale__prune_requested__retention

Source `M16-T22`, variant `prune_refused`. From `stale`; input `prune_requested`; actor `retention`; target `stale`. Exact permitted effects: `refuse_custody`. Catalogue emissions: none.

Pre: prune_refused_guard

### request_duplicate__pending__registration_requested__native_hook

Source `M16-T23`, variant `request_duplicate`. From `pending`; input `registration_requested`; actor `native_hook`; target `pending`. Exact permitted effects: `return_original_disposition`. Catalogue emissions: none.

Pre: request_duplicate_guard

### request_duplicate__pending__registration_requested__launcher

Source `M16-T23`, variant `request_duplicate`. From `pending`; input `registration_requested`; actor `launcher`; target `pending`. Exact permitted effects: `return_original_disposition`. Catalogue emissions: none.

Pre: request_duplicate_guard

### request_duplicate__verified__registration_requested__native_hook

Source `M16-T23`, variant `request_duplicate`. From `verified`; input `registration_requested`; actor `native_hook`; target `verified`. Exact permitted effects: `return_original_disposition`. Catalogue emissions: none.

Pre: request_duplicate_guard

### request_duplicate__verified__registration_requested__launcher

Source `M16-T23`, variant `request_duplicate`. From `verified`; input `registration_requested`; actor `launcher`; target `verified`. Exact permitted effects: `return_original_disposition`. Catalogue emissions: none.

Pre: request_duplicate_guard

### request_duplicate__live__registration_requested__native_hook

Source `M16-T23`, variant `request_duplicate`. From `live`; input `registration_requested`; actor `native_hook`; target `live`. Exact permitted effects: `return_original_disposition`. Catalogue emissions: none.

Pre: request_duplicate_guard

### request_duplicate__live__registration_requested__launcher

Source `M16-T23`, variant `request_duplicate`. From `live`; input `registration_requested`; actor `launcher`; target `live`. Exact permitted effects: `return_original_disposition`. Catalogue emissions: none.

Pre: request_duplicate_guard

### request_duplicate__unverified__registration_requested__native_hook

Source `M16-T23`, variant `request_duplicate`. From `unverified`; input `registration_requested`; actor `native_hook`; target `unverified`. Exact permitted effects: `return_original_disposition`. Catalogue emissions: none.

Pre: request_duplicate_guard

### request_duplicate__unverified__registration_requested__launcher

Source `M16-T23`, variant `request_duplicate`. From `unverified`; input `registration_requested`; actor `launcher`; target `unverified`. Exact permitted effects: `return_original_disposition`. Catalogue emissions: none.

Pre: request_duplicate_guard

### request_duplicate__stale__registration_requested__native_hook

Source `M16-T23`, variant `request_duplicate`. From `stale`; input `registration_requested`; actor `native_hook`; target `stale`. Exact permitted effects: `return_original_disposition`. Catalogue emissions: none.

Pre: request_duplicate_guard

### request_duplicate__stale__registration_requested__launcher

Source `M16-T23`, variant `request_duplicate`. From `stale`; input `registration_requested`; actor `launcher`; target `stale`. Exact permitted effects: `return_original_disposition`. Catalogue emissions: none.

Pre: request_duplicate_guard

### request_duplicate__relinking__registration_requested__native_hook

Source `M16-T23`, variant `request_duplicate`. From `relinking`; input `registration_requested`; actor `native_hook`; target `relinking`. Exact permitted effects: `return_original_disposition`. Catalogue emissions: none.

Pre: request_duplicate_guard

### request_duplicate__relinking__registration_requested__launcher

Source `M16-T23`, variant `request_duplicate`. From `relinking`; input `registration_requested`; actor `launcher`; target `relinking`. Exact permitted effects: `return_original_disposition`. Catalogue emissions: none.

Pre: request_duplicate_guard

### request_duplicate__displaced__registration_requested__native_hook

Source `M16-T23`, variant `request_duplicate`. From `displaced`; input `registration_requested`; actor `native_hook`; target `displaced`. Exact permitted effects: `return_original_disposition`. Catalogue emissions: none.

Pre: request_duplicate_guard

### request_duplicate__displaced__registration_requested__launcher

Source `M16-T23`, variant `request_duplicate`. From `displaced`; input `registration_requested`; actor `launcher`; target `displaced`. Exact permitted effects: `return_original_disposition`. Catalogue emissions: none.

Pre: request_duplicate_guard

### stale_evidence__absent__registration_verified__watcher

Source `M16-T24`, variant `stale_evidence`. From `absent`; input `registration_verified`; actor `watcher`; target `absent`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__absent__registration_renewed__watcher

Source `M16-T24`, variant `stale_evidence`. From `absent`; input `registration_renewed`; actor `watcher`; target `absent`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__absent__registration_relinked__watcher

Source `M16-T24`, variant `stale_evidence`. From `absent`; input `registration_relinked`; actor `watcher`; target `absent`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__pending__registration_verified__watcher

Source `M16-T24`, variant `stale_evidence`. From `pending`; input `registration_verified`; actor `watcher`; target `pending`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__pending__registration_renewed__watcher

Source `M16-T24`, variant `stale_evidence`. From `pending`; input `registration_renewed`; actor `watcher`; target `pending`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__pending__registration_relinked__watcher

Source `M16-T24`, variant `stale_evidence`. From `pending`; input `registration_relinked`; actor `watcher`; target `pending`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__verified__registration_verified__watcher

Source `M16-T24`, variant `stale_evidence`. From `verified`; input `registration_verified`; actor `watcher`; target `verified`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__verified__registration_renewed__watcher

Source `M16-T24`, variant `stale_evidence`. From `verified`; input `registration_renewed`; actor `watcher`; target `verified`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__verified__registration_relinked__watcher

Source `M16-T24`, variant `stale_evidence`. From `verified`; input `registration_relinked`; actor `watcher`; target `verified`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__live__registration_verified__watcher

Source `M16-T24`, variant `stale_evidence`. From `live`; input `registration_verified`; actor `watcher`; target `live`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__live__registration_renewed__watcher

Source `M16-T24`, variant `stale_evidence`. From `live`; input `registration_renewed`; actor `watcher`; target `live`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__live__registration_relinked__watcher

Source `M16-T24`, variant `stale_evidence`. From `live`; input `registration_relinked`; actor `watcher`; target `live`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__unverified__registration_verified__watcher

Source `M16-T24`, variant `stale_evidence`. From `unverified`; input `registration_verified`; actor `watcher`; target `unverified`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__unverified__registration_renewed__watcher

Source `M16-T24`, variant `stale_evidence`. From `unverified`; input `registration_renewed`; actor `watcher`; target `unverified`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__unverified__registration_relinked__watcher

Source `M16-T24`, variant `stale_evidence`. From `unverified`; input `registration_relinked`; actor `watcher`; target `unverified`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__stale__registration_verified__watcher

Source `M16-T24`, variant `stale_evidence`. From `stale`; input `registration_verified`; actor `watcher`; target `stale`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__stale__registration_renewed__watcher

Source `M16-T24`, variant `stale_evidence`. From `stale`; input `registration_renewed`; actor `watcher`; target `stale`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__stale__registration_relinked__watcher

Source `M16-T24`, variant `stale_evidence`. From `stale`; input `registration_relinked`; actor `watcher`; target `stale`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__relinking__registration_verified__watcher

Source `M16-T24`, variant `stale_evidence`. From `relinking`; input `registration_verified`; actor `watcher`; target `relinking`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__relinking__registration_renewed__watcher

Source `M16-T24`, variant `stale_evidence`. From `relinking`; input `registration_renewed`; actor `watcher`; target `relinking`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__relinking__registration_relinked__watcher

Source `M16-T24`, variant `stale_evidence`. From `relinking`; input `registration_relinked`; actor `watcher`; target `relinking`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__displaced__registration_verified__watcher

Source `M16-T24`, variant `stale_evidence`. From `displaced`; input `registration_verified`; actor `watcher`; target `displaced`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__displaced__registration_renewed__watcher

Source `M16-T24`, variant `stale_evidence`. From `displaced`; input `registration_renewed`; actor `watcher`; target `displaced`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__displaced__registration_relinked__watcher

Source `M16-T24`, variant `stale_evidence`. From `displaced`; input `registration_relinked`; actor `watcher`; target `displaced`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__replaced__registration_verified__watcher

Source `M16-T24`, variant `stale_evidence`. From `replaced`; input `registration_verified`; actor `watcher`; target `replaced`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__replaced__registration_renewed__watcher

Source `M16-T24`, variant `stale_evidence`. From `replaced`; input `registration_renewed`; actor `watcher`; target `replaced`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__replaced__registration_relinked__watcher

Source `M16-T24`, variant `stale_evidence`. From `replaced`; input `registration_relinked`; actor `watcher`; target `replaced`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__retired__registration_verified__watcher

Source `M16-T24`, variant `stale_evidence`. From `retired`; input `registration_verified`; actor `watcher`; target `retired`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__retired__registration_renewed__watcher

Source `M16-T24`, variant `stale_evidence`. From `retired`; input `registration_renewed`; actor `watcher`; target `retired`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__retired__registration_relinked__watcher

Source `M16-T24`, variant `stale_evidence`. From `retired`; input `registration_relinked`; actor `watcher`; target `retired`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__pruned__registration_verified__watcher

Source `M16-T24`, variant `stale_evidence`. From `pruned`; input `registration_verified`; actor `watcher`; target `pruned`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__pruned__registration_renewed__watcher

Source `M16-T24`, variant `stale_evidence`. From `pruned`; input `registration_renewed`; actor `watcher`; target `pruned`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### stale_evidence__pruned__registration_relinked__watcher

Source `M16-T24`, variant `stale_evidence`. From `pruned`; input `registration_relinked`; actor `watcher`; target `pruned`. Exact permitted effects: none. Catalogue emissions: none.

Pre: stale_evidence_guard

### replacement_cancel_authorized__unverified__replacement_cancelled__operator

Source `M16-T18`, variant `replacement_cancel_authorized`. From `unverified`; input `replacement_cancelled`; actor `operator`; target `unverified`. Exact permitted effects: `cancel_replacement_admission`. Catalogue emissions: none.

Pre: replacement_cancel_authorized_guard

### replacement_cancel_authorized__stale__replacement_cancelled__operator

Source `M16-T18`, variant `replacement_cancel_authorized`. From `stale`; input `replacement_cancelled`; actor `operator`; target `stale`. Exact permitted effects: `cancel_replacement_admission`. Catalogue emissions: none.

Pre: replacement_cancel_authorized_guard

### replacement_cancel_authorized__displaced__replacement_cancelled__operator

Source `M16-T18`, variant `replacement_cancel_authorized`. From `displaced`; input `replacement_cancelled`; actor `operator`; target `displaced`. Exact permitted effects: `cancel_replacement_admission`. Catalogue emissions: none.

Pre: replacement_cancel_authorized_guard

### replacement_reverified__unverified__registration_verified__watcher

Source `M16-T08`, variant `replacement_reverified`. From `unverified`; input `registration_verified`; actor `watcher`; target `live`. Exact permitted effects: `remove_fence`, `admit_live`, `renew_registration_lease`, `finish_replacement_cancellation`. Catalogue emissions: `registration_verified`.

Pre: replacement_reverified_guard

### stale_replacement_reverified__stale__registration_verified__watcher

Source `M16-T10`, variant `stale_replacement_reverified`. From `stale`; input `registration_verified`; actor `watcher`; target `live`. Exact permitted effects: `remove_fence`, `admit_live`, `renew_registration_lease`, `finish_replacement_cancellation`. Catalogue emissions: `registration_verified`.

Pre: stale_replacement_reverified_guard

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
| absent | pending | request__absent__registration_requested__native_hook | request_guard |  |
| absent | pending | request__absent__registration_requested__launcher | request_guard |  |
| absent | pending | request__absent__policy_resolved__native_hook | request_guard |  |
| absent | pending | request__absent__policy_resolved__launcher | request_guard |  |
| absent | absent | request_invalid__absent__registration_requested__native_hook | request_invalid_guard |  |
| absent | absent | request_invalid__absent__registration_requested__launcher | request_invalid_guard |  |
| pending | verified | verify__pending__registration_verified__watcher | verify_guard | E113 |
| pending | pruned | verification_expired__pending__verification_deadline_elapsed__clock | verification_expired_guard | E120 |
| verified | live | first_heartbeat__verified__registration_renewed__watcher | first_heartbeat_guard |  |
| verified | live | first_heartbeat__verified__registration_renewed__native_owner | first_heartbeat_guard |  |
| verified | live | first_heartbeat__verified__native_session_started__watcher | first_heartbeat_guard |  |
| verified | live | first_heartbeat__verified__native_session_started__native_owner | first_heartbeat_guard |  |
| live | live | heartbeat__live__registration_renewed__watcher | heartbeat_guard |  |
| live | unverified | topology_lost__live__directory_refresh_failed__watcher | topology_lost_guard |  |
| live | unverified | topology_lost__live__directory_refresh_failed__clock | topology_lost_guard |  |
| live | unverified | topology_lost__live__publication_deadline_elapsed__watcher | topology_lost_guard |  |
| live | unverified | topology_lost__live__publication_deadline_elapsed__clock | topology_lost_guard |  |
| unverified | live | reverify__unverified__registration_verified__watcher | reverify_guard | E113 |
| live | stale | registration_expired__live__registration_deadline_elapsed__clock | registration_expired_guard | E115 |
| unverified | stale | registration_expired__unverified__registration_deadline_elapsed__clock | registration_expired_guard | E115 |
| stale | live | stale_reverify__stale__registration_verified__watcher | stale_reverify_guard | E113 |
| live | relinking | move_observed__live__directory_published__watcher | move_observed_guard |  |
| relinking | live | relink__relinking__registration_relinked__watcher | relink_guard | E117 |
| relinking | unverified | relink_expired__relinking__relink_deadline_elapsed__clock | relink_expired_guard |  |
| live | displaced | claim__live__registration_claimed__operator | claim_guard | E118 |
| displaced | replaced | displaced_replaced__displaced__registration_replaced__watcher | displaced_replaced_guard | E116 |
| displaced | live | reclaim__displaced__registration_claimed__operator | reclaim_guard | E118 |
| displaced | stale | displaced_ended__displaced__displaced_deadline_elapsed__clock | displaced_ended_guard | E115 |
| live | unverified | replacement_observed__live__replacement_observed__watcher | replacement_observed_guard |  |
| verified | unverified | replacement_observed__verified__replacement_observed__watcher | replacement_observed_guard |  |
| unverified | unverified | replacement_observed__unverified__replacement_observed__watcher | replacement_observed_guard |  |
| relinking | unverified | replacement_observed__relinking__replacement_observed__watcher | replacement_observed_guard |  |
| stale | unverified | replacement_observed__stale__replacement_observed__watcher | replacement_observed_guard |  |
| unverified | replaced | replace__unverified__registration_replaced__watcher | replace_guard | E116 |
| stale | replaced | replace__stale__registration_replaced__watcher | replace_guard | E116 |
| live | retired | retire__live__registration_retired__watcher | retire_guard | E119 |
| live | retired | retire__live__registration_retired__launcher | retire_guard | E119 |
| unverified | retired | retire__unverified__registration_retired__watcher | retire_guard | E119 |
| unverified | retired | retire__unverified__registration_retired__launcher | retire_guard | E119 |
| stale | retired | retire__stale__registration_retired__watcher | retire_guard | E119 |
| stale | retired | retire__stale__registration_retired__launcher | retire_guard | E119 |
| displaced | retired | retire__displaced__registration_retired__watcher | retire_guard | E119 |
| displaced | retired | retire__displaced__registration_retired__launcher | retire_guard | E119 |
| live | unverified | native_ended__live__native_session_ended__native_owner | native_ended_guard |  |
| stale | pruned | prune__stale__prune_requested__retention | prune_guard | E120 |
| stale | stale | prune_refused__stale__prune_requested__retention | prune_refused_guard |  |
| pending | pending | request_duplicate__pending__registration_requested__native_hook | request_duplicate_guard |  |
| pending | pending | request_duplicate__pending__registration_requested__launcher | request_duplicate_guard |  |
| verified | verified | request_duplicate__verified__registration_requested__native_hook | request_duplicate_guard |  |
| verified | verified | request_duplicate__verified__registration_requested__launcher | request_duplicate_guard |  |
| live | live | request_duplicate__live__registration_requested__native_hook | request_duplicate_guard |  |
| live | live | request_duplicate__live__registration_requested__launcher | request_duplicate_guard |  |
| unverified | unverified | request_duplicate__unverified__registration_requested__native_hook | request_duplicate_guard |  |
| unverified | unverified | request_duplicate__unverified__registration_requested__launcher | request_duplicate_guard |  |
| stale | stale | request_duplicate__stale__registration_requested__native_hook | request_duplicate_guard |  |
| stale | stale | request_duplicate__stale__registration_requested__launcher | request_duplicate_guard |  |
| relinking | relinking | request_duplicate__relinking__registration_requested__native_hook | request_duplicate_guard |  |
| relinking | relinking | request_duplicate__relinking__registration_requested__launcher | request_duplicate_guard |  |
| displaced | displaced | request_duplicate__displaced__registration_requested__native_hook | request_duplicate_guard |  |
| displaced | displaced | request_duplicate__displaced__registration_requested__launcher | request_duplicate_guard |  |
| absent | absent | stale_evidence__absent__registration_verified__watcher | stale_evidence_guard |  |
| absent | absent | stale_evidence__absent__registration_renewed__watcher | stale_evidence_guard |  |
| absent | absent | stale_evidence__absent__registration_relinked__watcher | stale_evidence_guard |  |
| pending | pending | stale_evidence__pending__registration_verified__watcher | stale_evidence_guard |  |
| pending | pending | stale_evidence__pending__registration_renewed__watcher | stale_evidence_guard |  |
| pending | pending | stale_evidence__pending__registration_relinked__watcher | stale_evidence_guard |  |
| verified | verified | stale_evidence__verified__registration_verified__watcher | stale_evidence_guard |  |
| verified | verified | stale_evidence__verified__registration_renewed__watcher | stale_evidence_guard |  |
| verified | verified | stale_evidence__verified__registration_relinked__watcher | stale_evidence_guard |  |
| live | live | stale_evidence__live__registration_verified__watcher | stale_evidence_guard |  |
| live | live | stale_evidence__live__registration_renewed__watcher | stale_evidence_guard |  |
| live | live | stale_evidence__live__registration_relinked__watcher | stale_evidence_guard |  |
| unverified | unverified | stale_evidence__unverified__registration_verified__watcher | stale_evidence_guard |  |
| unverified | unverified | stale_evidence__unverified__registration_renewed__watcher | stale_evidence_guard |  |
| unverified | unverified | stale_evidence__unverified__registration_relinked__watcher | stale_evidence_guard |  |
| stale | stale | stale_evidence__stale__registration_verified__watcher | stale_evidence_guard |  |
| stale | stale | stale_evidence__stale__registration_renewed__watcher | stale_evidence_guard |  |
| stale | stale | stale_evidence__stale__registration_relinked__watcher | stale_evidence_guard |  |
| relinking | relinking | stale_evidence__relinking__registration_verified__watcher | stale_evidence_guard |  |
| relinking | relinking | stale_evidence__relinking__registration_renewed__watcher | stale_evidence_guard |  |
| relinking | relinking | stale_evidence__relinking__registration_relinked__watcher | stale_evidence_guard |  |
| displaced | displaced | stale_evidence__displaced__registration_verified__watcher | stale_evidence_guard |  |
| displaced | displaced | stale_evidence__displaced__registration_renewed__watcher | stale_evidence_guard |  |
| displaced | displaced | stale_evidence__displaced__registration_relinked__watcher | stale_evidence_guard |  |
| replaced | replaced | stale_evidence__replaced__registration_verified__watcher | stale_evidence_guard |  |
| replaced | replaced | stale_evidence__replaced__registration_renewed__watcher | stale_evidence_guard |  |
| replaced | replaced | stale_evidence__replaced__registration_relinked__watcher | stale_evidence_guard |  |
| retired | retired | stale_evidence__retired__registration_verified__watcher | stale_evidence_guard |  |
| retired | retired | stale_evidence__retired__registration_renewed__watcher | stale_evidence_guard |  |
| retired | retired | stale_evidence__retired__registration_relinked__watcher | stale_evidence_guard |  |
| pruned | pruned | stale_evidence__pruned__registration_verified__watcher | stale_evidence_guard |  |
| pruned | pruned | stale_evidence__pruned__registration_renewed__watcher | stale_evidence_guard |  |
| pruned | pruned | stale_evidence__pruned__registration_relinked__watcher | stale_evidence_guard |  |
| unverified | unverified | replacement_cancel_authorized__unverified__replacement_cancelled__operator | replacement_cancel_authorized_guard |  |
| stale | stale | replacement_cancel_authorized__stale__replacement_cancelled__operator | replacement_cancel_authorized_guard |  |
| displaced | displaced | replacement_cancel_authorized__displaced__replacement_cancelled__operator | replacement_cancel_authorized_guard |  |
| unverified | live | replacement_reverified__unverified__registration_verified__watcher | replacement_reverified_guard | E113 |
| stale | live | stale_replacement_reverified__stale__registration_verified__watcher | stale_replacement_reverified_guard | E113 |

## Clock binding scope

Clock entries name the existing source and consuming input; they create neither an event nor a policy approval. Cancellation is conditional on the selected exact generation/purpose effect, not receipt of a kind alone. Retries, joins, old generations, failed commits and restart retain the original clock identity and start. Verification starts only with committed T01 Pending and its approved P17. Its original E112 start-event identity is retained through authorized policy resolution; no missing-policy input creates timerless Pending. Relink is the distinct T11 P17 instance. The registration profiles denote the same P15 purpose renewed only by T05/T06/T08/T10/T12/T16 with actual current native presence and approved policy; they are not independent leases. Stale age starts only on committed T09/T17 and is consumed as eligibility by guarded prune, never an automatic delete. The displaced-wait profile binds the separately persisted exact native-end observation while Displaced, its original generation and separately approved wait policy. E066 alone creates no lifecycle edge or T17 permission; T17 consumes only that original elapsed wait plus qualified current no-successor evidence. No P15/P17/displaced duration is approved by this projection.

## Source completeness

This projection binds all 28 existing normalized variants in its M16 registration radius to 98 exact state/input/actor table entries. The source table, accepted owning requirement and actual typed evidence determine authority; this document and its structural validation supply no runtime, provider, policy-approval or coverage evidence.
