// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Expiry notification outbox, independent of original delivery custody.

use ix_trace_rs::implements;
use redis::Commands;

use super::{PublicationFence, Relay, decode, encode};
use crate::{
    AgentName, Message, Result, Target,
    validity::{ExpiryNotice, ExpiryNoticeReason},
};

impl Relay {
    #[implements("FR-082-AC-5", "FR-1583-AC-4")]
    pub(super) fn queue_managed_notice(
        &mut self,
        txn: &mut redis::Pipeline,
        body: &[u8],
        recipient: &AgentName,
        deadline_ms: i64,
    ) -> Result<()> {
        let (message, metadata) = super::receipts::decode_delivery_entry(body).map_err(|_| {
            crate::Error::DeliveryPreparation("managed notice original is malformed")
        })?;
        let metadata = metadata.ok_or(crate::Error::DeliveryPreparation(
            "managed notice original identity is missing",
        ))?;
        if message.assignment.is_none() || metadata.recipient != recipient.as_str() {
            return Err(crate::Error::DeliveryPreparation(
                "managed notice binding differs from original",
            ));
        }
        let notice = ExpiryNotice {
            reason: ExpiryNoticeReason::ManagedNotConsumed,
            original_id: metadata.original,
            sender: message.from,
            sender_queue: super::receipts::entry_sender_queue(body)?,
            target: recipient.clone(),
            expires_at_ms: deadline_ms,
            detail: None,
        };
        let outbox = self.keys.validity_notices_key();
        redis::cmd("WATCH").arg(&outbox).exec(&mut self.conn)?;
        self.key_type(&outbox, "hash")?;
        txn.hset(&outbox, &notice.original_id, encode(&notice))
            .ignore();
        Ok(())
    }
    #[implements("FR-081-AC-6")]
    pub(super) fn original_sender_queue(
        &mut self,
        sender: &AgentName,
    ) -> Result<Option<AgentName>> {
        if self.agent(sender)?.is_some() {
            return Ok(Some(sender.clone()));
        }
        let mut matching = self
            .agents()?
            .registrations
            .into_iter()
            .filter(|registration| {
                registration.full_address().is_some_and(|address| {
                    address.to_string().eq_ignore_ascii_case(sender.as_str())
                })
            });
        let first = matching.next();
        Ok(first
            .filter(|_| matching.next().is_none())
            .map(|registration| registration.name))
    }

    /// Publish pending expiry notices to their original immutable sender queues.
    /// Unknown/retired senders retain the notice; no replacement is selected.
    #[implements("FR-081-AC-7", "FR-081-AC-8")]
    pub fn publish_validity_notices(&mut self) -> Result<usize> {
        let outbox = self.keys.validity_notices_key();
        let metadata = self.keys.receipt_meta_key();
        let cursor: Option<u64> = self.conn.hget(&metadata, "validity-notice-cursor")?;
        let (next, pending): (u64, Vec<(String, String)>) = redis::cmd("HSCAN")
            .arg(&outbox)
            .arg(cursor.unwrap_or(0))
            .arg("COUNT")
            .arg(50)
            .query(&mut self.conn)?;
        if next != cursor.unwrap_or(0) {
            let _: usize = self.conn.hset(&metadata, "validity-notice-cursor", next)?;
        }
        let mut published = 0;
        for (id, raw) in pending {
            let notice: ExpiryNotice = decode(&outbox, &raw)?;
            let sender = if notice.reason == ExpiryNoticeReason::DeadLetter {
                let address = match notice.sender.as_str().parse::<crate::Address>() {
                    Ok(address) => address,
                    Err(_) => {
                        self.mark_m22_notice_unreachable(&notice)?;
                        let _: usize = self.conn.hdel(&outbox, &id)?;
                        published += 1;
                        continue;
                    }
                };
                let Some((current, _)) = self.current_registration_at_address(&address)? else {
                    self.mark_m22_notice_unreachable(&notice)?;
                    let _: usize = self.conn.hdel(&outbox, &id)?;
                    published += 1;
                    continue;
                };
                let crate::DirectoryRead::Unique(directory) = self.directory_recipient(&address)?
                else {
                    continue;
                };
                if directory.registration.name != current.binding.queue
                    || directory.proof.binding.as_ref() != Some(&current.binding)
                {
                    continue;
                }
                current.binding.queue
            } else {
                let Some(sender) = notice.sender_queue.clone() else {
                    continue;
                };
                if self.agent(&sender)?.is_none() {
                    continue;
                }
                sender
            };
            let idempotency = format!("delivery-failure:{}", notice.original_id);
            let text = match notice.reason {
                ExpiryNoticeReason::OrdinaryValidity => format!(
                    "Relay expiry receipt: original {} to {} expired at Relay time {} before submission; no delivery or acknowledgement was recorded.",
                    notice.original_id, notice.target, notice.expires_at_ms
                ),
                ExpiryNoticeReason::ManagedNotConsumed => format!(
                    "Relay managed failure receipt: original {} to {} failed without current native consumption proof; original proof deadline {}. Original evidence is retained and no automatic managed replay is authorized.",
                    notice.original_id, notice.target, notice.expires_at_ms
                ),
                ExpiryNoticeReason::DeadLetter => format!(
                    "Relay dead-letter notice: original {} to {} was retained at Relay time {}. Reason: {}. The original record remains available in dead letters; no replay was authorized.",
                    notice.original_id,
                    notice.target,
                    notice.expires_at_ms,
                    notice.detail.as_deref().unwrap_or("undecodable")
                ),
            };
            let message = Message {
                from: notice.sender.clone(),
                to: Target::Agent(sender.clone()),
                text,
                sent_at_ms: self.relay_now_ms()?,
                forwarded: false,
                assignment: None,
            };
            // This internal receipt has no validity policy, so it cannot recursively expire.
            let accepted = self.enqueue_notice(
                &message,
                &sender,
                &idempotency,
                PublicationFence::HashFieldEquals {
                    field: id.clone(),
                    value: raw,
                },
            )?;
            if accepted
                || self
                    .conn
                    .hexists::<_, _, bool>(self.keys.openshell_replies_key(), &idempotency)?
            {
                if notice.reason == ExpiryNoticeReason::DeadLetter {
                    self.mark_m22_reported(&notice, &idempotency)?;
                }
                let _: usize = self.conn.hdel(&outbox, id)?;
                published += 1;
            }
        }
        Ok(published)
    }

    fn enqueue_notice(
        &mut self,
        message: &Message,
        sender: &AgentName,
        idempotency: &str,
        fence: PublicationFence,
    ) -> Result<bool> {
        self.enqueue_receipted_entry(
            message,
            std::slice::from_ref(sender),
            &[(self.keys.validity_notices_key(), fence)],
            Some(idempotency),
            encode(message),
        )
    }
}
