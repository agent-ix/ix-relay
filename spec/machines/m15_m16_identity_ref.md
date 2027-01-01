---
id: m15_m16_identity_ref
title: "M15/M16 issuer-qualified identity reference"
type: value_object
object: value_object
---
# [m15_m16_identity_ref] M15/M16 issuer-qualified identity reference

This is the existing shared `machine::IdentityRef` value. Equality compares all three components exactly. The owning issuer supplies its opaque ID; this value does not derive a registration or native generation from a name, address, timestamp or process ID. Decoding the reference does not authenticate that issuer.

## Properties

| Field | Type | Multiplicity | Constraints |
|---|---|---|---|
| kind | String | 1..1 | minLength: 1 |
| issuer | String | 1..1 | minLength: 1 |
| id | String | 1..1 | minLength: 1 |

## Admission binding

The existing shared admission validator rejects empty, oversized or control-bearing components. FR-1575 and FR-1576 require the actual trusted owner, subject, scope, generation and current revision for each use. The reference itself supplies neither policy approval nor a new authority.
