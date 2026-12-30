---
id: machine_m17
title: "M17 m17 typed operating model"
type: state_machine
object: state_machine
relationships:
  - type: references
    target: ix://agent-ix/ix-relay/subject_m17
  - type: consumes
    target: ix://agent-ix/dev-team/E093
  - type: consumes
    target: ix://agent-ix/ix-relay/E094
  - type: consumes
    target: ix://agent-ix/ix-relay/E095
  - type: consumes
    target: ix://agent-ix/ix-relay/E134
  - type: consumes
    target: ix://agent-ix/ix-relay/E360
  - type: consumes
    target: ix://agent-ix/ix-relay/E361
  - type: consumes
    target: ix://agent-ix/ix-relay/E362
  - type: raises
    target: ix://agent-ix/ix-relay/E095
  - type: raises
    target: ix://agent-ix/ix-relay/E361
operating_contract:
  owner: ix://agent-ix/ix-relay/FR-1580
  subject: ix://agent-ix/ix-relay/subject_m17
  common_contract: ix://agent-ix/dev-team/FR-020
  common_revision: "aba3ce767b18eb268c1bbbb18876d9297d0da7a9"
  initial_state: Created
  terminal_states: ["Queued","Refused","Duplicate","Cancelled"]
  actors:
    - id: actor_01
      authority: ix://agent-ix/ix-relay/FR-1580
    - id: actor_02
      authority: ix://agent-ix/ix-relay/FR-1580
    - id: actor_03
      authority: ix://agent-ix/ix-relay/FR-1580
    - id: actor_04
      authority: ix://agent-ix/ix-relay/FR-1580
    - id: actor_05
      authority: ix://agent-ix/ix-relay/FR-1580
  transitions:
    - id: m17_step_001
      operation: m17_step_001
      event: ix://agent-ix/dev-team/E093
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m17_step_002
      operation: m17_step_002
      event: ix://agent-ix/dev-team/E093
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E095"]
    - id: m17_step_003
      operation: m17_step_003
      event: ix://agent-ix/ix-relay/E361
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m17_step_004
      operation: m17_step_004
      event: ix://agent-ix/ix-relay/E360
      actor: actor_03
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m17_step_005
      operation: m17_step_005
      event: ix://agent-ix/ix-relay/E360
      actor: actor_03
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E095"]
    - id: m17_step_006
      operation: m17_step_006
      event: ix://agent-ix/ix-relay/E134
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m17_step_007
      operation: m17_step_007
      event: ix://agent-ix/ix-relay/E134
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E095"]
    - id: m17_step_008
      operation: m17_step_008
      event: ix://agent-ix/ix-relay/E094
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m17_step_009
      operation: m17_step_009
      event: ix://agent-ix/ix-relay/E362
      actor: actor_05
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m17_step_010
      operation: m17_step_010
      event: ix://agent-ix/ix-relay/E362
      actor: actor_05
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m17_step_011
      operation: m17_step_011
      event: ix://agent-ix/ix-relay/E362
      actor: actor_05
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m17_step_012
      operation: m17_step_012
      event: ix://agent-ix/dev-team/E093
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E361"]
    - id: m17_step_013
      operation: m17_step_013
      event: ix://agent-ix/dev-team/E093
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E361"]
    - id: m17_step_014
      operation: m17_step_014
      event: ix://agent-ix/dev-team/E093
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E361"]
    - id: m17_step_015
      operation: m17_step_015
      event: ix://agent-ix/dev-team/E093
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E361"]
    - id: m17_step_016
      operation: m17_step_016
      event: ix://agent-ix/ix-relay/E095
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m17_step_017
      operation: m17_step_017
      event: ix://agent-ix/ix-relay/E095
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m17_step_018
      operation: m17_step_018
      event: ix://agent-ix/ix-relay/E095
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
  guards:
    - clause: m17_guard_001
      evidence:
        - fact: ix://agent-ix/dev-team/E093
          authority: ix://agent-ix/ix-relay/FR-1580
          freshness_rule: ix://agent-ix/ix-relay/FR-1580-AC-2
      on_unknown: wait-for-evidence
    - clause: m17_guard_002
      evidence:
        - fact: ix://agent-ix/dev-team/E093
          authority: ix://agent-ix/ix-relay/FR-1580
          freshness_rule: ix://agent-ix/ix-relay/FR-1580-AC-2
      on_unknown: wait-for-evidence
    - clause: m17_guard_003
      evidence:
        - fact: ix://agent-ix/ix-relay/E361
          authority: ix://agent-ix/ix-relay/FR-1580
          freshness_rule: ix://agent-ix/ix-relay/FR-1580-AC-2
      on_unknown: wait-for-evidence
    - clause: m17_guard_004
      evidence:
        - fact: ix://agent-ix/ix-relay/E360
          authority: ix://agent-ix/ix-relay/FR-1580
          freshness_rule: ix://agent-ix/ix-relay/FR-1580-AC-2
      on_unknown: wait-for-evidence
    - clause: m17_guard_005
      evidence:
        - fact: ix://agent-ix/ix-relay/E360
          authority: ix://agent-ix/ix-relay/FR-1580
          freshness_rule: ix://agent-ix/ix-relay/FR-1580-AC-2
      on_unknown: wait-for-evidence
    - clause: m17_guard_006
      evidence:
        - fact: ix://agent-ix/ix-relay/E134
          authority: ix://agent-ix/ix-relay/FR-1580
          freshness_rule: ix://agent-ix/ix-relay/FR-1580-AC-2
      on_unknown: wait-for-evidence
    - clause: m17_guard_007
      evidence:
        - fact: ix://agent-ix/ix-relay/E134
          authority: ix://agent-ix/ix-relay/FR-1580
          freshness_rule: ix://agent-ix/ix-relay/FR-1580-AC-2
      on_unknown: wait-for-evidence
    - clause: m17_guard_008
      evidence:
        - fact: ix://agent-ix/ix-relay/E094
          authority: ix://agent-ix/ix-relay/FR-1580
          freshness_rule: ix://agent-ix/ix-relay/FR-1580-AC-2
      on_unknown: wait-for-evidence
    - clause: m17_guard_009
      evidence:
        - fact: ix://agent-ix/ix-relay/E362
          authority: ix://agent-ix/ix-relay/FR-1580
          freshness_rule: ix://agent-ix/ix-relay/FR-1580-AC-2
      on_unknown: wait-for-evidence
    - clause: m17_guard_010
      evidence:
        - fact: ix://agent-ix/ix-relay/E362
          authority: ix://agent-ix/ix-relay/FR-1580
          freshness_rule: ix://agent-ix/ix-relay/FR-1580-AC-2
      on_unknown: wait-for-evidence
    - clause: m17_guard_011
      evidence:
        - fact: ix://agent-ix/ix-relay/E362
          authority: ix://agent-ix/ix-relay/FR-1580
          freshness_rule: ix://agent-ix/ix-relay/FR-1580-AC-2
      on_unknown: wait-for-evidence
    - clause: m17_guard_012
      evidence:
        - fact: ix://agent-ix/dev-team/E093
          authority: ix://agent-ix/ix-relay/FR-1580
          freshness_rule: ix://agent-ix/ix-relay/FR-1580-AC-2
      on_unknown: wait-for-evidence
    - clause: m17_guard_013
      evidence:
        - fact: ix://agent-ix/dev-team/E093
          authority: ix://agent-ix/ix-relay/FR-1580
          freshness_rule: ix://agent-ix/ix-relay/FR-1580-AC-2
      on_unknown: wait-for-evidence
    - clause: m17_guard_014
      evidence:
        - fact: ix://agent-ix/dev-team/E093
          authority: ix://agent-ix/ix-relay/FR-1580
          freshness_rule: ix://agent-ix/ix-relay/FR-1580-AC-2
      on_unknown: wait-for-evidence
    - clause: m17_guard_015
      evidence:
        - fact: ix://agent-ix/dev-team/E093
          authority: ix://agent-ix/ix-relay/FR-1580
          freshness_rule: ix://agent-ix/ix-relay/FR-1580-AC-2
      on_unknown: wait-for-evidence
    - clause: m17_guard_016
      evidence:
        - fact: ix://agent-ix/ix-relay/E095
          authority: ix://agent-ix/ix-relay/FR-1580
          freshness_rule: ix://agent-ix/ix-relay/FR-1580-AC-2
      on_unknown: wait-for-evidence
    - clause: m17_guard_017
      evidence:
        - fact: ix://agent-ix/ix-relay/E095
          authority: ix://agent-ix/ix-relay/FR-1580
          freshness_rule: ix://agent-ix/ix-relay/FR-1580-AC-2
      on_unknown: wait-for-evidence
    - clause: m17_guard_018
      evidence:
        - fact: ix://agent-ix/ix-relay/E095
          authority: ix://agent-ix/ix-relay/FR-1580
          freshness_rule: ix://agent-ix/ix-relay/FR-1580-AC-2
      on_unknown: wait-for-evidence
  clocks:
    - id: send_deadline
      authority: ix://agent-ix/ix-relay/FR-1580
      starts_on: ix://agent-ix/dev-team/E093
      expires_as: ix://agent-ix/ix-relay/E362
      duration_rule: ix://agent-ix/ix-relay/FR-1580-AC-2
      cancel_on: ["ix://agent-ix/ix-relay/E094","ix://agent-ix/ix-relay/E095"]
---
# [machine_m17] M17 typed operating model

This draft binds catalogue events through the merged SWM-1545 operating contract at `e8dc67c2fc852e5a40e6972e90e30474cb48d043`. The owning specification FR-1580 retains complete transition semantics, excluded branches, clocks, actor verification and outstanding effect permissions. Each guard field denotes verified evidence of the described source condition. This design still requires the owned evidence adapters and provider effect binding.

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

## Invariants

### m17_guard_001

```filament
self.evidence_001 = true
```

### m17_guard_002

```filament
self.evidence_002 = true
```

### m17_guard_003

```filament
self.evidence_003 = true
```

### m17_guard_004

```filament
self.evidence_004 = true
```

### m17_guard_005

```filament
self.evidence_005 = true
```

### m17_guard_006

```filament
self.evidence_006 = true
```

### m17_guard_007

```filament
self.evidence_007 = true
```

### m17_guard_008

```filament
self.evidence_008 = true
```

### m17_guard_009

```filament
self.evidence_009 = true
```

### m17_guard_010

```filament
self.evidence_010 = true
```

### m17_guard_011

```filament
self.evidence_011 = true
```

### m17_guard_012

```filament
self.evidence_012 = true
```

### m17_guard_013

```filament
self.evidence_013 = true
```

### m17_guard_014

```filament
self.evidence_014 = true
```

### m17_guard_015

```filament
self.evidence_015 = true
```

### m17_guard_016

```filament
self.evidence_016 = true
```

### m17_guard_017

```filament
self.evidence_017 = true
```

### m17_guard_018

```filament
self.evidence_018 = true
```

## Operations

### m17_step_001

Source `M17-T01`. Actor Sender. Trigger E093 `message.requested`. The applied evidence is **G1**. Source effects: None stored yet. The owning requirements specify the permitted effect and its proof obligations.

Pre: m17_guard_001

### m17_step_002

Source `M17-T02`. Actor Sender. Trigger E093 `message.requested`. The applied evidence is **not G1**. Source effects: Typed refusal sender_unknown. The owning requirements specify the permitted effect and its proof obligations.

Pre: m17_guard_002

### m17_step_003

Source `M17-T03`. Actor Relay store. Trigger E361 `message.duplicate_detected`. The applied evidence is **G2**. Source effects: Return the original message ID and its current state. The owning requirements specify the permitted effect and its proof obligations.

Pre: m17_guard_003

### m17_step_004

Source `M17-T04`. Actor Relay send validator. Trigger E360 `message.validated`. The applied evidence is **G3**. Source effects: Start lookup (M15). The owning requirements specify the permitted effect and its proof obligations.

Pre: m17_guard_004

### m17_step_005

Source `M17-T05`. Actor Relay send validator. Trigger E360 `message.validated`. The applied evidence is **not G3**. Source effects: Typed refusal too_large or unsafe_content. The owning requirements specify the permitted effect and its proof obligations.

Pre: m17_guard_005

### m17_step_006

Source `M17-T06`. Actor Relay resolver. Trigger E134 `directory.resolved`. The applied evidence is **G4**. Source effects: Pin recipient binding and generation. The owning requirements specify the permitted effect and its proof obligations.

Pre: m17_guard_006

### m17_step_007

Source `M17-T07`. Actor Relay resolver. Trigger E134 `directory.resolved`. The applied evidence is **none**. Source effects: Typed refusal with the lookup result; nothing queued. The owning requirements specify the permitted effect and its proof obligations.

Pre: m17_guard_007

### m17_step_008

Source `M17-T08`. Actor Relay store. Trigger E094 `message.queued`. The applied evidence is **G5**. Source effects: Atomically: append to inbox, assign message ID and enqueue order, write history and the send wake, write Queued receipt. The owning requirements specify the permitted effect and its proof obligations.

Pre: m17_guard_008

### m17_step_009

Source `M17-T11`. Actor Sender or send deadline. Trigger E362 `message.send_cancelled`. The applied evidence is **none**. Source effects: None stored. The owning requirements specify the permitted effect and its proof obligations.

Pre: m17_guard_009

### m17_step_010

Source `M17-T11`. Actor Sender or send deadline. Trigger E362 `message.send_cancelled`. The applied evidence is **none**. Source effects: None stored. The owning requirements specify the permitted effect and its proof obligations.

Pre: m17_guard_010

### m17_step_011

Source `M17-T11`. Actor Sender or send deadline. Trigger E362 `message.send_cancelled`. The applied evidence is **none**. Source effects: None stored. The owning requirements specify the permitted effect and its proof obligations.

Pre: m17_guard_011

### m17_step_012

Source `M17-T13`. Actor Sender. Trigger E093 `message.requested`. The applied evidence is **G2**. Source effects: Return the recorded outcome; no second message. The owning requirements specify the permitted effect and its proof obligations.

Pre: m17_guard_012

### m17_step_013

Source `M17-T13`. Actor Sender. Trigger E093 `message.requested`. The applied evidence is **G2**. Source effects: Return the recorded outcome; no second message. The owning requirements specify the permitted effect and its proof obligations.

Pre: m17_guard_013

### m17_step_014

Source `M17-T13`. Actor Sender. Trigger E093 `message.requested`. The applied evidence is **G2**. Source effects: Return the recorded outcome; no second message. The owning requirements specify the permitted effect and its proof obligations.

Pre: m17_guard_014

### m17_step_015

Source `M17-T13`. Actor Sender. Trigger E093 `message.requested`. The applied evidence is **G2**. Source effects: Return the recorded outcome; no second message. The owning requirements specify the permitted effect and its proof obligations.

Pre: m17_guard_015

### m17_step_016

Source `M17-T09`. Actor Relay store. Trigger E095 `message.refused`. Verified guard: Store reports exact invalid grant or assignment against the uncommitted request. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m17_guard_016

### m17_step_017

Source `M17-T10`. Actor Relay store. Trigger E095 `message.refused`. Verified guard: Store reports that exact current grant or assignment evidence is unavailable. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m17_guard_017

### m17_step_018

Source `M17-T12`. Actor Relay store. Trigger E095 `message.refused`. Verified guard: The committed state was read back and store proves failure before append. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m17_guard_018

## States

| State | Description |
|---|---|
| Created | Declared draft projection state. |
| Queued | Declared terminal outcome. |
| Refused | Declared terminal outcome. |
| Duplicate | Declared terminal outcome. |
| Cancelled | Declared terminal outcome. |
| Validating | Declared draft projection state. |
| Resolving | Declared draft projection state. |
| Authorized | Declared draft projection state. |

## Transitions

| From | To | Trigger | Guard | Emits |
|---|---|---|---|---|
| Created | Validating | m17_step_001 | m17_guard_001 | |
| Created | Refused | m17_step_002 | m17_guard_002 | |
| Validating | Duplicate | m17_step_003 | m17_guard_003 | |
| Validating | Resolving | m17_step_004 | m17_guard_004 | |
| Validating | Refused | m17_step_005 | m17_guard_005 | |
| Resolving | Authorized | m17_step_006 | m17_guard_006 | |
| Resolving | Refused | m17_step_007 | m17_guard_007 | |
| Authorized | Queued | m17_step_008 | m17_guard_008 | |
| Created | Cancelled | m17_step_009 | m17_guard_009 | |
| Validating | Cancelled | m17_step_010 | m17_guard_010 | |
| Resolving | Cancelled | m17_step_011 | m17_guard_011 | |
| Queued | Queued | m17_step_012 | m17_guard_012 | |
| Refused | Refused | m17_step_013 | m17_guard_013 | |
| Duplicate | Duplicate | m17_step_014 | m17_guard_014 | |
| Cancelled | Cancelled | m17_step_015 | m17_guard_015 | |
| Authorized | Refused | m17_step_016 | m17_guard_016 | |
| Authorized | Refused | m17_step_017 | m17_guard_017 | |
| Authorized | Refused | m17_step_018 | m17_guard_018 | |

## Unbound source rows

| Source row | Disposition |
|---|---|
| M17-T14 | No unambiguous primary catalogue trigger |
