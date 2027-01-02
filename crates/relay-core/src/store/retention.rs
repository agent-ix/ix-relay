// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! M22 reported-first sender notices and dead-letter tombstones.

use ix_trace_rs::implements;
use redis::Commands;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{Relay, Result, decode, encode, inflight::script};
use crate::{Address, AgentName, DirectoryRead};

const P12_AGE_MS: i64 = 30 * 24 * 60 * 60 * 1_000;
const M22_DEAD_LETTER_PAGE: usize = 128;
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
        let dead_len: usize = redis::cmd("LLEN").arg(&dead_key).query(&mut self.conn)?;
        if dead_len == 0 {
            return Ok(());
        }
        let now = self.relay_now_ms()?;
        let outbox = self.keys.validity_notices_key();
        self.key_type(&outbox, "hash")?;
        let mut offset = 0_usize;
        loop {
            let page: Vec<Vec<u8>> = redis::cmd("LRANGE")
                .arg(&dead_key)
                .arg(offset)
                .arg(offset + M22_DEAD_LETTER_PAGE - 1)
                .query(&mut self.conn)?;
            if page.is_empty() {
                break;
            }
            let page_len = page.len();
            for raw in &page {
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
                let Some(retained) = retained else {
                    // Legacy rows without the writer's persisted M22 custody
                    // marker cannot be safely reported or assigned an age.
                    continue;
                };
                let source = decode::<M22RetainedRecord>(&self.keys.receipt_meta_key(), &retained)?;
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
            offset += page_len;
            if page_len < M22_DEAD_LETTER_PAGE {
                break;
            }
        }
        self.purge_reported_prefix(recipient, now)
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

    fn purge_reported_prefix(&mut self, recipient: &AgentName, now: i64) -> Result<()> {
        let dead = self.keys.dead_letter_key(recipient);
        let mut offset = 0_usize;
        loop {
            let rows: Vec<Vec<u8>> = redis::cmd("LRANGE")
                .arg(&dead)
                .arg(offset)
                .arg(offset + M22_DEAD_LETTER_PAGE - 1)
                .query(&mut self.conn)?;
            if rows.is_empty() {
                break;
            }
            let mut removed_from_page = 0_usize;
            for raw in &rows {
                let metadata = match super::receipts::decode_delivery_entry(raw) {
                    Ok((_, Some(metadata))) => metadata,
                    // A corrupt original stays retained, but does not block later
                    // independently reported rows from reaching their P12 check.
                    _ => continue,
                };
                let report_key = format!("m22:report:{}", metadata.original);
                let Some(report_raw): Option<String> =
                    self.conn.hget(self.keys.receipt_meta_key(), &report_key)?
                else {
                    continue;
                };
                let report: M22ReportRecord =
                    match decode(&self.keys.receipt_meta_key(), &report_raw) {
                        Ok(report) => report,
                        Err(_) => continue,
                    };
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
                    continue;
                }
                removed_from_page += 1;
            }
            if removed_from_page > 0 {
                offset = offset.saturating_sub(removed_from_page);
            } else {
                offset += rows.len();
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
