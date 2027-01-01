//! Location identities backed by genuine harness session associations.
use crate::{budget::Budget, hook::Event};
use ix_trace_rs::implements;
use relay_core::{AgentName, IdentityCommit, MachineName, Relay, SessionId, SessionProbe};
use relay_ops::enrollment;
use std::time::Duration;

pub(crate) const SESSION_START_HERDR_BUDGET: Duration = Duration::from_secs(3);
pub(crate) const LAZY_HERDR_BUDGET: Duration = Duration::from_millis(600);

#[derive(Debug, thiserror::Error)]
pub enum IdentityError {
    #[error(transparent)]
    Relay(#[from] relay_core::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Location,
}
impl Source {
    pub fn as_str(self) -> &'static str {
        "location"
    }
}
#[derive(Debug, Clone)]
pub struct Identity {
    pub name: AgentName,
    pub source: Source,
}
#[derive(Debug, serde::Serialize)]
#[serde(untagged)]
pub enum WhoamiJson<'a> {
    Lead {
        name: &'a str,
        source: &'a str,
        address: Option<&'a str>,
    },
    NotALead {
        lead: bool,
    },
}
impl<'a> WhoamiJson<'a> {
    pub fn lead(_identity: &'a Identity, address: Option<&'a str>) -> Self {
        Self::Lead {
            name: address.unwrap_or("unverified"),
            source: "location",
            address,
        }
    }
    pub fn not_a_lead() -> Self {
        Self::NotALead { lead: false }
    }
}

#[derive(Debug, Clone)]
pub struct Derived {
    pub name: AgentName,
    pub commit: IdentityCommit,
}
impl Derived {
    pub fn cached(name: AgentName) -> Self {
        Self {
            name,
            commit: IdentityCommit::default(),
        }
    }
}
#[derive(Debug, Clone)]
pub enum HookIdentity {
    NotALead,
    Suppress { session_id: Option<SessionId> },
    Lead(Box<Derived>),
    HerdrFailed { budget_spent: bool },
}
pub struct HookRequest<'a> {
    pub session_id: Option<&'a SessionId>,
    pub source: Option<&'a str>,
    pub event: Event,
}

pub(crate) struct CapturedCallerSource {
    codex_thread: Option<String>,
    claude: Vec<ClaudeProcessSource<ClaudeSessionInput>>,
}

#[derive(Clone)]
struct ClaudeSessionInput {
    pid: u32,
    proc_start: Option<String>,
    session_id: String,
}

struct ClaudeProcessSource<R> {
    pid: u32,
    parent: u32,
    process_start: Option<String>,
    record: Option<R>,
}

/// One invocation's raw source snapshot; no address or native-generation proof.
pub(crate) struct CallerSource<R: herdr_cli::ProcessRunner = herdr_cli::RealProcessRunner> {
    captured: std::cell::OnceCell<CapturedCallerSource>,
    topology: relay_ops::find::RealFindHerdr<R>,
    declared_homes: std::cell::OnceCell<(Option<std::ffi::OsString>, Option<std::ffi::OsString>)>,
}

impl Default for CallerSource {
    fn default() -> Self {
        Self {
            captured: std::cell::OnceCell::new(),
            topology: relay_ops::find::RealFindHerdr::new(),
            declared_homes: std::cell::OnceCell::new(),
        }
    }
}

impl From<CapturedCallerSource> for CallerSource {
    fn from(source: CapturedCallerSource) -> Self {
        Self::with_runner(source, herdr_cli::RealProcessRunner, None, None)
    }
}

impl<R: herdr_cli::ProcessRunner> CallerSource<R> {
    pub(crate) fn with_runner(
        source: CapturedCallerSource,
        runner: R,
        codex_home: Option<std::ffi::OsString>,
        process_home: Option<std::ffi::OsString>,
    ) -> Self {
        Self {
            captured: std::cell::OnceCell::from(source),
            topology: relay_ops::find::RealFindHerdr::with_runner(runner),
            declared_homes: std::cell::OnceCell::from((codex_home, process_home)),
        }
    }

    fn get(&self) -> &CapturedCallerSource {
        self.captured.get_or_init(CapturedCallerSource::capture)
    }

    #[implements("FR-074-AC-1", "FR-075-AC-10")]
    fn current(
        &self,
        machine: &MachineName,
        session: &SessionId,
    ) -> Result<relay_core::Registration, enrollment::EnrollmentError> {
        let (codex_home, process_home) = self
            .declared_homes
            .get_or_init(|| (std::env::var_os("CODEX_HOME"), std::env::var_os("HOME")));
        enrollment::current_with(
            &self.topology,
            machine,
            session,
            SESSION_START_HERDR_BUDGET,
            codex_home.clone(),
            process_home.clone(),
        )
    }
}

impl CapturedCallerSource {
    /// A raw harness value, with no Claude-provider observation available.
    pub(crate) fn from_codex_thread(codex_thread: Option<String>) -> Self {
        Self {
            codex_thread,
            claude: Vec::new(),
        }
    }

    fn capture() -> Self {
        let codex_thread = std::env::var("CODEX_THREAD_ID").ok();
        let claude = if codex_thread
            .as_deref()
            .is_some_and(|raw| raw.parse::<SessionId>().is_ok())
        {
            Vec::new()
        } else {
            read_claude_processes()
                .into_iter()
                .map(|source| ClaudeProcessSource {
                    pid: source.pid,
                    parent: source.parent,
                    process_start: source.process_start,
                    record: source.record.map(|record| ClaudeSessionInput {
                        pid: record.pid,
                        proc_start: record.proc_start,
                        session_id: record.session_id,
                    }),
                })
                .collect()
        };
        let mut source = Self::from_codex_thread(codex_thread);
        source.claude = claude;
        source
    }

    fn claude_record(&self) -> Option<ClaudeSessionInput> {
        let mut previous: Option<&ClaudeProcessSource<ClaudeSessionInput>> = None;
        for source in &self.claude {
            if previous.is_some_and(|previous| previous.parent != source.pid) {
                return None;
            }
            if let Some(record) = &source.record {
                if same_process(record.pid, record.proc_start.as_deref(), source) {
                    return Some(record.clone());
                }
            }
            previous = Some(source);
        }
        None
    }

    fn session(&self) -> Option<SessionId> {
        self.codex_thread
            .as_deref()
            .and_then(|raw| raw.parse().ok())
            .or_else(|| self.claude_record()?.session_id.parse().ok())
    }
}

fn process_registration<R: herdr_cli::ProcessRunner>(
    machine: &MachineName,
    source: &CapturedCallerSource,
    caller: &CallerSource<R>,
) -> Result<relay_core::Registration, enrollment::EnrollmentError> {
    let session = if let Some(session) = &source.codex_thread {
        session
            .parse::<SessionId>()
            .map_err(|_| "caller harness session identity is invalid")?
    } else {
        source
            .claude_record()
            .and_then(|record| record.session_id.parse().ok())
            .ok_or("caller has no genuine harness session identity")?
    };
    caller.current(machine, &session)
}

/// A Claude CLI inherits its harness as an ancestor. Match that process's own
/// record and start time; inherited pane variables never establish ownership.
#[implements("FR-074-AC-1")]
fn caller_claude_record() -> Option<claude_wire::SessionRecord> {
    read_claude_processes().into_iter().find_map(|source| {
        source
            .record
            .as_ref()
            .filter(|record| same_process(record.pid, record.proc_start.as_deref(), &source))?;
        source.record
    })
}

fn same_process<R>(
    pid: u32,
    recorded_start: Option<&str>,
    source: &ClaudeProcessSource<R>,
) -> bool {
    #[cfg(target_os = "macos")]
    let same_start = recorded_start.is_some_and(|start| {
        Some(start.split_whitespace().collect::<Vec<_>>().join(" ")) == source.process_start
    });
    #[cfg(not(target_os = "macos"))]
    let same_start = recorded_start == source.process_start.as_deref();
    pid == source.pid && same_start
}

fn read_claude_processes() -> Vec<ClaudeProcessSource<claude_wire::SessionRecord>> {
    use herdr_cli::ProcessRunner;
    let output = herdr_cli::RealProcessRunner
        .run(
            "/usr/bin/env",
            &["LC_ALL=C", "TZ=UTC", "ps", "-axo", "pid=,ppid=,lstart="],
            Duration::from_secs(1),
        )
        .ok();
    let Some(output) = output else {
        return Vec::new();
    };
    if !output.success {
        return Vec::new();
    }
    let Ok(text) = String::from_utf8(output.stdout) else {
        return Vec::new();
    };
    let processes: std::collections::HashMap<u32, (u32, String)> = text
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let pid = fields.next()?.parse().ok()?;
            let parent = fields.next()?.parse().ok()?;
            Some((pid, (parent, fields.collect::<Vec<_>>().join(" "))))
        })
        .collect();
    let directory = std::env::var_os("IX_RELAY_CLAUDE_DIR")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".claude"))
        });
    let Some(directory) = directory else {
        return Vec::new();
    };
    let directory = directory.join("sessions");
    let mut pid = std::process::id();
    let mut sources = Vec::new();
    for _ in 0..32 {
        let Some((parent, _mac_start)) = processes.get(&pid) else {
            break;
        };
        let record = if let Ok(file) = std::fs::File::open(directory.join(format!("{pid}.json"))) {
            use std::io::Read;
            serde_json::from_reader::<_, claude_wire::SessionRecord>(file.take(64 * 1024)).ok()
        } else {
            None
        };
        #[cfg(target_os = "macos")]
        let process_start = Some(_mac_start.clone());
        #[cfg(not(target_os = "macos"))]
        let process_start = relay_core::socket_status::proc_start_time(pid);
        let source = ClaudeProcessSource {
            pid,
            parent: *parent,
            process_start,
            record,
        };
        let matched = source
            .record
            .as_ref()
            .is_some_and(|record| same_process(record.pid, record.proc_start.as_deref(), &source));
        sources.push(source);
        if matched {
            break;
        }
        if *parent == 0 || *parent == pid {
            break;
        }
        pid = *parent;
    }
    sources
}

/// Verify the explicit placement recovery from the caller's own live socket
/// record and the operator-named Herdr pane.
#[implements("FR-074-AC-1")]
pub fn claim_socket_placement(
    relay: &mut Relay,
    machine: &MachineName,
    address: &relay_core::Address,
    pane: &relay_core::PaneId,
) -> Result<relay_core::registration::ReplacementIntent, Box<dyn std::error::Error>> {
    let record = caller_claude_record().ok_or("caller has no verified Claude process record")?;
    #[cfg(unix)]
    let socket_ok = caller_socket_is_private(&record);
    #[cfg(not(unix))]
    let socket_ok = false;
    if !matches!(record.verdict(), claude_wire::RecordVerdict::Supported) || !socket_ok {
        return Err("caller session does not have its own verified live inbox socket".into());
    }
    let session: SessionId = record.session_id.parse()?;
    enrollment::claim_socket_placement(
        relay,
        machine,
        &session,
        address,
        pane,
        SESSION_START_HERDR_BUDGET,
    )
}

#[cfg(unix)]
#[implements("FR-074-AC-1")]
fn caller_socket_is_private(record: &claude_wire::SessionRecord) -> bool {
    use std::os::unix::{
        ffi::OsStrExt,
        fs::{FileTypeExt, MetadataExt},
    };
    let Some(path) = record.messaging_socket_path.as_ref() else {
        return false;
    };
    let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) else {
        return false;
    };
    let Ok(home_meta) = std::fs::metadata(home) else {
        return false;
    };
    let uid = home_meta.uid();
    let Some(file_name) = path.file_name() else {
        return false;
    };
    if file_name.as_bytes() != format!("{}.sock", record.pid).as_bytes() {
        return false;
    }
    let mut roots = Vec::new();
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") {
        roots.push(std::path::PathBuf::from(runtime).join("cc-socks"));
    }
    #[cfg(target_os = "macos")]
    roots.push(std::path::PathBuf::from("/tmp/cc-socks"));
    #[cfg(target_os = "linux")]
    roots.push(std::path::PathBuf::from(format!("/tmp/cc-socks-{uid}")));
    let Some(root) = roots
        .iter()
        .find(|root| path.parent() == Some(root.as_path()))
    else {
        return false;
    };
    let Ok(root_meta) = std::fs::symlink_metadata(root) else {
        return false;
    };
    if root_meta.file_type().is_symlink()
        || !root_meta.is_dir()
        || root_meta.mode() & 0o077 != 0
        || root_meta.uid() != uid
    {
        return false;
    }
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    meta.file_type().is_socket() && meta.uid() == uid && meta.mode() & 0o077 == 0
}

/// Interactive commands heal their own enrollment from live session evidence.
pub fn derive(relay: &mut Relay, machine: &MachineName) -> Result<Option<Identity>, IdentityError> {
    derive_with_source(relay, machine, &CallerSource::default())
}

#[implements("FR-074-AC-1")]
pub(crate) fn derive_with_source<R: herdr_cli::ProcessRunner>(
    relay: &mut Relay,
    machine: &MachineName,
    caller: &CallerSource<R>,
) -> Result<Option<Identity>, IdentityError> {
    let source = caller.get();
    let session = source.session();
    if let Some(session) = session
        && let Some(registration) = relay.directory_session(machine, &session)?
    {
        // Refresh metadata from the same fresh snapshot before shortcut expansion.
        enrollment::enroll(relay, &registration)?;
        return Ok(Some(Identity {
            name: registration.name,
            source: Source::Location,
        }));
    }
    match process_registration(machine, source, caller) {
        Ok(registration) => {
            enrollment::enroll(relay, &registration)?;
            Ok(Some(Identity {
                name: registration.name,
                source: Source::Location,
            }))
        }
        Err(error) => {
            crate::report::line(format_args!(
                "agent-msg: {error}; manual registration cannot repair stale caller context"
            ));
            Ok(None)
        }
    }
}
pub fn derive_for_hook(
    _relay: &mut Relay,
    machine: &MachineName,
    request: &HookRequest<'_>,
    probe: &SessionProbe,
    budget: &Budget<'_>,
) -> Result<HookIdentity, IdentityError> {
    let Some(session) = request.session_id else {
        return Ok(HookIdentity::NotALead);
    };
    if request.source == Some("fork") || probe.suppressed {
        return Ok(HookIdentity::Suppress {
            session_id: Some(session.clone()),
        });
    }
    if request.event != Event::SessionStart
        && let Some(name) = &probe.name
        && *name == AgentName::for_session(machine, session)
    {
        return Ok(HookIdentity::Lead(Box::new(Derived::cached(name.clone()))));
    }
    let Some(left) = budget.remaining() else {
        return Ok(HookIdentity::HerdrFailed { budget_spent: true });
    };
    match enrollment::current(machine, session, left.min(SESSION_START_HERDR_BUDGET)) {
        Ok(registration) => {
            let name = registration.name.clone();
            Ok(HookIdentity::Lead(Box::new(Derived {
                name: name.clone(),
                commit: IdentityCommit {
                    registration: Some(registration),
                    session_name: Some((session.clone(), name)),
                    ..IdentityCommit::default()
                },
            })))
        }
        Err(error) => {
            crate::report::line(format_args!("agent-msg startup: {error}"));
            Ok(HookIdentity::HerdrFailed {
                budget_spent: budget.remaining().is_none(),
            })
        }
    }
}
