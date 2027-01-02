//! `relay-watcher`: one process per machine that gets queued mail to team leads.
//!
//! This watches the leads registered on this machine (see [`relay_core::config`],
//! AGE-2017) that have a non-empty inbox, and hands each batch to one of two
//! transports (see [`deliver::Route`]). A Claude Code session that has an inbox
//! socket receives it only through that socket, whatever its pane is doing, and
//! its hooks leave the mail to this watcher (FR-044). A lead with no socket at
//! all is typed into through `herdr agent prompt` while it is idle or done,
//! because a lead sitting idle between turns runs no hook, so nothing else wakes
//! it.
//!
//! # Waking
//!
//! The watcher does not poll on a timer. Every send appends to the message log
//! stream, so [`RedisBus::wait`] blocks on `XREAD BLOCK` for it and a message
//! is looked at as soon as it is sent. Two timers cover what a send cannot:
//! a lead left for its hook (working, blocked, mid-turn) has mail queued and
//! nothing new coming, so it has its own retry timer ([`WatcherState::retry_at`],
//! every `interval_secs`); and a backup sweep (`--sweep-secs`) looks at every
//! lead regardless, so a wake lost to a dropped connection or a restarted Redis
//! costs seconds, not a message. A new connection reads the log's tail *before*
//! its first sweep, so a send in between still wakes the next wait.
//!
//! The process never exits because Redis is unhealthy: [`supervise`] retries
//! forever with capped backoff. The only exits are a command-line error and a
//! configuration error at startup (and `--once`, which is for manual checks), and a
//! clean stop on SIGTERM or SIGINT, noticed at the next turn of the loop (a call the
//! signal interrupts is not logged or recorded as a failure).

macro_rules! eprintln {
    ($($arg:tt)*) => {{
        let timestamp = jiff::Timestamp::now().strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string();
        std::eprintln!("[{timestamp}] {}", format_args!($($arg)*));
    }};
}

mod codex;
#[cfg(test)]
mod codex_lane_tests;
mod deliver;
mod directory_source;
mod episodes;
mod fleet;
mod herdr;
mod herdr_gate;
mod last_seen;
mod liveness;
mod otlp;
#[cfg(test)]
mod registration_freshness_tests;
mod relink;
mod scoped_wake;
mod socket;
mod state_file;
mod stranded;
mod supervise;
#[cfg(test)]
mod test_support;
mod waits;
mod watch;
// This plan is defined behind M57 admission; no production caller can create
// a cycle while the authenticated claim source is unavailable.
#[allow(dead_code)]
mod watch_cycle;

use std::{
    cell::OnceCell,
    collections::{HashMap, HashSet},
    num::NonZeroUsize,
    process::ExitCode,
    sync::mpsc::{self, Receiver, SyncSender},
    thread::JoinHandle,
    time::{Duration, Instant},
};

use clap::Parser;
use ix_trace_rs::implements;
use relay_core::{
    AddressBook, AgentName, Claim, MachineName, Message, Now, PaneId, PlaceRefresh, Popper, Relay,
    SessionId, Target,
};

use crate::{
    deliver::{DeliverError, Deliverer},
    episodes::Episodes,
    herdr::{Herdr, RealHerdr},
    liveness::{HeartbeatConfig, Liveness},
    state_file::StateFile,
    supervise::{Bus, Supervisor, SystemClock, Wake},
    waits::Waits,
    watch::{Inbox, OrderPop, Outcome, PopOutcome, PoppedBatch, try_deliver},
};

/// Most messages popped from an inbox in one poll; a batch is also held to
/// [`MAX_PROMPT_BYTES`] by the pop itself, see [`RelayInbox::pop`].
const BATCH: NonZeroUsize = NonZeroUsize::new(50).expect("50 is non-zero");
/// One original message per native Codex turn keeps the reply's sender exact.
const NATIVE_BATCH: NonZeroUsize = NonZeroUsize::MIN;

/// How large one `herdr agent prompt` payload is allowed to get: the byte
/// budget of [`Relay::pop_inbox_budget`], which counts each message as it
/// renders (signature with the longest sender label, indented continuation
/// lines, the newline joining messages). Messages beyond it stay queued for the
/// next poll rather than being typed in as one giant paste (AGE-2013's PR
/// review, finding 1). Only the first message of a batch can push it past this,
/// since it is always taken; one message is at most `MAX_MESSAGE_BYTES` of text.
const MAX_PROMPT_BYTES: usize = 16 * 1024;

/// Connect/read/write timeout for each Redis call this process makes.
const REDIS_TIMEOUT: Duration = Duration::from_secs(3);

/// The OpenShell path has bounded sandbox-get (8s), resume (30s), and
/// post-resume identity-check (8s) subprocess calls. Keep a slightly larger
/// end-to-end budget for preparation and Redis round trips as well.
const NATIVE_DELIVERY_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Parser)]
#[command(
    name = "relay-watcher",
    version,
    args_conflicts_with_subcommands = true,
    about = "Wakes idle team leads on this machine by typing ix-relay messages in through herdr."
)]
struct Cli {
    /// Redis URL of the bus. Defaults come from `~/.ix/relay/config.toml`,
    /// then `IX_RELAY_URL`, then `redis://127.0.0.1:6379`.
    #[arg(long, global = true)]
    url: Option<String>,
    /// Redis key prefix, matching `agent-msg`'s. Defaults come from
    /// `~/.ix/relay/config.toml`, then `IX_RELAY_PREFIX`, then
    /// [`relay_core::DEFAULT_PREFIX`].
    #[arg(long, global = true)]
    prefix: Option<String>,
    /// How soon to look again at a lead that has messages queued but was left
    /// for its own hook (mid-turn, blocked). New messages wake the watcher at
    /// once whatever this is. Defaults come from `~/.ix/relay/config.toml`'s
    /// `[watcher] interval_secs`, then `IX_RELAY_WATCHER_INTERVAL_SECS`, then 2.
    #[arg(long)]
    interval_secs: Option<u64>,
    /// How long after everything was last looked at the backup sweep looks
    /// again, in seconds. Sends wake the watcher at once, so this only bounds
    /// the cost of a lost wake and the age of the state file.
    #[arg(long, default_value_t = DEFAULT_SWEEP_SECS)]
    sweep_secs: u64,
    /// Run a single sweep and exit, instead of looping forever. For manual
    /// checks and tests; the systemd/launchd units never pass this. Exits
    /// nonzero if that one sweep couldn't even reach Redis.
    #[arg(long)]
    once: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(clap::Subcommand)]
enum Command {
    /// Deliver build wakes for explicit lanes of a single program.
    CodexWake(scoped_wake::Args),
    /// List or remove ix-relay messages waiting unread in this host's Codex queues.
    CodexQueue(codex::queue_admin::Args),
}

/// The decodable registrations of `list`, logging each undecodable record once
/// (tracked in `reported`, by hash field) rather than on every read. A record
/// that decodes again is forgotten, so breaking again logs again.
fn decodable(
    list: relay_core::AgentList,
    reported: &mut HashSet<String>,
) -> (Vec<relay_core::Registration>, Vec<relay_core::Salvage>) {
    reported.retain(|field| list.skipped.iter().any(|s| s.field == *field));
    // What the prune rule needs from the records this binary refuses (AGE-2027).
    let salvaged = list
        .skipped
        .iter()
        .filter_map(relay_core::SkippedRegistration::salvage)
        .collect();
    let regs = list.into_registrations_reporting(|skipped| {
        if reported.insert(skipped.field.clone()) {
            eprintln!("relay-watcher: {skipped}");
        }
    });
    (regs, salvaged)
}

/// Handles a failure while serving one lead. A connection-level error is
/// returned so the tick ends and the connection is dropped (its state is
/// unknown: after a timeout the server's late reply is still on the wire). Any
/// other error is that lead's alone: logged with `context`, and the tick goes
/// on with the next lead.
fn per_lead(err: relay_core::Error, context: impl std::fmt::Display) -> relay_core::Result<()> {
    if err.is_connection() {
        return Err(err);
    }
    eprintln!("relay-watcher: {context}: {err}");
    Ok(())
}

/// State carried across ticks, so "once per episode" (blocked notifications,
/// stale-registration, no-agent and herdr-error log lines) means what it says
/// instead of firing every tick. Nothing in it outlives the registry: each tick
/// keeps only leads it saw ([`Episodes::retain_present`]) and only records
/// still reported.
struct WatcherState {
    /// Resumes bounded maintenance across the entire dead-letter keyspace.
    dead_letter_cursor: u64,
    /// Ticks so far, for the fair rotation of the order leads are looked at in.
    rotation: usize,
    /// The condition each local lead is currently in, if any.
    episodes: Episodes,
    /// Registry records already reported as undecodable (by hash field), so a
    /// record a newer binary wrote is logged once, not on every tick.
    skipped_reported: HashSet<String>,
    /// Whether the herdr entries this binary could not decode are already
    /// reported for the current episode.
    dropped_reported: bool,
    /// Whether the failure to read herdr's layout is already reported for the
    /// current episode: one line when it starts, none per refresh, one when it ends.
    layout_failed_reported: bool,
    /// Leads whose relink is refused for a lasting reason, reported once (see
    /// [`relink::Reported`]).
    relink_reported: relink::Reported,
    /// What the stranded-mail pass remembers between refreshes (FR-053).
    stranded: stranded::Stranded,
    /// When each lead's last rename event was recorded, so a flapping label is one
    /// event per [`RENAME_EVENT_GAP`], not one per refresh.
    last_rename_event: HashMap<AgentName, Instant>,
    /// Leads whose renames inside that gap were left out of the stream, reported
    /// once while it lasts.
    rename_gap_reported: HashSet<AgentName>,
    /// When [`refresh_places`] last read herdr's layout; `None` before the
    /// first tick, so it runs immediately.
    last_place_refresh: Option<Instant>,
    /// Why the running tick runs: what it looks at (see [`Wake`]).
    wake: Wake,
    /// When each lead that had mail queued is next looked at again. A lead with
    /// an empty inbox has no entry: only a send can give it work, and a send
    /// wakes the watcher.
    retry_at: HashMap<AgentName, Instant>,
    /// How long after looking at a lead with mail to look again.
    retry_every: Duration,
    /// When the backup sweep is next due.
    next_sweep: Instant,
    /// The newest message-log entry known to be looked at, where the next wait
    /// listens from. `None` when the log cannot be followed (a key of the wrong
    /// type, an ACL refusing it): the watcher then runs on its timers alone.
    log_id: Option<String>,
    /// Whether the "cannot follow the log" line was printed for this condition.
    degraded_logged: bool,
    /// How long after everything was last looked at the backup sweep looks again.
    sweep_every: Duration,
    /// The registry as last read and when, reused by wakes and retries within
    /// [`REGISTRY_TTL`] so a busy bus does not cost a whole-registry read per send.
    registry: Option<(Instant, Vec<relay_core::Registration>)>,
    /// What can be read of the records the last full read refused, so they are
    /// pruned like any other stale registration (see [`prune_refused`]).
    refused: Vec<relay_core::Salvage>,
    /// When a registry served from the cache is looked at again in full, so a
    /// lead registered meanwhile is not missed until the sweep.
    registry_recheck_at: Option<Instant>,
    /// Each local lead's inbox length as of the last tick that saw it: a wake
    /// looks at a lead only when it has grown (or has no timer).
    last_len: HashMap<AgentName, usize>,
    /// When each lead was last looked at with herdr, capping a wake's spawns.
    last_examined: HashMap<AgentName, Instant>,
    /// When each old registration was last checked for pruning, so a lead idle
    /// for a day costs a herdr call every [`PRUNE_RECHECK_EVERY`], not every tick.
    prune_checked: HashMap<AgentName, Instant>,
    /// Leads whose in-flight reap is failing or stuck, so a persistent trouble is
    /// logged once when it starts and once when it ends, not on every sweep.
    reap_trouble: HashSet<AgentName>,
    /// Mail waiting for its lead's inbox socket, announced once per stretch.
    waits: Waits,
    /// The heartbeat, the herdr check and the registration refresh (AGE-2033).
    live: Liveness,
    /// The OTLP metrics push (FR-045); disabled when no endpoint is configured.
    otlp: otlp::Publisher,
    /// The host collector (FR-069); `None` for `--once`.
    fleet: Option<fleet::Collector>,
    /// Local handoff is enabled only for the production watcher, never default fixtures/--once.
    activity_spool: Option<relay_core::activity_spool::ActivitySpool>,
    /// A single native command runs away from the shared watcher tick.
    native_worker: Option<NativeWorker>,
    /// The worker owns its own connection; it never borrows the tick's socket.
    native_connection: Option<(String, String)>,
    /// The popped batch stays in its existing Redis in-flight record until the
    /// worker result is settled by a later tick.
    native_pending: Option<NativePending>,
    /// Fairly rotates bounded settlement across retired native queue tombstones.
    retired_native_cursor: usize,
    /// Distinguishes delivery attempts even when a lease is redelivered.
    native_attempt_seq: u64,
}

struct NativeWorker {
    tx: SyncSender<NativeTask>,
    rx: Receiver<NativeResult>,
    _thread: JoinHandle<()>,
}

struct NativeTask {
    recipient: relay_core::OpenShellRecipient,
    exec_env: Vec<relay_core::OpenShellExecEnv>,
    lead: AgentName,
    batch: relay_core::BatchId,
    attempt_id: u64,
    book: AddressBook,
}

struct NativeResult {
    lead: AgentName,
    batch: relay_core::BatchId,
    attempt_id: u64,
    completed_at: Instant,
    result: Result<deliver::OpenShellDelivery, deliver::DeliverError>,
}

#[implements("FR-19430-AC-4")]
fn native_diagnostic_line(
    task: &NativeTask,
    diagnostic: &relay_core::native_operation::NativeFailureDiagnostic,
) -> String {
    let observation = relay_core::native_operation::NativeDeliveryDiagnostic {
        operation: relay_core::native_operation::NativeOperation::binding_key(
            &task.lead,
            task.batch.get(),
            task.attempt_id,
        ),
        attempt_id: task.attempt_id,
        diagnostic: diagnostic.clone(),
    };
    match observation.to_log_line() {
        Ok(line) => line,
        Err(_) => format!(
            "native delivery diagnostic encoding failed for {} attempt {}",
            observation.operation, task.attempt_id
        ),
    }
}

#[implements("FR-081-AC-5")]
fn prepare_native_task(
    relay: &mut Relay,
    task: &NativeTask,
) -> Result<Option<deliver::PreparedDelivery>, DeliverError> {
    let snapshot = relay
        .prepare_openshell_delivery(&task.lead, task.batch, &task.recipient)
        .map_err(|error| DeliverError::Deferred(error.to_string()))?;
    // A no-survivor result is not provider acceptance and must never fabricate an ack.
    if snapshot.messages.is_empty() {
        return Err(DeliverError::Deferred(
            "native final preparation withheld every entry".into(),
        ));
    }
    if snapshot.recovery_orders.len() != snapshot.messages.len() {
        return Err(DeliverError::Deferred(
            "native recovery fence rows do not align with surviving messages".into(),
        ));
    }
    let recovery_order = snapshot
        .recovery_orders
        .iter()
        .all(|is_recovery| *is_recovery);
    if snapshot
        .recovery_orders
        .iter()
        .any(|is_recovery| *is_recovery)
        && !recovery_order
    {
        return Err(DeliverError::Deferred(
            "native recovery batch lacks one typed fence per prepared message".into(),
        ));
    }
    if recovery_order {
        let claims = snapshot
            .claims
            .iter()
            .cloned()
            .collect::<Option<Vec<_>>>()
            .filter(|claims| claims.len() == snapshot.messages.len())
            .ok_or_else(|| {
                DeliverError::NotSent(
                    "native recovery route lacks an exact original and claim identity".into(),
                )
            })?;
        for claim in &claims {
            if !relay
                .recovery_order_current(&task.lead, claim)
                .map_err(|error| {
                    DeliverError::Deferred(format!(
                        "native recovery fence recheck could not complete: {error}"
                    ))
                })?
            {
                return Err(DeliverError::Deferred(
                    "native recovery fence or current M14 binding changed before submit".into(),
                ));
            }
        }
    }
    let message = if recovery_order {
        relay_core::route::MessageRouteKind::RecoveryOrder
    } else if snapshot
        .messages
        .iter()
        .any(|message| message.event_kind() == relay_core::EventKind::AssignmentOrder)
    {
        relay_core::route::MessageRouteKind::ManagedAssignment
    } else {
        relay_core::route::MessageRouteKind::Ordinary
    };
    let decision = relay_core::route::select_route(relay_core::route::RouteFacts {
        message,
        recipient: relay_core::route::RecipientRouteKind::OpenShell,
        harness: relay_core::route::HarnessRouteKind::Other,
        socket_connected: false,
        codex_app_server_reachable: false,
        codex_home_resolved: false,
        r04_qualified: false,
        opencode_plugin_receipt: false,
        forced_herdr: false,
        pane_ready: false,
        managed_authority: relay_core::route::managed_authority(&snapshot.states),
    });
    match decision {
        relay_core::route::RouteDecision::Select(relay_core::route::RouteId::R11)
        | relay_core::route::RouteDecision::SelectDelegate {
            route: relay_core::route::RouteId::R15,
            delegate: relay_core::route::RouteId::R11,
        } => {}
        relay_core::route::RouteDecision::Hold(why) => {
            return Err(DeliverError::Deferred(format!(
                "OpenShell route held after final preparation: {why:?}"
            )));
        }
        relay_core::route::RouteDecision::Refuse(why) => {
            return Err(DeliverError::NotSent(format!(
                "OpenShell route refused after final preparation: {why:?}"
            )));
        }
        other => {
            return Err(DeliverError::Deferred(format!(
                "OpenShell adapter cannot carry route decision {other:?}"
            )));
        }
    }
    for (index, claim) in snapshot.claims.iter().enumerate() {
        let claim = claim.as_ref().ok_or_else(|| {
            DeliverError::NotSent("native M19 route has no exact original claim".into())
        })?;
        let (route, delegate) = if snapshot.recovery_orders[index] {
            (
                relay_core::route::RouteId::R15,
                Some(relay_core::route::RouteId::R11),
            )
        } else {
            (relay_core::route::RouteId::R11, None)
        };
        relay
            .prepare_route_attempt(&task.lead, task.batch, claim, route, delegate)
            .and_then(|_| {
                relay.transition_route_attempt(
                    claim,
                    relay_core::route::RouteAttemptState::Submitting,
                )
            })
            .map_err(|error| {
                DeliverError::Deferred(format!("native M19 attempt could not be fenced: {error}"))
            })?;
    }
    if !relay
        .reserve_native_operation(&task.lead, task.batch, task.attempt_id, &task.recipient)
        .map_err(|error| DeliverError::Deferred(error.to_string()))?
    {
        return Err(DeliverError::Deferred(
            "original native operation is already reserved; execution held".into(),
        ));
    }
    Ok(Some(snapshot.render(&task.book).into()))
}

#[implements("FR-19430-AC-4", "FR-19430-AC-5", "FR-19430-AC-7")]
fn persist_native_result(
    relay: &mut Relay,
    task: &NativeTask,
    result: &Result<deliver::OpenShellDelivery, DeliverError>,
) -> relay_core::Result<()> {
    use relay_core::native_operation::{NativeOperation, NativeOutcome};
    let key = NativeOperation::binding_key(&task.lead, task.batch.get(), task.attempt_id);
    // A rejected preflight has no possible execution and needs no operation record.
    if !relay
        .native_operations()?
        .iter()
        .any(|operation| operation.key() == key)
    {
        if result.is_ok() {
            return Err(relay_core::Error::DeliveryPreparation(
                "completed native output lacks original operation custody",
            ));
        }
        return Ok(());
    }
    let (outcome, unavailable) = match result {
        Ok(delivery) => (
            NativeOutcome::Completed {
                output: delivery.output.clone(),
                reply: delivery.reply.clone(),
            },
            delivery.recipient_unavailable.as_deref(),
        ),
        Err(DeliverError::NotSent(_)) => (
            NativeOutcome::NotSent {
                undeliverable: false,
            },
            None,
        ),
        Err(DeliverError::Undeliverable(_)) => (
            NativeOutcome::NotSent {
                undeliverable: true,
            },
            None,
        ),
        Err(_) => (NativeOutcome::Ambiguous, None),
    };
    relay.complete_native_operation(&key, &outcome, unavailable)?;
    let attempts = relay.native_operations()?;
    let Some(operation) = attempts.iter().find(|operation| operation.key() == key) else {
        return Err(relay_core::Error::DeliveryPreparation(
            "native attempt vanished before M19 settlement",
        ));
    };
    for original in &operation.originals {
        let claim = relay_core::delivery::DeliveryClaim {
            original_id: original.original_id.clone(),
            attempt_id: original.receipt_attempt.clone(),
        };
        let statuses = match &outcome {
            NativeOutcome::Completed { .. } => vec![
                relay_core::route::RouteAttemptState::Accepted,
                relay_core::route::RouteAttemptState::AwaitingProof,
            ],
            NativeOutcome::NotSent { .. } => Vec::new(),
            NativeOutcome::PossibleExec | NativeOutcome::Ambiguous => {
                vec![relay_core::route::RouteAttemptState::Ambiguous]
            }
        };
        for status in statuses {
            relay.transition_route_attempt(&claim, status)?;
        }
    }
    Ok(())
}

struct NativePending {
    lead: AgentName,
    batch: PoppedBatch,
    thread_id: String,
    original_ids: Vec<Option<String>>,
    completion: Option<Result<deliver::OpenShellDelivery, deliver::DeliverError>>,
    timed_out: bool,
    worker_finished: bool,
    attempt_id: u64,
    started_at: Instant,
    reply_sent: HashSet<String>,
}

#[implements("FR-19430-AC-4")]
fn native_reply_idempotency_key(thread_id: &str, original_id: &str) -> String {
    format!("native-reply:{thread_id}:{original_id}")
}

#[implements("FR-19430-AC-6")]
fn queue_native_task(tx: &SyncSender<NativeTask>, task: NativeTask) -> bool {
    tx.try_send(task).is_ok()
}

#[implements("FR-19430-AC-7")]
fn settle_one_retired_native(relay: &mut Relay, name: &AgentName) -> relay_core::Result<bool> {
    // Legacy leases have no durable possible-exec correlation. Retirement cannot
    // turn their unknown original effect into an undeliverable/no-exec result.
    if relay.inflight_len(name)? > 0 {
        return Ok(false);
    }
    if relay.inbox_len(name)? == 0 {
        return Ok(false);
    }
    let popped =
        relay.pop_inbox_budget(name, BATCH, MAX_PROMPT_BYTES, Claim::new(Popper::Watcher))?;
    if let Some(batch) = popped.batch {
        relay.dead_letter_batch(
            name,
            batch,
            Popper::Watcher,
            relay_core::receipts::DeadLetterReason::Undeliverable,
        )?;
        return Ok(true);
    }
    Ok(false)
}

#[implements("FR-19430-AC-7")]
fn next_retired_native<'a>(
    retired: &'a HashSet<AgentName>,
    cursor: &mut usize,
) -> Option<&'a AgentName> {
    let mut ordered = retired.iter().collect::<Vec<_>>();
    ordered.sort_by(|left, right| left.as_str().cmp(right.as_str()));
    if ordered.is_empty() {
        return None;
    }
    let index = *cursor % ordered.len();
    *cursor = index.wrapping_add(1);
    Some(ordered[index])
}

#[implements("FR-19430-AC-4", "FR-19430-AC-5", "FR-19430-AC-6")]
fn settle_native_pending(
    relay: &mut Relay,
    state: &mut WatcherState,
    log: &mut impl FnMut(String),
) {
    let Some(mut pending) = state.native_pending.take() else {
        return;
    };
    let key = relay_core::native_operation::NativeOperation::binding_key(
        &pending.lead,
        pending.batch.batch.get(),
        pending.attempt_id,
    );
    match relay.native_operations() {
        Ok(operations) if operations.iter().any(|operation| operation.key() == key) => {
            match relay.settle_native_operation(&key) {
                Ok(true) => {
                    state.waits.delivered(&pending.lead);
                    state.last_len.remove(&pending.lead);
                }
                Ok(false) => state.native_pending = Some(pending),
                Err(error) => {
                    log(format!(
                        "{}: original native settlement retained: {error}",
                        pending.lead
                    ));
                    state.native_pending = Some(pending);
                }
            }
            return;
        }
        Ok(_) => {}
        Err(error) => {
            log(format!(
                "{}: original native journal unreadable; settlement held: {error}",
                pending.lead
            ));
            state.native_pending = Some(pending);
            return;
        }
    }
    let mut retain = false;
    let completion = pending.completion.clone();
    match completion.as_ref() {
        Some(Ok(delivery)) => {
            let mut sender_gone = false;
            for (index, message) in pending.batch.messages.iter().enumerate() {
                let Some(original_id) = pending.original_ids.get(index).and_then(Option::as_deref)
                else {
                    log(format!(
                        "{}: native source lacks a stable receipt identity; batch remains in flight",
                        pending.lead
                    ));
                    retain = true;
                    break;
                };
                let idempotency_key = native_reply_idempotency_key(&pending.thread_id, original_id);
                if pending.reply_sent.contains(&idempotency_key) {
                    continue;
                }
                let recipient = match relay.openshell_recipient(&pending.lead) {
                    Ok(Some(recipient)) => recipient,
                    Ok(None) => {
                        log(format!(
                            "{}: native registration is gone; late reply suppressed",
                            pending.lead
                        ));
                        match relay.batch_is_inflight(
                            &pending.lead,
                            pending.batch.batch,
                            Popper::Watcher,
                        ) {
                            Ok(false) => return,
                            Ok(true) => retain = true,
                            Err(error) => {
                                log(format!(
                                    "{}: in-flight reconciliation read failed; pending retained: {error}",
                                    pending.lead
                                ));
                                retain = true;
                            }
                        }
                        break;
                    }
                    Err(error) => {
                        log(format!(
                            "{}: native registration readback failed; reply deferred: {error}",
                            pending.lead
                        ));
                        retain = true;
                        break;
                    }
                };
                let result = relay.send_openshell_reply_once(
                    &recipient,
                    &Message {
                        from: pending.lead.clone(),
                        to: Target::Agent(message.from.clone()),
                        text: format!(
                            "[reply batch={} thread={}] {}",
                            pending.batch.batch, pending.thread_id, delivery.reply
                        ),
                        sent_at_ms: now_ms(),
                        forwarded: false,
                        assignment: None,
                    },
                    &idempotency_key,
                );
                match result {
                    Ok(Some(_)) => {
                        pending.reply_sent.insert(idempotency_key);
                    }
                    Ok(None) => {
                        log(format!(
                            "{}: native registration retired before reply enqueue; late reply suppressed",
                            pending.lead
                        ));
                        match relay.batch_is_inflight(
                            &pending.lead,
                            pending.batch.batch,
                            Popper::Watcher,
                        ) {
                            Ok(false) => return,
                            Ok(true) => retain = true,
                            Err(error) => {
                                log(format!(
                                    "{}: in-flight reconciliation read failed; pending retained: {error}",
                                    pending.lead
                                ));
                                retain = true;
                            }
                        }
                        break;
                    }
                    Err(relay_core::Error::UnknownAgent(_)) => {
                        sender_gone = true;
                        break;
                    }
                    Err(error) => {
                        log(format!(
                            "{}: native reply enqueue deferred; original batch remains in flight: {error}",
                            pending.lead
                        ));
                        retain = true;
                        break;
                    }
                }
            }
            if sender_gone {
                match relay.dead_letter_batch(
                    &pending.lead,
                    pending.batch.batch,
                    Popper::Watcher,
                    relay_core::receipts::DeadLetterReason::Undeliverable,
                ) {
                    Ok(moved) if moved > 0 => log(format!(
                        "{}: original sender is no longer registered; native batch dead-lettered as undeliverable",
                        pending.lead
                    )),
                    Ok(_) => log(format!(
                        "{}: missing-sender native batch was already settled",
                        pending.lead
                    )),
                    Err(error) => {
                        log(format!(
                            "{}: unable to dead-letter missing-sender native batch; retrying settlement: {error}",
                            pending.lead
                        ));
                        retain = true;
                    }
                }
            } else if !retain {
                if let Err(error) = relay.ack_delivered(
                    &pending.lead,
                    pending.batch.batch,
                    Popper::Watcher,
                    delivery.evidence,
                ) {
                    log(format!(
                        "{}: native delivery ack deferred; reply remains idempotent: {error}",
                        pending.lead
                    ));
                    retain = true;
                } else {
                    state.otlp.delivered(pending.batch.messages.len());
                    state.waits.delivered(&pending.lead);
                    state.last_len.remove(&pending.lead);
                }
            }
        }
        Some(Err(deliver::DeliverError::NotSent(_))) => {
            if let Err(error) =
                relay.requeue_batch(&pending.lead, pending.batch.batch, Popper::Watcher)
            {
                log(format!(
                    "{}: native requeue deferred; batch remains in flight: {error}",
                    pending.lead
                ));
                retain = true;
            }
        }
        Some(Err(deliver::DeliverError::Undeliverable(_))) => {
            if let Err(error) = relay.dead_letter_batch(
                &pending.lead,
                pending.batch.batch,
                Popper::Watcher,
                relay_core::receipts::DeadLetterReason::Undeliverable,
            ) {
                log(format!(
                    "{}: native dead-letter settlement deferred: {error}",
                    pending.lead
                ));
                retain = true;
            }
        }
        Some(Err(_)) => {
            // Leave ambiguous work in its existing in-flight lease. A
            // later tick/restart reconciles it through ordinary redelivery.
            // A timed-out worker may still produce a result, so retain its
            // pending identity and slot until that result is received.
            retain = pending.timed_out && !pending.worker_finished;
        }
        None => retain = true,
    }
    if retain {
        state.native_pending = Some(pending);
    }
}

/// Convert a native operation that exceeded its bounded budget into an
/// ambiguous result. The batch remains in flight because OpenShell may still
/// have accepted the command; callers must never requeue or acknowledge it.
/// The one native worker is not cancellable: when the subprocess timeout path
/// itself fails to return, it stays occupied. The global native pending lease
/// also stays held so a later tick cannot start a duplicate provider operation.
fn expire_native_pending(pending: &mut NativePending, now: Instant) -> bool {
    if pending.completion.is_none()
        && now.saturating_duration_since(pending.started_at) >= NATIVE_DELIVERY_TIMEOUT
    {
        pending.timed_out = true;
        pending.completion = Some(Err(DeliverError::Ambiguous(
            "OpenShell delivery exceeded its 60s budget; acceptance is unknown".into(),
        )));
        true
    } else {
        false
    }
}

impl WatcherState {
    /// A fresh state that retries a lead with mail every `retry_every` and
    /// sweeps every `sweep_every`.
    fn new(retry_every: Duration, sweep_every: Duration) -> Self {
        Self {
            dead_letter_cursor: 0,
            waits: Waits::default(),
            episodes: Episodes::default(),
            skipped_reported: HashSet::new(),
            dropped_reported: false,
            layout_failed_reported: false,
            relink_reported: relink::Reported::default(),
            stranded: stranded::Stranded::default(),
            last_rename_event: HashMap::new(),
            rename_gap_reported: HashSet::new(),
            last_place_refresh: None,
            wake: Wake::Sweep,
            retry_at: HashMap::new(),
            retry_every,
            next_sweep: Instant::now(),
            log_id: None,
            degraded_logged: false,
            sweep_every,
            registry: None,
            refused: Vec::new(),
            registry_recheck_at: None,
            last_len: HashMap::new(),
            last_examined: HashMap::new(),
            prune_checked: HashMap::new(),
            rotation: 0,
            reap_trouble: HashSet::new(),
            live: Liveness::default(),
            otlp: otlp::Publisher::disabled(),
            fleet: None,
            activity_spool: None,
            native_worker: None,
            native_connection: None,
            native_pending: None,
            retired_native_cursor: 0,
            native_attempt_seq: 0,
        }
    }

    #[implements("FR-19430-AC-6", "FR-081-AC-5")]
    fn native_worker(&mut self) -> Option<&mut NativeWorker> {
        let connection = self.native_connection.clone();
        if self.native_worker.is_none() {
            let (tx, tasks) = mpsc::sync_channel::<NativeTask>(1);
            let (results, rx) = mpsc::sync_channel::<NativeResult>(1);
            let thread = std::thread::Builder::new()
                .name("ix-relay-openshell".into())
                .spawn(move || {
                    while let Ok(task) = tasks.recv() {
                        let mut prepare = || {
                            let Some((url, prefix)) = &connection else {
                                return Err(DeliverError::Deferred(
                                    "native preparation connection unavailable".into(),
                                ));
                            };
                            let mut relay = Relay::connect(url, REDIS_TIMEOUT)
                                .map_err(|error| DeliverError::Deferred(error.to_string()))?
                                .with_prefix(prefix.clone());
                            prepare_native_task(&mut relay, &task)
                        };
                        let mut record = |delivery: &deliver::OpenShellDelivery| {
                            let Some((url, prefix)) = &connection else {
                                return Err(DeliverError::Ambiguous(
                                    "native result persistence connection unavailable".into(),
                                ));
                            };
                            let mut relay = Relay::connect(url, REDIS_TIMEOUT)
                                .map_err(|error| DeliverError::Ambiguous(error.to_string()))?
                                .with_prefix(prefix.clone());
                            persist_native_result(&mut relay, &task, &Ok(delivery.clone()))
                                .map_err(|error| DeliverError::Ambiguous(error.to_string()))
                        };
                        let mut result = herdr::deliver_openshell_recorded_with_runner(
                            &herdr_cli::RealProcessRunner,
                            &task.recipient,
                            &task.exec_env,
                            &mut prepare,
                            &mut record,
                            &mut |detail| {
                                let Some((url, prefix)) = &connection else {
                                    return Err(DeliverError::Ambiguous(
                                        "native availability persistence unavailable".into(),
                                    ));
                                };
                                let mut relay = Relay::connect(url, REDIS_TIMEOUT)
                                    .map_err(|error| DeliverError::Ambiguous(error.to_string()))?
                                    .with_prefix(prefix.clone());
                                let key =
                                    relay_core::native_operation::NativeOperation::binding_key(
                                        &task.lead,
                                        task.batch.get(),
                                        task.attempt_id,
                                    );
                                relay
                                    .observe_native_recipient_unavailable(&key, detail)
                                    .map_err(|error| DeliverError::Ambiguous(error.to_string()))
                            },
                            &mut |diagnostic| {
                                eprintln!("{}", native_diagnostic_line(&task, diagnostic))
                            },
                        );
                        if let Some((url, prefix)) = &connection {
                            let persisted = Relay::connect(url, REDIS_TIMEOUT)
                                .map(|relay| relay.with_prefix(prefix.clone()))
                                .and_then(|mut relay| {
                                    persist_native_result(&mut relay, &task, &result)
                                });
                            if let Err(error) = persisted {
                                result = Err(DeliverError::Ambiguous(format!(
                                    "native result persistence incomplete; original held: {error}"
                                )));
                            }
                        }
                        if results
                            .send(NativeResult {
                                lead: task.lead,
                                batch: task.batch,
                                attempt_id: task.attempt_id,
                                completed_at: Instant::now(),
                                result,
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                })
                .ok()?;
            self.native_worker = Some(NativeWorker {
                tx,
                rx,
                _thread: thread,
            });
        }
        self.native_worker.as_mut()
    }

    /// The wake owed at `now` without waiting for a message: the sweep when it
    /// is due, else a retry when a lead's timer is.
    fn due(&self, now: Instant) -> Option<Wake> {
        if now >= self.next_sweep || self.registry_recheck_at.is_some_and(|at| now >= at) {
            Some(Wake::Sweep)
        } else if self.retry_at.values().any(|at| *at <= now) {
            Some(Wake::Retry)
        } else {
            None
        }
    }

    /// How long until [`WatcherState::due`] is `Some`: zero when it already is.
    fn until_due(&self, now: Instant) -> Duration {
        self.retry_at
            .values()
            .copied()
            .chain([self.next_sweep])
            .chain(self.registry_recheck_at)
            .min()
            .map_or(Duration::ZERO, |at| at.saturating_duration_since(now))
    }

    /// Whether this tick looks at `name`, a lead with `len` messages queued.
    ///
    /// A sweep looks at every lead with mail. A retry looks only at leads whose
    /// timer is due. A message wake (which any send anywhere on the bus causes)
    /// looks only at a lead whose inbox grew or that has no timer yet, and at most
    /// once per [`MIN_EXAMINE_GAP`]: a lead left for its hook does not cost a
    /// herdr spawn per send of other machines' traffic. A lead held back by the
    /// gap gets a timer for when it ends.
    fn examines(&mut self, name: &AgentName, len: usize, now: Instant) -> bool {
        let grew = len > self.last_len.get(name).copied().unwrap_or(0);
        self.last_len.insert(name.clone(), len);
        match self.wake {
            Wake::Sweep => true,
            Wake::Retry => self.retry_at.get(name).is_none_or(|at| *at <= now),
            Wake::Message => {
                if !(grew || !self.retry_at.contains_key(name)) {
                    return false;
                }
                match self.last_examined.get(name) {
                    Some(at) if now.saturating_duration_since(*at) < MIN_EXAMINE_GAP => {
                        self.retry_at
                            .entry(name.clone())
                            .or_insert(*at + MIN_EXAMINE_GAP);
                        false
                    }
                    _ => true,
                }
            }
        }
    }

    /// Whether `name`, an old registration, is due for a pruning check.
    fn prune_due(&self, name: &AgentName, now: Instant) -> bool {
        self.prune_checked
            .get(name)
            .is_none_or(|at| now.saturating_duration_since(*at) >= PRUNE_RECHECK_EVERY)
    }
}

impl Default for WatcherState {
    fn default() -> Self {
        Self::new(
            Duration::from_secs(relay_core::config::DEFAULT_WATCHER_INTERVAL_SECS),
            Duration::from_secs(DEFAULT_SWEEP_SECS),
        )
    }
}

/// The default `--sweep-secs`: how long after everything was last looked at the
/// backup sweep looks again. A send wakes the watcher at once; this only catches
/// a wake that was lost (a dropped connection, a restarted Redis), so it can be
/// slow. It is also the longest the state file goes without a refresh while
/// nothing happens.
const DEFAULT_SWEEP_SECS: u64 = 15;

/// How long the registry read by a tick is reused by the wakes and retries after
/// it. Bounds the whole-registry reads a busy bus causes to one per this.
const REGISTRY_TTL: Duration = Duration::from_secs(2);

/// The fewest time between two herdr looks at one lead that message wakes cause.
const MIN_EXAMINE_GAP: Duration = Duration::from_secs(1);

/// The longest one `XREAD BLOCK` waits, and so the longest a tunnel that died
/// mid-wait goes unnoticed (the block plus the socket's one second of slack).
const WAIT_BLOCK_MAX: Duration = Duration::from_secs(5);

/// How often an old registration is re-checked with herdr for pruning. A lead
/// whose session is still live stays registered, so without this every tick
/// would spawn `herdr agent get` for it forever.
const PRUNE_RECHECK_EVERY: Duration = Duration::from_secs(10 * 60);

/// How often [`refresh_places`] re-reads herdr's layout (three herdr calls).
/// A tab closing or a rename only needs to reach the registry within a poll or
/// two of a person noticing, not on every tick.
const PLACE_REFRESH_EVERY: Duration = Duration::from_secs(30);

/// Publishes this host's lane list under its lease and reads its entered capacity (FR-069,
/// FR-070). A store failure here is recorded as the `redis` source failing and never ends
/// the refresh: the rest of the tick meets the same error where it must.
#[implements("FR-070-AC-5", "FR-070-AC-8")]
fn refresh_fleet(
    relay: &mut Relay,
    collector: &mut fleet::Collector,
    view: &relay_ops::find::MachineView,
    regs: &[relay_core::Registration],
    machine: &MachineName,
    log: &mut impl FnMut(String),
) {
    let lanes = fleet::lanes::lanes_of(machine, view, regs);
    let addresses: Vec<String> = lanes.iter().map(|l| l.address.clone()).collect();
    collector.set_lanes(Instant::now(), lanes);
    let published = relay.publish_lane_list(machine, &addresses);
    let (capacity, read) = match relay.server_capacities() {
        Ok(all) => (
            all.iter()
                .find(|c| c.machine == *machine)
                .and_then(|c| c.max_agents)
                .map_or(fleet::CapacityRead::NotEntered, fleet::CapacityRead::Slots),
            true,
        ),
        Err(error) => (
            fleet::CapacityRead::Failed(relay_core::lane_registry::CapacityFailure::from_error(
                &error,
            )),
            false,
        ),
    };
    collector.set_capacity(capacity, log);
    // The newest event of each lane's hooks (FR-068): one pipelined read under one source
    // budget, aged against the relay's clock that stamped the lane list in this refresh.
    let activity = match &published {
        Ok(list) => {
            let lanes: Vec<(String, relay_core::Address)> = addresses
                .iter()
                .filter_map(|a| Some((a.clone(), a.parse().ok()?)))
                .collect();
            let keys: Vec<relay_core::Address> = lanes.iter().map(|(_, k)| k.clone()).collect();
            relay
                .activity_last_many(&keys, host_probe::bound::SOURCE_BUDGET)
                .map(|records| {
                    lanes
                        .into_iter()
                        .map(|(address, _)| address)
                        .zip(records)
                        .collect::<Vec<_>>()
                })
                .map(|records| (list.refreshed_ms, records))
                .map_err(|e| {
                    if e.is_timeout() {
                        host_probe::ErrorClass::Timeout
                    } else {
                        host_probe::ErrorClass::Unreadable
                    }
                })
        }
        Err(_) => Err(host_probe::ErrorClass::Unreadable),
    };
    let activity_ok = activity.is_ok();
    collector.set_activity(Instant::now(), activity, log);
    let defects_ok =
        apply_stale_defects(collector, Instant::now(), relay.assignment_probe_defects());
    collector.set_refresh_redis(published.is_ok() && read && activity_ok && defects_ok, log);
}

/// Feeds the stored FR-072 stale-host defects to the collector; true when the read worked.
/// A failed read keeps the last known defects and is reported through the `redis` source.
fn apply_stale_defects<E>(
    collector: &mut fleet::Collector,
    now: Instant,
    read: Result<Vec<relay_core::assignment::ProbeDefect>, E>,
) -> bool {
    let Ok(defects) = read else {
        return false;
    };
    let hosts: Vec<String> = defects.into_iter().map(|d| d.host).collect();
    collector.set_stale_hosts(now, &hosts);
    true
}

/// The least time between two rename events of one lead. A label that flaps is
/// followed (the address stays true) but recorded once per gap, so one workspace
/// cannot fill the shared, capped moves stream.
const RENAME_EVENT_GAP: Duration = Duration::from_secs(5 * 60);

/// The local leads whose session a live process of its own vouches for (a session on
/// the inbox socket): asked only while herdr's answer cannot be relied on, so that it
/// costs them neither their address nor their queued mail.
fn alive_leads(
    herdr: &impl Herdr,
    regs: &[relay_core::Registration],
    machine: &MachineName,
) -> HashSet<AgentName> {
    regs.iter()
        .filter(|r| r.machine == *machine)
        .filter(|r| {
            r.session_id
                .as_ref()
                .is_some_and(|s| herdr.session_alive(s))
        })
        .map(|r| r.name.clone())
        .collect()
}

fn observe_declared_resumes(
    relay: &mut Relay,
    herdr: &impl Herdr,
    view: &relay_ops::find::MachineView,
    registered: &mut [relay_core::Registration],
) -> relay_core::Result<HashSet<AgentName>> {
    let mut retained = HashSet::new();
    for registration in registered {
        let Some(pane) = registration.pane_on(&view.machine) else {
            continue;
        };
        let Some(session) = &registration.session_id else {
            continue;
        };
        if registration.kind != "codex"
            || registration.name != AgentName::for_session(&view.machine, session)
            || view
                .agents
                .iter()
                .any(|agent| agent.session_id.as_ref() == Some(session))
        {
            continue;
        }
        let mut occupants = view.agents.iter().filter(|agent| &agent.pane_id == pane);
        let Some(agent) = occupants.next() else {
            continue;
        };
        if agent.kind != "codex" || agent.session_id.is_some() || occupants.next().is_some() {
            continue;
        }
        let Some(lane) = relay_ops::find::agent_lane(view, agent) else {
            continue;
        };
        let Some(observed) = herdr.codex_resume(&lane, &view.machine) else {
            continue;
        };
        let Some(proof) = observed.declared_resume else {
            continue;
        };
        let binding = &observed.binding;
        if binding.pane != *pane
            || binding.session != *session
            || binding.address != lane.to_string()
        {
            continue;
        }
        match relay.observe_scoped_codex_resume(binding, &proof.place) {
            Ok(Some(published)) => {
                retained.insert(published.metadata.name.clone());
                *registration = published.metadata;
            }
            Ok(None) => {}
            Err(error) => per_lead(
                error,
                format_args!(
                    "{}: could not retain its scoped Codex place",
                    registration.name
                ),
            )?,
        }
    }
    Ok(retained)
}

/// Restores a missing OpenShell place only when its exact session identity is
/// still current and its stored recipient handle names a valid lane on this
/// machine. Native places have no Herdr pane to rebuild them from.
fn recover_native_places(
    relay: &mut Relay,
    regs: &mut [relay_core::Registration],
    native_current: &HashSet<AgentName>,
    machine: &MachineName,
) -> relay_core::Result<()> {
    for reg in regs.iter_mut().filter(|reg| {
        reg.kind == relay_core::OPENSHELL_KIND
            && reg.machine == *machine
            && reg.place.is_none()
            && native_current.contains(&reg.name)
    }) {
        let Some(recipient) = relay.openshell_recipient(&reg.name)? else {
            continue;
        };
        let Some(session) = reg.session_id.as_ref() else {
            continue;
        };
        if reg.name != AgentName::for_session(machine, session)
            || recipient.thread_id != session.as_str()
        {
            continue;
        }
        let Ok(address) = recipient.validate() else {
            continue;
        };
        let Some(tab) = address.tab() else {
            continue;
        };
        if address.server() != machine.as_str() {
            continue;
        }
        let place = relay_core::Place {
            workspace: address.workspace().to_owned(),
            tab: tab.to_owned(),
            herdr_ids: None,
        };
        match relay.restore_openshell_place(reg, &recipient, &place) {
            Ok(true) => reg.place = Some(place),
            Ok(false) => {}
            Err(e) => per_lead(
                e,
                format_args!("{}: could not recover its native address", reg.name),
            )?,
        }
    }
    Ok(())
}

/// Keeps each local lead's registered `server:workspace[:tab[:pane]]` place true to
/// herdr's live layout. Hooks record a place at `SessionStart` and cannot
/// refresh it (they make no herdr calls mid-session); without this a closed
/// tab, which renumbers herdr's unlabelled tabs, or a renamed workspace leaves
/// an address resolving to whoever used to sit there. Also gives a lead that
/// registered before addresses existed its first one. Failures are logged and
/// skipped: address freshness never blocks delivery. Only a connection-level
/// Redis error is returned (see [`per_lead`]).
#[implements("FR-033-AC-5", "FR-036-AC-9")]
#[implements("FR-074-AC-1")]
fn refresh_places(
    relay: &mut Relay,
    herdr: &impl Herdr,
    regs: &mut Vec<relay_core::Registration>,
    machine: &MachineName,
    state: &mut WatcherState,
    log: &mut impl FnMut(String),
) -> relay_core::Result<HashSet<AgentName>> {
    relay.drain_registration_scope_follows(machine)?;
    let clock_now = relay.relay_now_ms()?;
    let (observations, refused) = decodable(
        relay.registration_observation_inventory(machine)?,
        &mut state.skipped_reported,
    );
    state.refused.extend(refused);
    for registration in observations {
        let Some(owning) = relay.registration_for_queue(&registration.name)? else {
            continue;
        };
        let stale_due = owning.deadlines().any(|deadline| {
            deadline.ended_by.is_none()
                && deadline.purpose == relay_core::machine::ClockPurpose::Stale
                && deadline.ends_at_ms <= clock_now
        });
        let outcome = if stale_due {
            relay
                .prune(&registration.name, registration.last_seen_ms)
                .map(|_| ())
        } else {
            relay.observe_registration_clock(&registration.name)
        };
        if let Err(error) = outcome {
            if error.is_connection() {
                return Err(error);
            }
            log(format!(
                "{}: owning M16 clock/retention observation refused: {error}",
                registration.name
            ));
        }
    }
    let observes_directory = herdr.directory_observations();
    let requested = if observes_directory {
        match relay.take_directory_refresh(machine) {
            Ok(requested) => requested,
            Err(error) if error.is_connection() => return Err(error),
            Err(error) => {
                log(format!("owning directory scheduling unavailable: {error}"));
                false
            }
        }
    } else {
        false
    };
    if !requested
        && state
            .last_place_refresh
            .is_some_and(|at| at.elapsed() < PLACE_REFRESH_EVERY)
    {
        return Ok(HashSet::new());
    }
    state.last_place_refresh = Some(Instant::now());
    // Allocate the observation fence before asking herdr so a delayed complete
    // snapshot cannot be overtaken by a later failed-layout fallback.
    let directory_attempt = if observes_directory {
        if let Ok(policy) = relay.directory_observation_policy()
            && let Some(owner) = herdr.directory_owner(&policy)
        {
            relay.install_directory_owner(owner);
        }
        match relay.begin_directory_observation(machine) {
            Ok(attempt) => Some(attempt),
            Err(error) if error.is_connection() => return Err(error),
            Err(error) => {
                log(format!(
                    "genuine local directory observation unavailable: {error}"
                ));
                None
            }
        }
    } else {
        None
    };
    if requested {
        // A message wake can reuse the registry cache. Read again after taking
        // the observation fence so a newly verified socket claim is included,
        // or its newer directory publication wins the race.
        let (fresh, refused) = decodable(relay.agents()?, &mut state.skipped_reported);
        *regs = fresh;
        state.refused = refused;
    }
    let acquisition = directory_attempt.as_ref().map_or_else(
        || directory_source::Acquisition {
            layout: herdr.layout(machine),
            source: None,
        },
        |attempt| herdr.acquire_directory(attempt),
    );
    let source_identity = acquisition.source;
    let layout = match acquisition.layout {
        Ok(layout) => {
            if let Some(collector) = &mut state.fleet {
                collector.set_herdr(fleet::health::Outcome::Ok, log);
            }
            if std::mem::take(&mut state.layout_failed_reported) {
                log("herdr's layout is readable again".to_owned());
            }
            layout
        }
        Err(e) => {
            if let Some(collector) = &mut state.fleet {
                collector.set_herdr(
                    fleet::health::Outcome::Failed(host_probe::ErrorClass::Unreadable),
                    log,
                );
            }
            // Nothing is relinked or renamed on an answer that did not come: one
            // line per episode, the addresses stay as registered.
            if !std::mem::replace(&mut state.layout_failed_reported, true) {
                log(format!(
                    "could not read herdr's layout to refresh addresses and follow moved \
                     panes: {e}"
                ));
            }
            if let (Some(attempt), Some(source)) = (&directory_attempt, &source_identity)
                && let Err(error) = relay.fail_directory_observation(attempt, source)
            {
                if error.is_connection() {
                    return Err(error);
                }
                log(format!(
                    "owning directory failure observation unavailable: {error}"
                ));
            }
            return Ok(HashSet::new());
        }
    };
    // Entries of herdr's listings this binary could not decode: reported once per
    // episode (until a listing decodes whole again), not on every refresh.
    let dropped = herdr.dropped_entries();
    if dropped == 0 {
        state.dropped_reported = false;
    } else if !state.dropped_reported {
        state.dropped_reported = true;
        log(format!(
            "{dropped} herdr layout entr{} could not be read and left out: the addresses \
             they would refresh stay as registered",
            if dropped == 1 { "y" } else { "ies" }
        ));
    }
    // An answer this binary cannot read whole (FR-036) takes nothing from a session that
    // is alive: not its address, and not its queued mail.
    let protected = if state.live.delivery_blocked() || dropped > 0 {
        alive_leads(herdr, regs, machine)
    } else {
        HashSet::new()
    };
    // Reconcile all genuine Herdr sessions, including leads with no startup record.
    // Queue identity follows the session; mutable address labels never rename queues.
    let mut resumed = HashSet::new();
    let mut publication_candidate = None;
    if let Some(view) = &layout.view {
        let (mut owning_metadata, refused) = decodable(
            relay.registration_observation_inventory(machine)?,
            &mut state.skipped_reported,
        );
        state.refused.extend(refused);
        resumed = observe_declared_resumes(relay, herdr, view, &mut owning_metadata)?;
        let resumed_metadata: Vec<_> = owning_metadata
            .into_iter()
            .filter(|registration| resumed.contains(&registration.name))
            .collect();
        for registration in &resumed_metadata {
            if let Some(cached) = regs
                .iter_mut()
                .find(|cached| cached.name == registration.name)
            {
                *cached = registration.clone();
            } else {
                regs.push(registration.clone());
            }
        }
        match relay_ops::enrollment::registrations(view) {
            Ok(live) => {
                for registration in &live {
                    let observation = (|| {
                        if relay.registration_for_queue(&registration.name)?.is_none() {
                            relay_ops::enrollment::enroll(relay, registration)?;
                        }
                        let current = relay.registration_for_queue(&registration.name)?;
                        let changed_place = regs
                            .iter()
                            .find(|cached| cached.name == registration.name)
                            .is_none_or(|cached| {
                                relay_core::registration::same_location_projection(
                                    cached,
                                    registration,
                                ) != Ok(true)
                            });
                        if changed_place
                            || current.as_ref().is_some_and(|current| {
                                matches!(
                                    current.binding.status,
                                    relay_core::machine::RegistrationStatus::Pending
                                        | relay_core::machine::RegistrationStatus::Relinking
                                        | relay_core::machine::RegistrationStatus::Unverified
                                )
                            })
                        {
                            relay.observe_registration_topology(registration)?;
                        }
                        let after = relay.registration_for_queue(&registration.name)?;
                        if after.as_ref().is_some_and(|current| {
                            current.binding.status
                                == relay_core::machine::RegistrationStatus::Verified
                        }) {
                            relay_ops::enrollment::enroll(relay, registration)?;
                        } else if !changed_place
                            && current.as_ref().is_some_and(|current| {
                                current.binding.status
                                    == relay_core::machine::RegistrationStatus::Live
                            })
                        {
                            let Some(owning) = relay.agent(&registration.name)? else {
                                return relay_core::Result::Ok(());
                            };
                            relay.touch_last_seen(
                                &registration.name,
                                owning.last_seen_ms,
                                now_ms(),
                            )?;
                        }
                        relay_core::Result::Ok(())
                    })();
                    if let Err(error) = observation {
                        if error.is_connection() {
                            return Err(error);
                        }
                        log(format!(
                            "{}: owning registration observation refused: {error}",
                            registration.name
                        ));
                    }
                    if let Some(current) = relay.current_registration(&registration.name)? {
                        if let Some(cached) = regs
                            .iter_mut()
                            .find(|cached| cached.name == registration.name)
                        {
                            *cached = current.metadata;
                        } else {
                            regs.push(current.metadata);
                        }
                    }
                }
                if let (Some(attempt), Some(source)) = (&directory_attempt, &source_identity) {
                    let native_current = relay.current_openshell_names()?;
                    recover_native_places(relay, regs, &native_current, machine)?;
                    let mut publication = live;
                    publication.extend(resumed_metadata);
                    publication.extend(
                        regs.iter()
                            .filter(|registration| {
                                registration.machine == *machine
                                    && native_current.contains(&registration.name)
                            })
                            .cloned(),
                    );
                    let complete = view.agents.iter().all(|agent| {
                        publication.iter().any(|registration| {
                            registration.herdr_pane.as_ref() == Some(&agent.pane_id)
                                && (agent.session_id.as_ref() == registration.session_id.as_ref()
                                    || resumed.contains(&registration.name))
                        })
                    });
                    if complete {
                        publication_candidate =
                            Some((attempt.clone(), source.clone(), publication));
                    } else {
                        log("local topology has unqualified native associations; complete publication refused".into());
                    }
                }
            }
            Err(error) => log(format!("cannot enroll Herdr sessions: {error}")),
        }
    }
    // A session that moved to another pane is followed first, and the relinked
    // leads are updated in `regs` (which the tick goes on with and caches).
    let relinked = relink::relink_moved(
        relay,
        &layout,
        regs,
        machine,
        now_ms(),
        &mut state.relink_reported,
        log,
    )?;
    // The same herdr answer, joined with the registry as just updated: the pane
    // metrics cost no herdr call of their own (FR-045).
    if let Some(view) = &layout.view {
        state.otlp.set_panes(Instant::now(), view, regs);
        if let Some(collector) = &mut state.fleet {
            refresh_fleet(relay, collector, view, regs, machine, log);
        }
    }
    // Before the loop below drops the place of a registration whose session left:
    // the address its queued mail was written to (FR-053).
    state.stranded.observe(regs, machine);
    for reg in regs.iter_mut() {
        if reg.machine != *machine || resumed.contains(&reg.name) {
            continue;
        }
        // Native OpenShell places are verified by their current lane registration,
        // not by a Herdr pane. `last_verified` has already carried their directory
        // entry above; do not erase the place from the registry here.
        if reg.kind == relay_core::OPENSHELL_KIND {
            continue;
        }
        if !relink::pane_has_current_location(reg, &layout) {
            if protected.contains(&reg.name) {
                continue;
            }
            if reg.place.is_some() {
                match relay.invalidate_place(reg) {
                    Ok(true) => reg.place = None,
                    Ok(false) => {}
                    Err(e) => per_lead(
                        e,
                        format_args!("{}: could not invalidate its address", reg.name),
                    )?,
                }
            }
            continue;
        }
        let Some(place) = reg
            .herdr_pane
            .as_ref()
            .and_then(|pane| layout.places.get(pane))
        else {
            continue;
        };
        let mut observed = reg.clone();
        observed.place = Some(place.clone());
        if relay_core::registration::same_location_projection(reg, &observed) == Ok(true) {
            continue;
        }
        let name = reg.name.clone();
        let relabelled = reg
            .place
            .as_ref()
            .is_some_and(|old| old.workspace != place.workspace || old.tab != place.tab);
        let gap_over = state
            .last_rename_event
            .get(&name)
            .is_none_or(|at| at.elapsed() >= RENAME_EVENT_GAP);
        match relay.refresh_place(&name, place, now_ms(), gap_over) {
            Ok(PlaceRefresh::Unchanged) => {}
            Ok(PlaceRefresh::Renamed(_)) => {
                state.last_rename_event.insert(name.clone(), Instant::now());
                state.rename_gap_reported.remove(&name);
                eprintln!("relay-watcher: {name}: address is now {place:?}");
                reg.place = Some(place.clone());
            }
            Ok(PlaceRefresh::Refreshed) => {
                if relabelled && !gap_over && state.rename_gap_reported.insert(name.clone()) {
                    log(format!(
                        "{name}: its address changed again within {} minutes; the address is \
                         kept true, the change is not recorded as another event",
                        RENAME_EVENT_GAP.as_secs() / 60
                    ));
                }
                reg.place = Some(place.clone());
            }
            Err(e) => per_lead(e, format_args!("{name}: could not refresh its address"))?,
        }
    }
    state
        .last_rename_event
        .retain(|name, _| regs.iter().any(|r| r.name == *name));
    state
        .rename_gap_reported
        .retain(|name| regs.iter().any(|r| r.name == *name));
    if let Some((attempt, source, publication)) = publication_candidate
        && let Err(error) = relay.publish_directory(&attempt, &source, &publication)
    {
        if error.is_connection() {
            return Err(error);
        }
        log(format!(
            "genuine complete directory publication unavailable: {error}"
        ));
    }
    // Last, with the places as just refreshed: a new holder of an address has its
    // own by now.
    state.stranded.spare(protected);
    stranded::pass(&mut state.stranded, relay, &layout, regs, machine, log)?;
    Ok(relinked)
}

/// The M57 owner source is not present in this repository revision. Until the
/// watcher can read an authenticated E246 and the exact live M57 claim, no
/// watcher tick may start fresh work. This is deliberately a refusal, not a
/// local claim implementation or a fallback admission policy.
fn m57_run_claim() -> Result<watch_cycle::AdmittedRunClaim, &'static str> {
    Err("M57 claim lookup unavailable: no authenticated owner source is configured")
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Some(Command::CodexWake(args)) => return scoped_wake::run(args, cli.url, cli.prefix),
        Some(Command::CodexQueue(args)) => return codex::queue_admin::run(&args),
        None => {}
    }
    // `~/.ix/relay/config.toml` (AGE-2017), resolved flag > env > file >
    // default. Unlike `agent-msg hook`, nothing here needs to survive a
    // malformed file: there's no agent turn to protect, so this exits 1 like
    // any other bad configuration.
    let flags = relay_core::config::Flags {
        core: relay_core::config::CoreFlags {
            url: cli.url.clone(),
            prefix: cli.prefix.clone(),
            machine: None,
            human: None,
        },
        watcher_interval_secs: cli.interval_secs,
    };
    let settings = match relay_core::config::load(flags) {
        Ok(settings) => settings,
        Err(e) => {
            eprintln!("relay-watcher: {e}");
            return ExitCode::FAILURE;
        }
    };
    let cycle =
        watch_cycle::run_after_admission(m57_run_claim(), &mut watch_cycle::UnavailableOwners);
    if let Err(reason) = cycle {
        eprintln!("relay-watcher: refusing watcher-cycle activation: {reason}");
        return ExitCode::FAILURE;
    }
    let machine = settings.core.machine.value;
    let interval_secs = settings.watcher_interval_secs.value;
    let sweep_secs = cli.sweep_secs;
    eprintln!(
        "relay-watcher: watching leads on \"{machine}\" via {}, waking on sends, \
         retrying a lead with mail every {interval_secs}s, sweeping every {}s",
        relay_core::config::redact_url(&settings.core.url.value),
        sweep_secs
    );

    // A URL that can never parse would fail every reconnect forever; that is a
    // configuration error, and one of the two things this process exits for.
    if let Err(e) = Relay::validate_url(&settings.core.url.value) {
        eprintln!("relay-watcher: invalid redis url: {e}");
        return ExitCode::FAILURE;
    }
    // `--once` is a manual check: it must not overwrite the running watcher's
    // state file.
    let state_file = if cli.once {
        None
    } else {
        StateFile::default_location()
    };
    if state_file.is_none() && !cli.once {
        eprintln!("relay-watcher: neither HOME nor IX_RELAY_CONFIG is set; keeping no state file");
    }
    let sweep = Duration::from_secs(sweep_secs.max(1));
    let mut state = WatcherState::new(Duration::from_secs(interval_secs.max(1)), sweep);
    // The addresses stranded mail was written to survive a restart (FR-053); `--once`
    // keeps none, like the state file.
    if !cli.once
        && let Some(dir) = relay_core::config::state_dir()
    {
        state.stranded = stranded::Stranded::persisted(dir.join(stranded::FILE_NAME));
    }
    // The OTLP push (FR-045): started, and announced, by the module. `--once` sends
    // nothing.
    state.otlp = otlp::Publisher::from_settings(
        &settings.watcher_otlp,
        &machine,
        env!("CARGO_PKG_VERSION"),
        cli.once,
    );
    // The host collector and its profile (FR-069, FR-070); a bad `[fleet]` value is a
    // configuration error like the OTLP ones.
    let fleet_profile = match fleet::health::Profile::from_file(&settings.fleet) {
        Ok(profile) => profile,
        Err(e) => {
            eprintln!("relay-watcher: {e}");
            return ExitCode::FAILURE;
        }
    };
    let fleet_windows = match fleet::feed::Windows::from_file(&settings.fleet) {
        Ok(windows) => windows,
        Err(e) => {
            eprintln!("relay-watcher: {e}");
            return ExitCode::FAILURE;
        }
    };
    let fleet_tickets = match fleet::feed::Tickets::from_file(&settings.fleet) {
        Ok(tickets) => tickets,
        Err(e) => {
            eprintln!("relay-watcher: {e}");
            return ExitCode::FAILURE;
        }
    };
    if !cli.once {
        state.activity_spool = relay_core::activity_spool::ActivitySpool::in_config_dir(
            &settings.core.url.value,
            &settings.core.prefix.value,
        );
        state.fleet = Some(fleet::Collector::with_config(
            machine.clone(),
            fleet_profile,
            fleet::Sources::native(),
            Duration::from_secs(settings.watcher_otlp.interval_secs.value),
            fleet_windows,
            fleet_tickets,
        ));
    }
    // `--once` is a manual check: like the state file, it must not publish a
    // heartbeat that a running watcher's would be overwritten by (or hide).
    if !cli.once {
        state.live = Liveness::publishing(HeartbeatConfig {
            machine: machine.clone(),
            pid: std::process::id(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            started_at_ms: now_ms(),
            sweep,
            ttl: relay_core::health::heartbeat_ttl(sweep),
            otlp: state.otlp.status(),
            fleet: state
                .fleet
                .as_ref()
                .map(fleet::Collector::status)
                .unwrap_or_default(),
        });
    }
    let herdr = delivery(settings.delivery, !cli.once);
    let bus = RedisBus {
        url: settings.core.url.value,
        prefix: settings.core.prefix.value,
        machine,
        herdr: herdr.clone(),
        state,
    };
    // SIGTERM (a service manager's stop) and SIGINT are noticed at the next turn of
    // the loop, so the reply socket is removed on the way out. `signal_hook::flag`
    // only ever does one atomic store in the handler, so this needs no `unsafe`.
    let stop = install_signal_handlers();
    let mut supervisor = Supervisor::new(
        bus,
        SystemClock::new(),
        herdr,
        state_file,
        std::process::id(),
    )
    .stop_on(std::sync::Arc::clone(&stop));
    if cli.once {
        return if supervisor.step().ok {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    supervisor.run_until(|| !stop.load(std::sync::atomic::Ordering::Relaxed));
    eprintln!("relay-watcher: stopping on a signal");
    // Dropping the supervisor and the bus drops the socket delivery, which removes the
    // reply socket (and the status file, unless it holds a held batch to hand on).
    drop(supervisor);
    ExitCode::SUCCESS
}

/// Registers SIGTERM and SIGINT to set the returned flag. A signal that cannot be
/// registered is reported and leaves the default action (an immediate exit that
/// leaves the reply socket for the next start to remove).
fn install_signal_handlers() -> std::sync::Arc<std::sync::atomic::AtomicBool> {
    let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    for signal in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGINT] {
        if let Err(e) = signal_hook::flag::register(signal, std::sync::Arc::clone(&flag)) {
            eprintln!("relay-watcher: cannot handle signal {signal}: {e}");
        }
    }
    flag
}

/// The production delivery for `mode`: Claude Code's inbox sockets for the sessions
/// that have one and herdr for the rest (the default), or herdr alone when the
/// operator set `delivery = "herdr"` (FR-044). A socket whose locations cannot be
/// told is reported and leaves socket sessions waiting, never typed into.
#[implements("FR-075-AC-1", "FR-075-AC-5")]
fn delivery(mode: relay_core::config::DeliveryMode, report: bool) -> socket::Routed<RealHerdr> {
    use relay_core::config::DeliveryMode;
    let herdr = RealHerdr::default();
    if mode == DeliveryMode::Herdr {
        eprintln!(
            "relay-watcher: delivery = herdr: inbox sockets are switched off by config.toml; \
             every lead, Claude Code included, is typed into"
        );
        return socket::Routed::herdr_only(herdr);
    }
    let codex = match codex::CodexDeliverer::from_env() {
        Ok(codex) => Some(codex),
        Err(why) => {
            eprintln!("relay-watcher: Codex app-server delivery is unavailable ({why})");
            None
        }
    };
    match socket::deliverer::SocketConfig::from_env() {
        Ok(config) => {
            let socket = socket::deliverer::SocketDeliverer::start(
                config,
                Box::new(socket::session::ProcFs),
            );
            match socket.reply_path() {
                Some(path) => eprintln!(
                    "relay-watcher: delivery = socket: posting to Claude Code inbox sockets, \
                     replies on {}; herdr types only into leads that have no socket",
                    path.display()
                ),
                None => eprintln!(
                    "relay-watcher: delivery = socket, but the reply socket could not be bound; \
                     Claude Code mail waits until it is (see agent-msg doctor)"
                ),
            }
            socket::Routed::socket_first(herdr, socket).with_codex(codex)
        }
        Err(why) => {
            eprintln!(
                "relay-watcher: inbox sockets are unavailable ({why}); Claude Code mail waits, \
                 other harnesses go through herdr"
            );
            let sessions = socket::deliverer::claude_dir().map(|dir| dir.join("sessions"));
            // `--once` is a manual check: it leaves nothing behind.
            let status = relay_core::config::state_dir()
                .filter(|_| report)
                .map(|d| relay_core::socket_status::dir_in(&d));
            socket::Routed::socket_unavailable(herdr, &why, sessions, status.as_deref())
                .with_codex(codex)
        }
    }
}

/// The production [`Bus`]: a Redis connection per [`Relay`], woken by the
/// message log and polled by [`tick`].
struct RedisBus<H: Herdr + Deliverer> {
    url: String,
    prefix: String,
    machine: MachineName,
    herdr: H,
    state: WatcherState,
}

impl<H: Herdr + Deliverer> Bus for RedisBus<H> {
    type Conn = Relay;

    /// Connects, and reads the log's tail before anything else: the first sweep
    /// runs after this, so a message sent in between is a wake the next
    /// [`Bus::wait`] hears rather than one lost. Timers of an earlier
    /// connection are dropped; the first poll is a sweep.
    fn connect(&mut self) -> relay_core::Result<Relay> {
        let started = Instant::now();
        let connected = Relay::connect(&self.url, REDIS_TIMEOUT);
        eprintln!(
            "relay-watcher: hub_connect machine={} duration_ms={} budget_ms={} outcome={}",
            self.machine,
            started.elapsed().as_millis(),
            REDIS_TIMEOUT.as_millis(),
            if connected.is_ok() {
                "connected"
            } else {
                "failed"
            }
        );
        let mut relay = connected?.with_prefix(self.prefix.clone());
        self.state.native_connection = Some((self.url.clone(), self.prefix.clone()));
        match relay.log_tail_id() {
            Ok(id) => {
                self.state.log_id = Some(id);
                self.state.degraded_logged = false;
            }
            Err(e) if e.is_connection() => return Err(e),
            Err(e) => {
                // A log this watcher cannot follow costs it the wake-ups, not its
                // deliveries: it falls back to its timers and says so once.
                self.state.log_id = None;
                if !self.state.degraded_logged {
                    self.state.degraded_logged = true;
                    eprintln!(
                        "relay-watcher: cannot follow the message log ({e}); \
                         running on the retry timers and the sweep only"
                    );
                }
            }
        }
        self.state.retry_at.clear();
        self.state.registry = None;
        self.state.last_len.clear();
        self.state.next_sweep = Instant::now();
        Ok(relay)
    }

    fn poll(&mut self, conn: &mut Relay, wake: Wake) -> relay_core::Result<()> {
        self.state.wake = wake;
        self.state.live.check_herdr(&self.herdr);
        let ticked = tick(
            conn,
            &self.herdr,
            &self.machine,
            &mut self.state,
            &mut |line| {
                eprintln!("relay-watcher: {line}");
            },
        );
        self.state.live.finish_tick(conn, wake, ticked)
    }

    /// The metrics push without the store: the collector's sources and `redis` = 0
    /// (FR-070-AC-6).
    fn offline(&mut self) {
        self.state
            .otlp
            .publish_offline(Instant::now(), self.state.fleet.as_mut(), &mut |line| {
                eprintln!("relay-watcher: {line}");
            });
    }

    /// Blocks on the message log until a send, a due retry or the sweep, in
    /// blocks of at most [`WAIT_BLOCK_MAX`] so a dead tunnel is noticed promptly.
    /// Without a followable log it sleeps to the next timer instead.
    fn wait(&mut self, conn: &mut Relay) -> relay_core::Result<Wake> {
        loop {
            let now = Instant::now();
            if let Some(wake) = self.state.due(now) {
                return Ok(wake);
            }
            let block = self.state.until_due(now).min(WAIT_BLOCK_MAX);
            let Some(after) = self.state.log_id.clone() else {
                std::thread::sleep(block);
                continue;
            };
            if conn.wait_for_log(&after, block)? {
                // Jump to the tail so the tick that follows covers everything
                // sent so far and only a later send wakes the next wait.
                self.state.log_id = Some(conn.log_tail_id()?);
                return Ok(Wake::Message);
            }
        }
    }
}

/// One tick: for every lead registered on `machine` with a non-empty inbox,
/// decide whether to deliver via [`try_deliver`] and log the outcome. What it
/// looks at depends on why it runs ([`WatcherState::wake`]): a message or the
/// sweep looks at every lead with mail; a retry only at the leads whose timer
/// is due.
///
/// One request reads the registry and one pipelined request every local
/// inbox's length; the registry read is reused for sender addresses when
/// something is delivered.
///
/// A failure to list registrations at all aborts the tick, and so does any
/// connection-level error ([`per_lead`]); the caller drops the connection and
/// reconnects. A data error reading or popping one lead's inbox is logged and
/// that lead is skipped, so one bad lead never blocks the rest (AGE-2013's PR
/// review, finding 8).
#[implements("FR-068-AC-17")]
fn flush_activity_spool(
    relay: &mut Relay,
    spool: &relay_core::activity_spool::ActivitySpool,
    machine: &MachineName,
    registrations: &[relay_core::Registration],
    now: i64,
    log: &mut impl FnMut(String),
) -> relay_core::Result<()> {
    use relay_core::activity_spool::{MAX_REPLAY_AGE_MS, UNMATCHED_HOLD_MS};
    let began = Instant::now();
    let rows = match spool.pending() {
        Ok(rows) => rows,
        Err(error) => {
            log(format!("activity_spool: local read failed: {error}"));
            return Ok(());
        }
    };
    let mut dropped = 0_usize;
    for (path, record) in rows {
        if record.machine != *machine {
            continue;
        }
        let age = now
            .saturating_add(i64::try_from(began.elapsed().as_millis()).unwrap_or(i64::MAX))
            .saturating_sub(record.event.ts)
            .max(0);
        let mut matching = registrations.iter().filter(|registration| {
            registration.machine == *machine
                && registration
                    .session_id
                    .as_ref()
                    .is_some_and(|session| session.as_str() == record.event.session)
        });
        let lane = match (matching.next(), matching.next()) {
            (Some(registration), None) => registration.full_address(),
            _ => None,
        };
        // A late record is published with its capture time, up to the stream's age bound;
        // one whose session has no single verified lane here is held only briefly.
        let publish = match lane {
            Some(lane) if age <= MAX_REPLAY_AGE_MS => Some(lane),
            None if age <= UNMATCHED_HOLD_MS => continue,
            _ => None,
        };
        if let Some(lane) = publish {
            let id = path
                .file_stem()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            if !relay.record_spooled_activity(
                &lane,
                &record.event,
                u64::try_from(age).unwrap_or(u64::MAX),
                id,
            )? {
                log("activity_spool: publication refused; record retained".into());
                continue;
            }
        } else {
            dropped += 1;
        }
        if let Err(error) = spool.acknowledge(&path) {
            log(format!("activity_spool: acknowledgment failed: {error}"));
        }
    }
    if dropped > 0 {
        // One line per flush: sessions no lead registered would otherwise log every event.
        log(format!(
            "activity_spool: dropped {dropped} event(s) with no publishable lane"
        ));
    }
    Ok(())
}

#[implements(
    "FR-068-AC-17",
    "FR-081-AC-5",
    "FR-19430-AC-4",
    "FR-19430-AC-5",
    "FR-19430-AC-6",
    "FR-19430-AC-7",
    "FR-19430-AC-9"
)]
fn tick<H: Herdr + Deliverer>(
    relay: &mut Relay,
    herdr: &H,
    machine: &MachineName,
    state: &mut WatcherState,
    log: &mut impl FnMut(String),
) -> relay_core::Result<()> {
    let started = Instant::now();
    // Unreadable original custody holds native admission without starving other
    // transports. A disconnected shared store still ends the tick.
    let mut native_admission_held = false;
    if state.native_pending.is_none() {
        let operations = match relay.native_operations() {
            Ok(operations) => operations,
            Err(error) if error.is_connection() => return Err(error),
            Err(error) => {
                native_admission_held = true;
                log(format!(
                    "native original journal unreadable; native admission held: {error}"
                ));
                Vec::new()
            }
        };
        for operation in operations
            .into_iter()
            .filter(|operation| !operation.settled)
        {
            let address = match operation.recipient.validate() {
                Ok(address) => address,
                Err(error) => {
                    native_admission_held = true;
                    log(format!(
                        "{}: original native recipient unverifiable; native admission held: {error}",
                        operation.lead
                    ));
                    continue;
                }
            };
            if address.server() != machine.as_str() {
                continue;
            }
            match relay.settle_native_operation(&operation.key()) {
                Ok(true) => continue,
                Ok(false) => {}
                Err(error) if error.is_connection() => return Err(error),
                Err(error) => {
                    native_admission_held = true;
                    log(format!(
                        "{}: original native settlement retained; native admission held: {error}",
                        operation.lead
                    ));
                    continue;
                }
            }
            state.native_pending = Some(NativePending {
                lead: operation.lead.clone(),
                batch: PoppedBatch { batch: relay_core::BatchId::new(operation.batch),
                    messages: operation.originals.iter().map(|original| original.message.clone()).collect(),
                    rendered: String::new(), senders: String::new() },
                thread_id: operation.recipient.thread_id,
                original_ids: operation.originals.iter().map(|original| Some(original.original_id.clone())).collect(),
                completion: Some(Err(DeliverError::Ambiguous("original native operation awaits reconciliation; no replacement execution permitted".into()))),
                timed_out: false, worker_finished: true, attempt_id: operation.attempt_id,
                started_at: Instant::now(), reply_sent: HashSet::new(),
            });
            break;
        }
    }
    if let Some(pending) = state.native_pending.as_mut()
        && expire_native_pending(pending, Instant::now())
    {
        log(format!(
            "{}: native delivery exceeded its 60s budget; batch remains in flight with acceptance unknown",
            pending.lead
        ));
    }
    let native_result = state
        .native_worker
        .as_ref()
        .and_then(|worker| worker.rx.try_recv().ok());
    if let Some(result) = native_result {
        let deadline = state
            .native_pending
            .as_ref()
            .map(|pending| pending.started_at + NATIVE_DELIVERY_TIMEOUT);
        if let Some(pending) = state.native_pending.as_mut().filter(|pending| {
            pending.lead == result.lead
                && pending.batch.batch == result.batch
                && pending.attempt_id == result.attempt_id
        }) {
            pending.worker_finished = true;
            if deadline.is_some_and(|deadline| result.completed_at <= deadline)
                || result.result.is_ok()
            {
                pending.completion = Some(result.result);
                pending.timed_out = false;
            } else {
                pending.completion = Some(Err(DeliverError::Ambiguous(
                    "OpenShell delivery completed after its 60s budget without a qualified result; original held".into(),
                )));
                pending.timed_out = true;
                log(format!(
                    "{}: late native attempt {} outcome uncertain; original custody retained",
                    pending.lead, pending.attempt_id
                ));
            }
        } else {
            log(format!(
                "{}: stale native attempt {} result for batch {} discarded",
                result.lead, result.attempt_id, result.batch
            ));
        }
    }
    if let Some(pending) = state
        .native_pending
        .as_ref()
        .filter(|pending| !pending.worker_finished)
    {
        let renewal = relay.renew_batch(
            &pending.lead,
            pending.batch.batch,
            relay_core::WATCHER_LEASE,
            Now::Server,
            Popper::Watcher,
        );
        match renewal {
            Ok(0) => log(format!(
                "{}: native batch {} no longer has its watcher lease while delivery is outstanding",
                pending.lead, pending.batch.batch
            )),
            Ok(_) => {}
            Err(relay_core::Error::InflightUnreadable { .. }) => log(format!(
                "{}: native batch {} watcher lease renewal failed: in-flight data is unreadable; tick continues",
                pending.lead, pending.batch.batch
            )),
            Err(error) => return Err(error),
        }
    }
    settle_native_pending(relay, state, log);
    if state.wake == Wake::Sweep {
        let sampled = Instant::now();
        let response = relay.ping();
        log(format!(
            "hub_round_trip machine={machine} duration_ms={} budget_ms={} outcome={}",
            sampled.elapsed().as_millis(),
            REDIS_TIMEOUT.as_millis(),
            if response.is_ok() {
                "answered"
            } else {
                "failed"
            }
        ));
        response?;
    }
    // The registry is read by a sweep, and by a wake or retry once the copy is
    // older than REGISTRY_TTL; within it the copy is reused and a full look is
    // scheduled for when it expires, so a lead registered meanwhile is not lost.
    let cached = state.registry.take().filter(|(at, _)| {
        state.wake != Wake::Sweep && started.saturating_duration_since(*at) < REGISTRY_TTL
    });
    let (read_at, mut regs) = match cached {
        Some((at, regs)) => {
            state.registry_recheck_at.get_or_insert(at + REGISTRY_TTL);
            (at, regs)
        }
        None => {
            state.registry_recheck_at = None;
            let (regs, refused) = decodable(relay.agents()?, &mut state.skipped_reported);
            state.refused = refused;
            (started, regs)
        }
    };
    apply_settlements(relay, herdr, &mut state.waits, log)?;
    if let Some(spool) = &state.activity_spool {
        flush_activity_spool(relay, spool, machine, &regs, now_ms(), log)?;
    }
    // A lead relinked by this refresh is left out of the rest of the tick (delivery,
    // refresh, prune) and looked at from the next one, from `regs` as updated: the
    // tick never works from the pane the lead just left.
    let relinked = refresh_places(relay, herdr, &mut regs, machine, state, log)?;
    let native_current = relay.current_openshell_names()?;
    let retired_native = relay.retired_openshell_names()?;
    herdr.registry_read(
        &regs
            .iter()
            .map(|r| deliver::RegisteredLead {
                name: r.name.as_str(),
                here: r.pane_on(machine).is_some(),
            })
            .collect::<Vec<_>>(),
    );
    // A pane is only meaningful with its machine (FR-009): a registration is this
    // watcher's to act on when its `PaneRef` is on this machine.
    let local: Vec<(&relay_core::Registration, &PaneId)> = regs
        .iter()
        .filter(|r| !relinked.contains(&r.name))
        .filter_map(|r| Some((r, r.pane_on(machine)?)))
        .collect();
    let native: Vec<&relay_core::Registration> = regs
        .iter()
        .filter(|r| !relinked.contains(&r.name))
        .filter(|r| {
            r.kind == relay_core::OPENSHELL_KIND
                && r.machine == *machine
                && native_current.contains(&r.name)
        })
        .collect();
    state.live.leads_watched = u32::try_from(local.len() + native.len()).unwrap_or(u32::MAX);
    let mut names: Vec<&AgentName> = local.iter().map(|(reg, _)| &reg.name).collect();
    names.extend(native.iter().map(|reg| &reg.name));
    let lens = if state.wake == Wake::Sweep {
        // A sweep, and so the first poll after a (re)connect, first returns every
        // lead's expired in-flight batches to its inbox: a batch popped by a
        // consumer that died before it acknowledged (FR-020). Same request as
        // the lengths, so the lengths include what came back.
        let everyone_owned = regs
            .iter()
            .filter(|registration| registration.kind != relay_core::OPENSHELL_KIND)
            .map(|registration| registration.name.clone())
            .collect::<Vec<_>>();
        let everyone: Vec<&AgentName> = everyone_owned.iter().collect();
        let sweep = relay.reap_and_inbox_lens(&everyone, &names, Now::Server)?;
        for (name, reaped) in everyone.iter().copied().zip(sweep.reaped) {
            match reaped {
                Ok(r) => {
                    state.otlp.reaped(r.requeued, r.dead);
                    if r.requeued + r.dead + r.evicted > 0 {
                        log(format!(
                            "{name}: returned {} expired in-flight message(s) to the inbox, \
                             dead-lettered {}, evicted {} old dead letter(s)",
                            r.requeued, r.dead, r.evicted
                        ));
                    }
                    if r.stuck > 0 {
                        if state.reap_trouble.insert(name.clone()) {
                            log(format!(
                                "{name}: {} in-flight message(s) have spent their redeliveries \
                                 but cannot be dead-lettered (its deadletter key holds the wrong \
                                 type); left in flight",
                                r.stuck
                            ));
                        }
                    } else if state.reap_trouble.remove(name) {
                        log(format!("{name}: in-flight reap is healthy again"));
                    }
                }
                Err(e) if e.is_connection() => return Err(e),
                // Once per episode: the same lead fails the same way every sweep.
                Err(e) => {
                    if state.reap_trouble.insert(name.clone()) {
                        log(format!("{name}: reaping in-flight failed: {e}"));
                    }
                }
            }
        }
        state.reap_trouble.retain(|name| everyone.contains(&name));
        sweep.lens
    } else {
        relay.inbox_lens(&names)?
    };
    let now = Instant::now();
    if state.wake != Wake::Retry {
        state.next_sweep = now + state.sweep_every;
    }
    // Built at most once, when something is delivered.
    let book: OnceCell<AddressBook> = OnceCell::new();
    let mut seen = HashSet::new();
    if let Some(pending) = &state.native_pending {
        seen.insert(pending.lead.clone());
        state.retry_at.insert(
            pending.lead.clone(),
            now + state.retry_every.min(Duration::from_secs(1)),
        );
    }
    // A transport whose time per tick is limited looks at the leads in a rotating order,
    // so a lead behind slow ones is reached within as many ticks as there are leads.
    let (mut local, mut lens) = (local, lens);
    if herdr.rotates() && !local.is_empty() {
        let by = state.rotation % local.len();
        local.rotate_left(by);
        lens.rotate_left(by);
    }
    state.rotation = state.rotation.wrapping_add(1);
    for ((reg, pane), len) in local.into_iter().zip(lens) {
        let name = &reg.name;
        seen.insert(name.clone());
        let len = match len {
            Ok(len) => len,
            Err(e) => {
                per_lead(e, format_args!("{name}: inbox_len failed"))?;
                // Unreadable is not empty: try it again on its timer, and never
                // leave a due timer behind for the wait to spin on.
                state.retry_at.insert(name.clone(), now + state.retry_every);
                continue;
            }
        };
        if len == 0 {
            // Nothing queued and nothing posted that is still open: it got where it goes.
            if !herdr.open(name.as_str()) {
                state.waits.delivered(name);
            }
            state.live.herdr_waiting(name, false);
            state.retry_at.remove(name);
            state.last_len.remove(name);
            let ended = state.episodes.observe(name, None);
            if let Some(kind) = ended.ended {
                log(format!("{name}: {} ended", kind.describe()));
            }
            // A pane herdr still shows with the registered session is alive: its
            // stamp moves forward instead of aging toward the prune rule. While herdr's
            // output cannot be read, a session on the socket is vouched for by its own
            // live Claude Code process.
            let blocked = state.live.delivery_blocked();
            let alive = |herdr: &H| {
                reg.session_id
                    .as_ref()
                    .is_some_and(|s| herdr.session_alive(s))
            };
            let mut refreshed = false;
            if state.live.touch_due(reg, now_ms(), now) {
                refreshed = if !blocked {
                    last_seen::refresh_if_live(
                        relay,
                        herdr,
                        &mut state.live,
                        reg,
                        pane,
                        now_ms(),
                        now,
                    )?
                } else {
                    alive(herdr) && last_seen::touch(relay, &mut state.live, reg, now_ms(), now)?
                };
            }
            if !refreshed && state.prune_due(name, now) {
                state.prune_checked.insert(name.clone(), now);
                // What herdr cannot say proves nothing about a session that is alive.
                if !(blocked && alive(herdr)) {
                    maybe_prune(
                        relay,
                        herdr,
                        name,
                        pane,
                        reg.session_id.as_ref(),
                        reg.last_seen_ms,
                    )?;
                }
            }
            continue;
        }
        if !state.examines(name, len, now) {
            continue;
        }
        state.last_examined.insert(name.clone(), now);
        // Mail is queued and nothing new will announce it: come back.
        state.retry_at.insert(name.clone(), now + state.retry_every);
        let notice = state.episodes.notice(name, now);
        let terminal_blocked = state.live.delivery_blocked();
        let codex = reg.kind == "codex";
        if codex {
            match relay.peek_inbox(name, NonZeroUsize::MIN) {
                Ok(peeked) => {
                    if let Some(oldest) = peeked.messages.first() {
                        let age = u64::try_from(now_ms().saturating_sub(oldest.sent_at_ms))
                            .map_or(Duration::ZERO, Duration::from_millis);
                        let open = herdr.open(name.as_str());
                        state
                            .waits
                            .oldest(name, (oldest.sent_at_ms, age), open, now);
                    }
                }
                Err(e) => per_lead(e, format_args!("{name}: reading its oldest message failed"))?,
            }
        }
        let mut inbox = RelayInbox {
            relay,
            lead: name,
            registry: &regs,
            book: &book,
            lost: None,
        };
        let outcome = try_deliver(
            herdr,
            watch::DeliveryContext {
                lead: name.as_str(),
                kind: &reg.kind,
                pane,
                registered_session_id: reg.session_id.as_ref(),
                registered_codex_home: reg.codex_home.as_deref(),
            },
            notice,
            terminal_blocked,
            &mut inbox,
        );
        let lost = inbox.lost.take();
        state
            .live
            .herdr_waiting(name, outcome == Outcome::TerminalBlocked);
        match &outcome {
            // The clock runs on the oldest message until the inbox is empty and nothing
            // sent is unsettled; an outcome only says why.
            Outcome::CodexWaiting { why }
            | Outcome::SocketWaiting { why }
            | Outcome::SocketNotSent { why, .. }
            | Outcome::SocketDeferred { why, .. }
            | Outcome::SocketPending(why)
                if codex =>
            {
                state.waits.because(name, why)
            }
            Outcome::SocketHeldQuiet if codex => state
                .waits
                .because(name, "a batch sent earlier is not settled yet"),
            _ if codex => {}
            Outcome::SocketWaiting { why }
            | Outcome::SocketNotSent { why, .. }
            | Outcome::SocketDeferred { why, .. } => state.waits.undelivered(name, why, now),
            Outcome::Delivered { .. }
            | Outcome::SocketHeld { .. }
            | Outcome::SocketHeldQuiet
            | Outcome::TerminalBlocked => state.waits.delivered(name),
            Outcome::SocketPending(_) => state.waits.posted(name),
            _ => {}
        }
        match &outcome {
            Outcome::Delivered { messages } => state.otlp.delivered(*messages),
            Outcome::PromptRejected { requeued, .. } | Outcome::SocketNotSent { requeued, .. } => {
                state.otlp.requeued(*requeued)
            }
            _ => {}
        }
        if matches!(outcome, Outcome::Delivered { .. }) {
            // What is left is unknown: any later mail counts as growth.
            state.last_len.remove(name);
        }
        // Record what happened before anything can end the tick: a delivery
        // that typed messages into a pane must always leave its journal line.
        if matches!(outcome, Outcome::NotifyFailed(_)) {
            state.episodes.notify_failed(name, Instant::now());
        }
        let transition = observe_outcome(&mut state.episodes, name, &outcome);
        for line in episode_lines(name, pane, &outcome, transition) {
            log(line);
        }
        if let Some(lost) = lost {
            return Err(lost);
        }
    }
    for name in &retired_native {
        seen.insert(name.clone());
    }
    if let Some(name) = next_retired_native(&retired_native, &mut state.retired_native_cursor)
        && settle_one_retired_native(relay, name)?
    {
        log(format!(
            "{name}: retired native identity; queued messages dead-lettered"
        ));
    }
    for reg in native {
        let name = &reg.name;
        seen.insert(name.clone());
        if native_admission_held || state.native_pending.is_some() {
            continue;
        }
        if relay.inflight_len(name)? > 0 {
            let why = "legacy native in-flight original lacks durable operation correlation; quarantined without reap or replacement execution";
            state.waits.undelivered(name, why, now);
            log(format!("{name}: {why}"));
            continue;
        }
        let len = relay.inbox_len(name)?;
        if len == 0 {
            state.waits.delivered(name);
            state.retry_at.remove(name);
            state.last_len.remove(name);
            state.last_examined.remove(name);
            continue;
        }
        if !state.examines(name, len, now) {
            continue;
        }
        state.last_examined.insert(name.clone(), now);
        state.retry_at.insert(name.clone(), now + state.retry_every);
        let Some(recipient) = relay.openshell_recipient(name)? else {
            let why = "OpenShell recipient handle is unavailable";
            state.waits.undelivered(name, why, now);
            log(format!("{name}: {why}; message remains queued"));
            continue;
        };
        let Some(exec_env) = relay.openshell_exec_env(name)? else {
            let why = "OpenShell recipient launch environment is unavailable";
            state.waits.undelivered(name, why, now);
            log(format!("{name}: {why}; message remains queued"));
            continue;
        };
        let popped = relay.pop_inbox_budget(
            name,
            NATIVE_BATCH,
            MAX_PROMPT_BYTES,
            Claim::new(Popper::Watcher),
        )?;
        for error in &popped.rejected {
            eprintln!("relay-watcher: dropped one inbox entry for {name}: {error}");
        }
        let Some(batch_id) = popped.batch else {
            continue;
        };
        if popped.messages.is_empty() {
            relay.ack(name, batch_id, Popper::Watcher)?;
            continue;
        }
        if popped.original_ids.len() != popped.messages.len()
            || popped.original_ids.iter().any(Option::is_none)
        {
            relay.dead_letter_batch(
                name,
                batch_id,
                Popper::Watcher,
                relay_core::receipts::DeadLetterReason::Unknown,
            )?;
            log(format!(
                "{name}: native source has no stable receipt identity; batch dead-lettered without provider invocation"
            ));
            continue;
        }
        let address_book = book.get_or_init(|| AddressBook::from_registrations(&regs));
        let rendered = popped
            .messages
            .iter()
            .zip(&popped.redelivered)
            .map(|(message, redelivered)| address_book.render_marked(message, *redelivered))
            .collect::<Vec<_>>()
            .join("\n");
        let batch = PoppedBatch {
            batch: batch_id,
            messages: popped.messages,
            rendered,
            senders: String::new(),
        };
        let attempt_id = state.native_attempt_seq;
        state.native_attempt_seq = state.native_attempt_seq.wrapping_add(1);
        let task = NativeTask {
            recipient: recipient.clone(),
            exec_env,
            lead: name.clone(),
            batch: batch_id,
            attempt_id,
            book: AddressBook::from_registrations(&regs),
        };
        let sent = match state.native_worker() {
            Some(worker) => queue_native_task(&worker.tx, task),
            None => false,
        };
        match sent {
            true => {
                state.native_pending = Some(NativePending {
                    lead: name.clone(),
                    batch,
                    thread_id: recipient.thread_id,
                    original_ids: popped.original_ids,
                    completion: None,
                    timed_out: false,
                    worker_finished: false,
                    attempt_id,
                    started_at: Instant::now(),
                    reply_sent: HashSet::new(),
                });
                log(format!("{name}: native delivery started off tick"));
            }
            false => {
                relay.requeue_batch(name, batch_id, Popper::Watcher)?;
            }
        }
        break;
    }
    state.retry_at.retain(|name, _| seen.contains(name));
    state.last_len.retain(|name, _| seen.contains(name));
    state.last_examined.retain(|name, _| seen.contains(name));
    state.otlp.tick_took(started.elapsed());
    prune_unbound(relay, herdr, machine, &mut regs, log)?;
    state.registry = Some((read_at, regs));
    prune_refused(relay, herdr, machine, state)?;
    state.dead_letter_cursor = relay.retain_dead_letters(state.dead_letter_cursor)?;
    state
        .prune_checked
        .retain(|name, _| seen.contains(name) || state.refused.iter().any(|r| r.name == *name));
    state.live.retain_touched(&seen);
    state.waits.retain(&seen);
    show_waits(herdr, &mut state.waits, log);
    for (name, kind) in state.episodes.retain_present(&seen) {
        log(format!(
            "{name}: no longer watched here; {} ended",
            kind.describe()
        ));
    }
    // Last, after the deliveries, the registry cache and the prune, and answering to
    // nobody: its store reads can neither delay nor skip any of them (FR-045).
    if let Some((_, regs)) = &state.registry {
        state.otlp.publish_if_due(
            relay,
            regs,
            Instant::now(),
            now_ms(),
            state.fleet.as_mut(),
            log,
        );
    }
    Ok(())
}

/// Shows the notifications the transport asks for (a decision it cannot write).
fn show_alerts<H: Herdr + Deliverer>(herdr: &H, log: &mut impl FnMut(String)) {
    for (title, body) in herdr.alerts() {
        if let Err(e) = herdr.notify(&title, &body) {
            log(format!("the notification failed: {e}"));
        }
    }
}

/// Tells the operator, once per stretch, about mail that has waited too long for a
/// socket (FR-044). Never types.
fn show_waits<H: Herdr>(herdr: &H, waits: &mut Waits, log: &mut impl FnMut(String)) {
    let now = Instant::now();
    for notice in waits.due(now) {
        if let Err(e) = herdr.notify(&notice.title, &notice.body) {
            log(format!("{}: the notification failed: {e}", notice.lead));
            waits.failed(&notice.lead, now);
        }
    }
}

/// Applies what the transport settled since the last tick (a receipt that came
/// late): acknowledges, puts back or dead-letters the batch it is about. A batch
/// that has meanwhile been reaped or acknowledged is simply not found.
#[implements("FR-075-AC-3")]
fn apply_settlements<H: Herdr + Deliverer>(
    relay: &mut Relay,
    herdr: &H,
    waits: &mut Waits,
    log: &mut impl FnMut(String),
) -> relay_core::Result<()> {
    use deliver::SettleAction;
    use relay_core::Popper;
    relay.publish_validity_notices()?;
    for s in herdr.settle() {
        let Ok(lead) = s.lead.parse::<AgentName>() else {
            continue;
        };
        let route_settlements = s.route_state.map_or_else(Vec::new, |state| {
            s.route_claims
                .iter()
                .cloned()
                .map(|claim| relay_core::route::RouteAttemptSettlement { claim, state })
                .collect()
        });
        let result = match s.action {
            SettleAction::Ack
            | SettleAction::AckUnconfirmed
            | SettleAction::AckQueued
            | SettleAction::AckPrompt => {
                let evidence = if s.action == SettleAction::Ack {
                    relay_core::receipts::DeliveryEvidence::SocketConfirmed
                } else if s.action == SettleAction::AckPrompt {
                    relay_core::receipts::DeliveryEvidence::HerdrPrompt
                } else if s.action == SettleAction::AckQueued {
                    relay_core::receipts::DeliveryEvidence::CodexQueued
                } else {
                    relay_core::receipts::DeliveryEvidence::SocketUnconfirmed
                };
                relay
                    .ack_delivered_with_route_attempts(
                        &lead,
                        s.batch,
                        Popper::Watcher,
                        evidence,
                        &route_settlements,
                    )
                    .map(usize::from)
            }
            SettleAction::AckCodexTurn(turn) => {
                let proof =
                    herdr
                        .fleet_settlement(&s)
                        .ok_or(relay_core::Error::DeliveryPreparation(
                            "native Fleet claim unavailable",
                        ));
                proof.and_then(|proof| {
                    relay.settle_codex_fleet(&lead, s.batch, &proof.session, &proof.claims, turn)
                })
            }
            SettleAction::RecordFleetAcceptance(evidence) => {
                let proof =
                    herdr
                        .fleet_settlement(&s)
                        .ok_or(relay_core::Error::DeliveryPreparation(
                            "Fleet queue acceptance claim unavailable",
                        ));
                proof.and_then(|proof| {
                    relay.record_codex_fleet_acceptance(
                        &lead,
                        s.batch,
                        &proof.session,
                        &proof.claims,
                        evidence,
                    )
                })
            }
            SettleAction::ObserveLateProof => {
                if s.late_proof_observed && !s.route_claims.is_empty() {
                    for claim in &s.route_claims {
                        relay.observe_late_route_proof(s.batch, claim)?;
                    }
                    Ok(s.route_claims.len())
                } else if s.late_proof_observed {
                    Err(relay_core::Error::DeliveryPreparation(
                        "late M19 proof has no retained route claim",
                    ))
                } else {
                    Ok(0)
                }
            }
            SettleAction::ReleaseFleet(why) => {
                let proof =
                    herdr
                        .fleet_settlement(&s)
                        .ok_or(relay_core::Error::DeliveryPreparation(
                            "returned Fleet claim unavailable",
                        ));
                proof.and_then(|proof| {
                    let restored = relay.release_codex_fleet(
                        &lead,
                        s.batch,
                        &proof.session,
                        &proof.claims,
                        why,
                    )?;
                    if restored == 0 && why == relay_core::receipts::FleetRelease::Unsent {
                        relay.requeue_batch(&lead, s.batch, Popper::Watcher)
                    } else {
                        Ok(restored)
                    }
                })
            }
            SettleAction::Requeue => relay.requeue_batch_with_route_attempts(
                &lead,
                s.batch,
                Popper::Watcher,
                &route_settlements,
            ),
            SettleAction::Redeliver => relay.redeliver_batch(&lead, s.batch, Popper::Watcher),
            SettleAction::DeadLetter => relay.dead_letter_batch_with_route_attempts(
                &lead,
                s.batch,
                Popper::Watcher,
                s.dead_letter_reason
                    .unwrap_or(relay_core::receipts::DeadLetterReason::Unknown),
                &route_settlements,
            ),
            SettleAction::Renew(lease) => {
                if let Some(proof) = herdr.fleet_settlement(&s) {
                    relay.expire_codex_fleet(&lead, s.batch, &proof.session, &proof.claims)
                } else {
                    relay.renew_batch(
                        &lead,
                        s.batch,
                        lease,
                        relay_core::Now::Server,
                        Popper::Watcher,
                    )
                }
            }
        };
        // The transport forgets a decision only on a confirmed M18 + M19 write, and returns it again
        // on the next tick otherwise; so a failure here loses nothing, and a connection
        // error can end the tick with the rest still owed.
        herdr.applied(
            &s,
            &result.as_ref().map(|n| *n).map_err(ToString::to_string),
        );
        match result {
            Ok(moved) => {
                if moved > 0 {
                    match s.action {
                        SettleAction::Requeue
                        | SettleAction::Redeliver
                        | SettleAction::ReleaseFleet(_) => {
                            waits.undelivered(&lead, &s.why, Instant::now())
                        }
                        SettleAction::Ack | SettleAction::AckUnconfirmed => waits.delivered(&lead),
                        // Other mail may wait for a Codex lane: its inbox ends the wait.
                        SettleAction::AckQueued
                        | SettleAction::AckPrompt
                        | SettleAction::AckCodexTurn(_)
                        | SettleAction::DeadLetter
                        | SettleAction::Renew(_)
                        | SettleAction::RecordFleetAcceptance(_)
                        | SettleAction::ObserveLateProof => {}
                    }
                }
                if moved > 0
                    && let Some((title, body)) = &s.notice
                    && let Err(e) = herdr.notify(title, body)
                {
                    log(format!("{lead}: the notification failed: {e}"));
                }
                if !matches!(s.action, SettleAction::Renew(_)) {
                    log(format!(
                        "{lead}: batch {} {:?} ({}); {}",
                        s.batch.get(),
                        s.action,
                        s.why,
                        if moved == 0 {
                            "it was no longer in flight"
                        } else {
                            "done"
                        }
                    ));
                } else if moved == 0 {
                    log(format!(
                        "{lead}: held batch {} is no longer in flight; no longer renewed",
                        s.batch.get()
                    ));
                }
            }
            Err(e) if e.is_connection() => {
                show_alerts(herdr, log);
                return Err(e);
            }
            // Logged once per episode by the transport, which retries.
            Err(_) => {}
        }
    }
    show_alerts(herdr, log);
    Ok(())
}

/// The log lines for one lead's tick: the end of the episode `transition`
/// reports, if any, then the `outcome` itself. An event outcome (a delivery, a
/// lead mid-turn) is logged every time; a condition ([`Outcome::episode`]) only
/// when it begins.
/// Records what one lead's tick found in its episodes. A postponement (the transport's time
/// this tick was spent) says nothing about the lead, so it leaves the episode state
/// completely untouched: it neither ends an episode nor clears who was notified.
fn observe_outcome(
    episodes: &mut episodes::Episodes,
    name: &AgentName,
    outcome: &Outcome,
) -> episodes::Transition {
    if matches!(outcome, Outcome::SocketPostponed { .. }) {
        return episodes::Transition::default();
    }
    episodes.observe(name, outcome.episode())
}

fn episode_lines(
    name: &AgentName,
    pane: &PaneId,
    outcome: &Outcome,
    transition: episodes::Transition,
) -> Vec<String> {
    let mut lines = Vec::new();
    if matches!(outcome, Outcome::SocketPostponed { .. }) {
        return lines;
    }
    if let Some(kind) = transition.ended {
        lines.push(format!("{name}: {} ended", kind.describe()));
    }
    // A failed notification attempt is logged every time it is made (retries
    // are rate-limited, see `NOTIFY_RETRY_EVERY`), so a broken herdr stays visible.
    if outcome.episode().is_none()
        || transition.started.is_some()
        || matches!(outcome, Outcome::NotifyFailed(_))
    {
        lines.push(outcome.log_line(name.as_str(), pane));
    }
    lines
}

/// A registration is eligible for pruning once it's been this long since it
/// last registered (AGE-2018 PR review, finding 7). Deliberately long: a
/// lead sitting quietly idle between turns keeps `last_seen_ms` fresh, at every
/// `SessionStart`/`UserPromptSubmit` and, while its pane is alive, through
/// [`last_seen::refresh_if_live`] (FR-042), so only a genuinely abandoned
/// registration — one whose session hasn't touched the bus in a full day and
/// whose pane herdr no longer vouches for — is ever a candidate.
#[cfg(test)]
const PRUNE_AGE: Duration = Duration::from_secs(24 * 60 * 60);

#[cfg(test)]
const REFUSED_PANE_PRUNE_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// Diagnostic legacy age fixture; it never admits a production prune.
#[cfg(test)]
#[implements("FR-008-AC-6")]
fn old_enough_to_prune(last_seen_ms: i64) -> bool {
    let age_ms = now_ms().saturating_sub(last_seen_ms);
    relay_core::config::registration_retention()
        .is_ok_and(|retention| age_ms >= i64::try_from(retention.as_millis()).unwrap_or(i64::MAX))
}

/// Unbound observations also reach the owning retention port. Only M16's exact
/// Stale clock, current generation and complete custody cut may remove one.
#[implements("FR-008-AC-6")]
fn prune_unbound(
    relay: &mut Relay,
    _herdr: &impl Herdr,
    machine: &MachineName,
    regs: &mut Vec<relay_core::Registration>,
    log: &mut impl FnMut(String),
) -> relay_core::Result<()> {
    let mut removed = HashSet::new();
    for reg in regs
        .iter()
        .filter(|reg| reg.machine == *machine && reg.herdr_pane.is_none())
    {
        match relay.prune_if_empty(&reg.name, reg.last_seen_ms) {
            Ok(Some(_)) => {
                removed.insert(reg.name.clone());
            }
            Ok(None) => {}
            Err(error) if error.is_connection() => return Err(error),
            Err(error) => log(format!(
                "{}: cannot prune unbound registration: {error}",
                reg.name
            )),
        }
    }
    regs.retain(|reg| !removed.contains(&reg.name));
    Ok(())
}

/// Two known, distinct native sessions prove a topology mismatch; absence does
/// not supply replacement or retention authority.
fn positively_replaced(registered: Option<&SessionId>, live: Option<&SessionId>) -> bool {
    matches!((registered, live), (Some(registered), Some(live)) if registered != live)
}

/// Submit the exact observed queue to M16's retention owner. Herdr absence and
/// diagnostic last_seen do not establish a Stale clock or final custody.
fn maybe_prune(
    relay: &mut Relay,
    _herdr: &impl Herdr,
    name: &AgentName,
    pane: &PaneId,
    _session_id: Option<&SessionId>,
    last_seen_ms: i64,
) -> relay_core::Result<()> {
    prune_stale(relay, name, pane, last_seen_ms)
}

/// Report only the actual owning retention result.
fn prune_stale(
    relay: &mut Relay,
    name: &AgentName,
    pane: &dyn std::fmt::Display,
    last_seen_ms: i64,
) -> relay_core::Result<()> {
    match relay.prune_if_empty(name, last_seen_ms) {
        Ok(None) => {
            eprintln!("relay-watcher: {name}: owning retention did not remove the registration")
        }
        Ok(Some(_)) => {
            eprintln!(
                "relay-watcher: owning M16 retention pruned registration for {name} (pane {pane})"
            );
        }
        Err(e) => per_lead(e, format_args!("{name}: prune failed"))?,
    }
    Ok(())
}

/// An unreadable diagnostic projection cannot authorize deletion. The owning
/// port must independently recover its exact current generation and custody.
fn prune_refused(
    relay: &mut Relay,
    _herdr: &impl Herdr,
    machine: &MachineName,
    state: &mut WatcherState,
) -> relay_core::Result<()> {
    let now = Instant::now();
    for salvage in state.refused.clone() {
        let name = &salvage.name;
        if salvage.machine != *machine || !state.prune_due(name, now) {
            continue;
        }
        state.prune_checked.insert(name.clone(), now);
        prune_stale(relay, name, &"unreadable", salvage.last_seen_ms)?;
    }
    Ok(())
}

/// Unix milliseconds, now.
fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// The [`Inbox`] `try_deliver` uses in production: pops and requeues through
/// a real `Relay`. Borrows it for the lifetime of one `try_deliver` call, so
/// the pop and the (conditional) requeue share one `&mut Relay` instead of
/// needing two separate closures to each capture it.
struct RelayInbox<'a> {
    relay: &'a mut Relay,
    lead: &'a AgentName,
    /// The registry this tick already read: sender addresses come from it, not
    /// from a second read per delivery.
    registry: &'a [relay_core::Registration],
    /// The address book over [`Self::registry`], built by the first delivery of
    /// the tick and shared by the rest.
    book: &'a OnceCell<AddressBook>,
    /// The connection-level error that hit a pop, an address read or a
    /// requeue, if one did. `try_deliver` only reports the outcome as text, so
    /// `tick` reads this afterwards to end the tick and drop the connection.
    lost: Option<relay_core::Error>,
}

impl RelayInbox<'_> {
    /// Takes ownership of a failed call's error: keeps it in [`Self::lost`]
    /// when it is a connection loss (the first one wins), and returns its
    /// display text for the caller's own log or outcome.
    fn record(&mut self, err: relay_core::Error) -> String {
        let text = err.to_string();
        if err.is_connection() && self.lost.is_none() {
            self.lost = Some(err);
        }
        text
    }
}

impl Inbox for RelayInbox<'_> {
    fn prepare_route_attempt(
        &mut self,
        batch: relay_core::BatchId,
        claim: &relay_core::delivery::DeliveryClaim,
        route: relay_core::route::RouteId,
        delegate: Option<relay_core::route::RouteId>,
    ) -> Result<(), DeliverError> {
        self.relay
            .prepare_route_attempt(self.lead, batch, claim, route, delegate)
            .map(|_| ())
            .map_err(|error| {
                DeliverError::Deferred(format!("M19 route binding unavailable: {error}"))
            })
    }

    fn submitting_route_attempt(
        &mut self,
        claim: &relay_core::delivery::DeliveryClaim,
    ) -> Result<(), DeliverError> {
        self.relay
            .transition_route_attempt(claim, relay_core::route::RouteAttemptState::Submitting)
            .map(|_| ())
            .map_err(|error| {
                DeliverError::Deferred(format!("M19 submit boundary unavailable: {error}"))
            })
    }

    fn settle_route_attempt(
        &mut self,
        claim: &relay_core::delivery::DeliveryClaim,
        state: relay_core::route::RouteAttemptState,
    ) -> Result<(), DeliverError> {
        self.relay
            .transition_route_attempt(claim, state)
            .map(|_| ())
            .map_err(|error| DeliverError::Deferred(format!("M19 settlement unavailable: {error}")))
    }

    fn validate_recovery(
        &mut self,
        claims: &[relay_core::delivery::DeliveryClaim],
    ) -> Result<bool, DeliverError> {
        if claims.is_empty() {
            return Ok(false);
        }
        for claim in claims {
            if !self
                .relay
                .recovery_order_current(self.lead, claim)
                .map_err(|error| {
                    DeliverError::Deferred(format!(
                        "recovery fence recheck could not complete: {error}"
                    ))
                })?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn reserve_fleet(
        &mut self,
        batch: relay_core::BatchId,
        session: &relay_core::SessionId,
        claims: &[relay_core::delivery::DeliveryClaim],
        submission: &relay_core::receipts::CodexSubmission,
    ) -> Result<(), DeliverError> {
        self.relay
            .reserve_codex_fleet(self.lead, batch, session, claims)
            .and_then(|()| {
                self.relay
                    .bind_codex_fleet_submission(self.lead, batch, session, claims, submission)
            })
            .map_err(|error| {
                DeliverError::Ambiguous(format!("Fleet reservation could not be verified: {error}"))
            })
    }
    fn render_prepared(&self, snapshot: &relay_core::delivery::DeliverySnapshot) -> String {
        snapshot.render(
            self.book
                .get_or_init(|| AddressBook::from_registrations(self.registry)),
        )
    }
    #[implements("FR-081-AC-5")]
    fn prepare(
        &mut self,
        batch: &PoppedBatch,
    ) -> Result<Option<relay_core::delivery::DeliverySnapshot>, DeliverError> {
        self.relay
            .prepare_delivery(self.lead, batch.batch, Popper::Watcher)
            .map(Some)
            .map_err(|error| DeliverError::NotSent(format!("delivery preparation failed: {error}")))
    }
    /// Pops `lead`'s inbox, atomically and within [`MAX_PROMPT_BYTES`] of
    /// rendered text (see [`Relay::pop_inbox_budget`]), and renders what came
    /// back for `herdr agent prompt`. The batch is recorded in flight until
    /// [`Inbox::ack`]; anything over the budget is never popped, so there is no
    /// tail to put back.
    fn pop(&mut self) -> PopOutcome {
        let popped = match self.relay.pop_inbox_budget(
            self.lead,
            BATCH,
            MAX_PROMPT_BYTES,
            Claim::new(Popper::Watcher),
        ) {
            Ok(p) => p,
            Err(e) => return PopOutcome::Failed(self.record(e)),
        };
        for e in &popped.rejected {
            eprintln!(
                "relay-watcher: dropped one inbox entry for {}: {e}",
                self.lead
            );
        }
        let Some(batch) = popped.batch else {
            return if popped.at_cap {
                PopOutcome::AtCap
            } else {
                PopOutcome::Empty
            };
        };
        if popped.messages.is_empty() {
            // Only entries that do not decode: nothing to deliver, and
            // nothing to redeliver either.
            self.ack_batch(batch);
            return PopOutcome::Empty;
        }

        // Senders are shown by `server:workspace[:tab[:pane]]` address, from the
        // registry the tick already read.
        let book = self
            .book
            .get_or_init(|| AddressBook::from_registrations(self.registry));
        let rendered = popped
            .messages
            .iter()
            .zip(&popped.redelivered)
            .map(|(m, again)| book.render_marked(m, *again))
            .collect::<Vec<_>>()
            .join("\n");
        let mut senders: Vec<String> = Vec::new();
        for message in &popped.messages {
            let label = book.label(&message.from);
            if !senders.contains(&label) {
                senders.push(label);
            }
        }
        PopOutcome::Popped(PoppedBatch {
            batch,
            messages: popped.messages,
            rendered,
            senders: senders.join(", "),
        })
    }

    #[implements("FR-075-AC-14")]
    fn order_waiting(&mut self) -> bool {
        matches!(self.current_order(), Ok(Some(_)))
    }

    #[implements("FR-075-AC-17")]
    fn pop_order(&mut self) -> OrderPop {
        let order = match self.current_order() {
            Ok(Some(order)) => order,
            Ok(None) => return OrderPop::Absent,
            Err(why) => return OrderPop::Failed(why),
        };
        match self.relay.order_from_orchestrator(&order.message) {
            Ok(true) => {}
            Ok(false) => {
                return OrderPop::Refused(
                    "it was not sent by the orchestrator of the lane's program".into(),
                );
            }
            Err(e) => return OrderPop::Failed(self.record(e)),
        }
        let claimed = match self
            .relay
            .claim_order(self.lead, &order, Claim::new(Popper::Watcher))
        {
            Ok(Some(claimed)) => claimed,
            Ok(None) => return OrderPop::Absent,
            Err(e) => return OrderPop::Failed(self.record(e)),
        };
        let book = self
            .book
            .get_or_init(|| AddressBook::from_registrations(self.registry));
        OrderPop::Popped(PoppedBatch {
            batch: claimed.batch,
            rendered: book.render_marked(&claimed.message, false),
            senders: book.label(&claimed.message.from),
            messages: vec![claimed.message],
        })
    }

    fn ack(
        &mut self,
        batch: &PoppedBatch,
        evidence: relay_core::receipts::DeliveryEvidence,
    ) -> bool {
        let result = self.relay.ack_delivered(
            self.lead,
            batch.batch,
            relay_core::Popper::Watcher,
            evidence,
        );
        self.report_ack(batch.batch, result)
    }

    fn ack_with_route_settlements(
        &mut self,
        batch: &PoppedBatch,
        evidence: relay_core::receipts::DeliveryEvidence,
        settlements: &[relay_core::route::RouteAttemptSettlement],
    ) -> bool {
        let result = self.relay.ack_delivered_with_route_attempts(
            self.lead,
            batch.batch,
            relay_core::Popper::Watcher,
            evidence,
            settlements,
        );
        self.report_ack(batch.batch, result)
    }

    fn requeue(&mut self, batch: &PoppedBatch) {
        if let Err(e) =
            self.relay
                .requeue_batch(self.lead, batch.batch, relay_core::Popper::Watcher)
        {
            // Still in flight: its lease returns it.
            let text = self.record(e);
            eprintln!(
                "relay-watcher: {}: failed to requeue batch {}: {text}; left in flight",
                self.lead, batch.batch
            );
        }
    }

    fn requeue_with_route_settlements(
        &mut self,
        batch: &PoppedBatch,
        settlements: &[relay_core::route::RouteAttemptSettlement],
    ) {
        if let Err(error) = self.relay.requeue_batch_with_route_attempts(
            self.lead,
            batch.batch,
            relay_core::Popper::Watcher,
            settlements,
        ) {
            let text = self.record(error);
            eprintln!(
                "relay-watcher: {}: failed to atomically requeue M19 batch {}: {text}; left in flight",
                self.lead, batch.batch
            );
        }
    }

    fn dead_letter(&mut self, batch: &PoppedBatch, reason: relay_core::receipts::DeadLetterReason) {
        if let Err(e) = self.relay.dead_letter_batch(
            self.lead,
            batch.batch,
            relay_core::Popper::Watcher,
            reason,
        ) {
            // Still in flight: its lease returns it, and it would be shown again.
            let text = self.record(e);
            eprintln!(
                "relay-watcher: {}: failed to dead-letter batch {}: {text}; left in flight",
                self.lead, batch.batch
            );
        }
    }

    fn dead_letter_with_route_settlements(
        &mut self,
        batch: &PoppedBatch,
        reason: relay_core::receipts::DeadLetterReason,
        settlements: &[relay_core::route::RouteAttemptSettlement],
    ) {
        if let Err(error) = self.relay.dead_letter_batch_with_route_attempts(
            self.lead,
            batch.batch,
            relay_core::Popper::Watcher,
            reason,
            settlements,
        ) {
            let text = self.record(error);
            eprintln!(
                "relay-watcher: {}: failed to atomically dead-letter M19 batch {}: {text}; left in flight",
                self.lead, batch.batch
            );
        }
    }

    #[cfg(test)]
    fn reply(&mut self, batch: &PoppedBatch, thread_id: &str, text: &str) -> bool {
        let mut senders = HashSet::new();
        for message in &batch.messages {
            if !senders.insert(message.from.clone()) {
                continue;
            }
            let reply = Message {
                from: self.lead.clone(),
                to: Target::Agent(message.from.clone()),
                text: format!("[reply batch={} thread={thread_id}] {text}", batch.batch),
                sent_at_ms: now_ms(),
                forwarded: false,
                assignment: None,
            };
            if let Err(error) = self.relay.send(&reply) {
                eprintln!(
                    "relay-watcher: {}: native reply send failed: {error}",
                    self.lead
                );
                return false;
            }
        }
        true
    }
}

impl RelayInbox<'_> {
    /// The lane's current assignment order, when it waits in the inbox.
    fn current_order(&mut self) -> Result<Option<relay_core::WaitingOrder>, String> {
        let Some(lane) = self
            .registry
            .iter()
            .find(|registration| registration.name == *self.lead)
            .and_then(relay_core::Registration::full_address)
        else {
            return Ok(None);
        };
        self.relay
            .waiting_order(self.lead, &lane)
            .map_err(|e| self.record(e))
    }

    /// Acknowledges `batch`. A failure leaves it in flight, so it is delivered
    /// again, marked, when its lease expires: logged, because the lead may see
    /// it twice.
    fn ack_batch(&mut self, batch: relay_core::BatchId) -> bool {
        let result = self
            .relay
            .ack(self.lead, batch, relay_core::Popper::Watcher);
        self.report_ack(batch, result)
    }

    fn report_ack(&mut self, batch: relay_core::BatchId, result: relay_core::Result<bool>) -> bool {
        match result {
            Ok(true) => true,
            Ok(false) => {
                eprintln!(
                    "relay-watcher: {}: batch {batch} was no longer in flight when acknowledged",
                    self.lead
                );
                false
            }
            Err(e) => {
                let text = self.record(e);
                eprintln!(
                    "relay-watcher: {}: batch {batch} settlement incomplete: {text}",
                    self.lead
                );
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use ix_trace_rs::trace;
    use relay_core::{MachineName, Message, PaneId, Target};

    use super::*;
    use crate::{
        deliver::DeliverError,
        episodes::{EpisodeKind, Notice},
        herdr::{AgentGet, AgentStatus, ProcessError},
        test_support::{Fault, FaultProxy, raw_command, request_groups},
    };

    #[test]
    fn watcher_cycle_refuses_without_m57_owner_claim_source() {
        let refusal = m57_run_claim().expect_err("missing owner source must fail closed");
        assert!(refusal.contains("no authenticated owner source"));
    }

    // ---- tick ---------------------------------------------------------

    /// A `Herdr` that always reports one idle agent with the given session
    /// id, and records every prompt.
    struct StubHerdr {
        session_id: Option<&'static str>,
        prompts: std::cell::RefCell<Vec<(String, String)>>,
    }

    impl Herdr for StubHerdr {
        fn get(&self, _pane: &PaneId) -> Result<Option<AgentGet>, ProcessError> {
            Ok(Some(AgentGet {
                status: AgentStatus::Idle,
                state_change_seq: 1,
                session_id: self.session_id.map(|s| s.parse().unwrap()),
            }))
        }

        fn notify(&self, _title: &str, _body: &str) -> Result<(), ProcessError> {
            Ok(())
        }
    }

    impl Deliverer for StubHerdr {
        fn deliver(&self, pane: &PaneId, text: &str) -> Result<(), DeliverError> {
            self.prompts
                .borrow_mut()
                .push((pane.to_string(), text.to_owned()));
            Ok(())
        }
    }

    struct HomeCapture {
        homes: std::cell::RefCell<Vec<std::path::PathBuf>>,
    }

    impl Herdr for HomeCapture {
        fn codex_home(
            &self,
            _pane: &PaneId,
            _session: &SessionId,
        ) -> Result<Option<std::path::PathBuf>, DeliverError> {
            Ok(None)
        }

        fn get(&self, _pane: &PaneId) -> Result<Option<AgentGet>, ProcessError> {
            Ok(None)
        }

        fn notify(&self, _title: &str, _body: &str) -> Result<(), ProcessError> {
            Ok(())
        }
    }

    impl Deliverer for HomeCapture {
        fn route(&self, _lead: &str, _kind: &str, _session: Option<&SessionId>) -> deliver::Route {
            deliver::Route::Codex
        }

        fn shared_codex_home(&self) -> Option<std::path::PathBuf> {
            Some("/private/standard".into())
        }

        fn post_codex_home(
            &self,
            _target: &deliver::BatchTarget<'_>,
            _text: &str,
            home: Option<&std::path::Path>,
        ) -> Result<relay_core::receipts::DeliveryEvidence, DeliverError> {
            let home = home.ok_or_else(|| DeliverError::NotSent("missing home".into()))?;
            self.homes.borrow_mut().push(home.to_path_buf());
            Ok(relay_core::receipts::DeliveryEvidence::CodexQueued)
        }

        fn deliver(&self, _pane: &PaneId, _text: &str) -> Result<(), DeliverError> {
            Err(DeliverError::NotSent(
                "Codex route must not type into a pane".into(),
            ))
        }
    }

    /// A `Herdr` that reports no places and a settable count of dropped entries.
    struct DroppingHerdr(std::cell::Cell<usize>);

    impl Herdr for DroppingHerdr {
        fn get(&self, _pane: &PaneId) -> Result<Option<AgentGet>, ProcessError> {
            Ok(None)
        }
        fn notify(&self, _title: &str, _body: &str) -> Result<(), ProcessError> {
            Ok(())
        }
        fn dropped_entries(&self) -> usize {
            self.0.get()
        }
    }

    impl Deliverer for DroppingHerdr {
        fn deliver(&self, _pane: &PaneId, _text: &str) -> Result<(), DeliverError> {
            Ok(())
        }
    }

    /// Herdr entries this binary could not decode are reported once per episode:
    /// not on every place refresh, and again after a clean listing in between.
    #[test]
    fn dropped_herdr_entries_are_reported_once_per_episode() {
        let Some(mut relay) = test_relay("dropped-entries") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let herdr = DroppingHerdr(std::cell::Cell::new(2));
        let mut state = WatcherState::default();
        let mut lines = Vec::new();
        let machine: MachineName = "node-a".parse().unwrap();
        for dropped in [2, 2, 2, 0, 1] {
            herdr.0.set(dropped);
            state.last_place_refresh = None;
            tick(&mut relay, &herdr, &machine, &mut state, &mut |l| {
                lines.push(l)
            })
            .unwrap();
        }
        let reports: Vec<&String> = lines
            .iter()
            .filter(|l| l.contains("herdr layout"))
            .collect();
        assert_eq!(reports.len(), 2, "one per episode: {lines:?}");
        assert!(
            reports[0].starts_with("2 herdr layout entries"),
            "{reports:?}"
        );
        assert!(
            reports[1].starts_with("1 herdr layout entry"),
            "{reports:?}"
        );
    }

    /// A `Herdr` whose only job is to report where panes sit.
    struct LayoutHerdr(
        std::collections::HashMap<PaneId, relay_core::Place>,
        std::collections::HashMap<PaneId, Option<SessionId>>,
    );

    fn layout_herdr(
        mut places: std::collections::HashMap<PaneId, relay_core::Place>,
        sessions: &[(&str, &str)],
    ) -> LayoutHerdr {
        for (pane, place) in &mut places {
            if let Some((_, session)) = sessions
                .iter()
                .find(|(listed_pane, _)| listed_pane.parse::<PaneId>().ok().as_ref() == Some(pane))
            {
                place.herdr_ids = Some(relay_core::HerdrPlaceIds {
                    workspace: "test-workspace".parse().unwrap(),
                    tab: "test-tab".parse().unwrap(),
                    pane: pane.clone(),
                    session_id: session.parse().unwrap(),
                    verified_at_ms: now_ms(),
                });
            }
        }
        LayoutHerdr(
            places,
            sessions
                .iter()
                .map(|(pane, session)| (pane.parse().unwrap(), Some(session.parse().unwrap())))
                .collect(),
        )
    }

    impl Herdr for LayoutHerdr {
        fn get(&self, _pane: &PaneId) -> Result<Option<AgentGet>, ProcessError> {
            Ok(None)
        }
        fn notify(&self, _title: &str, _body: &str) -> Result<(), ProcessError> {
            Ok(())
        }
        fn layout(&self, _machine: &MachineName) -> Result<crate::herdr::Layout, ProcessError> {
            Ok(crate::herdr::Layout {
                places: self.0.clone(),
                sessions: self.1.clone(),
                view: None,
            })
        }
    }

    impl Deliverer for LayoutHerdr {
        fn deliver(&self, _pane: &PaneId, _text: &str) -> Result<(), DeliverError> {
            Ok(())
        }
    }

    /// A herdr whose layout is `Some(view)` or, when `None`, a failed read.
    struct ViewHerdr(Option<relay_ops::find::MachineView>);

    impl Herdr for ViewHerdr {
        fn directory_observations(&self) -> bool {
            true
        }
        fn session_alive(&self, session: &SessionId) -> bool {
            session.as_str() == "socket-session"
        }
        fn get(&self, _pane: &PaneId) -> Result<Option<AgentGet>, ProcessError> {
            Ok(None)
        }
        fn notify(&self, _title: &str, _body: &str) -> Result<(), ProcessError> {
            Ok(())
        }
        fn layout(&self, _machine: &MachineName) -> Result<crate::herdr::Layout, ProcessError> {
            match &self.0 {
                Some(view) => Ok(crate::herdr::Layout {
                    view: Some(view.clone()),
                    ..crate::herdr::Layout::default()
                }),
                None => Err(ProcessError::Timeout {
                    program: "herdr".into(),
                    secs: 10,
                }),
            }
        }
    }

    impl Deliverer for ViewHerdr {
        fn deliver(&self, _pane: &PaneId, _text: &str) -> Result<(), DeliverError> {
            Ok(())
        }
    }

    fn qualified_directory_view(
        bus: &mut relay_test_support::Bus,
        view: &relay_ops::find::MachineView,
    ) -> relay_test_support::registration::QualifiedRegistry {
        use relay_core::{
            directory_observation::{SourceAssociation, SourceDomain},
            registration::PaneLocator,
        };
        let owner = relay_test_support::registration::QualifiedRegistry::new(view.machine.clone());
        bus.relay = owner.configure(bus.another_connection());
        let places = relay_ops::find::places(view);
        let candidates = relay_ops::enrollment::registrations(view).unwrap();
        let mut records = Vec::new();
        for candidate in candidates {
            let source = view
                .agents
                .iter()
                .find(|agent| agent.session_id == candidate.session_id)
                .unwrap();
            let place = places.get(&source.pane_id).unwrap();
            let association = SourceAssociation {
                domain: SourceDomain::Herdr,
                session: source.session_id.clone().unwrap(),
                address: place.tab_address(&view.machine),
                pane: Some(PaneLocator {
                    machine: view.machine.clone(),
                    workspace: source.workspace_id.clone(),
                    tab: source.tab_id.clone(),
                    pane: source.pane_id.clone(),
                }),
            };
            records.push(owner.admit(candidate, association, None));
        }
        for record in records {
            owner.enroll(&mut bus.relay, &record);
        }
        let candidates = bus.relay.agents().unwrap().registrations;
        owner.publish(&mut bus.relay, &candidates);
        owner
    }

    #[test]
    #[trace("FR-19430-AC-7")]
    fn native_openshell_place_survives_refresh_and_remains_unique_directory_recipient() {
        let Some(mut relay) = test_relay("native-openshell-place-refresh") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let machine: MachineName = "here".parse().unwrap();
        let (mut registration, mut recipient) = native_registration(
            "cccccccc-cccc-4ccc-8ccc-cccccccccccc",
            "native-lane",
            "sandbox-native-lane",
        );
        registration.place = Some(relay_core::Place {
            workspace: "dev".into(),
            tab: "lane".into(),
            herdr_ids: None,
        });
        recipient.lane = "here:dev:lane".into();
        relay
            .register_openshell(&registration, &recipient, &[])
            .unwrap();
        let lane = registration.full_address().unwrap();
        assert!(relay.invalidate_place(&registration).unwrap());
        let persisted = relay.agent(&registration.name).unwrap().unwrap();
        assert!(
            persisted.place.is_none(),
            "fixture starts from the persisted null state"
        );
        let mut cached = vec![persisted];
        let mut state = WatcherState::default();

        refresh_places(
            &mut relay,
            &ViewHerdr(Some(relay_ops::find::MachineView {
                machine: machine.clone(),
                agents: vec![],
                workspaces: vec![],
                tabs: vec![],
                dropped: 0,
            })),
            &mut cached,
            &machine,
            &mut state,
            &mut |_| {},
        )
        .unwrap();

        assert_eq!(
            cached[0].place, registration.place,
            "the exact current native recipient handle restores its place"
        );
        assert_eq!(
            relay.agent(&registration.name).unwrap().unwrap().place,
            registration.place
        );
        let relay_core::DirectoryRead::Unique(current) = relay.directory_recipient(&lane).unwrap()
        else {
            panic!("the native OpenShell lane remains a unique directory recipient");
        };
        assert_eq!(current.registration.place, registration.place);
    }

    #[test]
    #[trace("FR-19430-AC-7")]
    fn unreadable_native_replaced_marker_does_not_block_peer_recovery_or_heartbeat() {
        let Some(mut relay) = test_relay("native-place-recovery-per-lead") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let machine: MachineName = "here".parse().unwrap();
        let (mut broken, mut broken_recipient) = native_registration(
            "dddddddd-dddd-4ddd-8ddd-dddddddddddd",
            "native-broken",
            "sandbox-native-broken",
        );
        broken.place.as_mut().unwrap().tab = "broken".into();
        broken.last_seen_ms = now_ms();
        broken_recipient.lane = "here:dev:broken".into();
        let (mut healthy, mut healthy_recipient) = native_registration(
            "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee",
            "native-healthy",
            "sandbox-native-healthy",
        );
        healthy.place.as_mut().unwrap().tab = "healthy".into();
        healthy.last_seen_ms = now_ms();
        healthy_recipient.lane = "here:dev:healthy".into();
        for (registration, recipient) in
            [(&broken, &broken_recipient), (&healthy, &healthy_recipient)]
        {
            relay
                .register_openshell(registration, recipient, &[])
                .unwrap();
            assert!(relay.invalidate_place(registration).unwrap());
        }

        let url = std::env::var("IX_RELAY_TEST_URL").expect("test relay uses Redis");
        let mut raw = redis::Client::open(url)
            .and_then(|client| client.get_connection())
            .expect("raw connection to test Redis");
        redis::cmd("LPUSH")
            .arg(format!(
                "{}health:replaced:{}",
                test_prefix("native-place-recovery-per-lead"),
                broken.name
            ))
            .arg("wrong-type")
            .exec(&mut raw)
            .expect("plant a wrong-type replaced marker for one native lead");

        let empty_layout = relay_ops::find::MachineView {
            machine: machine.clone(),
            agents: vec![],
            workspaces: vec![],
            tabs: vec![],
            dropped: 0,
        };
        let mut state = WatcherState {
            live: Liveness::publishing(liveness::HeartbeatConfig {
                machine: machine.clone(),
                pid: 4242,
                version: "test".into(),
                started_at_ms: now_ms(),
                sweep: Duration::from_secs(15),
                ttl: Duration::from_secs(60),
                otlp: otlp::export::StatusHandle::disabled(),
                fleet: fleet::StatusHandle::default(),
            }),
            ..Default::default()
        };
        let tick_result = tick(
            &mut relay,
            &ViewHerdr(Some(empty_layout)),
            &machine,
            &mut state,
            &mut |_| {},
        );
        state
            .live
            .finish_tick(&mut relay, Wake::Sweep, tick_result)
            .unwrap();

        assert!(relay.agent(&broken.name).unwrap().unwrap().place.is_none());
        assert_eq!(
            relay.agent(&healthy.name).unwrap().unwrap().place,
            healthy.place
        );
        assert!(
            relay.heartbeat(&machine).unwrap().is_some(),
            "the successful tick reaches heartbeat publication despite one unreadable marker"
        );
    }

    #[test]
    #[trace("FR-033-AC-5")]
    fn native_start_request_refreshes_only_its_watcher_and_keeps_a_new_socket_claim() {
        let Some(mut relay) = test_relay("native-start-directory-wake") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let machine: MachineName = "here".parse().unwrap();
        let observed = relay_ops::find::MachineView {
            machine: machine.clone(),
            agents: vec![relay_ops::find::HerdrAgent {
                kind: "codex".into(),
                pane_id: "w1:p1".parse().unwrap(),
                tab_id: "w1:t1".parse().unwrap(),
                workspace_id: "w1".parse().unwrap(),
                status: "idle".into(),
                session_name: None,
                session_id: Some("previous-session".parse().unwrap()),
            }],
            workspaces: vec![relay_ops::find::HerdrWorkspace {
                workspace_id: "w1".parse().unwrap(),
                label: "delivery".into(),
                tab_count: 1,
            }],
            tabs: vec![relay_ops::find::HerdrTab {
                tab_id: "w1:t1".parse().unwrap(),
                label: "unrelated".into(),
            }],
            dropped: 0,
        };
        let displaced = relay_ops::enrollment::registrations(&observed)
            .unwrap()
            .remove(0);
        relay.register(&displaced).unwrap();
        let mut cached = vec![displaced.clone()];
        let view = ViewHerdr(Some(observed));
        let mut state = WatcherState {
            last_place_refresh: Some(Instant::now()),
            ..WatcherState::default()
        };
        let tail = relay.log_tail_id().unwrap();
        relay
            .request_directory_refresh(&"elsewhere".parse().unwrap())
            .unwrap();
        assert_ne!(
            relay.log_tail_id().unwrap(),
            tail,
            "a blocked watcher must wake"
        );
        refresh_places(
            &mut relay,
            &view,
            &mut cached,
            &machine,
            &mut state,
            &mut |_| {},
        )
        .unwrap();
        assert!(!relay.directory_available(&machine).unwrap());

        // The watcher cached the old owner before this live claim was committed.
        let session: SessionId = "socket-session".parse().unwrap();
        let mut claimed = displaced.clone();
        claimed.name = AgentName::for_session(&machine, &session);
        claimed.kind = relay_core::CLAUDE_OPERATOR_CLAIM_KIND.into();
        claimed.session_id = Some(session.clone());
        claimed
            .place
            .as_mut()
            .unwrap()
            .herdr_ids
            .as_mut()
            .unwrap()
            .session_id = session;
        relay.claim_socket_placement(&displaced, &claimed).unwrap();
        let revision = relay.begin_directory_observation(&machine).unwrap();
        relay
            .publish_directory(&revision, &revision.event, std::slice::from_ref(&claimed))
            .unwrap();

        relay.request_directory_refresh(&machine).unwrap();
        let tail = relay.log_tail_id().unwrap();
        relay.request_directory_refresh(&machine).unwrap();
        assert_eq!(
            relay.log_tail_id().unwrap(),
            tail,
            "pending requests coalesce"
        );
        assert!(
            relay.log(0, 10).unwrap().is_empty(),
            "wake is not a message"
        );
        refresh_places(
            &mut relay,
            &view,
            &mut cached,
            &machine,
            &mut state,
            &mut |_| {},
        )
        .unwrap();
        let lane = claimed.full_address().unwrap();
        let relay_core::DirectoryRead::Unique(current) = relay.directory_recipient(&lane).unwrap()
        else {
            panic!("the refreshed directory must retain the unique socket claim");
        };
        assert_eq!(current.registration, claimed);
        assert!(
            current.revision() > revision.generation,
            "requested refresh ran inside the normal cadence"
        );
        assert!(!relay.take_directory_refresh(&machine).unwrap());
    }

    struct FailedLayoutWithLiveSocket;

    impl Herdr for FailedLayoutWithLiveSocket {
        fn directory_observations(&self) -> bool {
            true
        }
        fn get(&self, _pane: &PaneId) -> Result<Option<AgentGet>, ProcessError> {
            Ok(None)
        }
        fn notify(&self, _title: &str, _body: &str) -> Result<(), ProcessError> {
            Ok(())
        }
        fn layout(&self, _machine: &MachineName) -> Result<crate::herdr::Layout, ProcessError> {
            Err(ProcessError::Timeout {
                program: "herdr".into(),
                secs: 10,
            })
        }
        fn session_alive(&self, session: &SessionId) -> bool {
            session.as_str() == "socket-session"
        }
    }

    impl Deliverer for FailedLayoutWithLiveSocket {
        fn deliver(&self, _pane: &PaneId, _text: &str) -> Result<(), DeliverError> {
            Ok(())
        }
    }

    #[test]
    #[trace("FR-036-AC-9")]
    fn unreadable_layout_keeps_the_complete_last_verified_directory_snapshot() {
        let mut bus = relay_test_support::Bus::connect("layout-failure-directory-preserved")
            .expect("explicit disposable Redis is required");
        let machine: MachineName = "here".parse().unwrap();
        let view = relay_ops::find::MachineView {
            machine: machine.clone(),
            agents: vec![
                relay_ops::find::HerdrAgent {
                    kind: "codex".into(),
                    pane_id: "w1:p1".parse().unwrap(),
                    tab_id: "w1:t1".parse().unwrap(),
                    workspace_id: "w1".parse().unwrap(),
                    status: "idle".into(),
                    session_name: None,
                    session_id: Some("codex-session".parse().unwrap()),
                },
                relay_ops::find::HerdrAgent {
                    kind: "claude".into(),
                    pane_id: "w1:p2".parse().unwrap(),
                    tab_id: "w1:t2".parse().unwrap(),
                    workspace_id: "w1".parse().unwrap(),
                    status: "idle".into(),
                    session_name: None,
                    session_id: Some("socket-session".parse().unwrap()),
                },
            ],
            workspaces: vec![relay_ops::find::HerdrWorkspace {
                workspace_id: "w1".parse().unwrap(),
                label: "EA".into(),
                tab_count: 2,
            }],
            tabs: vec![
                relay_ops::find::HerdrTab {
                    tab_id: "w1:t1".parse().unwrap(),
                    label: "code".into(),
                },
                relay_ops::find::HerdrTab {
                    tab_id: "w1:t2".parse().unwrap(),
                    label: "socket".into(),
                },
            ],
            dropped: 0,
        };
        let _owner = qualified_directory_view(&mut bus, &view);
        let relay = &mut bus.relay;
        let before = relay.directory_entries(&machine).unwrap().unwrap();
        assert_eq!(before.len(), 2);

        let mut regs = relay.agents().unwrap().registrations;
        let mut state = WatcherState {
            last_place_refresh: None,
            ..WatcherState::default()
        };
        refresh_places(
            relay,
            &FailedLayoutWithLiveSocket,
            &mut regs,
            &machine,
            &mut state,
            &mut |_| {},
        )
        .unwrap();

        let after = relay.directory_entries(&machine).unwrap().unwrap();
        assert_eq!(
            after.iter().map(|r| &r.name).collect::<HashSet<_>>(),
            before.iter().map(|r| &r.name).collect::<HashSet<_>>(),
            "an unreadable layout keeps typed and socket leads in the same snapshot"
        );
    }

    /// A publisher that hands each request body it is asked to send to `bodies`,
    /// with a zero interval so every tick pushes.
    fn recording_publisher(
        here: &MachineName,
        interval: Duration,
    ) -> (otlp::Publisher, std::sync::mpsc::Receiver<Vec<u8>>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let publisher = otlp::Publisher::with_transport(
            otlp::encode::Resource::new("svc", None, here.as_str(), "0.0.0", &[]),
            "collector:4318".into(),
            interval,
            here,
            Box::new(otlp::test_collector::Recording(tx)),
            |_| {},
        )
        .unwrap();
        (publisher, rx)
    }

    /// The tick's layout refresh hands the herdr answer it read to the OTLP push,
    /// joined with the registry, and the push carries the panes with their
    /// registered names; a tick whose layout cannot be read pushes no panes once
    /// they are too old, and never fails (FR-045-AC-5). Deleting the tick's
    /// publish or panes call fails this. Redis lane.
    ///
    /// Tracing: TC-045-05
    /// ACs: FR-045-AC-5
    #[test]
    fn tc_045_05_a_tick_pushes_the_layout_it_read() {
        let Some(mut relay) = test_relay("otlp-wiring") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        register_at(
            &mut relay,
            "here-lead",
            "here",
            Some("wM:p1"),
            Some("s1"),
            now_ms(),
        );
        let view = relay_ops::find::MachineView {
            machine: "here".parse().unwrap(),
            agents: vec![relay_ops::find::HerdrAgent {
                kind: "codex".into(),
                pane_id: "wM:p1".parse().unwrap(),
                tab_id: "wM:t1".parse().unwrap(),
                workspace_id: "wM".parse().unwrap(),
                status: "idle".into(),
                session_name: None,
                session_id: Some("s1".parse().unwrap()),
            }],
            workspaces: vec![relay_ops::find::HerdrWorkspace {
                workspace_id: "wM".parse().unwrap(),
                label: "EA".into(),
                tab_count: 1,
            }],
            tabs: vec![relay_ops::find::HerdrTab {
                tab_id: "wM:t1".parse().unwrap(),
                label: "code".into(),
            }],
            dropped: 0,
        };
        let here: MachineName = "here".parse().unwrap();
        let (publisher, bodies) = recording_publisher(&here, Duration::ZERO);
        let mut state = WatcherState {
            otlp: publisher,
            ..WatcherState::default()
        };

        tick(
            &mut relay,
            &socket::Routed::herdr_only(ViewHerdr(Some(view))),
            &here,
            &mut state,
            &mut |_| {},
        )
        .unwrap();
        assert!(
            matches!(
                relay
                    .directory_recipient(&"here:EA:code".parse().unwrap())
                    .unwrap(),
                relay_core::DirectoryRead::Unique(_)
            ),
            "the actual routed adapter must publish the verified directory"
        );
        let body = String::from_utf8(bodies.recv().unwrap()).unwrap();
        assert!(
            body.contains("\"workspace_label\",\"value\":{\"stringValue\":\"EA\"}")
                && body.contains("\"stringValue\":\"here-lead\""),
            "the push carries the pane with its registered name: {body}"
        );
        assert!(
            body.contains("ix.relay.inbox.depth"),
            "and the relay's health: {body}"
        );
        assert!(
            body.contains("ix.relay.watcher.tick.duration"),
            "and the tick's own duration: {body}"
        );

        // The next refresh (due again) cannot read herdr: the tick still succeeds
        // and still pushes; the panes stay while they are fresh.
        state.last_place_refresh = None;
        tick(&mut relay, &ViewHerdr(None), &here, &mut state, &mut |_| {}).unwrap();
        let body = String::from_utf8(bodies.recv().unwrap()).unwrap();
        assert!(
            body.contains("here-lead"),
            "last panes stay while fresh: {body}"
        );
    }

    fn place(workspace: &str, tab: &str, _tabs: u32) -> relay_core::Place {
        relay_core::Place {
            workspace: workspace.into(),
            tab: tab.into(),
            herdr_ids: None,
        }
    }

    #[test]
    fn tick_refreshes_a_stale_place_from_herdrs_live_layout_for_local_leads_only() {
        let Some(mut relay) = test_relay("refresh-places") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        // Registered before addresses existed (no place), and one with a stale one.
        register_at(
            &mut relay,
            "here-old",
            "here",
            Some("wB:p1"),
            Some("s1"),
            now_ms(),
        );
        register_at(
            &mut relay,
            "here-stale",
            "here",
            Some("wB:p2"),
            Some("s2"),
            now_ms(),
        );
        register_at(
            &mut relay,
            "there-lead",
            "there",
            Some("wB:p1"),
            Some("s3"),
            now_ms(),
        );
        let stale = relay_core::Registration {
            place: Some(place("EA", "2", 3)),
            ..relay
                .agent(&"here-stale".parse().unwrap())
                .unwrap()
                .unwrap()
        };
        relay.register(&stale).unwrap();

        // herdr now: p1 is EA/code, p2 is what used to be tab "3", now "2".
        let herdr = layout_herdr(
            [
                ("wB:p1".parse().unwrap(), place("EA", "code", 2)),
                ("wB:p2".parse().unwrap(), place("EA", "2", 2)),
            ]
            .into_iter()
            .collect(),
            &[("wB:p1", "s1"), ("wB:p2", "s2")],
        );
        let mut state = WatcherState::default();
        tick(
            &mut relay,
            &herdr,
            &"here".parse().unwrap(),
            &mut state,
            &mut |_| {},
        )
        .unwrap();

        let place_of = |relay: &mut Relay, name: &str| {
            relay.agent(&name.parse().unwrap()).unwrap().unwrap().place
        };
        let old = place_of(&mut relay, "here-old").unwrap();
        assert_eq!((old.workspace.as_str(), old.tab.as_str()), ("EA", "code"));
        assert!(
            old.herdr_ids.is_some(),
            "the refreshed place carries Herdr proof"
        );
        let stale = place_of(&mut relay, "here-stale").unwrap();
        assert_eq!((stale.workspace.as_str(), stale.tab.as_str()), ("EA", "2"));
        assert!(
            stale.herdr_ids.is_some(),
            "the refreshed place carries Herdr proof"
        );
        assert_eq!(
            place_of(&mut relay, "there-lead"),
            None,
            "a lead on another machine is not this watcher's to update"
        );
    }

    #[test]
    fn place_refresh_is_throttled_between_ticks() {
        let Some(mut relay) = test_relay("refresh-places-throttle") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        register_at(
            &mut relay,
            "here-lead",
            "here",
            Some("wB:p1"),
            Some("s1"),
            now_ms(),
        );
        let herdr = layout_herdr(
            [("wB:p1".parse().unwrap(), place("EA", "code", 2))]
                .into_iter()
                .collect(),
            &[("wB:p1", "s1")],
        );
        let mut state = WatcherState::default();
        tick(
            &mut relay,
            &herdr,
            &"here".parse().unwrap(),
            &mut state,
            &mut |_| {},
        )
        .unwrap();
        // herdr's layout changes, but the very next tick must not re-read it.
        let moved = layout_herdr(
            [("wB:p1".parse().unwrap(), place("EA", "plan", 2))]
                .into_iter()
                .collect(),
            &[("wB:p1", "s1")],
        );
        tick(
            &mut relay,
            &moved,
            &"here".parse().unwrap(),
            &mut state,
            &mut |_| {},
        )
        .unwrap();
        let got = relay
            .agent(&"here-lead".parse().unwrap())
            .unwrap()
            .unwrap()
            .place;
        let got = got.unwrap();
        assert_eq!((got.workspace.as_str(), got.tab.as_str()), ("EA", "code"));
        assert!(
            got.herdr_ids.is_some(),
            "the refreshed place carries Herdr proof"
        );
    }

    /// Replays the observed absent store, a current record and corrupt store shapes
    /// through the real capacity reader and the watcher's refresh path.
    #[trace(
        "FR-058-AC-1",
        "FR-058-AC-4",
        "FR-070-AC-2",
        "FR-070-AC-5",
        "FR-070-AC-8"
    )]
    #[test]
    fn capacity_store_fixtures_reach_probe_and_heartbeat_without_leaking_data() {
        use relay_core::lane_registry::CapacityFailure;
        let Some(mut bus) = relay_test_support::Bus::connect("capacity-fixtures") else {
            return;
        };
        let here: MachineName = "host-a".parse().unwrap();
        let view = relay_ops::find::MachineView {
            machine: here.clone(),
            agents: vec![],
            workspaces: vec![],
            tabs: vec![],
            dropped: 0,
        };
        let mut collector = fleet::Collector::new(
            here.clone(),
            fleet::health::Profile::default(),
            fleet::fixtures::sources(None),
            fleet::fixtures::INTERVAL,
        );
        let key = bus.key("lane:server-capacity");
        let observation: serde_json::Value = serde_json::from_str(include_str!(
            "../../relay-core/tests/fixtures/capacity/observation.json"
        ))
        .unwrap();
        assert_eq!(observation["key_type"], "none");
        let key_type: String = redis::cmd("TYPE").arg(&key).query(&mut bus.raw).unwrap();
        assert_eq!(key_type, "none");
        assert!(bus.relay.server_capacities().unwrap().is_empty());
        refresh_fleet(
            &mut bus.relay,
            &mut collector,
            &view,
            &[],
            &here,
            &mut |_| {},
        );
        assert!(
            !collector
                .failed_sources()
                .contains(&fleet::health::Source::Capacity)
        );
        assert_eq!(collector.status().get().capacity_failure, None);
        bus.hset_raw(
            "lane:server-capacity",
            "host-a",
            include_str!("../../relay-core/tests/fixtures/capacity/current.json"),
        );
        let records = bus.relay.server_capacities().unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].max_agents, Some(4));
        refresh_fleet(
            &mut bus.relay,
            &mut collector,
            &view,
            &[],
            &here,
            &mut |_| {},
        );
        assert!(
            !collector
                .failed_sources()
                .contains(&fleet::health::Source::Capacity)
        );
        for (payload, want) in [
            ("{broken secret-token", CapacityFailure::Parse),
            (
                r#"{"machine":"host-a","cores":"secret-token"}"#,
                CapacityFailure::Parse,
            ),
        ] {
            bus.hset_raw("lane:server-capacity", "host-a", payload);
            let error = bus.relay.server_capacities().unwrap_err();
            assert_eq!(CapacityFailure::from_error(&error), want);
            refresh_fleet(
                &mut bus.relay,
                &mut collector,
                &view,
                &[],
                &here,
                &mut |_| {},
            );
            assert_eq!(collector.status().get().capacity_failure, Some(want));
            let mut registry = otlp::registry::Registry::new(2, 1);
            collector.fill(&mut registry, Instant::now());
            let point = registry
                .points()
                .iter()
                .find(|p| {
                    p.instrument.name == "ix.fleet.probe_failure"
                        && p.value == otlp::registry::Value::Int(1)
                        && p.attrs
                            .pairs()
                            .iter()
                            .any(|(k, v)| *k == "source" && v == "capacity")
                })
                .unwrap();
            assert!(
                point
                    .attrs
                    .pairs()
                    .iter()
                    .any(|(k, v)| *k == "error_class" && v == want.class())
            );
            assert!(
                point
                    .attrs
                    .pairs()
                    .iter()
                    .any(|(k, v)| *k == "error_message" && v == want.message())
            );
            assert!(!format!("{:?}", point.attrs).contains("secret-token"));
        }
        redis::cmd("DEL").arg(&key).exec(&mut bus.raw).unwrap();
        redis::cmd("SET")
            .arg(&key)
            .arg("secret-token")
            .exec(&mut bus.raw)
            .unwrap();
        let error = bus.relay.server_capacities().unwrap_err();
        assert_eq!(
            CapacityFailure::from_error(&error),
            CapacityFailure::WrongType
        );
        refresh_fleet(
            &mut bus.relay,
            &mut collector,
            &view,
            &[],
            &here,
            &mut |_| {},
        );
        assert_eq!(
            collector.status().get().capacity_failure,
            Some(CapacityFailure::WrongType)
        );
        redis::cmd("DEL").arg(&key).exec(&mut bus.raw).unwrap();
        refresh_fleet(
            &mut bus.relay,
            &mut collector,
            &view,
            &[],
            &here,
            &mut |_| {},
        );
        assert_eq!(collector.status().get().capacity_failure, None);
        assert!(
            !collector
                .failed_sources()
                .contains(&fleet::health::Source::Capacity)
        );
    }

    /// The layout refresh reads each lane's `activity-last` record from the store: a
    /// lane whose hook wrote a recent prompt has its last activity and ticket published, no
    /// lane class, and the `hook_events` source reads ok. Redis lane.
    #[trace("FR-070-AC-9", "FR-045-AC-29")]
    #[test]
    fn tc_070_09_the_layout_refresh_feeds_the_collector_from_the_activity_records() {
        use relay_core::activity::{ActivityEvent, ActivityKind, Harness};
        let Some(mut relay) = test_relay("fleet-feed") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let here: MachineName = "here".parse().unwrap();
        let view = relay_ops::find::MachineView {
            machine: here.clone(),
            agents: vec![relay_ops::find::HerdrAgent {
                kind: "claude".into(),
                pane_id: "wM:p1".parse().unwrap(),
                tab_id: "wM:t1".parse().unwrap(),
                workspace_id: "wM".parse().unwrap(),
                status: "idle".into(),
                session_name: None,
                session_id: None,
            }],
            workspaces: vec![relay_ops::find::HerdrWorkspace {
                workspace_id: "wM".parse().unwrap(),
                label: "EA".into(),
                tab_count: 1,
            }],
            tabs: vec![relay_ops::find::HerdrTab {
                tab_id: "wM:t1".parse().unwrap(),
                label: "code".into(),
            }],
            dropped: 0,
        };
        let mut event = ActivityEvent::new(ActivityKind::Prompt, Harness::Claude, "s-1", 1);
        event.cwd = "/w/ix-relay-swm-205".into();
        event.branch = "swm-205-fleet".into();
        assert!(
            relay
                .record_activity(&"here:EA:code".parse().unwrap(), &event)
                .unwrap()
        );
        let mut collector = fleet::Collector::new(
            here.clone(),
            fleet::health::Profile::default(),
            fleet::fixtures::sources(None),
            fleet::fixtures::INTERVAL,
        );
        refresh_fleet(&mut relay, &mut collector, &view, &[], &here, &mut |_| {});
        let mut registry = otlp::registry::Registry::new(2, 1);
        collector.fill(&mut registry, Instant::now());
        let has = |name: &str, attr: (&str, &str)| {
            registry.points().iter().any(|p| {
                p.instrument.name == name
                    && p.attrs
                        .pairs()
                        .iter()
                        .any(|(k, v)| *k == attr.0 && v == attr.1)
            })
        };
        assert!(has("ix.fleet.lane.last_activity", ("lane", "here:EA:code")));
        assert!(
            registry
                .points()
                .iter()
                .all(|p| p.instrument.name != "ix.fleet.lane.state"),
            "the watcher publishes no lane class"
        );
        assert!(has("ix.fleet.lane.focus_info", ("ticket", "SWM-205")));
        assert!(has("ix.fleet.probe_ok", ("source", "hook_events")));
        assert!(
            !collector
                .failed_sources()
                .contains(&fleet::health::Source::HookEvents)
        );
    }

    /// A refused assignment to a lane of a host with an expired registry lease is exported as
    /// `probe_ok` 0 for that host's `host_registry_stale` source, and as 1 once the host
    /// publishes its lane list again. Redis lane.
    #[trace("FR-072-AC-9")]
    #[test]
    fn tc_072_09_a_stale_host_assignment_refusal_exports_probe_ok_0_until_the_host_refreshes() {
        use relay_core::{LaneScope, Message, ScopeRef, ScopeRefKind, Target, fleet::HostLaneList};
        let Some(mut relay) = test_relay("stale-probe-ok") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let url = std::env::var("IX_RELAY_TEST_URL").expect("set: test_relay returned Some");
        let mut raw = redis::Client::open(url)
            .and_then(|c| c.get_connection())
            .expect("raw connection to test redis");
        let old = HostLaneList {
            machine: "oldhost".parse().unwrap(),
            refreshed_ms: 1,
            lanes: vec!["oldhost:SWM:code".into()],
        };
        redis::cmd("HSET")
            .arg(format!("{}fleet-lanes", test_prefix("stale-probe-ok")))
            .arg("oldhost")
            .arg(serde_json::to_string(&old).unwrap())
            .exec(&mut raw)
            .expect("plant the expired lane list");
        let scope = LaneScope {
            refs: vec![ScopeRef {
                kind: ScopeRefKind::Ticket,
                id: "A-1".into(),
                label: None,
            }],
            description: None,
            set_by: "host-a:SWM:plan".into(),
            set_at_ms: 0,
        };
        let message = Message {
            from: "ix-board".parse().unwrap(),
            to: Target::All,
            text: "take A-1".into(),
            sent_at_ms: 1,
            forwarded: false,
            assignment: None,
        };
        assert!(
            relay
                .assign("oldhost:SWM:code", &scope, &message, 0)
                .is_err()
        );
        let here: MachineName = "here".parse().unwrap();
        let view = relay_ops::find::MachineView {
            machine: here.clone(),
            agents: vec![],
            workspaces: vec![],
            tabs: vec![],
            dropped: 0,
        };
        let mut collector = fleet::Collector::new(
            here.clone(),
            fleet::health::Profile::default(),
            fleet::fixtures::sources(None),
            fleet::fixtures::INTERVAL,
        );
        let stale_probe = |collector: &fleet::Collector| {
            let mut registry = otlp::registry::Registry::new(2, 1);
            collector.fill(&mut registry, Instant::now());
            registry.points().iter().find_map(|p| {
                let pairs = p.instrument.name == "ix.fleet.probe_ok" && {
                    let pairs = p.attrs.pairs();
                    pairs.iter().any(|(k, v)| *k == "host" && v == "oldhost")
                        && pairs
                            .iter()
                            .any(|(k, v)| *k == "source" && v == "host_registry_stale")
                };
                match (&p.value, pairs) {
                    (otlp::registry::Value::Int(v), true) => Some(*v),
                    _ => None,
                }
            })
        };
        assert_eq!(stale_probe(&collector), None, "no defect, no series yet");
        refresh_fleet(&mut relay, &mut collector, &view, &[], &here, &mut |_| {});
        assert_eq!(stale_probe(&collector), Some(0));
        relay
            .publish_lane_list(
                &"oldhost".parse().unwrap(),
                &["oldhost:SWM:code".to_owned()],
            )
            .unwrap();
        refresh_fleet(&mut relay, &mut collector, &view, &[], &here, &mut |_| {});
        assert_eq!(stale_probe(&collector), Some(1));
    }

    fn stale_series(collector: &fleet::Collector, now: Instant) -> Option<i64> {
        let mut registry = otlp::registry::Registry::new(2, 1);
        collector.fill(&mut registry, now);
        registry.points().iter().find_map(|p| {
            let pairs = p.attrs.pairs();
            let hit = p.instrument.name == "ix.fleet.probe_ok"
                && pairs.iter().any(|(k, v)| *k == "host" && v == "oldhost")
                && pairs
                    .iter()
                    .any(|(k, v)| *k == "source" && v == "host_registry_stale");
            match (&p.value, hit) {
                (otlp::registry::Value::Int(v), true) => Some(*v),
                _ => None,
            }
        })
    }

    fn defect(host: &str) -> relay_core::assignment::ProbeDefect {
        relay_core::assignment::ProbeDefect {
            host: host.into(),
            refused: 1,
            last_ms: 1,
        }
    }

    /// A failed defect read keeps the last known defects and fails the `redis` source,
    /// so `probe_ok{source=redis}` reads 0 while the stale export keeps its value.
    #[trace("FR-072-AC-9")]
    #[test]
    fn tc_072_10_a_failed_defect_read_keeps_the_last_defects_and_fails_the_redis_source() {
        let here: MachineName = "here".parse().unwrap();
        let mut collector = fleet::Collector::new(
            here,
            fleet::health::Profile::default(),
            fleet::fixtures::sources(None),
            fleet::fixtures::INTERVAL,
        );
        let now = Instant::now();
        assert!(apply_stale_defects(
            &mut collector,
            now,
            Ok::<_, ()>(vec![defect("oldhost")])
        ));
        collector.set_refresh_redis(true, &mut |_| {});
        collector.set_push_redis(true, &mut |_| {});
        let redis_probe = |c: &fleet::Collector| {
            let mut registry = otlp::registry::Registry::new(2, 1);
            c.fill(&mut registry, now);
            registry.points().iter().find_map(|p| {
                let hit = p.instrument.name == "ix.fleet.probe_ok"
                    && p.attrs
                        .pairs()
                        .iter()
                        .any(|(k, v)| *k == "source" && v == "redis");
                match (&p.value, hit) {
                    (otlp::registry::Value::Int(v), true) => Some(*v),
                    _ => None,
                }
            })
        };
        assert_eq!(redis_probe(&collector), Some(1));
        let ok = apply_stale_defects(&mut collector, now, Err::<Vec<_>, _>("redis down"));
        assert!(!ok);
        collector.set_refresh_redis(ok, &mut |_| {});
        assert_eq!(redis_probe(&collector), Some(0));
        assert_eq!(stale_series(&collector, now), Some(0));
    }

    /// A recovered host exports 1 for the bounded period and is then dropped.
    #[trace("FR-072-AC-9")]
    #[test]
    fn tc_072_11_a_recovered_host_exports_1_for_an_hour_and_is_then_dropped() {
        let here: MachineName = "here".parse().unwrap();
        let mut collector = fleet::Collector::new(
            here,
            fleet::health::Profile::default(),
            fleet::fixtures::sources(None),
            fleet::fixtures::INTERVAL,
        );
        let t0 = Instant::now();
        apply_stale_defects(&mut collector, t0, Ok::<_, ()>(vec![defect("oldhost")]));
        assert_eq!(stale_series(&collector, t0), Some(0));
        let t1 = t0 + Duration::from_secs(30);
        apply_stale_defects(&mut collector, t1, Ok::<_, ()>(vec![]));
        assert_eq!(stale_series(&collector, t1), Some(1));
        let almost = t1 + fleet::STALE_RECOVERED_EXPORT - Duration::from_secs(1);
        apply_stale_defects(&mut collector, almost, Ok::<_, ()>(vec![]));
        assert_eq!(stale_series(&collector, almost), Some(1));
        let gone = t1 + fleet::STALE_RECOVERED_EXPORT;
        apply_stale_defects(&mut collector, gone, Ok::<_, ()>(vec![]));
        assert_eq!(stale_series(&collector, gone), None);
    }

    fn test_relay(test: &str) -> Option<Relay> {
        let url = std::env::var("IX_RELAY_TEST_URL").ok()?;
        let relay = Relay::connect(&url, Duration::from_secs(2)).expect("connect to test redis");
        Some(relay.with_prefix(test_prefix(test)))
    }

    fn test_prefix(test: &str) -> String {
        format!("test:{}:{test}:", std::process::id())
    }

    /// A `Relay` for `test`'s keyspace that reaches Redis through `proxy`.
    fn relay_via(proxy: &FaultProxy, test: &str) -> Relay {
        Relay::connect(&proxy.url, Duration::from_millis(400))
            .expect("connect through the proxy")
            .with_prefix(test_prefix(test))
    }

    fn queue(relay: &mut Relay, name: &str) {
        relay
            .send(&Message {
                from: "sender".parse().unwrap(),
                to: Target::Agent(lead(name)),
                text: "hi".into(),
                sent_at_ms: 0,
                forwarded: false,
                assignment: None,
            })
            .unwrap();
    }

    fn native_registration(
        thread_id: &str,
        sandbox_name: &str,
        sandbox_id: &str,
    ) -> (relay_core::Registration, relay_core::OpenShellRecipient) {
        let recipient = relay_core::OpenShellRecipient {
            gateway: "gateway-a".into(),
            workspace: "default".into(),
            sandbox_name: sandbox_name.into(),
            sandbox_id: sandbox_id.into(),
            thread_id: thread_id.into(),
            lane: "here:dev:native".into(),
        };
        let session = thread_id.parse().unwrap();
        let machine: MachineName = "here".parse().unwrap();
        let registration = relay_core::Registration {
            name: AgentName::for_session(&machine, &session),
            machine,
            kind: relay_core::OPENSHELL_KIND.into(),
            session_id: Some(session),
            cwd: None,
            codex_home: None,
            herdr_pane: None,
            place: Some(relay_core::Place {
                workspace: "dev".into(),
                tab: "native".into(),
                herdr_ids: None,
            }),
            last_seen_ms: 1,
        };
        (registration, recipient)
    }

    #[test]
    #[trace("FR-19430-AC-7")]
    fn retired_native_tombstone_dead_letters_queued_mail_without_reopening_its_name() {
        let Some(mut relay) = test_relay("retired-native-tombstone") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let (old_registration, old_handle) = native_registration(
            "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
            "old-native",
            "sandbox-old",
        );
        relay
            .register_openshell(&old_registration, &old_handle, &[])
            .unwrap();
        relay
            .send(&Message {
                from: "sender".parse().unwrap(),
                to: Target::Agent(old_registration.name.clone()),
                text: "queued before replacement".into(),
                sent_at_ms: 1,
                forwarded: false,
                assignment: None,
            })
            .unwrap();
        let (new_registration, new_handle) = native_registration(
            "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
            "new-native",
            "sandbox-new",
        );
        relay
            .register_openshell(&new_registration, &new_handle, &[])
            .unwrap();
        assert!(
            relay
                .retired_openshell_names()
                .unwrap()
                .contains(&old_registration.name)
        );
        assert!(settle_one_retired_native(&mut relay, &old_registration.name).unwrap());
        assert_eq!(relay.inbox_len(&old_registration.name).unwrap(), 0);
        assert!(relay.agent(&old_registration.name).unwrap().is_none());
        let dead_letters = relay
            .dead_letters(&old_registration.name, NonZeroUsize::new(10).unwrap())
            .unwrap();
        assert_eq!(dead_letters.messages.len(), 1);
        let now = now_ms();
        let receipts = relay
            .receipt_export(&relay_core::receipts::ReceiptRequest {
                since_ms: now.saturating_sub(60_000),
                until_ms: now,
                now_ms: now,
                page_size: 100,
                after: None,
            })
            .unwrap();
        assert!(receipts.events.iter().any(|receipt| {
            receipt.event.outcome == relay_core::receipts::ReceiptOutcome::DeadLettered
                && receipt.event.target == old_registration.name.as_str()
                && receipt.event.reason.as_deref() == Some("undeliverable")
        }));

        let mut changed_handle = old_handle.clone();
        changed_handle.sandbox_id = "sandbox-replacement".into();
        assert!(
            relay
                .register_openshell(&old_registration, &changed_handle, &[])
                .is_err()
        );
    }

    #[test]
    #[trace("FR-19430-AC-7")]
    fn retired_native_settlement_rotates_across_tombstones() {
        let mut retired = HashSet::new();
        retired.insert(lead("old-a"));
        retired.insert(lead("old-b"));
        let mut cursor = 0;
        let first = next_retired_native(&retired, &mut cursor).unwrap().clone();
        let second = next_retired_native(&retired, &mut cursor).unwrap().clone();
        let third = next_retired_native(&retired, &mut cursor).unwrap().clone();
        assert_ne!(first, second);
        assert_eq!(first, third);
    }

    #[test]
    #[trace("FR-19430-AC-5", "FR-19430-AC-7")]
    fn exact_openshell_not_found_settles_undeliverable_receipt() {
        struct NotFound {
            calls: std::cell::RefCell<usize>,
        }
        impl herdr_cli::ProcessRunner for NotFound {
            fn run(
                &self,
                program: &str,
                _args: &[&str],
                _timeout: Duration,
            ) -> std::result::Result<herdr_cli::Output, ProcessError> {
                assert_eq!(program, "openshell");
                *self.calls.borrow_mut() += 1;
                Ok(herdr_cli::Output {
                    status_code: 1,
                    success: false,
                    stdout: Vec::new(),
                    stderr: b"rpc error: code = NotFound desc = sandbox not found: native-target"
                        .to_vec(),
                })
            }
        }

        let Some(mut relay) = test_relay("native-exact-not-found-settlement") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        register(&mut relay, "sender", "here", None, None);
        let (registration, recipient) = native_registration(
            "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee",
            "native-target",
            "sandbox-native-target",
        );
        relay
            .register_openshell(&registration, &recipient, &[])
            .unwrap();
        relay
            .send(&Message {
                from: "sender".parse().unwrap(),
                to: Target::Agent(registration.name.clone()),
                text: "must not forward after exact absence".into(),
                sent_at_ms: 77,
                forwarded: false,
                assignment: None,
            })
            .unwrap();
        let popped = relay
            .pop_inbox_budget(
                &registration.name,
                NATIVE_BATCH,
                MAX_PROMPT_BYTES,
                Claim::new(Popper::Watcher),
            )
            .unwrap();
        let batch = popped.batch.unwrap();
        let original_id = popped.original_ids[0].clone().unwrap();
        let runner = NotFound {
            calls: std::cell::RefCell::default(),
        };
        let terminal = crate::herdr::deliver_openshell_with_runner(
            &runner,
            &recipient,
            &[],
            "must not forward after exact absence",
        )
        .unwrap_err();
        assert!(matches!(terminal, DeliverError::Undeliverable(_)));
        assert_eq!(*runner.calls.borrow(), 1);
        let mut state = WatcherState::new(Duration::from_secs(1), Duration::from_secs(10));
        state.native_pending = Some(NativePending {
            lead: registration.name.clone(),
            batch: PoppedBatch {
                batch,
                messages: popped.messages,
                rendered: "must not forward after exact absence".into(),
                senders: String::new(),
            },
            thread_id: recipient.thread_id,
            original_ids: popped.original_ids,
            completion: Some(Err(terminal)),
            timed_out: false,
            worker_finished: true,
            attempt_id: 1,
            started_at: Instant::now(),
            reply_sent: HashSet::new(),
        });
        settle_native_pending(&mut relay, &mut state, &mut |_| {});
        assert!(state.native_pending.is_none());
        let now = now_ms();
        let receipts = relay
            .receipt_export(&relay_core::receipts::ReceiptRequest {
                since_ms: now.saturating_sub(60_000),
                until_ms: now,
                now_ms: now,
                page_size: 100,
                after: None,
            })
            .unwrap();
        let settled = receipts
            .events
            .iter()
            .find(|receipt| {
                receipt.event.original_id == original_id
                    && receipt.event.outcome == relay_core::receipts::ReceiptOutcome::DeadLettered
            })
            .expect("exact source receipt is present in the receipt query");
        assert_eq!(
            settled.event.outcome,
            relay_core::receipts::ReceiptOutcome::DeadLettered
        );
        assert_eq!(settled.event.reason.as_deref(), Some("undeliverable"));
        assert_eq!(settled.event.target, registration.name.as_str());
    }

    #[test]
    #[trace("FR-19430-AC-6")]
    fn native_worker_queue_is_bounded_and_dispatch_never_waits_for_capacity() {
        let (tx, _rx) = mpsc::sync_channel::<NativeTask>(1);
        let task = || NativeTask {
            recipient: relay_core::OpenShellRecipient {
                gateway: "gateway-a".into(),
                workspace: "default".into(),
                sandbox_name: "native-a".into(),
                sandbox_id: "sandbox-a".into(),
                thread_id: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into(),
                lane: "here:dev:native".into(),
            },
            exec_env: Vec::new(),
            lead: "here:dev:native".parse().unwrap(),
            batch: relay_core::BatchId::new(1),
            attempt_id: 1,
            book: AddressBook::default(),
        };
        let worker = NativeWorker {
            tx,
            rx: mpsc::sync_channel::<NativeResult>(1).1,
            _thread: std::thread::spawn(|| {}),
        };
        assert!(queue_native_task(&worker.tx, task()));
        assert!(!queue_native_task(&worker.tx, task()));
    }

    #[test]
    #[trace("FR-19430-AC-6")]
    fn unreadable_native_lease_renewal_does_not_block_ordinary_delivery_or_heartbeat() {
        let Some(mut relay) = test_relay("native-unreadable-lease-does-not-block-tick") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let machine: MachineName = "here".parse().unwrap();
        let (native_reg, native_recipient) = native_registration(
            "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
            "unreadable-native",
            "sandbox-unreadable",
        );
        relay
            .register_openshell(&native_reg, &native_recipient, &[])
            .unwrap();
        relay
            .send(&Message {
                from: "sender".parse().unwrap(),
                to: Target::Agent(native_reg.name.clone()),
                text: "native attempt remains outstanding".into(),
                sent_at_ms: now_ms(),
                forwarded: false,
                assignment: None,
            })
            .unwrap();
        let popped = relay
            .pop_inbox_budget(
                &native_reg.name,
                NATIVE_BATCH,
                MAX_PROMPT_BYTES,
                Claim::new(Popper::Watcher),
            )
            .unwrap();
        let batch = popped.batch.unwrap();

        let ordinary_session: SessionId = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb".parse().unwrap();
        let ordinary_pane: PaneId = "w1:p1".parse().unwrap();
        let ordinary_reg = relay_core::Registration {
            name: AgentName::for_session(&machine, &ordinary_session),
            machine: machine.clone(),
            kind: "codex".into(),
            session_id: Some(ordinary_session.clone()),
            cwd: None,
            codex_home: None,
            herdr_pane: Some(ordinary_pane),
            place: Some(place("w1", "w1:t1", 1)),
            last_seen_ms: now_ms(),
        };
        relay.register(&ordinary_reg).unwrap();
        relay
            .send(&Message {
                from: "sender".parse().unwrap(),
                to: Target::Agent(ordinary_reg.name.clone()),
                text: "ordinary delivery still proceeds".into(),
                sent_at_ms: now_ms(),
                forwarded: false,
                assignment: None,
            })
            .unwrap();

        let url = std::env::var("IX_RELAY_TEST_URL").unwrap();
        let inflight_key = format!(
            "{}inflight:{}",
            test_prefix("native-unreadable-lease-does-not-block-tick"),
            native_reg.name
        );
        assert_eq!(
            raw_command(&url, &["SET", &inflight_key, "wrong-type"]),
            "+OK"
        );

        let herdr = StubHerdr {
            session_id: Some("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"),
            prompts: std::cell::RefCell::new(Vec::new()),
        };
        let mut state = WatcherState {
            native_pending: Some(NativePending {
                lead: native_reg.name.clone(),
                batch: PoppedBatch {
                    batch,
                    messages: popped.messages,
                    rendered: "native attempt remains outstanding".into(),
                    senders: String::new(),
                },
                thread_id: native_recipient.thread_id,
                original_ids: popped.original_ids,
                completion: None,
                timed_out: true,
                worker_finished: false,
                attempt_id: 1,
                started_at: Instant::now() - NATIVE_DELIVERY_TIMEOUT,
                reply_sent: HashSet::new(),
            }),
            live: Liveness::publishing(HeartbeatConfig {
                machine: machine.clone(),
                pid: 4242,
                version: "test".into(),
                started_at_ms: now_ms(),
                sweep: Duration::from_secs(15),
                ttl: Duration::from_secs(60),
                otlp: otlp::export::StatusHandle::disabled(),
                fleet: fleet::StatusHandle::default(),
            }),
            ..Default::default()
        };
        let mut logs = Vec::new();
        tick(&mut relay, &herdr, &machine, &mut state, &mut |line| {
            logs.push(line)
        })
        .unwrap();
        state
            .live
            .finish_tick(&mut relay, Wake::Sweep, Ok(()))
            .unwrap();

        assert!(
            herdr
                .prompts
                .borrow()
                .iter()
                .any(|(_, prompt)| prompt.contains("ordinary delivery still proceeds")),
            "ordinary Herdr delivery completes despite unreadable native lease data"
        );
        assert!(
            logs.iter()
                .any(|line| line.contains("hub_round_trip") && line.contains("answered")),
            "heartbeat work completes despite unreadable native lease data: {logs:?}"
        );
        assert!(relay.heartbeat(&machine).unwrap().is_some());
        assert!(
            logs.iter()
                .any(|line| line.contains("watcher lease renewal failed"))
        );
        assert!(
            logs.iter()
                .any(|line| line.contains("cannot inspect in-flight mail while pruning")),
            "prune_unbound isolates the unreadable native registration: {logs:?}"
        );
        assert!(state.native_pending.is_some());
        raw_command(&url, &["DEL", &inflight_key]);
    }

    #[test]
    #[trace("FR-19430-AC-4", "FR-19430-AC-6", "FR-19430-AC-9")]
    fn native_recovery_faults_hold_native_admission_without_blocking_ordinary_or_heartbeat() {
        use relay_core::native_operation::NativeOutcome;

        for fault in [
            "malformed-foreign",
            "unsupported-foreign",
            "missing-reply-sender",
        ] {
            let test = format!("native-recovery-isolation-{fault}");
            let Some(mut relay) = test_relay(&test) else {
                eprintln!("skipping: IX_RELAY_TEST_URL unset");
                return;
            };
            let machine: MachineName = "here".parse().unwrap();
            let (mut native_reg, recipient) = native_registration(
                "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
                "held-native",
                "sandbox-held",
            );
            native_reg.last_seen_ms = now_ms();
            relay
                .register_openshell(&native_reg, &recipient, &[])
                .unwrap();
            let ordinary_session: SessionId =
                "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb".parse().unwrap();
            let ordinary = relay_core::Registration {
                name: AgentName::for_session(&machine, &ordinary_session),
                machine: machine.clone(),
                kind: "codex".into(),
                session_id: Some(ordinary_session),
                cwd: None,
                codex_home: None,
                herdr_pane: Some("w1:p1".parse().unwrap()),
                place: Some(place("w1", "w1:t1", 1)),
                last_seen_ms: now_ms(),
            };
            relay.register(&ordinary).unwrap();
            let original = Message {
                from: "missing-original-sender".parse().unwrap(),
                to: Target::Agent(native_reg.name.clone()),
                text: "retained original".into(),
                sent_at_ms: now_ms(),
                forwarded: false,
                assignment: None,
            };
            relay.send(&original).unwrap();
            let popped = relay
                .pop_inbox_budget(
                    &native_reg.name,
                    NATIVE_BATCH,
                    MAX_PROMPT_BYTES,
                    Claim::new(Popper::Watcher),
                )
                .unwrap();
            relay
                .reserve_native_operation(&native_reg.name, popped.batch.unwrap(), 7, &recipient)
                .unwrap();
            let operation = relay.native_operations().unwrap().remove(0);
            let url = std::env::var("IX_RELAY_TEST_URL").unwrap();
            let mut store = redis::Client::open(url).unwrap().get_connection().unwrap();
            let journal = format!("{}native-operations", test_prefix(&test));
            let foreign_key = "foreign-unreadable";
            let foreign_raw = if fault == "malformed-foreign" {
                Some("{unreadable".to_owned())
            } else if fault == "unsupported-foreign" {
                let mut foreign = operation.clone();
                foreign.schema = 2;
                foreign.recipient.lane = "elsewhere:dev:native".into();
                Some(serde_json::to_string(&foreign).unwrap())
            } else {
                relay
                    .complete_native_operation(
                        &operation.key(),
                        &NativeOutcome::Completed {
                            output: "attributable completed output".into(),
                            reply: "original reply".into(),
                        },
                        None,
                    )
                    .unwrap();
                None
            };
            if let Some(raw) = &foreign_raw {
                redis::cmd("HSET")
                    .arg(&journal)
                    .arg(foreign_key)
                    .arg(raw)
                    .exec(&mut store)
                    .unwrap();
            }
            relay
                .send(&Message {
                    text: "new native work waits".into(),
                    ..original
                })
                .unwrap();
            relay
                .send(&Message {
                    from: "sender".parse().unwrap(),
                    to: Target::Agent(ordinary.name.clone()),
                    text: "ordinary recovery-isolation control".into(),
                    sent_at_ms: now_ms(),
                    forwarded: false,
                    assignment: None,
                })
                .unwrap();
            let herdr = StubHerdr {
                session_id: Some("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"),
                prompts: std::cell::RefCell::new(Vec::new()),
            };
            let mut state = WatcherState {
                live: Liveness::publishing(HeartbeatConfig {
                    machine: machine.clone(),
                    pid: 4242,
                    version: "test".into(),
                    started_at_ms: now_ms(),
                    sweep: Duration::from_secs(15),
                    ttl: Duration::from_secs(60),
                    otlp: otlp::export::StatusHandle::disabled(),
                    fleet: fleet::StatusHandle::default(),
                }),
                ..Default::default()
            };
            let mut logs = Vec::new();
            tick(&mut relay, &herdr, &machine, &mut state, &mut |line| {
                logs.push(line)
            })
            .unwrap();
            state
                .live
                .finish_tick(&mut relay, Wake::Sweep, Ok(()))
                .unwrap();
            assert!(
                herdr
                    .prompts
                    .borrow()
                    .iter()
                    .any(|(_, text)| text.contains("ordinary recovery-isolation control")),
                "{fault}: {logs:?}"
            );
            assert!(relay.heartbeat(&machine).unwrap().is_some(), "{fault}");
            assert!(
                logs.iter()
                    .any(|line| line.contains("native admission held")),
                "{fault}: {logs:?}"
            );
            assert_eq!(
                state.native_attempt_seq, 0,
                "{fault}: no new native execution admitted"
            );
            assert_eq!(relay.inbox_len(&native_reg.name).unwrap(), 1, "{fault}");
            let retained: String = redis::cmd("HGET")
                .arg(&journal)
                .arg(operation.key())
                .query(&mut store)
                .unwrap();
            let retained: relay_core::native_operation::NativeOperation =
                serde_json::from_str(&retained).unwrap();
            assert!(!retained.settled, "{fault}: original custody remains held");
            assert_eq!(retained.originals, operation.originals, "{fault}");
            if let Some(raw) = foreign_raw {
                let after: String = redis::cmd("HGET")
                    .arg(&journal)
                    .arg(foreign_key)
                    .query(&mut store)
                    .unwrap();
                assert_eq!(after, raw, "unreadable evidence is never deleted");
            }
        }
    }

    #[test]
    #[trace("FR-19430-AC-6")]
    fn unanswered_native_delivery_times_out_without_blocking_tick_heartbeat_or_herdr() {
        let Some(mut relay) = test_relay("native-timeout-does-not-block-tick") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let machine: MachineName = "here".parse().unwrap();
        let (native_reg, native_recipient) = native_registration(
            "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
            "hung-native",
            "sandbox-hung",
        );
        relay
            .register_openshell(&native_reg, &native_recipient, &[])
            .unwrap();
        relay
            .send(&Message {
                from: "sender".parse().unwrap(),
                to: Target::Agent(native_reg.name.clone()),
                text: "native request that never completes".into(),
                sent_at_ms: now_ms(),
                forwarded: false,
                assignment: None,
            })
            .unwrap();
        let popped = relay
            .pop_inbox_budget(
                &native_reg.name,
                NATIVE_BATCH,
                MAX_PROMPT_BYTES,
                Claim::new(Popper::Watcher),
            )
            .unwrap();
        let batch = popped.batch.unwrap();
        let popped_at_ms = now_ms();

        let (second_native_reg, second_native_recipient) = native_registration(
            "cccccccc-cccc-4ccc-8ccc-cccccccccccc",
            "queued-native",
            "sandbox-queued",
        );
        relay
            .register_openshell(&second_native_reg, &second_native_recipient, &[])
            .unwrap();
        relay
            .send(&Message {
                from: "sender".parse().unwrap(),
                to: Target::Agent(second_native_reg.name.clone()),
                text: "second native request must wait for the late result".into(),
                sent_at_ms: now_ms(),
                forwarded: false,
                assignment: None,
            })
            .unwrap();

        let ordinary_session: SessionId = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb".parse().unwrap();
        let ordinary_pane: PaneId = "w1:p1".parse().unwrap();
        let ordinary_reg = relay_core::Registration {
            name: AgentName::for_session(&machine, &ordinary_session),
            machine: machine.clone(),
            kind: "codex".into(),
            session_id: Some(ordinary_session.clone()),
            cwd: None,
            codex_home: None,
            herdr_pane: Some(ordinary_pane.clone()),
            place: Some(place("w1", "w1:t1", 1)),
            last_seen_ms: now_ms(),
        };
        relay.register(&ordinary_reg).unwrap();
        relay
            .send(&Message {
                from: "sender".parse().unwrap(),
                to: Target::Agent(ordinary_reg.name.clone()),
                text: "ordinary delivery must continue".into(),
                sent_at_ms: now_ms(),
                forwarded: false,
                assignment: None,
            })
            .unwrap();

        // This worker models a native recipient that never answers. It owns no
        // tick connection and blocks after receiving the first task.
        let (tx, tasks) = mpsc::sync_channel::<NativeTask>(1);
        let (late_results, rx) = mpsc::sync_channel::<NativeResult>(1);
        let (release_worker, release_rx) = mpsc::channel::<()>();
        let thread = std::thread::spawn(move || {
            for _ in 0..2 {
                if tasks.recv().is_err() || release_rx.recv().is_err() {
                    return;
                }
            }
        });
        let herdr = StubHerdr {
            session_id: Some("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"),
            prompts: std::cell::RefCell::new(Vec::new()),
        };
        assert!(queue_native_task(
            &tx,
            NativeTask {
                recipient: native_recipient.clone(),
                exec_env: Vec::new(),
                lead: native_reg.name.clone(),
                batch,
                attempt_id: 1,
                book: AddressBook::default(),
            }
        ));
        let mut state = WatcherState {
            native_attempt_seq: 2,
            native_worker: Some(NativeWorker {
                tx,
                rx,
                _thread: thread,
            }),
            native_pending: Some(NativePending {
                lead: native_reg.name.clone(),
                batch: PoppedBatch {
                    batch,
                    messages: popped.messages,
                    rendered: "hung native request".into(),
                    senders: String::new(),
                },
                thread_id: native_recipient.thread_id.clone(),
                original_ids: popped.original_ids,
                completion: None,
                timed_out: false,
                worker_finished: false,
                attempt_id: 1,
                started_at: Instant::now(),
                reply_sent: HashSet::new(),
            }),
            live: Liveness::publishing(HeartbeatConfig {
                machine: machine.clone(),
                pid: 4242,
                version: "test".into(),
                started_at_ms: now_ms(),
                sweep: Duration::from_secs(15),
                ttl: Duration::from_secs(60),
                otlp: otlp::export::StatusHandle::disabled(),
                fleet: fleet::StatusHandle::default(),
            }),
            ..Default::default()
        };

        let mut logs = Vec::new();
        tick(&mut relay, &herdr, &machine, &mut state, &mut |line| {
            logs.push(line)
        })
        .unwrap();
        state.native_pending.as_mut().unwrap().started_at =
            Instant::now() - NATIVE_DELIVERY_TIMEOUT;
        tick(&mut relay, &herdr, &machine, &mut state, &mut |line| {
            logs.push(line)
        })
        .unwrap();
        state
            .live
            .finish_tick(&mut relay, Wake::Sweep, Ok(()))
            .unwrap();
        assert!(
            herdr
                .prompts
                .borrow()
                .iter()
                .any(|(_, prompt)| prompt.contains("ordinary delivery must continue")),
            "ordinary Herdr delivery completed while native worker was unanswered"
        );
        assert!(
            logs.iter()
                .any(|line| line.contains("hub_round_trip") && line.contains("answered")),
            "the sweep heartbeat path reached Redis: {logs:?}"
        );
        assert!(relay.heartbeat(&machine).unwrap().is_some());
        assert!(
            matches!(
                state
                    .native_pending
                    .as_ref()
                    .and_then(|pending| pending.completion.as_ref()),
                Some(Err(DeliverError::Ambiguous(_)))
            ),
            "the timed out native result stays ambiguous and in flight"
        );
        assert!(
            relay
                .batch_is_inflight(&native_reg.name, batch, Popper::Watcher)
                .unwrap()
        );
        let renewed_lease_probe_ms =
            popped_at_ms + i64::try_from(relay_core::WATCHER_LEASE.as_millis()).unwrap() + 1;
        let still_owned = relay
            .reap_expired(&native_reg.name, Now::AtMs(renewed_lease_probe_ms))
            .unwrap();
        assert_eq!(
            still_owned.requeued + still_owned.dead + still_owned.stuck,
            0,
            "the tick renewed the outstanding native batch lease before its original deadline"
        );
        assert_eq!(relay.inbox_len(&second_native_reg.name).unwrap(), 1);

        // A late NotSent result must not requeue the timed out batch. Once the
        // old worker is known to have finished, the next native task may start.
        late_results
            .send(NativeResult {
                lead: native_reg.name.clone(),
                batch,
                attempt_id: 1,
                completed_at: state.native_pending.as_ref().unwrap().started_at
                    + NATIVE_DELIVERY_TIMEOUT
                    + Duration::from_millis(1),
                result: Err(DeliverError::NotSent("late worker result".into())),
            })
            .unwrap();
        let _ = release_worker.send(());
        tick(&mut relay, &herdr, &machine, &mut state, &mut |line| {
            logs.push(line)
        })
        .unwrap();
        assert!(
            relay
                .batch_is_inflight(&native_reg.name, batch, Popper::Watcher)
                .unwrap()
        );
        assert_eq!(relay.inbox_len(&second_native_reg.name).unwrap(), 0);
        assert_eq!(
            state
                .native_pending
                .as_ref()
                .map(|pending| (&pending.lead, pending.attempt_id)),
            Some((&second_native_reg.name, 2)),
            "late completion cannot settle the old batch or replace the new attempt"
        );

        late_results
            .send(NativeResult {
                lead: native_reg.name.clone(),
                batch,
                attempt_id: 1,
                completed_at: Instant::now(),
                result: Err(DeliverError::NotSent("duplicate stale result".into())),
            })
            .unwrap();
        tick(&mut relay, &herdr, &machine, &mut state, &mut |line| {
            logs.push(line)
        })
        .unwrap();
        assert_eq!(
            state
                .native_pending
                .as_ref()
                .map(|pending| (&pending.lead, pending.attempt_id)),
            Some((&second_native_reg.name, 2)),
            "a stale result cannot settle another batch"
        );
        let _ = release_worker.send(());
    }

    #[test]
    #[trace("FR-19430-AC-6")]
    fn persisted_codex_homes_route_private_bus_delivery_and_a_missing_one_means_the_standard_home()
    {
        let Some(mut relay) = test_relay("persisted-codex-home-routing") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let machine: MachineName = "here".parse().unwrap();
        let pane: PaneId = "w1:p1".parse().unwrap();
        let registrations = [
            (
                "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
                Some("/private/home-a"),
            ),
            (
                "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
                Some("/private/home-b"),
            ),
            ("cccccccc-cccc-4ccc-8ccc-cccccccccccc", None),
        ]
        .into_iter()
        .map(|(session_text, home)| {
            let session: SessionId = session_text.parse().unwrap();
            relay_core::Registration {
                name: AgentName::for_session(&machine, &session),
                machine: machine.clone(),
                kind: "codex".into(),
                session_id: Some(session),
                cwd: None,
                codex_home: home.map(std::path::PathBuf::from),
                herdr_pane: Some(pane.clone()),
                place: Some(place("w1", "w1:t1", 1)),
                last_seen_ms: now_ms(),
            }
        })
        .collect::<Vec<_>>();
        for registration in &registrations {
            relay.register(registration).unwrap();
            relay
                .send(&Message {
                    from: "sender".parse().unwrap(),
                    to: Target::Agent(registration.name.clone()),
                    text: "route to my registered Codex home".into(),
                    sent_at_ms: now_ms(),
                    forwarded: false,
                    assignment: None,
                })
                .unwrap();
        }

        let reloaded = registrations
            .iter()
            .map(|registration| relay.agent(&registration.name).unwrap().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(reloaded[0].codex_home, Some("/private/home-a".into()));
        assert_eq!(reloaded[1].codex_home, Some("/private/home-b".into()));
        assert_eq!(reloaded[2].codex_home, None);

        let herdr = HomeCapture {
            homes: std::cell::RefCell::new(Vec::new()),
        };
        for registration in &reloaded {
            let book = OnceCell::new();
            let mut inbox = RelayInbox {
                relay: &mut relay,
                lead: &registration.name,
                registry: &reloaded,
                book: &book,
                lost: None,
            };
            let outcome = try_deliver(
                &herdr,
                watch::DeliveryContext {
                    lead: registration.name.as_str(),
                    kind: &registration.kind,
                    pane: registration.herdr_pane.as_ref().unwrap(),
                    registered_session_id: registration.session_id.as_ref(),
                    registered_codex_home: registration.codex_home.as_deref(),
                },
                Notice::Needed,
                false,
                &mut inbox,
            );
            assert!(matches!(outcome, Outcome::Delivered { messages: 1 }));
        }
        assert_eq!(
            herdr.homes.borrow().as_slice(),
            [
                std::path::PathBuf::from("/private/home-a"),
                std::path::PathBuf::from("/private/home-b"),
                std::path::PathBuf::from("/private/standard"),
            ]
        );
    }

    #[test]
    #[trace("FR-19430-AC-7")]
    fn stopped_unregister_suppresses_a_late_successful_native_reply() {
        let Some(mut relay) = test_relay("native-unregister-late-result") else {
            return;
        };
        let (registration, recipient) = native_registration(
            "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
            "fixture-native",
            "immutable-fixture-id",
        );
        let sender_registration = relay_core::Registration {
            name: "sender".parse().unwrap(),
            machine: "here".parse().unwrap(),
            kind: "claude".into(),
            session_id: Some("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb".parse().unwrap()),
            cwd: None,
            codex_home: None,
            herdr_pane: None,
            place: Some(relay_core::Place {
                workspace: "dev".into(),
                tab: "sender".into(),
                herdr_ids: None,
            }),
            last_seen_ms: 1,
        };
        relay.register(&sender_registration).unwrap();
        relay
            .register_openshell(&registration, &recipient, &[])
            .unwrap();
        relay
            .send(&Message {
                from: "sender".parse().unwrap(),
                to: Target::Agent(registration.name.clone()),
                text: "prompt".into(),
                sent_at_ms: 1_800_000_000_000,
                forwarded: false,
                assignment: None,
            })
            .unwrap();
        let popped = relay
            .pop_inbox_budget(
                &registration.name,
                NATIVE_BATCH,
                MAX_PROMPT_BYTES,
                Claim::new(Popper::Watcher),
            )
            .unwrap();
        let batch = popped.batch.unwrap();
        let pending = NativePending {
            lead: registration.name.clone(),
            batch: PoppedBatch {
                batch,
                messages: popped.messages,
                rendered: "prompt".into(),
                senders: String::new(),
            },
            thread_id: recipient.thread_id.clone(),
            original_ids: popped.original_ids,
            completion: Some(Ok(deliver::OpenShellDelivery {
                evidence: relay_core::receipts::DeliveryEvidence::CodexQueued,
                reply: "late result".into(),
                output: Vec::new(),
                recipient_unavailable: None,
            })),
            timed_out: false,
            worker_finished: true,
            attempt_id: 1,
            started_at: Instant::now(),
            reply_sent: HashSet::new(),
        };
        let proof = relay_core::OpenShellLifecycleProof {
            gateway: recipient.gateway.clone(),
            workspace: recipient.workspace.clone(),
            sandbox_name: recipient.sandbox_name.clone(),
            sandbox_id: recipient.sandbox_id.clone(),
            state: relay_core::OpenShellLifecycleState::Stopped,
        };
        let (_, _, reconciled) = relay.unregister_openshell(&recipient, &proof).unwrap();
        assert_eq!(reconciled, 1);

        let mut state = WatcherState::new(Duration::from_secs(1), Duration::from_secs(10));
        state.native_pending = Some(pending);
        settle_native_pending(&mut relay, &mut state, &mut |_| {});
        assert!(state.native_pending.is_none());
        assert_eq!(relay.inbox_len(&sender_registration.name).unwrap(), 0);
    }

    #[test]
    #[trace("FR-081-AC-4", "FR-081-AC-5")]
    fn native_final_preparation_failure_retains_owned_lease_without_reply_or_ack() {
        let Some(mut relay) = test_relay("native-final-preparation-failure") else {
            return;
        };
        let (registration, recipient) = native_registration(
            "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
            "fixture-native",
            "immutable-fixture-id",
        );
        relay
            .register_openshell(&registration, &recipient, &[])
            .unwrap();
        relay
            .send(&Message {
                from: "sender".parse().unwrap(),
                to: Target::Agent(registration.name.clone()),
                text: "retain this original".into(),
                sent_at_ms: 44,
                forwarded: false,
                assignment: None,
            })
            .unwrap();
        let popped = relay
            .pop_inbox_budget(
                &registration.name,
                NATIVE_BATCH,
                MAX_PROMPT_BYTES,
                Claim::new(Popper::Watcher),
            )
            .unwrap();
        let mut changed = recipient.clone();
        changed.sandbox_id = "different-instance".into();
        let task = NativeTask {
            recipient: changed,
            exec_env: Vec::new(),
            lead: registration.name.clone(),
            batch: popped.batch.unwrap(),
            attempt_id: 1,
            book: AddressBook::default(),
        };
        let result = prepare_native_task(&mut relay, &task);
        assert!(matches!(result, Err(DeliverError::Deferred(_))));
        let mut state =
            WatcherState {
                native_pending: Some(NativePending {
                    lead: registration.name.clone(),
                    batch: PoppedBatch {
                        batch: task.batch,
                        messages: popped.messages,
                        rendered: String::new(),
                        senders: String::new(),
                    },
                    thread_id: recipient.thread_id,
                    original_ids: popped.original_ids,
                    completion: Some(result.map(|_| {
                        unreachable!("failed preparation never reports provider acceptance")
                    })),
                    timed_out: false,
                    worker_finished: true,
                    attempt_id: 1,
                    started_at: Instant::now(),
                    reply_sent: HashSet::new(),
                }),
                ..Default::default()
            };
        settle_native_pending(&mut relay, &mut state, &mut |_| {});
        assert_eq!(relay.inflight_len(&registration.name).unwrap(), 1);
        assert_eq!(relay.inbox_len(&registration.name).unwrap(), 0);
        let now = now_ms();
        let events = relay
            .receipt_export(&relay_core::receipts::ReceiptRequest {
                since_ms: now.saturating_sub(60_000),
                until_ms: now,
                now_ms: now,
                page_size: 100,
                after: None,
            })
            .unwrap();
        assert!(!events.events.iter().any(|receipt| matches!(
            receipt.event.outcome,
            relay_core::receipts::ReceiptOutcome::Delivered
                | relay_core::receipts::ReceiptOutcome::Acknowledged
        )));
    }

    #[test]
    #[trace("FR-19430-AC-4", "FR-19430-AC-5")]
    fn native_diagnostic_line_uses_shared_original_operation_and_attempt() {
        let (registration, recipient) = native_registration(
            "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
            "diagnostic-native",
            "diagnostic-immutable",
        );
        let task = NativeTask {
            recipient,
            exec_env: Vec::new(),
            lead: registration.name,
            batch: relay_core::BatchId::new(3),
            attempt_id: 17,
            book: AddressBook::default(),
        };
        let diagnostic = herdr::native_process_diagnostic(
            &herdr_cli::ProcessError::Timeout {
                program: "openshell".into(),
                secs: 30,
            },
            "private original body",
            &[],
        );
        let line = native_diagnostic_line(&task, &diagnostic);
        let observed = relay_core::native_operation::NativeDeliveryDiagnostic::from_log_line(&line)
            .unwrap()
            .unwrap();
        assert_eq!(
            observed.operation,
            relay_core::native_operation::NativeOperation::binding_key(&task.lead, 3, 17)
        );
        assert_eq!(observed.attempt_id, 17);
        assert_eq!(
            observed.diagnostic.category,
            relay_core::native_operation::NativeFailureCategory::Timeout
        );
        assert_eq!(observed.diagnostic.timeout_secs, Some(30));
        assert!(!line.contains("private original body"));
    }

    #[test]
    #[trace("FR-19430-AC-4", "FR-19430-AC-5")]
    fn native_failure_diagnostic_keeps_original_ambiguous_without_receipts_or_settlement() {
        let Some(mut relay) = test_relay("native-failure-diagnostic") else {
            return;
        };
        let (registration, recipient) = native_registration(
            "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
            "diagnostic-native",
            "diagnostic-immutable",
        );
        relay
            .register_openshell(&registration, &recipient, &[])
            .unwrap();
        relay
            .send(&Message {
                from: "sender".parse().unwrap(),
                to: Target::Agent(registration.name.clone()),
                text: "private original body".into(),
                sent_at_ms: now_ms(),
                forwarded: false,
                assignment: None,
            })
            .unwrap();
        let popped = relay
            .pop_inbox_budget(
                &registration.name,
                NATIVE_BATCH,
                MAX_PROMPT_BYTES,
                Claim::new(Popper::Watcher),
            )
            .unwrap();
        let task = NativeTask {
            recipient,
            exec_env: Vec::new(),
            lead: registration.name.clone(),
            batch: popped.batch.unwrap(),
            attempt_id: 17,
            book: AddressBook::default(),
        };
        assert!(prepare_native_task(&mut relay, &task).unwrap().is_some());
        let original = relay.native_operations().unwrap().remove(0);
        let error = herdr_cli::ProcessError::Timeout {
            program: "openshell".into(),
            secs: 30,
        };
        let diagnostic = herdr::native_process_diagnostic(&error, "private original body", &[]);
        let line = native_diagnostic_line(&task, &diagnostic);
        let observed: serde_json::Value =
            serde_json::from_str(line.strip_prefix("native delivery diagnostic ").unwrap())
                .unwrap();
        assert_eq!(observed["operation"], original.key());
        assert_eq!(observed["attempt_id"], 17);
        assert_eq!(observed["diagnostic"]["category"], "timeout");
        assert!(!line.contains("private original body"));
        persist_native_result(
            &mut relay,
            &task,
            &Err(DeliverError::Ambiguous(error.to_string())),
        )
        .unwrap();
        let retained = relay.native_operations().unwrap().remove(0);
        assert_eq!(retained.key(), original.key());
        assert_eq!(retained.originals, original.originals);
        assert_eq!(
            retained.outcome,
            relay_core::native_operation::NativeOutcome::Ambiguous
        );
        assert!(!retained.settled && !retained.receipts_committed);
        assert_eq!(relay.inbox_len(&registration.name).unwrap(), 0);
        let now = now_ms();
        let events = relay
            .receipt_export(&relay_core::receipts::ReceiptRequest {
                since_ms: now.saturating_sub(60_000),
                until_ms: now,
                now_ms: now,
                page_size: 100,
                after: None,
            })
            .unwrap();
        assert!(!events.events.iter().any(|receipt| matches!(
            receipt.event.outcome,
            relay_core::receipts::ReceiptOutcome::Delivered
                | relay_core::receipts::ReceiptOutcome::Acknowledged
        )));
    }

    #[test]
    #[trace("FR-19430-AC-4")]
    fn native_pop_keeps_mixed_senders_in_separate_turns() {
        let Some(mut relay) = test_relay("native-one-message-per-turn") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let (registration, recipient) = native_registration(
            "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
            "one-per-turn",
            "sandbox-one-per-turn",
        );
        relay
            .register_openshell(&registration, &recipient, &[])
            .unwrap();
        for (sender, text) in [("sender-a", "first"), ("sender-b", "second")] {
            relay
                .send(&Message {
                    from: sender.parse().unwrap(),
                    to: Target::Agent(registration.name.clone()),
                    text: text.into(),
                    sent_at_ms: 7,
                    forwarded: false,
                    assignment: None,
                })
                .unwrap();
        }
        let first = relay
            .pop_inbox_budget(
                &registration.name,
                NATIVE_BATCH,
                MAX_PROMPT_BYTES,
                Claim::new(Popper::Watcher),
            )
            .unwrap();
        assert_eq!(first.messages.len(), 1);
        assert_eq!(first.messages[0].from.as_str(), "sender-a");
        assert_eq!(first.pending, 1);
        let second = relay
            .pop_inbox_budget(
                &registration.name,
                NATIVE_BATCH,
                MAX_PROMPT_BYTES,
                Claim::new(Popper::Watcher),
            )
            .unwrap();
        assert_eq!(second.messages.len(), 1);
        assert_eq!(second.messages[0].from.as_str(), "sender-b");
    }

    #[test]
    #[trace("FR-19430-AC-4")]
    fn native_reply_identity_and_dedupe_survive_source_lease_reap() {
        let Some(mut relay) = test_relay("native-reply-stable-original") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        register(&mut relay, "sender", "here", None, None);
        let (registration, recipient) = native_registration(
            "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
            "stable-original",
            "sandbox-stable-original",
        );
        relay
            .register_openshell(&registration, &recipient, &[])
            .unwrap();
        relay
            .send(&Message {
                from: "sender".parse().unwrap(),
                to: Target::Agent(registration.name.clone()),
                text: "same millisecond source".into(),
                sent_at_ms: 44,
                forwarded: false,
                assignment: None,
            })
            .unwrap();
        let first = relay
            .pop_inbox_budget(
                &registration.name,
                NATIVE_BATCH,
                MAX_PROMPT_BYTES,
                Claim::new(Popper::Watcher)
                    .with_lease(Duration::from_millis(1))
                    .at(relay_core::Now::AtMs(1_000)),
            )
            .unwrap();
        let first_batch = first.batch.unwrap();
        let original_id = first.original_ids[0].clone().unwrap();
        let key = native_reply_idempotency_key(&recipient.thread_id, &original_id);
        let reply = Message {
            from: registration.name.clone(),
            to: Target::Agent("sender".parse().unwrap()),
            text: "same reply".into(),
            sent_at_ms: 44,
            forwarded: false,
            assignment: None,
        };
        assert!(relay.send_once(&reply, &key).unwrap());

        let redelivery = relay
            .pop_inbox_budget(
                &registration.name,
                NATIVE_BATCH,
                MAX_PROMPT_BYTES,
                Claim::new(Popper::Watcher).at(relay_core::Now::AtMs(1_002)),
            )
            .unwrap();
        assert!(redelivery.batch.is_some());
        assert_ne!(redelivery.batch, Some(first_batch));
        assert_eq!(redelivery.redelivered, [true]);
        assert_eq!(redelivery.original_ids, [Some(original_id.clone())]);
        let replay_key = native_reply_idempotency_key(&recipient.thread_id, &original_id);
        assert!(!relay.send_once(&reply, &replay_key).unwrap());
        assert_eq!(relay.inbox_len(&"sender".parse().unwrap()).unwrap(), 1);
    }

    #[test]
    #[trace("FR-19430-AC-5")]
    fn missing_native_reply_sender_is_dead_lettered_without_aborting_settlement() {
        let Some(mut relay) = test_relay("native-missing-reply-sender") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let (registration, recipient) = native_registration(
            "cccccccc-cccc-4ccc-8ccc-cccccccccccc",
            "missing-sender",
            "sandbox-missing-sender",
        );
        relay
            .register_openshell(&registration, &recipient, &[])
            .unwrap();
        relay
            .send(&Message {
                from: "vanished-sender".parse().unwrap(),
                to: Target::Agent(registration.name.clone()),
                text: "reply to missing sender".into(),
                sent_at_ms: 55,
                forwarded: false,
                assignment: None,
            })
            .unwrap();
        let popped = relay
            .pop_inbox_budget(
                &registration.name,
                NATIVE_BATCH,
                MAX_PROMPT_BYTES,
                Claim::new(Popper::Watcher),
            )
            .unwrap();
        let pending = NativePending {
            lead: registration.name.clone(),
            batch: PoppedBatch {
                batch: popped.batch.unwrap(),
                messages: popped.messages,
                rendered: "reply to missing sender".into(),
                senders: String::new(),
            },
            thread_id: recipient.thread_id,
            original_ids: popped.original_ids,
            completion: Some(Ok(deliver::OpenShellDelivery {
                evidence: relay_core::receipts::DeliveryEvidence::CodexQueued,
                reply: "reply".into(),
                output: Vec::new(),
                recipient_unavailable: None,
            })),
            timed_out: false,
            worker_finished: true,
            attempt_id: 1,
            started_at: Instant::now(),
            reply_sent: HashSet::new(),
        };
        let mut state = WatcherState::new(Duration::from_secs(1), Duration::from_secs(10));
        state.native_pending = Some(pending);
        settle_native_pending(&mut relay, &mut state, &mut |_| {});
        assert!(state.native_pending.is_none());
        assert_eq!(
            relay
                .dead_letters(&registration.name, NonZeroUsize::new(10).unwrap())
                .unwrap()
                .messages
                .len(),
            1
        );
        let now = now_ms();
        let receipts = relay
            .receipt_export(&relay_core::receipts::ReceiptRequest {
                since_ms: now.saturating_sub(60_000),
                until_ms: now,
                now_ms: now,
                page_size: 100,
                after: None,
            })
            .unwrap();
        assert!(receipts.events.iter().any(|receipt| {
            receipt.event.outcome == relay_core::receipts::ReceiptOutcome::DeadLettered
                && receipt.event.target == registration.name.as_str()
                && receipt.event.reason.as_deref() == Some("undeliverable")
        }));
    }

    #[test]
    #[trace("FR-19430-AC-6")]
    fn transient_native_reply_enqueue_failure_retains_pending_for_next_tick() {
        let test = "native-reply-settlement-retry";
        let Some(mut relay) = test_relay(test) else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        register(&mut relay, "sender", "here", None, None);
        let (registration, recipient) = native_registration(
            "dddddddd-dddd-4ddd-8ddd-dddddddddddd",
            "settlement-retry",
            "sandbox-settlement-retry",
        );
        relay
            .register_openshell(&registration, &recipient, &[])
            .unwrap();
        relay
            .send(&Message {
                from: "sender".parse().unwrap(),
                to: Target::Agent(registration.name.clone()),
                text: "retry reply".into(),
                sent_at_ms: 66,
                forwarded: false,
                assignment: None,
            })
            .unwrap();
        let popped = relay
            .pop_inbox_budget(
                &registration.name,
                NATIVE_BATCH,
                MAX_PROMPT_BYTES,
                Claim::new(Popper::Watcher),
            )
            .unwrap();
        let pending = NativePending {
            lead: registration.name.clone(),
            batch: PoppedBatch {
                batch: popped.batch.unwrap(),
                messages: popped.messages,
                rendered: "retry reply".into(),
                senders: String::new(),
            },
            thread_id: recipient.thread_id,
            original_ids: popped.original_ids,
            completion: Some(Ok(deliver::OpenShellDelivery {
                evidence: relay_core::receipts::DeliveryEvidence::CodexQueued,
                reply: "reply".into(),
                output: Vec::new(),
                recipient_unavailable: None,
            })),
            timed_out: false,
            worker_finished: true,
            attempt_id: 1,
            started_at: Instant::now(),
            reply_sent: HashSet::new(),
        };
        let mut state = WatcherState::new(Duration::from_secs(1), Duration::from_secs(10));
        state.native_pending = Some(pending);

        let prefix = test_prefix(test);
        let url = std::env::var("IX_RELAY_TEST_URL").unwrap();
        let mut raw = redis::Client::open(url).unwrap().get_connection().unwrap();
        let inbox = format!("{prefix}inbox:sender");
        redis::cmd("SET")
            .arg(&inbox)
            .arg("wrong-type")
            .query::<()>(&mut raw)
            .unwrap();
        settle_native_pending(&mut relay, &mut state, &mut |_| {});
        assert!(state.native_pending.is_some());

        redis::cmd("DEL").arg(&inbox).query::<()>(&mut raw).unwrap();
        settle_native_pending(&mut relay, &mut state, &mut |_| {});
        assert!(state.native_pending.is_none());
        assert_eq!(relay.inbox_len(&"sender".parse().unwrap()).unwrap(), 1);
    }

    fn idle_herdr(session: &'static str) -> StubHerdr {
        StubHerdr {
            session_id: Some(session),
            prompts: std::cell::RefCell::default(),
        }
    }

    fn register(
        relay: &mut Relay,
        name: &str,
        machine: &str,
        pane: Option<&str>,
        session_id: Option<&str>,
    ) {
        register_at(relay, name, machine, pane, session_id, 1);
    }

    /// Like [`register`], but with a caller-controlled `last_seen_ms` — the
    /// pruning tests need registrations that read as either fresh or a full
    /// day-plus stale.
    fn register_at(
        relay: &mut Relay,
        name: &str,
        machine: &str,
        pane: Option<&str>,
        session_id: Option<&str>,
        last_seen_ms: i64,
    ) {
        relay
            .register(&relay_core::Registration {
                name: name.parse().unwrap(),
                machine: machine.parse().unwrap(),
                kind: "claude".into(),
                session_id: session_id.map(|s| s.parse().unwrap()),
                cwd: None,
                codex_home: None,
                herdr_pane: pane.map(|s| s.parse().unwrap()),
                place: None,
                last_seen_ms,
            })
            .unwrap();
    }

    #[test]
    fn tick_only_touches_leads_on_this_machine() {
        let Some(mut relay) = test_relay("machine-filter") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        register(&mut relay, "here-lead", "node-a", Some("w1:p1"), Some("s1"));
        register(&mut relay, "there-lead", "hub", Some("w1:p1"), Some("s1"));
        relay
            .send(&Message {
                from: "sender".parse().unwrap(),
                to: Target::Agent("here-lead".parse().unwrap()),
                text: "for here".into(),
                sent_at_ms: 0,
                forwarded: false,
                assignment: None,
            })
            .unwrap();
        relay
            .send(&Message {
                from: "sender".parse().unwrap(),
                to: Target::Agent("there-lead".parse().unwrap()),
                text: "for there".into(),
                sent_at_ms: 0,
                forwarded: false,
                assignment: None,
            })
            .unwrap();

        let herdr = StubHerdr {
            session_id: Some("s1"),
            prompts: std::cell::RefCell::default(),
        };
        let mut state = WatcherState::default();
        tick(
            &mut relay,
            &herdr,
            &"node-a".parse().unwrap(),
            &mut state,
            &mut |_| {},
        )
        .unwrap();

        assert_eq!(
            herdr.prompts.borrow().len(),
            1,
            "only the node-a lead is prompted"
        );
        assert_eq!(relay.inbox_len(&"here-lead".parse().unwrap()).unwrap(), 0);
        assert_eq!(
            relay.inbox_len(&"there-lead".parse().unwrap()).unwrap(),
            1,
            "the hub lead's message is untouched"
        );
    }

    #[test]
    fn tick_matches_a_registration_stored_with_uppercase_or_domain_suffixed_machine() {
        let Some(mut relay) = test_relay("machine-case-normalized") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        // Stored exactly as a raw, un-normalized hostname would read — e.g.
        // `gethostname` on node-b reporting "Node-B.local" — planted as JSON, since
        // the typed `MachineName` would normalise it on the way in. Decoding
        // normalises it (`MachineName`, the one place), so it must still match
        // the already-normalized machine `relay_core::config` resolves.
        let url = std::env::var("IX_RELAY_TEST_URL").expect("set: test_relay returned Some");
        let mut raw = redis::Client::open(url)
            .and_then(|c| c.get_connection())
            .expect("raw connection to test redis");
        redis::cmd("HSET")
            .arg(format!("{}agents", test_prefix("machine-case-normalized")))
            .arg("node-b-lead")
            .arg(r#"{"name":"node-b-lead","machine":"Node-B.local","kind":"claude","session_id":"s1","cwd":null,"herdr_pane":"w1:p1","place":null,"last_seen_ms":1}"#)
            .exec(&mut raw)
            .expect("plant the raw registration");
        relay
            .send(&Message {
                from: "sender".parse().unwrap(),
                to: Target::Agent("node-b-lead".parse().unwrap()),
                text: "for node-b".into(),
                sent_at_ms: 0,
                forwarded: false,
                assignment: None,
            })
            .unwrap();

        let herdr = StubHerdr {
            session_id: Some("s1"),
            prompts: std::cell::RefCell::default(),
        };
        let mut state = WatcherState::default();
        // "node-b": what `main` would pass, already normalized by
        // `relay_core::config`'s `CoreSettings::machine`.
        tick(
            &mut relay,
            &herdr,
            &"node-b".parse().unwrap(),
            &mut state,
            &mut |_| {},
        )
        .unwrap();

        assert_eq!(
            herdr.prompts.borrow().len(),
            1,
            "the differently-cased registration is still matched"
        );
        assert_eq!(relay.inbox_len(&"node-b-lead".parse().unwrap()).unwrap(), 0);
    }

    #[test]
    fn tick_skips_leads_with_no_herdr_pane() {
        let Some(mut relay) = test_relay("no-pane") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        register(&mut relay, "no-pane-lead", "node-a", None, Some("s1"));
        relay
            .send(&Message {
                from: "sender".parse().unwrap(),
                to: Target::Agent("no-pane-lead".parse().unwrap()),
                text: "hi".into(),
                sent_at_ms: 0,
                forwarded: false,
                assignment: None,
            })
            .unwrap();

        let herdr = StubHerdr {
            session_id: Some("s1"),
            prompts: std::cell::RefCell::default(),
        };
        let mut state = WatcherState::default();
        tick(
            &mut relay,
            &herdr,
            &"node-a".parse().unwrap(),
            &mut state,
            &mut |_| {},
        )
        .unwrap();

        assert!(herdr.prompts.borrow().is_empty());
        assert_eq!(
            relay.inbox_len(&"no-pane-lead".parse().unwrap()).unwrap(),
            1,
            "left queued: there's no pane to type into"
        );
    }

    #[test]
    fn tick_tracks_the_blocked_set_across_calls() {
        let Some(mut relay) = test_relay("blocked-lifecycle") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        register(&mut relay, "tl-lead", "node-a", Some("w1:p1"), Some("s1"));
        relay
            .send(&Message {
                from: "sender".parse().unwrap(),
                to: Target::Agent("tl-lead".parse().unwrap()),
                text: "hi".into(),
                sent_at_ms: 0,
                forwarded: false,
                assignment: None,
            })
            .unwrap();

        struct BlockedHerdr;
        impl Herdr for BlockedHerdr {
            fn get(&self, _pane: &PaneId) -> Result<Option<AgentGet>, ProcessError> {
                Ok(Some(AgentGet {
                    status: AgentStatus::Blocked,
                    state_change_seq: 1,
                    session_id: Some("s1".parse().unwrap()),
                }))
            }
            fn notify(&self, _title: &str, _body: &str) -> Result<(), ProcessError> {
                Ok(())
            }
        }

        impl Deliverer for BlockedHerdr {
            fn deliver(&self, _pane: &PaneId, _text: &str) -> Result<(), DeliverError> {
                panic!("must not prompt a blocked lead")
            }
        }

        let mut state = WatcherState::default();
        tick(
            &mut relay,
            &BlockedHerdr,
            &"node-a".parse().unwrap(),
            &mut state,
            &mut |_| {},
        )
        .unwrap();
        assert!(state.episodes.kind(&"tl-lead".parse().unwrap()) == Some(EpisodeKind::Blocked));

        // Draining the inbox (a human answers the dialog and the hook
        // delivers) must clear the tracked episode on the next tick.
        relay
            .pop_inbox(&"tl-lead".parse().unwrap(), NonZeroUsize::new(50).unwrap())
            .unwrap();
        tick(
            &mut relay,
            &BlockedHerdr,
            &"node-a".parse().unwrap(),
            &mut state,
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(
            state.episodes.kind(&"tl-lead".parse().unwrap()),
            None,
            "an empty inbox ends the tracked episode"
        );
    }

    #[test]
    fn tick_skips_a_stale_registration_and_leaves_the_message_queued() {
        let Some(mut relay) = test_relay("stale-session") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        // Registered under one session id; herdr now reports a different one
        // (the pane's agent was restarted).
        register(
            &mut relay,
            "tl-lead",
            "node-a",
            Some("w1:p1"),
            Some("old-session"),
        );
        relay
            .send(&Message {
                from: "sender".parse().unwrap(),
                to: Target::Agent("tl-lead".parse().unwrap()),
                text: "hi".into(),
                sent_at_ms: 0,
                forwarded: false,
                assignment: None,
            })
            .unwrap();

        let herdr = StubHerdr {
            session_id: Some("new-session"),
            prompts: std::cell::RefCell::default(),
        };
        let mut state = WatcherState::default();
        tick(
            &mut relay,
            &herdr,
            &"node-a".parse().unwrap(),
            &mut state,
            &mut |_| {},
        )
        .unwrap();

        assert!(
            herdr.prompts.borrow().is_empty(),
            "never types into a stale registration"
        );
        assert_eq!(relay.inbox_len(&"tl-lead".parse().unwrap()).unwrap(), 1);
        assert!(state.episodes.kind(&"tl-lead".parse().unwrap()) == Some(EpisodeKind::Stale));
    }

    /// AGE-2026: a batch over the prompt budget is never popped in the first
    /// place, so nothing needs putting back and a crash cannot lose the tail.
    #[test]
    fn pop_leaves_messages_over_the_prompt_budget_queued() {
        let Some(mut relay) = test_relay("pop-budget") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let lead: AgentName = "tl-lead".parse().unwrap();
        register(&mut relay, "tl-lead", "node-a", Some("w1:p1"), Some("s1"));
        for i in 0..8 {
            relay
                .send(&Message {
                    from: "sender".parse().unwrap(),
                    to: Target::Agent(lead.clone()),
                    text: format!("{i}{}", "x".repeat(3000)),
                    sent_at_ms: i,
                    forwarded: false,
                    assignment: None,
                })
                .unwrap();
        }

        let book = OnceCell::new();
        let mut inbox = RelayInbox {
            relay: &mut relay,
            lead: &lead,
            registry: &[],
            book: &book,
            lost: None,
        };
        let PopOutcome::Popped(batch) = inbox.pop() else {
            panic!("expected a batch");
        };
        assert_eq!(
            batch.messages.len(),
            4,
            "the byte reservation includes the longest age/authority notice"
        );
        assert!(batch.messages[0].text.starts_with('0'));
        assert_eq!(
            relay.inbox_len(&lead).unwrap(),
            4,
            "the tail was never popped"
        );
    }

    // ---- the in-flight list (AGE-2032) --------------------------------------

    /// A `Herdr` that reports one idle agent in session `s1` and answers every
    /// prompt with `result`.
    struct ResultHerdr {
        result: Result<(), DeliverError>,
        prompts: std::cell::RefCell<Vec<String>>,
    }

    impl ResultHerdr {
        fn answering(result: Result<(), DeliverError>) -> Self {
            Self {
                result,
                prompts: std::cell::RefCell::default(),
            }
        }
    }

    impl Herdr for ResultHerdr {
        fn get(&self, _pane: &PaneId) -> Result<Option<AgentGet>, ProcessError> {
            Ok(Some(AgentGet {
                status: AgentStatus::Idle,
                state_change_seq: 1,
                session_id: Some("s1".parse().unwrap()),
            }))
        }
        fn notify(&self, _title: &str, _body: &str) -> Result<(), ProcessError> {
            Ok(())
        }
    }

    impl Deliverer for ResultHerdr {
        fn deliver(&self, _pane: &PaneId, text: &str) -> Result<(), DeliverError> {
            self.prompts.borrow_mut().push(text.to_owned());
            self.result.clone()
        }
    }

    /// A relay with `tl-lead` registered on `node-a` and one message queued.
    fn one_lead_with_mail(test: &str) -> Option<Relay> {
        let mut relay = test_relay(test)?;
        register(&mut relay, "tl-lead", "node-a", Some("w1:p1"), Some("s1"));
        queue(&mut relay, "tl-lead");
        Some(relay)
    }

    #[test]
    #[trace("FR-068-AC-17")]
    fn activity_spool_verifies_session_and_expires_old_records_without_publishing() {
        let Some(mut relay) = test_relay("watcher-activity-spool") else {
            return;
        };
        let machine: MachineName = "host-a".parse().unwrap();
        let reg = spool_lane(&machine);
        let dir = tempfile::tempdir().unwrap();
        let spool = relay_core::activity_spool::ActivitySpool::at(dir.path().join("events"));
        let event = relay_core::ActivityEvent::new(
            relay_core::ActivityKind::PostTool,
            relay_core::Harness::Codex,
            "session-a",
            100_000,
        );
        spool.push(&machine, &event).unwrap();
        flush_activity_spool(&mut relay, &spool, &machine, &[], 100_010, &mut |_| {}).unwrap();
        assert_eq!(relay.activity_len().unwrap(), 0);
        assert_eq!(spool.pending().unwrap().len(), 1);
        flush_activity_spool(&mut relay, &spool, &machine, &[reg], 100_020, &mut |_| {}).unwrap();
        assert_eq!(relay.activity_len().unwrap(), 1);
        assert!(spool.pending().unwrap().is_empty());
        spool.push(&machine, &event).unwrap();
        flush_activity_spool(&mut relay, &spool, &machine, &[], 160_001, &mut |_| {}).unwrap();
        assert!(spool.pending().unwrap().is_empty());
        assert_eq!(relay.activity_len().unwrap(), 1);
    }

    /// A lane registration on `machine` for session `session-a`.
    fn spool_lane(machine: &MachineName) -> relay_core::Registration {
        let session: SessionId = "session-a".parse().unwrap();
        relay_core::Registration {
            name: AgentName::for_session(machine, &session),
            machine: machine.clone(),
            kind: "codex".into(),
            session_id: Some(session.clone()),
            cwd: None,
            codex_home: None,
            herdr_pane: Some("pane-a".parse().unwrap()),
            place: Some(relay_core::Place {
                workspace: "workspace-a".into(),
                tab: "code".into(),
                herdr_ids: Some(relay_core::HerdrPlaceIds {
                    workspace: "workspace-a".parse().unwrap(),
                    tab: "tab-a".parse().unwrap(),
                    pane: "pane-a".parse().unwrap(),
                    session_id: session,
                    verified_at_ms: 1,
                }),
            }),
            last_seen_ms: 1,
        }
    }

    /// A record the watcher could not publish for hours (a stopped watcher, an outage) is
    /// still published with its capture time, so the lane's last activity is not lost and
    /// does not look new; one past the stream's age bound is dropped.
    #[test]
    #[trace("FR-068-AC-17")]
    fn a_late_spooled_event_is_published_with_its_capture_time_within_the_age_bound() {
        let Some(mut relay) = test_relay("watcher-activity-spool-late") else {
            return;
        };
        let machine: MachineName = "host-a".parse().unwrap();
        let reg = spool_lane(&machine);
        let lane = reg.full_address().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let spool = relay_core::activity_spool::ActivitySpool::at(dir.path().join("events"));
        let wall = i64::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis(),
        )
        .unwrap();
        let two_hours = 2 * 60 * 60 * 1_000;
        let stop = relay_core::ActivityEvent::new(
            relay_core::ActivityKind::Stop,
            relay_core::Harness::Codex,
            "session-a",
            wall - two_hours,
        );
        let too_old = relay_core::ActivityEvent::new(
            relay_core::ActivityKind::Prompt,
            relay_core::Harness::Codex,
            "session-a",
            wall - relay_core::activity_spool::MAX_REPLAY_AGE_MS - 60_000,
        );
        spool.push(&machine, &stop).unwrap();
        spool.push(&machine, &too_old).unwrap();
        let mut lines = Vec::new();
        flush_activity_spool(&mut relay, &spool, &machine, &[reg], wall, &mut |l| {
            lines.push(l);
        })
        .unwrap();
        assert!(spool.pending().unwrap().is_empty());
        assert_eq!(
            relay.activity_len().unwrap(),
            1,
            "only the event within the bound"
        );
        let last = relay.activity_last(&lane).unwrap();
        let stored: serde_json::Value = serde_json::from_str(&last["kind:stop"]).unwrap();
        let server_ms = stored["server_ms"].as_i64().unwrap();
        assert!(
            (server_ms - (wall - two_hours)).abs() < 5_000,
            "the capture time, not the publication time: {server_ms} vs {wall}"
        );
        assert!(!last.contains_key("kind:prompt"));
        assert_eq!(
            lines,
            ["activity_spool: dropped 1 event(s) with no publishable lane"]
        );
    }

    fn tick_once(relay: &mut Relay, herdr: &ResultHerdr) {
        tick(
            relay,
            herdr,
            &"node-a".parse().unwrap(),
            &mut WatcherState::default(),
            &mut |_| {},
        )
        .unwrap();
    }

    /// Tracing: TC-020-03
    /// ACs: FR-020-AC-3
    ///
    /// A prompt herdr reports as delivered is acknowledged: the batch is not left
    /// in flight, so nothing is delivered twice.
    #[test]
    fn a_delivered_prompt_is_acknowledged() {
        let Some(mut relay) = one_lead_with_mail("inflight-delivered") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let herdr = ResultHerdr::answering(Ok(()));
        tick_once(&mut relay, &herdr);
        assert_eq!(herdr.prompts.borrow().len(), 1);
        assert_eq!(relay.inflight_len(&lead("tl-lead")).unwrap(), 0);
        assert_eq!(relay.inbox_len(&lead("tl-lead")).unwrap(), 0);
    }

    /// Tracing: TC-020-06
    /// ACs: FR-020-AC-6
    ///
    /// A prompt whose outcome is unknown is neither acknowledged nor requeued:
    /// the batch stays in flight, and once its lease is out the reap returns it,
    /// and the next tick types it again, marked as a redelivery.
    #[test]
    fn an_ambiguous_prompt_is_redelivered_marked_after_its_lease() {
        let Some(mut relay) = one_lead_with_mail("inflight-ambiguous") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let stalled = ResultHerdr::answering(Err(DeliverError::Ambiguous("timed out".into())));
        tick_once(&mut relay, &stalled);
        let tl = lead("tl-lead");
        assert_eq!(stalled.prompts.borrow().len(), 1);
        assert_eq!(relay.inbox_len(&tl).unwrap(), 0);
        assert_eq!(relay.inflight_len(&tl).unwrap(), 1, "not acknowledged");
        assert!(!stalled.prompts.borrow()[0].contains("(redelivered)"));

        // Inside the lease nothing returns; past it the reap does.
        let inside = relay.reap_expired(&tl, Now::AtMs(now_ms())).unwrap();
        assert_eq!(inside.requeued, 0);
        let later =
            Now::AtMs(now_ms() + 2 * i64::try_from(relay_core::WATCHER_LEASE.as_millis()).unwrap());
        assert_eq!(relay.reap_expired(&tl, later).unwrap().requeued, 1);

        let fine = ResultHerdr::answering(Ok(()));
        tick_once(&mut relay, &fine);
        assert_eq!(fine.prompts.borrow().len(), 1);
        assert!(
            fine.prompts.borrow()[0].contains("from unverified (redelivered): hi"),
            "{:?}",
            fine.prompts
        );
        assert_eq!(relay.inflight_len(&tl).unwrap(), 0);
    }

    /// Tracing: TC-020-03
    /// ACs: FR-020-AC-3
    ///
    /// A watcher that crashed between its pop and its prompt: the batch is in
    /// flight and never typed. A new watcher's first sweep (its start-up) returns
    /// the batch once the lease is out and delivers it, marked.
    #[test]
    fn a_batch_popped_by_a_crashed_watcher_is_delivered_by_the_next_sweep() {
        let Some(mut relay) = one_lead_with_mail("inflight-crashed") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let tl = lead("tl-lead");
        let crashed = relay
            .pop_inbox_budget(
                &tl,
                BATCH,
                MAX_PROMPT_BYTES,
                Claim::new(Popper::Watcher).with_lease(Duration::ZERO),
            )
            .unwrap();
        assert_eq!(crashed.messages.len(), 1);
        assert_eq!(relay.inbox_len(&tl).unwrap(), 0);

        let herdr = ResultHerdr::answering(Ok(()));
        tick_once(&mut relay, &herdr);
        assert_eq!(herdr.prompts.borrow().len(), 1);
        assert!(herdr.prompts.borrow()[0].contains("(redelivered)"));
        assert_eq!(relay.inflight_len(&tl).unwrap(), 0);
    }

    /// Tracing: TC-013-02
    /// ACs: FR-013-AC-2, FR-020-AC-3
    ///
    /// A prompt herdr documents as not sent goes back to the front of the inbox
    /// through the in-flight record: nothing is left in flight, and the messages
    /// are not marked, because nobody saw them.
    #[test]
    fn a_prompt_that_was_not_sent_returns_the_batch_unmarked() {
        let Some(mut relay) = one_lead_with_mail("inflight-not-sent") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let refused = ResultHerdr::answering(Err(DeliverError::NotSent("agent_blocked".into())));
        tick_once(&mut relay, &refused);
        let tl = lead("tl-lead");
        assert_eq!(relay.inbox_len(&tl).unwrap(), 1);
        assert_eq!(relay.inflight_len(&tl).unwrap(), 0);
        let fine = ResultHerdr::answering(Ok(()));
        tick_once(&mut relay, &fine);
        assert!(!fine.prompts.borrow()[0].contains("(redelivered)"));
    }

    /// Tracing: TC-020-14
    /// ACs: FR-020-AC-14
    ///
    /// A lead already at the in-flight cap is not "emptied by its hook": the tick
    /// says the cap is reached, once when the episode starts, and not again while it
    /// lasts; when a lease frees room the mail is delivered and the episode ends.
    #[test]
    fn a_lead_at_the_in_flight_cap_is_logged_once_per_episode() {
        let Some(mut relay) = one_lead_with_mail("inflight-capped") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let tl = lead("tl-lead");
        // The lead's own hook has sixteen batches out. (One message each.)
        for _ in 1..relay_core::MAX_INFLIGHT_BATCHES {
            queue(&mut relay, "tl-lead");
        }
        for _ in 0..relay_core::MAX_INFLIGHT_BATCHES {
            let popped = relay
                .pop_inbox_budget(
                    &tl,
                    NonZeroUsize::MIN,
                    MAX_PROMPT_BYTES,
                    Claim::new(Popper::Hook),
                )
                .unwrap();
            assert_eq!(popped.messages.len(), 1);
        }
        queue(&mut relay, "tl-lead");
        let herdr = ResultHerdr::answering(Ok(()));
        let mut state = WatcherState::default();
        let mut logs = Vec::new();
        for _ in 0..3 {
            tick(
                &mut relay,
                &herdr,
                &"node-a".parse().unwrap(),
                &mut state,
                &mut |l| logs.push(l),
            )
            .unwrap();
        }
        let capped = logs
            .iter()
            .filter(|l| l.contains("in-flight cap reached"))
            .count();
        assert_eq!(capped, 1, "once per episode: {logs:?}");
        assert!(
            !logs.iter().any(|l| l.contains("emptied by its hook")),
            "not misreported: {logs:?}"
        );
        assert!(herdr.prompts.borrow().is_empty());
        assert_eq!(relay.inbox_len(&tl).unwrap(), 1, "the mail waits");
    }

    /// Tracing: TC-020-14
    /// ACs: FR-020-AC-14
    ///
    /// A lead whose in-flight keys cannot be used fails its reap on every sweep; that
    /// is one line when it starts and one when it ends, not one per sweep.
    #[test]
    fn a_reap_that_keeps_failing_is_logged_once_per_episode() {
        let Some(mut relay) = one_lead_with_mail("inflight-reap-failing") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let tl = lead("tl-lead");
        let key = format!("{}inflight:tl-lead", test_prefix("inflight-reap-failing"));
        let url = std::env::var("IX_RELAY_TEST_URL").unwrap();
        raw_command(&url, &["SET", &key, "x"]);
        let herdr = ResultHerdr::answering(Err(DeliverError::NotSent("agent_blocked".into())));
        let mut state = WatcherState::default();
        let mut logs = Vec::new();
        for _ in 0..3 {
            tick(
                &mut relay,
                &herdr,
                &"node-a".parse().unwrap(),
                &mut state,
                &mut |l| logs.push(l),
            )
            .unwrap();
        }
        let failing = logs
            .iter()
            .filter(|l| l.contains("reaping in-flight failed"))
            .count();
        assert_eq!(failing, 1, "{logs:?}");
        // Repaired: the next sweep says so, once.
        raw_command(&url, &["DEL", &key]);
        for _ in 0..2 {
            tick(
                &mut relay,
                &herdr,
                &"node-a".parse().unwrap(),
                &mut state,
                &mut |l| logs.push(l),
            )
            .unwrap();
        }
        assert_eq!(
            logs.iter()
                .filter(|l| l.contains("in-flight reap is healthy again"))
                .count(),
            1,
            "{logs:?}"
        );
        drop(tl);
    }

    // ---- maybe_prune (AGE-2018 PR review, finding 7) ----------------------

    /// A `Herdr` whose `get` answer is fixed for the whole test, so the
    /// pruning tests can say exactly what herdr reports for the one pane in
    /// play (no agent there at all, or a specific session id).
    struct PruneStubHerdr {
        answer: Option<&'static str>,
    }

    #[test]
    #[trace("FR-008-AC-6")]
    fn stale_unbound_registrations_follow_ttl_but_young_remote_and_queued_survive() {
        let Some(mut relay) = test_relay("prune-unbound") else {
            return;
        };
        let old = now_ms() - i64::try_from(PRUNE_AGE.as_millis()).unwrap() - 1;
        for (name, machine, at) in [
            ("old", "node-a", old),
            ("young", "node-a", now_ms()),
            ("remote", "node-b", old),
            ("queued", "node-a", old),
        ] {
            register_at(&mut relay, name, machine, None, None, at);
        }
        relay
            .send(&relay_core::Message {
                from: "sender".parse().unwrap(),
                to: "queued".parse().unwrap(),
                text: "retained".into(),
                sent_at_ms: now_ms(),
                forwarded: false,
                assignment: None,
            })
            .unwrap();
        let mut regs = relay.agents().unwrap().registrations;
        prune_unbound(
            &mut relay,
            &PruneStubHerdr { answer: None },
            &"node-a".parse().unwrap(),
            &mut regs,
            &mut |_| {},
        )
        .unwrap();
        assert!(relay.agent(&"old".parse().unwrap()).unwrap().is_none());
        for name in ["young", "remote", "queued"] {
            assert!(
                relay.agent(&name.parse().unwrap()).unwrap().is_some(),
                "{name}"
            );
        }
    }

    impl Herdr for PruneStubHerdr {
        fn get(&self, _pane: &PaneId) -> Result<Option<AgentGet>, ProcessError> {
            Ok(self.answer.map(|session_id| AgentGet {
                status: AgentStatus::Idle,
                state_change_seq: 1,
                session_id: Some(session_id.parse().unwrap()),
            }))
        }
        fn notify(&self, _title: &str, _body: &str) -> Result<(), ProcessError> {
            Ok(())
        }
    }

    impl Deliverer for PruneStubHerdr {
        fn deliver(&self, _pane: &PaneId, _text: &str) -> Result<(), DeliverError> {
            panic!("pruning tests never deliver")
        }
    }

    #[test]
    fn maybe_prune_leaves_a_young_registration_alone() {
        let Some(mut relay) = test_relay("prune-young") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        // Registered "just now": well under PRUNE_AGE, even though herdr
        // reports nobody in the pane any more.
        register_at(
            &mut relay,
            "young-lead",
            "node-a",
            Some("w1:p1"),
            Some("s1"),
            now_ms(),
        );

        let herdr = PruneStubHerdr { answer: None };
        maybe_prune(
            &mut relay,
            &herdr,
            &"young-lead".parse().unwrap(),
            &"w1:p1".parse().unwrap(),
            Some(&"s1".parse().unwrap()),
            now_ms(),
        )
        .unwrap();

        assert!(
            relay
                .agent(&"young-lead".parse().unwrap())
                .unwrap()
                .is_some(),
            "too young to prune, regardless of liveness"
        );
    }

    #[test]
    fn maybe_prune_removes_an_old_abandoned_registration_and_its_aliases() {
        let Some(mut relay) = test_relay("prune-old-dead") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let stale_seen = now_ms() - i64::try_from(PRUNE_AGE.as_millis()).unwrap() - 60_000;
        register_at(
            &mut relay,
            "old-lead",
            "node-a",
            Some("w1:p1"),
            Some("s1"),
            stale_seen,
        );

        // herdr reports no agent at all in that pane any more.
        let herdr = PruneStubHerdr { answer: None };
        maybe_prune(
            &mut relay,
            &herdr,
            &"old-lead".parse().unwrap(),
            &"w1:p1".parse().unwrap(),
            Some(&"s1".parse().unwrap()),
            stale_seen,
        )
        .unwrap();

        assert!(
            relay.agent(&"old-lead".parse().unwrap()).unwrap().is_none(),
            "old + abandoned pane => pruned"
        );
    }

    /// Tracing: TC-008-06
    /// ACs: FR-008-AC-6
    ///
    /// Stale records this binary refuses to decode (an older writer's empty,
    /// 300-byte, tab or zero-width session id, a zero-width pane) are still
    /// pruned, as `main` pruned all five: the rule reads what it needs from the
    /// raw JSON. A young one and one on another machine are left alone; the cases where herdr's
    /// answer keeps a stale record are `refused_records_are_kept_unless_the_evidence_proves_them_stale`.
    #[test]
    fn stale_records_the_registry_read_refuses_are_still_pruned() {
        let Some(mut relay) = test_relay("prune-refused") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let url = std::env::var("IX_RELAY_TEST_URL").expect("set: test_relay returned Some");
        let mut raw = redis::Client::open(url)
            .and_then(|c| c.get_connection())
            .expect("raw connection to test redis");
        let stale = now_ms() - i64::try_from(PRUNE_AGE.as_millis()).unwrap() - 60_000;
        let week_old =
            now_ms() - i64::try_from(REFUSED_PANE_PRUNE_AGE.as_millis()).unwrap() - 60_000;
        let long = format!("\"{}\"", "x".repeat(300));
        let plant = |raw: &mut redis::Connection,
                     name: &str,
                     machine: &str,
                     session: &str,
                     pane: &str,
                     seen: i64| {
            let json = format!(
                r#"{{"name":"{name}","machine":"{machine}","kind":"claude","session_id":{session},"cwd":null,"herdr_pane":{pane},"place":null,"last_seen_ms":{seen}}}"#
            );
            redis::cmd("HSET")
                .arg(format!("{}agents", test_prefix("prune-refused")))
                .arg(name)
                .arg(json)
                .exec(raw)
                .expect("plant");
        };
        for (name, session, pane) in [
            ("empty-sid", "\"\"", "\"w1:p1\""),
            ("long-sid", long.as_str(), "\"w1:p2\""),
            ("tab-sid", "\"a\\tb\"", "\"w1:p3\""),
            ("zw-sid", "\"a\\u200bb\"", "\"w1:p4\""),
            ("zw-pane", "\"s-ok\"", "\"w1:p\\u200b5\""),
        ] {
            // A refused pane cannot be confirmed with herdr: it needs a week.
            let seen = if name == "zw-pane" { week_old } else { stale };
            plant(&mut raw, name, "Node-A.local", session, pane, seen);
        }
        // ...and at a day old it is kept.
        plant(
            &mut raw,
            "zw-pane-day",
            "Node-A.local",
            "\"s-ok\"",
            "\"w1:p\\u200b9\"",
            stale,
        );
        plant(&mut raw, "young", "node-a", "\"\"", "\"w1:p6\"", now_ms());
        plant(&mut raw, "elsewhere", "hub", "\"\"", "\"w1:p7\"", stale);

        let herdr = PruneStubHerdr { answer: None };
        let mut state = WatcherState::default();
        tick(
            &mut relay,
            &herdr,
            &"node-a".parse().unwrap(),
            &mut state,
            &mut |_| {},
        )
        .unwrap();

        let left: Vec<String> = relay
            .agents()
            .unwrap()
            .skipped
            .into_iter()
            .map(|s| s.field)
            .collect();
        assert_eq!(
            left,
            ["elsewhere", "young", "zw-pane-day"],
            "the five stale ones are pruned, a refused pane only after a week"
        );

        // A refused session on a pane herdr still shows with a live session is
        // replaced by it: pruned. With no session shown it proves nothing: kept.
        plant(&mut raw, "replaced", "node-a", "\"\"", "\"w1:p8\"", stale);
        let mut state = WatcherState::default();
        let shown = PruneStubHerdr {
            answer: Some("live-session"),
        };
        tick(
            &mut relay,
            &shown,
            &"node-a".parse().unwrap(),
            &mut state,
            &mut |_| {},
        )
        .unwrap();
        assert!(
            !relay
                .agents()
                .unwrap()
                .skipped
                .iter()
                .any(|s| s.field == "replaced"),
            "a live session in the pane replaces the refused one"
        );
    }

    /// What a scripted herdr shows for every pane.
    enum Shows {
        Session(&'static str),
        AgentWithoutSession,
        Failure,
    }

    struct ScriptedHerdr(Shows);

    impl Herdr for ScriptedHerdr {
        fn get(&self, _pane: &PaneId) -> Result<Option<AgentGet>, ProcessError> {
            match self.0 {
                Shows::Session(s) => Ok(Some(AgentGet {
                    status: AgentStatus::Idle,
                    state_change_seq: 1,
                    session_id: Some(s.parse().unwrap()),
                })),
                Shows::AgentWithoutSession => Ok(Some(AgentGet {
                    status: AgentStatus::Idle,
                    state_change_seq: 1,
                    session_id: None,
                })),
                Shows::Failure => Err(ProcessError::Reported {
                    code: "boom".into(),
                    message: "herdr failed".into(),
                }),
            }
        }
        fn notify(&self, _title: &str, _body: &str) -> Result<(), ProcessError> {
            Ok(())
        }
    }

    impl Deliverer for ScriptedHerdr {
        fn deliver(&self, _pane: &PaneId, _text: &str) -> Result<(), DeliverError> {
            panic!("pruning tests never deliver")
        }
    }

    /// Tracing: TC-008-06
    /// ACs: FR-008-AC-6
    ///
    /// A stale record this binary refuses is kept unless the evidence proves it
    /// stale: queued mail, a pane herdr still shows with the same session, a
    /// refused session on an agent that reports none, a herdr that fails. Each is
    /// planted, and each guard of `prune_refused` fails a case if removed.
    #[test]
    fn refused_records_are_kept_unless_the_evidence_proves_them_stale() {
        let Some(mut relay) = test_relay("prune-refused-kept") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let url = std::env::var("IX_RELAY_TEST_URL").expect("set: test_relay returned Some");
        let mut raw = redis::Client::open(url)
            .and_then(|c| c.get_connection())
            .expect("raw connection to test redis");
        let prefix = test_prefix("prune-refused-kept");
        let stale = now_ms() - i64::try_from(PRUNE_AGE.as_millis()).unwrap() - 60_000;
        let week_old =
            now_ms() - i64::try_from(REFUSED_PANE_PRUNE_AGE.as_millis()).unwrap() - 60_000;
        // `cwd` as a number: undecodable for a reason that is not an id, with a
        // valid pane and session.
        let plant = |raw: &mut redis::Connection,
                     name: &str,
                     session: &str,
                     pane: &str,
                     cwd: &str| {
            // The mail record is old enough for its refused pane to prove it stale.
            let seen = if name == "mail" { week_old } else { stale };
            let json = format!(
                r#"{{"name":"{name}","machine":"node-a","kind":"claude","session_id":{session},"cwd":{cwd},"herdr_pane":{pane},"place":null,"last_seen_ms":{seen}}}"#
            );
            redis::cmd("HSET")
                .arg(format!("{prefix}agents"))
                .arg(name)
                .arg(json)
                .exec(raw)
                .expect("plant");
        };
        // Queued mail on a record whose pane is refused (which alone proves stale).
        plant(&mut raw, "mail", "\"s1\"", "\"w1:p\\u200b1\"", "null");
        redis::cmd("RPUSH")
            .arg(format!("{prefix}inbox:mail"))
            .arg(r#"{"from":"a","to":"mail","text":"hi","sent_at_ms":1}"#)
            .exec(&mut raw)
            .expect("queue mail");
        // Same readable session shown in the pane.
        plant(&mut raw, "same", "\"live\"", "\"w1:p2\"", "7");
        // A refused session, on an agent that reports no session.
        plant(&mut raw, "nosession", "\"\"", "\"w1:p3\"", "null");
        let prune = |relay: &mut Relay, shows: Shows| {
            let mut state = WatcherState::default();
            tick(
                relay,
                &ScriptedHerdr(shows),
                &"node-a".parse().unwrap(),
                &mut state,
                &mut |_| {},
            )
            .unwrap();
        };
        let left = |relay: &mut Relay| -> Vec<String> {
            relay
                .agents()
                .unwrap()
                .skipped
                .into_iter()
                .map(|s| s.field)
                .collect()
        };
        let all = ["mail", "nosession", "same"].map(String::from);
        prune(&mut relay, Shows::Failure);
        assert_eq!(left(&mut relay), all, "a herdr that fails proves nothing");
        prune(&mut relay, Shows::AgentWithoutSession);
        assert_eq!(left(&mut relay), all, "no session shown proves nothing");
        // A live session in the pane replaces the refused one, and only that one:
        // the same session and the queued mail still keep theirs.
        prune(&mut relay, Shows::Session("live"));
        assert_eq!(left(&mut relay), ["mail", "same"].map(String::from));
    }

    #[test]
    fn maybe_prune_never_touches_a_registration_with_a_nonempty_inbox() {
        let Some(mut relay) = test_relay("prune-nonempty-inbox") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let stale_seen = now_ms() - i64::try_from(PRUNE_AGE.as_millis()).unwrap() - 60_000;
        register_at(
            &mut relay,
            "queued-lead",
            "node-a",
            Some("w1:p1"),
            Some("s1"),
            stale_seen,
        );
        relay
            .send(&Message {
                from: "sender".parse().unwrap(),
                to: Target::Agent("queued-lead".parse().unwrap()),
                text: "still waiting".into(),
                sent_at_ms: 0,
                forwarded: false,
                assignment: None,
            })
            .unwrap();

        // herdr reports no agent in the pane, but `tick` must never reach
        // `maybe_prune` while the inbox is non-empty (see its own doc
        // comment): the message still needs somewhere to land.
        let herdr = PruneStubHerdr { answer: None };
        let mut state = WatcherState::default();
        tick(
            &mut relay,
            &herdr,
            &"node-a".parse().unwrap(),
            &mut state,
            &mut |_| {},
        )
        .unwrap();

        assert!(
            relay
                .agent(&"queued-lead".parse().unwrap())
                .unwrap()
                .is_some(),
            "never pruned while a message is still queued"
        );
        assert_eq!(
            relay.inbox_len(&"queued-lead".parse().unwrap()).unwrap(),
            1,
            "the queued message is left alone (no pane to deliver into, but not dropped)"
        );
    }

    /// AGE-2026: a live pane whose registration has no session id was pruned,
    /// because "no id" counted as "does not match".
    #[test]
    fn maybe_prune_leaves_a_live_pane_alone_when_the_registration_has_no_session_id() {
        let Some(mut relay) = test_relay("prune-no-session") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let stale_seen = now_ms() - i64::try_from(PRUNE_AGE.as_millis()).unwrap() - 60_000;
        register_at(
            &mut relay,
            "no-sid-lead",
            "node-a",
            Some("w1:p1"),
            None,
            stale_seen,
        );

        let herdr = PruneStubHerdr {
            answer: Some("s-live"),
        };
        maybe_prune(
            &mut relay,
            &herdr,
            &"no-sid-lead".parse().unwrap(),
            &"w1:p1".parse().unwrap(),
            None,
            stale_seen,
        )
        .unwrap();
        assert!(
            relay
                .agent(&"no-sid-lead".parse().unwrap())
                .unwrap()
                .is_some(),
            "an absent id is not a mismatch"
        );

        // A different, known session in the pane still proves it replaced.
        register_at(
            &mut relay,
            "replaced-lead",
            "node-a",
            Some("w1:p2"),
            Some("s-old"),
            stale_seen,
        );
        maybe_prune(
            &mut relay,
            &PruneStubHerdr {
                answer: Some("s-new"),
            },
            &"replaced-lead".parse().unwrap(),
            &"w1:p2".parse().unwrap(),
            Some(&"s-old".parse().unwrap()),
            stale_seen,
        )
        .unwrap();
        assert!(
            relay
                .agent(&"replaced-lead".parse().unwrap())
                .unwrap()
                .is_none()
        );
    }

    /// AGE-2026 review: a skipped record is logged once across every read of
    /// the registry, and again if it is fixed and then breaks again.
    #[test]
    fn decodable_reports_each_skipped_record_once_until_it_recovers() {
        let skipped = |field: &str| relay_core::SkippedRegistration {
            field: field.to_owned(),
            error: relay_core::Error::InvalidName {
                name: field.to_owned(),
            },
            raw: Vec::new(),
        };
        let list = |fields: &[&str]| relay_core::AgentList {
            registrations: Vec::new(),
            skipped: fields.iter().map(|f| skipped(f)).collect(),
        };
        let mut reported = HashSet::new();
        decodable(list(&["bad"]), &mut reported);
        assert!(reported.contains("bad"));
        // Still bad: already reported, stays recorded (and is not re-inserted).
        decodable(list(&["bad", "worse"]), &mut reported);
        assert_eq!(reported.len(), 2);
        // Recovered: forgotten, so a later break is a fresh report.
        decodable(list(&["worse"]), &mut reported);
        assert!(!reported.contains("bad") && reported.contains("worse"));
    }

    /// AGE-2026 review: the snapshot said "old and abandoned", but the lead
    /// re-registered before the prune ran; the fresh registration survives.
    #[test]
    fn maybe_prune_spares_a_registration_that_was_refreshed_after_the_snapshot() {
        let Some(mut relay) = test_relay("prune-refreshed") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let stale_seen = now_ms() - i64::try_from(PRUNE_AGE.as_millis()).unwrap() - 60_000;
        register_at(
            &mut relay,
            "back-lead",
            "node-a",
            Some("w1:p1"),
            Some("s2"),
            now_ms(),
        );
        maybe_prune(
            &mut relay,
            &PruneStubHerdr { answer: None },
            &"back-lead".parse().unwrap(),
            &"w1:p1".parse().unwrap(),
            Some(&"s1".parse().unwrap()),
            stale_seen,
        )
        .unwrap();
        assert!(
            relay
                .agent(&"back-lead".parse().unwrap())
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn maybe_prune_leaves_a_still_live_old_registration_alone() {
        let Some(mut relay) = test_relay("prune-old-live") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let stale_seen = now_ms() - i64::try_from(PRUNE_AGE.as_millis()).unwrap() - 60_000;
        register_at(
            &mut relay,
            "long-lived-lead",
            "node-a",
            Some("w1:p1"),
            Some("s1"),
            stale_seen,
        );

        // herdr confirms the same session is still occupying that pane.
        let herdr = PruneStubHerdr { answer: Some("s1") };
        maybe_prune(
            &mut relay,
            &herdr,
            &"long-lived-lead".parse().unwrap(),
            &"w1:p1".parse().unwrap(),
            Some(&"s1".parse().unwrap()),
            stale_seen,
        )
        .unwrap();

        assert!(
            relay
                .agent(&"long-lived-lead".parse().unwrap())
                .unwrap()
                .is_some(),
            "old but still genuinely live => never pruned"
        );
    }

    // ---- episodes, connection loss (AGE-2033) -------------------------------

    fn lead(name: &str) -> AgentName {
        name.parse().unwrap()
    }

    /// Feeds `outcomes` for one lead through the same observe-then-log path
    /// `tick` uses and returns every line that would be logged.
    fn logged_over(outcomes: &[Outcome]) -> Vec<String> {
        let mut episodes = Episodes::default();
        let name = lead("tl-lead");
        outcomes
            .iter()
            .flat_map(|outcome| {
                let transition = episodes.observe(&name, outcome.episode());
                episode_lines(&name, &"w1:p1".parse().unwrap(), outcome, transition)
            })
            .collect()
    }

    #[test]
    fn a_no_agent_episode_is_logged_at_its_start_and_its_end_only() {
        let lines = logged_over(&[
            Outcome::NoAgent,
            Outcome::NoAgent,
            Outcome::NoAgent,
            Outcome::Delivered { messages: 1 },
        ]);
        assert_eq!(lines.len(), 3, "start, end, then the delivery: {lines:?}");
        assert!(lines[0].contains("has no agent"));
        assert!(lines[1].contains("no agent in its pane ended"));
        assert!(lines[2].contains("delivered"));
    }

    /// Tracing: TC-N003-M-06 (NFR-003-M-6). Evidence: unit test.
    #[test]
    fn a_get_failed_episode_and_a_blocked_episode_are_each_logged_once() {
        let failure = || {
            Outcome::GetFailed(ProcessError::Timeout {
                program: "herdr".into(),
                secs: 10,
            })
        };
        assert_eq!(logged_over(&[failure(), failure(), failure()]).len(), 1);
        assert_eq!(
            logged_over(&[
                Outcome::SkippedBlocked,
                Outcome::SkippedBlocked,
                Outcome::SkippedBlocked
            ])
            .len(),
            1
        );
    }

    #[test]
    fn events_are_logged_every_time() {
        let lines = logged_over(&[Outcome::SkippedWorking, Outcome::SkippedWorking]);
        assert_eq!(lines.len(), 2);
    }

    #[test]
    fn a_connection_error_ends_the_tick_and_a_data_error_does_not() {
        use crate::test_support::{connection_error, data_error};
        assert!(per_lead(connection_error(), "ctx").is_err_and(|e| e.is_connection()));
        assert!(per_lead(data_error(), "ctx").is_ok());
    }

    /// A server that accepts the connection and then never answers, as a dead
    /// tunnel does: the first command times out.
    /// Tracing: TC-N003-M-04 (NFR-003-M-4). Evidence: unit test; the row's method is fault-injection.
    #[test]
    fn tick_returns_a_connection_error_when_redis_stops_answering() {
        use std::io::Read;

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("redis://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            // Never reply: hold the connection until the client leaves.
            while stream.read(&mut buf).is_ok_and(|n| n > 0) {}
        });
        let mut relay = Relay::connect(&url, Duration::from_millis(300)).unwrap();
        let mut state = WatcherState::default();
        let err = tick(
            &mut relay,
            &layout_herdr(Default::default(), &[]),
            &"node-a".parse().unwrap(),
            &mut state,
            &mut |_| {},
        )
        .expect_err("a silent server fails the tick");
        assert!(err.is_connection(), "{err}");
        drop(relay);
        server.join().unwrap();
    }

    /// Tracing: TC-044-14
    /// ACs: FR-044-AC-14
    ///
    /// A postponement leaves the episode state alone: held, postponed, held is one held
    /// episode, one notification's worth of `notified`, no "ended" line.
    #[test]
    fn tc_044_14_a_postponement_leaves_a_held_episode_untouched() {
        let name: AgentName = "tl-lead".parse().unwrap();
        let pane: PaneId = "w1:p1".parse().unwrap();
        let mut episodes = episodes::Episodes::default();
        let held = Outcome::SocketHeld {
            why: "bypass".into(),
            notified: true,
        };
        let postponed = Outcome::SocketPostponed { requeued: 1 };
        let mut lines = Vec::new();
        for outcome in [&held, &postponed, &held] {
            let transition = observe_outcome(&mut episodes, &name, outcome);
            lines.extend(episode_lines(&name, &pane, outcome, transition));
        }
        assert!(
            !lines.iter().any(|l| l.contains("ended")),
            "no false end: {lines:?}"
        );
        assert_eq!(
            lines
                .iter()
                .filter(|l| l.contains("holds relay mail"))
                .count(),
            1,
            "the held episode is logged once: {lines:?}"
        );
        assert_eq!(
            episodes.notice(&name, Instant::now()),
            episodes::Notice::Done,
            "the notification already sent stays sent"
        );
    }

    #[test]
    fn tick_forgets_a_lead_that_left_the_registry() {
        let Some(mut relay) = test_relay("episode-hygiene") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        register(&mut relay, "gone-lead", "node-a", Some("w1:p1"), Some("s1"));
        register(&mut relay, "kept-lead", "node-a", Some("w1:p2"), Some("s2"));
        for name in ["gone-lead", "kept-lead"] {
            relay
                .send(&Message {
                    from: "sender".parse().unwrap(),
                    to: Target::Agent(lead(name)),
                    text: "hi".into(),
                    sent_at_ms: 0,
                    forwarded: false,
                    assignment: None,
                })
                .unwrap();
        }
        // No agent in either pane: both leads enter a NoAgent episode.
        let herdr = PruneStubHerdr { answer: None };
        let mut state = WatcherState::default();
        tick(
            &mut relay,
            &herdr,
            &"node-a".parse().unwrap(),
            &mut state,
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(state.episodes.names().count(), 2);

        relay.prune(&lead("gone-lead"), 1).unwrap();
        tick(
            &mut relay,
            &herdr,
            &"node-a".parse().unwrap(),
            &mut state,
            &mut |_| {},
        )
        .unwrap();
        let tracked: Vec<_> = state.episodes.names().cloned().collect();
        assert_eq!(tracked, [lead("kept-lead")]);
    }

    // ---- faults injected mid-tick (NFR-003) ---------------------------------

    fn test_url() -> Option<String> {
        std::env::var("IX_RELAY_TEST_URL").ok()
    }

    /// The `n`th (1-based) command called `name` gets `fault`; all others pass.
    fn nth(name: &'static str, n: usize, fault: Fault) -> impl FnMut(&str) -> Fault + Send {
        let mut seen = 0;
        move |command| {
            if command != name {
                return Fault::Forward;
            }
            seen += 1;
            if seen == n { fault } else { Fault::Forward }
        }
    }

    /// Tracing: TC-N003-M-04 (NFR-003-M-4). Evidence: fault injected through a command proxy in front of Redis (skips without IX_RELAY_TEST_URL); covers the tick ending on a lost connection, so the supervisor reconnects.
    #[test]
    fn a_delivery_is_journalled_even_when_the_connection_dies_right_after_it() {
        let Some(url) = test_url() else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let mut relay = test_relay("journal-then-lost").unwrap();
        register(&mut relay, "a-lead", "node-a", Some("w1:p1"), Some("s1"));
        register(&mut relay, "b-lead", "node-a", Some("w1:p2"), Some("s1"));
        queue(&mut relay, "a-lead");
        queue(&mut relay, "b-lead");
        // The sweep's reap is the 1st EVAL and a's pop the 2nd; both go through
        // and a is typed into. The connection is reset on a's acknowledgement (the
        // 3rd), the very next thing the tick does: the delivery must still be
        // journalled.
        let proxy = FaultProxy::start(&url, nth("EVAL", 3, Fault::Cut));
        let mut via = relay_via(&proxy, "journal-then-lost");

        let herdr = idle_herdr("s1");
        let (mut state, mut logs) = (WatcherState::default(), Vec::new());
        let err = tick(
            &mut via,
            &herdr,
            &"node-a".parse().unwrap(),
            &mut state,
            &mut |l| logs.push(l),
        )
        .expect_err("the connection loss ends the tick");
        assert!(err.is_connection(), "{err}");
        assert_eq!(
            herdr.prompts.borrow().len(),
            1,
            "a's messages were typed in"
        );
        assert!(
            logs.iter()
                .any(|l| l.contains("delivered 1 message(s) to a-lead")),
            "the delivery has its journal line: {logs:?}"
        );
    }

    /// Tracing: TC-N003-M-04 (NFR-003-M-4). Evidence: fault injected through a command proxy in front of Redis (skips without IX_RELAY_TEST_URL); covers the tick ending on a lost connection, so the supervisor reconnects.
    #[test]
    fn a_connection_lost_mid_tick_leaves_later_leads_untouched() {
        let Some(url) = test_url() else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let mut relay = test_relay("lost-mid-tick").unwrap();
        for (i, name) in ["a-lead", "b-lead", "c-lead"].into_iter().enumerate() {
            register(
                &mut relay,
                name,
                "node-a",
                Some(&format!("w1:p{i}")),
                Some("s1"),
            );
            queue(&mut relay, name);
        }
        // The reap (the 1st EVAL), a's pop and a's acknowledgement pass; b's pop
        // (the 4th) blackholes.
        let proxy = FaultProxy::start(&url, nth("EVAL", 4, Fault::Silent));
        let mut via = relay_via(&proxy, "lost-mid-tick");

        let herdr = idle_herdr("s1");
        let mut state = WatcherState::default();
        let err = tick(
            &mut via,
            &herdr,
            &"node-a".parse().unwrap(),
            &mut state,
            &mut |_| {},
        )
        .expect_err("a blackholed connection ends the tick");
        assert!(err.is_connection(), "{err}");
        assert_eq!(herdr.prompts.borrow().len(), 1, "only a-lead was reached");
        for (name, left) in [("a-lead", 0), ("b-lead", 1), ("c-lead", 1)] {
            assert_eq!(relay.inbox_len(&lead(name)).unwrap(), left, "{name}");
        }
    }

    /// Tracing: TC-N003-M-04 (NFR-003-M-4). Evidence: fault injected through a command proxy in front of Redis (skips without IX_RELAY_TEST_URL); covers the tick ending on a lost connection, so the supervisor reconnects.
    #[test]
    fn a_connection_lost_refreshing_places_ends_the_tick() {
        let Some(url) = test_url() else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let mut relay = test_relay("lost-refreshing").unwrap();
        register_at(
            &mut relay,
            "a-lead",
            "node-a",
            Some("wB:p1"),
            Some("s1"),
            now_ms(),
        );
        // The refresh reads the lead's record (HGET); that read is blackholed.
        let proxy = FaultProxy::start(&url, nth("HGET", 1, Fault::Silent));
        let mut via = relay_via(&proxy, "lost-refreshing");
        let herdr = layout_herdr(
            [("wB:p1".parse().unwrap(), place("EA", "code", 1))]
                .into_iter()
                .collect(),
            &[("wB:p1", "s1")],
        );
        let err = tick(
            &mut via,
            &herdr,
            &"node-a".parse().unwrap(),
            &mut WatcherState::default(),
            &mut |_| {},
        )
        .expect_err("a blackholed refresh ends the tick");
        assert!(err.is_connection(), "{err}");
        assert_eq!(
            proxy.seen.lock().unwrap().last().map(String::as_str),
            Some("HGET"),
            "the tick stopped at the failed refresh instead of carrying on"
        );
    }

    /// Tracing: TC-N003-M-04 (NFR-003-M-4). Evidence: fault injected through a command proxy in front of Redis (skips without IX_RELAY_TEST_URL); covers the tick ending on a lost connection, so the supervisor reconnects.
    #[test]
    fn a_connection_lost_pruning_ends_the_tick() {
        let Some(url) = test_url() else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let mut relay = test_relay("lost-pruning").unwrap();
        let stale_seen = now_ms() - i64::try_from(PRUNE_AGE.as_millis()).unwrap() - 60_000;
        register_at(
            &mut relay,
            "a-old",
            "node-a",
            Some("w1:p1"),
            Some("s1"),
            stale_seen,
        );
        // The prune is the first script the tick runs; it is reset.
        let proxy = FaultProxy::start(&url, |command| match command {
            "EVAL" | "EVALSHA" => Fault::Cut,
            _ => Fault::Forward,
        });
        let mut via = relay_via(&proxy, "lost-pruning");
        let err = tick(
            &mut via,
            &PruneStubHerdr { answer: None },
            &"node-a".parse().unwrap(),
            &mut WatcherState::default(),
            &mut |_| {},
        )
        .expect_err("a reset while pruning ends the tick");
        assert!(err.is_connection(), "{err}");
    }

    /// NFR-003-M-1: one lead's inbox holds the wrong type of value, which is a
    /// data error. It is logged, and every other lead is still delivered to on
    /// the same connection.
    /// Tracing: TC-N003-M-01 (NFR-003-M-1). Evidence: Redis-backed test with a wrong-typed inbox key; the row's method is fault-injection with a herdr stub.
    #[test]
    fn a_data_error_on_one_lead_does_not_stop_the_others() {
        let Some(url) = test_url() else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let mut relay = test_relay("data-error-one-lead").unwrap();
        for (i, name) in ["a-lead", "b-lead", "c-lead"].into_iter().enumerate() {
            register(
                &mut relay,
                name,
                "node-a",
                Some(&format!("w1:p{i}")),
                Some("s1"),
            );
            queue(&mut relay, name);
        }
        let key = format!("{}inbox:b-lead", test_prefix("data-error-one-lead"));
        raw_command(&url, &["DEL", &key]);
        assert_eq!(raw_command(&url, &["SET", &key, "not a list"]), "+OK");

        let herdr = idle_herdr("s1");
        let (mut state, mut logs) = (WatcherState::default(), Vec::new());
        tick(
            &mut relay,
            &herdr,
            &"node-a".parse().unwrap(),
            &mut state,
            &mut |l| logs.push(l),
        )
        .expect("a data error on one lead does not fail the tick");
        assert_eq!(herdr.prompts.borrow().len(), 2, "a-lead and c-lead");
        assert_eq!(relay.inbox_len(&lead("a-lead")).unwrap(), 0);
        assert_eq!(relay.inbox_len(&lead("c-lead")).unwrap(), 0);
        assert!(
            state
                .retry_at
                .get(&lead("b-lead"))
                .is_some_and(|at| *at > Instant::now()),
            "the unreadable lead is retried later, not spun on"
        );
    }

    // ---- blocked-episode notifications (NFR-003-M-6) -------------------------

    /// A herdr whose `get` answers come from a script and whose notifications
    /// are counted (and optionally refused).
    struct BlockedScript {
        gets:
            std::cell::RefCell<std::collections::VecDeque<Result<Option<AgentGet>, ProcessError>>>,
        notifies: std::cell::Cell<usize>,
        notify_works: bool,
    }

    fn blocked() -> Result<Option<AgentGet>, ProcessError> {
        Ok(Some(AgentGet {
            status: AgentStatus::Blocked,
            state_change_seq: 1,
            session_id: Some("s1".parse().unwrap()),
        }))
    }

    impl Herdr for BlockedScript {
        fn get(&self, _pane: &PaneId) -> Result<Option<AgentGet>, ProcessError> {
            self.gets.borrow_mut().pop_front().expect("scripted get")
        }
        fn notify(&self, _title: &str, _body: &str) -> Result<(), ProcessError> {
            self.notifies.set(self.notifies.get() + 1);
            if self.notify_works {
                Ok(())
            } else {
                Err(ProcessError::Timeout {
                    program: "herdr".into(),
                    secs: 10,
                })
            }
        }
    }

    impl Deliverer for BlockedScript {
        fn deliver(&self, _pane: &PaneId, _text: &str) -> Result<(), DeliverError> {
            panic!("must not prompt a blocked lead")
        }
    }

    fn blocked_lead(test: &str) -> Option<Relay> {
        let mut relay = test_relay(test)?;
        register(&mut relay, "tl-lead", "node-a", Some("w1:p1"), Some("s1"));
        queue(&mut relay, "tl-lead");
        Some(relay)
    }

    /// NFR-003-M-6: a `herdr agent get` failure in the middle of a blocked
    /// stretch does not make the next blocked tick a new episode.
    /// Tracing: TC-N003-M-06 (NFR-003-M-6). Evidence: unit test.
    #[test]
    fn a_get_failure_blip_mid_blocked_episode_notifies_operator_once() {
        let Some(mut relay) = blocked_lead("blocked-blip") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let herdr = BlockedScript {
            gets: std::cell::RefCell::new(
                [
                    blocked(),
                    Err(ProcessError::Timeout {
                        program: "herdr".into(),
                        secs: 10,
                    }),
                    blocked(),
                ]
                .into(),
            ),
            notifies: std::cell::Cell::default(),
            notify_works: true,
        };
        let mut state = WatcherState::default();
        for _ in 0..3 {
            tick(
                &mut relay,
                &herdr,
                &"node-a".parse().unwrap(),
                &mut state,
                &mut |_| {},
            )
            .unwrap();
        }
        assert_eq!(herdr.notifies.get(), 1);
    }

    /// Tracing: TC-N003-M-06 (NFR-003-M-6). Evidence: unit test.
    #[test]
    fn a_refused_notification_is_not_retried_every_tick() {
        let Some(mut relay) = blocked_lead("notify-retry") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let herdr = BlockedScript {
            gets: std::cell::RefCell::new(std::iter::repeat_n(blocked(), 3).collect()),
            notifies: std::cell::Cell::default(),
            notify_works: false,
        };
        let (mut state, mut logs) = (WatcherState::default(), Vec::new());
        for _ in 0..3 {
            tick(
                &mut relay,
                &herdr,
                &"node-a".parse().unwrap(),
                &mut state,
                &mut |l| logs.push(l),
            )
            .unwrap();
        }
        assert_eq!(
            herdr.notifies.get(),
            1,
            "one attempt, then wait for the retry interval"
        );
        assert_eq!(
            logs.iter()
                .filter(|l| l.contains("notification failed"))
                .count(),
            1,
            "the attempt is logged, the waiting ticks are silent: {logs:?}"
        );
    }

    // ---- wake-up, timers and round trips (AGE-2028) -------------------------

    /// A herdr that reports every pane as `status`, with the session it was
    /// asked to, and counts `get` calls and deliveries.
    struct CountingHerdr {
        status: AgentStatus,
        session_id: &'static str,
        gets: std::cell::Cell<usize>,
        delivered: std::cell::RefCell<Vec<(String, String)>>,
    }

    impl CountingHerdr {
        fn new(status: AgentStatus, session_id: &'static str) -> Self {
            Self {
                status,
                session_id,
                gets: std::cell::Cell::default(),
                delivered: std::cell::RefCell::default(),
            }
        }
    }

    impl Herdr for CountingHerdr {
        fn get(&self, _pane: &PaneId) -> Result<Option<AgentGet>, ProcessError> {
            self.gets.set(self.gets.get() + 1);
            Ok(Some(AgentGet {
                status: self.status,
                state_change_seq: 1,
                session_id: Some(self.session_id.parse().unwrap()),
            }))
        }

        fn notify(&self, _title: &str, _body: &str) -> Result<(), ProcessError> {
            Ok(())
        }
    }

    impl Deliverer for CountingHerdr {
        fn deliver(&self, pane: &PaneId, text: &str) -> Result<(), DeliverError> {
            self.delivered
                .borrow_mut()
                .push((pane.to_string(), text.to_owned()));
            Ok(())
        }
    }

    struct NoSink;

    impl crate::supervise::StateSink for NoSink {
        fn write(&mut self, _file: &crate::supervise::WatcherFile) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// With Redis unreachable the supervisor's failed step still pushes: `redis` is 0, the
    /// host's other sources report, and no store-backed series is sent. Deleting the
    /// `offline` hook of the failed step fails this.
    #[trace("FR-070-AC-6")]
    #[test]
    fn tc_070_06_a_watcher_with_redis_down_still_pushes_redis_0_and_the_other_sources() {
        let here: MachineName = "node-a".parse().unwrap();
        let (publisher, rx) = recording_publisher(&here, Duration::ZERO);
        let mut state = WatcherState::new(Duration::from_secs(1), Duration::from_secs(5));
        state.otlp = publisher;
        state.fleet = Some(fleet::Collector::new(
            here.clone(),
            fleet::health::Profile::default(),
            fleet::fixtures::sources(None),
            fleet::fixtures::INTERVAL,
        ));
        let bus = RedisBus {
            url: "redis://127.0.0.1:1".to_owned(),
            prefix: "ixr:test:".to_owned(),
            machine: here,
            herdr: StubHerdr {
                session_id: None,
                prompts: std::cell::RefCell::default(),
            },
            state,
        };
        let stub = StubHerdr {
            session_id: None,
            prompts: std::cell::RefCell::default(),
        };
        let mut sup = crate::supervise::Supervisor::new(
            bus,
            crate::supervise::SystemClock::new(),
            stub,
            NoSink,
            1,
        );
        assert!(!sup.step().ok, "redis is unreachable");
        let body = String::from_utf8(rx.recv_timeout(Duration::from_secs(5)).unwrap()).unwrap();
        let json: serde_json::Value = serde_json::from_str(&body).unwrap();
        let probe = json["resourceMetrics"][0]["scopeMetrics"][0]["metrics"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["name"] == "ix.fleet.probe_ok")
            .unwrap()["gauge"]["dataPoints"]
            .clone();
        let value = |source: &str| {
            probe.as_array().unwrap().iter().find_map(|p| {
                p["attributes"]
                    .as_array()?
                    .iter()
                    .any(|a| a["key"] == "source" && a["value"]["stringValue"] == source)
                    .then(|| p["asInt"].as_str().map(str::to_owned))
                    .flatten()
            })
        };
        assert_eq!(value("redis").as_deref(), Some("0"));
        assert_eq!(value("memory").as_deref(), Some("1"));
        assert_eq!(value("compilers").as_deref(), Some("1"));
        assert!(
            !body.contains("ix.relay.inbox.depth"),
            "no store-backed series"
        );
        assert!(
            !body.contains("ix.relay.registrations"),
            "no store-backed series, not even a zero"
        );
    }

    /// A bus for `test`'s keyspace with `herdr`, on machine `node-a`, whose
    /// retry timers run every `retry_every`.
    fn bus_for<H: Herdr + Deliverer>(test: &str, herdr: H, retry_every: Duration) -> RedisBus<H> {
        RedisBus {
            url: std::env::var("IX_RELAY_TEST_URL").expect("callers checked IX_RELAY_TEST_URL"),
            prefix: test_prefix(test),
            machine: "node-a".parse().unwrap(),
            herdr,
            state: WatcherState::new(retry_every, Duration::from_secs(DEFAULT_SWEEP_SECS)),
        }
    }

    /// Tracing: TC-038-03
    /// ACs: FR-038-AC-3
    ///
    /// An idle lead is delivered to when the message is *sent*, not when a timer
    /// fires: with the sweep 15 s away and no retry timer, the wait returns for
    /// the send, and the tick it wakes delivers.
    #[test]
    fn a_send_wakes_the_watcher_and_the_message_is_delivered_without_a_timer() {
        let Some(mut relay) = test_relay("wake-on-send") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        register(&mut relay, "tl-lead", "node-a", Some("w1:p1"), Some("s1"));
        let mut bus = bus_for(
            "wake-on-send",
            CountingHerdr::new(AgentStatus::Idle, "s1"),
            Duration::from_secs(2),
        );
        let mut conn = bus.connect().unwrap();
        bus.poll(&mut conn, Wake::Sweep).unwrap();
        assert_eq!(bus.state.due(Instant::now()), None, "no timer is due");
        assert!(
            bus.state.until_due(Instant::now()) > Duration::from_secs(10),
            "the sweep is far off"
        );

        let sender = std::thread::spawn({
            let url = std::env::var("IX_RELAY_TEST_URL").unwrap();
            let prefix = test_prefix("wake-on-send");
            move || {
                std::thread::sleep(Duration::from_millis(50));
                let mut other = Relay::connect(&url, Duration::from_secs(2))
                    .unwrap()
                    .with_prefix(prefix);
                queue(&mut other, "tl-lead");
            }
        });
        assert_eq!(bus.wait(&mut conn).unwrap(), Wake::Message);
        sender.join().unwrap();
        bus.poll(&mut conn, Wake::Message).unwrap();
        assert_eq!(
            bus.herdr.delivered.borrow().len(),
            1,
            "delivered on the send"
        );
        assert_eq!(relay.inbox_len(&lead("tl-lead")).unwrap(), 0);
    }

    /// Tracing: TC-038-04
    /// ACs: FR-038-AC-4
    ///
    /// A lead left for its hook has mail and nothing new coming, so it has a
    /// retry timer: a retry tick before the timer is due does not spawn herdr
    /// for it, one after does, and a lead whose inbox drained loses its timer.
    #[test]
    fn a_lead_left_for_its_hook_is_retried_on_its_own_timer_and_only_then() {
        let Some(mut relay) = test_relay("retry-timer") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        register(&mut relay, "tl-lead", "node-a", Some("w1:p1"), Some("s1"));
        queue(&mut relay, "tl-lead");
        let mut bus = bus_for(
            "retry-timer",
            CountingHerdr::new(AgentStatus::Working, "s1"),
            Duration::from_secs(2),
        );
        let mut conn = bus.connect().unwrap();
        bus.poll(&mut conn, Wake::Sweep).unwrap();
        assert_eq!(bus.herdr.gets.get(), 1, "the sweep looked at the lead");
        assert!(bus.state.retry_at.contains_key(&lead("tl-lead")));
        assert_eq!(
            bus.state.due(Instant::now()),
            None,
            "the timer is not due yet"
        );

        bus.poll(&mut conn, Wake::Retry).unwrap();
        assert_eq!(
            bus.herdr.gets.get(),
            1,
            "a retry before the timer is due is free"
        );

        bus.state
            .retry_at
            .insert(lead("tl-lead"), Instant::now() - Duration::from_secs(1));
        assert_eq!(bus.state.due(Instant::now()), Some(Wake::Retry));
        bus.poll(&mut conn, Wake::Retry).unwrap();
        assert_eq!(bus.herdr.gets.get(), 2, "the due retry looked again");

        // The hook delivers meanwhile: the empty inbox drops the timer.
        relay.pop_inbox(&lead("tl-lead"), BATCH).unwrap();
        bus.poll(&mut conn, Wake::Sweep).unwrap();
        assert!(bus.state.retry_at.is_empty());
    }

    /// Tracing: TC-038-05
    /// ACs: FR-038-AC-5
    ///
    /// A sweep tick with every inbox empty costs four requests however many leads are
    /// local, and no herdr call: a hub ping, one registry read, one pipelined reap and
    /// length check, and one bounded step of the dead-letter expiry scan.
    #[trace("FR-038-AC-5")]
    #[test]
    fn an_idle_sweep_tick_is_four_requests_and_no_herdr_call() {
        let Some(url) = test_url() else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let mut relay = test_relay("idle-tick").unwrap();
        for (i, name) in ["a-lead", "b-lead", "c-lead"].into_iter().enumerate() {
            register_at(
                &mut relay,
                name,
                "node-a",
                Some(&format!("w1:p{i}")),
                Some("s1"),
                now_ms(),
            );
        }
        let proxy = FaultProxy::start(&url, |_| Fault::Forward);
        let mut via = relay_via(&proxy, "idle-tick");
        let requests = via.observe_requests();
        let herdr = CountingHerdr::new(AgentStatus::Idle, "s1");
        tick(
            &mut via,
            &herdr,
            &"node-a".parse().unwrap(),
            &mut WatcherState::default(),
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(
            request_groups(&requests),
            [
                // A sweep (a tick's default wake) times one round trip to the hub.
                vec!["PING"],
                vec!["HGETALL"],
                // It returns every lead's expired in-flight batches first (one EVAL), in
                // the same request as the lengths.
                vec!["EVAL", "LLEN", "LLEN", "LLEN"],
                // One bounded step of the dead-letter expiry pass.
                vec!["SCAN"],
            ],
        );
        assert_eq!(herdr.gets.get(), 0);
    }

    /// Tracing: TC-045-22
    /// ACs: FR-045-AC-22, FR-038-AC-5
    ///
    /// With OTLP on, the tick that pushes adds exactly the two pipelined requests
    /// FR-045 pins (the local leads' queues, the newest hook failures) and no key scan; the
    /// next tick, inside the interval, adds none. The tick with OTLP off is the test above.
    #[test]
    fn tc_045_22_a_push_tick_adds_two_pipelined_requests_and_the_next_tick_none() {
        let Some(url) = test_url() else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let mut relay = test_relay("push-tick").unwrap();
        for (i, name) in ["a-lead", "b-lead", "c-lead"].into_iter().enumerate() {
            register_at(
                &mut relay,
                name,
                "node-a",
                Some(&format!("w1:p{i}")),
                Some("s1"),
                now_ms(),
            );
        }
        let proxy = FaultProxy::start(&url, |_| Fault::Forward);
        let mut via = relay_via(&proxy, "push-tick");
        let requests = via.observe_requests();
        let herdr = CountingHerdr::new(AgentStatus::Idle, "s1");
        let node_a: MachineName = "node-a".parse().unwrap();
        let (publisher, bodies) = recording_publisher(&node_a, Duration::from_secs(30));
        let mut state = WatcherState {
            otlp: publisher,
            ..WatcherState::default()
        };
        tick(&mut via, &herdr, &node_a, &mut state, &mut |_| {}).unwrap();
        let first = request_groups(&requests);
        assert_eq!(
            first,
            [
                vec!["PING"],
                vec!["HGETALL"],
                vec!["EVAL", "LLEN", "LLEN", "LLEN"],
                vec!["SCAN"],
                // One pipeline over the three local leads: inbox length, oldest
                // message, in-flight length and dead-letter length each.
                ["LLEN", "LINDEX", "LLEN", "LLEN"].repeat(3),
                // The newest hook failures.
                vec!["XREVRANGE"],
            ],
            "the idle sweep's four requests + otlp::PUSH_REQUESTS"
        );
        assert_eq!(first.len(), 4 + otlp::PUSH_REQUESTS);
        assert!(
            bodies.recv().is_ok(),
            "and the push was handed to the exporter"
        );
        requests.clear();
        tick(&mut via, &herdr, &node_a, &mut state, &mut |_| {}).unwrap();
        assert!(
            !request_groups(&requests)
                .iter()
                .any(|group| group == &["XREVRANGE"]),
            "inside the interval: no push"
        );
    }

    /// Tracing: TC-045-22
    /// ACs: FR-045-AC-22
    ///
    /// A failing store read for the push never skips the rest of the tick: the
    /// registry cache is updated, the tick returns Ok, and the failure is logged once.
    #[test]
    fn tc_045_22_a_failing_push_read_is_logged_once_and_never_skips_the_tick() {
        let Some(url) = test_url() else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let mut relay = test_relay("push-fault").unwrap();
        register_at(
            &mut relay,
            "a-lead",
            "node-a",
            Some("w1:p0"),
            Some("s1"),
            now_ms(),
        );
        // The push's own pipeline is the first LINDEX: cut it and everything after.
        let mut cut = false;
        let proxy = FaultProxy::start(&url, move |name| {
            cut |= name == "LINDEX";
            if cut { Fault::Cut } else { Fault::Forward }
        });
        let mut via = relay_via(&proxy, "push-fault");
        let herdr = CountingHerdr::new(AgentStatus::Idle, "s1");
        let node_a: MachineName = "node-a".parse().unwrap();
        let (publisher, bodies) = recording_publisher(&node_a, Duration::ZERO);
        let mut state = WatcherState {
            otlp: publisher,
            ..WatcherState::default()
        };
        let mut lines = Vec::new();
        tick(&mut via, &herdr, &node_a, &mut state, &mut |l| {
            lines.push(l)
        })
        .unwrap();
        assert!(
            state.registry.is_some(),
            "the registry cache was still updated"
        );
        assert_eq!(
            lines.iter().filter(|l| l.contains("metrics push")).count(),
            1,
            "{lines:?}"
        );
        // The push still goes out (the registration count needs no store read), but
        // with no per-lead point: a failed read must not read as a drained backlog.
        let body = String::from_utf8(bodies.recv().unwrap()).unwrap();
        assert!(body.contains("ix.relay.registrations"), "{body}");
        for name in [
            "ix.relay.inbox.depth",
            "ix.relay.inbox.oldest_age",
            "ix.relay.inflight.entries",
            "ix.relay.deadletter.entries",
            "a-lead",
        ] {
            assert!(
                !body.contains(name),
                "{name} was sent after a failed read: {body}"
            );
        }
    }

    /// A wrong-type key is one failed lead read, leaves its siblings' gauges intact,
    /// malformed successful hook records do not count, totals accumulate through a
    /// recovery, and a fresh publisher starts at zero. Redis lane.
    ///
    /// Tracing: TC-045-28
    /// ACs: FR-045-AC-28
    #[test]
    fn tc_045_28_health_snapshot_read_failures_are_bounded_cumulative_and_reset() {
        let Some(url) = test_url() else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let test = "health-snapshot-failures";
        let prefix = test_prefix(test);
        let mut relay = test_relay(test).unwrap();
        for (index, name) in ["a-lead", "b-lead", "c-lead"].into_iter().enumerate() {
            register_at(
                &mut relay,
                name,
                "node-a",
                Some(&format!("w1:p{index}")),
                Some("s1"),
                now_ms(),
            );
        }
        let hooks = format!("{prefix}health:hooks");
        assert!(
            raw_command(
                &url,
                &[
                    "XADD",
                    &hooks,
                    "*",
                    "machine",
                    "node-a",
                    "lead",
                    "a-lead",
                    "rec",
                    "{{bad json"
                ]
            )
            .starts_with('$')
        );

        let herdr = CountingHerdr::new(AgentStatus::Idle, "s1");
        let node_a: MachineName = "node-a".parse().unwrap();
        let (publisher, bodies) = recording_publisher(&node_a, Duration::ZERO);
        let mut state = WatcherState {
            otlp: publisher,
            ..WatcherState::default()
        };
        let push = |relay: &mut Relay,
                    state: &mut WatcherState,
                    bodies: &std::sync::mpsc::Receiver<Vec<u8>>| {
            tick(relay, &herdr, &node_a, state, &mut |_| {}).unwrap();
            serde_json::from_slice::<serde_json::Value>(&bodies.recv().unwrap()).unwrap()
        };
        let initial = push(&mut relay, &mut state, &bodies);
        assert_eq!(
            read_failure_counts(&initial),
            BTreeMap::from([
                ("hook_health_newest".to_owned(), "0".to_owned()),
                ("lead_overviews".to_owned(), "0".to_owned()),
            ])
        );

        let inbox = format!("{prefix}inbox:b-lead");
        assert!(matches!(
            raw_command(&url, &["DEL", &inbox]).as_str(),
            ":0" | ":1"
        ));
        assert_eq!(raw_command(&url, &["SET", &inbox, "wrong type"]), "+OK");
        let failed = push(&mut relay, &mut state, &bodies);
        assert_eq!(
            read_failure_counts(&failed),
            BTreeMap::from([
                ("hook_health_newest".to_owned(), "0".to_owned()),
                ("lead_overviews".to_owned(), "1".to_owned()),
            ])
        );
        let exported = serde_json::to_string(&failed).unwrap();
        assert!(exported.contains("a-lead") && exported.contains("c-lead"));
        assert!(!exported.contains("b-lead"));
        assert!(!exported.contains("wrong type"));
        assert!(!exported.contains("bad json"));

        let failed_again = push(&mut relay, &mut state, &bodies);
        assert_eq!(
            read_failure_counts(&failed_again),
            BTreeMap::from([
                ("hook_health_newest".to_owned(), "0".to_owned()),
                ("lead_overviews".to_owned(), "2".to_owned()),
            ])
        );
        assert!(matches!(
            raw_command(&url, &["DEL", &inbox]).as_str(),
            ":0" | ":1"
        ));
        let recovered = push(&mut relay, &mut state, &bodies);
        assert_eq!(
            read_failure_counts(&recovered),
            BTreeMap::from([
                ("hook_health_newest".to_owned(), "0".to_owned()),
                ("lead_overviews".to_owned(), "2".to_owned()),
            ])
        );

        let (publisher, restarted_bodies) = recording_publisher(&node_a, Duration::ZERO);
        state.otlp = publisher;
        let restarted = push(&mut relay, &mut state, &restarted_bodies);
        assert_eq!(
            read_failure_counts(&restarted),
            BTreeMap::from([
                ("hook_health_newest".to_owned(), "0".to_owned()),
                ("lead_overviews".to_owned(), "0".to_owned()),
            ])
        );
    }

    fn read_failure_counts(body: &serde_json::Value) -> BTreeMap<String, String> {
        let metrics = body["resourceMetrics"][0]["scopeMetrics"][0]["metrics"]
            .as_array()
            .unwrap();
        let metric = metrics
            .iter()
            .find(|metric| metric["name"] == "ix.relay.watcher.health_snapshot.read_failures")
            .unwrap();
        assert_eq!(metric["unit"], "{failure}");
        assert_eq!(metric["sum"]["isMonotonic"], true);
        let points = metric["sum"]["dataPoints"].as_array().unwrap();
        assert_eq!(points.len(), 2, "both bounded source points are emitted");
        let mut counts = BTreeMap::new();
        for point in points {
            let attrs = point["attributes"].as_array().unwrap();
            assert_eq!(attrs.len(), 1, "only the bounded source is an attribute");
            let source = attrs[0]["value"]["stringValue"].as_str().unwrap();
            assert!(matches!(source, "lead_overviews" | "hook_health_newest"));
            counts.insert(
                source.to_owned(),
                point["asInt"].as_str().unwrap().to_owned(),
            );
        }
        counts
    }

    /// Whole-source failures count once for their bounded source while a successful
    /// sibling source retains its readings. Redis lane.
    ///
    /// Tracing: TC-045-28
    /// ACs: FR-045-AC-28
    #[test]
    fn tc_045_28_whole_health_source_failures_count_once() {
        let Some(url) = test_url() else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        for (test, fault_command, failed_source) in [
            (
                "health-lead-source-failure",
                Some("LINDEX"),
                "lead_overviews",
            ),
            ("health-hook-source-failure", None, "hook_health_newest"),
        ] {
            let mut relay = test_relay(test).unwrap();
            register_at(
                &mut relay,
                "a-lead",
                "node-a",
                Some("w1:p0"),
                Some("s1"),
                now_ms(),
            );
            let mut via = if let Some(fault_command) = fault_command {
                let proxy = FaultProxy::start(&url, move |name| {
                    if name == fault_command {
                        Fault::Cut
                    } else {
                        Fault::Forward
                    }
                });
                relay_via(&proxy, test)
            } else {
                let key = format!("{}health:hooks", test_prefix(test));
                let _ = raw_command(&url, &["DEL", &key]);
                assert_eq!(raw_command(&url, &["SET", &key, "wrong type"]), "+OK");
                relay
            };
            let herdr = CountingHerdr::new(AgentStatus::Idle, "s1");
            let node_a: MachineName = "node-a".parse().unwrap();
            let (publisher, bodies) = recording_publisher(&node_a, Duration::ZERO);
            let mut state = WatcherState {
                otlp: publisher,
                ..WatcherState::default()
            };
            tick(&mut via, &herdr, &node_a, &mut state, &mut |_| {}).unwrap();
            let body: serde_json::Value = serde_json::from_slice(&bodies.recv().unwrap()).unwrap();
            let counts = read_failure_counts(&body);
            assert_eq!(counts.get(failed_source).map(String::as_str), Some("1"));
            let healthy_source = if failed_source == "lead_overviews" {
                "hook_health_newest"
            } else {
                "lead_overviews"
            };
            if healthy_source == "lead_overviews" {
                assert_eq!(counts.get(healthy_source).map(String::as_str), Some("0"));
                assert!(body.to_string().contains("a-lead"), "{body}");
            }
        }
    }

    /// Tracing: TC-038-06
    /// ACs: FR-038-AC-6
    ///
    /// A delivery reuses the registry the tick already read for sender
    /// addresses: one `HGETALL` for the whole tick, however many leads get mail.
    #[test]
    fn a_delivering_tick_reads_the_registry_once() {
        let Some(url) = test_url() else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let mut relay = test_relay("registry-once").unwrap();
        for (i, name) in ["a-lead", "b-lead"].into_iter().enumerate() {
            register(
                &mut relay,
                name,
                "node-a",
                Some(&format!("w1:p{i}")),
                Some("s1"),
            );
            queue(&mut relay, name);
        }
        let proxy = FaultProxy::start(&url, |_| Fault::Forward);
        let mut via = relay_via(&proxy, "registry-once");
        let herdr = CountingHerdr::new(AgentStatus::Idle, "s1");
        tick(
            &mut via,
            &herdr,
            &"node-a".parse().unwrap(),
            &mut WatcherState::default(),
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(herdr.delivered.borrow().len(), 2, "both were delivered");
        let hgetall = proxy
            .seen
            .lock()
            .unwrap()
            .iter()
            .filter(|c| *c == "HGETALL")
            .count();
        assert_eq!(hgetall, 1, "{:?}", proxy.seen.lock().unwrap());
    }

    /// Tracing: TC-038-08
    /// ACs: FR-038-AC-8
    ///
    /// A lead idle for over a day whose session is still live is checked with
    /// herdr once, not on every tick, and again once the recheck interval passes.
    #[test]
    fn an_old_live_registration_is_not_checked_with_herdr_every_tick() {
        let Some(mut relay) = test_relay("prune-throttle") else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        // Last seen at the epoch: long past PRUNE_AGE, empty inbox, and herdr
        // says the registered session still sits in the pane.
        register(&mut relay, "old-lead", "node-a", Some("w1:p1"), Some("s1"));
        let herdr = CountingHerdr::new(AgentStatus::Idle, "s1");
        let mut state = WatcherState::default();
        for _ in 0..3 {
            tick(
                &mut relay,
                &herdr,
                &"node-a".parse().unwrap(),
                &mut state,
                &mut |_| {},
            )
            .unwrap();
        }
        assert_eq!(herdr.gets.get(), 1, "three ticks, one herdr call");
        // That one look also moved the stamp forward (FR-042), so the lead is no
        // longer a pruning candidate at all.
        let refreshed = relay.agent(&lead("old-lead")).unwrap().unwrap();
        assert!(!old_enough_to_prune(refreshed.last_seen_ms));

        // Aged again, and past the recheck interval: one more look, not a
        // prune, because the session is live.
        register(&mut relay, "old-lead", "node-a", Some("w1:p1"), Some("s1"));
        state
            .live
            .touch_checked
            .insert(lead("old-lead"), Instant::now() - last_seen::CHECK_EVERY);
        tick(
            &mut relay,
            &herdr,
            &"node-a".parse().unwrap(),
            &mut state,
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(herdr.gets.get(), 2, "the recheck interval passed");
        assert!(
            relay.agent(&lead("old-lead")).unwrap().is_some(),
            "a live session is never pruned"
        );
    }

    /// Tracing: TC-038-11
    /// ACs: FR-038-AC-11
    ///
    /// A burst of sends to leads on other machines does not amplify into work
    /// here: a local lead left for its hook with mail queued costs no herdr call
    /// per send, and the registry is read once for the burst, not once per send.
    #[test]
    fn a_burst_of_other_machines_sends_costs_no_herdr_calls_and_one_registry_read() {
        let Some(url) = test_url() else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let mut relay = test_relay("burst").unwrap();
        register(&mut relay, "tl-lead", "node-a", Some("w1:p1"), Some("s1"));
        register(
            &mut relay,
            "far-lead",
            "elsewhere",
            Some("w1:p1"),
            Some("s9"),
        );
        queue(&mut relay, "tl-lead");
        let proxy = FaultProxy::start(&url, |_| Fault::Forward);
        let mut bus = bus_for(
            "burst",
            CountingHerdr::new(AgentStatus::Working, "s1"),
            Duration::from_secs(2),
        );
        bus.url.clone_from(&proxy.url);
        let mut conn = bus.connect().unwrap();
        bus.poll(&mut conn, Wake::Sweep).unwrap();
        assert_eq!(bus.herdr.gets.get(), 1, "the sweep looked at the lead once");
        for _ in 0..20 {
            queue(&mut relay, "far-lead");
            assert_eq!(bus.wait(&mut conn).unwrap(), Wake::Message);
            bus.poll(&mut conn, Wake::Message).unwrap();
        }
        assert_eq!(
            bus.herdr.gets.get(),
            1,
            "no herdr call for other machines' sends"
        );
        let registry_reads = proxy
            .seen
            .lock()
            .unwrap()
            .iter()
            .filter(|c| *c == "HGETALL")
            .count();
        assert_eq!(
            registry_reads, 1,
            "one read of the registry for the whole burst"
        );
        // Mail for the local lead itself does look at it, once per gap.
        queue(&mut relay, "tl-lead");
        assert_eq!(bus.wait(&mut conn).unwrap(), Wake::Message);
        bus.poll(&mut conn, Wake::Message).unwrap();
        assert_eq!(bus.herdr.gets.get(), 1, "but not inside the minimum gap");
    }

    /// Tracing: TC-038-12
    /// ACs: FR-038-AC-12
    ///
    /// A message log the watcher cannot follow (a key of the wrong type) costs it
    /// the wake-ups, not its deliveries: the connect succeeds, the log is marked
    /// unfollowable, and a sweep still delivers.
    #[test]
    fn an_unfollowable_log_degrades_to_the_timers_instead_of_failing_every_connect() {
        let Some(url) = test_url() else {
            eprintln!("skipping: IX_RELAY_TEST_URL unset (run `make test-redis`)");
            return;
        };
        let mut relay = test_relay("bad-log").unwrap();
        register(&mut relay, "tl-lead", "node-a", Some("w1:p1"), Some("s1"));
        queue(&mut relay, "tl-lead");
        let key = format!("{}log", test_prefix("bad-log"));
        raw_command(&url, &["DEL", &key]);
        assert_eq!(raw_command(&url, &["SET", &key, "not a stream"]), "+OK");
        let mut bus = bus_for(
            "bad-log",
            CountingHerdr::new(AgentStatus::Idle, "s1"),
            Duration::from_secs(2),
        );
        let mut conn = bus.connect().expect("a bad log does not fail the connect");
        assert!(bus.state.log_id.is_none() && bus.state.degraded_logged);
        bus.poll(&mut conn, Wake::Sweep).unwrap();
        assert_eq!(bus.herdr.delivered.borrow().len(), 1, "the sweep delivers");
    }

    /// Tracing: TC-038-04
    /// ACs: FR-038-AC-4
    ///
    /// The timers, without Redis: the sweep outranks a retry, a retry is due
    /// only once its time comes, and the wait is as long as the nearest one.
    #[test]
    fn the_timers_pick_the_wake_and_bound_the_wait() {
        let mut state = WatcherState::new(Duration::from_secs(2), Duration::from_secs(15));
        let now = Instant::now();
        state.next_sweep = now + Duration::from_secs(15);
        assert_eq!(state.due(now), None);
        assert_eq!(state.until_due(now), Duration::from_secs(15));

        state
            .retry_at
            .insert(lead("a-lead"), now + Duration::from_secs(2));
        assert_eq!(state.due(now), None);
        assert_eq!(state.until_due(now), Duration::from_secs(2));
        assert_eq!(state.due(now + Duration::from_secs(2)), Some(Wake::Retry));

        state.next_sweep = now;
        assert_eq!(
            state.due(now),
            Some(Wake::Sweep),
            "the sweep outranks a retry"
        );
        assert_eq!(
            state.until_due(now + Duration::from_secs(1)),
            Duration::ZERO
        );

        // Only a lead whose timer is due is looked at on a retry tick; the sweep
        // looks at everyone; a message wake looks at a lead whose inbox grew.
        state.wake = Wake::Retry;
        assert!(!state.examines(&lead("a-lead"), 1, now));
        assert!(state.examines(&lead("a-lead"), 1, now + Duration::from_secs(2)));
        assert!(
            state.examines(&lead("never-seen"), 1, now),
            "no timer yet: look"
        );
        state.wake = Wake::Sweep;
        assert!(state.examines(&lead("a-lead"), 1, now));
        state.wake = Wake::Message;
        assert!(
            !state.examines(&lead("a-lead"), 1, now),
            "same length, timer set: another machine's send is not this lead's business"
        );
        assert!(state.examines(&lead("a-lead"), 2, now), "it grew");
        state.last_examined.insert(lead("a-lead"), now);
        assert!(
            !state.examines(&lead("a-lead"), 3, now + Duration::from_millis(200)),
            "but at most once per gap"
        );
    }
}
