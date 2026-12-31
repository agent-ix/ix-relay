// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Expiry notification outbox, independent of original delivery custody.

use ix_trace_rs::implements;
use redis::Commands;

use super::{PublicationFence, Relay, decode, encode};
use crate::{AgentName, Message, Result, Target, validity::ExpiryNotice};

impl Relay {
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
        let count: usize = self.conn.hlen(&outbox)?;
        if count > crate::receipts::RECEIPT_EVENT_CAP {
            return Err(crate::Error::DeliveryPreparation(
                "expiry notification capacity exceeded",
            ));
        }
        let metadata = self.keys.receipt_meta_key();
        let cursor: Option<u64> = self.conn.hget(&metadata, "validity-notice-cursor")?;
        let (next, pending): (u64, Vec<(String, String)>) = redis::cmd("HSCAN")
            .arg(&outbox)
            .arg(cursor.unwrap_or(0))
            .arg("COUNT")
            .arg(50)
            .query(&mut self.conn)?;
        let _: usize = self.conn.hset(&metadata, "validity-notice-cursor", next)?;
        let mut published = 0;
        for (id, raw) in pending {
            let notice: ExpiryNotice = decode(&outbox, &raw)?;
            let Some(sender) = &notice.sender_queue else {
                continue;
            };
            if self.agent(sender)?.is_none() {
                continue;
            }
            let idempotency = format!("validity-expired:{}", notice.original_id);
            let message = Message {
                from: notice.sender.clone(),
                to: Target::Agent(notice.sender.clone()),
                text: format!(
                    "Relay expiry receipt: original {} to {} expired at Relay time {} before submission; no delivery or acknowledgement was recorded.",
                    notice.original_id, notice.target, notice.expires_at_ms
                ),
                sent_at_ms: self.relay_now_ms()?,
                forwarded: false,
                assignment: None,
            };
            // This internal receipt has no validity policy, so it cannot recursively expire.
            let accepted = self.enqueue_notice(
                &message,
                sender,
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
