// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Durable ordinary replay requests, separate from operator-issued E139 grants.

use ix_trace_rs::implements;
use serde::{Deserialize, Serialize};

use super::{LOG_CAP, PublicationFence, Relay, Result, encode, inflight::script};
use crate::{Address, AgentName, DirectoryRead, Error, Target};

static REPLAY_REQUEST: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    script(
        include_str!("lua/common.lua"),
        include_str!("lua/replay_ordinary.lua"),
    )
});
const REPLAY_DEAD_LETTER_PAGE: usize = 128;

/// A sender's request for operator review. This record is not E139 and grants no replay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplayRequest {
    /// Request record version.
    pub version: u8,
    /// Relay observation time as RFC 3339 UTC.
    pub occurred_at: String,
    /// Exact original Relay log message ID, before its recipient suffix.
    pub original_id: String,
    /// Exact current M16 sender address.
    pub requester: Address,
    /// Exact current M15/M16 recipient address.
    pub recipient: Address,
    /// Original ordinary-message validity duration in milliseconds.
    pub valid_for_ms: i64,
}

impl Relay {
    /// Record one ordinary replay request from the current sender of a retained,
    /// not-possibly-delivered original. This does not issue E139 or enqueue a replay.
    #[implements("FR-1585-M22-T13")]
    pub fn request_ordinary_replay(
        &mut self,
        requester: &AgentName,
        original_id: &str,
    ) -> Result<bool> {
        if original_id.is_empty()
            || original_id.len() > 128
            || original_id.chars().any(char::is_control)
        {
            return Err(Error::DeliveryPreparation("invalid original replay ID"));
        }
        let (sender, mut fences) =
            self.current_registration_with_fences(requester)?
                .ok_or(Error::DeliveryPreparation(
                    "replay requester has no current M16 binding",
                ))?;
        let sender_address = sender
            .metadata
            .full_address()
            .ok_or(Error::DeliveryPreparation(
                "replay sender has no full current address",
            ))?;
        let sender_text = sender_address.to_string();
        let original_rows: redis::streams::StreamRangeReply = redis::cmd("XRANGE")
            .arg(self.keys.log_key())
            .arg(original_id)
            .arg(original_id)
            .arg("COUNT")
            .arg(1)
            .query(&mut self.conn)?;
        let original_raw = original_rows
            .ids
            .first()
            .and_then(|row| row.get::<String>("msg"))
            .ok_or(Error::DeliveryPreparation(
                "original replay message unavailable",
            ))?;
        let original_bytes = original_raw.as_bytes();
        let validity = super::receipts::entry_validity(original_bytes)?.ok_or(
            Error::DeliveryPreparation("ordinary replay original has no admitted validity"),
        )?;
        let valid_for_ms = validity
            .expires_at_ms
            .checked_sub(validity.admitted_at_ms)
            .filter(|duration| *duration > 0)
            .ok_or(Error::DeliveryPreparation(
                "ordinary replay original has invalid admitted validity",
            ))?;
        let (original, _) = super::receipts::decode_delivery_entry(original_bytes)
            .map_err(|_| Error::DeliveryPreparation("original replay message is undecodable"))?;
        let original_target = match &original.to {
            Target::Agent(name) => name.as_str(),
            Target::All => {
                return Err(Error::DeliveryPreparation(
                    "broadcast messages cannot be replay-requested",
                ));
            }
        };
        let queued_recipient =
            self.queued_receipt_target(original_id)?
                .ok_or(Error::DeliveryPreparation(
                    "original queued receipt is unavailable",
                ))?;
        let queued_recipient: AgentName = queued_recipient.parse().map_err(|_| {
            Error::DeliveryPreparation("original queued receipt target is malformed")
        })?;
        if original.from.as_str() != sender_text.as_str()
            || original.assignment.is_some()
            || super::receipts::entry_replay_of(original_bytes)?.is_some()
        {
            return Err(Error::DeliveryPreparation(
                "managed, replayed, or possibly delivered originals cannot be replay-requested",
            ));
        }
        let receipt_id = format!("{original_id}/1");
        let dead_key = self.keys.dead_letter_key(&queued_recipient);
        let mut retained = false;
        let mut pinned_binding = None;
        let mut offset = 0_usize;
        loop {
            let page: Vec<Vec<u8>> = redis::cmd("LRANGE")
                .arg(&dead_key)
                .arg(offset)
                .arg(offset + REPLAY_DEAD_LETTER_PAGE - 1)
                .query(&mut self.conn)?;
            if page.is_empty() {
                break;
            }
            let page_len = page.len();
            for entry in &page {
                let Ok((message, Some(meta))) = super::receipts::decode_delivery_entry(entry)
                else {
                    continue;
                };
                if meta.original == receipt_id && meta.recipient == queued_recipient.as_str() {
                    let binding = meta.binding()?.ok_or(Error::DeliveryPreparation(
                        "retained original has no pinned recipient binding",
                    ))?;
                    if binding.queue != queued_recipient {
                        return Err(Error::DeliveryPreparation(
                            "retained original binding names another queue",
                        ));
                    }
                    if pinned_binding
                        .as_ref()
                        .is_some_and(|existing| existing != &binding)
                    {
                        return Err(Error::DeliveryPreparation(
                            "retained original has conflicting recipient bindings",
                        ));
                    }
                    pinned_binding = Some(binding);
                    retained = true;
                    if meta.was_delivered() || message.assignment.is_some() {
                        return Err(Error::DeliveryPreparation(
                            "original has managed or possible-effect custody",
                        ));
                    }
                }
            }
            offset += page_len;
            if page_len < REPLAY_DEAD_LETTER_PAGE {
                break;
            }
        }
        if !retained {
            return Err(Error::DeliveryPreparation(
                "original is not in retained dead-letter custody",
            ));
        }
        let pinned_binding = pinned_binding.ok_or(Error::DeliveryPreparation(
            "retained original has no pinned recipient binding",
        ))?;
        if original_target != queued_recipient.as_str()
            && original_target != pinned_binding.address.to_string()
        {
            return Err(Error::DeliveryPreparation(
                "original log target disagrees with its queued and pinned recipient binding",
            ));
        }
        let (_, records) = self.read_receipts()?;
        let mut dead_lettered = false;
        for record in records
            .iter()
            .filter(|record| record.event.original_id == receipt_id)
        {
            match record.event.outcome {
                crate::receipts::ReceiptOutcome::DeadLettered => dead_lettered = true,
                crate::receipts::ReceiptOutcome::Delivered
                | crate::receipts::ReceiptOutcome::Acknowledged
                | crate::receipts::ReceiptOutcome::Acted => {
                    return Err(Error::DeliveryPreparation(
                        "original has retained possible-effect evidence",
                    ));
                }
                _ => {}
            }
        }
        if !dead_lettered {
            return Err(Error::DeliveryPreparation(
                "original dead-letter receipt is unavailable",
            ));
        }
        let (recipient_current, recipient_fences) = self
            .current_registration_at_address(&pinned_binding.address)?
            .ok_or(Error::DeliveryPreparation(
                "original replay recipient has no current M16 binding",
            ))?;
        if recipient_current.binding != pinned_binding {
            return Err(Error::DeliveryPreparation(
                "current replay recipient binding differs from the queued binding",
            ));
        }
        let recipient_address = pinned_binding.address.clone();
        let DirectoryRead::Unique(directory) = self.directory_recipient(&recipient_address)? else {
            return Err(Error::DeliveryPreparation(
                "original replay recipient lacks a unique M15 proof",
            ));
        };
        if directory.registration.name != queued_recipient
            || directory.proof.binding.as_ref() != Some(&recipient_current.binding)
        {
            return Err(Error::DeliveryPreparation(
                "original replay recipient M15/M16 proof changed",
            ));
        }
        fences.extend(recipient_fences);
        fences.extend(directory.fences.clone());
        let now = self.relay_now_ms()?;
        let request = ReplayRequest {
            version: 1,
            occurred_at: jiff::Timestamp::from_millisecond(now)
                .map_err(|_| Error::DeliveryPreparation("replay clock is invalid"))?
                .to_string(),
            original_id: original_id.to_owned(),
            requester: sender_address,
            recipient: recipient_address,
            valid_for_ms,
        };
        self.replay_request_atomic(
            &request.requester,
            &queued_recipient,
            original_id,
            &receipt_id,
            &encode(&request),
            &encode(&Some(recipient_current.binding)),
            &fences,
        )
    }

    fn replay_request_atomic(
        &mut self,
        requester: &Address,
        recipient: &AgentName,
        original_id: &str,
        receipt_id: &str,
        request: &str,
        binding: &str,
        fences: &[(String, PublicationFence)],
    ) -> Result<bool> {
        let mut command = redis::cmd("EVAL");
        command.arg(REPLAY_REQUEST.as_str()).arg(fences.len() + 6);
        for (key, _) in fences {
            command.arg(key);
        }
        command
            .arg(self.keys.dead_letter_key(recipient))
            .arg(self.keys.inbox_key(recipient))
            .arg(self.keys.inflight_key(recipient))
            .arg(self.keys.log_key())
            .arg(self.keys.receipt_stream_key())
            .arg(self.keys.receipt_meta_key())
            .arg(fences.len())
            .arg(request)
            .arg(requester.to_string())
            .arg(recipient.as_str())
            .arg(original_id)
            .arg(receipt_id)
            .arg(binding)
            .arg(LOG_CAP);
        for (key, fence) in fences {
            let _ = key;
            match fence {
                PublicationFence::HashFieldEquals { field, value } => {
                    command.arg("hget").arg(field).arg(value);
                }
                PublicationFence::HashFieldAbsent { field } => {
                    command.arg("habsent").arg(field).arg("");
                }
                PublicationFence::ClockBefore(until) => {
                    command.arg("before").arg("").arg(until);
                }
                PublicationFence::ClockNotBefore(since) => {
                    command.arg("since").arg("").arg(since);
                }
            }
        }
        let response: (i64, String) = command
            .arg(self.keys.receipt_stream_key())
            .arg(self.keys.receipt_meta_key())
            .query(&mut self.conn)?;
        match response {
            (1, _) => Ok(true),
            (2, _) => Ok(false),
            (_, reason) => Err(Error::DeliveryPreparation(match reason.as_str() {
                "original_unavailable" => "original replay message unavailable",
                "original_ineligible" => "original is not eligible for ordinary replay request",
                "original_not_retained" => "original is no longer retained as a dead letter",
                "original_custody_open" => "original still has open Relay custody",
                "original_effect_unresolved" => "original effect history is incomplete or positive",
                _ => "replay request authority or publication fence changed",
            })),
        }
    }
}
