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
const M22_DEAD_LETTER_PAGE_BYTES: usize = 512 * 1024;
static READ_M22_PAGE: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    r#"
local len, rows, bytes = redis.call('LLEN', KEYS[1]), {}, 0
local first, limit = tonumber(ARGV[1]), tonumber(ARGV[2])
local byte_limit = tonumber(ARGV[3])
local high_water = tonumber(ARGV[4])
local reverse = ARGV[5] == 'reverse'
local start, finish, step
if reverse then
    finish = math.min(len, high_water)
    start = math.max(0, finish - limit)
    step = -1
else
    start = first
    finish = math.min(len, high_water, first + limit)
    step = 1
end
for index = reverse and (finish - 1) or start, reverse and start or (finish - 1), step do
    local row = redis.call('LINDEX', KEYS[1], index)
    if not row then break end
    local fingerprint = tostring(#row) .. ':' .. redis.sha1hex(row)
    if #row > byte_limit then
        if #rows > 0 then break end
        rows[#rows + 1] = { 'oversized', tostring(#row), tostring(index), fingerprint }
        break
    end
    if #rows > 0 and bytes + #row > byte_limit then break end
    rows[#rows + 1] = { 'row', row, tostring(index), fingerprint }
    bytes = bytes + #row
    if bytes >= byte_limit then break end
end
return rows
"#
    .to_owned()
});
static M22_ANCHOR: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    r#"
local row = redis.call('LINDEX', KEYS[1], tonumber(ARGV[1]))
if not row then return '' end
return tostring(#row) .. ':' .. redis.sha1hex(row)
"#
    .to_owned()
});
static ADVANCE_M22_CURSOR: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    script(
        include_str!("lua/common.lua"),
        r#"
local cursor = redis.call('HGET', KEYS[2], ARGV[1])
if ARGV[2] == '0' then
    if cursor then return 0 end
elseif cursor ~= ARGV[3] then
    return 0
end
local selected = ARGV[4]
local mode, boundary = ARGV[5], tonumber(ARGV[6])
local version = redis.call('HGET', KEYS[2], ARGV[8]) or '0'
if mode == 'report' then
    if version ~= ARGV[9] then
        local retry = cjson.decode(ARGV[11])
        retry.report_end = redis.call('LLEN', KEYS[1])
        selected = cjson.encode(retry)
    elseif boundary >= tonumber(ARGV[12]) then
        local purge = cjson.decode(ARGV[7])
        purge.purge_remaining = redis.call('LLEN', KEYS[1])
        selected = cjson.encode(purge)
    end
elseif mode == 'purge' then
    if version ~= ARGV[9] then
        local retry = cjson.decode(ARGV[11])
        retry.purge_remaining = redis.call('LLEN', KEYS[1])
        selected = cjson.encode(retry)
    elseif ARGV[10] == '1' then
        local retry = cjson.decode(ARGV[11])
        retry.purge_remaining = redis.call('LLEN', KEYS[1])
        selected = cjson.encode(retry)
    elseif tonumber(ARGV[13]) <= 0 then
        local report = cjson.decode(ARGV[7])
        report.report_end = redis.call('LLEN', KEYS[1])
        selected = cjson.encode(report)
    else
        selected = ARGV[4]
    end
else
    return redis.error_reply('invalid M22 cursor phase')
end
redis.call('HSET', KEYS[2], ARGV[1], selected)
return 1
"#,
    )
});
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum M22CursorPhase {
    Report,
    Purge,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct M22Cursor {
    phase: M22CursorPhase,
    offset: usize,
    #[serde(default)]
    anchor: Option<String>,
    #[serde(default)]
    report_end: usize,
    #[serde(default)]
    purge_remaining: usize,
}

struct M22PageEntry {
    raw: Option<Vec<u8>>,
    index: usize,
    fingerprint: String,
    oversized_len: Option<usize>,
}

fn decode_m22_page(rows: Vec<Vec<Vec<u8>>>) -> Result<Vec<M22PageEntry>> {
    let invalid = || crate::Error::InvalidName {
        name: "invalid M22 maintenance page row".into(),
    };
    rows.into_iter()
        .map(|mut row| {
            if row.len() != 4 {
                return Err(invalid());
            }
            let tag = String::from_utf8(std::mem::take(&mut row[0])).map_err(|_| invalid())?;
            let index = String::from_utf8(std::mem::take(&mut row[2]))
                .map_err(|_| invalid())?
                .parse::<usize>()
                .map_err(|_| invalid())?;
            let fingerprint =
                String::from_utf8(std::mem::take(&mut row[3])).map_err(|_| invalid())?;
            let (raw, oversized_len) = match tag.as_str() {
                "row" => (Some(std::mem::take(&mut row[1])), None),
                "oversized" => {
                    let length = String::from_utf8(std::mem::take(&mut row[1]))
                        .map_err(|_| invalid())?
                        .parse::<usize>()
                        .map_err(|_| invalid())?;
                    (None, Some(length))
                }
                _ => return Err(invalid()),
            };
            Ok(M22PageEntry {
                raw,
                index,
                fingerprint,
                oversized_len,
            })
        })
        .collect()
}

impl Relay {
    /// Inspect retained dead letters, create exactly one notice intent or an
    /// unreachable record, then advance one bounded report or purge page.
    #[implements("FR-1585-M22-T10", "FR-1585-M22-T11", "FR-1585-M22-T12")]
    pub(super) fn maintain_m22_dead_letters(&mut self, recipient: &AgentName) -> Result<()> {
        let dead_key = self.keys.dead_letter_key(recipient);
        let dead_len: usize = redis::cmd("LLEN").arg(&dead_key).query(&mut self.conn)?;
        if dead_len == 0 {
            let _: usize = self.conn.hdel(
                self.keys.receipt_meta_key(),
                format!("m22:cursor:{recipient}"),
            )?;
            return Ok(());
        }
        let now = self.relay_now_ms()?;
        let outbox = self.keys.validity_notices_key();
        self.key_type(&outbox, "hash")?;
        let meta_key = self.keys.receipt_meta_key();
        let cursor_key = format!("m22:cursor:{}", recipient);
        let version_key = format!("m22:dead-version:{}", recipient);
        let cursor_raw: Option<String> = self.conn.hget(&meta_key, &cursor_key)?;
        let cursor = cursor_raw
            .as_deref()
            .map(|raw| decode::<M22Cursor>(&meta_key, raw))
            .transpose()?
            .unwrap_or(M22Cursor {
                phase: M22CursorPhase::Report,
                offset: 0,
                anchor: None,
                report_end: dead_len,
                purge_remaining: 0,
            });
        let mut offset = cursor.offset;
        let mut report_end = if cursor.phase == M22CursorPhase::Report {
            if cursor.report_end == 0 {
                dead_len
            } else {
                cursor.report_end
            }
        } else {
            0
        };
        let purge_remaining = if cursor.phase == M22CursorPhase::Purge {
            if cursor.purge_remaining == 0 {
                dead_len
            } else {
                cursor.purge_remaining.min(dead_len)
            }
        } else {
            0
        };
        let mut invalid_anchor = offset > dead_len;
        if offset > dead_len {
            offset = 0;
        } else if offset > 0 {
            let previous: String = redis::cmd("EVAL")
                .arg(M22_ANCHOR.as_str())
                .arg(1)
                .arg(&dead_key)
                .arg(offset - 1)
                .query(&mut self.conn)?;
            if cursor.anchor.as_deref() != Some(previous.as_str()) {
                invalid_anchor = true;
                offset = 0;
            }
        }
        if cursor.phase == M22CursorPhase::Report && offset > report_end {
            offset = 0;
            invalid_anchor = true;
        }
        if invalid_anchor && cursor.phase == M22CursorPhase::Report {
            report_end = dead_len;
        }
        let page_wire: Vec<Vec<Vec<u8>>> = redis::cmd("EVAL")
            .arg(READ_M22_PAGE.as_str())
            .arg(1)
            .arg(&dead_key)
            .arg(offset)
            .arg(M22_DEAD_LETTER_PAGE)
            .arg(M22_DEAD_LETTER_PAGE_BYTES)
            .arg(if cursor.phase == M22CursorPhase::Report {
                report_end
            } else {
                purge_remaining
            })
            .arg(if cursor.phase == M22CursorPhase::Report {
                "forward"
            } else {
                "reverse"
            })
            .query(&mut self.conn)?;
        let page = decode_m22_page(page_wire)?;
        let page_len = page.len();
        let version: Option<String> = self.conn.hget(&meta_key, &version_key)?;
        let version = version.unwrap_or_else(|| "0".to_owned());
        if cursor.phase == M22CursorPhase::Report {
            for page_entry in &page {
                let Some(raw) = page_entry.raw.as_deref() else {
                    let identity = format!("oversized:{}", page_entry.fingerprint);
                    let record = M22ReportRecord {
                        event_type: "M22-T18 oversized sender_unreachable".into(),
                        state: M22ReportState::SenderUnreachable,
                        original_id: identity.clone(),
                        sender: String::new(),
                        recipient: recipient.to_string(),
                        reason: format!(
                            "oversized_corrupt:{}_bytes",
                            page_entry.oversized_len.unwrap_or_default()
                        ),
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
                };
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
            let boundary = offset.saturating_add(page_len);
            let more = encode(&M22Cursor {
                phase: M22CursorPhase::Report,
                offset: boundary,
                anchor: page.last().map(|row| row.fingerprint.clone()),
                report_end,
                purge_remaining: 0,
            });
            let done = encode(&M22Cursor {
                phase: M22CursorPhase::Purge,
                offset: 0,
                anchor: None,
                report_end: 0,
                purge_remaining: 0,
            });
            let retry = encode(&M22Cursor {
                phase: M22CursorPhase::Report,
                offset: 0,
                anchor: None,
                report_end: dead_len,
                purge_remaining: 0,
            });
            self.advance_m22_cursor(
                &dead_key,
                cursor_key,
                cursor_raw,
                more,
                done,
                "report",
                boundary,
                &version_key,
                false,
                &version,
                retry,
                report_end,
                0,
            )?;
        } else {
            let removed = self.purge_reported_page(recipient, now, &page)?;
            let after_len: usize = redis::cmd("LLEN").arg(&dead_key).query(&mut self.conn)?;
            let version_after: Option<String> = self.conn.hget(&meta_key, &version_key)?;
            let version_after = version_after.unwrap_or_else(|| "0".to_owned());
            let initial_version = version.parse::<u64>().unwrap_or(0);
            let current_version = version_after.parse::<u64>().unwrap_or(u64::MAX);
            let external_change = current_version != initial_version.saturating_add(removed as u64)
                || after_len < dead_len.saturating_sub(removed);
            let next_remaining = purge_remaining.saturating_sub(page_len);
            let more = encode(&M22Cursor {
                phase: M22CursorPhase::Purge,
                offset: 0,
                anchor: None,
                report_end: 0,
                purge_remaining: next_remaining,
            });
            let done = encode(&M22Cursor {
                phase: M22CursorPhase::Report,
                offset: 0,
                anchor: None,
                report_end: 0,
                purge_remaining: 0,
            });
            let retry = encode(&M22Cursor {
                phase: M22CursorPhase::Purge,
                offset: 0,
                anchor: None,
                report_end: 0,
                purge_remaining: 0,
            });
            self.advance_m22_cursor(
                &dead_key,
                cursor_key,
                cursor_raw,
                more,
                done,
                "purge",
                purge_remaining,
                &version_key,
                external_change,
                &version_after,
                retry,
                0,
                next_remaining,
            )?;
        }
        Ok(())
    }

    fn advance_m22_cursor(
        &mut self,
        dead_key: &str,
        cursor_key: String,
        expected: Option<String>,
        more: String,
        done: String,
        mode: &str,
        boundary: usize,
        version_key: &str,
        changed: bool,
        version: &str,
        retry: String,
        report_end: usize,
        purge_remaining: usize,
    ) -> Result<()> {
        let changed = if changed { "1" } else { "0" };
        let _: i64 = redis::cmd("EVAL")
            .arg(ADVANCE_M22_CURSOR.as_str())
            .arg(2)
            .arg(dead_key)
            .arg(self.keys.receipt_meta_key())
            .arg(cursor_key)
            .arg(if expected.is_some() { "1" } else { "0" })
            .arg(expected.unwrap_or_default())
            .arg(more)
            .arg(mode)
            .arg(boundary)
            .arg(done)
            .arg(version_key)
            .arg(version)
            .arg(changed)
            .arg(retry)
            .arg(report_end)
            .arg(purge_remaining)
            .query(&mut self.conn)?;
        Ok(())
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

    fn purge_reported_page(
        &mut self,
        recipient: &AgentName,
        now: i64,
        rows: &[M22PageEntry],
    ) -> Result<usize> {
        let dead = self.keys.dead_letter_key(recipient);
        let mut removed_count = 0_usize;
        for row in rows {
            let Some(raw) = row.raw.as_deref() else {
                continue;
            };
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
            let report: M22ReportRecord = match decode(&self.keys.receipt_meta_key(), &report_raw) {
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
                .arg(recipient.as_str())
                .arg(row.index)
                .arg(self.keys.receipt_stream_key())
                .arg(self.keys.receipt_meta_key())
                .query(&mut self.conn)?;
            if removed == 1 {
                removed_count += 1;
            }
        }
        Ok(removed_count)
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
