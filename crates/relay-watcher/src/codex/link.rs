// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Agent-IX
//! Connections to the app server that serves a lane's Codex home.
//!
//! The shared daemon serves its own home. Any other home has no server the watcher can
//! reach, so one is started for as long as the connection is held.

use std::{
    fmt, io,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    sync::PoisonError,
    time::{Duration, Instant},
};

use ix_trace_rs::implements;
use relay_core::{
    PaneId, SessionId,
    codex_status::{CodexCode, CodexReason},
};
use tungstenite::WebSocket;

use super::{
    CodexDeliverer, CodexError, MAX_FRAME_BYTES, QueueServer, Refusal, RpcError, initialize,
    readiness::FRESH, unread::ROLE_CHECK_EVERY,
};
use crate::{deliver::DeliverError, herdr::HomeJob};

/// An initialized connection.
pub(super) struct Opened {
    pub(super) socket: WebSocket<UnixStream>,
    _server: Option<QueueServer>,
}

impl fmt::Debug for Opened {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Opened").finish_non_exhaustive()
    }
}

/// Why no connection was opened. Nothing was sent.
#[derive(Debug, thiserror::Error)]
pub(super) enum OpenError {
    #[error("{0}")]
    Server(io::Error),
    #[error("{0}")]
    Connect(CodexError),
    #[error("{0}")]
    Initialize(RpcError),
    #[error("role app server opened a different queue database")]
    OtherHome,
}

impl OpenError {
    pub(super) fn reason(&self) -> CodexReason {
        match self {
            Self::Server(_) | Self::Connect(_) => CodexReason::NoResponse,
            Self::Initialize(error) => error.reason(),
            Self::OtherHome => CodexReason::ResponseMalformed,
        }
    }

    fn refusal(self) -> Refusal {
        let why = DeliverError::NotSent(self.to_string());
        match self {
            Self::Server(error) => Refusal::role_socket_start(error),
            Self::Connect(error) => Refusal::new(why, error.code, None),
            Self::Initialize(error) => {
                Refusal::new(why, CodexCode::ProtocolIncompatible, Some(error.reason()))
            }
            Self::OtherHome => Refusal::new(why, CodexCode::ProtocolIncompatible, None),
        }
    }
}

impl CodexDeliverer {
    /// Whether the shared daemon's home is `home`, under any of its names.
    pub(super) fn serves(&self, home: &Path) -> bool {
        let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_owned());
        real(home) == real(&self.home)
    }

    /// The one name of the home a lane works in, by default the shared daemon's. Every
    /// attempt keeps it, because a restarted watcher may have another home of its own.
    #[implements("FR-075-AC-3", "FR-075-AC-10")]
    pub(super) fn lane_home(&self, home: Option<&Path>) -> PathBuf {
        let home = home.unwrap_or(&self.home);
        home.canonicalize().unwrap_or_else(|_| home.to_owned())
    }

    /// What the daemon says about a thread, and a connection to it, hold for one home only: a
    /// lane that registers another home starts over.
    #[implements("FR-075-AC-10")]
    pub(super) fn thread_key(&self, session: &SessionId, home: Option<&Path>) -> String {
        format!("{session} {}", self.lane_home(home).display())
    }

    /// The least time between two looks at a thread in `home`: a home that the shared daemon
    /// does not serve needs a server started for each.
    pub(super) fn look_every(&self, home: Option<&Path>) -> Duration {
        if home.is_some_and(|home| !self.serves(home)) {
            ROLE_CHECK_EVERY
        } else {
            Duration::ZERO
        }
    }

    /// Connects to the app server of `home`, by default the shared daemon, for answers of
    /// at most `max_frame` bytes. A home of its own needs a server started first, so the
    /// watcher's loop never calls this for one.
    #[implements("FR-075-AC-10")]
    pub(super) fn open_home(
        &self,
        home: Option<&Path>,
        max_frame: usize,
    ) -> Result<Opened, OpenError> {
        let own = home.filter(|home| !self.serves(home));
        let server = own
            .map(|home| QueueServer::start(self.launch, home))
            .transpose()
            .map_err(OpenError::Server)?;
        let endpoint = server
            .as_ref()
            .map_or(self.socket_path.as_path(), QueueServer::socket);
        let mut socket = self
            .connect(endpoint, max_frame)
            .map_err(OpenError::Connect)?;
        initialize(&mut socket, own).map_err(OpenError::Initialize)?;
        if own.is_some_and(|home| !QueueServer::matches_home(socket.get_ref(), home)) {
            return Err(OpenError::OtherHome);
        }
        Ok(Opened {
            socket,
            _server: server,
        })
    }

    /// Keeps the connection a readiness check opened outside the tick, for the submission
    /// that follows in the same tick. `key` is the thread's [`CodexDeliverer::thread_key`].
    pub(super) fn keep_opened(&self, key: String, opened: Opened) {
        self.kept
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, (Instant::now(), opened));
    }

    /// Closes the kept connections that no submission took.
    pub(super) fn drop_unused(&self) {
        self.kept
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// A connection for one submission to `session` in `home`: the one that a readiness
    /// check of the same thread in the same home opened.
    #[implements("FR-075-AC-15")]
    pub(super) fn opened(&self, session: &SessionId, home: &Path) -> Result<Opened, Refusal> {
        let kept = self
            .kept
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.thread_key(session, Some(home)));
        match kept {
            Some((at, opened)) if at.elapsed() < FRESH => Ok(opened),
            _ => self
                .open_home(Some(home), MAX_FRAME_BYTES)
                .map_err(OpenError::refusal),
        }
    }

    /// What `read` says about the home of the Codex process in `pane`, read outside the
    /// tick.
    #[implements("FR-075-AC-15")]
    pub(crate) fn home_of(
        &self,
        pane: &PaneId,
        session: &SessionId,
        read: HomeJob,
    ) -> Result<Option<PathBuf>, DeliverError> {
        self.homes
            .ask(&format!("{pane} {session}"), Duration::ZERO, read)
            .unwrap_or_else(|| {
                Err(DeliverError::Postponed(
                    "Herdr has not named the lane's Codex process yet".into(),
                ))
            })
    }
}
