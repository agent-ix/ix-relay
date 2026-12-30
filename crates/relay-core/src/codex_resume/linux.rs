// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

use std::{
    env,
    ffi::OsStr,
    fs::{self, File, Metadata, OpenOptions},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write},
    os::{
        fd::AsRawFd,
        unix::{
            ffi::OsStrExt,
            fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
        },
    },
    path::{Component, Path, PathBuf},
};

use ix_trace_rs::implements;
use nix::{libc, unistd::geteuid};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use super::{ResumeSite, VerifiedResume};
use crate::{Address, MachineName, PaneId, SessionId, work::WorkBinding};

const ROLE_FILE: &str = ".codex-role-lane.json";
const CHALLENGE_MS: u64 = 30_000;
const MAX_ROLE_BYTES: u64 = 4096;
const MAX_RECEIPT_BYTES: u64 = 16 * 1024;
const MAX_ENVIRONMENT_BYTES: u64 = 1024 * 1024;
const MAX_NATIVE_HEADER: u64 = 512 * 1024;
const MAX_NATIVE_PROBE: u64 = 1024 * 1024;
const MAX_ANCESTORS: usize = 32;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
struct FileId {
    device: u64,
    inode: u64,
}

impl FileId {
    fn of(metadata: &Metadata) -> Self {
        Self {
            device: metadata.dev(),
            inode: metadata.ino(),
        }
    }
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Generation {
    boot: String,
    process_id: u32,
    start_ticks: u64,
}

impl Generation {
    fn filename(&self, phase: &str) -> String {
        format!(
            "codex-resume-{}-{}-{}-{phase}.json",
            self.boot, self.process_id, self.start_ticks
        )
    }
}

struct Process {
    generation: Generation,
    directory: File,
    environment: Vec<u8>,
}

impl Process {
    fn open(pid: u32) -> io::Result<Self> {
        let directory = File::open(proc_path(pid))?;
        let (_, start_ticks) = process_stat(&relative_to(&directory, "stat"))?;
        if !owned(&directory.metadata()?)
            || fs::read_to_string(relative_to(&directory, "comm"))?.trim_end() != "codex"
        {
            return Err(invalid("resume process is not the local user's Codex"));
        }
        let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
        let boot = boot.trim().to_owned();
        if !canonical_uuid(&boot) {
            return Err(invalid("kernel boot identity is unavailable"));
        }
        let environment = read_environment(&relative_to(&directory, "environ"))?;
        let process = Self {
            generation: Generation {
                boot,
                process_id: pid,
                start_ticks,
            },
            directory,
            environment,
        };
        process.recheck()?;
        Ok(process)
    }

    fn recheck(&self) -> io::Result<()> {
        let path = proc_path(self.generation.process_id);
        if process_stat(&relative_to(&self.directory, "stat"))?.1 != self.generation.start_ticks
            || FileId::of(&self.directory.metadata()?) != FileId::of(&fs::metadata(path)?)
        {
            return Err(invalid("Codex process incarnation changed"));
        }
        Ok(())
    }

    fn path(&self, name: &str) -> io::Result<&Path> {
        environment_value(&self.environment, name)
            .map(Path::new)
            .filter(|path| path.is_absolute())
            .ok_or_else(|| invalid("Codex lacks an exact absolute role environment"))
    }

    fn owns_child(&self) -> io::Result<()> {
        self.recheck()?;
        let mut child = std::process::id();
        let mut ancestry = Vec::new();
        for _ in 0..MAX_ANCESTORS {
            let path = proc_path(child).join("stat");
            let (parent, start) = process_stat(&path)?;
            if start < self.generation.start_ticks || parent <= 1 || parent == child {
                break;
            }
            ancestry.push((path, parent, start));
            if parent == self.generation.process_id {
                for (path, expected_parent, expected_start) in ancestry {
                    if process_stat(&path)? != (expected_parent, expected_start) {
                        return Err(invalid("native shell ancestry changed during attestation"));
                    }
                }
                return self.recheck();
            }
            child = parent;
        }
        Err(invalid("the attester is outside this Codex process"))
    }
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Role {
    role: String,
    program: String,
    lane: String,
    socket: PathBuf,
    hooks: Vec<String>,
}

impl Role {
    fn grants_resume(&self) -> bool {
        self.role == "code_lead" && self.hooks.iter().any(|hook| hook == "child_dispatch")
    }

    fn valid_for(&self, lane: &str, socket: &Path) -> bool {
        let mut hooks: Vec<&str> = self.hooks.iter().map(String::as_str).collect();
        hooks.sort_unstable();
        self.grants_resume()
            && crate::program::is_program_name(&self.program)
            && self.lane == lane
            && self.socket == socket
            && hooks == ["board_stop", "child_dispatch", "herdr_session", "relay"]
    }
}

struct RoleFiles {
    home: PathBuf,
    directory: File,
    bin: File,
    socket: FileId,
    role: Role,
}

impl RoleFiles {
    fn open(
        process: &Process,
        machine: &MachineName,
        lane: &str,
        pane: &PaneId,
        socket: &Path,
    ) -> io::Result<Self> {
        let address: Address = lane
            .parse()
            .map_err(|_| invalid("resume lane is invalid"))?;
        let home = process.path("CODEX_HOME")?;
        if address.server() != machine.as_str()
            || lane.split(':').count() != 3
            || home.canonicalize()? != home
            || process.path("HERDR_SOCKET_PATH")? != socket
            || environment_value(&process.environment, "HERDR_PANE_ID")
                != Some(OsStr::new(pane.as_str()))
            || environment_value(&process.environment, "IX_BUILD_OWNER") != Some(OsStr::new(lane))
        {
            return Err(invalid(
                "Codex role environment differs from the measured placement",
            ));
        }
        let directory = private_directory(home)?;
        let role: Role = read_json(&relative_to(&directory, ROLE_FILE), MAX_ROLE_BYTES)?;
        if !role.valid_for(lane, socket) {
            return Err(invalid(
                "Codex role has no declared resume capability for this lane",
            ));
        }
        let bin = private_directory(&relative_to(&directory, ".role-bin"))?;
        Ok(Self {
            home: home.to_path_buf(),
            directory,
            bin,
            socket: socket_id(socket)?,
            role,
        })
    }

    fn check_current(&self, socket: &Path) -> io::Result<()> {
        let role: Role = read_json(&relative_to(&self.directory, ROLE_FILE), MAX_ROLE_BYTES)?;
        if role != self.role
            || socket_id(socket)? != self.socket
            || FileId::of(&self.directory.metadata()?)
                != FileId::of(&private_directory(&self.home)?.metadata()?)
            || FileId::of(&self.bin.metadata()?)
                != FileId::of(
                    &private_directory(&relative_to(&self.directory, ".role-bin"))?.metadata()?,
                )
        {
            return Err(invalid("Codex role home or Herdr socket changed"));
        }
        Ok(())
    }

    fn rollout(&self, relative: &Path) -> io::Result<File> {
        let parts: Vec<_> = relative.components().collect();
        let [
            Component::Normal(sessions),
            Component::Normal(year),
            Component::Normal(month),
            Component::Normal(day),
            Component::Normal(file),
        ] = parts.as_slice()
        else {
            return Err(invalid(
                "Codex rollout is outside the configured sessions tree",
            ));
        };
        if *sessions != OsStr::new("sessions") {
            return Err(invalid(
                "Codex rollout is outside the configured sessions tree",
            ));
        }
        let mut directory = self.directory.try_clone()?;
        for part in [sessions, year, month, day] {
            directory = private_directory(&relative_to(&directory, part))?;
        }
        private_file(&relative_to(&directory, file))
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Intent {
    version: u8,
    program: String,
    nonce: String,
    generation: Generation,
    binding: WorkBinding,
    socket: PathBuf,
    socket_id: FileId,
    home: PathBuf,
    rollout: PathBuf,
    rollout_id: FileId,
    cursor: u64,
    command: String,
    issued_at_ms: u64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ChildObservation {
    nonce: String,
    observed_at_ms: u64,
}

impl Intent {
    fn matches(&self, process: &Process, files: &RoleFiles, site: &ResumeSite<'_>) -> bool {
        self.version == 1
            && self.program == files.role.program
            && valid_nonce(&self.nonce)
            && self.generation == process.generation
            && self.binding.process_id == site.process_id
            && self.binding.machine == *site.machine
            && self.binding.address == site.lane
            && self.binding.pane == *site.pane
            && self.binding.kind == "codex"
            && canonical_uuid(self.binding.session.as_str())
            && self.socket == site.socket
            && self.socket_id == files.socket
            && self.home == files.home
    }

    fn site(&self) -> ResumeSite<'_> {
        ResumeSite {
            machine: &self.binding.machine,
            lane: &self.binding.address,
            pane: &self.binding.pane,
            socket: &self.socket,
            process_id: self.binding.process_id,
        }
    }

    fn within_challenge(&self, observed_at_ms: u64) -> bool {
        observed_at_ms
            .checked_sub(self.issued_at_ms)
            .is_some_and(|elapsed| elapsed <= CHALLENGE_MS)
    }
}

/// Prepare one challenge for a measured foreground process before the launcher's
/// protected native shell probe. Returns the exact command the shell must run.
#[implements("FR-078-AC-9")]
pub fn prepare(
    binding: &WorkBinding,
    socket: &Path,
    rollout: &Path,
    board: &Path,
    probe: &str,
) -> io::Result<String> {
    if binding.kind != "codex"
        || !canonical_uuid(binding.session.as_str())
        || probe.is_empty()
        || probe.len() > 4096
        || probe.contains('\0')
    {
        return Err(invalid("invalid native Codex resume probe"));
    }
    let command_path = board
        .to_str()
        .filter(|path| board.is_absolute() && !path.chars().any(char::is_control))
        .ok_or_else(|| invalid("resume attester has no absolute pinned Board executable"))?;
    let process = Process::open(binding.process_id)?;
    let files = RoleFiles::open(
        &process,
        &binding.machine,
        &binding.address,
        &binding.pane,
        socket,
    )?;
    let relative = rollout
        .strip_prefix(&files.home)
        .map_err(|_| invalid("rollout is outside the verified Codex home"))?;
    let mut file = files.rollout(relative)?;
    let meta = file.metadata()?;
    let cursor = meta.len();
    if !native_session_header(&file, &binding.session)? || cursor == 0 {
        return Err(invalid(
            "existing Codex rollout has no exact native thread header",
        ));
    }
    file.seek(SeekFrom::Start(cursor - 1))?;
    let mut end = [0];
    file.read_exact(&mut end)?;
    if end[0] != b'\n' {
        return Err(invalid(
            "existing Codex rollout ends inside a native record",
        ));
    }
    let nonce = new_nonce()?;
    let command = format!(
        "{probe} && '{}' lead resume-attest --nonce {nonce} --pid {}",
        command_path.replace('\'', "'\\''"),
        binding.process_id
    );
    process.recheck()?;
    files.check_current(socket)?;
    let filename = process.generation.filename("intent");
    let intent = Intent {
        version: 1,
        program: files.role.program,
        nonce,
        generation: process.generation,
        binding: binding.clone(),
        socket: socket.to_path_buf(),
        socket_id: files.socket,
        home: files.home,
        rollout: relative.to_path_buf(),
        rollout_id: FileId::of(&meta),
        cursor,
        command: command.clone(),
        issued_at_ms: boot_ms()?,
    };
    write_once(&files.bin, &filename, &intent.nonce, &intent)?;
    Ok(command)
}

/// Complete the one-use challenge from the launched Codex's native shell child.
/// This record alone is insufficient until Codex persists the successful probe.
#[implements("FR-078-AC-9")]
pub fn attest(nonce: &str, pid: u32) -> io::Result<()> {
    if !valid_nonce(nonce) {
        return Err(invalid("invalid native resume challenge"));
    }
    let process = Process::open(pid)?;
    process.owns_child()?;
    let directory = private_directory(process.path("CODEX_HOME")?)?;
    let bin = private_directory(&relative_to(&directory, ".role-bin"))?;
    let intent: Intent = read_json(
        &relative_to(&bin, process.generation.filename("intent")),
        MAX_RECEIPT_BYTES,
    )?;
    let site = intent.site();
    let files = RoleFiles::open(&process, site.machine, site.lane, site.pane, site.socket)?;
    let observed_at_ms = boot_ms()?;
    if intent.nonce != nonce
        || !intent.matches(&process, &files, &site)
        || FileId::of(&bin.metadata()?) != FileId::of(&files.bin.metadata()?)
        || !intent.within_challenge(observed_at_ms)
        || env::var_os("CODEX_HOME").as_deref() != Some(files.home.as_os_str())
        || env::var_os("HERDR_SOCKET_PATH").as_deref() != Some(site.socket.as_os_str())
        || env::var_os("HERDR_PANE_ID").as_deref() != Some(OsStr::new(site.pane.as_str()))
        || env::var_os("CODEX_THREAD_ID").as_deref()
            != Some(OsStr::new(intent.binding.session.as_str()))
    {
        return Err(invalid(
            "native Codex shell does not match the resume challenge",
        ));
    }
    process.owns_child()?;
    files.check_current(site.socket)?;
    write_once(
        &files.bin,
        &process.generation.filename("observed"),
        nonce,
        &ChildObservation {
            nonce: nonce.to_owned(),
            observed_at_ms,
        },
    )
}

/// Whether a locally observed process is an opted-in managed lead. If its role
/// declaration exists but cannot be decoded, callers must require proof too.
/// This discovery hint does not certify a role or its process.
pub fn requires_resume_proof(pid: u32) -> io::Result<bool> {
    let environment = read_environment(&proc_path(pid).join("environ"))?;
    let Some(home) = unique_environment_value(&environment, "CODEX_HOME")?.map(Path::new) else {
        return Ok(false);
    };
    if !home.is_absolute() {
        return Err(invalid("Codex process home is ambiguous"));
    }
    match read_json::<Role>(&home.join(ROLE_FILE), MAX_ROLE_BYTES) {
        Ok(role) => Ok(role.grants_resume()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// Verify the immutable native shell receipt for an exact live local process.
/// `None` means no completed receipt has been observed for this process yet.
/// The caller must separately check Herdr placement and competing claims.
#[implements("FR-078-AC-9")]
pub fn verify(site: &ResumeSite<'_>) -> io::Result<Option<VerifiedResume>> {
    let process = Process::open(site.process_id)?;
    let files = RoleFiles::open(&process, site.machine, site.lane, site.pane, site.socket)?;
    let Some(intent): Option<Intent> = read_if_present(&relative_to(
        &files.bin,
        process.generation.filename("intent"),
    ))?
    else {
        return Ok(None);
    };
    if !intent.matches(&process, &files, site) {
        return Err(invalid(
            "resume challenge does not match this live placement",
        ));
    }
    let Some(observation): Option<ChildObservation> = read_if_present(&relative_to(
        &files.bin,
        process.generation.filename("observed"),
    ))?
    else {
        return Ok(None);
    };
    if observation.nonce != intent.nonce || !intent.within_challenge(observation.observed_at_ms) {
        return Err(invalid(
            "native Codex shell did not consume the exact resume challenge",
        ));
    }
    let file = files.rollout(&intent.rollout)?;
    if FileId::of(&file.metadata()?) != intent.rollout_id
        || !native_session_header(&file, &intent.binding.session)?
    {
        return Err(invalid(
            "native Codex rollout differs from the challenged history",
        ));
    }
    let Some(turn_id) = native_probe_turn(file, &intent)? else {
        return Ok(None);
    };
    files.check_current(site.socket)?;
    process.recheck()?;
    Ok(Some(VerifiedResume {
        program: intent.program,
        session: intent.binding.session,
        home: files.home,
        turn_id,
    }))
}

fn native_session_header(file: &File, session: &SessionId) -> io::Result<bool> {
    let mut reader = BufReader::new(file.try_clone()?.take(MAX_NATIVE_HEADER));
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let event: Value = serde_json::from_str(&line).map_err(io::Error::other)?;
    Ok(event["type"] == "session_meta"
        && event["payload"]["id"] == session.as_str()
        && event["payload"]["session_id"] == session.as_str())
}

fn native_probe_turn(mut file: File, intent: &Intent) -> io::Result<Option<String>> {
    if file.metadata()?.len() < intent.cursor {
        return Err(invalid("native Codex rollout was truncated"));
    }
    file.seek(SeekFrom::Start(intent.cursor))?;
    let mut reader = BufReader::new(file.take(MAX_NATIVE_PROBE));
    let mut turn = None;
    let mut line = Vec::new();
    while reader.read_until(b'\n', &mut line)? > 0 && line.ends_with(b"\n") {
        let Ok(event) = serde_json::from_slice::<Value>(&line) else {
            line.clear();
            continue;
        };
        if let Some(turn_id) = probe_turn(&event, intent)
            && turn.replace(turn_id.to_owned()).is_some()
        {
            return Err(invalid(
                "multiple native shell completions claim the same resume challenge",
            ));
        }
        line.clear();
    }
    Ok(turn)
}

fn probe_turn<'a>(event: &'a Value, intent: &Intent) -> Option<&'a str> {
    let payload = &event["payload"];
    let item = &payload["item"];
    let [shell, shell_mode, script] = item["command"].as_array()?.as_slice() else {
        return None;
    };
    let turn = payload["turn_id"].as_str()?;
    (event["type"] == "event_msg"
        && payload["type"] == "item_completed"
        && payload["thread_id"] == intent.binding.session.as_str()
        && canonical_uuid(turn)
        && item["type"] == "CommandExecution"
        && item["source"] == "user_shell"
        && item["status"] == "completed"
        && item["exit_code"].as_i64() == Some(0)
        && Path::new(shell.as_str()?).file_name() == Some(OsStr::new("bash"))
        && matches!(shell_mode.as_str(), Some("-c" | "-lc"))
        && script == &intent.command)
        .then_some(turn)
}

fn proc_path(pid: u32) -> PathBuf {
    Path::new("/proc").join(pid.to_string())
}

fn process_stat(path: &Path) -> io::Result<(u32, u64)> {
    let stat = fs::read_to_string(path)?;
    let (_, after_name) = stat
        .rsplit_once(')')
        .ok_or_else(|| invalid("process stat is unavailable"))?;
    let mut fields = after_name.split_whitespace();
    if matches!(fields.next(), None | Some("Z" | "X")) {
        return Err(invalid("recorded process is no longer live"));
    }
    let parent = fields
        .next()
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| invalid("process parent is unavailable"))?;
    let start = crate::socket_status::start_time_from_stat(&stat)
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| invalid("process start is unavailable"))?;
    Ok((parent, start))
}

fn relative_to(directory: &File, name: impl AsRef<Path>) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", directory.as_raw_fd())).join(name)
}

fn owned(meta: &Metadata) -> bool {
    meta.uid() == geteuid().as_raw()
}

fn private_directory(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
        .open(path)?;
    let meta = file.metadata()?;
    if owned(&meta) && meta.mode() & 0o077 == 0 {
        Ok(file)
    } else {
        Err(invalid(
            "resume state directory is not private to its owner",
        ))
    }
}

fn private_file(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    if meta.is_file() && owned(&meta) && meta.mode() & 0o077 == 0 {
        Ok(file)
    } else {
        Err(invalid("resume evidence is not a private regular file"))
    }
}

fn socket_id(socket: &Path) -> io::Result<FileId> {
    let meta = fs::symlink_metadata(socket)?;
    if socket.is_absolute() && meta.file_type().is_socket() && owned(&meta) {
        Ok(FileId::of(&meta))
    } else {
        Err(invalid(
            "Herdr endpoint is not the local user's Unix socket",
        ))
    }
}

fn read_environment(path: &Path) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    File::open(path)?
        .take(MAX_ENVIRONMENT_BYTES + 1)
        .read_to_end(&mut data)?;
    if data.len() as u64 > MAX_ENVIRONMENT_BYTES {
        return Err(invalid("Codex process environment exceeds its bound"));
    }
    Ok(data)
}

fn environment_value<'a>(data: &'a [u8], name: &str) -> Option<&'a OsStr> {
    unique_environment_value(data, name).ok().flatten()
}

fn unique_environment_value<'a>(data: &'a [u8], name: &str) -> io::Result<Option<&'a OsStr>> {
    let mut values = data
        .split(|byte| *byte == 0)
        .filter_map(|entry| entry.strip_prefix(name.as_bytes())?.strip_prefix(b"="));
    let value = values.next();
    if values.next().is_some() || value.is_some_and(<[u8]>::is_empty) {
        return Err(invalid("Codex process environment is ambiguous"));
    }
    Ok(value.map(OsStr::from_bytes))
}

fn read_json<T: DeserializeOwned>(path: &Path, limit: u64) -> io::Result<T> {
    let mut bytes = Vec::new();
    private_file(path)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(invalid("resume record exceeds its byte bound"));
    }
    serde_json::from_slice(&bytes).map_err(io::Error::other)
}

fn read_if_present<T: DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    match read_json(path, MAX_RECEIPT_BYTES) {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn write_once(directory: &File, name: &str, nonce: &str, value: &impl Serialize) -> io::Result<()> {
    let staging = relative_to(directory, format!("{name}.{nonce}.pending"));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&staging)?;
    let result = (|| {
        serde_json::to_writer(&mut file, value)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        fs::hard_link(&staging, relative_to(directory, name))?;
        directory.sync_all()
    })();
    let cleanup = fs::remove_file(staging);
    result.and(cleanup)
}

fn boot_ms() -> io::Result<u64> {
    let uptime = fs::read_to_string("/proc/uptime")?;
    let (seconds, centiseconds) = uptime
        .split_whitespace()
        .next()
        .and_then(|field| field.split_once('.'))
        .ok_or_else(|| invalid("kernel uptime is unavailable"))?;
    let seconds: u64 = seconds.parse().map_err(io::Error::other)?;
    if centiseconds.len() != 2 {
        return Err(invalid("kernel uptime precision changed"));
    }
    let centiseconds: u64 = centiseconds.parse().map_err(io::Error::other)?;
    Ok(seconds.saturating_mul(1000) + centiseconds * 10)
}

fn new_nonce() -> io::Result<String> {
    let mut bytes = [0; 32];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn valid_nonce(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(is_lower_hex)
}

fn canonical_uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => is_lower_hex(byte),
        })
}

fn is_lower_hex(byte: u8) -> bool {
    byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "fixed native receipt test fixtures")]

    use std::os::unix::fs::{PermissionsExt, symlink};

    use ix_trace_rs::trace;
    use serde_json::json;

    use super::*;

    const THREAD: &str = "01a2c5eb-0c31-79a2-8e90-37e2ecb389eb";
    const TURN: &str = "01a2c61c-6b25-7891-87f8-5d0f888e4924";

    fn intent() -> Intent {
        Intent {
            version: 1,
            program: "SWM".to_owned(),
            nonce: "1".repeat(64),
            generation: Generation {
                boot: THREAD.to_owned(),
                process_id: 42,
                start_ticks: 100,
            },
            binding: WorkBinding {
                machine: "titan".parse().unwrap(),
                pane: "w1:p1".parse().unwrap(),
                session: THREAD.parse().unwrap(),
                process_id: 42,
                kind: "codex".into(),
                address: "titan:dev:fixture".into(),
            },
            socket: "/tmp/herdr-fixture.sock".into(),
            socket_id: FileId {
                device: 1,
                inode: 2,
            },
            home: "/tmp/role-home".into(),
            rollout: "sessions/2026/12/29/rollout.jsonl".into(),
            rollout_id: FileId {
                device: 1,
                inode: 3,
            },
            cursor: 0,
            command: "probe && '/opt/ix-board' lead resume-attest --nonce challenge --pid 42"
                .into(),
            issued_at_ms: 100,
        }
    }

    fn native_line(intent: &Intent) -> Value {
        json!({"type":"event_msg", "payload":{
            "type":"item_completed", "thread_id":THREAD, "turn_id":TURN,
            "item":{"type":"CommandExecution", "source":"user_shell", "status":"completed",
                "exit_code":0, "command":["/bin/bash", "-lc", intent.command]}
        }})
    }

    #[test]
    #[trace("FR-078-AC-9")]
    fn resume_requires_a_complete_exact_native_probe_after_the_challenge_cursor() {
        let mut intent = intent();
        let exact = native_line(&intent);
        let mut file = tempfile::tempfile().unwrap();
        writeln!(file, "{exact}").unwrap();
        intent.cursor = file.metadata().unwrap().len();
        assert_eq!(
            native_probe_turn(file.try_clone().unwrap(), &intent).unwrap(),
            None
        );
        let mut wrong = exact.clone();
        wrong["payload"]["item"]["command"][2] = json!(format!("echo {}", intent.command));
        file.seek(SeekFrom::End(0)).unwrap();
        writeln!(file, "{wrong}").unwrap();
        wrong = exact.clone();
        wrong["payload"]["item"]["source"] = json!("agent");
        writeln!(file, "{wrong}").unwrap();
        wrong = exact.clone();
        wrong["payload"]["item"]["exit_code"] = json!(1);
        writeln!(file, "{wrong}").unwrap();
        wrong = exact.clone();
        wrong["payload"]["thread_id"] = json!(TURN);
        writeln!(file, "{wrong}").unwrap();
        write!(file, "{exact}").unwrap();
        assert_eq!(
            native_probe_turn(file.try_clone().unwrap(), &intent).unwrap(),
            None
        );
        file.seek(SeekFrom::End(0)).unwrap();
        writeln!(file).unwrap();
        assert_eq!(
            native_probe_turn(file.try_clone().unwrap(), &intent)
                .unwrap()
                .as_deref(),
            Some(TURN)
        );
        file.seek(SeekFrom::End(0)).unwrap();
        writeln!(file, "{exact}").unwrap();
        assert!(native_probe_turn(file, &intent).is_err());
    }

    #[test]
    #[trace("FR-078-AC-9")]
    fn challenge_is_one_use_and_cannot_follow_a_symlink() {
        let sandbox = tempfile::tempdir().unwrap();
        fs::set_permissions(sandbox.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let directory = private_directory(sandbox.path()).unwrap();
        let intent = intent();
        write_once(&directory, "intent.json", &intent.nonce, &intent).unwrap();
        assert!(write_once(&directory, "intent.json", &intent.nonce, &json!("changed")).is_err());
        let original: Intent =
            read_json(&sandbox.path().join("intent.json"), MAX_RECEIPT_BYTES).unwrap();
        assert_eq!(original.command, intent.command);
        symlink("intent.json", sandbox.path().join("link.json")).unwrap();
        assert!(read_json::<Intent>(&sandbox.path().join("link.json"), MAX_RECEIPT_BYTES).is_err());
        assert!(!intent.within_challenge(intent.issued_at_ms - 1));
        assert!(intent.within_challenge(intent.issued_at_ms + CHALLENGE_MS));
        assert!(!intent.within_challenge(intent.issued_at_ms + CHALLENGE_MS + 1));
    }

    #[test]
    #[trace("FR-078-AC-9")]
    fn proof_requirement_does_not_trust_unreadable_or_ambiguous_process_environment() {
        assert!(requires_resume_proof(u32::MAX).is_err());
        assert!(unique_environment_value(b"CODEX_HOME=/a\0CODEX_HOME=/b\0", "CODEX_HOME").is_err());
        assert!(unique_environment_value(b"CODEX_HOME=\0", "CODEX_HOME").is_err());
        assert_eq!(
            unique_environment_value(b"OTHER_NAME=/a\0", "CODEX_HOME").unwrap(),
            None
        );
    }
}
