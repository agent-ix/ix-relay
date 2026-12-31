---
id: SR-158712
title: "Relay M15–M24 machines dependency assessment"
type: SpecReview
analysis: dependency
scope: "M15–M20 and M22–M24 Relay files"
review_set: subset
---

# Relay M15–M24 machines dependency assessment

## Summary

The candidates pin FR-020 `aba3ce767b18eb268c1bbbb18876d9297d0da7a9` and SWM-1545 `e8dc67c2fc852e5a40e6972e90e30474cb48d043`. This branch owns 54 Relay event declarations. The same corpus still needs Runtime E065/E066/E126/E127/E149/E377 and Board E078/E208 declarations for the exact typed links.

### Review selection

- Scope: large, covering nine cross-repository requirements, 202 common rows and 91 M19 route rows, with 10 typed submachines.
- Methods: base, integrity, dependency, failure-domain and scope-boundary, with direct object and criterion-strength checks.
- Reason: the draft defines a shared interface and its cross-repository evidence and custody responsibilities.
- Skipped: other lenses are outside the selected boundaries. The module catalog contains a skeleton and no applicable active AssuranceProfile was found.

## Findings

| ID | Severity | Summary | Refs |
|---|---|---|---|
| FND-003 | high | Merge approved owner event declarations and validate the full cross-repository dependency graph in SWM-1547. | SWM-1547, SWM-1588 |
