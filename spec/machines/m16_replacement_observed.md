---
id: m16_replacement_observed
title: "M16 replacement_observed normalization input"
type: value_object
object: value_object
---
# [m16_replacement_observed] M16 replacement_observed normalization input

Existing local independently qualified replacement observation for T18's fence/admission-hold phase, distinct from committed E116.

This is the existing closed `registration::Event` value narrowed to `replacement_observed`, the admitted normalization input class named by `MachineTransitionBinding.event`. It is not a catalogue Event or a new inter-machine protocol and is not placed on an Event-only `consumes`/`raises` edge. [FR-1576](FR-1576.md) and [m16-operating.json](m16-operating.json) retain the existing source-state, actor, guard, effect and catalogue-emission rules.

## Properties

| Field | Type | Multiplicity | Constraints |
|---|---|---|---|
| identity | m15_m16_identity_ref | 1..1 |  |
| subject | m15_m16_identity_ref | 1..1 |  |
| expected_revision | Integer | 1..1 | min: 0 |
| model_revision | String | 1..1 | minLength: 1 |
| kind | String | 1..1 | pattern: /^replacement_observed$/ |
| actor | String | 1..1 |  |
| actor_identity | m15_m16_identity_ref | 1..1 |  |
| native | JsonObject | 1..1 |  |
| request | JsonObject | 0..1 |  |
| deadline | m15_m16_identity_ref | 0..1 |  |
| resolution | m15_m16_identity_ref | 0..1 |  |
| replacement | JsonObject | 1..1 |  |

## Source and receipt binding

The replacement payload retains its immutable intent identity/cause, exact old binding/source revision and exact intended successor binding/native generation/address. Current complete unique ownership and actual native/topology authorization are separate evidence. Only the selected T18 phase fences/holds the old holder; it emits no E116 and preserves all original custody.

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
    "replacement"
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
      "const": "replacement_observed"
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
      "type": "null"
    },
    "resolution": {
      "type": "null"
    },
    "replacement": {
      "$ref": "#/$defs/ReplacementRequest"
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
    },
    "RegistrationBindingRef": {
      "type": "object",
      "required": [
        "identity",
        "revision",
        "address",
        "native",
        "queue",
        "status"
      ],
      "properties": {
        "identity": {
          "$ref": "#/$defs/IdentityRef"
        },
        "revision": {
          "type": "integer",
          "minimum": 0
        },
        "address": {
          "type": "string"
        },
        "native": {
          "$ref": "#/$defs/GenerationRef"
        },
        "queue": {
          "type": "string"
        },
        "status": {
          "enum": [
            "absent",
            "pending",
            "verified",
            "live",
            "unverified",
            "stale",
            "relinking",
            "displaced",
            "replaced",
            "retired",
            "pruned"
          ]
        },
        "lease": {
          "anyOf": [
            {
              "type": "object"
            },
            {
              "type": "null"
            }
          ]
        }
      },
      "additionalProperties": false
    },
    "ReplacementRequest": {
      "type": "object",
      "required": [
        "identity",
        "cause",
        "old",
        "successor"
      ],
      "properties": {
        "identity": {
          "$ref": "#/$defs/IdentityRef"
        },
        "cause": {
          "$ref": "#/$defs/IdentityRef"
        },
        "old": {
          "$ref": "#/$defs/RegistrationBindingRef"
        },
        "successor": {
          "$ref": "#/$defs/RegistrationBindingRef"
        }
      },
      "additionalProperties": false
    }
  }
}
```
