//! Atomic receipt writes and side-effect-free bounded exports.

use std::{collections::BTreeMap, sync::LazyLock};

use ix_trace_rs::implements;
use redis::Commands;
use redis::streams::StreamRangeReply;
use serde::{Deserialize, Serialize};

use super::{LOG_CAP, PublicationFence, Relay, decode, encode, inflight::script};
use crate::{
    AgentName, BatchId, Error, Message, Now, Popper, Result, Target,
    receipts::{
        DeliveryEvidence, OrderedReceipt, RECEIPT_EVENT_CAP, RECEIPT_PAGE_CAP, RECEIPT_WINDOW_MS,
        ReceiptCoverageReason, ReceiptEvent, ReceiptExport, ReceiptRequest,
    },
};

static SEND_SCRIPT: LazyLock<String> = LazyLock::new(|| {
    script(
        include_str!("lua/common.lua"),
        include_str!("lua/receipt_send.lua"),
    )
});

pub(super) static OBSERVE_SCRIPT: LazyLock<String> = LazyLock::new(|| {
    script(
        include_str!("lua/common.lua"),
        include_str!("lua/receipt_observe.lua"),
    )
});
/// The stored envelope is distinct from the public message/history shape.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StoredMessage {
    from: AgentName,
    to: Target,
    text: String,
    sent_at_ms: i64,
    #[serde(default)]
    forwarded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    assignment: Option<Box<crate::delivery::ManagedAssignmentStamp>>,
    #[serde(default, rename = "_validity", skip_serializing_if = "Option::is_none")]
    validity: Option<crate::validity::AdmittedValidity>,
    #[serde(
        default,
        rename = "_sender_queue",
        skip_serializing_if = "Option::is_none"
    )]
    sender_queue: Option<AgentName>,
    #[serde(
        default,
        rename = "_replay_of",
        skip_serializing_if = "Option::is_none"
    )]
    replay_of: Option<String>,
    #[serde(default, rename = "_relay")]
    metadata: Option<StoredMetadata>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StoredMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    registration_binding: Option<String>,
    #[serde(default, rename = "recovery", skip_serializing_if = "Option::is_none")]
    _recovery: Option<serde_json::Value>,
    pub(super) original: String,
    pub(super) recipient: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) attempt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    delivered: Option<DeliveryEvidence>,
    #[serde(
        default,
        rename = "ticket_handoff",
        skip_serializing_if = "std::ops::Not::not"
    )]
    _ticket_handoff: bool,
    #[serde(
        default,
        rename = "handoff_scope_revision",
        skip_serializing_if = "Option::is_none"
    )]
    _handoff_scope_revision: Option<u64>,
    #[serde(
        default,
        rename = "handoff_scope_attempt",
        skip_serializing_if = "Option::is_none"
    )]
    _handoff_scope_attempt: Option<String>,
}

/// Serialize ordinary admission with its Relay clock before any enqueue side effect.
#[implements("FR-081-AC-6")]
pub(super) fn admitted_entry(
    message: &Message,
    now: i64,
    valid_for: crate::validity::ValidFor,
    sender_queue: Option<AgentName>,
) -> Result<String> {
    let validity = crate::validity::AdmittedValidity::new(now, valid_for)?;
    let stored = StoredMessage {
        from: message.from.clone(),
        to: message.to.clone(),
        text: message.text.clone(),
        sent_at_ms: message.sent_at_ms,
        forwarded: message.forwarded,
        assignment: message.assignment.clone(),
        validity: message.assignment.is_none().then_some(validity),
        sender_queue,
        replay_of: None,
        metadata: None,
    };
    Ok(encode(&stored))
}

pub(super) fn entry_replay_of(bytes: &[u8]) -> Result<Option<String>> {
    let stored: StoredMessage = serde_json::from_slice(bytes)
        .map_err(|_| crate::Error::DeliveryPreparation("stored replay entry is malformed"))?;
    Ok(stored.replay_of)
}

#[implements("FR-081-AC-7")]
pub(super) fn entry_validity(bytes: &[u8]) -> Result<Option<crate::validity::AdmittedValidity>> {
    let stored: StoredMessage = serde_json::from_slice(bytes)
        .map_err(|_| crate::Error::DeliveryPreparation("ordinary validity entry is malformed"))?;
    Ok(stored.validity)
}

#[implements("FR-081-AC-6", "FR-19430-AC-4")]
pub(super) fn entry_sender_queue(bytes: &[u8]) -> Result<Option<AgentName>> {
    let stored: StoredMessage = serde_json::from_slice(bytes)
        .map_err(|_| crate::Error::DeliveryPreparation("original sender admission is malformed"))?;
    Ok(stored.sender_queue)
}

impl StoredMetadata {
    pub(super) fn binding(&self) -> Result<Option<crate::machine::RegistrationBindingRef>> {
        self.registration_binding
            .as_ref()
            .map(|raw| {
                serde_json::from_str(raw).map_err(|_| {
                    Error::DeliveryPreparation("original M16 recipient binding is malformed")
                })
            })
            .transpose()
    }
    pub(super) fn was_delivered(&self) -> bool {
        self.delivered.is_some()
    }
    pub(super) fn has_recovery_fence(&self) -> bool {
        self._recovery.is_some()
    }
    #[implements("FR-081-AC-5")]
    pub(super) fn authority_fenced(&self) -> bool {
        self._recovery.is_some()
            || self._ticket_handoff
            || self._handoff_scope_revision.is_some()
            || self._handoff_scope_attempt.is_some()
    }
}

pub(super) fn pending_delivery_entry(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut stored: StoredMessage = serde_json::from_slice(bytes)
        .map_err(|_| Error::DeliveryPreparation("managed entry is malformed"))?;
    if let Some(meta) = stored.metadata.as_mut() {
        meta.attempt = None;
        meta.delivered = None;
        meta._handoff_scope_attempt = None;
        meta._handoff_scope_revision = None;
    }
    let mut encoded = encode(&stored).into_bytes();
    encoded.extend(std::iter::repeat_n(
        b' ',
        bytes.iter().rev().take_while(|b| **b == b' ').count(),
    ));
    Ok(encoded)
}

#[implements("FR-078-AC-3")]
pub(crate) fn decode_message(bytes: &[u8]) -> std::result::Result<Message, serde_json::Error> {
    decode_delivery_entry(bytes).map(|(message, _)| message)
}

/// Decodes the public message together with its immutable original receipt ID.
/// The ID remains internal metadata and is never added to the message payload.
#[implements("FR-19430-AC-4")]
pub(crate) fn decode_message_with_original(
    bytes: &[u8],
) -> std::result::Result<(Message, Option<String>), serde_json::Error> {
    decode_delivery_entry(bytes).map(|(message, metadata)| {
        (
            message,
            metadata
                .map(|meta| meta.original)
                .filter(|id| !id.is_empty()),
        )
    })
}

pub(super) fn decode_delivery_entry(
    bytes: &[u8],
) -> std::result::Result<(Message, Option<StoredMetadata>), serde_json::Error> {
    let stored: StoredMessage = serde_json::from_slice(bytes)?;
    // Metadata belongs to persistence, never to the recipient's public payload.
    Ok((
        Message {
            from: stored.from,
            to: stored.to,
            text: stored.text,
            sent_at_ms: stored.sent_at_ms,
            forwarded: stored.forwarded,
            assignment: stored.assignment,
        },
        stored.metadata,
    ))
}

impl Relay {
    /// Returns the latest retained lifecycle outcome for one original enqueue.
    /// This is a read only view of the receipt stream and returns `None` when
    /// the original has no retained receipt evidence.
    #[implements("FR-1580-AC-4", "FR-067-AC-6")]
    pub fn latest_receipt_outcome(
        &mut self,
        original_id: &str,
    ) -> Result<Option<crate::receipts::ReceiptOutcome>> {
        let (_, records) = self.read_receipts()?;
        Ok(records
            .into_iter()
            .filter(|record| {
                receipt_event_matches(original_id, &record.event.original_id)
                    || receipt_event_matches(original_id, &record.event.event_id)
            })
            .last()
            .map(|record| record.event.outcome))
    }

    pub(super) fn queued_receipt_target(&mut self, original_id: &str) -> Result<Option<String>> {
        let (_, records) = self.read_receipts()?;
        Ok(records.into_iter().find_map(|record| {
            let event = record.event;
            ((receipt_event_matches(original_id, &event.original_id)
                || receipt_event_matches(original_id, &event.event_id))
                && event.outcome == crate::receipts::ReceiptOutcome::Queued)
                .then_some(event.target)
        }))
    }

    #[implements("FR-081-AC-6", "FR-081-AC-8")]
    pub(super) fn validate_restored_validity(&mut self, bytes: &[u8]) -> Result<()> {
        let validity = entry_validity(bytes)?;
        let sender_queue = entry_sender_queue(bytes)?;
        if validity.is_none() && sender_queue.is_none() {
            return Ok(());
        }
        let (message, metadata) = decode_delivery_entry(bytes)
            .map_err(|_| crate::Error::DeliveryPreparation("restored admission is malformed"))?;
        let original = metadata
            .ok_or(crate::Error::DeliveryPreparation(
                "restored validity has no original identity",
            ))?
            .original;
        let (cursor, _) = original
            .split_once('/')
            .ok_or(crate::Error::DeliveryPreparation(
                "restored validity has no original enqueue",
            ))?;
        let log = self.keys.log_key();
        let rows: StreamRangeReply = self.conn.xrange_count(&log, cursor, cursor, 1)?;
        let source = rows
            .ids
            .first()
            .and_then(|row| row.get::<String>("msg"))
            .ok_or(crate::Error::DeliveryPreparation(
                "original validity admission is unavailable",
            ))?;
        let source_message = decode_message(source.as_bytes())
            .map_err(|_| crate::Error::DeliveryPreparation("original admission is malformed"))?;
        if entry_validity(source.as_bytes())? != validity
            || entry_sender_queue(source.as_bytes())? != sender_queue
            || source_message.from != message.from
            || source_message.text != message.text
            || source_message.sent_at_ms != message.sent_at_ms
        {
            return Err(crate::Error::DeliveryPreparation(
                "supplied validity differs from original admission",
            ));
        }
        Ok(())
    }

    #[implements("FR-081-AC-2")]
    pub(super) fn enqueue_receipted(
        &mut self,
        message: &Message,
        recipients: &[AgentName],
        publications: &[(String, PublicationFence)],
        idempotency_key: Option<&str>,
    ) -> Result<bool> {
        self.enqueue_receipted_with_validity(
            message,
            recipients,
            publications,
            idempotency_key,
            Default::default(),
        )
    }

    #[implements("FR-081-AC-6")]
    pub(super) fn enqueue_receipted_with_validity(
        &mut self,
        message: &Message,
        recipients: &[AgentName],
        publications: &[(String, PublicationFence)],
        idempotency_key: Option<&str>,
        valid_for: crate::validity::ValidFor,
    ) -> Result<bool> {
        Self::validate_external_message(message)?;
        let now = self.relay_now_ms()?;
        let sender_queue = self.original_sender_queue(&message.from)?;
        let entry = admitted_entry(message, now, valid_for, sender_queue)?;
        self.enqueue_receipted_entry(message, recipients, publications, idempotency_key, entry)
    }

    #[implements("FR-081-AC-6", "FR-081-AC-7")]
    pub(super) fn enqueue_receipted_entry(
        &mut self,
        message: &Message,
        recipients: &[AgentName],
        publications: &[(String, PublicationFence)],
        idempotency_key: Option<&str>,
        entry: String,
    ) -> Result<bool> {
        Self::validate_external_message(message)?;
        let mut publications = publications.to_vec();
        let mut bindings = BTreeMap::new();
        for recipient in recipients {
            let Some((current, fences)) = self.current_registration_cut(recipient)? else {
                return Ok(false);
            };
            publications.extend(fences);
            bindings.insert(recipient.as_str(), encode(&current.binding));
        }
        let mut command = redis::cmd("EVAL");
        command
            .arg(SEND_SCRIPT.as_str())
            // Receipt storage is read and written by the Lua script. Declare
            // these keys in EVAL's KEYS list so Redis ACL key checks can verify
            // access to every key touched by the script.
            .arg(publications.len() + recipients.len() + 4);
        for (key, _) in &publications {
            command.arg(key);
        }
        for recipient in recipients {
            command.arg(self.keys.inbox_key(recipient));
        }
        command
            .arg(self.keys.log_key())
            .arg(self.keys.openshell_replies_key())
            .arg(self.keys.receipt_stream_key())
            .arg(self.keys.receipt_meta_key())
            .arg(publications.len())
            .arg(recipients.len());
        for (_, publication) in &publications {
            match publication {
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
        command.arg(entry).arg(LOG_CAP).arg("");
        for recipient in recipients {
            command.arg(recipient.as_str());
        }
        command
            .arg(encode(&bindings))
            .arg(idempotency_key.unwrap_or(""))
            .arg("ixrelay-native-reply-v1")
            // The shared receipt prelude reads its two keys from the final
            // arguments. Keep them last even when this script has extra inputs.
            .arg(self.keys.receipt_stream_key())
            .arg(self.keys.receipt_meta_key());
        let accepted: i64 = command.query(&mut self.conn)?;
        Ok(accepted == 1)
    }

    /// Persists a transport's successful observation for an existing attempt.
    /// Repeating the observation or naming an expired attempt creates no duplicate.
    /// A failure leaves the pending-observation marker visible to receipt readers.
    pub fn observe_delivery(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        popper: Popper,
        evidence: DeliveryEvidence,
        now: Now,
    ) -> Result<usize> {
        if self.handoff_route(agent, batch, popper)? {
            return self.observe_handoff_delivery(agent, batch, popper, Some(evidence), false);
        }
        let count: i64 = redis::cmd("EVAL")
            .arg(OBSERVE_SCRIPT.as_str())
            .arg(1)
            .arg(self.keys.inflight_key(agent))
            .arg(batch.get())
            .arg(popper.letter().to_string())
            .arg(evidence.code())
            .arg(now.arg())
            .arg(self.keys.receipt_stream_key())
            .arg(self.keys.receipt_meta_key())
            .query(&mut self.conn)?;
        usize::try_from(count).map_err(|_| Error::InflightUnreadable {
            lead: agent.clone(),
        })
    }

    /// Reads receipt history without changing any inbox, lease or receipt state.
    /// Unreadable source evidence is returned as explicitly unavailable coverage.
    /// The request's interval is measured by observation time, including when the
    /// source event time is unknown or moves backwards.
    #[implements("FR-067-AC-6", "FR-067-AC-7")]
    pub fn receipt_export(&mut self, request: &ReceiptRequest) -> Result<ReceiptExport> {
        validate_request(request)?;
        let mut export = empty_export(request);
        let result = self.read_receipts();
        let Ok((metadata, records)) = result else {
            export
                .reasons
                .push(ReceiptCoverageReason::SourceUnavailable);
            return Ok(export);
        };
        populate_export(request, &metadata, records, &mut export)?;
        Ok(export)
    }

    pub(super) fn read_receipts(
        &mut self,
    ) -> Result<(BTreeMap<String, String>, Vec<OrderedReceipt>)> {
        let mut pipeline = redis::pipe();
        pipeline
            .atomic()
            .cmd("HGETALL")
            .arg(self.keys.receipt_meta_key())
            .cmd("XRANGE")
            .arg(self.keys.receipt_stream_key())
            .arg("-")
            .arg("+")
            .arg("COUNT")
            .arg(RECEIPT_EVENT_CAP + 1);
        let (metadata, stream): (BTreeMap<String, String>, StreamRangeReply) =
            pipeline.query(&mut self.conn)?;
        if metadata.get("last_cursor") != stream.ids.last().map(|row| &row.id) {
            return Err(Error::InvalidName {
                name: "receipt stream does not match its persisted observation boundary".into(),
            });
        }
        if stream.ids.len() > RECEIPT_EVENT_CAP {
            return Err(Error::InvalidName {
                name: "receipt event bound exceeded".into(),
            });
        }
        let key = self.keys.receipt_stream_key();
        let mut events = Vec::with_capacity(stream.ids.len());
        for row in stream.ids {
            let json = row
                .get::<String>("event")
                .ok_or_else(|| Error::InvalidName {
                    name: "receipt event is missing".into(),
                })?;
            let event: ReceiptEvent = decode(&key, &json)?;
            events.push(OrderedReceipt {
                cursor: row.id,
                event,
            });
        }
        Ok((metadata, events))
    }
}

fn receipt_event_matches(message_id: &str, receipt_original_id: &str) -> bool {
    receipt_original_id == message_id
        || receipt_original_id
            .strip_prefix(message_id)
            .is_some_and(|suffix| suffix.starts_with('/'))
}

pub(crate) fn validate_request(request: &ReceiptRequest) -> Result<()> {
    if request.since_ms > request.until_ms
        || request.until_ms > request.now_ms
        || !(1..=RECEIPT_PAGE_CAP).contains(&request.page_size)
        || request
            .after
            .as_ref()
            .is_some_and(|cursor| cursor_parts(cursor).is_none())
    {
        return Err(Error::InvalidName {
            name: "invalid receipt interval, page size or cursor".into(),
        });
    }
    Ok(())
}

fn cursor_parts(cursor: &str) -> Option<(u64, u64)> {
    let (time, sequence) = cursor.split_once('-')?;
    Some((time.parse().ok()?, sequence.parse().ok()?))
}

pub(crate) fn empty_export(request: &ReceiptRequest) -> ReceiptExport {
    ReceiptExport {
        requested_since_ms: request.since_ms,
        requested_until_ms: request.until_ms,
        covered_since_ms: None,
        covered_until_ms: None,
        instrumentation_start_ms: None,
        retention_boundary_ms: request.now_ms.saturating_sub(RECEIPT_WINDOW_MS),
        recording_gap_start_ms: None,
        recording_gap_end_ms: None,
        pending_observations: 0,
        complete: false,
        reasons: Vec::new(),
        events: Vec::new(),
        next_cursor: None,
        has_more: false,
    }
}

#[implements("FR-067-AC-5", "FR-067-AC-6")]
fn populate_export(
    request: &ReceiptRequest,
    metadata: &BTreeMap<String, String>,
    records: Vec<OrderedReceipt>,
    export: &mut ReceiptExport,
) -> Result<()> {
    let number = |key: &str| metadata.get(key).and_then(|v| v.parse::<i64>().ok());
    let Some(start) = number("instrumentation_start_ms") else {
        export
            .reasons
            .push(ReceiptCoverageReason::BeforeInstrumentation);
        return Ok(());
    };
    export.instrumentation_start_ms = Some(start);
    if request.since_ms < start {
        export
            .reasons
            .push(ReceiptCoverageReason::BeforeInstrumentation);
    }
    if let Some(evicted) = number("evicted_through_ms") {
        export.retention_boundary_ms = export.retention_boundary_ms.max(evicted.saturating_add(1));
    }
    if request.since_ms < export.retention_boundary_ms {
        export.reasons.push(ReceiptCoverageReason::Retention);
    }
    let floor = request.since_ms.max(export.retention_boundary_ms);
    if let (Some(first), Some(last)) = (number("gap_start"), number("gap_end"))
        && first <= request.until_ms
        && last >= floor
        && floor <= request.until_ms
    {
        export.recording_gap_start_ms = Some(first.max(floor));
        export.recording_gap_end_ms = Some(last.min(request.until_ms));
    }
    if export.recording_gap_start_ms.is_some() {
        export.reasons.push(ReceiptCoverageReason::RecordingGap);
    }
    export.pending_observations = u64::try_from(
        metadata
            .iter()
            .filter(|(key, value)| {
                key.starts_with("pending:")
                    && value
                        .parse::<i64>()
                        .is_ok_and(|start| start >= floor && start <= request.until_ms)
            })
            .count(),
    )
    .unwrap_or(u64::MAX);
    if export.pending_observations > 0 {
        export
            .reasons
            .push(ReceiptCoverageReason::ObservationPending);
    }
    let after = request.after.as_deref().and_then(cursor_parts);
    let first_cursor = records.first().and_then(|row| cursor_parts(&row.cursor));
    if after
        .zip(first_cursor)
        .is_some_and(|(after, first)| after < first)
    {
        export.reasons.push(ReceiptCoverageReason::CursorEvicted);
    } else if request
        .after
        .as_ref()
        .is_some_and(|cursor| !records.iter().any(|record| &record.cursor == cursor))
    {
        export
            .reasons
            .push(ReceiptCoverageReason::CursorUnavailable);
    }
    let covered_start = request
        .since_ms
        .max(start)
        .max(export.retention_boundary_ms);
    if covered_start <= request.until_ms {
        export.covered_since_ms = Some(covered_start);
        export.covered_until_ms = Some(request.until_ms);
    }
    for record in records {
        let Some(position) = cursor_parts(&record.cursor) else {
            return Err(Error::InvalidName {
                name: "invalid stored receipt cursor".into(),
            });
        };
        let time = record.event.observed_at_ms;
        if time < request.since_ms
            || time > request.until_ms
            || time < request.now_ms.saturating_sub(RECEIPT_WINDOW_MS)
            || after.is_some_and(|after| position <= after)
        {
            continue;
        }
        if export.events.len() == request.page_size {
            export.has_more = true;
            export.next_cursor = export.events.last().map(|row| row.cursor.clone());
            break;
        }
        export.events.push(record);
    }
    export.complete = export.reasons.is_empty();
    Ok(())
}

#[cfg(test)]
mod tests {
    use ix_trace_rs::trace;

    use super::*;

    #[test]
    #[trace("FR-067-AC-5", "FR-067-AC-6", "FR-067-AC-7")]
    fn receipt_gaps_and_pending_are_scoped_to_the_retained_requested_interval() {
        let metadata = BTreeMap::from([
            ("instrumentation_start_ms".into(), "1".into()),
            ("evicted_through_ms".into(), "100".into()),
            ("gap_start".into(), "200".into()),
            ("gap_end".into(), "210".into()),
            ("pending:expired".into(), "99".into()),
            ("pending:current".into(), "150".into()),
        ]);
        for (since, until, gap, pending, complete) in [
            (101, 149, None, 0, true),
            (150, 199, None, 1, false),
            (200, 200, Some((200, 200)), 0, false),
            (205, 220, Some((205, 210)), 0, false),
            (211, 220, None, 0, true),
        ] {
            let request = ReceiptRequest {
                since_ms: since,
                until_ms: until,
                now_ms: 220,
                page_size: 10,
                after: None,
            };
            let mut export = empty_export(&request);
            populate_export(&request, &metadata, Vec::new(), &mut export).unwrap();
            assert_eq!(
                export
                    .recording_gap_start_ms
                    .zip(export.recording_gap_end_ms),
                gap,
                "{since}..{until}"
            );
            assert_eq!(export.pending_observations, pending, "{since}..{until}");
            assert_eq!(export.complete, complete, "{since}..{until}");
        }
        let mut legacy = metadata;
        legacy.insert("gap_start".into(), "10".into());
        legacy.insert("gap_end".into(), "100".into());
        legacy.remove("pending:current");
        let request = ReceiptRequest {
            since_ms: 101,
            until_ms: 199,
            now_ms: RECEIPT_WINDOW_MS + 101,
            page_size: 10,
            after: None,
        };
        let mut export = empty_export(&request);
        populate_export(&request, &legacy, Vec::new(), &mut export).unwrap();
        assert!(export.complete, "{export:?}");
    }

    #[test]
    #[trace("FR-067-AC-5", "FR-067-AC-6")]
    fn receipt_coverage_explains_retention_gap_and_pending_counts() {
        let request = ReceiptRequest {
            since_ms: 10,
            until_ms: 100,
            now_ms: 100,
            page_size: 1,
            after: None,
        };
        let metadata = BTreeMap::from([
            ("instrumentation_start_ms".into(), "1".into()),
            ("evicted_through_ms".into(), "20".into()),
            ("gap_start".into(), "30".into()),
            ("gap_end".into(), "40".into()),
            ("pending:first".into(), "50".into()),
            ("pending:second".into(), "60".into()),
            ("pending:future".into(), "101".into()),
        ]);
        let mut export = empty_export(&request);
        populate_export(&request, &metadata, Vec::new(), &mut export).unwrap();
        assert_eq!(export.retention_boundary_ms, 21);
        assert_eq!(export.recording_gap_start_ms, Some(30));
        assert_eq!(export.recording_gap_end_ms, Some(40));
        assert_eq!(export.pending_observations, 2);
        assert_eq!(
            export.reasons,
            [
                ReceiptCoverageReason::Retention,
                ReceiptCoverageReason::RecordingGap,
                ReceiptCoverageReason::ObservationPending
            ]
        );
        assert!(!export.complete);
        let later = ReceiptRequest {
            since_ms: 70,
            until_ms: 80,
            ..request
        };
        let mut export = empty_export(&later);
        populate_export(&later, &metadata, Vec::new(), &mut export).unwrap();
        assert_eq!(export.recording_gap_start_ms, None);
        assert_eq!(export.recording_gap_end_ms, None);
        assert_eq!(export.pending_observations, 0);
        assert!(export.reasons.is_empty());
        assert!(export.complete);
    }

    /// The activity write is sent on every prompt and tool call of every lane: it stays a
    /// fraction of the full receipt script.
    #[test]
    fn the_activity_script_carries_only_the_receipt_core() {
        let full = script(
            include_str!("lua/common.lua"),
            include_str!("lua/receipt_send.lua"),
        )
        .len();
        let activity = super::super::activity::WRITE.body().len();
        assert!(
            activity * 2 < full,
            "activity {activity}, full receipt {full}"
        );
        assert!(activity < 6_000, "{activity}");
    }
}
