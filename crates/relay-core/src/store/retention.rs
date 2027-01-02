// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! M22 reported-first sender notices and dead-letter tombstones.

use ix_trace_rs::implements;
use redis::{Commands, streams::StreamRangeReply};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{Relay, Result, decode, encode, inflight::script};
use crate::{Address, AgentName, DirectoryRead, receipts::ReceiptOutcome};

const P12_AGE_MS: i64 = 30 * 24 * 60 * 60 * 1_000;
static PURGE_REPORTED: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    script(
        include_str!("lua/common.lua"),
        include_str!("lua/m22_purge_reported.lua"),
    )
});

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum M22ReportState {
    Reported,
    SenderUnreachable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct M22ReportRecord {
    event_type: String,
    state: M22ReportState,
    original_id: String,
    sender: String,
    recipient: String,
    reason: String,
    retained_at_ms: i64,
    reported_at_ms: Option<i64>,
    notification_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct M22RetainedRecord {
    event_type: String,
    original_id: String,
    sender: String,
    recipient: String,
    reason: String,
    retained_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct M22Tombstone {
    event_type: String,
    original_id: String,
    reason: String,
    reported_state: M22ReportState,
    retained_at_ms: i64,
    purged_at_ms: i64,
}

impl Relay {
    /// Inspect retained dead letters, create exactly one notice intent or an
    /// unreachable record, then purge only reported originals by P12 age/count.
    #[implements("FR-1585-M22-T10", "FR-1585-M22-T11", "FR-1585-M22-T12")]
    pub(super) fn maintain_m22_dead_letters(&mut self, recipient: &AgentName) -> Result<()> {
        let dead_key = self.keys.dead_letter_key(recipient);
        let rows: Vec<Vec<u8>> = redis::cmd("LRANGE")
            .arg(&dead_key)
            .arg(0)
            .arg(-1)
            .query(&mut self.conn)?;
        if rows.is_empty() {
            return Ok(());
        }
        let events: StreamRangeReply = redis::cmd("XRANGE")
            .arg(self.keys.receipt_stream_key())
            .arg("-")
            .arg("+")
            .arg("COUNT")
            .arg(crate::receipts::RECEIPT_EVENT_CAP)
            .query(&mut self.conn)?;
        let event_values = events
            .ids
            .iter()
            .filter_map(|row| row.get::<String>("event"))
            .filter_map(|raw| serde_json::from_str::<crate::receipts::ReceiptEvent>(&raw).ok())
            .collect::<Vec<_>>();
        let now = self.relay_now_ms()?;
        let outbox = self.keys.validity_notices_key();
        self.key_type(&outbox, "hash")?;
        for raw in &rows {
            let (message, metadata) = match super::receipts::decode_delivery_entry(raw) {
                Ok((message, Some(metadata))) => (message, metadata),
                Ok((_, None)) | Err(_) => {
                    let digest = Sha256::digest(raw);
                    let mut identity = String::from("undecodable:");
                    for byte in digest {
                        use std::fmt::Write as _;
                        let _ = write!(&mut identity, "{byte:02x}");
                    }
                    let record = M22ReportRecord {
                        event_type: "M22-T18 undecodable sender_unreachable".into(),
                        state: M22ReportState::SenderUnreachable,
                        original_id: identity.clone(),
                        sender: String::new(),
                        recipient: recipient.to_string(),
                        reason: "undecodable".into(),
                        retained_at_ms: now,
                        reported_at_ms: Some(now),
                        notification_id: None,
                    };
                    let _: bool = self.conn.hset_nx(
                        self.keys.receipt_meta_key(),
                        format!("m22:report:{identity}"),
                        encode(&record),
                    )?;
                    continue;
                }
            };
            let receipt_id = metadata.original.clone();
            let marker_key = format!("m22:report:{receipt_id}");
            if self
                .conn
                .hexists::<_, _, bool>(self.keys.receipt_meta_key(), &marker_key)?
            {
                continue;
            }
            let retained: Option<String> = self.conn.hget(
                self.keys.receipt_meta_key(),
                format!("m22:retained:{receipt_id}"),
            )?;
            let source = if let Some(retained) = retained {
                decode::<M22RetainedRecord>(&self.keys.receipt_meta_key(), &retained)?
            } else {
                let Some(dead_event) = event_values.iter().find(|event| {
                    event.original_id == receipt_id && event.outcome == ReceiptOutcome::DeadLettered
                }) else {
                    continue;
                };
                M22RetainedRecord {
                    event_type: "E104 message.dead_lettered".into(),
                    original_id: receipt_id.clone(),
                    sender: message.from.to_string(),
                    recipient: recipient.to_string(),
                    reason: dead_event
                        .reason
                        .clone()
                        .unwrap_or_else(|| "unknown".into()),
                    retained_at_ms: dead_event.observed_at_ms,
                }
            };
            let reason = source.reason.clone();
            let address = match message.from.as_str().parse::<Address>() {
                Ok(address) => address,
                Err(_) => {
                    self.store_unreachable(
                        &receipt_id,
                        &message.from,
                        recipient,
                        &reason,
                        source.retained_at_ms,
                    )?;
                    continue;
                }
            };
            let Some((sender, _)) = self.current_registration_at_address(&address)? else {
                self.store_unreachable(
                    &receipt_id,
                    &message.from,
                    recipient,
                    &reason,
                    source.retained_at_ms,
                )?;
                continue;
            };
            let DirectoryRead::Unique(directory) = self.directory_recipient(&address)? else {
                continue;
            };
            if directory.registration.name != sender.binding.queue
                || directory.proof.binding.as_ref() != Some(&sender.binding)
            {
                continue;
            }
            let notice = crate::validity::ExpiryNotice {
                reason: crate::validity::ExpiryNoticeReason::DeadLetter,
                original_id: receipt_id.clone(),
                sender: message.from.clone(),
                sender_queue: Some(sender.binding.queue.clone()),
                target: recipient.clone(),
                expires_at_ms: source.retained_at_ms,
                detail: Some(reason),
            };
            let _: bool = self.conn.hset_nx(&outbox, &receipt_id, encode(&notice))?;
        }
        self.purge_reported_prefix(recipient, &rows, now)
    }

    fn store_unreachable(
        &mut self,
        receipt_id: &str,
        sender: &AgentName,
        recipient: &AgentName,
        reason: &str,
        retained_at_ms: i64,
    ) -> Result<()> {
        let record = M22ReportRecord {
            event_type: "M22-T11 sender_unreachable".into(),
            state: M22ReportState::SenderUnreachable,
            original_id: receipt_id.to_owned(),
            sender: sender.to_string(),
            recipient: recipient.to_string(),
            reason: reason.to_owned(),
            retained_at_ms,
            reported_at_ms: Some(self.relay_now_ms()?),
            notification_id: None,
        };
        let _: bool = self.conn.hset_nx(
            self.keys.receipt_meta_key(),
            format!("m22:report:{receipt_id}"),
            encode(&record),
        )?;
        Ok(())
    }

    fn purge_reported_prefix(
        &mut self,
        recipient: &AgentName,
        rows: &[Vec<u8>],
        now: i64,
    ) -> Result<()> {
        let dead = self.keys.dead_letter_key(recipient);
        for raw in rows {
            let metadata = match super::receipts::decode_delivery_entry(raw) {
                Ok((_, Some(metadata))) => metadata,
                _ => break,
            };
            let report_key = format!("m22:report:{}", metadata.original);
            let Some(report_raw): Option<String> =
                self.conn.hget(self.keys.receipt_meta_key(), &report_key)?
            else {
                break;
            };
            let report: M22ReportRecord = decode(&self.keys.receipt_meta_key(), &report_raw)?;
            let tombstone = M22Tombstone {
                event_type: "E140 retention.expired".into(),
                original_id: metadata.original.clone(),
                reason: report.reason.clone(),
                reported_state: report.state.clone(),
                retained_at_ms: report.retained_at_ms,
                purged_at_ms: now,
            };
            let removed: i64 = redis::cmd("EVAL")
                .arg(PURGE_REPORTED.as_str())
                .arg(2)
                .arg(&dead)
                .arg(self.keys.receipt_meta_key())
                .arg(raw)
                .arg(&metadata.original)
                .arg(now)
                .arg(P12_AGE_MS)
                .arg(crate::DEAD_LETTER_CAP)
                .arg(encode(&tombstone))
                .arg(report.sender)
                .arg(report.recipient)
                .arg(self.keys.receipt_stream_key())
                .arg(self.keys.receipt_meta_key())
                .query(&mut self.conn)?;
            if removed != 1 {
                break;
            }
        }
        Ok(())
    }

    /// Mark the sender notice reported only after its idempotent queue write.
    pub(super) fn mark_m22_reported(
        &mut self,
        notice: &crate::validity::ExpiryNotice,
        notification_id: &str,
    ) -> Result<()> {
        let record = M22ReportRecord {
            event_type: "E366 message.sender_notified".into(),
            state: M22ReportState::Reported,
            original_id: notice.original_id.clone(),
            sender: notice.sender.to_string(),
            recipient: notice.target.to_string(),
            reason: notice.detail.clone().unwrap_or_else(|| "unknown".into()),
            retained_at_ms: notice.expires_at_ms,
            reported_at_ms: Some(self.relay_now_ms()?),
            notification_id: Some(notification_id.to_owned()),
        };
        let _: usize = self.conn.hset(
            self.keys.receipt_meta_key(),
            format!("m22:report:{}", notice.original_id),
            encode(&record),
        )?;
        Ok(())
    }

    pub(super) fn mark_m22_notice_unreachable(
        &mut self,
        notice: &crate::validity::ExpiryNotice,
    ) -> Result<()> {
        let record = M22ReportRecord {
            event_type: "M22-T11 sender_unreachable".into(),
            state: M22ReportState::SenderUnreachable,
            original_id: notice.original_id.clone(),
            sender: notice.sender.to_string(),
            recipient: notice.target.to_string(),
            reason: notice.detail.clone().unwrap_or_else(|| "unknown".into()),
            retained_at_ms: notice.expires_at_ms,
            reported_at_ms: Some(self.relay_now_ms()?),
            notification_id: None,
        };
        let _: bool = self.conn.hset_nx(
            self.keys.receipt_meta_key(),
            format!("m22:report:{}", notice.original_id),
            encode(&record),
        )?;
        Ok(())
    }
}
