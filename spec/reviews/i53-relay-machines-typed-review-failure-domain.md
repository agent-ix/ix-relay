---
id: SR-158713
title: "Relay M15–M24 machines failure domain assessment"
type: SpecReview
analysis: failure-domain
scope: "M15–M20 and M22–M24 Relay files"
review_set: subset
---

# Relay M15–M24 machines failure domain assessment

## Summary

FSL 0.4.1 type-checked and ran each bounded model. The positive models return true and the deliberately weakened models return false. The finite checks abstract authenticated adapters, exact identity equality, fair progress where explicitly assumed, and durable guarded commit.

| Machine | Finite cases before named traces | Injected defect | Positive | Mutant |
|---|---:|---|---|---|
| M15 | 64 | Expired publication accepted as a current lease | true | false |
| M16 | 256 | Unverified home admitted | true | false |
| M17 | 144 | Conflicting deduplication key accepted | true | false |
| M18 | 480 | Old attempt may still act when custody is released | true | false |
| M19 | 2,560 | Unavailable R04 enabled | true | false |
| M20 | 1,536 | Obsolete epoch admitted at commit | true | false |
| M22 | 648 | Unsettled prior custody ignored | true | false |
| M23 | 120 | Unverified operator admitted | true | false |
| M24 | 7,616 | Uncertain retry, P19 custody release and T19 receipt loss | true | false |

### Review selection

- Scope: large, covering nine cross-repository requirements, 202 common rows and 91 M19 route rows, with 10 typed submachines.
- Methods: base, integrity, dependency, failure-domain and scope-boundary, with direct object and criterion-strength checks.
- Reason: the draft defines a shared interface and its cross-repository evidence and custody responsibilities.
- Skipped: other lenses are outside the selected boundaries. The module catalog contains a skeleton and no applicable active AssuranceProfile was found.

## Findings

| ID | Severity | Summary | Refs |
|---|---|---|---|
| FND-004 | high | Finite checks cover the separate M24 named Lost-recovery, exact claim-join and one-use Runtime authorization witnesses. Mutants omitting the Runtime claim cut, losing its submit check, allowing new claim on a terminal wait or reopening an accepted delivery each returned false. They leave live route qualification, provider availability, authorized clocks and the 91 route conformance fixtures for their owning specifications. | SWM-1582, SWM-1587 |
