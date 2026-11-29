# ix-relay Claude Code plugin

The ix-relay Claude Code plugin is the hook set that connects a team lead's Claude Code session to the ix-relay bus. Messages from other leads appear in the session's context, and a pending message blocks the turn from ending until it is seen.

The plugin is for team leads. `agent-msg hook claude` stays silent for subagents, which it detects from `agent_id` in the hook input, and for any session without a verified Herdr location. A subagent session gains nothing from installing it.

## Install

1. Install `agent-msg` and put it on `PATH`:

   ```bash
   cargo install --git https://github.com/agent-ix/ix-relay agent-msg --locked
   ```

   From a checkout, use `cargo install --path crates/agent-msg --locked`.

2. Put the machine's bus URL in `~/.ix/relay/config.toml`. The file is machine-level, so every lead session on the machine uses it.

   ```toml
   url = "redis://<machine>:<password>@10.99.0.1:6380"
   machine = "<machine>"
   ```

   [Setup](../../docs/setup.md) explains how to get the URL, and [Configuration](../../docs/configuration.md) lists every key.

3. Allow the CLI to run without a permission prompt. Add this to the project's or the user's settings:

   ```json
   {
     "permissions": {
       "allow": ["Bash(agent-msg:*)"]
     }
   }
   ```

4. Install the plugin from the Agent IX marketplace:

   ```bash
   claude plugin marketplace add agent-ix/agent-plugins
   claude plugin install ix-relay@agent-ix
   ```

   For development, point a session at the plugin directory:

   ```bash
   claude --plugin-dir /path/to/ix-relay
   ```

A lead's address is its Herdr `server:workspace:tab`. Run `agent-msg whoami` to see it. `AGENT_MSG_NAME` is left unchanged and does not affect identity.

## Contents

- Hooks in `hooks/hooks.json`. `SessionStart`, `PostToolUse`, `UserPromptSubmit` and `Stop` each run `agent-msg hook claude`. `SessionStart` registers the lead from its verified Herdr location and delivers any backlog, with a 5 s timeout. `PostToolUse` and `UserPromptSubmit` deliver mid-turn messages from a cached session lookup, with a timeout of about 2 s. `Stop` blocks the turn from ending while a message is pending.
- `/msg` (`skills/msg/SKILL.md`) tells the lead what the bus is, how incoming `[ix-relay]` lines identify the sender, when to send, and the `agent-msg` commands.
- `/setup` (`skills/setup/SKILL.md`) walks through the WireGuard hub, joining a machine, the watcher and re-keying.
- `/join` (`skills/join/SKILL.md`) checks whether the machine is connected and whether the session has its intended address.
- `/doctor` (`skills/doctor/SKILL.md`) diagnoses identity, registration and delivery.

## Inbox socket delivery

The watcher posts mail to a lead's Claude Code inbox socket. This is the default. A session that has a socket is never typed into, and its hooks leave its mail for the watcher. A lead in bypass mode needs `crossSessionInbound: "accept"` in its user settings, which a plugin cannot set. [How it works](../../docs/how-it-works.md#delivery-through-the-claude-code-inbox-socket) describes the routes and the undocumented wire format.

## Lane activity collection

Enabling this plugin also installs local activity hooks for `UserPromptSubmit`,
`PreToolUse`, `PostToolUse`, `SubagentStop`, `Stop`, and `Notification`.
Each runs `ix-board lane-event emit` with the original hook JSON on stdin.
The command suppresses output and exits zero if `ix-board` is absent or fails.
Each hook has a two-second timeout, separate from the relay's message hooks.

Install `ix-board` with the `lane-event` and `lane-events` commands on `PATH`.
Before starting the agent, set `IX_LANE` to its full `server:workspace:tab` identity.
An inherited `IX_RELAY_IDENTITY` supplies the fallback; the emitter detects the host.
Without either identity binding, the emitter writes no event.

Claude Code plugin loading covers Linux, WSL, and macOS without merging activity
hooks into agent settings. Codex uses the matching activity entries in its
[`hooks.json`](../codex/hooks.json) for `UserPromptSubmit`, `PostToolUse`, and `Stop`.
Its collector also reads turn, tool, and token events from local rollout files.
A hook event with the same session ID must first bind that rollout to the lane.

Codex installations that load only `$CODEX_HOME/hooks.json`, and Claude sessions
that cannot load plugins, need a fallback settings merge.
`ix-board install-lane-hooks` is not available in the current CLI.
Any future fallback installer must default to dry-run, back up files, and merge idempotently.
The current Codex [installation steps](../codex/README.md#install) describe the
manual fallback. Review any settings merge before applying it.

Configure exactly one cadence job per host, running as the user whose HOME
contains the event spools and Codex sessions. Run this command once per minute:

```bash
ix-board lane-events collect --textfile /var/lib/node_exporter/textfile_collector/lane-events.prom
```

Use the host's writable node_exporter textfile directory for the destination.
The job reads `~/.ix/lane-events` and `~/.codex/sessions`, then checkpoints its offsets.
The collector accepts one spool root and one sessions root per pass.
It does not automatically discover isolated agent homes.
For a nondefault home, pass its actual roots with `--spool` and `--sessions`.
Do not schedule one collector per lane.
The plugin supplies hooks; the host operator configures this cadence job separately.

## Verify

```bash
agent-msg whoami   # this session's address
agent-msg who      # registered leads
agent-msg log      # recent bus history
```

If `who` lists the leads you expect and `log` shows your sends, the hooks reach the same Redis as the CLI.
