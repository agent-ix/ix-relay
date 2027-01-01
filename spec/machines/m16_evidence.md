---
id: m16_evidence
title: "M16 evidence records"
type: value_object
object: value_object
---
# [m16_evidence] M16 evidence records

This factors the existing M16 Evidence input to [FR-1576](FR-1576.md). It is a record of attributable source values, not a caller Boolean map. References must bind the actual issuer, subject, scope, revision and generation required by the selected guard. Missing or conflicting authority remains named unknown. Decoding this value grants no permission.

## Properties

| Field | Type | Multiplicity | Constraints |
|---|---|---|---|
| authority | JsonObject | 0..1 |  |
| start | JsonObject | 0..1 |  |
| native | JsonObject | 0..1 |  |
| topology | JsonObject | 0..1 |  |
| home | JsonObject | 0..1 |  |
| heartbeat | JsonObject | 0..1 |  |
| topology_loss | JsonObject | 0..1 |  |
| claim | JsonObject | 0..1 |  |
| successor | JsonObject | 0..1 |  |
| fence | JsonObject | 0..1 |  |
| retirement | JsonObject | 0..1 |  |
| custody | JsonObject | 0..1 |  |
| successor_absence | JsonObject | 0..1 |  |
| resolution | JsonObject | 0..1 |  |
| address_index | JsonObject | 0..1 |  |
| displaced_wait | JsonObject | 0..1 |  |
| clock | JsonObject | 0..1 |  |
| replacement | JsonObject | 0..1 |  |
| replacement_observation | JsonObject | 0..1 |  |
| replacement_cancellation | JsonObject | 0..1 |  |

## Source binding

Each optional field is the existing named source record: authenticated role, original start/native process and thread, complete topology/home, heartbeat/loss, operator claim, successor/fence, retirement/custody, original policy resolution, current address index, displaced original deadline or replacement intent/observation/cancellation. The guard contracts in FR-1576 select and qualify these records; an omitted record never means false or empty. An independently persisted displaced-wait record is bound to its exact native-end observation and current binding, not manufactured from State.

