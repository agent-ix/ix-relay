---
id: m16_policy_resolved
title: "M16 policy_resolved normalization input"
type: value_object
object: value_object
---
# [m16_policy_resolved] M16 policy_resolved normalization input

Existing separately authorized resolution of the original unresolved admission; not a fresh registration request or a way to discard its recorded refusal.

This is the existing closed `registration::Event` value narrowed to `policy_resolved`, the admitted normalization input class named by `MachineTransitionBinding.event`. It is not a catalogue Event or a new inter-machine protocol and is not placed on an Event-only `consumes`/`raises` edge. [FR-1576](FR-1576.md) and [m16-operating.json](m16-operating.json) retain the existing source-state, actor, guard, effect and catalogue-emission rules.

## Properties

| Field | Type | Multiplicity | Constraints |
|---|---|---|---|
| identity | m15_m16_identity_ref | 1..1 |  |
| subject | m15_m16_identity_ref | 1..1 |  |
| expected_revision | Integer | 1..1 | min: 0 |
| model_revision | String | 1..1 | minLength: 1 |
| kind | String | 1..1 | pattern: /^policy_resolved$/ |
| actor | String | 1..1 |  |
| actor_identity | m15_m16_identity_ref | 1..1 |  |
| native | JsonObject | 1..1 |  |
| request | JsonObject | 1..1 |  |
| deadline | m15_m16_identity_ref | 0..1 |  |
| resolution | m15_m16_identity_ref | 1..1 |  |
| replacement | JsonObject | 0..1 |  |

## Source and receipt binding

FR-1576 T01 requires the original immutable business request and separately recorded policy/evidence-resolution reference, current revision and actual approved P17/clock binding. Only successful actual Pending admission starts its original verification deadline. Resolution alone creates no timerless Pending or index claimant.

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
    "request",
    "resolution"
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
      "const": "policy_resolved"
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
      "$ref": "#/$defs/BusinessRequest"
    },
    "deadline": {
      "type": "null"
    },
    "resolution": {
      "$ref": "#/$defs/IdentityRef"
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
    },
    "BusinessRequest": {
      "type": "object",
      "required": [
        "original",
        "scope",
        "address",
        "native",
        "declared_home",
        "correlation",
        "topology"
      ],
      "properties": {
        "original": {
          "$ref": "#/$defs/IdentityRef"
        },
        "scope": {
          "$ref": "#/$defs/IdentityRef"
        },
        "address": {
          "type": "string"
        },
        "native": {
          "$ref": "#/$defs/GenerationRef"
        },
        "declared_home": {
          "type": "string"
        },
        "correlation": {
          "$ref": "#/$defs/IdentityRef"
        },
        "topology": {
          "$ref": "#/$defs/IdentityRef"
        }
      },
      "additionalProperties": false
    }
  }
}
```
