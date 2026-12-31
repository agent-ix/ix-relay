---
id: machine_m23
title: "M23 m23 typed operating model"
type: state_machine
object: state_machine
relationships:
  - type: references
    target: ix://agent-ix/ix-relay/subject_m23
  - type: consumes
    target: ix://agent-ix/dev-team/E108
  - type: consumes
    target: ix://agent-ix/ix-relay/E109
  - type: consumes
    target: ix://agent-ix/ix-relay/E110
  - type: consumes
    target: ix://agent-ix/ix-relay/E111
  - type: consumes
    target: ix://agent-ix/ix-relay/E375

  - type: consumes
    target: ix://agent-ix/ix-relay/E104
operating_contract:
  owner: ix://agent-ix/ix-relay/FR-1586
  subject: ix://agent-ix/ix-relay/subject_m23
  common_contract: ix://agent-ix/dev-team/FR-020
  common_revision: "aba3ce767b18eb268c1bbbb18876d9297d0da7a9"
  initial_state: Waiting
  terminal_states: ["Resolved"]
  actors:
    - id: actor_01
      authority: ix://agent-ix/ix-relay/FR-1586
    - id: actor_02
      authority: ix://agent-ix/ix-relay/FR-1586
    - id: actor_03
      authority: ix://agent-ix/ix-relay/FR-1586
    - id: actor_04
      authority: ix://agent-ix/ix-relay/FR-1586
    - id: actor_05
      authority: ix://agent-ix/ix-relay/FR-1586
    - id: actor_06
      authority: ix://agent-ix/ix-relay/FR-1586
    - id: actor_07
      authority: ix://agent-ix/ix-relay/FR-1586
    - id: actor_08
      authority: ix://agent-ix/ix-relay/FR-1586
  transitions:
    - id: m23_step_001
      operation: m23_step_001
      event: ix://agent-ix/dev-team/E108
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m23_step_002
      operation: m23_step_002
      event: ix://agent-ix/ix-relay/E109
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m23_step_003
      operation: m23_step_003
      event: ix://agent-ix/ix-relay/E109
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m23_step_004
      operation: m23_step_004
      event: ix://agent-ix/ix-relay/E110
      actor: actor_03
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m23_step_005
      operation: m23_step_005
      event: ix://agent-ix/ix-relay/E110
      actor: actor_03
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m23_step_006
      operation: m23_step_006
      event: ix://agent-ix/ix-relay/E110
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m23_step_007
      operation: m23_step_007
      event: ix://agent-ix/ix-relay/E110
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m23_step_008
      operation: m23_step_008
      event: ix://agent-ix/ix-relay/E111
      actor: actor_05
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m23_step_009
      operation: m23_step_009
      event: ix://agent-ix/ix-relay/E375
      actor: actor_06
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m23_step_010
      operation: m23_step_010
      event: ix://agent-ix/dev-team/E108
      actor: actor_07
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m23_step_011
      operation: m23_step_011
      event: ix://agent-ix/dev-team/E108
      actor: actor_07
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m23_step_012
      operation: m23_step_012
      event: ix://agent-ix/ix-relay/E104
      actor: actor_08
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m23_step_013
      operation: m23_step_013
      event: ix://agent-ix/ix-relay/E109
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m23_step_014
      operation: m23_step_014
      event: ix://agent-ix/ix-relay/E110
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
  guards:
    - clause: m23_guard_001
      evidence:
        - fact: ix://agent-ix/dev-team/E108
          authority: ix://agent-ix/ix-relay/FR-1586
          freshness_rule: ix://agent-ix/ix-relay/FR-1586-AC-2
      on_unknown: wait-for-evidence
    - clause: m23_guard_002
      evidence:
        - fact: ix://agent-ix/ix-relay/E109
          authority: ix://agent-ix/ix-relay/FR-1586
          freshness_rule: ix://agent-ix/ix-relay/FR-1586-AC-2
      on_unknown: wait-for-evidence
    - clause: m23_guard_003
      evidence:
        - fact: ix://agent-ix/ix-relay/E109
          authority: ix://agent-ix/ix-relay/FR-1586
          freshness_rule: ix://agent-ix/ix-relay/FR-1586-AC-2
      on_unknown: wait-for-evidence
    - clause: m23_guard_004
      evidence:
        - fact: ix://agent-ix/ix-relay/E110
          authority: ix://agent-ix/ix-relay/FR-1586
          freshness_rule: ix://agent-ix/ix-relay/FR-1586-AC-2
      on_unknown: wait-for-evidence
    - clause: m23_guard_005
      evidence:
        - fact: ix://agent-ix/ix-relay/E110
          authority: ix://agent-ix/ix-relay/FR-1586
          freshness_rule: ix://agent-ix/ix-relay/FR-1586-AC-2
      on_unknown: wait-for-evidence
    - clause: m23_guard_006
      evidence:
        - fact: ix://agent-ix/ix-relay/E110
          authority: ix://agent-ix/ix-relay/FR-1586
          freshness_rule: ix://agent-ix/ix-relay/FR-1586-AC-2
      on_unknown: wait-for-evidence
    - clause: m23_guard_007
      evidence:
        - fact: ix://agent-ix/ix-relay/E110
          authority: ix://agent-ix/ix-relay/FR-1586
          freshness_rule: ix://agent-ix/ix-relay/FR-1586-AC-2
      on_unknown: wait-for-evidence
    - clause: m23_guard_008
      evidence:
        - fact: ix://agent-ix/ix-relay/E111
          authority: ix://agent-ix/ix-relay/FR-1586
          freshness_rule: ix://agent-ix/ix-relay/FR-1586-AC-2
      on_unknown: wait-for-evidence
    - clause: m23_guard_009
      evidence:
        - fact: ix://agent-ix/ix-relay/E375
          authority: ix://agent-ix/ix-relay/FR-1586
          freshness_rule: ix://agent-ix/ix-relay/FR-1586-AC-2
      on_unknown: wait-for-evidence
    - clause: m23_guard_010
      evidence:
        - fact: ix://agent-ix/dev-team/E108
          authority: ix://agent-ix/ix-relay/FR-1586
          freshness_rule: ix://agent-ix/ix-relay/FR-1586-AC-2
      on_unknown: wait-for-evidence
    - clause: m23_guard_011
      evidence:
        - fact: ix://agent-ix/dev-team/E108
          authority: ix://agent-ix/ix-relay/FR-1586
          freshness_rule: ix://agent-ix/ix-relay/FR-1586-AC-2
      on_unknown: wait-for-evidence
    - clause: m23_guard_012
      evidence:
        - fact: ix://agent-ix/ix-relay/E104
          authority: ix://agent-ix/ix-relay/FR-1586
          freshness_rule: ix://agent-ix/ix-relay/FR-1586-AC-2
      on_unknown: wait-for-evidence
    - clause: m23_guard_013
      evidence:
        - fact: ix://agent-ix/ix-relay/E109
          authority: ix://agent-ix/ix-relay/FR-1586
          freshness_rule: ix://agent-ix/ix-relay/FR-1586-AC-2
      on_unknown: wait-for-evidence
    - clause: m23_guard_014
      evidence:
        - fact: ix://agent-ix/ix-relay/E110
          authority: ix://agent-ix/ix-relay/FR-1586
          freshness_rule: ix://agent-ix/ix-relay/FR-1586-AC-2
      on_unknown: wait-for-evidence
  clocks:
    - id: resolved_retention
      authority: ix://agent-ix/ix-relay/FR-1586
      starts_on: ix://agent-ix/ix-relay/E110
      expires_as: ix://agent-ix/ix-relay/E375
      duration_rule: ix://agent-ix/ix-relay/FR-1586-AC-2
      cancel_on: []
---
# [machine_m23] M23 typed operating model

This draft binds catalogue events through the merged SWM-1545 operating contract at `e8dc67c2fc852e5a40e6972e90e30474cb48d043`. The owning specification FR-1586 retains complete transition semantics, excluded branches, clocks, actor verification and outstanding effect permissions. Each guard field denotes verified evidence of the described source condition. This design still requires the owned evidence adapters and provider effect binding.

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

## Invariants

### m23_guard_001

```filament
self.evidence_001 = true
```

### m23_guard_002

```filament
self.evidence_002 = true
```

### m23_guard_003

```filament
self.evidence_003 = true
```

### m23_guard_004

```filament
self.evidence_004 = true
```

### m23_guard_005

```filament
self.evidence_005 = true
```

### m23_guard_006

```filament
self.evidence_006 = true
```

### m23_guard_007

```filament
self.evidence_007 = true
```

### m23_guard_008

```filament
self.evidence_008 = true
```

### m23_guard_009

```filament
self.evidence_009 = true
```

### m23_guard_010

```filament
self.evidence_010 = true
```

### m23_guard_011

```filament
self.evidence_011 = true
```

### m23_guard_012

```filament
self.evidence_012 = true
```

### m23_guard_013

```filament
self.evidence_013 = true
```

### m23_guard_014

```filament
self.evidence_014 = true
```

## Operations

### m23_step_001

Source `M23-T01`. Actor Authorized lead (or coordinator). Trigger E108 `decision.filed`. The applied evidence is **G1, G2**. Source effects: Store ticket, context, options, recommendation; send the notice to the operator (M17). The owning requirements specify the permitted effect and its proof obligations.

Pre: m23_guard_001

### m23_step_002

Source `M23-T04`. Actor Authorized operator. Trigger E109 `decision.investigation_started`. The applied evidence is **G4, G5**. Source effects: Record operator. The owning requirements specify the permitted effect and its proof obligations.

Pre: m23_guard_002

### m23_step_003

Source `M23-T05`. Actor Authorized operator. Trigger E109 `decision.investigation_started`. The applied evidence is **G4, G5**. Source effects: Record again (repeat investigation is allowed). The owning requirements specify the permitted effect and its proof obligations.

Pre: m23_guard_003

### m23_step_004

Source `M23-T06`. Actor Peter or configured operator. Trigger E110 `decision.resolved`. The applied evidence is **G4, G5**. Source effects: Atomic status update; send the answer to the filing lead (M17) and write it to the ticket. The owning requirements specify the permitted effect and its proof obligations.

Pre: m23_guard_004

### m23_step_005

Source `M23-T06`. Actor Peter or configured operator. Trigger E110 `decision.resolved`. The applied evidence is **G4, G5**. Source effects: Atomic status update; send the answer to the filing lead (M17) and write it to the ticket. The owning requirements specify the permitted effect and its proof obligations.

Pre: m23_guard_005

### m23_step_006

Source `M23-T07`. Actor Operator. Trigger E110 `decision.resolved`. The applied evidence is **not G5**. Source effects: Refused; the atomic check failed. The owning requirements specify the permitted effect and its proof obligations.

Pre: m23_guard_006

### m23_step_007

Source `M23-T07`. Actor Operator. Trigger E110 `decision.resolved`. The applied evidence is **not G5**. Source effects: Refused; the atomic check failed. The owning requirements specify the permitted effect and its proof obligations.

Pre: m23_guard_007

### m23_step_008

Source `M23-T08`. Actor Relay. Trigger E111 `decision.communicated`. The applied evidence is **G6**. Source effects: Record the delivery receipt of the answer. The owning requirements specify the permitted effect and its proof obligations.

Pre: m23_guard_008

### m23_step_009

Source `M23-T11`. Actor Relay clock. Trigger E375 `retention.expired`. The applied evidence is **G7**. Source effects: Remove from the live list; the ticket keeps the answer. The owning requirements specify the permitted effect and its proof obligations.

Pre: m23_guard_009

### m23_step_010

Source `M23-T03`. Actor Authorized lead. Trigger E108 `decision.filed`. Verified guard: Exact existing escalation and filed question replay returns original. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m23_guard_010

### m23_step_011

Source `M23-T03`. Actor Authorized lead. Trigger E108 `decision.filed`. Verified guard: Exact existing escalation and filed question replay returns original. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m23_guard_011

### m23_step_012

Source `M23-T09`. Actor Relay recovery. Trigger E104 `message.dead_lettered`. Verified guard: The exact answer-message dead letter affects communication but not the committed operator decision. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m23_guard_012

### m23_step_013

Source `M23-T10`. Actor Operator. Trigger E109 `decision.investigation_started`. Verified guard: A repeated investigation or answer cannot rewrite the recorded resolution. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m23_guard_013

### m23_step_014

Source `M23-T10`. Actor Operator. Trigger E110 `decision.resolved`. Verified guard: A repeated investigation or answer cannot rewrite the recorded resolution. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m23_guard_014

## States

| State | Description |
|---|---|
| Waiting | Declared draft projection state. |
| Resolved | Declared terminal outcome. |
| Investigating | Declared draft projection state. |

## Transitions

| From | To | Trigger | Guard | Emits |
|---|---|---|---|---|
| Waiting | Waiting | m23_step_001 | m23_guard_001 | |
| Waiting | Investigating | m23_step_002 | m23_guard_002 | |
| Investigating | Investigating | m23_step_003 | m23_guard_003 | |
| Waiting | Resolved | m23_step_004 | m23_guard_004 | |
| Investigating | Resolved | m23_step_005 | m23_guard_005 | |
| Waiting | Waiting | m23_step_006 | m23_guard_006 | |
| Investigating | Investigating | m23_step_007 | m23_guard_007 | |
| Resolved | Resolved | m23_step_008 | m23_guard_008 | |
| Resolved | Resolved | m23_step_009 | m23_guard_009 | |
| Waiting | Waiting | m23_step_010 | m23_guard_010 | |
| Investigating | Investigating | m23_step_011 | m23_guard_011 | |
| Resolved | Resolved | m23_step_012 | m23_guard_012 | |
| Resolved | Resolved | m23_step_013 | m23_guard_013 | |
| Resolved | Resolved | m23_step_014 | m23_guard_014 | |

## Unbound source rows

| Source row | Disposition |
|---|---|
| M23-T02 | Target branch needs explicit guarded normalization |
