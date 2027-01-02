---
id: subject_m15_publication
title: "M15 host publication"
type: entity
object: entity
---
# [subject_m15_publication] M15 host publication

The owning M15/M16 specification binds these fields to exact issuing authorities. A display label, missing generation or unsupported source remains unknown. One shared writer/reader type owns this format.

## Properties

| Field | Type | Multiplicity | Constraints |
|---|---|---|---|
| subject | m15_m16_identity_ref | 1..1 | identity |
| host | JsonObject | 1..1 | |
| publication_generation | Integer | 1..1 | |
| revision | Integer | 1..1 | |
| topology | JsonObject | 1..1 | |
| deadline | JsonObject | 1..1 | |

## Property meanings

| Field | Meaning |
|---|---|
| subject | Existing issuer-qualified M15 publication Record.subject identity; not a new host or generation |
| host | Authenticated owning host and watcher |
| publication_generation | Monotonic observation generation |
| revision | Current committed state revision |
| topology | Complete local observation reference |
| deadline | Original P13 clock instance |
