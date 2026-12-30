# ix-relay

ix-relay is a message bus that lets AI coding-agent team leads on different machines message each other.

Each lead runs in a Herdr tab under Claude Code, Codex or opencode. On every machine, `agent-msg` sends and reads messages, and `relay-watcher` delivers queued messages: to Claude Code through its inbox socket, to Codex through the app-server queue when available, and to other leads through Herdr. The queues, the address directory and an escalation inbox for decisions that need a human live in one Redis, relay-redis, on a hub machine that every other machine reaches over WireGuard. Only leads use the bus; subagents report through their harness.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/topology-dark.svg">
  <img alt="Team leads run in Herdr tabs on each machine. On every machine, agent-msg and relay-watcher connect over WireGuard to relay-redis on the hub, which holds the inbox queues, the address directory and the escalations." src="docs/images/topology-light.svg">
</picture>

> **Status: public prerelease.** Commands, the Redis key layout and the plugins are
> still changing. Expect breaking changes.

## Addressing

A lead is identified by its `server:workspace:tab`, using the current Herdr labels. All three parts are required in a full address. The relay discovers and enrolls the live lead behind an address, so a sender needs no registration step first.

| Form | Meaning |
|---|---|
| `server:workspace:tab` | the lead in that tab on that server |
| `:workspace:tab` | the same, on the sender's server |
| `:tab` | the same, in the sender's server and workspace |
| `all` | every registered lead except the sender |

Matching ignores case. Quote an address that contains spaces. Renames and moves change the address, and the session keeps its queue. Nicknames, bare names, raw pane IDs and `AGENT_MSG_NAME` do not route messages. Two live sessions in one tab are rejected.

## How a message is delivered

`agent-msg send` looks the address up in the directory in Redis, then queues the message in the recipient's inbox. How it reaches the lead depends on what the lead is doing.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/delivery-dark.svg">
  <img alt="A send looks up the recipient in the directory and queues the message in the recipient's inbox. A working lead gets it from a hook, a starting lead from the SessionStart hook, an idle lead from relay-watcher, and a blocked lead keeps it queued while the operator is notified once." src="docs/images/delivery-light.svg">
</picture>

A Claude Code session with an inbox socket gets its mail through that socket and is never typed into; the figure shows a lead without one.

A managed OpenShell Codex lead registers the six-field handle from `aidlc lead spawn` with `agent-msg register --kind openshell-codex --openshell-handle HANDLE.json`. Its `lane` is the relay address; the relay stores the gateway, workspace, sandbox name and ID, and thread ID as the native delivery target. The watcher checks the saved sandbox identity before resuming that Codex thread. A missing or replaced sandbox is reported as undeliverable and is never sent through Herdr. After stopping a disposable run, retire only its exact owner-only handle with `agent-msg unregister --openshell-handle HANDLE.json`; the command reads back the exact provider identity first, settles queued mail as undeliverable, and settles in-flight mail only after the sandbox is stopped, deleted or absent. An active sandbox with in-flight mail is refused. Its directory entry is removed and the lane stays retired.

A send prints the recipient's state after `queued for`, for example `queued for hub:team:code (watcher heartbeat from hub (last tick 3s ago), 1 waiting)`. [How it works](docs/how-it-works.md) describes the directory leases, enrollment and the hooks.

### Ticket handoffs

In a protected managed launch, use `agent-msg send --managed-handoff-socket PATH
--expect-ticket TEAM-123 server:workspace:tab "handoff details"`. The controller
broker executes the request after authenticating the invocation from the lane
that owns the explicit ticket reservation. The CLI reads the resulting receipt.
The queued message and its receipt identify the exact recipient session. The
planner's authorized scope transfer must take effect before the recipient's
transport can deliver the handoff. A claim before transfer leaves it pending.
Look up the delivery in `agent-msg log --json --receipts` and submit an acceptance
with `agent-msg acted --managed-handoff-socket PATH --expect-ticket TEAM-123
--delivery-id EVENT_ID` through the exact receiving session's protected broker.

For a controller that issues schema-4 handoff grants, pass
`--managed-handoff-grant-socket PATH` on Send or Acted. The client checks the
controller's challenge against the exact command arguments and verifies the
retained result from relay. If the controller's result is uncertain, the client
can read back the original grant without submitting another write.

The acceptance records the matching send, delivery, scope revisions and
recipient action in the receipt stream. Codex app-server queue admission and
unconfirmed socket delivery do not qualify. If scope is lost during an already
claimed transport, settlement keeps the attempt unresolved for lease recovery.
On an uncertain enqueue, inspect the original receipts before sending again.

Managed launches can configure `agent-msg hook <codex|claude>
--managed-native-socket PATH` in their per-session hook settings. The existing
hook forwards exact native identities to the controller for SessionStart,
SubagentStart and fresh Stop observations. The controller must expose an
owner-only socket, authenticate the hook client across the managed workload
boundary and issue a one-use challenge for the current assignment. It checks
the reply against current controller and native evidence before accepting it.
Child receipts identify the parent session and the harness's exact agent ID,
including when Codex sends a child `Stop` with `agent_id`.

A managed launcher handling Stop or SubagentStop uses
`agent-msg hook <codex|claude> --managed-native-socket PATH --managed-native-evidence-only`
with the original native event on stdin followed by EOF. The input must contain
one JSON object within the hook's size and time limits. This mode sends only the authenticated
placement receipt through the protected socket. It leaves activity, registration,
bootstrap and mailbox processing to the ordinary hook. When the socket send
succeeds, the launcher gets the single stdout line
`{"schema":1,"status":"live_placement_sent"}` followed by EOF and exit status zero.
Failure exits nonzero. The completion line confirms the send, while the controller
still verifies the receipt and the current assignment before accepting it.

## Delivery guarantees

Delivery is at-least-once. A pop moves a batch into the lead's in-flight record under a lease. The recipient acknowledges the batch after it is written to the harness. A batch that is not acknowledged returns to the front of the inbox when its lease expires, and its signature line says `(redelivered)`.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/lifecycle-dark.svg">
  <img alt="A popped batch moves from the inbox to in flight under a lease of 20 s for a hook or 60 s for the watcher. An acknowledgement ends it. An expired lease returns the batch to the inbox, up to 3 times, and the next expiry moves it to the dead-letter list." src="docs/images/lifecycle-light.svg">
</picture>

| Limit | Value |
|---|---|
| Hook lease | 20 s |
| Watcher lease | 60 s |
| Redeliveries before a dead letter | 3 |
| Unacknowledged batches per lead | 16 |
| Unacknowledged bytes per lead | 1 MiB |
| Dead letters kept per lead | 1,000, newest first |
| Message size | 4 KiB |

`agent-msg inbox --dead` lists dead letters, and `agent-msg inbox --in-flight` lists every lead that has in-flight batches or dead letters.

## Install

Build both binaries with the repository's Rust 1.100.0 toolchain and put them
on `PATH`. The workspace minimum supported Rust version remains 1.98.1.

```bash
cargo +1.100.0 install --git https://github.com/agent-ix/ix-relay agent-msg --locked
cargo +1.100.0 install --git https://github.com/agent-ix/ix-relay relay-watcher --locked
```

Install the plugin in each lead's harness:

```bash
# Claude Code
claude plugin marketplace add agent-ix/agent-plugins
claude plugin install ix-relay@agent-ix
```

The [Codex plugin](plugins/codex/README.md) and the [opencode plugin](plugins/opencode/README.md) have their own steps. A machine also needs a WireGuard tunnel to the hub, a bus URL in `~/.ix/relay/config.toml`, and a running watcher. [Setup](docs/setup.md) covers the hub, adding a machine and checking health.

## Usage

```bash
agent-msg whoami                         # this session's verified address
agent-msg send :workspace:tab "text"     # send to one lead
agent-msg send all "text"                # send to every other lead
agent-msg inbox                          # print and remove pending messages
agent-msg who                            # registered leads
agent-msg find [query]                   # live leads by address, label or session
agent-msg log --since 1h                 # message history
agent-msg doctor                         # read-only health check; exits 1 on a failure
```

A lead escalates a decision that only the operator can make, then keeps working:

```bash
agent-msg escalate <ticket> --context "<what needs deciding>" \
  --option "<choice>" --option "<choice>" --recommend "<choice>"
agent-msg escalations --status waiting
agent-msg investigate <id>
agent-msg resolve <id> "<decision>"
```

[Escalations](docs/escalations.md) describes the full flow and the `relay-tui` inbox. The [CLI reference](docs/cli-reference.md) lists every command and flag, including lane scopes, server capacity, program-review status requests and the work report.

## Components

| Component | Description |
|---|---|
| `crates/agent-msg` | The `agent-msg` CLI and the Claude and Codex hook handler. |
| `crates/relay-watcher` | One process per machine. Delivers to idle leads, publishes the directory and pushes OTLP metrics. |
| `crates/relay-tui` | `relay-tui`, the escalation inbox, and `team-leader-dashboard`, the scoped department and lead monitor. |
| `crates/relay-core` | Redis store, message, registration, directory and escalation types. |
| `crates/relay-ops` | Operations shared by the binaries: enrollment, escalation, Herdr checks and Linear posting. |
| `crates/claude-wire` | Typed Claude Code cross-session wire formats, with drift detection and no I/O. |
| `crates/herdr-cli` | Shared Herdr process and JSON plumbing. |
| `crates/relay-tools` | Operator tools: `check-test-matrix`, `archive-relay-namespace`, `codex-herdr-launcher` and `capture-codex-session-start`. |
| `plugins/claude`, `plugins/codex`, `plugins/opencode` | Harness plugins and lead guidance. |
| `helm/` | The relay-redis chart and the `agent-spend-dashboard` chart. |
| `deploy/` | systemd and launchd units for `relay-watcher` and the Redis forwarder. |
| `scripts/relay-admin` | Hub administration: WireGuard, peers and Redis users. |

## Documentation

- [How it works](docs/how-it-works.md): directory leases, enrollment, hooks, the watcher and stranded mail.
- [Setup](docs/setup.md): the hub, adding a machine, the watcher and health checks.
- [Configuration](docs/configuration.md): `config.toml`, environment variables and state files.
- [Escalations](docs/escalations.md): filing, investigating and resolving.
- [Observability](docs/observability.md): OTLP metrics and the agent-spend dashboard.
- [CLI reference](docs/cli-reference.md): every command and flag.
- [Requirements](spec/spec.md) and the [directory state model](spec/reviews/relay-directory-state-model.md).
- [Release notes](CHANGELOG.md).

## Contributing

Build and test with `make test`. `make test-redis` runs every test against a throwaway `redis:7` container and needs Docker. `make ci` runs every gate: formatting, clippy, tests, `cargo deny`, the unsafe-comment audit, docs and the spec matrix check.

Regenerate the figures with `make figures`, and confirm they are current with `make figures-check`. Both run `ixd build docs/images/figures.json --out docs/images` (install with `cargo install --git https://github.com/agent-ix/ix-diagrams ix-diagrams`).

## License

AGPL-3.0-or-later. See [LICENSE](LICENSE).
