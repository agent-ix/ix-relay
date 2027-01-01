// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! One continuation per assignment and stable duty transition, across every host.

use super::{
    LOG_CAP, Relay, Result, codex_wake_route::ScopedWakeReady, decode_bytes, encode, keys::Keys,
    lane::revision_key,
};
use crate::{AgentName, DirectoryRead, Message, PaneId, SessionId, Target, work::WorkBinding};
use ix_trace_rs::implements;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

// A new spelling can appear between enqueue and pop. Redis only folds ASCII.
// Include every non-ASCII lowercase mapping that can participate in this
// particular lane key, even if that spelling was absent at enqueue time.
#[implements("FR-078-AC-3")]
fn folds(key: &str) -> String {
    static MAPPINGS: LazyLock<Vec<(char, String)>> = LazyLock::new(|| {
        ('\u{80}'..=char::MAX)
            .filter_map(|c| {
                let mut lower = c.to_lowercase();
                if lower.clone().eq(std::iter::once(c)) {
                    return None;
                }
                Some((c, lower.by_ref().collect()))
            })
            .collect()
    });
    let relevant: std::collections::BTreeMap<_, _> = MAPPINGS
        .iter()
        .filter(|(_, lower)| key.contains(lower))
        .map(|(c, lower)| (*c, lower))
        .collect();
    encode(&relevant)
}

static RECOVER: LazyLock<String> = LazyLock::new(|| {
    super::inflight::script(
        include_str!("lua/common.lua"),
        concat!(
            include_str!("lua/lane_key.lua"),
            "\nlocal wake_deadline = tonumber(ARGV[11])\n",
            "if wake_deadline > 0 and now_ms('') >= wake_deadline then return 0 end",
            "\n",
            include_str!("lua/recover.lua")
        ),
    )
});

/// A request is never a free-form prompt. Only the relay composes the reminder.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecoveryRequest {
    /// Wire protocol, currently 1.
    pub version: u8,
    /// Read-only rehearsal, Stop claim or post-turn reminder.
    pub mode: RecoveryMode,
    /// Registered program.
    pub program: String,
    /// Program document revision observed at evaluation.
    pub program_revision: u64,
    /// Full lead address.
    pub lane: String,
    /// Native harness session.
    pub session: SessionId,
    /// Verified pane.
    pub pane: PaneId,
    /// Native process incarnation.
    pub process_id: u32,
    /// Ordered ticket scope.
    pub assigned: Vec<String>,
    /// Original relay timestamp of this assignment.
    pub scope_set_at_ms: i64,
    /// Actionable member of the scope.
    pub ticket: String,
    /// Stable board-generated SHA-256 duty transition fingerprint.
    pub claim: String,
    /// Relay snapshot observation time.
    pub observed_at_ms: i64,
}

/// Each mode consults the same budget.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RecoveryMode {
    /// Inspect without spending the claim.
    Observe,
    /// Spend for a local Stop response.
    Claim,
    /// Spend and atomically queue one post-turn reminder.
    Wake,
}

/// A queued reminder is not evidence of delivery.
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RecoveryOutcome {
    /// No claim consumed.
    Eligible,
    /// Caller may emit one Stop block.
    Claimed,
    /// A reminder entered the verified inbox.
    Queued,
    /// Already spent by this or another host.
    Duplicate,
    /// Invalid evidence or no longer safe to wake.
    Refused,
}

pub(super) struct WakeDelivery<'a> {
    pub(super) deadline: i64,
    pub(super) scoped: Option<ScopedWakeDelivery<'a>>,
}

pub(super) struct ScopedWakeDelivery<'a> {
    pub(super) ready: &'a ScopedWakeReady,
    pub(super) lease_key: &'a str,
    pub(super) lease_id: &'a str,
    pub(super) lease_record: &'a str,
    pub(super) source_observed_at_ms: Option<i64>,
}

pub(super) struct RecoveryCut<'a> {
    pub(super) recipient: &'a crate::DirectoryRecipient,
    pub(super) fences: &'a [(String, super::PublicationFence)],
}

fn valid_request(req: &RecoveryRequest, binding: &WorkBinding, idle: bool, now: i64) -> bool {
    req.version == 1
        && crate::program::is_program_name(&req.program)
        && req.lane.eq_ignore_ascii_case(&binding.address)
        && req.process_id == binding.process_id
        && req.pane == binding.pane
        && req.session == binding.session
        && req.scope_set_at_ms > 0
        && req.scope_set_at_ms <= req.observed_at_ms
        && (0..=10_000).contains(&now.saturating_sub(req.observed_at_ms))
        && req.claim.len() == 64
        && req
            .claim
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && req.ticket.parse::<crate::TicketId>().is_ok()
        && req.assigned.contains(&req.ticket)
        && (req.mode == RecoveryMode::Claim || idle)
}

impl Relay {
    /// Recheck the native observation and take one shared claim. Never rebind a lane.
    ///
    /// # Errors
    /// Relay or validation failure. An uncertain reply is never a reason to send manually.
    #[implements("FR-078-AC-1", "FR-078-AC-2", "FR-078-AC-4")]
    pub fn recover_work(
        &mut self,
        req: &RecoveryRequest,
        binding: &WorkBinding,
        idle: bool,
    ) -> Result<RecoveryOutcome> {
        if req.mode != RecoveryMode::Wake || binding.kind != "codex" {
            return self.recover_work_inner(req, binding, idle, false, None);
        }
        let key = self.codex_wake_lane_key(&req.lane)?;
        self.watched_handoff(std::slice::from_ref(&key), |relay| {
            if relay.blocks_plain_codex_wake(&key, req, binding)? {
                return Ok(RecoveryOutcome::Refused);
            }
            relay.recover_work_inner(req, binding, idle, true, None)
        })
    }

    pub(super) fn recover_work_inner(
        &mut self,
        req: &RecoveryRequest,
        binding: &WorkBinding,
        idle: bool,
        watched: bool,
        wake_delivery: Option<WakeDelivery<'_>>,
    ) -> Result<RecoveryOutcome> {
        binding.validate()?;
        if !valid_request(req, binding, idle, self.relay_now_ms()?) {
            return Ok(RecoveryOutcome::Refused);
        }
        let address = crate::assignment::lane_address(&binding.address)?;
        let DirectoryRead::Unique(recipient) = self.directory_recipient(&address)? else {
            return Ok(RecoveryOutcome::Refused);
        };
        self.recover_work_at_cut_inner(
            req,
            binding,
            idle,
            watched,
            wake_delivery,
            RecoveryCut {
                recipient: &recipient,
                fences: &recipient.fences,
            },
        )
    }

    pub(super) fn recover_work_at_cut_inner(
        &mut self,
        req: &RecoveryRequest,
        binding: &WorkBinding,
        idle: bool,
        watched: bool,
        wake_delivery: Option<WakeDelivery<'_>>,
        cut: RecoveryCut<'_>,
    ) -> Result<RecoveryOutcome> {
        use RecoveryOutcome::{Claimed, Duplicate, Eligible, Queued, Refused};
        binding.validate()?;
        let now = self.relay_now_ms()?;
        if !valid_request(req, binding, idle, now) {
            return Ok(Refused);
        }
        let address = crate::assignment::lane_address(&binding.address)?;
        let recipient = cut.recipient;
        let target = AgentName::for_session(&binding.machine, &binding.session);
        let reg = &recipient.registration;
        if reg.name != target
            || reg.full_address().as_ref() != Some(&address)
            || reg.kind != binding.kind
            || reg
                .verified_place()
                .and_then(|p| p.herdr_ids.as_ref())
                .is_none_or(|ids| ids.pane != req.pane || ids.session_id != req.session)
        {
            return Ok(Refused);
        }
        let lane = self.scope_lane(&binding.address)?;
        let scoped = wake_delivery.as_ref().and_then(|wake| wake.scoped.as_ref());
        let check = match scoped {
            Some(wake) => format!(
                "Recheck {} with this command.\nix-board lead check --program {} --lane '{}' --build-wake codex-wake-v2:{}\n",
                req.ticket,
                req.program,
                binding.address.replace('\'', "'\\''"),
                wake.lease_id
            ),
            None => format!(
                "Recheck {} with ix-board lead check --program {} --lane <your verified lane>. ",
                req.ticket, req.program
            ),
        };
        let message = Message {
            from: "ix-board-recovery".parse()?,
            to: Target::Agent(binding.address.parse()?),
            text: format!(
                "{check}ALREADY_PROMPTED means this reminder was claimed. Even if next is null, \
                 find the named ticket in candidates. Only for CONTINUE or ALREADY_PROMPTED, \
                 verify its action and subject against current evidence and carry out that duty. \
                 Stop if absent, paused, withdrawn, blocked or uncertain."
            ),
            sent_at_ms: now,
            forwarded: false,
            assignment: None,
        };
        Self::validate_message(&message)?;
        let spellings = self.lane_spellings(true)?;
        let aliases = if req.mode == RecoveryMode::Wake {
            folds(&revision_key(&lane))
        } else {
            "{}".to_owned()
        };
        let scoped_keys = scoped
            .map(|_| self.scoped_codex_wake_prefix(&req.program).map(Keys::new))
            .transpose()?;
        let delivery_keys = scoped_keys.as_ref().unwrap_or(&self.keys);
        let inbox = self.keys.inbox_key(&target);
        let mut command = redis::cmd("EVAL");
        command
            .arg(RECOVER.as_str())
            .arg(17)
            .arg(delivery_keys.inbox_key(&target))
            .arg(delivery_keys.log_key())
            .arg(self.keys.machine_authority_key())
            .arg(self.keys.lane_pause_key())
            .arg(self.keys.lane_scope_key())
            .arg(self.keys.scope_versions_key())
            .arg(self.keys.program_doc_key(&req.program))
            .arg(
                self.keys
                    .work_activity_key(&binding.machine, &req.session, req.process_id),
            )
            .arg(self.keys.inflight_key(&target))
            .arg(self.keys.activity_last_key(&address))
            .arg(self.keys.health_watcher_key(&binding.machine))
            .arg(self.keys.work_events_key())
            .arg(self.keys.recovery_watcher_key(&binding.machine))
            .arg(&inbox)
            .arg(delivery_keys.inflight_key(&target))
            .arg(scoped.map_or(inbox.as_str(), |scoped| &scoped.ready.key))
            .arg(scoped.map_or(inbox.as_str(), |scoped| scoped.lease_key))
            .arg(encode(req))
            .arg(target.as_str())
            .arg(encode(&cut.fences))
            .arg(&lane)
            .arg(revision_key(&lane))
            .arg(spellings)
            .arg(encode(&message))
            .arg(LOG_CAP)
            .arg(req.program_revision)
            .arg(aliases)
            .arg(wake_delivery.as_ref().map_or(0, |wake| wake.deadline))
            .arg(scoped.map_or("", |scoped| &scoped.ready.owner))
            .arg(scoped.map_or("", |scoped| scoped.lease_id))
            .arg(scoped.map_or("", |scoped| scoped.lease_record))
            .arg(
                scoped
                    .and_then(|scoped| scoped.source_observed_at_ms)
                    .unwrap_or(0),
            )
            .arg(encode(&recipient.proof.binding))
            // The shared receipt prelude reads its keys from the final two arguments.
            .arg(delivery_keys.receipt_stream_key())
            .arg(delivery_keys.receipt_meta_key());
        let status: i64 = if watched {
            let reply: Option<(i64,)> = redis::pipe()
                .atomic()
                .add_command(command)
                .query(&mut self.conn)?;
            reply.map_or(0, |(status,)| status)
        } else {
            command.query(&mut self.conn)?
        };
        Ok(match status {
            1 => Eligible,
            2 => Claimed,
            3 => Queued,
            4 => Duplicate,
            _ => Refused,
        })
    }
}

impl Relay {
    /// Already used duty fingerprints. A duplicate lets the board skip spent
    /// duties in one read. No read authorizes a subsequent effect.
    ///
    /// # Errors
    /// Fails on an invalid lane, invalid stored state or a relay read failure.
    #[implements("FR-078-AC-2")]
    pub fn recovery_spent(&mut self, lane: &str) -> Result<Vec<String>> {
        let lane = self.scope_lane(lane)?;
        let key = self.keys.scope_versions_key();
        let raw: Option<Vec<u8>> = redis::Commands::hget(
            &mut self.conn,
            &key,
            format!("recover:{}", revision_key(&lane)),
        )?;
        let Some(raw) = raw else { return Ok(vec![]) };
        let map: std::collections::BTreeMap<String, serde_json::Value> = decode_bytes(&key, &raw)?;
        Ok(map
            .into_iter()
            .filter_map(|(key, v)| (v == true).then_some(key))
            .collect())
    }
}
