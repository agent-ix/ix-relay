---
id: m16_pane_locator
title: "M16 committed pane locator"
type: value_object
object: value_object
---
# [m16_pane_locator] M16 committed pane locator

The one pane-locator value owned by M16. Each identifier is supplied by its actual topology issuer. Machine scope is explicit because source-issued pane/workspace/tab ids may repeat on different machines. Labels and diagnostic timestamps do not participate in equality. This value does not identify or issue a native execution generation.

## Properties

| Field | Type | Multiplicity | Constraints |
|---|---|---|---|
| machine | String | 1..1 | |
| workspace | String | 1..1 | |
| tab | String | 1..1 | |
| pane | String | 1..1 | |

## Source binding

Runtime fields are existing MachineName, WorkspaceId, TabId and PaneId encodings. The current value comes from qualified complete topology for the exact independently issued native generation/process/thread. The prior value is read from committed M16 State; Registration metadata is a checked projection, not another location authority. The backend requires machine and pane to match metadata.machine/herdr_pane, workspace/tab/pane to match its exact qualified Herdr ids, and metadata's session id to match that proof's actual native association. `verified_at_ms`, mutable labels and `last_seen_ms` are excluded from the locator.
