---
id: M20
title: "M20 m20 typed operating model"
type: state_machine
object: state_machine
relationships:
  - type: references
    target: ix://agent-ix/ix-relay/subject_m20
  - type: consumes
    target: ix://agent-ix/ix-relay/E098
  - type: consumes
    target: ix://agent-ix/ix-relay/E099
  - type: consumes
    target: ix://agent-ix/ix-relay/E101
  - type: consumes
    target: ix://agent-ix/ix-relay/E137
  - type: consumes
    target: ix://agent-ix/ix-relay/E138
  - type: consumes
    target: ix://agent-ix/ix-relay/E364
  - type: consumes
    target: ix://agent-ix/ix-relay/E368
  - type: consumes
    target: ix://agent-ix/ix-relay/E370
  - type: consumes
    target: ix://agent-ix/ix-relay/E371
  - type: raises
    target: ix://agent-ix/ix-relay/E100
  - type: raises
    target: ix://agent-ix/ix-relay/E104
  - type: consumes
    target: ix://agent-ix/ix-relay/E106
  - type: consumes
    target: ix://agent-ix/ix-relay/E116
  - type: consumes
    target: ix://agent-ix/ix-relay/E118
  - type: consumes
    target: ix://agent-ix/ix-relay/E119
  - type: consumes
    target: ix://agent-ix/ix-runtime/E148
operating_contract:
  owner: ix://agent-ix/ix-relay/FR-1583
  subject: ix://agent-ix/ix-relay/subject_m20
  common_contract: ix://agent-ix/dev-team/FR-020
  common_revision: "aba3ce767b18eb268c1bbbb18876d9297d0da7a9"
  initial_state: Classifying
  terminal_states: ["Unmanaged","Consumed","Superseded","Failed"]
  actors:
    - id: actor_01
      authority: ix://agent-ix/ix-relay/FR-1583
    - id: actor_02
      authority: ix://agent-ix/ix-relay/FR-1583
    - id: actor_03
      authority: ix://agent-ix/ix-relay/FR-1583
    - id: actor_04
      authority: ix://agent-ix/ix-relay/FR-1583
    - id: actor_05
      authority: ix://agent-ix/ix-relay/FR-1583
    - id: actor_06
      authority: ix://agent-ix/ix-relay/FR-1583
    - id: actor_native_recipient_or_verified_observer
      authority: ix://agent-ix/ix-relay/E101
  transitions:
    - id: m20_step_001
      operation: m20_step_001
      event: ix://agent-ix/ix-relay/E370
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_002
      operation: m20_step_002
      event: ix://agent-ix/ix-relay/E370
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_003
      operation: m20_step_003
      event: ix://agent-ix/ix-relay/E371
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_004
      operation: m20_step_004
      event: ix://agent-ix/ix-relay/E371
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E100"]
    - id: m20_step_005
      operation: m20_step_005
      event: ix://agent-ix/ix-relay/E368
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_006
      operation: m20_step_006
      event: ix://agent-ix/ix-relay/E368
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_007
      operation: m20_step_007
      event: ix://agent-ix/ix-relay/E364
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_008
      operation: m20_step_008
      event: ix://agent-ix/ix-relay/E098
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_009
      operation: m20_step_009
      event: ix://agent-ix/ix-relay/E099
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_010
      operation: m20_step_010
      event: ix://agent-ix/ix-relay/E101
      actor: actor_native_recipient_or_verified_observer
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_011
      operation: m20_step_011
      event: ix://agent-ix/ix-relay/E138
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E104"]
    - id: m20_step_012
      operation: m20_step_012
      event: ix://agent-ix/ix-relay/E101
      actor: actor_native_recipient_or_verified_observer
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_013
      operation: m20_step_013
      event: ix://agent-ix/ix-relay/E137
      actor: actor_05
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_014
      operation: m20_step_014
      event: ix://agent-ix/ix-relay/E138
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E104"]
    - id: m20_step_015
      operation: m20_step_015
      event: ix://agent-ix/ix-relay/E138
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E104"]
    - id: m20_step_016
      operation: m20_step_016
      event: ix://agent-ix/ix-relay/E370
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_017
      operation: m20_step_017
      event: ix://agent-ix/ix-relay/E106
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_018
      operation: m20_step_018
      event: ix://agent-ix/ix-relay/E370
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_019
      operation: m20_step_019
      event: ix://agent-ix/ix-relay/E106
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_020
      operation: m20_step_020
      event: ix://agent-ix/ix-relay/E370
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_021
      operation: m20_step_021
      event: ix://agent-ix/ix-relay/E106
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_022
      operation: m20_step_022
      event: ix://agent-ix/ix-relay/E370
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_023
      operation: m20_step_023
      event: ix://agent-ix/ix-relay/E370
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_024
      operation: m20_step_024
      event: ix://agent-ix/ix-relay/E370
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_025
      operation: m20_step_025
      event: ix://agent-ix/ix-relay/E370
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_026
      operation: m20_step_026
      event: ix://agent-ix/ix-relay/E370
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_027
      operation: m20_step_027
      event: ix://agent-ix/ix-relay/E370
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_028
      operation: m20_step_028
      event: ix://agent-ix/ix-relay/E116
      actor: actor_06
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_029
      operation: m20_step_029
      event: ix://agent-ix/ix-relay/E118
      actor: actor_06
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_030
      operation: m20_step_030
      event: ix://agent-ix/ix-relay/E119
      actor: actor_06
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_031
      operation: m20_step_031
      event: ix://agent-ix/ix-relay/E116
      actor: actor_06
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_032
      operation: m20_step_032
      event: ix://agent-ix/ix-relay/E118
      actor: actor_06
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_033
      operation: m20_step_033
      event: ix://agent-ix/ix-relay/E119
      actor: actor_06
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_034
      operation: m20_step_034
      event: ix://agent-ix/ix-relay/E116
      actor: actor_06
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_035
      operation: m20_step_035
      event: ix://agent-ix/ix-relay/E118
      actor: actor_06
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_036
      operation: m20_step_036
      event: ix://agent-ix/ix-relay/E119
      actor: actor_06
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_037
      operation: m20_step_037
      event: ix://agent-ix/ix-relay/E116
      actor: actor_06
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_038
      operation: m20_step_038
      event: ix://agent-ix/ix-relay/E118
      actor: actor_06
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_039
      operation: m20_step_039
      event: ix://agent-ix/ix-relay/E119
      actor: actor_06
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_040
      operation: m20_step_040
      event: ix://agent-ix/ix-relay/E106
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_041
      operation: m20_step_041
      event: ix://agent-ix/ix-relay/E106
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_042
      operation: m20_step_042
      event: ix://agent-ix/ix-relay/E106
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_043
      operation: m20_step_043
      event: ix://agent-ix/ix-relay/E370
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_044
      operation: m20_step_044
      event: ix://agent-ix/ix-relay/E370
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_045
      operation: m20_step_045
      event: ix://agent-ix/ix-relay/E370
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_046
      operation: m20_step_046
      event: ix://agent-ix/ix-relay/E370
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_047
      operation: m20_step_047
      event: ix://agent-ix/ix-relay/E370
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_048
      operation: m20_step_048
      event: ix://agent-ix/ix-relay/E370
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_049
      operation: m20_step_049
      event: ix://agent-ix/ix-relay/E370
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_050
      operation: m20_step_050
      event: ix://agent-ix/ix-relay/E370
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_051
      operation: m20_step_051
      event: ix://agent-ix/ix-relay/E370
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_052
      operation: m20_step_052
      event: ix://agent-ix/ix-relay/E101
      actor: actor_native_recipient_or_verified_observer
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_053
      operation: m20_step_053
      event: ix://agent-ix/ix-relay/E101
      actor: actor_native_recipient_or_verified_observer
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_054
      operation: m20_step_054
      event: ix://agent-ix/ix-relay/E101
      actor: actor_native_recipient_or_verified_observer
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m20_step_055
      operation: m20_step_055
      event: ix://agent-ix/ix-relay/E101
      actor: actor_native_recipient_or_verified_observer
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
  guards:
    - clause: m20_guard_001
      evidence:
        - fact: ix://agent-ix/ix-relay/E370
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_002
      evidence:
        - fact: ix://agent-ix/ix-relay/E370
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/dev-team/E001
          authority: ix://agent-ix/ix-board/FR-1572
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_003
      evidence:
        - fact: ix://agent-ix/ix-relay/E371
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/ix-relay/E370
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/dev-team/E001
          authority: ix://agent-ix/ix-board/FR-1572
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_004
      evidence:
        - fact: ix://agent-ix/ix-relay/E371
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_005
      evidence:
        - fact: ix://agent-ix/ix-relay/E368
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_006
      evidence:
        - fact: ix://agent-ix/ix-relay/E368
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_007
      evidence:
        - fact: ix://agent-ix/ix-relay/E364
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/ix-relay/E370
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/dev-team/E001
          authority: ix://agent-ix/ix-board/FR-1572
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/ix-relay/E371
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_008
      evidence:
        - fact: ix://agent-ix/ix-relay/E098
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_009
      evidence:
        - fact: ix://agent-ix/ix-relay/E099
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_010
      evidence:
        - fact: ix://agent-ix/ix-relay/E101
          authority: ix://agent-ix/ix-relay/E101
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/ix-relay/E370
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/dev-team/E001
          authority: ix://agent-ix/ix-board/FR-1572
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/ix-relay/E371
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_011
      evidence:
        - fact: ix://agent-ix/ix-relay/E138
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_012
      evidence:
        - fact: ix://agent-ix/ix-relay/E101
          authority: ix://agent-ix/ix-relay/E101
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_013
      evidence:
        - fact: ix://agent-ix/ix-relay/E137
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_014
      evidence:
        - fact: ix://agent-ix/ix-relay/E138
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_015
      evidence:
        - fact: ix://agent-ix/ix-relay/E138
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_016
      evidence:
        - fact: ix://agent-ix/ix-relay/E370
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_017
      evidence:
        - fact: ix://agent-ix/ix-relay/E106
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_018
      evidence:
        - fact: ix://agent-ix/ix-relay/E370
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_019
      evidence:
        - fact: ix://agent-ix/ix-relay/E106
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_020
      evidence:
        - fact: ix://agent-ix/ix-relay/E370
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_021
      evidence:
        - fact: ix://agent-ix/ix-relay/E106
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_022
      evidence:
        - fact: ix://agent-ix/ix-relay/E370
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_023
      evidence:
        - fact: ix://agent-ix/ix-relay/E370
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_024
      evidence:
        - fact: ix://agent-ix/ix-relay/E370
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_025
      evidence:
        - fact: ix://agent-ix/ix-relay/E370
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_026
      evidence:
        - fact: ix://agent-ix/ix-relay/E370
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/dev-team/E001
          authority: ix://agent-ix/ix-board/FR-1572
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_027
      evidence:
        - fact: ix://agent-ix/ix-relay/E370
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/dev-team/E001
          authority: ix://agent-ix/ix-board/FR-1572
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_028
      evidence:
        - fact: ix://agent-ix/ix-relay/E116
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_029
      evidence:
        - fact: ix://agent-ix/ix-relay/E118
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_030
      evidence:
        - fact: ix://agent-ix/ix-relay/E119
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_031
      evidence:
        - fact: ix://agent-ix/ix-relay/E116
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_032
      evidence:
        - fact: ix://agent-ix/ix-relay/E118
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_033
      evidence:
        - fact: ix://agent-ix/ix-relay/E119
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_034
      evidence:
        - fact: ix://agent-ix/ix-relay/E116
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_035
      evidence:
        - fact: ix://agent-ix/ix-relay/E118
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_036
      evidence:
        - fact: ix://agent-ix/ix-relay/E119
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_037
      evidence:
        - fact: ix://agent-ix/ix-relay/E116
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_038
      evidence:
        - fact: ix://agent-ix/ix-relay/E118
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_039
      evidence:
        - fact: ix://agent-ix/ix-relay/E119
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_040
      evidence:
        - fact: ix://agent-ix/ix-relay/E106
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_041
      evidence:
        - fact: ix://agent-ix/ix-relay/E106
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_042
      evidence:
        - fact: ix://agent-ix/ix-relay/E106
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_043
      evidence:
        - fact: ix://agent-ix/ix-relay/E370
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_044
      evidence:
        - fact: ix://agent-ix/ix-relay/E370
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_045
      evidence:
        - fact: ix://agent-ix/ix-relay/E370
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_046
      evidence:
        - fact: ix://agent-ix/ix-relay/E370
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_047
      evidence:
        - fact: ix://agent-ix/ix-relay/E370
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_048
      evidence:
        - fact: ix://agent-ix/ix-relay/E370
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_049
      evidence:
        - fact: ix://agent-ix/ix-relay/E370
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/dev-team/E001
          authority: ix://agent-ix/ix-board/FR-1572
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_050
      evidence:
        - fact: ix://agent-ix/ix-relay/E370
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/dev-team/E001
          authority: ix://agent-ix/ix-board/FR-1572
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_051
      evidence:
        - fact: ix://agent-ix/ix-relay/E370
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/dev-team/E001
          authority: ix://agent-ix/ix-board/FR-1572
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_052
      evidence:
        - fact: ix://agent-ix/ix-relay/E101
          authority: ix://agent-ix/ix-relay/E101
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/dev-team/E001
          authority: ix://agent-ix/ix-runtime/M34
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/ix-relay/E370
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/ix-relay/E371
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/dev-team/E001
          authority: ix://agent-ix/ix-board/FR-1572
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_053
      evidence:
        - fact: ix://agent-ix/ix-relay/E101
          authority: ix://agent-ix/ix-relay/E101
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/dev-team/E001
          authority: ix://agent-ix/ix-runtime/M34
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/ix-relay/E370
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/ix-relay/E371
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/dev-team/E001
          authority: ix://agent-ix/ix-board/FR-1572
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_054
      evidence:
        - fact: ix://agent-ix/ix-relay/E101
          authority: ix://agent-ix/ix-relay/E101
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/ix-relay/E370
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/ix-relay/E371
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/dev-team/E001
          authority: ix://agent-ix/ix-board/FR-1572
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/dev-team/E001
          authority: ix://agent-ix/ix-runtime/M34
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
    - clause: m20_guard_055
      evidence:
        - fact: ix://agent-ix/ix-relay/E101
          authority: ix://agent-ix/ix-relay/E101
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/ix-relay/E370
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/ix-relay/E371
          authority: ix://agent-ix/ix-relay/FR-1583
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/dev-team/E001
          authority: ix://agent-ix/ix-board/FR-1572
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/ix-runtime/E148
          authority: ix://agent-ix/ix-runtime/E148
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
        - fact: ix://agent-ix/dev-team/E001
          authority: ix://agent-ix/ix-runtime/M34
          freshness_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      on_unknown: wait-for-evidence
  clocks:
    - id: managed_proof
      authority: ix://agent-ix/ix-relay/FR-1583
      starts_on: ix://agent-ix/ix-relay/E098
      expires_as: ix://agent-ix/ix-relay/E138
      duration_rule: ix://agent-ix/ix-relay/FR-1583-AC-2
      cancel_on: ["ix://agent-ix/ix-relay/E101"]
---
# [M20] M20 typed operating model

This draft binds catalogue events through the merged SWM-1545 operating contract at `e8dc67c2fc852e5a40e6972e90e30474cb48d043`. The owning specification FR-1583 retains complete transition semantics, excluded branches, clocks, actor verification and outstanding effect permissions. Each guard field denotes verified evidence of the described source condition. This design still requires the owned evidence adapters and provider effect binding.

## Properties

Managed disposition is committed by the existing store with M18 custody/receipt,
M22 projection and durable notification intent. The original Relay P4 is persisted
before possible provider entry. Evidence for current consumption includes exact
original/native/scope attribution AND time strictly before its immutable deadline.
Equality, failed disposition and stale scope make proof historical. Failure keeps
the original possible-effect fence; no operation here restores managed Inbox.

| Field | Type | Multiplicity | Constraints |
|---|---|---|---|
| original_p4_live | Boolean | 0..1 | |
| original_failure_due | Boolean | 0..1 | |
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
| authority_result | String | 0..1 | minLength: 1 |
| assignment_scope_current | Boolean | 0..1 | |
| deadline_scope | String | 0..1 | minLength: 1 |
| scope_mismatch_before_submit | Boolean | 0..1 | |
| scope_after_submit | Boolean | 0..1 | |
| scope_unknown_before_submit | Boolean | 0..1 | |
| r04_consumption_without_ack | Boolean | 0..1 | |
| consumption_proof_mode | String | 0..1 | minLength: 1 |

The E101 issuer rule names only the native recipient or an independent verified observer. The Relay controller consumes that evidence and compares it with current assignment and generation before commit.

The `authority_result` comes from the original protected attempt's E370. `current` and the `assignment_scope_current` guard require an exact current Board assignment, case of the declared task kind, role and task-kind definition revisions. The original verified scope travels with E371. Unknown reads name their exact missing coordinate. A proved mismatch before submit refuses; after possible submission it preserves historical custody and cannot authorize current adoption. Ordinary route deadline bindings require the `delivery` arm. M24 reconciles wake clock arms separately.

## Invariants

### m20_guard_001

```filament
self.evidence_001 = true and self.authority_result = "unmanaged"
```

### m20_guard_002

```filament
self.evidence_002 = true and self.authority_result = "current" and self.assignment_scope_current = true
```

### m20_guard_003

```filament
self.evidence_003 = true and self.assignment_scope_current = true
```

### m20_guard_004

```filament
self.evidence_004 = true
```

### m20_guard_005

```filament
self.evidence_005 = true
```

### m20_guard_006

```filament
self.evidence_006 = true
```

### m20_guard_007

```filament
self.evidence_007 = true and self.assignment_scope_current = true
```

### m20_guard_008

```filament
self.evidence_008 = true
```

### m20_guard_009

```filament
self.evidence_009 = true
```

### m20_guard_010

```filament
self.evidence_010 = true and self.original_p4_live = true and self.assignment_scope_current = true and self.consumption_proof_mode = "non_r04"
```

### m20_guard_011

```filament
self.evidence_011 = true and self.deadline_scope = "delivery" and self.original_failure_due = true
```

### m20_guard_012

```filament
self.evidence_012 = true
```

### m20_guard_013

```filament
self.evidence_013 = true
```

### m20_guard_014

```filament
self.evidence_014 = true and self.deadline_scope = "delivery"
```

### m20_guard_015

```filament
self.evidence_015 = true and self.deadline_scope = "delivery"
```

### m20_guard_016

```filament
self.evidence_016 = true and self.authority_result = "superseded"
```

### m20_guard_017

```filament
self.evidence_017 = true
```

### m20_guard_018

```filament
self.evidence_018 = true and self.authority_result = "superseded"
```

### m20_guard_019

```filament
self.evidence_019 = true
```

### m20_guard_020

```filament
self.evidence_020 = true and self.authority_result = "superseded"
```

### m20_guard_021

```filament
self.evidence_021 = true
```

### m20_guard_022

```filament
self.evidence_022 = true and self.authority_result = "authority_uncertain"
```

### m20_guard_023

```filament
self.evidence_023 = true and self.authority_result = "authority_uncertain"
```

### m20_guard_024

```filament
self.evidence_024 = true and self.authority_result = "recipient_uncertain"
```

### m20_guard_025

```filament
self.evidence_025 = true and self.authority_result = "recipient_uncertain"
```

### m20_guard_026

```filament
self.evidence_026 = true and self.authority_result = "current" and self.assignment_scope_current = true
```

### m20_guard_027

```filament
self.evidence_027 = true and self.authority_result = "current" and self.assignment_scope_current = true
```

### m20_guard_028

```filament
self.evidence_028 = true
```

### m20_guard_029

```filament
self.evidence_029 = true
```

### m20_guard_030

```filament
self.evidence_030 = true
```

### m20_guard_031

```filament
self.evidence_031 = true
```

### m20_guard_032

```filament
self.evidence_032 = true
```

### m20_guard_033

```filament
self.evidence_033 = true
```

### m20_guard_034

```filament
self.evidence_034 = true
```

### m20_guard_035

```filament
self.evidence_035 = true
```

### m20_guard_036

```filament
self.evidence_036 = true
```

### m20_guard_037

```filament
self.evidence_037 = true
```

### m20_guard_038

```filament
self.evidence_038 = true
```

### m20_guard_039

```filament
self.evidence_039 = true
```

### m20_guard_040

```filament
self.evidence_040 = true
```

### m20_guard_041

```filament
self.evidence_041 = true
```

### m20_guard_042

```filament
self.evidence_042 = true
```

### m20_guard_043

```filament
self.scope_mismatch_before_submit = true and self.authority_result = "assignment_scope_mismatch"
```

### m20_guard_044

```filament
self.scope_mismatch_before_submit = true and self.authority_result = "assignment_scope_mismatch"
```

### m20_guard_045

```filament
self.scope_mismatch_before_submit = true and self.authority_result = "assignment_scope_mismatch"
```

### m20_guard_046

```filament
self.scope_unknown_before_submit = true and self.authority_result = "authority_uncertain"
```

### m20_guard_047

```filament
self.scope_after_submit = true and (self.authority_result = "assignment_scope_mismatch" or self.authority_result = "authority_uncertain")
```

### m20_guard_048

```filament
self.scope_after_submit = true and (self.authority_result = "assignment_scope_mismatch" or self.authority_result = "authority_uncertain")
```

### m20_guard_049

```filament
self.scope_mismatch_before_submit = true and self.authority_result = "assignment_scope_mismatch"
```

### m20_guard_050

```filament
self.scope_mismatch_before_submit = true and self.authority_result = "assignment_scope_mismatch"
```

### m20_guard_051

```filament
self.scope_after_submit = true and (self.authority_result = "assignment_scope_mismatch" or self.authority_result = "authority_uncertain")
```

### m20_guard_052

```filament
self.r04_consumption_without_ack = true and self.original_p4_live = true and self.assignment_scope_current = true and self.consumption_proof_mode = "r04_recovered"
```

### m20_guard_053

```filament
self.r04_consumption_without_ack = true and self.original_p4_live = true and self.assignment_scope_current = true and self.consumption_proof_mode = "r04_recovered"
```

### m20_guard_054

```filament
self.original_p4_live = true and self.assignment_scope_current = true and self.consumption_proof_mode = "r04_recovered"
```

### m20_guard_055

```filament
self.original_p4_live = true and self.assignment_scope_current = true and self.consumption_proof_mode = "r04_acknowledged"
```

## Operations

### m20_step_001

Source `M20-T01`. Actor Relay managed delivery. Trigger E370 `managed.authority_checked`. The applied evidence is **G1 false**. Source effects: None; M18 and M19 proceed as ordinary mail. The owning requirements specify the permitted effect and its proof obligations.

Pre: m20_guard_001

### m20_step_002

Source `M20-T02`. Actor Relay managed delivery. Trigger E370 `managed.authority_checked`. The applied evidence is **G1, G2, G3**. Source effects: Allow the claim to proceed. The owning requirements specify the permitted effect and its proof obligations.

Pre: m20_guard_002

### m20_step_003

Source `M20-T06`. Actor Relay managed delivery. Trigger E371 `managed.custody_reserved`. The applied evidence is **G5, G6**. Source effects: Atomic custody row for the session generation and epoch. The owning requirements specify the permitted effect and its proof obligations.

Pre: m20_guard_003

### m20_step_004

Source `M20-T07`. Actor Relay managed delivery. Trigger E371 `managed.custody_reserved`. The applied evidence is **not G5**. Source effects: Message returns to Inbox front; waits for the earlier order's terminal state. The owning requirements specify the permitted effect and its proof obligations.

Pre: m20_guard_004

### m20_step_005

Source `M20-T08`. Actor Route adapter. Trigger E368 `route.not_sent`. The applied evidence is **none**. Source effects: Release the custody row; M18-T09 or T20. The owning requirements specify the permitted effect and its proof obligations.

Pre: m20_guard_005

### m20_step_006

Source `M20-T08`. Actor Route adapter. Trigger E368 `route.not_sent`. The applied evidence is **none**. Source effects: Release the custody row; M18-T09 or T20. The owning requirements specify the permitted effect and its proof obligations.

Pre: m20_guard_006

### m20_step_007

Source `M20-T09`. Actor Route adapter. Trigger E364 `message.submitted`. The applied evidence is **G6**. Source effects: none. The owning requirements specify the permitted effect and its proof obligations.

Pre: m20_guard_007

### m20_step_008

Source `M20-T10`. Actor Route adapter. Trigger E098 `message.delivered`. Reuse the original pre-entry P4; acceptance is not consumption and never starts another clock. Late acceptance is historical.

Pre: m20_guard_008

### m20_step_009

Source `M20-T11`. Actor Route adapter. Trigger E099 `message.delivery_uncertain`. Reuse original pre-entry P4; acceptance stays unverified. Missing clock evidence holds/quarantines, never starts a fresh deadline.

Pre: m20_guard_009

### m20_step_010

Source `M20-T12`. Actor Native recipient or verified observer. Trigger E101 `message.consumed`. The applied evidence is **G7**. Source effects: Release custody row with proof; M18-T28, T31. The owning requirements specify the permitted effect and its proof obligations.

Pre: m20_guard_010

### m20_step_011

Source `M20-T13`. Actor Relay clock. Trigger E138 `route.deadline_elapsed`. The applied evidence is **none**. Source effects: Cause: accepted_not_consumed, acceptance_unverified or consumption_unverified; keep .late slot; M18-T25 or T30. The owning requirements specify the permitted effect and its proof obligations.

Pre: m20_guard_011

### m20_step_012

Source `M20-T15`. Actor Native adapter. Trigger E101 `message.consumed`. The applied evidence is **Correlate late consumption as historical proof without changing disposition**. Source effects: Record the late turn against the failed delivery; no acknowledgement, no second effect. The owning requirements specify the permitted effect and its proof obligations.

Pre: m20_guard_012

### m20_step_013

Source `M20-T15`. Actor Native adapter. Trigger E137 `route.proof_observed`. The applied evidence is **Correlate late route proof without releasing custody**. Source effects: Record the late turn against the failed delivery; no acknowledgement, no second effect. The owning requirements specify the permitted effect and its proof obligations.

Pre: m20_guard_013

### m20_step_014

Source `M20-T16`. Actor Relay clock. Trigger E138 `route.deadline_elapsed`. The applied evidence is **none**. Source effects: Cause managed_authority_unresolved; M22 Detected; Board told (M14 ReconcileOwnership). The owning requirements specify the permitted effect and its proof obligations.

Pre: m20_guard_014

### m20_step_015

Source `M20-T16`. Actor Relay clock. Trigger E138 `route.deadline_elapsed`. The applied evidence is **none**. Source effects: Cause managed_authority_unresolved; M22 Detected; Board told (M14 ReconcileOwnership). The owning requirements specify the permitted effect and its proof obligations.

Pre: m20_guard_015

### m20_step_016

Source `M20-T03`. Actor Relay managed delivery. Trigger E370 `managed.authority_checked`. Verified guard: Exact old assignment epoch was superseded. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m20_guard_016

### m20_step_017

Source `M20-T03`. Actor Relay managed delivery. Trigger E106 `message.superseded`. Verified guard: Exact old assignment epoch was superseded. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m20_guard_017

### m20_step_018

Source `M20-T03`. Actor Relay managed delivery. Trigger E370 `managed.authority_checked`. Verified guard: Exact old assignment epoch was superseded. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m20_guard_018

### m20_step_019

Source `M20-T03`. Actor Relay managed delivery. Trigger E106 `message.superseded`. Verified guard: Exact old assignment epoch was superseded. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m20_guard_019

### m20_step_020

Source `M20-T03`. Actor Relay managed delivery. Trigger E370 `managed.authority_checked`. Verified guard: Exact old assignment epoch was superseded. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m20_guard_020

### m20_step_021

Source `M20-T03`. Actor Relay managed delivery. Trigger E106 `message.superseded`. Verified guard: Exact old assignment epoch was superseded. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m20_guard_021

### m20_step_022

Source `M20-T04`. Actor Relay managed delivery. Trigger E370 `managed.authority_checked`. Verified guard: Missing or contradictory current assignment evidence. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m20_guard_022

### m20_step_023

Source `M20-T04`. Actor Relay managed delivery. Trigger E370 `managed.authority_checked`. Verified guard: Missing or contradictory current assignment evidence. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m20_guard_023

### m20_step_024

Source `M20-T05`. Actor Relay managed delivery. Trigger E370 `managed.authority_checked`. Verified guard: Missing or contradictory exact recipient evidence. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m20_guard_024

### m20_step_025

Source `M20-T05`. Actor Relay managed delivery. Trigger E370 `managed.authority_checked`. Verified guard: Missing or contradictory exact recipient evidence. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m20_guard_025

### m20_step_026

Source `M20-T14`. Actor Relay managed delivery. Trigger E370 `managed.authority_checked`. Verified guard: Current assignment and recipient authority re-established by exact readback. Reuse the same unresolved reservation, including its original attempt, if present. A new claim cannot replace it. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m20_guard_026

### m20_step_027

Source `M20-T14`. Actor Relay managed delivery. Trigger E370 `managed.authority_checked`. Verified guard: Current assignment and recipient authority re-established by exact readback. Reuse the same unresolved reservation, including its original attempt, if present. A new claim cannot replace it. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m20_guard_027

### m20_step_028

Source `M20-T17`. Actor Watcher. Trigger E116 `registration.replaced`. Verified guard: Changed bound recipient before submission. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m20_guard_028

### m20_step_029

Source `M20-T17`. Actor Watcher. Trigger E118 `registration.claimed`. Verified guard: Changed bound recipient before submission. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m20_guard_029

### m20_step_030

Source `M20-T17`. Actor Watcher. Trigger E119 `registration.retired`. Verified guard: Changed bound recipient before submission. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m20_guard_030

### m20_step_031

Source `M20-T17`. Actor Watcher. Trigger E116 `registration.replaced`. Verified guard: Changed bound recipient before submission. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m20_guard_031

### m20_step_032

Source `M20-T17`. Actor Watcher. Trigger E118 `registration.claimed`. Verified guard: Changed bound recipient before submission. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m20_guard_032

### m20_step_033

Source `M20-T17`. Actor Watcher. Trigger E119 `registration.retired`. Verified guard: Changed bound recipient before submission. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m20_guard_033

### m20_step_034

Source `M20-T17`. Actor Watcher. Trigger E116 `registration.replaced`. Verified guard: After possible submission keep original attempt provenance and record old-generation result historically. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m20_guard_034

### m20_step_035

Source `M20-T17`. Actor Watcher. Trigger E118 `registration.claimed`. Verified guard: After possible submission keep original attempt provenance and record old-generation result historically. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m20_guard_035

### m20_step_036

Source `M20-T17`. Actor Watcher. Trigger E119 `registration.retired`. Verified guard: After possible submission keep original attempt provenance and record old-generation result historically. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m20_guard_036

### m20_step_037

Source `M20-T17`. Actor Watcher. Trigger E116 `registration.replaced`. Verified guard: After possible submission keep original attempt provenance and record old-generation result historically. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m20_guard_037

### m20_step_038

Source `M20-T17`. Actor Watcher. Trigger E118 `registration.claimed`. Verified guard: After possible submission keep original attempt provenance and record old-generation result historically. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m20_guard_038

### m20_step_039

Source `M20-T17`. Actor Watcher. Trigger E119 `registration.retired`. Verified guard: After possible submission keep original attempt provenance and record old-generation result historically. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m20_guard_039

### m20_step_040

Source `M20-T19`. Actor Relay managed delivery. Trigger E106 `message.superseded`. Verified guard: Newer epoch before any native submission. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m20_guard_040

### m20_step_041

Source `M20-T19`. Actor Relay managed delivery. Trigger E106 `message.superseded`. Verified guard: Newer epoch after possible submission keeps historical custody and cannot authorize old-epoch adoption. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m20_guard_041

### m20_step_042

Source `M20-T19`. Actor Relay managed delivery. Trigger E106 `message.superseded`. Verified guard: Newer epoch after possible submission keeps historical custody and cannot authorize old-epoch adoption. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m20_guard_042

### m20_step_043

Generic assignment scope reconciliation. Verified role/task/case disagreement before possible submission refuses this managed attempt. No ordinary delivery fallback.

Pre: m20_guard_043

### m20_step_044

Generic assignment scope reconciliation. Verified role/task/case disagreement before possible submission refuses this managed attempt. No ordinary delivery fallback.

Pre: m20_guard_044

### m20_step_045

Generic assignment scope reconciliation. Verified disagreement under the exact unsubmitted reservation prevents submit. Settle only that reservation.

Pre: m20_guard_045

### m20_step_046

Generic assignment scope reconciliation. An unavailable binding holds the managed reservation before submit and records its named gap.

Pre: m20_guard_046

### m20_step_047

Generic assignment scope reconciliation. Retain the original submitted attempt as historical. Verified mismatch or missing current proof cannot authorize further submit or adoption.

Pre: m20_guard_047

### m20_step_048

Generic assignment scope reconciliation. Retain historical original custody and proof, without current adoption or a second submission.

Pre: m20_guard_048

### m20_step_049

Generic assignment scope reconciliation. A verified mismatch resolves the previous named hold and refuses before submission.

Pre: m20_guard_049

### m20_step_050

Generic assignment scope reconciliation. A verified scope mismatch refuses even while recipient evidence remains uncertain.

Pre: m20_guard_050

### m20_step_051

Generic assignment scope reconciliation. M34 has claimed the protected call or submission is otherwise possible although E364 has not been projected. Preserve the original reservation and historical custody for exact readback. Neither unknown nor mismatch releases or repeats the attempt.

Pre: m20_guard_051

### m20_step_052

Source `M20-T24`. Without an E148 acceptance, verify the original durable M34 T31 reservation and same-fence T31b provider entry, protected provider namespace and qualified lookup. Match original input, provider operation ID, Relay attempt and exact current declared and native scope. Bind the operation once when admitting E101. A conflicting ID refuses and no E148 or E098 is synthesized.

Pre: m20_guard_052

### m20_step_053

Source `M20-T24`. Without an E148 acceptance, verify the original durable M34 T31 reservation and same-fence T31b provider entry, protected provider namespace and qualified lookup. Match original input, provider operation ID, Relay attempt and exact current declared and native scope. Bind the operation once when admitting E101. A conflicting ID refuses and no E148 or E098 is synthesized.

Pre: m20_guard_053

### m20_step_054

E099 retained this order after an uncertain submission. Verified M34 original protected readback binds T31, same-fence T31b provider entry, protected provider namespace and lookup, and exact original input. Independent E101 joins that operation and the current scoped attempt without synthetic E148 or E098.

Pre: m20_guard_054

### m20_step_055

An exact attributable E148 identifies the original operation under the same T31/T31b cut. Independent E101 also verifies the exact input, same native scope and original assignment. Bind and consume the operation once.

Pre: m20_guard_055

## States

| State | Description |
|---|---|
| Classifying | Declared draft projection state. |
| Unmanaged | Declared terminal outcome. |
| Consumed | Declared terminal outcome. |
| Superseded | Declared terminal outcome. |
| Failed | Declared terminal outcome. |
| Current | Declared draft projection state. |
| AuthorityUncertain | Declared draft projection state. |
| RecipientUncertain | Declared draft projection state. |
| Reserved | Declared draft projection state. |
| Submitted | Declared draft projection state. |
| Accepted | Declared draft projection state. |
| ConsumptionPending | Declared draft projection state. |

## Transitions

| From | To | Trigger | Guard | Emits |
|---|---|---|---|---|
| Classifying | Unmanaged | m20_step_001 | m20_guard_001 | |
| Classifying | Current | m20_step_002 | m20_guard_002 | |
| Current | Reserved | m20_step_003 | m20_guard_003 | |
| Current | Current | m20_step_004 | m20_guard_004 | |
| Reserved | Current | m20_step_005 | m20_guard_005 | |
| Submitted | Current | m20_step_006 | m20_guard_006 | |
| Reserved | Submitted | m20_step_007 | m20_guard_007 | |
| Submitted | ConsumptionPending | m20_step_008 | m20_guard_008 | |
| Submitted | ConsumptionPending | m20_step_009 | m20_guard_009 | |
| ConsumptionPending | Consumed | m20_step_010 | m20_guard_010 | |
| ConsumptionPending | Failed | m20_step_011 | m20_guard_011 | |
| Failed | Failed | m20_step_012 | m20_guard_012 | |
| Failed | Failed | m20_step_013 | m20_guard_013 | |
| AuthorityUncertain | Failed | m20_step_014 | m20_guard_014 | |
| RecipientUncertain | Failed | m20_step_015 | m20_guard_015 | |
| Classifying | Superseded | m20_step_016 | m20_guard_016 | |
| Classifying | Superseded | m20_step_017 | m20_guard_017 | |
| Current | Superseded | m20_step_018 | m20_guard_018 | |
| Current | Superseded | m20_step_019 | m20_guard_019 | |
| AuthorityUncertain | Superseded | m20_step_020 | m20_guard_020 | |
| AuthorityUncertain | Superseded | m20_step_021 | m20_guard_021 | |
| Classifying | AuthorityUncertain | m20_step_022 | m20_guard_022 | |
| Current | AuthorityUncertain | m20_step_023 | m20_guard_023 | |
| Classifying | RecipientUncertain | m20_step_024 | m20_guard_024 | |
| Current | RecipientUncertain | m20_step_025 | m20_guard_025 | |
| AuthorityUncertain | Current | m20_step_026 | m20_guard_026 | |
| RecipientUncertain | Current | m20_step_027 | m20_guard_027 | |
| Current | RecipientUncertain | m20_step_028 | m20_guard_028 | |
| Current | RecipientUncertain | m20_step_029 | m20_guard_029 | |
| Current | RecipientUncertain | m20_step_030 | m20_guard_030 | |
| Reserved | RecipientUncertain | m20_step_031 | m20_guard_031 | |
| Reserved | RecipientUncertain | m20_step_032 | m20_guard_032 | |
| Reserved | RecipientUncertain | m20_step_033 | m20_guard_033 | |
| Submitted | ConsumptionPending | m20_step_034 | m20_guard_034 | |
| Submitted | ConsumptionPending | m20_step_035 | m20_guard_035 | |
| Submitted | ConsumptionPending | m20_step_036 | m20_guard_036 | |
| ConsumptionPending | ConsumptionPending | m20_step_037 | m20_guard_037 | |
| ConsumptionPending | ConsumptionPending | m20_step_038 | m20_guard_038 | |
| ConsumptionPending | ConsumptionPending | m20_step_039 | m20_guard_039 | |
| Reserved | Superseded | m20_step_040 | m20_guard_040 | |
| Submitted | Submitted | m20_step_041 | m20_guard_041 | |
| ConsumptionPending | ConsumptionPending | m20_step_042 | m20_guard_042 | |
| Classifying | Failed | m20_step_043 | m20_guard_043 | |
| Current | Failed | m20_step_044 | m20_guard_044 | |
| Reserved | Failed | m20_step_045 | m20_guard_045 | |
| Reserved | AuthorityUncertain | m20_step_046 | m20_guard_046 | |
| Submitted | Submitted | m20_step_047 | m20_guard_047 | |
| ConsumptionPending | ConsumptionPending | m20_step_048 | m20_guard_048 | |
| AuthorityUncertain | Failed | m20_step_049 | m20_guard_049 | |
| RecipientUncertain | Failed | m20_step_050 | m20_guard_050 | |
| Reserved | Reserved | m20_step_051 | m20_guard_051 | |
| Reserved | Consumed | m20_step_052 | m20_guard_052 | |
| Submitted | Consumed | m20_step_053 | m20_guard_053 | |
| ConsumptionPending | Consumed | m20_step_054 | m20_guard_054 | |
| ConsumptionPending | Consumed | m20_step_055 | m20_guard_055 | |

## Unbound source rows

| Source row | Disposition |
|---|---|
| M20-T18 | No unambiguous primary catalogue trigger |
| M20-T20 | No unambiguous primary catalogue trigger |
