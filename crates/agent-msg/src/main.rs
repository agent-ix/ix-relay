//! `agent-msg`: how team leads talk to each other over the ix-relay bus.
//!
//! One binary serves agents typing commands and the hooks their harness runs.
//! It connects to Redis at a URL (relay-redis on hub over WireGuard, set per
//! machine; README.md "Transport"), signs as `AGENT_MSG_NAME`, and keys are prefixed with a Redis key
//! prefix. The URL, prefix, machine name and human inbox name come from
//! `~/.ix/relay/config.toml` via [`relay_core::config`] (AGE-2017) — flag
//! beats env beats the config file beats the compiled-in default.
//! `AGENT_MSG_NAME` stays env-only: one machine can run several leads, so it
//! can't live in the machine-level config file.

mod activity;
mod activity_state;
mod budget;
mod claude_inbox;
#[cfg(test)]
mod command_contract_tests;
mod doctor;
mod find;
mod hook;
mod hook_run;
mod identity;
mod inbox_report;
mod json;
mod managed_native;
#[cfg(test)]
mod program_command_tests;
mod render;
mod report;
mod retry;
mod send_body;
mod send_result;
mod send_state;
mod since;
mod spool;
mod status_request;
mod stdin;
mod work;

use std::{
    io::{self, IsTerminal, Read, Write},
    num::NonZeroUsize,
    path::PathBuf,
    process::{Command, ExitCode},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use clap::{Parser, Subcommand, ValueEnum};
use ix_trace_rs::implements;
use relay_core::{
    AddressBook, AgentName, EscalationStatus, MachineName, Message, PaneId, Registration, Relay,
};
use relay_ops::{
    clock,
    escalate::{self, EscalateArgs},
    herdr::RealHerdr,
    linear::RealLinear,
};

use crate::{
    budget::SystemClock,
    hook_run::{HookCtx, RelayBus},
    inbox_report::InboxReport,
    since::Since,
    spool::{ErrorKind, Spool, Stage},
};

/// Connect/read/write timeout for commands an agent runs.
const CLI_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Parser)]
#[command(
    name = "agent-msg",
    version,
    about = "Send and read messages between team leads."
)]
struct Cli {
    /// Redis URL of the bus. Defaults come from `~/.ix/relay/config.toml`,
    /// then `IX_RELAY_URL`, then `redis://127.0.0.1:6379`.
    #[arg(long, global = true)]
    url: Option<String>,
    /// Redis key prefix. Lets tests (and, in principle, separate buses) share one
    /// Redis without colliding. Defaults come from `~/.ix/relay/config.toml`,
    /// then `IX_RELAY_PREFIX`, then [`relay_core::DEFAULT_PREFIX`].
    #[arg(long, global = true)]
    prefix: Option<String>,
    /// The human inbox `escalate`/`resolve` notify/sign as. Defaults come
    /// from `~/.ix/relay/config.toml`'s `human` key, then `IX_RELAY_HUMAN`,
    /// then `operator`.
    #[arg(long, global = true)]
    human: Option<String>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Report agent assignments and pauses for the dashboard; pause another lane as operator.
    Work(work::WorkArgs),
    /// Send a message to one lead, or to `all`.
    Send {
        /// Full server:workspace:tab, :workspace:tab, :tab, or all.
        /// The relay discovers and enrolls the live Herdr lead automatically.
        to: String,
        /// Message words, or - to read stdin. Prefer --file for literal Markdown.
        #[arg(required_unless_present = "file", num_args = 1.., conflicts_with = "file")]
        text: Vec<String>,
        /// Read a UTF-8 body literally (recommended); - reads stdin.
        /// For stdin use a quoted heredoc delimiter to prevent shell expansion.
        #[arg(long, value_name = "PATH", conflicts_with = "text")]
        file: Option<PathBuf>,
        /// Ordinary-mail validity from Relay admission (positive ms, s, m or h).
        #[arg(long, default_value = "12h", conflicts_with = "expect_ticket")]
        valid_for: relay_core::validity::ValidFor,
        /// Stable key for retrying the same send after an uncertain reply.
        /// A reused key names the original atomic enqueue.
        #[arg(long, value_name = "KEY", conflicts_with = "expect_ticket")]
        idempotency_key: Option<String>,
        /// Bind this handoff to an exact ticket in the verified sender's scope.
        #[arg(long, value_name = "TICKET", requires = "handoff_socket")]
        expect_ticket: Option<String>,
        /// Per-invocation protected controller endpoint for the scoped handoff.
        #[arg(long, requires = "expect_ticket", group = "handoff_socket")]
        managed_handoff_socket: Option<PathBuf>,
        /// Per-invocation protected controller endpoint for a schema-4 grant.
        #[arg(
            long,
            requires = "expect_ticket",
            group = "handoff_socket",
            conflicts_with = "managed_handoff_socket"
        )]
        managed_handoff_grant_socket: Option<PathBuf>,
    },
    /// Record this native recipient's explicit acceptance of a delivered handoff.
    Acted {
        /// Exact Delivered receipt event ID from the receipt log.
        #[arg(long, value_name = "EVENT_ID")]
        delivery_id: String,
        /// Exact tracker ticket for the delivered handoff.
        #[arg(long, value_name = "TICKET")]
        expect_ticket: String,
        /// Per-invocation protected controller endpoint for acceptance.
        #[arg(long, required_unless_present = "managed_handoff_grant_socket")]
        managed_handoff_socket: Option<PathBuf>,
        /// Per-invocation protected controller endpoint for a schema-4 grant.
        #[arg(long, conflicts_with = "managed_handoff_socket")]
        managed_handoff_grant_socket: Option<PathBuf>,
    },
    /// Request one ordinary replay of a retained message that you originally sent.
    /// Managed and possibly delivered messages are never replayed by this command.
    Replay {
        /// Exact original Relay message ID printed when the message was queued.
        original_id: String,
    },
    /// Read pending messages; without `--peek`, remove them from the inbox.
    Inbox {
        /// Maximum messages to read; ordinary inbox removes them, while `--peek` leaves them queued.
        #[arg(long, default_value = "50")]
        max: NonZeroUsize,
        /// Print `{"messages": [...], "rejected": [...]}` instead of plain
        /// text, for callers that parse the output (e.g. the opencode
        /// plugin). Still pops unless `--peek` is set.
        #[arg(long, conflicts_with = "count")]
        json: bool,
        /// Print the number of pending messages without removing anything,
        /// so a caller can decide whether it's worth starting a turn to read
        /// them (the opencode plugin's idle path does this).
        #[arg(long)]
        count: bool,
        /// Read and display pending messages without removing them.
        #[arg(long, conflicts_with_all = ["count", "dead", "in_flight"])]
        peek: bool,
        /// Peek at a lead's queue by its full verified server:workspace:tab address.
        #[arg(long = "as", value_name = "ADDRESS", requires = "peek")]
        as_address: Option<relay_core::Address>,
        /// Print your dead letters (messages whose redeliveries ran out)
        /// instead of popping, oldest first, and leave them where they are.
        #[arg(long, conflicts_with_all = ["count", "json"])]
        dead: bool,
        /// Print, for every lead that has some, how many messages are in flight
        /// (popped, not yet acknowledged) and how many are dead letters, found by
        /// scanning the keys: it lists leads that were pruned or renamed too, whose
        /// stranded batches nothing else shows. Looks at no more than 1,000 keys of
        /// each kind and says when it stopped there. Changes nothing.
        #[arg(long, conflicts_with_all = ["count", "json", "dead"])]
        in_flight: bool,
    },
    /// List registered leads.
    Who {
        /// Emit stored registration evidence, including unverified locations, without mutation.
        #[arg(long, conflicts_with = "servers")]
        json: bool,
        /// Show each lane's scope (set with `ix-board scope set`) and its age; with `--json`,
        /// print every stored lane scope by lane.
        #[arg(long, conflicts_with = "servers")]
        scope: bool,
        /// Group registered lanes by server and show operator-set capacity.
        #[arg(long, conflicts_with = "scope")]
        servers: bool,
        /// Mark a scope older than this age as stale (for example `7d` or `12h`).
        #[arg(long, default_value = "7d", requires = "scope")]
        stale_after: Since,
    },
    /// Manage operator-entered build-server capacity.
    ServerCapacity {
        #[command(subcommand)]
        cmd: ServerCapacityCmd,
    },
    /// Ask selected registered lanes for the fixed program-review status form.
    StatusRequest {
        /// `all`, or comma-separated full lane addresses.
        lanes: String,
    },
    /// Submit one structured response to a status request.
    StatusReply(status_request::StatusReplyArgs),
    /// Return structured replies and lanes that have not responded yet.
    StatusReplies {
        /// Request ID from `status-request`.
        request_id: String,
    },
    /// Read content-free delivery states, age and current destination availability.
    DeliveryStatus {
        /// Verified server:workspace:tab address.
        address: relay_core::Address,
        /// Original message identity, including when its old session has left.
        #[arg(long)]
        message_id: Option<String>,
        /// Emit a structured status report.
        #[arg(long)]
        json: bool,
    },
    /// Look up a live lead by address, workspace/tab label, session name,
    /// pane id or `server:workspace[:tab[:pane]]` address, joining the bus registry
    /// against live herdr state on this machine and every saved one.
    /// Ends with the address(es) to use with `send`. Not needed
    /// before `send`: `send` resolves an address itself.
    Find {
        /// Case-insensitive substring to match; omit to list everyone.
        query: Option<String>,
        /// Print one JSON object per matching row instead of plain text.
        #[arg(long)]
        json: bool,
    },
    /// Check the relay's health: Redis, this machine's watcher, hook failures,
    /// herdr, registrations, queue depth and the watcher's unit. Read-only; works
    /// with Redis down. Exits 1 if anything is wrong.
    Doctor {
        /// Print one JSON object `{"ok": ..., "checks": [...]}` instead of text.
        /// Each check has a stable `code`.
        #[arg(long)]
        json: bool,
        /// Exit 1 on a warning too (the default fails only on a failure).
        #[arg(long)]
        strict: bool,
    },
    /// Show recent message history.
    Log {
        /// How far back, e.g. 30m, 1h, 2d.
        #[arg(long, default_value = "1h")]
        since: Since,
        /// Most messages to show.
        #[arg(long, default_value_t = 100)]
        max: usize,
        /// Emit structured message history or receipt evidence.
        #[arg(long)]
        json: bool,
        /// Read content-free lifecycle receipts instead of message bodies.
        #[arg(long, requires = "json")]
        receipts: bool,
        /// Inclusive Unix-millisecond interval start for receipt export.
        #[arg(long, requires = "receipts")]
        since_ms: Option<i64>,
        /// Inclusive Unix-millisecond interval end for receipt export.
        #[arg(long, requires = "receipts")]
        until_ms: Option<i64>,
        /// Continue after the ordering cursor returned by the preceding page.
        #[arg(long, requires = "receipts")]
        after: Option<String>,
    },
    /// Read the versioned native Fleet receipt for one exact original and claim.
    FleetReceipt {
        #[arg(long)]
        recipient: relay_core::AgentName,
        #[arg(long)]
        original: String,
        #[arg(long)]
        attempt: String,
    },
    /// Register yourself by hand. Hooks do this on session start.
    Register {
        /// Harness kind.
        #[arg(long, default_value = "manual")]
        kind: String,
        /// Explicitly claim a full server:workspace:tab address for this live Claude socket.
        #[arg(long, requires = "pane")]
        claim: Option<String>,
        /// Herdr pane id named by the operator (for example w1:p1).
        #[arg(long, requires = "claim")]
        pane: Option<String>,
        /// Register the OpenShell recipient named by an `aidlc lead spawn` handle file.
        #[arg(long)]
        openshell_handle: Option<PathBuf>,
        /// Launch manifest used to validate the handle and derive approved fixture exec values.
        #[arg(long, requires = "openshell_handle")]
        openshell_launch_manifest: Option<PathBuf>,
    },
    /// Retire the exact disposable OpenShell registration named by its owner-only spawn handle.
    Unregister {
        /// Handle file written for this one OpenShell run.
        #[arg(long, value_name = "PATH")]
        openshell_handle: PathBuf,
    },
    /// Print this session's verified server:workspace:tab identity.
    /// An unverified session prints not a lead; aliases never supply identity.
    Whoami {
        /// Print the canonical address and location source, or {"lead":false}.
        #[arg(long)]
        json: bool,
    },
    /// Hook handler: reads hook JSON on stdin, prints hook output. Never fails the hook.
    Hook {
        /// Which harness is calling.
        kind: HookKind,
        /// Owner-only controller socket configured by a managed launch.
        #[arg(long)]
        managed_native_socket: Option<PathBuf>,
        /// Answer a managed Stop placement challenge without running mail or startup hooks.
        #[arg(long, requires = "managed_native_socket")]
        managed_native_evidence_only: bool,
        /// Register a managed SessionStart without consuming inbox mail.
        #[arg(
            long,
            requires = "managed_native_socket",
            conflicts_with = "managed_native_evidence_only"
        )]
        managed_native_start_only: bool,
    },
    /// File an escalation: a decision only the operator can make. Prints its id.
    Escalate {
        /// The Linear ticket this decision belongs to, e.g. `ENG-123`.
        ticket: String,
        /// What needs deciding.
        #[arg(long)]
        context: String,
        /// A choice the operator could make. Repeatable.
        #[arg(long = "option")]
        option: Vec<String>,
        /// Your own recommendation.
        #[arg(long)]
        recommend: String,
    },
    /// List escalations.
    Escalations {
        /// Only escalations in this state. Defaults to every state.
        #[arg(long)]
        status: Option<StatusArg>,
    },
    /// Open a Claude Code session on an escalation's lead's machine, in its
    /// cwd, to look into it.
    Investigate {
        /// The escalation id, e.g. `e7`.
        id: relay_core::EscalationId,
        /// Start a fresh session with a brief prompt instead of forking the
        /// lead's own. The full context, options and recommendation are read
        /// with `agent-msg escalation show <id>` from inside that session —
        /// never typed into it directly.
        #[arg(long)]
        fresh: bool,
    },
    /// Record a decision, tell the lead, and post it to the ticket.
    Resolve {
        /// The escalation id, e.g. `e7`.
        id: relay_core::EscalationId,
        /// The decision.
        decision: String,
    },
    /// Read or act on one escalation's full detail.
    Escalation {
        #[command(subcommand)]
        cmd: EscalationCmd,
    },
}

/// `agent-msg escalation <cmd>`.
#[derive(Subcommand)]
enum EscalationCmd {
    /// Print one escalation's full detail: ticket, lead, machine, cwd, kind,
    /// status, context, options and recommendation. This is what
    /// `investigate --fresh`'s prompt points a fresh session at, rather than
    /// embedding that text directly (see `escalate.rs`'s module doc comment).
    Show {
        /// The escalation id, e.g. `e7`.
        id: relay_core::EscalationId,
    },
    /// Retry posting a resolved escalation's decision to its Linear ticket —
    /// for when `resolve`'s own attempt failed.
    PostLinear {
        /// The escalation id, e.g. `e7`.
        id: relay_core::EscalationId,
    },
}

#[derive(Subcommand)]
enum ServerCapacityCmd {
    /// Record explicit capacity for one server.
    Set {
        /// Relay server name, such as the machine name in `agent-msg who`.
        server: String,
        /// Cores allocated to agent work.
        #[arg(long)]
        cores: u32,
        /// RAM in GiB.
        #[arg(long)]
        ram_gib: u32,
        /// Optional maximum number of agents.
        #[arg(long)]
        max_agents: Option<u32>,
        /// Operator-entered constraints, such as `Kani team only`.
        #[arg(long = "owner-rule")]
        owner_rules: Vec<String>,
    },
    /// Remove explicit capacity for one server.
    Clear {
        /// Relay server name.
        server: String,
    },
}

/// `--status` for `escalations`: [`EscalationStatus`] plus `all` (the default).
#[derive(Clone, Copy, ValueEnum)]
enum StatusArg {
    /// Filed; nobody has started looking at it yet.
    Waiting,
    /// Someone has a session open on it.
    Investigating,
    /// A decision was recorded.
    Resolved,
}

impl From<StatusArg> for EscalationStatus {
    fn from(s: StatusArg) -> Self {
        match s {
            StatusArg::Waiting => Self::Waiting,
            StatusArg::Investigating => Self::Investigating,
            StatusArg::Resolved => Self::Resolved,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum HookKind {
    Claude,
    Codex,
}

#[implements("FR-039-AC-5")]
fn main() -> ExitCode {
    // An ordinary hook must never fail an agent's turn with a nonzero exit, not even on a
    // bad `--as`/`AGENT_MSG_NAME` or an argv clap can't parse at all: Claude Code
    // treats exit 2 as a blocking error. `argv[1] == "hook"` is checked before
    // `Cli::parse` (which errors, and by default exits 2) runs.
    let is_hook = std::env::args().nth(1).as_deref() == Some("hook");
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(e) => {
            if is_hook {
                if std::env::args_os().any(|arg| {
                    arg.to_str().is_some_and(|arg| {
                        arg == "--managed-native-evidence-only"
                            || arg.starts_with("--managed-native-evidence-only=")
                    })
                }) {
                    report::line(format_args!("agent-msg managed evidence hook: {e}"));
                    return ExitCode::FAILURE;
                }
                hook_run::record_early(
                    Spool::in_config_dir().as_ref(),
                    &SystemClock::start(),
                    Stage::Args,
                    ErrorKind::Args,
                );
                report::line(format_args!("agent-msg hook: {e}"));
                return ExitCode::SUCCESS;
            }
            e.exit();
        }
    };

    if let Cmd::Hook {
        kind,
        ref managed_native_socket,
        managed_native_evidence_only,
        managed_native_start_only,
    } = cli.cmd
    {
        // Hooks outside Herdr are not lead hooks. Identity is established from
        // the genuine session association after the machine config is loaded.
        if std::env::var("HERDR_ENV").as_deref() != Ok("1") {
            return if managed_native_evidence_only {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            };
        }
        let clock = SystemClock::start();
        let spool = (!managed_native_evidence_only)
            .then(Spool::in_config_dir)
            .flatten();
        // ~/.ix/relay/config.toml (AGE-2017). A hook must never break the
        // agent: a malformed file is reported on stderr and in the spool, and
        // exit stays 0, same as any other failure in `hook_run::run`.
        let settings = match relay_core::config::load_core(core_flags(&cli)) {
            Ok(settings) => settings,
            Err(e) => {
                hook_run::record_early(spool.as_ref(), &clock, Stage::Config, ErrorKind::Config);
                report::line(format_args!("agent-msg hook: {e}"));
                return if managed_native_evidence_only {
                    ExitCode::FAILURE
                } else {
                    ExitCode::SUCCESS
                };
            }
        };
        let harness = match kind {
            HookKind::Claude => relay_core::Harness::Claude,
            HookKind::Codex => relay_core::Harness::Codex,
        };
        let mut connect = |timeout| {
            RelayBus::connect(
                &settings.url.value,
                &settings.prefix.value,
                &settings.machine.value,
                timeout,
            )
        };
        if managed_native_evidence_only {
            let Some(path) = managed_native_socket.as_deref() else {
                return ExitCode::FAILURE;
            };
            return match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                hook_run::managed_stop_evidence(
                    path,
                    harness,
                    &clock,
                    &mut stdin::ThreadedStdin::new(io::stdin()),
                    &mut io::stdout().lock(),
                    &mut connect,
                )
            })) {
                Ok(Ok(())) => ExitCode::SUCCESS,
                Ok(Err(error)) => {
                    report::line(format_args!(
                        "agent-msg hook: managed Stop receipt unavailable: {error}"
                    ));
                    ExitCode::FAILURE
                }
                Err(_) => {
                    report::line(format_args!(
                        "agent-msg hook: managed Stop receipt panicked"
                    ));
                    ExitCode::FAILURE
                }
            };
        }
        let activity_state = activity_state::ActivityState::in_config_dir(
            &settings.url.value,
            &settings.prefix.value,
        );
        // A configuration that cannot say keeps the default, sockets.
        let claude_inbox = (matches!(kind, HookKind::Claude)
            && relay_core::config::watcher_delivery()
                != Ok(relay_core::config::DeliveryMode::Herdr))
        .then(claude_inbox::ClaudeInbox::from_env);
        let cx = HookCtx {
            machine: &settings.machine.value,
            harness,
            activity: activity_state.as_ref(),
            claude_inbox: claude_inbox.as_ref(),
            managed_native_socket: managed_native_socket.as_deref(),
            managed_native_start_only,
        };
        // A panic anywhere in the hook is caught inside `run` and recorded;
        // this second net keeps even a panic in that recording from becoming a
        // nonzero exit, which Claude Code treats as a blocking error.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            hook_run::run(
                &cx,
                &clock,
                spool.as_ref(),
                (
                    &mut stdin::ThreadedStdin::new(io::stdin()),
                    &mut io::stdout().lock(),
                    &mut io::stderr().lock(),
                ),
                &mut connect,
            );
        }));
        return ExitCode::SUCCESS;
    }

    // `doctor` reports a bad or unreachable setup, so it loads its own settings
    // and connects for itself.
    if let Cmd::Doctor { json, strict } = cli.cmd {
        return doctor::run(core_flags(&cli), json, strict);
    }

    // ~/.ix/relay/config.toml (AGE-2017), resolved flag > env > file >
    // default. A malformed file is an error every non-hook command exits 1
    // over.
    let settings = match relay_core::config::load_core(core_flags(&cli)) {
        Ok(settings) => settings,
        Err(e) => {
            if matches!(cli.cmd, Cmd::Send { .. }) {
                eprintln!(
                    "agent-msg: {}",
                    send_result::failure(send_result::Stage::Configuration, e.into())
                );
                return ExitCode::FAILURE;
            }
            eprintln!("agent-msg: {e}");
            return ExitCode::FAILURE;
        }
    };
    match run(cli, &settings) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("agent-msg: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `agent-msg` reads no `--machine` flag (see [`relay_core::config::CoreFlags`]).
fn core_flags(cli: &Cli) -> relay_core::config::CoreFlags {
    relay_core::config::CoreFlags {
        url: cli.url.clone(),
        prefix: cli.prefix.clone(),
        machine: None,
        human: cli.human.clone(),
    }
}

pub(crate) type BoxError = Box<dyn std::error::Error>;

#[implements("FR-012-AC-6")]
#[implements("FR-012-AC-7")]
#[implements("FR-010-AC-8")]
#[implements("FR-010-AC-9")]
#[implements("FR-039-AC-5")]
#[implements("FR-081-AC-1")]
fn run(cli: Cli, settings: &relay_core::config::CoreSettings) -> Result<(), BoxError> {
    let body = if let Cmd::Send { text, file, .. } = &cli.cmd {
        Some(
            send_body::read(text, file.as_deref(), io::stdin().lock())
                .map_err(|error| send_result::failure(send_result::Stage::Body, error.into()))?,
        )
    } else {
        None
    };
    let redial = retry::Redial::new(&settings.url.value, &settings.prefix.value);
    let mut out = io::stdout().lock();
    let relay = match redial.dial(CLI_TIMEOUT) {
        Ok(relay) => relay,
        Err(error) => {
            if let Cmd::Log {
                receipts: true,
                since,
                max,
                since_ms,
                until_ms,
                after,
                ..
            } = &cli.cmd
                && error.is_connection()
            {
                let window = i64::try_from(since.0.as_millis()).unwrap_or(i64::MAX);
                let now = now_ms();
                let request = relay_core::receipts::ReceiptRequest {
                    since_ms: since_ms.unwrap_or_else(|| now.saturating_sub(window)),
                    until_ms: until_ms.unwrap_or(now),
                    now_ms: now,
                    page_size: *max,
                    after: after.clone(),
                };
                let report = relay_core::receipts::ReceiptExport::source_unavailable(&request)?;
                json::write_line(&mut out, &report)?;
                return Ok(());
            }
            return Err(if body.is_some() {
                send_result::failure(send_result::Stage::Connect, error.into())
            } else {
                error.into()
            });
        }
    };
    dispatch(
        cli,
        settings,
        body,
        relay,
        out,
        redial,
        identity::CallerSource::default(),
    )
}

#[implements("FR-039-AC-5", "FR-081-AC-1", "FR-1586-AC-1")]
fn dispatch<R: herdr_cli::ProcessRunner>(
    cli: Cli,
    settings: &relay_core::config::CoreSettings,
    body: Option<String>,
    mut relay: Relay,
    mut out: impl Write,
    redial: retry::Redial,
    caller: identity::CallerSource<R>,
) -> Result<(), BoxError> {
    match cli.cmd {
        Cmd::DeliveryStatus {
            address,
            message_id,
            json,
        } => {
            send_state::query(
                &mut relay,
                &address,
                message_id.as_deref(),
                json,
                &mut out,
                now_ms(),
                &settings.machine.value,
            )?;
        }
        Cmd::Work(args) => work::run(args, &mut relay, settings, &mut out, &caller)?,
        Cmd::Send {
            to,
            text: _,
            file: _,
            valid_for,
            idempotency_key,
            expect_ticket,
            managed_handoff_socket,
            managed_handoff_grant_socket,
        } => {
            if let Some(ticket) = expect_ticket {
                let address = relay_ops::enrollment::validate_address(&to)?;
                let text = body.ok_or("send body was not prepared")?;
                let receipt = if let Some(path) = managed_handoff_grant_socket {
                    let intent = relay_core::handoff_grant::HandoffIntent::Send {
                        ticket: ticket.clone(),
                        recipient_lane: address.to_string(),
                        text,
                    };
                    managed_native::granted_receipt(&mut relay, &path, intent, CLI_TIMEOUT)
                        .map_err(|error| send_result::failure(send_result::Stage::Enqueue, error))?
                } else {
                    let path = managed_handoff_socket
                        .as_deref()
                        .ok_or("ticket handoff requires the protected controller")?;
                    let operation_id = uuid::Uuid::new_v4().simple().to_string();
                    let intent = relay_core::receipts::HandoffIntent::Send {
                        operation_id: operation_id.clone(),
                        ticket: ticket.clone(),
                        recipient: address.to_string(),
                        text,
                    };
                    let reply = managed_native::broker(path, intent.clone(), CLI_TIMEOUT).map_err(
                        |error| {
                            send_result::failure(
                                send_result::Stage::Enqueue,
                                io::Error::other(format!(
                                    "handoff operation {operation_id}: {error}"
                                ))
                                .into(),
                            )
                        },
                    )?;
                    relay.handoff_readback(&intent, &reply).map_err(|error| {
                        send_result::failure(
                            send_result::Stage::Enqueue,
                            io::Error::other(format!("handoff operation {operation_id}: {error}"))
                                .into(),
                        )
                    })?
                };
                writeln!(
                    out,
                    "queued for {address} (handoff {}, ticket {ticket})",
                    receipt.original_id
                )?;
                return Ok(());
            }
            let resolved =
                resolve_send_target(&mut relay, &settings.machine.value, &to, &caller)
                    .map_err(|error| send_result::failure(send_result::Stage::Resolve, error))?;
            let broadcast = matches!(resolved.target, relay_core::Target::All);
            let unreadable = resolved.unreadable;
            let msg = Message {
                from: (|| -> Result<AgentName, BoxError> {
                    let id = me(None, &mut relay, &settings.machine.value, &caller)?;
                    let address = relay
                        .agent(&id)?
                        .and_then(|r| r.full_address())
                        .ok_or("sender has no verified tab address")?;
                    Ok(address.to_string().parse()?)
                })()
                .map_err(|error| send_result::failure(send_result::Stage::Sender, error))?,
                to: resolved.target.clone(),
                text: body.ok_or("send body was not prepared; nothing queued")?,
                sent_at_ms: now_ms(),
                forwarded: false,
                assignment: None,
            };
            let caller_supplied_key = idempotency_key.is_some();
            let key = idempotency_key
                .unwrap_or_else(|| format!("agent-msg-send:{}", uuid::Uuid::new_v4().simple()));
            let mut send_receipt_ids = Vec::new();
            let recipients = match &msg.to {
                relay_core::Target::Agent(recipient) => {
                    let (original_id, queued) = relay
                        .send_once_with_binding(
                            &msg,
                            &key,
                            resolved
                                .binding
                                .as_ref()
                                .ok_or("recipient has no verified M16 binding; nothing queued")?,
                            valid_for,
                        )
                        .map_err(|error| {
                            send_result::failure(send_result::Stage::Enqueue, error.into())
                        })?;
                    send_receipt_ids.push((recipient.clone(), original_id, queued));
                    vec![recipient.clone()]
                }
                relay_core::Target::All => relay
                    .send_broadcast_once_with_validity(&msg, &key, valid_for)
                    .map_err(|error| {
                        send_result::failure(send_result::Stage::Enqueue, error.into())
                    })?
                    .into_iter()
                    .map(|(recipient, original_id, queued)| {
                        send_receipt_ids.push((recipient.clone(), original_id, queued));
                        recipient
                    })
                    .collect(),
            };
            let current_states = if caller_supplied_key {
                send_receipt_ids
                    .iter()
                    .map(|(_, original_id, _)| {
                        relay.latest_receipt_outcome(original_id).ok().flatten()
                    })
                    .collect::<Vec<_>>()
            } else {
                Vec::new()
            };
            let recipient = recipient_registration(
                resolved.recipient,
                resolved.registry.as_deref(),
                &recipients,
            );
            // Reuse verified recipient metadata for public confirmation.
            let book = match resolved.registry {
                Some(registrations) => AddressBook::from_registrations(&registrations),
                None if broadcast => address_book(&mut relay),
                None => AddressBook::default(),
            };
            match recipients.as_slice() {
                [] => writeln!(
                    out,
                    "queued for 0 leads; no other leads registered; logged only"
                )?,
                [one] if unreadable => writeln!(
                    out,
                    "queued for {} (its registration is unreadable: nothing delivers until it re-registers)",
                    book.describe(one)
                )?,
                [one] => {
                    write!(out, "queued for {}", book.describe(one))?;
                    if caller_supplied_key {
                        if let (Some((_, original_id, queued)), Some(current_state)) =
                            (send_receipt_ids.first(), current_states.first())
                        {
                            let state = if *queued { "new" } else { "existing" };
                            write!(
                                out,
                                " (key {key}, message {original_id}, {state}, current {})",
                                receipt_outcome_label(*current_state)
                            )?;
                        }
                    }
                    // One more pipelined request, bounded: whatever it cannot
                    // read in time leaves the plain line (FR-041).
                    if let Some(seen) =
                        recipient.and_then(|reg| send_state::observe(&mut relay, one, &reg))
                    {
                        write!(out, " ({})", send_state::describe(&seen, now_ms()))?;
                    }
                    writeln!(out)?;
                }
                many => {
                    let names = many.iter().map(|n| book.label(n)).collect::<Vec<_>>();
                    write!(out, "queued for {}: {}", many.len(), names.join(", "))?;
                    if caller_supplied_key {
                        write!(
                            out,
                            " (key {key}, messages {})",
                            send_receipt_ids
                                .iter()
                                .zip(current_states.iter())
                                .map(|((_, original_id, queued), current_state)| {
                                    let state = if *queued { "new" } else { "existing" };
                                    format!(
                                        "{original_id}:{state}:current-{}",
                                        receipt_outcome_label(*current_state)
                                    )
                                })
                                .collect::<Vec<_>>()
                                .join(", ")
                        )?;
                    }
                    writeln!(out)?;
                }
            }
        }
        Cmd::Acted {
            delivery_id,
            expect_ticket,
            managed_handoff_socket,
            managed_handoff_grant_socket,
        } => {
            if let Some(path) = managed_handoff_grant_socket {
                let intent = relay_core::handoff_grant::HandoffIntent::Acted {
                    ticket: expect_ticket,
                    delivery_id,
                };
                let receipt =
                    managed_native::granted_receipt(&mut relay, &path, intent, CLI_TIMEOUT)?;
                json::write_line(&mut out, &receipt)?;
                return Ok(());
            }
            let path = managed_handoff_socket
                .ok_or("ticket handoff acceptance requires the protected controller")?;
            let intent = relay_core::receipts::HandoffIntent::Acted {
                ticket: expect_ticket,
                delivery_id,
            };
            let reply = managed_native::broker(&path, intent.clone(), CLI_TIMEOUT)?;
            let receipt = relay.handoff_readback(&intent, &reply)?;
            json::write_line(&mut out, &receipt)?;
        }
        Cmd::Replay { original_id } => {
            let requester = me(None, &mut relay, &settings.machine.value, &caller)?;
            match relay.request_ordinary_replay(&requester, &original_id)? {
                true => writeln!(
                    out,
                    "replay request recorded for {original_id}; awaiting authorized operator"
                )?,
                false => writeln!(
                    out,
                    "replay request already recorded for {original_id}; awaiting authorized operator"
                )?,
            }
        }
        Cmd::Inbox {
            peek: true,
            max,
            json,
            as_address,
            ..
        } => {
            let name = inbox_peek_target(
                &mut relay,
                &redial,
                as_address.as_ref(),
                &settings.machine.value,
                &caller,
            )?;
            let peeked = relay.peek_inbox(&name, max)?;
            if json {
                let report = InboxReport::from_peek(&peeked, &display_book(&mut relay, &redial));
                json::write_line(&mut out, &report)?;
            } else {
                if peeked.messages.is_empty() && peeked.rejected.is_empty() {
                    writeln!(out, "inbox empty")?;
                }
                let book = display_book(&mut relay, &redial);
                for message in &peeked.messages {
                    writeln!(
                        out,
                        "{} {}",
                        clock(message.sent_at_ms),
                        book.render_delivery_at(
                            message,
                            false,
                            if message.assignment.is_some() {
                                relay_core::delivery::AssignmentState::AuthorityUncertain
                            } else {
                                relay_core::delivery::AssignmentState::Unmanaged
                            },
                            Some(now_ms())
                        )
                    )?;
                }
                for error in &peeked.rejected {
                    eprintln!("agent-msg: unreadable inbox entry: {error}");
                }
            }
        }
        Cmd::Inbox {
            in_flight: true, ..
        } => {
            let backlog = relay.backlog()?;
            if backlog.leads.is_empty() {
                writeln!(out, "nothing in flight and no dead letters")?;
            }
            for lead in &backlog.leads {
                let note = if lead.unreadable {
                    " (a key of this lead holds the wrong type; counts are not reliable)"
                } else {
                    ""
                };
                writeln!(
                    out,
                    "{} in-flight={} dead-letters={}{note}",
                    relay_core::text::sanitise_line(&lead.lead),
                    lead.in_flight,
                    lead.dead
                )?;
            }
            if backlog.truncated {
                writeln!(
                    out,
                    "(stopped after {} keys; more leads may have entries)",
                    relay_core::BACKLOG_SCAN_BOUND
                )?;
            }
        }
        Cmd::Inbox {
            dead: true, max, ..
        } => {
            let name = me(None, &mut relay, &settings.machine.value, &caller)?;
            let found = relay.dead_letters(&name, max)?;
            if found.messages.is_empty() && found.rejected.is_empty() {
                writeln!(out, "no dead letters")?;
            }
            let book = display_book(&mut relay, &redial);
            for m in &found.messages {
                writeln!(out, "{} {}", clock(m.sent_at_ms), book.render(m))?;
            }
            for e in &found.rejected {
                writeln!(
                    out,
                    "undecodable dead letter: {}",
                    relay_core::text::sanitise_line(&e.to_string())
                )?;
            }
        }
        Cmd::Inbox { count: true, .. } => {
            let name = me(None, &mut relay, &settings.machine.value, &caller)?;
            let n = relay.inbox_len(&name)?;
            writeln!(out, "{n}")?;
        }
        Cmd::Inbox {
            as_address: Some(_),
            peek: false,
            ..
        } => return Err("--as is only valid with --peek".into()),
        Cmd::Inbox {
            max,
            json,
            count: false,
            dead: false,
            in_flight: false,
            peek: false,
            as_address: None,
        } => {
            let name = me(None, &mut relay, &settings.machine.value, &caller)?;
            let popped = relay.pop_inbox(&name, max)?;
            if json {
                let report = InboxReport::new(&popped, &display_book(&mut relay, &redial));
                json::write_line(&mut out, &report)?;
            } else {
                if popped.messages.is_empty() {
                    writeln!(out, "inbox empty")?;
                }
                let book = display_book(&mut relay, &redial);
                for m in &popped.messages {
                    writeln!(
                        out,
                        "{} {}",
                        clock(m.sent_at_ms),
                        book.render_delivery_at(
                            m,
                            false,
                            if m.assignment.is_some() {
                                relay_core::delivery::AssignmentState::AuthorityUncertain
                            } else {
                                relay_core::delivery::AssignmentState::Unmanaged
                            },
                            Some(now_ms())
                        )
                    )?;
                }
            }
            for e in &popped.rejected {
                eprintln!("agent-msg: dropped one inbox entry: {e}");
            }
        }
        Cmd::Who {
            json,
            scope,
            servers,
            stale_after,
        } => {
            if scope && json {
                json::write_line(&mut out, &relay.lane_scopes()?)?;
            } else if scope {
                status_request::scope_list(&mut relay, stale_after, &mut out)?;
            } else if json {
                let registrations = relay.agents()?.into_registrations_reporting(|skipped| {
                    eprintln!("agent-msg who: {skipped}");
                });
                let document = status_request::who_json(&mut relay, registrations)?;
                json::write_line(&mut out, &document)?;
            } else if servers {
                status_request::server_list(&mut relay, &mut out)?;
            } else {
                let (list, replaced, holding) = retry::read(&mut relay, &redial, |r| {
                    let list = r.agents()?;
                    let names: Vec<&AgentName> =
                        list.registrations.iter().map(|x| &x.name).collect();
                    let replaced = r.panes_replaced(&names);
                    // Mail left for a replaced session is forwarded or dead-lettered by the
                    // watcher (FR-053): only a lead that still holds some is undeliverable. A
                    // failed read of an inbox leaves the lead marked.
                    let lens = r.inbox_lens(&names)?;
                    let holding: std::collections::BTreeSet<AgentName> = names
                        .iter()
                        .zip(lens)
                        .filter(|(_, len)| !matches!(len, Ok(0)))
                        .map(|(name, _)| (*name).clone())
                        .collect();
                    Ok((list, replaced, holding))
                })?;
                // Whether a pane now hosts another session is extra: a failed read of
                // it is said, and the listing is still printed.
                let replaced = replaced.map(|p| p.found).unwrap_or_else(|e| {
                    eprintln!("agent-msg who: could not read which panes were replaced: {e}");
                    std::collections::BTreeMap::new()
                });
                let registrations = list
                    .into_registrations_reporting(|skipped| eprintln!("agent-msg who: {skipped}"));
                // The address column follows the one shown-address rule (a lead's
                // tab is dropped only when it is alone in its workspace), so it needs
                // the whole registry, which is in hand.
                let book = AddressBook::from_registrations(&registrations);
                // An operator pause is extra: a failed read of it is said, and the listing
                // is still printed.
                let pauses = relay
                    .relay_now_ms()
                    .and_then(|now| relay.lane_pauses(now))
                    .unwrap_or_else(|e| {
                        eprintln!("agent-msg who: could not read lane pauses: {e}");
                        std::collections::BTreeMap::new()
                    });
                for r in registrations {
                    let address = book
                        .place_address(&r.name)
                        .map_or_else(|| "-".to_owned(), ToString::to_string);
                    // Registration fields come from whoever registered: one line, no
                    // escape codes, before they reach this terminal.
                    let line = relay_core::text::sanitise_line;
                    let cwd = line(r.cwd.as_deref().unwrap_or("-"));
                    let pane = r.herdr_pane.as_ref().map_or("-", PaneId::as_str);
                    let (machine, kind) = (r.machine.as_str(), line(&r.kind));
                    let seen = clock(r.last_seen_ms);
                    let place_cache = match r
                        .verified_place()
                        .and_then(|place| place.herdr_ids.as_ref())
                    {
                        Some(ids) if ids.is_stale(now_ms()) => {
                            format!("cache stale: {}:{}", ids.workspace, ids.tab)
                        }
                        Some(ids) => format!("Herdr {}:{}", ids.workspace, ids.tab),
                        None => "location unverified".to_owned(),
                    };
                    write!(
                        out,
                        "{address}  {machine}  {kind}  seen {seen}  pane {pane}  {cwd}  {place_cache}"
                    )?;
                    // FR-032: the watcher found this lead's pane hosting another
                    // session, so what is listed for it is stale, not live.
                    if let Some(found) = replaced
                        .get(&r.name)
                        .filter(|f| f.describes(&r) && holding.contains(&r.name))
                    {
                        write!(
                            out,
                            "  UNDELIVERABLE: pane {pane} now hosts another session (since {})",
                            clock(found.since_ms)
                        )?;
                    }
                    if let Some(pause) = r
                        .full_address()
                        .and_then(|lane| pauses.get(&lane.to_string()))
                    {
                        write!(out, "  {}", status_request::pause_text(pause))?;
                    }
                    writeln!(out)?;
                }
            }
        }
        Cmd::ServerCapacity { cmd } => match cmd {
            ServerCapacityCmd::Set {
                server,
                cores,
                ram_gib,
                max_agents,
                owner_rules,
            } => {
                status_request::set_capacity(
                    server,
                    cores,
                    ram_gib,
                    max_agents,
                    owner_rules,
                    &mut relay,
                    &mut out,
                )?;
            }
            ServerCapacityCmd::Clear { server } => {
                status_request::clear_capacity(server, &mut relay, &mut out)?;
            }
        },
        Cmd::StatusRequest { lanes } => {
            status_request::request(
                lanes,
                &mut relay,
                &settings.machine.value,
                &mut out,
                &caller,
            )?;
        }
        Cmd::StatusReply(args) => {
            status_request::reply(args, &mut relay, &settings.machine.value, &mut out, &caller)?;
        }
        Cmd::StatusReplies { request_id } => {
            status_request::replies(request_id, &mut relay, &mut out)?;
        }
        Cmd::Find { query, json } => {
            let query = query.unwrap_or_default();
            let report = find::run(&mut relay, &redial, &settings.machine.value, &query)?;
            for skipped in &report.skipped {
                eprintln!(
                    "agent-msg find: skipped {}: {}",
                    skipped.machine, skipped.reason
                );
            }
            if json {
                for row in &report.rows {
                    json::write_line(&mut out, &find::FoundJson::from(row))?;
                }
            } else {
                if report.rows.is_empty() {
                    writeln!(out, "no matching agents")?;
                }
                for row in &report.rows {
                    writeln!(out, "{}", find::render_line(row))?;
                }
                let targets = find::sendable_targets(&report.rows);
                if !targets.is_empty() {
                    writeln!(out, "send to: {}", targets.join(", "))?;
                }
            }
        }
        Cmd::Log {
            since,
            max,
            json,
            receipts,
            since_ms,
            until_ms,
            after,
        } => {
            let window = i64::try_from(since.0.as_millis()).unwrap_or(i64::MAX);
            let now = now_ms();
            let since_ms = since_ms.unwrap_or_else(|| now.saturating_sub(window));
            if receipts {
                let request = relay_core::receipts::ReceiptRequest {
                    since_ms,
                    until_ms: until_ms.unwrap_or(now),
                    now_ms: now,
                    page_size: max,
                    after,
                };
                let report = relay.receipt_export(&request)?;
                json::write_line(&mut out, &report)?;
            } else {
                let messages = retry::read(&mut relay, &redial, |r| Ok(r.log(since_ms, max)?))?;
                if json {
                    json::write_line(&mut out, &messages)?;
                } else {
                    let book = display_book(&mut relay, &redial);
                    for m in messages {
                        writeln!(
                            out,
                            "{} {} -> {}: {}",
                            clock(m.sent_at_ms),
                            book.label(&m.from),
                            book.label_target(&m.to),
                            relay_core::text::neutralise(&m.text)
                        )?;
                    }
                }
            }
        }
        Cmd::FleetReceipt {
            recipient,
            original,
            attempt,
        } => {
            let claim = relay_core::delivery::DeliveryClaim {
                original_id: original,
                attempt_id: attempt,
            };
            let receipt = relay.codex_fleet_receipt(&recipient, &claim)?;
            json::write_line(&mut out, &receipt)?;
        }
        Cmd::Register {
            kind,
            claim,
            pane,
            openshell_handle,
            openshell_launch_manifest,
        } => {
            if let Some(path) = openshell_handle {
                if kind != relay_core::OPENSHELL_KIND || claim.is_some() || pane.is_some() {
                    return Err("--openshell-handle requires --kind openshell-codex and cannot be combined with --claim or --pane".into());
                }
                let file = std::fs::File::open(&path)?;
                require_spawn_file_authority(&file, "handle")?;
                if file.metadata()?.len() > 4096 {
                    return Err("OpenShell handle file is too large".into());
                }
                let mut bytes = Vec::new();
                file.take(4097).read_to_end(&mut bytes)?;
                if bytes.len() > 4096 {
                    return Err("OpenShell handle file is too large".into());
                }
                let target: relay_core::OpenShellRecipient = serde_json::from_slice(&bytes)?;
                let address = target.validate()?;
                let _run_token_lock = lock_openshell_run_token(&path)?;
                let launch_path = openshell_launch_manifest
                    .ok_or("--openshell-handle requires --openshell-launch-manifest")?;
                let exec_env = openshell_exec_env_from_manifest(&launch_path, &path, &target)?;
                let machine: MachineName = address.server().parse()?;
                let session: relay_core::SessionId = target.thread_id.parse()?;
                let registration = Registration {
                    name: AgentName::for_session(&machine, &session),
                    machine,
                    kind,
                    session_id: Some(session),
                    cwd: None,
                    codex_home: None,
                    herdr_pane: None,
                    place: Some(relay_core::Place {
                        workspace: address.workspace().to_owned(),
                        tab: address
                            .tab()
                            .ok_or("OpenShell handle has no tab")?
                            .to_owned(),
                        herdr_ids: None,
                    }),
                    last_seen_ms: now_ms(),
                };
                let previous = read_openshell_run_token(&path)?;
                let registered_profile = relay.openshell_client_profile(&target)?;
                if registered_profile.as_ref().is_some_and(|registered| {
                    previous
                        .as_ref()
                        .and_then(|artifact| artifact.client_profile.as_ref())
                        != Some(registered)
                }) {
                    return Err(
                        "owner-only OpenShell profile does not match its registration".into(),
                    );
                }
                let client_profile = previous
                    .as_ref()
                    .and_then(|artifact| artifact.client_profile.clone())
                    .map(Ok)
                    .unwrap_or_else(resolve_openshell_client_profile)?;
                let current_token = previous
                    .as_ref()
                    .and_then(|artifact| artifact.current_token.clone());
                let pending_token = previous
                    .as_ref()
                    .and_then(|artifact| artifact.pending_token.clone())
                    .unwrap_or_else(relay_core::Relay::mint_openshell_run_token);
                write_openshell_run_token(
                    &path,
                    &OpenShellRunTokenArtifact {
                        current_token: current_token.clone(),
                        pending_token: Some(pending_token.clone()),
                        client_profile: Some(client_profile.clone()),
                    },
                )?;
                let run_token = relay.register_openshell_with_run_token(
                    &registration,
                    &target,
                    &exec_env,
                    Some(&client_profile),
                    &pending_token,
                    current_token.as_deref(),
                )?;
                write_openshell_run_token(
                    &path,
                    &OpenShellRunTokenArtifact {
                        current_token: Some(run_token),
                        pending_token: None,
                        client_profile: Some(client_profile),
                    },
                )?;
                writeln!(out, "registered {}", target.lane)?;
                return Ok(());
            }
            if kind == relay_core::OPENSHELL_KIND {
                return Err("--kind openshell-codex requires --openshell-handle".into());
            }
            if let Some(address) = claim {
                require_interactive_claim(io::stdin().is_terminal(), io::stdout().is_terminal())?;
                let pane = pane
                    .ok_or("--pane is required with --claim")?
                    .parse::<PaneId>()?;
                let address = relay_ops::enrollment::validate_address(&address)?;
                let intent = identity::claim_socket_placement(
                    &mut relay,
                    &settings.machine.value,
                    &address,
                    &pane,
                )?;
                writeln!(
                    out,
                    "claim admitted for {} ({:?}); successor verification and replacement completion remain separate",
                    intent.request.old.address, intent.phase
                )?;
                return Ok(());
            }
            let _ = kind;
            let name = me(None, &mut relay, &settings.machine.value, &caller)?;
            let address = display_book(&mut relay, &redial).label(&name);
            writeln!(out, "registered {address}")?;
        }
        Cmd::Unregister { openshell_handle } => {
            let _run_token_lock = lock_openshell_run_token(&openshell_handle)?;
            let recipient = read_openshell_handle(&openshell_handle)?;
            let artifact = read_openshell_run_token(&openshell_handle)?;
            let registered_profile = relay.openshell_client_profile(&recipient)?;
            let local_profile = artifact
                .as_ref()
                .and_then(|value| value.client_profile.as_ref());
            let client_profile =
                select_openshell_client_profile(registered_profile, local_profile)?
                    .map(Ok)
                    .unwrap_or_else(resolve_openshell_client_profile)?;
            let proof = openshell_lifecycle_proof(&recipient, &client_profile)?;
            let mut candidates = artifact
                .as_ref()
                .filter(|_| proof.state == relay_core::OpenShellLifecycleState::GatewayUnreachable)
                .into_iter()
                .flat_map(|artifact| {
                    [
                        artifact.pending_token.as_deref(),
                        artifact.current_token.as_deref(),
                    ]
                })
                .flatten()
                .collect::<Vec<_>>();
            candidates.dedup();
            let mut result = None;
            let mut unavailable = None;
            for token in candidates {
                match relay.unregister_openshell_with_run_token(&recipient, &proof, Some(token)) {
                    Ok(value) => {
                        result = Some(value);
                        break;
                    }
                    Err(error @ relay_core::Error::Machine(_)) if matches!(&error, relay_core::Error::Machine(rejection) if rejection.code == relay_core::machine::RejectionCode::EvidenceUnknown) =>
                    {
                        unavailable = Some(error);
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            let (removed, _, _) = match result {
                Some(value) => value,
                None => {
                    if let Some(error) = unavailable {
                        return Err(error.into());
                    }
                    relay.unregister_openshell_with_run_token(&recipient, &proof, None)?
                }
            };
            if removed {
                remove_openshell_run_token(&openshell_handle)?;
            }
            if removed {
                writeln!(
                    out,
                    "retired registration {}; custody recovery remains pending",
                    recipient.lane,
                )?;
            } else {
                writeln!(
                    out,
                    "registration {} was not retired; no custody settled",
                    recipient.lane,
                )?;
            }
        }
        Cmd::Escalate {
            ticket,
            context,
            option,
            recommend,
        } => {
            let name = me(None, &mut relay, &settings.machine.value, &caller)?;
            let outcome = escalate::run_escalate(
                &mut relay,
                &name,
                EscalateArgs {
                    ticket,
                    context,
                    options: option,
                    recommendation: recommend,
                    human: settings.human.value.clone(),
                },
                now_ms(),
            )?;
            writeln!(out, "{}", render::escalate_id_line(&outcome))?;
            if let Some(warning) = render::escalate_warning_line(&outcome) {
                eprintln!("{warning}");
            }
        }
        Cmd::Escalations { status } => {
            let outcome =
                escalate::run_escalations(&mut relay, status.map(EscalationStatus::from))?;
            for warning in render::escalations_rejected_lines(&outcome) {
                eprintln!("{warning}");
            }
            for line in render::escalations_lines(&outcome) {
                writeln!(out, "{line}")?;
            }
        }
        Cmd::Investigate { id, fresh } => {
            let outcome = escalate::run_investigate(
                &mut relay,
                &RealHerdr::new(),
                &settings.machine.value,
                &id,
                fresh,
            )?;
            writeln!(out, "{}", render::investigate_line(&outcome))?;
        }
        Cmd::Resolve { id, decision } => {
            // The command's own current status read is the exact CAS
            // expectation. A stale resolution cannot win between display and
            // the store transition, while the existing operator command and
            // notification/Linear effects remain the same.
            let snapshot = relay.get(&id)?;
            let outcome = escalate::run_resolve_if_status(
                &mut relay,
                &RealLinear::new(),
                &id,
                snapshot.status,
                snapshot.revision,
                &decision,
                &settings.human.value,
                now_ms(),
            )?;
            for line in render::resolve_lines(&outcome) {
                writeln!(out, "{line}")?;
            }
            for warning in render::resolve_warning_lines(&outcome) {
                eprintln!("{warning}");
            }
        }
        Cmd::Escalation {
            cmd: EscalationCmd::Show { id },
        } => {
            let esc = escalate::run_escalation_show(&mut relay, &id)?;
            write!(out, "{}", escalate::render_escalation_detail(&esc))?;
        }
        Cmd::Escalation {
            cmd: EscalationCmd::PostLinear { id },
        } => {
            let esc = escalate::run_escalation_post_linear(&mut relay, &RealLinear::new(), &id)?;
            writeln!(
                out,
                "{}",
                render::post_linear_line(&esc.filing.ticket_text())
            )?;
        }
        Cmd::Whoami { json } => {
            // AGE-2018 PR review, finding 11: a Redis failure inside
            // `derive` propagates as a real error here (via `?`), not a
            // silently-swallowed "not a lead".
            let identity = retry::read(&mut relay, &redial, |r| {
                derive_or_hint(r, &settings.machine.value, &caller)
            })?;
            let address = identity.as_ref().and_then(|id| {
                display_book(&mut relay, &redial)
                    .place_address(&id.name)
                    .map(ToString::to_string)
            });
            match &identity {
                Some(id) if json => {
                    json::write_line(
                        &mut out,
                        &identity::WhoamiJson::lead(id, address.as_deref()),
                    )?;
                }
                Some(id) => {
                    if let Some(address) = &address {
                        write!(out, "{address}  ")?;
                    }
                    write!(out, "({})", id.source.as_str())?;
                    writeln!(out)?;
                }
                None if json => {
                    json::write_line(&mut out, &identity::WhoamiJson::not_a_lead())?;
                }
                None => writeln!(out, "not a lead")?,
            }
        }
        Cmd::Hook { .. } | Cmd::Doctor { .. } => {
            unreachable!("handled in main")
        }
    }
    Ok(())
}

#[implements("FR-074-AC-1")]
fn require_interactive_claim(
    stdin_is_terminal: bool,
    stdout_is_terminal: bool,
) -> Result<(), &'static str> {
    if stdin_is_terminal && stdout_is_terminal {
        Ok(())
    } else {
        Err("--claim is available only from an interactive terminal")
    }
}

/// [`identity::derive_with_source`], with a way out added to the collision error: the
/// derived name is held by another live lead, so this one must be told a name.
fn derive_or_hint<R: herdr_cli::ProcessRunner>(
    relay: &mut Relay,
    machine: &MachineName,
    caller: &identity::CallerSource<R>,
) -> Result<Option<identity::Identity>, BoxError> {
    identity::derive_with_source(relay, machine, caller).map_err(|e| match e {
        identity::IdentityError::Relay(e) => e.into(),
    })
}

/// Resolves this invocation's identity: `--as`/`AGENT_MSG_NAME` verbatim
/// when set, else a name derived from this pane's herdr location
/// ([`identity::derive`], AGE-2018).
fn me<R: herdr_cli::ProcessRunner>(
    explicit_name: Option<&str>,
    relay: &mut Relay,
    machine: &MachineName,
    caller: &identity::CallerSource<R>,
) -> Result<AgentName, BoxError> {
    let _ = explicit_name; // Preserved environment metadata, never a routing identity.
    // AGE-2018 PR review, finding 11: a genuine Redis failure inside
    // `derive` must surface as itself, not get relabeled "set
    // AGENT_MSG_NAME" — that message is only for the real "not a lead" case
    // (`Ok(None)`).
    match derive_or_hint(relay, machine, caller)? {
        Some(id) => Ok(id.name),
        None => Err(
            "no verified lead location; run the genuine terminal session in Herdr (Codex requires --no-daemon)"
                .into(),
        ),
    }
}

/// Resolves a peek target from its exact address in the verified directory;
/// without `--as`, it uses this invocation's verified lead identity.
#[implements("FR-012-AC-7")]
fn inbox_peek_target<R: herdr_cli::ProcessRunner>(
    relay: &mut Relay,
    redial: &retry::Redial,
    address: Option<&relay_core::Address>,
    machine: &MachineName,
    caller: &identity::CallerSource<R>,
) -> Result<AgentName, BoxError> {
    let Some(address) = address else {
        return me(None, relay, machine, caller);
    };
    match retry::read(relay, redial, |r| Ok(r.directory_recipient(address)?))? {
        relay_core::DirectoryRead::Unique(recipient) => Ok(recipient.registration.name),
        relay_core::DirectoryRead::Unavailable => {
            Err(format!("verified directory for {} is unavailable", address.server()).into())
        }
        relay_core::DirectoryRead::Absent => {
            Err(format!("no lead at verified address {address}").into())
        }
        relay_core::DirectoryRead::Ambiguous => {
            Err(format!("verified address {address} is ambiguous").into())
        }
    }
}

#[cfg(test)]
fn registration(
    name: AgentName,
    machine: MachineName,
    kind: &str,
    session_id: Option<relay_core::SessionId>,
    cwd: Option<String>,
    _place: Option<relay_core::Place>,
) -> Registration {
    // Set whenever this process runs inside a herdr-managed pane (every lead
    // session does); `relay-watcher` needs it to type messages in later.
    let herdr_pane = _place
        .as_ref()
        .and_then(|p| p.herdr_ids.as_ref())
        .map(|ids| ids.pane.clone());
    let place = _place;
    Registration {
        name,
        machine,
        kind: kind.to_owned(),
        session_id,
        cwd,
        codex_home: None,
        herdr_pane,
        place,
        last_seen_ms: now_ms(),
    }
}

fn receipt_outcome_label(outcome: Option<relay_core::receipts::ReceiptOutcome>) -> &'static str {
    use relay_core::receipts::ReceiptOutcome as O;
    match outcome {
        Some(O::Queued) => "queued",
        Some(O::AttemptStarted) => "attempt_started",
        Some(O::Delivered) => "delivered",
        Some(O::Acknowledged) => "acknowledged",
        Some(O::Acted) => "acted",
        Some(O::TimedOut) => "timed_out",
        Some(O::Requeued) => "requeued",
        Some(O::Redelivered) => "redelivered",
        Some(O::DeadLettered) => "dead_lettered",
        Some(O::Removed) => "removed",
        None => "unavailable",
    }
}

/// Who `send` is addressed to, and the registry when resolving it had to read it.
struct SendTarget {
    target: relay_core::Target,
    /// Verified recipient metadata gathered during address resolution.
    registry: Option<Vec<Registration>>,
    /// The named lead's record exists but this binary cannot read it.
    unreadable: bool,
    /// The unique live recipient enrolled by address resolution.
    recipient: Option<Registration>,
    /// Exact M16 binding from the same qualified directory read as `recipient`.
    binding: Option<relay_core::machine::RegistrationBindingRef>,
}

/// The registration of the single lead `queued_for`, from what resolving the
/// target already read: what `send` describes the recipient from, without another
/// read. `None` for a broadcast or when neither source has it.
fn recipient_registration(
    recipient: Option<Registration>,
    registry: Option<&[Registration]>,
    queued_for: &[AgentName],
) -> Option<Registration> {
    let [name] = queued_for else {
        return None;
    };
    recipient
        .filter(|r| r.name == *name)
        .or_else(|| registry?.iter().find(|r| r.name == *name).cloned())
}

/// Resolves full and relative addresses through the relay directory.
/// The unique genuine recipient is enrolled before its durable queue is used.
fn resolve_send_target<R: herdr_cli::ProcessRunner>(
    relay: &mut Relay,
    machine: &MachineName,
    input: &str,
    caller: &identity::CallerSource<R>,
) -> Result<SendTarget, BoxError> {
    if input == "all" {
        if !relay.directory_available(machine)? {
            relay_ops::enrollment::refresh_local_directory(relay, machine)?;
        }
        return Ok(SendTarget {
            target: relay_core::Target::All,
            registry: None,
            unreadable: false,
            recipient: None,
            binding: None,
        });
    }
    let address = if let Some(relative) = input.strip_prefix(':') {
        let identity = identity::derive_with_source(relay, machine, caller)?
            .ok_or("relative addresses require this session's verified Herdr location")?;
        let sender = relay
            .agent(&identity.name)?
            .ok_or("sender enrollment missing")?;
        let place = sender
            .verified_place()
            .ok_or("sender location unverified")?;
        let expanded = match relative.split(':').collect::<Vec<_>>().as_slice() {
            [tab] if !tab.is_empty() => format!("{machine}:{}:{tab}", place.workspace),
            [workspace, tab] if !workspace.is_empty() && !tab.is_empty() => {
                format!("{machine}:{workspace}:{tab}")
            }
            _ => return Err("use :tab or :workspace:tab".into()),
        };
        relay_ops::enrollment::validate_address(&expanded)?
    } else {
        relay_ops::enrollment::validate_address(input)?
    };
    let directory = relay_ops::enrollment::recipient(relay, machine, &address)?;
    let recipient = directory.registration.clone();
    let binding = directory
        .proof
        .binding
        .clone()
        .ok_or("recipient directory proof has no M16 binding")?;
    Ok(SendTarget {
        target: relay_core::Target::Agent(recipient.name.clone()),
        registry: Some(vec![recipient.clone()]),
        unreadable: false,
        recipient: Some(recipient),
        binding: Some(binding),
    })
}

/// Addresses for printing, or why the registry could not be read.
fn try_address_book(relay: &mut Relay) -> relay_core::Result<AddressBook> {
    let list = relay.agents()?;
    Ok(AddressBook::from_registrations(
        &list.into_registrations_reporting(|skipped| {
            report::line(format_args!("agent-msg: {skipped}"));
        }),
    ))
}

/// Addresses for printing. A registry read failure only costs the labels:
/// unresolved identities are marked unverified, and the command carries on.
fn address_book(relay: &mut Relay) -> AddressBook {
    try_address_book(relay).unwrap_or_else(|e| {
        report::line(format_args!(
            "agent-msg: could not read addresses; unresolved labels are unverified: {e}"
        ));
        AddressBook::default()
    })
}

/// [`address_book`] for a command's display, which only reads: a timed-out read
/// is retried on a fresh connection (see [`retry`]) before the labels are given up.
fn display_book(relay: &mut Relay, redial: &retry::Redial) -> AddressBook {
    retry::read(relay, redial, |r| Ok(try_address_book(r)?)).unwrap_or_else(|e| {
        report::line(format_args!(
            "agent-msg: could not read addresses; unresolved labels are unverified: {e}"
        ));
        AddressBook::default()
    })
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

#[implements("FR-19430-AC-3")]
fn openshell_exec_env_from_manifest(
    manifest_path: &std::path::Path,
    handle_path: &std::path::Path,
    target: &relay_core::OpenShellRecipient,
) -> Result<Vec<relay_core::OpenShellExecEnv>, BoxError> {
    let file = std::fs::File::open(manifest_path)?;
    require_spawn_file_authority(&file, "launch manifest")?;
    let metadata = file.metadata()?;
    if metadata.len() > 64 * 1024 {
        return Err("OpenShell launch manifest is too large".into());
    }
    let mut manifest_bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(64 * 1024 + 1).read_to_end(&mut manifest_bytes)?;
    if manifest_bytes.len() > 64 * 1024 {
        return Err("OpenShell launch manifest is too large".into());
    }
    let manifest: UniqueLaunchObject = serde_json::from_slice(&manifest_bytes)?;
    let string = |key: &str| -> Result<String, BoxError> {
        let value = manifest
            .0
            .get(key)
            .ok_or("OpenShell launch manifest field missing")?;
        Ok(serde_json::from_str(value.get())?)
    };
    for (key, expected) in [
        ("gateway", target.gateway.as_str()),
        ("workspace", target.workspace.as_str()),
        ("sandbox_name", target.sandbox_name.as_str()),
        ("lane", target.lane.as_str()),
    ] {
        if string(key)? != expected {
            return Err(
                format!("OpenShell launch manifest {key} does not match the spawn handle").into(),
            );
        }
    }
    if std::path::Path::new(&string("handle_file")?).canonicalize()?
        != handle_path.canonicalize()?
    {
        return Err(
            "OpenShell launch manifest handle_file does not name the supplied handle".into(),
        );
    }

    let Some(fixture) = manifest.0.get("fixture") else {
        return Ok(Vec::new());
    };
    let fixture: relay_core::OpenShellFixtureLaunch = serde_json::from_str(fixture.get())?;
    let endpoint = string("model_endpoint")?;
    if !(endpoint.starts_with("https://127.0.0.1:") || endpoint.starts_with("https://localhost:")) {
        return Err(
            "fixture launch manifest is outside the approved loopback fixture shape".into(),
        );
    }

    let env_path = manifest_path
        .parent()
        .ok_or("OpenShell launch manifest has no parent directory")?
        .join("native-exec-fixture-env.json");
    let env_file = std::fs::File::open(&env_path)?;
    require_spawn_file_authority(&env_file, "fixture environment")?;
    let env_metadata = env_file.metadata()?;
    if env_metadata.len() > 16 * 1024 {
        return Err("OpenShell fixture exec environment is too large".into());
    }
    let mut env_bytes = Vec::with_capacity(env_metadata.len() as usize);
    env_file.take(16 * 1024 + 1).read_to_end(&mut env_bytes)?;
    if env_bytes.len() > 16 * 1024 {
        return Err("OpenShell fixture exec environment is too large".into());
    }
    Ok(fixture.approved_exec_env(&env_bytes)?)
}

struct UniqueLaunchObject(std::collections::BTreeMap<String, Box<serde_json::value::RawValue>>);

impl<'de> serde::Deserialize<'de> for UniqueLaunchObject {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ObjectVisitor;
        impl<'de> serde::de::Visitor<'de> for ObjectVisitor {
            type Value = UniqueLaunchObject;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a launch object with distinct fields")
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut values = std::collections::BTreeMap::new();
                while let Some((name, value)) =
                    map.next_entry::<String, Box<serde_json::value::RawValue>>()?
                {
                    if values.insert(name, value).is_some() {
                        return Err(serde::de::Error::custom("duplicate launch manifest field"));
                    }
                }
                Ok(UniqueLaunchObject(values))
            }
        }
        deserializer.deserialize_map(ObjectVisitor)
    }
}

fn read_openshell_handle(
    openshell_handle: &std::path::Path,
) -> Result<relay_core::OpenShellRecipient, BoxError> {
    let file = std::fs::File::open(openshell_handle)?;
    require_spawn_file_authority(&file, "handle")?;
    if file.metadata()?.len() > 4096 {
        return Err("OpenShell handle file is too large".into());
    }
    let mut bytes = Vec::new();
    file.take(4097).read_to_end(&mut bytes)?;
    if bytes.len() > 4096 {
        return Err("OpenShell handle file is too large".into());
    }
    let recipient: relay_core::OpenShellRecipient = serde_json::from_slice(&bytes)?;
    recipient.validate()?;
    Ok(recipient)
}

fn resolve_openshell_client_profile() -> Result<relay_core::OpenShellClientProfile, BoxError> {
    let home =
        std::env::var_os("HOME").ok_or("HOME is required for an OpenShell client profile")?;
    let home = PathBuf::from(home);
    if !home.is_absolute() {
        return Err("HOME must be an absolute path for an OpenShell client profile".into());
    }
    let path =
        std::env::var_os("PATH").ok_or("PATH is required to resolve OpenShell at registration")?;
    let executable = std::env::split_paths(&path)
        .map(|directory| directory.join("openshell"))
        .find(|candidate| {
            let Ok(metadata) = std::fs::metadata(candidate) else {
                return false;
            };
            if !metadata.is_file() {
                return false;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                metadata.mode() & 0o111 != 0
            }
            #[cfg(not(unix))]
            {
                true
            }
        })
        .ok_or("PATH has no executable openshell client")?;
    let executable = std::fs::canonicalize(executable)?;
    let xdg_home = |name: &str, default_suffix: &str| -> Result<String, BoxError> {
        let path = std::env::var_os(name)
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(default_suffix));
        let value = path
            .to_str()
            .ok_or("OpenShell profile path is not valid UTF-8")?
            .to_owned();
        Ok(value)
    };
    let profile = relay_core::OpenShellClientProfile {
        executable: executable
            .to_str()
            .ok_or("OpenShell executable path is not valid UTF-8")?
            .to_owned(),
        home: home
            .to_str()
            .ok_or("HOME path is not valid UTF-8")?
            .to_owned(),
        xdg_config_home: xdg_home("XDG_CONFIG_HOME", ".config")?,
        xdg_data_home: xdg_home("XDG_DATA_HOME", ".local/share")?,
        xdg_state_home: xdg_home("XDG_STATE_HOME", ".local/state")?,
    };
    profile.validate()?;
    Ok(profile)
}

fn select_openshell_client_profile(
    registered: Option<relay_core::OpenShellClientProfile>,
    local: Option<&relay_core::OpenShellClientProfile>,
) -> Result<Option<relay_core::OpenShellClientProfile>, BoxError> {
    match (registered, local) {
        (Some(registered), Some(local)) if &registered == local => Ok(Some(registered)),
        (Some(_), Some(_)) => Err("local OpenShell profile does not match its registration".into()),
        (Some(_), None) => {
            Err("OpenShell registration profile is missing from the owner-only run artifact".into())
        }
        (None, Some(local)) => Ok(Some(local.clone())),
        (None, None) => Ok(None),
    }
}

fn openshell_command(profile: &relay_core::OpenShellClientProfile) -> Command {
    let mut command = Command::new(&profile.executable);
    command
        .env("HOME", &profile.home)
        .env("XDG_CONFIG_HOME", &profile.xdg_config_home)
        .env("XDG_DATA_HOME", &profile.xdg_data_home)
        .env("XDG_STATE_HOME", &profile.xdg_state_home);
    scrub_openshell_overrides(&mut command, std::env::vars_os().map(|(name, _)| name));
    command
}

fn scrub_openshell_overrides(
    command: &mut Command,
    names: impl IntoIterator<Item = std::ffi::OsString>,
) {
    for name in names {
        if name.to_string_lossy().starts_with("OPENSHELL_") {
            command.env_remove(name);
        }
    }
}

#[derive(Clone, Default, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct OpenShellRunTokenArtifact {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    current_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pending_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    client_profile: Option<relay_core::OpenShellClientProfile>,
}

fn openshell_run_token_path(handle: &std::path::Path) -> PathBuf {
    let mut name = handle.file_name().unwrap_or_default().to_os_string();
    name.push(".run-token");
    handle.with_file_name(name)
}

fn openshell_run_token_lock_path(handle: &std::path::Path) -> PathBuf {
    let name = handle
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("handle");
    handle.with_file_name(format!(".{name}.run-token.lock"))
}

fn lock_openshell_run_token(handle: &std::path::Path) -> Result<std::fs::File, BoxError> {
    let path = openshell_run_token_lock_path(handle);
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let metadata = file.metadata()?;
        if metadata.mode() & 0o777 != 0o600 || metadata.uid() != rustix::process::geteuid().as_raw()
        {
            return Err("OpenShell run-token lock is not owner-only".into());
        }
        rustix::fs::flock(&file, rustix::fs::FlockOperation::LockExclusive)?;
    }
    Ok(file)
}

fn write_openshell_run_token(
    handle: &std::path::Path,
    artifact: &OpenShellRunTokenArtifact,
) -> Result<(), BoxError> {
    let path = openshell_run_token_path(handle);
    let temp_path = path.with_file_name(format!(
        ".{}.{}.tmp",
        path.file_name().unwrap_or_default().to_string_lossy(),
        uuid::Uuid::new_v4()
    ));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temp_path)?;
    serde_json::to_writer(&mut file, &artifact)?;
    file.sync_all()?;
    std::fs::rename(&temp_path, &path)?;
    Ok(())
}

fn read_openshell_run_token(
    handle: &std::path::Path,
) -> Result<Option<OpenShellRunTokenArtifact>, BoxError> {
    let path = openshell_run_token_path(handle);
    let file = match std::fs::File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    require_spawn_file_authority(&file, "run token")?;
    if file.metadata()?.len() > 4096 {
        return Err("OpenShell run token file is too large".into());
    }
    let artifact: OpenShellRunTokenArtifact = serde_json::from_reader(file)?;
    for token in [&artifact.current_token, &artifact.pending_token]
        .into_iter()
        .flatten()
    {
        if uuid::Uuid::parse_str(token).is_err() {
            return Err("OpenShell run token artifact has an invalid token".into());
        }
    }
    Ok(Some(artifact))
}

fn remove_openshell_run_token(handle: &std::path::Path) -> Result<(), BoxError> {
    let path = openshell_run_token_path(handle);
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn openshell_lifecycle_proof(
    recipient: &relay_core::OpenShellRecipient,
    profile: &relay_core::OpenShellClientProfile,
) -> Result<relay_core::OpenShellLifecycleProof, BoxError> {
    profile.validate()?;
    let mut get = openshell_command(profile);
    get.arg("sandbox")
        .arg("get")
        .arg(&recipient.sandbox_name)
        .arg("--gateway")
        .arg(&recipient.gateway)
        .arg("--workspace")
        .arg(&recipient.workspace)
        .arg("--output")
        .arg("json");
    let get_output = get.output()?;
    let state = (|| -> Result<relay_core::OpenShellLifecycleState, BoxError> {
        if get_output.status.success() {
            let value: serde_json::Value = serde_json::from_slice(&get_output.stdout)?;
            match exact_sandbox_state(&value, recipient)? {
                Some(state) => Ok(state),
                None => list_sandbox_state(recipient, profile),
            }
        } else {
            list_sandbox_state(recipient, profile)
        }
    })();
    let state = match state {
        Ok(state) => state,
        Err(error) if error.is::<OpenShellGatewayUnreachable>() => {
            relay_core::OpenShellLifecycleState::GatewayUnreachable
        }
        Err(error) => return Err(error),
    };
    Ok(relay_core::OpenShellLifecycleProof {
        gateway: recipient.gateway.clone(),
        workspace: recipient.workspace.clone(),
        sandbox_name: recipient.sandbox_name.clone(),
        sandbox_id: recipient.sandbox_id.clone(),
        state,
    })
}

#[derive(Debug)]
struct OpenShellGatewayUnreachable;

impl std::fmt::Display for OpenShellGatewayUnreachable {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("recorded OpenShell gateway is unreachable")
    }
}

impl std::error::Error for OpenShellGatewayUnreachable {}

fn list_sandbox_state(
    recipient: &relay_core::OpenShellRecipient,
    profile: &relay_core::OpenShellClientProfile,
) -> Result<relay_core::OpenShellLifecycleState, BoxError> {
    let mut page_token = String::new();
    for _ in 0..1024 {
        let output = openshell_command(profile)
            .arg("sandbox")
            .arg("list")
            .arg("--gateway")
            .arg(&recipient.gateway)
            .arg("--workspace")
            .arg(&recipient.workspace)
            .arg("--page-size")
            .arg("1000")
            .arg("--page-token")
            .arg(&page_token)
            .arg("--output")
            .arg("json")
            .output()?;
        if !output.status.success() {
            if gateway_unreachable(&output.stderr) {
                return Err(OpenShellGatewayUnreachable.into());
            }
            return Err("OpenShell sandbox list readback failed".into());
        }
        let value: serde_json::Value = serde_json::from_slice(&output.stdout)?;
        if let Some(state) = sandbox_list_state(&value, recipient)? {
            return Ok(state);
        }
        let Some(next) = find_page_token(&value)? else {
            return Ok(relay_core::OpenShellLifecycleState::Absent);
        };
        if next.is_empty() {
            return Ok(relay_core::OpenShellLifecycleState::Absent);
        }
        if next == page_token {
            return Err("OpenShell sandbox list returned an invalid page token".into());
        }
        page_token = next;
    }
    Err("OpenShell sandbox list exceeded the pagination bound".into())
}

fn gateway_unreachable(stderr: &[u8]) -> bool {
    stderr
        .split(|byte| *byte == b'\n' || *byte == b'\r')
        .map(|line| String::from_utf8_lossy(line).trim().to_ascii_lowercase())
        .any(|line| line == "connect error: transport error")
}

fn exact_sandbox_state(
    value: &serde_json::Value,
    recipient: &relay_core::OpenShellRecipient,
) -> Result<Option<relay_core::OpenShellLifecycleState>, BoxError> {
    let rows = if let Some(rows) = value.as_array() {
        rows.iter().collect::<Vec<_>>()
    } else if let Some(object) = value.as_object() {
        if let Some(rows) = object.get("sandboxes").or_else(|| object.get("items")) {
            rows.as_array()
                .ok_or("OpenShell sandbox list rows are not an array")?
                .iter()
                .collect::<Vec<_>>()
        } else if let Some(row) = object.get("sandbox") {
            vec![row]
        } else if find_string_field(value, &["id", "sandbox_id"]).is_some() {
            vec![value]
        } else {
            return Err("OpenShell returned an unrecognized sandbox readback".into());
        }
    } else {
        return Err("OpenShell returned an unrecognized sandbox readback".into());
    };

    let mut exact = None;
    for row in rows {
        let id = find_string_field(row, &["id", "sandbox_id"])
            .ok_or("OpenShell sandbox row has no immutable ID")?;
        let name = find_string_field(row, &["name", "sandbox_name"])
            .ok_or("OpenShell sandbox row has no name")?;
        if id != recipient.sandbox_id {
            continue;
        }
        let workspace =
            find_string_field(row, &["workspace", "workspace_name", "object_workspace"])
                .ok_or("OpenShell exact sandbox row has no workspace")?;
        if name != recipient.sandbox_name || workspace != recipient.workspace {
            return Err("OpenShell sandbox readback does not match the exact handle".into());
        }
        if exact.is_some() {
            return Err("OpenShell readback contains an ambiguous duplicate sandbox ID".into());
        }
        let phase = find_string_field(row, &["phase", "state"])
            .ok_or("OpenShell exact sandbox row has no lifecycle state")?
            .to_ascii_lowercase();
        exact = Some(match phase.as_str() {
            "stopped" | "deleted" => relay_core::OpenShellLifecycleState::Stopped,
            "ready" | "provisioning" | "completed" | "error" | "suspending" | "suspended"
            | "deleting" | "creating" | "pending" => relay_core::OpenShellLifecycleState::Active,
            _ => return Err("OpenShell exact sandbox row has an unknown lifecycle state".into()),
        });
    }
    Ok(exact)
}

fn sandbox_list_state(
    value: &serde_json::Value,
    recipient: &relay_core::OpenShellRecipient,
) -> Result<Option<relay_core::OpenShellLifecycleState>, BoxError> {
    let is_list = value.is_array()
        || value
            .as_object()
            .is_some_and(|object| object.contains_key("sandboxes") || object.contains_key("items"));
    if !is_list {
        return Err("OpenShell sandbox list returned a single-sandbox response".into());
    }
    exact_sandbox_state(value, recipient)
}

fn find_string_field<'a>(value: &'a serde_json::Value, names: &[&str]) -> Option<&'a str> {
    if let Some(object) = value.as_object() {
        for name in names {
            if let Some(field) = object.get(*name).and_then(serde_json::Value::as_str) {
                return Some(field);
            }
        }
        return object
            .values()
            .find_map(|child| find_string_field(child, names));
    }
    value
        .as_array()?
        .iter()
        .find_map(|child| find_string_field(child, names))
}

fn find_page_token(value: &serde_json::Value) -> Result<Option<String>, BoxError> {
    fn visit(value: &serde_json::Value, found: &mut Option<String>) -> Result<(), BoxError> {
        if let Some(object) = value.as_object() {
            for (key, child) in object {
                if key == "next_page_token" || key == "nextPageToken" {
                    let token = child
                        .as_str()
                        .ok_or("OpenShell sandbox list returned a malformed page token")?;
                    if found.replace(token.to_owned()).is_some() {
                        return Err("OpenShell sandbox list returned ambiguous page tokens".into());
                    }
                } else {
                    visit(child, found)?;
                }
            }
        } else if let Some(array) = value.as_array() {
            for child in array {
                visit(child, found)?;
            }
        }
        Ok(())
    }

    let mut found = None;
    visit(value, &mut found)?;
    Ok(found)
}

fn require_spawn_file_authority(file: &std::fs::File, kind: &str) -> Result<(), BoxError> {
    let metadata = file.metadata()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if !metadata.is_file()
            || metadata.mode() & 0o7777 != 0o600
            || metadata.uid() != rustix::process::geteuid().as_raw()
        {
            return Err(format!(
                "OpenShell {kind} must be a regular mode-0600 file owned by the current user"
            )
            .into());
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        Err(format!("OpenShell {kind} authority requires Unix owner-only file metadata").into())
    }
}

#[cfg(test)]
mod claim_terminal_tests {
    use ix_trace_rs::trace;

    use super::require_interactive_claim;

    #[trace("FR-074-AC-1")]
    #[test]
    fn socket_placement_claim_requires_an_interactive_terminal() {
        assert!(require_interactive_claim(true, true).is_ok());
        assert_eq!(
            require_interactive_claim(false, true),
            Err("--claim is available only from an interactive terminal")
        );
        assert_eq!(
            require_interactive_claim(true, false),
            Err("--claim is available only from an interactive terminal")
        );
    }
}

#[cfg(test)]
mod fixture_manifest_tests {
    use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};

    use ix_trace_rs::trace;
    use relay_core::{OpenShellFixtureLaunch, OpenShellRecipient};
    use serde_json::json;

    use super::openshell_exec_env_from_manifest;

    fn fixture() -> (
        tempfile::TempDir,
        OpenShellRecipient,
        PathBuf,
        PathBuf,
        OpenShellFixtureLaunch,
    ) {
        let root = tempfile::tempdir().unwrap();
        let target = OpenShellRecipient {
            gateway: "fixture-gateway".into(),
            workspace: "default".into(),
            sandbox_name: "fixture-actor".into(),
            sandbox_id: "fixture-id".into(),
            thread_id: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into(),
            lane: "lab:fixture:recipient".into(),
        };
        let handle = root.path().join("handle.json");
        fs::write(&handle, serde_json::to_vec(&target).unwrap()).unwrap();
        fs::set_permissions(&handle, fs::Permissions::from_mode(0o600)).unwrap();
        let manifest = root.path().join("launch.json");
        let declaration = OpenShellFixtureLaunch {
            ca_file: "/sandbox/fixture-tls/ca.crt".into(),
            token_env: "SWM1465_FIXTURE_TOKEN".into(),
            synthetic_token: "synthetic-test-only".into(),
            temp_dir: Some(OpenShellFixtureLaunch::TEMP_DIR.into()),
        };
        write_manifest(&manifest, &handle, &target, &declaration);
        (root, target, manifest, handle, declaration)
    }

    fn write_manifest(
        path: &std::path::Path,
        handle: &std::path::Path,
        target: &OpenShellRecipient,
        declaration: &OpenShellFixtureLaunch,
    ) {
        let manifest = json!({"gateway":target.gateway,"workspace":target.workspace,"sandbox_name":target.sandbox_name,
            "lane":target.lane,"handle_file":handle,"model_endpoint":"https://127.0.0.1:18465/v1","fixture":declaration});
        fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
        let sidecar = path.with_file_name("native-exec-fixture-env.json");
        fs::write(
            &sidecar,
            serde_json::to_vec(&declaration.environment().unwrap()).unwrap(),
        )
        .unwrap();
        fs::set_permissions(sidecar, fs::Permissions::from_mode(0o600)).unwrap();
    }

    #[test]
    #[trace("FR-19430-AC-3")]
    fn fixture_manifest_keeps_one_contract_for_absent_and_declared_temp() {
        let (_root, target, manifest, handle, mut declaration) = fixture();
        let six = openshell_exec_env_from_manifest(&manifest, &handle, &target).unwrap();
        assert_eq!(six.len(), 6);
        for name in ["SQLITE_TMPDIR", "TMPDIR"] {
            assert_eq!(
                six.iter().find(|value| value.name == name).unwrap().value,
                OpenShellFixtureLaunch::TEMP_DIR
            );
        }
        declaration.temp_dir = None;
        write_manifest(&manifest, &handle, &target, &declaration);
        assert_eq!(
            openshell_exec_env_from_manifest(&manifest, &handle, &target)
                .unwrap()
                .len(),
            4
        );
        let mut ordinary: serde_json::Value =
            serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        ordinary.as_object_mut().unwrap().remove("fixture");
        fs::write(&manifest, serde_json::to_vec(&ordinary).unwrap()).unwrap();
        assert!(
            openshell_exec_env_from_manifest(&manifest, &handle, &target)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    #[trace("FR-19430-AC-3")]
    fn fixture_manifest_refuses_partial_pair_duplicate_and_undeclared_input() {
        let (_root, target, manifest, handle, declaration) = fixture();
        let sidecar = manifest.with_file_name("native-exec-fixture-env.json");
        let original = fs::read(&sidecar).unwrap();
        let mut partial: serde_json::Value = serde_json::from_slice(&original).unwrap();
        partial.as_object_mut().unwrap().remove("TMPDIR");
        fs::write(&sidecar, serde_json::to_vec(&partial).unwrap()).unwrap();
        assert!(openshell_exec_env_from_manifest(&manifest, &handle, &target).is_err());
        fs::write(&sidecar, &original).unwrap();
        let original_manifest = fs::read_to_string(&manifest).unwrap();
        let duplicate = format!(
            "{},\"fixture\":{} }}",
            &original_manifest[..original_manifest.len() - 1],
            serde_json::to_string(&declaration).unwrap()
        );
        fs::write(&manifest, duplicate).unwrap();
        assert!(openshell_exec_env_from_manifest(&manifest, &handle, &target).is_err());
        for replacement in [json!(null), json!("/tmp"), json!(true)] {
            let mut changed: serde_json::Value = serde_json::from_str(&original_manifest).unwrap();
            changed["fixture"]["temp_dir"] = replacement;
            fs::write(&manifest, serde_json::to_vec(&changed).unwrap()).unwrap();
            assert!(openshell_exec_env_from_manifest(&manifest, &handle, &target).is_err());
        }
        let mut absent = declaration;
        absent.temp_dir = None;
        write_manifest(&manifest, &handle, &target, &absent);
        fs::write(&sidecar, original).unwrap();
        assert!(openshell_exec_env_from_manifest(&manifest, &handle, &target).is_err());
    }

    #[test]
    #[trace("FR-19430-AC-3")]
    fn fixture_manifest_preserves_file_handle_endpoint_and_size_authority() {
        let (_root, target, manifest, handle, declaration) = fixture();
        let sidecar = manifest.with_file_name("native-exec-fixture-env.json");
        for path in [&manifest, &sidecar] {
            fs::set_permissions(path, fs::Permissions::from_mode(0o644)).unwrap();
            assert!(openshell_exec_env_from_manifest(&manifest, &handle, &target).is_err());
            fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
        }
        let original = fs::read(&manifest).unwrap();
        for (key, value) in [
            ("gateway", "other-gateway"),
            ("model_endpoint", "https://provider.invalid/v1"),
        ] {
            let mut changed: serde_json::Value = serde_json::from_slice(&original).unwrap();
            changed[key] = json!(value);
            fs::write(&manifest, serde_json::to_vec(&changed).unwrap()).unwrap();
            assert!(openshell_exec_env_from_manifest(&manifest, &handle, &target).is_err());
        }
        write_manifest(&manifest, &handle, &target, &declaration);
        let other = handle.with_file_name("other.json");
        fs::write(&other, b"{}").unwrap();
        assert!(openshell_exec_env_from_manifest(&manifest, &other, &target).is_err());
        fs::write(&sidecar, vec![b' '; 16 * 1024 + 1]).unwrap();
        assert!(openshell_exec_env_from_manifest(&manifest, &handle, &target).is_err());
        fs::write(&manifest, vec![b' '; 64 * 1024 + 1]).unwrap();
        assert!(openshell_exec_env_from_manifest(&manifest, &handle, &target).is_err());
    }
}

#[cfg(test)]
mod unregister_cli_tests {
    use clap::Parser;
    use ix_trace_rs::trace;

    use super::{
        Cli, Cmd, OpenShellRunTokenArtifact, exact_sandbox_state, find_page_token,
        gateway_unreachable, lock_openshell_run_token, openshell_command, openshell_run_token_path,
        read_openshell_handle, read_openshell_run_token, remove_openshell_run_token,
        sandbox_list_state, scrub_openshell_overrides, select_openshell_client_profile,
        write_openshell_run_token,
    };

    #[test]
    fn unregister_requires_an_owner_only_handle_path_instead_of_a_lane_string() {
        let parsed = Cli::try_parse_from([
            "agent-msg",
            "unregister",
            "--openshell-handle",
            "/private/run/lead-handle.json",
        ])
        .unwrap();
        assert!(matches!(
            parsed.cmd,
            Cmd::Unregister { openshell_handle }
                if openshell_handle == std::path::Path::new("/private/run/lead-handle.json")
        ));
        assert!(
            Cli::try_parse_from(["agent-msg", "unregister", "titan:dev:someone-else"]).is_err()
        );
    }

    #[cfg(unix)]
    #[test]
    #[trace("FR-19430-AC-7")]
    fn unregister_refuses_a_handle_file_that_is_not_owner_only() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        let file = tempfile::NamedTempFile::new().unwrap();
        let recipient = relay_core::OpenShellRecipient {
            gateway: "gateway-a".into(),
            workspace: "default".into(),
            sandbox_name: "native-lane".into(),
            sandbox_id: "sandbox-native-lane".into(),
            thread_id: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into(),
            lane: "hub:dev:lane".into(),
        };
        serde_json::to_writer(&file, &recipient).unwrap();
        std::fs::set_permissions(file.path(), std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(file.as_file().metadata().unwrap().mode() & 0o7777, 0o644);
        assert!(read_openshell_handle(file.path()).is_err());
    }

    #[cfg(unix)]
    #[test]
    #[trace("FR-19430-AC-8")]
    fn unregister_run_token_artifact_is_owner_only_and_round_trips() {
        use std::os::unix::fs::MetadataExt;

        let handle = tempfile::NamedTempFile::new().unwrap();
        let token = uuid::Uuid::new_v4().to_string();
        let pending = uuid::Uuid::new_v4().to_string();
        let artifact = OpenShellRunTokenArtifact {
            current_token: Some(token.clone()),
            pending_token: Some(pending.clone()),
            client_profile: Some(relay_core::OpenShellClientProfile {
                executable: "/run/client/bin/openshell".into(),
                home: "/run/client/home".into(),
                xdg_config_home: "/run/client/config".into(),
                xdg_data_home: "/run/client/data".into(),
                xdg_state_home: "/run/client/state".into(),
            }),
        };
        write_openshell_run_token(handle.path(), &artifact).unwrap();
        let loaded = read_openshell_run_token(handle.path()).unwrap().unwrap();
        assert_eq!(loaded.current_token.as_deref(), Some(token.as_str()));
        assert_eq!(loaded.pending_token.as_deref(), Some(pending.as_str()));
        assert_eq!(loaded.client_profile, artifact.client_profile);
        let path = openshell_run_token_path(handle.path());
        assert_eq!(std::fs::metadata(path).unwrap().mode() & 0o7777, 0o600);
        remove_openshell_run_token(handle.path()).unwrap();
    }

    #[test]
    #[trace("FR-19430-AC-8")]
    fn unregister_only_network_errors_classify_the_gateway_as_unreachable() {
        assert!(gateway_unreachable(b"connect error: transport error"));
        assert!(!gateway_unreachable(b"permission denied"));
        assert!(!gateway_unreachable(b"transport error"));
        assert!(!gateway_unreachable(b"context deadline exceeded"));
        assert!(!gateway_unreachable(
            b"connect error: transport error: context deadline exceeded"
        ));
        assert!(!gateway_unreachable(b"invalid sandbox JSON"));
    }

    #[test]
    #[trace("FR-19430-AC-8")]
    fn unregister_uses_recorded_executable_and_xdg_profile() {
        let profile = relay_core::OpenShellClientProfile {
            executable: "/run/client/bin/openshell".into(),
            home: "/run/client/home".into(),
            xdg_config_home: "/run/client/config".into(),
            xdg_data_home: "/run/client/data".into(),
            xdg_state_home: "/run/client/state".into(),
        };
        let command = openshell_command(&profile);
        assert_eq!(
            command.get_program(),
            std::ffi::OsStr::new(&profile.executable)
        );
        let env = command
            .get_envs()
            .filter_map(|(name, value)| {
                value.map(|value| {
                    (
                        name.to_string_lossy().into_owned(),
                        value.to_string_lossy().into_owned(),
                    )
                })
            })
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(env.get("HOME"), Some(&profile.home));
        assert_eq!(env.get("XDG_CONFIG_HOME"), Some(&profile.xdg_config_home));
        assert_eq!(env.get("XDG_DATA_HOME"), Some(&profile.xdg_data_home));
        assert_eq!(env.get("XDG_STATE_HOME"), Some(&profile.xdg_state_home));
        let mut scrubbed = std::process::Command::new("openshell");
        scrub_openshell_overrides(
            &mut scrubbed,
            ["OPENSHELL_GATEWAY", "PATH"]
                .into_iter()
                .map(std::ffi::OsString::from),
        );
        let scrubbed = scrubbed
            .get_envs()
            .map(|(name, value)| (name.to_string_lossy().into_owned(), value.is_some()))
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(scrubbed.get("OPENSHELL_GATEWAY"), Some(&false));
        assert!(!scrubbed.contains_key("PATH"));
    }

    #[test]
    #[trace("FR-19430-AC-8")]
    fn unregister_refuses_a_redis_profile_that_differs_from_its_owner_only_handle() {
        let registered = relay_core::OpenShellClientProfile {
            executable: "/registration/bin/openshell".into(),
            home: "/registration/home".into(),
            xdg_config_home: "/registration/config".into(),
            xdg_data_home: "/registration/data".into(),
            xdg_state_home: "/registration/state".into(),
        };
        let local = relay_core::OpenShellClientProfile {
            executable: "/local/bin/openshell".into(),
            ..registered.clone()
        };
        assert!(
            select_openshell_client_profile(Some(registered.clone()), Some(&registered)).is_ok()
        );
        assert!(select_openshell_client_profile(Some(registered), Some(&local)).is_err());
        assert!(select_openshell_client_profile(Some(local.clone()), None).is_err());
        assert_eq!(
            select_openshell_client_profile(None, Some(&local)).unwrap(),
            Some(local)
        );
        assert!(
            select_openshell_client_profile(None, None)
                .unwrap()
                .is_none()
        );
    }

    #[cfg(unix)]
    #[test]
    #[trace("FR-19430-AC-8")]
    fn run_token_lock_serializes_sidecar_and_registration_updates() {
        use std::{sync::mpsc, time::Duration};

        let handle = tempfile::NamedTempFile::new().unwrap();
        let first = lock_openshell_run_token(handle.path()).unwrap();
        let path = handle.path().to_owned();
        let (send, receive) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let _second = lock_openshell_run_token(&path).unwrap();
            send.send(()).unwrap();
        });
        assert!(receive.recv_timeout(Duration::from_millis(20)).is_err());
        drop(first);
        receive.recv_timeout(Duration::from_secs(1)).unwrap();
        thread.join().unwrap();
    }

    #[test]
    #[trace("FR-19430-AC-7")]
    fn unregister_provider_readback_requires_exact_sandbox_identity_and_classifies_stopped() {
        let recipient = relay_core::OpenShellRecipient {
            gateway: "gateway-a".into(),
            workspace: "default".into(),
            sandbox_name: "native-lane".into(),
            sandbox_id: "sandbox-native-lane".into(),
            thread_id: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into(),
            lane: "hub:dev:lane".into(),
        };
        let stopped = serde_json::json!({
            "sandbox": {
                "metadata": { "name": "native-lane", "id": "sandbox-native-lane" },
                "workspace": "default",
                "status": { "phase": "Stopped" }
            }
        });
        assert_eq!(
            exact_sandbox_state(&stopped, &recipient).unwrap(),
            Some(relay_core::OpenShellLifecycleState::Stopped)
        );
        let ready = serde_json::json!({
            "sandbox": {
                "metadata": { "name": "native-lane", "id": "sandbox-native-lane" },
                "workspace": "default",
                "status": { "phase": "Ready" }
            }
        });
        assert_eq!(
            exact_sandbox_state(&ready, &recipient).unwrap(),
            Some(relay_core::OpenShellLifecycleState::Active)
        );
        let replacement = serde_json::json!({
            "sandbox": {
                "metadata": { "name": "native-lane", "id": "different-id" },
                "workspace": "default",
                "status": { "phase": "Stopped" }
            }
        });
        assert_eq!(exact_sandbox_state(&replacement, &recipient).unwrap(), None);
        assert!(exact_sandbox_state(&serde_json::json!({"unexpected": []}), &recipient).is_err());
        assert!(sandbox_list_state(&stopped, &recipient).is_err());
        assert_eq!(
            exact_sandbox_state(&serde_json::json!([]), &recipient).unwrap(),
            None
        );
        assert!(find_page_token(&serde_json::json!({"next_page_token": 17})).is_err());
        assert_eq!(
            find_page_token(&serde_json::json!({"next_page_token": ""})).unwrap(),
            Some(String::new())
        );
        let duplicate = serde_json::json!([stopped["sandbox"].clone(), stopped["sandbox"].clone()]);
        assert!(exact_sandbox_state(&duplicate, &recipient).is_err());
        let wrong_workspace = serde_json::json!({
            "sandbox": {
                "metadata": { "name": "native-lane", "id": "sandbox-native-lane" },
                "workspace": "other",
                "status": { "phase": "Stopped" }
            }
        });
        assert!(exact_sandbox_state(&wrong_workspace, &recipient).is_err());
    }
}

#[cfg(test)]
mod replay_cli_tests {
    use clap::Parser;

    use super::{Cli, Cmd};

    #[test]
    fn replay_command_requires_one_original_id_and_requests_review() {
        let parsed = Cli::try_parse_from(["agent-msg", "replay", "1740000000000-0"]).unwrap();
        assert!(
            matches!(parsed.cmd, Cmd::Replay { original_id } if original_id == "1740000000000-0")
        );
        assert!(Cli::try_parse_from(["agent-msg", "replay"]).is_err());
    }
}
