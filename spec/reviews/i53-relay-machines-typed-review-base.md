---
id: SR-158710
title: "Relay M15–M24 machines acceptance and evidence assessment"
type: SpecReview
analysis: base
scope: "M15–M20 and M22–M24 Relay files"
review_set: subset
---

# Relay M15–M24 machines acceptance and evidence assessment

## Summary

Quire semantic extraction against the scoped public candidates found zero diagnostics for the ten Relay submachines. Their 397 binding variants cover 180 of 202 common rows, with 22 remaining common source rows located in their FRs. The M19 FR retains 91 provider alternatives.

### Review selection

- Scope: large, covering nine cross-repository requirements, 202 common rows and 91 M19 route rows, with 10 typed submachines.
- Methods: base, integrity, dependency, failure-domain and scope-boundary, with direct object and criterion-strength checks.
- Reason: the draft defines a shared interface and its cross-repository evidence and custody responsibilities.
- Skipped: other lenses are outside the selected boundaries. The module catalog contains a skeleton and no applicable active AssuranceProfile was found.

## Findings

| ID | Severity | Summary | Refs |
|---|---|---|---|
| FND-001 | high | Typed trigger and effect binding is incomplete for the named common rows and the route-specific alternatives. Each provider needs proof and negative witnesses. | SWM-1582, SWM-1547 |
