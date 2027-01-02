---
id: m16_effect_finish_replacement_cancellation
title: "M16 finish_replacement_cancellation effect permission"
type: value_object
object: value_object
---
# [m16_effect_finish_replacement_cancellation] M16 finish_replacement_cancellation effect permission

This is the existing `finish_replacement_cancellation` member of M16's closed effect vocabulary. [FR-1576](FR-1576.md) and [m16-operating.json](m16-operating.json) own its permission and exact payload. Declaring this type neither executes the effect nor approves a missing actor, provider, clock or policy. Only a selected row's exact committed effect and original outbox authorize its owning adapter.

## Properties

| Field | Type | Multiplicity | Constraints |
|---|---|---|---|
| identity | JsonObject | 1..1 |  |
| kind | String | 1..1 | pattern: /^finish_replacement_cancellation$/ |
| binding | JsonObject | 1..1 |  |
| original_request | JsonObject | 0..1 |  |
| deadline | JsonObject | 0..1 |  |
| fence | JsonObject | 0..1 |  |
| successor | JsonObject | 0..1 |  |
| evidence | JsonObject | 0..* |  |
| replacement | JsonObject | 0..1 |  |

## Payload binding

The fields are the existing M16 Effect record: stable intent reference, exact next binding, original request/clock/fence, qualified successor, source evidence and conditional replacement-intent mutation. The nested identity is a retained intent reference, not a new value-object identity. Custody requests preserve originals and do not settle M22 custody. Optional source records remain absent or unknown as defined by the owning row; this declaration creates none.

