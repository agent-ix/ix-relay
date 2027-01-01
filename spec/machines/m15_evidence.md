---
id: m15_evidence
title: "M15 evidence records"
type: value_object
object: value_object
---
# [m15_evidence] M15 evidence records

This factors the existing M15 Evidence input to [FR-1575](FR-1575.md). It is a record of attributable source values, not a caller Boolean map. References must bind the actual issuer, subject, scope, revision and generation required by the selected guard. Missing or conflicting authority remains named unknown. Decoding this value grants no permission.

## Properties

| Field | Type | Multiplicity | Constraints |
|---|---|---|---|
| refresh_failure | JsonObject | 0..1 |  |
| publication_owner | JsonObject | 0..1 |  |
| actor | JsonObject | 0..1 |  |
| clock | JsonObject | 0..1 |  |
| observation_fence | Integer | 0..1 | min: 0 |
| registrations | JsonObject | 1..1 |  |
| references | JsonObject | 0..* |  |

## Source binding

The actor is an authenticated shared AuthorityEvidence record. Clock is the actual Relay clock. Observation fence, publication owner and committed refresh failure come from the owning store read; registrations is the closed Complete/Unavailable M16 readback, not a nullable count. References retain the original immutable observations.

