//! Protected schema-4 mutations and independent receipt readback.

use ix_trace_rs::implements;
use redis::{Commands, Pipeline};

use super::{Relay, decode};
use crate::{
    DirectoryRead, DirectoryRecipient, Error, Harness, Message, Result, Target,
    handoff_grant::{
        HANDOFF_SCHEMA, HandoffChallenge, HandoffExpected, HandoffIntent, HandoffOperationId,
        HandoffOutcome, HandoffRecipient, HandoffReply, HandoffRequest,
    },
    native_start::registration_epoch,
    receipts::{RECEIPT_WINDOW_MS, ReceiptEvent, ReceiptOutcome},
};
use redis::streams::StreamRangeReply;

pub(super) struct GrantCommit<'a> {
    pub(super) challenge: &'a HandoffChallenge,
    pub(super) key: String,
    pending: String,
}

impl Relay {
    /// Execute a protected, consumed runtime grant with the relay writer.
    ///
    /// Only the trusted controller may call this method. It authenticates the
    /// native invocation, protects its assignment state, and consumes the grant
    /// before entering this method. Neither DTO authenticates a socket peer.
    /// An ambiguous result is never retried as a mutation.
    #[implements("FR-067-AC-13")]
    pub fn commit_granted_handoff(
        &mut self,
        challenge: &HandoffChallenge,
        request: &HandoffRequest,
    ) -> Result<HandoffReply> {
        let now = self.relay_now_ms()?;
        if challenge.request(request.intent.clone(), now)? != *request {
            return Err(Error::HandoffRejected(
                "request does not answer the exact grant",
            ));
        }
        let HandoffExpected {
            origin,
            assignment,
            recipient,
            intent,
        } = &challenge.expected;
        if recipient.agent_id.is_some() {
            return Err(Error::HandoffRejected(
                "relay has no exact child delivery proof",
            ));
        }
        let sender = self.grant_directory_recipient(&origin.lane)?;
        let receiving = match intent {
            HandoffIntent::Send { .. } => self.grant_directory_recipient(&recipient.lane)?,
            HandoffIntent::Acted { .. } => {
                if origin.binding_id != recipient.binding_id
                    || origin.lane != recipient.lane
                    || origin.native_session_id != recipient.native_session_id
                    || origin.agent_id != recipient.agent_id
                    || origin.registration_epoch != recipient.registration_epoch
                    || origin.scope_revision != recipient.scope_revision
                    || assignment.assignment_generation != recipient.assignment_generation
                {
                    return Err(Error::HandoffRejected(
                        "Acted requires the exact recipient invocation",
                    ));
                }
                self.grant_directory_recipient(&recipient.lane)?
            }
        };
        let grant = GrantCommit::reserve(self, challenge)?;
        let (event_id, outcome) = match intent {
            HandoffIntent::Send { ticket, text, .. } => {
                let message = Message {
                    from: origin.lane.parse()?,
                    to: Target::Agent(receiving.registration.name.clone()),
                    text: text.clone(),
                    sent_at_ms: now,
                    forwarded: false,
                };
                let original = self.send_handoff_inner(
                    &message,
                    &sender,
                    &receiving,
                    ticket,
                    (origin.scope_revision, &challenge.operation_id),
                    Some(&grant),
                )?;
                (format!("{original}/enqueue/queued"), HandoffOutcome::Queued)
            }
            HandoffIntent::Acted {
                ticket,
                delivery_id,
            } => {
                let event = self.accept_handoff_inner(
                    &receiving,
                    delivery_id,
                    ticket,
                    origin.scope_revision,
                    Some(&grant),
                )?;
                (event.event_id, HandoffOutcome::Acted)
            }
        };
        let reply = HandoffReply {
            schema: HANDOFF_SCHEMA,
            operation_id: challenge.operation_id.clone(),
            event_id,
            outcome,
        };
        self.read_granted_handoff(challenge, &reply)?;
        Ok(reply)
    }

    /// Verify that a reply names the exact grant's retained, committed result.
    /// This is a historical read: it provides no permission to write or replay.
    #[implements("FR-067-AC-13")]
    pub fn read_granted_handoff(
        &mut self,
        challenge: &HandoffChallenge,
        reply: &HandoffReply,
    ) -> Result<ReceiptEvent> {
        challenge.validate()?;
        challenge.check_reply(reply)?;
        let key = GrantCommit::key(self, challenge)?;
        let committed: Option<String> = self.conn.get(&key)?;
        if committed.as_deref() != Some(&commit_value(challenge, &reply.event_id)) {
            return Err(Error::HandoffRejected(
                "operation does not track this committed receipt",
            ));
        }
        let event = self.require_handoff_event(&reply.event_id)?;
        let binding = event
            .handoff
            .as_ref()
            .ok_or(Error::HandoffRejected("missing handoff binding"))?;
        let authority = challenge.authority();
        let now = self.relay_now_ms()?;
        let matches = match &challenge.expected.intent {
            HandoffIntent::Send { text, .. } => {
                let log_id = event
                    .original_id
                    .strip_suffix("/1")
                    .ok_or(Error::HandoffRejected("queued handoff id malformed"))?;
                let log: StreamRangeReply =
                    self.conn
                        .xrange_count(self.keys.log_key(), log_id, log_id, 1)?;
                let body = log.ids.first().and_then(|row| row.get::<String>("msg"));
                let message: Option<Message> = body
                    .as_ref()
                    .map(|body| decode(&self.keys.log_key(), body))
                    .transpose()?;
                event.outcome == ReceiptOutcome::Queued
                    && binding.send_authority.as_ref() == Some(&authority)
                    && binding.send_operation_id.as_deref() == Some(&challenge.operation_id)
                    && message.is_some_and(|message| message.text == *text)
            }
            HandoffIntent::Acted { delivery_id, .. } => {
                let delivery = self.require_handoff_event(delivery_id)?;
                event.outcome == ReceiptOutcome::Acted
                    && binding.acted_authority.as_ref() == Some(&authority)
                    && binding.delivery_id.as_deref() == Some(delivery_id)
                    && delivery.outcome == ReceiptOutcome::Delivered
                    && event.original_id == delivery.original_id
                    && event.attempt_id.is_some()
                    && event.attempt_id == delivery.attempt_id
                    && event.target == delivery.target
            }
        };
        if !matches
            || event.observed_at_ms >= challenge.expires_at_ms
            || event.observed_at_ms > now
            || event.observed_at_ms < now.saturating_sub(RECEIPT_WINDOW_MS)
        {
            return Err(Error::HandoffRejected(
                "retained receipt does not match the exact grant",
            ));
        }
        Ok(event)
    }

    fn grant_directory_recipient(&mut self, lane: &str) -> Result<DirectoryRecipient> {
        match self.directory_recipient(&lane.parse()?)? {
            DirectoryRead::Unique(proof) => Ok(*proof),
            _ => Err(Error::HandoffRejected("exact native lane unavailable")),
        }
    }
}

impl<'a> GrantCommit<'a> {
    fn key(relay: &Relay, challenge: &HandoffChallenge) -> Result<String> {
        let operation = HandoffOperationId::new(&challenge.operation_id)
            .ok_or(Error::HandoffRejected("invalid protected operation ID"))?;
        Ok(relay.keys.handoff_operation_key(&operation))
    }

    #[implements("FR-067-AC-13")]
    fn reserve(relay: &mut Relay, challenge: &'a HandoffChallenge) -> Result<Self> {
        let key = Self::key(relay, challenge)?;
        let pending = format!("pending:{}", challenge.challenge);
        let result: Option<String> = redis::cmd("SET")
            .arg(&key)
            .arg(&pending)
            .arg("NX")
            .arg("PXAT")
            .arg(challenge.expires_at_ms)
            .query(&mut relay.conn)?;
        if result.as_deref() != Some("OK") {
            return Err(Error::HandoffRejected(
                "protected operation was already reserved",
            ));
        }
        Ok(Self {
            challenge,
            key,
            pending,
        })
    }

    #[implements("FR-067-AC-13")]
    pub(super) fn verify(
        &self,
        relay: &mut Relay,
        sender: &DirectoryRecipient,
        recipient: &DirectoryRecipient,
        recipient_revision: u64,
        now: i64,
    ) -> Result<()> {
        // Redis expires this watched key at the grant deadline. A transaction
        // that reaches EXEC after expiry loses its reservation and aborts.
        let marker: Option<String> = relay.conn.get(&self.key)?;
        if marker.as_deref() != Some(&self.pending) || now >= self.challenge.expires_at_ms {
            return Err(Error::HandoffRejected(
                "protected operation expired before commit",
            ));
        }
        let expected = &self.challenge.expected;
        let origin = &expected.origin;
        let harness = match origin.harness {
            Harness::Codex => "codex",
            Harness::Claude => "claude",
        };
        require_epoch(
            relay,
            sender,
            &origin.lane,
            &origin.native_session_id,
            &origin.registration_epoch,
        )?;
        require_epoch(
            relay,
            recipient,
            &expected.recipient.lane,
            &expected.recipient.native_session_id,
            &expected.recipient.registration_epoch,
        )?;
        if !sender.registration.kind.eq_ignore_ascii_case(harness)
            || recipient_revision != expected.recipient.scope_revision
        {
            return Err(Error::HandoffRejected("protected harness or scope changed"));
        }
        Ok(())
    }

    #[implements("FR-067-AC-13")]
    pub(super) fn record(&self, txn: &mut Pipeline, event_id: &str, now: i64) {
        txn.cmd("SET")
            .arg(&self.key)
            .arg(commit_value(self.challenge, event_id))
            .arg("PXAT")
            .arg(
                self.challenge
                    .expires_at_ms
                    .max(now.saturating_add(RECEIPT_WINDOW_MS)),
            )
            .ignore();
    }
}

/// Match the exact pinned recipient again at the delivery boundary.
#[implements("FR-067-AC-13")]
pub(super) fn require_recipient_epoch(
    proof: &DirectoryRecipient,
    recipient: &HandoffRecipient,
) -> Result<()> {
    if recipient.agent_id.is_some()
        || registration_epoch(&proof.registration).as_deref() != Some(&recipient.registration_epoch)
    {
        return Err(Error::HandoffRejected(
            "recipient's protected delivery binding changed",
        ));
    }
    Ok(())
}

fn require_epoch(
    relay: &mut Relay,
    proof: &DirectoryRecipient,
    lane: &str,
    session: &str,
    epoch: &str,
) -> Result<()> {
    let current = relay.agent(&proof.registration.name)?;
    if proof
        .registration
        .full_address()
        .is_none_or(|address| address.to_string() != lane)
        || proof
            .registration
            .session_id
            .as_ref()
            .is_none_or(|id| id.as_str() != session)
        || registration_epoch(&proof.registration).as_deref() != Some(epoch)
        || !current.is_some_and(|current| {
            registration_epoch(&current).as_deref() == Some(epoch)
                && current.kind.eq_ignore_ascii_case(&proof.registration.kind)
        })
    {
        return Err(Error::HandoffRejected(
            "protected native enrollment changed",
        ));
    }
    Ok(())
}

fn commit_value(grant: &HandoffChallenge, event_id: &str) -> String {
    format!("{}:{}:{event_id}", grant.challenge, grant.expires_at_ms)
}
