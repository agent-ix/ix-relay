// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

use std::{
    fs, io,
    os::unix::fs::FileTypeExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

/// A stock app server connected only for the lifetime of one native queue operation.
pub(super) struct QueueServer {
    child: Child,
    socket: PathBuf,
    _directory: tempfile::TempDir,
}

impl QueueServer {
    pub(super) fn start(home: &Path) -> io::Result<Self> {
        let directory = tempfile::Builder::new().prefix("ix-codex-").tempdir()?;
        let socket = directory.path().join("queue.sock");
        let child = Command::new("codex")
            .env("CODEX_HOME", home)
            .args([
                "app-server",
                "--listen",
                &format!("unix://{}", socket.display()),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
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
            if fs::symlink_metadata(&app.socket).is_ok_and(|meta| meta.file_type().is_socket()) {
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
}

impl Drop for QueueServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
