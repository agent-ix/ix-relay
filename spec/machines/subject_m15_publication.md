---
id: subject_m15_publication
title: "M15 host publication"
type: entity
object: entity
---
# [subject_m15_publication] M15 host publication

The owning M15/M16 specification binds these fields to exact issuing authorities. A display label, missing generation or unsupported source remains unknown. One shared writer/reader type owns this format.

## Properties

| Field | Type | Multiplicity | Constraints | Description |
|---|---|---|---|---|
| host | JsonObject | 1..1 |  | Authenticated owning host and watcher |
| publication_generation | Integer | 1..1 |  | Monotonic observation generation |
| revision | Integer | 1..1 |  | Current committed state revision |
| topology | JsonObject | 1..1 |  | Complete local observation reference |
| deadline | JsonObject | 1..1 |  | Original P13 clock instance |
