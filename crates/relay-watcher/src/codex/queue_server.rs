// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

use std::{
    fs, io,
    os::unix::{
        fs::{FileTypeExt, PermissionsExt},
        net::UnixStream,
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use ix_trace_rs::implements;

/// How to run an app server that serves `home` on `socket`.
pub(super) type Launch = fn(home: &Path, socket: &Path) -> Command;

/// The stock app server.
pub(super) fn stock(home: &Path, socket: &Path) -> Command {
    let mut command = Command::new("codex");
    command
        .env("CODEX_HOME", home)
        .env("CODEX_SQLITE_HOME", home)
        .args([
            "app-server",
            "--listen",
            &format!("unix://{}", socket.display()),
        ]);
    command
}

/// A stock app server connected only for the lifetime of one native queue operation.
pub(super) struct QueueServer {
    child: Child,
    socket: PathBuf,
    _directory: tempfile::TempDir,
}

impl QueueServer {
    #[implements("FR-075-AC-10")]
    pub(super) fn start(launch: Launch, home: &Path) -> io::Result<Self> {
        let directory = socket_directory()?;
        let socket = directory.path().join("queue.sock");
        let child = launch(home, &socket)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()?;
        let mut app = Self {
            child,
            socket,
            _directory: directory,
        };
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if app.child.try_wait()?.is_some() {
                return Err(io::Error::other(
                    "role app server exited before publishing its queue",
                ));
            }
            if socket_ready(&app.socket) {
                return Ok(app);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "role app server did not publish its queue",
        ))
    }

    pub(super) fn socket(&self) -> &Path {
        &self.socket
    }

    #[cfg(target_os = "linux")]
    pub(super) fn matches_home(socket: &UnixStream, home: &Path) -> bool {
        use nix::sys::socket::{getsockopt, sockopt::PeerCredentials};
        getsockopt(socket, PeerCredentials).is_ok_and(|peer| {
            peer.uid() == nix::unistd::geteuid().as_raw()
                && u32::try_from(peer.pid()).is_ok_and(|pid| uses_queue_home(pid, home))
        })
    }

    #[cfg(not(target_os = "linux"))]
    pub(super) fn matches_home(_socket: &UnixStream, _home: &Path) -> bool {
        false
    }
}

#[implements("FR-075-AC-10")]
fn socket_directory() -> io::Result<tempfile::TempDir> {
    tempfile::Builder::new()
        .prefix("ix-codex-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
}

#[implements("FR-075-AC-10")]
fn socket_ready(path: &Path) -> bool {
    // Stock Codex can publish this path as an alias to its native Unix socket.
    // Readiness says nothing about the peer, which is checked before submission.
    fs::metadata(path).is_ok_and(|metadata| metadata.file_type().is_socket())
}

#[cfg(target_os = "linux")]
pub(crate) fn uses_queue_home(pid: u32, home: &Path) -> bool {
    let Ok(descriptors) = fs::read_dir(format!("/proc/{pid}/fd")) else {
        return false;
    };
    let mut found = false;
    for (index, entry) in descriptors.enumerate() {
        if index == 256 {
            return false;
        }
        let Ok(path) = entry.and_then(|entry| fs::read_link(entry.path())) else {
            continue;
        };
        if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("queue_") && name.ends_with(".sqlite"))
        {
            if path.parent() != Some(home) {
                return false;
            }
            found = true;
        }
    }
    found
}

impl Drop for QueueServer {
    fn drop(&mut self) {
        use nix::{
            sys::signal::{Signal, killpg},
            unistd::Pid,
        };
        if let Ok(pid) = i32::try_from(self.child.id()) {
            let _ = killpg(Pid::from_raw(pid), Signal::SIGKILL);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::{fs::symlink, net::UnixListener};

    use ix_trace_rs::trace;

    use super::*;

    #[test]
    #[trace("FR-075-AC-10")]
    fn stock_codex_publishes_a_socket_alias_in_the_private_directory() {
        let directory = socket_directory().unwrap();
        assert_eq!(
            directory.path().metadata().unwrap().permissions().mode() & 0o077,
            0
        );

        let alias = directory.path().join("queue.sock");
        let native_socket = directory.path().join("daemon.sock");
        symlink(&native_socket, &alias).unwrap();
        assert!(!socket_ready(&alias));
        fs::write(&native_socket, b"not a socket").unwrap();
        assert!(!socket_ready(&alias));
        fs::remove_file(&native_socket).unwrap();

        let _socket = UnixListener::bind(&native_socket).unwrap();
        assert!(socket_ready(&alias));
        assert!(socket_ready(&native_socket));
    }
}
