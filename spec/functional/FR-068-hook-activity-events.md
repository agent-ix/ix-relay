---
id: FR-068
title: "Hooks report lane activity events to the bus"
type: FR
relationships:
  - target: "ix://agent-ix/ix-relay/US-009"
    type: "implements"
---
# FR-068: Hooks report lane activity events to the bus

## Description

When a harness hook fires for a registered lead, the hook handler SHALL record one
compact activity event on the bus, so that lane activity is known from the lane's own
reports. The contract covers `agent-msg hook claude` and `agent-msg hook codex`; it does
not depend on how a harness plugin wires the handler to its events, except for the
registration requirement below. The recording is telemetry: it never delays or fails the
agent's turn, and it never changes a tool permission.

## Inputs

- A harness hook payload for one of the events: `PreToolUse`, `PostToolUse`,
  `UserPromptSubmit`, `Notification`, `Stop`, `SessionStart`, `SessionEnd`. A harness that
  does not emit an event (for example a Codex build without `Notification`) produces no
  event of that kind.
- The lead's identity and place as the hook already derives them.

## Outputs

- One event appended to the activity stream and the lead's last-activity record on the bus.
- Nothing on stdout for `PreToolUse`, `Notification` and `SessionEnd`.

## Behavior

### Event schema

- The hook handler SHALL write each event with these fields: `addr` (the lane address
  `server:workspace:tab`, the join key for every consumer), `session` (the harness session
  id), `ts` (Unix milliseconds on the writing host), `kind`, `cwd`, `branch` and `harness`
  (`claude` or `codex`). The relay SHALL also record the Redis server time with each write.
- `kind` SHALL be one of `pre_tool`, `post_tool`, `prompt`, `blocked`, `idle`, `stop`,
  `session_start`, `session_end`.
- For `pre_tool` and `post_tool` the event SHALL carry `tool`, the tool name only, never
  tool input, tool output or a command line.
- For `Notification`, the event SHALL be `blocked` with `reason` `permission` when the
  harness reports a permission prompt, `idle` when it reports an idle prompt, and no event
  for any other notification type.
- For `Stop`, the event SHALL carry `last_class`: `question` when the final assistant
  message, after trailing whitespace, closing quotes, closing brackets and emphasis marks
  are removed, ends with `?`, or its last paragraph contains one of the phrases `should I`,
  `shall I`, `want me to`, `would you like`, `do you want`, `please confirm`, `which
  option` (case-insensitive); `done` for any other available message; and `unknown` when the
  message is unavailable. The classification SHALL read the final message only, SHALL NOT
  store any of its text, and SHALL NOT use the network.
- For `session_start`, the event SHALL carry `role` and `skill_versions`: the role-spec
  and skill versions the session loaded. `skill_versions` SHALL be a JSON object mapping
  each name to its version string (for example `{"dev-team":"0.4.1"}`), with at most 16
  entries, each name at most 64 bytes and each version at most 32 bytes; it SHALL always be
  present on `session_start` (an empty object when no skill is known), and an unknown
  version SHALL be recorded as `unknown`, not omitted.
- `branch` SHALL be the checked-out branch of `cwd` at event time, or empty when `cwd` is
  not a git work tree or the branch cannot be read within the time budget.
- Subagent hook calls (payloads carrying an agent id) SHALL NOT produce events, following
  [FR-019](./FR-019-subagents-never-use-the-bus.md).

### Hook output

- For `PreToolUse`, `Notification` and `SessionEnd`, the hook handler SHALL print nothing
  on stdout and SHALL NOT print a permission decision of any kind (approve, deny, ask or
  block), because stdout of `PreToolUse` is the tool permission channel.

### Bounds and retention

- Every string field SHALL be at most 256 bytes (`cwd` at most 1,024), truncated on a
  character boundary, and control characters SHALL be removed. An event SHALL be at most
  4 KiB encoded.
- The activity stream SHALL be capped at 20,000 events and SHALL drop events older than
  24 hours; the writer SHALL trim in the same request as the append.
- The last-activity record SHALL hold, per lead, the newest event of each kind and the
  newest event overall, with an expiry of 7 days, so last activity survives stream
  trimming.
- Event writes SHALL be one pipelined request that adds at most one round trip to the
  hook's existing request count. The write is sent by script SHA; the first write after a
  Redis restart or script flush takes two round trips (`EVALSHA`, then `EVAL` with the body
  when Redis answers `NOSCRIPT`), and every later write takes one.

### Failure behavior and backoff

- If the event cannot be written (Redis unreachable, a Redis error, or the time budget
  spent), then the hook handler SHALL drop the event, record one hook failure under
  [FR-030](./FR-030-hook-failures-are-spooled-and-reported.md) with stage `activity`, and
  continue with its other work and exit 0. The handler SHALL NOT spool dropped events for
  replay, because a replayed event would report stale activity as fresh.
- After a recorded emit failure, the hook handler SHALL skip event writes for a backoff
  period that starts at 5 seconds, doubles after each further failure and is capped at 5
  minutes, so that an outage does not add the write's time to every tool call. A
  successful write SHALL end the backoff. The backoff SHALL be kept per host in the hook's
  local state and SHALL NOT affect mail delivery.
- The hook handler SHALL count each skipped and each dropped event in that local state,
  and `relay-watcher` SHALL export the counts as `ix.relay.hook.activity_skipped`
  ([FR-045](./FR-045-watcher-pushes-metrics-over-otlp.md)), so an outage is a visible
  defect.
- Updates to that local state SHALL take a file lock and SHALL wait for it at most 50
  milliseconds. An update that cannot get the lock in that time SHALL be dropped, so that
  a held lock never delays the agent, and no update that was applied SHALL be lost.
- The hook handler SHALL count each update it drops, without taking the state lock or
  waiting, by reason: `lock` when the lock was not free within the bound, and
  `write_failed` for any other failure of the update (the state file is a symlink, a file
  or the directory cannot be written, the disk is full). Each reason has its own sibling
  file of the state file, and a drop appends one byte to it with a single append write; the
  count is that file's length. A sidecar SHALL stop growing at 1,048,576 bytes, and a count
  at that bound SHALL be reported as "at least" that number, never as an exact one.
  Deleting a sidecar resets its count. When the spool directory itself cannot be written,
  no sidecar can record the drop, and `agent-msg doctor` SHALL report the unwritable spool
  directory directly.
- `relay-watcher` SHALL export each count as `ix.relay.hook.activity_skipped` with reason
  `lock` or `write_failed`, including when the state file itself is missing, and SHALL
  export `ix.relay.hook.activity_skip_saturated` as 1 for a reason whose count has reached
  the cap, so an alert still sees drops after the count stops growing. A sidecar that
  cannot be read (a symlink or not a regular file) leaves out only its own series.
- `agent-msg doctor` SHALL warn (`activity_lock_skipped`, `activity_write_failed`, each
  with its own cause and fix) only while the sidecar grew in the last 24 hours, the window
  of `hook_failures_recorded`; an older count is reported as information with its
  cumulative number, except that a count at the cap SHALL warn whatever its age, because a
  full sidecar stops growing and its age says nothing about recent drops, and a sidecar that cannot be read is a warning
  (`activity_skips_unreadable`). A dropped update is thus a visible defect, never silence,
  and a long-past one does not fail `--strict` for good.
- The hook handler SHALL attempt the event write after mail delivery work, within the
  event's budget in [NFR-001](../non-functional/NFR-001-hook-time-budget.md), so that
  telemetry never consumes the window mail needs.
- The hook handler SHALL NOT write events for a process that is not a registered or
  derivable lead (no bus name and no herdr pane).

### Plugin registration

- The Claude and Codex plugins SHALL register the hook handler for every event in the
  input list that the harness supports, with a harness timeout of at least the event's
  budget plus 1 second. This is implemented by the plugin lane, coordinated with
  host-a:ix-relay:dashboard, and this requirement states the contract, not the manifest
  layout.

- The plugin manifests SHALL also register separate local telemetry commands for
  the events consumed by [ix-board lane events](ix://agent-ix/ix-board/FR-052):
  `UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `SubagentStop`, `Stop`, and
  `Notification` on Claude; `UserPromptSubmit`, `PostToolUse`, and `Stop` on
  Codex builds supporting this repository's hook manifest. Each command SHALL
  pass the original JSON stdin to `ix-board lane-event emit`, suppress stdout
  and stderr, exit zero when that executable is absent or returns nonzero, and
  have a two-second harness timeout. Existing relay hooks SHALL remain registered.

## Acceptance Criteria

SWM-579 supersedes the direct-network clauses for activity-only calls:
`PreToolUse`, `PostToolUse`, `Notification` and `SessionEnd` persist a normalized
bounded event locally and never connect to Redis or derive identity through Herdr.
The watcher verifies the captured machine/session against a unique current verified
registration and publishes on its reusable connection. Missing identity is retained
until expiry, never assigned to another session. Mail remains with the watcher,
SessionStart, UserPromptSubmit and Stop paths; PostToolUse no longer pops mail.
The spool holds at most 4096 records, reads batches of at most 256 and refuses
busy/full/unwritable storage explicitly without waiting on a lock. Events older
than 60 seconds or with a future timestamp are discarded as expired, never fresh.
The exact Redis URL and prefix select a SHA-256 spool subdirectory; credentials
are not stored in records or directory names. Corrupt records are quarantined
individually and expire after 60 seconds by file age. Temporary files left by a
dead writer are removed only under the exclusive spool lock. Neither condition
blocks healthy replay. Redis append-stage progress permits retries after a
partial write without losing or duplicating the event, retaining its first
capture timestamp. A Redis TIME anchor minus the complete measured round-trip
and capture age provides a conservative timestamp before publication; later
transport delay cannot advance it across a delivery.
Retries use stable record IDs; they neither duplicate events nor replace newer
last-activity evidence. Replayed activity cannot act on mail delivered after that
activity was captured. This extends AC-1/2/8/9/11/12: direct-mail events keep their
existing failure/backoff behavior, local-only calls keep spooling during outages.

Watcher logs retain timestamped per-machine hub connection duration and timeout
budget on reconnect, and request/response duration on each backup sweep. TCP
connect timing is distinct from Redis round-trip timing through a tunnel. The
previous implementation opened a connection and performed identity requests for
each tool hook under a 300/900 ms budget, without connection reuse; these calls
can time out independently of hub health. The spool removes that path rather
than enlarging every hook's budget. Logs preserve actual slow/failed samples;
they do not infer a network root cause from the historical timeout counts alone.

| ID | Criteria | Verification |
|----|----------|--------------|
| FR-068-AC-17 | Activity-only hooks, including PostToolUse, make zero network calls with Redis unavailable and durably queue bounded content-free events. The watcher publishes only uniquely verified local sessions, retains unacknowledged records across retries, deduplicates lost-reply replay, preserves original activity age and newer last evidence, and expires stale records without making them fresh. Busy/full spool failures are explicit and bounded. | Test |
| FR-068-AC-1 | Given a `PostToolUse` payload for a registered lead, the stream gains exactly one event with `addr`, `session`, `ts`, `kind=post_tool`, `cwd`, `branch`, `harness` and `tool` equal to the tool name, and no tool input or output text anywhere in the event. | Test |
| FR-068-AC-2 | Given the same payloads for `claude` and `codex`, both harnesses produce events of the same schema, differing only in `harness`, and every event's `addr` is the lane address. | Test |
| FR-068-AC-3 | Given `Notification` payloads of type permission prompt, idle prompt and another type, the events are `blocked/permission`, `idle`, and none. | Test |
| FR-068-AC-4 | Given final messages ending in `?`, ending in `?"` or `?**`, ending in a statement whose last paragraph contains `want me to`, ending in a statement with none of the phrases, and unavailable, `last_class` is `question`, `question`, `question`, `done` and `unknown`; no event contains any message text, seeded with a secret marker. | Test |
| FR-068-AC-5 | Given a `SessionStart` with 20 skill versions and an overlong name, the event's `skill_versions` is an object of at most 16 name-to-version entries within the length bounds; a skill without a version is recorded `unknown`, and an empty set is `{}`, not omitted. | Test |
| FR-068-AC-6 | Given a field of 10 KiB, a control character and a multi-byte character at the cut, the stored event is at most 4 KiB, holds no control character and is valid UTF-8. | Test |
| FR-068-AC-7 | Given 20,001 appended events, and separately events aged 25 hours, the stream holds at most 20,000 and none older than 24 hours, while the lead's last-activity record still shows its newest event of each kind. | Test |
| FR-068-AC-8 | With Redis accepting connections and never answering, every event kind exits 0 within its [NFR-001](../non-functional/NFR-001-hook-time-budget.md) budget, records one `activity` hook failure when Redis later answers, and replays no event. | Test |
| FR-068-AC-9 | A subagent payload, and a process with no bus name outside a herdr pane, write no event. | Test |
| FR-068-AC-10 | A `cwd` outside a git work tree gives an empty `branch`, and a `cwd` whose branch read hangs gives an empty `branch` within budget. | Test |
| FR-068-AC-11 | With Redis blackholed, after one failed write the next 5 seconds of tool-call hooks add no write time and are counted as skipped; the backoff doubles to the 5-minute cap on repeated failures; a successful write ends it; `ix.relay.hook.activity_skipped` reports the skips and drops. | Test |
| FR-068-AC-12 | A `PreToolUse`, `Notification` and `SessionEnd` call writes its event and prints nothing on stdout, including for a tool that the harness would otherwise ask about; no output contains an approve, deny, ask or block decision. | Test |
| FR-068-AC-13 | The Claude and Codex plugin registrations are parsed by a test that fails unless every supported event of the input list maps to a registered hook with a timeout of at least its budget plus 1 second. | Test |
| FR-068-AC-14 | Given several hooks updating the activity state file at once, and separately a hook that finds the file's lock held, the file holds exactly the updates that took the lock, none of them lost, and an update that finds the lock held is dropped and returns within the 50 millisecond lock bound plus a margin for scheduling, without waiting for the holder. | Test |
| FR-068-AC-15 | Given hooks that cannot take the state file lock, and separately hooks that cannot write the state files, each dropped update is counted in the sidecar of its reason without the lock and without a wait, across separate hook processes; a count at the cap is exported with `ix.relay.hook.activity_skip_saturated` 1 and reads "at least" in doctor and warns whatever its age; `ix.relay.hook.activity_skipped` reports each reason, also when the state file is missing, and leaves out only a sidecar that cannot be read; and `agent-msg doctor` warns for a count that grew in the last 24 hours, reports an older one as information, and reports an unwritable spool directory. | Test |
| FR-068-AC-16 | Parsed plugin manifests contain one local emitter command per supported lane-event kind (six Claude events and three Codex events), each with a two-second timeout; hand-written hook payloads reach the emitter unchanged on stdin, absent and failing emitters exit zero with no output, and existing relay registrations remain present. | Test |

## Dependencies

- **Upstream**: [US-009](../usecase/US-009-know-what-each-lane-is-doing-from-its-own-reports.md)
- **Related**: [FR-017](./FR-017-hook-never-fails-the-turn.md),
  [FR-030](./FR-030-hook-failures-are-spooled-and-reported.md),
  [NFR-001](../non-functional/NFR-001-hook-time-budget.md),
  [NFR-002](../non-functional/NFR-002-bounded-resources.md).
- Consumed by [FR-069](./FR-069-host-collector.md) (cwd to lane map) and
  [FR-067](./FR-067-persistent-delivery-receipts.md) (`Acted`).
- Implementation dependency: coordinate with the plugin lane (host-a:ix-relay:dashboard),
  which owns the plugin manifests.
- The matching `_lead-bin` shell activity probes are replaced by this contract and
  [FR-069](./FR-069-host-collector.md); no Python and no logic-bearing shell.
