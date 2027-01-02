---
id: m15_lookup_requested
title: "M15 lookup_requested normalization input"
type: value_object
object: value_object
---
# [m15_lookup_requested] M15 lookup_requested normalization input

The existing `directory::Input::LookupRequested(Lookup)` value initiates an exact-address lookup. Invalid address text remains representable as input so the existing T18 refusal can reject it before creating a lookup, refresh, E134 or queue effect.

This closed value is the admitted input class named by `MachineTransitionBinding.event`, whose retained contract uses a SemanticId. It is not a catalogue Event, is not placed on an Event-only `consumes`/`raises` edge, and grants no authority by being decoded. [FR-1575](FR-1575.md) and [m15-operating.json](m15-operating.json) retain the existing row, actor, guard, effect and emission rules.

## Properties

| Field | Type | Multiplicity | Constraints |
|---|---|---|---|
| kind | String | 1..1 | pattern: /^lookup_requested$/ |
| value | JsonObject | 1..1 |  |

## Source and receipt binding

`value.identity` is the issuer-qualified original lookup ID; `value.address` is the original requested text; `value.host` is the requested host. The optional original caller deadline and shared refresh reference are not reset by joining or retrying. FR-1575 validates address syntax and current authority before any protected effect.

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
      "const": "lookup_requested"
    },
    "value": {
      "type": "object",
      "required": [
        "identity",
        "address",
        "host"
      ],
      "properties": {
        "identity": {
          "$ref": "#/$defs/IdentityRef"
        },
        "address": {
          "type": "string"
        },
        "host": {
          "type": "string"
        },
        "deadline": {
          "anyOf": [
            {
              "type": "object"
            },
            {
              "type": "null"
            }
          ]
        },
        "refresh": {
          "anyOf": [
            {
              "$ref": "#/$defs/IdentityRef"
            },
            {
              "type": "null"
            }
          ]
        }
      },
      "additionalProperties": false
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
