---
id: machine_m15_publication
title: "M15 m15 publication typed operating model"
type: state_machine
object: state_machine
relationships:
  - type: references
    target: ix://agent-ix/ix-relay/subject_m15_publication
  - type: consumes
    target: ix://agent-ix/ix-relay/E131
  - type: consumes
    target: ix://agent-ix/ix-relay/E132
  - type: consumes
    target: ix://agent-ix/ix-relay/E133
  - type: consumes
    target: ix://agent-ix/ix-relay/E363

  - type: consumes
    target: ix://agent-ix/ix-relay/E113
  - type: consumes
    target: ix://agent-ix/ix-relay/E116
  - type: consumes
    target: ix://agent-ix/ix-relay/E117
  - type: consumes
    target: ix://agent-ix/ix-relay/E119
  - type: consumes
    target: ix://agent-ix/ix-relay/E120
operating_contract:
  owner: ix://agent-ix/ix-relay/FR-1575
  subject: ix://agent-ix/ix-relay/subject_m15_publication
  common_contract: ix://agent-ix/dev-team/FR-020
  common_revision: "aba3ce767b18eb268c1bbbb18876d9297d0da7a9"
  initial_state: Unknown
  terminal_states: []
  actors:
    - id: actor_01
      authority: ix://agent-ix/ix-relay/FR-1575
    - id: actor_02
      authority: ix://agent-ix/ix-relay/FR-1575
    - id: actor_03
      authority: ix://agent-ix/ix-relay/FR-1575
    - id: actor_04
      authority: ix://agent-ix/ix-relay/FR-1575
  transitions:
    - id: m15_publication_step_001
      operation: m15_publication_step_001
      event: ix://agent-ix/ix-relay/E131
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_002
      operation: m15_publication_step_002
      event: ix://agent-ix/ix-relay/E131
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_003
      operation: m15_publication_step_003
      event: ix://agent-ix/ix-relay/E131
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_004
      operation: m15_publication_step_004
      event: ix://agent-ix/ix-relay/E131
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_005
      operation: m15_publication_step_005
      event: ix://agent-ix/ix-relay/E131
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_006
      operation: m15_publication_step_006
      event: ix://agent-ix/ix-relay/E363
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_007
      operation: m15_publication_step_007
      event: ix://agent-ix/ix-relay/E132
      actor: actor_03
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_008
      operation: m15_publication_step_008
      event: ix://agent-ix/ix-relay/E132
      actor: actor_03
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_009
      operation: m15_publication_step_009
      event: ix://agent-ix/ix-relay/E131
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_010
      operation: m15_publication_step_010
      event: ix://agent-ix/ix-relay/E132
      actor: actor_03
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_011
      operation: m15_publication_step_011
      event: ix://agent-ix/ix-relay/E133
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_012
      operation: m15_publication_step_012
      event: ix://agent-ix/ix-relay/E131
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_013
      operation: m15_publication_step_013
      event: ix://agent-ix/ix-relay/E133
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_014
      operation: m15_publication_step_014
      event: ix://agent-ix/ix-relay/E133
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_015
      operation: m15_publication_step_015
      event: ix://agent-ix/ix-relay/E113
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_016
      operation: m15_publication_step_016
      event: ix://agent-ix/ix-relay/E116
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_017
      operation: m15_publication_step_017
      event: ix://agent-ix/ix-relay/E117
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_018
      operation: m15_publication_step_018
      event: ix://agent-ix/ix-relay/E119
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_019
      operation: m15_publication_step_019
      event: ix://agent-ix/ix-relay/E120
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_020
      operation: m15_publication_step_020
      event: ix://agent-ix/ix-relay/E113
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_021
      operation: m15_publication_step_021
      event: ix://agent-ix/ix-relay/E116
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_022
      operation: m15_publication_step_022
      event: ix://agent-ix/ix-relay/E117
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_023
      operation: m15_publication_step_023
      event: ix://agent-ix/ix-relay/E119
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_024
      operation: m15_publication_step_024
      event: ix://agent-ix/ix-relay/E120
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_025
      operation: m15_publication_step_025
      event: ix://agent-ix/ix-relay/E113
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_026
      operation: m15_publication_step_026
      event: ix://agent-ix/ix-relay/E116
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_027
      operation: m15_publication_step_027
      event: ix://agent-ix/ix-relay/E117
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_028
      operation: m15_publication_step_028
      event: ix://agent-ix/ix-relay/E119
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_029
      operation: m15_publication_step_029
      event: ix://agent-ix/ix-relay/E120
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_030
      operation: m15_publication_step_030
      event: ix://agent-ix/ix-relay/E113
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_031
      operation: m15_publication_step_031
      event: ix://agent-ix/ix-relay/E116
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_032
      operation: m15_publication_step_032
      event: ix://agent-ix/ix-relay/E117
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_033
      operation: m15_publication_step_033
      event: ix://agent-ix/ix-relay/E119
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m15_publication_step_034
      operation: m15_publication_step_034
      event: ix://agent-ix/ix-relay/E120
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
  guards:
    - clause: m15_publication_guard_001
      evidence:
        - fact: ix://agent-ix/ix-relay/E131
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_002
      evidence:
        - fact: ix://agent-ix/ix-relay/E131
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_003
      evidence:
        - fact: ix://agent-ix/ix-relay/E131
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_004
      evidence:
        - fact: ix://agent-ix/ix-relay/E131
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_005
      evidence:
        - fact: ix://agent-ix/ix-relay/E131
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_006
      evidence:
        - fact: ix://agent-ix/ix-relay/E363
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_007
      evidence:
        - fact: ix://agent-ix/ix-relay/E132
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_008
      evidence:
        - fact: ix://agent-ix/ix-relay/E132
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_009
      evidence:
        - fact: ix://agent-ix/ix-relay/E131
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_010
      evidence:
        - fact: ix://agent-ix/ix-relay/E132
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_011
      evidence:
        - fact: ix://agent-ix/ix-relay/E133
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_012
      evidence:
        - fact: ix://agent-ix/ix-relay/E131
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_013
      evidence:
        - fact: ix://agent-ix/ix-relay/E133
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_014
      evidence:
        - fact: ix://agent-ix/ix-relay/E133
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_015
      evidence:
        - fact: ix://agent-ix/ix-relay/E113
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_016
      evidence:
        - fact: ix://agent-ix/ix-relay/E116
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_017
      evidence:
        - fact: ix://agent-ix/ix-relay/E117
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_018
      evidence:
        - fact: ix://agent-ix/ix-relay/E119
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_019
      evidence:
        - fact: ix://agent-ix/ix-relay/E120
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_020
      evidence:
        - fact: ix://agent-ix/ix-relay/E113
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_021
      evidence:
        - fact: ix://agent-ix/ix-relay/E116
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_022
      evidence:
        - fact: ix://agent-ix/ix-relay/E117
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_023
      evidence:
        - fact: ix://agent-ix/ix-relay/E119
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_024
      evidence:
        - fact: ix://agent-ix/ix-relay/E120
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_025
      evidence:
        - fact: ix://agent-ix/ix-relay/E113
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_026
      evidence:
        - fact: ix://agent-ix/ix-relay/E116
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_027
      evidence:
        - fact: ix://agent-ix/ix-relay/E117
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_028
      evidence:
        - fact: ix://agent-ix/ix-relay/E119
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_029
      evidence:
        - fact: ix://agent-ix/ix-relay/E120
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_030
      evidence:
        - fact: ix://agent-ix/ix-relay/E113
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_031
      evidence:
        - fact: ix://agent-ix/ix-relay/E116
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_032
      evidence:
        - fact: ix://agent-ix/ix-relay/E117
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_033
      evidence:
        - fact: ix://agent-ix/ix-relay/E119
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_publication_guard_034
      evidence:
        - fact: ix://agent-ix/ix-relay/E120
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
  clocks:
    - id: publication
      authority: ix://agent-ix/ix-relay/FR-1575
      starts_on: ix://agent-ix/ix-relay/E131
      expires_as: ix://agent-ix/ix-relay/E363
      duration_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      cancel_on: ["ix://agent-ix/ix-relay/E131"]
---
# [machine_m15_publication] M15 typed operating model

This draft binds catalogue events through the merged SWM-1545 operating contract at `e8dc67c2fc852e5a40e6972e90e30474cb48d043`. The owning specification FR-1575 retains complete transition semantics, excluded branches, clocks, actor verification and outstanding effect permissions. Each guard field denotes verified evidence of the described source condition. This design still requires the owned evidence adapters and provider effect binding.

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

## Invariants

### m15_publication_guard_001

```filament
self.evidence_001 = true
```

### m15_publication_guard_002

```filament
self.evidence_002 = true
```

### m15_publication_guard_003

```filament
self.evidence_003 = true
```

### m15_publication_guard_004

```filament
self.evidence_004 = true
```

### m15_publication_guard_005

```filament
self.evidence_005 = true
```

### m15_publication_guard_006

```filament
self.evidence_006 = true
```

### m15_publication_guard_007

```filament
self.evidence_007 = true
```

### m15_publication_guard_008

```filament
self.evidence_008 = true
```

### m15_publication_guard_009

```filament
self.evidence_009 = true
```

### m15_publication_guard_010

```filament
self.evidence_010 = true
```

### m15_publication_guard_011

```filament
self.evidence_011 = true
```

### m15_publication_guard_012

```filament
self.evidence_012 = true
```

### m15_publication_guard_013

```filament
self.evidence_013 = true
```

### m15_publication_guard_014

```filament
self.evidence_014 = true
```

### m15_publication_guard_015

```filament
self.evidence_015 = true
```

### m15_publication_guard_016

```filament
self.evidence_016 = true
```

### m15_publication_guard_017

```filament
self.evidence_017 = true
```

### m15_publication_guard_018

```filament
self.evidence_018 = true
```

### m15_publication_guard_019

```filament
self.evidence_019 = true
```

### m15_publication_guard_020

```filament
self.evidence_020 = true
```

### m15_publication_guard_021

```filament
self.evidence_021 = true
```

### m15_publication_guard_022

```filament
self.evidence_022 = true
```

### m15_publication_guard_023

```filament
self.evidence_023 = true
```

### m15_publication_guard_024

```filament
self.evidence_024 = true
```

### m15_publication_guard_025

```filament
self.evidence_025 = true
```

### m15_publication_guard_026

```filament
self.evidence_026 = true
```

### m15_publication_guard_027

```filament
self.evidence_027 = true
```

### m15_publication_guard_028

```filament
self.evidence_028 = true
```

### m15_publication_guard_029

```filament
self.evidence_029 = true
```

### m15_publication_guard_030

```filament
self.evidence_030 = true
```

### m15_publication_guard_031

```filament
self.evidence_031 = true
```

### m15_publication_guard_032

```filament
self.evidence_032 = true
```

### m15_publication_guard_033

```filament
self.evidence_033 = true
```

### m15_publication_guard_034

```filament
self.evidence_034 = true
```

## Operations

### m15_publication_step_001

Source `M15-T01`. Actor Watcher. Trigger E131 `directory.published`. The applied evidence is **G1, G2**. Source effects: Write entries and lease under the generation. The owning requirements specify the permitted effect and its proof obligations.

Pre: m15_publication_guard_001

### m15_publication_step_002

Source `M15-T02`. Actor Watcher. Trigger E131 `directory.published`. The applied evidence is **G1, G2**. Source effects: Replace entries, extend lease. The owning requirements specify the permitted effect and its proof obligations.

Pre: m15_publication_guard_002

### m15_publication_step_003

Source `M15-T03`. Actor Watcher. Trigger E131 `directory.published`. The applied evidence is **not G2**. Source effects: None; record duplicate. The owning requirements specify the permitted effect and its proof obligations.

Pre: m15_publication_guard_003

### m15_publication_step_004

Source `M15-T03`. Actor Watcher. Trigger E131 `directory.published`. The applied evidence is **not G2**. Source effects: None; record duplicate. The owning requirements specify the permitted effect and its proof obligations.

Pre: m15_publication_guard_004

### m15_publication_step_005

Source `M15-T03`. Actor Watcher. Trigger E131 `directory.published`. The applied evidence is **not G2**. Source effects: None; record duplicate. The owning requirements specify the permitted effect and its proof obligations.

Pre: m15_publication_guard_005

### m15_publication_step_006

Source `M15-T04`. Actor Relay clock. Trigger E363 `directory.publication_expired`. The applied evidence is **G3**. Source effects: Mark entries not usable for resolution. The owning requirements specify the permitted effect and its proof obligations.

Pre: m15_publication_guard_006

### m15_publication_step_007

Source `M15-T05`. Actor Relay resolver. Trigger E132 `directory.refresh_requested`. The applied evidence is **G4**. Source effects: Ask the host's watcher to publish; start P14. The owning requirements specify the permitted effect and its proof obligations.

Pre: m15_publication_guard_007

### m15_publication_step_008

Source `M15-T05`. Actor Relay resolver. Trigger E132 `directory.refresh_requested`. The applied evidence is **G4**. Source effects: Ask the host's watcher to publish; start P14. The owning requirements specify the permitted effect and its proof obligations.

Pre: m15_publication_guard_008

### m15_publication_step_009

Source `M15-T06`. Actor Watcher. Trigger E131 `directory.published`. The applied evidence is **G1, G2**. Source effects: As T01. The owning requirements specify the permitted effect and its proof obligations.

Pre: m15_publication_guard_009

### m15_publication_step_010

Source `M15-T08`. Actor Relay resolver. Trigger E132 `directory.refresh_requested`. The applied evidence is **none**. Source effects: None; the open request is shared. The owning requirements specify the permitted effect and its proof obligations.

Pre: m15_publication_guard_010

### m15_publication_step_011

Source `M15-T09`. Actor Watcher. Trigger E133 `directory.refresh_failed`. The applied evidence is **none**. Source effects: Record failure; lease keeps running. The owning requirements specify the permitted effect and its proof obligations.

Pre: m15_publication_guard_011

### m15_publication_step_012

Source `M15-T10`. Actor Watcher. Trigger E131 `directory.published`. The applied evidence is **G1, G2**. Source effects: As T01. The owning requirements specify the permitted effect and its proof obligations.

Pre: m15_publication_guard_012

### m15_publication_step_013

Source `M15-T07`. Actor Watcher or Relay resolver. Trigger E133 `directory.refresh_failed`. Verified guard: Refresh failed for a previously published generation whose lease is no longer current. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m15_publication_guard_013

### m15_publication_step_014

Source `M15-T07`. Actor Watcher or Relay resolver. Trigger E133 `directory.refresh_failed`. Verified guard: Refresh failed before any verified publication. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m15_publication_guard_014

### m15_publication_step_015

Source `M15-T11`. Actor Watcher. Trigger E113 `registration.verified`. Verified guard: Authenticated topology or registration evidence is observed; only a separate E131 changes the published generation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m15_publication_guard_015

### m15_publication_step_016

Source `M15-T11`. Actor Watcher. Trigger E116 `registration.replaced`. Verified guard: Authenticated topology or registration evidence is observed; only a separate E131 changes the published generation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m15_publication_guard_016

### m15_publication_step_017

Source `M15-T11`. Actor Watcher. Trigger E117 `registration.relinked`. Verified guard: Authenticated topology or registration evidence is observed; only a separate E131 changes the published generation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m15_publication_guard_017

### m15_publication_step_018

Source `M15-T11`. Actor Watcher. Trigger E119 `registration.retired`. Verified guard: Authenticated topology or registration evidence is observed; only a separate E131 changes the published generation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m15_publication_guard_018

### m15_publication_step_019

Source `M15-T11`. Actor Watcher. Trigger E120 `registration.pruned`. Verified guard: Authenticated topology or registration evidence is observed; only a separate E131 changes the published generation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m15_publication_guard_019

### m15_publication_step_020

Source `M15-T11`. Actor Watcher. Trigger E113 `registration.verified`. Verified guard: Authenticated topology or registration evidence is observed; only a separate E131 changes the published generation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m15_publication_guard_020

### m15_publication_step_021

Source `M15-T11`. Actor Watcher. Trigger E116 `registration.replaced`. Verified guard: Authenticated topology or registration evidence is observed; only a separate E131 changes the published generation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m15_publication_guard_021

### m15_publication_step_022

Source `M15-T11`. Actor Watcher. Trigger E117 `registration.relinked`. Verified guard: Authenticated topology or registration evidence is observed; only a separate E131 changes the published generation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m15_publication_guard_022

### m15_publication_step_023

Source `M15-T11`. Actor Watcher. Trigger E119 `registration.retired`. Verified guard: Authenticated topology or registration evidence is observed; only a separate E131 changes the published generation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m15_publication_guard_023

### m15_publication_step_024

Source `M15-T11`. Actor Watcher. Trigger E120 `registration.pruned`. Verified guard: Authenticated topology or registration evidence is observed; only a separate E131 changes the published generation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m15_publication_guard_024

### m15_publication_step_025

Source `M15-T11`. Actor Watcher. Trigger E113 `registration.verified`. Verified guard: Authenticated topology or registration evidence is observed; only a separate E131 changes the published generation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m15_publication_guard_025

### m15_publication_step_026

Source `M15-T11`. Actor Watcher. Trigger E116 `registration.replaced`. Verified guard: Authenticated topology or registration evidence is observed; only a separate E131 changes the published generation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m15_publication_guard_026

### m15_publication_step_027

Source `M15-T11`. Actor Watcher. Trigger E117 `registration.relinked`. Verified guard: Authenticated topology or registration evidence is observed; only a separate E131 changes the published generation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m15_publication_guard_027

### m15_publication_step_028

Source `M15-T11`. Actor Watcher. Trigger E119 `registration.retired`. Verified guard: Authenticated topology or registration evidence is observed; only a separate E131 changes the published generation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m15_publication_guard_028

### m15_publication_step_029

Source `M15-T11`. Actor Watcher. Trigger E120 `registration.pruned`. Verified guard: Authenticated topology or registration evidence is observed; only a separate E131 changes the published generation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m15_publication_guard_029

### m15_publication_step_030

Source `M15-T11`. Actor Watcher. Trigger E113 `registration.verified`. Verified guard: Authenticated topology or registration evidence is observed; only a separate E131 changes the published generation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m15_publication_guard_030

### m15_publication_step_031

Source `M15-T11`. Actor Watcher. Trigger E116 `registration.replaced`. Verified guard: Authenticated topology or registration evidence is observed; only a separate E131 changes the published generation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m15_publication_guard_031

### m15_publication_step_032

Source `M15-T11`. Actor Watcher. Trigger E117 `registration.relinked`. Verified guard: Authenticated topology or registration evidence is observed; only a separate E131 changes the published generation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m15_publication_guard_032

### m15_publication_step_033

Source `M15-T11`. Actor Watcher. Trigger E119 `registration.retired`. Verified guard: Authenticated topology or registration evidence is observed; only a separate E131 changes the published generation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m15_publication_guard_033

### m15_publication_step_034

Source `M15-T11`. Actor Watcher. Trigger E120 `registration.pruned`. Verified guard: Authenticated topology or registration evidence is observed; only a separate E131 changes the published generation. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m15_publication_guard_034

## States

| State | Description |
|---|---|
| Unknown | Declared draft projection state. |
| Fresh | Declared draft projection state. |
| RefreshRequested | Declared draft projection state. |
| Expired | Declared draft projection state. |

## Transitions

| From | To | Trigger | Guard | Emits |
|---|---|---|---|---|
| Unknown | Fresh | m15_publication_step_001 | m15_publication_guard_001 | |
| Fresh | Fresh | m15_publication_step_002 | m15_publication_guard_002 | |
| Fresh | Fresh | m15_publication_step_003 | m15_publication_guard_003 | |
| Expired | Expired | m15_publication_step_004 | m15_publication_guard_004 | |
| RefreshRequested | RefreshRequested | m15_publication_step_005 | m15_publication_guard_005 | |
| Fresh | Expired | m15_publication_step_006 | m15_publication_guard_006 | |
| Expired | RefreshRequested | m15_publication_step_007 | m15_publication_guard_007 | |
| Unknown | RefreshRequested | m15_publication_step_008 | m15_publication_guard_008 | |
| RefreshRequested | Fresh | m15_publication_step_009 | m15_publication_guard_009 | |
| RefreshRequested | RefreshRequested | m15_publication_step_010 | m15_publication_guard_010 | |
| Fresh | Fresh | m15_publication_step_011 | m15_publication_guard_011 | |
| Expired | Fresh | m15_publication_step_012 | m15_publication_guard_012 | |
| RefreshRequested | Expired | m15_publication_step_013 | m15_publication_guard_013 | |
| RefreshRequested | Unknown | m15_publication_step_014 | m15_publication_guard_014 | |
| Unknown | Unknown | m15_publication_step_015 | m15_publication_guard_015 | |
| Unknown | Unknown | m15_publication_step_016 | m15_publication_guard_016 | |
| Unknown | Unknown | m15_publication_step_017 | m15_publication_guard_017 | |
| Unknown | Unknown | m15_publication_step_018 | m15_publication_guard_018 | |
| Unknown | Unknown | m15_publication_step_019 | m15_publication_guard_019 | |
| Fresh | Fresh | m15_publication_step_020 | m15_publication_guard_020 | |
| Fresh | Fresh | m15_publication_step_021 | m15_publication_guard_021 | |
| Fresh | Fresh | m15_publication_step_022 | m15_publication_guard_022 | |
| Fresh | Fresh | m15_publication_step_023 | m15_publication_guard_023 | |
| Fresh | Fresh | m15_publication_step_024 | m15_publication_guard_024 | |
| Expired | Expired | m15_publication_step_025 | m15_publication_guard_025 | |
| Expired | Expired | m15_publication_step_026 | m15_publication_guard_026 | |
| Expired | Expired | m15_publication_step_027 | m15_publication_guard_027 | |
| Expired | Expired | m15_publication_step_028 | m15_publication_guard_028 | |
| Expired | Expired | m15_publication_step_029 | m15_publication_guard_029 | |
| RefreshRequested | RefreshRequested | m15_publication_step_030 | m15_publication_guard_030 | |
| RefreshRequested | RefreshRequested | m15_publication_step_031 | m15_publication_guard_031 | |
| RefreshRequested | RefreshRequested | m15_publication_step_032 | m15_publication_guard_032 | |
| RefreshRequested | RefreshRequested | m15_publication_step_033 | m15_publication_guard_033 | |
| RefreshRequested | RefreshRequested | m15_publication_step_034 | m15_publication_guard_034 | |

## Unbound source rows

| Source row | Disposition |
|---|---|
| — | All candidate source rows in this projection are linked. |
