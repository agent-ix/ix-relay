---
id: subject_m16
title: "M16 registration binding"
type: entity
object: entity
---
# [subject_m16] M16 registration binding

The owning M15/M16 specification binds these fields to exact issuing authorities. A display label, missing generation or unsupported source remains unknown. One shared writer/reader type owns this format.

## Properties

| Field | Type | Multiplicity | Constraints | Description |
|---|---|---|---|---|
| native_session | JsonObject | 1..1 |  | Issuer-qualified native session |
| session_generation | JsonObject | 1..1 |  | M26-issued generation; not a location epoch |
| address | String | 1..1 |  | Exact canonical lane |
| home | JsonObject | 1..1 |  | Canonical declaration and native proof |
| original_request | JsonObject | 1..1 |  | Stable original business request and immutable payload |
| revision | Integer | 1..1 |  | Current committed registration revision |
| deadlines | JsonObject | 1..1 |  | Purpose-scoped original deadlines and cancellation/consumption |
