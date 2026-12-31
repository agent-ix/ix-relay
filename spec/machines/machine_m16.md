---
id: machine_m16
title: "M16 m16 typed operating model"
type: state_machine
object: state_machine
relationships:
  - type: references
    target: ix://agent-ix/ix-relay/subject_m16
  - type: consumes
    target: ix://agent-ix/ix-runtime/E066
  - type: consumes
    target: ix://agent-ix/ix-relay/E112
  - type: consumes
    target: ix://agent-ix/ix-relay/E113
  - type: consumes
    target: ix://agent-ix/ix-relay/E114
  - type: consumes
    target: ix://agent-ix/ix-relay/E115
  - type: consumes
    target: ix://agent-ix/ix-relay/E116
  - type: consumes
    target: ix://agent-ix/ix-relay/E117
  - type: consumes
    target: ix://agent-ix/ix-relay/E118
  - type: consumes
    target: ix://agent-ix/ix-relay/E119
  - type: consumes
    target: ix://agent-ix/ix-relay/E120
  - type: consumes
    target: ix://agent-ix/ix-relay/E131
  - type: raises
    target: ix://agent-ix/ix-relay/E115
  - type: raises
    target: ix://agent-ix/ix-relay/E120
  - type: consumes
    target: ix://agent-ix/ix-runtime/E065
  - type: consumes
    target: ix://agent-ix/ix-relay/E133
  - type: consumes
    target: ix://agent-ix/ix-relay/E363
operating_contract:
  owner: ix://agent-ix/ix-relay/FR-1576
  subject: ix://agent-ix/ix-relay/subject_m16
  common_contract: ix://agent-ix/dev-team/FR-020
  common_revision: "aba3ce767b18eb268c1bbbb18876d9297d0da7a9"
  initial_state: Pending
  terminal_states: ["Replaced","Retired","Pruned"]
  actors:
    - id: actor_01
      authority: ix://agent-ix/ix-relay/FR-1576
    - id: actor_02
      authority: ix://agent-ix/ix-relay/FR-1576
    - id: actor_03
      authority: ix://agent-ix/ix-relay/FR-1576
    - id: actor_04
      authority: ix://agent-ix/ix-relay/FR-1576
    - id: actor_05
      authority: ix://agent-ix/ix-relay/FR-1576
    - id: actor_06
      authority: ix://agent-ix/ix-relay/FR-1576
    - id: actor_07
      authority: ix://agent-ix/ix-relay/FR-1576
    - id: actor_08
      authority: ix://agent-ix/ix-relay/FR-1576
    - id: actor_09
      authority: ix://agent-ix/ix-relay/FR-1576
    - id: actor_10
      authority: ix://agent-ix/ix-relay/FR-1576
    - id: actor_11
      authority: ix://agent-ix/ix-relay/FR-1576
  transitions:
    - id: m16_step_001
      operation: m16_step_001
      event: ix://agent-ix/ix-relay/E112
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_002
      operation: m16_step_002
      event: ix://agent-ix/ix-relay/E113
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_003
      operation: m16_step_003
      event: ix://agent-ix/ix-relay/E113
      actor: actor_03
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E120"]
    - id: m16_step_004
      operation: m16_step_004
      event: ix://agent-ix/ix-relay/E114
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_005
      operation: m16_step_005
      event: ix://agent-ix/ix-relay/E113
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_006
      operation: m16_step_006
      event: ix://agent-ix/ix-relay/E115
      actor: actor_03
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_007
      operation: m16_step_007
      event: ix://agent-ix/ix-relay/E115
      actor: actor_03
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_008
      operation: m16_step_008
      event: ix://agent-ix/ix-relay/E113
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_009
      operation: m16_step_009
      event: ix://agent-ix/ix-relay/E131
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_010
      operation: m16_step_010
      event: ix://agent-ix/ix-relay/E117
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_011
      operation: m16_step_011
      event: ix://agent-ix/ix-relay/E118
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_012
      operation: m16_step_012
      event: ix://agent-ix/ix-relay/E118
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_013
      operation: m16_step_013
      event: ix://agent-ix/ix-runtime/E066
      actor: actor_05
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E115"]
    - id: m16_step_014
      operation: m16_step_014
      event: ix://agent-ix/ix-relay/E116
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_015
      operation: m16_step_015
      event: ix://agent-ix/ix-relay/E116
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_016
      operation: m16_step_016
      event: ix://agent-ix/ix-relay/E116
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_017
      operation: m16_step_017
      event: ix://agent-ix/ix-relay/E116
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_018
      operation: m16_step_018
      event: ix://agent-ix/ix-relay/E116
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_019
      operation: m16_step_019
      event: ix://agent-ix/ix-relay/E119
      actor: actor_06
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_020
      operation: m16_step_020
      event: ix://agent-ix/ix-relay/E119
      actor: actor_06
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_021
      operation: m16_step_021
      event: ix://agent-ix/ix-relay/E119
      actor: actor_06
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_022
      operation: m16_step_022
      event: ix://agent-ix/ix-relay/E119
      actor: actor_06
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_023
      operation: m16_step_023
      event: ix://agent-ix/ix-runtime/E066
      actor: actor_07
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_024
      operation: m16_step_024
      event: ix://agent-ix/ix-relay/E120
      actor: actor_08
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_025
      operation: m16_step_025
      event: ix://agent-ix/ix-relay/E120
      actor: actor_08
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_026
      operation: m16_step_026
      event: ix://agent-ix/ix-relay/E114
      actor: actor_09
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_027
      operation: m16_step_027
      event: ix://agent-ix/ix-runtime/E065
      actor: actor_09
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_028
      operation: m16_step_028
      event: ix://agent-ix/ix-relay/E133
      actor: actor_10
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_029
      operation: m16_step_029
      event: ix://agent-ix/ix-relay/E363
      actor: actor_10
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_030
      operation: m16_step_030
      event: ix://agent-ix/ix-relay/E116
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_031
      operation: m16_step_031
      event: ix://agent-ix/ix-relay/E112
      actor: actor_11
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_032
      operation: m16_step_032
      event: ix://agent-ix/ix-relay/E112
      actor: actor_11
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_033
      operation: m16_step_033
      event: ix://agent-ix/ix-relay/E112
      actor: actor_11
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_034
      operation: m16_step_034
      event: ix://agent-ix/ix-relay/E112
      actor: actor_11
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_035
      operation: m16_step_035
      event: ix://agent-ix/ix-relay/E112
      actor: actor_11
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_036
      operation: m16_step_036
      event: ix://agent-ix/ix-relay/E112
      actor: actor_11
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_037
      operation: m16_step_037
      event: ix://agent-ix/ix-relay/E112
      actor: actor_11
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_038
      operation: m16_step_038
      event: ix://agent-ix/ix-relay/E113
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_039
      operation: m16_step_039
      event: ix://agent-ix/ix-relay/E114
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_040
      operation: m16_step_040
      event: ix://agent-ix/ix-relay/E117
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_041
      operation: m16_step_041
      event: ix://agent-ix/ix-relay/E113
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_042
      operation: m16_step_042
      event: ix://agent-ix/ix-relay/E114
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_043
      operation: m16_step_043
      event: ix://agent-ix/ix-relay/E117
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_044
      operation: m16_step_044
      event: ix://agent-ix/ix-relay/E113
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_045
      operation: m16_step_045
      event: ix://agent-ix/ix-relay/E114
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_046
      operation: m16_step_046
      event: ix://agent-ix/ix-relay/E117
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_047
      operation: m16_step_047
      event: ix://agent-ix/ix-relay/E113
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_048
      operation: m16_step_048
      event: ix://agent-ix/ix-relay/E114
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m16_step_049
      operation: m16_step_049
      event: ix://agent-ix/ix-relay/E117
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
  guards:
    - clause: m16_guard_001
      evidence:
        - fact: ix://agent-ix/ix-relay/E112
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_002
      evidence:
        - fact: ix://agent-ix/ix-relay/E113
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_003
      evidence:
        - fact: ix://agent-ix/ix-relay/E113
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_004
      evidence:
        - fact: ix://agent-ix/ix-relay/E114
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_005
      evidence:
        - fact: ix://agent-ix/ix-relay/E113
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_006
      evidence:
        - fact: ix://agent-ix/ix-relay/E115
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_007
      evidence:
        - fact: ix://agent-ix/ix-relay/E115
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_008
      evidence:
        - fact: ix://agent-ix/ix-relay/E113
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_009
      evidence:
        - fact: ix://agent-ix/ix-relay/E131
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_010
      evidence:
        - fact: ix://agent-ix/ix-relay/E117
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_011
      evidence:
        - fact: ix://agent-ix/ix-relay/E118
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_012
      evidence:
        - fact: ix://agent-ix/ix-relay/E118
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_013
      evidence:
        - fact: ix://agent-ix/ix-runtime/E066
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_014
      evidence:
        - fact: ix://agent-ix/ix-relay/E116
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_015
      evidence:
        - fact: ix://agent-ix/ix-relay/E116
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_016
      evidence:
        - fact: ix://agent-ix/ix-relay/E116
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_017
      evidence:
        - fact: ix://agent-ix/ix-relay/E116
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_018
      evidence:
        - fact: ix://agent-ix/ix-relay/E116
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_019
      evidence:
        - fact: ix://agent-ix/ix-relay/E119
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_020
      evidence:
        - fact: ix://agent-ix/ix-relay/E119
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_021
      evidence:
        - fact: ix://agent-ix/ix-relay/E119
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_022
      evidence:
        - fact: ix://agent-ix/ix-relay/E119
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_023
      evidence:
        - fact: ix://agent-ix/ix-runtime/E066
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_024
      evidence:
        - fact: ix://agent-ix/ix-relay/E120
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_025
      evidence:
        - fact: ix://agent-ix/ix-relay/E120
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_026
      evidence:
        - fact: ix://agent-ix/ix-relay/E114
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_027
      evidence:
        - fact: ix://agent-ix/ix-runtime/E065
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_028
      evidence:
        - fact: ix://agent-ix/ix-relay/E133
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_029
      evidence:
        - fact: ix://agent-ix/ix-relay/E363
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_030
      evidence:
        - fact: ix://agent-ix/ix-relay/E116
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_031
      evidence:
        - fact: ix://agent-ix/ix-relay/E112
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_032
      evidence:
        - fact: ix://agent-ix/ix-relay/E112
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_033
      evidence:
        - fact: ix://agent-ix/ix-relay/E112
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_034
      evidence:
        - fact: ix://agent-ix/ix-relay/E112
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_035
      evidence:
        - fact: ix://agent-ix/ix-relay/E112
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_036
      evidence:
        - fact: ix://agent-ix/ix-relay/E112
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_037
      evidence:
        - fact: ix://agent-ix/ix-relay/E112
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_038
      evidence:
        - fact: ix://agent-ix/ix-relay/E113
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_039
      evidence:
        - fact: ix://agent-ix/ix-relay/E114
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_040
      evidence:
        - fact: ix://agent-ix/ix-relay/E117
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_041
      evidence:
        - fact: ix://agent-ix/ix-relay/E113
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_042
      evidence:
        - fact: ix://agent-ix/ix-relay/E114
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_043
      evidence:
        - fact: ix://agent-ix/ix-relay/E117
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_044
      evidence:
        - fact: ix://agent-ix/ix-relay/E113
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_045
      evidence:
        - fact: ix://agent-ix/ix-relay/E114
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_046
      evidence:
        - fact: ix://agent-ix/ix-relay/E117
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_047
      evidence:
        - fact: ix://agent-ix/ix-relay/E113
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_048
      evidence:
        - fact: ix://agent-ix/ix-relay/E114
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
    - clause: m16_guard_049
      evidence:
        - fact: ix://agent-ix/ix-relay/E117
          authority: ix://agent-ix/ix-relay/FR-1576
          freshness_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      on_unknown: wait-for-evidence
  clocks:
    - id: registration
      authority: ix://agent-ix/ix-relay/FR-1576
      starts_on: ix://agent-ix/ix-relay/E114
      expires_as: ix://agent-ix/ix-relay/E115
      duration_rule: ix://agent-ix/ix-relay/FR-1576-AC-2
      cancel_on: ["ix://agent-ix/ix-relay/E116","ix://agent-ix/ix-relay/E119"]
---
# [machine_m16] M16 typed operating model

This draft binds catalogue events through the merged SWM-1545 operating contract at `e8dc67c2fc852e5a40e6972e90e30474cb48d043`. The owning specification FR-1576 retains complete transition semantics, excluded branches, clocks, actor verification and outstanding effect permissions. Each guard field denotes verified evidence of the described source condition. This design still requires the owned evidence adapters and provider effect binding.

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
| evidence_043 | Boolean | 0..1 | |
| evidence_044 | Boolean | 0..1 | |
| evidence_045 | Boolean | 0..1 | |
| evidence_046 | Boolean | 0..1 | |
| evidence_047 | Boolean | 0..1 | |
| evidence_048 | Boolean | 0..1 | |
| evidence_049 | Boolean | 0..1 | |

## Invariants

### m16_guard_001

```filament
self.evidence_001 = true
```

### m16_guard_002

```filament
self.evidence_002 = true
```

### m16_guard_003

```filament
self.evidence_003 = true
```

### m16_guard_004

```filament
self.evidence_004 = true
```

### m16_guard_005

```filament
self.evidence_005 = true
```

### m16_guard_006

```filament
self.evidence_006 = true
```

### m16_guard_007

```filament
self.evidence_007 = true
```

### m16_guard_008

```filament
self.evidence_008 = true
```

### m16_guard_009

```filament
self.evidence_009 = true
```

### m16_guard_010

```filament
self.evidence_010 = true
```

### m16_guard_011

```filament
self.evidence_011 = true
```

### m16_guard_012

```filament
self.evidence_012 = true
```

### m16_guard_013

```filament
self.evidence_013 = true
```

### m16_guard_014

```filament
self.evidence_014 = true
```

### m16_guard_015

```filament
self.evidence_015 = true
```

### m16_guard_016

```filament
self.evidence_016 = true
```

### m16_guard_017

```filament
self.evidence_017 = true
```

### m16_guard_018

```filament
self.evidence_018 = true
```

### m16_guard_019

```filament
self.evidence_019 = true
```

### m16_guard_020

```filament
self.evidence_020 = true
```

### m16_guard_021

```filament
self.evidence_021 = true
```

### m16_guard_022

```filament
self.evidence_022 = true
```

### m16_guard_023

```filament
self.evidence_023 = true
```

### m16_guard_024

```filament
self.evidence_024 = true
```

### m16_guard_025

```filament
self.evidence_025 = true
```

### m16_guard_026

```filament
self.evidence_026 = true
```

### m16_guard_027

```filament
self.evidence_027 = true
```

### m16_guard_028

```filament
self.evidence_028 = true
```

### m16_guard_029

```filament
self.evidence_029 = true
```

### m16_guard_030

```filament
self.evidence_030 = true
```

### m16_guard_031

```filament
self.evidence_031 = true
```

### m16_guard_032

```filament
self.evidence_032 = true
```

### m16_guard_033

```filament
self.evidence_033 = true
```

### m16_guard_034

```filament
self.evidence_034 = true
```

### m16_guard_035

```filament
self.evidence_035 = true
```

### m16_guard_036

```filament
self.evidence_036 = true
```

### m16_guard_037

```filament
self.evidence_037 = true
```

### m16_guard_038

```filament
self.evidence_038 = true
```

### m16_guard_039

```filament
self.evidence_039 = true
```

### m16_guard_040

```filament
self.evidence_040 = true
```

### m16_guard_041

```filament
self.evidence_041 = true
```

### m16_guard_042

```filament
self.evidence_042 = true
```

### m16_guard_043

```filament
self.evidence_043 = true
```

### m16_guard_044

```filament
self.evidence_044 = true
```

### m16_guard_045

```filament
self.evidence_045 = true
```

### m16_guard_046

```filament
self.evidence_046 = true
```

### m16_guard_047

```filament
self.evidence_047 = true
```

### m16_guard_048

```filament
self.evidence_048 = true
```

### m16_guard_049

```filament
self.evidence_049 = true
```

## Operations

### m16_step_001

Source `M16-T01`. Actor Genuine SessionStart hook, or authorized launcher. Trigger E112 `registration.requested`. The applied evidence is **G1, G2**. Source effects: Write the request. Mail: none delivered yet. The owning requirements specify the permitted effect and its proof obligations.

Pre: m16_guard_001

### m16_step_002

Source `M16-T03`. Actor Watcher. Trigger E113 `registration.verified`. The applied evidence is **G3, G4, G5**. Source effects: Bind address, session, generation, home. The owning requirements specify the permitted effect and its proof obligations.

Pre: m16_guard_002

### m16_step_003

Source `M16-T04`. Actor Relay clock. Trigger E113 `registration.verified`. The applied evidence is **none**. Source effects: Remove the request. Mail: none. The owning requirements specify the permitted effect and its proof obligations.

Pre: m16_guard_003

### m16_step_004

Source `M16-T06`. Actor Watcher. Trigger E114 `registration.renewed`. The applied evidence is **G6**. Source effects: Extend P15. The owning requirements specify the permitted effect and its proof obligations.

Pre: m16_guard_004

### m16_step_005

Source `M16-T08`. Actor Watcher. Trigger E113 `registration.verified`. The applied evidence is **G3, G4, G5**. Source effects: Mail: delivery resumes. The owning requirements specify the permitted effect and its proof obligations.

Pre: m16_guard_005

### m16_step_006

Source `M16-T09`. Actor Relay clock. Trigger E115 `registration.expired`. The applied evidence is **G7**. Source effects: Mail: queued mail stays; open attempts are handed to M22 (Detected). The owning requirements specify the permitted effect and its proof obligations.

Pre: m16_guard_006

### m16_step_007

Source `M16-T09`. Actor Relay clock. Trigger E115 `registration.expired`. The applied evidence is **G7**. Source effects: Mail: queued mail stays; open attempts are handed to M22 (Detected). The owning requirements specify the permitted effect and its proof obligations.

Pre: m16_guard_007

### m16_step_008

Source `M16-T10`. Actor Watcher. Trigger E113 `registration.verified`. The applied evidence is **G3, G4, G5, same session and generation**. Source effects: Mail: delivery resumes. The owning requirements specify the permitted effect and its proof obligations.

Pre: m16_guard_008

### m16_step_009

Source `M16-T11`. Actor Watcher. Trigger E131 `directory.published`. The applied evidence is **G8**. Source effects: Start P17. Mail: new attempts wait. The owning requirements specify the permitted effect and its proof obligations.

Pre: m16_guard_009

### m16_step_010

Source `M16-T12`. Actor Watcher. Trigger E117 `registration.relinked`. The applied evidence is **G3, G8**. Source effects: Update place. Mail: delivery resumes at the new place under the same registration. The owning requirements specify the permitted effect and its proof obligations.

Pre: m16_guard_010

### m16_step_011

Source `M16-T14`. Actor Authorized operator. Trigger E118 `registration.claimed`. The applied evidence is **G9**. Source effects: Fence this generation for delivery. Mail: open attempts to M22; queued mail waits for the successor. The owning requirements specify the permitted effect and its proof obligations.

Pre: m16_guard_011

### m16_step_012

Source `M16-T16`. Actor Authorized operator. Trigger E118 `registration.claimed`. The applied evidence is **G9**. Source effects: Remove the fence. Mail: delivery resumes. The owning requirements specify the permitted effect and its proof obligations.

Pre: m16_guard_012

### m16_step_013

Source `M16-T17`. Actor Native session owner, Relay clock. Trigger E066 `lane.session_ended`. The applied evidence is **none**. Source effects: As T09. The owning requirements specify the permitted effect and its proof obligations.

Pre: m16_guard_013

### m16_step_014

Source `M16-T18`. Actor Watcher. Trigger E116 `registration.replaced`. The applied evidence is **G10**. Source effects: Fence old generation. Mail: queued mail forwarded (M22); open attempts of the old generation to M22. The owning requirements specify the permitted effect and its proof obligations.

Pre: m16_guard_014

### m16_step_015

Source `M16-T18`. Actor Watcher. Trigger E116 `registration.replaced`. The applied evidence is **G10**. Source effects: Fence old generation. Mail: queued mail forwarded (M22); open attempts of the old generation to M22. The owning requirements specify the permitted effect and its proof obligations.

Pre: m16_guard_015

### m16_step_016

Source `M16-T18`. Actor Watcher. Trigger E116 `registration.replaced`. The applied evidence is **G10**. Source effects: Fence old generation. Mail: queued mail forwarded (M22); open attempts of the old generation to M22. The owning requirements specify the permitted effect and its proof obligations.

Pre: m16_guard_016

### m16_step_017

Source `M16-T18`. Actor Watcher. Trigger E116 `registration.replaced`. The applied evidence is **G10**. Source effects: Fence old generation. Mail: queued mail forwarded (M22); open attempts of the old generation to M22. The owning requirements specify the permitted effect and its proof obligations.

Pre: m16_guard_017

### m16_step_018

Source `M16-T18`. Actor Watcher. Trigger E116 `registration.replaced`. The applied evidence is **G10**. Source effects: Fence old generation. Mail: queued mail forwarded (M22); open attempts of the old generation to M22. The owning requirements specify the permitted effect and its proof obligations.

Pre: m16_guard_018

### m16_step_019

Source `M16-T19`. Actor Watcher, or authorized spawner with provider proof. Trigger E119 `registration.retired`. The applied evidence is **G11**. Source effects: Mail: queued and open mail to M22 with cause recipient_retired. The owning requirements specify the permitted effect and its proof obligations.

Pre: m16_guard_019

### m16_step_020

Source `M16-T19`. Actor Watcher, or authorized spawner with provider proof. Trigger E119 `registration.retired`. The applied evidence is **G11**. Source effects: Mail: queued and open mail to M22 with cause recipient_retired. The owning requirements specify the permitted effect and its proof obligations.

Pre: m16_guard_020

### m16_step_021

Source `M16-T19`. Actor Watcher, or authorized spawner with provider proof. Trigger E119 `registration.retired`. The applied evidence is **G11**. Source effects: Mail: queued and open mail to M22 with cause recipient_retired. The owning requirements specify the permitted effect and its proof obligations.

Pre: m16_guard_021

### m16_step_022

Source `M16-T19`. Actor Watcher, or authorized spawner with provider proof. Trigger E119 `registration.retired`. The applied evidence is **G11**. Source effects: Mail: queued and open mail to M22 with cause recipient_retired. The owning requirements specify the permitted effect and its proof obligations.

Pre: m16_guard_022

### m16_step_023

Source `M16-T20`. Actor Native session owner. Trigger E066 `lane.session_ended`. The applied evidence is **none**. Source effects: Mail as T07; E115 follows after P15 if no session returns. The owning requirements specify the permitted effect and its proof obligations.

Pre: m16_guard_023

### m16_step_024

Source `M16-T21`. Actor Relay retention controller. Trigger E120 `registration.pruned`. The applied evidence is **G12, G13**. Source effects: Remove binding. Mail: remaining queued mail to M22 with cause recipient_pruned first. The owning requirements specify the permitted effect and its proof obligations.

Pre: m16_guard_024

### m16_step_025

Source `M16-T22`. Actor Relay retention controller. Trigger E120 `registration.pruned`. The applied evidence is **G12, not G13 or unknown**. Source effects: None; prune is refused while custody is unaccounted. The owning requirements specify the permitted effect and its proof obligations.

Pre: m16_guard_025

### m16_step_026

Source `M16-T05`. Actor Watcher or native session owner. Trigger E114 `registration.renewed`. Verified guard: First authorized heartbeat or genuine current native start with G6. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m16_guard_026

### m16_step_027

Source `M16-T05`. Actor Watcher or native session owner. Trigger E065 `lane.session_started`. Verified guard: First authorized heartbeat or genuine current native start with G6. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m16_guard_027

### m16_step_028

Source `M16-T07`. Actor Watcher or Relay clock. Trigger E133 `directory.refresh_failed`. Verified guard: Exact host topology can no longer justify this registration. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m16_guard_028

### m16_step_029

Source `M16-T07`. Actor Watcher or Relay clock. Trigger E363 `directory.publication_expired`. Verified guard: Exact host topology can no longer justify this registration. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m16_guard_029

### m16_step_030

Source `M16-T15`. Actor Watcher. Trigger E116 `registration.replaced`. Verified guard: Watcher proves the new holder live under G10 and records verified replacement. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m16_guard_030

### m16_step_031

Source `M16-T23`. Actor Hook. Trigger E112 `registration.requested`. Verified guard: Identical native session, generation and original request are already recorded. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m16_guard_031

### m16_step_032

Source `M16-T23`. Actor Hook. Trigger E112 `registration.requested`. Verified guard: Identical native session, generation and original request are already recorded. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m16_guard_032

### m16_step_033

Source `M16-T23`. Actor Hook. Trigger E112 `registration.requested`. Verified guard: Identical native session, generation and original request are already recorded. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m16_guard_033

### m16_step_034

Source `M16-T23`. Actor Hook. Trigger E112 `registration.requested`. Verified guard: Identical native session, generation and original request are already recorded. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m16_guard_034

### m16_step_035

Source `M16-T23`. Actor Hook. Trigger E112 `registration.requested`. Verified guard: Identical native session, generation and original request are already recorded. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m16_guard_035

### m16_step_036

Source `M16-T23`. Actor Hook. Trigger E112 `registration.requested`. Verified guard: Identical native session, generation and original request are already recorded. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m16_guard_036

### m16_step_037

Source `M16-T23`. Actor Hook. Trigger E112 `registration.requested`. Verified guard: Identical native session, generation and original request are already recorded. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m16_guard_037

### m16_step_038

Source `M16-T24`. Actor Watcher. Trigger E113 `registration.verified`. Verified guard: Older generation is observed as historical evidence and cannot replace current registration. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m16_guard_038

### m16_step_039

Source `M16-T24`. Actor Watcher. Trigger E114 `registration.renewed`. Verified guard: Older generation is observed as historical evidence and cannot replace current registration. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m16_guard_039

### m16_step_040

Source `M16-T24`. Actor Watcher. Trigger E117 `registration.relinked`. Verified guard: Older generation is observed as historical evidence and cannot replace current registration. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m16_guard_040

### m16_step_041

Source `M16-T24`. Actor Watcher. Trigger E113 `registration.verified`. Verified guard: Older generation is observed as historical evidence and cannot replace current registration. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m16_guard_041

### m16_step_042

Source `M16-T24`. Actor Watcher. Trigger E114 `registration.renewed`. Verified guard: Older generation is observed as historical evidence and cannot replace current registration. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m16_guard_042

### m16_step_043

Source `M16-T24`. Actor Watcher. Trigger E117 `registration.relinked`. Verified guard: Older generation is observed as historical evidence and cannot replace current registration. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m16_guard_043

### m16_step_044

Source `M16-T24`. Actor Watcher. Trigger E113 `registration.verified`. Verified guard: Older generation is observed as historical evidence and cannot replace current registration. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m16_guard_044

### m16_step_045

Source `M16-T24`. Actor Watcher. Trigger E114 `registration.renewed`. Verified guard: Older generation is observed as historical evidence and cannot replace current registration. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m16_guard_045

### m16_step_046

Source `M16-T24`. Actor Watcher. Trigger E117 `registration.relinked`. Verified guard: Older generation is observed as historical evidence and cannot replace current registration. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m16_guard_046

### m16_step_047

Source `M16-T24`. Actor Watcher. Trigger E113 `registration.verified`. Verified guard: Older generation is observed as historical evidence and cannot replace current registration. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m16_guard_047

### m16_step_048

Source `M16-T24`. Actor Watcher. Trigger E114 `registration.renewed`. Verified guard: Older generation is observed as historical evidence and cannot replace current registration. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m16_guard_048

### m16_step_049

Source `M16-T24`. Actor Watcher. Trigger E117 `registration.relinked`. Verified guard: Older generation is observed as historical evidence and cannot replace current registration. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m16_guard_049

## States

| State | Description |
|---|---|
| Pending | Declared draft projection state. |
| Replaced | Declared terminal outcome. |
| Retired | Declared terminal outcome. |
| Pruned | Declared terminal outcome. |
| Verified | Declared draft projection state. |
| Live | Declared draft projection state. |
| Unverified | Declared draft projection state. |
| Stale | Declared draft projection state. |
| Relinking | Declared draft projection state. |
| Displaced | Declared draft projection state. |

## Transitions

| From | To | Trigger | Guard | Emits |
|---|---|---|---|---|
| Pending | Pending | m16_step_001 | m16_guard_001 | |
| Pending | Verified | m16_step_002 | m16_guard_002 | |
| Pending | Pruned | m16_step_003 | m16_guard_003 | |
| Live | Live | m16_step_004 | m16_guard_004 | |
| Unverified | Live | m16_step_005 | m16_guard_005 | |
| Live | Stale | m16_step_006 | m16_guard_006 | |
| Unverified | Stale | m16_step_007 | m16_guard_007 | |
| Stale | Live | m16_step_008 | m16_guard_008 | |
| Live | Relinking | m16_step_009 | m16_guard_009 | |
| Relinking | Live | m16_step_010 | m16_guard_010 | |
| Live | Displaced | m16_step_011 | m16_guard_011 | |
| Displaced | Live | m16_step_012 | m16_guard_012 | |
| Displaced | Stale | m16_step_013 | m16_guard_013 | |
| Live | Replaced | m16_step_014 | m16_guard_014 | |
| Unverified | Replaced | m16_step_015 | m16_guard_015 | |
| Relinking | Replaced | m16_step_016 | m16_guard_016 | |
| Stale | Replaced | m16_step_017 | m16_guard_017 | |
| Verified | Replaced | m16_step_018 | m16_guard_018 | |
| Live | Retired | m16_step_019 | m16_guard_019 | |
| Unverified | Retired | m16_step_020 | m16_guard_020 | |
| Stale | Retired | m16_step_021 | m16_guard_021 | |
| Displaced | Retired | m16_step_022 | m16_guard_022 | |
| Live | Unverified | m16_step_023 | m16_guard_023 | |
| Stale | Pruned | m16_step_024 | m16_guard_024 | |
| Stale | Stale | m16_step_025 | m16_guard_025 | |
| Verified | Live | m16_step_026 | m16_guard_026 | |
| Verified | Live | m16_step_027 | m16_guard_027 | |
| Live | Unverified | m16_step_028 | m16_guard_028 | |
| Live | Unverified | m16_step_029 | m16_guard_029 | |
| Displaced | Replaced | m16_step_030 | m16_guard_030 | |
| Pending | Pending | m16_step_031 | m16_guard_031 | |
| Verified | Verified | m16_step_032 | m16_guard_032 | |
| Live | Live | m16_step_033 | m16_guard_033 | |
| Unverified | Unverified | m16_step_034 | m16_guard_034 | |
| Relinking | Relinking | m16_step_035 | m16_guard_035 | |
| Displaced | Displaced | m16_step_036 | m16_guard_036 | |
| Stale | Stale | m16_step_037 | m16_guard_037 | |
| Live | Live | m16_step_038 | m16_guard_038 | |
| Live | Live | m16_step_039 | m16_guard_039 | |
| Live | Live | m16_step_040 | m16_guard_040 | |
| Unverified | Unverified | m16_step_041 | m16_guard_041 | |
| Unverified | Unverified | m16_step_042 | m16_guard_042 | |
| Unverified | Unverified | m16_step_043 | m16_guard_043 | |
| Relinking | Relinking | m16_step_044 | m16_guard_044 | |
| Relinking | Relinking | m16_step_045 | m16_guard_045 | |
| Relinking | Relinking | m16_step_046 | m16_guard_046 | |
| Stale | Stale | m16_step_047 | m16_guard_047 | |
| Stale | Stale | m16_step_048 | m16_guard_048 | |
| Stale | Stale | m16_step_049 | m16_guard_049 | |

## Unbound source rows

| Source row | Disposition |
|---|---|
| M16-T02 | Target branch needs explicit guarded normalization |
| M16-T13 | No unambiguous primary catalogue trigger |
