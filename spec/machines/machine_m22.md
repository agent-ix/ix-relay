---
id: machine_m22
title: "M22 m22 typed operating model"
type: state_machine
object: state_machine
relationships:
  - type: references
    target: ix://agent-ix/ix-relay/subject_m22
  - type: consumes
    target: ix://agent-ix/ix-relay/E094
  - type: consumes
    target: ix://agent-ix/ix-relay/E095
  - type: consumes
    target: ix://agent-ix/ix-relay/E104
  - type: consumes
    target: ix://agent-ix/ix-relay/E107
  - type: consumes
    target: ix://agent-ix/ix-relay/E138
  - type: consumes
    target: ix://agent-ix/ix-relay/E139
  - type: consumes
    target: ix://agent-ix/ix-relay/E366
  - type: consumes
    target: ix://agent-ix/ix-relay/E374
  - type: consumes
    target: ix://agent-ix/ix-relay/E375
  - type: raises
    target: ix://agent-ix/ix-relay/E104
  - type: raises
    target: ix://agent-ix/ix-relay/E140
  - type: consumes
    target: ix://agent-ix/ix-relay/E115
  - type: consumes
    target: ix://agent-ix/ix-relay/E116
  - type: consumes
    target: ix://agent-ix/ix-relay/E119
  - type: consumes
    target: ix://agent-ix/ix-relay/E120
  - type: consumes
    target: ix://agent-ix/ix-relay/E099
  - type: consumes
    target: ix://agent-ix/ix-relay/E113
  - type: consumes
    target: ix://agent-ix/ix-relay/E117
  - type: consumes
    target: ix://agent-ix/ix-runtime/E149
  - type: consumes
    target: ix://agent-ix/ix-relay/E137
  - type: consumes
    target: ix://agent-ix/ix-relay/E101
operating_contract:
  owner: ix://agent-ix/ix-relay/FR-1585
  subject: ix://agent-ix/ix-relay/subject_m22
  common_contract: ix://agent-ix/dev-team/FR-020
  common_revision: "aba3ce767b18eb268c1bbbb18876d9297d0da7a9"
  initial_state: Detected
  terminal_states: ["Forwarded","Replayed","Purged"]
  actors:
    - id: actor_01
      authority: ix://agent-ix/ix-relay/FR-1585
    - id: actor_02
      authority: ix://agent-ix/ix-relay/FR-1585
    - id: actor_03
      authority: ix://agent-ix/ix-relay/FR-1585
    - id: actor_04
      authority: ix://agent-ix/ix-relay/FR-1585
    - id: actor_05
      authority: ix://agent-ix/ix-relay/FR-1585
    - id: actor_06
      authority: ix://agent-ix/ix-relay/FR-1585
    - id: actor_07
      authority: ix://agent-ix/ix-relay/FR-1585
    - id: actor_08
      authority: ix://agent-ix/ix-relay/FR-1585
    - id: actor_09
      authority: ix://agent-ix/ix-relay/FR-1585
  transitions:
    - id: m22_step_001
      operation: m22_step_001
      event: ix://agent-ix/ix-relay/E104
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m22_step_002
      operation: m22_step_002
      event: ix://agent-ix/ix-relay/E374
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m22_step_003
      operation: m22_step_003
      event: ix://agent-ix/ix-relay/E374
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m22_step_004
      operation: m22_step_004
      event: ix://agent-ix/ix-relay/E374
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E104"]
    - id: m22_step_005
      operation: m22_step_005
      event: ix://agent-ix/ix-relay/E138
      actor: actor_03
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E104"]
    - id: m22_step_006
      operation: m22_step_006
      event: ix://agent-ix/ix-relay/E107
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m22_step_007
      operation: m22_step_007
      event: ix://agent-ix/ix-relay/E366
      actor: actor_04
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m22_step_008
      operation: m22_step_008
      event: ix://agent-ix/ix-relay/E375
      actor: actor_03
      guard_mode: clause
      permitted_effects: []
      emitted_events: ["ix://agent-ix/ix-relay/E140"]
    - id: m22_step_009
      operation: m22_step_009
      event: ix://agent-ix/ix-relay/E139
      actor: actor_05
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m22_step_010
      operation: m22_step_010
      event: ix://agent-ix/ix-relay/E094
      actor: actor_01
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m22_step_011
      operation: m22_step_011
      event: ix://agent-ix/ix-relay/E095
      actor: actor_06
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m22_step_012
      operation: m22_step_012
      event: ix://agent-ix/ix-relay/E139
      actor: actor_07
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m22_step_013
      operation: m22_step_013
      event: ix://agent-ix/ix-relay/E139
      actor: actor_07
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m22_step_014
      operation: m22_step_014
      event: ix://agent-ix/ix-relay/E115
      actor: actor_08
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m22_step_015
      operation: m22_step_015
      event: ix://agent-ix/ix-relay/E116
      actor: actor_08
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m22_step_016
      operation: m22_step_016
      event: ix://agent-ix/ix-relay/E119
      actor: actor_08
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m22_step_017
      operation: m22_step_017
      event: ix://agent-ix/ix-relay/E120
      actor: actor_08
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m22_step_018
      operation: m22_step_018
      event: ix://agent-ix/ix-relay/E099
      actor: actor_08
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m22_step_019
      operation: m22_step_019
      event: ix://agent-ix/ix-relay/E138
      actor: actor_08
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m22_step_020
      operation: m22_step_020
      event: ix://agent-ix/ix-relay/E113
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m22_step_021
      operation: m22_step_021
      event: ix://agent-ix/ix-relay/E116
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m22_step_022
      operation: m22_step_022
      event: ix://agent-ix/ix-relay/E117
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m22_step_023
      operation: m22_step_023
      event: ix://agent-ix/ix-runtime/E149
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m22_step_024
      operation: m22_step_024
      event: ix://agent-ix/ix-relay/E116
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m22_step_025
      operation: m22_step_025
      event: ix://agent-ix/ix-relay/E119
      actor: actor_02
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m22_step_026
      operation: m22_step_026
      event: ix://agent-ix/ix-relay/E137
      actor: actor_09
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m22_step_027
      operation: m22_step_027
      event: ix://agent-ix/ix-relay/E101
      actor: actor_09
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m22_step_028
      operation: m22_step_028
      event: ix://agent-ix/ix-relay/E137
      actor: actor_09
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
    - id: m22_step_029
      operation: m22_step_029
      event: ix://agent-ix/ix-relay/E101
      actor: actor_09
      guard_mode: clause
      permitted_effects: []
      emitted_events: []
  guards:
    - clause: m22_guard_001
      evidence:
        - fact: ix://agent-ix/ix-relay/E104
          authority: ix://agent-ix/ix-relay/FR-1585
          freshness_rule: ix://agent-ix/ix-relay/FR-1585-AC-2
      on_unknown: wait-for-evidence
    - clause: m22_guard_002
      evidence:
        - fact: ix://agent-ix/ix-relay/E374
          authority: ix://agent-ix/ix-relay/FR-1585
          freshness_rule: ix://agent-ix/ix-relay/FR-1585-AC-2
      on_unknown: wait-for-evidence
    - clause: m22_guard_003
      evidence:
        - fact: ix://agent-ix/ix-relay/E374
          authority: ix://agent-ix/ix-relay/FR-1585
          freshness_rule: ix://agent-ix/ix-relay/FR-1585-AC-2
      on_unknown: wait-for-evidence
    - clause: m22_guard_004
      evidence:
        - fact: ix://agent-ix/ix-relay/E374
          authority: ix://agent-ix/ix-relay/FR-1585
          freshness_rule: ix://agent-ix/ix-relay/FR-1585-AC-2
      on_unknown: wait-for-evidence
    - clause: m22_guard_005
      evidence:
        - fact: ix://agent-ix/ix-relay/E138
          authority: ix://agent-ix/ix-relay/FR-1585
          freshness_rule: ix://agent-ix/ix-relay/FR-1585-AC-2
      on_unknown: wait-for-evidence
    - clause: m22_guard_006
      evidence:
        - fact: ix://agent-ix/ix-relay/E107
          authority: ix://agent-ix/ix-relay/FR-1585
          freshness_rule: ix://agent-ix/ix-relay/FR-1585-AC-2
      on_unknown: wait-for-evidence
    - clause: m22_guard_007
      evidence:
        - fact: ix://agent-ix/ix-relay/E366
          authority: ix://agent-ix/ix-relay/FR-1585
          freshness_rule: ix://agent-ix/ix-relay/FR-1585-AC-2
      on_unknown: wait-for-evidence
    - clause: m22_guard_008
      evidence:
        - fact: ix://agent-ix/ix-relay/E375
          authority: ix://agent-ix/ix-relay/FR-1585
          freshness_rule: ix://agent-ix/ix-relay/FR-1585-AC-2
      on_unknown: wait-for-evidence
    - clause: m22_guard_009
      evidence:
        - fact: ix://agent-ix/ix-relay/E139
          authority: ix://agent-ix/ix-relay/FR-1585
          freshness_rule: ix://agent-ix/ix-relay/FR-1585-AC-2
      on_unknown: wait-for-evidence
    - clause: m22_guard_010
      evidence:
        - fact: ix://agent-ix/ix-relay/E094
          authority: ix://agent-ix/ix-relay/FR-1585
          freshness_rule: ix://agent-ix/ix-relay/FR-1585-AC-2
      on_unknown: wait-for-evidence
    - clause: m22_guard_011
      evidence:
        - fact: ix://agent-ix/ix-relay/E095
          authority: ix://agent-ix/ix-relay/FR-1585
          freshness_rule: ix://agent-ix/ix-relay/FR-1585-AC-2
      on_unknown: wait-for-evidence
    - clause: m22_guard_012
      evidence:
        - fact: ix://agent-ix/ix-relay/E139
          authority: ix://agent-ix/ix-relay/FR-1585
          freshness_rule: ix://agent-ix/ix-relay/FR-1585-AC-2
      on_unknown: wait-for-evidence
    - clause: m22_guard_013
      evidence:
        - fact: ix://agent-ix/ix-relay/E139
          authority: ix://agent-ix/ix-relay/FR-1585
          freshness_rule: ix://agent-ix/ix-relay/FR-1585-AC-2
      on_unknown: wait-for-evidence
    - clause: m22_guard_014
      evidence:
        - fact: ix://agent-ix/ix-relay/E115
          authority: ix://agent-ix/ix-relay/FR-1585
          freshness_rule: ix://agent-ix/ix-relay/FR-1585-AC-2
      on_unknown: wait-for-evidence
    - clause: m22_guard_015
      evidence:
        - fact: ix://agent-ix/ix-relay/E116
          authority: ix://agent-ix/ix-relay/FR-1585
          freshness_rule: ix://agent-ix/ix-relay/FR-1585-AC-2
      on_unknown: wait-for-evidence
    - clause: m22_guard_016
      evidence:
        - fact: ix://agent-ix/ix-relay/E119
          authority: ix://agent-ix/ix-relay/FR-1585
          freshness_rule: ix://agent-ix/ix-relay/FR-1585-AC-2
      on_unknown: wait-for-evidence
    - clause: m22_guard_017
      evidence:
        - fact: ix://agent-ix/ix-relay/E120
          authority: ix://agent-ix/ix-relay/FR-1585
          freshness_rule: ix://agent-ix/ix-relay/FR-1585-AC-2
      on_unknown: wait-for-evidence
    - clause: m22_guard_018
      evidence:
        - fact: ix://agent-ix/ix-relay/E099
          authority: ix://agent-ix/ix-relay/FR-1585
          freshness_rule: ix://agent-ix/ix-relay/FR-1585-AC-2
      on_unknown: wait-for-evidence
    - clause: m22_guard_019
      evidence:
        - fact: ix://agent-ix/ix-relay/E138
          authority: ix://agent-ix/ix-relay/FR-1585
          freshness_rule: ix://agent-ix/ix-relay/FR-1585-AC-2
      on_unknown: wait-for-evidence
    - clause: m22_guard_020
      evidence:
        - fact: ix://agent-ix/ix-relay/E113
          authority: ix://agent-ix/ix-relay/FR-1585
          freshness_rule: ix://agent-ix/ix-relay/FR-1585-AC-2
      on_unknown: wait-for-evidence
    - clause: m22_guard_021
      evidence:
        - fact: ix://agent-ix/ix-relay/E116
          authority: ix://agent-ix/ix-relay/FR-1585
          freshness_rule: ix://agent-ix/ix-relay/FR-1585-AC-2
      on_unknown: wait-for-evidence
    - clause: m22_guard_022
      evidence:
        - fact: ix://agent-ix/ix-relay/E117
          authority: ix://agent-ix/ix-relay/FR-1585
          freshness_rule: ix://agent-ix/ix-relay/FR-1585-AC-2
      on_unknown: wait-for-evidence
    - clause: m22_guard_023
      evidence:
        - fact: ix://agent-ix/ix-runtime/E149
          authority: ix://agent-ix/ix-relay/FR-1585
          freshness_rule: ix://agent-ix/ix-relay/FR-1585-AC-2
      on_unknown: wait-for-evidence
    - clause: m22_guard_024
      evidence:
        - fact: ix://agent-ix/ix-relay/E116
          authority: ix://agent-ix/ix-relay/FR-1585
          freshness_rule: ix://agent-ix/ix-relay/FR-1585-AC-2
      on_unknown: wait-for-evidence
    - clause: m22_guard_025
      evidence:
        - fact: ix://agent-ix/ix-relay/E119
          authority: ix://agent-ix/ix-relay/FR-1585
          freshness_rule: ix://agent-ix/ix-relay/FR-1585-AC-2
      on_unknown: wait-for-evidence
    - clause: m22_guard_026
      evidence:
        - fact: ix://agent-ix/ix-relay/E137
          authority: ix://agent-ix/ix-relay/FR-1585
          freshness_rule: ix://agent-ix/ix-relay/FR-1585-AC-2
      on_unknown: wait-for-evidence
    - clause: m22_guard_027
      evidence:
        - fact: ix://agent-ix/ix-relay/E101
          authority: ix://agent-ix/ix-relay/FR-1585
          freshness_rule: ix://agent-ix/ix-relay/FR-1585-AC-2
      on_unknown: wait-for-evidence
    - clause: m22_guard_028
      evidence:
        - fact: ix://agent-ix/ix-relay/E137
          authority: ix://agent-ix/ix-relay/FR-1585
          freshness_rule: ix://agent-ix/ix-relay/FR-1585-AC-2
      on_unknown: wait-for-evidence
    - clause: m22_guard_029
      evidence:
        - fact: ix://agent-ix/ix-relay/E101
          authority: ix://agent-ix/ix-relay/FR-1585
          freshness_rule: ix://agent-ix/ix-relay/FR-1585-AC-2
      on_unknown: wait-for-evidence
  clocks:
    - id: retention
      authority: ix://agent-ix/ix-relay/FR-1585
      starts_on: ix://agent-ix/ix-relay/E104
      expires_as: ix://agent-ix/ix-relay/E375
      duration_rule: ix://agent-ix/ix-relay/FR-1585-AC-2
      cancel_on: []
---
# [machine_m22] M22 typed operating model

This draft binds catalogue events through the merged SWM-1545 operating contract at `e8dc67c2fc852e5a40e6972e90e30474cb48d043`. The owning specification FR-1585 retains complete transition semantics, excluded branches, clocks, actor verification and outstanding effect permissions. Each guard field denotes verified evidence of the described source condition. This design still requires the owned evidence adapters and provider effect binding.

## Properties

E139 retains its existing authorized-operator issuer. A sender invocation is a
request, not this event. Replay evidence is true only for authenticated eligible
ordinary mail with resolved original custody/no competing effect. Managed replay
remains held under FR-1585 G6/invariant 3 pending issuer/eligibility reconciliation;
operator-looking input, logical Failed and late proof grant no replay authority.

| Field | Type | Multiplicity | Constraints |
|---|---|---|---|
| ordinary_replay_eligible | Boolean | 0..1 | |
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

## Invariants

### m22_guard_001

```filament
self.evidence_001 = true
```

### m22_guard_002

```filament
self.evidence_002 = true
```

### m22_guard_003

```filament
self.evidence_003 = true
```

### m22_guard_004

```filament
self.evidence_004 = true
```

### m22_guard_005

```filament
self.evidence_005 = true
```

### m22_guard_006

```filament
self.evidence_006 = true
```

### m22_guard_007

```filament
self.evidence_007 = true
```

### m22_guard_008

```filament
self.evidence_008 = true
```

### m22_guard_009

```filament
self.evidence_009 = true and self.ordinary_replay_eligible = true
```

### m22_guard_010

```filament
self.evidence_010 = true
```

### m22_guard_011

```filament
self.evidence_011 = true
```

### m22_guard_012

```filament
self.evidence_012 = true
```

### m22_guard_013

```filament
self.evidence_013 = true
```

### m22_guard_014

```filament
self.evidence_014 = true
```

### m22_guard_015

```filament
self.evidence_015 = true
```

### m22_guard_016

```filament
self.evidence_016 = true
```

### m22_guard_017

```filament
self.evidence_017 = true
```

### m22_guard_018

```filament
self.evidence_018 = true
```

### m22_guard_019

```filament
self.evidence_019 = true
```

### m22_guard_020

```filament
self.evidence_020 = true
```

### m22_guard_021

```filament
self.evidence_021 = true
```

### m22_guard_022

```filament
self.evidence_022 = true
```

### m22_guard_023

```filament
self.evidence_023 = true
```

### m22_guard_024

```filament
self.evidence_024 = true
```

### m22_guard_025

```filament
self.evidence_025 = true
```

### m22_guard_026

```filament
self.evidence_026 = true
```

### m22_guard_027

```filament
self.evidence_027 = true
```

### m22_guard_028

```filament
self.evidence_028 = true
```

### m22_guard_029

```filament
self.evidence_029 = true
```

## Operations

### m22_step_001

Source `M22-T01`. Actor Relay store. Trigger E104 `message.dead_lettered`. The applied evidence is **none**. Source effects: Store entry, reason, attempt history, last custodian. The owning requirements specify the permitted effect and its proof obligations.

Pre: m22_guard_001

### m22_step_002

Source `M22-T03`. Actor Watcher. Trigger E374 `recovery.custody_checked`. The applied evidence is **G1, G2**. Source effects: none. The owning requirements specify the permitted effect and its proof obligations.

Pre: m22_guard_002

### m22_step_003

Source `M22-T04`. Actor Watcher. Trigger E374 `recovery.custody_checked`. The applied evidence is **not G1 or unknown**. Source effects: Start P11; the message stays where it is. The owning requirements specify the permitted effect and its proof obligations.

Pre: m22_guard_003

### m22_step_004

Source `M22-T05`. Actor Watcher. Trigger E374 `recovery.custody_checked`. The applied evidence is **G1, not G2, G3**. Source effects: Dead-letter with recipient_pruned or recipient_retired (M18-T36). The owning requirements specify the permitted effect and its proof obligations.

Pre: m22_guard_004

### m22_step_005

Source `M22-T07`. Actor Relay clock. Trigger E138 `route.deadline_elapsed`. The applied evidence is **none**. Source effects: Dead-letter with route_wait_exhausted or managed_authority_unresolved; evidence kept. The owning requirements specify the permitted effect and its proof obligations.

Pre: m22_guard_005

### m22_step_006

Source `M22-T08`. Actor Watcher. Trigger E107 `message.forwarded`. The applied evidence is **Verified forward preserves original M18 custody**. Source effects: M18-T35. The owning requirements specify the permitted effect and its proof obligations.

Pre: m22_guard_006

### m22_step_007

Source `M22-T10`. Actor Relay recovery. Trigger E366 `message.sender_notified`. The applied evidence is **G4**. Source effects: Send one notice to the original sender with message ID, recipient and reason (through M17). The owning requirements specify the permitted effect and its proof obligations.

Pre: m22_guard_007

### m22_step_008

Source `M22-T12`. Actor Relay clock. Trigger E375 `retention.expired`. The applied evidence is **G5**. Source effects: Remove the entry; keep a tombstone with ID, reason and times. The owning requirements specify the permitted effect and its proof obligations.

Pre: m22_guard_008

### m22_step_009

Source `M22-T13`. Actor Authorized operator, or the original sender for ordinary mail. Trigger E139 `message.replay_authorized`. The applied evidence is **G6**. Source effects: Reserve one replay. The owning requirements specify the permitted effect and its proof obligations.

Pre: m22_guard_009

### m22_step_010

Source `M22-T14`. Actor Relay store. Trigger E094 `message.queued`. The applied evidence is **none**. Source effects: New message ID with replay_of = original ID; original entry kept until P12. The owning requirements specify the permitted effect and its proof obligations.

Pre: m22_guard_010

### m22_step_011

Source `M22-T15`. Actor Relay. Trigger E095 `message.refused`. The applied evidence is **none**. Source effects: Replay grant spent; cause recorded. The owning requirements specify the permitted effect and its proof obligations.

Pre: m22_guard_011

### m22_step_012

Source `M22-T17`. Actor Authorized operator. Trigger E139 `message.replay_authorized`. The applied evidence is **none**. Source effects: Refused. The owning requirements specify the permitted effect and its proof obligations.

Pre: m22_guard_012

### m22_step_013

Source `M22-T17`. Actor Authorized operator. Trigger E139 `message.replay_authorized`. The applied evidence is **none**. Source effects: Refused. The owning requirements specify the permitted effect and its proof obligations.

Pre: m22_guard_013

### m22_step_014

Source `M22-T02`. Actor Watcher; Relay clock. Trigger E115 `registration.expired`. Verified guard: Exact stranded custody or expired route evidence; inspect original before recovery. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m22_guard_014

### m22_step_015

Source `M22-T02`. Actor Watcher; Relay clock. Trigger E116 `registration.replaced`. Verified guard: Exact stranded custody or expired route evidence; inspect original before recovery. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m22_guard_015

### m22_step_016

Source `M22-T02`. Actor Watcher; Relay clock. Trigger E119 `registration.retired`. Verified guard: Exact stranded custody or expired route evidence; inspect original before recovery. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m22_guard_016

### m22_step_017

Source `M22-T02`. Actor Watcher; Relay clock. Trigger E120 `registration.pruned`. Verified guard: Exact stranded custody or expired route evidence; inspect original before recovery. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m22_guard_017

### m22_step_018

Source `M22-T02`. Actor Watcher; Relay clock. Trigger E099 `message.delivery_uncertain`. Verified guard: Exact stranded custody or expired route evidence; inspect original before recovery. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m22_guard_018

### m22_step_019

Source `M22-T02`. Actor Watcher; Relay clock. Trigger E138 `route.deadline_elapsed`. Verified guard: Exact stranded custody or expired route evidence; inspect original before recovery. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m22_guard_019

### m22_step_020

Source `M22-T06`. Actor Watcher. Trigger E113 `registration.verified`. Verified guard: New verified registration or fence prompts original custody readback. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m22_guard_020

### m22_step_021

Source `M22-T06`. Actor Watcher. Trigger E116 `registration.replaced`. Verified guard: New verified registration or fence prompts original custody readback. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m22_guard_021

### m22_step_022

Source `M22-T06`. Actor Watcher. Trigger E117 `registration.relinked`. Verified guard: New verified registration or fence prompts original custody readback. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m22_guard_022

### m22_step_023

Source `M22-T06`. Actor Watcher. Trigger E149 `session.fenced`. Verified guard: New verified registration or fence prompts original custody readback. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m22_guard_023

### m22_step_024

Source `M22-T09`. Actor Watcher. Trigger E116 `registration.replaced`. Verified guard: Verified current successor no longer holds the exact binding. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m22_guard_024

### m22_step_025

Source `M22-T09`. Actor Watcher. Trigger E119 `registration.retired`. Verified guard: Verified current successor no longer holds the exact binding. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m22_guard_025

### m22_step_026

Source `M22-T16`. Actor Native adapter. Trigger E137 `route.proof_observed`. Verified guard: Attach exact historical late proof without replay or reassignment. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m22_guard_026

### m22_step_027

Source `M22-T16`. Actor Native adapter. Trigger E101 `message.consumed`. Verified guard: Attach exact historical late proof without replay or reassignment. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m22_guard_027

### m22_step_028

Source `M22-T16`. Actor Native adapter. Trigger E137 `route.proof_observed`. Verified guard: Attach exact historical late proof without replay or reassignment. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m22_guard_028

### m22_step_029

Source `M22-T16`. Actor Native adapter. Trigger E101 `message.consumed`. Verified guard: Attach exact historical late proof without replay or reassignment. This row binds the recorded transition evidence and does not itself permit an external effect.

Pre: m22_guard_029

## States

| State | Description |
|---|---|
| Detected | Declared draft projection state. |
| Forwarded | Declared terminal outcome. |
| Replayed | Declared terminal outcome. |
| Purged | Declared terminal outcome. |
| CheckingCustody | Declared draft projection state. |
| WaitingForIdentity | Declared draft projection state. |
| Forwardable | Declared draft projection state. |
| Retained | Declared draft projection state. |
| Reported | Declared draft projection state. |
| RetryAuthorized | Declared draft projection state. |

## Transitions

| From | To | Trigger | Guard | Emits |
|---|---|---|---|---|
| Detected | Retained | m22_step_001 | m22_guard_001 | |
| CheckingCustody | Forwardable | m22_step_002 | m22_guard_002 | |
| CheckingCustody | WaitingForIdentity | m22_step_003 | m22_guard_003 | |
| CheckingCustody | Retained | m22_step_004 | m22_guard_004 | |
| WaitingForIdentity | Retained | m22_step_005 | m22_guard_005 | |
| Forwardable | Forwarded | m22_step_006 | m22_guard_006 | |
| Retained | Reported | m22_step_007 | m22_guard_007 | |
| Reported | Purged | m22_step_008 | m22_guard_008 | |
| Reported | RetryAuthorized | m22_step_009 | m22_guard_009 | |
| RetryAuthorized | Replayed | m22_step_010 | m22_guard_010 | |
| RetryAuthorized | Reported | m22_step_011 | m22_guard_011 | |
| Replayed | Replayed | m22_step_012 | m22_guard_012 | |
| Purged | Purged | m22_step_013 | m22_guard_013 | |
| Detected | CheckingCustody | m22_step_014 | m22_guard_014 | |
| Detected | CheckingCustody | m22_step_015 | m22_guard_015 | |
| Detected | CheckingCustody | m22_step_016 | m22_guard_016 | |
| Detected | CheckingCustody | m22_step_017 | m22_guard_017 | |
| Detected | CheckingCustody | m22_step_018 | m22_guard_018 | |
| Detected | CheckingCustody | m22_step_019 | m22_guard_019 | |
| WaitingForIdentity | CheckingCustody | m22_step_020 | m22_guard_020 | |
| WaitingForIdentity | CheckingCustody | m22_step_021 | m22_guard_021 | |
| WaitingForIdentity | CheckingCustody | m22_step_022 | m22_guard_022 | |
| WaitingForIdentity | CheckingCustody | m22_step_023 | m22_guard_023 | |
| Forwardable | CheckingCustody | m22_step_024 | m22_guard_024 | |
| Forwardable | CheckingCustody | m22_step_025 | m22_guard_025 | |
| Reported | Reported | m22_step_026 | m22_guard_026 | |
| Reported | Reported | m22_step_027 | m22_guard_027 | |
| Retained | Retained | m22_step_028 | m22_guard_028 | |
| Retained | Retained | m22_step_029 | m22_guard_029 | |

## Unbound source rows

| Source row | Disposition |
|---|---|
| M22-T11 | No unambiguous primary catalogue trigger |
| M22-T18 | Source state set is conditional or outside the projected submachine |
