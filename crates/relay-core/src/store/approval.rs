// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Fixed-ticket replenishment. Policy and readiness live in ix-board.

use std::{collections::BTreeMap, sync::LazyLock};

use ix_trace_rs::implements;
use redis::Commands;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::{
    Relay, Result, decode_bytes, encode,
    keys::Keys,
    lane::{revision_key, scope_reply},
};
use crate::{
    AgentName, LaneScope, ProgramDoc,
    assignment::{AssignError, Assigned, lane_address},
    program::validate_program_write,
    scope::{is_ticket_id, validate_lane_scope},
};

static APPROVE: LazyLock<String> = LazyLock::new(|| {
    super::inflight::script(
        include_str!("lua/common.lua"),
        concat!(
            include_str!("lua/coord.lua"),
            "\n",
            include_str!("lua/lane_key.lua"),
            "\n",
            include_str!("lua/scope_write.lua"),
            "\n",
            include_str!("lua/assign.lua"),
            "\n",
            include_str!("lua/recovery_pop.lua"),
            "\n",
            include_str!("lua/approve.lua")
        ),
    )
});

#[derive(Deserialize)]
struct Queue {
    approval_id: String,
    approved_by: String,
    tickets: Vec<String>,
    lanes: Vec<String>,
}

impl Queue {
    #[implements("FR-079-AC-3")]
    fn read(doc: &ProgramDoc, name: &str) -> Result<Self> {
        let denied = AssignError::ApprovalChanged;
        let queues = doc
            .body
            .pointer("/automation/queues")
            .and_then(serde_json::Value::as_array)
            .ok_or(denied.clone())?;
        let mut matches = queues.iter().filter(|q| q["name"] == name);
        let selected: Self = serde_json::from_value(matches.next().ok_or(denied.clone())?.clone())
            .map_err(|_| denied.clone())?;
        if doc.body["program"] != doc.name
            || name.is_empty()
            || matches.next().is_some()
            || selected.approval_id.trim().is_empty()
            || queues
                .iter()
                .filter(|q| q["approval_id"] == selected.approval_id)
                .count()
                != 1
            || !selected.tickets.iter().all(|id| is_ticket_id(id))
        {
            return Err(denied.into());
        }
        Ok(selected)
    }

    #[implements("FR-079-AC-4")]
    fn field(&self) -> String {
        format!("spent:{}", self.approval_id)
    }
}

impl Relay {
    /// Tickets already consumed by this approval, including after a manual
    /// scope clear. This read is advisory. The append checks again atomically.
    ///
    /// # Errors
    /// Invalid program or queue, undecodable consumption record, or Redis failure.
    #[implements("FR-079-AC-4")]
    pub fn spent_approvals(&mut self, program: &ProgramDoc, queue: &str) -> Result<Vec<String>> {
        validate_program_write(&program.name, &program.body, &program.updated_by)?;
        let selected = Queue::read(program, queue)?;
        let key = self.keys.program_doc_key(&program.name);
        let raw: Option<Vec<u8>> = self.conn.hget(&key, selected.field())?;
        let Some(raw) = raw else {
            return Ok(Vec::new());
        };
        let spent: BTreeMap<String, bool> = decode_bytes(&key, &raw)?;
        Ok(selected
            .tickets
            .into_iter()
            .filter(|id| spent.contains_key(id))
            .collect())
    }

    /// Append to the current scope from one fixed approval. Supply the full
    /// proposed scope and the revision from [`Relay::lane_scope_versioned`].
    /// The trusted program orchestrator checks readiness, inventory, caller
    /// authority and process identity. No mail is enqueued. The scope event
    /// invalidates the watcher's evidence and recovery owns delivery.
    /// Pass the original [`Relay::lane_scopes`] snapshot used for membership
    /// expansion with registry spellings intact.
    ///
    /// # Errors
    /// Refuses stale approvals, non-appends, changed occupants, paused lanes,
    /// pending mail, ownership conflicts, invalid records and Redis failures.
    #[implements("FR-079-AC-3", "FR-079-AC-4", "FR-079-AC-5")]
    #[allow(
        clippy::too_many_arguments,
        reason = "each argument is an independent check on the proposed assignment"
    )]
    pub fn assign_approved(
        &mut self,
        lane: &str,
        scope: &LaneScope,
        target: &AgentName,
        process_id: u32,
        expected_revision: u64,
        program: &ProgramDoc,
        queue: &str,
        observed: &BTreeMap<String, LaneScope>,
    ) -> Result<Assigned> {
        validate_lane_scope(scope)?;
        let body = validate_program_write(&program.name, &program.body, &program.updated_by)?;
        let approved = Queue::read(program, queue)?;
        let asked = lane_address(lane)?;
        let author = lane_address(&scope.set_by)?;
        let planner = lane_address(&approved.approved_by)?;
        let matches = |v: &serde_json::Value| v.as_str().and_then(|s| lane_address(s).ok());
        if process_id == 0
            || author == asked
            || matches(&program.body["orchestrator"]) != Some(author)
            || matches(&program.body["planner"]) != Some(planner)
            || !program.body["lanes"].as_array().is_some_and(|lanes| {
                lanes
                    .iter()
                    .any(|l| matches(&l["address"]).as_ref() == Some(&asked))
            })
            || !approved
                .lanes
                .iter()
                .any(|l| lane_address(l).as_ref() == Ok(&asked))
        {
            return Err(AssignError::ApprovalChanged.into());
        }
        let Some((lane, false)) = self.registry_lane(&asked)? else {
            return Err(AssignError::UnknownLane(asked.to_string()).into());
        };
        let agents = self.keys.machine_authority_key();
        let crate::DirectoryRead::Unique(recipient) = self.directory_recipient(&lane)? else {
            return Err(AssignError::SessionChanged(lane.to_string()).into());
        };
        if recipient.registration.name != *target {
            return Err(AssignError::SessionChanged(lane.to_string()).into());
        }
        let proof = encode(&recipient.fences);
        let reg = recipient.registration;
        let ids = reg
            .verified_place()
            .and_then(|p| p.herdr_ids.as_ref())
            .ok_or_else(|| AssignError::SessionChanged(lane.to_string()))?;
        if reg.full_address().as_ref() != Some(&lane)
            || reg.name != *target
            || reg.session_id.as_ref() != Some(&ids.session_id)
            || AgentName::for_session(&reg.machine, &ids.session_id) != *target
        {
            return Err(AssignError::SessionChanged(lane.to_string()).into());
        }
        let lane = lane.to_string();
        let stored = LaneScope {
            set_at_ms: self.relay_now_ms()?,
            ..scope.clone()
        };
        let claim = format!(
            "{:x}",
            Sha256::digest(encode(&(
                "approval",
                &program.name,
                program.revision,
                &approved.approval_id,
                &lane,
                target,
                process_id,
                expected_revision,
                &scope.refs,
                &scope.description,
                &scope.set_by,
            )))
        );
        let scopes = self.keys.lane_scope_key();
        let scoped_keys = Keys::new(self.keys.scoped_codex_wake_prefix(&program.name));
        let membership: BTreeMap<_, _> = observed
            .iter()
            .map(|(address, held)| {
                (
                    address,
                    held.refs
                        .iter()
                        .map(|r| (&r.kind, &r.id))
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        let reply = redis::Script::new(APPROVE.as_str())
            .key(self.keys.program_doc_key(&program.name))
            .key(
                self.keys
                    .work_activity_key(&reg.machine, &ids.session_id, process_id),
            )
            .key(agents)
            .key(self.keys.lane_pause_key())
            .key(self.keys.inbox_key(target))
            .key(self.keys.inflight_key(target))
            .key(scoped_keys.inbox_key(target))
            .key(scoped_keys.inflight_key(target))
            .key(self.keys.coord_events_key())
            .key(&scopes)
            .key(self.keys.scope_move_defects_key())
            .key(self.keys.scope_versions_key())
            .arg(program.revision)
            .arg(body)
            .arg(approved.field())
            .arg(encode(&approved.tickets))
            .arg(program.updated_at_ms)
            .arg(target.as_str())
            .arg(&lane)
            .arg(encode(&stored))
            .arg(expected_revision)
            .arg(claim)
            .arg(proof)
            .arg(revision_key(&lane))
            .arg(self.lane_spellings(true)?)
            .arg(encode(&membership))
            .invoke(&mut self.conn)?;
        let raw = scope_reply(reply)?.ok_or(AssignError::StaleScope)?;
        Ok(Assigned {
            lane,
            recipients: vec![],
            scope: super::decode(&scopes, &raw)?,
        })
    }
}
