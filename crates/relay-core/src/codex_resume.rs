// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Local native evidence for a declared Codex lead resumed into the same pane.
//!
//! Callers must establish the exact current Herdr placement and absence of a
//! native session report before using this evidence. A receipt describes one
//! launched process incarnation and cannot create a Relay registration.

use std::path::{Path, PathBuf};

use crate::{MachineName, PaneId, SessionId};

/// Exact local placement selected independently by the caller.
pub struct ResumeSite<'a> {
    /// Machine owning the Herdr server.
    pub machine: &'a MachineName,
    /// Full address of the pane's current lane.
    pub lane: &'a str,
    /// Herdr pane selected in the caller's current observation.
    pub pane: &'a PaneId,
    /// Unix socket of the server that supplied the observation.
    pub socket: &'a Path,
    /// Exact Codex foreground PID from that pane.
    pub process_id: u32,
}

/// Verified native launch of an already existing Codex thread.
#[derive(Debug)]
pub struct VerifiedResume {
    /// Exact program named by the protected generated role.
    pub program: String,
    /// Thread named in the native shell completion.
    pub session: SessionId,
    /// Protected, configured Codex home belonging to the live process.
    pub home: PathBuf,
    /// Native turn containing the completed shell command.
    pub turn_id: String,
}

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{attest, prepare, requires_resume_proof, verify};

#[cfg(not(target_os = "linux"))]
mod unsupported;
#[cfg(not(target_os = "linux"))]
pub use unsupported::{attest, prepare, requires_resume_proof, verify};
