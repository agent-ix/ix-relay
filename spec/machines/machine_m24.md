---
id: machine_m24
title: "M24 m24 typed operating model"
type: state_machine
object: state_machine
relationships:
  - type: references
    target: ix://agent-ix/ix-relay/subject_m24
  - type: consumes
    target: ix://agent-ix/ix-relay/E104
  - type: consumes
    target: ix://agent-ix/dev-team/E124
  - type: consumes
    target: ix://agent-ix/ix-relay/E125
  - type: consumes
    target: ix://agent-ix/ix-runtime/E126
  - type: consumes
    target: ix://agent-ix/ix-runtime/E127
  - type: consumes
    target: ix://agent-ix/ix-relay/E138
  - type: consumes
    target: ix://agent-ix/ix-relay/E376
  - type: consumes
    target: ix://agent-ix/ix-runtime/E377
  - type: consumes
    target: ix://agent-ix/ix-relay/E116
  - type: consumes
    target: ix://agent-ix/ix-relay/E117
  - type: consumes
    target: ix://agent-ix/ix-relay/E119
  - type: consumes
    target: ix://agent-ix/ix-runtime/E066
  - type: consumes
    target: ix://agent-ix/ix-board/E208
  - type: consumes
    target: ix://agent-ix/ix-board/E078
  - type: consumes
    target: ix://agent-ix/ix-relay/E368
  - type: consumes
    target: ix://agent-ix/ix-relay/E137
operating_contract:
  owner: ix://agent-ix/ix-relay/FR-1587
  subject: ix://agent-ix/ix-relay/subject_m24
  common_contract: ix://agent-ix/dev-team/FR-020
  common_revision: "aba3ce767b18eb268c1bbbb18876d9297d0da7a9"
  initial_state: Due
  terminal_states: ["Resumed","Withdrawn","Expired","Failed"]
  actors:
    - id: actor_01
      authority: ix://agent-ix/ix-relay/FR-1587
    - id: actor_02
      authority: ix://agent-ix/ix-relay/FR-1587
    - id: actor_03
      authority: ix://agent-ix/ix-runtime/M24
    - id: actor_04
      authority: ix://agent-ix/ix-relay/FR-1587
    - id: actor_05
      authority: ix://agent-ix/ix-relay/FR-1587
    - id: actor_06
      authority: ix://agent-ix/ix-runtime/M24
    - id: actor_07
      authority: ix://agent-ix/ix-relay/FR-1587
    - id: actor_08
      authority: ix://agent-ix/ix-relay/FR-1587
    - id: actor_09
      authority: ix://agent-ix/ix-relay/FR-1587
    - id: actor_10
      authority: ix://agent-ix/ix-relay/FR-1587
    - id: actor_11
      authority: ix://agent-ix/ix-relay/FR-1587
    - id: actor_12
      authority: ix://agent-ix/ix-relay/FR-1587
    - id: actor_runtime_session
      authority: ix://agent-ix/ix-runtime/M26
    - id: actor_runtime_wait
      authority: ix://agent-ix/ix-runtime/M24
  transitions:
    - id: m24_step_001
      operation: m24_step_001
      event: ix://agent-ix/ix-relay/E125
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_002
      operation: m24_step_002
      event: ix://agent-ix/ix-relay/E125
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_003
      operation: m24_step_003
      event: ix://agent-ix/ix-relay/E376
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_004
      operation: m24_step_004
      event: ix://agent-ix/ix-relay/E368
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_005
      operation: m24_step_005
      event: ix://agent-ix/ix-runtime/E126
      actor: actor_03
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_006
      operation: m24_step_006
      event: ix://agent-ix/ix-relay/E138
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_007
      operation: m24_step_007
      event: ix://agent-ix/ix-relay/E138
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_008
      operation: m24_step_008
      event: ix://agent-ix/ix-relay/E138
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_009
      operation: m24_step_009
      event: ix://agent-ix/ix-relay/E138
      actor: actor_05
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_010
      operation: m24_step_010
      event: ix://agent-ix/ix-runtime/E377
      actor: actor_06
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_011
      operation: m24_step_011
      event: ix://agent-ix/ix-runtime/E377
      actor: actor_06
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_012
      operation: m24_step_012
      event: ix://agent-ix/ix-runtime/E377
      actor: actor_06
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_013
      operation: m24_step_013
      event: ix://agent-ix/ix-runtime/E127
      actor: actor_03
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_014
      operation: m24_step_014
      event: ix://agent-ix/ix-relay/E104
      actor: actor_07
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_015
      operation: m24_step_015
      event: ix://agent-ix/ix-relay/E104
      actor: actor_07
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_016
      operation: m24_step_016
      event: ix://agent-ix/dev-team/E124
      actor: actor_08
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_017
      operation: m24_step_017
      event: ix://agent-ix/ix-relay/E116
      actor: actor_09
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_018
      operation: m24_step_018
      event: ix://agent-ix/ix-relay/E117
      actor: actor_09
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_019
      operation: m24_step_019
      event: ix://agent-ix/ix-relay/E116
      actor: actor_09
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_020
      operation: m24_step_020
      event: ix://agent-ix/ix-relay/E117
      actor: actor_09
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_021
      operation: m24_step_021
      event: ix://agent-ix/ix-relay/E116
      actor: actor_09
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_022
      operation: m24_step_022
      event: ix://agent-ix/ix-relay/E117
      actor: actor_09
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_023
      operation: m24_step_023
      event: ix://agent-ix/ix-relay/E119
      actor: actor_10
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_024
      operation: m24_step_024
      event: ix://agent-ix/ix-runtime/E066
      actor: actor_runtime_session
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_025
      operation: m24_step_025
      event: ix://agent-ix/ix-runtime/E127
      actor: actor_runtime_wait
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_026
      operation: m24_step_026
      event: ix://agent-ix/ix-board/E208
      actor: actor_11
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_027
      operation: m24_step_027
      event: ix://agent-ix/ix-board/E078
      actor: actor_11
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_028
      operation: m24_step_028
      event: ix://agent-ix/dev-team/E124
      actor: actor_12
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_029
      operation: m24_step_029
      event: ix://agent-ix/ix-relay/E125
      actor: actor_12
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_030
      operation: m24_step_030
      event: ix://agent-ix/ix-runtime/E126
      actor: actor_runtime_wait
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_031
      operation: m24_step_031
      event: ix://agent-ix/dev-team/E124
      actor: actor_12
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_032
      operation: m24_step_032
      event: ix://agent-ix/ix-relay/E125
      actor: actor_12
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_033
      operation: m24_step_033
      event: ix://agent-ix/ix-runtime/E126
      actor: actor_runtime_wait
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_034
      operation: m24_step_034
      event: ix://agent-ix/dev-team/E124
      actor: actor_12
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_035
      operation: m24_step_035
      event: ix://agent-ix/ix-relay/E125
      actor: actor_12
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_036
      operation: m24_step_036
      event: ix://agent-ix/ix-runtime/E126
      actor: actor_runtime_wait
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_037
      operation: m24_step_037
      event: ix://agent-ix/dev-team/E124
      actor: actor_12
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_038
      operation: m24_step_038
      event: ix://agent-ix/ix-relay/E125
      actor: actor_12
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_039
      operation: m24_step_039
      event: ix://agent-ix/ix-runtime/E126
      actor: actor_runtime_wait
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_040
      operation: m24_step_040
      event: ix://agent-ix/dev-team/E124
      actor: actor_12
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_041
      operation: m24_step_041
      event: ix://agent-ix/ix-relay/E125
      actor: actor_12
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_042
      operation: m24_step_042
      event: ix://agent-ix/ix-runtime/E126
      actor: actor_runtime_wait
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_043
      operation: m24_step_043
      event: ix://agent-ix/ix-relay/E138
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_044
      operation: m24_step_044
      event: ix://agent-ix/ix-relay/E137
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_045
      operation: m24_step_045
      event: ix://agent-ix/ix-relay/E137
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m24_step_046
      operation: m24_step_046
      event: ix://agent-ix/ix-relay/E137
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
  guards:
    - clause: m24_guard_001
      evidence:
        - fact: ix://agent-ix/ix-relay/E125
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_002
      evidence:
        - fact: ix://agent-ix/ix-relay/E125
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_003
      evidence:
        - fact: ix://agent-ix/ix-relay/E376
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
        - fact: ix://agent-ix/ix-relay/E125
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_004
      evidence:
        - fact: ix://agent-ix/ix-relay/E138
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
        - fact: ix://agent-ix/ix-relay/E368
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_005
      evidence:
        - fact: ix://agent-ix/ix-runtime/E126
          authority: ix://agent-ix/ix-runtime/M24
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_006
      evidence:
        - fact: ix://agent-ix/ix-relay/E138
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
        - fact: ix://agent-ix/ix-relay/E376
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_007
      evidence:
        - fact: ix://agent-ix/ix-relay/E138
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
        - fact: ix://agent-ix/ix-relay/E376
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
        - fact: ix://agent-ix/ix-relay/E137
          authority: ix://agent-ix/ix-relay/E137
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_008
      evidence:
        - fact: ix://agent-ix/ix-relay/E138
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
        - fact: ix://agent-ix/ix-relay/E376
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
        - fact: ix://agent-ix/ix-relay/E137
          authority: ix://agent-ix/ix-relay/E137
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_009
      evidence:
        - fact: ix://agent-ix/ix-relay/E138
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
        - fact: ix://agent-ix/ix-relay/E376
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
        - fact: ix://agent-ix/ix-relay/E137
          authority: ix://agent-ix/ix-relay/E137
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_010
      evidence:
        - fact: ix://agent-ix/ix-runtime/E377
          authority: ix://agent-ix/ix-runtime/M24
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
        - fact: ix://agent-ix/ix-relay/E125
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_011
      evidence:
        - fact: ix://agent-ix/ix-runtime/E377
          authority: ix://agent-ix/ix-runtime/M24
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
        - fact: ix://agent-ix/ix-relay/E125
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
        - fact: ix://agent-ix/ix-relay/E376
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_012
      evidence:
        - fact: ix://agent-ix/ix-runtime/E377
          authority: ix://agent-ix/ix-runtime/M24
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_013
      evidence:
        - fact: ix://agent-ix/ix-runtime/E127
          authority: ix://agent-ix/ix-runtime/M24
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_014
      evidence:
        - fact: ix://agent-ix/ix-relay/E104
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_015
      evidence:
        - fact: ix://agent-ix/ix-relay/E104
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_016
      evidence:
        - fact: ix://agent-ix/dev-team/E124
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_017
      evidence:
        - fact: ix://agent-ix/ix-relay/E116
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_018
      evidence:
        - fact: ix://agent-ix/ix-relay/E117
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_019
      evidence:
        - fact: ix://agent-ix/ix-relay/E116
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_020
      evidence:
        - fact: ix://agent-ix/ix-relay/E117
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_021
      evidence:
        - fact: ix://agent-ix/ix-relay/E116
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_022
      evidence:
        - fact: ix://agent-ix/ix-relay/E117
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_023
      evidence:
        - fact: ix://agent-ix/ix-relay/E119
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_024
      evidence:
        - fact: ix://agent-ix/ix-runtime/E066
          authority: ix://agent-ix/ix-runtime/M26
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_025
      evidence:
        - fact: ix://agent-ix/ix-runtime/E127
          authority: ix://agent-ix/ix-runtime/M24
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_026
      evidence:
        - fact: ix://agent-ix/ix-board/E208
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_027
      evidence:
        - fact: ix://agent-ix/ix-board/E078
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_028
      evidence:
        - fact: ix://agent-ix/dev-team/E124
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_029
      evidence:
        - fact: ix://agent-ix/ix-relay/E125
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_030
      evidence:
        - fact: ix://agent-ix/ix-runtime/E126
          authority: ix://agent-ix/ix-runtime/M24
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_031
      evidence:
        - fact: ix://agent-ix/dev-team/E124
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_032
      evidence:
        - fact: ix://agent-ix/ix-relay/E125
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_033
      evidence:
        - fact: ix://agent-ix/ix-runtime/E126
          authority: ix://agent-ix/ix-runtime/M24
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_034
      evidence:
        - fact: ix://agent-ix/dev-team/E124
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_035
      evidence:
        - fact: ix://agent-ix/ix-relay/E125
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_036
      evidence:
        - fact: ix://agent-ix/ix-runtime/E126
          authority: ix://agent-ix/ix-runtime/M24
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_037
      evidence:
        - fact: ix://agent-ix/dev-team/E124
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_038
      evidence:
        - fact: ix://agent-ix/ix-relay/E125
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_039
      evidence:
        - fact: ix://agent-ix/ix-runtime/E126
          authority: ix://agent-ix/ix-runtime/M24
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_040
      evidence:
        - fact: ix://agent-ix/dev-team/E124
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_041
      evidence:
        - fact: ix://agent-ix/ix-relay/E125
          authority: ix://agent-ix/ix-relay/FR-1587
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
    - clause: m24_guard_042
      evidence:
        - fact: ix://agent-ix/ix-runtime/E126
          authority: ix://agent-ix/ix-runtime/M24
          freshness_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      on_unknown: wait-for-evidence
  clocks:
    - id: claim_lease
      authority: ix://agent-ix/ix-relay/FR-1587
      starts_on: ix://agent-ix/ix-relay/E125
      expires_as: ix://agent-ix/ix-relay/E138
      duration_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      cancel_on: ["ix://agent-ix/ix-relay/E376"]
    - id: resume_deadline
      authority: ix://agent-ix/ix-relay/FR-1587
      starts_on: ix://agent-ix/ix-relay/E376
      expires_as: ix://agent-ix/ix-relay/E138
      duration_rule: ix://agent-ix/ix-relay/FR-1587-AC-2
      cancel_on: ["ix://agent-ix/ix-runtime/E126"]
---
# [machine_m24] M24 typed operating model

This draft binds catalogue events through the merged SWM-1545 operating contract at `e8dc67c2fc852e5a40e6972e90e30474cb48d043`. The owning specification FR-1587 retains complete transition semantics, excluded branches, clocks, actor verification and outstanding effect permissions. Each guard field denotes verified evidence of the described source condition. This design still requires the owned evidence adapters and provider effect binding.

## Properties

| Field | Type | Multiplicity | Constraints |
|---|---|---|---|
| evidence_001 | Boolean | 0..1 | |
| evidence_002 | Boolean | 0..1 | |
| evidence_003 | Boolean | 0..1 | |
| evidence_004 | Boolean | 0..1 | |
| evidence_005 | Boolean | 0..1 | |
| evidence_006 | Boolean | 0..1 | |
| evidence_007 | Boolean | 0..1 | |
| evidence_008 | Boolean | 0..1 | |
| evidence_009 | Boolean | 0..1 | |
| evidence_010 | Boolean | 0..1 | |
| evidence_011 | Boolean | 0..1 | |
| evidence_012 | Boolean | 0..1 | |
| evidence_013 | Boolean | 0..1 | |
| evidence_014 | Boolean | 0..1 | |
| evidence_015 | Boolean | 0..1 | |
| evidence_016 | Boolean | 0..1 | |
| evidence_017 | Boolean | 0..1 | |
| evidence_018 | Boolean | 0..1 | |
| evidence_019 | Boolean | 0..1 | |
| evidence_020 | Boolean | 0..1 | |
| evidence_021 | Boolean | 0..1 | |
| evidence_022 | Boolean | 0..1 | |
| evidence_023 | Boolean | 0..1 | |
| evidence_024 | Boolean | 0..1 | |
| evidence_025 | Boolean | 0..1 | |
| evidence_026 | Boolean | 0..1 | |
| evidence_027 | Boolean | 0..1 | |
| evidence_028 | Boolean | 0..1 | |
| evidence_029 | Boolean | 0..1 | |
| evidence_030 | Boolean | 0..1 | |
| evidence_031 | Boolean | 0..1 | |
| evidence_032 | Boolean | 0..1 | |
| evidence_033 | Boolean | 0..1 | |
| evidence_034 | Boolean | 0..1 | |
| evidence_035 | Boolean | 0..1 | |
| evidence_036 | Boolean | 0..1 | |
| evidence_037 | Boolean | 0..1 | |
| evidence_038 | Boolean | 0..1 | |
| evidence_039 | Boolean | 0..1 | |
| evidence_040 | Boolean | 0..1 | |
| evidence_041 | Boolean | 0..1 | |
| evidence_042 | Boolean | 0..1 | |
| p19_outcome | String | 0..1 | minLength: 1 |
| successor_custody | String | 0..1 | minLength: 1 |

Each P19 clause compares the same single outcome for the exact accepted receipt. `hold` applies to unresolved or conflicting evidence. `replay_original` requires authorized same-key replay and original custody. `release_to_due` requires verified no-effect and an available new attempt. `exhausted_final_no_effect` requires the same no-effect proof and exhausted attempts. Absent or contradictory source evidence admits no releasing branch. Each successor clause compares one custody class at the exact current registration commit. The classes are `claimed` for a preserved submitted-or-reserved claim with no accepted receipt, `delivered` for a preserved accepted claim/receipt, and `due` for a verified unclaimed due trigger.

## Invariants

### m24_guard_001

```filament
self.evidence_001 = true
```

### m24_guard_002

```filament
self.evidence_002 = true
```

### m24_guard_003

```filament
self.evidence_003 = true
```

### m24_guard_004

```filament
self.evidence_004 = true
```

### m24_guard_005

```filament
self.evidence_005 = true
```

### m24_guard_006

```filament
self.evidence_006 = true and self.p19_outcome = "hold"
```

### m24_guard_007

```filament
self.evidence_007 = true and self.p19_outcome = "replay_original"
```

### m24_guard_008

```filament
self.evidence_008 = true and self.p19_outcome = "release_to_due"
```

### m24_guard_009

```filament
self.evidence_009 = true and self.p19_outcome = "exhausted_final_no_effect"
```

### m24_guard_010

```filament
self.evidence_010 = true and self.successor_custody = "claimed"
```

### m24_guard_011

```filament
self.evidence_011 = true and self.successor_custody = "delivered"
```

### m24_guard_012

```filament
self.evidence_012 = true and self.successor_custody = "due"
```

### m24_guard_013

```filament
self.evidence_013 = true
```

### m24_guard_014

```filament
self.evidence_014 = true
```

### m24_guard_015

```filament
self.evidence_015 = true
```

### m24_guard_016

```filament
self.evidence_016 = true
```

### m24_guard_017

```filament
self.evidence_017 = true
```

### m24_guard_018

```filament
self.evidence_018 = true
```

### m24_guard_019

```filament
self.evidence_019 = true
```

### m24_guard_020

```filament
self.evidence_020 = true
```

### m24_guard_021

```filament
self.evidence_021 = true
```

### m24_guard_022

```filament
self.evidence_022 = true
```

### m24_guard_023

```filament
self.evidence_023 = true
```

### m24_guard_024

```filament
self.evidence_024 = true
```

### m24_guard_025

```filament
self.evidence_025 = true
```

### m24_guard_026

```filament
self.evidence_026 = true
```

### m24_guard_027

```filament
self.evidence_027 = true
```

### m24_guard_028

```filament
self.evidence_028 = true
```

### m24_guard_029

```filament
self.evidence_029 = true
```

### m24_guard_030

```filament
self.evidence_030 = true
```

### m24_guard_031

```filament
self.evidence_031 = true
```

### m24_guard_032

```filament
self.evidence_032 = true
```

### m24_guard_033

```filament
self.evidence_033 = true
```

### m24_guard_034

```filament
self.evidence_034 = true
```

### m24_guard_035

```filament
self.evidence_035 = true
```

### m24_guard_036

```filament
self.evidence_036 = true
```

### m24_guard_037

```filament
self.evidence_037 = true
```

### m24_guard_038

```filament
self.evidence_038 = true
```

### m24_guard_039

```filament
self.evidence_039 = true
```

### m24_guard_040

```filament
self.evidence_040 = true
```

### m24_guard_041

```filament
self.evidence_041 = true
```

### m24_guard_042

```filament
self.evidence_042 = true
```

## Operations

### m24_step_001

Source `M24-T11`. Actor Relay wake consumer. Trigger E125 `wake.claimed`. The applied evidence is **G7, G8**. Source effects: Atomically reserve the exclusive claim and provider delivery key for the exact wait and current registration revision. The owning requirements specify the permitted effect and its proof obligations.

Pre: m24_guard_001

### m24_step_002

Source `M24-T12`. Actor Relay wake consumer. Trigger E125 `wake.claimed`. The applied evidence is **not G7**. Source effects: Refused. The owning requirements specify the permitted effect and its proof obligations.

Pre: m24_guard_002

### m24_step_003

Source `M24-T13`. Actor Relay wake consumer. Trigger E376 `wake.delivered`. Verify the receipt from its issuer and join the exact E125 wait, claim, key and current session identity. Its observed generation must match the original E125 target generation and current registration at the accepted commit. Record the original receipt, including its generation, and arm P19 for that receipt.

Pre: m24_guard_003

### m24_step_004

Source `M24-T14`. Trigger E368 `route.not_sent`. Join its original route attempt and full E125 wake binding to the exact E138 `wake_claim` P1 expiry. Release the claim only on verified non-submission. Charge an additional attempt only at a later committed claim.

Pre: m24_guard_004

### m24_step_005

Source `M24-T15`. Actor Runtime. Trigger E126 `wake.resumed`. The applied evidence is **G9**. Source effects: Release lease and claim; Board resumes the case (E054 or the role turn). The owning requirements specify the permitted effect and its proof obligations.

Pre: m24_guard_005

### m24_step_006

Source `M24-T16`. Actor Relay clock; exact provider readback or replay capability. Trigger E138 `route.deadline_elapsed`. The applied evidence is **P19 expired with unresolved or conflicting proof; retain original custody**. Source effects: Keep the current claim/key/receipt during readback or same-key replay. Only final no-effect permits guarded release to Due; charge a fresh attempt at its committed claim, never at this expiry. The owning requirements specify the permitted effect and its proof obligations.

Pre: m24_guard_006

### m24_step_007

Source `M24-T16`. Actor Relay clock; exact provider readback or replay capability. Trigger E138 `route.deadline_elapsed`. The applied evidence is **P19 expired and provider guarantees exact same-key replay; retain original custody**. Source effects: Keep the current claim/key/receipt during readback or same-key replay. Only final no-effect permits guarded release to Due; charge a fresh attempt at its committed claim, never at this expiry. The owning requirements specify the permitted effect and its proof obligations.

Pre: m24_guard_007

### m24_step_008

Source `M24-T16`. Actor Relay clock; exact provider readback or replay capability. Trigger E138 `route.deadline_elapsed`. The applied evidence is **P19 expired, final no-effect verified and new attempt permitted**. Source effects: Keep the current claim/key/receipt during readback or same-key replay. Only final no-effect permits guarded release to Due; charge a fresh attempt at its committed claim, never at this expiry. The owning requirements specify the permitted effect and its proof obligations.

Pre: m24_guard_008

### m24_step_009

Source `M24-T17`. Actor Relay clock; Relay custody owner and Runtime registration authority. Trigger E138 `route.deadline_elapsed`. The applied evidence is **P19 expired, retry exhausted and exact authoritative final no-effect**. Source effects: Record RepairWake, retain unresolved custody. Relay exposes final transport evidence for Runtime to close its registration. The owning requirements specify the permitted effect and its proof obligations.

Pre: m24_guard_009

### m24_step_010

Source `M24-T19`. Actor Runtime resume authority; Relay compares custody. Trigger E377 `wake.rebound`. The applied evidence is **Successor verified in the same epoch and exact previously committed claim retained**. Source effects: Compare and update the registration binding only. Preserve committed claim, key, attempt disposition and original receipt, including its observed generation. Continue readback on that exact claim. The owning requirements specify the permitted effect and its proof obligations.

Pre: m24_guard_010

### m24_step_011

Source `M24-T19`. Actor Runtime resume authority; Relay compares custody. Trigger E377 `wake.rebound`. The applied evidence is **Successor verified in the same epoch and exact accepted custody and receipt retained**. Source effects: Compare and update the registration binding only. Preserve committed claim, key, attempt disposition and original receipt, including its observed generation. Continue readback on that exact claim. The owning requirements specify the permitted effect and its proof obligations.

Pre: m24_guard_011

### m24_step_012

Source `M24-T19`. Actor Runtime resume authority; Relay compares custody. Trigger E377 `wake.rebound`. The applied evidence is **Verified same-epoch successor and verified unclaimed due intent**. Source effects: Compare and update the registration binding only. Preserve committed claim, key, attempt disposition and original receipt, including its observed generation. Continue readback on that exact claim. The owning requirements specify the permitted effect and its proof obligations.

Pre: m24_guard_012

### m24_step_013

Source `M24-T21`. Actor Runtime. Trigger E127 `wait.ended`. The applied evidence is **none**. Source effects: M14 obligation RepairWake; the case is not resumed and not abandoned. The owning requirements specify the permitted effect and its proof obligations.

Pre: m24_guard_013

### m24_step_014

Source `M24-T26`. Actor Relay store. Trigger E104 `message.dead_lettered`. The applied evidence is **none**. Source effects: Cause from the reason; M14 RepairWake. The owning requirements specify the permitted effect and its proof obligations.

Pre: m24_guard_014

### m24_step_015

Source `M24-T26`. Actor Relay store. Trigger E104 `message.dead_lettered`. The applied evidence is **none**. Source effects: Cause from the reason; M14 RepairWake. The owning requirements specify the permitted effect and its proof obligations.

Pre: m24_guard_015

### m24_step_016

Source `M24-T09`. Actor Provider or authorized timer. Trigger E124 `wait.due`. The applied evidence is **Authenticated exact provider terminal event enters transport at Due**. Source effects: Enqueue the scoped wake (M17, route R14). The owning requirements specify the permitted effect and its proof obligations.

Pre: m24_guard_016

### m24_step_017

Source `M24-T18`. Actor Watcher. Trigger E116 `registration.replaced`. Verified guard: Verified change to registration of the exact wait; retain original claim while evidence is read. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m24_guard_017

### m24_step_018

Source `M24-T18`. Actor Watcher. Trigger E117 `registration.relinked`. Verified guard: Verified change to registration of the exact wait; retain original claim while evidence is read. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m24_guard_018

### m24_step_019

Source `M24-T18`. Actor Watcher. Trigger E116 `registration.replaced`. Verified guard: Verified change to registration of the exact wait; retain original claim while evidence is read. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m24_guard_019

### m24_step_020

Source `M24-T18`. Actor Watcher. Trigger E117 `registration.relinked`. Verified guard: Verified change to registration of the exact wait; retain original claim while evidence is read. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m24_guard_020

### m24_step_021

Source `M24-T18`. Actor Watcher. Trigger E116 `registration.replaced`. Verified guard: Verified change to registration of the exact wait; retain original claim while evidence is read. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m24_guard_021

### m24_step_022

Source `M24-T18`. Actor Watcher. Trigger E117 `registration.relinked`. Verified guard: Verified change to registration of the exact wait; retain original claim while evidence is read. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m24_guard_022

### m24_step_023

Source `M24-T20`. Actor Runtime resume authority. Trigger E119 `registration.retired`. Verified guard: Runtime authority establishes no eligible same-epoch successor for this exact binding. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m24_guard_023

### m24_step_024

Source `M24-T20`. Actor Runtime resume authority. Trigger E066 `lane.session_ended`. Verified guard: Runtime authority establishes no eligible same-epoch successor for this exact binding. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m24_guard_024

### m24_step_025

Source `M24-T23`. Actor Current role through Runtime; Board. Trigger E127 `wait.ended`. Verified guard: Exact authorized withdrawal of unclaimed due transport; registration authority remains external. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m24_guard_025

### m24_step_026

Source `M24-T23`. Actor Current role through Runtime; Board. Trigger E208 `lane.capacity_released`. Verified guard: Exact authorized withdrawal of unclaimed due transport; registration authority remains external. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m24_guard_026

### m24_step_027

Source `M24-T23`. Actor Current role through Runtime; Board. Trigger E078 `assignment.withdrawn`. Verified guard: Exact authorized withdrawal of unclaimed due transport; registration authority remains external. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m24_guard_027

### m24_step_028

Source `M24-T24`. Actor any. Trigger E124 `wait.due`. Verified guard: Historical late exact trigger, claim or resume proof does not reopen terminal transport. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m24_guard_028

### m24_step_029

Source `M24-T24`. Actor any. Trigger E125 `wake.claimed`. Verified guard: Historical late exact trigger, claim or resume proof does not reopen terminal transport. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m24_guard_029

### m24_step_030

Source `M24-T24`. Actor any. Trigger E126 `wake.resumed`. Verified guard: Historical late exact trigger, claim or resume proof does not reopen terminal transport. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m24_guard_030

### m24_step_031

Source `M24-T24`. Actor any. Trigger E124 `wait.due`. Verified guard: Historical late exact trigger, claim or resume proof does not reopen terminal transport. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m24_guard_031

### m24_step_032

Source `M24-T24`. Actor any. Trigger E125 `wake.claimed`. Verified guard: Historical late exact trigger, claim or resume proof does not reopen terminal transport. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m24_guard_032

### m24_step_033

Source `M24-T24`. Actor any. Trigger E126 `wake.resumed`. Verified guard: Historical late exact trigger, claim or resume proof does not reopen terminal transport. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m24_guard_033

### m24_step_034

Source `M24-T24`. Actor any. Trigger E124 `wait.due`. Verified guard: Historical late exact trigger, claim or resume proof does not reopen terminal transport. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m24_guard_034

### m24_step_035

Source `M24-T24`. Actor any. Trigger E125 `wake.claimed`. Verified guard: Historical late exact trigger, claim or resume proof does not reopen terminal transport. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m24_guard_035

### m24_step_036

Source `M24-T24`. Actor any. Trigger E126 `wake.resumed`. Verified guard: Historical late exact trigger, claim or resume proof does not reopen terminal transport. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m24_guard_036

### m24_step_037

Source `M24-T24`. Actor any. Trigger E124 `wait.due`. Verified guard: Historical late exact trigger, claim or resume proof does not reopen terminal transport. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m24_guard_037

### m24_step_038

Source `M24-T24`. Actor any. Trigger E125 `wake.claimed`. Verified guard: Historical late exact trigger, claim or resume proof does not reopen terminal transport. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m24_guard_038

### m24_step_039

Source `M24-T24`. Actor any. Trigger E126 `wake.resumed`. Verified guard: Historical late exact trigger, claim or resume proof does not reopen terminal transport. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m24_guard_039

### m24_step_040

Source `M24-T24`. Actor any. Trigger E124 `wait.due`. Verified guard: Historical late exact trigger, claim or resume proof does not reopen terminal transport. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m24_guard_040

### m24_step_041

Source `M24-T24`. Actor any. Trigger E125 `wake.claimed`. Verified guard: Historical late exact trigger, claim or resume proof does not reopen terminal transport. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m24_guard_041

### m24_step_042

Source `M24-T24`. Actor any. Trigger E126 `wake.resumed`. Verified guard: Historical late exact trigger, claim or resume proof does not reopen terminal transport. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m24_guard_042

### m24_step_043

Source `M24-T14`. The exact P1 E138 `wake_claim` expiry may arrive after the corresponding E368 no-submission proof. Compare the same E125 wait, claim, registration, key and generation. Release only when both facts are present. This is the same transition as `m24_step_004` with the other triggering fact.

Pre: m24_guard_004

### m24_step_044

Source `M24-T16`. Provider-backed same-key replay joins the recorded E138 P19 expiry. The same operation keeps the original claim, key and receipt.

Pre: m24_guard_007

### m24_step_045

Source `M24-T16`. Verified provider final no-effect joins the recorded E138 P19 expiry and exact accepted E376 custody. A fresh attempt may begin only where the approved policy still permits it.

Pre: m24_guard_008

### m24_step_046

Source `M24-T17`. Verified provider final no-effect joins the recorded E138 P19 expiry and exact accepted E376 custody with exhausted retry budget. Record the RepairWake duty and verify Runtime's resulting lifecycle separately.

Pre: m24_guard_009

## States

| State | Description |
|---|---|
| Due | Declared draft projection state. |
| Resumed | Declared terminal outcome. |
| Withdrawn | Declared terminal outcome. |
| Expired | Declared terminal outcome. |
| Failed | Declared terminal outcome. |
| Lost | Reconciliation state. Only exact Runtime E127 can record Failed and the outstanding RepairWake duty. |
| Claimed | Declared draft projection state. |
| Rebinding | Declared draft projection state. |
| Delivered | Declared draft projection state. |

## Transitions

| From | To | Trigger | Guard | Emits |
|---|---|---|---|---|
| Due | Claimed | m24_step_001 | m24_guard_001 | |
| Due | Due | m24_step_002 | m24_guard_002 | |
| Claimed | Delivered | m24_step_003 | m24_guard_003 | |
| Claimed | Due | m24_step_004 | m24_guard_004 | |
| Claimed | Due | m24_step_043 | m24_guard_004 | |
| Delivered | Resumed | m24_step_005 | m24_guard_005 | |
| Delivered | Delivered | m24_step_006 | m24_guard_006 | |
| Delivered | Delivered | m24_step_007 | m24_guard_007 | |
| Delivered | Due | m24_step_008 | m24_guard_008 | |
| Delivered | Failed | m24_step_009 | m24_guard_009 | |
| Rebinding | Claimed | m24_step_010 | m24_guard_010 | |
| Rebinding | Delivered | m24_step_011 | m24_guard_011 | |
| Rebinding | Due | m24_step_012 | m24_guard_012 | |
| Lost | Failed | m24_step_013 | m24_guard_013 | |
| Due | Failed | m24_step_014 | m24_guard_014 | |
| Claimed | Failed | m24_step_015 | m24_guard_015 | |
| Due | Due | m24_step_016 | m24_guard_016 | |
| Due | Rebinding | m24_step_017 | m24_guard_017 | |
| Due | Rebinding | m24_step_018 | m24_guard_018 | |
| Claimed | Rebinding | m24_step_019 | m24_guard_019 | |
| Claimed | Rebinding | m24_step_020 | m24_guard_020 | |
| Delivered | Rebinding | m24_step_021 | m24_guard_021 | |
| Delivered | Rebinding | m24_step_022 | m24_guard_022 | |
| Rebinding | Lost | m24_step_023 | m24_guard_023 | |
| Rebinding | Lost | m24_step_024 | m24_guard_024 | |
| Due | Withdrawn | m24_step_025 | m24_guard_025 | |
| Due | Withdrawn | m24_step_026 | m24_guard_026 | |
| Due | Withdrawn | m24_step_027 | m24_guard_027 | |
| Resumed | Resumed | m24_step_028 | m24_guard_028 | |
| Resumed | Resumed | m24_step_029 | m24_guard_029 | |
| Resumed | Resumed | m24_step_030 | m24_guard_030 | |
| Withdrawn | Withdrawn | m24_step_031 | m24_guard_031 | |
| Withdrawn | Withdrawn | m24_step_032 | m24_guard_032 | |
| Withdrawn | Withdrawn | m24_step_033 | m24_guard_033 | |
| Expired | Expired | m24_step_034 | m24_guard_034 | |
| Expired | Expired | m24_step_035 | m24_guard_035 | |
| Expired | Expired | m24_step_036 | m24_guard_036 | |
| Failed | Failed | m24_step_037 | m24_guard_037 | |
| Failed | Failed | m24_step_038 | m24_guard_038 | |
| Failed | Failed | m24_step_039 | m24_guard_039 | |
| Lost | Lost | m24_step_040 | m24_guard_040 | |
| Lost | Lost | m24_step_041 | m24_guard_041 | |
| Lost | Lost | m24_step_042 | m24_guard_042 | |
| Delivered | Delivered | m24_step_044 | m24_guard_007 | |
| Delivered | Due | m24_step_045 | m24_guard_008 | |
| Delivered | Failed | m24_step_046 | m24_guard_009 | |

## Unbound source rows

| Source row | Disposition |
|---|---|
| M24-T01 | Runtime registration half or cross-boundary progress, referenced in SWM-1588 |
| M24-T02 | Runtime registration half or cross-boundary progress, referenced in SWM-1588 |
| M24-T03 | Runtime registration half or cross-boundary progress, referenced in SWM-1588 |
| M24-T04 | Runtime registration half or cross-boundary progress, referenced in SWM-1588 |
| M24-T05 | Runtime registration half or cross-boundary progress, referenced in SWM-1588 |
| M24-T06 | Runtime registration half or cross-boundary progress, referenced in SWM-1588 |
| M24-T07 | Runtime registration half or cross-boundary progress, referenced in SWM-1588 |
| M24-T08 | Runtime registration half or cross-boundary progress, referenced in SWM-1588 |
| M24-T10 | Source state set is conditional or outside the projected submachine |
| M24-T22 | No unambiguous primary catalogue trigger |
| M24-T25 | Source state set is conditional or outside the projected submachine |
