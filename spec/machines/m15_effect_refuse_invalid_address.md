---
id: m15_effect_refuse_invalid_address
title: "M15 refuse_invalid_address effect permission"
type: value_object
object: value_object
---
# [m15_effect_refuse_invalid_address] M15 refuse_invalid_address effect permission

This is the existing `refuse_invalid_address` member of M15's closed effect vocabulary. [FR-1575](FR-1575.md) and [m15-operating.json](m15-operating.json) own its permission and exact payload. Declaring this type neither executes the effect nor approves a missing actor, provider, clock or policy. Only a selected row's exact committed effect and original outbox authorize its owning adapter.

## Properties

| Field | Type | Multiplicity | Constraints |
|---|---|---|---|
| kind | String | 1..1 | pattern: /^refuse_invalid_address$/ |
| input | JsonObject | 1..1 |  |
| resolved | JsonObject | 0..1 |  |
| refresh | JsonObject | 0..1 |  |
| publication_update | JsonObject | 0..1 |  |

## Payload binding

The fields are the existing M15 AuthorizedEffect record: original typed input, conditional exact E134 result, original shared refresh and conditional pure-computed publication update. No queue delivery is implied. Optional source records remain absent or unknown as defined by the owning row; this declaration creates none.

