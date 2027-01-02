---
id: m16_displaced_deadline_elapsed
title: "M16 displaced_deadline_elapsed normalization input"
type: value_object
object: value_object
---
# [m16_displaced_deadline_elapsed] M16 displaced_deadline_elapsed normalization input

Existing exact separately persisted displaced-wait input consumed by T17.

This is the existing closed `registration::Event` value narrowed to `displaced_deadline_elapsed`, the admitted normalization input class named by `MachineTransitionBinding.event`. It is not a catalogue Event or a new inter-machine protocol and is not placed on an Event-only `consumes`/`raises` edge. [FR-1576](FR-1576.md) and [m16-operating.json](m16-operating.json) retain the existing source-state, actor, guard, effect and catalogue-emission rules.

## Properties

| Field | Type | Multiplicity | Constraints |
|---|---|---|---|
| identity | m15_m16_identity_ref | 1..1 |  |
| subject | m15_m16_identity_ref | 1..1 |  |
| expected_revision | Integer | 1..1 | min: 0 |
| model_revision | String | 1..1 | minLength: 1 |
| kind | String | 1..1 | pattern: /^displaced_deadline_elapsed$/ |
| actor | String | 1..1 |  |
| actor_identity | m15_m16_identity_ref | 1..1 |  |
| native | JsonObject | 1..1 |  |
| request | JsonObject | 0..1 |  |
| deadline | m15_m16_identity_ref | 1..1 |  |
| resolution | m15_m16_identity_ref | 0..1 |  |
| replacement | JsonObject | 0..1 |  |

## Source and receipt binding

The original wait must be produced from the attributable native-end observation while Displaced, current binding/native generation, separate approved displaced policy and Relay clock. T17 also requires native-end and qualified no-successor proof. E066 alone, stale-retention P16, State-derived fresh proof or receipt time cannot supply this wait or cancellation authority.

Identity, actor identity and native generation are the exact issuer-qualified source references, not values derived from a location, name, PID or timestamp. The claimed actor still requires authenticated role/scope evidence. Nonapplicable optional payload fields carry no value; the closed schema permits their existing null encoding but refuses foreign payload objects.

The original shared receipt context is stored outside this payload: codec version 2, explicit named Unknown producer occurrence and actual first Redis-observed UTC Timestamp. The causal outbox retains that context; exact replay reads it unchanged. This input adds no occurrence/observation field, complete factory envelope, duration approval or row-clock authority.

## Schema

This is the existing input codec for this kind. The owning typed codecs and FR-1576 qualify nested business/replacement records; a JSON object or reference alone proves no authority.

```json
{
  "type": "object",
  "required": [
    "identity",
    "subject",
    "expected_revision",
    "model_revision",
    "kind",
    "actor",
    "actor_identity",
    "native",
    "deadline"
  ],
  "properties": {
    "identity": {
      "$ref": "#/$defs/IdentityRef"
    },
    "subject": {
      "$ref": "#/$defs/IdentityRef"
    },
    "expected_revision": {
      "type": "integer",
      "minimum": 0
    },
    "model_revision": {
      "type": "string",
      "minLength": 1
    },
    "kind": {
      "const": "displaced_deadline_elapsed"
    },
    "actor": {
      "enum": [
        "watcher",
        "resolver",
        "clock",
        "native_hook",
        "launcher",
        "operator",
        "retention",
        "native_owner"
      ]
    },
    "actor_identity": {
      "$ref": "#/$defs/IdentityRef"
    },
    "native": {
      "$ref": "#/$defs/GenerationRef"
    },
    "request": {
      "type": "null"
    },
    "deadline": {
      "$ref": "#/$defs/IdentityRef"
    },
    "resolution": {
      "type": "null"
    },
    "replacement": {
      "type": "null"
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
