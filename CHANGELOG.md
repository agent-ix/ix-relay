# Release notes

## Unreleased

- `agent-msg` can be packaged as the `ix relay` module with `make module-package`.
- A Codex lane no longer reads replaced assignments or old mail as if it were new. Mail
  waits in the relay inbox until the lane can read it next, and its age and authority
  are judged then. The lane's newest assignment order reaches a running turn, at most
  one in 10 minutes. No turn is interrupted.
- Codex mail goes to the home the lane registered. A Codex without `CODEX_HOME` registers
  the standard `~/.codex`, and a lane registered without a home needs no new enrollment.
  Mail waits while the lane's Codex process cannot be verified.
- One notification appears when the oldest message of a Codex lane is 5 minutes old and
  unread, whatever holds it, including a daemon that does not answer.
- A Codex daemon or Herdr that stalls while mail is sent no longer stops the watcher.
- `relay-watcher codex-queue list` and `prune` show and remove relay messages that wait
  unread in Codex queues.
- An assignment sent to Codex is never dead-lettered because a check ran out of time or
  the thread's history is large.
- Install `agent-msg` and `relay-watcher` together: the hook of an older `agent-msg`
  would add waiting mail to a turn that an assignment order entered.

## 0.13.2

- The watcher wakes idle Codex sessions again. A batch the watcher has never
  submitted goes straight to the Codex queue, without a history check.
- A batch the watcher may already have submitted is never sent twice. The
  watcher searches the queue and history back to the time of the attempt. A
  search that runs out of time keeps the batch and continues on the next tick,
  so long sessions are no longer refused.
- A Codex batch whose lease expired before its delivery was confirmed no
  longer holds its lead forever. Once the watcher confirms the old attempt,
  it releases the lead, and the reaped mail comes back as a marked
  redelivery.
- Codex responses may carry fields that later Codex releases add, such as
  `itemsRevision` in Codex 0.178. Missing or malformed fields are still
  refused.
- `agent-msg doctor` names the reason a Codex session's last delivery was
  refused, and reports a problem while that refusal is recent.

## 0.13.1

- `agent-msg work recover` recognizes Herdr’s `done` status after a Codex turn.
  Recovery still requires a verified session, closed turn and current assignment.
- Wake reminders tell leads to check the named ticket in `candidates` even when
  `lead check` reports `ALREADY_PROMPTED`. A claimed reminder can still have
  work remaining.

## 0.13.0

- Lead lifecycle, worker tools, program, scope and operator pause transitions
  publish [bounded coordination events](docs/how-it-works.md#coordination-events-and-fixed-queues).
  Existing hooks and watcher spooling supply the observations automatically.
- Rust callers can use `Relay::spent_approvals` and `Relay::assign_approved`
  to replenish a lane from a fixed list. An append preserves existing ticket
  timestamps and recovery claims. It sends no ordinary mail.
- Upgrade ix-board readers before writing approvals. Older versions can reject
  program documents containing the new automation policy.

## 0.12.0

- `agent-msg work recover` shares one reminder claim across Stop and post-turn
  recovery. The relay rechecks ownership, pauses and assignment changes before
  handing a queued reminder to the recipient.
- Recovery is opt-in. [Upgrade all receiving inbox readers and hooks first](docs/configuration.md#roll-out-lead-recovery),
  then the receiving watcher. Verify its `recovery-v1` heartbeat before enabling
  senders. Keep ix-board in observation mode during rollout.

## 0.11.0

- Lane assignments now reserve the ticket and queue the message atomically.
  Retrying the same assignment for the same session reuses its delivery claim.
  An operator pause or a changed session blocks delivery.
- Rust callers must read the lane revision with `Relay::lane_scope_versioned`
  and pass it to `assign`, `set_lane_scope` and `clear_lane_scope`.
  A stale revision rejects the write. The former `SentScopeNotStored` error
  is gone.

## 0.10.0

- Program documents can be read and repaired one by one (FR-077): `Relay::program_names` lists the indexed names without reading documents, `Relay::program_doc_results` returns each name with its own result (`ProgramDocReadError::{InvalidName, Missing, Undecodable}`) so one corrupt record does not fail the others, and `Relay::delete_undecodable_program_doc` removes a record that does not decode (refused as `ProgramDocError::Decodable` for a valid one). `program_doc` and `program_docs` now fail on a corrupt record with `Error::ProgramDocRead { name, source }`. Additive: no reset is needed.
- Program documents (FR-077): `relay_core::Relay::{program_doc, program_docs, put_program_doc, delete_program_doc}` store one versioned JSON object per program in `<prefix>program:<name>`, with the names in `<prefix>programs`, so every host reads the same program record. A create takes no expected revision and is refused as `Exists` when the name is taken; a write or delete takes the current revision and is refused as `RevisionMismatch` otherwise. The relay stamps `updated_at_ms` and checks only the name (`^[A-Za-z][A-Za-z0-9_-]{0,63}$`), that the body is a JSON object of at most 256 KiB, and the writer; ix-board owns the schema and is the only reader and writer. Additive: no reset is needed.

## 0.9.0

Breaking: the lane scope replaces lane focus, named focuses and the assignment list.

- A lane scope is one record per lane, `{refs, description, set_by, set_at_ms}`, where each ref is `{kind, id, label}` with `kind` one of `initiative`, `project` or `ticket`. `ix-board scope set` is its one writer, through `relay_core::Relay::set_lane_scope`; `clear_lane_scope`, `lane_scope` and `lane_scopes` clear and read it. The relay checks only its shape: ticket ids match `^[A-Z][A-Z0-9]*-\d+$`, initiative and project ids are UUIDs, refs are non-empty, kept in order and not repeated. The types are `relay_core::{LaneScope, ScopeRef, ScopeRefKind, ScopeError}`. It is stored in the `<prefix>lane:scope` hash and follows a renamed lane.
- `Relay::assign(lane, scope, message)` sends the lane its message through the ordinary transport and then sets the lane scope. Refusals (`invalid_lane`, `unknown_lane`, `host_registry_stale`) send and store nothing; when the message was sent but the scope could not be stored, it fails with `sent_scope_not_stored` naming the recipients, and the caller must not send again; the stale-host probe defect and its `ix_fleet_probe_ok{source="host_registry_stale"}` export are unchanged.
- `agent-msg who --scope [--stale-after <age>] [--json]` replaces `who --focus` and reads the lane scope. `agent-msg` has no command that writes a scope.
- `agent-msg work snapshot` is now version 3: `focus` is gone and `scope` carries the lane scope (`null` without one). `work show` carries it as `scope` too. Version 2 snapshots are not read. The monitor takes its selection from the lane scope.
- Removed: `agent-msg focus`, `agent-msg focuses`, `agent-msg assign`, `who --focus`, the `focus:` target, named focus definitions, `lane:focus`, the ordered assignment list with its history and events, `relay_core::{LaneFocus, FocusTarget, FocusTargetKind, AssignWriter}`, and the `[assign]` configuration table with its `orchestrator` flag. A `config.toml` that still has an `[assign]` table is refused; remove the table.
- An operator pause of another lane no longer needs an orchestrator role; the relay still refuses a pause of the writer's own lane. Its `by` names the writer's lane, or `operator@<machine>`. `Relay::pause_lane` takes a `relay_core::LaneWriter` and `Relay::resume_lane` takes only the lane. Who may assign or pause is checked by ix-board.
- Doctor code `assignment_move_failed` is now `scope_move_failed`.

Manual reset, once per bus, with every `relay-watcher` stopped and the new `agent-msg` installed on every host: delete these keys under the bus prefix (default `ixr:v3:`), then start the watchers.

- `<prefix>lane:focus`
- `<prefix>focus:*` (`focus:def:*`, `focus:index`, `focus:names`)
- `<prefix>assign-list:*` and `<prefix>assign-meta:*`
- `<prefix>assign-lanes`, `<prefix>assign-events`, `<prefix>assign-events-start` and `<prefix>assign-move-defects`

For example `redis-cli --scan --pattern 'ixr:v3:focus:*'` piped to `xargs redis-cli DEL`, and the same for each pattern above. Keep `<prefix>assign-defects`: it holds the stale-host probe defects. Then remove any `[assign]` table from `~/.ix/relay/config.toml`.

## 0.8.0

- The order layer is removed: `send --order`, `--ack-deadline` and `--expect-ticket`, `agent-msg orders`, the `[send] ack_deadline` key, `assign --order-id`, the `Acted` and `AckExpired` receipt outcomes, the watcher's order-deadline scan and the `ix.relay.orders.unacted`, `ix.relay.orders.escalation_failed` and `ix.relay.order.act_latency` series. An escalation now always needs a ticket. Transport receipts (`Queued` to `Removed`), `delivery-status` and `log --receipts` are unchanged. Before upgrading, remove `[send]` from `config.toml`. With every watcher stopped, run `DEL <prefix>receipts <prefix>receipt-meta` as one command: the receipt history holds `acted` and `ack_expired` events and the `session`, `expect_ticket` and `delivered_at_ms` fields, which the new reader refuses. Nothing reads the leftover `<prefix>receipt-meta:*` order keys; delete them too. Delete any queued message whose metadata carries an order. A stored escalation must now have a ticket and order escalations had none, so reset the escalation store: delete every `<prefix>esc:*` key (records, attempts, `esc:index` and `esc:seq`).
- `relay-watcher` publishes lane facts, not lane classes. It no longer reads pane text, and the `pane_tail` source and the `ix.fleet.lane.state` and `ix.fleet.lane.blocked` series are gone; consumers classify lanes from `ix.fleet.lane.last_activity`, `ix.fleet.lane.no_events` and `ix.fleet.config`. Remove `pane_tail` from any `[fleet] expected_sources` or `unavailable_sources` list. A silent or idle lane no longer fails the `hook_events` probe; only a feed or hook failure does.
- Every hook event, including `Stop`, `UserPromptSubmit` and `SessionStart`, goes through the local activity spool before any mail work, and there is no activity backoff. The watcher publishes a late event with its original capture time up to 24 hours old, and drops events with no verified lane after 60 seconds. `ix.relay.hook.activity_skipped` now has the reasons `failed`, `lock` and `write_failed`.
- The Claude and Codex hook manifests register only `agent-msg hook claude` / `agent-msg hook codex`; the `ix-board lane-event emit` entries and the `IX_LANE` setup are removed.

## 0.7.0

- `agent-msg focus <TARGET> [--summary <text>]` is the one focus command: it sets what this lane is on now as a typed target (a ticket id, `project:`, `initiative:` or `focus:` for a named focus) resolved against Linear or the named focus store. `focus --clear` and `focus --show [--lane] [--json]` clear and show it. The record is `{lane, session, target: {kind, id, label}, summary, set_at_ms}`, keyed by the lane address. Free-text `agent-msg focus <text>`, `agent-msg work focus` and `agent-msg work scope` are removed; the dashboard scope now comes from the lane focus target of the bound session, and `work snapshot` has no `scope` field. Old records are not read: before upgrading, delete `<prefix>lane:focus`, the `<prefix>work:*` report hashes, the `<prefix>work-activity:*` keys, the `<prefix>work-events` stream and `<prefix>work-events-start`.
- `agent-msg work pause --lane <server:workspace:tab> --until <time|duration> --reason <text>` lets a caller with `[assign] orchestrator = true` pause another lane for at most 14 days; it ends on its own, and `work resume --lane` ends it early. `agent-msg who` shows `PAUSED until … by … at …: <reason>`, and `work snapshot` reports `paused: {until_ms, reason, by, at_ms}`. A session's own `work pause` and `work resume` keep working.
- `agent-msg work snapshot` is now version 2: `paused` is an object (`{until_ms, reason, by, at_ms}`) or `null`, `scope` is gone, and `focus` carries this session's lane focus (`relay_work_wire::LaneFocus`, summary omitted). Readers of version 1 must update.
- `agent-msg who --json` now prints `{registrations, pauses}` instead of a bare array; `pauses` lists every operator pause in force as `{lane, until_ms, reason, by, at_ms}`, including lanes with no registration.
- `who --focus` and `focus --show` mark a focus left by an earlier session of the lane `stale (previous session)`; `focus --show --json` adds `current`.

## 0.6.0

- Add `agent-msg orders --since ... --until ... [--limit ...] [--cursor ...] [--json]` to
  list all retained order outcomes with stable pagination, relay-computed deadlines,
  explicit state and expiry fields, and completeness metadata. Upgrade `agent-msg` on every
  host that can send orders, upgrade and restart `relay-watcher` wherever it runs, then run
  `agent-msg orders coverage confirm` before consumers
  rely on complete results. Confirmation uses Redis server time and is an operator
  assertion; an order sent and closed entirely by older code after confirmation cannot be
  detected. Upgraded code removes the confirmation when it closes an unindexed order
  enqueued at or after the boundary. Run `agent-msg orders coverage clear` before a sender
  rollback and `show` to inspect the boundary. `agent-msg orders expired` remains available.

## 0.5.0

- A Claude Code session that has an inbox socket now receives relay mail only through that socket (SWM-121 to SWM-124). `[watcher] delivery` defaults to `socket`; set `delivery = "herdr"` only to switch sockets off, which types into every lead. Nothing is typed into a socket session after a failed, unconfirmed, held or duplicate post, a watcher restart, a redelivery or forwarded stranded mail: it stays queued or in flight. A posted batch not consumed in 30 minutes is kept and announced once; one whose receiving process exited without reading it goes back to the inbox; a restarted watcher adopts open posts at any age up to 30 days. Mail that waits 5 minutes for a socket raises one notification. The socket is used for any lead kind whose session has one. A Herdr shape-check failure now stops typing only: socket sessions keep receiving and stay registered and addressable, and `doctor` names the leads that wait. `doctor` warns for `delivery = "herdr"`, for sockets that cannot be used on a host and for posts not confirmed consumed. The ten-minute Herdr fallback for a lead whose delivery was unconfirmed is removed. A parked session (`parkedJobId`, for example after `/resume`) is neither posted to nor typed into; typing there reached the conversation its pane showed. Herdr types into a Claude Code lead only when its own live record names no socket, no socket file exists and it started over 60 s ago; every doubtful case waits. A hook of a socket session registers it and leaves its mail to the watcher. `agent-msg doctor` counts leads `with a problem` instead of `using herdr`. Install `agent-msg` and `relay-watcher` together and restart the watcher.

- Count hook activity updates that were dropped. A drop for want of `spool/activity.json`'s lock appends one byte to `spool/activity.lockskips`, and any other failed update to `spool/activity.writefails`, without taking the lock; each stops at 1,048,576 and then reads "at least". `relay-watcher` exports them as `ix.relay.hook.activity_skipped{reason="lock"|"write_failed"}` plus `ix.relay.hook.activity_skip_saturated`. `agent-msg doctor` warns `activity_lock_skipped`, `activity_write_failed`, `activity_skips_unreadable` and `activity_spool_unwritable`, for counts that grew in the last 24 hours; delete a sidecar to reset its count.

## 0.4.2

- Replace the Python scripts with Rust binaries in the new `relay-tools` crate: `check-test-matrix` (behind `make check-matrix`), `archive-relay-namespace`, `codex-herdr-launcher` and `capture-codex-session-start`. Each keeps the Python tool's behaviour and flags, with these differences. `archive-relay-namespace` and `capture-codex-session-start` write equivalent JSON, but with different key order and separators. `archive-relay-namespace` resolves its Redis URL like `agent-msg` (`IX_RELAY_URL`, then `url` in the file named by `IX_RELAY_CONFIG` or `~/.ix/relay/config.toml`, then the default), so its `--config` flag is gone: set `IX_RELAY_CONFIG`. It refuses `rediss://` URLs, because no relay build carries a TLS library. The SessionStart capture hook command is now the binary path, with no `python3`. `scripts/latency-bench.py`, a one-off harness no gate or doc called, is removed. Launchers already installed as `codex` are copies of the old script and keep working until replaced by `codex-herdr-launcher`.

- `relay-watcher` exports the FR-072 `host_registry_stale` defect as `ix.fleet.probe_ok{host,source="host_registry_stale"}`: 0 for a host whose stale lanes an assignment write named, until that host publishes its lane list again, then 1. `agent-msg doctor` keeps warning `assignment_host_registry_stale`. The series is exported by every watcher for the stale host, for one hour after the host recovers; aggregate it with `min by (host, source)`. A failed read of the stored defects keeps the last known ones and sets `probe_ok{source="redis"}` to 0.

## 0.4.1

- Move the host readers (CPU busy ratio, memory, temperature, compiler processes, per-source read budgets and error classes) into the `host-probe` crate and add Linux pressure stall information: `ix.fleet.host.pressure{resource,kind}` from `/proc/pressure/{cpu,io,memory}` and a `pressure` collector source, reported as `probe_unavailable` on macOS and on kernels without PSI. Add `pressure` to `expected_sources` on a host that should report it off the default.
- Add the ordered per-lane assignment list (FR-072). `agent-msg assign set|append|remove|reorder` writes a lane's list of up to 50 tickets (each with a text reference), an optional `--order-id` is stored in the transition record, and `assign show` and `assign history` read the lists and the bounded history without a role. Writes need `[assign] orchestrator = true` in `config.toml`, are refused for a lane's own list, an unknown lane and a lane of a host with an expired registry lease (`host_registry_stale`, which records the host's probe defect until it refreshes), and a lane's list follows it when its tab is renamed or its pane relinked. A list that cannot follow (the new address already holds one, or the store fails) stays put, records a `move_failed` transition and a defect, and `agent-msg doctor` warns `assignment_move_failed` and `assignment_host_registry_stale` until they are settled. An emptied list leaves the lane limit, and lists of lanes no registry lists are dropped after seven days when the limit is reached.
- Add `agent-msg orders expired [--json]` and `Relay::expired_orders()`: one read-only request for the orders whose `AckExpired` the relay recorded and that were not `Acted`, with recipient lane, expected ticket, enqueue time, deadline, whether `Delivered` came before expiry, last receipt state and escalation state; at most 500 orders, with `truncated`, `skipped` and `indexed_since_ms`. The relay indexes expiries from this version on: upgrade `relay-watcher` on every host first, because an older watcher records `AckExpired` without indexing it, and orders that expired earlier are not listed.

## 0.4.0

- Add the host collector to `relay-watcher`: measured CPU busy ratio, memory and temperature, a per-lane state, last-activity and blocked reason from pane-tail classification, the leased per-host lane list in Redis, `ix.fleet.probe_ok` per collector source, and the `[fleet]` host profile. `agent-msg doctor` warns `collector_source_failed` and `fleet_lanes_dropped` from the heartbeat. Upgrade `agent-msg` and the hook before adding `[fleet]` to a machine's `config.toml`.
- Add `Acted` receipts and order ack deadlines. `Acted` records the first prompt or tool event of the recipient session after delivery. `agent-msg send --order [--ack-deadline AGE] [--expect-ticket ID]` (and `[send] ack_deadline`) gives a message to one lane address an ack deadline; when it passes without `Acted`, `relay-watcher` records `AckExpired` and files one escalation of kind `order`, and exports `ix.relay.orders.unacted`, `ix.relay.orders.escalation_failed` and `ix.relay.order.act_latency`. The first activity write after a Redis restart takes two round trips (script by SHA, then by body). Upgrade order: escalations of kind `order` have no ticket, so upgrade `agent-msg`, `relay-tui` and `ix-board` on every machine before any `relay-watcher` runs this version; an older build cannot read a ticketless escalation and lists it as unreadable.
- Add hook activity events: Claude and Codex hooks record `pre_tool`, `post_tool`, `prompt`, `blocked`, `idle`, `stop`, `session_start` and `session_end` per lane address in Redis, with a 300 ms PreToolUse budget and backoff during a Redis outage (`spool/activity.json` counts skips, drops and unregistered lanes).
- Derive lane state in `relay-watcher` from hook events (working, idle, blocked, stuck, ended), with `ix.fleet.lane.no_events`, `hook_events` health, compiler-to-lane attribution (`ix.fleet.lane.compile_seconds`), `ix.fleet.lane.focus_info`, `ix.fleet.config` and `ix.relay.hook.activity_skipped`.
- Record work transition history (`agent-msg work events`).
- Publish `x86_64-unknown-linux-gnu` binaries for `agent-msg` and `relay-watcher` on each release tag, built on Ubuntu 22.04 (glibc 2.35).
- Add `agent-msg focuses` with `create`, `list`, `show`, `update`, `archive`, `claim` and `transfer`: named focus definitions with immutable revisions, one owner session per definition and typed errors with `--json`. `agent-msg focus` and `agent-msg work focus` are unchanged.

## 0.3.4

- Publish the versioned `agent-spend-dashboard` Helm chart for Grafana to consume.
- Add the agent-facing procedure for configuring and troubleshooting Claude Code, Codex, and relay-watcher telemetry on Herdr machines.

## 0.3.3

- Deliver stranded mail. When a lead's session is replaced or gone and exactly one verified session holds the same `server:workspace:tab` address, its queued mail moves there, each message marked as sent to a prior session with its original time and sender. With no holder, the mail is dead-lettered and the registration pruned at the 24-hour prune age.
- Try the Claude inbox socket only for Claude leads. Codex and opencode leads go straight to herdr, and doctor no longer warns about them.
- Keep only live, registered Claude leads in the socket status; check processes outside the delivery lock, at most once per place-refresh period.
- Count wire drift per Claude Code version over a 24-hour window, with the last offending line type. Doctor reports each version as working, drifting or listed, replacing the single "captured on 2.1.283: unverified" note.
- Doctor's hook-failure check fails only for a fleet-wide burst (50 or more distinct failures in 15 minutes) or one session failing repeatedly, and names the top sessions and machines. Otherwise it warns.
- Ship each spooled hook-failure record to the bus once, by id. Records spooled by an older binary have no id and are dropped on upgrade.
- Upgrade all machines together: an older `agent-msg` rejects a forwarded message instead of showing it.

## 0.3.2

- Resolve lead addresses through a fenced relay directory in Redis instead of the sender's SSH access to the destination machine's Herdr.
- Forward directory publication authority through the production delivery adapters, and keep idle watcher budgets while scheduling directory observations.
- Add the relay doctor skill, with guarded recovery of a Codex daemon-context failure through a temporary Herdr helper tab.
- Remove obsolete OpenCode alias guidance and document each adapter's boundaries.
- Record the live fleet acceptance: cross-server round trips with host-b, the native smoke run, and receipt in a Codex lead.

## 0.3.1

- Bound atomic enrollment to one Redis reply.
- Make identity diagnostics fail when enrollment is unavailable.

## 0.3.0

- Replace lead aliases with verified Herdr location identities (`server:workspace:tab`).
- Move the bus to the `ixr:v3:` key namespace. Archive the earlier namespace without deleting its keys using `scripts/archive-relay-namespace.py --prefix ixr: --output <file>`, then stage matching binaries, launcher and plugin guidance on every machine before changing the configured prefix. Earlier aliases are never imported.
- Run relay-redis as its own Redis on the hub, reached over WireGuard with one Redis user per machine. `scripts/relay-admin migrate` copies `ixr:v3:*` keys from the earlier shared Redis and keeps any key relay-redis already has.
- Reject stale interactive identities that have no matching live session, and diagnose stale Codex caller context with limited SessionStart capture.
- Resolve cold remote leads through exact saved Herdr profiles.
- Bound hook session probing to one Redis reply, and measure the drip-input deadline at hook exit.
- Observe health and socket outcomes without fixture races.

## 0.2.1

- Support Claude inbox socket delivery on macOS, including native process identity and receipt reads.
- Test relative addresses through the CLI and distinguish missing verified sender location from invalid syntax.
- Require verified sender location for shorthand addressing.
- Add message recovery guidance: confirmed Herdr fallback, join invitations, registration repair, and duplicate-send prevention.
- Provide the recovery workflow to Claude and Codex leads.
