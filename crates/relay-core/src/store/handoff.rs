//! Ticket-bound handoffs share the ordinary inbox and retained receipt stream.

mod grant;

use std::collections::BTreeSet;

use grant::{GrantCommit, require_recipient_epoch};
use ix_trace_rs::implements;
use redis::{
    Commands, Pipeline,
    streams::{StreamInfoStreamReply, StreamRangeReply},
};

use super::{LOG_CAP, Relay, decode, encode};
use crate::{
    AgentName, BatchId, DirectoryRead, DirectoryRecipient, Error, LaneScope, Message, Now, Popper,
    Result, Target,
    receipts::{
        DeliveryEvidence, HANDOFF_BROKER_SCHEMA, HandoffBinding, HandoffBrokerReply, HandoffIntent,
        RECEIPT_EVENT_CAP, RECEIPT_WINDOW_MS, ReceiptEvent, ReceiptOutcome,
    },
    scope::{ScopeRefKind, is_ticket_id},
};

const CAS_CONFLICT: Error =
    Error::HandoffRejected("authority or receipt state changed before commit");

impl Relay {
    /// Stage the current recipient epoch on claimed rows before releasing them
    /// to a transport. Normal claims skip this path entirely.
    #[implements("FR-067-AC-10", "FR-067-AC-11", "FR-067-AC-12")]
    pub(super) fn prepare_handoff_delivery(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        popper: Popper,
        raw: &[Vec<u8>],
    ) -> Result<BTreeSet<String>> {
        let claims: BTreeSet<_> = raw
            .iter()
            .filter_map(|body| handoff_original(body))
            .collect();
        if claims.is_empty() {
            self.remember_handoff_route(batch, false);
            return Ok(BTreeSet::new());
        }
        let recipient = match self.handoff_recipient(agent) {
            Ok(proof) => Some(proof),
            Err(Error::HandoffRejected(_)) => None,
            Err(error) => return Err(error),
        };
        let inflight = self.keys.inflight_key(agent);
        let inbox = self.keys.inbox_key(agent);
        let mut keys = self.handoff_keys();
        keys.extend([inflight.clone(), inbox.clone()]);
        for original in &claims {
            if let Some(binding) = self
                .handoff_event(&format!("{original}/enqueue/queued"))?
                .and_then(|event| event.handoff)
                && let Some(operation_id) = binding.send_operation_id.as_deref()
                && let Some(key) = self.grant_key_for_operation(operation_id)?
            {
                keys.push(key);
            }
        }
        if let Some(proof) = &recipient {
            keys.push(self.keys.directory_key(&proof.machine));
        }
        let deferred = self.watched_handoff(&keys, |relay| {
            let recipient = match recipient
                .as_ref()
                .map(|proof| relay.require_delivery_session(proof))
            {
                Some(Ok(())) => recipient.as_ref(),
                Some(Err(Error::HandoffRejected(_))) | None => None,
                Some(Err(error)) => return Err(error),
            };
            relay.key_type(&inbox, "list")?;
            let mut txn = redis::pipe();
            txn.atomic();
            let mut pending = Vec::new();
            let mut seen = BTreeSet::new();
            for row in relay.handoff_rows(&inflight, batch, popper)? {
                seen.insert(row.original()?.to_owned());
                let origin = relay.handoff_event(&format!("{}/enqueue/queued", row.original()?))?;
                match relay.delivery_revision(agent, recipient, origin.as_ref()) {
                    Ok(revision) => {
                        txn.lset(&inflight, row.index, row.mark_scope(revision)?)
                            .ignore();
                    }
                    Err(Error::HandoffRejected(_)) => pending.push((row, origin)),
                    Err(error) => return Err(error),
                }
            }
            if seen != claims {
                return Err(Error::HandoffRejected(
                    "the handoff claim disappeared before transport",
                ));
            }
            let now = relay.relay_now_ms()?;
            let meta = relay.keys.receipt_meta_key();
            let mut deferred = BTreeSet::new();
            let mut events = Vec::new();
            for (row, origin) in pending {
                let original = row.original()?.to_owned();
                let attempt = row.attempt()?.to_owned();
                let sender = origin
                    .as_ref()
                    .map(|event| event.sender.clone())
                    .or_else(|| row.entry["from"].as_str().map(str::to_owned))
                    .ok_or(Error::HandoffRejected("queued sender unavailable"))?;
                txn.rpush(&inbox, row.pending_entry())
                    .ignore()
                    .lrem(&inflight, 1, &row.raw)
                    .ignore()
                    .hdel(&meta, format!("pending:{original}/{attempt}"))
                    .ignore();
                events.push(ReceiptEvent {
                    event_id: format!("{original}/{attempt}/requeued"),
                    original_id: original.clone(),
                    attempt_id: Some(attempt),
                    outcome: ReceiptOutcome::Requeued,
                    sender,
                    target: agent.to_string(),
                    event_time_ms: Some(now),
                    observed_at_ms: now,
                    evidence: None,
                    reason: Some("handoff_scope_pending".into()),
                    handoff: origin.and_then(|event| event.handoff),
                });
                deferred.insert(original);
            }
            relay.append_handoff_receipts(&mut txn, &events)?;
            relay.execute_handoff(&txn)?;
            Ok(deferred)
        })?;
        self.remember_handoff_route(batch, deferred.len() != claims.len());
        Ok(deferred)
    }

    fn delivery_revision(
        &mut self,
        agent: &AgentName,
        recipient: Option<&DirectoryRecipient>,
        origin: Option<&ReceiptEvent>,
    ) -> Result<u64> {
        let (Some(recipient), Some(origin)) = (recipient, origin) else {
            return Err(Error::HandoffRejected(
                "queued handoff or recipient unavailable",
            ));
        };
        let binding = origin
            .handoff
            .as_ref()
            .ok_or(Error::HandoffRejected("queued handoff binding unavailable"))?;
        if origin.target != agent.as_str()
            || recipient.registration.session_id.as_ref() != Some(&binding.session)
            || !checked_lane(recipient)?.eq_ignore_ascii_case(&binding.recipient_lane)
        {
            return Err(Error::HandoffRejected(
                "claim is not for the handoff's native session",
            ));
        }
        if let Some(operation_id) = binding.send_operation_id.as_deref()
            && let Some(authority) = self.grant_authority_by_operation(operation_id)?
        {
            require_recipient_epoch(self, recipient, &authority.recipient)?;
        }
        let revision =
            self.require_ticket_scope(&binding.recipient_lane, &binding.expect_ticket)?;
        if revision < binding.recipient_scope_at_enqueue {
            return Err(Error::HandoffRejected(
                "recipient scope revision went backwards",
            ));
        }
        Ok(revision)
    }

    fn remember_handoff_route(&mut self, batch: BatchId, scoped: bool) {
        if self.handoff_batches.len() >= RECEIPT_EVENT_CAP {
            self.handoff_batches.pop_first();
        }
        self.handoff_batches.insert(batch, scoped);
    }

    #[implements("FR-067-AC-12")]
    pub(super) fn handoff_route(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        popper: Popper,
    ) -> Result<bool> {
        if let Some(scoped) = self.handoff_batches.get(&batch) {
            return Ok(*scoped);
        }
        let rows = self.handoff_rows(&self.keys.inflight_key(agent), batch, popper)?;
        Ok(!rows.is_empty())
    }

    /// Settle eligible rows and keep refused handoffs on their original lease.
    #[implements("FR-067-AC-8", "FR-067-AC-10", "FR-067-AC-11", "FR-067-AC-12")]
    pub(super) fn observe_handoff_delivery(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        popper: Popper,
        evidence: Option<DeliveryEvidence>,
        acknowledge: bool,
    ) -> Result<usize> {
        let inbox = self.keys.inflight_key(agent);
        let mut keys = self.handoff_keys();
        keys.push(inbox.clone());
        for row in self.handoff_rows(&inbox, batch, popper)? {
            let original = row.original()?;
            if let Some(binding) = self
                .handoff_event(&format!("{original}/enqueue/queued"))?
                .and_then(|event| event.handoff)
                && let Some(operation_id) = binding.send_operation_id.as_deref()
                && let Some(key) = self.grant_key_for_operation(operation_id)?
            {
                keys.push(key);
            }
        }
        let confirmed = evidence.filter(|evidence| {
            matches!(
                evidence,
                DeliveryEvidence::HookStdout | DeliveryEvidence::SocketConfirmed
            )
        });
        let recipient = if confirmed.is_some() {
            match self.handoff_recipient(agent) {
                Ok(recipient) => {
                    keys.push(self.keys.directory_key(&recipient.machine));
                    Some(recipient)
                }
                Err(Error::HandoffRejected(_)) => None,
                Err(error) => return Err(error),
            }
        } else {
            None
        };
        let (count, refused) = self.watched_handoff(&keys, |relay| {
            let recipient = match recipient.as_ref() {
                Some(recipient) => match relay.require_delivery_session(recipient) {
                    Ok(()) => Some(recipient),
                    Err(Error::HandoffRejected(_)) => None,
                    Err(error) => return Err(error),
                },
                None => None,
            };
            let mut txn = redis::pipe();
            txn.atomic();
            let now = relay.relay_now_ms()?;
            let meta = relay.keys.receipt_meta_key();
            let mut observed = Vec::new();
            let mut refused = Vec::new();
            for row in relay.handoff_rows(&inbox, batch, popper)? {
                if row.entry["_relay"]["delivered"].is_string() {
                    continue;
                }
                let Some((recipient, evidence)) = recipient.zip(confirmed) else {
                    refused.push(row);
                    continue;
                };
                match relay.handoff_observation(&row, recipient, evidence, now) {
                    Ok(event) => {
                        let pending = format!("pending:{}/{}", event.original_id, row.attempt()?);
                        txn.lset(&inbox, row.index, row.mark_delivered(evidence))
                            .ignore()
                            .hdel(&meta, pending)
                            .ignore();
                        observed.push(event);
                    }
                    Err(Error::HandoffRejected(_)) => refused.push(row),
                    Err(error) => return Err(error),
                }
            }
            relay.key_type(&meta, "hash")?;
            relay.key_type(&relay.keys.receipt_stream_key(), "stream")?;
            relay.append_handoff_receipts(&mut txn, &observed)?;
            // The legacy command settles the batch as a whole. Hide refused
            // rows during that command and restore their lease and payload in
            // the same EXEC. An ACK compacts the list, so restore at the tail.
            for row in &refused {
                if acknowledge {
                    txn.lrem(&inbox, 1, &row.raw).ignore();
                } else {
                    txn.lset(&inbox, row.index, "").ignore();
                }
            }
            let script = if acknowledge {
                super::inflight::ACK_SCRIPT.as_str()
            } else {
                super::receipts::OBSERVE_SCRIPT.as_str()
            };
            txn.cmd("EVAL")
                .arg(script)
                .arg(1)
                .arg(&inbox)
                .arg(batch.get())
                .arg(popper.letter().to_string())
                .arg(evidence.map_or("", DeliveryEvidence::code));
            if !acknowledge {
                txn.arg(Now::Server.arg());
            }
            txn.arg(relay.keys.receipt_stream_key()).arg(&meta);
            for row in &refused {
                if acknowledge {
                    txn.rpush(&inbox, &row.raw).ignore();
                } else {
                    txn.lset(&inbox, row.index, &row.raw).ignore();
                }
            }
            let (ordinary,): (i64,) = txn
                .query::<Option<(i64,)>>(&mut relay.conn)?
                .ok_or(CAS_CONFLICT)?;
            let ordinary = usize::try_from(ordinary).map_err(|_| Error::InflightUnreadable {
                lead: agent.clone(),
            })?;
            Ok((
                ordinary + if acknowledge { 0 } else { observed.len() },
                !refused.is_empty(),
            ))
        })?;
        if refused {
            return Err(Error::HandoffRejected("unqualified handoffs remain leased"));
        }
        Ok(count)
    }

    fn handoff_observation(
        &mut self,
        row: &ClaimedHandoff,
        recipient: &DirectoryRecipient,
        evidence: DeliveryEvidence,
        now: i64,
    ) -> Result<ReceiptEvent> {
        if row.deadline <= now {
            return Err(Error::HandoffRejected("scoped delivery lease expired"));
        }
        let original = row.original()?;
        let attempt = row.attempt()?;
        let queued = self.require_handoff_event(&format!("{original}/enqueue/queued"))?;
        let mut binding = queued
            .handoff
            .ok_or(Error::HandoffRejected("queued handoff binding unavailable"))?;
        let revision =
            self.require_ticket_scope(&binding.recipient_lane, &binding.expect_ticket)?;
        if queued.target != recipient.registration.name.as_str()
            || recipient.registration.session_id.as_ref() != Some(&binding.session)
            || !checked_lane(recipient)?.eq_ignore_ascii_case(&binding.recipient_lane)
            || row.stamped_revision() != Some(revision)
        {
            return Err(Error::HandoffRejected(
                "recipient epoch changed during transport",
            ));
        }
        if let Some(operation_id) = binding.send_operation_id.as_deref()
            && let Some(authority) = self.grant_authority_by_operation(operation_id)?
        {
            require_recipient_epoch(self, recipient, &authority.recipient)?;
        }
        let start = self.require_handoff_event(&format!("{original}/{attempt}/attempt_started"))?;
        if start.outcome != ReceiptOutcome::AttemptStarted
            || start.target != queued.target
            || start.observed_at_ms < queued.observed_at_ms
            || now < start.observed_at_ms
        {
            return Err(Error::HandoffRejected(
                "transport attempt has no current start receipt",
            ));
        }
        let event_id = format!("{original}/{attempt}/delivered");
        binding.recipient_scope_revision = Some(revision);
        binding.delivery_id = Some(event_id.clone());
        binding.delivered_at_ms = Some(now);
        Ok(ReceiptEvent {
            event_id,
            original_id: original.into(),
            attempt_id: Some(attempt.into()),
            outcome: ReceiptOutcome::Delivered,
            sender: queued.sender,
            target: queued.target,
            event_time_ms: Some(now),
            observed_at_ms: now,
            evidence: Some(evidence),
            reason: None,
            handoff: Some(binding),
        })
    }

    fn handoff_recipient(&mut self, agent: &AgentName) -> Result<DirectoryRecipient> {
        let registered = self
            .agent(agent)?
            .ok_or(Error::HandoffRejected("recipient registration unavailable"))?;
        let address = registered.full_address().ok_or(Error::HandoffRejected(
            "verified recipient address unavailable",
        ))?;
        match self.directory_recipient(&address)? {
            DirectoryRead::Unique(proof) if proof.registration.name == *agent => Ok(*proof),
            _ => Err(Error::HandoffRejected(
                "current recipient session unavailable",
            )),
        }
    }

    fn handoff_rows(
        &mut self,
        key: &str,
        batch: BatchId,
        popper: Popper,
    ) -> Result<Vec<ClaimedHandoff>> {
        let rows: Vec<Vec<u8>> = self.conn.lrange(key, 0, -1)?;
        let batch = batch.to_string();
        let letter = popper.letter().to_string();
        let mut handoffs = Vec::new();
        for (index, row) in rows.iter().enumerate() {
            let mut parts = row.splitn(4, |b| *b == b' ');
            if parts.next() != Some(batch.as_bytes()) || parts.next() != Some(letter.as_bytes()) {
                continue;
            }
            let (Some(deadline), Some(body)) = (parts.next(), parts.next()) else {
                continue;
            };
            let Ok(entry) = serde_json::from_slice::<serde_json::Value>(body) else {
                continue;
            };
            if entry["_relay"]["ticket_handoff"].as_bool() != Some(true) {
                continue;
            }
            let deadline = std::str::from_utf8(deadline)
                .ok()
                .and_then(|s| s.parse().ok())
                .ok_or(Error::HandoffRejected("lease deadline invalid"))?;
            let index = isize::try_from(index)
                .map_err(|_| Error::HandoffRejected("in-flight index out of range"))?;
            let trailing_spaces = body.iter().rev().take_while(|b| **b == b' ').count();
            handoffs.push(ClaimedHandoff {
                index,
                raw: row.clone(),
                batch: batch.clone(),
                letter: letter.clone(),
                deadline,
                entry,
                trailing_spaces,
            });
        }
        Ok(handoffs)
    }

    /// Queue one ticket-bound handoff and its receipt together. The sender must
    /// come from the verified caller and the recipient must be one exact native
    /// session. An uncertain Redis reply is returned without retrying the send.
    #[implements("FR-067-AC-9", "FR-067-AC-11", "FR-067-AC-13")]
    pub fn send_handoff(
        &mut self,
        message: &Message,
        sender: &DirectoryRecipient,
        recipient: &DirectoryRecipient,
        ticket: &str,
        authorized_scope_revision: u64,
        operation_id: &str,
    ) -> Result<String> {
        self.send_handoff_inner(
            message,
            sender,
            recipient,
            ticket,
            (authorized_scope_revision, operation_id),
            None,
        )
    }

    #[implements("FR-067-AC-13", "FR-081-AC-2")]
    fn send_handoff_inner(
        &mut self,
        message: &Message,
        sender: &DirectoryRecipient,
        recipient: &DirectoryRecipient,
        ticket: &str,
        (authorized_scope_revision, operation_id): (u64, &str),
        grant: Option<&GrantCommit<'_>>,
    ) -> Result<String> {
        Self::validate_external_message(message)?;
        let sender_lane = checked_lane(sender)?;
        let recipient_lane = checked_lane(recipient)?;
        let valid_operation_id =
            |value: &str| value.len() == 32 && value.bytes().all(|byte| byte.is_ascii_hexdigit());
        let valid_operation = valid_operation_id(operation_id)
            || (grant.is_some()
                && operation_id
                    .strip_prefix("v4-")
                    .is_some_and(valid_operation_id));
        if !is_ticket_id(ticket)
            || !valid_operation
            || sender.registration.name == recipient.registration.name
            || !message.from.as_str().eq_ignore_ascii_case(&sender_lane)
            || message.to != Target::Agent(recipient.registration.name.clone())
        {
            return Err(Error::HandoffRejected(
                "invalid ticket, sender or recipient",
            ));
        }
        let sender_session = sender
            .registration
            .session_id
            .clone()
            .ok_or(Error::HandoffRejected("sender session unavailable"))?;
        let session = recipient
            .registration
            .session_id
            .clone()
            .ok_or(Error::HandoffRejected("recipient session unavailable"))?;
        if message.text.len() > super::MAX_MESSAGE_BYTES {
            return Err(Error::MessageTooLarge {
                len: message.text.len(),
                max: super::MAX_MESSAGE_BYTES,
            });
        }
        if let Some((byte_offset, c)) = crate::text::first_unsafe(&message.text) {
            return Err(Error::UnsafeMessageText {
                codepoint: u32::from(c),
                byte_offset,
            });
        }
        let inbox = self.keys.inbox_key(&recipient.registration.name);
        let log = self.keys.log_key();
        let mut keys = self.handoff_keys();
        keys.extend([
            self.keys.directory_key(&sender.machine),
            self.keys.directory_key(&recipient.machine),
            inbox.clone(),
            log.clone(),
        ]);
        keys.extend(grant.map(|grant| grant.key.clone()));
        self.watched_ticket_handoff(&keys, grant, |relay| {
            relay.require_delivery_session(sender)?;
            relay.require_delivery_session(recipient)?;
            let sender_scope_revision = relay.require_ticket_scope(&sender_lane, ticket)?;
            if sender_scope_revision != authorized_scope_revision {
                return Err(Error::HandoffRejected(
                    "sender scope changed after controller authorization",
                ));
            }
            let (_, recipient_scope_at_enqueue) = relay.watched_scope_versioned(&recipient_lane)?;
            relay.key_type(&inbox, "list")?;
            let now = relay.relay_now_ms()?;
            if let Some(grant) = grant {
                grant.verify(relay, sender, recipient, recipient_scope_at_enqueue, now)?;
            }
            let log_id = relay.next_stream_cursor(&log, now)?;
            let original = format!("{log_id}/1");
            let stored = Message {
                to: Target::Agent(recipient_lane.parse()?),
                ..message.clone()
            };
            let admitted = super::receipts::admitted_entry(
                &stored,
                now,
                Default::default(),
                Some(sender.registration.name.clone()),
            )?;
            let mut entry: serde_json::Value = serde_json::from_str(&admitted)
                .map_err(|_| Error::HandoffRejected("could not encode message"))?;
            entry["_relay"] = serde_json::json!({
                "original":original,
                "recipient":recipient.registration.name,
                "registration_binding":encode(recipient.proof.binding.as_ref().ok_or(Error::HandoffRejected("unique recipient lacks M16 binding"))?),
                "ticket_handoff":true,
            });
            let event = ReceiptEvent {
                event_id: format!("{original}/enqueue/queued"),
                original_id: original.clone(),
                attempt_id: None,
                outcome: ReceiptOutcome::Queued,
                sender: sender_lane,
                target: recipient.registration.name.to_string(),
                event_time_ms: Some(now),
                observed_at_ms: now,
                evidence: None,
                reason: None,
                handoff: Some(HandoffBinding {
                    expect_ticket: ticket.to_owned(),
                    sender_session,
                    sender_scope_revision,
                    send_operation_id: Some(operation_id.to_owned()),
                    session,
                    recipient_lane,
                    recipient_scope_at_enqueue,
                    recipient_scope_revision: None,
                    delivery_id: None,
                    delivered_at_ms: None,
                }),
            };
            let mut transaction = redis::pipe();
            transaction
                .atomic()
                .cmd("XADD")
                .arg(&log)
                .arg("MAXLEN")
                .arg("~")
                .arg(LOG_CAP)
                .arg(&log_id)
                .arg("msg")
                .arg(&admitted)
                .ignore()
                .rpush(&inbox, encode(&entry))
                .ignore();
            relay.append_handoff_receipts(&mut transaction, std::slice::from_ref(&event))?;
            if let Some(grant) = grant {
                grant.record(&mut transaction, &event.event_id, now)?;
            }
            let mut fences = sender.fences.clone();
            fences.extend(recipient.fences.clone());
            relay.execute_machine_handoff(&transaction, &fences).map_err(|error| match grant {
                Some(grant) if error.is_connection() => grant.outcome_unknown(error),
                _ => error,
            })?;
            Ok(original)
        })
    }

    /// Record explicit acceptance by the verified receiving native session.
    /// The caller must name the exact scoped transport receipt it accepted.
    #[implements("FR-067-AC-10", "FR-067-AC-11", "FR-067-AC-13")]
    pub fn accept_handoff(
        &mut self,
        recipient: &DirectoryRecipient,
        delivery_id: &str,
        ticket: &str,
        authorized_scope_revision: u64,
    ) -> Result<ReceiptEvent> {
        self.accept_handoff_inner(
            recipient,
            delivery_id,
            ticket,
            authorized_scope_revision,
            None,
        )
    }

    #[implements("FR-067-AC-13")]
    fn accept_handoff_inner(
        &mut self,
        recipient: &DirectoryRecipient,
        delivery_id: &str,
        ticket: &str,
        authorized_scope_revision: u64,
        grant: Option<&GrantCommit<'_>>,
    ) -> Result<ReceiptEvent> {
        if delivery_id.is_empty()
            || delivery_id.len() > 1_024
            || !delivery_id.bytes().all(|b| b.is_ascii_graphic())
        {
            return Err(Error::HandoffRejected("invalid delivery id"));
        }
        let prior = self.require_handoff_event(delivery_id)?;
        let prior_operation = prior
            .handoff
            .as_ref()
            .and_then(|binding| binding.send_operation_id.clone());
        let mut keys = self.handoff_keys();
        keys.push(self.keys.directory_key(&recipient.machine));
        keys.extend(grant.map(|grant| grant.key.clone()));
        if let Some(operation_id) = prior_operation.as_deref()
            && let Some(key) = self.grant_key_for_operation(operation_id)?
        {
            keys.push(key);
        }
        self.watched_ticket_handoff(&keys, grant, |relay| {
            relay.require_delivery_session(recipient)?;
            let now = relay.relay_now_ms()?;
            let mut delivery = relay.require_handoff_event(delivery_id)?;
            let binding = delivery.handoff.as_ref().ok_or(Error::HandoffRejected(
                "delivery carries no ticket authority",
            ))?;
            let lane = checked_lane(recipient)?;
            let revision = relay.require_ticket_scope(&lane, &binding.expect_ticket)?;
            if delivery.outcome != ReceiptOutcome::Delivered
                || binding.expect_ticket != ticket
                || revision != authorized_scope_revision
                || !matches!(
                    delivery.evidence,
                    Some(DeliveryEvidence::HookStdout | DeliveryEvidence::SocketConfirmed)
                )
                || delivery.target != recipient.registration.name.as_str()
                || recipient.registration.session_id.as_ref() != Some(&binding.session)
                || !lane.eq_ignore_ascii_case(&binding.recipient_lane)
                || binding.recipient_scope_revision != Some(revision)
                || binding.delivery_id.as_deref() != Some(delivery_id)
                || binding.delivered_at_ms != delivery.event_time_ms
                || delivery.observed_at_ms > now
                || delivery.observed_at_ms < now.saturating_sub(RECEIPT_WINDOW_MS)
            {
                return Err(Error::HandoffRejected(
                    "delivery does not match the current assignment",
                ));
            }
            let queued =
                relay.require_handoff_event(&format!("{}/enqueue/queued", delivery.original_id))?;
            let sent = queued
                .handoff
                .ok_or(Error::HandoffRejected("original send was not a handoff"))?;
            if sent.expect_ticket != binding.expect_ticket
                || sent.sender_session != binding.sender_session
                || sent.sender_scope_revision != binding.sender_scope_revision
                || sent.send_operation_id != binding.send_operation_id
                || sent.session != binding.session
                || sent.recipient_lane != binding.recipient_lane
                || sent.recipient_scope_at_enqueue != binding.recipient_scope_at_enqueue
                || queued.sender != delivery.sender
                || queued.target != delivery.target
            {
                return Err(Error::HandoffRejected(
                    "delivery does not match the original send",
                ));
            }
            let sender_authority = match sent.send_operation_id.as_deref() {
                Some(operation_id) => relay.grant_authority_by_operation(operation_id)?,
                None => None,
            };
            match (grant, sender_authority.as_ref()) {
                (Some(grant), Some(sent)) => {
                    grant.verify(relay, recipient, recipient, revision, now)?;
                    let authority = grant.challenge.authority();
                    if !sent.same_target(&authority)
                        || delivery.attempt_id.as_ref().is_none_or(|attempt| {
                            delivery.event_id
                                != format!("{}/{attempt}/delivered", delivery.original_id)
                        })
                    {
                        return Err(Error::HandoffRejected(
                            "grant does not match the retained delivery",
                        ));
                    }
                }
                (None, None) => {}
                _ => {
                    return Err(Error::HandoffRejected(
                        "protected send and Acted grant must match",
                    ));
                }
            };
            let event_id = format!("{}/acted", delivery.original_id);
            if let Some(existing) = relay.handoff_event(&event_id)? {
                return if grant.is_none() && existing.handoff == delivery.handoff {
                    let mut readback = redis::pipe();
                    readback.atomic().cmd("PING").ignore();
                    relay.execute_handoff(&readback)?;
                    Ok(existing)
                } else {
                    Err(Error::HandoffRejected(
                        "another delivery already settled the handoff",
                    ))
                };
            }
            delivery.event_id = event_id;
            delivery.outcome = ReceiptOutcome::Acted;
            delivery.event_time_ms = Some(now);
            delivery.observed_at_ms = now;
            let mut transaction = redis::pipe();
            transaction.atomic();
            relay.append_handoff_receipts(&mut transaction, std::slice::from_ref(&delivery))?;
            if let Some(grant) = grant {
                grant.record(&mut transaction, &delivery.event_id, now)?;
            }
            relay
                .execute_machine_handoff(&transaction, &recipient.fences)
                .map_err(|error| match grant {
                    Some(grant) if error.is_connection() => grant.outcome_unknown(error),
                    _ => error,
                })?;
            Ok(delivery)
        })
    }

    /// Read an existing scoped receipt for this exact broker intent. This is
    /// historical readback and confers no authority to mutate relay state.
    #[implements("FR-067-AC-13")]
    pub fn handoff_readback(
        &mut self,
        intent: &HandoffIntent,
        reply: &HandoffBrokerReply,
    ) -> Result<ReceiptEvent> {
        let (Some(event_id), Some(session)) = (&reply.event_id, &reply.native_session_id) else {
            return Err(Error::HandoffRejected(
                "broker receipt identity unavailable",
            ));
        };
        if reply.schema != HANDOFF_BROKER_SCHEMA
            || event_id.is_empty()
            || event_id.len() > 1_024
            || !event_id.bytes().all(|b| b.is_ascii_graphic())
        {
            return Err(Error::HandoffRejected("invalid broker receipt id"));
        }
        let receipt = self.require_handoff_event(event_id)?;
        let binding = receipt.handoff.as_ref().ok_or(Error::HandoffRejected(
            "broker receipt carries no scoped handoff",
        ))?;
        let now = self.relay_now_ms()?;
        let matches = match intent {
            HandoffIntent::Send {
                operation_id,
                ticket,
                recipient,
                text,
            } => {
                let log_id = receipt
                    .original_id
                    .strip_suffix("/1")
                    .ok_or(Error::HandoffRejected("queued handoff id malformed"))?;
                let log: StreamRangeReply =
                    self.conn
                        .xrange_count(self.keys.log_key(), log_id, log_id, 1)?;
                let message = log.ids.first().and_then(|row| row.get::<String>("msg"));
                let message: Option<Message> = message
                    .as_ref()
                    .map(|body| decode(&self.keys.log_key(), body))
                    .transpose()?;
                receipt.outcome == ReceiptOutcome::Queued
                    && binding.send_operation_id.as_ref() == Some(operation_id)
                    && &binding.sender_session == session
                    && ticket == &binding.expect_ticket
                    && recipient.eq_ignore_ascii_case(&binding.recipient_lane)
                    && message.is_some_and(|message| message.text == *text)
            }
            HandoffIntent::Acted {
                ticket,
                delivery_id,
            } => {
                receipt.outcome == ReceiptOutcome::Acted
                    && &binding.session == session
                    && ticket == &binding.expect_ticket
                    && binding.delivery_id.as_deref() == Some(delivery_id)
            }
        };
        if !matches
            || receipt.observed_at_ms > now
            || receipt.observed_at_ms < now.saturating_sub(RECEIPT_WINDOW_MS)
        {
            return Err(Error::HandoffRejected(
                "broker receipt does not match the exact retained intent",
            ));
        }
        Ok(receipt)
    }

    pub(super) fn handoff_keys(&self) -> Vec<String> {
        vec![
            self.keys.machine_authority_key(),
            self.keys.lane_scope_key(),
            self.keys.scope_versions_key(),
            self.keys.receipt_stream_key(),
            self.keys.receipt_meta_key(),
        ]
    }

    pub(super) fn require_ticket_scope(&mut self, lane: &str, ticket: &str) -> Result<u64> {
        let (scope, revision) = self.watched_scope_versioned(lane)?;
        if revision == 0
            || !scope.is_some_and(|scope: LaneScope| {
                scope.refs.iter().any(|reference| {
                    reference.kind == ScopeRefKind::Ticket
                        && reference.id.eq_ignore_ascii_case(ticket)
                })
            })
        {
            return Err(Error::HandoffRejected("exact ticket scope is unavailable"));
        }
        Ok(revision)
    }

    pub(super) fn require_delivery_session(&mut self, observed: &DirectoryRecipient) -> Result<()> {
        if self.directory_proof_times(observed)?.is_none() {
            return Err(Error::HandoffRejected(
                "session registration changed or expired",
            ));
        }
        Ok(())
    }

    pub(super) fn watched_handoff<T>(
        &mut self,
        keys: &[String],
        operation: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        self.watched_ticket_handoff(keys, None, operation)
    }

    fn watched_ticket_handoff<T>(
        &mut self,
        keys: &[String],
        grant: Option<&GrantCommit<'_>>,
        operation: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        redis::cmd("WATCH").arg(keys).exec(&mut self.conn)?;
        let result = operation(self);
        if result
            .as_ref()
            .err()
            .is_none_or(|error| !error.is_connection())
        {
            let cleanup = redis::cmd("UNWATCH").exec(&mut self.conn);
            return match (grant, result, cleanup) {
                (Some(grant), Ok(_), Err(error)) => Err(grant.outcome_unknown(error.into())),
                (None, _, Err(error)) => Err(error.into()),
                (_, result, _) => result,
            };
        }
        result
    }

    pub(super) fn execute_handoff(&mut self, txn: &Pipeline) -> Result<()> {
        self.execute_ticket_handoff(txn, None)
    }

    fn execute_ticket_handoff(
        &mut self,
        txn: &Pipeline,
        grant: Option<&GrantCommit<'_>>,
    ) -> Result<()> {
        let reply = txn
            .query::<Option<()>>(&mut self.conn)
            .map_err(|error| match grant {
                Some(grant) => grant.outcome_unknown(error.into()),
                None => error.into(),
            })?;
        reply.ok_or(CAS_CONFLICT)
    }

    pub(super) fn key_type(&mut self, key: &str, expected: &str) -> Result<bool> {
        let actual: String = redis::cmd("TYPE").arg(key).query(&mut self.conn)?;
        match actual.as_str() {
            "none" => Ok(false),
            found if found == expected => Ok(true),
            _ => Err(Error::HandoffRejected("transaction key has the wrong type")),
        }
    }

    fn next_stream_cursor(&mut self, stream: &str, now: i64) -> Result<String> {
        let previous = if self.key_type(stream, "stream")? {
            self.conn
                .xinfo_stream::<_, StreamInfoStreamReply>(stream)?
                .last_generated_id
        } else {
            "0-0".into()
        };
        next_cursor(&previous, now)
    }

    pub(super) fn append_handoff_receipts(
        &mut self,
        txn: &mut Pipeline,
        records: &[ReceiptEvent],
    ) -> Result<()> {
        let Some(first) = records.first() else {
            return Ok(());
        };
        let stream = self.keys.receipt_stream_key();
        let meta = self.keys.receipt_meta_key();
        self.key_type(&meta, "hash")?;
        let last: Option<String> = self.conn.hget(&meta, "last_cursor")?;
        let newest: StreamRangeReply = self.conn.xrevrange_count(&stream, "+", "-", 1)?;
        if last.as_ref() != newest.ids.first().map(|row| &row.id) {
            return Err(Error::HandoffRejected(
                "receipt stream boundary is inconsistent",
            ));
        }
        let mut cursor = self.next_stream_cursor(&stream, first.observed_at_ms)?;
        let count: usize = self.conn.xlen(&stream)?;
        if count > RECEIPT_EVENT_CAP || records.len() > RECEIPT_EVENT_CAP {
            return Err(Error::HandoffRejected("receipt bound exceeded"));
        }
        let excess = (count + records.len()).saturating_sub(RECEIPT_EVENT_CAP);
        let evicted_through: Option<i64> = self.conn.hget(&meta, "evicted_through_ms")?;
        let mut boundary = evicted_through.unwrap_or(i64::MIN);
        if excess > 0 {
            let evicted: StreamRangeReply = self.conn.xrange_count(&stream, "-", "+", excess)?;
            for row in &evicted.ids {
                let old = row
                    .get::<String>("event")
                    .ok_or(Error::HandoffRejected("evicted receipt is unavailable"))?;
                let old: ReceiptEvent = decode(&stream, &old)?;
                boundary = boundary.max(old.observed_at_ms);
                txn.hdel(&meta, format!("event:{}", old.event_id)).ignore();
            }
            let last_evicted = evicted
                .ids
                .last()
                .ok_or(Error::HandoffRejected("eviction boundary unavailable"))?;
            txn.hset(&meta, "evicted_through_ms", boundary)
                .ignore()
                .hset(&meta, "evicted_through_cursor", &last_evicted.id)
                .ignore();
        }
        for (index, record) in records.iter().enumerate() {
            if index != 0 {
                cursor = next_cursor(&cursor, record.observed_at_ms)?;
            }
            txn.cmd("XADD")
                .arg(&stream)
                .arg(&cursor)
                .arg("event")
                .arg(encode(record))
                .ignore()
                .hset(&meta, format!("event:{}", record.event_id), &cursor)
                .ignore();
        }
        txn.hset_nx(&meta, "instrumentation_start_ms", first.observed_at_ms)
            .ignore()
            .hset(&meta, "last_cursor", cursor)
            .ignore();
        if excess > 0 {
            txn.cmd("XTRIM")
                .arg(&stream)
                .arg("MAXLEN")
                .arg(RECEIPT_EVENT_CAP)
                .ignore();
        }
        Ok(())
    }

    #[implements("FR-067-AC-10", "FR-067-AC-13")]
    pub(super) fn handoff_event(&mut self, event_id: &str) -> Result<Option<ReceiptEvent>> {
        let stream = self.keys.receipt_stream_key();
        let meta = self.keys.receipt_meta_key();
        let cursor: Option<String> = self.conn.hget(meta, format!("event:{event_id}"))?;
        let Some(cursor) = cursor else {
            return Ok(None);
        };
        let row: StreamRangeReply = self.conn.xrange_count(&stream, &cursor, &cursor, 1)?;
        let body = row
            .ids
            .first()
            .and_then(|r| r.get::<String>("event"))
            .ok_or(Error::HandoffRejected(
                "receipt index points at missing history",
            ))?;
        let event: ReceiptEvent = decode(&stream, &body)?;
        if event.event_id != event_id {
            return Err(Error::HandoffRejected("receipt index mismatches history"));
        }
        Ok(Some(event))
    }

    pub(super) fn require_handoff_event(&mut self, event_id: &str) -> Result<ReceiptEvent> {
        self.handoff_event(event_id)?
            .ok_or(Error::HandoffRejected("required receipt unavailable"))
    }
}

struct ClaimedHandoff {
    index: isize,
    raw: Vec<u8>,
    batch: String,
    letter: String,
    deadline: i64,
    entry: serde_json::Value,
    trailing_spaces: usize,
}

impl ClaimedHandoff {
    fn original(&self) -> Result<&str> {
        self.entry["_relay"]["original"]
            .as_str()
            .ok_or(Error::HandoffRejected("original message id unavailable"))
    }

    fn attempt(&self) -> Result<&str> {
        self.entry["_relay"]["attempt"]
            .as_str()
            .ok_or(Error::HandoffRejected("delivery attempt id unavailable"))
    }

    fn mark_scope(mut self, revision: u64) -> Result<String> {
        let attempt = self.attempt()?.to_owned();
        self.entry["_relay"]["handoff_scope_revision"] = revision.into();
        self.entry["_relay"]["handoff_scope_attempt"] = attempt.into();
        Ok(self.encode())
    }

    fn stamped_revision(&self) -> Option<u64> {
        let scope = &self.entry["_relay"];
        if scope["handoff_scope_attempt"].as_str()? != self.attempt().ok()? {
            return None;
        }
        scope["handoff_scope_revision"].as_u64()
    }

    fn mark_delivered(mut self, evidence: DeliveryEvidence) -> String {
        self.entry["_relay"]["delivered"] = evidence.code().into();
        self.encode()
    }

    fn pending_entry(&self) -> String {
        let mut entry = self.entry.clone();
        if let Some(meta) = entry["_relay"].as_object_mut() {
            meta.remove("attempt");
            meta.remove("delivered");
            meta.remove("handoff_scope_revision");
            meta.remove("handoff_scope_attempt");
        }
        format!("{entry}{:width$}", "", width = self.trailing_spaces)
    }

    fn encode(&self) -> String {
        format!(
            "{} {} {} {}{:width$}",
            self.batch,
            self.letter,
            self.deadline,
            self.entry,
            "",
            width = self.trailing_spaces
        )
    }
}

pub(super) fn handoff_original(body: &[u8]) -> Option<String> {
    let mark = b"\"ticket_handoff\":true";
    if !body.windows(mark.len()).any(|part| part == mark) {
        return None;
    }
    let entry = serde_json::from_slice::<serde_json::Value>(body).ok()?;
    let meta = &entry["_relay"];
    (meta["ticket_handoff"].as_bool() == Some(true))
        .then(|| meta["original"].as_str().map(str::to_owned))
        .flatten()
}

fn checked_lane(proof: &DirectoryRecipient) -> Result<String> {
    proof
        .registration
        .full_address()
        .map(|a| a.to_string())
        .ok_or(Error::HandoffRejected("verified lane unavailable"))
}

fn next_cursor(previous: &str, now: i64) -> Result<String> {
    let invalid = || Error::HandoffRejected("invalid or exhausted receipt stream cursor");
    let (epoch, ordinal) = previous.split_once('-').ok_or_else(invalid)?;
    let (Ok(epoch), Ok(ordinal), Ok(now)) = (
        epoch.parse::<u64>(),
        ordinal.parse::<u64>(),
        u64::try_from(now),
    ) else {
        return Err(invalid());
    };
    if now > epoch {
        return Ok(format!("{now}-0"));
    }
    let ordinal = ordinal.checked_add(1).ok_or_else(invalid)?;
    Ok(format!("{epoch}-{ordinal}"))
}
