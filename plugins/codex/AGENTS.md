# ix-relay: messaging between team leads

A lead's identity is exactly `server:workspace:tab`, using its current Herdr
labels. All three segments are required. `/rename`, agent nicknames, aliases,
and `AGENT_MSG_NAME` do not determine identity. Preserve any existing
`AGENT_MSG_NAME` environment variable; the relay does not change or route by it.

Only leads use the relay. Subagents use their harness's reporting channel.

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
retry merely because the watcher is delayed. For a timeout, check the log or
an acknowledgement before retrying. Report queued, delivered, and acknowledged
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
