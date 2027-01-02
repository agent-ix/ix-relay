---
id: subject_m16
title: "M16 registration binding"
type: entity
object: entity
---
# [subject_m16] M16 registration binding

The owning M15/M16 specification binds these fields to exact issuing authorities. A display label, missing generation or unsupported source remains unknown. One shared writer/reader type owns this format.

## Properties

| Field | Type | Multiplicity | Constraints |
|---|---|---|---|
| identity | m15_m16_identity_ref | 1..1 | identity |
| native_session | JsonObject | 1..1 | |
| session_generation | JsonObject | 1..1 | |
| address | String | 1..1 | |
| home | JsonObject | 1..1 | |
| original_request | JsonObject | 1..1 | |
| revision | Integer | 1..1 | |
| deadlines | JsonObject | 1..1 | |
| pane | m16_pane_locator | 0..1 | |

## Property meanings

| Field | Meaning |
|---|---|
| identity | Existing immutable RegistrationBindingRef.identity issued by the registration owner; never derived from session, address or time |
| native_session | Issuer-qualified native session |
| session_generation | M26-issued generation; not a location epoch |
| address | Exact canonical lane |
| home | Canonical declaration and native proof |
| admission | Exact AdmissionRef to the existing canonical original business record and accepted Pending producer |
| revision | Current committed registration revision |
| clocks | Three optional current verification/relink/stale slots; binding.lease is the sole current registration deadline; creation/closure history stays in canonical receipts |
| pane | Optional M16-committed qualified machine/workspace/tab/pane coordinate; never inferred from display labels or diagnostic timestamps |
