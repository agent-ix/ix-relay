---
id: m16_pane_evidence
title: "M16 qualified pane-location evidence"
type: value_object
object: value_object
---
# [m16_pane_evidence] M16 qualified pane-location evidence

The topology owner's qualified old/current location record for one M16 subject, expected revision and independently issued native generation. It grants no policy, native generation, process identity, heartbeat, replacement or custody permission.

## Properties

| Field | Type | Multiplicity | Constraints |
|---|---|---|---|
| reference | JsonObject | 1..1 | |
| native | JsonObject | 1..1 | |
| process | m15_m16_identity_ref | 1..1 | |
| thread | m15_m16_identity_ref | 1..1 | |
| previous | m16_pane_locator | 0..1 | |
| current | m16_pane_locator | 1..1 | |

## Qualification

`reference` is the existing EvidenceRef codec issued by the configured topology owner, binding the exact M16 subject/revision and full native generation. Native/process/thread equal independently qualified M26 evidence and the unique relevant complete topology holder. `previous` equals committed State.pane, including explicit absence for a first qualified binding; no old locator is reconstructed from a name, metadata or time. `current` is qualified from actual topology, is machine-scoped, and is checked against the exact metadata projection the same M16 CAS will persist. Different labels are unnecessary when qualified locator ids differ. Missing evidence remains unknown for a same-address move; a fully qualified unchanged locator is a known non-move.

The selected T03/T05 initial binding, T08/T10/T16 reverification or T12 move effect is still required before State.pane changes. T11 only holds attempts and retains its original locator/deadline. Current-read failure, stale prior locator, foreign subject/revision/generation/process/thread, partial or ambiguous topology, and a metadata/proof mismatch authorize no location write.
