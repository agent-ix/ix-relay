---
id: m15_lookup_deadline_elapsed
title: "M15 lookup_deadline_elapsed normalization input"
type: value_object
object: value_object
---
# [m15_lookup_deadline_elapsed] M15 lookup_deadline_elapsed normalization input

The existing `directory::Input::LookupDeadlineElapsed(IdentityRef)` value names the exact individual caller deadline. It is a local normalization input, not E133 or a newly published expiry event.

This closed value is the admitted input class named by `MachineTransitionBinding.event`, whose retained contract uses a SemanticId. It is not a catalogue Event, is not placed on an Event-only `consumes`/`raises` edge, and grants no authority by being decoded. [FR-1575](FR-1575.md) and [m15-operating.json](m15-operating.json) retain the existing row, actor, guard, effect and emission rules.

## Properties

| Field | Type | Multiplicity | Constraints |
|---|---|---|---|
| kind | String | 1..1 | pattern: /^lookup_deadline_elapsed$/ |
| value | m15_m16_identity_ref | 1..1 |  |

## Source and receipt binding

`value` is only the retained original deadline identity. FR-1575 T17 additionally requires the exact awaiting lookup, issuer/scope, current original deadline and qualified Relay time. An unrelated caller deadline, receipt time, late input or cancelled/superseded deadline cannot close this lookup.

The original shared receipt context is stored outside this payload: codec version 2, explicit named Unknown producer occurrence and actual first Redis-observed UTC Timestamp. The causal outbox retains that context; exact replay reads it unchanged. This input adds no occurrence/observation field, complete factory envelope, duration approval or row-clock authority.

## Schema

This is the existing closed typed input value. Nested references retain their owning codecs and qualification rules; this schema does not authenticate them.

```json
{
  "type": "object",
  "required": [
    "kind",
    "value"
  ],
  "properties": {
    "kind": {
      "const": "lookup_deadline_elapsed"
    },
    "value": {
      "$ref": "#/$defs/IdentityRef"
    }
  },
  "additionalProperties": false,
  "$defs": {
    "IdentityRef": {
      "type": "object",
      "required": [
        "kind",
        "issuer",
        "id"
      ],
      "properties": {
        "kind": {
          "type": "string",
          "minLength": 1
        },
        "issuer": {
          "type": "string",
          "minLength": 1
        },
        "id": {
          "type": "string",
          "minLength": 1
        }
      },
      "additionalProperties": false
    },
    "GenerationRef": {
      "type": "object",
      "required": [
        "subject",
        "generation"
      ],
      "properties": {
        "subject": {
          "$ref": "#/$defs/IdentityRef"
        },
        "generation": {
          "$ref": "#/$defs/IdentityRef"
        }
      },
      "additionalProperties": false
    }
  }
}
```
