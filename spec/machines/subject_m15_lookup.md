---
id: subject_m15_lookup
title: "M15 individual lookup"
type: entity
object: entity
---
# [subject_m15_lookup] M15 individual lookup

The owning M15/M16 specification binds these fields to exact issuing authorities. A display label, missing generation or unsupported source remains unknown. One shared writer/reader type owns this format.

## Properties

| Field | Type | Multiplicity | Constraints |
|---|---|---|---|
| state | String | 1..1 | `lookup_started`, `awaiting_refresh`, `unique`, `lookup_absent`, `ambiguous`, `unavailable` |
| lookup | m15_m16_identity_ref | 1..1 | identity |
| address | String | 1..1 | |
| host | JsonObject | 1..1 | |
| revision | Integer | 1..1 | |
| selected_publication | JsonObject | 0..1 | Required for `unique`, `lookup_absent`, and `ambiguous`; optional while starting or awaiting refresh and when unavailable evidence has no publication. |
| deadline | JsonObject | 0..1 | Present only for an admitted caller wait; required in `awaiting_refresh`. |

## Property meanings

| Field | Meaning |
|---|---|
| state | Current M15 lookup state |
| lookup | Issuer-qualified original lookup identity |
| address | Exact canonical three-part address |
| host | Requested host |
| revision | Current lookup revision |
| selected_publication | Exact selected host publication |
| deadline | Original approved caller deadline |
