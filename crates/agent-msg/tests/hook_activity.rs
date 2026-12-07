//! Activity events against a real refusing Redis and a real hung one (FR-068, NFR-001):
//! every event kind goes to the local spool, so none is lost to an outage, and an
//! activity-only event never touches the network. The wall-clock thresholds live in
//! `hook_budget.rs`.
#![expect(
    clippy::unwrap_used,
    reason = "test code: a failed unwrap is the failure signal"
)]

mod support;

use std::{
    io::Read,
    net::TcpListener,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use ix_trace_rs::trace;
use support::{Scratch, base_cmd, run};

/// A Redis that accepts every connection and never answers, and how many
/// connections it has accepted. Threads end with the test process.
struct Blackhole {
    url: String,
    accepted: Arc<AtomicUsize>,
}

fn blackhole() -> Blackhole {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("redis://{}", listener.local_addr().unwrap());
    let accepted = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&accepted);
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            seen.fetch_add(1, Ordering::SeqCst);
            thread::spawn(move || {
                let mut stream = stream;
                let mut buf = [0u8; 4096];
                while stream.read(&mut buf).is_ok_and(|n| n > 0) {}
            });
        }
    });
    Blackhole { url, accepted }
}

/// Nothing listens on this port: a refused connection.
const REFUSED: &str = "redis://127.0.0.1:1";

const EVENTS: [(&str, &str); 5] = [
    ("UserPromptSubmit", r#","prompt":"hello""#),
    ("Stop", ""),
    ("PreToolUse", r#","tool_name":"Bash""#),
    (
        "Notification",
        r#","notification_type":"permission_prompt""#,
    ),
    ("SessionEnd", ""),
];

/// One hook call of `event` as a lead in a herdr pane, against `url`, with its
/// state in `config_dir`. Returns the wall time.
fn call(url: &str, config_dir: &Path, event: &str, extra: &str) -> Duration {
    let mut cmd = base_cmd(&["hook", "claude"], Some("hub:EA:code"));
    cmd.env("IX_RELAY_URL", url);
    cmd.env("IX_RELAY_CONFIG", config_dir.join("config.toml"));
    let stdin =
        format!(r#"{{"hook_event_name":"{event}","session_id":"s1","cwd":"/work"{extra}}}"#);
    let started = Instant::now();
    let r = run(cmd, &stdin);
    let elapsed = started.elapsed();
    assert_eq!(r.status, 0, "{event}: a hook never fails the turn");
    assert!(
        r.stdout.is_empty(),
        "{event}: nothing on stdout: {}",
        r.stdout
    );
    elapsed
}

fn counts(config_dir: &Path) -> serde_json::Value {
    let text = std::fs::read_to_string(config_dir.join("spool/activity.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// The records waiting in the activity spool of every route under `config_dir`.
fn spooled(config_dir: &Path) -> usize {
    let Ok(routes) = std::fs::read_dir(config_dir.join("spool/events")) else {
        return 0;
    };
    routes
        .flatten()
        .filter_map(|route| std::fs::read_dir(route.path()).ok())
        .flatten()
        .flatten()
        .filter(|f| f.path().extension().is_some_and(|e| e == "json"))
        .count()
}

/// A Redis that refuses connections and one that never answers: every kind of event is
/// spooled once per call, none is lost, and an activity-only call opens no connection.
#[trace("FR-068-AC-8", "FR-068-AC-11")]
#[test]
fn every_event_kind_is_spooled_through_a_refusing_or_hung_redis() {
    for (event, extra) in EVENTS {
        let hole = blackhole();
        for url in [REFUSED, hole.url.as_str()] {
            let dir = Scratch::new("ix-relay-activity-outage-");
            let before = hole.accepted.load(Ordering::SeqCst);
            let first = call(url, dir.path(), event, extra);
            let second = call(url, dir.path(), event, extra);
            assert_eq!(
                spooled(dir.path()),
                2,
                "{event} via {url}: both events kept"
            );
            if !matches!(event, "UserPromptSubmit" | "Stop") {
                assert_eq!(
                    hole.accepted.load(Ordering::SeqCst),
                    before,
                    "{event}: an activity-only call opens no connection"
                );
            }
            eprintln!("{event} via {url}: first {first:?}, second {second:?}");
        }
    }
}

/// A spool that cannot take the event counts it as `failed`, and the hook still exits 0.
#[trace("FR-068-AC-11")]
#[test]
fn an_event_the_spool_refuses_is_counted_as_dropped() {
    let dir = Scratch::new("ix-relay-activity-refused-spool-");
    std::fs::create_dir_all(dir.path().join("spool")).unwrap();
    // A file where the spool's directory belongs: every push fails.
    std::fs::write(dir.path().join("spool/events"), "").unwrap();
    for _ in 0..2 {
        call(REFUSED, dir.path(), "PreToolUse", r#","tool_name":"Bash""#);
    }
    assert_eq!(counts(dir.path())["dropped"].as_u64(), Some(2));
}

/// Real hook processes that find the state lock held drop their update and each counts it in
/// `activity.lockskips`; a process that cannot write the state files counts under
/// `activity.writefails`. The two reasons never share a file.
#[trace("FR-068-AC-14", "FR-068-AC-15")]
#[test]
fn separate_hook_processes_count_lock_skips_and_write_failures_apart() {
    let skips = |dir: &Path, name: &str| {
        std::fs::metadata(dir.join("spool").join(name)).map_or(0, |m| m.len())
    };

    // A file where the spool's directory belongs: every event is dropped and counted.
    let refusing = |dir: &Path| {
        std::fs::create_dir_all(dir.join("spool")).unwrap();
        std::fs::write(dir.join("spool/events"), "").unwrap();
    };
    let dir = Scratch::new("ix-relay-activity-locked-");
    refusing(dir.path());
    let holder = std::fs::File::create(dir.path().join("spool/activity.lock")).unwrap();
    holder.lock().unwrap();
    for _ in 0..3 {
        let waited = call(REFUSED, dir.path(), "PreToolUse", r#","tool_name":"Bash""#);
        eprintln!("held lock, one hook: {waited:?}");
    }
    assert!(
        skips(dir.path(), "activity.lockskips") >= 3,
        "each of three processes counted its dropped update"
    );
    assert_eq!(skips(dir.path(), "activity.writefails"), 0);
    assert!(
        !dir.path().join("spool/activity.json").exists(),
        "no update was applied while the lock was held"
    );
    drop(holder);

    let dir = Scratch::new("ix-relay-activity-unwritable-");
    refusing(dir.path());
    let elsewhere = dir.path().join("elsewhere.json");
    std::fs::write(&elsewhere, "{}").unwrap();
    std::os::unix::fs::symlink(&elsewhere, dir.path().join("spool/activity.json")).unwrap();
    call(REFUSED, dir.path(), "PreToolUse", r#","tool_name":"Bash""#);
    assert!(skips(dir.path(), "activity.writefails") >= 1);
    assert_eq!(skips(dir.path(), "activity.lockskips"), 0);
    assert_eq!(std::fs::read_to_string(&elsewhere).unwrap(), "{}");
}
