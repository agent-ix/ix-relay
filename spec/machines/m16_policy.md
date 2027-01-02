---
id: m16_policy
title: "M16 policy records"
type: value_object
object: value_object
---
# [m16_policy] M16 policy records

This factors the existing M16 Policy input to [FR-1576](FR-1576.md). It is a record of attributable source values, not a caller Boolean map. References must bind the actual issuer, subject, scope, revision and generation required by the selected guard. Missing or conflicting authority remains named unknown. Decoding this value grants no permission.

## Properties

| Field | Type | Multiplicity | Constraints |
|---|---|---|---|
| model_revision | String | 1..1 |  |
| scope | JsonObject | 1..1 |  |
| roles | JsonObject | 0..* |  |
| native_owner | JsonObject | 0..1 |  |
| start_owner | JsonObject | 0..1 |  |
| launcher_owner | JsonObject | 0..1 |  |
| topology_owner | JsonObject | 0..1 |  |
| home_owner | JsonObject | 0..1 |  |
| home_qualifications | JsonObject | 0..* |  |
| registration_owner | JsonObject | 0..1 |  |
| operator_owner | JsonObject | 0..1 |  |
| custody_owner | JsonObject | 0..1 |  |
| lane_owner | JsonObject | 0..1 |  |
| clock_authority | JsonObject | 0..1 |  |
| clock_domain | String | 0..1 |  |
| policy_owner | JsonObject | 0..1 |  |
| verification | JsonObject | 0..1 |  |
| relink | JsonObject | 0..1 |  |
| heartbeat | JsonObject | 0..1 |  |
| stale | JsonObject | 0..1 |  |
| displaced | JsonObject | 0..1 |  |

## Source binding

The fields retain the existing configured owner identities and exact approved DurationPolicy records. A missing policy or owner does not acquire a default. Model revision, approval issuer, clock domain, duration and original purpose are checked by the owning guard. This type declares no deployment approval or policy value.

