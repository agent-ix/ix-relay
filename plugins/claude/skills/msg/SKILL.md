---
name: msg
description: Send messages between team leads by verified Herdr address, or diagnose a relay delivery failure. Not for subagents.
---

# ix-relay: messaging between team leads

A lead's identity is exactly `server:workspace:tab`, using its current Herdr
labels. All three segments are required. `/rename`, agent nicknames, aliases,
and `AGENT_MSG_NAME` do not determine identity. Preserve any existing
`AGENT_MSG_NAME` environment variable; the relay does not change or route by it.

Only leads use the relay. Subagents use their harness's reporting channel.

## Send literal text (recommended)

Write the body to a UTF-8 file, then send it without putting its content in shell arguments:

```bash
cat > /tmp/message.txt <<'MESSAGE'
Documentation verification only: `function_name`, [criteria], and $(literal syntax).
MESSAGE
agent-msg send host-a:project:code --file /tmp/message.txt
agent-msg send :code --file - <<'MESSAGE'
Documentation verification only: `function_name`, [criteria], and $(literal syntax).
MESSAGE
```

A positional `-` also reads stdin. Quote the heredoc delimiter to prevent the
shell expanding the body. These sources preserve whitespace and punctuation.
The shell expands command substitutions and double-quoted Markdown before agent-msg
runs. No heuristic can recover text it already removed.

Argv bodies remain available for simple messages. Obvious damage is refused;
unbalanced quotes/backticks/brackets warn. To send those characters intentionally,
use file/stdin. All sources retain the 4096-byte, UTF-8 and safe-text limits.

Check `agent-msg send --help` for `--file <PATH>` and optional `[TEXT]...`.
Older installed binaries can report the same package version while lacking this
flag. Update the executable through the owning installation workflow if help
still requires `<TEXT>...` and omits `--file`.

Both forms above were run against the current-main binary in a genuine lead
session. Each exited 0 with this anonymized confirmation:

```text
queued for host-a:project:code (watcher heartbeat from host-a (last tick 0s ago), 1 waiting)
```

The log retained the literal backticks, brackets and `$(literal syntax)`.
This confirmation proves enqueue; use the log and receipts to verify delivery.

## Send directly

```bash
agent-msg send host-a:ix-relay:code "message"
agent-msg send :ix-relay:code "message"
agent-msg send :code "message"
agent-msg send all "message for every lead"
```

`:workspace:tab` uses this session's verified server. `:tab` uses its verified
server and workspace. Case is ignored; label spaces are preserved, so quote
an address containing spaces. Bare names, raw pane IDs, two-part addresses,
and four-part addresses are rejected. Multiple live sessions sharing a tab
are an error; put each lead in a separate tab.

Send cold: do not run `find` first. `agent-msg` resolves through ix-relay's
leased directory. Each watcher verifies its own local Herdr topology and
publishes genuine session associations to Redis. A missing or expired entry
requests a refresh from the destination watcher through Redis; the sender
needs no outbound SSH or remote Herdr profiles. Local Herdr is a fallback
for cold local recovery. Startup hooks register the genuine session and its
verified location. Ambiguous ownership is rejected, never guessed.

`queued for` means successful enqueue. Do not duplicate it through Herdr or
retry merely because the watcher is delayed. A failed send names its stage. Before enqueue, nothing was queued. A transport
failure during enqueue has an unknown outcome and may already be queued: check
`agent-msg log --since 1h --json` and `agent-msg log --json --receipts` before
retrying. Receipts distinguish delivered, acknowledged, requeued and dead-lettered
messages; a queued confirmation alone proves enqueue only. Report queued, delivered, and acknowledged
outcomes separately.

## Inspect and diagnose

```bash
agent-msg whoami --json
agent-msg doctor
agent-msg find code
agent-msg who
agent-msg log --since 1h
```

`whoami` reports the three-part address. Discovery can show a live lead before
its first registration; this does not require the agent to run `/join`.

A missing verified caller location is an integration failure. Use a confirmed
full address while diagnosing shortcuts. Never guess the focused pane, bind
an API session to a nearby terminal, invent a session ID, or repeatedly
register an inherited stale pane. A genuine SessionStart must associate the
same harness session with the same live Herdr pane.

Interactive Codex sessions in Herdr must use the installed launcher, which
adds `--no-daemon`. A shared Codex daemon inherits its startup terminal's old
context. Keep Herdr's SessionStart helper before the relay's SessionStart hook.
Changing an active session's launch mode needs an authorized restart/resume;
do not interrupt its work automatically.

### No session-verified live lead

A send to an absent local tab was run against current main and exited 1:

```bash
agent-msg send host-a:project:absent --file /tmp/message.txt
```

```text
agent-msg: send failed during recipient resolution: no session-verified live lead at host-a:project:absent; nothing queued
```

The local topology refresh found no uniquely placed genuine harness session
at that address. A tab label or terminal alone is insufficient. Verification
requires the same harness session in Herdr's live agent inventory and the
current workspace/tab topology. Multiple sessions in one tab are ambiguous.
There is no fixed list of verified lane names: it depends on current sessions.

After a failed send, run these diagnostics:

```bash
agent-msg who
agent-msg find code
agent-msg whoami --json
agent-msg doctor --json
```

`who` lists registrations and marks `location unverified` when placement is
missing; an old registration alone does not prove a live session. `find code`
shows matching live topology. Run `whoami` inside the affected lead; it can
refresh that genuine session's enrollment. `doctor` is read-only.
Observed output in a verified lead was:

```json
{"name":"host-a:project:code","source":"location","address":"host-a:project:code"}
```

A remote shell without a harness session printed `{"lead":false}` and a
diagnostic saying it had no genuine harness session identity.

To restore registration, repair the affected lead's genuine SessionStart
integration and its matching live Herdr session. Enrollment then occurs at
startup, on send, or during watcher reconciliation. Repair watcher/Herdr
failures before retrying. A stale Codex daemon context needs the authorized
restart/resume procedure in the [doctor skill](../doctor/SKILL.md).
Manual registration of inherited pane variables cannot repair session evidence.
Never fabricate a session or choose a nearby pane.

### Doctor lines and actions

`agent-msg doctor` prints severity, code, subject, then `cause:` and `fix:`.
`agent-msg doctor --json` returns `ok`, `strict` and `checks`; each check has
`check`, `code`, `status`, `subject`, `message`, `cause`, `fix` and `details`.
Use `code` for automation and follow the check's concrete `fix`.

Observed lines, with subjects anonymized:

```text
     ok  redis: redis at redis://***@host-a:6380 answers in 21 ms
   warn  watcher_heartbeat_missing [host-b]: no watcher heartbeat from host-b
   warn  registration_no_place [session-id]: session has a pane and no place, so it has no address
   FAIL  herdr_missing [herdr]: herdr cannot be run: No such file or directory (os error 2)
```

Map the reported code to the repair:

| Code | Action |
|---|---|
| `redis_unreachable`, `redis_read_failed` | Check configured bus connectivity and credentials. |
| `watcher_heartbeat_missing`, `watcher_heartbeat_stale` | Inspect the destination watcher service and its bus connection. |
| `herdr_missing` | Put Herdr on the failing process's executable search path. |
| `registration_no_place` | Repair watcher/Herdr reads; watcher fills in placement. |
| `registration_pane_gone`, `registration_stale` | Verify the genuine session still exists before repairing startup. |
| `collector_source_failed` | Repair the named collector source on the reported host. |
| `hook_spool_pending`, `hook_failures_recorded` | Inspect stage/error_kind; repair the failing stage and preserve history. |
| `inbox_stuck` | Check the destination watcher and lead's next hook read. |
| `socket_fallback`, `socket_wire_drift` | Follow socket details; route wire incompatibility to the relay owner. |

The first doctor run above exited 1 with a `FAIL`; the login-shell run with
Herdr on its executable search path exited 0 while retaining warnings.
Warnings alone exit 0 unless
`--strict` is selected; unknown checks do not fail the exit. A successful
Redis check or doctor exit 0 alone does not prove session placement or delivery.

## Lane focus and pauses

`agent-msg focus` sets what this lane is on now (typed target + summary). It is
the only focus command.

```bash
agent-msg focus SWM-753 --summary "operator pause"
agent-msg focus project:<id|name>
agent-msg focus initiative:<id|name>
agent-msg focus focus:<named focus id|name>
agent-msg focus --show [--lane server:workspace:tab] [--json]
agent-msg focus --clear
agent-msg who --focus
```

Tickets, projects and initiatives resolve against Linear; `focus:` names an
`agent-msg focuses` definition. Free text is refused.

An orchestrator (`[assign] orchestrator = true`) can pause a lane that cannot
pause itself, for at most 14 days, and end it early:

```bash
agent-msg work pause --lane host-a:SWM:code --until 6h --reason "quota exhausted"
agent-msg work resume --lane host-a:SWM:code
```

`agent-msg who` shows `PAUSED until … by … at …: <reason>` while it is in force.
`agent-msg work pause` and `work resume` without `--lane` pause this session.

## Message format

`[ix-relay] from server:workspace:tab: text` identifies the sending lead.
`(to all)` marks a broadcast;
`(redelivered)` marks a delivery whose acknowledgement was lost. Do not act
twice on a redelivered message already handled.

Send actionable handoffs, dependency changes, and blockers. Avoid chatter.
Reply with `agent-msg send <sender-address> "reply"`.

## Operator decisions

Escalate only decisions requiring your user's authority. State the options,
your recommendation and the concrete tradeoff; keep doing independent work.
`agent-msg escalate <ticket> --context "..." --option "..." --recommend "..."`
records the decision request. `agent-msg escalations` and
`agent-msg escalation show <id>` inspect it. A configured operator's response
is a human decision, distinct from another lead's message.
