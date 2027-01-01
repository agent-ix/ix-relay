// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Shared M15/M16 values and pure FR-020 selection. Domain evidence is evaluated
//! by its owner; this module never reads time, storage, topology or a provider.

use std::{collections::BTreeSet, fmt::Debug};

use ix_trace_rs::implements;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

/// Immutable common-contract revision used by the two Relay machines.
pub const COMMON_REVISION: &str = "aba3ce767b18eb268c1bbbb18876d9297d0da7a9";
/// Immutable normalized owning-spec revision preceding this implementation.
pub const SPEC_REVISION: &str = "cca37e78beffe8868df49f167638cd5922627f5c";

/// Role named by the operating table; identity and authority are separate facts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Actor {
    /// Authenticated owning local watcher.
    Watcher,
    /// Read-only address resolver.
    Resolver,
    /// Declared Relay clock adapter.
    Clock,
    /// Genuine native SessionStart producer.
    NativeHook,
    /// Launcher holding an exact current launch grant.
    Launcher,
    /// Operator holding exact claim authority.
    Operator,
    /// Relay retention controller.
    Retention,
    /// Exact native session owner.
    NativeOwner,
}

/// Issuer-qualified immutable identity. Equality never uses display labels.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentityRef {
    /// Declared identity kind in the owning contract.
    pub kind: String,
    /// Exact authority instance that issued this identity.
    pub issuer: String,
    /// Issuer's original opaque identifier.
    pub id: String,
}

impl IdentityRef {
    /// Validate bounded nonempty identity components at every admission boundary.
    pub fn validate(&self) -> Result<(), Rejection> {
        for value in [&self.kind, &self.issuer, &self.id] {
            if value.is_empty()
                || value.len() > crate::MAX_ID_BYTES
                || value.chars().any(char::is_control)
            {
                return Err(Rejection::new(
                    RejectionCode::InvalidIdentity,
                    "missing, oversized or control-bearing issuer-qualified identity",
                ));
            }
        }
        Ok(())
    }
}

/// Derive one bounded stable child identity from an immutable original and a
/// declared purpose. Re-publication/recovery uses the same result.
pub fn derived_identity(original: &IdentityRef, purpose: &str) -> IdentityRef {
    let mut bytes = Vec::new();
    for part in [&original.kind, &original.issuer, &original.id, purpose] {
        bytes.extend_from_slice(part.len().to_string().as_bytes());
        bytes.push(b':');
        bytes.extend_from_slice(part.as_bytes());
    }
    IdentityRef {
        kind: "event".to_owned(),
        issuer: original.issuer.clone(),
        id: uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, &bytes).to_string(),
    }
}

/// A coordinate issued for its exact native subject by the execution owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenerationRef {
    /// The issuer-qualified native session, not an address or process ID.
    pub subject: IdentityRef,
    /// Issuer-qualified generation identity from the native owner.
    pub generation: IdentityRef,
}

/// M16 lifecycle vocabulary shared by current registration proof and M15.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegistrationStatus {
    /// Creation input only; never a persisted admitted registration.
    Absent,
    /// Original request and verification deadline committed together.
    Pending,
    /// Exact native identity/home/topology verified before first heartbeat.
    Verified,
    /// Current only holder eligible for new delivery attempts.
    Live,
    /// Current topology cannot justify new attempts.
    Unverified,
    /// Approved exact registration lease elapsed.
    Stale,
    /// Same session/generation is moving under a distinct deadline.
    Relinking,
    /// Operator claim fenced the original generation.
    Displaced,
    /// Independently verified successor replaced this generation.
    Replaced,
    /// Provider/lane proof retired this generation.
    Retired,
    /// Request or fully accounted stale binding was removed.
    Pruned,
}

/// Exact M16 binding projection referenced by a publication and enqueue proof.
/// The full owning record remains M16's authority; this is not another writer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegistrationBindingRef {
    /// Issuer-qualified M16 registration subject.
    pub identity: IdentityRef,
    /// Exact current owning-record revision.
    pub revision: u64,
    /// Canonical three-part lane address.
    pub address: crate::Address,
    /// Exact issuer-qualified native session/generation.
    pub native: GenerationRef,
    /// Immutable native-session queue identity.
    pub queue: crate::AgentName,
    /// Current M16 lifecycle outcome.
    pub status: RegistrationStatus,
    /// Original current registration lease, if one has been admitted.
    pub lease: Option<Deadline>,
}

/// Current M16 eligibility read with its exact binding and display metadata.
/// A protected write must still compare the owning binding/index at admission.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CurrentRegistration {
    /// Exact current owning registration/generation/revision/lease.
    pub binding: RegistrationBindingRef,
    /// Native observation projected from that same owning record.
    pub metadata: crate::Registration,
    /// M16's attributable current readback.
    pub evidence: EvidenceRef,
    /// Actual durable clock used for the eligibility read.
    pub observed: ClockEvidence,
}

/// Attributable source used by one decision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceRef {
    /// Immutable observation/provider record.
    pub identity: IdentityRef,
    /// Exact subject to which it applies.
    pub subject: IdentityRef,
    /// Revision observed at its owner.
    pub revision: u64,
    /// Native generation when this evidence requires it.
    pub generation: Option<GenerationRef>,
}

/// Exact role/scope authentication result shared by M15 and M16 adapters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthorityEvidence {
    /// Authentication record issued by the configured role owner.
    pub reference: EvidenceRef,
    /// Producer authenticated by that record.
    pub actor: IdentityRef,
    /// Role actually granted, not merely claimed by the envelope.
    pub role: Actor,
    /// Exact scope of that authority.
    pub scope: IdentityRef,
}

/// Named missing evidence with its resolving authority and exact subject.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceGap {
    /// Stable machine-readable cause.
    pub cause: String,
    /// Authority whose evidence is required.
    pub owner: String,
    /// Exact subject if known; unknown is never substituted with a nearby pane.
    pub subject: Option<IdentityRef>,
}

/// Three-valued guard result derived from domain evidence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Truth {
    /// Current authority establishes the condition.
    True,
    /// Current authority establishes its negation.
    False,
    /// Required proof is absent, stale, contradictory or unavailable.
    Unknown(EvidenceGap),
}

impl Truth {
    /// Construct an attributable unknown without manufacturing a guard value.
    pub fn unknown(cause: &str, owner: &str) -> Self {
        Self::Unknown(EvidenceGap {
            cause: cause.to_owned(),
            owner: owner.to_owned(),
            subject: None,
        })
    }

    /// Lift a fully verified predicate into the common truth algebra.
    pub const fn known(value: bool) -> Self {
        if value { Self::True } else { Self::False }
    }

    fn expected(self, expected: bool) -> Self {
        match (self, expected) {
            (Self::True, false) => Self::False,
            (Self::False, false) => Self::True,
            (value, _) => value,
        }
    }
}

/// Stable rejection categories; displayed text never selects behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RejectionCode {
    /// Input lacks its required qualified identity.
    InvalidIdentity,
    /// Input or serialized definition is malformed.
    InvalidInput,
    /// Model revision/approval cannot be established.
    ModelUnavailable,
    /// A potentially applicable guard has an unknown operand.
    EvidenceUnknown,
    /// More than one applicable row is true.
    Ambiguous,
    /// All applicable guards are known false.
    Blocked,
    /// No row has this state/event/claimed actor role.
    NoApplicableTransition,
    /// Expected subject revision no longer holds.
    StaleRevision,
    /// An existing immutable event or business request changed.
    IdentityConflict,
    /// Protected effect cannot be proved settled.
    EffectUnresolved,
}

impl RejectionCode {
    /// Stable wire code.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidIdentity => "invalid_identity",
            Self::InvalidInput => "invalid_input",
            Self::ModelUnavailable => "model_unavailable",
            Self::EvidenceUnknown => "evidence_unknown",
            Self::Ambiguous => "ambiguous",
            Self::Blocked => "blocked",
            Self::NoApplicableTransition => "no_applicable_transition",
            Self::StaleRevision => "stale_revision",
            Self::IdentityConflict => "identity_conflict",
            Self::EffectUnresolved => "effect_unresolved",
        }
    }

    /// Complete declared rejection vocabulary.
    pub const fn all() -> &'static [Self] {
        &[
            Self::InvalidIdentity,
            Self::InvalidInput,
            Self::ModelUnavailable,
            Self::EvidenceUnknown,
            Self::Ambiguous,
            Self::Blocked,
            Self::NoApplicableTransition,
            Self::StaleRevision,
            Self::IdentityConflict,
            Self::EffectUnresolved,
        ]
    }

    /// Parse a stable code without inspecting message text.
    pub fn from_code(code: &str) -> Option<Self> {
        Self::all()
            .iter()
            .copied()
            .find(|item| item.as_str() == code)
    }
}

/// Durable diagnostic result. It cannot carry an authorized effect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[error("{code:?}: {message}")]
#[serde(deny_unknown_fields)]
pub struct Rejection {
    /// Stable result category.
    pub code: RejectionCode,
    /// Human-readable explanation; never parsed as policy.
    pub message: Box<str>,
    /// Exact missing/current evidence owners.
    pub gaps: Vec<EvidenceGap>,
    /// All relevant row variants, including competing true guards.
    pub rows: Vec<String>,
}

impl Rejection {
    /// Create a diagnostic without effects.
    pub fn new(code: RejectionCode, message: &str) -> Self {
        Self {
            code,
            message: message.into(),
            gaps: Vec::new(),
            rows: Vec::new(),
        }
    }
}

/// Durable original decision returned by a machine adapter. A replay returns the
/// same decision; callers must read current authority before a new operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Committed<T> {
    /// Exact original input identity.
    pub event: IdentityRef,
    /// Original selected result or typed refusal, committed once.
    pub result: Result<T, Rejection>,
    /// True only when this input/business operation was already committed.
    pub replay: bool,
}

/// Shared typed payload retained in the M15/M16 durable outbox.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum Output {
    /// Exact selected M15 effect.
    DirectoryEffect(Box<crate::directory::AuthorizedEffect>),
    /// Exact committed E132/E133/E134 fact.
    DirectoryEvent(Box<crate::directory::Emission>),
    /// Exact selected M16 effect or original custody request.
    RegistrationEffect(Box<crate::registration::Effect>),
    /// Exact committed M16 catalogue fact.
    RegistrationEvent(Box<crate::registration::Emission>),
}

/// Producer occurrence remains explicit unknown until its owner supplies it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "gap",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum ProducerOccurrence {
    /// This input did not supply attributable producer occurrence time.
    Unknown(EvidenceGap),
}

/// Actual durable normalization metadata, separate from producer occurrence,
/// qualified row clocks and the complete factory event envelope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptContext {
    /// Exact supported normalized input codec version.
    pub schema_version: u32,
    /// Explicit source gap; receipt time is never substituted for occurrence.
    pub producer_occurrence: ProducerOccurrence,
    /// First actual Redis observation, encoded as an RFC 3339 UTC Timestamp.
    pub observed_at: String,
}

impl ReceiptContext {
    /// Validate a retained context without upgrading unknown producer time.
    pub fn validate(&self) -> Result<(), Rejection> {
        if self.schema_version != 2
            || self.observed_at.len() > 64
            || self.observed_at.parse::<jiff::Timestamp>().is_err()
        {
            return Err(Rejection::new(
                RejectionCode::ModelUnavailable,
                "normalization receipt context is unsupported",
            ));
        }
        let ProducerOccurrence::Unknown(gap) = &self.producer_occurrence;
        if gap.cause.is_empty()
            || gap.owner.is_empty()
            || gap.cause.len() > crate::MAX_ID_BYTES
            || gap.owner.len() > crate::MAX_ID_BYTES
        {
            return Err(Rejection::new(
                RejectionCode::EvidenceUnknown,
                "producer occurrence has no named source gap",
            ));
        }
        Ok(())
    }
}

/// One original outbox item. Transport and effect receipts do not replace it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutboxRecord {
    /// Original immutable observation context shared with the causal receipt.
    pub context: ReceiptContext,
    /// Stable original effect/event identity.
    pub identity: IdentityRef,
    /// Original causal input.
    pub causation: IdentityRef,
    /// Exact machine subject.
    pub subject: IdentityRef,
    /// Shared closed payload, never a string dispatch name.
    pub output: Output,
    /// Qualified owning consumer required to acknowledge an external effect.
    pub consumer: Option<IdentityRef>,
    /// Actual committed owning receipt; absent means still unresolved.
    pub acknowledgement: Option<EvidenceRef>,
}

/// A guard operand's required truth value, owned by the serialized table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuardOperand<G> {
    /// Closed domain predicate, evaluated from its source records.
    pub fact: G,
    /// False explicitly represents a negated predicate.
    pub expected: bool,
}

/// One normalized operating row; each domain supplies closed enum vocabularies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OperatingRow<S, K, G, F, O> {
    /// Unique normalized variant.
    pub id: String,
    /// Original M15/M16 source-row identity.
    pub source: String,
    /// Publication, lookup or registration projection.
    pub projection: String,
    /// States in which this row is potentially applicable.
    pub from: Vec<S>,
    /// Typed local input kinds, distinct from emitted catalogue facts.
    pub events: Vec<K>,
    /// Claimed role used for applicability; authority remains a guard.
    pub actors: Vec<Actor>,
    /// Strong-Kleene conjunction of current source-derived predicates.
    pub guards: Vec<GuardOperand<G>>,
    /// Absent means preserve the current lifecycle state.
    pub target: Option<S>,
    /// Only these domain effects may be constructed after selection.
    pub effects: Vec<F>,
    /// Stable catalogue emissions committed through the outbox.
    pub emits: Vec<O>,
}

/// Pinned owning table shared by runtime and conformance-case instantiation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OperatingTable<S, K, G, F, O> {
    /// Serialized table version.
    pub schema: u8,
    /// Owning machine identifier.
    pub machine: String,
    /// Immutable accepted source from which this table was normalized.
    pub source_revision: String,
    /// Exact shared FR-020 binding.
    pub common_revision: String,
    /// Complete legal row definition.
    pub rows: Vec<OperatingRow<S, K, G, F, O>>,
}

impl<S, K, G, F, O> OperatingTable<S, K, G, F, O>
where
    S: DeserializeOwned,
    K: DeserializeOwned,
    G: DeserializeOwned,
    F: DeserializeOwned,
    O: DeserializeOwned,
{
    /// Strictly decode the one compiled owning table. Unknown vocabulary fails.
    pub fn try_from_json(bytes: &str, machine: &str) -> Result<Self, Rejection> {
        let table: Self = serde_json::from_str(bytes)
            .map_err(|error| Rejection::new(RejectionCode::InvalidInput, &error.to_string()))?;
        let mut ids = BTreeSet::new();
        if table.schema != 1
            || table.machine != machine
            || table.common_revision != COMMON_REVISION
            || table.source_revision != "549928aa4c14bde37d1cb344cf8bc2301755fe9a"
            || table.rows.is_empty()
            || table.rows.iter().any(|row| {
                row.id.is_empty()
                    || row.source.is_empty()
                    || row.from.is_empty()
                    || row.events.is_empty()
                    || row.actors.is_empty()
                    || row.guards.is_empty()
                    || !ids.insert(&row.id)
            })
        {
            return Err(Rejection::new(
                RejectionCode::ModelUnavailable,
                "invalid owning table, duplicate variant or unresolved immutable binding",
            ));
        }
        Ok(table)
    }
}

/// Evaluate all applicable rows. The caller must separately admit their effects
/// against a current expected revision; selection performs no I/O or dispatch.
#[implements("FR-1575-AC-1", "FR-1575-AC-4", "FR-1576-AC-1", "FR-1576-AC-4")]
pub fn select<'a, S, K, G, F, O>(
    table: &'a OperatingTable<S, K, G, F, O>,
    state: &S,
    kind: &K,
    actor: Actor,
    evaluate: impl Fn(&G) -> Truth,
) -> Result<&'a OperatingRow<S, K, G, F, O>, Rejection>
where
    S: PartialEq,
    K: PartialEq,
{
    let mut applicable = Vec::new();
    let mut selected = Vec::new();
    let mut unknown = Vec::new();
    for row in &table.rows {
        if !row.from.contains(state) || !row.events.contains(kind) || !row.actors.contains(&actor) {
            continue;
        }
        applicable.push(row.id.clone());
        let mut false_operand = false;
        let mut gaps = Vec::new();
        for operand in &row.guards {
            match evaluate(&operand.fact).expected(operand.expected) {
                Truth::True => {}
                Truth::False => false_operand = true,
                Truth::Unknown(gap) => gaps.push(gap),
            }
        }
        if !false_operand {
            if gaps.is_empty() {
                selected.push(row);
            } else {
                unknown.extend(gaps);
            }
        }
    }
    if !unknown.is_empty() {
        return Err(Rejection {
            code: RejectionCode::EvidenceUnknown,
            message: "an applicable guard needs current attributable evidence".into(),
            gaps: unknown,
            rows: applicable,
        });
    }
    match selected.as_slice() {
        [row] => Ok(row),
        [] => Err(Rejection {
            code: if applicable.is_empty() {
                RejectionCode::NoApplicableTransition
            } else {
                RejectionCode::Blocked
            },
            message: "no uniquely permitted transition".into(),
            gaps: Vec::new(),
            rows: applicable,
        }),
        _ => Err(Rejection {
            code: RejectionCode::Ambiguous,
            message: "multiple applicable guards are true; table order grants no authority".into(),
            gaps: Vec::new(),
            rows: selected.iter().map(|row| row.id.clone()).collect(),
        }),
    }
}

/// Clock purpose is part of deadline identity, not inferred from its duration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClockPurpose {
    /// Host publication lease.
    Publication,
    /// Shared host/publication refresh.
    Refresh,
    /// Individual lookup deadline.
    Lookup,
    /// Initial Pending verification.
    Verification,
    /// Same-session relocation.
    Relink,
    /// Current registration heartbeat lease.
    Registration,
    /// Approved Stale-age eligibility.
    Stale,
    /// Separately approved displaced-session wait.
    Displaced,
}

/// Attributable current time supplied by the owning adapter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClockEvidence {
    /// Exact clock owner.
    pub authority: IdentityRef,
    /// Declared durable clock domain.
    pub domain: String,
    /// Owner time in signed Unix milliseconds.
    pub now_ms: i64,
}

/// Actual approved duration binding; construction never invents a default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DurationPolicy {
    /// Exact policy identity/revision.
    pub identity: IdentityRef,
    /// Actual approving authority's immutable evidence.
    pub approval: IdentityRef,
    /// Owning model revision.
    pub model_revision: String,
    /// Positive, representable duration in milliseconds.
    pub duration_ms: u64,
}

/// One original deadline, retained after cancellation or consumption.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Deadline {
    /// Original deadline identity.
    pub identity: IdentityRef,
    /// Exact clocked subject/business request.
    pub subject: IdentityRef,
    /// Native generation where applicable.
    pub generation: Option<GenerationRef>,
    /// Separate timer purpose.
    pub purpose: ClockPurpose,
    /// Original input producing this timer.
    pub start_event: IdentityRef,
    /// Subject revision of its producing commit.
    pub start_revision: u64,
    /// Exact policy used at creation.
    pub policy: DurationPolicy,
    /// Original authority/domain and start instant.
    pub started: ClockEvidence,
    /// Original exclusive end, never recalculated on replay.
    pub ends_at_ms: i64,
    /// Cancellation/consumption record; absent only while active.
    pub ended_by: Option<IdentityRef>,
}

impl Deadline {
    /// Start the deadline with explicit authority and checked arithmetic.
    #[implements("FR-1575-AC-2", "FR-1576-AC-2")]
    pub fn try_start(
        identity: IdentityRef,
        subject: IdentityRef,
        generation: Option<GenerationRef>,
        purpose: ClockPurpose,
        start_event: IdentityRef,
        start_revision: u64,
        policy: DurationPolicy,
        started: ClockEvidence,
    ) -> Result<Self, Rejection> {
        identity.validate()?;
        subject.validate()?;
        start_event.validate()?;
        policy.identity.validate()?;
        policy.approval.validate()?;
        started.authority.validate()?;
        let duration = i64::try_from(policy.duration_ms)
            .ok()
            .filter(|value| *value > 0);
        let ends_at_ms = duration.and_then(|duration| started.now_ms.checked_add(duration));
        let Some(ends_at_ms) = ends_at_ms else {
            return Err(Rejection::new(
                RejectionCode::InvalidInput,
                "invalid clock duration",
            ));
        };
        if started.domain.is_empty() || policy.model_revision.is_empty() {
            return Err(Rejection::new(
                RejectionCode::EvidenceUnknown,
                "clock domain or approved policy revision is unavailable",
            ));
        }
        Ok(Self {
            identity,
            subject,
            generation,
            purpose,
            start_event,
            start_revision,
            policy,
            started,
            ends_at_ms,
            ended_by: None,
        })
    }

    /// Decide elapsed time only in the exact original authority/domain.
    #[implements("FR-1575-AC-2", "FR-1576-AC-2")]
    pub fn elapsed(&self, clock: &ClockEvidence) -> Truth {
        if self.ended_by.is_some() {
            return Truth::False;
        }
        if clock.authority != self.started.authority || clock.domain != self.started.domain {
            return Truth::unknown("clock_domain_unverified", &self.started.authority.issuer);
        }
        Truth::known(clock.now_ms >= self.ends_at_ms)
    }
}
