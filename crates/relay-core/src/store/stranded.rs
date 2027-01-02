// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Stranded observations request owning lifecycle/custody decisions.
//! M22 alone confirms an original's delivery settlement.
use super::{Relay, Result};
use crate::{
    Registration,
    machine::{Rejection, RejectionCode},
    native_start::RegistrationObservationKind,
};
use ix_trace_rs::implements;
/// Readback of original custody handling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Buried {
    /// M22 confirmed the originals' final disposition.
    Done(usize),
    /// No original custody completion has been confirmed.
    Changed,
    /// Original custody includes an open attempt.
    InFlight,
}
impl Relay {
    /// Observe a successor without forwarding or recreating an original.
    #[implements("FR-1576-AC-1", "FR-1576-AC-3")]
    pub fn forward_stranded(
        &mut self,
        from: &Registration,
        to: &Registration,
    ) -> Result<Option<usize>> {
        self.forward_stranded_between(from, to, |_| Ok(()))
    }
    pub(super) fn forward_stranded_between(
        &mut self,
        from: &Registration,
        to: &Registration,
        between: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<Option<usize>> {
        if from.name == to.name {
            return Ok(None);
        }
        let Some(current) = self.machine_metadata(&from.name)? else {
            return Ok(None);
        };
        if current != *from {
            return Ok(None);
        }
        between(self)?;
        // A display address is no replacement intent. The owner must establish
        // the actual successor before reserving its exact M22 custody request.
        self.normalize_registration_observation(RegistrationObservationKind::Topology, from)?;
        Err(Rejection::new(
            RejectionCode::EvidenceUnknown,
            "M22 original successor-custody acknowledgement unavailable",
        )
        .into())
    }
    /// Ask retention for final custody evidence; last-seen grants none.
    #[implements("FR-1576-AC-1", "FR-1576-AC-3")]
    pub fn dead_letter_stranded(&mut self, seen: &Registration) -> Result<Buried> {
        self.dead_letter_stranded_between(seen, |_| Ok(()))
    }
    pub(super) fn dead_letter_stranded_between(
        &mut self,
        seen: &Registration,
        between: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<Buried> {
        let Some(current) = self.machine_metadata(&seen.name)? else {
            return Ok(Buried::Changed);
        };
        if current != *seen {
            return Ok(Buried::Changed);
        }
        between(self)?;
        self.normalize_registration_observation(RegistrationObservationKind::Prune, seen)?;
        // A pruned registration does not settle an original mail operation.
        Ok(Buried::Changed)
    }
}
