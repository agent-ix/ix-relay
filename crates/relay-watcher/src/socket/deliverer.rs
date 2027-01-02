//! [`SocketDeliverer`]: posts a batch to a lead's Claude Code inbox socket and
//! decides, from what comes back, what the caller may do about the batch.
//!
//! The watcher distinguishes definite non-delivery from socket-owned batches:
//!
//! - [`SocketError::NotSent`]: certain nothing was delivered (no socket, refused
//!   connection, a receipt saying refused or dropped). The batch goes back to the
//!   inbox and is tried again over the socket; it is never typed.
//! - [`SocketError::Held`]: Claude Code holds it behind an approval prompt.
//!   Sending it again, by any transport, would duplicate it.
//! - [`SocketError::Pending`]: the socket took the line and consumption is not
//!   confirmed yet. The lease is renewed and retained across watcher restart.
//! - [`SocketError::Deferred`]: not tried, because the lead's mail is held. It goes
//!   back to the inbox unmarked.
//! - [`SocketError::Ambiguous`]: a partial write or unknown receipt leaves an
//!   uncertain outcome. Retain the socket-owned batch rather than reposting it.
//!
//! `Ok` is returned only when the batch's `msg_id` is in the lead's transcript.
//!
//! A receipt can arrive long after a delivery returned (a held message the user
//! approves or denies minutes later). A thread keeps the reply socket for the life
//! of the deliverer and queues what it hears; [`SocketDeliverer::settle`] routes
//! each receipt, by the message id it names, to the batch it is about.

use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::{
        fs::{FileTypeExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use claude_wire::{
    ControlLine, Envelope, LineShape, Receipt, Scan, TranscriptMatch, Verdict, line_shape,
    parse_control_line, wrap,
};
use ix_trace_rs::implements;
use relay_core::{
    BatchId,
    socket_status::{
        self, DeadLetterNote, DriftBook, DriftKind, HeldBatch, LeadSocket, OwedSettlement,
        SocketStatus, UNKNOWN_VERSION, VersionDrift,
    },
    text::sanitise_line,
};

use super::{
    session::{self, Procs},
    transcript::{self, Watch},
};
use crate::deliver::{BatchTarget, DeliverError, RegisteredLead, Route, SettleAction, Settlement};

/// How long a delivery waits, after posting, for a receipt or the transcript to
/// show the message. An idle session records it within a second or two; what it
/// has not shown by then is carried as pending state and settled by later ticks.
pub const DEFAULT_ACK_WAIT: Duration = Duration::from_secs(3);

/// Claude Code drops an identical body from the same sender within 30 seconds;
/// one body is never posted twice inside this (30 s and a margin).
pub const DEDUPE_WINDOW: Duration = Duration::from_secs(35);

/// How long a lead whose mail is held is left alone before the socket is tried
/// again: each retry would add another held message behind the same prompt.
pub const HELD_QUIET: Duration = Duration::from_secs(10 * 60);

/// How long a connect may take. A session that has stopped accepting fills its
/// socket's backlog, and a connect to it then blocks without end.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);

/// The whole deadline for writing one line to the socket.
const WRITE_TIMEOUT: Duration = Duration::from_secs(2);

/// The wait between looks at the transcript starts here and doubles.
const POLL_START: Duration = Duration::from_millis(25);

/// The longest wait between looks at the transcript.
const POLL_MAX: Duration = Duration::from_millis(200);

/// How long the receipt thread sleeps when nothing is waiting on the socket.
const RECEIVER_IDLE: Duration = Duration::from_millis(20);

/// How long one receipt connection may take to send its line.
const RECEIPT_READ_TIMEOUT: Duration = Duration::from_millis(100);

/// The most bytes read from one receipt connection.
const MAX_RECEIPT_BYTES: u64 = 64 * 1024;

/// The most receipts queued between settlements; the oldest is dropped past it.
const MAX_QUEUED_RECEIPTS: usize = 1024;

/// The most sends whose outcome is still open. The oldest is forgotten past it.
const MAX_PENDING: usize = 256;

/// How long a send's outcome is kept open.
const PENDING_FOR: Duration = Duration::from_secs(60 * 60);

/// How long a probe connect to a socket that may be live may take.
const PROBE_TIMEOUT: Duration = Duration::from_millis(250);

/// The first wait before the reply socket is bound again, doubling to the last.
const REBIND_START: Duration = Duration::from_secs(2);

/// The longest wait before the reply socket is bound again.
const REBIND_MAX: Duration = Duration::from_secs(5 * 60);

/// How long a held batch's lease is extended by each renewal. It must outlast the
/// longest gap between two ticks (the sweep is every 15 s), so a batch held behind an
/// approval prompt is never returned to the inbox, or popped by the lead's own hook,
/// while Claude Code still holds the message.
pub const HELD_RENEW_LEASE: Duration = Duration::from_secs(120);

/// When a live receiver has not settled an approval hold, report it once while
/// continuing to renew it; age never makes the batch terminal.
const LONG_HELD_NOTICE_AFTER: Duration = Duration::from_secs(30 * 60);

/// How often the process a pending batch was posted to is looked at: a look can fork
/// `ps`.
pub const LIVENESS_EVERY: Duration = Duration::from_secs(10);

/// The oldest posted batch a restarted watcher adopts. Past it the record is taken
/// for forged.
pub const ADOPT_FOR: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// The most time one tick spends on sockets, across all leads: what is spent (resolving,
/// connecting, writing and waiting, and the settlement's transcript checks) plus the worst
/// case of a post (a connect, a write and a whole ack wait, 7 s) never passes it, so its
/// worst case is a little over the budget only for what is not counted (the directory scan
/// that finds a transcript). A batch is posted only when what is left of it covers that; otherwise it is deferred to the
/// next tick, unposted, so many wedged leads cannot hold the tick past the heartbeat's
/// expiry and a budget cut is never mistaken for a receiver that failed to confirm.
pub const TICK_BUDGET: Duration = Duration::from_secs(8);

// One place for the timing ratio: a batch is posted only when the tick's remaining
// budget covers a whole ack wait, so the budget must hold at least one.
const _: () = assert!(
    (DEFAULT_ACK_WAIT.as_millis() + CONNECT_TIMEOUT.as_millis() + WRITE_TIMEOUT.as_millis())
        <= TICK_BUDGET.as_millis()
);

/// How long, after Claude Code reports a message delivered, the transcript is waited
/// for. When it never shows the message the batch is acknowledged anyway (Claude Code
/// itself reported delivery) and the doctor is told (`delivered_unconfirmed`).
pub const DELIVERED_GRACE: Duration = Duration::from_secs(5 * 60);

/// How long the reason for a dead letter the watcher made is kept in its status.
pub const DEAD_NOTE_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// How many failed writes of one settlement raise the alert (a doctor note and one
/// notification). The settlement is never given up on: it is kept and its batch renewed.
const SETTLE_ALERT_AFTER: u32 = 5;

/// The wait after a first failed settlement write; it doubles per failure.
pub const SETTLE_BACKOFF: Duration = Duration::from_secs(5);

/// The longest wait between two tries of a failing settlement write.
const SETTLE_BACKOFF_MAX: Duration = Duration::from_secs(5 * 60);

/// The most open sends whose transcript is looked at per settlement, taken in turn.
const TRANSCRIPT_CHECKS_PER_SETTLE: usize = 32;

/// The longest sender label put in `from-name`, in characters.
const MAX_FROM_NAME_CHARS: usize = 200;

/// Where everything lives and how long things take.
#[derive(Debug, Clone)]
pub struct SocketConfig {
    /// Claude Code's session registry (`~/.claude/sessions`), read only.
    pub sessions_dir: PathBuf,
    /// Claude Code's transcripts (`~/.claude/projects`), read only.
    pub projects_dir: PathBuf,
    /// Where Claude Code's sockets live (`$XDG_RUNTIME_DIR/cc-socks`); the
    /// watcher's own reply socket is bound here.
    pub socket_dir: PathBuf,
    /// Where the status `doctor` reads is written (one file per watcher), `None`
    /// for nowhere.
    pub status_dir: Option<PathBuf>,
    /// See [`DEFAULT_ACK_WAIT`].
    pub ack_wait: Duration,
    /// See [`DEDUPE_WINDOW`].
    pub dedupe_window: Duration,
    /// See [`HELD_QUIET`].
    pub held_quiet: Duration,
    /// See [`REBIND_START`].
    pub rebind_start: Duration,
    /// See [`TICK_BUDGET`].
    pub tick_budget: Duration,
    /// Age after which a live held batch is reported once, without settling it.
    pub long_held_notice_after: Duration,
    /// See [`DELIVERED_GRACE`].
    pub delivered_grace: Duration,
    /// See [`DEAD_NOTE_AGE`].
    pub dead_note_age: Duration,
    /// How long after a failed settlement write the next try waits; doubles per failure, up to five minutes.
    pub settle_backoff: Duration,
    /// See [`LIVENESS_EVERY`].
    pub liveness_every: Duration,
}

impl SocketConfig {
    /// The most one post can take: a connect, a write and a whole ack wait.
    #[must_use]
    pub fn post_worst_case(&self) -> Duration {
        CONNECT_TIMEOUT + WRITE_TIMEOUT + self.ack_wait
    }

    /// These locations with the production timings (the constants of this module).
    #[must_use]
    pub fn with_dirs(
        sessions_dir: PathBuf,
        projects_dir: PathBuf,
        socket_dir: PathBuf,
        status_dir: Option<PathBuf>,
    ) -> Self {
        Self {
            sessions_dir,
            projects_dir,
            socket_dir,
            status_dir,
            ack_wait: DEFAULT_ACK_WAIT,
            dedupe_window: DEDUPE_WINDOW,
            held_quiet: HELD_QUIET,
            rebind_start: REBIND_START,
            tick_budget: TICK_BUDGET,
            long_held_notice_after: LONG_HELD_NOTICE_AFTER,
            delivered_grace: DELIVERED_GRACE,
            dead_note_age: DEAD_NOTE_AGE,
            settle_backoff: SETTLE_BACKOFF,
            liveness_every: LIVENESS_EVERY,
        }
    }

    /// The locations for this user: `$IX_RELAY_CLAUDE_DIR` (else `~/.claude`)
    /// and `$XDG_RUNTIME_DIR/cc-socks` (default `/tmp/cc-socks` on macOS),
    /// with the default timings.
    ///
    /// # Errors
    ///
    /// Why a location cannot be told (no `HOME`, or no `XDG_RUNTIME_DIR` on Linux).
    pub fn from_env() -> Result<Self, String> {
        let claude = claude_dir().ok_or("neither IX_RELAY_CLAUDE_DIR nor HOME is set")?;
        #[cfg(target_os = "macos")]
        let socket_dir = std::env::var_os("XDG_RUNTIME_DIR")
            .map(|runtime| PathBuf::from(runtime).join("cc-socks"))
            .unwrap_or_else(|| PathBuf::from("/tmp/cc-socks"));
        #[cfg(not(target_os = "macos"))]
        let socket_dir =
            PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is not set")?)
                .join("cc-socks");
        Ok(Self::with_dirs(
            claude.join("sessions"),
            claude.join("projects"),
            socket_dir,
            relay_core::config::state_dir().map(|d| socket_status::dir_in(&d)),
        ))
    }
}

/// Claude Code's configuration directory: `IX_RELAY_CLAUDE_DIR`, else `~/.claude`.
#[must_use]
pub fn claude_dir() -> Option<PathBuf> {
    std::env::var_os("IX_RELAY_CLAUDE_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".claude")))
}

/// Why a batch did not (certainly) arrive; see the module docs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SocketError {
    /// Certain nothing was delivered.
    NotSent(String),
    /// Held behind an approval prompt.
    Held(String),
    /// Not tried: the lead's mail is held.
    Deferred(String),
    /// Not posted this tick: its socket time is spent. Nothing to do with the receiver.
    Postponed(String),
    /// May have been delivered.
    Ambiguous(String),
    /// The full line was posted; the receiver has not consumed it yet.
    Pending(String),
    /// The receiver's user denied it.
    Denied(String),
}

impl From<SocketError> for DeliverError {
    fn from(error: SocketError) -> Self {
        match error {
            SocketError::NotSent(why) => Self::NotSent(why),
            SocketError::Held(why) => Self::Held(why),
            SocketError::Deferred(why) => Self::Deferred(why),
            SocketError::Postponed(why) => Self::Postponed(why),
            SocketError::Ambiguous(why) => Self::Ambiguous(why),
            SocketError::Pending(why) => Self::Pending(why),
            SocketError::Denied(why) => Self::Denied(why),
        }
    }
}

/// What the receipt thread hands over: receipts, oldest first.
struct Shared {
    receipts: Mutex<VecDeque<Receipt>>,
    arrived: Condvar,
    stop: AtomicBool,
    /// Where the lines this thread cannot read are counted.
    drift: Arc<Drift>,
}

/// The drift and acknowledgement counts of every Claude Code version (FR-046), shared by the
/// delivery side and the receipt thread. A leaf: nothing else is locked while one of its
/// locks is held.
struct Drift {
    book: Mutex<DriftBook>,
    /// The version of the lead most recently posted to. A reply-socket line names no lead, and
    /// is answering the newest post, so it is counted against this version.
    last_posted: Mutex<String>,
    /// The kinds and versions already logged in this run: one line each.
    logged: Mutex<HashSet<(DriftKind, String)>>,
}

/// The most (kind, version) pairs remembered as logged: a bound on the memory a stream of
/// invented versions can take.
const MAX_LOGGED_DRIFT: usize = 128;

impl Drift {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            book: Mutex::new(DriftBook::default()),
            last_posted: Mutex::new(String::new()),
            logged: Mutex::new(HashSet::new()),
        })
    }

    fn book(&self) -> MutexGuard<'_, DriftBook> {
        self.book.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Notes a delivery to `version`: it is listed, and a reply-socket line that follows is
    /// counted against it.
    fn posted(&self, version: &str) {
        self.book().seen(version, now_ms());
        *self
            .last_posted
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = version.to_owned();
    }

    /// Counts one drift of `kind` against `version` (the version of the last post when
    /// `None`), keeping the line's shape, and logs the first of its kind and version.
    fn count(&self, version: Option<&str>, kind: DriftKind, shape: &LineShape) {
        let version = version.map_or_else(
            || {
                self.last_posted
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone()
            },
            str::to_owned,
        );
        let version = if version.is_empty() {
            UNKNOWN_VERSION.to_owned()
        } else {
            version
        };
        self.book().record(
            &version,
            kind,
            shape.line_type.as_deref(),
            shape.action.as_deref(),
            now_ms(),
        );
        let first = {
            let mut logged = self.logged.lock().unwrap_or_else(PoisonError::into_inner);
            logged.len() < MAX_LOGGED_DRIFT && logged.insert((kind, version.clone()))
        };
        if first {
            let version = sanitise_line(&version);
            let what = match kind {
                DriftKind::UnrecognisedLine => {
                    "socket_wire_drift: a reply-socket line is JSON in a shape this build does not know"
                }
                DriftKind::NotJsonLine => "socket_wire_drift: a reply-socket line is not JSON",
                DriftKind::UnknownStatusReceipt => {
                    "socket_wire_drift: Claude Code sent a receipt status this build does not know"
                }
                DriftKind::TranscriptShapeUnrecognised => {
                    "socket_transcript_shape_unrecognised: a transcript line names a message id without a structured origin.msg_id; the message is acknowledged as received but unconfirmed"
                }
            };
            eprintln!(
                "relay-watcher: {what} (Claude Code {version}; claude-wire captured on {}); \
                 counted, further ones of this kind for this version are not logged",
                claude_wire::CAPTURED_ON
            );
        }
    }

    /// Counts one acknowledged socket delivery to `version`.
    fn acknowledged(&self, version: &str) {
        let version = if version.is_empty() {
            UNKNOWN_VERSION
        } else {
            version
        };
        self.book().acknowledged(version, now_ms());
    }

    fn snapshot(&self) -> Vec<VersionDrift> {
        self.book().snapshot(now_ms())
    }
}

impl Shared {
    fn new(drift: Arc<Drift>) -> Self {
        Self {
            receipts: Mutex::new(VecDeque::new()),
            arrived: Condvar::new(),
            stop: AtomicBool::new(false),
            drift,
        }
    }

    fn queue(&self) -> MutexGuard<'_, VecDeque<Receipt>> {
        self.receipts.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The watcher's own socket, where Claude Code sends receipts and which it
/// checks the sender of a message against, and the thread that reads it.
struct Reply {
    path: PathBuf,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Reply {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        // Best effort: a watcher killed by SIGKILL, or that lost the race with a crash,
        // leaves it for the next start to remove (SIGTERM and SIGINT are handled).
        let _ = fs::remove_file(&self.path);
    }
}

/// Whether the reply socket is bound, and when to try again if not.
enum ReplyState {
    Bound(Reply),
    Unbound {
        why: String,
        next_try: Instant,
        backoff: Duration,
        /// Set while a probe of a wedged listener at our socket name is blocked:
        /// one flag for every retry, so retries do not each leave a thread behind.
        probe: Arc<AtomicBool>,
    },
}

/// What is to be done to a send's batch, once it is known: kept until the write to
/// the bus has succeeded, so a failed write is retried and nothing is forgotten.
struct Resolution {
    action: SettleAction,
    why: String,
    notice: Option<(String, String)>,
    /// For a dead letter, the reason to record once it is written.
    reason: Option<&'static str>,
}

/// What is known of a send whose outcome is not final.
struct Pending {
    lead: String,
    session: String,
    /// The Claude Code version the lead's process reported when it was resolved (empty for
    /// a send restored from a dead watcher's status file): what a count is kept under.
    version: String,
    batch: BatchId,
    /// Exact M19 claims selected at the post boundary, retained across delayed receipts.
    route_claims: Vec<relay_core::delivery::DeliveryClaim>,
    msg_id: String,
    at: Instant,
    /// When Claude Code first held the message, while it is held (or approved and
    /// not yet in the transcript): the batch's lease is renewed until it is settled.
    held_since: Option<Instant>,
    /// Posted successfully but not yet observed in the receiver's transcript.
    awaiting_consumption: bool,
    /// When Claude Code reported the message delivered (the user approved it).
    delivered_at: Option<Instant>,
    /// The transcript poll for this message.
    watch: Option<Watch>,
    resolution: Option<Resolution>,
    /// Failed writes of the resolution so far.
    attempts: u32,
    /// Restored from a dead watcher's status file.
    adopted: bool,
    /// When the resolution's write may next be tried (after a failure).
    next_try: Option<Instant>,
    /// Whether the alert for a resolution that keeps failing has been raised.
    alerted: bool,
    /// The process the line was posted to, with its start time, when known.
    process: Option<(u32, String)>,
    /// Where the transcript ended before the line was written.
    from: Option<u64>,
    /// When that process was last looked at.
    looked_at: Option<Instant>,
    /// Whether it has been reported that this post is long unconsumed.
    told_unconsumed: bool,
    /// Whether the last look for the session's transcript found none.
    no_transcript: bool,
}

/// What the watcher knows of a lead's resolved Claude Code process.
struct ResolvedLead {
    /// What the status file shows.
    socket: LeadSocket,
    /// The process's start time when it was resolved; a pid that now starts at another
    /// time is another process (FR-055).
    started: String,
}

/// A lead whose mail is held.
struct Held {
    session: String,
    since: Instant,
}

struct State {
    reply: ReplyState,
    /// Bodies posted, by target session, and when.
    sent: HashMap<(String, u64), Instant>,
    /// Leads whose Claude Code holds their mail.
    held: HashMap<String, Held>,
    /// Sends whose outcome is open, by message id.
    pending: HashMap<String, Pending>,
    /// The socket each lead last resolved to, with the start time of its process then.
    leads: BTreeMap<String, ResolvedLead>,
    /// Why a lead cannot use the socket, or what happened to it.
    notes: BTreeMap<String, String>,
    /// One flag per socket path with a connect helper thread: set while it runs.
    connecting: HashMap<PathBuf, Arc<AtomicBool>>,
    /// The batches the watcher dead-lettered on its own account, and why, newest last.
    dead_notes: VecDeque<DeadLetterNote>,
    /// Time spent waiting on sockets since the last settlement (the tick's start).
    tick_spent: Duration,
    /// When the leads' processes were last looked at ([`SocketDeliverer::registry_read`]):
    /// looking at a process can fork `ps`, so it happens once per place-refresh period.
    procs_checked: Option<Instant>,
    /// Where the next settlement's round of transcript checks starts.
    settle_cursor: usize,
    /// Notifications waiting to be taken by [`SocketDeliverer::alerts`].
    alerts: Vec<(String, String)>,
    /// The `settlement_failed` note of each lead whose decision cannot be written: kept
    /// apart from the lead's other note, so neither overwrites the other.
    failed_notes: BTreeMap<(String, u64), String>,
    /// Whether writing the status file is failing (the directory is not trusted, say): the
    /// failure is logged and alerted once per episode, not on every write.
    status_failing: bool,
    /// Drift and acknowledgements per Claude Code version, shared with the receipt thread.
    drift: Arc<Drift>,
}

impl State {
    /// Drops the dead-letter reasons older than `age` and keeps the newest cap of them.
    fn prune_dead_notes(&mut self, age: Duration) {
        let now = now_ms();
        let age_ms = i64::try_from(age.as_millis()).unwrap_or(i64::MAX);
        // A time from another process's file: checked, and anything that does not fit
        // (or is from the future) is dropped.
        self.dead_notes.retain(|n| {
            now.checked_sub(n.at_ms)
                .is_some_and(|d| (0..=age_ms).contains(&d))
        });
        while self.dead_notes.len() > socket_status::MAX_DEAD_LETTER_NOTES {
            self.dead_notes.pop_front();
        }
    }
}

/// The watch of `p`'s transcript, made when the file is first found. It starts where the
/// file ended at the post when that is known; otherwise at the file's start for a post
/// of this watcher (the file came into being since) and at its tail for an adopted one.
fn watch_of<'a>(projects: &Path, p: &'a mut Pending) -> Option<&'a mut Watch> {
    if p.watch.is_none() {
        p.watch = transcript::find(projects, &p.session).map(|f| match (p.from, p.adopted) {
            (Some(offset), _) => Watch::from_offset(f, offset),
            (None, true) => Watch::from_tail(f),
            (None, false) => Watch::from_start(f),
        });
        p.no_transcript = p.watch.is_none() && !p.session.is_empty();
    }
    p.watch.as_mut()
}

/// Delivers batches through Claude Code's inbox sockets.
pub struct SocketDeliverer {
    config: SocketConfig,
    procs: Box<dyn Procs + Send + Sync>,
    state: Mutex<State>,
}

impl SocketDeliverer {
    /// Removes what an earlier, dead watcher of this machine left, and binds the
    /// watcher's reply socket at `<socket_dir>/<pid>.sock` (0600).
    ///
    /// Never fails: a reply socket that cannot be bound (the directory may not
    /// exist yet at login) leaves a deliverer that sends nothing (every batch is
    /// [`SocketError::NotSent`], so mail waits), says why in its status and
    /// binds again, with a growing wait, on a later delivery.
    pub fn start(config: SocketConfig, procs: Box<dyn Procs + Send + Sync>) -> Self {
        let adopted = remove_stale(&config, procs.as_ref());
        let probe = Arc::new(AtomicBool::new(false));
        let drift = Drift::new();
        let reply = match bind_reply(&config.socket_dir, &probe, &drift) {
            Ok(reply) => ReplyState::Bound(reply),
            Err(why) => {
                eprintln!(
                    "relay-watcher: reply socket not bound ({why}); Claude Code mail waits \
                     until it binds"
                );
                ReplyState::Unbound {
                    why,
                    next_try: Instant::now() + config.rebind_start,
                    backoff: config.rebind_start,
                    probe,
                }
            }
        };
        let mut state = State {
            reply,
            sent: HashMap::new(),
            held: HashMap::new(),
            pending: HashMap::new(),
            leads: BTreeMap::new(),
            notes: BTreeMap::new(),
            connecting: HashMap::new(),
            dead_notes: adopted.dead_lettered.into(),
            tick_spent: Duration::ZERO,
            procs_checked: None,
            settle_cursor: 0,
            alerts: Vec::new(),
            failed_notes: BTreeMap::new(),
            status_failing: false,
            drift,
        };
        state.prune_dead_notes(config.dead_note_age);
        // A batch held across a restart is still held: keep renewing it, and post
        // nothing more for that lead until the hold is over. The file is another
        // process's word: every field is checked, and the bus checks the batch itself
        // (a renewal names its lead and popper, and matches only a live in-flight row).
        let now = now_ms();
        for h in adopted.held_batches.into_iter().take(MAX_PENDING) {
            let plain = |t: &str| !t.is_empty() && t.len() <= 128 && transcript::is_plain_id(t);
            // Ages from the file, checked: a time that overflows, is in the future or is
            // implausibly old makes the entry invalid. An entry past the maximum hold is
            // adopted all the same: dropping it would let its lease lapse and the batch
            // be posted again although it may have been consumed.
            let age_of = |since_ms: i64| {
                now.checked_sub(since_ms)
                    .filter(|a| *a >= 0)
                    .and_then(|a| u64::try_from(a).ok())
                    .filter(|a| u128::from(*a) <= ADOPT_FOR.as_millis())
            };
            let Some(age_ms) = age_of(h.since_ms) else {
                continue;
            };
            let delivered_age_ms = match h.delivered_since_ms {
                None => None,
                Some(d) => match age_of(d) {
                    Some(a) => Some(a),
                    None => continue,
                },
            };
            let valid = h.batch > 0
                && h.lead.parse::<relay_core::AgentName>().is_ok()
                && plain(&h.session)
                && plain(&h.msg_id);
            if !valid {
                continue;
            }
            let ago = |ms: u64| {
                Instant::now()
                    .checked_sub(Duration::from_millis(ms))
                    .unwrap_or_else(Instant::now)
            };
            let since = ago(age_ms);
            if !h.awaiting_consumption {
                state.held.insert(
                    h.lead.clone(),
                    Held {
                        session: h.session.clone(),
                        since,
                    },
                );
            }
            state.pending.insert(
                h.msg_id.clone(),
                Pending {
                    lead: h.lead,
                    session: h.session,
                    version: String::new(),
                    batch: BatchId::new(h.batch),
                    route_claims: h.route_claims,
                    msg_id: h.msg_id,
                    at: Instant::now(),
                    held_since: Some(since),
                    awaiting_consumption: h.awaiting_consumption,
                    delivered_at: delivered_age_ms.map(ago),
                    watch: None,
                    resolution: None,
                    attempts: 0,
                    adopted: true,
                    next_try: None,
                    alerted: false,
                    process: h
                        .pid
                        .filter(|pid| *pid > 0)
                        .zip(h.proc_start.filter(|s| !s.is_empty() && s.len() <= 64)),
                    from: h.transcript_from,
                    looked_at: None,
                    told_unconsumed: false,
                    no_transcript: false,
                },
            );
        }
        // Decisions the dead watcher still owed a write: applied by this one, validated like
        // the held batches. One for a batch already adopted as held replaces its plain hold.
        for o in adopted.owed.into_iter().take(MAX_PENDING) {
            let action = match o.action.as_str() {
                "ack" => SettleAction::Ack,
                "ack_unconfirmed" => SettleAction::AckUnconfirmed,
                "ack_queued" => SettleAction::AckQueued,
                "requeue" => SettleAction::Requeue,
                "redeliver" => SettleAction::Redeliver,
                "dead_letter" => SettleAction::DeadLetter,
                _ => continue,
            };
            let reason: Option<&'static str> = match o.reason.as_deref() {
                None => None,
                Some("denied") => Some("denied"),
                Some("hold_expired") => Some("hold_expired"),
                Some(_) => continue,
            };
            let age_ok = now.checked_sub(o.since_ms).is_some_and(|a| {
                (0..=i64::try_from(config.dead_note_age.as_millis()).unwrap_or(i64::MAX))
                    .contains(&a)
            });
            if o.batch == 0 || !age_ok || o.lead.parse::<relay_core::AgentName>().is_err() {
                continue;
            }
            let resolution = Resolution {
                action,
                why: "an owed decision restored from the previous watcher".to_owned(),
                notice: None,
                reason,
            };
            let batch = BatchId::new(o.batch);
            if let Some(p) = state
                .pending
                .values_mut()
                .find(|p| p.lead == o.lead && p.batch == batch)
            {
                if !o.route_claims.is_empty() {
                    p.route_claims = o.route_claims;
                }
                p.resolution = Some(resolution);
                continue;
            }
            state.pending.insert(
                format!("owed-{}-{}", o.lead, o.batch),
                Pending {
                    lead: o.lead,
                    session: String::new(),
                    version: String::new(),
                    batch,
                    route_claims: o.route_claims,
                    msg_id: format!("owed-{}", o.batch),
                    at: Instant::now(),
                    held_since: None,
                    awaiting_consumption: false,
                    delivered_at: None,
                    watch: None,
                    resolution: Some(resolution),
                    attempts: 0,
                    adopted: true,
                    next_try: None,
                    alerted: false,
                    process: None,
                    from: None,
                    looked_at: None,
                    told_unconsumed: false,
                    no_transcript: false,
                },
            );
        }
        let deliverer = Self {
            state: Mutex::new(state),
            config,
            procs,
        };
        deliverer.publish(&mut deliverer.lock());
        deliverer
    }

    /// The reply socket's path, when it is bound.
    #[must_use]
    pub fn reply_path(&self) -> Option<PathBuf> {
        match &self.lock().reply {
            ReplyState::Bound(reply) => Some(reply.path.clone()),
            ReplyState::Unbound { .. } => None,
        }
    }

    /// Whether no one holds the state lock right now (tests of what runs outside it).
    #[cfg(test)]
    pub(super) fn state_is_free(&self) -> bool {
        self.state.try_lock().is_ok()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The directories a session's socket may be in.
    fn socket_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = vec![self.config.socket_dir.clone()];
        #[cfg(target_os = "macos")]
        dirs.push(PathBuf::from("/tmp/cc-socks"));
        if let Some(uid) = self.procs.uid() {
            dirs.push(PathBuf::from(format!("/tmp/cc-socks-{uid}")));
        }
        dirs
    }

    /// Binds the reply socket if it is not bound and the wait since the last try
    /// has passed.
    fn ensure_bound(&self, state: &mut State) {
        let ReplyState::Unbound {
            why,
            next_try,
            backoff,
            probe,
        } = &mut state.reply
        else {
            return;
        };
        if Instant::now() < *next_try {
            return;
        }
        match bind_reply(&self.config.socket_dir, probe, &state.drift) {
            Ok(reply) => {
                eprintln!(
                    "relay-watcher: reply socket bound at {}; socket delivery is available",
                    reply.path.display()
                );
                state.reply = ReplyState::Bound(reply);
            }
            Err(now_why) => {
                // One log line per episode: the reason is repeated only when it changes.
                if *why != now_why {
                    eprintln!("relay-watcher: reply socket not bound ({now_why})");
                    *why = now_why;
                }
                *backoff = (*backoff * 2).min(REBIND_MAX);
                *next_try = Instant::now() + *backoff;
            }
        }
    }

    /// Whether the socket is holding mail for `lead`'s `session`, so none should
    /// be popped for it.
    pub fn holds(&self, lead: &str, session: Option<&relay_core::SessionId>) -> bool {
        let mut state = self.lock();
        let Some(session) = session.map(relay_core::SessionId::as_str) else {
            return false;
        };
        match state.held.get(lead) {
            Some(held)
                if held.session == session && held.since.elapsed() < self.config.held_quiet =>
            {
                true
            }
            Some(_) => {
                state.held.remove(lead);
                false
            }
            None => false,
        }
    }

    /// Starts a tick's view of the registry: drops every resolved-lead entry whose lead has
    /// no registration in `registered`, is registered on another machine, or whose
    /// process is gone or was replaced by one that started at another
    /// time (FR-055). Nothing else is touched (a held batch, a pending decision, a
    /// dead-letter reason, the drift counts have their own rules). The status file is
    /// written when an entry was dropped.
    ///
    /// The registration half is a table lookup and runs every tick. The process half can
    /// fork `ps` per lead, so it runs at most once per [`crate::PLACE_REFRESH_EVERY`], and
    /// with the state lock released: a delivery never waits behind it. A process that
    /// exited is therefore dropped within that period, and a delivery to it fails and
    /// drops the entry sooner.
    pub fn registry_read(&self, registered: &[RegisteredLead<'_>]) {
        let (mut changed, to_check) = {
            let mut state = self.lock();
            let before = state.leads.len();
            state
                .leads
                .retain(|lead, _| registered.iter().any(|r| r.name == lead && r.here));
            let due = state
                .procs_checked
                .is_none_or(|at| at.elapsed() >= crate::PLACE_REFRESH_EVERY);
            let to_check: Vec<(String, u32, String)> = if due {
                state.procs_checked = Some(Instant::now());
                state
                    .leads
                    .iter()
                    .map(|(lead, r)| (lead.clone(), r.socket.pid, r.started.clone()))
                    .collect()
            } else {
                Vec::new()
            };
            (state.leads.len() != before, to_check)
        };
        let gone: Vec<(String, u32, String)> = to_check
            .into_iter()
            .filter(|(_, pid, started)| self.procs.start_time(*pid).as_deref() != Some(started))
            .collect();
        if !gone.is_empty() {
            let mut state = self.lock();
            for (lead, pid, started) in gone {
                // Only the entry that was looked at: the lead may have resolved again.
                if state
                    .leads
                    .get(&lead)
                    .is_some_and(|r| r.socket.pid == pid && r.started == started)
                {
                    state.leads.remove(&lead);
                    changed = true;
                }
            }
        }
        if changed {
            let mut state = self.lock();
            self.publish(&mut state);
        }
    }

    /// Which transport may carry mail for a lead's `session` (FR-044, FR-054). The socket
    /// when Claude Code's registry shows the session has one that can take mail, whatever
    /// the lead's `kind` says; the terminal when the session's own live record shows it
    /// has none, or when a lead of another harness has no record at all; neither when
    /// that cannot be shown or the socket cannot take mail now. The reason for a wait is
    /// kept in the status file.
    pub fn route(&self, lead: &str, kind: &str, session: Option<&relay_core::SessionId>) -> Route {
        let claude = relay_core::tries_socket(kind);
        let mut state = self.lock();
        self.ensure_bound(&mut state);
        // A lead with no usable session id can be shown to have no socket only by its
        // harness being another one.
        let unknowable = |why: &str| {
            if claude {
                Route::Wait(why.to_owned())
            } else {
                Route::Terminal
            }
        };
        let route = match session.map(relay_core::SessionId::as_str) {
            None => unknowable("the lead registered no session id"),
            Some(id) if !transcript::is_plain_id(id) => {
                unknowable("the session id is not a plain id")
            }
            Some(id) => match session::resolve(
                &self.config.sessions_dir,
                id,
                self.procs.as_ref(),
                &self.socket_dirs(),
            ) {
                Ok(_) => match &state.reply {
                    ReplyState::Bound(_) => Route::Socket,
                    ReplyState::Unbound { why, .. } => {
                        Route::Wait(format!("reply socket not bound: {why}"))
                    }
                },
                Err(session::Unresolved::NoInboxSocket) => Route::Terminal,
                Err(session::Unresolved::NoRecord) if !claude => Route::Terminal,
                Err(session::Unresolved::Stale(_))
                    if !claude && !session::advertises(&self.config.sessions_dir, id) =>
                {
                    Route::Terminal
                }
                Err(unresolved) => Route::Wait(unresolved.to_string()),
            },
        };
        let changed = match &route {
            Route::Codex => false,
            Route::Socket => false,
            Route::Terminal => {
                state.leads.remove(lead).is_some() | state.notes.remove(lead).is_some()
            }
            Route::Wait(why) => {
                let note = sanitise_line(why);
                let gone = state.leads.remove(lead).is_some();
                let new = state.notes.get(lead) != Some(&note);
                state.notes.insert(lead.to_owned(), note);
                gone || new
            }
        };
        if changed {
            self.publish(&mut state);
        }
        route
    }

    /// Whether a live Claude Code process holds `session` and has, or may have, an inbox
    /// socket: it is not one that herdr types into. Read from Claude Code's registry,
    /// with no look at herdr.
    pub fn session_alive(&self, session: &relay_core::SessionId) -> bool {
        use session::Unresolved;
        transcript::is_plain_id(session.as_str())
            && !matches!(
                session::resolve(
                    &self.config.sessions_dir,
                    session.as_str(),
                    self.procs.as_ref(),
                    &self.socket_dirs(),
                ),
                Err(Unresolved::Unreadable(_)
                    | Unresolved::NoRecord
                    | Unresolved::Stale(_)
                    | Unresolved::NoInboxSocket)
            )
    }

    /// Posts `text` for `target` and waits for the outcome.
    ///
    /// # Errors
    ///
    /// [`SocketError`], as the module docs describe.
    pub fn deliver(
        &self,
        target: &BatchTarget<'_>,
        text: &str,
    ) -> Result<relay_core::receipts::DeliveryEvidence, SocketError> {
        self.deliver_inner(target, text, None)
    }

    /// Run the final relay check after native socket preflight and before posting bytes.
    #[implements("FR-081-AC-5")]
    pub fn deliver_prepared(
        &self,
        target: &BatchTarget<'_>,
        prepare: &mut crate::deliver::Preparation<'_>,
    ) -> Result<relay_core::receipts::DeliveryEvidence, SocketError> {
        self.deliver_inner(target, "", Some(prepare))
    }

    fn deliver_inner(
        &self,
        target: &BatchTarget<'_>,
        text: &str,
        prepare: Option<&mut crate::deliver::Preparation<'_>>,
    ) -> Result<relay_core::receipts::DeliveryEvidence, SocketError> {
        let result = self.attempt(target, text, prepare);
        let mut state = self.lock();
        match &result {
            Ok(_) => {
                state.notes.remove(target.lead);
            }
            Err(SocketError::NotSent(why)) => {
                state.leads.remove(target.lead);
                state
                    .notes
                    .insert(target.lead.to_owned(), sanitise_line(why));
            }
            Err(SocketError::Ambiguous(why) | SocketError::Pending(why)) => {
                state
                    .notes
                    .insert(target.lead.to_owned(), sanitise_line(why));
            }
            Err(
                SocketError::Held(_)
                | SocketError::Deferred(_)
                | SocketError::Postponed(_)
                | SocketError::Denied(_),
            ) => {}
        }
        self.publish(&mut state);
        drop(state);
        result
    }

    fn attempt(
        &self,
        target: &BatchTarget<'_>,
        text: &str,
        prepare: Option<&mut crate::deliver::Preparation<'_>>,
    ) -> Result<relay_core::receipts::DeliveryEvidence, SocketError> {
        let session = target
            .session
            .map(relay_core::SessionId::as_str)
            .ok_or_else(|| SocketError::NotSent("the lead registered no session id".to_owned()))?;
        if !transcript::is_plain_id(session) {
            return Err(SocketError::NotSent(
                "the session id is not a plain id".to_owned(),
            ));
        }
        // Everything from here to the end of the wait counts against the tick's budget.
        let started = Instant::now();
        let posted = self.post(target, text, session, started, prepare);
        self.lock().tick_spent += started.elapsed();
        let (shared, msg_id, deadline_watch) = posted?;
        let waiting = Instant::now();
        let outcome = self.await_outcome(&shared, target, session, &msg_id, deadline_watch);
        self.lock().tick_spent += waiting.elapsed();
        outcome
    }

    /// Resolves the target and posts the line: everything before the wait. Returns what
    /// the wait needs.
    #[implements("FR-081-AC-5")]
    fn post(
        &self,
        target: &BatchTarget<'_>,
        text: &str,
        session: &str,
        started: Instant,
        prepare: Option<&mut crate::deliver::Preparation<'_>>,
    ) -> Result<(Arc<Shared>, String, Option<Watch>), SocketError> {
        let lead = target.lead;
        let posted = {
            let mut state = self.lock();
            self.ensure_bound(&mut state);
            let (shared, reply_path) = match &state.reply {
                ReplyState::Bound(reply) => (Arc::clone(&reply.shared), reply.path.clone()),
                ReplyState::Unbound { why, .. } => {
                    return Err(SocketError::NotSent(format!(
                        "reply socket not bound: {why}"
                    )));
                }
            };
            let resolved = session::resolve(
                &self.config.sessions_dir,
                session,
                self.procs.as_ref(),
                &self.socket_dirs(),
            )
            .map_err(|unresolved| SocketError::NotSent(unresolved.to_string()))?;
            state.leads.insert(
                lead.to_owned(),
                ResolvedLead {
                    socket: LeadSocket {
                        lead: lead.to_owned(),
                        pid: resolved.pid,
                        socket: resolved.socket.display().to_string(),
                        version: resolved.version.clone(),
                    },
                    started: resolved.proc_start.clone(),
                },
            );
            if let Some(held) = state.held.get(lead) {
                if held.session == session && held.since.elapsed() < self.config.held_quiet {
                    return Err(SocketError::Deferred(
                        "mail for this lead is held for approval; not tried".to_owned(),
                    ));
                }
                state.held.remove(lead);
            }
            // Posted only when what is left of the tick's budget covers the worst case of
            // the post: a connect, a write and a whole ack wait (what was spent before,
            // this attempt's resolving included, is counted).
            if state.tick_spent + started.elapsed() + self.config.post_worst_case()
                > self.config.tick_budget
            {
                return Err(SocketError::Postponed(
                    "this tick's time on sockets is spent; not posted, tried on the next tick"
                        .to_owned(),
                ));
            }
            if state.pending.len() >= MAX_PENDING {
                return Err(SocketError::Postponed(
                    "socket pending capacity reached; nothing posted".to_owned(),
                ));
            }
            let busy = Arc::clone(state.connecting.entry(resolved.socket.clone()).or_default());
            let mut stream = connect_bounded(&busy, &resolved.socket, CONNECT_TIMEOUT)
                .map_err(|e| SocketError::NotSent(format!("cannot connect: {e}")))?;
            drop(state);
            let (text, route_claims) = if let Some(prepare) = prepare {
                let prepared = crate::deliver::prepared_delivery(prepare)
                    .map_err(|error| SocketError::NotSent(error.to_string()))?;
                (prepared.text, prepared.route_claims)
            } else {
                (text.to_owned(), Vec::new())
            };
            let mut state = self.lock();
            if !matches!(&state.reply, ReplyState::Bound(reply) if reply.path == reply_path && Arc::ptr_eq(&reply.shared, &shared))
                || state.held.contains_key(lead)
                || state.pending.len() >= MAX_PENDING
                || state.tick_spent + started.elapsed() + self.config.post_worst_case()
                    > self.config.tick_budget
            {
                return Err(SocketError::Postponed(
                    "socket state/budget changed during delivery preparation; nothing posted"
                        .into(),
                ));
            }
            let content = self.content(&reply_path, target, &text);
            let key = (session.to_owned(), hash_of(&content));
            let window = self.config.dedupe_window;
            state.sent.retain(|_, at| at.elapsed() < window);
            if state.sent.contains_key(&key) {
                return Err(SocketError::Deferred(
                    "an identical body was posted to this session in the last 30 s".to_owned(),
                ));
            }
            let msg_id = new_msg_id()
                .map_err(|e| SocketError::NotSent(format!("no random id available: {e}")))?;
            let from = format!("uds:{}", reply_path.display());
            let line = Envelope::new(&msg_id, session, &from, &content)
                .line()
                .ok_or_else(|| {
                    SocketError::NotSent("the batch does not fit one line".to_owned())
                })?;
            // The transcript is watched from where it ends *before* the line is written:
            // a receiver may record the message the instant it reads it.
            let watch = transcript::find(&self.config.projects_dir, session).map(Watch::new);
            state.drift.posted(&resolved.version);
            state.sent.insert(key, Instant::now());
            state.pending.insert(
                msg_id.clone(),
                Pending {
                    lead: lead.to_owned(),
                    session: session.to_owned(),
                    version: resolved.version.clone(),
                    batch: target.batch,
                    route_claims,
                    msg_id: msg_id.clone(),
                    at: Instant::now(),
                    held_since: Some(Instant::now()),
                    awaiting_consumption: true,
                    delivered_at: None,
                    watch: None,
                    resolution: None,
                    attempts: 0,
                    adopted: false,
                    next_try: None,
                    alerted: false,
                    process: Some((resolved.pid, resolved.proc_start.clone())),
                    from: Some(watch.as_ref().and_then(Watch::position).unwrap_or(0)),
                    looked_at: None,
                    told_unconsumed: false,
                    no_transcript: false,
                },
            );
            if let Err(e) = write_within(&mut stream, line.as_bytes(), WRITE_TIMEOUT) {
                // A partial write may have reached Claude. Retain ownership just
                // like a complete post; another transport must not resend it.
                if let Some(p) = state.pending.get_mut(&msg_id) {
                    p.watch = watch;
                }
                return Err(SocketError::Ambiguous(format!(
                    "the line was not written within {}s: {e}; retained in flight",
                    WRITE_TIMEOUT.as_secs()
                )));
            }
            (shared, msg_id, watch)
        };
        Ok(posted)
    }

    /// The wrapped text, with the sender label bounded.
    fn content(&self, reply: &Path, target: &BatchTarget<'_>, text: &str) -> String {
        let name: String = sanitise_line(target.senders)
            .chars()
            .take(MAX_FROM_NAME_CHARS)
            .collect();
        let name = if name.is_empty() { "ix-relay" } else { &name };
        wrap(&format!("uds:{}", reply.display()), name, text)
    }

    /// Waits the whole ack wait for a receipt about `msg_id` or the transcript to show
    /// it (a batch is only posted when the tick's budget covers that). What is still
    /// open at the end stays in the pending table, and [`SocketDeliverer::settle`]
    /// finishes it. A wait that ends with neither is a receiver the socket cannot
    /// confirm yet: the batch stays owned by the socket.
    fn await_outcome(
        &self,
        shared: &Shared,
        target: &BatchTarget<'_>,
        session: &str,
        msg_id: &str,
        mut watch: Option<Watch>,
    ) -> Result<relay_core::receipts::DeliveryEvidence, SocketError> {
        let deadline = Instant::now() + self.config.ack_wait;
        let mut step = POLL_START;
        loop {
            if let Some(receipt) = take_receipt(shared, msg_id) {
                // `None`: delivered, so the transcript is next.
                if let Some(outcome) = self.verdict(target, session, msg_id, receipt.verdict) {
                    return outcome;
                }
            }
            // Created after the post: the transcript came into being since, so all of it is new.
            watch = watch.or_else(|| {
                transcript::find(&self.config.projects_dir, session).map(Watch::from_start)
            });
            match watch.as_mut().map(|w| w.look(msg_id)) {
                Some(Scan {
                    found: TranscriptMatch::Acked,
                    ..
                }) => {
                    let mut state = self.lock();
                    if let Some(p) = state.pending.remove(msg_id) {
                        state.drift.acknowledged(&p.version);
                    }
                    state.held.remove(target.lead);
                    return Ok(relay_core::receipts::DeliveryEvidence::SocketConfirmed);
                }
                Some(Scan {
                    found: TranscriptMatch::ShapeUnrecognised,
                    line_type,
                }) => {
                    // Our fresh id is in the transcript, so Claude Code received the message;
                    // the shape it recorded it in is not one this build knows. Acknowledge it as
                    // received but unconfirmed: no redelivery loop.
                    let mut state = self.lock();
                    if let Some(p) = state.pending.remove(msg_id) {
                        state.drift.count(
                            Some(&p.version),
                            DriftKind::TranscriptShapeUnrecognised,
                            &LineShape {
                                line_type,
                                action: None,
                            },
                        );
                    }
                    state.held.remove(target.lead);
                    return Ok(relay_core::receipts::DeliveryEvidence::SocketUnconfirmed);
                }
                Some(Scan {
                    found: TranscriptMatch::Absent,
                    ..
                })
                | None => {}
            }
            let now = Instant::now();
            if now >= deadline {
                let mut state = self.lock();
                let delivered = state.pending.get_mut(msg_id).is_some_and(|p| {
                    p.no_transcript = watch.is_none();
                    p.watch = watch.take();
                    p.delivered_at.is_some()
                });
                if delivered {
                    // Claude Code said delivered: the transcript is waited for, on the
                    // pending entry, until the grace ends.
                    return Err(SocketError::Pending(
                        "Claude Code reported the message delivered; its transcript does not \
                         show it yet"
                            .to_owned(),
                    ));
                }
                let seen = if state.pending.get(msg_id).is_some_and(|p| p.watch.is_some()) {
                    "its transcript does not show the message yet"
                } else {
                    "its transcript cannot be found"
                };
                return Err(SocketError::Pending(format!(
                    "socket_pending: the socket took the line and {seen}; retained in flight \
                     until consumption is confirmed"
                )));
            }
            let guard = shared.queue();
            let _ = shared
                .arrived
                .wait_timeout(guard, step.min(deadline - now))
                .unwrap_or_else(PoisonError::into_inner);
            step = (step * 2).min(POLL_MAX);
        }
    }

    /// What a receipt about the message being waited on means for the delivery:
    /// `Some(outcome)` ends it, `None` keeps waiting (for the transcript).
    fn verdict(
        &self,
        target: &BatchTarget<'_>,
        session: &str,
        msg_id: &str,
        verdict: Verdict,
    ) -> Option<Result<relay_core::receipts::DeliveryEvidence, SocketError>> {
        let mut state = self.lock();
        match verdict {
            Verdict::Held => {
                state.held.insert(
                    target.lead.to_owned(),
                    Held {
                        session: session.to_owned(),
                        since: Instant::now(),
                    },
                );
                if let Some(p) = state.pending.get_mut(msg_id) {
                    if p.awaiting_consumption {
                        p.held_since = Some(Instant::now());
                    }
                    p.awaiting_consumption = false;
                }
                Some(Err(SocketError::Held(
                    "Claude Code holds the message for approval (bypass mode)".to_owned(),
                )))
            }
            Verdict::Delivered => {
                if let Some(p) = state.pending.get_mut(msg_id) {
                    p.delivered_at.get_or_insert_with(Instant::now);
                    p.held_since.get_or_insert_with(Instant::now);
                }
                state.held.remove(target.lead);
                None
            }
            Verdict::Denied => {
                // The caller dead-letters the batch; the resolution is kept until the
                // write is confirmed by the next settlement (which finds it done).
                state.held.remove(target.lead);
                if let Some(p) = state.pending.get_mut(msg_id) {
                    p.resolution = Some(Resolution {
                        action: SettleAction::DeadLetter,
                        why: "denied by the receiver's user".to_owned(),
                        notice: None,
                        reason: Some("denied"),
                    });
                }
                Some(Err(SocketError::Denied(
                    "the receiver's user denied the message".to_owned(),
                )))
            }
            Verdict::Refused => {
                state.pending.remove(msg_id);
                Some(Err(SocketError::NotSent(
                    "Claude Code refuses cross-session messages there".to_owned(),
                )))
            }
            Verdict::Dropped => {
                state.pending.remove(msg_id);
                Some(Err(SocketError::NotSent(
                    "Claude Code dropped the message".to_owned(),
                )))
            }
            Verdict::HoldExpired => {
                state.pending.remove(msg_id);
                state.held.remove(target.lead);
                Some(Err(SocketError::Deferred(
                    "the hold on the message timed out unapproved".to_owned(),
                )))
            }
            Verdict::Duplicate => Some(Err(SocketError::Ambiguous(
                "Claude Code dropped it as a duplicate of an earlier copy".to_owned(),
            ))),
            Verdict::Expired => Some(Err(SocketError::Ambiguous(
                "Claude Code reports the message expired".to_owned(),
            ))),
            Verdict::Unknown => {
                let version = state.pending.get(msg_id).map(|p| p.version.clone());
                state.drift.count(
                    version.as_deref(),
                    DriftKind::UnknownStatusReceipt,
                    &LineShape::receipt(),
                );
                state.notes.insert(
                    target.lead.to_owned(),
                    "Claude Code sent a receipt status this watcher does not know".to_owned(),
                );
                Some(Err(SocketError::Ambiguous(
                    "Claude Code sent a receipt this watcher does not know".to_owned(),
                )))
            }
        }
    }

    /// Records that the watcher dead-lettered `batch` of `lead`, and why. A dead letter
    /// is a bare message, so the reason lives here, where later notes do not overwrite it.
    fn note_dead_letter(&self, state: &mut State, lead: &str, batch: BatchId, reason: &str) {
        state.dead_notes.push_back(DeadLetterNote {
            lead: lead.to_owned(),
            batch: batch.get(),
            reason: reason.to_owned(),
            at_ms: now_ms(),
        });
        state.prune_dead_notes(self.config.dead_note_age);
    }

    /// The notifications waiting to be shown, taken once.
    pub fn alerts(&self) -> Vec<(String, String)> {
        std::mem::take(&mut self.lock().alerts)
    }

    /// The busy flag of the probe of a listener at the reply socket's name, while the
    /// socket is unbound.
    #[cfg(test)]
    pub(crate) fn probe_flag(&self) -> Option<Arc<AtomicBool>> {
        match &self.lock().reply {
            ReplyState::Unbound { probe, .. } => Some(Arc::clone(probe)),
            ReplyState::Bound(_) => None,
        }
    }

    /// Tells the transport what became of a settlement it returned. The entry it is
    /// about is forgotten only when the write succeeded (or the batch is gone); a failed
    /// write is retried by the next settlement, a bounded number of times.
    pub fn applied(&self, settlement: &Settlement, result: &Result<usize, String>) {
        let mut state = self.lock();
        let found = state
            .pending
            .iter()
            .find(|(_, p)| p.lead == settlement.lead && p.batch == settlement.batch)
            .map(|(id, _)| id.clone());
        let Some(id) = found else {
            return;
        };
        match result {
            Ok(moved) => {
                if matches!(settlement.action, SettleAction::Renew(_)) {
                    if *moved == 0
                        && state
                            .pending
                            .get(&id)
                            .is_some_and(|p| p.resolution.is_none())
                    {
                        // No longer in flight (acknowledged or reaped): stop renewing it.
                        state.pending.remove(&id);
                    }
                } else {
                    state
                        .failed_notes
                        .remove(&(settlement.lead.clone(), settlement.batch.get()));
                    if let Some(reason) = state
                        .pending
                        .remove(&id)
                        .and_then(|p| p.resolution)
                        .and_then(|r| r.reason)
                    {
                        self.note_dead_letter(
                            &mut state,
                            &settlement.lead,
                            settlement.batch,
                            reason,
                        );
                    }
                }
                if !state.pending.values().any(|p| p.lead == settlement.lead)
                    && state
                        .notes
                        .get(&settlement.lead)
                        .is_some_and(|n| n.starts_with("socket_pending:"))
                {
                    state.notes.remove(&settlement.lead);
                }
            }
            Err(why) => {
                if matches!(settlement.action, SettleAction::Renew(_)) {
                    return;
                }
                let backoff_start = self.config.settle_backoff;
                let mut alert = None;
                if let Some(p) = state.pending.get_mut(&id) {
                    p.attempts += 1;
                    // Never given up on: kept, renewed, and tried again after a growing wait.
                    let doublings = p.attempts.saturating_sub(1).min(16);
                    let wait = backoff_start
                        .saturating_mul(1_u32 << doublings)
                        .min(SETTLE_BACKOFF_MAX);
                    p.next_try = Some(Instant::now() + wait);
                    if p.attempts == 1 {
                        eprintln!(
                            "relay-watcher: {}: settling batch {} ({:?}) failed: {why}; kept, \
                             renewed and retried",
                            settlement.lead,
                            settlement.batch.get(),
                            settlement.action
                        );
                    }
                    if p.attempts >= SETTLE_ALERT_AFTER && !p.alerted {
                        p.alerted = true;
                        alert = Some(sanitise_line(&format!(
                            "settlement_failed: batch {} ({:?}) cannot be written to the bus ({why})",
                            settlement.batch.get(),
                            settlement.action
                        )));
                    }
                }
                if let Some(note) = alert {
                    state.alerts.push((
                        format!("ix-relay: a decision about {}'s mail cannot be written", settlement.lead),
                        format!(
                            "{note}. The batch is kept in flight and its lease renewed, and the write \
                             is retried; nothing is posted again meanwhile."
                        ),
                    ));
                    state
                        .failed_notes
                        .insert((settlement.lead.clone(), settlement.batch.get()), note);
                }
            }
        }
        self.publish(&mut state);
    }

    /// The pending posts whose receiving process no longer exists. Each is looked at
    /// once per [`SocketConfig::liveness_every`], one look per process, with the state
    /// unlocked: a look can fork `ps`.
    #[implements("FR-044-AC-22")]
    fn gone_receivers(&self) -> HashSet<String> {
        let every = self.config.liveness_every;
        let due: Vec<(String, (u32, String), String)> = self
            .lock()
            .pending
            .iter_mut()
            .filter(|(_, p)| p.resolution.is_none() && p.delivered_at.is_none())
            .filter_map(|(id, p)| {
                if p.looked_at.is_some_and(|at| at.elapsed() < every) {
                    return None;
                }
                let process = p.process.clone()?;
                p.looked_at = Some(Instant::now());
                Some((id.clone(), process, p.session.clone()))
            })
            .collect();
        let mut seen: HashMap<(u32, String, String), bool> = HashMap::new();
        due.into_iter()
            .filter(|(_, process, session)| {
                let sessions_dir = &self.config.sessions_dir;
                *seen
                    .entry((process.0, process.1.clone(), session.clone()))
                    .or_insert_with(|| {
                        self.procs.gone(process.0, &process.1)
                            || session::session_changed(
                                sessions_dir,
                                session,
                                process.0,
                                &process.1,
                            )
                    })
            })
            .map(|(id, _, _)| id)
            .collect()
    }

    /// Whether any send to `lead` is still unsettled.
    pub fn open(&self, lead: &str) -> bool {
        self.lock().pending.values().any(|p| p.lead == lead)
    }

    /// Starts a tick: routes every receipt that arrived since the last call to the
    /// batch it is about, decides what is to be done with each open send, and returns
    /// what the caller must now do. Every send with a decision is returned again on
    /// each tick until [`SocketDeliverer::applied`] reports the write done, and every
    /// held batch has its lease renewed on each.
    #[implements("FR-044-AC-5", "FR-044-AC-22")]
    pub fn settle(&self) -> Vec<Settlement> {
        let started = Instant::now();
        let mut out = Vec::new();
        let shared = {
            let mut state = self.lock();
            state.tick_spent = Duration::ZERO;
            self.ensure_bound(&mut state);
            match &state.reply {
                ReplyState::Bound(reply) => Some(Arc::clone(&reply.shared)),
                ReplyState::Unbound { .. } => None,
            }
        };
        let receipts: Vec<Receipt> = shared
            .map(|s| s.queue().drain(..).collect())
            .unwrap_or_default();
        // The posts whose receiver exited, looked at with the state unlocked.
        let gone = self.gone_receivers();
        let mut state = self.lock();
        state.prune_dead_notes(self.config.dead_note_age);
        state.pending.retain(|_, p| {
            p.at.elapsed() < PENDING_FOR || p.held_since.is_some() || p.resolution.is_some()
        });
        for receipt in receipts {
            let ids: Vec<String> = state
                .pending
                .keys()
                .filter(|id| receipt.concerns(id))
                .cloned()
                .collect();
            for id in ids {
                self.apply_receipt(&mut state, &id, receipt.verdict);
            }
        }
        // Rotating transcript checks over the sends still undecided, oldest first.
        let mut ids: Vec<(Instant, String)> = state
            .pending
            .iter()
            .filter(|(_, p)| p.resolution.is_none())
            .map(|(id, p)| (p.at, id.clone()))
            .collect();
        ids.sort();
        let total = ids.len();
        let start = if total == 0 {
            0
        } else {
            state.settle_cursor % total
        };
        let picked: Vec<String> = ids
            .into_iter()
            .map(|(_, id)| id)
            .cycle()
            .skip(start)
            .take(TRANSCRIPT_CHECKS_PER_SETTLE.min(total))
            .collect();
        state.settle_cursor = state
            .settle_cursor
            .wrapping_add(TRANSCRIPT_CHECKS_PER_SETTLE);
        // The sends a decision is about to be made on: their transcripts are read to the
        // end first, so that silence is never decided on a part of the file.
        let deciding: HashSet<String> = state
            .pending
            .iter()
            .filter(|(id, p)| p.resolution.is_none() && gone.contains(*id))
            .map(|(id, _)| id.clone())
            .collect();
        let mut checks = picked;
        let extra: Vec<String> = deciding
            .iter()
            .filter(|id| !checks.contains(id))
            .cloned()
            .collect();
        checks.extend(extra);
        let projects = self.config.projects_dir.clone();
        let mut shape_seen: Vec<(String, String, Option<String>)> = Vec::new();
        let mut acked: Vec<String> = Vec::new();
        for id in checks {
            let Some(p) = state.pending.get_mut(&id) else {
                continue;
            };
            let full = deciding.contains(&id);
            let scan =
                watch_of(&projects, p).map(|w| if full { w.catch_up(&id) } else { w.look(&id) });
            match scan {
                Some(Scan {
                    found: TranscriptMatch::Acked,
                    ..
                }) => {
                    p.resolution = Some(Resolution {
                        action: SettleAction::Ack,
                        why: "the transcript shows the message".to_owned(),
                        notice: None,
                        reason: None,
                    });
                    acked.push(p.version.clone());
                }
                // The id is in the transcript: received, in a shape not known. Acknowledged
                // like `delivered_unconfirmed`, with a drift note; never left to redeliver.
                Some(Scan {
                    found: TranscriptMatch::ShapeUnrecognised,
                    line_type,
                }) => {
                    p.resolution = Some(Resolution {
                        action: SettleAction::AckUnconfirmed,
                        why: "transcript_shape_unrecognised: the transcript names the message \
                              without a structured origin.msg_id; acknowledged as received"
                            .to_owned(),
                        notice: None,
                        reason: None,
                    });
                    shape_seen.push((p.lead.clone(), p.version.clone(), line_type));
                }
                Some(Scan {
                    found: TranscriptMatch::Absent,
                    ..
                })
                | None => {}
            }
        }
        for version in acked {
            state.drift.acknowledged(&version);
        }
        for (lead, version, line_type) in shape_seen {
            state.drift.count(
                Some(&version),
                DriftKind::TranscriptShapeUnrecognised,
                &LineShape {
                    line_type,
                    action: None,
                },
            );
            state.notes.insert(
                lead,
                "transcript_shape_unrecognised: the transcript names a message without a \
                 structured origin.msg_id; the batch was acknowledged as received but unconfirmed"
                    .to_owned(),
            );
        }
        // Decisions by time and by the receiver: an approved message whose transcript line
        // never shows up is acknowledged after the grace (Claude Code itself said
        // delivered); a post whose receiver exited without recording it goes back to the
        // inbox. An unanswered approval hold remains in flight while its receiver is live.
        let grace = self.config.delivered_grace;
        let mut unconfirmed: Vec<(String, String)> = Vec::new();
        let mut requeued: Vec<(String, String)> = Vec::new();
        let mut unconsumed: Vec<(String, u64)> = Vec::new();
        for (id, p) in state
            .pending
            .iter_mut()
            .filter(|(_, p)| p.resolution.is_none())
        {
            let long_held = p
                .held_since
                .is_some_and(|s| s.elapsed() >= self.config.long_held_notice_after);
            if p.delivered_at.is_some_and(|at| at.elapsed() >= grace) {
                unconfirmed.push((p.lead.clone(), p.version.clone()));
                p.resolution = Some(Resolution {
                    action: SettleAction::AckUnconfirmed,
                    why: "delivered_unconfirmed: Claude Code reported it delivered; the \
                          transcript never showed it"
                        .to_owned(),
                    notice: None,
                    reason: None,
                });
            } else if p.delivered_at.is_none() && gone.contains(id) {
                requeued.push((p.lead.clone(), p.session.clone()));
                p.resolution = Some(Resolution {
                    action: SettleAction::Redeliver,
                    why: "receiver_gone: the process the message was posted to exited and its \
                          transcript does not show the message"
                        .to_owned(),
                    notice: None,
                    reason: None,
                });
            } else if long_held && !p.told_unconsumed {
                p.told_unconsumed = true;
                unconsumed.push((p.lead.clone(), p.batch.get()));
            }
        }
        for (lead, session) in requeued {
            state.held.remove(&lead);
            // A new process of the session never saw the body: it is not a duplicate.
            state.sent.retain(|(to, _), _| *to != session);
        }
        for (lead, batch) in unconsumed {
            state.alerts.push((
                format!("ix-relay: {lead} has not read a message"),
                format!(
                    "Batch {batch} was posted to its inbox socket and its transcript still does \
                     not show it (an open dialog, a long tool call, or another \
                     CLAUDE_CONFIG_DIR). It is kept in flight and not posted again; if that \
                     process exits without reading it, it is queued again."
                ),
            ));
        }
        for (lead, version) in unconfirmed {
            // Claude Code itself reported the message delivered.
            state.drift.acknowledged(&version);
            state.notes.insert(
                lead,
                "delivered_unconfirmed: Claude Code reported a held message delivered but its \
                 transcript never showed it (another CLAUDE_CONFIG_DIR?); the batch was acknowledged"
                    .to_owned(),
            );
        }
        for p in state.pending.values() {
            // Renewed while held, and while a decision about it cannot be written.
            if p.held_since.is_some() || (p.resolution.is_some() && p.attempts > 0) {
                out.push(Settlement {
                    lead: p.lead.clone(),
                    batch: p.batch,
                    action: SettleAction::Renew(HELD_RENEW_LEASE),
                    why: "socket delivery awaits consumption or approval".to_owned(),
                    notice: None,
                    dead_letter_reason: None,
                    route_claims: p.route_claims.clone(),
                    route_state: None,
                    late_proof_observed: false,
                });
            }
            let due = p.next_try.is_none_or(|t| Instant::now() >= t);
            if let Some(r) = p.resolution.as_ref().filter(|_| due) {
                out.push(Settlement {
                    lead: p.lead.clone(),
                    batch: p.batch,
                    action: r.action,
                    why: r.why.clone(),
                    notice: r.notice.clone(),
                    dead_letter_reason: match r.reason {
                        Some("denied") => {
                            Some(relay_core::receipts::DeadLetterReason::ReceiverDenied)
                        }
                        Some("hold_expired") => {
                            Some(relay_core::receipts::DeadLetterReason::ApprovalUnanswered)
                        }
                        _ => None,
                    },
                    route_claims: p.route_claims.clone(),
                    route_state: match r.action {
                        SettleAction::Ack => Some(relay_core::route::RouteAttemptState::Consumed),
                        SettleAction::AckUnconfirmed => None,
                        SettleAction::DeadLetter if r.reason == Some("denied") => {
                            Some(relay_core::route::RouteAttemptState::Denied)
                        }
                        SettleAction::Requeue | SettleAction::Redeliver => {
                            Some(relay_core::route::RouteAttemptState::NotSent)
                        }
                        _ => None,
                    },
                    late_proof_observed: false,
                });
            }
        }
        // Explicitly requeued batches are LPUSHed one at a time. Applying newer batch ids
        // first leaves the oldest batch at the front, preserving mail order for a receiver
        // whose process ended with several sends in flight.
        out.sort_by_key(|settlement| std::cmp::Reverse(settlement.batch.get()));
        // The checks above count against the tick's budget.
        state.tick_spent = started.elapsed();
        if !out.is_empty() || !state.pending.is_empty() {
            self.publish(&mut state);
        }
        out
    }

    /// What a late receipt decides for the send it names.
    fn apply_receipt(&self, state: &mut State, id: &str, verdict: Verdict) {
        let Some(p) = state.pending.get(id) else {
            return;
        };
        let (lead, session) = (p.lead.clone(), p.session.clone());
        let resolve = |state: &mut State, action, why: &str, reason| {
            if let Some(p) = state.pending.get_mut(id) {
                p.resolution = Some(Resolution {
                    action,
                    why: why.to_owned(),
                    notice: None,
                    reason,
                });
            }
        };
        match verdict {
            Verdict::Held => {
                state.held.insert(
                    lead,
                    Held {
                        session,
                        since: Instant::now(),
                    },
                );
                if let Some(p) = state.pending.get_mut(id) {
                    if p.awaiting_consumption {
                        p.held_since = Some(Instant::now());
                    }
                    p.awaiting_consumption = false;
                }
            }
            Verdict::Delivered => {
                // Approved: the hold is over; the transcript will show it, and the
                // batch's lease is renewed until it does (or the grace ends).
                if let Some(p) = state.pending.get_mut(id) {
                    p.delivered_at.get_or_insert_with(Instant::now);
                    p.held_since.get_or_insert_with(Instant::now);
                }
                state.held.remove(&lead);
            }
            Verdict::Denied => {
                state.held.remove(&lead);
                state.notes.insert(
                    lead,
                    "the receiver's user denied a held message; it was dead-lettered as denied"
                        .to_owned(),
                );
                resolve(
                    state,
                    SettleAction::DeadLetter,
                    "denied by the receiver's user",
                    Some("denied"),
                );
            }
            Verdict::Refused | Verdict::Dropped => {
                resolve(
                    state,
                    SettleAction::Requeue,
                    "a late receipt says it was refused or dropped",
                    None,
                );
            }
            Verdict::HoldExpired => {
                state.held.remove(&lead);
                resolve(
                    state,
                    SettleAction::Requeue,
                    "the hold timed out unapproved",
                    None,
                );
            }
            Verdict::Duplicate | Verdict::Expired => {
                state.notes.insert(
                    lead,
                    "a late receipt says the message expired or was a duplicate; it may or may \
                     not have been delivered"
                        .to_owned(),
                );
            }
            Verdict::Unknown => {
                let version = state.pending.get(id).map(|p| p.version.clone());
                state.drift.count(
                    version.as_deref(),
                    DriftKind::UnknownStatusReceipt,
                    &LineShape::receipt(),
                );
                state.notes.insert(
                    lead,
                    "Claude Code sent a receipt status this watcher does not know".to_owned(),
                );
            }
        }
    }

    /// Writes this watcher's status file, the one `doctor` reads. A failure is
    /// not a delivery failure.
    fn publish(&self, state: &mut State) {
        let Some(dir) = &self.config.status_dir else {
            return;
        };
        let path = socket_status::path_for(dir, std::process::id());
        let mut notes: Vec<String> = state
            .notes
            .iter()
            .map(|(l, n)| format!("{l}: {n}"))
            .chain(
                state
                    .failed_notes
                    .iter()
                    .map(|((l, _), n)| format!("{l}: {n}")),
            )
            .collect();
        notes.extend(
            state
                .pending
                .values()
                .filter(|p| p.resolution.is_none())
                .filter_map(|p| {
                    let (lead, batch) = (&p.lead, p.batch.get());
                    if p.told_unconsumed {
                        Some(format!(
                            "{lead}: socket_unconsumed: batch {batch} was posted long ago and its \
                             transcript does not show it; kept in flight, not posted again"
                        ))
                    } else if p.no_transcript && p.awaiting_consumption {
                        Some(format!(
                            "{lead}: socket_no_transcript: batch {batch} was posted and the lead's \
                             transcript cannot be found, so consumption cannot be confirmed"
                        ))
                    } else {
                        None
                    }
                }),
        );
        let reply_socket = match &state.reply {
            ReplyState::Bound(reply) => Some(reply.path.display().to_string()),
            ReplyState::Unbound { why, .. } => {
                notes.push(format!(
                    "reply socket not bound, Claude Code mail waits until it binds: {why}"
                ));
                None
            }
        };
        let mut held: Vec<String> = state.held.keys().cloned().collect();
        held.sort();
        let now = now_ms();
        let held_batches = state
            .pending
            .values()
            .filter_map(|p| {
                let since = p.held_since?;
                Some(HeldBatch {
                    lead: p.lead.clone(),
                    batch: p.batch.get(),
                    msg_id: p.msg_id.clone(),
                    session: p.session.clone(),
                    since_ms: ms_ago(now, since),
                    delivered_since_ms: p.delivered_at.map(|d| ms_ago(now, d)),
                    awaiting_consumption: p.awaiting_consumption,
                    pid: p.process.as_ref().map(|(pid, _)| *pid),
                    proc_start: p.process.as_ref().map(|(_, started)| started.clone()),
                    transcript_from: p.from,
                    route_claims: p.route_claims.clone(),
                })
            })
            .collect();
        let status = SocketStatus {
            codex: None,
            pid: std::process::id(),
            start_time: self.procs.start_time(std::process::id()),
            updated_at_ms: now,
            reply_socket,
            leads: state.leads.values().map(|l| l.socket.clone()).collect(),
            held,
            held_batches,
            owed: state
                .pending
                .values()
                .filter_map(|p| {
                    let r = p.resolution.as_ref()?;
                    Some(OwedSettlement {
                        lead: p.lead.clone(),
                        batch: p.batch.get(),
                        action: match r.action {
                            SettleAction::Ack => "ack",
                            SettleAction::AckUnconfirmed => "ack_unconfirmed",
                            SettleAction::AckQueued => "ack_queued",
                            SettleAction::AckPrompt
                            | SettleAction::AckCodexTurn(_)
                            | SettleAction::RecordFleetAcceptance(_)
                            | SettleAction::ReleaseFleet(_)
                            | SettleAction::ObserveLateProof => return None,
                            SettleAction::Requeue => "requeue",
                            SettleAction::Redeliver => "redeliver",
                            SettleAction::DeadLetter => "dead_letter",
                            SettleAction::Renew(_) => return None,
                        }
                        .to_owned(),
                        reason: r.reason.map(str::to_owned),
                        since_ms: ms_ago(now, p.at),
                        route_claims: p.route_claims.clone(),
                    })
                })
                .collect(),
            dead_lettered: state.dead_notes.iter().cloned().collect(),
            versions: state.drift.snapshot(),
            notes,
            unavailable: None,
        };
        match status.write(&path) {
            Ok(()) => state.status_failing = false,
            Err(e) => {
                // Once per episode: delivery goes on, but what a restart needs (held batches,
                // owed decisions) is not saved, and the operator is told so.
                if !state.status_failing {
                    state.status_failing = true;
                    eprintln!("relay-watcher: cannot write {}: {e}", path.display());
                    state.alerts.push((
                        "ix-relay: the socket status directory is not usable".to_owned(),
                        format!(
                            "socket status directory untrusted or unwritable ({e}): held batches \
                             and owed decisions will not survive a restart. Delivery goes on."
                        ),
                    ));
                }
            }
        }
    }
}

impl Drop for SocketDeliverer {
    /// A clean exit removes the status file, unless a batch held behind a prompt, or a decision
    /// still owed a write, must survive it: that stays for the next watcher to adopt and then remove. The
    /// dead-letter reasons alone do not keep it (they age out instead).
    fn drop(&mut self) {
        let Some(dir) = &self.config.status_dir else {
            return;
        };
        let state = self.state.get_mut().unwrap_or_else(PoisonError::into_inner);
        let keeps = state
            .pending
            .values()
            .any(|p| p.held_since.is_some() || p.resolution.is_some());
        if !keeps {
            let _ = fs::remove_file(socket_status::path_for(dir, std::process::id()));
        }
    }
}

/// Removes the first queued receipt about `msg_id`, if any.
fn take_receipt(shared: &Shared, msg_id: &str) -> Option<Receipt> {
    let mut queue = shared.queue();
    let at = queue.iter().position(|r| r.concerns(msg_id))?;
    queue.remove(at)
}

/// `now` minus how long ago `at` was, in Unix milliseconds (saturating).
fn ms_ago(now: i64, at: Instant) -> i64 {
    now.saturating_sub(i64::try_from(at.elapsed().as_millis()).unwrap_or(i64::MAX))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn hash_of(content: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    content.hash(&mut hasher);
    hasher.finish()
}

/// A random version 4 UUID: Claude Code records a message's id in the transcript
/// only when it is one.
fn new_msg_id() -> io::Result<String> {
    let mut b = [0_u8; 16];
    fs::File::open("/dev/urandom")?.read_exact(&mut b)?;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let hex: Vec<String> = b.iter().map(|x| format!("{x:02x}")).collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        hex[0..4].concat(),
        hex[4..6].concat(),
        hex[6..8].concat(),
        hex[8..10].concat(),
        hex[10..16].concat()
    ))
}

/// Connects to `path`, giving up after `timeout`, with at most one helper thread
/// per socket: while `busy` is set, an earlier connect to it is still blocked
/// and no other is started.
pub(super) fn connect_bounded(
    busy: &Arc<AtomicBool>,
    path: &Path,
    timeout: Duration,
) -> io::Result<UnixStream> {
    let path = path.to_path_buf();
    run_within(busy, move || UnixStream::connect(path), timeout)
}

/// Writes all of `bytes` within `total`: one deadline for the whole line. The socket's
/// write timeout restarts for every wait inside one `write` call, so a receiver that reads
/// a little every few seconds could stretch a blocking write far past it; the stream is
/// made non-blocking instead, and the loop itself keeps the deadline.
pub(super) fn write_within(
    stream: &mut UnixStream,
    bytes: &[u8],
    total: Duration,
) -> io::Result<()> {
    /// How long to wait before trying again when the socket's buffer is full.
    const RETRY: Duration = Duration::from_millis(2);
    let deadline = Instant::now() + total;
    stream.set_nonblocking(true)?;
    let mut written = 0;
    while written < bytes.len() {
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the write deadline passed",
            ));
        }
        match stream.write(&bytes[written..]) {
            Ok(0) => return Err(io::Error::from(io::ErrorKind::WriteZero)),
            Ok(n) => written += n,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => thread::sleep(RETRY),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Runs `connect` on its own thread and waits `timeout` for its stream.
///
/// `UnixStream::connect` has no timeout, and blocks without end when a session
/// has stopped accepting and filled its socket's backlog. The thread only
/// connects and hands the stream over: if the caller has given up it drops the
/// stream unwritten, so a timeout means nothing was sent. `busy` is set while the
/// thread lives, so a wedged socket costs one blocked thread, not one per try.
pub(super) fn run_within(
    busy: &Arc<AtomicBool>,
    connect: impl FnOnce() -> io::Result<UnixStream> + Send + 'static,
    timeout: Duration,
) -> io::Result<UnixStream> {
    if busy.swap(true, Ordering::AcqRel) {
        return Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "an earlier connect to this socket is still blocked",
        ));
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let flag = Arc::clone(busy);
    thread::spawn(move || {
        let result = connect();
        flag.store(false, Ordering::Release);
        // The receiver is gone when the caller timed out: the stream is dropped.
        let _ = tx.send(result);
    });
    rx.recv_timeout(timeout)
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "the connect timed out"))?
}

/// Binds the reply socket at `<socket_dir>/<pid>.sock` (0600) and starts the
/// thread that reads it.
///
/// An existing `<pid>.sock` is removed only when it is a socket nothing answers
/// on: a live listener there (a session in a sibling pid namespace that shares
/// this directory can hold the same pid) is a collision and is not touched.
fn bind_reply(
    socket_dir: &Path,
    probe_busy: &Arc<AtomicBool>,
    drift: &Arc<Drift>,
) -> Result<Reply, String> {
    let path = socket_dir.join(format!("{}.sock", std::process::id()));
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.file_type().is_socket() => {
            let probe = run_within(
                probe_busy,
                {
                    let path = path.clone();
                    move || UnixStream::connect(path)
                },
                PROBE_TIMEOUT,
            );
            if probe_is_live(&probe) {
                return Err(format!(
                    "{} is held by a live listener (a session in another pid namespace?)",
                    path.display()
                ));
            }
            let _ = fs::remove_file(&path);
        }
        Ok(_) => return Err(format!("{} exists and is not a socket", path.display())),
        Err(_) => {}
    }
    let listener = UnixListener::bind(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let ready = fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
        .and_then(|()| listener.set_nonblocking(true));
    if let Err(e) = ready {
        let _ = fs::remove_file(&path);
        return Err(format!("{}: {e}", path.display()));
    }
    let shared = Arc::new(Shared::new(Arc::clone(drift)));
    let thread = {
        let shared = Arc::clone(&shared);
        thread::spawn(move || receive(&listener, &shared))
    };
    Ok(Reply {
        path,
        shared,
        thread: Some(thread),
    })
}

/// Whether a probe connect shows something listening: it connected, or it timed
/// out (a full backlog is a live listener). Refused or not found is stale.
fn probe_is_live(probe: &io::Result<UnixStream>) -> bool {
    match probe {
        Ok(_) => true,
        Err(e) => !matches!(
            e.kind(),
            io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound
        ),
    }
}

/// The receipt thread: reads one line from each connection to the reply socket
/// and queues the receipts, until told to stop. A connection that sends nothing (a
/// liveness check) or junk queues nothing.
fn receive(listener: &UnixListener, shared: &Shared) {
    while !shared.stop.load(Ordering::Relaxed) {
        let Ok((conn, _)) = listener.accept() else {
            thread::sleep(RECEIVER_IDLE);
            continue;
        };
        // On macOS accepted sockets inherit O_NONBLOCK; the bounded read
        // below needs blocking mode for SO_RCVTIMEO to take effect.
        if conn.set_nonblocking(false).is_err() {
            continue;
        }
        if conn.set_read_timeout(Some(RECEIPT_READ_TIMEOUT)).is_err() {
            // macOS may reject SO_RCVTIMEO when the sender already closed.
            // Drain queued bytes without ever blocking in that case.
            if conn.set_nonblocking(true).is_err() {
                continue;
            }
        }
        // Bytes, not a `String`: a line that is not UTF-8 is drift to count, not a read
        // error to skip past.
        let mut line = Vec::new();
        if BufReader::new(conn.take(MAX_RECEIPT_BYTES))
            .read_until(b'\n', &mut line)
            .is_err()
        {
            continue;
        }
        match parse_control_line(&String::from_utf8_lossy(&line)) {
            ControlLine::Receipt(receipt) => {
                let mut queue = shared.queue();
                if queue.len() >= MAX_QUEUED_RECEIPTS {
                    queue.pop_front();
                }
                queue.push_back(receipt);
                drop(queue);
                shared.arrived.notify_all();
            }
            ControlLine::KnownIgnored(_) => {}
            ControlLine::Unrecognised { .. } => shared.drift.count(
                None,
                DriftKind::UnrecognisedLine,
                &line_shape(&String::from_utf8_lossy(&line)),
            ),
            ControlLine::NotJson => {
                shared
                    .drift
                    .count(None, DriftKind::NotJsonLine, &LineShape::default());
            }
        }
    }
}

/// What a dead watcher left that its successor takes over.
#[derive(Default)]
struct Adopted {
    held_batches: Vec<HeldBatch>,
    owed: Vec<OwedSettlement>,
    dead_lettered: Vec<DeadLetterNote>,
}

/// Whether the watcher that wrote `status` is gone: its pid has no process, or the
/// process there started at another time (the pid was reused).
fn watcher_is_gone(status: &SocketStatus, procs: &dyn Procs) -> bool {
    match (&status.start_time, procs.start_time(status.pid)) {
        (_, None) => true,
        (Some(then), Some(now)) => *then != now,
        // A status without a start time is judged by the pid alone.
        (None, Some(_)) => false,
    }
}

/// Removes what dead watchers left: for each status file of another watcher that is
/// gone, the reply socket it recorded (only when the name is that watcher's
/// `<pid>.sock` in this socket directory and it is a socket) and the file. Claude
/// Code's own sockets share the directory and are never touched. What the dead
/// watcher was holding is returned for this one to take over. A watcher killed
/// by SIGKILL leaves its socket until this runs at the next start.
fn remove_stale(config: &SocketConfig, procs: &dyn Procs) -> Adopted {
    let mut adopted = Adopted::default();
    let Some(dir) = config.status_dir.as_deref() else {
        return adopted;
    };
    for (file, read) in socket_status::read_all(dir) {
        let Ok(previous) = read else { continue };
        if previous.pid == std::process::id() || !watcher_is_gone(&previous, procs) {
            continue;
        }
        if let Some(path) = previous.reply_socket.as_ref().map(PathBuf::from) {
            let is_theirs = path.parent() == Some(config.socket_dir.as_path())
                && path
                    .file_name()
                    .is_some_and(|n| n == format!("{}.sock", previous.pid).as_str());
            let is_socket = fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_socket());
            if is_theirs && is_socket {
                let _ = fs::remove_file(&path);
            }
        }
        adopted.held_batches.extend(previous.held_batches);
        adopted.owed.extend(previous.owed);
        adopted.dead_lettered.extend(previous.dead_lettered);
        let _ = fs::remove_file(file);
    }
    adopted
}
