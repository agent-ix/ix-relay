---
id: m15_policy
title: "M15 policy records"
type: value_object
object: value_object
---
# [m15_policy] M15 policy records

This factors the existing M15 Policy input to [FR-1575](FR-1575.md). It is a record of attributable source values, not a caller Boolean map. References must bind the actual issuer, subject, scope, revision and generation required by the selected guard. Missing or conflicting authority remains named unknown. Decoding this value grants no permission.

## Properties

| Field | Type | Multiplicity | Constraints |
|---|---|---|---|
| model_revision | String | 0..1 |  |
| watcher | JsonObject | 0..1 |  |
| resolver | JsonObject | 0..1 |  |
| clock | JsonObject | 0..1 |  |
| clock_domain | String | 0..1 |  |
| registration_authority | JsonObject | 0..1 |  |
| topology_owner | JsonObject | 0..1 |  |
| policy_owner | JsonObject | 0..1 |  |
| publication_lease | JsonObject | 0..1 |  |
| refresh | JsonObject | 0..1 |  |

## Source binding

The fields retain the existing configured owner identities and exact approved DurationPolicy records. A missing policy or owner does not acquire a default. Model revision, approval issuer, clock domain, duration and original purpose are checked by the owning guard. This type declares no deployment approval or policy value.

