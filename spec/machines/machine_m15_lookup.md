---
id: machine_m15_lookup
title: "M15 m15 lookup typed operating model"
type: state_machine
object: state_machine
relationships:
  - type: references
    target: ix://agent-ix/ix-relay/subject_m15_lookup
  - type: consumes
    target: ix://agent-ix/dev-team/E093
  - type: consumes
    target: ix://agent-ix/ix-relay/E131
  - type: consumes
    target: ix://agent-ix/ix-relay/E132
  - type: consumes
    target: ix://agent-ix/ix-relay/E133
  - type: raises
    target: ix://agent-ix/ix-relay/E132
  - type: raises
    target: ix://agent-ix/ix-relay/E134
operating_contract:
  owner: ix://agent-ix/ix-relay/FR-1575
  subject: ix://agent-ix/ix-relay/subject_m15_lookup
  common_contract: ix://agent-ix/dev-team/FR-020
  common_revision: "aba3ce767b18eb268c1bbbb18876d9297d0da7a9"
  initial_state: LookupStarted
  terminal_states: ["Absent","Unique","Ambiguous","Unavailable"]
  actors:
    - id: actor_01
      authority: ix://agent-ix/ix-relay/FR-1575
  transitions:
    - id: m15_lookup_step_001
      operation: m15_lookup_step_001
      event: ix://agent-ix/dev-team/E093
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E134"]
    - id: m15_lookup_step_002
      operation: m15_lookup_step_002
      event: ix://agent-ix/dev-team/E093
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E134"]
    - id: m15_lookup_step_003
      operation: m15_lookup_step_003
      event: ix://agent-ix/dev-team/E093
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E134"]
    - id: m15_lookup_step_004
      operation: m15_lookup_step_004
      event: ix://agent-ix/dev-team/E093
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E134"]
    - id: m15_lookup_step_005
      operation: m15_lookup_step_005
      event: ix://agent-ix/dev-team/E093
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E132"]
    - id: m15_lookup_step_006
      operation: m15_lookup_step_006
      event: ix://agent-ix/ix-relay/E133
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E134"]
    - id: m15_lookup_step_007
      operation: m15_lookup_step_007
      event: ix://agent-ix/dev-team/E093
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E134"]
    - id: m15_lookup_step_008
      operation: m15_lookup_step_008
      event: ix://agent-ix/ix-relay/E131
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E134"]
    - id: m15_lookup_step_009
      operation: m15_lookup_step_009
      event: ix://agent-ix/ix-relay/E131
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E134"]
    - id: m15_lookup_step_010
      operation: m15_lookup_step_010
      event: ix://agent-ix/ix-relay/E131
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E134"]
  guards:
    - clause: m15_lookup_guard_001
      evidence:
        - fact: ix://agent-ix/dev-team/E093
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_lookup_guard_002
      evidence:
        - fact: ix://agent-ix/dev-team/E093
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_lookup_guard_003
      evidence:
        - fact: ix://agent-ix/dev-team/E093
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_lookup_guard_004
      evidence:
        - fact: ix://agent-ix/dev-team/E093
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_lookup_guard_005
      evidence:
        - fact: ix://agent-ix/dev-team/E093
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_lookup_guard_006
      evidence:
        - fact: ix://agent-ix/ix-relay/E133
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_lookup_guard_007
      evidence:
        - fact: ix://agent-ix/dev-team/E093
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_lookup_guard_008
      evidence:
        - fact: ix://agent-ix/ix-relay/E131
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_lookup_guard_009
      evidence:
        - fact: ix://agent-ix/ix-relay/E131
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
    - clause: m15_lookup_guard_010
      evidence:
        - fact: ix://agent-ix/ix-relay/E131
          authority: ix://agent-ix/ix-relay/FR-1575
          freshness_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      on_unknown: wait-for-evidence
  clocks:
    - id: refresh
      authority: ix://agent-ix/ix-relay/FR-1575
      starts_on: ix://agent-ix/ix-relay/E132
      expires_as: ix://agent-ix/ix-relay/E133
      duration_rule: ix://agent-ix/ix-relay/FR-1575-AC-2
      cancel_on: ["ix://agent-ix/ix-relay/E131"]
---
# [machine_m15_lookup] M15 typed operating model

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

## Invariants

### m15_lookup_guard_001

```filament
self.evidence_001 = true
```

### m15_lookup_guard_002

```filament
self.evidence_002 = true
```

### m15_lookup_guard_003

```filament
self.evidence_003 = true
```

### m15_lookup_guard_004

```filament
self.evidence_004 = true
```

### m15_lookup_guard_005

```filament
self.evidence_005 = true
```

### m15_lookup_guard_006

```filament
self.evidence_006 = true
```

### m15_lookup_guard_007

```filament
self.evidence_007 = true
```

### m15_lookup_guard_008

```filament
self.evidence_008 = true
```

### m15_lookup_guard_009

```filament
self.evidence_009 = true
```

### m15_lookup_guard_010

```filament
self.evidence_010 = true
```

## Operations

### m15_lookup_step_001

Source `M15-T12`. Actor Relay resolver. Trigger E093 `message.requested`. The applied evidence is **Verified lookup found one current exact binding**. Source effects: Return binding and generation. The owning requirements specify the permitted effect and its proof obligations.

Pre: m15_lookup_guard_001

### m15_lookup_step_002

Source `M15-T13`. Actor Relay resolver. Trigger E093 `message.requested`. The applied evidence is **Verified complete lookup found no binding**. Source effects: Typed refusal. The owning requirements specify the permitted effect and its proof obligations.

Pre: m15_lookup_guard_002

### m15_lookup_step_003

Source `M15-T14`. Actor Relay resolver. Trigger E093 `message.requested`. The applied evidence is **Verified lookup found several matching bindings**. Source effects: Typed refusal naming the candidates. The owning requirements specify the permitted effect and its proof obligations.

Pre: m15_lookup_guard_003

### m15_lookup_step_004

Source `M15-T15`. Actor Relay resolver. Trigger E093 `message.requested`. The applied evidence is **Lookup evidence has no verified usable match**. Source effects: Typed refusal recipient_unverified. The owning requirements specify the permitted effect and its proof obligations.

Pre: m15_lookup_guard_004

### m15_lookup_step_005

Source `M15-T16`. Actor Relay resolver. Trigger E093 `message.requested`. The applied evidence is **Publication expired or unknown; refresh fits the caller deadline**. Source effects: Wait at most P14. The owning requirements specify the permitted effect and its proof obligations.

Pre: m15_lookup_guard_005

### m15_lookup_step_006

Source `M15-T17`. Actor Relay resolver. Trigger E133 `directory.refresh_failed`. The applied evidence is **The exact refresh failed for this lookup**. Source effects: Typed refusal directory_unavailable; nothing queued. The owning requirements specify the permitted effect and its proof obligations.

Pre: m15_lookup_guard_006

### m15_lookup_step_007

Source `M15-T18`. Actor Relay resolver. Trigger E093 `message.requested`. The applied evidence is **Address is malformed; record typed invalid-address refusal**. Source effects: Typed refusal invalid_address. The owning requirements specify the permitted effect and its proof obligations.

Pre: m15_lookup_guard_007

### m15_lookup_step_008

Source `M15-T12`. Actor Relay resolver. Trigger E131 `directory.published`. The applied evidence is **Refreshed complete publication has one exact live match**. Source effects: Return binding and generation. The owning requirements specify the permitted effect and its proof obligations.

Pre: m15_lookup_guard_008

### m15_lookup_step_009

Source `M15-T12`. Actor Relay resolver. Trigger E131 `directory.published`. The applied evidence is **Refreshed complete publication has no exact match**. Source effects: Return binding and generation. The owning requirements specify the permitted effect and its proof obligations.

Pre: m15_lookup_guard_009

### m15_lookup_step_010

Source `M15-T12`. Actor Relay resolver. Trigger E131 `directory.published`. The applied evidence is **Refreshed publication has several exact live matches**. Source effects: Return binding and generation. The owning requirements specify the permitted effect and its proof obligations.

Pre: m15_lookup_guard_010

## States

| State | Description |
|---|---|
| LookupStarted | Declared draft projection state. |
| Absent | Declared terminal outcome. |
| Unique | Declared terminal outcome. |
| Ambiguous | Declared terminal outcome. |
| Unavailable | Declared terminal outcome. |
| AwaitingRefresh | Declared draft projection state. |

## Transitions

| From | To | Trigger | Guard | Emits |
|---|---|---|---|---|
| LookupStarted | Unique | m15_lookup_step_001 | m15_lookup_guard_001 | |
| LookupStarted | Absent | m15_lookup_step_002 | m15_lookup_guard_002 | |
| LookupStarted | Ambiguous | m15_lookup_step_003 | m15_lookup_guard_003 | |
| LookupStarted | Unavailable | m15_lookup_step_004 | m15_lookup_guard_004 | |
| LookupStarted | AwaitingRefresh | m15_lookup_step_005 | m15_lookup_guard_005 | |
| AwaitingRefresh | Unavailable | m15_lookup_step_006 | m15_lookup_guard_006 | |
| LookupStarted | Absent | m15_lookup_step_007 | m15_lookup_guard_007 | |
| AwaitingRefresh | Unique | m15_lookup_step_008 | m15_lookup_guard_008 | |
| AwaitingRefresh | Absent | m15_lookup_step_009 | m15_lookup_guard_009 | |
| AwaitingRefresh | Ambiguous | m15_lookup_step_010 | m15_lookup_guard_010 | |

## Unbound source rows

| Source row | Disposition |
|---|---|
| — | All candidate source rows in this projection are linked. |
