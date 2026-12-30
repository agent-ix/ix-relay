//! Protected schema-4 mutations and independent receipt readback.

use ix_trace_rs::implements;
use redis::{Commands, Pipeline, streams::StreamRangeReply};
use serde::{Deserialize, Serialize};

use super::{Relay, decode};
use crate::{
    DirectoryRead, DirectoryRecipient, Error, Harness, Message, Result, Target,
    handoff_grant::{
        HANDOFF_SCHEMA, HandoffAuthority, HandoffChallenge, HandoffExpected, HandoffIntent,
        HandoffOperationId, HandoffOutcome, HandoffRecipient, HandoffReply, HandoffRequest,
    },
    native_start::registration_epoch,
    receipts::{RECEIPT_WINDOW_MS, ReceiptEvent, ReceiptOutcome},
};

pub(super) struct GrantCommit<'a> {
    pub(super) challenge: &'a HandoffChallenge,
    pub(super) key: String,
    pending: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StoredGrant {
    schema: u8,
    operation_id: String,
    challenge: String,
    expires_at_ms: i64,
    event_id: String,
    authority: HandoffAuthority,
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
                    assignment: None,
                };
                let original = self.send_handoff_inner(
                    &message,
                    &sender,
                    &receiving,
                    ticket,
                    (
                        origin.scope_revision,
                        &retained_operation_id(&challenge.operation_id),
                    ),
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
        self.read_granted_handoff(challenge, &reply)
            .map_err(|error| grant.outcome_unknown(error))?;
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
        let Some(committed) = self.grant_record(&challenge.operation_id)? else {
            return Err(Error::HandoffRejected(
                "operation does not track this committed receipt",
            ));
        };
        let authority = challenge.authority();
        if committed.schema != HANDOFF_SCHEMA
            || committed.operation_id != challenge.operation_id
            || committed.challenge != challenge.challenge
            || committed.expires_at_ms != challenge.expires_at_ms
            || committed.event_id != reply.event_id
            || committed.authority != authority
        {
            return Err(Error::HandoffRejected(
                "operation does not track this exact grant and receipt",
            ));
        }
        let event = self.require_handoff_event(&reply.event_id)?;
        let binding = event
            .handoff
            .as_ref()
            .ok_or(Error::HandoffRejected("missing handoff binding"))?;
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
                    && binding.send_operation_id.as_deref()
                        == Some(retained_operation_id(&challenge.operation_id).as_str())
                    && message.is_some_and(|message| message.text == *text)
            }
            HandoffIntent::Acted { delivery_id, .. } => {
                let delivery = self.require_handoff_event(delivery_id)?;
                event.outcome == ReceiptOutcome::Acted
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

    /// Recover the committed receipt after the writer's success reply was lost.
    /// The operation record is read-only here; the grant is never replayed.
    #[implements("FR-067-AC-13")]
    pub fn recover_granted_handoff(
        &mut self,
        challenge: &HandoffChallenge,
    ) -> Result<HandoffReply> {
        challenge.validate()?;
        let committed = self
            .grant_record(&challenge.operation_id)
            .and_then(|record| {
                record.ok_or(Error::HandoffRejected(
                    "protected operation has no committed receipt",
                ))
            })
            .map_err(|error| outcome_unknown(challenge, error))?;
        if committed.schema != HANDOFF_SCHEMA
            || committed.operation_id != challenge.operation_id
            || committed.challenge != challenge.challenge
            || committed.expires_at_ms != challenge.expires_at_ms
            || committed.authority != challenge.authority()
        {
            return Err(Error::HandoffRejected(
                "protected operation belongs to another grant",
            ));
        }
        let outcome = match challenge.expected.intent {
            HandoffIntent::Send { .. } => HandoffOutcome::Queued,
            HandoffIntent::Acted { .. } => HandoffOutcome::Acted,
        };
        let reply = HandoffReply {
            schema: HANDOFF_SCHEMA,
            operation_id: challenge.operation_id.clone(),
            event_id: committed.event_id,
            outcome,
        };
        self.read_granted_handoff(challenge, &reply)
            .map_err(|error| outcome_unknown(challenge, error))?;
        Ok(reply)
    }

    pub(super) fn grant_authority_by_operation(
        &mut self,
        operation_id: &str,
    ) -> Result<Option<HandoffAuthority>> {
        let Some(raw_id) = operation_id.strip_prefix("v4-") else {
            return Ok(None);
        };
        match self.grant_record(raw_id)? {
            Some(record) => Ok(Some(record.authority)),
            None => Err(Error::HandoffRejected(
                "schema-4 send is missing retained grant provenance",
            )),
        }
    }

    pub(super) fn grant_key_for_operation(&self, operation_id: &str) -> Result<Option<String>> {
        let Some(raw_id) = operation_id.strip_prefix("v4-") else {
            return Ok(None);
        };
        let Some(operation) = HandoffOperationId::new(raw_id) else {
            return Ok(None);
        };
        Ok(Some(self.keys.handoff_operation_key(&operation)))
    }

    fn grant_record(&mut self, operation_id: &str) -> Result<Option<StoredGrant>> {
        let raw_id = operation_id.strip_prefix("v4-").unwrap_or(operation_id);
        let Some(operation) = HandoffOperationId::new(raw_id) else {
            return Ok(None);
        };
        let key = self.keys.handoff_operation_key(&operation);
        let raw: Option<String> = self.conn.get(key)?;
        let Some(raw) = raw else {
            return Ok(None);
        };
        let record: StoredGrant = serde_json::from_str(&raw)
            .map_err(|_| Error::HandoffRejected("stored grant provenance is malformed"))?;
        if record.schema != HANDOFF_SCHEMA || record.operation_id != raw_id {
            return Err(Error::HandoffRejected("stored grant identity is invalid"));
        }
        Ok(Some(record))
    }

    fn grant_directory_recipient(&mut self, lane: &str) -> Result<DirectoryRecipient> {
        match self.directory_recipient(&lane.parse()?)? {
            DirectoryRead::Unique(proof) => Ok(*proof),
            _ => Err(Error::HandoffRejected("exact native lane unavailable")),
        }
    }
}

impl<'a> GrantCommit<'a> {
    pub(super) fn outcome_unknown(&self, cause: Error) -> Error {
        outcome_unknown(self.challenge, cause)
    }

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
    pub(super) fn record(&self, txn: &mut Pipeline, event_id: &str, now: i64) -> Result<()> {
        let value = serde_json::to_string(&StoredGrant {
            schema: HANDOFF_SCHEMA,
            operation_id: self.challenge.operation_id.clone(),
            challenge: self.challenge.challenge.clone(),
            expires_at_ms: self.challenge.expires_at_ms,
            event_id: event_id.to_owned(),
            authority: self.challenge.authority(),
        })
        .map_err(|_| Error::HandoffRejected("grant provenance could not be serialized"))?;
        txn.cmd("SET")
            .arg(&self.key)
            .arg(value)
            .arg("PXAT")
            .arg(
                self.challenge
                    .expires_at_ms
                    .max(now.saturating_add(RECEIPT_WINDOW_MS)),
            )
            .ignore();
        Ok(())
    }
}

fn outcome_unknown(challenge: &HandoffChallenge, cause: Error) -> Error {
    Error::HandoffOutcomeUnknown {
        operation_id: challenge.operation_id.clone(),
        cause: Box::new(cause),
    }
}

/// Match the exact pinned recipient again at the delivery boundary.
#[implements("FR-067-AC-13")]
pub(super) fn require_recipient_epoch(
    relay: &mut Relay,
    proof: &DirectoryRecipient,
    recipient: &HandoffRecipient,
) -> Result<()> {
    if recipient.agent_id.is_some() {
        return Err(Error::HandoffRejected(
            "recipient's protected delivery binding changed",
        ));
    }
    require_epoch(
        relay,
        proof,
        &recipient.lane,
        &recipient.native_session_id,
        &recipient.registration_epoch,
    )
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

fn retained_operation_id(operation_id: &str) -> String {
    format!("v4-{operation_id}")
}
