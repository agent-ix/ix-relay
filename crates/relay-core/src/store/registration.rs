// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! M15/M16 persistence mechanism. Rust selects the operating rows; this adapter
//! compares their exact read set and commits state, originals and outbox in one
//! HSET. A lost response is recovered from that same original disposition.

use std::collections::BTreeMap;

use ix_trace_rs::implements;
use redis::Commands;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use super::{AgentList, Relay, SkippedRegistration, decode};
use crate::{
    Address, AgentName, Error, MachineName, Result, SessionId, directory,
    machine::{
        self, ClockEvidence, Committed, EvidenceRef, GenerationRef, IdentityRef, OutboxRecord,
        Output, RegistrationBindingRef, RegistrationStatus, Rejection, RejectionCode,
    },
    registration::{self, ReplacementAdmissionHold, ReplacementIntent, ReplacementPhase},
};

const SCHEMA: u32 = 3;
const MAX_RECORD_BYTES: usize = 1024 * 1024;
const DISPATCH_BATCH: usize = 64;
const CUT_BOUNDS: &str = r#"
local function bounded(key, bytes, items)
  local kind = redis.call('TYPE', key).ok
  local count = 0
  if kind == 'hash' then count = redis.call('HLEN', key)
  elseif kind == 'list' then count = redis.call('LLEN', key)
  elseif kind == 'set' then count = redis.call('SCARD', key)
  elseif kind ~= 'none' and kind ~= 'string' then return false end
  if count > items then return false end
  local size = redis.call('MEMORY', 'USAGE', key, 'SAMPLES', 0)
  return not size or size <= bytes
end
"#;

// The script has no lifecycle predicates. It checks exact bytes and clock
// bounds before its single mutating command, so a provider command error cannot
// leave a partial state/effect/disposition sequence for another input to pass.
const COMMIT: &str = r#"
local kind = redis.call('TYPE', KEYS[1]).ok
if kind ~= 'none' and kind ~= 'hash' then return -2 end
local plan = cjson.decode(ARGV[1])
for _, check in ipairs(plan.external) do
  if not bounded(KEYS[check.key], plan.maximum_external_bytes, plan.maximum_external_items) then return 0 end
  local dump = redis.call('DUMP', KEYS[check.key])
  local digest = dump and redis.sha1hex(dump) or cjson.null
  if digest ~= check.digest then return 0 end
end
for _, check in ipairs(plan.checks) do
  local current = redis.call('HGET', KEYS[1], check.field)
  if check.value == cjson.null then
    if current then return 0 end
  elseif current ~= check.value then return 0 end
end
local time = redis.call('TIME')
local now = time[1] .. string.format('%03d', math.floor(tonumber(time[2]) / 1000))
local function less(a, b)
  if string.len(a) ~= string.len(b) then return string.len(a) < string.len(b) end
  return a < b
end
if plan.not_before ~= cjson.null and less(now, plan.not_before) then return -3 end
if plan.before ~= cjson.null and not less(now, plan.before) then return -3 end
local args = {}
for _, write in ipairs(plan.writes) do
  table.insert(args, write.field)
  table.insert(args, write.value)
end
if #args == 0 then return -2 end
redis.call('HSET', KEYS[1], unpack(args))
return 1
"#;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Stored<T> {
    schema: u32,
    model_revision: String,
    pub(super) value: T,
}

fn stored<T: Serialize>(value: &T) -> Result<String> {
    let raw = serde_json::to_string(&Stored {
        schema: SCHEMA,
        model_revision: machine::SPEC_REVISION.into(),
        value,
    })
    .map_err(|_| {
        Rejection::new(
            RejectionCode::InvalidInput,
            "machine record could not be encoded",
        )
    })?;
    if raw.len() > MAX_RECORD_BYTES {
        return Err(Rejection::new(
            RejectionCode::InvalidInput,
            "machine record exceeds its bounded storage format",
        )
        .into());
    }
    Ok(raw)
}

fn read_stored<T: DeserializeOwned>(key: &str, raw: &str) -> Result<T> {
    if raw.len() > MAX_RECORD_BYTES {
        return Err(Rejection::new(
            RejectionCode::EvidenceUnknown,
            &format!("stored machine record at {key} exceeds its bounded format"),
        )
        .into());
    }
    // Keep the bounded JSON value on the heap while checking its owner header.
    // Decoding the nested typed receipt separately avoids retaining two large
    // generated deserializer frames. RawValue preserves duplicate-field errors.
    let stored: Stored<Box<serde_json::value::RawValue>> = decode(key, raw)?;
    if stored.schema != SCHEMA || stored.model_revision != machine::SPEC_REVISION {
        return Err(Rejection::new(
            RejectionCode::ModelUnavailable,
            &format!("stored machine schema/model revision at {key} is unsupported"),
        )
        .into());
    }
    decode(key, stored.value.get())
}

fn field<T: Serialize>(kind: &str, identity: &T) -> Result<String> {
    let encoded = serde_json::to_string(identity).map_err(|_| {
        Rejection::new(
            RejectionCode::InvalidIdentity,
            "machine field identity could not be encoded",
        )
    })?;
    Ok(format!("{kind}/{encoded}"))
}

pub(super) fn registration_field(subject: &IdentityRef) -> Result<String> {
    field("registration", subject)
}
fn admission_field(subject: &IdentityRef) -> Result<String> {
    field("admission", subject)
}
pub(super) fn directory_field(subject: &IdentityRef) -> Result<String> {
    field("directory", subject)
}
pub(super) fn index_field(address: &Address) -> Result<String> {
    field("address", &address.to_string().to_lowercase())
}
fn event_field(event: &IdentityRef) -> Result<String> {
    field("event", event)
}
fn intent_field(intent: &IdentityRef) -> Result<String> {
    field("intent", intent)
}
fn outbox_field(identity: &IdentityRef) -> Result<String> {
    field("outbox", identity)
}
fn registration_signals_field(host: &MachineName) -> Result<String> {
    field("registration-signals", host)
}

#[implements("FR-1575-AC-1")]
pub(super) fn directory_registration_change(
    record: &OutboxRecord,
) -> Option<(directory::InputKind, RegistrationBindingRef)> {
    let Output::RegistrationEvent(emission) = &record.output else {
        return None;
    };
    let kind = match emission.kind {
        registration::EmissionKind::RegistrationVerified => {
            directory::InputKind::RegistrationVerified
        }
        registration::EmissionKind::RegistrationExpired => {
            directory::InputKind::RegistrationExpired
        }
        registration::EmissionKind::RegistrationRelinked => {
            directory::InputKind::RegistrationRelinked
        }
        registration::EmissionKind::RegistrationReplaced => {
            directory::InputKind::RegistrationReplaced
        }
        registration::EmissionKind::RegistrationRetired => {
            directory::InputKind::RegistrationRetired
        }
        registration::EmissionKind::RegistrationPruned => directory::InputKind::RegistrationPruned,
        registration::EmissionKind::RegistrationClaimed => return None,
    };
    Some((kind, emission.binding.clone()))
}
fn refresh_failure_field(identity: &IdentityRef) -> Result<String> {
    field("refresh-failure", identity)
}
fn displaced_wait_field(state: &registration::State) -> Result<String> {
    let fence = state.fence.as_ref().ok_or_else(|| {
        Rejection::new(
            RejectionCode::EvidenceUnknown,
            "displaced wait has no original generation fence",
        )
    })?;
    field("displaced-wait", &(&state.binding.identity, fence))
}
fn revoked_field(native: &GenerationRef) -> Result<String> {
    field("revoked", native)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AddressIndex {
    pub(super) address: Address,
    pub(super) revision: u64,
    pub(super) live: Vec<RegistrationBindingRef>,
    pub(super) hold: Option<ReplacementAdmissionHold>,
    pub(super) revoked: Vec<GenerationRef>,
}

impl AddressIndex {
    fn empty(address: &Address) -> Self {
        Self {
            address: address.clone(),
            revision: 0,
            live: Vec::new(),
            hold: None,
            revoked: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct HostBindings {
    revision: u64,
    subjects: Vec<IdentityRef>,
}

struct HostInventory {
    bindings: Vec<RegistrationBindingRef>,
    skipped: Vec<SkippedRegistration>,
}

fn registry_record_error(error: &crate::Error) -> bool {
    matches!(
        error,
        crate::Error::Decode { .. } | crate::Error::Machine(_)
    )
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BusinessBinding {
    subject: IdentityRef,
    request: registration::BusinessRequest,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReplacementOriginal {
    request: registration::ReplacementRequest,
    rejection: Option<Rejection>,
    phases: Vec<ReplacementPhaseOriginal>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReplacementPhaseOriginal {
    kind: registration::Kind,
    actor: machine::Actor,
    event: IdentityRef,
}

type MoveHistory = Vec<(IdentityRef, crate::moves::MoveEvent)>;

#[cfg(test)]
mod diagnostic_projection_tests {
    use super::{MoveHistory, move_diagnostic_visible};
    use crate::{
        machine::IdentityRef,
        moves::{MoveEvent, MoveKind},
    };
    use ix_trace_rs::trace;

    fn event(lead: &str, kind: MoveKind, at_ms: i64) -> MoveEvent {
        MoveEvent {
            lead: lead.parse().expect("diagnostic lead"),
            machine: "test-host".parse().expect("diagnostic machine"),
            kind,
            session_id: Some("diagnostic-session".parse().expect("diagnostic session")),
            previous_pane: None,
            pane: Some("w1:p1".parse().expect("diagnostic pane")),
            old_place: None,
            new_place: None,
            at_ms,
        }
    }

    #[test]
    #[trace("FR-043-AC-3")]
    fn committed_rename_visibility_keeps_the_original_gap_anchor_and_every_relink() {
        let identity = IdentityRef {
            kind: "event".into(),
            issuer: "diagnostic-owner".into(),
            id: "first".into(),
        };
        let first = event("test-host:work:code", MoveKind::Rename, 1_000);
        let history: MoveHistory = vec![(identity.clone(), first)];
        let original = history.clone();
        assert!(!move_diagnostic_visible(
            &history,
            &event("test-host:work:code", MoveKind::Rename, 1_001)
        ));
        assert!(!move_diagnostic_visible(
            &history,
            &event("test-host:work:code", MoveKind::Rename, 300_999)
        ));
        assert!(move_diagnostic_visible(
            &history,
            &event("test-host:work:code", MoveKind::Rename, 301_000)
        ));
        assert!(!move_diagnostic_visible(
            &history,
            &event("test-host:work:code", MoveKind::Rename, 999)
        ));
        assert!(move_diagnostic_visible(
            &history,
            &event("test-host:work:code", MoveKind::Relink, 1_001)
        ));
        assert!(move_diagnostic_visible(
            &history,
            &event("test-host:work:other", MoveKind::Rename, 1_001)
        ));
        assert_eq!(history, original);
        let mut history = history;
        history.push((
            identity,
            event("test-host:work:code", MoveKind::Rename, 301_000),
        ));
        assert!(!move_diagnostic_visible(
            &history,
            &event("test-host:work:code", MoveKind::Rename, 301_001)
        ));
    }
}

#[implements("FR-043-AC-3")]
fn move_diagnostic_visible(history: &MoveHistory, diagnostic: &crate::moves::MoveEvent) -> bool {
    diagnostic.kind != crate::moves::MoveKind::Rename
        || history
            .iter()
            .rev()
            .find(|(_, entry)| {
                entry.lead == diagnostic.lead && entry.kind == crate::moves::MoveKind::Rename
            })
            .is_none_or(|(_, entry)| diagnostic.at_ms.saturating_sub(entry.at_ms) >= 5 * 60 * 1000)
}

#[derive(Debug, Clone, Serialize)]
#[serde(deny_unknown_fields)]
struct Receipt<E, R> {
    context: machine::ReceiptContext,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<IdentityRef>,
    envelope: E,
    committed: R,
    registration: Option<registration::RecordedEvent>,
    directory: Option<crate::directory_observation::DirectoryObservation>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EncodedReceipt {
    context: machine::ReceiptContext,
    source: Option<IdentityRef>,
    envelope: Box<serde_json::value::RawValue>,
    committed: Box<serde_json::value::RawValue>,
    registration: Option<Box<serde_json::value::RawValue>>,
    directory: Option<Box<serde_json::value::RawValue>>,
}

impl<'de, E: DeserializeOwned, R: DeserializeOwned> Deserialize<'de> for Receipt<E, R> {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let raw = EncodedReceipt::deserialize(deserializer)?;
        // Decode the same exact fields one at a time; the bounded JSON stays
        // heap-backed instead of nesting large generated receipt visitors.
        Ok(Self {
            context: raw.context,
            source: raw.source,
            envelope: serde_json::from_str(raw.envelope.get()).map_err(serde::de::Error::custom)?,
            committed: serde_json::from_str(raw.committed.get())
                .map_err(serde::de::Error::custom)?,
            registration: raw
                .registration
                .map(|value| serde_json::from_str(value.get()))
                .transpose()
                .map_err(serde::de::Error::custom)?,
            directory: raw
                .directory
                .map(|value| serde_json::from_str(value.get()))
                .transpose()
                .map_err(serde::de::Error::custom)?,
        })
    }
}

#[derive(Serialize)]
struct ClockAdmission<'a> {
    event: &'a registration::Event,
    deadline: &'a machine::Deadline,
    authority: &'a machine::AuthorityEvidence,
}

#[derive(Default)]
struct RegistrationProjection<'a> {
    metadata: Option<&'a crate::Registration>,
    native_target: Option<&'a crate::OpenShellRecipient>,
    expected: Option<&'a RegistrationBindingRef>,
}

#[derive(Serialize)]
struct Check {
    field: String,
    value: Option<String>,
}
#[derive(Serialize)]
struct Write {
    field: String,
    value: String,
}
#[derive(Serialize)]
struct ExternalCheck {
    key: usize,
    digest: Option<String>,
}
#[derive(Serialize)]
struct Plan {
    checks: Vec<Check>,
    writes: Vec<Write>,
    external: Vec<ExternalCheck>,
    maximum_external_bytes: usize,
    maximum_external_items: usize,
    not_before: Option<String>,
    before: Option<String>,
}

struct Snapshot<'a> {
    relay: &'a mut Relay,
    key: String,
    reads: BTreeMap<String, Option<String>>,
    writes: BTreeMap<String, String>,
    external: BTreeMap<String, Option<String>>,
    not_before: Option<i64>,
    before: Option<i64>,
    eligibility_since: Option<i64>,
    receipt_context: Option<machine::ReceiptContext>,
    last_read: Option<String>,
    directory_observation: Option<crate::directory_observation::DirectoryObservation>,
}

impl<'a> Snapshot<'a> {
    fn new(relay: &'a mut Relay) -> Self {
        Self {
            key: relay.keys.machine_authority_key(),
            relay,
            reads: BTreeMap::new(),
            writes: BTreeMap::new(),
            external: BTreeMap::new(),
            not_before: None,
            before: None,
            eligibility_since: None,
            receipt_context: None,
            last_read: None,
            directory_observation: None,
        }
    }

    fn raw(&mut self, field: &str) -> Result<Option<String>> {
        if let Some(raw) = self.reads.get(field) {
            return Ok(raw.clone());
        }
        let (oversized, bytes): (bool, Option<Vec<u8>>) = redis::cmd("EVAL").arg("if redis.call('HSTRLEN', KEYS[1], ARGV[1]) > tonumber(ARGV[2]) then return {1, false} end; return {0, redis.call('HGET', KEYS[1], ARGV[1])}").arg(1).arg(&self.key).arg(field).arg(MAX_RECORD_BYTES).query(&mut self.relay.conn)?;
        let key = format!("{}/{field}", self.key);
        if oversized {
            return Err(Rejection::new(
                RejectionCode::EvidenceUnknown,
                &format!("stored machine record at {key} exceeds its bounded format"),
            )
            .into());
        }
        let raw = bytes
            .map(|bytes| {
                String::from_utf8(bytes).map_err(|_| crate::Error::Decode {
                    key: key.clone(),
                    source: serde_json::Error::io(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "machine record is not UTF-8",
                    )),
                })
            })
            .transpose()?;
        self.reads.insert(field.into(), raw.clone());
        Ok(raw)
    }

    fn context(&mut self) -> Result<machine::ReceiptContext> {
        if let Some(context) = &self.receipt_context {
            return Ok(context.clone());
        }
        let observed_at = jiff::Timestamp::from_millisecond(self.relay.relay_now_ms()?)
            .map_err(|_| {
                Rejection::new(
                    RejectionCode::EvidenceUnknown,
                    "Redis observation timestamp is outside the supported encoding",
                )
            })?
            .to_string();
        let context = machine::ReceiptContext {
            schema_version: SCHEMA,
            producer_occurrence: machine::ProducerOccurrence::Unknown(machine::EvidenceGap {
                cause: "producer_occurrence_not_supplied_by_input".into(),
                owner: "source event producer".into(),
                subject: None,
            }),
            observed_at,
        };
        self.receipt_context = Some(context.clone());
        Ok(context)
    }

    fn read<T: DeserializeOwned>(&mut self, field: &str) -> Result<Option<T>> {
        self.last_read = Some(field.into());
        self.raw(field)?
            .map(|raw| read_stored(&format!("{}/{field}", self.key), &raw))
            .transpose()
    }

    fn skipped(&self, error: crate::Error) -> SkippedRegistration {
        let field = match &error {
            crate::Error::Decode { key, .. } => key.clone(),
            _ => format!(
                "{}/{}",
                self.key,
                self.last_read.as_deref().unwrap_or("unknown-field")
            ),
        };
        SkippedRegistration {
            field,
            error,
            // An authoritative record is not a legacy Registration salvage input.
            raw: Vec::new(),
        }
    }

    fn write<T: Serialize>(&mut self, field: String, value: &T) -> Result<()> {
        self.raw(&field)?;
        self.writes.insert(field, stored(value)?);
        Ok(())
    }

    fn queue_identifier(&mut self, index: String, identity: &IdentityRef) -> Result<()> {
        let mut pending: Vec<IdentityRef> = if let Some(planned) = self.writes.get(&index) {
            read_stored(&self.key, planned)?
        } else {
            self.read(&index)?.unwrap_or_default()
        };
        if !pending.contains(identity) {
            if pending.len() >= super::BACKLOG_SCAN_BOUND {
                return Err(Rejection::new(
                    RejectionCode::EvidenceUnknown,
                    "machine dispatch index is full; original work retained",
                )
                .into());
            }
            pending.push(identity.clone());
            self.write(index, &pending)?;
        }
        Ok(())
    }

    fn before(&mut self, until: i64) {
        self.before = Some(self.before.map_or(until, |old| old.min(until)));
    }
    fn not_before(&mut self, since: i64) {
        self.not_before = Some(self.not_before.map_or(since, |old| old.max(since)));
    }

    fn observe(&mut self, key: String) -> Result<()> {
        if self.external.contains_key(&key) {
            return Ok(());
        }
        let script = format!(
            "{CUT_BOUNDS}\nif not bounded(KEYS[1], tonumber(ARGV[1]), tonumber(ARGV[2])) then return redis.error_reply('machine evidence exceeds bounded snapshot') end; local raw = redis.call('DUMP', KEYS[1]); if raw then return redis.sha1hex(raw) end; return false"
        );
        let digest: Option<String> = redis::cmd("EVAL")
            .arg(script)
            .arg(1)
            .arg(&key)
            .arg(MAX_RECORD_BYTES)
            .arg(super::BACKLOG_SCAN_BOUND)
            .query(&mut self.relay.conn)?;
        self.external.insert(key, digest);
        Ok(())
    }

    fn clock(
        &mut self,
        owner: Option<&IdentityRef>,
        domain: Option<&str>,
    ) -> Result<Option<ClockEvidence>> {
        let (Some(owner), Some(domain)) = (owner, domain) else {
            return Ok(None);
        };
        owner.validate()?;
        if domain.is_empty() {
            return Ok(None);
        }
        let now_ms = self.relay.relay_now_ms()?;
        if now_ms < 0 {
            return Err(Rejection::new(
                RejectionCode::EvidenceUnknown,
                "durable clock is outside its admitted domain",
            )
            .into());
        }
        self.not_before(now_ms);
        Ok(Some(ClockEvidence {
            authority: owner.clone(),
            domain: domain.into(),
            now_ms,
        }))
    }

    fn commit(self, event: &IdentityRef) -> Result<()> {
        let mut keys = vec![self.key.clone()];
        let mut external = Vec::new();
        for (key, digest) in self.external {
            keys.push(key);
            external.push(ExternalCheck {
                key: keys.len(),
                digest,
            });
        }
        let plan = Plan {
            checks: self
                .reads
                .into_iter()
                .map(|(field, value)| Check { field, value })
                .collect(),
            writes: self
                .writes
                .into_iter()
                .map(|(field, value)| Write { field, value })
                .collect(),
            external,
            maximum_external_bytes: MAX_RECORD_BYTES,
            maximum_external_items: super::BACKLOG_SCAN_BOUND,
            not_before: self.not_before.map(|value| value.to_string()),
            before: self.before.map(|value| value.to_string()),
        };
        if plan
            .before
            .as_ref()
            .is_some_and(|value| value.starts_with('-'))
        {
            return Err(Rejection::new(
                RejectionCode::Blocked,
                "original deadline already elapsed",
            )
            .into());
        }
        let encoded = serde_json::to_string(&plan).map_err(|_| {
            Rejection::new(
                RejectionCode::InvalidInput,
                "machine CAS plan could not be encoded",
            )
        })?;
        let reply: std::result::Result<i64, redis::RedisError> = redis::cmd("EVAL")
            .arg(format!("{CUT_BOUNDS}\n{COMMIT}"))
            .arg(keys.len())
            .arg(&keys)
            .arg(encoded)
            .query(&mut self.relay.conn);
        match reply {
            Ok(1) => Ok(()),
            Ok(0) => Err(Rejection::new(
                RejectionCode::StaleRevision,
                "current machine/evidence/index cut changed before commit",
            )
            .into()),
            Ok(-3) => Err(Rejection::new(
                RejectionCode::StaleRevision,
                "original clock bound changed before commit",
            )
            .into()),
            Ok(other) => Err(Error::UnexpectedScriptReply {
                script: "machine_commit",
                reply: other.to_string(),
            }),
            Err(cause) => Err(Error::MachineOutcomeUnknown {
                event: event.clone(),
                cause: Box::new(cause.into()),
            }),
        }
    }

    fn original<E: Serialize, T: DeserializeOwned>(
        &mut self,
        event: &IdentityRef,
        envelope: &E,
    ) -> Result<Option<Committed<T>>> {
        let Some(receipt): Option<Receipt<serde_json::Value, Committed<T>>> =
            self.read(&event_field(event)?)?
        else {
            self.context()?;
            return Ok(None);
        };
        receipt.context.validate()?;
        let current = serde_json::to_value(envelope).map_err(|_| {
            Rejection::new(
                RejectionCode::InvalidInput,
                "input envelope could not be encoded",
            )
        })?;
        if receipt.envelope != current {
            return Err(Rejection::new(
                RejectionCode::IdentityConflict,
                "event identity changed immutable envelope",
            )
            .into());
        }
        let mut committed = receipt.committed;
        committed.replay = true;
        Ok(Some(committed))
    }

    fn finish<E: Serialize, T: Serialize>(
        &mut self,
        envelope: &E,
        committed: &Committed<T>,
    ) -> Result<()> {
        let context = self.context()?;
        self.write(
            event_field(&committed.event)?,
            &Receipt {
                context,
                source: None,
                envelope,
                committed,
                registration: None,
                directory: self.directory_observation.clone(),
            },
        )
    }

    fn recorded_registration(
        &mut self,
        identity: &IdentityRef,
    ) -> Result<Option<registration::RecordedEvent>> {
        let Some(receipt): Option<Receipt<serde_json::Value, Committed<registration::Transition>>> =
            self.read(&event_field(identity)?)?
        else {
            return Ok(None);
        };
        receipt.context.validate()?;
        let Some(recorded) = receipt.registration else {
            return Err(Rejection::new(
                RejectionCode::EvidenceUnknown,
                "canonical input has no accepted registration disposition",
            )
            .into());
        };
        if recorded.event.identity != *identity
            || recorded.event.model_revision != machine::SPEC_REVISION
            || receipt.committed.event != *identity
            || !receipt
                .committed
                .result
                .as_ref()
                .is_ok_and(|result| result.disposition == recorded.disposition)
        {
            return Err(Rejection::new(
                RejectionCode::EvidenceUnknown,
                "canonical registration producer and original receipt disagree",
            )
            .into());
        }
        Ok(Some(recorded))
    }

    fn finish_registration<E: Serialize>(
        &mut self,
        envelope: &E,
        event: &registration::Event,
        committed: &Committed<registration::Transition>,
    ) -> Result<()> {
        let context = self.context()?;
        self.write(
            event_field(&committed.event)?,
            &Receipt {
                context,
                source: None,
                envelope,
                committed,
                registration: committed.result.as_ref().ok().map(|result| {
                    registration::RecordedEvent {
                        event: Box::new(event.clone()),
                        disposition: result.disposition.clone(),
                    }
                }),
                directory: None,
            },
        )
    }

    fn outbox(&mut self, record: &OutboxRecord) -> Result<()> {
        let field = outbox_field(&record.identity)?;
        if let Some(original) = self.read::<OutboxRecord>(&field)? {
            if original != *record {
                return Err(Rejection::new(
                    RejectionCode::IdentityConflict,
                    "outbox identity changed original payload",
                )
                .into());
            }
            return Ok(());
        }
        self.write(field, record)
    }

    fn intent(&mut self, identity: &IdentityRef) -> Result<Option<ReplacementIntent>> {
        self.read(&intent_field(identity)?)
    }

    fn native_revoked(&mut self, native: &GenerationRef) -> Result<bool> {
        let Some(intent): Option<ReplacementIntent> = self.read(&revoked_field(native)?)? else {
            return Ok(false);
        };
        if intent.request.successor.native != *native
            || intent.cancellation.is_none()
            || !matches!(
                intent.phase,
                ReplacementPhase::CancelAuthorized
                    | ReplacementPhase::Cancelled
                    | ReplacementPhase::Finalized
            )
        {
            return Err(Rejection::new(
                RejectionCode::EvidenceUnknown,
                "native admission revocation readback is inconsistent",
            )
            .into());
        }
        Ok(true)
    }
}

fn reference(owner: &IdentityRef, subject: &RegistrationBindingRef, purpose: &str) -> EvidenceRef {
    let mut identity = machine::derived_identity(
        &subject.identity,
        &format!("M16/{purpose}/{}", subject.revision),
    );
    identity.issuer = owner.id.clone();
    identity.kind = "machine_readback".into();
    EvidenceRef {
        identity,
        subject: subject.identity.clone(),
        revision: subject.revision,
        generation: Some(subject.native.clone()),
    }
}

impl Snapshot<'_> {
    fn metadata_for(
        &mut self,
        binding: &RegistrationBindingRef,
    ) -> Result<Option<crate::Registration>> {
        let state: registration::State = self
            .read(&registration_field(&binding.identity)?)?
            .ok_or_else(|| {
                Rejection::new(
                    RejectionCode::EvidenceUnknown,
                    "metadata has no current M16 subject",
                )
            })?;
        if state.binding != *binding {
            return Err(Rejection::new(
                RejectionCode::EvidenceUnknown,
                "M16 subject changed during diagnostic inventory",
            )
            .into());
        }
        let metadata: crate::Registration = self
            .read(&field("metadata", &binding.identity)?)?
            .ok_or_else(|| {
                Rejection::new(
                    RejectionCode::EvidenceUnknown,
                    "M16 metadata projection is missing",
                )
            })?;
        if metadata.name != binding.queue
            || metadata.machine.as_str() != binding.address.server()
            || metadata.session_id.as_ref().map(SessionId::as_str)
                != Some(binding.native.subject.id.as_str())
            || metadata.full_address().as_ref() != Some(&binding.address)
            || (binding.status != RegistrationStatus::Pending
                && registration::pane_projection(&metadata)? != state.pane)
        {
            return Err(Rejection::new(
                RejectionCode::EvidenceUnknown,
                "native metadata and current M16 binding disagree",
            )
            .into());
        }
        Ok(Some(metadata))
    }

    fn project_diagnostics(
        &mut self,
        old: &registration::State,
        next: &registration::State,
        event: &registration::Event,
        metadata: &crate::Registration,
        clock: Option<&ClockEvidence>,
    ) -> Result<()> {
        let previous: Option<crate::Registration> =
            self.read(&field("metadata", &old.binding.identity)?)?;
        let Some(previous) = previous else {
            return Ok(());
        };
        let Some(clock) = clock else {
            return Err(Rejection::new(
                RejectionCode::EvidenceUnknown,
                "diagnostic projection has no owning clock",
            )
            .into());
        };
        if old.binding.native == next.binding.native
            && !registration::same_location_projection(&previous, metadata)?
            && previous.place.is_some()
            && metadata.place.is_some()
            && next.binding.status == RegistrationStatus::Live
        {
            let relink = previous.herdr_pane != metadata.herdr_pane;
            let kind = if relink {
                crate::moves::MoveKind::Relink
            } else {
                crate::moves::MoveKind::Rename
            };
            let mut history: MoveHistory = self.read("move-history")?.unwrap_or_default();
            let diagnostic = crate::moves::MoveEvent {
                lead: metadata.name.clone(),
                machine: metadata.machine.clone(),
                kind,
                session_id: metadata.session_id.clone(),
                previous_pane: if relink {
                    previous.herdr_pane.clone()
                } else {
                    None
                },
                pane: metadata.herdr_pane.clone(),
                old_place: previous.place.clone(),
                new_place: metadata.place.clone(),
                at_ms: clock.now_ms,
            };
            // Every actual address move retains its scope-follow original,
            // including a rename whose user-facing diagnostic was suppressed.
            self.write(field("scope-follow", &event.identity)?, &diagnostic)?;
            let mut pending: Vec<IdentityRef> =
                self.read("scope-follow-pending")?.unwrap_or_default();
            if !pending.contains(&event.identity) {
                pending.push(event.identity.clone());
            }
            self.write("scope-follow-pending".into(), &pending)?;
            if move_diagnostic_visible(&history, &diagnostic) {
                history.push((event.identity.clone(), diagnostic));
                if history.len() > 1000 {
                    history.drain(..history.len() - 1000);
                }
                self.write("move-history".into(), &history)?;
            }
        }
        if next.replacement.is_some()
            && old.replacement.is_none()
            && let Some(pane) = &previous.herdr_pane
        {
            self.write(
                field("replacement-marker", &next.binding.identity)?,
                &Some(crate::moves::PaneReplaced {
                    pane: pane.clone(),
                    seen_last_seen_ms: previous.last_seen_ms,
                    since_ms: clock.now_ms,
                }),
            )?;
        } else if next.binding.status == RegistrationStatus::Live && next.fence.is_none() {
            self.write(
                field("replacement-marker", &next.binding.identity)?,
                &Option::<crate::moves::PaneReplaced>::None,
            )?;
        }
        Ok(())
    }

    fn eligible(&mut self, queue: &AgentName) -> Result<Option<machine::CurrentRegistration>> {
        let Some(policy) = self.relay.machine_policies.registration.clone() else {
            return Ok(None);
        };
        let Some(owner) = &policy.registration_owner else {
            return Ok(None);
        };
        let Some(subject): Option<IdentityRef> = self.read(&field("queue", queue)?)? else {
            return Ok(None);
        };
        let Some(state): Option<registration::State> = self.read(&registration_field(&subject)?)?
        else {
            return Ok(None);
        };
        if state.binding.queue != *queue || state.binding.identity != subject {
            return Err(Rejection::new(
                RejectionCode::EvidenceUnknown,
                "queue projection and current M16 subject disagree",
            )
            .into());
        }
        if state.binding.status != RegistrationStatus::Live || state.fence.is_some() {
            return Ok(None);
        }
        let Some(lease) = &state.binding.lease else {
            return Ok(None);
        };
        let Some(clock) = self.clock(
            policy.clock_authority.as_ref(),
            policy.clock_domain.as_deref(),
        )?
        else {
            return Ok(None);
        };
        if lease.subject != state.binding.identity
            || lease.generation.as_ref() != Some(&state.binding.native)
            || lease.purpose != machine::ClockPurpose::Registration
            || lease.ended_by.is_some()
            || lease.elapsed(&clock) != machine::Truth::False
            || clock.now_ms < lease.started.now_ms
            || policy.model_revision != machine::SPEC_REVISION
            || lease.policy.model_revision != machine::SPEC_REVISION
            || policy.policy_owner.as_ref().is_none_or(|owner| {
                lease.policy.identity.issuer != owner.id || lease.policy.approval.issuer != owner.id
            })
        {
            return Ok(None);
        }
        self.before(lease.ends_at_ms);
        self.eligibility_since = Some(
            self.eligibility_since
                .map_or(lease.started.now_ms, |since| {
                    since.max(lease.started.now_ms)
                }),
        );
        let Some(index): Option<AddressIndex> = self.read(&index_field(&state.binding.address)?)?
        else {
            return Ok(None);
        };
        if index.live.as_slice() != [state.binding.clone()]
            || self.native_revoked(&state.binding.native)?
        {
            return Ok(None);
        }
        if let Some(hold) = &index.hold
            && (hold.intent.phase != ReplacementPhase::Admitted
                || hold.intent.request.successor.identity != subject
                || hold.intent.request.successor.native != state.binding.native)
        {
            return Ok(None);
        }
        let Some(mut metadata) = self.metadata_for(&state.binding)? else {
            return Ok(None);
        };
        if metadata.name != *queue
            || metadata.session_id.as_ref().map(SessionId::as_str)
                != Some(state.binding.native.subject.id.as_str())
            || metadata.full_address().as_ref() != Some(&state.binding.address)
            || metadata.verified_place().is_none()
            || registration::pane_projection(&metadata)? != state.pane
        {
            return Err(Rejection::new(
                RejectionCode::EvidenceUnknown,
                "Live M16 metadata projection is not verified",
            )
            .into());
        }
        if metadata.kind == "codex" {
            let Some(home) = &state.home else {
                return Ok(None);
            };
            if !policy.home_qualifications.contains(&home.qualification)
                || home.reference.generation.as_ref() != Some(&state.binding.native)
            {
                return Ok(None);
            }
            metadata.codex_home = Some(home.canonical.clone().into());
        }
        Ok(Some(machine::CurrentRegistration {
            evidence: reference(owner, &state.binding, "current-eligibility"),
            binding: state.binding,
            metadata,
            observed: clock,
        }))
    }

    fn enqueue_fences(&self) -> Vec<(String, super::PublicationFence)> {
        let mut fences: Vec<_> = self
            .reads
            .iter()
            .map(|(field, raw)| {
                (
                    self.key.clone(),
                    match raw {
                        Some(value) => super::PublicationFence::HashFieldEquals {
                            field: field.clone(),
                            value: value.clone(),
                        },
                        None => super::PublicationFence::HashFieldAbsent {
                            field: field.clone(),
                        },
                    },
                )
            })
            .collect();
        if let Some(until) = self.before {
            fences.push((
                self.key.clone(),
                super::PublicationFence::ClockBefore(until.to_string()),
            ));
        }
        if let Some(since) = self.eligibility_since {
            fences.push((
                self.key.clone(),
                super::PublicationFence::ClockNotBefore(since.to_string()),
            ));
        }
        fences
    }

    fn directory_cut(
        &mut self,
        record: &directory::Record,
        event: &directory::Event,
        source: &directory::Evidence,
        policy: &directory::Policy,
        signal_host: Option<&MachineName>,
    ) -> Result<directory::Evidence> {
        let mut evidence = source.clone();
        evidence.observation = None;
        if event.actor == machine::Actor::Watcher
            && matches!(
                event.input,
                directory::Input::DirectoryPublished(_)
                    | directory::Input::DirectoryRefreshFailed(_)
            )
        {
            let request = &source
                .observation
                .as_ref()
                .ok_or_else(|| {
                    Rejection::new(
                        RejectionCode::EvidenceUnknown,
                        "actual owning acquisition source was not supplied",
                    )
                })?
                .request;
            let local = self.relay.directory_owner.local_binding().map_err(|gap| {
                let mut rejection = Rejection::new(
                    RejectionCode::EvidenceUnknown,
                    "actual local source binding unavailable",
                );
                rejection.gaps.push(gap);
                rejection
            })?;
            if local != request.attempt.local {
                return Err(Rejection::new(
                    RejectionCode::EvidenceUnknown,
                    "acquisition belongs to another local source instance",
                )
                .into());
            }
            let qualified = self.relay.directory_owner.qualify(request).map_err(|gap| {
                let mut rejection = Rejection::new(
                    RejectionCode::EvidenceUnknown,
                    "actual owning acquisition unavailable",
                );
                rejection.gaps.push(gap);
                rejection
            })?;
            if qualified.request != *request {
                return Err(Rejection::new(
                    RejectionCode::EvidenceUnknown,
                    "source returned another observation request",
                )
                .into());
            }
            match &event.input {
                directory::Input::DirectoryPublished(publication) => {
                    qualified.validate_publication(event, policy)?;
                    let crate::directory_observation::ObservationResult::Complete {
                        domains,
                        associations,
                    } = &qualified.result
                    else {
                        return Err(Rejection::new(
                            RejectionCode::EvidenceUnknown,
                            "complete source coverage unavailable",
                        )
                        .into());
                    };
                    let native_owner = self
                        .relay
                        .machine_policies
                        .registration
                        .as_ref()
                        .and_then(|policy| policy.native_owner.as_ref())
                        .ok_or_else(|| {
                            Rejection::new(
                                RejectionCode::EvidenceUnknown,
                                "native provider coverage owner binding unavailable",
                            )
                        })?;
                    if !domains.iter().any(|domain| {
                        domain.domain == crate::directory_observation::SourceDomain::Native
                            && domain.reference.identity.issuer == native_owner.id
                    }) {
                        return Err(Rejection::new(
                            RejectionCode::EvidenceUnknown,
                            "actual native provider coverage is unqualified",
                        )
                        .into());
                    }
                    for association in associations {
                        let binding = publication
                            .bindings
                            .iter()
                            .find(|binding| {
                                binding.native.subject.id == association.session.as_str()
                                    && binding.address == association.address
                            })
                            .ok_or_else(|| {
                                Rejection::new(
                                    RejectionCode::EvidenceUnknown,
                                    "source association lacks its exact M16 binding",
                                )
                            })?;
                        let state: registration::State = self
                            .read(&registration_field(&binding.identity)?)?
                            .ok_or_else(|| {
                                Rejection::new(
                                    RejectionCode::EvidenceUnknown,
                                    "source association has no current M16 owner",
                                )
                            })?;
                        if state.binding != *binding
                            || state.pane != association.pane
                            || self.metadata_for(binding)?.is_none()
                        {
                            return Err(Rejection::new(
                                RejectionCode::EvidenceUnknown,
                                "source location and current M16/metadata cut disagree",
                            )
                            .into());
                        }
                    }
                }
                directory::Input::DirectoryRefreshFailed(_) => {
                    qualified.validate_failure(event, policy)?;
                    if qualified.request.attempt.refresh != record.refresh {
                        return Err(Rejection::new(
                            RejectionCode::EvidenceUnknown,
                            "failed acquisition names another admitted refresh",
                        )
                        .into());
                    }
                }
                _ => {}
            }
            evidence.actor = Some(qualified.authority.clone());
            evidence.references = vec![
                qualified.authority.reference.clone(),
                qualified.reference.clone(),
            ];
            self.directory_observation = Some(qualified.clone());
            evidence.observation = Some(qualified);
        }
        evidence.refresh_failure = None;
        if event.actor == machine::Actor::Resolver
            && let directory::Input::DirectoryRefreshFailed(failure) = &event.input
            && failure.deadline.is_none()
            && let Some(refresh) = &failure.refresh
            && let Some(original) =
                self.read::<directory::CommittedFailure>(&refresh_failure_field(refresh)?)?
        {
            let receipt: Option<Receipt<directory::Event, Committed<directory::Transition>>> =
                self.read(&event_field(&original.event.identity)?)?;
            let valid = receipt.as_ref().is_some_and(|receipt| {
                receipt.envelope == original.event
                    && receipt.committed.result.as_ref().ok() == Some(&original.transition)
                    && receipt.directory.as_ref().is_some_and(|source| {
                        source.validate_failure(&original.event, policy).is_ok()
                    })
            });
            let emission =
                original.transition.emitted_events.iter().find(|emission| {
                    emission.kind == directory::EmissionKind::DirectoryRefreshFailed
                });
            let outbox = emission
                .map(|emission| self.read::<OutboxRecord>(&outbox_field(&emission.identity)?))
                .transpose()?
                .flatten();
            if !valid
                || !matches!((emission, outbox), (Some(emission), Some(outbox))
                if outbox.causation == original.event.identity && outbox.subject == original.event.subject
                    && outbox.output == Output::DirectoryEvent(Box::new(emission.clone())))
            {
                return Err(Rejection::new(
                    RejectionCode::EvidenceUnknown,
                    "Watcher failure is not its exact committed E133 original",
                )
                .into());
            }
            if let Some(emission) = emission {
                evidence.references.push(EvidenceRef {
                    identity: emission.identity.clone(),
                    subject: original.event.subject.clone(),
                    revision: original.transition.next_state.revision,
                    generation: None,
                });
            }
            evidence.refresh_failure = Some(Box::new(original));
        }
        evidence.clock = self.clock(policy.clock.as_ref(), policy.clock_domain.as_deref())?;
        let host = signal_host.cloned().or_else(|| match &event.input {
            directory::Input::DirectoryPublished(publication) => Some(publication.host.clone()),
            directory::Input::DirectoryRefreshRequested(refresh) => Some(refresh.host.clone()),
            directory::Input::DirectoryRefreshFailed(failure) => Some(failure.host.clone()),
            directory::Input::LookupRequested(lookup) => Some(lookup.host.clone()),
            _ => record
                .publication
                .as_ref()
                .map(|publication| publication.host.clone())
                .or_else(|| record.lookup.as_ref().map(|lookup| lookup.host.clone())),
        });
        if let Some(host) = host {
            let sequence = self.relay.keys.directory_sequence_key(&host);
            self.observe(sequence.clone())?;
            evidence.observation_fence = self.relay.conn.get(&sequence)?;
            let hosts: Option<HostBindings> = self.read(&field("host", &host)?)?;
            let mut bindings = Vec::new();
            if let Some(hosts) = hosts {
                for subject in hosts.subjects {
                    let state: registration::State =
                        self.read(&registration_field(&subject)?)?.ok_or_else(|| {
                            Rejection::new(
                                RejectionCode::EvidenceUnknown,
                                "current host binding index contains a missing registration",
                            )
                        })?;
                    if state.binding.address.server() != host.as_str() {
                        return Err(Rejection::new(
                            RejectionCode::EvidenceUnknown,
                            "current host binding index contains a foreign registration",
                        )
                        .into());
                    }
                    bindings.push(state.binding);
                }
            }
            if let directory::Input::RegistrationChanged { binding, .. } = &event.input {
                let current: Option<registration::State> =
                    self.read(&registration_field(&binding.identity)?)?;
                if let Some(current) = current
                    && !bindings.contains(&current.binding)
                {
                    bindings.push(current.binding);
                }
            }
            evidence.registrations = match &policy.registration_authority {
                Some(owner) => {
                    let mut identity =
                        machine::derived_identity(&event.identity, "M15/current-M16-cut");
                    identity.issuer = owner.id.clone();
                    directory::RegistrationCut::Complete {
                        proof: EvidenceRef {
                            identity,
                            subject: record.subject.clone(),
                            revision: record.revision,
                            generation: None,
                        },
                        bindings,
                    }
                }
                None => directory::RegistrationCut::Unavailable {
                    gap: machine::EvidenceGap {
                        cause: "registration_owner_unqualified".into(),
                        owner: "M16".into(),
                        subject: Some(record.subject.clone()),
                    },
                },
            };
            if let directory::Input::RegistrationChanged { change, binding } = &event.input {
                let mut committed = None;
                for reference in &source.references {
                    if let Some(outbox) =
                        self.read::<OutboxRecord>(&outbox_field(&reference.identity)?)?
                        && directory_registration_change(&outbox).as_ref()
                            == Some(&(*change, binding.clone()))
                        && reference.subject == binding.identity
                        && reference.revision == binding.revision
                        && reference.generation.as_ref() == Some(&binding.native)
                    {
                        if committed.is_some() {
                            committed = None;
                            break;
                        }
                        committed = Some(reference.clone());
                    }
                }
                if let Some(reference) = committed {
                    if !evidence.references.contains(&reference) {
                        evidence.references.push(reference);
                    }
                } else {
                    evidence.registrations = directory::RegistrationCut::Unavailable {
                        gap: machine::EvidenceGap {
                            cause: "committed_M16_registration_change_unavailable".into(),
                            owner: "M16 registration outbox".into(),
                            subject: Some(binding.identity.clone()),
                        },
                    };
                }
            }
        }
        if let Some(actor) = &evidence.actor
            && !evidence.references.contains(&actor.reference)
        {
            evidence.references.push(actor.reference.clone());
        }
        if let directory::RegistrationCut::Complete { proof, .. } = &evidence.registrations
            && !evidence.references.contains(proof)
        {
            evidence.references.push(proof.clone());
        }
        Ok(evidence)
    }

    fn persist_directory(
        &mut self,
        event: &directory::Event,
        transition: &directory::Transition,
        policy: &directory::Policy,
    ) -> Result<()> {
        self.write(directory_field(&event.subject)?, &transition.next_state)?;
        if let Some(lookup) = &transition.next_state.lookup {
            let index = field("active-lookups", &lookup.host)?;
            let mut active: Vec<IdentityRef> = self.read(&index)?.unwrap_or_default();
            active.retain(|subject| *subject != event.subject);
            if transition.next_state.state == directory::State::AwaitingRefresh {
                active.push(event.subject.clone());
            }
            self.write(index, &active)?;
        }
        for effect in &transition.effects {
            if let Some(host) = &effect.publication_update {
                self.write(directory_field(&host.subject)?, host)?;
            }
            let identity = machine::derived_identity(
                &event.identity,
                &format!("M15/{}/{:?}", transition.row, effect.kind),
            );
            let consumer = match effect.kind {
                directory::EffectKind::RequestRefresh
                | directory::EffectKind::MarkPublicationDirty => policy.watcher.clone(),
                _ => None,
            };
            let external = matches!(
                effect.kind,
                directory::EffectKind::RequestRefresh | directory::EffectKind::MarkPublicationDirty
            );
            let owner = match event.actor {
                machine::Actor::Resolver => policy.resolver.as_ref(),
                machine::Actor::Clock => policy.clock.as_ref(),
                _ => policy.watcher.as_ref(),
            };
            let acknowledgement = if external {
                None
            } else {
                owner.map(|owner| {
                    let mut identity =
                        machine::derived_identity(&event.identity, "M15/committed-effect");
                    identity.issuer = owner.id.clone();
                    EvidenceRef {
                        identity,
                        subject: event.subject.clone(),
                        revision: transition.next_state.revision,
                        generation: None,
                    }
                })
            };
            let context = self.context()?;
            self.outbox(&OutboxRecord {
                context,
                identity: identity.clone(),
                causation: event.identity.clone(),
                subject: event.subject.clone(),
                output: Output::DirectoryEffect(Box::new(effect.clone())),
                consumer,
                acknowledgement,
            })?;
            if external {
                let subject = if let Some(refresh) = &effect.refresh {
                    let watcher = policy.watcher.as_ref().ok_or_else(|| {
                        Rejection::new(
                            RejectionCode::EvidenceUnknown,
                            "directory scheduling owner is unavailable",
                        )
                    })?;
                    directory::publication_subject(&refresh.host, watcher)
                } else {
                    effect
                        .publication_update
                        .as_ref()
                        .map(|host| host.subject.clone())
                        .unwrap_or_else(|| event.subject.clone())
                };
                self.queue_identifier(field("directory-schedule", &subject)?, &identity)?;
            }
        }
        for emission in &transition.emitted_events {
            if event.actor == machine::Actor::Watcher
                && emission.kind == directory::EmissionKind::DirectoryRefreshFailed
                && let directory::Input::DirectoryRefreshFailed(failure) = &event.input
                && let Some(refresh) = &failure.refresh
            {
                self.write(
                    refresh_failure_field(refresh)?,
                    &directory::CommittedFailure {
                        event: event.clone(),
                        transition: transition.clone(),
                    },
                )?;
            }
            let context = self.context()?;
            self.outbox(&OutboxRecord {
                context,
                identity: emission.identity.clone(),
                causation: event.identity.clone(),
                subject: event.subject.clone(),
                output: Output::DirectoryEvent(Box::new(emission.clone())),
                consumer: None,
                acknowledgement: None,
            })?;
        }
        if transition
            .effects
            .iter()
            .any(|effect| effect.kind == directory::EffectKind::WritePublication)
            && let Some(publication) = &transition.next_state.publication
        {
            self.before(publication.deadline.ends_at_ms);
        }
        if let Some(resolved) = &transition.next_state.resolved
            && resolved.status != directory::ResolutionStatus::Unavailable
        {
            if let Some(publication) = &transition.next_state.publication {
                self.before(publication.deadline.ends_at_ms);
            }
            if let Some(lease) = resolved
                .binding
                .as_ref()
                .and_then(|binding| binding.lease.as_ref())
            {
                self.before(lease.ends_at_ms);
            }
        }
        if matches!(
            transition.next_state.state,
            directory::State::AwaitingRefresh
        ) && let Some(deadline) = transition
            .next_state
            .lookup
            .as_ref()
            .and_then(|lookup| lookup.deadline.as_ref())
        {
            self.before(deadline.ends_at_ms);
        }
        self.acknowledge_directory_schedule(event, transition, policy)?;
        Ok(())
    }

    #[implements("FR-1575-AC-1", "FR-1575-AC-4")]
    fn acknowledge_directory_schedule(
        &mut self,
        event: &directory::Event,
        transition: &directory::Transition,
        policy: &directory::Policy,
    ) -> Result<()> {
        if event.actor != machine::Actor::Watcher {
            return Ok(());
        }
        let published = transition
            .effects
            .iter()
            .any(|effect| effect.kind == directory::EffectKind::WritePublication);
        let completed: Vec<_> = transition
            .effects
            .iter()
            .filter(|effect| {
                matches!(
                    effect.kind,
                    directory::EffectKind::CompleteRefresh | directory::EffectKind::FinishRefresh
                )
            })
            .filter_map(|effect| effect.refresh.as_ref())
            .collect();
        if !published && completed.is_empty() {
            return Ok(());
        }
        let index = field("directory-schedule", &event.subject)?;
        if let Some(mut pending) = self.read::<Vec<IdentityRef>>(&index)? {
            let mut consumed = Vec::new();
            for identity in pending.iter().take(DISPATCH_BATCH) {
                let mut record: OutboxRecord =
                    self.read(&outbox_field(identity)?)?.ok_or_else(|| {
                        Rejection::new(
                            RejectionCode::EvidenceUnknown,
                            "original directory scheduling effect is missing",
                        )
                    })?;
                let Output::DirectoryEffect(effect) = &record.output else {
                    continue;
                };
                let settled = match effect.kind {
                    directory::EffectKind::MarkPublicationDirty => published,
                    directory::EffectKind::RequestRefresh => {
                        published
                            || effect.refresh.as_ref().is_some_and(|refresh| {
                                completed
                                    .iter()
                                    .any(|current| current.identity == refresh.identity)
                            })
                    }
                    _ => false,
                };
                if settled
                    && record.consumer.as_ref() == policy.watcher.as_ref()
                    && record.consumer.is_some()
                {
                    record.acknowledgement = Some(EvidenceRef {
                        identity: event.identity.clone(),
                        subject: event.subject.clone(),
                        revision: transition.next_state.revision,
                        generation: None,
                    });
                    self.write(outbox_field(identity)?, &record)?;
                    consumed.push(identity.clone());
                }
            }
            pending.retain(|identity| !consumed.contains(identity));
            if !consumed.is_empty() {
                self.write(index, &pending)?;
            }
        }
        if published && let Some(publication) = &transition.next_state.publication {
            let index = registration_signals_field(&publication.host)?;
            if let Some(mut pending) = self.read::<Vec<IdentityRef>>(&index)? {
                let mut consumed = Vec::new();
                for identity in pending.iter().take(DISPATCH_BATCH) {
                    let mut record: OutboxRecord =
                        self.read(&outbox_field(identity)?)?.ok_or_else(|| {
                            Rejection::new(
                                RejectionCode::EvidenceUnknown,
                                "original M16 scheduling effect is missing",
                            )
                        })?;
                    let Output::RegistrationEffect(effect) = &record.output else {
                        continue;
                    };
                    let directory::Coverage::Complete { proof, .. } = &publication.coverage else {
                        continue;
                    };
                    if effect.kind == registration::EffectKind::MarkPublicationDirty
                        && record
                            .consumer
                            .as_ref()
                            .is_some_and(|owner| owner.id == proof.identity.issuer)
                    {
                        self.write(
                            field("registration-schedule-ack", &(&publication.host, identity))?,
                            proof,
                        )?;
                        let remaining_field = field("registration-schedule-hosts", identity)?;
                        let mut remaining: Vec<MachineName> =
                            self.read(&remaining_field)?.ok_or_else(|| {
                                Rejection::new(
                                    RejectionCode::EvidenceUnknown,
                                    "original scheduling host set is missing",
                                )
                            })?;
                        remaining.retain(|host| host != &publication.host);
                        self.write(remaining_field, &remaining)?;
                        if remaining.is_empty() && record.acknowledgement.is_none() {
                            record.acknowledgement = Some(proof.clone());
                            self.write(outbox_field(identity)?, &record)?;
                        }
                        consumed.push(identity.clone());
                    }
                }
                pending.retain(|identity| !consumed.contains(identity));
                if !consumed.is_empty() {
                    self.write(index, &pending)?;
                }
            }
        }
        Ok(())
    }

    fn hydrate_registration(
        &mut self,
        state: &mut registration::State,
        event: &registration::Event,
        evidence: &mut registration::Evidence,
        policy: &registration::Policy,
    ) -> Result<AddressIndex> {
        let current_subject: Option<IdentityRef> =
            self.read(&field("queue", &state.binding.queue)?)?;
        if let Some(current_subject) = current_subject {
            if current_subject != state.binding.identity {
                let current: registration::State = self
                    .read(&registration_field(&current_subject)?)?
                    .ok_or_else(|| {
                        Rejection::new(
                            RejectionCode::EvidenceUnknown,
                            "current native subject projection is incomplete",
                        )
                    })?;
                let advance = state.binding.status == RegistrationStatus::Absent
                    && matches!(
                        event.kind,
                        registration::Kind::RegistrationRequested
                            | registration::Kind::PolicyResolved
                    )
                    && current.binding.native.subject == state.binding.native.subject
                    && evidence.native.as_ref().is_some_and(|native| {
                        native.current == state.binding.native
                            && native.superseded.contains(&current.binding.native)
                    });
                let old_fact = evidence.native.as_ref().is_some_and(|native| {
                    native.current == current.binding.native
                        && native.superseded.contains(&state.binding.native)
                });
                if !advance && !old_fact {
                    evidence.native = None;
                }
            }
        } else if state.binding.status != RegistrationStatus::Absent {
            evidence.native = None;
        }
        let address = if event.kind == registration::Kind::RegistrationRelinked {
            evidence
                .topology
                .as_ref()
                .and_then(|topology| {
                    topology
                        .holders
                        .iter()
                        .find(|holder| holder.native == state.binding.native)
                })
                .map(|holder| &holder.address)
                .unwrap_or(&state.binding.address)
        } else {
            &state.binding.address
        };
        let mut index: AddressIndex = self
            .read(&index_field(address)?)?
            .unwrap_or_else(|| AddressIndex::empty(address));
        if index.address != *address {
            return Err(Rejection::new(
                RejectionCode::EvidenceUnknown,
                "stored address index names another address",
            )
            .into());
        }
        if self.native_revoked(&state.binding.native)?
            && !index.revoked.contains(&state.binding.native)
        {
            index.revoked.push(state.binding.native.clone());
        }
        if let Some(request) = &event.replacement
            && self.native_revoked(&request.successor.native)?
            && !index.revoked.contains(&request.successor.native)
        {
            index.revoked.push(request.successor.native.clone());
        }
        if let Some(intent) = &state.replacement {
            state.replacement = Some(self.intent(&intent.request.identity)?.ok_or_else(|| {
                Rejection::new(
                    RejectionCode::EvidenceUnknown,
                    "original replacement ledger entry is missing",
                )
            })?);
        }
        let mut intents = Vec::new();
        if let Some(intent) = &state.replacement {
            intents.push(intent.clone());
        }
        if let Some(hold) = &mut index.hold {
            let current = self.intent(&hold.intent.request.identity)?.ok_or_else(|| {
                Rejection::new(
                    RejectionCode::EvidenceUnknown,
                    "held original intent is missing",
                )
            })?;
            if current.request != hold.intent.request
                || current.token != hold.intent.token
                || current.fence != hold.intent.fence
            {
                return Err(Rejection::new(
                    RejectionCode::EvidenceUnknown,
                    "held original intent conflicts with the address index",
                )
                .into());
            }
            hold.intent = current.clone();
            if !intents
                .iter()
                .any(|intent| intent.request.identity == current.request.identity)
            {
                intents.push(current);
            }
            let old: registration::State = self
                .read(&registration_field(&hold.old.identity)?)?
                .ok_or_else(|| {
                    Rejection::new(
                        RejectionCode::EvidenceUnknown,
                        "held old registration is missing",
                    )
                })?;
            hold.old = old.binding;
            hold.old_fence = old.fence.ok_or_else(|| {
                Rejection::new(
                    RejectionCode::EvidenceUnknown,
                    "held old generation fence is missing",
                )
            })?;
        }
        if let Some(owner) = &policy.registration_owner {
            let (old, old_fence, candidate) = if let Some(intent) = intents
                .iter()
                .find(|intent| {
                    !matches!(
                        intent.phase,
                        ReplacementPhase::Cancelled
                            | ReplacementPhase::Completed
                            | ReplacementPhase::Finalized
                    )
                })
                .or(intents.first())
            {
                let old: Option<registration::State> =
                    self.read(&registration_field(&intent.request.old.identity)?)?;
                let candidate: Option<registration::State> =
                    self.read(&registration_field(&intent.request.successor.identity)?)?;
                (
                    old.as_ref().map(|old| old.binding.clone()),
                    old.and_then(|old| old.fence),
                    candidate.map(|candidate| candidate.binding),
                )
            } else {
                (None, None, None)
            };
            evidence.address_index = Some(registration::AddressIndexEvidence {
                reference: reference(
                    owner,
                    &state.binding,
                    &format!("address/{}", index.revision),
                ),
                address: index.address.clone(),
                live: index.live.clone(),
                hold: index.hold.clone(),
                revoked: index.revoked.clone(),
            });
            evidence.replacement = Some(registration::ReplacementReadback {
                reference: reference(owner, &state.binding, "replacement-obligations"),
                intents,
                old,
                old_fence,
                candidate,
                pending: Vec::new(),
            });
            if let Some(fence) = &state.fence {
                evidence.fence = Some(registration::FenceEvidence {
                    reference: reference(owner, &state.binding, "fence"),
                    fence: fence.clone(),
                });
            }
        } else {
            evidence.address_index = None;
            evidence.replacement = None;
            evidence.fence = None;
        }
        if let Some(request) = &event.replacement
            && matches!(
                event.kind,
                registration::Kind::ReplacementObserved | registration::Kind::RegistrationClaimed
            )
        {
            let candidate: Option<registration::State> =
                self.read(&registration_field(&request.successor.identity)?)?;
            if !match candidate {
                Some(candidate) => candidate.binding == request.successor,
                None => {
                    request.successor.status == RegistrationStatus::Absent
                        && request.successor.revision == 0
                }
            } {
                evidence.replacement_observation = None;
            }
        }
        if let Some(owner) = &policy.registration_owner {
            evidence.successor = evidence
                .replacement
                .as_ref()
                .and_then(|cut| cut.candidate.clone())
                .map(|binding| registration::SuccessorEvidence {
                    reference: reference(owner, &state.binding, "successor"),
                    binding,
                });
            evidence.successor_absence = Some(registration::SuccessorAbsenceEvidence {
                reference: reference(owner, &state.binding, "successor-absence"),
                successors: index
                    .live
                    .iter()
                    .filter(|binding| binding.identity != state.binding.identity)
                    .cloned()
                    .collect(),
            });
        } else {
            evidence.successor = None;
            evidence.successor_absence = None;
        }
        if let Some(mut custody) = evidence.custody.take() {
            let readback: Result<()> = (|| {
                let queue = self.relay.keys.inbox_key(&state.binding.queue);
                let inflight = self.relay.keys.inflight_key(&state.binding.queue);
                let fleet = self.relay.keys.codex_fleet_key(&state.binding.queue);
                let native = self.relay.keys.native_operations_key();
                let wake = self
                    .relay
                    .keys
                    .codex_wake_key(&state.binding.address.to_string().to_lowercase());
                custody.queued = custody.queued.max(self.relay.conn.llen(&queue)?);
                custody.in_flight = custody.in_flight.max(self.relay.conn.llen(&inflight)?);
                if [
                    custody.queued,
                    custody.in_flight,
                    custody.managed,
                    custody.fleet,
                    custody.native_operations,
                    custody.wakes,
                ]
                .iter()
                .any(|count| *count != 0)
                {
                    return Ok(());
                }
                for key in [&queue, &inflight, &fleet, &native, &wake] {
                    self.observe(key.clone())?;
                }
                custody.queued = custody.queued.max(self.relay.conn.llen(&queue)?);
                custody.in_flight = custody.in_flight.max(self.relay.conn.llen(&inflight)?);
                custody.fleet = custody.fleet.max(self.relay.conn.hlen(&fleet)?);
                let programs_key = self.relay.keys.program_index_key();
                self.observe(programs_key.clone())?;
                let programs: Vec<String> = self.relay.conn.smembers(&programs_key)?;
                if programs.len() > super::BACKLOG_SCAN_BOUND {
                    return Err(Rejection::new(
                        RejectionCode::EvidenceUnknown,
                        "scoped wake registry exceeds bounded custody read",
                    )
                    .into());
                }
                for program in programs {
                    let keys = super::Keys::new(self.relay.keys.scoped_codex_wake_prefix(&program));
                    let scoped =
                        keys.codex_wake_key(&state.binding.address.to_string().to_lowercase());
                    self.observe(scoped.clone())?;
                    let exists: bool = self.relay.conn.exists(&scoped)?;
                    custody.wakes = custody.wakes.max(u64::from(exists));
                }
                let operations: Vec<String> = self.relay.conn.hvals(&native)?;
                let mut retained = 0_u64;
                for raw in operations {
                    let operation: crate::native_operation::NativeOperation =
                        decode(&native, &raw)?;
                    if operation.lead == state.binding.queue && !operation.settled {
                        retained = retained.checked_add(1).ok_or_else(|| {
                            Rejection::new(
                                RejectionCode::EvidenceUnknown,
                                "native custody count overflow",
                            )
                        })?;
                    }
                }
                custody.native_operations = custody.native_operations.max(retained);
                let wake_exists: bool = self.relay.conn.exists(&wake)?;
                custody.wakes = custody.wakes.max(u64::from(wake_exists));
                Ok(())
            })();
            match readback {
                Ok(()) => evidence.custody = Some(custody),
                Err(error) if error.is_connection() => return Err(error),
                Err(_) => evidence.custody = None,
            }
        }
        evidence.clock = self.clock(
            policy.clock_authority.as_ref(),
            policy.clock_domain.as_deref(),
        )?;
        evidence.displaced_wait = if state.binding.status == RegistrationStatus::Displaced {
            self.read(&displaced_wait_field(state)?)?
        } else {
            None
        };
        Ok(index)
    }

    fn update_host(&mut self, old: &registration::State, next: &registration::State) -> Result<()> {
        let mut known: Vec<MachineName> = self.read("hosts")?.unwrap_or_default();
        let mut hosts = vec![old.binding.address.server(), next.binding.address.server()];
        hosts.sort_unstable();
        hosts.dedup();
        for host in hosts {
            let host: MachineName = host.parse()?;
            if !known.contains(&host) {
                known.push(host.clone());
            }
            let field = field("host", &host)?;
            let mut bindings: HostBindings = self.read(&field)?.unwrap_or(HostBindings {
                revision: 0,
                subjects: Vec::new(),
            });
            bindings
                .subjects
                .retain(|subject| subject != &next.binding.identity);
            if next.binding.address.server() == host.as_str()
                && !matches!(
                    next.binding.status,
                    RegistrationStatus::Absent | RegistrationStatus::Pruned
                )
            {
                bindings.subjects.push(next.binding.identity.clone());
            }
            bindings.subjects.sort();
            bindings.revision = bindings.revision.checked_add(1).ok_or_else(|| {
                Rejection::new(RejectionCode::InvalidInput, "host index revision exhausted")
            })?;
            self.write(field, &bindings)?;
        }
        known.sort();
        self.write("hosts".into(), &known)?;
        Ok(())
    }

    fn registration_effects(
        &mut self,
        event: &registration::Event,
        old: &registration::State,
        transition: &registration::Transition,
        mut index: AddressIndex,
        policy: &registration::Policy,
    ) -> Result<()> {
        if transition.next.binding.revision == old.binding.revision {
            for effect in &transition.effects {
                if effect.kind == registration::EffectKind::ReturnOriginalDisposition {
                    continue;
                }
                let context = self.context()?;
                self.outbox(&OutboxRecord {
                    context,
                    identity: effect.identity.clone(),
                    causation: event.identity.clone(),
                    subject: event.subject.clone(),
                    output: Output::RegistrationEffect(Box::new(effect.clone())),
                    consumer: None,
                    acknowledgement: policy
                        .registration_owner
                        .as_ref()
                        .map(|owner| reference(owner, &old.binding, "committed-diagnostic")),
                })?;
            }
            return Ok(());
        }
        index
            .live
            .retain(|binding| binding.identity != old.binding.identity);
        if transition.next.binding.status == RegistrationStatus::Live
            && transition.next.binding.address == index.address
        {
            index.live.push(transition.next.binding.clone());
        }
        for effect in &transition.effects {
            if let Some(intent) = &effect.replacement {
                self.write(intent_field(&intent.request.identity)?, intent)?;
                match intent.phase {
                    ReplacementPhase::Held
                    | ReplacementPhase::Admitted
                    | ReplacementPhase::CancelAuthorized => {
                        let (old_binding, old_fence) =
                            if intent.request.old.identity == transition.next.binding.identity {
                                (
                                    transition.next.binding.clone(),
                                    transition.next.fence.clone(),
                                )
                            } else {
                                let old: registration::State = self
                                    .read(&registration_field(&intent.request.old.identity)?)?
                                    .ok_or_else(|| {
                                        Rejection::new(
                                            RejectionCode::EvidenceUnknown,
                                            "replacement old record missing",
                                        )
                                    })?;
                                (old.binding, old.fence)
                            };
                        index.hold = Some(ReplacementAdmissionHold {
                            intent: intent.clone(),
                            old: old_binding,
                            old_fence: old_fence.ok_or_else(|| {
                                Rejection::new(
                                    RejectionCode::EvidenceUnknown,
                                    "replacement old fence missing",
                                )
                            })?,
                        });
                        if intent.phase == ReplacementPhase::CancelAuthorized {
                            if !index.revoked.contains(&intent.request.successor.native) {
                                index.revoked.push(intent.request.successor.native.clone());
                            }
                            self.write(revoked_field(&intent.request.successor.native)?, intent)?;
                        }
                    }
                    ReplacementPhase::Cancelled
                    | ReplacementPhase::Completed
                    | ReplacementPhase::Finalized => {
                        index.hold = None;
                    }
                }
            }
            let external = matches!(
                effect.kind,
                registration::EffectKind::RequestOpenCustodyRecovery
                    | registration::EffectKind::RequestSuccessorCustody
                    | registration::EffectKind::RequestRetiredCustody
                    | registration::EffectKind::MarkPublicationDirty
            );
            let consumer = match effect.kind {
                registration::EffectKind::RequestOpenCustodyRecovery
                | registration::EffectKind::RequestSuccessorCustody
                | registration::EffectKind::RequestRetiredCustody => policy.custody_owner.clone(),
                registration::EffectKind::MarkPublicationDirty => policy.topology_owner.clone(),
                _ => None,
            };
            let acknowledgement = if external {
                None
            } else {
                policy
                    .registration_owner
                    .as_ref()
                    .map(|owner| reference(owner, &transition.next.binding, "committed-effect"))
            };
            let context = self.context()?;
            self.outbox(&OutboxRecord {
                context,
                identity: effect.identity.clone(),
                causation: event.identity.clone(),
                subject: event.subject.clone(),
                output: Output::RegistrationEffect(Box::new(effect.clone())),
                consumer,
                acknowledgement,
            })?;
            if effect.kind == registration::EffectKind::MarkPublicationDirty {
                let mut hosts = Vec::new();
                for host in [
                    old.binding.address.server(),
                    transition.next.binding.address.server(),
                ] {
                    let host: MachineName = host.parse()?;
                    self.queue_identifier(registration_signals_field(&host)?, &effect.identity)?;
                    if !hosts.contains(&host) {
                        hosts.push(host);
                    }
                }
                self.write(
                    field("registration-schedule-hosts", &effect.identity)?,
                    &hosts,
                )?;
            }
            if let Some(deadline) = &effect.deadline
                && deadline.ended_by.is_none()
                && deadline.start_revision == transition.next.binding.revision
            {
                self.before(deadline.ends_at_ms);
            }
        }
        if index.live.len() > 1 {
            return Err(Rejection::new(
                RejectionCode::Ambiguous,
                "atomic M16 index would contain multiple Live holders",
            )
            .into());
        }
        index.revision = index.revision.checked_add(1).ok_or_else(|| {
            Rejection::new(
                RejectionCode::InvalidInput,
                "address index revision exhausted",
            )
        })?;
        self.write(index_field(&index.address)?, &index)?;
        if old.binding.address != transition.next.binding.address {
            let mut previous: AddressIndex = self
                .read(&index_field(&old.binding.address)?)?
                .unwrap_or_else(|| AddressIndex::empty(&old.binding.address));
            if previous.hold.is_some() {
                return Err(Rejection::new(
                    RejectionCode::Blocked,
                    "original address retains a replacement admission hold",
                )
                .into());
            }
            previous
                .live
                .retain(|binding| binding.identity != old.binding.identity);
            previous.revision = previous.revision.checked_add(1).ok_or_else(|| {
                Rejection::new(
                    RejectionCode::InvalidInput,
                    "address index revision exhausted",
                )
            })?;
            self.write(index_field(&previous.address)?, &previous)?;
        }
        for emission in &transition.emissions {
            let context = self.context()?;
            self.outbox(&OutboxRecord {
                context,
                identity: emission.identity.clone(),
                causation: event.identity.clone(),
                subject: event.subject.clone(),
                output: Output::RegistrationEvent(Box::new(emission.clone())),
                consumer: None,
                acknowledgement: None,
            })?;
            if emission.kind != registration::EmissionKind::RegistrationClaimed {
                for host in [
                    old.binding.address.server(),
                    transition.next.binding.address.server(),
                ] {
                    self.queue_identifier(
                        registration_signals_field(&host.parse()?)?,
                        &emission.identity,
                    )?;
                }
            }
        }
        self.update_host(old, &transition.next)?;
        Ok(())
    }
}

fn empty_directory(subject: &IdentityRef, lookup: bool) -> directory::Record {
    directory::Record {
        subject: subject.clone(),
        revision: 0,
        state: if lookup {
            directory::State::LookupStarted
        } else {
            directory::State::Unknown
        },
        publication: None,
        refresh: None,
        lookup: None,
        dirty: false,
        resolved: None,
    }
}

impl Relay {
    pub(super) fn committed_directory_failure(
        &mut self,
        refresh: &IdentityRef,
    ) -> Result<Option<directory::CommittedFailure>> {
        Snapshot::new(self).read(&refresh_failure_field(refresh)?)
    }
    /// Submit an actual complete local topology observation to its owning port.
    #[implements("FR-1576-AC-1", "FR-1576-AC-2", "FR-1576-AC-4")]
    pub fn observe_registration_topology(&mut self, metadata: &crate::Registration) -> Result<()> {
        self.normalize_registration_observation(
            crate::native_start::RegistrationObservationKind::Topology,
            metadata,
        )
    }
    pub(super) fn active_directory_lookups(
        &mut self,
        host: &MachineName,
    ) -> Result<Vec<IdentityRef>> {
        Ok(Snapshot::new(self)
            .read(&field("active-lookups", host)?)?
            .unwrap_or_default())
    }
    /// Qualify ordinary expiry from the Relay's configured clock and actual
    /// persisted original. Displaced expiry additionally requires current
    /// native-end owner evidence through the separate qualification port.
    #[implements("FR-1576-AC-1", "FR-1576-AC-2", "FR-1576-AC-4")]
    pub fn observe_registration_clock(&mut self, queue: &AgentName) -> Result<()> {
        let Some(metadata) = self.machine_metadata(queue)? else {
            return Ok(());
        };
        let Some(state) = self.machine_binding_for_queue(queue)? else {
            return Ok(());
        };
        let now = self.relay_now_ms()?;
        let displaced_wait: Option<registration::DisplacedWaitEvidence> =
            if state.binding.status == RegistrationStatus::Displaced {
                Snapshot::new(self).read(&displaced_wait_field(&state)?)?
            } else {
                None
            };
        let Some(deadline) = state
            .deadlines()
            .chain(displaced_wait.iter().map(|wait| &wait.deadline))
            .filter(|deadline| {
                deadline.ended_by.is_none()
                    && deadline.ends_at_ms <= now
                    && match state.binding.status {
                        RegistrationStatus::Pending => {
                            deadline.purpose == machine::ClockPurpose::Verification
                        }
                        RegistrationStatus::Live | RegistrationStatus::Unverified => {
                            deadline.purpose == machine::ClockPurpose::Registration
                        }
                        RegistrationStatus::Relinking => matches!(
                            deadline.purpose,
                            machine::ClockPurpose::Registration | machine::ClockPurpose::Relink
                        ),
                        RegistrationStatus::Displaced => {
                            deadline.purpose == machine::ClockPurpose::Displaced
                        }
                        _ => false,
                    }
            })
            .min_by_key(|deadline| deadline.ends_at_ms)
        else {
            return Ok(());
        };
        if deadline.purpose != machine::ClockPurpose::Displaced {
            let policy = self.machine_policies.registration.clone().ok_or_else(|| {
                Rejection::new(
                    RejectionCode::EvidenceUnknown,
                    "ordinary expiry has no configured M16 clock policy",
                )
            })?;
            let (Some(clock), Some(domain), Some(policy_owner)) = (
                &policy.clock_authority,
                &policy.clock_domain,
                &policy.policy_owner,
            ) else {
                return Err(Rejection::new(
                    RejectionCode::EvidenceUnknown,
                    "ordinary expiry clock binding or policy owner is unavailable",
                )
                .into());
            };
            let mut owners = policy
                .roles
                .iter()
                .filter(|owner| owner.role == machine::Actor::Clock);
            let owner = owners.next().ok_or_else(|| {
                Rejection::new(
                    RejectionCode::EvidenceUnknown,
                    "ordinary expiry has no configured Clock role authority",
                )
            })?;
            if owners.next().is_some()
                || clock.validate().is_err()
                || owner.identity.validate().is_err()
                || policy_owner.validate().is_err()
                || policy.scope.validate().is_err()
                || domain.is_empty()
                || policy.model_revision != machine::SPEC_REVISION
                || deadline.policy.model_revision != machine::SPEC_REVISION
                || deadline.policy.approval.issuer != policy_owner.id
                || deadline.started.authority != *clock
                || deadline.started.domain != *domain
            {
                return Err(Rejection::new(RejectionCode::EvidenceUnknown, "ordinary expiry has a foreign, unsupported or unqualified original clock binding").into());
            }
            let mut identity = machine::derived_identity(&deadline.identity, "M16/original-expiry");
            identity.issuer = clock.id.clone();
            let event = registration::Event {
                identity,
                subject: state.binding.identity.clone(),
                expected_revision: state.binding.revision,
                model_revision: machine::SPEC_REVISION.into(),
                kind: match deadline.purpose {
                    machine::ClockPurpose::Verification => {
                        registration::Kind::VerificationDeadlineElapsed
                    }
                    machine::ClockPurpose::Registration => {
                        registration::Kind::RegistrationDeadlineElapsed
                    }
                    machine::ClockPurpose::Relink => registration::Kind::RelinkDeadlineElapsed,
                    _ => {
                        return Err(Rejection::new(
                            RejectionCode::InvalidInput,
                            "ordinary clock cannot normalize this deadline purpose",
                        )
                        .into());
                    }
                },
                actor: machine::Actor::Clock,
                actor_identity: clock.clone(),
                native: state.binding.native.clone(),
                request: None,
                deadline: Some(deadline.identity.clone()),
                resolution: None,
                replacement: None,
            };
            let mut proof_identity = machine::derived_identity(&event.identity, "M16/clock-source");
            proof_identity.issuer = owner.identity.id.clone();
            let authority = machine::AuthorityEvidence {
                reference: EvidenceRef {
                    identity: proof_identity,
                    subject: state.binding.identity.clone(),
                    revision: state.binding.revision,
                    generation: Some(state.binding.native.clone()),
                },
                actor: clock.clone(),
                role: machine::Actor::Clock,
                scope: policy.scope.clone(),
            };
            let evidence = registration::Evidence {
                authority: Some(authority.clone()),
                clock: Some(ClockEvidence {
                    authority: clock.clone(),
                    domain: domain.clone(),
                    now_ms: now,
                }),
                ..registration::Evidence::default()
            };
            let envelope = ClockAdmission {
                event: &event,
                deadline,
                authority: &authority,
            };
            self.apply_registration_input(
                &event,
                &evidence,
                &policy,
                RegistrationProjection::default(),
                &envelope,
            )?
            .result?;
            return Ok(());
        }
        let mut observation = crate::native_start::RegistrationObservation::without_generation(
            crate::native_start::RegistrationObservationKind::Clock,
            &metadata,
        );
        observation.identity.kind = "registration_deadline_observation".into();
        if let Some(owner) = self
            .machine_policies
            .registration
            .as_ref()
            .and_then(|policy| policy.clock_authority.as_ref())
        {
            observation.identity.issuer = owner.id.clone();
        }
        observation.deadline = Some(deadline.clone());
        let transition = self.observe_registration_source(observation)?.result?;
        if transition.effects.iter().any(|effect| {
            matches!(
                effect.kind,
                registration::EffectKind::RefuseRequest | registration::EffectKind::RefuseCustody
            )
        }) {
            return Err(Rejection::new(
                RejectionCode::Blocked,
                "owning clock observation was refused",
            )
            .into());
        }
        Ok(())
    }

    /// Observe a genuine harness end through the native owner. End metadata
    /// alone cannot retire a binding or settle any retained original.
    #[implements("FR-1576-AC-1", "FR-1576-AC-2", "FR-1576-AC-4")]
    pub fn observe_registration_end(
        &mut self,
        queue: &AgentName,
        session: &SessionId,
    ) -> Result<()> {
        let Some(metadata) = self.machine_metadata(queue)? else {
            return Ok(());
        };
        if metadata.session_id.as_ref() != Some(session) {
            return Err(Rejection::new(
                RejectionCode::InvalidIdentity,
                "native end names a different original session",
            )
            .into());
        }
        let current = self.machine_binding_for_queue(queue)?;
        let mut observation = crate::native_start::RegistrationObservation::without_generation(
            crate::native_start::RegistrationObservationKind::Retirement,
            &metadata,
        );
        match self
            .registration_owner
            .qualify(&observation, current.as_ref())
        {
            Ok(admission) => observation.admission = Some(admission),
            Err(gap) => observation.unavailable = Some(gap),
        }
        if observation.admission.as_ref().is_some_and(|admission| {
            admission.event.identity != observation.identity
                || admission.event.kind != registration::Kind::NativeSessionEnded
        }) {
            return Err(Rejection::new(
                RejectionCode::InvalidInput,
                "native end port returned a different input",
            )
            .into());
        }
        if current
            .as_ref()
            .is_some_and(|state| state.binding.status == RegistrationStatus::Displaced)
            && let Some(admission) = &observation.admission
        {
            let policy = self.machine_policies.registration.clone().ok_or_else(|| {
                Rejection::new(
                    RejectionCode::EvidenceUnknown,
                    "displaced wait policy unavailable",
                )
            })?;
            self.record_displaced_native_end(&admission.event, &admission.evidence, &policy)?
                .result?;
        } else {
            self.observe_native_registration(&observation)?.result?;
        }
        Ok(())
    }

    /// Persist an exact qualified native-end clock under its original held
    /// fence, without inventing a lifecycle edge or registration revision.
    #[implements("FR-1576-AC-2", "FR-1576-AC-4")]
    pub fn record_displaced_native_end(
        &mut self,
        event: &registration::Event,
        source: &registration::Evidence,
        policy: &registration::Policy,
    ) -> Result<Committed<machine::Deadline>> {
        event.identity.validate()?;
        let envelope = (event, source);
        let mut snapshot = Snapshot::new(self);
        if let Some(original) = snapshot.original(&event.identity, &envelope)? {
            return Ok(original);
        }
        let mut state: registration::State = snapshot
            .read(&registration_field(&event.subject)?)?
            .ok_or_else(|| {
            Rejection::new(
                RejectionCode::EvidenceUnknown,
                "native end has no exact registration",
            )
        })?;
        let mut evidence = source.clone();
        snapshot.hydrate_registration(&mut state, event, &mut evidence, policy)?;
        let result = registration::displaced_wait_deadline(&state, event, &evidence, policy);
        if let Ok(deadline) = &result {
            let owner = policy.registration_owner.as_ref().ok_or_else(|| {
                Rejection::new(
                    RejectionCode::EvidenceUnknown,
                    "displaced clock owner unavailable",
                )
            })?;
            snapshot.write(
                displaced_wait_field(&state)?,
                &registration::DisplacedWaitEvidence {
                    reference: reference(owner, &state.binding, "displaced-clock"),
                    end: deadline.start_event.clone(),
                    deadline: deadline.clone(),
                },
            )?;
        }
        let committed = Committed {
            event: event.identity.clone(),
            result,
            replay: false,
        };
        snapshot.finish(&envelope, &committed)?;
        snapshot.commit(&event.identity)?;
        Ok(committed)
    }

    /// Exact original displaced-end clock for an owning clock adapter. Reading
    /// it grants no expiry, successor, retirement or custody authority.
    pub fn registration_displaced_wait(
        &mut self,
        queue: &AgentName,
    ) -> Result<Option<registration::DisplacedWaitEvidence>> {
        let Some(state) = self.machine_binding_for_queue(queue)? else {
            return Ok(None);
        };
        if state.binding.status != RegistrationStatus::Displaced {
            return Ok(None);
        }
        Snapshot::new(self).read(&displaced_wait_field(&state)?)
    }

    /// Non-authoritative metadata inventory for watcher owner observations.
    /// Protected callers use current_registration or an M15 selected recipient.
    pub fn registration_observations(
        &mut self,
        host: &MachineName,
    ) -> Result<Vec<crate::Registration>> {
        let inventory = self.registration_observation_inventory(host)?;
        if !inventory.skipped.is_empty() {
            return Err(Rejection::new(
                RejectionCode::EvidenceUnknown,
                "complete M16 observation inventory contains unreadable records",
            )
            .into());
        }
        Ok(inventory.registrations)
    }

    /// Tolerant diagnostic inventory for watcher observation dispatch. Skipped
    /// authoritative keys are reported and never count as absent recipients.
    #[implements("FR-008-AC-4", "FR-008-AC-7", "FR-1576-AC-4")]
    pub fn registration_observation_inventory(&mut self, host: &MachineName) -> Result<AgentList> {
        self.machine_inventory(Some(host), false)
    }

    pub(super) fn machine_inventory(
        &mut self,
        host: Option<&MachineName>,
        live_only: bool,
    ) -> Result<AgentList> {
        let hosts = match host {
            Some(host) => vec![host.clone()],
            None => self.machine_hosts()?,
        };
        let mut result = AgentList::default();
        for host in hosts {
            let inventory = self.machine_host_inventory(&host)?;
            result.skipped.extend(inventory.skipped);
            for binding in inventory.bindings {
                let mut snapshot = Snapshot::new(self);
                let read = if live_only {
                    snapshot
                        .eligible(&binding.queue)
                        .map(|current| current.map(|current| current.metadata))
                } else {
                    snapshot.metadata_for(&binding)
                };
                match read {
                    Ok(Some(metadata)) => result.registrations.push(metadata),
                    Ok(None) => {}
                    Err(error) if registry_record_error(&error) => {
                        result.skipped.push(snapshot.skipped(error))
                    }
                    Err(error) => return Err(error),
                }
            }
        }
        result
            .registrations
            .sort_by(|left, right| left.name.cmp(&right.name));
        result
            .registrations
            .dedup_by(|left, right| left.name == right.name);
        result
            .skipped
            .sort_by(|left, right| left.field.cmp(&right.field));
        result
            .skipped
            .dedup_by(|left, right| left.field == right.field);
        Ok(result)
    }

    pub(super) fn registration_move_diagnostics(
        &mut self,
        since: i64,
        limit: usize,
    ) -> Result<(Vec<crate::moves::MoveEvent>, bool)> {
        let history: MoveHistory = Snapshot::new(self)
            .read("move-history")?
            .unwrap_or_default();
        let mut entries: Vec<_> = history
            .into_iter()
            .rev()
            .map(|(_, entry)| entry)
            .filter(|entry| entry.at_ms >= since)
            .collect();
        let more = entries.len() > limit;
        entries.truncate(limit);
        Ok((entries, more))
    }

    pub(super) fn registration_replaced_marker(
        &mut self,
        queue: &AgentName,
    ) -> Result<Option<Option<crate::moves::PaneReplaced>>> {
        let Some(state) = self.machine_binding_for_queue(queue)? else {
            return Ok(None);
        };
        let marker: Option<Option<crate::moves::PaneReplaced>> =
            Snapshot::new(self).read(&field("replacement-marker", &state.binding.identity)?)?;
        let now = self.relay_now_ms()?;
        Ok(Some(marker.flatten().filter(|marker| {
            now >= marker.since_ms && now.saturating_sub(marker.since_ms) < 7 * 24 * 60 * 60 * 1000
        })))
    }

    /// Dispatch only scope-follow intents reserved with admitted M16 moves.
    /// A failed owner call retains the original intent for restart/retry.
    #[implements("FR-1576-AC-3", "FR-057-AC-10")]
    pub fn drain_registration_scope_follows(&mut self, host: &MachineName) -> Result<()> {
        let pending: Vec<IdentityRef> = Snapshot::new(self)
            .read("scope-follow-pending")?
            .unwrap_or_default();
        for identity in pending {
            let diagnostic: crate::moves::MoveEvent = Snapshot::new(self)
                .read(&field("scope-follow", &identity)?)?
                .ok_or_else(|| {
                    Rejection::new(
                        RejectionCode::EvidenceUnknown,
                        "admitted scope-follow original unavailable",
                    )
                })?;
            if diagnostic.machine != *host {
                continue;
            }
            if let Some(place) = &diagnostic.new_place {
                self.follow_lane_scope(diagnostic.old_place.as_ref(), place, &diagnostic.machine)?;
            }
            let mut snapshot = Snapshot::new(self);
            let mut pending: Vec<IdentityRef> =
                snapshot.read("scope-follow-pending")?.unwrap_or_default();
            let current: Option<crate::moves::MoveEvent> =
                snapshot.read(&field("scope-follow", &identity)?)?;
            if current.as_ref() != Some(&diagnostic) {
                return Err(Rejection::new(
                    RejectionCode::IdentityConflict,
                    "scope-follow original changed",
                )
                .into());
            }
            pending.retain(|pending| *pending != identity);
            snapshot.write("scope-follow-pending".into(), &pending)?;
            snapshot.commit(&machine::derived_identity(&identity, "scope-follow-ack"))?;
        }
        Ok(())
    }

    pub(super) fn directory_original_source(
        &mut self,
        identity: &IdentityRef,
    ) -> Result<Option<crate::directory_observation::DirectoryObservation>> {
        let receipt: Option<Receipt<directory::Event, Committed<directory::Transition>>> =
            Snapshot::new(self).read(&event_field(identity)?)?;
        Ok(receipt.and_then(|receipt| receipt.directory))
    }

    pub(super) fn directory_original_event(
        &mut self,
        identity: &IdentityRef,
    ) -> Result<Option<directory::Event>> {
        let receipt: Option<Receipt<directory::Event, Committed<directory::Transition>>> =
            Snapshot::new(self).read(&event_field(identity)?)?;
        Ok(receipt.map(|receipt| receipt.envelope))
    }
    pub(super) fn machine_clock(&mut self, policy: &directory::Policy) -> Result<ClockEvidence> {
        Snapshot::new(self)
            .clock(policy.clock.as_ref(), policy.clock_domain.as_deref())?
            .ok_or_else(|| {
                Rejection::new(
                    RejectionCode::EvidenceUnknown,
                    "qualified M15 clock unavailable",
                )
                .into()
            })
    }

    pub(super) fn machine_hosts(&mut self) -> Result<Vec<MachineName>> {
        Ok(Snapshot::new(self).read("hosts")?.unwrap_or_default())
    }

    pub(super) fn machine_host_queues(&mut self, host: &MachineName) -> Result<Vec<AgentName>> {
        let inventory = self.machine_host_inventory(host)?;
        if !inventory.skipped.is_empty() {
            let mut refusal = Rejection::new(
                RejectionCode::EvidenceUnknown,
                "complete M16 host inventory contains unreadable records",
            );
            refusal.gaps = inventory
                .skipped
                .into_iter()
                .map(|entry| machine::EvidenceGap {
                    cause: "unreadable_authoritative_record".into(),
                    owner: entry.field,
                    subject: None,
                })
                .collect();
            return Err(refusal.into());
        }
        Ok(inventory
            .bindings
            .into_iter()
            .map(|binding| binding.queue)
            .collect())
    }

    fn machine_host_inventory(&mut self, host: &MachineName) -> Result<HostInventory> {
        let mut snapshot = Snapshot::new(self);
        let mut inventory = HostInventory {
            bindings: Vec::new(),
            skipped: Vec::new(),
        };
        let bindings: HostBindings = match snapshot.read(&field("host", host)?) {
            Ok(Some(bindings)) => bindings,
            Ok(None) => return Ok(inventory),
            Err(error) if registry_record_error(&error) => {
                inventory.skipped.push(snapshot.skipped(error));
                return Ok(inventory);
            }
            Err(error) => return Err(error),
        };
        drop(snapshot);
        for subject in bindings.subjects {
            let mut snapshot = Snapshot::new(self);
            let read = (|| {
                let state: registration::State = snapshot
                    .read(&registration_field(&subject)?)?
                    .ok_or_else(|| {
                        Rejection::new(
                            RejectionCode::EvidenceUnknown,
                            "host index names a missing M16 subject",
                        )
                    })?;
                if state.binding.identity != subject
                    || state.binding.address.server() != host.as_str()
                {
                    return Err(Rejection::new(
                        RejectionCode::EvidenceUnknown,
                        "host index and M16 subject disagree",
                    )
                    .into());
                }
                let current: Option<IdentityRef> =
                    snapshot.read(&field("queue", &state.binding.queue)?)?;
                if current.as_ref() != Some(&subject) {
                    return Err(Rejection::new(
                        RejectionCode::EvidenceUnknown,
                        "queue projection and indexed M16 subject disagree",
                    )
                    .into());
                }
                Ok(state.binding)
            })();
            match read {
                Ok(binding) => inventory.bindings.push(binding),
                Err(error) if registry_record_error(&error) => {
                    inventory.skipped.push(snapshot.skipped(error))
                }
                Err(error) => return Err(error),
            }
        }
        inventory
            .bindings
            .sort_by(|left, right| left.queue.cmp(&right.queue));
        inventory
            .bindings
            .dedup_by(|left, right| left.queue == right.queue);
        Ok(inventory)
    }

    pub(super) fn machine_recipient(
        &mut self,
        resolved: &directory::Resolved,
        publication: &directory::PublicationSnapshot,
    ) -> Result<Option<super::directory::DirectoryRecipient>> {
        let Some(binding) = &resolved.binding else {
            return Ok(None);
        };
        let Some(policy) = self.machine_policies.directory.clone() else {
            return Ok(None);
        };
        let mut snapshot = Snapshot::new(self);
        let subject = directory::publication_subject(&publication.host, &publication.watcher);
        let Some(record): Option<directory::Record> = snapshot.read(&directory_field(&subject)?)?
        else {
            return Ok(None);
        };
        if record.publication.as_ref() != Some(publication) {
            return Ok(None);
        }
        let Some(clock) = snapshot.clock(policy.clock.as_ref(), policy.clock_domain.as_deref())?
        else {
            return Ok(None);
        };
        if publication.deadline.elapsed(&clock) != machine::Truth::False
            || publication.deadline.ended_by.is_some()
        {
            return Ok(None);
        }
        snapshot.before(publication.deadline.ends_at_ms);
        snapshot.eligibility_since = Some(publication.deadline.started.now_ms);
        let Some(current) = snapshot.eligible(&binding.queue)? else {
            return Ok(None);
        };
        if current.binding != *binding || current.binding.address != resolved.address {
            return Ok(None);
        }
        Ok(Some(super::directory::DirectoryRecipient {
            registration: current.metadata,
            machine: publication.host.clone(),
            revision: publication.generation,
            fences: snapshot.enqueue_fences(),
            observed_at_ms: clock.now_ms,
            expires_at_ms: publication.deadline.ends_at_ms.min(
                binding
                    .lease
                    .as_ref()
                    .map_or(publication.deadline.ends_at_ms, |lease| lease.ends_at_ms),
            ),
            proof: resolved.clone(),
        }))
    }

    /// Read the owning M16 snapshot for an immutable session queue, including
    /// non-Live states. This read does not authorize a new delivery attempt.
    pub fn registration_for_queue(
        &mut self,
        queue: &AgentName,
    ) -> Result<Option<registration::State>> {
        self.machine_binding_for_queue(queue)
    }

    pub(super) fn machine_metadata(
        &mut self,
        queue: &AgentName,
    ) -> Result<Option<crate::Registration>> {
        let Some(state) = self.machine_binding_for_queue(queue)? else {
            return Ok(None);
        };
        Snapshot::new(self).metadata_for(&state.binding)
    }

    pub(super) fn machine_native_target(
        &mut self,
        queue: &AgentName,
    ) -> Result<Option<crate::OpenShellRecipient>> {
        let Some(state) = self.machine_binding_for_queue(queue)? else {
            return Ok(None);
        };
        Snapshot::new(self).read(&field("native-target", &state.binding.identity)?)
    }

    pub(super) fn native_credential_cut(
        &mut self,
        queue: &AgentName,
    ) -> Result<Option<super::native_credentials::NativeCredentialCut>> {
        let mut snapshot = Snapshot::new(self);
        let Some(subject): Option<IdentityRef> = snapshot.read(&field("queue", queue)?)? else {
            return Ok(None);
        };
        let Some(state): Option<registration::State> =
            snapshot.read(&registration_field(&subject)?)?
        else {
            return Ok(None);
        };
        if state.binding.identity != subject
            || state.binding.queue != *queue
            || matches!(
                state.binding.status,
                RegistrationStatus::Absent | RegistrationStatus::Pruned
            )
        {
            return Ok(None);
        }
        Ok(Some((state.binding, snapshot.enqueue_fences())))
    }

    /// Return eligibility only from current M16 state, original P15 and sole
    /// address ownership. Legacy registry/last-seen fields are not consulted.
    #[implements("FR-1576-AC-1", "FR-1576-AC-2", "FR-1576-AC-3")]
    pub fn current_registration(
        &mut self,
        queue: &AgentName,
    ) -> Result<Option<machine::CurrentRegistration>> {
        Snapshot::new(self).eligible(queue)
    }

    pub(super) fn current_registration_with_fences(
        &mut self,
        queue: &AgentName,
    ) -> Result<
        Option<(
            machine::CurrentRegistration,
            Vec<(String, super::PublicationFence)>,
        )>,
    > {
        let mut snapshot = Snapshot::new(self);
        let current = snapshot.eligible(queue)?;
        Ok(current.map(|current| (current, snapshot.enqueue_fences())))
    }

    pub(super) fn current_registration_at_address(
        &mut self,
        address: &crate::Address,
    ) -> Result<
        Option<(
            machine::CurrentRegistration,
            Vec<(String, super::PublicationFence)>,
        )>,
    > {
        let mut snapshot = Snapshot::new(self);
        let Some(index): Option<AddressIndex> = snapshot.read(&index_field(address)?)? else {
            return Ok(None);
        };
        if index.address != *address || index.live.len() != 1 {
            return Ok(None);
        }
        let binding = index.live[0].clone();
        let Some(current) = snapshot.eligible(&binding.queue)? else {
            return Ok(None);
        };
        if current.binding != binding || current.binding.address != *address {
            return Ok(None);
        }
        Ok(Some((current, snapshot.enqueue_fences())))
    }

    pub(super) fn current_registration_cut(
        &mut self,
        queue: &AgentName,
    ) -> Result<Option<super::machine_commit::RegistrationCut>> {
        let mut snapshot = Snapshot::new(self);
        Ok(snapshot
            .eligible(queue)?
            .map(|current| (current, snapshot.enqueue_fences())))
    }

    #[implements("FR-078-AC-9", "FR-1576-AC-1", "FR-1576-AC-4")]
    pub(super) fn qualify_unchanged_registration_topology(
        &mut self,
        metadata: &crate::Registration,
        expected: &registration::State,
    ) -> Result<Option<machine::CurrentRegistration>> {
        let policy = self.machine_policies.registration.clone().ok_or_else(|| {
            Rejection::new(
                RejectionCode::EvidenceUnknown,
                "M16 owner policy unavailable",
            )
        })?;
        let observation = crate::native_start::RegistrationObservation::without_generation(
            crate::native_start::RegistrationObservationKind::Topology,
            metadata,
        );
        let admission = self
            .registration_owner
            .qualify(&observation, Some(expected))
            .map_err(|gap| {
                let mut refusal = Rejection::new(
                    RejectionCode::EvidenceUnknown,
                    "current owning source unavailable",
                );
                refusal.gaps.push(gap);
                refusal
            })?;
        if admission.event.identity != observation.identity {
            return Err(Rejection::new(
                RejectionCode::InvalidIdentity,
                "owning source returned another observation identity",
            )
            .into());
        }
        let mut snapshot = Snapshot::new(self);
        let Some(current) = snapshot.eligible(&metadata.name)? else {
            return Ok(None);
        };
        let state: registration::State = snapshot
            .read(&registration_field(&expected.binding.identity)?)?
            .ok_or_else(|| {
                Rejection::new(
                    RejectionCode::EvidenceUnknown,
                    "current M16 state unavailable",
                )
            })?;
        if state != *expected || current.binding != expected.binding {
            return Err(Rejection::new(
                RejectionCode::StaleRevision,
                "current registration changed during source qualification",
            )
            .into());
        }
        let retained = snapshot.metadata_for(&state.binding)?.ok_or_else(|| {
            Rejection::new(
                RejectionCode::EvidenceUnknown,
                "current raw metadata projection unavailable",
            )
        })?;
        if !registration::same_location_projection(&retained, metadata)?
            || retained.kind != metadata.kind
            || retained.cwd != metadata.cwd
            || retained.codex_home != metadata.codex_home
        {
            return Err(Rejection::new(
                RejectionCode::StaleRevision,
                "current metadata changed during source qualification",
            )
            .into());
        }
        let mut evidence = admission.evidence;
        evidence.original = registration::OriginalLookup::Unknown;
        evidence.admission = None;
        evidence.producers.clear();
        evidence.replacement_original = registration::ReplacementOriginalLookup::Unknown;
        evidence.clock = snapshot.clock(
            policy.clock_authority.as_ref(),
            policy.clock_domain.as_deref(),
        )?;
        registration::qualify_unchanged_topology(&state, &admission.event, &evidence, &policy)?;
        let fences = snapshot.enqueue_fences();
        let mut confirm = redis::pipe();
        confirm.cmd("PING");
        self.execute_machine_handoff(&confirm, &fences)?;
        Ok(Some(current))
    }

    pub(super) fn machine_binding_for_queue(
        &mut self,
        queue: &AgentName,
    ) -> Result<Option<registration::State>> {
        let mut snapshot = Snapshot::new(self);
        let Some(subject): Option<IdentityRef> = snapshot.read(&field("queue", queue)?)? else {
            return Ok(None);
        };
        let state: Option<registration::State> = snapshot.read(&registration_field(&subject)?)?;
        if state
            .as_ref()
            .is_some_and(|state| state.binding.queue != *queue || state.binding.identity != subject)
        {
            return Err(Rejection::new(
                RejectionCode::EvidenceUnknown,
                "queue projection and M16 subject disagree",
            )
            .into());
        }
        Ok(state)
    }

    /// Read one M15 owning projection, retaining expired publications for diagnosis.
    pub fn directory_state(&mut self, subject: &IdentityRef) -> Result<Option<directory::Record>> {
        subject.validate()?;
        Snapshot::new(self).read(&directory_field(subject)?)
    }

    /// Apply M15 using the current owning publication, M16 cut, observation fence
    /// and durable clock. A lookup's admitted refresh and host projection share
    /// the same atomic original disposition/outbox commit.
    #[implements("FR-1575-AC-1", "FR-1575-AC-2", "FR-1575-AC-4")]
    pub fn apply_directory(
        &mut self,
        event: &directory::Event,
        source: &directory::Evidence,
        policy: &directory::Policy,
    ) -> Result<Committed<directory::Transition>> {
        self.apply_directory_inner(event, source, policy, None)
    }

    #[implements("FR-1575-AC-1")]
    pub(super) fn registration_directory_signals(
        &mut self,
        host: &MachineName,
    ) -> Result<Vec<OutboxRecord>> {
        let mut snapshot = Snapshot::new(self);
        let pending: Vec<IdentityRef> = snapshot
            .read(&registration_signals_field(host)?)?
            .unwrap_or_default();
        let mut records = Vec::new();
        for identity in pending.iter().take(DISPATCH_BATCH) {
            let record = snapshot.read(&outbox_field(identity)?)?.ok_or_else(|| {
                Rejection::new(
                    RejectionCode::EvidenceUnknown,
                    "original M16 directory signal is missing",
                )
            })?;
            records.push(record);
        }
        Ok(records)
    }

    #[implements("FR-1575-AC-1", "FR-1575-AC-4")]
    pub(super) fn apply_directory_registration_signal(
        &mut self,
        event: &directory::Event,
        source: &directory::Evidence,
        policy: &directory::Policy,
        host: &MachineName,
        signal: &IdentityRef,
    ) -> Result<Committed<directory::Transition>> {
        self.apply_directory_inner(event, source, policy, Some((host, signal)))
    }

    #[implements("FR-1575-AC-1", "FR-1575-AC-2", "FR-1575-AC-4")]
    fn apply_directory_inner(
        &mut self,
        event: &directory::Event,
        source: &directory::Evidence,
        policy: &directory::Policy,
        signal: Option<(&MachineName, &IdentityRef)>,
    ) -> Result<Committed<directory::Transition>> {
        event.identity.validate()?;
        event.subject.validate()?;
        let mut snapshot = Snapshot::new(self);
        if let Some((host, signal)) = signal {
            let consumed = field("registration-signal-consumed", &(host, signal))?;
            if let Some(original) = snapshot.read::<IdentityRef>(&consumed)? {
                let receipt: Receipt<directory::Event, Committed<directory::Transition>> =
                    snapshot.read(&event_field(&original)?)?.ok_or_else(|| {
                        Rejection::new(
                            RejectionCode::EvidenceUnknown,
                            "original M15 signal disposition is missing",
                        )
                    })?;
                receipt.context.validate()?;
                if receipt.source.as_ref() != Some(signal)
                    || event.subject != receipt.envelope.subject
                    || event.input != receipt.envelope.input
                    || event.actor != receipt.envelope.actor
                    || event.actor_identity != receipt.envelope.actor_identity
                    || event.model_revision != receipt.envelope.model_revision
                {
                    return Err(Rejection::new(
                        RejectionCode::IdentityConflict,
                        "consumed M16 signal changed its original M15 request",
                    )
                    .into());
                }
                let mut committed = receipt.committed;
                committed.replay = true;
                return Ok(committed);
            }
            let record: OutboxRecord = snapshot.read(&outbox_field(signal)?)?.ok_or_else(|| {
                Rejection::new(
                    RejectionCode::EvidenceUnknown,
                    "committed M16 signal is missing",
                )
            })?;
            let (change, binding) = directory_registration_change(&record).ok_or_else(|| {
                Rejection::new(
                    RejectionCode::InvalidInput,
                    "M16 signal is not a catalogue registration change",
                )
            })?;
            let watcher = policy.watcher.as_ref().ok_or_else(|| {
                Rejection::new(RejectionCode::EvidenceUnknown, "M15 watcher is unavailable")
            })?;
            let pending: Vec<IdentityRef> = snapshot
                .read(&registration_signals_field(host)?)?
                .unwrap_or_default();
            if !pending.contains(signal)
                || event.subject != directory::publication_subject(host, watcher)
                || event.input
                    != (directory::Input::RegistrationChanged {
                        change,
                        binding: binding.clone(),
                    })
                || !source.references.iter().any(|reference| {
                    reference.identity == *signal
                        && reference.subject == binding.identity
                        && reference.revision == binding.revision
                        && reference.generation.as_ref() == Some(&binding.native)
                })
            {
                return Err(Rejection::new(
                    RejectionCode::IdentityConflict,
                    "M15 signal changed its committed source or destination",
                )
                .into());
            }
        }
        if let Some((_, signal)) = signal
            && let Some(receipt) = snapshot
                .read::<Receipt<serde_json::Value, Committed<directory::Transition>>>(
                    &event_field(&event.identity)?,
                )?
            && receipt.source.as_ref() != Some(signal)
        {
            return Err(Rejection::new(
                RejectionCode::IdentityConflict,
                "M15 event identity changed its committed M16 source",
            )
            .into());
        }
        if let Some(original) = snapshot.original(&event.identity, event)? {
            return Ok(original);
        }
        let mut record: directory::Record = snapshot
            .read(&directory_field(&event.subject)?)?
            .unwrap_or_else(|| {
                empty_directory(
                    &event.subject,
                    matches!(event.input, directory::Input::LookupRequested(_)),
                )
            });
        let lookup = matches!(
            record.state,
            directory::State::LookupStarted | directory::State::AwaitingRefresh
        );
        let host = if lookup {
            let host = match &event.input {
                directory::Input::LookupRequested(lookup) => Some(&lookup.host),
                directory::Input::DirectoryPublished(publication) => Some(&publication.host),
                _ => record.lookup.as_ref().map(|lookup| &lookup.host),
            };
            match (host, policy.watcher.as_ref()) {
                (Some(host), Some(watcher)) => {
                    let subject = directory::publication_subject(host, watcher);
                    let host: directory::Record = snapshot
                        .read(&directory_field(&subject)?)?
                        .unwrap_or_else(|| empty_directory(&subject, false));
                    if let directory::Input::DirectoryPublished(candidate) = &event.input
                        && host.publication.as_ref() != Some(candidate.as_ref())
                    {
                        return Err(Rejection::new(
                            RejectionCode::EvidenceUnknown,
                            "lookup publication has not committed at its owning watcher",
                        )
                        .into());
                    }
                    record.publication = host.publication.clone();
                    if record.state == directory::State::LookupStarted {
                        record.refresh = host.refresh.clone();
                    }
                    Some(host)
                }
                _ => None,
            }
        } else {
            None
        };
        let mut evidence =
            snapshot.directory_cut(&record, event, source, policy, signal.map(|(host, _)| host))?;
        evidence.publication_owner = host;
        let result = if signal.is_some()
            && let directory::RegistrationCut::Unavailable { gap } = &evidence.registrations
        {
            let mut refusal = Rejection::new(
                RejectionCode::EvidenceUnknown,
                "M16 signal requires its exact attributable current registration cut",
            );
            refusal.gaps.push(gap.clone());
            Err(refusal)
        } else {
            directory::transition(&record, event, &evidence, policy)
        };
        if let Ok(transition) = &result {
            snapshot.persist_directory(event, transition, policy)?;
            let deadline = match &event.input {
                directory::Input::PublicationDeadlineElapsed(identity) => record
                    .publication
                    .as_ref()
                    .map(|publication| &publication.deadline)
                    .filter(|deadline| deadline.identity == *identity),
                directory::Input::LookupDeadlineElapsed(identity) => record
                    .lookup
                    .as_ref()
                    .and_then(|lookup| lookup.deadline.as_ref())
                    .filter(|deadline| deadline.identity == *identity),
                directory::Input::DirectoryRefreshFailed(failure) if failure.deadline.is_some() => {
                    record.refresh.as_ref().map(|refresh| &refresh.deadline)
                }
                _ => None,
            };
            if let Some(deadline) = deadline {
                snapshot.not_before(deadline.ends_at_ms);
            }
        }
        let committed = Committed {
            event: event.identity.clone(),
            result,
            replay: false,
        };
        if let Some((host, signal)) = signal
            && (committed.result.is_ok()
                || committed.result.as_ref().is_err_and(|refusal| {
                    matches!(
                        refusal.code,
                        RejectionCode::Blocked | RejectionCode::NoApplicableTransition
                    )
                }))
        {
            snapshot.write(
                field("registration-signal-consumed", &(host, signal))?,
                &event.identity,
            )?;
            let index = registration_signals_field(host)?;
            let mut pending: Vec<IdentityRef> = snapshot.read(&index)?.unwrap_or_default();
            pending.retain(|identity| identity != signal);
            snapshot.write(index, &pending)?;
        }
        if let Some((_, signal)) = signal {
            let context = snapshot.context()?;
            snapshot.write(
                event_field(&committed.event)?,
                &Receipt {
                    context,
                    source: Some(signal.clone()),
                    envelope: event,
                    committed: &committed,
                    registration: None,
                    directory: None,
                },
            )?;
        } else {
            snapshot.finish(event, &committed)?;
        }
        snapshot.commit(&event.identity)?;
        Ok(committed)
    }

    /// Read the sole M16 owning record. Legacy registry rows grant no lifecycle.
    pub fn registration_state(
        &mut self,
        subject: &IdentityRef,
    ) -> Result<Option<registration::State>> {
        subject.validate()?;
        let mut snapshot = Snapshot::new(self);
        let mut state: Option<registration::State> =
            snapshot.read(&registration_field(subject)?)?;
        if let Some(state) = &mut state
            && let Some(intent) = &state.replacement
        {
            state.replacement =
                Some(snapshot.intent(&intent.request.identity)?.ok_or_else(|| {
                    Rejection::new(
                        RejectionCode::EvidenceUnknown,
                        "original replacement ledger entry is missing",
                    )
                })?);
        }
        Ok(state)
    }

    /// Read an exact accepted normalized input from its canonical original receipt.
    pub fn registration_original(
        &mut self,
        event: &IdentityRef,
    ) -> Result<Option<registration::RecordedEvent>> {
        event.validate()?;
        Snapshot::new(self).recorded_registration(event)
    }

    /// Read the immutable canonical producer of an exact owning revision.
    /// The index and original receipt are projections of the same M16 CAS.
    pub fn registration_revision_original(
        &mut self,
        subject: &IdentityRef,
        revision: u64,
    ) -> Result<Option<registration::RecordedEvent>> {
        subject.validate()?;
        let mut snapshot = Snapshot::new(self);
        let Some(event): Option<IdentityRef> =
            snapshot.read(&field("revision-original", &(subject, revision))?)?
        else {
            return Ok(None);
        };
        let original = snapshot.recorded_registration(&event)?.ok_or_else(|| {
            Rejection::new(
                RejectionCode::EvidenceUnknown,
                "owning revision canonical original is missing",
            )
        })?;
        if original.event.subject != *subject || original.disposition.revision != revision {
            return Err(Rejection::new(
                RejectionCode::EvidenceUnknown,
                "owning revision canonical original changed scope",
            )
            .into());
        }
        Ok(Some(original))
    }

    /// Select M16 against current durable state/index/time and atomically retain
    /// its original disposition, clock, exact effects and outbox. Source proof is
    /// supplied only by the named native/topology/home/operator adapters.
    #[implements("FR-1576-AC-1", "FR-1576-AC-2", "FR-1576-AC-4")]
    pub fn apply_registration(
        &mut self,
        event: &registration::Event,
        source: &registration::Evidence,
        policy: &registration::Policy,
    ) -> Result<Committed<registration::Transition>> {
        self.apply_registration_input(
            event,
            source,
            policy,
            RegistrationProjection::default(),
            event,
        )
    }

    fn apply_registration_input<E: Serialize>(
        &mut self,
        event: &registration::Event,
        source: &registration::Evidence,
        policy: &registration::Policy,
        projection: RegistrationProjection<'_>,
        envelope: &E,
    ) -> Result<Committed<registration::Transition>> {
        event.identity.validate()?;
        event.subject.validate()?;
        let mut snapshot = Snapshot::new(self);
        if let Some(original) = snapshot.original(&event.identity, envelope)? {
            return Ok(original);
        }
        let RegistrationProjection {
            metadata,
            native_target,
            expected,
        } = projection;
        let state_field = registration_field(&event.subject)?;
        let mut state: registration::State = match snapshot.read(&state_field)? {
            Some(state) => state,
            None => {
                let request = event.request.as_ref().ok_or_else(|| {
                    Rejection::new(
                        RejectionCode::EvidenceUnknown,
                        "current registration/original request unavailable",
                    )
                })?;
                let machine: MachineName = request.address.server().parse()?;
                let session: SessionId = request.native.subject.id.parse()?;
                registration::State {
                    binding: RegistrationBindingRef {
                        identity: event.subject.clone(),
                        revision: 0,
                        address: request.address.clone(),
                        native: request.native.clone(),
                        queue: AgentName::for_session(&machine, &session),
                        status: RegistrationStatus::Absent,
                        lease: None,
                    },
                    admission: None,
                    clocks: registration::RegistrationClocks::default(),
                    fence: None,
                    home: None,
                    replacement: None,
                    pane: None,
                }
            }
        };
        if let Some(expected) = expected
            && (state.binding != *expected
                || snapshot
                    .read::<crate::Registration>(&field("metadata", &state.binding.identity)?)?
                    .as_ref()
                    != metadata)
        {
            return Err(Rejection::new(
                RejectionCode::StaleRevision,
                "observed native binding or diagnostic metadata changed before renewal",
            )
            .into());
        }
        let replacement_original =
            if registration::qualified_replacement_origin(&state, event, source, policy).is_ok() {
                event
                    .replacement
                    .as_ref()
                    .map(|request| field("replacement-business", &request.identity))
                    .transpose()?
            } else {
                None
            };
        if let Some(original_field) = &replacement_original
            && let Some(original) = snapshot.read::<ReplacementOriginal>(original_field)?
        {
            if event.replacement.as_ref() != Some(&original.request) {
                return Err(Rejection::new(
                    RejectionCode::IdentityConflict,
                    "replacement business identity changed its immutable original payload",
                )
                .into());
            }
            if let Some(rejection) = original.rejection {
                let committed = Committed {
                    event: event.identity.clone(),
                    result: Err(rejection),
                    replay: true,
                };
                snapshot.finish(envelope, &committed)?;
                snapshot.commit(&event.identity)?;
                return Ok(committed);
            }
        }
        let business_field = field("business", &(&policy.scope, &state.binding.native))?;
        let business: Option<BusinessBinding> = snapshot.read(&business_field)?;
        if let Some(business) = &business
            && (business.subject != event.subject
                || event
                    .request
                    .as_ref()
                    .is_some_and(|request| request != &business.request))
        {
            return Err(Rejection::new(
                RejectionCode::IdentityConflict,
                "native generation already has another original business admission",
            )
            .into());
        }
        let mut evidence = source.clone();
        // These are Relay-owned canonical ledger reads, never native-owner assertions.
        evidence.original = registration::OriginalLookup::Absent {
            event: event.identity.clone(),
            subject: event.subject.clone(),
        };
        evidence.admission = snapshot.read(&admission_field(&event.subject)?)?;
        evidence.producers.clear();
        evidence.replacement_original = registration::ReplacementOriginalLookup::Unknown;
        if let Some(request) = &event.replacement {
            let original: Option<ReplacementOriginal> =
                snapshot.read(&field("replacement-business", &request.identity)?)?;
            evidence.replacement_original = match original.as_ref().and_then(|original| {
                original
                    .phases
                    .iter()
                    .find(|phase| phase.kind == event.kind && phase.actor == event.actor)
            }) {
                Some(phase) => registration::ReplacementOriginalLookup::Present(Box::new(
                    snapshot
                        .recorded_registration(&phase.event)?
                        .ok_or_else(|| {
                            Rejection::new(
                                RejectionCode::EvidenceUnknown,
                                "canonical replacement phase original is missing",
                            )
                        })?,
                )),
                None => registration::ReplacementOriginalLookup::Absent {
                    intent: request.identity.clone(),
                    kind: event.kind,
                    actor: event.actor,
                },
            };
        }
        if state.pane.is_some() {
            let previous: Option<crate::Registration> =
                snapshot.read(&field("metadata", &state.binding.identity)?)?;
            if previous.as_ref().is_none_or(|previous| {
                registration::pane_projection(previous).ok().as_ref() != Some(&state.pane)
                    || previous.full_address().as_ref() != Some(&state.binding.address)
                    || previous.name != state.binding.queue
                    || previous.machine.as_str() != state.binding.address.server()
                    || previous.session_id.as_ref().map(SessionId::as_str)
                        != Some(state.binding.native.subject.id.as_str())
            }) {
                return Err(Rejection::new(
                    RejectionCode::EvidenceUnknown,
                    "committed pane and metadata projection disagree",
                )
                .into());
            }
        }
        let index = snapshot.hydrate_registration(&mut state, event, &mut evidence, policy)?;
        for deadline in state
            .deadlines()
            .filter(|deadline| deadline.ended_by.is_none())
        {
            if evidence
                .producers
                .iter()
                .any(|producer| producer.event.identity == deadline.start_event)
            {
                continue;
            }
            let producer = snapshot
                .recorded_registration(&deadline.start_event)?
                .ok_or_else(|| {
                    Rejection::new(
                        RejectionCode::EvidenceUnknown,
                        "canonical original clock producer is missing",
                    )
                })?;
            if producer.event.subject != event.subject
                || producer.event.native != state.binding.native
            {
                return Err(Rejection::new(
                    RejectionCode::EvidenceUnknown,
                    "canonical clock producer belongs to another subject or generation",
                )
                .into());
            }
            evidence.producers.push(producer);
        }
        let mut result = registration::transition(&state, event, &evidence, policy);
        if let Ok(transition) = &result
            && transition.next.binding.revision != state.binding.revision
        {
            let location_refusal = if metadata.is_none() && transition.next.pane != state.pane {
                Some("pane update requires exact metadata projection")
            } else if let Some(metadata) = metadata
                && matches!(
                    transition.next.binding.status,
                    RegistrationStatus::Verified | RegistrationStatus::Live
                )
                && registration::pane_projection(metadata)? != transition.next.pane
            {
                Some("pane metadata lacks exact qualified committed location")
            } else {
                None
            };
            if let Some(message) = location_refusal {
                result = Err(Rejection::new(RejectionCode::EvidenceUnknown, message));
            }
        }
        match &result {
            Ok(transition) if !transition.replay => {
                let changed = transition.next.binding.revision != state.binding.revision;
                if let Some(metadata) = metadata
                    && changed
                {
                    let mut retained = metadata.clone();
                    if (retained.full_address().as_ref() != Some(&transition.next.binding.address)
                        || registration::pane_projection(&retained)? != transition.next.pane)
                        && !matches!(
                            transition.next.binding.status,
                            RegistrationStatus::Live | RegistrationStatus::Verified
                        )
                        && let Some(previous) = snapshot.read::<crate::Registration>(&field(
                            "metadata",
                            &state.binding.identity,
                        )?)?
                    {
                        retained = previous;
                    }
                    if transition.effects.iter().any(|effect| {
                        effect.kind == registration::EffectKind::RenewRegistrationLease
                    }) {
                        let clock = evidence.clock.as_ref().ok_or_else(|| {
                            Rejection::new(
                                RejectionCode::EvidenceUnknown,
                                "qualified renewal has no owning Redis clock",
                            )
                        })?;
                        retained.last_seen_ms = clock.now_ms;
                    }
                    let metadata = &retained;
                    let binding = &transition.next.binding;
                    if metadata.name != binding.queue
                        || metadata.machine.as_str() != binding.address.server()
                        || metadata.session_id.as_ref().map(SessionId::as_str)
                            != Some(binding.native.subject.id.as_str())
                        || metadata.full_address().as_ref() != Some(&binding.address)
                        || (binding.status != RegistrationStatus::Pending
                            && registration::pane_projection(metadata)? != transition.next.pane)
                        || (matches!(
                            binding.status,
                            RegistrationStatus::Verified | RegistrationStatus::Live
                        ) && metadata.verified_place().is_none())
                        || metadata.codex_home.as_ref().is_some_and(|home| {
                            transition.next.home.as_ref().is_some_and(|proof| {
                                home.to_str() != Some(proof.canonical.as_str())
                            })
                        })
                    {
                        return Err(Rejection::new(
                            RejectionCode::InvalidInput,
                            "observed metadata does not match the exact native M16 binding",
                        )
                        .into());
                    }
                    snapshot.project_diagnostics(
                        &state,
                        &transition.next,
                        event,
                        metadata,
                        evidence.clock.as_ref(),
                    )?;
                    snapshot.write(field("metadata", &binding.identity)?, metadata)?;
                    if let Some(target) = native_target {
                        let address = target.validate()?;
                        if metadata.kind != crate::OPENSHELL_KIND
                            || address != binding.address
                            || target.thread_id != binding.native.subject.id
                        {
                            return Err(Rejection::new(
                                RejectionCode::InvalidInput,
                                "native target differs from its exact admitted M16 generation",
                            )
                            .into());
                        }
                        let target_field = field("native-target", &binding.identity)?;
                        if let Some(original) =
                            snapshot.read::<crate::OpenShellRecipient>(&target_field)?
                            && original != *target
                        {
                            return Err(Rejection::new(
                                RejectionCode::IdentityConflict,
                                "native generation changed its immutable provider binding",
                            )
                            .into());
                        }
                        snapshot.write(target_field, target)?;
                    }
                }
                snapshot.registration_effects(event, &state, transition, index, policy)?;
                if transition.next.binding.status != RegistrationStatus::Absent
                    && transition.next != state
                {
                    snapshot.write(state_field, &transition.next)?;
                    let revision_field = field(
                        "revision-original",
                        &(&event.subject, transition.next.binding.revision),
                    )?;
                    if snapshot
                        .read::<IdentityRef>(&revision_field)?
                        .as_ref()
                        .is_some_and(|original| original != &event.identity)
                    {
                        return Err(Rejection::new(
                            RejectionCode::IdentityConflict,
                            "owning revision already has another canonical original",
                        )
                        .into());
                    }
                    snapshot.write(revision_field, &event.identity)?;
                }
                if transition
                    .effects
                    .iter()
                    .any(|effect| effect.kind == registration::EffectKind::PersistRequest)
                {
                    snapshot.write(
                        field("queue", &transition.next.binding.queue)?,
                        &transition.next.binding.identity,
                    )?;
                }
                if let Some(request) = &transition.original
                    && transition
                        .effects
                        .iter()
                        .any(|effect| effect.kind == registration::EffectKind::PersistRequest)
                {
                    snapshot.write(
                        business_field,
                        &BusinessBinding {
                            subject: event.subject.clone(),
                            request: request.request.clone(),
                        },
                    )?;
                    snapshot.write(admission_field(&event.subject)?, request)?;
                }
                if let Some(deadline) = event.deadline.as_ref().and_then(|identity| {
                    state
                        .deadlines()
                        .find(|deadline| deadline.identity == *identity)
                }) {
                    snapshot.not_before(deadline.ends_at_ms);
                }
                if let Some(successor) = &evidence.successor
                    && let Some(lease) = &successor.binding.lease
                {
                    snapshot.before(lease.ends_at_ms);
                }
            }
            Err(rejection) => {
                if let Ok(original) =
                    registration::unresolved_admission(&state, event, &evidence, policy, rejection)
                {
                    snapshot.write(
                        business_field,
                        &BusinessBinding {
                            subject: event.subject.clone(),
                            request: original.request.clone(),
                        },
                    )?;
                    snapshot.write(admission_field(&event.subject)?, &original)?;
                }
            }
            Ok(_) => {}
        }
        let committed = Committed {
            event: event.identity.clone(),
            replay: result.as_ref().is_ok_and(|result| {
                result.replay
                    || result.effects.iter().any(|effect| {
                        effect.kind == registration::EffectKind::ReturnOriginalDisposition
                    })
            }),
            result,
        };
        if let Some(request) = &event.replacement {
            let original_field = field("replacement-business", &request.identity)?;
            let previous: Option<ReplacementOriginal> = snapshot.read(&original_field)?;
            if previous.is_some() || replacement_original.is_some() {
                let mut original = previous.unwrap_or_else(|| ReplacementOriginal {
                    request: request.clone(),
                    rejection: committed.result.as_ref().err().cloned(),
                    phases: Vec::new(),
                });
                if committed.result.is_ok()
                    && !original
                        .phases
                        .iter()
                        .any(|phase| phase.kind == event.kind && phase.actor == event.actor)
                {
                    original.phases.push(ReplacementPhaseOriginal {
                        kind: event.kind,
                        actor: event.actor,
                        event: event.identity.clone(),
                    });
                }
                snapshot.write(original_field, &original)?;
            }
        }
        snapshot.finish_registration(envelope, event, &committed)?;
        snapshot.commit(&event.identity)?;
        Ok(committed)
    }

    /// Normalize a genuine native observation through M16. The old native v1
    /// protocol has no generation field; that exact missing proof is recorded
    /// once without a registration, timer, publication or provider side effect.
    #[implements("FR-1576-AC-1", "FR-1576-AC-2", "FR-1576-AC-4")]
    pub fn observe_native_registration(
        &mut self,
        observation: &crate::native_start::RegistrationObservation,
    ) -> Result<Committed<registration::Transition>> {
        self.observe_native_registration_at(observation, None)
    }

    fn observe_native_registration_at(
        &mut self,
        observation: &crate::native_start::RegistrationObservation,
        expected: Option<&RegistrationBindingRef>,
    ) -> Result<Committed<registration::Transition>> {
        observation.identity.validate()?;
        if observation.admission.is_some() && observation.unavailable.is_some() {
            return Err(Rejection::new(
                RejectionCode::InvalidInput,
                "native source cannot be both qualified and unavailable",
            )
            .into());
        }
        if let Some(admission) = &observation.admission
            && let Some(policy) = self.machine_policies.registration.clone()
        {
            if admission.event.identity != observation.identity
                || !observation.purpose.permits(admission.event.kind)
                || (observation.purpose == crate::native_start::RegistrationObservationKind::Clock
                    && observation
                        .deadline
                        .as_ref()
                        .map(|deadline| &deadline.identity)
                        != admission.event.deadline.as_ref())
                || (observation.purpose != crate::native_start::RegistrationObservationKind::Clock
                    && observation.deadline.is_some())
            {
                return Err(Rejection::new(
                    RejectionCode::InvalidIdentity,
                    "native observation and M16 input have different original identities",
                )
                .into());
            }
            if let Some(successor) = &observation.successor
                && (observation.purpose
                    != crate::native_start::RegistrationObservationKind::OperatorClaim
                    || admission.event.replacement.as_ref().is_none_or(|request| {
                        request.old.queue != observation.registration.name
                            || request.successor.queue != successor.name
                            || successor.session_id.as_ref().map(SessionId::as_str)
                                != Some(request.successor.native.subject.id.as_str())
                            || successor.full_address().as_ref() != Some(&request.successor.address)
                    }))
            {
                return Err(Rejection::new(
                    RejectionCode::InvalidInput,
                    "qualified claim does not match its exact old binding and successor proposal",
                )
                .into());
            }
            return self.apply_registration_input(
                &admission.event,
                &admission.evidence,
                &policy,
                RegistrationProjection {
                    metadata: Some(&observation.registration),
                    native_target: observation.native_target.as_ref(),
                    expected,
                },
                observation,
            );
        }
        let mut snapshot = Snapshot::new(self);
        if let Some(original) = snapshot.original(&observation.identity, observation)? {
            return Ok(original);
        }
        let mut rejection = Rejection::new(
            RejectionCode::EvidenceUnknown,
            "native registration lacks qualified M26 generation or owning policy evidence",
        );
        if observation.admission.is_none() {
            if let Some(gap) = &observation.unavailable {
                rejection.gaps.push(gap.clone());
            } else {
                let (cause, owner) = if observation.purpose
                    == crate::native_start::RegistrationObservationKind::NativeStart
                {
                    (
                        "native_generation_not_produced_by_v1",
                        "M26 native execution owner (SWM-1655)",
                    )
                } else {
                    (
                        "qualified_owner_observation_unavailable",
                        "M16 role/native/operator or M22 final-custody owner",
                    )
                };
                rejection.gaps.push(machine::EvidenceGap {
                    cause: cause.into(),
                    owner: owner.into(),
                    subject: None,
                });
            }
        }
        if snapshot.relay.machine_policies.registration.is_none() {
            rejection.gaps.push(machine::EvidenceGap {
                cause: "registration_policy_binding_unavailable".into(),
                owner: "M16 D-048/D-049 deployment owner".into(),
                subject: None,
            });
        }
        let committed = Committed {
            event: observation.identity.clone(),
            result: Err(rejection),
            replay: false,
        };
        snapshot.finish(observation, &committed)?;
        snapshot.commit(&observation.identity)?;
        Ok(committed)
    }

    pub(super) fn normalize_registration_observation(
        &mut self,
        purpose: crate::native_start::RegistrationObservationKind,
        registration: &crate::Registration,
    ) -> Result<()> {
        self.normalize_registration_snapshot(purpose, registration, None)
    }

    pub(super) fn normalize_registration_snapshot(
        &mut self,
        purpose: crate::native_start::RegistrationObservationKind,
        registration: &crate::Registration,
        expected: Option<&RegistrationBindingRef>,
    ) -> Result<()> {
        let observation =
            crate::native_start::RegistrationObservation::without_generation(purpose, registration);
        let transition = self
            .observe_registration_source_at(observation, expected)?
            .result?;
        if transition.effects.iter().any(|effect| {
            matches!(
                effect.kind,
                registration::EffectKind::RefuseRequest | registration::EffectKind::RefuseCustody
            )
        }) {
            return Err(Rejection::new(
                RejectionCode::Blocked,
                "owning M16 transition refused this observation",
            )
            .into());
        }
        Ok(())
    }

    pub(super) fn observe_registration_source(
        &mut self,
        observation: crate::native_start::RegistrationObservation,
    ) -> Result<Committed<registration::Transition>> {
        self.observe_registration_source_at(observation, None)
    }

    fn observe_registration_source_at(
        &mut self,
        mut observation: crate::native_start::RegistrationObservation,
        expected: Option<&RegistrationBindingRef>,
    ) -> Result<Committed<registration::Transition>> {
        let current = self.machine_binding_for_queue(&observation.registration.name)?;
        if expected
            .is_some_and(|expected| current.as_ref().map(|state| &state.binding) != Some(expected))
        {
            return Err(Rejection::new(
                RejectionCode::StaleRevision,
                "observed native binding changed before owner qualification",
            )
            .into());
        }
        match self
            .registration_owner
            .qualify(&observation, current.as_ref())
        {
            Ok(admission) => {
                observation.admission = Some(admission);
                observation.unavailable = None;
            }
            Err(gap) => {
                observation.admission = None;
                observation.unavailable = Some(gap);
            }
        }
        self.observe_native_registration_at(&observation, expected)
    }

    /// Read one exact durable outbox record; no transport retry creates a new ID.
    pub fn machine_outbox(&mut self, identity: &IdentityRef) -> Result<Option<OutboxRecord>> {
        identity.validate()?;
        let record: Option<OutboxRecord> = Snapshot::new(self).read(&outbox_field(identity)?)?;
        if let Some(record) = &record {
            record.context.validate()?;
        }
        Ok(record)
    }

    /// Read the exact first observation context retained with the original
    /// admitted or refused input. A replay never observes a fresh timestamp.
    pub fn machine_input_context(
        &mut self,
        identity: &IdentityRef,
    ) -> Result<Option<machine::ReceiptContext>> {
        identity.validate()?;
        let receipt: Option<Receipt<serde_json::Value, serde_json::Value>> =
            Snapshot::new(self).read(&event_field(identity)?)?;
        receipt
            .map(|receipt| {
                receipt.context.validate()?;
                Ok(receipt.context)
            })
            .transpose()
    }
}
