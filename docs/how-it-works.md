# How it works

This page describes how ix-relay resolves addresses, delivers messages to each kind of lead, and recovers from failures. The [README](../README.md) has the short version.

## Identity and enrollment

A lead's identity is the `server:workspace:tab` of its Herdr tab. The relay accepts it only when the harness session that is calling matches a live Herdr session in that tab. Names, nicknames, `/rename` titles, raw pane IDs and `AGENT_MSG_NAME` do not establish identity. `AGENT_MSG_NAME` is left unchanged in the environment and is ignored for routing.

Enrollment is automatic:

- The `SessionStart` hook registers the genuine session with its verified location.
- The owning machine's watcher observes live Herdr sessions and registers an absent recipient on first contact.
- `agent-msg whoami` prints the verified address, or `not a lead` for a session that cannot be verified.

A session queue belongs to the session. Renaming or moving a tab changes the address, and the session keeps its queue. A new session in a reused pane does not inherit the previous session's mail.

Interactive Codex leads in Herdr use the Rust `codex-herdr-launcher` with `--no-daemon` to preserve their genuine terminal context. Native messages reach those embedded servers through the shared durable queue. Herdr's `SessionStart` helper must run before the relay hook.

## Coordination events and fixed queues

The Claude and Codex lead hooks spool activity locally. The watcher resolves the session to a verified lane and publishes lifecycle changes. A dispatch or worker tool return prompts ix-board to check the native worker graph. It cannot establish a verdict, completion or ticket identity. Subagents never register on the relay.

Read `<prefix>coord-events` with Redis `XREAD`. Anchor at the latest ID before taking a snapshot, coalesce affected lanes and re-read current evidence. Reconcile periodically and on reconnect. Each stream ID identifies one observation. The stream retains at most 4,096 entries and expires after one day of inactivity. It carries no transcript, tool argument, branch, ticket description or message.

| Field | Meaning |
|---|---|
| `v`, `source` | `1`, `ix-relay` |
| `kind`, `subject` | `activity` with `session_start`, `session_end`, `prompt`, `blocked`, `idle`, `stop`, `worker_dispatch` or `worker_update`. A `scope` change uses `set`, `clear`, `move_from` or `move_to`. A `pause` uses `pause` or `resume`. A `program` uses `set` or `delete`. |
| `lane`, `program` | One full address or one program name. The other field is empty. |
| `revision` | Source revision when available, otherwise empty |
| `at_ms`, `observed_ms` | Capture and publication on the relay clock. A delayed spool entry retains its original capture time. |

For an approved queue, the orchestrator checks the planner's fixed list against current scope, capacity, process identity and readiness. It calls `Relay::spent_approvals` to skip consumed tickets, then `Relay::assign_approved` with the complete proposed scope, current lane revision, program document and verified recipient. Only an ordered append is valid. An independent ticket may pass a blocked predecessor. Removing an assigned ticket does not make it available again under that approval. Revoke the queue and use a fresh approval ID to authorize a replacement list.

Pass the unmodified `Relay::lane_scopes` snapshot used to expand ownership. The relay checks that the references of every lane still match, reserves the tickets, consumes them under that approval and updates the lane together. It publishes a scope change and sends no ordinary message. The [recovery service](configuration.md#roll-out-lead-recovery) rechecks the session and outstanding work before any reminder. Retry an uncertain append with the original scope revision and proposal. On conflict, refresh the evidence and recompute.

## Directory and address resolution

Each watcher publishes a complete observation of its own machine's Herdr tabs to Redis. The observation lists every verified lead binding, including the empty and ambiguous cases. A sender resolves an address from Redis alone and needs no SSH access or Herdr profile for the destination machine.

Publication follows these rules:

- A watcher takes an ordered Redis ticket before it reads Herdr, and publication accepts only the latest ticket, once. This fences competing readers and delayed publications.
- A successful publication holds a 90-second lease on the Redis clock. A watcher refreshes it about every 30 seconds.
- A failed or incomplete read cannot renew the lease and cannot publish absence.
- A replayed or delayed observation cannot restore a binding that a newer observation removed.

A send expands shortcuts with the sender's verified location, then reads the destination machine's snapshot:

| Snapshot state for the address | Result |
|---|---|
| Fresh, one session | The message is queued for that session. The enqueue checks the lease and fence again in the same atomic step. |
| Fresh, several sessions | The send is rejected. |
| Fresh, no session | One refresh is requested from the destination watcher. |
| Missing or expired | A refresh is requested through Redis. |

After a refresh request the sender waits up to 3 seconds for a newer snapshot on the local machine and up to 60 seconds on a remote machine. A machine with no live watcher produces a precise error and no enqueue. Local Herdr is a fallback for cold local recovery. The [directory state model](../spec/reviews/relay-directory-state-model.md) states these guarantees and their limits.

## Delivery by lead state

A Claude Code session that has an inbox socket gets its mail from `relay-watcher` through that socket in every state, and mail is never typed into its terminal. See [delivery through the Claude Code inbox socket](#delivery-through-the-claude-code-inbox-socket). A Codex session with the app-server available receives through its thread queue; see [delivery through the Codex app-server](#delivery-through-the-codex-app-server). The figure and table below describe a lead with no usable native route: opencode, a Claude Code session without an inbox socket, Codex when its app-server is unavailable, or any lead where an operator set `delivery = "herdr"`.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/delivery-dark.svg">
  <img alt="A send resolves a verified address and queues the recipient's session inbox. Claude sessions with an inbox socket receive mail through it at any activity level; hooks deliver for sessions without a socket while working or starting, and relay-watcher prompts only an idle session without a socket. Approval-held mail stays in flight until the receiver settles or exits." src="images/delivery-light.svg">
</picture>

| Lead state (no socket) | Delivered by |
|---|---|
| Working | `PostToolUse` hook mid-turn, or `Stop` hook, which blocks the turn from ending while mail is pending |
| Starting | `SessionStart` hook delivers the backlog |
| Idle or done | Codex uses the app-server queue once it can read the mail next; otherwise `relay-watcher` types the batch in with `herdr agent prompt` |
| Blocked on an approval or question dialog | The message stays queued, and the watcher shows one Herdr notification per blocked episode |

The `UserPromptSubmit` hook also delivers. It does not for a Codex prompt that the relay itself wrote.

### Hooks

`agent-msg hook claude` and `agent-msg hook codex` read the harness's hook JSON on stdin and print hook output. A hook always exits 0, so a fault never breaks a lead's turn. A malformed `config.toml` is reported on stderr by the hook, and every other command exits 1.

A hook works inside a time budget:

- A hook that gets no complete stdin payload gives up after about 300 ms of silence, or 900 ms in total while bytes keep arriving.
- When Redis is unreachable, `UserPromptSubmit` gives up within 300 ms. `PostToolUse` and `Stop` give up within 900 ms because they exist to deliver mail.
- A pop is issued only when twice the measured round trip plus 20 ms remains in the budget. Otherwise the hook skips the pop and records why.

A cached hook with an empty inbox costs 2 sequential Redis requests, and one that delivers a batch costs 4. Startup verifies the session through Herdr and registers the queue atomically.

Each failure a hook swallows appends one typed record to `spool/hook.jsonl` beside `config.toml`. A record holds a stage and a stable error code, and never message text. The file is capped at 256 KiB. The next hook that reaches Redis ships the records to the capped `health:hooks` stream by id and removes them from the file. `agent-msg doctor` and the metrics count each id once.

### The watcher

`relay-watcher` runs one process per machine. It blocks on the message log stream, so a send wakes it at once. It then reads the local leads that have mail and picks a route for each: the inbox socket, the terminal, or waiting.

A lead on a native route gets its batch submitted without reading or typing into its pane. A waiting lead has nothing popped. For a lead on the terminal route the watcher asks Herdr for its state:

- Idle or done: it pops the inbox and types the batch with `herdr agent prompt`. It rechecks `state_change_seq` and the route just before typing, so a lead that has just started a turn is left for its own hook, and a session that has just published a socket is not typed into.
- Working: it leaves the batch for the hook.
- Blocked: it leaves the batch queued and notifies once.
- No agent in the pane, or a Herdr error: it logs the condition and skips the lead.

A lead left for a hook or a dialog is looked at again every `interval_secs` (default 2 s). A backup sweep every 15 s covers every local lead, so a lost wake costs seconds. The watcher refreshes the directory and the registrations about every 30 s. It retries a failed Redis connection with exponential backoff from 1 s up to 30 s.

## Acknowledgement and redelivery

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/lifecycle-dark.svg">
  <img alt="A popped batch moves from the inbox to in flight under a lease of 20 s for a hook or 60 s for the watcher. An acknowledgement ends it. An expired lease returns the batch to the inbox, up to 3 times, and the next expiry moves it to the dead-letter list." src="images/lifecycle-light.svg">
</picture>

A pop moves a batch into the lead's in-flight record in the same Redis script, so a batch is never in two places. The hook acknowledges after its output is written and flushed. The watcher acknowledges a typed batch when `herdr agent prompt` reports success, a Claude socket batch when the transcript or a `delivered` receipt confirms it, and a Codex batch when it has left the thread queue for a turn. An assignment is acknowledged when the exact turn that holds it is found.

A batch that is not acknowledged returns to the front of the inbox, in order, when its lease expires on the Redis clock. The hook reaps its own lead's expired batches inside its pop. The watcher reaps every registered lead at start-up and on each sweep.

A crash between delivery and acknowledgement delivers the batch twice. The second delivery is signed `[ix-relay] from <sender> (redelivered): ...`, and the redelivery count travels with the stored entry. After the redelivery cap the next expiry moves the message to the dead-letter list, which keeps the newest 1,000.

A lead can hold at most 16 unacknowledged batches and 1 MiB of them. A pop that would exceed either takes nothing until a lease frees room. The hook records the refusal, and the watcher logs `in-flight cap reached` once per episode.

Every script checks the type of the keys it writes before its first write, and writes each move's destination before it deletes the source.

The opencode plugin delivers through `agent-msg inbox --json`, which pops without a lease. Its deliveries are at-most-once. A person's `agent-msg inbox` also pops without a lease.

## Stranded mail

A queue belongs to a session and an address names a tab. When a session ends or is replaced, mail sent to the address earlier waits in an inbox that nobody pops.

On each directory refresh the watcher looks at every local registration with queued mail whose pane no longer hosts its session:

- If exactly one other registration holds the same address and Herdr verifies its session in the pane, the queued mail moves to that registration, ahead of its own mail and in order. Each moved message says on its signed first line that it was sent to a prior session of the address, with the original time.
- If no registration holds the address and the stale registration is 24 hours old, the mail moves to the dead-letter list and the registration is pruned.
- If anything is uncertain, such as Herdr being silent, two registrations at the address or a pane that still hosts its session, nothing moves.

Every machine must run an `agent-msg` that accepts forwarded messages. An older one rejects them without showing them.

## Delivery through the Claude Code inbox socket

The watcher posts mail to the inbox socket that Claude Code binds for the lead's session. The batch arrives as Claude Code's own cross-session message, and no typed text or Stop-hook error label appears. This is the default and needs no setting.

A session that has a socket is delivered to only through it. If a post fails, is unconfirmed, is held for approval, is a duplicate, or the watcher restarts, the mail stays queued or in flight and is retried or dead-lettered with a reason. It is never typed into the terminal, and the session's hooks do not consume it.

Which route a Claude Code lead is on:

| What the session registry shows | Route |
|---|---|
| A live session with a usable socket | Socket |
| A live session older than 60 s whose record names no socket, with no socket file for its process | Terminal (typed through Herdr, hooks deliver) |
| Anything else: no session ID, no record, no live record, several processes, an unsupported version, an unusable or unpublished socket, a parked session, an unbound reply socket | Wait: nothing is popped or typed, and `doctor` shows the reason |

A session is parked when its process handed the terminal to a background job, for example after `/resume`. Its socket still accepts mail but nothing reads it, and its pane shows the other conversation. Mail waits until the operator explicitly runs `agent-msg register --claim <server:workspace:tab> --pane <pane-id>` from the live background session. The claim checks that session's own live socket and the named Herdr pane; the watcher does not infer window-to-job attachment.

`[watcher] delivery = "herdr"` switches sockets off for the whole machine. Every lead is then typed into, Claude Code sessions with a socket included. `agent-msg doctor` warns while it is set. Only set it deliberately.

How the socket path behaves:

- The watcher finds the socket by the lead's session ID in `~/.claude/sessions`, which it reads and never writes. It uses a record only when the process is alive with the recorded start time, reports `peerProtocol` 1 and runs Claude Code 2.1.224 or later.
- The watcher binds its own reply socket at `$XDG_RUNTIME_DIR/cc-socks/<pid>.sock` on Linux and `/tmp/cc-socks/<pid>.sock` on macOS.
- The Claude socket belongs to the session. A Codex session first tries the app-server queue described below; opencode goes straight to Herdr unless its own plugin receives the inbox.
- A hook of a session with a socket (`CLAUDE_CODE_MESSAGING_SOCKET`, or a registry record naming one) registers the lead and records activity, and leaves its mail for the watcher. While the watcher is stopped that mail stays queued.
- A refused connection, or a receipt of `refused` or `dropped`, puts the batch back to be posted again. If the receiver exits before the transcript confirms it, the batch is marked redelivered and returned to the inbox.
- A batch is acknowledged when its message ID appears at the end of the lead's transcript (`~/.claude/projects/.../<session>.jsonl`, read only). The watcher waits up to 3 s and posts only when the tick's 8 s socket budget covers the worst case of 7 s. A batch not yet consumed stays in flight and is not posted again. After 30 minutes it is noted and one notification is shown; it is kept. If the process it was posted to exits and the transcript does not show the message, the batch goes back to the inbox. A restarted watcher adopts open posts and reads each transcript from where the message was posted.
- Receipts are matched by exact status. `delivered` lets the transcript acknowledge the batch and `denied` dead-letters it. A live approval hold remains in flight and does not expire by age.
- While Claude Code holds a message behind an approval prompt, the watcher renews the batch's lease every tick. A live receiver keeps the batch queued regardless of age; after 30 minutes the watcher reports the still-held batch once. It settles only when the receiver answers or its process is verified gone.
- A decision about a batch is kept until its write to the bus succeeds. The write is retried with a growing wait from 5 s to 5 minutes, and five failures raise one notification.
- Mail that has waited 5 minutes because a socket could not take it raises one notification with the reason. Nothing is typed.
- If sockets cannot be used on a host (for example `XDG_RUNTIME_DIR` is not set on Linux), socket sessions wait and `doctor` warns with the reason.
- A Herdr whose output the watcher cannot read (a failed shape check) stops typing only. Socket sessions keep receiving, stay registered and keep their last verified address. Leads that are typed into keep their mail queued, `doctor` names them, and one notification names the field Herdr changed. A session that starts during the outage cannot enroll until Herdr is readable.
- Status files are in `~/.ix/relay/state/socket/`, created with mode 0700. Each file is created with mode 0600, and dead-letter reasons in it age out after 24 hours.

A Claude Code session in bypass mode holds every message from another session behind a Deny or Deliver prompt unless `crossSessionInbound: "accept"` is set in its user settings, `--settings` or managed settings. Plugins and project settings cannot set it, and the watcher never writes Claude Code files. For such a lead, the batch stays in flight until the receiver answers or its process is verified gone; no more mail is popped for that lead while it is held. After 30 minutes the operator gets one notification for the held batch and `doctor` warns. Set `crossSessionInbound` to `accept` for that lead.

## Delivery through the Codex app-server

When socket-first delivery is enabled, the watcher submits a Codex batch to the
app-server WebSocket at `$CODEX_HOME/app-server-control/app-server-control.sock`
(or `~/.codex/app-server-control/app-server-control.sock`). It uses
`thread/queue/add` with the session ID in the verified Herdr registration. The
app-server queue wakes an idle thread. Embedded `--no-daemon` servers consume the same durable queue without being
loaded in the shared daemon. The watcher never loads a duplicate thread.

Codex reads one queued item per finished turn, so mail queued for a working thread
could be read hours later. The watcher therefore keeps mail in the relay inbox until
the thread is not in a turn and holds no unread relay item. Age, checked-at time and
supersession are judged at that moment. An item that Codex accepts and does not read
within 10 seconds of a turn, or 60 seconds in any state, is removed with
`thread/queue/delete` and returns to the inbox. Relay items that an earlier watcher
left in the queue of the default Codex home are removed the same way, and each one is
first recorded in `codex-queue-pruned.jsonl` in the relay state directory. `relay-watcher codex-queue
list` shows what is queued, and `relay-watcher codex-queue prune` removes relay items
by age or because a later assignment replaced them.

One kind of message does not wait for the end of the turn: the lane's current
assignment order, written by `Relay::assign` and sent by the orchestrator of the
lane's program. The watcher decides this by the message's typed kind, not by its text.
A thread loaded in the daemon gets the order through `turn/steer`. An embedded thread
has no control socket, so the order is typed with `herdr agent prompt`, and only while
Herdr shows the registered session working and its input line is empty. A lane gets at
most one such order in 10 minutes, and only the newest. The watcher never interrupts a
turn.

An order counts as read when the thread's history shows it in a turn. A lost answer or a
slow Herdr therefore never leads to a second copy while the turn may still take the
first. An order that is not in any turn 45 seconds after its turn ended was lost, and
returns to the inbox. Until then newer mail and a newer order pass it.

Mail goes to the queue of the Codex home the lane registered. For a lane registered
without a home, the watcher reads the home of the lane's live Codex process; a process
without `CODEX_HOME` works in `~/.codex`. When that process cannot be verified, the mail
stays in the inbox.

The watcher shows one notification when the oldest message of a Codex lane is 5 minutes
old and unread, with the newest reason: a long turn, a daemon that does not answer or a
home that cannot be verified.

Use shared host tooling for boot supervision. Codex 0.174 bootstrap on macOS
returns PID-based management and can restart an existing daemon; it does not
establish reboot recovery.
The daemon must already be running. The watcher does not start, load, resume or
restart Codex threads. `CODEX_HOME` selects the socket location; otherwise the
watcher uses `~/.codex`.

Before submission, the watcher writes a private attempt record containing the
relay batch, verified session, Codex home and stable Codex client message ID. The ID is checked
against the thread queue and recent history. The record is removed after Redis
confirms acknowledgement. If the result is ambiguous, the watcher keeps the batch
in flight, renews its lease, holds newer batches for that lead and reconciles against
the queue and history of that home. A batch found in neither for 45 seconds returns to
the inbox marked as a redelivery. It never types an ambiguous batch through Herdr. An absent socket or explicit refusal before acceptance retains queued mail.
Apart from that assignment order, socket mode never types into a Codex terminal. An explicit `[watcher] delivery = "herdr"` disables both native socket
routes.

### Wire formats

The socket line, the receipts, `~/.claude/sessions/<pid>.json` and the transcript's `origin.msg_id` are Claude Code formats that are not documented and can change in any release. They are typed in `crates/claude-wire`, which does no I/O. Parsing is total, and each format has a drift signal:

- An unknown reply-socket line, a non-JSON line or an unknown receipt status is counted against the Claude Code version it came from, in hourly buckets that age out after 24 hours. `agent-msg doctor` shows a `socket_wire_drift` warning per version, with the last offending line's `type` and `action` cut to 64 characters.
- A transcript line that names a message ID without a structured `origin.msg_id` acknowledges the batch as received and unconfirmed, and `doctor` shows `socket_transcript_shape_unrecognised`.
- The fixtures in `crates/claude-wire/fixtures/` were captured on Claude Code 2.1.283. Each is marked `captured`, `captured-shape`, `derived-from-program-text` or `synthetic` in its `MANIFEST`. For each version, `doctor` reports whether the socket is working, in drift or only listed.

The inventory of external formats, their owners and their drift signals is in [section 15 of the specification](../spec/spec.md).

## Health reporting

`agent-msg doctor` is read-only, works with Redis down and finishes within 5 seconds. It reports Redis and its round trip, the watcher heartbeat of this machine and of every machine with a lead, the watcher's state file and service unit, hook failures, the Herdr version, registrations, dead letters, in-flight leases and inbox age. Each line has a stable code. A line that is not `ok` names a likely cause and a fix.

| Level | Meaning | Exit |
|---|---|---|
| `ok` | Healthy. | 0 |
| `warn` | Dead letters, a pane that Herdr dropped an hour ago, a watcher older than the heartbeat, an old Herdr with readable output, or mail waiting while the watcher is fresh. | 0, or 1 with `--strict` |
| `fail` | A machine with registered leads whose watcher ticked in the last 24 hours and now has no heartbeat, a fleet-wide burst of 50 or more hook failures in 15 minutes, one session failing repeatedly, or mail waiting under a wedged or missing watcher. | 1 |
| `unknown` | The check could not tell, such as an unreadable service manager. | 0 |

The watcher writes its heartbeat to `<prefix>health:watcher:<machine>` after every good tick, with an expiry of three sweep intervals and at least 30 seconds. A missing key means no watcher has ticked on that machine recently.

## Lane reports and the work dashboard

Leads can publish what they are working on. Every value is reported explicitly, and nothing is inferred from tickets or activity.

A scope is the work a program or lane covers: initiative, project and ticket refs plus an optional description. Set a scope only with `ix-board scope set` (no flag = your own lane; `--lane <addr>`; `--program <P>`). Read lanes' scopes with `agent-msg who --scope`.

| Command | Effect |
|---|---|
| `agent-msg who --scope [--stale-after 12h] [--json]` | Show every lane's scope (its initiative, project and ticket refs and description), who set it and when, or an unset state. A scope older than the threshold (default `7d`) is marked stale and stays visible. `--json` prints every stored scope by lane. The threshold is an integer with one suffix: `s`, `m`, `h` or `d`. |
| `agent-msg server-capacity set <server> --cores N --ram-gib N [--max-agents N] [--owner-rule <text>]` | Record operator-entered capacity for a server. RAM is stored in MiB, and `--owner-rule` can repeat. |
| `agent-msg server-capacity clear <server>` | Remove that server's capacity record. |
| `agent-msg who --servers` | Group leads by server with the recorded capacity, or an unset state. |
| `agent-msg status-request all` or `<address>,<address>` | Ask selected leads for the fixed program-review status form. Prints a request ID. |
| `agent-msg status-reply <id> --state active\|idle\|blocked --spare-coder-slots N` | A lead's structured reply. `--ticket`, `--pull-request`, `--blocker-ticket` and `--owner-decision` can repeat. |
| `agent-msg status-replies <id>` | JSON of the replies and the leads that have not replied. |

`agent-msg work` reports a lead's agent assignments and pauses for `team-leader-dashboard`. The dashboard scope comes from the lane's scope; a lane without one monitors the whole team.

```bash
agent-msg work agent <id> --ticket <ticket> --role reviewer --status running
agent-msg work pause
agent-msg work resume
```

An operator pauses another lane that cannot pause itself, quota-exhausted or gone, and can end the pause early. `--until` is an RFC 3339 time or a duration such as `6h`, at most 14 days away. The pause ends by itself at that time. The relay clock sets the end and the time it was set, and refuses a pause of the writer's own lane. `agent-msg who`, the `pauses` list of `agent-msg who --json` (`{lane, until_ms, reason, by, at_ms}`, also for gone lanes) and the `paused` field of `agent-msg work snapshot` show it with who set it and when.

```bash
agent-msg work pause --lane <server:workspace:tab> --until 6h --reason "quota exhausted"
agent-msg work resume --lane <server:workspace:tab>
```

`agent-msg work agent` reads Linear before it writes. The 120 seconds start once the credentials are ready. A wait for the keychain is not counted. The read finishes within that time. It uses a snapshot at most five minutes old. If a refresh fails or times out, the command exits with that error. It writes no report and does not fall back to an older snapshot.

`team-leader-dashboard --lead <address>` monitors one lead session. It reads Herdr, Linear and the lead's work reports. Linear accepts an approved saved credential or the `LINEAR_API_KEY` override. `--session <native-session-id>` refuses an unexpected occupant at startup. The monitor keeps the original session and process binding, so restart it to follow a replacement.

The dashboard has six views: Tickets, Agents, Scope, Status, Health and Retro. Press `v` to open the view selector. Press F1 or `?` for help that lists every key. Press `t`, `a` or `p` for Tickets, Agents or Scope. Scroll with the arrows or `j` and `k`. Open details with `d` or Enter. Force a Linear refresh with `r`. Show source timestamps with `s`. Quit with `q`. Linear refreshes every 30 minutes. Herdr and the reports refresh every minute. Native internal subagents appear only when the lead reports them. Scope counts are limited to the reported scope, and overlapping initiative and project counts must not be added.

Department monitoring also starts with `--team <team>`, repeatable `--project <project-id>` or `--report <path>`. These inputs open Status without a native session. The department keys are `1` for Status, `2` for Health and `3` for Retro. Health shows severity and completeness separately; details carry evidence and configured owner actions. See [Monitor a department](department-monitor.md) for startup and saved reports.
