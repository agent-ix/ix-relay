// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Agent-IX

//! Opt-in delivery of program build wakes to a separate inbox.

use ix_trace_rs::implements;
use serde::{Deserialize, Serialize};

use super::{Relay, Result, encode, keys::Keys};
use crate::{
    Address, Error, assignment::lane_address, program::ProgramDocError, work::WorkBinding,
};

const READY_MS: u32 = 10_000;

#[derive(Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
pub(super) enum WakeRoute {
    Shared,
    Scoped,
}

impl WakeRoute {
    pub(super) fn configured() -> Result<Self> {
        match std::env::var("IX_RELAY_CODEX_WAKE_ROUTE") {
            Err(std::env::VarError::NotPresent) => Ok(Self::Shared),
            Ok(route) if route == "scoped" => Ok(Self::Scoped),
            _ => Err(Error::InvalidCodexWakeRoute),
        }
    }
}

/// Exact readiness from the consumer of a single program's wake mailbox.
pub(super) struct ScopedWakeReady {
    pub(super) key: String,
    pub(super) owner: String,
}

impl Relay {
    /// Namespace for one program's dedicated build wake inbox and receipts.
    /// Use the same Redis server and database as the relay connection.
    ///
    /// # Errors
    /// The program name is invalid.
    #[implements("FR-078-AC-6")]
    pub fn scoped_codex_wake_prefix(&self, program: &str) -> Result<String> {
        if !crate::program::is_program_name(program) {
            return Err(ProgramDocError::InvalidName.into());
        }
        Ok(self.keys.scoped_codex_wake_prefix(program))
    }

    /// Advertise a scoped consumer for an explicit same-host program lane. The caller
    /// must observe the genuine current coordinator process before advertising.
    ///
    /// # Errors
    /// An identity is invalid or relay state is unavailable.
    #[implements("FR-078-AC-5", "FR-1575-AC-2", "FR-1576-AC-2")]
    pub fn renew_scoped_codex_wake(
        &mut self,
        program: &str,
        lane: &str,
        coordinator: &WorkBinding,
    ) -> Result<bool> {
        coordinator.validate()?;
        let address = lane_address(lane)?;
        let program_prefix = self.scoped_codex_wake_prefix(program)?;
        if address.server() != coordinator.machine.as_str() {
            return Ok(false);
        }
        let ready = Keys::new(program_prefix).codex_wake_ready_key(&address);
        let Some(proof) = self.codex_wake_session_cut(coordinator)? else {
            return Ok(false);
        };
        let keys = [
            self.keys.machine_authority_key(),
            self.keys.program_doc_key(program),
        ];
        self.watched_handoff(&keys, |relay| {
            if relay
                .codex_wake_program_revision(program, &address, coordinator)?
                .is_none()
                || !relay.codex_wake_session_at_cut(coordinator, &proof)?
            {
                return Ok(false);
            }
            let mut transaction = redis::pipe();
            transaction
                .atomic()
                .cmd("SET")
                .arg(&ready)
                .arg(scoped_owner(coordinator))
                .arg("PX")
                .arg(READY_MS)
                .ignore();
            relay.commit_codex_wake_commands(&transaction, &proof.fences)
        })
    }

    pub(super) fn scoped_codex_wake_ready(
        &self,
        program: &str,
        lane: &str,
        coordinator: &WorkBinding,
    ) -> Result<ScopedWakeReady> {
        let address = lane_address(lane)?;
        let keys = Keys::new(self.scoped_codex_wake_prefix(program)?);
        Ok(ScopedWakeReady {
            key: keys.codex_wake_ready_key(&address),
            owner: scoped_owner(coordinator),
        })
    }

    pub(super) fn scoped_codex_wake_ready_now(
        &mut self,
        expected: &ScopedWakeReady,
    ) -> Result<bool> {
        let actual: Option<String> = redis::cmd("GET").arg(&expected.key).query(&mut self.conn)?;
        Ok(actual.as_deref() == Some(&expected.owner))
    }

    pub(super) fn codex_wake_program_revision(
        &mut self,
        program: &str,
        lane: &Address,
        coordinator: &WorkBinding,
    ) -> Result<Option<u64>> {
        let Some(document) = self.program_doc(program)? else {
            return Ok(None);
        };
        let coordinator_lane = lane_address(&coordinator.address)?;
        let matches = |address: &serde_json::Value, expected: &Address| {
            address
                .as_str()
                .and_then(|address| lane_address(address).ok())
                .is_some_and(|address| &address == expected)
        };
        Ok((matches(&document.body["coordinator"], &coordinator_lane)
            && document.body["lanes"]
                .as_array()
                .is_some_and(|lanes| lanes.iter().any(|entry| matches(&entry["address"], lane))))
        .then_some(document.revision))
    }
}

fn scoped_owner(coordinator: &WorkBinding) -> String {
    encode(&WorkBinding {
        address: coordinator.address.to_lowercase(),
        ..coordinator.clone()
    })
}
