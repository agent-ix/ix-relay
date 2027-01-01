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
| lookup | m15_m16_identity_ref | 1..1 | identity |
| address | String | 1..1 | |
| host | JsonObject | 1..1 | |
| revision | Integer | 1..1 | |
| selected_publication | JsonObject | 1..1 | |
| deadline | JsonObject | 1..1 | |

## Property meanings

| Field | Meaning |
|---|---|
| lookup | Issuer-qualified original lookup identity |
| address | Exact canonical three-part address |
| host | Requested host |
| revision | Current lookup revision |
| selected_publication | Exact selected host publication |
| deadline | Original approved caller deadline |
