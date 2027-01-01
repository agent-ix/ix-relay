// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Agent-IX
//! `relay-watcher codex-queue`: shows and removes relay messages that wait
//! unread in this host's Codex queues.
//!
//! The daemon has no request that names the threads with queued input, so the
//! thread ids are read from its queue store, read-only. Every item is read and
//! removed through the daemon.

use std::{
    collections::HashMap,
    fmt, fs,
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};

use ix_trace_rs::implements;
use relay_core::text::sanitise_line;

use super::{
    MAX_FRAME_BYTES, QueuedSubmission, RowsResult, RpcError, ThreadParams, codex_home,
    control_socket, initialize, open, queue_delete, queued_at_ms, relay_text, rpc,
};

/// Rows per page: a full page of the longest relay batches stays inside the
/// adapter's frame limit.
const PAGE_ROWS: u32 = 20;
/// What a managed assignment's text starts with.
const ASSIGNMENT_PREFIX: &str = "ASSIGNMENT for lane ";
/// A relay item unread for this long, with no delivery record, is not read as live.
const LEFTOVER_LIMIT: Duration = Duration::from_secs(60 * 60);
/// Keeps every message deleted from a Codex queue, in the relay state directory.
const RECORD_FILE: &str = "codex-queue-pruned.jsonl";
/// The most characters of a message's first line that are printed.
const SHOWN_CHARS: usize = 140;

#[derive(clap::Args)]
pub(crate) struct Args {
    #[command(subcommand)]
    action: Action,
}

#[derive(clap::Subcommand)]
enum Action {
    /// Show every thread with queued input and the assignments queued on it.
    List,
    /// Delete queued relay messages that match any of the selectors.
    #[command(group = clap::ArgGroup::new("selector").required(true).multiple(true))]
    Prune {
        /// Select relay messages queued longer ago than this, such as 90m, 1h or 2d.
        #[arg(long, value_parser = parse_duration, group = "selector")]
        older_than: Option<Duration>,
        /// Select every queued assignment that a later one for the same lane
        /// follows on the same thread.
        #[arg(long, group = "selector")]
        superseded_assignments: bool,
        /// Print what would be deleted and delete nothing.
        #[arg(long)]
        dry_run: bool,
    },
}

/// Which queued relay messages a prune removes.
#[derive(Debug, Clone, Copy)]
struct Selectors {
    older_than: Option<Duration>,
    superseded: bool,
}

/// Why an item is selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Why {
    Age,
    Superseded,
    AgeAndSuperseded,
}

impl fmt::Display for Why {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Age => "old",
            Self::Superseded => "superseded",
            Self::AgeAndSuperseded => "old+superseded",
        })
    }
}

#[derive(Debug, thiserror::Error)]
enum AdminError {
    #[error("{0}")]
    Setup(String),
    #[error("cannot read the Codex queue store {path}: {source}")]
    Store {
        path: PathBuf,
        source: rusqlite::Error,
    },
    #[error("cannot connect to the Codex daemon: {0}")]
    Connect(#[from] super::CodexError),
    #[error("{0}")]
    Rpc(#[from] RpcError),
    #[error("cannot record a message before deleting it: {0}")]
    Record(io::Error),
    #[error("cannot print: {0}")]
    Print(#[from] io::Error),
}

/// One queued item and what the relay can tell about it.
struct Item {
    submission: QueuedSubmission,
    queued_at_ms: Option<i64>,
    /// First line of every relay message in the item; empty for other input.
    lines: Vec<String>,
}

impl Item {
    fn new(submission: QueuedSubmission) -> Self {
        let lines = relay_text(&submission)
            .map(relay_core::rendered_messages)
            .unwrap_or_default()
            .iter()
            .map(|message| message.first_line.to_owned())
            .collect();
        Self {
            queued_at_ms: queued_at_ms(&submission.id),
            lines,
            submission,
        }
    }

    fn is_relay(&self) -> bool {
        !self.lines.is_empty()
    }

    fn age_ms(&self, now_ms: i64) -> Option<i64> {
        self.queued_at_ms.map(|at| now_ms.saturating_sub(at).max(0))
    }

    fn shown(&self) -> String {
        self.lines.first().map_or_else(String::new, |line| {
            sanitise_line(line).chars().take(SHOWN_CHARS).collect()
        })
    }
}

/// The lane a relay message's first line assigns work to.
fn assigned_lane(line: &str) -> Option<&str> {
    let (lane, _) = line.strip_prefix(ASSIGNMENT_PREFIX)?.split_once(": ")?;
    (!lane.is_empty() && !lane.contains(char::is_whitespace)).then_some(lane)
}

/// Why each item of one thread, in queue order, is selected; `None` keeps it.
#[implements("FR-075-AC-12")]
fn select(items: &[Item], selectors: Selectors, now_ms: i64) -> Vec<Option<Why>> {
    // The newest assignment of each lane, by when it was queued; the later
    // place in the queue decides a tie.
    let mut newest: HashMap<&str, (Option<i64>, usize)> = HashMap::new();
    for (index, item) in items.iter().enumerate() {
        for lane in item.lines.iter().filter_map(|line| assigned_lane(line)) {
            let candidate = (item.queued_at_ms, index);
            newest
                .entry(lane)
                .and_modify(|best| *best = (*best).max(candidate))
                .or_insert(candidate);
        }
    }
    items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            if !item.is_relay() {
                return None;
            }
            let old = selectors.older_than.is_some_and(|limit| {
                item.age_ms(now_ms)
                    .is_some_and(|age| u128::try_from(age).is_ok_and(|age| age > limit.as_millis()))
            });
            let superseded = selectors.superseded
                && item.lines.iter().all(|line| {
                    assigned_lane(line)
                        .and_then(|lane| newest.get(lane))
                        .is_some_and(|(_, at)| *at != index)
                });
            match (old, superseded) {
                (true, true) => Some(Why::AgeAndSuperseded),
                (true, false) => Some(Why::Age),
                (false, true) => Some(Why::Superseded),
                (false, false) => None,
            }
        })
        .collect()
}

/// Accepts a whole number followed by `s`, `m`, `h` or `d`.
fn parse_duration(text: &str) -> Result<Duration, String> {
    let refused = || format!("{text:?} is not a duration such as 90m, 1h or 2d");
    let unit = match text.chars().last() {
        Some('s') => 1,
        Some('m') => 60,
        Some('h') => 3_600,
        Some('d') => 86_400,
        _ => return Err(refused()),
    };
    let count = text.get(..text.len() - 1).ok_or_else(refused)?;
    count
        .parse::<u64>()
        .ok()
        .and_then(|count| count.checked_mul(unit))
        .map(Duration::from_secs)
        .ok_or_else(refused)
}

fn age_text(age_ms: Option<i64>) -> String {
    let Some(minutes) = age_ms.map(|ms| ms / 60_000) else {
        return "unknown".to_owned();
    };
    if minutes < 60 {
        format!("{minutes}m")
    } else {
        format!("{}h{:02}m", minutes / 60, minutes % 60)
    }
}

/// The newest `queue_<n>.sqlite` of a Codex home; `None` when it has none.
fn queue_store(home: &Path) -> Result<Option<PathBuf>, AdminError> {
    let entries = fs::read_dir(home)
        .map_err(|error| AdminError::Setup(format!("cannot read {}: {error}", home.display())))?;
    Ok(entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name();
            let version = name
                .to_str()?
                .strip_prefix("queue_")?
                .strip_suffix(".sqlite")?
                .parse::<u32>()
                .ok()?;
            Some((version, entry.path()))
        })
        .max()
        .map(|(_, path)| path))
}

/// The threads that have queued input, oldest thread first.
#[implements("FR-075-AC-12")]
fn threads_with_input(home: &Path) -> Result<Vec<String>, AdminError> {
    let Some(path) = queue_store(home)? else {
        return Ok(Vec::new());
    };
    let read = || {
        let store = rusqlite::Connection::open_with_flags(
            &path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        store.busy_timeout(Duration::from_secs(1))?;
        store
            .prepare("SELECT DISTINCT thread_id FROM queued_items ORDER BY thread_id")?
            .query_map([], |row| row.get(0))?
            .collect::<Result<Vec<String>, _>>()
    };
    read().map_err(|source| AdminError::Store {
        path: path.clone(),
        source,
    })
}

/// What a run did, summed over the threads.
#[derive(Debug, Default, PartialEq, Eq)]
struct Totals {
    threads: usize,
    failed_threads: usize,
    items: usize,
    not_relay: usize,
    selected: usize,
    deleted: usize,
    already_gone: usize,
}

/// One run over the queues of one Codex home.
struct Admin<'a, W> {
    socket: PathBuf,
    /// Where the messages about to be deleted are kept.
    record: PathBuf,
    now_ms: i64,
    out: &'a mut W,
    totals: Totals,
}

type Socket = tungstenite::WebSocket<std::os::unix::net::UnixStream>;

impl<W: Write> Admin<'_, W> {
    /// A connection of its own per thread: after a failed request the late
    /// answer could be taken for the next one's.
    fn read_thread(&self, thread: &str) -> Result<(Socket, Vec<Item>), AdminError> {
        let mut socket = open(&self.socket, MAX_FRAME_BYTES)?;
        initialize(&mut socket, None)?;
        let items = read_items(&mut socket, thread)?;
        Ok((socket, items))
    }

    /// Runs `visit` for every thread; a thread that fails is reported and
    /// counted, and the next one is still visited.
    fn each_thread(
        &mut self,
        threads: &[String],
        mut visit: impl FnMut(&mut Self, &str, Socket, Vec<Item>) -> Result<(), AdminError>,
    ) -> Result<(), AdminError> {
        for thread in threads {
            self.totals.threads += 1;
            let visited = self.read_thread(thread).and_then(|(socket, items)| {
                self.totals.items += items.len();
                self.totals.not_relay += items.iter().filter(|item| !item.is_relay()).count();
                visit(self, thread, socket, items)
            });
            match visited {
                Ok(()) => {}
                Err(error @ (AdminError::Print(_) | AdminError::Record(_))) => return Err(error),
                Err(error) => {
                    self.totals.failed_threads += 1;
                    writeln!(self.out, "thread {thread} FAILED: {error}")?;
                }
            }
        }
        Ok(())
    }

    #[implements("FR-075-AC-12")]
    fn list(&mut self, threads: &[String]) -> Result<(), AdminError> {
        self.each_thread(threads, |admin, thread, _socket, items| {
            let now = admin.now_ms;
            let lane = items
                .iter()
                .rev()
                .flat_map(|item| &item.lines)
                .find_map(|line| assigned_lane(line))
                .unwrap_or("unknown");
            let relay = items.iter().filter(|item| item.is_relay()).count();
            let ages = || items.iter().filter_map(|item| item.age_ms(now));
            writeln!(
                admin.out,
                "thread {thread} lane {} items {} relay {relay} oldest {} newest {}",
                sanitise_line(lane),
                items.len(),
                age_text(ages().max()),
                age_text(ages().min()),
            )?;
            for item in &items {
                for line in item
                    .lines
                    .iter()
                    .filter(|line| assigned_lane(line).is_some())
                {
                    let shown: String = sanitise_line(line).chars().take(SHOWN_CHARS).collect();
                    writeln!(
                        admin.out,
                        "  assignment {} age {} {shown}",
                        item.submission.id,
                        age_text(item.age_ms(now)),
                    )?;
                }
            }
            Ok(())
        })?;
        writeln!(
            self.out,
            "total threads {} items {} relay {} other {} failed_threads {}",
            self.totals.threads,
            self.totals.items,
            self.totals.items - self.totals.not_relay,
            self.totals.not_relay,
            self.totals.failed_threads,
        )?;
        Ok(())
    }

    #[implements("FR-075-AC-12")]
    fn prune(
        &mut self,
        threads: &[String],
        selectors: Selectors,
        dry_run: bool,
    ) -> Result<(), AdminError> {
        self.each_thread(threads, |admin, thread, mut socket, items| {
            let selection = select(&items, selectors, admin.now_ms);
            for (item, why) in items.iter().zip(selection) {
                let Some(why) = why else { continue };
                admin.totals.selected += 1;
                let id = &item.submission.id;
                let verb = if dry_run {
                    "would delete"
                } else {
                    record(&admin.record, thread, item).map_err(AdminError::Record)?;
                    if queue_delete(&mut socket, thread, id)? {
                        admin.totals.deleted += 1;
                        "deleted"
                    } else {
                        admin.totals.already_gone += 1;
                        "already gone"
                    }
                };
                writeln!(
                    admin.out,
                    "{verb} {id} thread {thread} age {} {why}: {}",
                    age_text(item.age_ms(admin.now_ms)),
                    item.shown(),
                )?;
            }
            Ok(())
        })?;
        let Totals {
            threads,
            failed_threads,
            items,
            not_relay,
            selected,
            deleted,
            already_gone,
        } = self.totals;
        writeln!(
            self.out,
            "total threads {threads} items {items} selected {selected} deleted {deleted} \
             already_gone {already_gone} kept {} (not from the relay {not_relay}) \
             failed_threads {failed_threads}{}",
            items - selected,
            if dry_run { " (dry run)" } else { "" },
        )?;
        if deleted > 0 {
            writeln!(
                self.out,
                "deleted messages are kept in {}",
                self.record.display()
            )?;
        }
        Ok(())
    }
}

/// Every item queued on `thread`, in queue order.
fn read_items(socket: &mut Socket, thread: &str) -> Result<Vec<Item>, RpcError> {
    let mut items = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let params = ThreadParams {
            thread_id: thread,
            limit: PAGE_ROWS,
            items_view: None,
            cursor: cursor.as_deref(),
        };
        let page: RowsResult<QueuedSubmission> = rpc(socket, "thread/queue/list", &params)?;
        let empty = page.data.is_empty();
        items.extend(page.data.into_iter().map(Item::new));
        cursor = page.next_cursor.filter(|_| !empty);
        if cursor.is_none() {
            return Ok(items);
        }
    }
}

/// The relay items left unread on a thread after a clean-up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Unread {
    pub(super) items: usize,
    /// Whether one of them holds nothing but assignments.
    pub(super) orders: bool,
}

/// Removes relay items that no delivery record accounts for and that must not be read as
/// live: old ones, assignments a later queued one replaced and, with `order_waiting`, every
/// assignment, because the lane's current one is still in the relay inbox.
#[implements("FR-075-AC-14")]
pub(super) fn clear_leftovers(
    socket: &mut Socket,
    thread: &str,
    state_dir: &Path,
    now_ms: i64,
    order_waiting: bool,
) -> Result<Unread, String> {
    let items = match read_items(socket, thread) {
        Ok(items) => items,
        // This daemon has no such thread, so nothing of it is queued here.
        Err(RpcError::Rejected(_)) => Vec::new(),
        Err(error) => return Err(error.to_string()),
    };
    let selectors = Selectors {
        older_than: Some(LEFTOVER_LIMIT),
        superseded: true,
    };
    let mut left = Unread {
        items: 0,
        orders: false,
    };
    for (item, why) in items.iter().zip(select(&items, selectors, now_ms)) {
        if !item.is_relay() {
            continue;
        }
        let order = item.lines.iter().all(|line| assigned_lane(line).is_some());
        if why.is_none() && !(order && order_waiting) {
            left.items += 1;
            left.orders |= order;
            continue;
        }
        record(&state_dir.join(RECORD_FILE), thread, item)
            .map_err(|error| format!("cannot record a message before deleting it: {error}"))?;
        queue_delete(socket, thread, &item.submission.id).map_err(|error| error.to_string())?;
    }
    Ok(left)
}

/// Appends one message to the owner-only record of deleted messages.
#[implements("FR-075-AC-12")]
fn record(path: &Path, thread: &str, item: &Item) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)?;
    let line = serde_json::json!({
        "thread": thread,
        "item": item.submission.id,
        "client_id": item.submission.client_user_message_id,
        "queued_at_ms": item.queued_at_ms,
        "text": relay_text(&item.submission),
    });
    writeln!(file, "{line}")
}

pub(crate) fn run(args: &Args) -> ExitCode {
    match execute(args, &mut io::stdout().lock()) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("relay-watcher codex-queue: {error}");
            ExitCode::FAILURE
        }
    }
}

/// `Ok(false)` when some thread could not be read or pruned.
fn execute(args: &Args, out: &mut impl Write) -> Result<bool, AdminError> {
    let home = codex_home().map_err(AdminError::Setup)?;
    let state = relay_core::config::state_dir()
        .ok_or_else(|| AdminError::Setup("ix-relay state directory is unavailable".into()))?;
    let threads = threads_with_input(&home)?;
    let mut admin = Admin {
        socket: control_socket(&home),
        record: state.join(RECORD_FILE),
        now_ms: crate::now_ms(),
        out,
        totals: Totals::default(),
    };
    match args.action {
        Action::List => admin.list(&threads)?,
        Action::Prune {
            older_than,
            superseded_assignments,
            dry_run,
        } => admin.prune(
            &threads,
            Selectors {
                older_than,
                superseded: superseded_assignments,
            },
            dry_run,
        )?,
    }
    Ok(admin.totals.failed_threads == 0)
}

/// Prunes every relay item of one thread in `home`, as an operator would.
#[cfg(test)]
pub(crate) fn prune_thread(home: &Path, state: &Path, thread: &str) {
    let mut admin = Admin {
        socket: control_socket(home),
        record: state.join(RECORD_FILE),
        now_ms: crate::now_ms(),
        out: &mut Vec::new(),
        totals: Totals::default(),
    };
    let every = Selectors {
        older_than: Some(Duration::ZERO),
        superseded: false,
    };
    admin.prune(&[thread.to_owned()], every, false).unwrap();
    assert_eq!(admin.totals.deleted, 1);
}

#[cfg(test)]
mod tests {
    use std::{
        collections::{BTreeMap, BTreeSet},
        os::unix::{fs::PermissionsExt, net::UnixListener},
        sync::{Arc, Mutex},
        thread,
    };

    use ix_trace_rs::trace;
    use serde_json::{Value, json};
    use tungstenite::Message as Frame;
    use uuid::Uuid;

    use super::*;

    const NOW_MS: i64 = 1_798_640_000_000;
    const HOUR_MS: i64 = 3_600_000;

    fn queued(age_ms: i64, serial: u16, text: &str) -> Value {
        let at = u64::try_from(NOW_MS - age_ms).unwrap();
        let id = format!(
            "{:08x}-{:04x}-7000-8000-00000000{serial:04x}",
            at >> 16,
            at & 0xffff
        );
        json!({
            "id": id,
            "input": [{"type": "text", "text": text, "text_elements": []}],
            "clientUserMessageId": Uuid::new_v5(&Uuid::NAMESPACE_OID, id.as_bytes()).to_string(),
        })
    }

    fn assignment(lane: &str, ticket: &str) -> String {
        format!(
            "[ix-relay] from hub:QSL:arch (sent 2026-12-30T10:24:32Z; age 0s; checked at \
             2026-12-30T10:24:32Z): ASSIGNMENT for lane {lane}: ticket:{ticket}\n    Read it."
        )
    }

    fn item(value: Value) -> Item {
        Item::new(serde_json::from_value(value).unwrap())
    }

    type Queues = Arc<Mutex<BTreeMap<String, Vec<Value>>>>;

    /// A daemon that lists two rows per page and deletes from `queues`.
    /// Requests about a thread in `silent` are never answered.
    fn daemon(
        listener: UnixListener,
        connections: usize,
        queues: Queues,
        silent: BTreeSet<String>,
    ) {
        thread::spawn(move || {
            for _ in 0..connections {
                let (stream, _) = listener.accept().unwrap();
                let mut socket = tungstenite::accept(stream).unwrap();
                while let Ok(Frame::Text(text)) = socket.read() {
                    let value: Value = serde_json::from_str(text.as_str()).unwrap();
                    let params = &value["params"];
                    let thread = params["threadId"].as_str().unwrap_or_default();
                    if silent.contains(thread) {
                        continue;
                    }
                    let mut queues = queues.lock().unwrap();
                    let result = match value["method"].as_str().unwrap() {
                        "initialize" => serde_json::from_str(include_str!(
                            "../../tests/fixtures/codex-0.174-initialize.json"
                        ))
                        .unwrap(),
                        "thread/queue/list" => {
                            let rows = &queues[thread];
                            let from: usize = params["cursor"]
                                .as_str()
                                .map_or(0, |cursor| cursor.parse().unwrap());
                            let to = (from + 2).min(rows.len());
                            json!({
                                "data": rows[from..to],
                                "nextCursor": (to < rows.len()).then(|| to.to_string()),
                            })
                        }
                        "thread/queue/delete" => {
                            let rows = queues.get_mut(thread).unwrap();
                            let before = rows.len();
                            rows.retain(|row| row["id"] != params["queuedSubmissionId"]);
                            json!({"deleted": rows.len() < before})
                        }
                        "initialized" => continue,
                        other => panic!("unexpected request {other}"),
                    };
                    let answer = json!({"id": value["id"], "result": result});
                    socket.send(Frame::Text(answer.to_string().into())).unwrap();
                }
            }
        });
    }

    struct Fixture {
        dir: tempfile::TempDir,
        queues: Queues,
        threads: Vec<String>,
    }

    impl Fixture {
        fn new(
            rows: BTreeMap<String, Vec<Value>>,
            connections: usize,
            silent: BTreeSet<String>,
        ) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let listener = UnixListener::bind(dir.path().join("daemon.sock")).unwrap();
            let threads = rows.keys().cloned().collect();
            let queues = Arc::new(Mutex::new(rows));
            daemon(listener, connections, Arc::clone(&queues), silent);
            Self {
                dir,
                queues,
                threads,
            }
        }

        fn record(&self) -> PathBuf {
            self.dir.path().join("state/pruned.jsonl")
        }

        fn run(&self, action: impl FnOnce(&mut Admin<'_, Vec<u8>>, &[String])) -> (String, Totals) {
            let mut out = Vec::new();
            let mut admin = Admin {
                socket: self.dir.path().join("daemon.sock"),
                record: self.record(),
                now_ms: NOW_MS,
                out: &mut out,
                totals: Totals::default(),
            };
            action(&mut admin, &self.threads);
            let totals = admin.totals;
            (String::from_utf8(out).unwrap(), totals)
        }

        fn left(&self, thread: &str) -> Vec<Value> {
            self.queues.lock().unwrap()[thread].clone()
        }
    }

    const BOTH: Selectors = Selectors {
        older_than: Some(Duration::from_secs(3_600)),
        superseded: true,
    };

    #[test]
    #[trace("FR-075-AC-12")]
    fn only_relay_items_are_selected_and_only_replaced_orders_are_superseded() {
        let mut typed_by_a_person = queued(9 * HOUR_MS, 1, &assignment("t:Q:a", "Q-1"));
        typed_by_a_person["clientUserMessageId"] = json!("01a1f490-6ceb-7fc1-9771-97606e4334e7");
        let mixed = format!(
            "{}\n[ix-relay] from hub:QSL:other: please review",
            assignment("t:Q:a", "Q-3")
        );
        let items = [
            item(typed_by_a_person),
            item(queued(9 * HOUR_MS, 2, "From lead: finish the build")),
            item(queued(60_000, 3, &assignment("t:Q:a", "Q-2"))),
            item(queued(50_000, 4, &mixed)),
            item(queued(40_000, 5, &assignment("t:Q:b", "Q-4"))),
            item(queued(30_000, 6, &assignment("t:Q:a", "Q-5"))),
            item(queued(2 * HOUR_MS, 7, &assignment("t:Q:a", "Q-6"))),
            item(queued(
                2 * HOUR_MS,
                8,
                "[ix-relay] from hub:QSL:arch: hello",
            )),
        ];
        assert_eq!(
            select(&items, BOTH, NOW_MS),
            [
                None,
                None,
                Some(Why::Superseded),
                None,
                None,
                None,
                // Moved behind a newer order, it is still the older one.
                Some(Why::AgeAndSuperseded),
                Some(Why::Age),
            ]
        );
        let by_age = Selectors {
            superseded: false,
            ..BOTH
        };
        assert_eq!(select(&items, by_age, NOW_MS)[2], None);
    }

    #[test]
    #[trace("FR-075-AC-12")]
    fn a_prune_records_then_deletes_the_selection_through_the_daemon() {
        let rows = vec![
            queued(5 * HOUR_MS, 1, &assignment("t:Q:a", "Q-1")),
            queued(4 * HOUR_MS, 2, "typed by a person"),
            queued(120_000, 3, &assignment("t:Q:a", "Q-2")),
            queued(60_000, 4, &assignment("t:Q:a", "Q-3")),
        ];
        let fixture = Fixture::new(
            BTreeMap::from([("thread-1".to_owned(), rows.clone())]),
            2,
            BTreeSet::new(),
        );

        let (dry, totals) = fixture.run(|admin, threads| admin.prune(threads, BOTH, true).unwrap());
        assert_eq!((totals.selected, totals.deleted), (2, 0));
        assert_eq!(dry.matches("would delete").count(), 2, "{dry}");
        assert_eq!(fixture.left("thread-1"), rows, "a dry run deletes nothing");
        assert!(!fixture.record().exists());

        let (out, totals) =
            fixture.run(|admin, threads| admin.prune(threads, BOTH, false).unwrap());
        assert_eq!(
            totals,
            Totals {
                threads: 1,
                items: 4,
                not_relay: 1,
                selected: 2,
                deleted: 2,
                ..Totals::default()
            }
        );
        assert_eq!(fixture.left("thread-1"), [rows[1].clone(), rows[3].clone()]);
        assert!(out.contains("age 5h00m old+superseded: ASSIGNMENT for lane t:Q:a: ticket:Q-1"));
        let recorded = fs::read_to_string(fixture.record()).unwrap();
        assert_eq!(recorded.lines().count(), 2);
        assert!(recorded.contains("ticket:Q-1") && recorded.contains("Read it."));
        let mode = fs::metadata(fixture.record()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    #[trace("FR-075-AC-12")]
    fn a_thread_the_daemon_does_not_answer_for_is_reported_and_the_rest_are_pruned() {
        let old = |serial| vec![queued(5 * HOUR_MS, serial, &assignment("t:Q:a", "Q-1"))];
        let fixture = Fixture::new(
            BTreeMap::from([
                ("thread-1".to_owned(), old(1)),
                ("thread-2".to_owned(), old(2)),
            ]),
            2,
            BTreeSet::from(["thread-1".to_owned()]),
        );
        let started = std::time::Instant::now();
        let (out, totals) =
            fixture.run(|admin, threads| admin.prune(threads, BOTH, false).unwrap());
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(out.contains("thread thread-1 FAILED"), "{out}");
        assert_eq!((totals.failed_threads, totals.deleted), (1, 1));
        assert_eq!(fixture.left("thread-1").len(), 1);
        assert!(fixture.left("thread-2").is_empty());
    }

    #[test]
    #[trace("FR-075-AC-12")]
    fn the_listing_names_the_lane_ages_and_queued_orders() {
        let rows = vec![
            queued(5 * HOUR_MS, 1, "typed by a person"),
            queued(2 * HOUR_MS, 2, &assignment("t:Q:a", "Q-1")),
            queued(60_000, 3, "[ix-relay] from hub:QSL:arch: hello"),
        ];
        let fixture = Fixture::new(
            BTreeMap::from([("thread-1".to_owned(), rows)]),
            1,
            BTreeSet::new(),
        );
        let (out, _) = fixture.run(|admin, threads| admin.list(threads).unwrap());
        assert!(
            out.contains("thread thread-1 lane t:Q:a items 3 relay 2 oldest 5h00m newest 1m"),
            "{out}"
        );
        assert!(out.contains("age 2h00m ASSIGNMENT for lane t:Q:a: ticket:Q-1"));
        assert!(out.contains("total threads 1 items 3 relay 2 other 1 failed_threads 0"));
    }

    #[test]
    #[trace("FR-075-AC-12")]
    fn threads_come_from_the_newest_queue_store_without_writing_it() {
        let home = tempfile::tempdir().unwrap();
        assert!(threads_with_input(home.path()).unwrap().is_empty());
        for (name, thread) in [("queue_1.sqlite", "old"), ("queue_2.sqlite", "current")] {
            let store = rusqlite::Connection::open(home.path().join(name)).unwrap();
            store
                .execute_batch(&format!(
                    "CREATE TABLE queued_items (id TEXT, thread_id TEXT);
                     INSERT INTO queued_items VALUES ('1', '{thread}'), ('2', '{thread}');"
                ))
                .unwrap();
        }
        let before = fs::read(home.path().join("queue_2.sqlite")).unwrap();
        assert_eq!(threads_with_input(home.path()).unwrap(), ["current"]);
        assert_eq!(
            fs::read(home.path().join("queue_2.sqlite")).unwrap(),
            before
        );
    }

    #[test]
    #[trace("FR-075-AC-12")]
    fn a_prune_needs_a_selector_and_a_readable_duration() {
        use clap::Parser;
        #[derive(Parser)]
        struct Cli {
            #[command(flatten)]
            args: Args,
        }
        let parse = |words: &[&str]| Cli::try_parse_from([&["codex-queue"], words].concat());
        assert!(parse(&["prune", "--dry-run"]).is_err());
        assert!(parse(&["prune", "--older-than", "soon"]).is_err());
        let both = parse(&["prune", "--older-than", "90m", "--superseded-assignments"]).unwrap();
        assert!(matches!(
            both.args.action,
            Action::Prune {
                older_than: Some(limit),
                superseded_assignments: true,
                dry_run: false,
            } if limit == Duration::from_secs(5_400)
        ));
    }
}
