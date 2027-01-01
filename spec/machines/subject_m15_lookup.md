---
id: subject_m15_lookup
title: "M15 individual lookup"
type: entity
object: entity
---
# [subject_m15_lookup] M15 individual lookup

The owning M15/M16 specification binds these fields to exact issuing authorities. A display label, missing generation or unsupported source remains unknown. One shared writer/reader type owns this format.

## Properties

| Field | Type | Multiplicity | Constraints | Description |
|---|---|---|---|---|
| lookup | JsonObject | 1..1 |  | Issuer-qualified original lookup identity |
| address | String | 1..1 |  | Exact canonical three-part address |
| host | JsonObject | 1..1 |  | Requested host |
| revision | Integer | 1..1 |  | Current lookup revision |
| selected_publication | JsonObject | 1..1 |  | Exact selected host publication |
| deadline | JsonObject | 1..1 |  | Original approved caller deadline |
