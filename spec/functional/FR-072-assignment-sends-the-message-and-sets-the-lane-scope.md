---
id: FR-072
title: "An assignment sends the lane its message and sets the lane's scope"
type: FR
relationships:
  - target: "ix://agent-ix/ix-relay/US-009"
    type: "implements"
  - target: "ix://agent-ix/ix-relay/FR-057"
    type: "depends_on"
---
# FR-072: An assignment sends the lane its message and sets the lane's scope

## Description

Assigning work to a lane is two facts recorded together: the lane's lead gets a message
saying what to do, and the lane's scope ([FR-057](./FR-057-lane-scope-is-explicit-and-visible.md))
names the work. `Relay::assign` SHALL do both, through the ordinary message transport and
the one lane scope store. Who may assign is decided by ix-board (`fleet assign` checks the
caller against the program's orchestrator); the relay holds no orchestrator role.

## Inputs

- From ix-board `fleet assign`, through `relay-core`: a lane address
  `server:workspace:tab`, the lane scope to set, and the message, addressed by the caller
  to the lane's verified session, and the expected scope revision.

## Outputs

- The lane as the fleet registry spells it, the leads the message was queued for, and the
  lane scope as stored. Retrying the same delivery returns that result while it remains current.
- The probe defect of a host whose stale lanes refused an assignment.

## Behavior

- The relay SHALL check the scope as FR-057 does, then the lane, before it sends anything:
  it SHALL refuse a lane address that is not `server:workspace:tab` (`invalid_lane`) and a
  lane that no fleet registry lists (`unknown_lane`).
- The relay SHALL refuse with the error `host_registry_stale` an assignment naming a lane
  of a host whose registry lease has expired (a `stale` lane,
  [FR-069](./FR-069-host-collector.md)), and SHALL NOT accept one silently.
- When the relay refuses an assignment as `host_registry_stale`, it SHALL raise the
  collector probe defect of [FR-070](./FR-070-collector-source-health.md). The relay stores
  the defect, `relay-watcher` exports it as
  `ix_fleet_probe_ok{host,source="host_registry_stale"}` 0 for the stale host until that
  host publishes its lane list again and 1 after, and `agent-msg doctor` warns
  `assignment_host_registry_stale` meanwhile. Every watcher exports it, so for this source
  the `host` attribute names the stale host and not the reporting watcher, and consumers
  aggregate with `min by (host, source)`. After the host recovers the watcher exports 1 for
  one hour, then drops the series. When the watcher cannot read the stored defects it SHALL
  keep the last known ones and read `ix_fleet_probe_ok{source="redis"}` as 0.
- One Redis operation SHALL verify the recipient and operator pause, compare the
  revision, check ticket reservations and commit the ordinary receipted enqueue,
  lane scope and delivery claim. A retry of that assignment for the same session
  SHALL return its original result without sending again. Scope changes invalidate
  earlier delivery claims. A transport timeout requires retrying with the original
  revision and payload, since the commit may already have succeeded.
- A refused assignment SHALL send nothing and store nothing.
- For a nonempty scope containing only explicit tickets, the same fenced assignment
  transaction SHALL store an `AssignmentEpochs` record with its exact scope revision,
  stored `set_at_ms`, and every ticket mapped to that assignment time. Replacing an
  assignment starts a fresh epoch for every ticket. Retrying the current assignment
  SHALL preserve its original epoch record, including the absence of a record from a
  legacy writer. A valid scope containing a project or initiative SHALL invalidate any
  earlier assignment epoch instead of inferring ticket authority. Empty scopes retain
  the existing scope refusal. Approved appends retain their existing ticket epochs.
- An assignment SHALL NOT be read as proof that the lane works on the work or that the work
  remains open; hook activity and tracker state are separate facts.

## Acceptance Criteria

| ID | Criteria | Verification |
|----|----------|--------------|
| FR-072-AC-1 | Given a registered lane, an assignment queues the message for the lane's lead and stores the scope in order with relay time, readable under any spelling of the address. | Test |
| FR-072-AC-2 | Given a scope FR-057 refuses, an address that is not a lane, or a lane in no registry, the assignment is refused with a named reason, and no message is queued and no scope stored. | Test |
| FR-072-AC-8 | Given a lane holding an assignment and no hook events, no series or read presents the assigned work as worked. | Test |
| FR-072-AC-9 | Given an assignment naming a lane of a host whose registry lease has expired, it is refused with `host_registry_stale`, nothing is sent or stored, the probe defect is raised and `relay-watcher` exports `ix_fleet_probe_ok` 0 for that host with source `host_registry_stale`; after the host refreshes its lease the same assignment succeeds and the export reads 1. Given a failed read of the stored defects, the export keeps its last value and `ix_fleet_probe_ok{source="redis"}` reads 0; one hour after the host recovers the series is gone. | Test |
| FR-072-AC-10 | A failed message, receipt, inbox or scope preflight stores no scope or claim and queues no message. Successful assignments retain ordinary receipts. | Test |
| FR-072-AC-11 | Racing reservations for the same ticket or changes from one stale revision cannot both commit. Retrying a committed assignment for the same session and payload yields the stored scope and only one enqueue. | Test |
| FR-072-AC-12 | A broadcast, wrong session, ambiguous occupant, moved lead or active operator pause prevents assignment. | Test |
| FR-072-AC-13 | A fresh all-ticket assignment atomically writes the exact revision, scope commit time and all ticket epochs. A current replay preserves the original record and enqueue; a stale or refused assignment changes neither. Replacement creates a fresh record. Project, initiative and mixed scopes invalidate epochs, empty scopes are refused, and replay never repairs a legacy missing record. Approved append preserves retained ticket epochs. The shared persisted three-field record accepts unknown fields for compatibility but requires every known field with its declared type. | Test |

## Dependencies

- **Upstream**: [US-009](../usecase/US-009-know-what-each-lane-is-doing-from-its-own-reports.md)
- **Related**: [FR-057](./FR-057-lane-scope-is-explicit-and-visible.md) (the scope record),
  [FR-070](./FR-070-collector-source-health.md) (the probe defect).
- Consumed by ix-board `fleet assign`, outside this repository.
