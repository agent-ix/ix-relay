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
mod assign;
mod budget;
mod claude_inbox;
mod doctor;
mod find;
mod focuses;
mod hook;
mod hook_run;
mod identity;
mod inbox_report;
mod json;
mod lane_focus;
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
    io::{self, IsTerminal, Write},
    num::NonZeroUsize,
    path::PathBuf,
    process::ExitCode,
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
enum OrdersCommand {
    /// List the orders whose ack deadline passed without `Acted`, newest first, in one
    /// request (at most 500; `truncated` says more exist).
    Expired {
        /// Print `{"orders": [...], "truncated": bool, "skipped": N, "indexed_since_ms": ms|null}`
        /// instead of plain text. `skipped` counts rows that could not be decoded and
        /// `indexed_since_ms` is when the relay began indexing expiries.
        #[arg(long)]
        json: bool,
    },
    /// Confirm, clear, or inspect the operator's all-order coverage boundary.
    Coverage {
        #[command(subcommand)]
        command: OrderCoverageCommand,
    },
}

#[derive(Subcommand)]
enum OrderCoverageCommand {
    /// Assert that every order-sending host has an index-writing agent-msg installed.
    Confirm,
    /// Clear the assertion, including before rolling a sender back.
    Clear,
    /// Show the current relay-time coverage boundary, if confirmed.
    Show,
}

#[derive(Subcommand)]
enum Cmd {
    /// Write and read the ordered per-lane assignment list: set, append, remove, reorder,
    /// show and history. Writes need `[assign] orchestrator = true` in config.toml.
    Assign(assign::AssignArgs),
    /// Report agent assignments and pauses for the dashboard; pause another lane as operator.
    Work(work::WorkArgs),
    /// Durable, revisioned named focus definitions with one owner: create, list, show,
    /// update, archive, claim and transfer. A named focus is one kind of `focus` target.
    Focuses(focuses::FocusesArgs),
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
        /// Send as an order: it has an ack deadline, and the relay records `AckExpired` and
        /// raises one escalation when the recipient shows no activity before it passes.
        #[arg(long)]
        order: bool,
        /// How long the recipient has to act, e.g. 90s or 5m (10 seconds to 24 hours).
        /// Defaults to `[send] ack_deadline` in config.toml, else 5m.
        #[arg(long, value_name = "AGE", requires = "order")]
        ack_deadline: Option<Since>,
        /// The ticket the order expects its recipient to take up (at most 64 bytes),
        /// returned in the receipt export.
        #[arg(long, value_name = "ID", requires = "order")]
        expect_ticket: Option<String>,
    },
    /// Read all retained order outcomes in a bounded enqueue-time window.
    Orders {
        #[command(subcommand)]
        command: Option<OrdersCommand>,
        /// Inclusive lower enqueue time in Unix milliseconds (required without `expired`).
        #[arg(long, requires = "until")]
        since: Option<i64>,
        /// Inclusive upper enqueue time in Unix milliseconds (required without `expired`).
        #[arg(long, requires = "since")]
        until: Option<i64>,
        /// Maximum rows to return (1 to 500).
        #[arg(long)]
        limit: Option<usize>,
        /// JSON object cursor from the previous page.
        #[arg(long)]
        cursor: Option<String>,
        /// Print the structured page as JSON.
        #[arg(long)]
        json: bool,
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
        #[arg(long, conflicts_with_all = ["focus", "servers"])]
        json: bool,
        /// Include each lane's focus (`agent-msg focus`) and its freshness.
        #[arg(long, conflicts_with = "servers")]
        focus: bool,
        /// Group registered lanes by server and show operator-set capacity.
        #[arg(long, conflicts_with = "focus")]
        servers: bool,
        /// Mark focus older than this age as stale (for example `7d` or `12h`).
        #[arg(long, default_value = "7d", requires = "focus")]
        stale_after: Since,
    },
    /// Set what this lane is on now (typed target + summary), clear it, or show a lane's focus.
    Focus(lane_focus::FocusArgs),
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
    // A hook must never fail an agent's turn with a nonzero exit, not even on a
    // bad `--as`/`AGENT_MSG_NAME` or an argv clap can't parse at all: Claude Code
    // treats exit 2 as a blocking error. `argv[1] == "hook"` is checked before
    // `Cli::parse` (which errors, and by default exits 2) runs.
    let is_hook = std::env::args().nth(1).as_deref() == Some("hook");
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(e) => {
            if is_hook {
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

    if let Cmd::Hook { kind } = cli.cmd {
        // Hooks outside Herdr are not lead hooks. Identity is established from
        // the genuine session association after the machine config is loaded.
        if std::env::var("HERDR_ENV").as_deref() != Ok("1") {
            return ExitCode::SUCCESS;
        }
        let clock = SystemClock::start();
        let spool = Spool::in_config_dir();
        // ~/.ix/relay/config.toml (AGE-2017). A hook must never break the
        // agent: a malformed file is reported on stderr and in the spool, and
        // exit stays 0, same as any other failure in `hook_run::run`.
        let settings = match relay_core::config::load_core(core_flags(&cli)) {
            Ok(settings) => settings,
            Err(e) => {
                hook_run::record_early(spool.as_ref(), &clock, Stage::Config, ErrorKind::Config);
                report::line(format_args!("agent-msg hook: {e}"));
                return ExitCode::SUCCESS;
            }
        };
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
            harness: match kind {
                HookKind::Claude => relay_core::Harness::Claude,
                HookKind::Codex => relay_core::Harness::Codex,
            },
            activity: activity_state.as_ref(),
            claude_inbox: claude_inbox.as_ref(),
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
                &mut |timeout| {
                    RelayBus::connect(
                        &settings.url.value,
                        &settings.prefix.value,
                        &settings.machine.value,
                        timeout,
                    )
                },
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
    // `focuses` reports every failure as a typed error (one JSON object with `--json`), so it
    // connects for itself.
    if let Cmd::Focuses(args) = &cli.cmd {
        return focuses::main(args, &settings);
    }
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

#[implements("FR-071-AC-12")]
#[implements("FR-012-AC-6")]
#[implements("FR-012-AC-7")]
#[implements("FR-010-AC-8")]
#[implements("FR-010-AC-9")]
#[implements("FR-039-AC-5")]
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
    let mut relay = match redial.dial(CLI_TIMEOUT) {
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
        Cmd::Work(args) => work::run(args, &mut relay, settings, &mut out)?,
        Cmd::Assign(args) => assign::run(args, &mut relay, settings, &mut out)?,
        Cmd::Orders {
            command: Some(OrdersCommand::Expired { json }),
            since,
            until,
            limit,
            cursor,
            json: parent_json,
        } => {
            if since.is_some()
                || until.is_some()
                || limit.is_some()
                || cursor.is_some()
                || parent_json
            {
                return Err("agent-msg orders expired does not accept listing options (--since, --until, --limit, --cursor, or parent --json)".into());
            }
            let report = retry::read(&mut relay, &redial, |r| Ok(r.expired_orders()?))?;
            if json {
                json::write_line(&mut out, &report)?;
            } else {
                for o in &report.orders {
                    writeln!(
                        out,
                        "{} {} ticket={} last={} escalation={}",
                        o.original_id,
                        o.recipient,
                        o.expect_ticket.as_deref().unwrap_or("-"),
                        o.last_state,
                        o.escalation.as_str()
                    )?;
                }
                if report.skipped > 0 {
                    writeln!(out, "skipped: {} undecodable rows", report.skipped)?;
                }
                if report.truncated {
                    writeln!(out, "truncated: more expired orders exist")?;
                }
            }
        }
        Cmd::Orders {
            command: Some(OrdersCommand::Coverage { command }),
            since,
            until,
            limit,
            cursor,
            json,
        } => {
            if since.is_some() || until.is_some() || limit.is_some() || cursor.is_some() || json {
                return Err("agent-msg orders coverage does not accept listing options (--since, --until, --limit, --cursor, or --json)".into());
            }
            match command {
                OrderCoverageCommand::Confirm => {
                    let since = relay.confirm_orders_complete_since()?;
                    writeln!(out, "order coverage confirmed since {since} (relay time)")?;
                }
                OrderCoverageCommand::Clear => {
                    let cleared = relay.clear_orders_complete_since()?;
                    if cleared {
                        writeln!(out, "order coverage confirmation cleared")?;
                    } else {
                        writeln!(out, "order coverage was not confirmed")?;
                    }
                }
                OrderCoverageCommand::Show => {
                    let since = relay.orders_complete_since()?;
                    match since {
                        Some(since) => writeln!(out, "orders_all_complete_since_ms: {since}")?,
                        None => writeln!(out, "orders_all_complete_since_ms: null")?,
                    }
                }
            }
        }
        Cmd::Orders {
            command: None,
            since,
            until,
            limit,
            cursor,
            json,
        } => {
            let (Some(since), Some(until)) = (since, until) else {
                return Err("agent-msg orders requires --since and --until".into());
            };
            let cursor = cursor
                .map(|value| {
                    serde_json::from_str::<relay_core::receipts::OrderCursor>(&value).map_err(
                        |_| {
                            io::Error::new(
                                io::ErrorKind::InvalidInput,
                                "invalid order cursor JSON; expected enqueued_at and order_id",
                            )
                        },
                    )
                })
                .transpose()?;
            let request = relay_core::receipts::OrderListRequest::new(
                since,
                until,
                limit.unwrap_or(500),
                cursor,
            )
            .map_err(io::Error::other)?;
            let page = retry::read(&mut relay, &redial, |r| Ok(r.orders(&request)?))?;
            if json {
                json::write_line(&mut out, &page)?;
            } else {
                for order in &page.orders {
                    writeln!(
                        out,
                        "{} {} state={} expired={} deadline_at={}",
                        order.order_id,
                        order.recipient,
                        order.state,
                        order.expired,
                        order.deadline_at
                    )?;
                }
                writeln!(out, "oldest_available_at: {:?}", page.oldest_available_at)?;
                writeln!(out, "complete: {}", page.complete)?;
                if let Some(reason) = &page.incomplete_reason {
                    writeln!(out, "incomplete_reason: {reason}")?;
                }
                if page.skipped > 0 {
                    writeln!(out, "skipped: {} unreadable indexed rows", page.skipped)?;
                }
                if let Some(cursor) = &page.next_cursor {
                    writeln!(
                        out,
                        "truncated: next_cursor={}",
                        serde_json::to_string(cursor)?
                    )?;
                }
            }
        }
        Cmd::Send {
            to,
            text: _,
            file: _,
            order,
            ack_deadline,
            expect_ticket,
        } => {
            let order = order
                .then(|| order_spec(ack_deadline, expect_ticket))
                .transpose()
                .map_err(|error| send_result::failure(send_result::Stage::Body, error))?;
            let mut resolved = resolve_send_target(&mut relay, &settings.machine.value, &to)
                .map_err(|error| send_result::failure(send_result::Stage::Resolve, error))?;
            let broadcast = matches!(resolved.target, relay_core::Target::All);
            let unreadable = resolved.unreadable;
            let mut msg = Message {
                from: (|| -> Result<AgentName, BoxError> {
                    let id = me(None, &mut relay, &settings.machine.value)?;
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
            };
            if order.is_some() && broadcast {
                return Err(send_result::failure(
                    send_result::Stage::Body,
                    "an order goes to one lane, not to all".into(),
                ));
            }
            // The order's deadline, unacted count and Acted are kept per lane address: a
            // recipient that is not a verified server:workspace:tab lane cannot take one.
            if order.is_some() && resolved.directory.is_none() {
                return Err(send_result::failure(
                    send_result::Stage::Body,
                    "an order goes to a lane address server:workspace:tab".into(),
                ));
            }
            let recipients = enqueue_resolved(&mut relay, &mut resolved, &mut msg, order.as_ref())
                .map_err(|error| send_result::failure(send_result::Stage::Enqueue, error.into()))?;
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
                    writeln!(out, "queued for {}: {}", many.len(), names.join(", "))?;
                }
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
                        book.render(message)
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
            let name = me(None, &mut relay, &settings.machine.value)?;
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
            let name = me(None, &mut relay, &settings.machine.value)?;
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
            let name = me(None, &mut relay, &settings.machine.value)?;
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
                    writeln!(out, "{} {}", clock(m.sent_at_ms), book.render(m))?;
                }
            }
            for e in &popped.rejected {
                eprintln!("agent-msg: dropped one inbox entry: {e}");
            }
        }
        Cmd::Who {
            json,
            focus,
            servers,
            stale_after,
        } => {
            if json {
                let registrations = relay.agents()?.into_registrations_reporting(|skipped| {
                    eprintln!("agent-msg who: {skipped}");
                });
                let document = status_request::who_json(&mut relay, registrations)?;
                json::write_line(&mut out, &document)?;
            } else if focus {
                status_request::focus_list(&mut relay, stale_after, &mut out)?;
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
        Cmd::Focus(args) => lane_focus::run(args, &mut relay, settings, &mut out)?,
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
            status_request::request(lanes, &mut relay, &settings.machine.value, &mut out)?;
        }
        Cmd::StatusReply(args) => {
            status_request::reply(args, &mut relay, &settings.machine.value, &mut out)?;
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
        Cmd::Register { kind, claim, pane } => {
            if let Some(address) = claim {
                require_interactive_claim(io::stdin().is_terminal(), io::stdout().is_terminal())?;
                let pane = pane
                    .ok_or("--pane is required with --claim")?
                    .parse::<PaneId>()?;
                let address = relay_ops::enrollment::validate_address(&address)?;
                let registration = identity::claim_socket_placement(
                    &mut relay,
                    &settings.machine.value,
                    &address,
                    &pane,
                )?;
                let address = display_book(&mut relay, &redial).label(&registration.name);
                writeln!(out, "claimed {address}")?;
                return Ok(());
            }
            let _ = kind;
            let name = me(None, &mut relay, &settings.machine.value)?;
            let address = display_book(&mut relay, &redial).label(&name);
            writeln!(out, "registered {address}")?;
        }
        Cmd::Escalate {
            ticket,
            context,
            option,
            recommend,
        } => {
            let name = me(None, &mut relay, &settings.machine.value)?;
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
            let outcome = escalate::run_resolve(
                &mut relay,
                &RealLinear::new(),
                &id,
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
                derive_or_hint(r, &settings.machine.value)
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
        Cmd::Hook { .. } | Cmd::Doctor { .. } | Cmd::Focuses(_) => {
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

/// [`identity::derive`], with a way out added to the collision error: the
/// derived name is held by another live lead, so this one must be told a name.
fn derive_or_hint(
    relay: &mut Relay,
    machine: &MachineName,
) -> Result<Option<identity::Identity>, BoxError> {
    identity::derive(relay, machine).map_err(|e| match e {
        identity::IdentityError::Relay(e) => e.into(),
    })
}

/// Resolves this invocation's identity: `--as`/`AGENT_MSG_NAME` verbatim
/// when set, else a name derived from this pane's herdr location
/// ([`identity::derive`], AGE-2018).
fn me(
    explicit_name: Option<&str>,
    relay: &mut Relay,
    machine: &MachineName,
) -> Result<AgentName, BoxError> {
    let _ = explicit_name; // Preserved environment metadata, never a routing identity.
    // AGE-2018 PR review, finding 11: a genuine Redis failure inside
    // `derive` must surface as itself, not get relabeled "set
    // AGENT_MSG_NAME" — that message is only for the real "not a lead" case
    // (`Ok(None)`).
    match derive_or_hint(relay, machine)? {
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
fn inbox_peek_target(
    relay: &mut Relay,
    redial: &retry::Redial,
    address: Option<&relay_core::Address>,
    machine: &MachineName,
) -> Result<AgentName, BoxError> {
    let Some(address) = address else {
        return me(None, relay, machine);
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
        herdr_pane,
        place,
        last_seen_ms: now_ms(),
    }
}

/// Who `send` is addressed to, and the registry when resolving it had to read it.
struct SendTarget {
    directory: Option<relay_core::DirectoryRecipient>,
    target: relay_core::Target,
    /// Verified recipient metadata gathered during address resolution.
    registry: Option<Vec<Registration>>,
    /// The named lead's record exists but this binary cannot read it.
    unreadable: bool,
    /// The unique live recipient enrolled by address resolution.
    recipient: Option<Registration>,
}

/// Retry only an atomic directory rejection, which proves nothing was queued.
/// Transport timeouts remain uncertain and are never automatically retried.
fn enqueue_resolved(
    relay: &mut Relay,
    resolved: &mut SendTarget,
    msg: &mut Message,
    order: Option<&relay_core::receipts::OrderSpec>,
) -> relay_core::Result<Vec<AgentName>> {
    if matches!(msg.to, relay_core::Target::All) {
        return relay.send_directory_broadcast(msg);
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    loop {
        let Some(proof) = &resolved.directory else {
            return relay.send_as(msg, order);
        };
        match relay.send_directory_as(msg, proof, order) {
            Err(relay_core::Error::DirectoryChanged) if std::time::Instant::now() < deadline => {
                let address = proof
                    .registration
                    .full_address()
                    .ok_or(relay_core::Error::DirectoryChanged)?;
                let relay_core::DirectoryRead::Unique(next) =
                    relay.directory_recipient(&address)?
                else {
                    return Err(relay_core::Error::DirectoryChanged);
                };
                msg.to = relay_core::Target::Agent(next.registration.name.clone());
                resolved.recipient = Some(next.registration.clone());
                resolved.registry = Some(vec![next.registration.clone()]);
                resolved.directory = Some(*next);
            }
            result => return result,
        }
    }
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
fn resolve_send_target(
    relay: &mut Relay,
    machine: &MachineName,
    input: &str,
) -> Result<SendTarget, BoxError> {
    if input == "all" {
        if !relay.directory_available(machine)? {
            relay_ops::enrollment::refresh_local_directory(relay, machine)?;
        }
        return Ok(SendTarget {
            directory: None,
            target: relay_core::Target::All,
            registry: None,
            unreadable: false,
            recipient: None,
        });
    }
    let address = if let Some(relative) = input.strip_prefix(':') {
        let identity = identity::derive(relay, machine)?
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
    Ok(SendTarget {
        directory: Some(directory),
        target: relay_core::Target::Agent(recipient.name.clone()),
        registry: Some(vec![recipient.clone()]),
        unreadable: false,
        recipient: Some(recipient),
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

/// The order an `--order` send makes: the deadline from `--ack-deadline`, else
/// `[send] ack_deadline` of the config file, else five minutes.
fn order_spec(
    ack_deadline: Option<Since>,
    expect_ticket: Option<String>,
) -> Result<relay_core::receipts::OrderSpec, BoxError> {
    let age = match ack_deadline {
        Some(since) => since,
        None => {
            let file = relay_core::config::load_file()?
                .unwrap_or(relay_core::config::FileConfig::default());
            match file.send.ack_deadline_text()? {
                Some(text) => text
                    .parse::<Since>()
                    .map_err(|e| format!("[send] ack_deadline: {e}"))?,
                None => Since(Duration::from_millis(
                    relay_core::receipts::ORDER_ACK_DEFAULT_MS.unsigned_abs(),
                )),
            }
        }
    };
    let ms = i64::try_from(age.0.as_millis()).unwrap_or(i64::MAX);
    Ok(relay_core::receipts::OrderSpec::new(ms, expect_ticket)?)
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
