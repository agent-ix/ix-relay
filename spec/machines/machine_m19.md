---
id: M19
title: "M19 m19 typed operating model"
type: state_machine
object: state_machine
relationships:
  - type: references
    target: ix://agent-ix/ix-relay/subject_m19
  - type: consumes
    target: ix://agent-ix/ix-relay/E097
  - type: consumes
    target: ix://agent-ix/ix-relay/E098
  - type: consumes
    target: ix://agent-ix/ix-relay/E099
  - type: consumes
    target: ix://agent-ix/ix-relay/E101
  - type: consumes
    target: ix://agent-ix/ix-relay/E135
  - type: consumes
    target: ix://agent-ix/ix-relay/E136
  - type: consumes
    target: ix://agent-ix/ix-relay/E137
  - type: consumes
    target: ix://agent-ix/ix-relay/E138
  - type: consumes
    target: ix://agent-ix/ix-relay/E364
  - type: consumes
    target: ix://agent-ix/ix-relay/E367
  - type: consumes
    target: ix://agent-ix/ix-relay/E368
  - type: consumes
    target: ix://agent-ix/ix-relay/E369
  - type: raises
    target: ix://agent-ix/ix-relay/E098
  - type: raises
    target: ix://agent-ix/ix-relay/E364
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
    target: ix://agent-ix/ix-relay/E103
operating_contract:
  owner: ix://agent-ix/ix-relay/FR-1582
  subject: ix://agent-ix/ix-relay/subject_m19
  common_contract: ix://agent-ix/dev-team/FR-020
  common_revision: "aba3ce767b18eb268c1bbbb18876d9297d0da7a9"
  initial_state: Selected
  terminal_states: ["Consumed","NotSent","Denied","Expired","Undeliverable","AcceptedTerminal"]
  actors:
    - id: actor_01
      authority: ix://agent-ix/ix-relay/FR-1582
    - id: actor_02
      authority: ix://agent-ix/ix-relay/FR-1582
    - id: actor_03
      authority: ix://agent-ix/ix-relay/FR-1582
    - id: actor_04
      authority: ix://agent-ix/ix-relay/FR-1582
    - id: actor_05
      authority: ix://agent-ix/ix-relay/FR-1582
    - id: actor_06
      authority: ix://agent-ix/ix-relay/FR-1582
    - id: actor_07
      authority: ix://agent-ix/ix-relay/FR-1582
  transitions:
    - id: m19_step_001
      operation: m19_step_001
      event: ix://agent-ix/ix-relay/E135
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_002
      operation: m19_step_002
      event: ix://agent-ix/ix-relay/E367
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_003
      operation: m19_step_003
      event: ix://agent-ix/ix-relay/E138
      actor: actor_03
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_004
      operation: m19_step_004
      event: ix://agent-ix/ix-relay/E369
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_005
      operation: m19_step_005
      event: ix://agent-ix/ix-relay/E369
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_006
      operation: m19_step_006
      event: ix://agent-ix/ix-relay/E368
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_007
      operation: m19_step_007
      event: ix://agent-ix/ix-relay/E097
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_008
      operation: m19_step_008
      event: ix://agent-ix/ix-relay/E136
      actor: actor_05
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E364"]
    - id: m19_step_009
      operation: m19_step_009
      event: ix://agent-ix/ix-relay/E136
      actor: actor_06
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_010
      operation: m19_step_010
      event: ix://agent-ix/ix-relay/E138
      actor: actor_03
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_011
      operation: m19_step_011
      event: ix://agent-ix/ix-relay/E364
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_012
      operation: m19_step_012
      event: ix://agent-ix/ix-relay/E098
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_013
      operation: m19_step_013
      event: ix://agent-ix/ix-relay/E368
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_014
      operation: m19_step_014
      event: ix://agent-ix/ix-relay/E099
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_015
      operation: m19_step_015
      event: ix://agent-ix/ix-relay/E136
      actor: actor_06
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_016
      operation: m19_step_016
      event: ix://agent-ix/ix-relay/E369
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_017
      operation: m19_step_017
      event: ix://agent-ix/ix-relay/E137
      actor: actor_07
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E098"]
    - id: m19_step_018
      operation: m19_step_018
      event: ix://agent-ix/ix-relay/E101
      actor: actor_07
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_019
      operation: m19_step_019
      event: ix://agent-ix/ix-relay/E138
      actor: actor_03
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_020
      operation: m19_step_020
      event: ix://agent-ix/ix-relay/E101
      actor: actor_07
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_021
      operation: m19_step_021
      event: ix://agent-ix/ix-relay/E138
      actor: actor_03
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_022
      operation: m19_step_022
      event: ix://agent-ix/ix-relay/E367
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_023
      operation: m19_step_023
      event: ix://agent-ix/ix-relay/E098
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_024
      operation: m19_step_024
      event: ix://agent-ix/ix-relay/E098
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_025
      operation: m19_step_025
      event: ix://agent-ix/ix-relay/E116
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_026
      operation: m19_step_026
      event: ix://agent-ix/ix-relay/E117
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_027
      operation: m19_step_027
      event: ix://agent-ix/ix-relay/E118
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_028
      operation: m19_step_028
      event: ix://agent-ix/ix-relay/E119
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_029
      operation: m19_step_029
      event: ix://agent-ix/ix-relay/E120
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_030
      operation: m19_step_030
      event: ix://agent-ix/ix-relay/E116
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_031
      operation: m19_step_031
      event: ix://agent-ix/ix-relay/E117
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_032
      operation: m19_step_032
      event: ix://agent-ix/ix-relay/E118
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_033
      operation: m19_step_033
      event: ix://agent-ix/ix-relay/E119
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_034
      operation: m19_step_034
      event: ix://agent-ix/ix-relay/E120
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_035
      operation: m19_step_035
      event: ix://agent-ix/ix-relay/E116
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_036
      operation: m19_step_036
      event: ix://agent-ix/ix-relay/E117
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_037
      operation: m19_step_037
      event: ix://agent-ix/ix-relay/E118
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_038
      operation: m19_step_038
      event: ix://agent-ix/ix-relay/E119
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_039
      operation: m19_step_039
      event: ix://agent-ix/ix-relay/E120
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_040
      operation: m19_step_040
      event: ix://agent-ix/ix-relay/E116
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_041
      operation: m19_step_041
      event: ix://agent-ix/ix-relay/E117
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_042
      operation: m19_step_042
      event: ix://agent-ix/ix-relay/E118
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_043
      operation: m19_step_043
      event: ix://agent-ix/ix-relay/E119
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_044
      operation: m19_step_044
      event: ix://agent-ix/ix-relay/E120
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_045
      operation: m19_step_045
      event: ix://agent-ix/ix-relay/E116
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_046
      operation: m19_step_046
      event: ix://agent-ix/ix-relay/E117
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_047
      operation: m19_step_047
      event: ix://agent-ix/ix-relay/E118
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_048
      operation: m19_step_048
      event: ix://agent-ix/ix-relay/E119
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_049
      operation: m19_step_049
      event: ix://agent-ix/ix-relay/E120
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_050
      operation: m19_step_050
      event: ix://agent-ix/ix-relay/E103
      actor: actor_03
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_051
      operation: m19_step_051
      event: ix://agent-ix/ix-relay/E103
      actor: actor_03
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_052
      operation: m19_step_052
      event: ix://agent-ix/ix-relay/E103
      actor: actor_03
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_053
      operation: m19_step_053
      event: ix://agent-ix/ix-relay/E103
      actor: actor_03
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_054
      operation: m19_step_054
      event: ix://agent-ix/ix-relay/E103
      actor: actor_03
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_055
      operation: m19_step_055
      event: ix://agent-ix/ix-relay/E103
      actor: actor_03
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_056
      operation: m19_step_056
      event: ix://agent-ix/ix-relay/E103
      actor: actor_03
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_057
      operation: m19_step_057
      event: ix://agent-ix/ix-relay/E103
      actor: actor_03
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_058
      operation: m19_step_058
      event: ix://agent-ix/ix-relay/E137
      actor: actor_07
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_059
      operation: m19_step_059
      event: ix://agent-ix/ix-relay/E101
      actor: actor_07
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_060
      operation: m19_step_060
      event: ix://agent-ix/ix-relay/E137
      actor: actor_07
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_061
      operation: m19_step_061
      event: ix://agent-ix/ix-relay/E101
      actor: actor_07
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_062
      operation: m19_step_062
      event: ix://agent-ix/ix-relay/E137
      actor: actor_07
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_063
      operation: m19_step_063
      event: ix://agent-ix/ix-relay/E101
      actor: actor_07
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_064
      operation: m19_step_064
      event: ix://agent-ix/ix-relay/E137
      actor: actor_07
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_065
      operation: m19_step_065
      event: ix://agent-ix/ix-relay/E101
      actor: actor_07
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_066
      operation: m19_step_066
      event: ix://agent-ix/ix-relay/E137
      actor: actor_07
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_067
      operation: m19_step_067
      event: ix://agent-ix/ix-relay/E101
      actor: actor_07
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_068
      operation: m19_step_068
      event: ix://agent-ix/ix-relay/E137
      actor: actor_07
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m19_step_069
      operation: m19_step_069
      event: ix://agent-ix/ix-relay/E101
      actor: actor_07
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
  guards:
    - clause: m19_guard_001
      evidence:
        - fact: ix://agent-ix/ix-relay/E135
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_002
      evidence:
        - fact: ix://agent-ix/ix-relay/E367
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_003
      evidence:
        - fact: ix://agent-ix/ix-relay/E138
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_004
      evidence:
        - fact: ix://agent-ix/ix-relay/E369
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_005
      evidence:
        - fact: ix://agent-ix/ix-relay/E369
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_006
      evidence:
        - fact: ix://agent-ix/ix-relay/E368
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_007
      evidence:
        - fact: ix://agent-ix/ix-relay/E097
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_008
      evidence:
        - fact: ix://agent-ix/ix-relay/E136
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_009
      evidence:
        - fact: ix://agent-ix/ix-relay/E136
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_010
      evidence:
        - fact: ix://agent-ix/ix-relay/E138
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_011
      evidence:
        - fact: ix://agent-ix/ix-relay/E364
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_012
      evidence:
        - fact: ix://agent-ix/ix-relay/E098
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_013
      evidence:
        - fact: ix://agent-ix/ix-relay/E368
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_014
      evidence:
        - fact: ix://agent-ix/ix-relay/E099
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_015
      evidence:
        - fact: ix://agent-ix/ix-relay/E136
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_016
      evidence:
        - fact: ix://agent-ix/ix-relay/E369
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_017
      evidence:
        - fact: ix://agent-ix/ix-relay/E137
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_018
      evidence:
        - fact: ix://agent-ix/ix-relay/E101
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_019
      evidence:
        - fact: ix://agent-ix/ix-relay/E138
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_020
      evidence:
        - fact: ix://agent-ix/ix-relay/E101
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_021
      evidence:
        - fact: ix://agent-ix/ix-relay/E138
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_022
      evidence:
        - fact: ix://agent-ix/ix-relay/E367
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_023
      evidence:
        - fact: ix://agent-ix/ix-relay/E098
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_024
      evidence:
        - fact: ix://agent-ix/ix-relay/E098
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_025
      evidence:
        - fact: ix://agent-ix/ix-relay/E116
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_026
      evidence:
        - fact: ix://agent-ix/ix-relay/E117
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_027
      evidence:
        - fact: ix://agent-ix/ix-relay/E118
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_028
      evidence:
        - fact: ix://agent-ix/ix-relay/E119
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_029
      evidence:
        - fact: ix://agent-ix/ix-relay/E120
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_030
      evidence:
        - fact: ix://agent-ix/ix-relay/E116
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_031
      evidence:
        - fact: ix://agent-ix/ix-relay/E117
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_032
      evidence:
        - fact: ix://agent-ix/ix-relay/E118
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_033
      evidence:
        - fact: ix://agent-ix/ix-relay/E119
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_034
      evidence:
        - fact: ix://agent-ix/ix-relay/E120
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_035
      evidence:
        - fact: ix://agent-ix/ix-relay/E116
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_036
      evidence:
        - fact: ix://agent-ix/ix-relay/E117
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_037
      evidence:
        - fact: ix://agent-ix/ix-relay/E118
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_038
      evidence:
        - fact: ix://agent-ix/ix-relay/E119
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_039
      evidence:
        - fact: ix://agent-ix/ix-relay/E120
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_040
      evidence:
        - fact: ix://agent-ix/ix-relay/E116
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_041
      evidence:
        - fact: ix://agent-ix/ix-relay/E117
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_042
      evidence:
        - fact: ix://agent-ix/ix-relay/E118
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_043
      evidence:
        - fact: ix://agent-ix/ix-relay/E119
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_044
      evidence:
        - fact: ix://agent-ix/ix-relay/E120
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_045
      evidence:
        - fact: ix://agent-ix/ix-relay/E116
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_046
      evidence:
        - fact: ix://agent-ix/ix-relay/E117
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_047
      evidence:
        - fact: ix://agent-ix/ix-relay/E118
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_048
      evidence:
        - fact: ix://agent-ix/ix-relay/E119
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_049
      evidence:
        - fact: ix://agent-ix/ix-relay/E120
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_050
      evidence:
        - fact: ix://agent-ix/ix-relay/E103
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_051
      evidence:
        - fact: ix://agent-ix/ix-relay/E103
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_052
      evidence:
        - fact: ix://agent-ix/ix-relay/E103
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_053
      evidence:
        - fact: ix://agent-ix/ix-relay/E103
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_054
      evidence:
        - fact: ix://agent-ix/ix-relay/E103
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_055
      evidence:
        - fact: ix://agent-ix/ix-relay/E103
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_056
      evidence:
        - fact: ix://agent-ix/ix-relay/E103
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_057
      evidence:
        - fact: ix://agent-ix/ix-relay/E103
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_058
      evidence:
        - fact: ix://agent-ix/ix-relay/E137
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_059
      evidence:
        - fact: ix://agent-ix/ix-relay/E101
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_060
      evidence:
        - fact: ix://agent-ix/ix-relay/E137
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_061
      evidence:
        - fact: ix://agent-ix/ix-relay/E101
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_062
      evidence:
        - fact: ix://agent-ix/ix-relay/E137
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_063
      evidence:
        - fact: ix://agent-ix/ix-relay/E101
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_064
      evidence:
        - fact: ix://agent-ix/ix-relay/E137
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_065
      evidence:
        - fact: ix://agent-ix/ix-relay/E101
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_066
      evidence:
        - fact: ix://agent-ix/ix-relay/E137
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_067
      evidence:
        - fact: ix://agent-ix/ix-relay/E101
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_068
      evidence:
        - fact: ix://agent-ix/ix-relay/E137
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
    - clause: m19_guard_069
      evidence:
        - fact: ix://agent-ix/ix-relay/E101
          authority: ix://agent-ix/ix-relay/FR-1582
          freshness_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      on_unknown: wait-for-evidence
  clocks:
    - id: route_deadline
      authority: ix://agent-ix/ix-relay/FR-1582
      starts_on: ix://agent-ix/ix-relay/E098
      expires_as: ix://agent-ix/ix-relay/E138
      duration_rule: ix://agent-ix/ix-relay/FR-1582-AC-2
      cancel_on: ["ix://agent-ix/ix-relay/E101"]
---
# [M19] M19 typed operating model

This draft binds catalogue events through the merged SWM-1545 operating contract at `e8dc67c2fc852e5a40e6972e90e30474cb48d043`. The owning specification FR-1582 retains complete transition semantics, excluded branches, clocks, actor verification and outstanding effect permissions. Each guard field denotes verified evidence of the described source condition. This design still requires the owned evidence adapters and provider effect binding.

## Properties

For this Block, m19 evidence binds FR-1582's original pre-entry managed P4.
T15/T20 probes cannot extend it; T22 reuses it, T24 projects M20 Failed once
without releasing the possible-effect fence. R03 missing queue/thread/home or
deleted input alone is unknown. R04 requires the original qualified M34
reservation and remains disabled absent qualification. R11 availability loss
before possible exec is NotSent/Undeliverable only with affirmative no-operation
proof; after possible exec it is Ambiguous for the original operation, with
retirement recorded separately and completed original output/reply intent retained.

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
| completion_policy | String | 0..1 | minLength: 1 |
| route_authority | String | 0..1 | minLength: 1 |
| deadline_scope | String | 0..1 | minLength: 1 |

The accepted receipt must use the same selected route and immutable declaration as the attempt. The completion mode has one value, `acceptance_terminal` or `consumption_required`. Missing, conflicting or stale policy preserves the attempt and prevents either completion row from taking custody.

`ordinary` requires affirmative unmanaged classification. `managed_exact` means the exact current assignment, role, task and case scope was verified under the same reservation readback. For managed attempts, selection verifies current E370 and exact Board scope before E371 can exist. Re-selection also verifies an existing E371 if present and reuses that reservation. Submit and consumption verify the full E370, E371 and current scope join. Ordinary scope needs affirmative unmanaged classification and does not need an E371 reservation. Unknown and mismatch never fall into `ordinary`. R04 also needs the matching Runtime M34 authorization. Generic route timers accept only the `delivery` arm of E138. M24 handles P1/P19 wake arms and custody under R14.

## Invariants

### m19_guard_001

```filament
self.evidence_001 = true and (self.route_authority = "ordinary" or self.route_authority = "managed_exact")
```

### m19_guard_002

```filament
self.evidence_002 = true and (self.route_authority = "ordinary" or self.route_authority = "managed_exact")
```

### m19_guard_003

```filament
self.evidence_003 = true and self.deadline_scope = "delivery"
```

### m19_guard_004

```filament
self.evidence_004 = true
```

### m19_guard_005

```filament
self.evidence_005 = true
```

### m19_guard_006

```filament
self.evidence_006 = true
```

### m19_guard_007

```filament
self.evidence_007 = true
```

### m19_guard_008

```filament
self.evidence_008 = true
```

### m19_guard_009

```filament
self.evidence_009 = true
```

### m19_guard_010

```filament
self.evidence_010 = true and self.deadline_scope = "delivery"
```

### m19_guard_011

```filament
self.evidence_011 = true and (self.route_authority = "ordinary" or self.route_authority = "managed_exact")
```

### m19_guard_012

```filament
self.evidence_012 = true
```

### m19_guard_013

```filament
self.evidence_013 = true
```

### m19_guard_014

```filament
self.evidence_014 = true
```

### m19_guard_015

```filament
self.evidence_015 = true
```

### m19_guard_016

```filament
self.evidence_016 = true
```

### m19_guard_017

```filament
self.evidence_017 = true
```

### m19_guard_018

```filament
self.evidence_018 = true and (self.route_authority = "ordinary" or self.route_authority = "managed_exact")
```

### m19_guard_019

```filament
self.evidence_019 = true and self.deadline_scope = "delivery"
```

### m19_guard_020

```filament
self.evidence_020 = true and (self.route_authority = "ordinary" or self.route_authority = "managed_exact")
```

### m19_guard_021

```filament
self.evidence_021 = true and self.deadline_scope = "delivery"
```

### m19_guard_022

```filament
self.evidence_022 = true
```

### m19_guard_023

```filament
self.evidence_023 = true and self.completion_policy = "acceptance_terminal" and (self.route_authority = "ordinary" or self.route_authority = "managed_exact")
```

### m19_guard_024

```filament
self.evidence_024 = true and self.completion_policy = "consumption_required" and (self.route_authority = "ordinary" or self.route_authority = "managed_exact")
```

### m19_guard_025

```filament
self.evidence_025 = true
```

### m19_guard_026

```filament
self.evidence_026 = true
```

### m19_guard_027

```filament
self.evidence_027 = true
```

### m19_guard_028

```filament
self.evidence_028 = true
```

### m19_guard_029

```filament
self.evidence_029 = true
```

### m19_guard_030

```filament
self.evidence_030 = true
```

### m19_guard_031

```filament
self.evidence_031 = true
```

### m19_guard_032

```filament
self.evidence_032 = true
```

### m19_guard_033

```filament
self.evidence_033 = true
```

### m19_guard_034

```filament
self.evidence_034 = true
```

### m19_guard_035

```filament
self.evidence_035 = true
```

### m19_guard_036

```filament
self.evidence_036 = true
```

### m19_guard_037

```filament
self.evidence_037 = true
```

### m19_guard_038

```filament
self.evidence_038 = true
```

### m19_guard_039

```filament
self.evidence_039 = true
```

### m19_guard_040

```filament
self.evidence_040 = true
```

### m19_guard_041

```filament
self.evidence_041 = true
```

### m19_guard_042

```filament
self.evidence_042 = true
```

### m19_guard_043

```filament
self.evidence_043 = true
```

### m19_guard_044

```filament
self.evidence_044 = true
```

### m19_guard_045

```filament
self.evidence_045 = true
```

### m19_guard_046

```filament
self.evidence_046 = true
```

### m19_guard_047

```filament
self.evidence_047 = true
```

### m19_guard_048

```filament
self.evidence_048 = true
```

### m19_guard_049

```filament
self.evidence_049 = true
```

### m19_guard_050

```filament
self.evidence_050 = true
```

### m19_guard_051

```filament
self.evidence_051 = true
```

### m19_guard_052

```filament
self.evidence_052 = true
```

### m19_guard_053

```filament
self.evidence_053 = true
```

### m19_guard_054

```filament
self.evidence_054 = true
```

### m19_guard_055

```filament
self.evidence_055 = true
```

### m19_guard_056

```filament
self.evidence_056 = true
```

### m19_guard_057

```filament
self.evidence_057 = true
```

### m19_guard_058

```filament
self.evidence_058 = true
```

### m19_guard_059

```filament
self.evidence_059 = true
```

### m19_guard_060

```filament
self.evidence_060 = true
```

### m19_guard_061

```filament
self.evidence_061 = true
```

### m19_guard_062

```filament
self.evidence_062 = true
```

### m19_guard_063

```filament
self.evidence_063 = true
```

### m19_guard_064

```filament
self.evidence_064 = true
```

### m19_guard_065

```filament
self.evidence_065 = true
```

### m19_guard_066

```filament
self.evidence_066 = true
```

### m19_guard_067

```filament
self.evidence_067 = true
```

### m19_guard_068

```filament
self.evidence_068 = true
```

### m19_guard_069

```filament
self.evidence_069 = true
```

## Operations

### m19_step_001

Source `M19-T01`. Actor Route selector or claiming hook. Trigger E135 `route.selected`. The applied evidence is **G1**. Source effects: Bind attempt, route, verified destination. The owning requirements specify the permitted effect and its proof obligations.

Pre: m19_guard_001

### m19_step_002

Source `M19-T03`. Actor Watcher. Trigger E367 `route.readiness_changed`. The applied evidence is **G2**. Source effects: New attempt on the next claim. The owning requirements specify the permitted effect and its proof obligations.

Pre: m19_guard_002

### m19_step_003

Source `M19-T04`. Actor Relay clock. Trigger E138 `route.deadline_elapsed`. The applied evidence is **none**. Source effects: M22 Detected with cause route_wait_exhausted; sender is told; message stays queued until M22 decides. The owning requirements specify the permitted effect and its proof obligations.

Pre: m19_guard_003

### m19_step_004

Source `M19-T06`. Actor Route adapter. Trigger E369 `route.undeliverable`. The applied evidence is **G4**. Source effects: M18-T21. The owning requirements specify the permitted effect and its proof obligations.

Pre: m19_guard_004

### m19_step_005

Source `M19-T06`. Actor Route adapter. Trigger E369 `route.undeliverable`. The applied evidence is **G4**. Source effects: M18-T21. The owning requirements specify the permitted effect and its proof obligations.

Pre: m19_guard_005

### m19_step_006

Source `M19-T07`. Actor Route adapter. Trigger E368 `route.not_sent`. The applied evidence is **G5**. Source effects: M18-T09. The owning requirements specify the permitted effect and its proof obligations.

Pre: m19_guard_006

### m19_step_007

Source `M19-T08`. Actor Route adapter. Trigger E097 `message.held`. The applied evidence is **none**. Source effects: Start P5 (user asked) or P7 (pending, no decision shown). The owning requirements specify the permitted effect and its proof obligations.

Pre: m19_guard_007

### m19_step_008

Source `M19-T09`. Actor Receiver or native harness. Trigger E136 `route.approval_changed`. The applied evidence is **none**. Source effects: none. The owning requirements specify the permitted effect and its proof obligations.

Pre: m19_guard_008

### m19_step_009

Source `M19-T10`. Actor Receiver. Trigger E136 `route.approval_changed`. The applied evidence is **none**. Source effects: M18-T14. The owning requirements specify the permitted effect and its proof obligations.

Pre: m19_guard_009

### m19_step_010

Source `M19-T11`. Actor Relay clock. Trigger E138 `route.deadline_elapsed`. The applied evidence is **none**. Source effects: M18-T15 or T16. The owning requirements specify the permitted effect and its proof obligations.

Pre: m19_guard_010

### m19_step_011

Source `M19-T12`. Actor Route adapter. Trigger E364 `message.submitted`. The applied evidence is **G3**. Project the already recorded submission from the exact authorized attempt. The adapter compares the original assignment scope again immediately before the single submission.

Pre: m19_guard_011

### m19_step_012

Source `M19-T13`. Actor Route adapter. Trigger E098 `message.delivered`. The applied evidence is **G6**. Source effects: none. The owning requirements specify the permitted effect and its proof obligations.

Pre: m19_guard_012

### m19_step_013

Source `M19-T14`. Actor Route adapter. Trigger E368 `route.not_sent`. The applied evidence is **G5**. Source effects: M18-T20. The owning requirements specify the permitted effect and its proof obligations.

Pre: m19_guard_013

### m19_step_014

Source `M19-T15`. Actor Route adapter. Trigger E099 `message.delivery_uncertain`. Probe P8 within original managed P4; preserve original operation and deadline. No acceptance/probe/restart extends the clock or grants restoration.

Pre: m19_guard_014

### m19_step_015

Source `M19-T16`. Actor Receiver. Trigger E136 `route.approval_changed`. The applied evidence is **none**. Source effects: M18-T21. The owning requirements specify the permitted effect and its proof obligations.

Pre: m19_guard_015

### m19_step_016

Source `M19-T17`. Actor Route adapter. Trigger E369 `route.undeliverable`. The applied evidence is **G4**. Source effects: M18-T21. The owning requirements specify the permitted effect and its proof obligations.

Pre: m19_guard_016

### m19_step_017

Source `M19-T18`. Actor Native adapter. Trigger E137 `route.proof_observed`. The applied evidence is **G6**. Source effects: none. The owning requirements specify the permitted effect and its proof obligations.

Pre: m19_guard_017

### m19_step_018

Source `M19-T19`. Actor Native adapter. Trigger E101 `message.consumed`. The applied evidence is **G7**. Source effects: none. The owning requirements specify the permitted effect and its proof obligations.

Pre: m19_guard_018

### m19_step_019

Source `M19-T20`. Actor Relay clock. Trigger E138 `route.deadline_elapsed`. The applied evidence is **none**. Source effects: M18-T24 or T25; the attempt record is closed and kept. The owning requirements specify the permitted effect and its proof obligations.

Pre: m19_guard_019

### m19_step_020

Source `M19-T23`. Actor Native adapter. Trigger E101 `message.consumed`. The applied evidence is **G7**. Source effects: M18-T28. The owning requirements specify the permitted effect and its proof obligations.

Pre: m19_guard_020

### m19_step_021

Source `M19-T24`. Actor Relay clock. Trigger E138 `route.deadline_elapsed`. The applied evidence is **none**. Source effects: M18-T29 or T30. The owning requirements specify the permitted effect and its proof obligations.

Pre: m19_guard_021

### m19_step_022

Source `M19-T02`. Actor Route adapter. Trigger E367 `route.readiness_changed`. Verified guard: Exact current recipient route readiness is verified false. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_022

### m19_step_023

Source `M19-T21`. Actor Route adapter. Trigger E098 `message.delivered`. Verified guard: Ordinary allowed acceptance-terminal route and exact positive receipt. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_023

### m19_step_024

Source `M19-T22`. Actor Route adapter. Trigger E098 `message.delivered`. Verified guard: The specific route requires proof of consumption; preserve accepted attempt. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_024

### m19_step_025

Source `M19-T25`. Actor Watcher. Trigger E116 `registration.replaced`. Verified guard: Lost current registration and affirmative proof no submission happened. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_025

### m19_step_026

Source `M19-T25`. Actor Watcher. Trigger E117 `registration.relinked`. Verified guard: Lost current registration and affirmative proof no submission happened. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_026

### m19_step_027

Source `M19-T25`. Actor Watcher. Trigger E118 `registration.claimed`. Verified guard: Lost current registration and affirmative proof no submission happened. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_027

### m19_step_028

Source `M19-T25`. Actor Watcher. Trigger E119 `registration.retired`. Verified guard: Lost current registration and affirmative proof no submission happened. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_028

### m19_step_029

Source `M19-T25`. Actor Watcher. Trigger E120 `registration.pruned`. Verified guard: Lost current registration and affirmative proof no submission happened. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_029

### m19_step_030

Source `M19-T25`. Actor Watcher. Trigger E116 `registration.replaced`. Verified guard: Lost current registration and affirmative proof no submission happened. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_030

### m19_step_031

Source `M19-T25`. Actor Watcher. Trigger E117 `registration.relinked`. Verified guard: Lost current registration and affirmative proof no submission happened. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_031

### m19_step_032

Source `M19-T25`. Actor Watcher. Trigger E118 `registration.claimed`. Verified guard: Lost current registration and affirmative proof no submission happened. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_032

### m19_step_033

Source `M19-T25`. Actor Watcher. Trigger E119 `registration.retired`. Verified guard: Lost current registration and affirmative proof no submission happened. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_033

### m19_step_034

Source `M19-T25`. Actor Watcher. Trigger E120 `registration.pruned`. Verified guard: Lost current registration and affirmative proof no submission happened. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_034

### m19_step_035

Source `M19-T25`. Actor Watcher. Trigger E116 `registration.replaced`. Verified guard: Lost exact current binding after preparation can no longer prove no submission. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_035

### m19_step_036

Source `M19-T25`. Actor Watcher. Trigger E117 `registration.relinked`. Verified guard: Lost exact current binding after preparation can no longer prove no submission. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_036

### m19_step_037

Source `M19-T25`. Actor Watcher. Trigger E118 `registration.claimed`. Verified guard: Lost exact current binding after preparation can no longer prove no submission. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_037

### m19_step_038

Source `M19-T25`. Actor Watcher. Trigger E119 `registration.retired`. Verified guard: Lost exact current binding after preparation can no longer prove no submission. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_038

### m19_step_039

Source `M19-T25`. Actor Watcher. Trigger E120 `registration.pruned`. Verified guard: Lost exact current binding after preparation can no longer prove no submission. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_039

### m19_step_040

Source `M19-T25`. Actor Watcher. Trigger E116 `registration.replaced`. Verified guard: Lost exact current binding after preparation can no longer prove no submission. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_040

### m19_step_041

Source `M19-T25`. Actor Watcher. Trigger E117 `registration.relinked`. Verified guard: Lost exact current binding after preparation can no longer prove no submission. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_041

### m19_step_042

Source `M19-T25`. Actor Watcher. Trigger E118 `registration.claimed`. Verified guard: Lost exact current binding after preparation can no longer prove no submission. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_042

### m19_step_043

Source `M19-T25`. Actor Watcher. Trigger E119 `registration.retired`. Verified guard: Lost exact current binding after preparation can no longer prove no submission. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_043

### m19_step_044

Source `M19-T25`. Actor Watcher. Trigger E120 `registration.pruned`. Verified guard: Lost exact current binding after preparation can no longer prove no submission. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_044

### m19_step_045

Source `M19-T25`. Actor Watcher. Trigger E116 `registration.replaced`. Verified guard: Lost exact current binding after preparation can no longer prove no submission. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_045

### m19_step_046

Source `M19-T25`. Actor Watcher. Trigger E117 `registration.relinked`. Verified guard: Lost exact current binding after preparation can no longer prove no submission. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_046

### m19_step_047

Source `M19-T25`. Actor Watcher. Trigger E118 `registration.claimed`. Verified guard: Lost exact current binding after preparation can no longer prove no submission. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_047

### m19_step_048

Source `M19-T25`. Actor Watcher. Trigger E119 `registration.retired`. Verified guard: Lost exact current binding after preparation can no longer prove no submission. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_048

### m19_step_049

Source `M19-T25`. Actor Watcher. Trigger E120 `registration.pruned`. Verified guard: Lost exact current binding after preparation can no longer prove no submission. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_049

### m19_step_050

Source `M19-T26`. Actor Relay clock. Trigger E103 `message.expired`. Verified guard: Exact route attempt lease loss. Preserve M18 custody if it can still act. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_050

### m19_step_051

Source `M19-T26`. Actor Relay clock. Trigger E103 `message.expired`. Verified guard: Exact route attempt lease loss. Preserve M18 custody if it can still act. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_051

### m19_step_052

Source `M19-T26`. Actor Relay clock. Trigger E103 `message.expired`. Verified guard: Exact route attempt lease loss. Preserve M18 custody if it can still act. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_052

### m19_step_053

Source `M19-T26`. Actor Relay clock. Trigger E103 `message.expired`. Verified guard: Exact route attempt lease loss. Preserve M18 custody if it can still act. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_053

### m19_step_054

Source `M19-T26`. Actor Relay clock. Trigger E103 `message.expired`. Verified guard: Exact route attempt lease loss. Preserve M18 custody if it can still act. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_054

### m19_step_055

Source `M19-T26`. Actor Relay clock. Trigger E103 `message.expired`. Verified guard: Exact route attempt lease loss. Preserve M18 custody if it can still act. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_055

### m19_step_056

Source `M19-T26`. Actor Relay clock. Trigger E103 `message.expired`. Verified guard: Exact route attempt lease loss. Preserve M18 custody if it can still act. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_056

### m19_step_057

Source `M19-T26`. Actor Relay clock. Trigger E103 `message.expired`. Verified guard: Exact route attempt lease loss. Preserve M18 custody if it can still act. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_057

### m19_step_058

Source `M19-T27`. Actor Native adapter. Trigger E137 `route.proof_observed`. Verified guard: Matching historical late receipt supplies only an observation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_058

### m19_step_059

Source `M19-T27`. Actor Native adapter. Trigger E101 `message.consumed`. Verified guard: Matching historical late receipt supplies only an observation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_059

### m19_step_060

Source `M19-T27`. Actor Native adapter. Trigger E137 `route.proof_observed`. Verified guard: Matching historical late receipt supplies only an observation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_060

### m19_step_061

Source `M19-T27`. Actor Native adapter. Trigger E101 `message.consumed`. Verified guard: Matching historical late receipt supplies only an observation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_061

### m19_step_062

Source `M19-T27`. Actor Native adapter. Trigger E137 `route.proof_observed`. Verified guard: Matching historical late receipt supplies only an observation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_062

### m19_step_063

Source `M19-T27`. Actor Native adapter. Trigger E101 `message.consumed`. Verified guard: Matching historical late receipt supplies only an observation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_063

### m19_step_064

Source `M19-T27`. Actor Native adapter. Trigger E137 `route.proof_observed`. Verified guard: Matching historical late receipt supplies only an observation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_064

### m19_step_065

Source `M19-T27`. Actor Native adapter. Trigger E101 `message.consumed`. Verified guard: Matching historical late receipt supplies only an observation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_065

### m19_step_066

Source `M19-T27`. Actor Native adapter. Trigger E137 `route.proof_observed`. Verified guard: Matching historical late receipt supplies only an observation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_066

### m19_step_067

Source `M19-T27`. Actor Native adapter. Trigger E101 `message.consumed`. Verified guard: Matching historical late receipt supplies only an observation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_067

### m19_step_068

Source `M19-T27`. Actor Native adapter. Trigger E137 `route.proof_observed`. Verified guard: Matching historical late receipt supplies only an observation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_068

### m19_step_069

Source `M19-T27`. Actor Native adapter. Trigger E101 `message.consumed`. Verified guard: Matching historical late receipt supplies only an observation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m19_guard_069

## States

| State | Description |
|---|---|
| Selected | Declared draft projection state. |
| Consumed | Declared terminal outcome. |
| NotSent | Declared terminal outcome. |
| Denied | Declared terminal outcome. |
| Expired | Declared terminal outcome. |
| Undeliverable | Declared terminal outcome. |
| AcceptedTerminal | Declared terminal outcome. |
| WaitingForRoute | Declared draft projection state. |
| Prepared | Declared draft projection state. |
| Submitting | Declared draft projection state. |
| HeldForApproval | Declared draft projection state. |
| Accepted | Declared draft projection state. |
| Ambiguous | Declared draft projection state. |
| AwaitingProof | Declared draft projection state. |

## Transitions

| From | To | Trigger | Guard | Emits |
|---|---|---|---|---|
| Selected | Selected | m19_step_001 | m19_guard_001 | |
| WaitingForRoute | Selected | m19_step_002 | m19_guard_002 | |
| WaitingForRoute | Expired | m19_step_003 | m19_guard_003 | |
| Selected | Undeliverable | m19_step_004 | m19_guard_004 | |
| Prepared | Undeliverable | m19_step_005 | m19_guard_005 | |
| Prepared | NotSent | m19_step_006 | m19_guard_006 | |
| Prepared | HeldForApproval | m19_step_007 | m19_guard_007 | |
| HeldForApproval | Submitting | m19_step_008 | m19_guard_008 | |
| HeldForApproval | Denied | m19_step_009 | m19_guard_009 | |
| HeldForApproval | Expired | m19_step_010 | m19_guard_010 | |
| Prepared | Submitting | m19_step_011 | m19_guard_011 | |
| Submitting | Accepted | m19_step_012 | m19_guard_012 | |
| Submitting | NotSent | m19_step_013 | m19_guard_013 | |
| Submitting | Ambiguous | m19_step_014 | m19_guard_014 | |
| Submitting | Denied | m19_step_015 | m19_guard_015 | |
| Submitting | Undeliverable | m19_step_016 | m19_guard_016 | |
| Ambiguous | Accepted | m19_step_017 | m19_guard_017 | |
| Ambiguous | Consumed | m19_step_018 | m19_guard_018 | |
| Ambiguous | Expired | m19_step_019 | m19_guard_019 | |
| AwaitingProof | Consumed | m19_step_020 | m19_guard_020 | |
| AwaitingProof | Expired | m19_step_021 | m19_guard_021 | |
| Selected | WaitingForRoute | m19_step_022 | m19_guard_022 | |
| Accepted | AcceptedTerminal | m19_step_023 | m19_guard_023 | |
| Accepted | AwaitingProof | m19_step_024 | m19_guard_024 | |
| Selected | NotSent | m19_step_025 | m19_guard_025 | |
| Selected | NotSent | m19_step_026 | m19_guard_026 | |
| Selected | NotSent | m19_step_027 | m19_guard_027 | |
| Selected | NotSent | m19_step_028 | m19_guard_028 | |
| Selected | NotSent | m19_step_029 | m19_guard_029 | |
| Prepared | NotSent | m19_step_030 | m19_guard_030 | |
| Prepared | NotSent | m19_step_031 | m19_guard_031 | |
| Prepared | NotSent | m19_step_032 | m19_guard_032 | |
| Prepared | NotSent | m19_step_033 | m19_guard_033 | |
| Prepared | NotSent | m19_step_034 | m19_guard_034 | |
| Submitting | Ambiguous | m19_step_035 | m19_guard_035 | |
| Submitting | Ambiguous | m19_step_036 | m19_guard_036 | |
| Submitting | Ambiguous | m19_step_037 | m19_guard_037 | |
| Submitting | Ambiguous | m19_step_038 | m19_guard_038 | |
| Submitting | Ambiguous | m19_step_039 | m19_guard_039 | |
| Accepted | Ambiguous | m19_step_040 | m19_guard_040 | |
| Accepted | Ambiguous | m19_step_041 | m19_guard_041 | |
| Accepted | Ambiguous | m19_step_042 | m19_guard_042 | |
| Accepted | Ambiguous | m19_step_043 | m19_guard_043 | |
| Accepted | Ambiguous | m19_step_044 | m19_guard_044 | |
| AwaitingProof | Ambiguous | m19_step_045 | m19_guard_045 | |
| AwaitingProof | Ambiguous | m19_step_046 | m19_guard_046 | |
| AwaitingProof | Ambiguous | m19_step_047 | m19_guard_047 | |
| AwaitingProof | Ambiguous | m19_step_048 | m19_guard_048 | |
| AwaitingProof | Ambiguous | m19_step_049 | m19_guard_049 | |
| Selected | Expired | m19_step_050 | m19_guard_050 | |
| WaitingForRoute | Expired | m19_step_051 | m19_guard_051 | |
| Prepared | Expired | m19_step_052 | m19_guard_052 | |
| HeldForApproval | Expired | m19_step_053 | m19_guard_053 | |
| Submitting | Expired | m19_step_054 | m19_guard_054 | |
| Ambiguous | Expired | m19_step_055 | m19_guard_055 | |
| Accepted | Expired | m19_step_056 | m19_guard_056 | |
| AwaitingProof | Expired | m19_step_057 | m19_guard_057 | |
| AcceptedTerminal | AcceptedTerminal | m19_step_058 | m19_guard_058 | |
| AcceptedTerminal | AcceptedTerminal | m19_step_059 | m19_guard_059 | |
| Consumed | Consumed | m19_step_060 | m19_guard_060 | |
| Consumed | Consumed | m19_step_061 | m19_guard_061 | |
| NotSent | NotSent | m19_step_062 | m19_guard_062 | |
| NotSent | NotSent | m19_step_063 | m19_guard_063 | |
| Denied | Denied | m19_step_064 | m19_guard_064 | |
| Denied | Denied | m19_step_065 | m19_guard_065 | |
| Expired | Expired | m19_step_066 | m19_guard_066 | |
| Expired | Expired | m19_step_067 | m19_guard_067 | |
| Undeliverable | Undeliverable | m19_step_068 | m19_guard_068 | |
| Undeliverable | Undeliverable | m19_step_069 | m19_guard_069 | |

## Unbound source rows

| Source row | Disposition |
|---|---|
| M19-T05 | No unambiguous primary catalogue trigger |
| M19-T28 | No unambiguous primary catalogue trigger |
