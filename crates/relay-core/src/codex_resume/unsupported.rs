// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

use std::{io, path::Path};

use super::{ResumeSite, VerifiedResume};
use crate::work::WorkBinding;

/// Resume attestation requires the local Linux process identity.
pub fn prepare(_: &WorkBinding, _: &Path, _: &Path, _: &Path, _: &str) -> io::Result<String> {
    Err(io::ErrorKind::Unsupported.into())
}

/// Resume attestation requires the local Linux process identity.
pub fn attest(_: &str, _: u32) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// The Linux proof is not available on this platform.
pub const fn requires_resume_proof(_: u32) -> io::Result<bool> {
    Ok(false)
}

/// The Linux proof is not available on this platform.
pub const fn verify(_: &ResumeSite<'_>) -> io::Result<Option<VerifiedResume>> {
    Ok(None)
}
