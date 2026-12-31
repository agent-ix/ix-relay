---
id: machine_m18
title: "M18 m18 typed operating model"
type: state_machine
object: state_machine
relationships:
  - type: references
    target: ix://agent-ix/ix-relay/subject_m18
  - type: consumes
    target: ix://agent-ix/ix-relay/E096
  - type: consumes
    target: ix://agent-ix/ix-relay/E097
  - type: consumes
    target: ix://agent-ix/ix-relay/E098
  - type: consumes
    target: ix://agent-ix/ix-relay/E099
  - type: consumes
    target: ix://agent-ix/ix-relay/E101
  - type: consumes
    target: ix://agent-ix/ix-relay/E102
  - type: consumes
    target: ix://agent-ix/ix-relay/E103
  - type: consumes
    target: ix://agent-ix/ix-relay/E104
  - type: consumes
    target: ix://agent-ix/ix-relay/E106
  - type: consumes
    target: ix://agent-ix/ix-relay/E135
  - type: consumes
    target: ix://agent-ix/ix-relay/E136
  - type: consumes
    target: ix://agent-ix/ix-relay/E137
  - type: consumes
    target: ix://agent-ix/ix-relay/E138
  - type: consumes
    target: ix://agent-ix/ix-relay/E140
  - type: consumes
    target: ix://agent-ix/ix-relay/E364
  - type: consumes
    target: ix://agent-ix/ix-relay/E365
  - type: consumes
    target: ix://agent-ix/ix-relay/E368
  - type: consumes
    target: ix://agent-ix/ix-relay/E370
  - type: raises
    target: ix://agent-ix/ix-relay/E098
  - type: raises
    target: ix://agent-ix/ix-relay/E100
  - type: raises
    target: ix://agent-ix/ix-relay/E104
  - type: raises
    target: ix://agent-ix/ix-relay/E106
  - type: consumes
    target: ix://agent-ix/ix-relay/E116
  - type: consumes
    target: ix://agent-ix/ix-relay/E119
  - type: consumes
    target: ix://agent-ix/ix-runtime/E066
  - type: consumes
    target: ix://agent-ix/ix-relay/E369
  - type: consumes
    target: ix://agent-ix/ix-relay/E100
  - type: consumes
    target: ix://agent-ix/ix-relay/E107
  - type: consumes
    target: ix://agent-ix/ix-relay/E375
  - type: consumes
    target: ix://agent-ix/ix-relay/E139
operating_contract:
  owner: ix://agent-ix/ix-relay/FR-1581
  subject: ix://agent-ix/ix-relay/subject_m18
  common_contract: ix://agent-ix/dev-team/FR-020
  common_revision: "aba3ce767b18eb268c1bbbb18876d9297d0da7a9"
  initial_state: Inbox
  terminal_states: ["Acknowledged","Superseded","DeadLettered","Removed"]
  actors:
    - id: actor_01
      authority: ix://agent-ix/ix-relay/FR-1581
    - id: actor_02
      authority: ix://agent-ix/ix-relay/FR-1581
    - id: actor_03
      authority: ix://agent-ix/ix-relay/FR-1581
    - id: actor_04
      authority: ix://agent-ix/ix-relay/FR-1581
    - id: actor_05
      authority: ix://agent-ix/ix-relay/FR-1581
    - id: actor_06
      authority: ix://agent-ix/ix-relay/FR-1581
    - id: actor_07
      authority: ix://agent-ix/ix-relay/FR-1581
    - id: actor_08
      authority: ix://agent-ix/ix-relay/FR-1581
    - id: actor_09
      authority: ix://agent-ix/ix-relay/FR-1581
    - id: actor_10
      authority: ix://agent-ix/ix-relay/FR-1581
    - id: actor_11
      authority: ix://agent-ix/ix-relay/FR-1581
    - id: actor_12
      authority: ix://agent-ix/ix-relay/FR-1581
    - id: actor_13
      authority: ix://agent-ix/ix-relay/FR-1581
    - id: actor_14
      authority: ix://agent-ix/ix-relay/FR-1581
    - id: actor_15
      authority: ix://agent-ix/ix-relay/FR-1581
    - id: actor_16
      authority: ix://agent-ix/ix-relay/FR-1581
    - id: actor_17
      authority: ix://agent-ix/ix-relay/FR-1581
    - id: actor_18
      authority: ix://agent-ix/ix-relay/FR-1581
    - id: actor_19
      authority: ix://agent-ix/ix-relay/FR-1581
    - id: actor_20
      authority: ix://agent-ix/ix-relay/FR-1581
    - id: actor_21
      authority: ix://agent-ix/ix-relay/FR-1581
  transitions:
    - id: m18_step_001
      operation: m18_step_001
      event: ix://agent-ix/ix-relay/E096
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_002
      operation: m18_step_002
      event: ix://agent-ix/ix-relay/E096
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_003
      operation: m18_step_003
      event: ix://agent-ix/ix-relay/E096
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_004
      operation: m18_step_004
      event: ix://agent-ix/ix-relay/E365
      actor: actor_03
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E104"]
    - id: m18_step_005
      operation: m18_step_005
      event: ix://agent-ix/ix-relay/E365
      actor: actor_03
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E104"]
    - id: m18_step_006
      operation: m18_step_006
      event: ix://agent-ix/ix-relay/E370
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E106"]
    - id: m18_step_007
      operation: m18_step_007
      event: ix://agent-ix/ix-relay/E370
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E100"]
    - id: m18_step_008
      operation: m18_step_008
      event: ix://agent-ix/ix-relay/E135
      actor: actor_05
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_009
      operation: m18_step_009
      event: ix://agent-ix/ix-relay/E135
      actor: actor_05
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E100"]
    - id: m18_step_010
      operation: m18_step_010
      event: ix://agent-ix/ix-relay/E368
      actor: actor_06
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E100"]
    - id: m18_step_011
      operation: m18_step_011
      event: ix://agent-ix/ix-relay/E097
      actor: actor_06
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_012
      operation: m18_step_012
      event: ix://agent-ix/ix-relay/E364
      actor: actor_06
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_013
      operation: m18_step_013
      event: ix://agent-ix/ix-relay/E106
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_014
      operation: m18_step_014
      event: ix://agent-ix/ix-relay/E136
      actor: actor_07
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_015
      operation: m18_step_015
      event: ix://agent-ix/ix-relay/E136
      actor: actor_08
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E104"]
    - id: m18_step_016
      operation: m18_step_016
      event: ix://agent-ix/ix-relay/E138
      actor: actor_09
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E104"]
    - id: m18_step_017
      operation: m18_step_017
      event: ix://agent-ix/ix-relay/E098
      actor: actor_06
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_018
      operation: m18_step_018
      event: ix://agent-ix/ix-relay/E099
      actor: actor_06
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_019
      operation: m18_step_019
      event: ix://agent-ix/ix-relay/E368
      actor: actor_06
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E100"]
    - id: m18_step_020
      operation: m18_step_020
      event: ix://agent-ix/ix-relay/E137
      actor: actor_10
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E098"]
    - id: m18_step_021
      operation: m18_step_021
      event: ix://agent-ix/ix-relay/E101
      actor: actor_11
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_022
      operation: m18_step_022
      event: ix://agent-ix/ix-relay/E138
      actor: actor_09
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E104"]
    - id: m18_step_023
      operation: m18_step_023
      event: ix://agent-ix/ix-relay/E101
      actor: actor_11
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_024
      operation: m18_step_024
      event: ix://agent-ix/ix-relay/E138
      actor: actor_12
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E100"]
    - id: m18_step_025
      operation: m18_step_025
      event: ix://agent-ix/ix-relay/E138
      actor: actor_09
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E104"]
    - id: m18_step_026
      operation: m18_step_026
      event: ix://agent-ix/ix-relay/E102
      actor: actor_13
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_027
      operation: m18_step_027
      event: ix://agent-ix/ix-relay/E103
      actor: actor_14
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E100"]
    - id: m18_step_028
      operation: m18_step_028
      event: ix://agent-ix/ix-relay/E103
      actor: actor_14
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E100"]
    - id: m18_step_029
      operation: m18_step_029
      event: ix://agent-ix/ix-relay/E103
      actor: actor_14
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E100"]
    - id: m18_step_030
      operation: m18_step_030
      event: ix://agent-ix/ix-relay/E103
      actor: actor_09
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E104"]
    - id: m18_step_031
      operation: m18_step_031
      event: ix://agent-ix/ix-relay/E103
      actor: actor_09
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E104"]
    - id: m18_step_032
      operation: m18_step_032
      event: ix://agent-ix/ix-relay/E103
      actor: actor_09
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E104"]
    - id: m18_step_033
      operation: m18_step_033
      event: ix://agent-ix/ix-relay/E104
      actor: actor_15
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_034
      operation: m18_step_034
      event: ix://agent-ix/ix-relay/E140
      actor: actor_16
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_035
      operation: m18_step_035
      event: ix://agent-ix/ix-relay/E106
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_036
      operation: m18_step_036
      event: ix://agent-ix/ix-relay/E106
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_037
      operation: m18_step_037
      event: ix://agent-ix/ix-relay/E138
      actor: actor_09
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_038
      operation: m18_step_038
      event: ix://agent-ix/ix-relay/E138
      actor: actor_09
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_039
      operation: m18_step_039
      event: ix://agent-ix/ix-relay/E116
      actor: actor_17
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_040
      operation: m18_step_040
      event: ix://agent-ix/ix-relay/E119
      actor: actor_17
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_041
      operation: m18_step_041
      event: ix://agent-ix/ix-runtime/E066
      actor: actor_17
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_042
      operation: m18_step_042
      event: ix://agent-ix/ix-relay/E136
      actor: actor_18
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_043
      operation: m18_step_043
      event: ix://agent-ix/ix-relay/E369
      actor: actor_18
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_044
      operation: m18_step_044
      event: ix://agent-ix/ix-relay/E138
      actor: actor_09
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_045
      operation: m18_step_045
      event: ix://agent-ix/ix-relay/E138
      actor: actor_09
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_046
      operation: m18_step_046
      event: ix://agent-ix/ix-relay/E098
      actor: actor_13
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_047
      operation: m18_step_047
      event: ix://agent-ix/ix-relay/E098
      actor: actor_13
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_048
      operation: m18_step_048
      event: ix://agent-ix/ix-relay/E100
      actor: actor_13
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_049
      operation: m18_step_049
      event: ix://agent-ix/ix-relay/E107
      actor: actor_19
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_050
      operation: m18_step_050
      event: ix://agent-ix/ix-relay/E137
      actor: actor_10
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_051
      operation: m18_step_051
      event: ix://agent-ix/ix-relay/E101
      actor: actor_10
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_052
      operation: m18_step_052
      event: ix://agent-ix/ix-relay/E137
      actor: actor_10
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_053
      operation: m18_step_053
      event: ix://agent-ix/ix-relay/E101
      actor: actor_10
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_054
      operation: m18_step_054
      event: ix://agent-ix/ix-relay/E102
      actor: actor_20
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_055
      operation: m18_step_055
      event: ix://agent-ix/ix-relay/E100
      actor: actor_20
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_056
      operation: m18_step_056
      event: ix://agent-ix/ix-relay/E098
      actor: actor_20
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_057
      operation: m18_step_057
      event: ix://agent-ix/ix-relay/E102
      actor: actor_20
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_058
      operation: m18_step_058
      event: ix://agent-ix/ix-relay/E100
      actor: actor_20
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_059
      operation: m18_step_059
      event: ix://agent-ix/ix-relay/E098
      actor: actor_20
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_060
      operation: m18_step_060
      event: ix://agent-ix/ix-relay/E102
      actor: actor_20
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_061
      operation: m18_step_061
      event: ix://agent-ix/ix-relay/E100
      actor: actor_20
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_062
      operation: m18_step_062
      event: ix://agent-ix/ix-relay/E098
      actor: actor_20
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_063
      operation: m18_step_063
      event: ix://agent-ix/ix-relay/E102
      actor: actor_20
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_064
      operation: m18_step_064
      event: ix://agent-ix/ix-relay/E100
      actor: actor_20
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_065
      operation: m18_step_065
      event: ix://agent-ix/ix-relay/E098
      actor: actor_20
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_066
      operation: m18_step_066
      event: ix://agent-ix/ix-relay/E102
      actor: actor_20
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_067
      operation: m18_step_067
      event: ix://agent-ix/ix-relay/E100
      actor: actor_20
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_068
      operation: m18_step_068
      event: ix://agent-ix/ix-relay/E098
      actor: actor_20
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_069
      operation: m18_step_069
      event: ix://agent-ix/ix-relay/E102
      actor: actor_20
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_070
      operation: m18_step_070
      event: ix://agent-ix/ix-relay/E100
      actor: actor_20
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_071
      operation: m18_step_071
      event: ix://agent-ix/ix-relay/E098
      actor: actor_20
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_072
      operation: m18_step_072
      event: ix://agent-ix/ix-relay/E102
      actor: actor_20
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_073
      operation: m18_step_073
      event: ix://agent-ix/ix-relay/E100
      actor: actor_20
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_074
      operation: m18_step_074
      event: ix://agent-ix/ix-relay/E098
      actor: actor_20
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_075
      operation: m18_step_075
      event: ix://agent-ix/ix-relay/E102
      actor: actor_20
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_076
      operation: m18_step_076
      event: ix://agent-ix/ix-relay/E100
      actor: actor_20
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_077
      operation: m18_step_077
      event: ix://agent-ix/ix-relay/E098
      actor: actor_20
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_078
      operation: m18_step_078
      event: ix://agent-ix/ix-relay/E104
      actor: actor_17
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_079
      operation: m18_step_079
      event: ix://agent-ix/ix-relay/E375
      actor: actor_21
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m18_step_080
      operation: m18_step_080
      event: ix://agent-ix/ix-relay/E139
      actor: actor_21
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
  guards:
    - clause: m18_guard_001
      evidence:
        - fact: ix://agent-ix/ix-relay/E096
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_002
      evidence:
        - fact: ix://agent-ix/ix-relay/E096
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_003
      evidence:
        - fact: ix://agent-ix/ix-relay/E096
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_004
      evidence:
        - fact: ix://agent-ix/ix-relay/E365
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_005
      evidence:
        - fact: ix://agent-ix/ix-relay/E365
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_006
      evidence:
        - fact: ix://agent-ix/ix-relay/E370
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_007
      evidence:
        - fact: ix://agent-ix/ix-relay/E370
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_008
      evidence:
        - fact: ix://agent-ix/ix-relay/E135
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_009
      evidence:
        - fact: ix://agent-ix/ix-relay/E135
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_010
      evidence:
        - fact: ix://agent-ix/ix-relay/E368
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_011
      evidence:
        - fact: ix://agent-ix/ix-relay/E097
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_012
      evidence:
        - fact: ix://agent-ix/ix-relay/E364
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_013
      evidence:
        - fact: ix://agent-ix/ix-relay/E106
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_014
      evidence:
        - fact: ix://agent-ix/ix-relay/E136
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_015
      evidence:
        - fact: ix://agent-ix/ix-relay/E136
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_016
      evidence:
        - fact: ix://agent-ix/ix-relay/E138
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_017
      evidence:
        - fact: ix://agent-ix/ix-relay/E098
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_018
      evidence:
        - fact: ix://agent-ix/ix-relay/E099
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_019
      evidence:
        - fact: ix://agent-ix/ix-relay/E368
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_020
      evidence:
        - fact: ix://agent-ix/ix-relay/E137
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_021
      evidence:
        - fact: ix://agent-ix/ix-relay/E101
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_022
      evidence:
        - fact: ix://agent-ix/ix-relay/E138
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_023
      evidence:
        - fact: ix://agent-ix/ix-relay/E101
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_024
      evidence:
        - fact: ix://agent-ix/ix-relay/E138
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_025
      evidence:
        - fact: ix://agent-ix/ix-relay/E138
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_026
      evidence:
        - fact: ix://agent-ix/ix-relay/E102
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_027
      evidence:
        - fact: ix://agent-ix/ix-relay/E103
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_028
      evidence:
        - fact: ix://agent-ix/ix-relay/E103
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_029
      evidence:
        - fact: ix://agent-ix/ix-relay/E103
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_030
      evidence:
        - fact: ix://agent-ix/ix-relay/E103
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_031
      evidence:
        - fact: ix://agent-ix/ix-relay/E103
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_032
      evidence:
        - fact: ix://agent-ix/ix-relay/E103
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_033
      evidence:
        - fact: ix://agent-ix/ix-relay/E104
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_034
      evidence:
        - fact: ix://agent-ix/ix-relay/E140
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_035
      evidence:
        - fact: ix://agent-ix/ix-relay/E106
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_036
      evidence:
        - fact: ix://agent-ix/ix-relay/E106
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_037
      evidence:
        - fact: ix://agent-ix/ix-relay/E138
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_038
      evidence:
        - fact: ix://agent-ix/ix-relay/E138
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_039
      evidence:
        - fact: ix://agent-ix/ix-relay/E116
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_040
      evidence:
        - fact: ix://agent-ix/ix-relay/E119
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_041
      evidence:
        - fact: ix://agent-ix/ix-runtime/E066
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_042
      evidence:
        - fact: ix://agent-ix/ix-relay/E136
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_043
      evidence:
        - fact: ix://agent-ix/ix-relay/E369
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_044
      evidence:
        - fact: ix://agent-ix/ix-relay/E138
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_045
      evidence:
        - fact: ix://agent-ix/ix-relay/E138
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_046
      evidence:
        - fact: ix://agent-ix/ix-relay/E098
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_047
      evidence:
        - fact: ix://agent-ix/ix-relay/E098
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_048
      evidence:
        - fact: ix://agent-ix/ix-relay/E100
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_049
      evidence:
        - fact: ix://agent-ix/ix-relay/E107
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_050
      evidence:
        - fact: ix://agent-ix/ix-relay/E137
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_051
      evidence:
        - fact: ix://agent-ix/ix-relay/E101
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_052
      evidence:
        - fact: ix://agent-ix/ix-relay/E137
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_053
      evidence:
        - fact: ix://agent-ix/ix-relay/E101
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_054
      evidence:
        - fact: ix://agent-ix/ix-relay/E102
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_055
      evidence:
        - fact: ix://agent-ix/ix-relay/E100
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_056
      evidence:
        - fact: ix://agent-ix/ix-relay/E098
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_057
      evidence:
        - fact: ix://agent-ix/ix-relay/E102
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_058
      evidence:
        - fact: ix://agent-ix/ix-relay/E100
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_059
      evidence:
        - fact: ix://agent-ix/ix-relay/E098
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_060
      evidence:
        - fact: ix://agent-ix/ix-relay/E102
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_061
      evidence:
        - fact: ix://agent-ix/ix-relay/E100
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_062
      evidence:
        - fact: ix://agent-ix/ix-relay/E098
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_063
      evidence:
        - fact: ix://agent-ix/ix-relay/E102
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_064
      evidence:
        - fact: ix://agent-ix/ix-relay/E100
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_065
      evidence:
        - fact: ix://agent-ix/ix-relay/E098
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_066
      evidence:
        - fact: ix://agent-ix/ix-relay/E102
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_067
      evidence:
        - fact: ix://agent-ix/ix-relay/E100
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_068
      evidence:
        - fact: ix://agent-ix/ix-relay/E098
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_069
      evidence:
        - fact: ix://agent-ix/ix-relay/E102
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_070
      evidence:
        - fact: ix://agent-ix/ix-relay/E100
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_071
      evidence:
        - fact: ix://agent-ix/ix-relay/E098
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_072
      evidence:
        - fact: ix://agent-ix/ix-relay/E102
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_073
      evidence:
        - fact: ix://agent-ix/ix-relay/E100
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_074
      evidence:
        - fact: ix://agent-ix/ix-relay/E098
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_075
      evidence:
        - fact: ix://agent-ix/ix-relay/E102
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_076
      evidence:
        - fact: ix://agent-ix/ix-relay/E100
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_077
      evidence:
        - fact: ix://agent-ix/ix-relay/E098
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_078
      evidence:
        - fact: ix://agent-ix/ix-relay/E104
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_079
      evidence:
        - fact: ix://agent-ix/ix-relay/E375
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
    - clause: m18_guard_080
      evidence:
        - fact: ix://agent-ix/ix-relay/E139
          authority: ix://agent-ix/ix-relay/FR-1581
          freshness_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      on_unknown: wait-for-evidence
  clocks:
    - id: attempt_lease
      authority: ix://agent-ix/ix-relay/FR-1581
      starts_on: ix://agent-ix/ix-relay/E096
      expires_as: ix://agent-ix/ix-relay/E103
      duration_rule: ix://agent-ix/ix-relay/FR-1581-AC-2
      cancel_on: ["ix://agent-ix/ix-relay/E102"]
---
# [machine_m18] M18 typed operating model

This draft binds catalogue events through the merged SWM-1545 operating contract at `e8dc67c2fc852e5a40e6972e90e30474cb48d043`. The owning specification FR-1581 retains complete transition semantics, excluded branches, clocks, actor verification and outstanding effect permissions. Each guard field denotes verified evidence of the described source condition. This design still requires the owned evidence adapters and provider effect binding.

## Properties

The SWM-1469/SWM-1465 binding uses the original pre-entry P4 instance from
FR-1581/FR-1583. Evidence booleans attest the full owning guard, never a delete
response or absence alone. T27 reuses the clock; managed T25/T29/T30 failure
retains the original possible-effect fence. No binding here grants replay.

| Field | Type | Multiplicity | Constraints |
|---|---|---|---|
| ordinary_retry_eligible | Boolean | 0..1 | |
| managed_failure_due | Boolean | 0..1 | |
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
| evidence_050 | Boolean | 0..1 | |
| evidence_051 | Boolean | 0..1 | |
| evidence_052 | Boolean | 0..1 | |
| evidence_053 | Boolean | 0..1 | |
| evidence_054 | Boolean | 0..1 | |
| evidence_055 | Boolean | 0..1 | |
| evidence_056 | Boolean | 0..1 | |
| evidence_057 | Boolean | 0..1 | |
| evidence_058 | Boolean | 0..1 | |
| evidence_059 | Boolean | 0..1 | |
| evidence_060 | Boolean | 0..1 | |
| evidence_061 | Boolean | 0..1 | |
| evidence_062 | Boolean | 0..1 | |
| evidence_063 | Boolean | 0..1 | |
| evidence_064 | Boolean | 0..1 | |
| evidence_065 | Boolean | 0..1 | |
| evidence_066 | Boolean | 0..1 | |
| evidence_067 | Boolean | 0..1 | |
| evidence_068 | Boolean | 0..1 | |
| evidence_069 | Boolean | 0..1 | |
| evidence_070 | Boolean | 0..1 | |
| evidence_071 | Boolean | 0..1 | |
| evidence_072 | Boolean | 0..1 | |
| evidence_073 | Boolean | 0..1 | |
| evidence_074 | Boolean | 0..1 | |
| evidence_075 | Boolean | 0..1 | |
| evidence_076 | Boolean | 0..1 | |
| evidence_077 | Boolean | 0..1 | |
| evidence_078 | Boolean | 0..1 | |
| evidence_079 | Boolean | 0..1 | |
| evidence_080 | Boolean | 0..1 | |

## Invariants

### m18_guard_001

```filament
self.evidence_001 = true
```

### m18_guard_002

```filament
self.evidence_002 = true
```

### m18_guard_003

```filament
self.evidence_003 = true
```

### m18_guard_004

```filament
self.evidence_004 = true
```

### m18_guard_005

```filament
self.evidence_005 = true
```

### m18_guard_006

```filament
self.evidence_006 = true
```

### m18_guard_007

```filament
self.evidence_007 = true
```

### m18_guard_008

```filament
self.evidence_008 = true
```

### m18_guard_009

```filament
self.evidence_009 = true
```

### m18_guard_010

```filament
self.evidence_010 = true
```

### m18_guard_011

```filament
self.evidence_011 = true
```

### m18_guard_012

```filament
self.evidence_012 = true
```

### m18_guard_013

```filament
self.evidence_013 = true
```

### m18_guard_014

```filament
self.evidence_014 = true
```

### m18_guard_015

```filament
self.evidence_015 = true
```

### m18_guard_016

```filament
self.evidence_016 = true
```

### m18_guard_017

```filament
self.evidence_017 = true
```

### m18_guard_018

```filament
self.evidence_018 = true
```

### m18_guard_019

```filament
self.evidence_019 = true
```

### m18_guard_020

```filament
self.evidence_020 = true
```

### m18_guard_021

```filament
self.evidence_021 = true
```

### m18_guard_022

```filament
self.evidence_022 = true
```

### m18_guard_023

```filament
self.evidence_023 = true
```

### m18_guard_024

```filament
self.evidence_024 = true and self.ordinary_retry_eligible = true
```

### m18_guard_025

```filament
self.evidence_025 = true or self.managed_failure_due = true
```

### m18_guard_026

```filament
self.evidence_026 = true
```

### m18_guard_027

```filament
self.evidence_027 = true
```

### m18_guard_028

```filament
self.evidence_028 = true
```

### m18_guard_029

```filament
self.evidence_029 = true
```

### m18_guard_030

```filament
self.evidence_030 = true
```

### m18_guard_031

```filament
self.evidence_031 = true
```

### m18_guard_032

```filament
self.evidence_032 = true
```

### m18_guard_033

```filament
self.evidence_033 = true
```

### m18_guard_034

```filament
self.evidence_034 = true
```

### m18_guard_035

```filament
self.evidence_035 = true
```

### m18_guard_036

```filament
self.evidence_036 = true
```

### m18_guard_037

```filament
self.evidence_037 = true
```

### m18_guard_038

```filament
self.evidence_038 = true
```

### m18_guard_039

```filament
self.evidence_039 = true
```

### m18_guard_040

```filament
self.evidence_040 = true
```

### m18_guard_041

```filament
self.evidence_041 = true
```

### m18_guard_042

```filament
self.evidence_042 = true
```

### m18_guard_043

```filament
self.evidence_043 = true
```

### m18_guard_044

```filament
self.evidence_044 = true
```

### m18_guard_045

```filament
self.evidence_045 = true
```

### m18_guard_046

```filament
self.evidence_046 = true
```

### m18_guard_047

```filament
self.evidence_047 = true
```

### m18_guard_048

```filament
self.evidence_048 = true
```

### m18_guard_049

```filament
self.evidence_049 = true
```

### m18_guard_050

```filament
self.evidence_050 = true
```

### m18_guard_051

```filament
self.evidence_051 = true
```

### m18_guard_052

```filament
self.evidence_052 = true
```

### m18_guard_053

```filament
self.evidence_053 = true
```

### m18_guard_054

```filament
self.evidence_054 = true
```

### m18_guard_055

```filament
self.evidence_055 = true
```

### m18_guard_056

```filament
self.evidence_056 = true
```

### m18_guard_057

```filament
self.evidence_057 = true
```

### m18_guard_058

```filament
self.evidence_058 = true
```

### m18_guard_059

```filament
self.evidence_059 = true
```

### m18_guard_060

```filament
self.evidence_060 = true
```

### m18_guard_061

```filament
self.evidence_061 = true
```

### m18_guard_062

```filament
self.evidence_062 = true
```

### m18_guard_063

```filament
self.evidence_063 = true
```

### m18_guard_064

```filament
self.evidence_064 = true
```

### m18_guard_065

```filament
self.evidence_065 = true
```

### m18_guard_066

```filament
self.evidence_066 = true
```

### m18_guard_067

```filament
self.evidence_067 = true
```

### m18_guard_068

```filament
self.evidence_068 = true
```

### m18_guard_069

```filament
self.evidence_069 = true
```

### m18_guard_070

```filament
self.evidence_070 = true
```

### m18_guard_071

```filament
self.evidence_071 = true
```

### m18_guard_072

```filament
self.evidence_072 = true
```

### m18_guard_073

```filament
self.evidence_073 = true
```

### m18_guard_074

```filament
self.evidence_074 = true
```

### m18_guard_075

```filament
self.evidence_075 = true
```

### m18_guard_076

```filament
self.evidence_076 = true
```

### m18_guard_077

```filament
self.evidence_077 = true
```

### m18_guard_078

```filament
self.evidence_078 = true
```

### m18_guard_079

```filament
self.evidence_079 = true
```

### m18_guard_080

```filament
self.evidence_080 = true
```

## Operations

### m18_step_001

Source `M18-T01`. Actor Hook consumer or Watcher. Trigger E096 `message.claimed`. The applied evidence is **G1, G2, G3**. Source effects: Move to in-flight under an attempt lease (P1 or P2); AttemptStarted receipt. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_001

### m18_step_002

Source `M18-T02`. Actor any consumer. Trigger E096 `message.claimed`. The applied evidence is **not G1 (another custodian holds it)**. Source effects: None; the claim is refused. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_002

### m18_step_003

Source `M18-T03`. Actor any consumer. Trigger E096 `message.claimed`. The applied evidence is **not G2**. Source effects: None; claim refused, oldest first is kept. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_003

### m18_step_004

Source `M18-T04`. Actor Relay consumer. Trigger E365 `message.undecodable`. The applied evidence is **none**. Source effects: Store raw bytes and reason. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_004

### m18_step_005

Source `M18-T04`. Actor Relay consumer. Trigger E365 `message.undecodable`. The applied evidence is **none**. Source effects: Store raw bytes and reason. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_005

### m18_step_006

Source `M18-T05`. Actor Relay managed delivery. Trigger E370 `managed.authority_checked`. The applied evidence is **G4**. Source effects: Record old and new identities; Removed receipt with cause superseded. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_006

### m18_step_007

Source `M18-T06`. Actor Relay managed delivery. Trigger E370 `managed.authority_checked`. The applied evidence is **none**. Source effects: Start or continue P11; later ordered messages for the recipient wait. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_007

### m18_step_008

Source `M18-T07`. Actor Route selector. Trigger E135 `route.selected`. The applied evidence is **G5**. Source effects: Open an M19 attempt. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_008

### m18_step_009

Source `M18-T08`. Actor Route selector. Trigger E135 `route.selected`. The applied evidence is **G5 = no eligible route**. Source effects: Record cause; P10 runs in M19. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_009

### m18_step_010

Source `M18-T09`. Actor Route adapter. Trigger E368 `route.not_sent`. The applied evidence is **G6**. Source effects: None. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_010

### m18_step_011

Source `M18-T10`. Actor Route adapter. Trigger E097 `message.held`. The applied evidence is **none**. Source effects: Renew the attempt lease while the hold is open, up to P5 or P7. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_011

### m18_step_012

Source `M18-T11`. Actor Route adapter. Trigger E364 `message.submitted`. The applied evidence is **G7**. Source effects: None. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_012

### m18_step_013

Source `M18-T12`. Actor Relay managed delivery. Trigger E106 `message.superseded`. The applied evidence is **G4**. Source effects: As T05. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_013

### m18_step_014

Source `M18-T13`. Actor Receiver or native harness. Trigger E136 `route.approval_changed`. The applied evidence is **none**. Source effects: Continue the same attempt. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_014

### m18_step_015

Source `M18-T14`. Actor Receiver. Trigger E136 `route.approval_changed`. The applied evidence is **none**. Source effects: Store reason. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_015

### m18_step_016

Source `M18-T16`. Actor Relay clock. Trigger E138 `route.deadline_elapsed`. The applied evidence is **not G8**. Source effects: Store reason. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_016

### m18_step_017

Source `M18-T18`. Actor Route adapter. Trigger E098 `message.delivered`. The applied evidence is **G9**. Source effects: Delivered receipt. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_017

### m18_step_018

Source `M18-T19`. Actor Route adapter. Trigger E099 `message.delivery_uncertain`. The applied evidence is **none**. Source effects: Start P8; the lease is renewed only until P8. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_018

### m18_step_019

Source `M18-T20`. Actor Route adapter. Trigger E368 `route.not_sent`. The applied evidence is **G6**. Source effects: None. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_019

### m18_step_020

Source `M18-T22`. Actor Native adapter. Trigger E137 `route.proof_observed`. The applied evidence is **G9**. Source effects: Delivered receipt. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_020

### m18_step_021

Source `M18-T23`. Actor Native recipient or verified observer. Trigger E101 `message.consumed`. The applied evidence is **G10**. Source effects: none. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_021

### m18_step_022

Source `M18-T25`. Actor Relay clock. Trigger E138 `route.deadline_elapsed`. The applied evidence is **not G11**. Source effects: Keep evidence; M20 Failed. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_022

### m18_step_023

Source `M18-T28`. Actor Native recipient or verified observer. Trigger E101 `message.consumed`. The applied evidence is **G10**. Source effects: none. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_023

### m18_step_024

Source `M18-T29` ordinary arm only. Actor Relay clock, Route adapter. Trigger E138 `route.deadline_elapsed`. G13 requires positive removal AND authoritative no-late-application readback, plus affirmative ordinary retry eligibility. Managed take-back uses m18_step_025 and records Failed/removal proof; never Requeued.

Pre: m18_guard_024

### m18_step_025

Source `M18-T30` and managed `M18-T29`. Actor Relay clock/native adapter. Trigger E138 `route.deadline_elapsed`. Exact original managed P4 expiry or verified take-back commits M20 Failed once and retains original evidence/quarantine, possible-effect fence, M22 projection and notification intent. Ordinary T30 retains its owning proof rules.

Pre: m18_guard_025

### m18_step_026

Source `M18-T31`. Actor Relay store. Trigger E102 `message.acknowledged`. The applied evidence is **G14**. Source effects: Acknowledged receipt with the consumption proof. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_026

### m18_step_027

Source `M18-T32`. Actor Relay clock; any pop or watcher sweep. Trigger E103 `message.expired`. The applied evidence is **G15**. Source effects: Redelivered receipt. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_027

### m18_step_028

Source `M18-T32`. Actor Relay clock; any pop or watcher sweep. Trigger E103 `message.expired`. The applied evidence is **G15**. Source effects: Redelivered receipt. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_028

### m18_step_029

Source `M18-T32`. Actor Relay clock; any pop or watcher sweep. Trigger E103 `message.expired`. The applied evidence is **G15**. Source effects: Redelivered receipt. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_029

### m18_step_030

Source `M18-T33`. Actor Relay clock. Trigger E103 `message.expired`. The applied evidence is **not G15**. Source effects: Store reason. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_030

### m18_step_031

Source `M18-T33`. Actor Relay clock. Trigger E103 `message.expired`. The applied evidence is **not G15**. Source effects: Store reason. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_031

### m18_step_032

Source `M18-T33`. Actor Relay clock. Trigger E103 `message.expired`. The applied evidence is **not G15**. Source effects: Store reason. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_032

### m18_step_033

Source `M18-T36`. Actor Relay recovery. Trigger E104 `message.dead_lettered`. The applied evidence is **none**. Source effects: Store reason. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_033

### m18_step_034

Source `M18-T37`. Actor Explicit reader. Trigger E140 `message.removed`. The applied evidence is **G17**. Source effects: Removed receipt after the reader confirms it printed; until then the message is Claimed. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_034

### m18_step_035

Source `M18-T39`. Actor Relay managed delivery. Trigger E106 `message.superseded`. The applied evidence is **G4**. Source effects: As T05. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_035

### m18_step_036

Source `M18-T39`. Actor Relay managed delivery. Trigger E106 `message.superseded`. The applied evidence is **G4**. Source effects: As T05. The owning requirements specify the permitted effect and its proof obligations.

Pre: m18_guard_036

### m18_step_037

Source `M18-T15`. Actor Relay clock. Trigger E138 `route.deadline_elapsed`. Verified guard: Exact route timeout and provider verifies prior hold cannot apply; below authorized hold count. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_037

### m18_step_038

Source `M18-T15`. Actor Relay clock. Trigger E138 `route.deadline_elapsed`. Verified guard: Prior receiver may still act or absence is unknown; retain original custody. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_038

### m18_step_039

Source `M18-T17`. Actor Watcher. Trigger E116 `registration.replaced`. Verified guard: Require exact verified process exit or final nonexecution for the original held attempt. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_039

### m18_step_040

Source `M18-T17`. Actor Watcher. Trigger E119 `registration.retired`. Verified guard: Require exact verified process exit or final nonexecution for the original held attempt. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_040

### m18_step_041

Source `M18-T17`. Actor Watcher. Trigger E066 `lane.session_ended`. Verified guard: Require exact verified process exit or final nonexecution for the original held attempt. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_041

### m18_step_042

Source `M18-T21`. Actor Receiver; Route adapter. Trigger E136 `route.approval_changed`. Verified guard: Exact authenticated receiver denial. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_042

### m18_step_043

Source `M18-T21`. Actor Receiver; Route adapter. Trigger E369 `route.undeliverable`. Verified guard: Authoritative original attempt is undeliverable. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_043

### m18_step_044

Source `M18-T24`. Actor Relay clock. Trigger E138 `route.deadline_elapsed`. Verified guard: Ordinary timing with independently verified final no-effect and eligible retry. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_044

### m18_step_045

Source `M18-T24`. Actor Relay clock. Trigger E138 `route.deadline_elapsed`. Verified guard: Native execution may still occur or absence is unresolved; keep original claim. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_045

### m18_step_046

Source `M18-T26`. Actor Relay store. Trigger E098 `message.delivered`. Verified guard: Exact acceptance receipt for a route whose contract settles at acceptance; same atomic custody projection. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_046

### m18_step_047

Source `M18-T27`. Actor Relay store. Trigger E098 `message.delivered`. Verified guard: The exact route requires a separate matching native consumption proof. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_047

### m18_step_048

Source `M18-T34`. Actor Relay store. Trigger E100 `message.requeued`. Verified guard: Same atomic store transition retains original order and ID. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_048

### m18_step_049

Source `M18-T35`. Actor Watcher under M22. Trigger E107 `message.forwarded`. Verified guard: Verified unique successor plus prior custody fence; same original entered verified forwarding. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_049

### m18_step_050

Source `M18-T40`. Actor Native adapter. Trigger E137 `route.proof_observed`. Verified guard: Late proof for exact original is historical evidence only. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_050

### m18_step_051

Source `M18-T40`. Actor Native adapter. Trigger E101 `message.consumed`. Verified guard: Late proof for exact original is historical evidence only. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_051

### m18_step_052

Source `M18-T40`. Actor Native adapter. Trigger E137 `route.proof_observed`. Verified guard: Late proof for exact original is historical evidence only. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_052

### m18_step_053

Source `M18-T40`. Actor Native adapter. Trigger E101 `message.consumed`. Verified guard: Late proof for exact original is historical evidence only. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_053

### m18_step_054

Source `M18-T41`. Actor any. Trigger E102 `message.acknowledged`. Verified guard: Attempt identity does not match the current custodian; record observation without applying. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_054

### m18_step_055

Source `M18-T41`. Actor any. Trigger E100 `message.requeued`. Verified guard: Attempt identity does not match the current custodian; record observation without applying. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_055

### m18_step_056

Source `M18-T41`. Actor any. Trigger E098 `message.delivered`. Verified guard: Attempt identity does not match the current custodian; record observation without applying. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_056

### m18_step_057

Source `M18-T41`. Actor any. Trigger E102 `message.acknowledged`. Verified guard: Attempt identity does not match the current custodian; record observation without applying. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_057

### m18_step_058

Source `M18-T41`. Actor any. Trigger E100 `message.requeued`. Verified guard: Attempt identity does not match the current custodian; record observation without applying. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_058

### m18_step_059

Source `M18-T41`. Actor any. Trigger E098 `message.delivered`. Verified guard: Attempt identity does not match the current custodian; record observation without applying. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_059

### m18_step_060

Source `M18-T41`. Actor any. Trigger E102 `message.acknowledged`. Verified guard: Attempt identity does not match the current custodian; record observation without applying. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_060

### m18_step_061

Source `M18-T41`. Actor any. Trigger E100 `message.requeued`. Verified guard: Attempt identity does not match the current custodian; record observation without applying. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_061

### m18_step_062

Source `M18-T41`. Actor any. Trigger E098 `message.delivered`. Verified guard: Attempt identity does not match the current custodian; record observation without applying. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_062

### m18_step_063

Source `M18-T41`. Actor any. Trigger E102 `message.acknowledged`. Verified guard: Attempt identity does not match the current custodian; record observation without applying. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_063

### m18_step_064

Source `M18-T41`. Actor any. Trigger E100 `message.requeued`. Verified guard: Attempt identity does not match the current custodian; record observation without applying. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_064

### m18_step_065

Source `M18-T41`. Actor any. Trigger E098 `message.delivered`. Verified guard: Attempt identity does not match the current custodian; record observation without applying. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_065

### m18_step_066

Source `M18-T41`. Actor any. Trigger E102 `message.acknowledged`. Verified guard: Attempt identity does not match the current custodian; record observation without applying. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_066

### m18_step_067

Source `M18-T41`. Actor any. Trigger E100 `message.requeued`. Verified guard: Attempt identity does not match the current custodian; record observation without applying. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_067

### m18_step_068

Source `M18-T41`. Actor any. Trigger E098 `message.delivered`. Verified guard: Attempt identity does not match the current custodian; record observation without applying. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_068

### m18_step_069

Source `M18-T41`. Actor any. Trigger E102 `message.acknowledged`. Verified guard: Attempt identity does not match the current custodian; record observation without applying. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_069

### m18_step_070

Source `M18-T41`. Actor any. Trigger E100 `message.requeued`. Verified guard: Attempt identity does not match the current custodian; record observation without applying. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_070

### m18_step_071

Source `M18-T41`. Actor any. Trigger E098 `message.delivered`. Verified guard: Attempt identity does not match the current custodian; record observation without applying. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_071

### m18_step_072

Source `M18-T41`. Actor any. Trigger E102 `message.acknowledged`. Verified guard: Attempt identity does not match the current custodian; record observation without applying. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_072

### m18_step_073

Source `M18-T41`. Actor any. Trigger E100 `message.requeued`. Verified guard: Attempt identity does not match the current custodian; record observation without applying. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_073

### m18_step_074

Source `M18-T41`. Actor any. Trigger E098 `message.delivered`. Verified guard: Attempt identity does not match the current custodian; record observation without applying. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_074

### m18_step_075

Source `M18-T41`. Actor any. Trigger E102 `message.acknowledged`. Verified guard: Attempt identity does not match the current custodian; record observation without applying. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_075

### m18_step_076

Source `M18-T41`. Actor any. Trigger E100 `message.requeued`. Verified guard: Attempt identity does not match the current custodian; record observation without applying. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_076

### m18_step_077

Source `M18-T41`. Actor any. Trigger E098 `message.delivered`. Verified guard: Attempt identity does not match the current custodian; record observation without applying. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_077

### m18_step_078

Source `M18-T42`. Actor Watcher. Trigger E104 `message.dead_lettered`. Verified guard: Store proved reply original absent or original sender unregistered and records exact typed cause. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_078

### m18_step_079

Source `M18-T43`. Actor Relay clock; Authorized operator. Trigger E375 `retention.expired`. Verified guard: Apply only retention or replay link in M22; keep terminal custody disposition. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_079

### m18_step_080

Source `M18-T43`. Actor Relay clock; Authorized operator. Trigger E139 `message.replay_authorized`. Verified guard: Apply only retention or replay link in M22; keep terminal custody disposition. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m18_guard_080

## States

| State | Description |
|---|---|
| Inbox | Declared draft projection state. |
| Acknowledged | Declared terminal outcome. |
| Superseded | Declared terminal outcome. |
| DeadLettered | Declared terminal outcome. |
| Removed | Declared terminal outcome. |
| Claimed | Declared draft projection state. |
| Preparing | Declared draft projection state. |
| Requeued | Declared draft projection state. |
| Held | Declared draft projection state. |
| Submitted | Declared draft projection state. |
| Accepted | Declared draft projection state. |
| Unconfirmed | Declared draft projection state. |
| Consumed | Declared draft projection state. |
| AwaitingConsumption | Declared draft projection state. |
| Forwarded | Declared draft projection state. |

## Transitions

| From | To | Trigger | Guard | Emits |
|---|---|---|---|---|
| Inbox | Claimed | m18_step_001 | m18_guard_001 | |
| Inbox | Inbox | m18_step_002 | m18_guard_002 | |
| Inbox | Inbox | m18_step_003 | m18_guard_003 | |
| Inbox | DeadLettered | m18_step_004 | m18_guard_004 | |
| Claimed | DeadLettered | m18_step_005 | m18_guard_005 | |
| Claimed | Superseded | m18_step_006 | m18_guard_006 | |
| Claimed | Requeued | m18_step_007 | m18_guard_007 | |
| Claimed | Preparing | m18_step_008 | m18_guard_008 | |
| Claimed | Requeued | m18_step_009 | m18_guard_009 | |
| Preparing | Requeued | m18_step_010 | m18_guard_010 | |
| Preparing | Held | m18_step_011 | m18_guard_011 | |
| Preparing | Submitted | m18_step_012 | m18_guard_012 | |
| Preparing | Superseded | m18_step_013 | m18_guard_013 | |
| Held | Preparing | m18_step_014 | m18_guard_014 | |
| Held | DeadLettered | m18_step_015 | m18_guard_015 | |
| Held | DeadLettered | m18_step_016 | m18_guard_016 | |
| Submitted | Accepted | m18_step_017 | m18_guard_017 | |
| Submitted | Unconfirmed | m18_step_018 | m18_guard_018 | |
| Submitted | Requeued | m18_step_019 | m18_guard_019 | |
| Unconfirmed | Accepted | m18_step_020 | m18_guard_020 | |
| Unconfirmed | Consumed | m18_step_021 | m18_guard_021 | |
| Unconfirmed | DeadLettered | m18_step_022 | m18_guard_022 | |
| AwaitingConsumption | Consumed | m18_step_023 | m18_guard_023 | |
| AwaitingConsumption | Requeued | m18_step_024 | m18_guard_024 | |
| AwaitingConsumption | DeadLettered | m18_step_025 | m18_guard_025 | |
| Consumed | Acknowledged | m18_step_026 | m18_guard_026 | |
| Claimed | Requeued | m18_step_027 | m18_guard_027 | |
| Preparing | Requeued | m18_step_028 | m18_guard_028 | |
| Submitted | Requeued | m18_step_029 | m18_guard_029 | |
| Claimed | DeadLettered | m18_step_030 | m18_guard_030 | |
| Preparing | DeadLettered | m18_step_031 | m18_guard_031 | |
| Submitted | DeadLettered | m18_step_032 | m18_guard_032 | |
| Inbox | DeadLettered | m18_step_033 | m18_guard_033 | |
| Inbox | Removed | m18_step_034 | m18_guard_034 | |
| Inbox | Superseded | m18_step_035 | m18_guard_035 | |
| Claimed | Superseded | m18_step_036 | m18_guard_036 | |
| Held | Requeued | m18_step_037 | m18_guard_037 | |
| Held | Held | m18_step_038 | m18_guard_038 | |
| Held | Requeued | m18_step_039 | m18_guard_039 | |
| Held | Requeued | m18_step_040 | m18_guard_040 | |
| Held | Requeued | m18_step_041 | m18_guard_041 | |
| Submitted | DeadLettered | m18_step_042 | m18_guard_042 | |
| Submitted | DeadLettered | m18_step_043 | m18_guard_043 | |
| Unconfirmed | Requeued | m18_step_044 | m18_guard_044 | |
| Unconfirmed | Unconfirmed | m18_step_045 | m18_guard_045 | |
| Accepted | Acknowledged | m18_step_046 | m18_guard_046 | |
| Accepted | AwaitingConsumption | m18_step_047 | m18_guard_047 | |
| Requeued | Inbox | m18_step_048 | m18_guard_048 | |
| Inbox | Forwarded | m18_step_049 | m18_guard_049 | |
| Acknowledged | Acknowledged | m18_step_050 | m18_guard_050 | |
| Acknowledged | Acknowledged | m18_step_051 | m18_guard_051 | |
| DeadLettered | DeadLettered | m18_step_052 | m18_guard_052 | |
| DeadLettered | DeadLettered | m18_step_053 | m18_guard_053 | |
| Claimed | Claimed | m18_step_054 | m18_guard_054 | |
| Claimed | Claimed | m18_step_055 | m18_guard_055 | |
| Claimed | Claimed | m18_step_056 | m18_guard_056 | |
| Preparing | Preparing | m18_step_057 | m18_guard_057 | |
| Preparing | Preparing | m18_step_058 | m18_guard_058 | |
| Preparing | Preparing | m18_step_059 | m18_guard_059 | |
| Held | Held | m18_step_060 | m18_guard_060 | |
| Held | Held | m18_step_061 | m18_guard_061 | |
| Held | Held | m18_step_062 | m18_guard_062 | |
| Submitted | Submitted | m18_step_063 | m18_guard_063 | |
| Submitted | Submitted | m18_step_064 | m18_guard_064 | |
| Submitted | Submitted | m18_step_065 | m18_guard_065 | |
| Unconfirmed | Unconfirmed | m18_step_066 | m18_guard_066 | |
| Unconfirmed | Unconfirmed | m18_step_067 | m18_guard_067 | |
| Unconfirmed | Unconfirmed | m18_step_068 | m18_guard_068 | |
| Accepted | Accepted | m18_step_069 | m18_guard_069 | |
| Accepted | Accepted | m18_step_070 | m18_guard_070 | |
| Accepted | Accepted | m18_step_071 | m18_guard_071 | |
| AwaitingConsumption | AwaitingConsumption | m18_step_072 | m18_guard_072 | |
| AwaitingConsumption | AwaitingConsumption | m18_step_073 | m18_guard_073 | |
| AwaitingConsumption | AwaitingConsumption | m18_step_074 | m18_guard_074 | |
| Consumed | Consumed | m18_step_075 | m18_guard_075 | |
| Consumed | Consumed | m18_step_076 | m18_guard_076 | |
| Consumed | Consumed | m18_step_077 | m18_guard_077 | |
| Claimed | DeadLettered | m18_step_078 | m18_guard_078 | |
| DeadLettered | DeadLettered | m18_step_079 | m18_guard_079 | |
| DeadLettered | DeadLettered | m18_step_080 | m18_guard_080 | |

## Unbound source rows

| Source row | Disposition |
|---|---|
| M18-T38 | No unambiguous primary catalogue trigger |
