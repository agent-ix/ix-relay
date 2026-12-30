---
id: SR-158711
title: "Relay M15–M24 machines integrity assessment"
type: SpecReview
analysis: integrity
scope: "M15–M20 and M22–M24 Relay files"
review_set: subset
---

# Relay M15–M24 machines integrity assessment

## Summary

The typed candidates preserve exact event kinds and original causes. M19 verifies one exact completion policy. M24 uses separate P1 and P19 clock arms and one verified custody class per decision. Lost remains a recoverable state until authenticated Runtime closure. Unknown guard evidence holds the transition. Runtime alone publishes E124, which Relay consumes once, including the early build result. Any later claim consumes a distinct Runtime T34 authorization. T16 preserves accepted custody and T19 projects original E377 with the existing claim, key, receipt and deadline.

### Review selection

- Scope: large, covering nine cross-repository requirements, 202 common rows and 91 M19 route rows, with 10 typed submachines.
- Methods: base, integrity, dependency, failure-domain and scope-boundary, with direct object and criterion-strength checks.
- Reason: the draft defines a shared interface and its cross-repository evidence and custody responsibilities.
- Skipped: other lenses are outside the selected boundaries. The module catalog contains a skeleton and no applicable active AssuranceProfile was found.

## Findings

| ID | Severity | Summary | Refs |
|---|---|---|---|
| FND-002 | high | Resolve policy clock sources and guard satisfiability before provider effect approval. P18 is Runtime-owned. P1/P19 values in the draft remain proposals. | FR-1587-AC-2, SWM-1588 |
