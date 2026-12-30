---
id: SR-158714
title: "Relay M15–M24 machines scope and authority assessment"
type: SpecReview
analysis: scope-boundary
scope: "M15–M20 and M22–M24 Relay files"
review_set: subset
---

# Relay M15–M24 machines scope and authority assessment

## Summary

Relay owns route selection, transport custody and original receipts. Runtime owns registration, authorization and native consumption or resume evidence. Board owns assignment and case transitions. T16 timeout alone cannot release a delivered claim, and T19 transfers the reconcile binding with the original custody intact.

### Review selection

- Scope: large, covering nine cross-repository requirements, 202 common rows and 91 M19 route rows, with 10 typed submachines.
- Methods: base, integrity, dependency, failure-domain and scope-boundary, with direct object and criterion-strength checks.
- Reason: the draft defines a shared interface and its cross-repository evidence and custody responsibilities.
- Skipped: other lenses are outside the selected boundaries. The module catalog contains a skeleton and no applicable active AssuranceProfile was found.

## Findings

| ID | Severity | Summary | Refs |
|---|---|---|---|
| FND-005 | medium | R04 remains disabled pending the actual authenticated Runtime route. No qualification run follows from this design publication. | SWM-1582, SWM-1714 |
