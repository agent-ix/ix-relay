//! Pure relay directory lifecycle. Registration and watcher activity are not
//! substitutes for an unexpired, complete topology observation.

use std::collections::BTreeMap;

use ix_trace_rs::implements;
use serde::{Deserialize, Serialize};

use crate::machine::{
    Actor, AuthorityEvidence, ClockEvidence, ClockPurpose, Deadline, DurationPolicy, EvidenceGap,
    EvidenceRef, IdentityRef, RegistrationBindingRef, RegistrationStatus, Rejection, RejectionCode,
    Truth,
};
use crate::{Address, MachineName, machine};

/// Closed M15 publication and individual-lookup state projections.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// No publication has ever committed.
    Unknown,
    /// Current complete publication retains its original lease.
    Fresh,
    /// A previous publication exists without current lease authority.
    Expired,
    /// One original host/publication refresh is in progress.
    RefreshRequested,
    /// New individual lookup; malformed input is refused before admission.
    LookupStarted,
    /// Individual lookup joined an admitted refresh.
    AwaitingRefresh,
    /// Complete relevant coverage proved no exact candidate.
    LookupAbsent,
    /// One exact current Live M16 binding.
    Unique,
    /// Several exact candidates; no selected binding.
    Ambiguous,
    /// Lookup finished without usable evidence; no queue effect.
    Unavailable,
}

/// Typed incoming M15 kind; elapsed inputs are not fabricated success events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputKind {
    /// Watcher's complete local publication candidate.
    DirectoryPublished,
    /// Resolver's exact scoped refresh request.
    DirectoryRefreshRequested,
    /// Attributable watcher failure or original resolver timeout.
    DirectoryRefreshFailed,
    /// Exact original publication deadline elapsed.
    PublicationDeadlineElapsed,
    /// M16 verified this exact binding.
    RegistrationVerified,
    /// M16 expired this exact binding.
    RegistrationExpired,
    /// M16 replaced this exact binding.
    RegistrationReplaced,
    /// M16 moved the same session/generation.
    RegistrationRelinked,
    /// M16 retired this exact binding.
    RegistrationRetired,
    /// M16 pruned this exact binding after final custody.
    RegistrationPruned,
    /// Exact-address lookup request.
    LookupRequested,
    /// Original individual lookup deadline elapsed.
    LookupDeadlineElapsed,
}

/// Source-derived M15 predicates; no external Boolean flag selects a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Guard {
    /// Exact configured producer/role/subject authority.
    ActorAuthorized,
    /// Complete local topology, owning watcher and exact binding proof.
    GenuineTopology,
    /// Current allocated observation is strictly newer.
    NewerPublication,
    /// Known old generation or identical original publication.
    KnownOldPublication,
    /// Exact currently active publication deadline.
    PublicationDeadlineCurrent,
    /// Original clock domain proves the exact deadline elapsed.
    DeadlineElapsed,
    /// No other refresh owns the host/publication scope.
    RefreshAllowed,
    /// Actual approved refresh duration and caller ordering.
    RefreshPolicy,
    /// Exact original refresh or attributable current failure scope.
    RefreshCurrent,
    /// A previous committed publication is retained.
    HadPublication,
    /// M16 change references the exact current owning record.
    RegistrationChangeCurrent,
    /// Strict public address syntax.
    ExactAddress,
    /// Current publication's exact original lease remains live.
    PublicationFresh,
    /// Complete coverage of the requested host/address.
    CoverageComplete,
    /// One exact matching address binding.
    OneMatch,
    /// No exact matching address bindings.
    ZeroMatches,
    /// Several exact matching address bindings.
    SeveralMatches,
    /// Exact current M16 record is Live with its original current lease.
    RecipientLive,
    /// Individual caller's approved original deadline is current.
    CallerDeadlineCurrent,
    /// Failure/expiry belongs to this individual lookup/refresh.
    LookupFailureCurrent,
}

/// Closed permitted M15 effects. Storage is an adapter of this vocabulary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectKind {
    /// Replace one authenticated complete host publication.
    WritePublication,
    /// Persist the original P13 deadline with its publication.
    StartPublicationLease,
    /// Remove resolution authority, preserving diagnostic publication.
    InvalidatePublication,
    /// Reserve/publish one exact refresh command.
    RequestRefresh,
    /// Persist the original approved refresh deadline.
    StartRefreshDeadline,
    /// Complete only this refresh after successful publication.
    CompleteRefresh,
    /// Complete only this failed refresh.
    FinishRefresh,
    /// Join without dispatching another refresh.
    JoinRefresh,
    /// Schedule watcher-owned publication of current registration changes.
    MarkPublicationDirty,
    /// Return the one exact binding/proof.
    ReturnBinding,
    /// Return proved complete absence.
    ReturnAbsent,
    /// Return conflict candidates without a selected binding.
    ReturnAmbiguous,
    /// Return attributable unavailable evidence without enqueue.
    ReturnUnavailable,
    /// Refuse malformed syntax before lookup or publication effects.
    RefuseInvalidAddress,
}

/// Catalogue facts published from committed M15 outbox records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmissionKind {
    /// E132 with original refresh scope and caller correlation.
    DirectoryRefreshRequested,
    /// E133 with exact failure/deadline provenance.
    DirectoryRefreshFailed,
    /// E134 version 2, containing status, coverage and conditional binding.
    DirectoryResolved,
}

/// Complete or partial local coverage is an explicit source observation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Coverage {
    /// Exact host topology was read without dropped or undecodable entries.
    Complete {
        /// Covered host authority.
        host: MachineName,
        /// Immutable provider observation of the complete cut.
        proof: EvidenceRef,
    },
    /// The source cannot establish complete relevant cardinality.
    Incomplete {
        /// Named source gap, never interpreted as zero candidates.
        gap: EvidenceGap,
    },
}

/// One complete local publication, including exact M16 binding references.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublicationSnapshot {
    /// Owning local host.
    pub host: MachineName,
    /// Monotonic allocated observation generation.
    pub generation: u64,
    /// Actual owning watcher identity.
    pub watcher: IdentityRef,
    /// Immutable complete/partial source observation.
    pub coverage: Coverage,
    /// Exact M16 records observed in that source cut.
    pub bindings: Vec<RegistrationBindingRef>,
    /// Original approved publication deadline.
    pub deadline: Deadline,
}

/// One individual request retains its original deadline when joining refresh.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lookup {
    /// Issuer-qualified original lookup identity.
    pub identity: IdentityRef,
    /// Original input text; syntax is checked before creating a lookup.
    pub address: String,
    /// Exact requested host.
    pub host: MachineName,
    /// Original caller deadline, if an approved wait was admitted.
    pub deadline: Option<Deadline>,
    /// Shared original refresh, if this lookup joined one.
    pub refresh: Option<IdentityRef>,
}

/// One shared host/publication refresh, never recreated by a joiner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Refresh {
    /// Original refresh identity.
    pub identity: IdentityRef,
    /// Authenticated requested host.
    pub host: MachineName,
    /// Publication scope at refresh admission; absent before first publication.
    pub publication_generation: Option<u64>,
    /// Original admitted deadline and policy.
    pub deadline: Deadline,
}

/// Attributable failed refresh or current watcher observation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RefreshFailure {
    /// Exact host whose source failed.
    pub host: MachineName,
    /// Original refresh, when one exists.
    pub refresh: Option<IdentityRef>,
    /// Original publication scope, never a replacement's generation.
    pub publication_generation: Option<u64>,
    /// Exact timeout deadline, absent for an attributable watcher read failure.
    pub deadline: Option<IdentityRef>,
    /// Typed source gap with its authority.
    pub gap: EvidenceGap,
}

/// Strict shared input payload. Kind is derived from this enum.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum Input {
    /// Complete owning watcher observation.
    DirectoryPublished(Box<PublicationSnapshot>),
    /// Resolver asks the owning host to refresh.
    DirectoryRefreshRequested(Refresh),
    /// Original refresh/provider read failed.
    DirectoryRefreshFailed(RefreshFailure),
    /// Exact publication deadline identity.
    PublicationDeadlineElapsed(IdentityRef),
    /// Exact M16 lifecycle change; kind must be a registration input kind.
    RegistrationChanged {
        /// Specific E113/E115/E116/E117/E119/E120 kind.
        change: InputKind,
        /// Exact current owning binding.
        binding: RegistrationBindingRef,
    },
    /// Original exact-address request.
    LookupRequested(Lookup),
    /// Exact individual caller deadline.
    LookupDeadlineElapsed(IdentityRef),
}

impl Input {
    /// The payload itself determines the operating input kind.
    pub const fn kind(&self) -> InputKind {
        match self {
            Self::DirectoryPublished(_) => InputKind::DirectoryPublished,
            Self::DirectoryRefreshRequested(_) => InputKind::DirectoryRefreshRequested,
            Self::DirectoryRefreshFailed(_) => InputKind::DirectoryRefreshFailed,
            Self::PublicationDeadlineElapsed(_) => InputKind::PublicationDeadlineElapsed,
            Self::RegistrationChanged { change, .. } => *change,
            Self::LookupRequested(_) => InputKind::LookupRequested,
            Self::LookupDeadlineElapsed(_) => InputKind::LookupDeadlineElapsed,
        }
    }
}

/// Immutable input envelope used for durable event identity and expected CAS.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    /// Original issuer-qualified fact/request identity.
    pub identity: IdentityRef,
    /// Claimed producer role; its authority must still be proved.
    pub actor: Actor,
    /// Exact producing authority instance.
    pub actor_identity: IdentityRef,
    /// Exact publication or individual lookup subject.
    pub subject: IdentityRef,
    /// Revision at which this input is selected.
    pub expected_revision: u64,
    /// Immutable normalized model binding.
    pub model_revision: String,
    /// Strict typed payload, never reconstructed after a lost reply.
    pub input: Input,
}

/// Current registration read at the actual M16 owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RegistrationCut {
    /// Complete attributable current read; empty means verified empty only here.
    Complete {
        /// Current M16 authority readback.
        proof: EvidenceRef,
        /// Exact current records, not stale directory projections.
        bindings: Vec<RegistrationBindingRef>,
    },
    /// M16 could not establish current records.
    Unavailable {
        /// Exact gap and resolving owner.
        gap: EvidenceGap,
    },
}

/// Current immutable evidence snapshot supplied by named owning adapters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    /// Current owning host projection, read with this lookup at the same authority.
    pub publication_owner: Option<Record>,
    /// Attributable producer/subject authority observation.
    pub actor: Option<AuthorityEvidence>,
    /// Authoritative current Relay time, never host wall time.
    pub clock: Option<ClockEvidence>,
    /// Current allocated observation fence, read at the store authority.
    pub observation_fence: Option<u64>,
    /// Current M16 registration readback.
    pub registrations: RegistrationCut,
    /// Other immutable source observations retained with the decision.
    pub references: Vec<EvidenceRef>,
}

/// Actual configured authority bindings and approved durations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    /// Approved normalized model revision; missing/mismatch is unknown.
    pub model_revision: Option<String>,
    /// Actual owning local watcher authority.
    pub watcher: Option<IdentityRef>,
    /// Actual local resolver authority.
    pub resolver: Option<IdentityRef>,
    /// Actual Relay clock authority.
    pub clock: Option<IdentityRef>,
    /// Exact durable clock domain qualified with that authority.
    pub clock_domain: Option<String>,
    /// Exact M16 record/evidence authority instance.
    pub registration_authority: Option<IdentityRef>,
    /// Actual complete local topology source, distinct from a display host label.
    pub topology_owner: Option<IdentityRef>,
    /// Exact owner of the duration policy and its approval evidence.
    pub policy_owner: Option<IdentityRef>,
    /// Existing approved P13 policy.
    pub publication_lease: Option<DurationPolicy>,
    /// Actual approved P14, never the unapproved recommendation.
    pub refresh: Option<DurationPolicy>,
}

impl Policy {
    /// Missing deployment authority is explicit; no actor or clock is approved.
    pub fn unqualified() -> Self {
        Self {
            model_revision: None,
            watcher: None,
            resolver: None,
            clock: None,
            clock_domain: None,
            registration_authority: None,
            topology_owner: None,
            policy_owner: None,
            publication_lease: None,
            refresh: None,
        }
    }
}

/// M15 durable subject. Lookup state never overwrites host publication state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    /// Exact issuer-qualified subject identity.
    pub subject: IdentityRef,
    /// Current subject revision for CAS.
    pub revision: u64,
    /// Current state of this subject's projection.
    pub state: State,
    /// Retained selected/current publication, even after its lease expires.
    pub publication: Option<PublicationSnapshot>,
    /// Original current shared refresh.
    pub refresh: Option<Refresh>,
    /// Individual lookup, absent on a publication subject.
    pub lookup: Option<Lookup>,
    /// Current watcher input needs a separately admitted publication.
    pub dirty: bool,
    /// Original terminal lookup outcome, never replaced by late publication.
    pub resolved: Option<Resolved>,
    /// Cancelled/replaced original clocks retained for exact recovery.
    pub retired_deadlines: Vec<Deadline>,
}

/// Explicit version-2 lookup status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResolutionStatus {
    /// Verified complete zero candidates.
    Absent,
    /// Exact one current Live binding.
    Unique,
    /// Verified multiple exact candidates.
    Ambiguous,
    /// No current usable evidence; no selected binding.
    Unavailable,
}

/// Shared E134 version-2 payload, read and written through this one type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Resolved {
    /// Original individual lookup.
    pub lookup: IdentityRef,
    /// Exact normalized public address.
    pub address: Address,
    /// Explicit outcome; count alone supplies no authority.
    pub status: ResolutionStatus,
    /// Named unavailable/conflict reason, when applicable.
    pub reason: Option<String>,
    /// Candidate count at the attributable cut.
    pub cardinality: usize,
    /// Complete relevant coverage or its exact gap.
    pub coverage: Coverage,
    /// Selected publication generation, if one is known.
    pub publication: Option<u64>,
    /// Present if and only if Unique.
    pub binding: Option<RegistrationBindingRef>,
    /// Exact candidates, never resolved by first-match selection.
    pub candidates: Vec<RegistrationBindingRef>,
    /// Attributable evidence retained with the result.
    pub evidence: Vec<EvidenceRef>,
}

/// A selected effect carries its exact original subject and payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthorizedEffect {
    /// Closed effect kind selected only by the table.
    pub kind: EffectKind,
    /// Original input; adapters do not invent new lookup/refresh identities.
    pub input: Input,
    /// Exact selected result for return effects, absent otherwise.
    pub resolved: Option<Resolved>,
    /// Exact shared refresh selected before dispatch, including its original clock.
    pub refresh: Option<Refresh>,
    /// Exact pure-computed owning-host mutation for a lookup's shared refresh.
    pub publication_update: Option<Record>,
}

/// Catalogue emission persisted before transport publication.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Emission {
    /// Stable original derived identity.
    pub identity: IdentityRef,
    /// Exact catalogue kind.
    pub kind: EmissionKind,
    /// Original causal input identity.
    pub causation: IdentityRef,
    /// Original input's exact scoped payload.
    pub input: Input,
    /// Shared E134 payload when this is directory.resolved.
    pub resolved: Option<Resolved>,
    /// Exact shared refresh carried by E132, absent on other facts.
    pub refresh: Option<Refresh>,
}

/// Pure selected transition; effects require subsequent revision admission.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transition {
    /// Original source row.
    pub source: String,
    /// Normalized variant selected by all applicable guards.
    pub row: String,
    /// Exact proposed next subject record.
    pub next_state: Record,
    /// Complete permitted effect set; no adapter selects additional effects.
    pub effects: Vec<AuthorizedEffect>,
    /// Facts emitted only after committed effects/readback.
    pub emitted_events: Vec<Emission>,
    /// Attributable immutable evidence used by this selection.
    pub evidence: Vec<EvidenceRef>,
}

/// Strict compiled M15 operating table; a malformed definition grants no effect.
pub type Table = machine::OperatingTable<State, InputKind, Guard, EffectKind, EmissionKind>;

/// Read the exact normalized table compiled with this implementation.
pub fn operating_table() -> Result<Table, Rejection> {
    Table::try_from_json(
        include_str!("../../../spec/machines/m15-operating.json"),
        "M15",
    )
}

fn parsed_lookup<'a>(record: &'a Record, event: &'a Event) -> Option<&'a Lookup> {
    match &event.input {
        Input::LookupRequested(lookup) => Some(lookup),
        _ => record.lookup.as_ref(),
    }
}

fn exact_address(lookup: Option<&Lookup>) -> Option<Address> {
    let lookup = lookup?;
    let address: Address = lookup.address.parse().ok()?;
    (address.tab().is_some()
        && address.pane().is_none()
        && address.server() == lookup.host.as_str())
    .then_some(address)
}

fn selected_publication<'a>(
    record: &'a Record,
    event: &'a Event,
) -> Option<&'a PublicationSnapshot> {
    if matches!(record.state, State::LookupStarted | State::AwaitingRefresh)
        && let Input::DirectoryPublished(publication) = &event.input
    {
        return Some(publication);
    }
    record.publication.as_ref()
}

fn matches<'a>(
    publication: Option<&'a PublicationSnapshot>,
    address: Option<&Address>,
) -> Vec<&'a RegistrationBindingRef> {
    let (Some(publication), Some(address)) = (publication, address) else {
        return Vec::new();
    };
    publication
        .bindings
        .iter()
        .filter(|binding| binding.address == *address)
        .collect()
}

fn conjunction(values: impl IntoIterator<Item = Truth>) -> Truth {
    let mut unknown = None;
    for value in values {
        match value {
            Truth::False => return Truth::False,
            Truth::Unknown(gap) => unknown = Some(gap),
            Truth::True => {}
        }
    }
    unknown.map_or(Truth::True, Truth::Unknown)
}

fn actor_authorized(record: &Record, event: &Event, evidence: &Evidence, policy: &Policy) -> Truth {
    let expected = match event.actor {
        Actor::Watcher => policy.watcher.as_ref(),
        Actor::Resolver => policy.resolver.as_ref(),
        Actor::Clock => policy.clock.as_ref(),
        Actor::NativeHook
        | Actor::Launcher
        | Actor::Operator
        | Actor::Retention
        | Actor::NativeOwner => return Truth::False,
    };
    let (Some(expected), Some(proof)) = (expected, evidence.actor.as_ref()) else {
        return Truth::unknown("producer_authority_unverified", "M15 authority binding");
    };
    Truth::known(
        event.actor_identity == *expected
            && proof.reference.identity.issuer == expected.id
            && proof.actor == event.actor_identity
            && proof.role == event.actor
            && proof.scope == record.subject
            && proof.reference.subject == record.subject
            && proof.reference.revision == record.revision
            && event.identity.issuer == event.actor_identity.id,
    )
}

fn lease_live(deadline: &Deadline, evidence: &Evidence, policy: &Policy) -> Truth {
    let (Some(clock), Some(owner)) = (evidence.clock.as_ref(), policy.clock.as_ref()) else {
        return Truth::unknown("relay_clock_unavailable", "Relay clock");
    };
    if clock.authority != *owner
        || deadline.started.authority != *owner
        || policy.clock_domain.as_deref() != Some(clock.domain.as_str())
    {
        return Truth::unknown("relay_clock_authority_mismatch", "Relay clock");
    }
    if deadline.started.domain != clock.domain || clock.now_ms < deadline.started.now_ms {
        return Truth::unknown("relay_clock_domain_unverified", "Relay clock");
    }
    let consistent = i64::try_from(deadline.policy.duration_ms)
        .ok()
        .and_then(|duration| deadline.started.now_ms.checked_add(duration))
        == Some(deadline.ends_at_ms);
    Truth::known(consistent && deadline.ended_by.is_none() && clock.now_ms < deadline.ends_at_ms)
}

fn registration_cut<'a>(
    evidence: &'a Evidence,
    policy: &Policy,
) -> Result<&'a [RegistrationBindingRef], Truth> {
    let Some(owner) = policy.registration_authority.as_ref() else {
        return Err(Truth::unknown("registration_authority_unavailable", "M16"));
    };
    match &evidence.registrations {
        RegistrationCut::Complete { proof, bindings } if proof.identity.issuer == owner.id => {
            Ok(bindings)
        }
        RegistrationCut::Complete { .. } => {
            Err(Truth::unknown("registration_cut_unverified", "M16"))
        }
        RegistrationCut::Unavailable { gap } => Err(Truth::Unknown(gap.clone())),
    }
}

fn current_binding(
    binding: &RegistrationBindingRef,
    evidence: &Evidence,
    policy: &Policy,
) -> Truth {
    let records = match registration_cut(evidence, policy) {
        Ok(records) => records,
        Err(unknown) => return unknown,
    };
    let matching: Vec<_> = records
        .iter()
        .filter(|current| current.identity == binding.identity)
        .collect();
    let [current] = matching.as_slice() else {
        return Truth::known(false);
    };
    if *current != binding {
        return Truth::False;
    }
    if binding.status != RegistrationStatus::Live {
        return Truth::False;
    }
    let Some(lease) = binding.lease.as_ref() else {
        return Truth::unknown("registration_lease_unverified", "M16 P15");
    };
    if lease.subject != binding.identity || lease.generation.as_ref() != Some(&binding.native) {
        return Truth::False;
    }
    lease_live(lease, evidence, policy)
}

fn duration_approved(duration: &DurationPolicy, policy: &Policy) -> Truth {
    let Some(owner) = policy.policy_owner.as_ref() else {
        return Truth::unknown("duration_policy_authority_unavailable", "M15 policy owner");
    };
    Truth::known(
        duration.identity.validate().is_ok()
            && duration.approval.validate().is_ok()
            && duration.identity.issuer == owner.id
            && duration.approval.issuer == owner.id
            && duration.model_revision == machine::SPEC_REVISION
            && duration.duration_ms > 0
            && i64::try_from(duration.duration_ms).is_ok(),
    )
}

fn coverage_complete(
    publication: Option<&PublicationSnapshot>,
    lookup: Option<&Lookup>,
    policy: &Policy,
) -> Truth {
    let Some(publication) = publication else {
        return Truth::False;
    };
    let Some(owner) = policy.topology_owner.as_ref() else {
        return Truth::unknown("topology_authority_unavailable", "M15 local topology owner");
    };
    match &publication.coverage {
        Coverage::Complete { host, proof } => Truth::known(
            *host == publication.host
                && lookup.is_none_or(|lookup| lookup.host == *host)
                && proof.identity.validate().is_ok()
                && proof.identity.issuer == owner.id
                && proof.revision == publication.generation
                && proof.subject == publication.deadline.subject,
        ),
        Coverage::Incomplete { gap } => Truth::Unknown(gap.clone()),
    }
}

fn genuine_topology(record: &Record, event: &Event, evidence: &Evidence, policy: &Policy) -> Truth {
    let Input::DirectoryPublished(candidate) = &event.input else {
        return Truth::False;
    };
    let (Some(watcher), Some(duration)) =
        (policy.watcher.as_ref(), policy.publication_lease.as_ref())
    else {
        return Truth::unknown("publication_policy_unavailable", "M15 P13/watcher");
    };
    let records = match registration_cut(evidence, policy) {
        Ok(records) => records,
        Err(unknown) => return unknown,
    };
    let complete = coverage_complete(Some(candidate), None, policy);
    let bound = candidate.watcher == *watcher
        && publication_subject(&candidate.host, watcher) == record.subject
        && candidate.deadline.subject == record.subject
        && candidate.deadline.purpose == ClockPurpose::Publication
        && candidate.deadline.policy == *duration
        && candidate.deadline.start_event == event.identity
        && record.revision.checked_add(1) == Some(candidate.deadline.start_revision)
        && candidate.deadline.generation.is_none()
        && candidate.bindings.iter().all(|binding| {
            binding.address.server() == candidate.host.as_str()
                && binding.native.subject.kind == "native_session"
                && binding.native.generation.validate().is_ok()
                && records.iter().any(|current| current == binding)
        });
    let refresh_scope = record.refresh.as_ref().is_none_or(|refresh| {
        refresh.host == candidate.host
            && refresh.publication_generation
                == record
                    .publication
                    .as_ref()
                    .map(|previous| previous.generation)
    });
    conjunction([
        Truth::known(bound),
        Truth::known(refresh_scope),
        complete,
        duration_approved(duration, policy),
        lease_live(&candidate.deadline, evidence, policy),
    ])
}

fn deadline_for<'a>(record: &'a Record, event: &Event) -> Option<&'a Deadline> {
    match &event.input {
        Input::PublicationDeadlineElapsed(identity) => record
            .publication
            .as_ref()
            .map(|publication| &publication.deadline)
            .filter(|deadline| deadline.identity == *identity),
        Input::LookupDeadlineElapsed(identity) => record
            .lookup
            .as_ref()
            .and_then(|lookup| lookup.deadline.as_ref())
            .filter(|deadline| deadline.identity == *identity),
        Input::DirectoryRefreshFailed(failure) => record
            .refresh
            .as_ref()
            .map(|refresh| &refresh.deadline)
            .filter(|deadline| failure.deadline.as_ref() == Some(&deadline.identity)),
        _ => None,
    }
}

fn refresh_current(record: &Record, event: &Event, evidence: &Evidence, policy: &Policy) -> Truth {
    let scope = record
        .publication
        .as_ref()
        .map(|publication| publication.generation);
    match &event.input {
        Input::DirectoryRefreshRequested(request) => {
            Truth::known(record.refresh.as_ref().is_some_and(|refresh| {
                refresh.host == request.host
                    && refresh.publication_generation == request.publication_generation
            }))
        }
        Input::DirectoryRefreshFailed(failure) => {
            let scope_current = Truth::known(
                failure.publication_generation == scope
                    && record
                        .publication
                        .as_ref()
                        .is_none_or(|publication| publication.host == failure.host)
                    && match (&record.refresh, &failure.refresh) {
                        (Some(refresh), Some(identity)) => {
                            refresh.identity == *identity && refresh.host == failure.host
                        }
                        (None, None) => record.state == State::Fresh,
                        _ => false,
                    },
            );
            let timeout = if failure.deadline.is_some() {
                match (
                    deadline_for(record, event),
                    evidence.clock.as_ref(),
                    policy.clock.as_ref(),
                ) {
                    (Some(deadline), Some(clock), Some(owner)) if clock.authority == *owner => {
                        deadline.elapsed(clock)
                    }
                    (None, _, _) => Truth::False,
                    _ => Truth::unknown("refresh_timeout_clock_unverified", "Relay clock"),
                }
            } else {
                Truth::known(event.actor == Actor::Watcher)
            };
            conjunction([scope_current, timeout])
        }
        Input::LookupRequested(lookup) => {
            Truth::known(record.refresh.as_ref().is_some_and(|refresh| {
                refresh.host == lookup.host && refresh.publication_generation == scope
            }))
        }
        _ => Truth::False,
    }
}

fn refresh_policy(record: &Record, event: &Event, evidence: &Evidence, policy: &Policy) -> Truth {
    let Some(duration) = policy.refresh.as_ref() else {
        return Truth::unknown("refresh_policy_unavailable", "M15 D-047");
    };
    let deadline = match &event.input {
        Input::DirectoryRefreshRequested(refresh) => Some(&refresh.deadline),
        _ => parsed_lookup(record, event).and_then(|lookup| lookup.deadline.as_ref()),
    };
    let Some(deadline) = deadline else {
        return Truth::unknown("caller_deadline_unavailable", "lookup caller");
    };
    conjunction([
        duration_approved(duration, policy),
        Truth::known(
            deadline.policy.identity == duration.identity
                && deadline.policy.approval == duration.approval
                && deadline.policy.model_revision == duration.model_revision
                && deadline.policy.duration_ms <= duration.duration_ms
                && matches!(
                    deadline.purpose,
                    ClockPurpose::Refresh | ClockPurpose::Lookup
                ),
        ),
        Truth::known(
            deadline.start_event == event.identity
                && record.revision.checked_add(1) == Some(deadline.start_revision)
                && deadline.generation.is_none(),
        ),
        lease_live(deadline, evidence, policy),
    ])
}

fn evaluate(
    guard: Guard,
    record: &Record,
    event: &Event,
    evidence: &Evidence,
    policy: &Policy,
) -> Truth {
    let lookup = parsed_lookup(record, event);
    let address = exact_address(lookup);
    let publication = selected_publication(record, event);
    match guard {
        Guard::ActorAuthorized => actor_authorized(record, event, evidence, policy),
        Guard::GenuineTopology => genuine_topology(record, event, evidence, policy),
        Guard::NewerPublication => {
            let Input::DirectoryPublished(candidate) = &event.input else {
                return Truth::False;
            };
            let Some(fence) = evidence.observation_fence else {
                return Truth::unknown("publication_fence_unavailable", "Relay store");
            };
            Truth::known(
                candidate.generation == fence
                    && record
                        .publication
                        .as_ref()
                        .is_none_or(|old| candidate.generation > old.generation),
            )
        }
        Guard::KnownOldPublication => {
            let Input::DirectoryPublished(candidate) = &event.input else {
                return Truth::False;
            };
            Truth::known(record.publication.as_ref().is_some_and(|old| {
                candidate.generation < old.generation || candidate.as_ref() == old
            }))
        }
        Guard::PublicationDeadlineCurrent => {
            Truth::known(deadline_for(record, event).is_some_and(|deadline| {
                deadline.ended_by.is_none()
                    && deadline.purpose == ClockPurpose::Publication
                    && deadline.subject == record.subject
            }))
        }
        Guard::DeadlineElapsed => match (deadline_for(record, event), evidence.clock.as_ref()) {
            (Some(deadline), Some(clock)) => deadline.elapsed(clock),
            (None, _) => Truth::False,
            (_, None) => Truth::unknown("relay_clock_unavailable", "Relay clock"),
        },
        Guard::RefreshAllowed => {
            let scoped = match &event.input {
                Input::DirectoryRefreshRequested(refresh) => {
                    policy.watcher.as_ref().is_some_and(|watcher| {
                        publication_subject(&refresh.host, watcher) == record.subject
                            && refresh.publication_generation
                                == record
                                    .publication
                                    .as_ref()
                                    .map(|publication| publication.generation)
                            && refresh.deadline.subject == record.subject
                    })
                }
                Input::LookupRequested(lookup) => {
                    let Some(host) = &evidence.publication_owner else {
                        return Truth::unknown("owning_publication_unavailable", "M15");
                    };
                    policy.watcher.as_ref().is_some_and(|watcher| {
                        host.subject == publication_subject(&lookup.host, watcher)
                            && host.refresh.is_none()
                            && host.publication == record.publication
                            && record
                                .publication
                                .as_ref()
                                .is_none_or(|publication| publication.host == lookup.host)
                    })
                }
                _ => false,
            };
            Truth::known(record.refresh.is_none() && scoped)
        }
        Guard::RefreshPolicy => refresh_policy(record, event, evidence, policy),
        Guard::RefreshCurrent => refresh_current(record, event, evidence, policy),
        Guard::HadPublication => Truth::known(record.publication.is_some()),
        Guard::RegistrationChangeCurrent => {
            let Input::RegistrationChanged { binding, .. } = &event.input else {
                return Truth::False;
            };
            match registration_cut(evidence, policy) {
                Ok(records) => Truth::known(records.iter().any(|current| current == binding)),
                Err(unknown) => unknown,
            }
        }
        Guard::ExactAddress => Truth::known(address.is_some()),
        Guard::PublicationFresh => publication.map_or(Truth::False, |publication| {
            let Some(watcher) = policy.watcher.as_ref() else {
                return Truth::unknown("publication_watcher_unverified", "M15");
            };
            let Some(fence) = evidence.observation_fence else {
                return Truth::unknown("publication_fence_unavailable", "Relay store");
            };
            conjunction([
                Truth::known(publication.watcher == *watcher && publication.generation == fence),
                lease_live(&publication.deadline, evidence, policy),
            ])
        }),
        Guard::CoverageComplete => coverage_complete(publication, lookup, policy),
        Guard::OneMatch => Truth::known(matches(publication, address.as_ref()).len() == 1),
        Guard::ZeroMatches => Truth::known(matches(publication, address.as_ref()).is_empty()),
        Guard::SeveralMatches => Truth::known(matches(publication, address.as_ref()).len() > 1),
        Guard::RecipientLive => {
            let candidates = matches(publication, address.as_ref());
            match candidates.as_slice() {
                [binding] => current_binding(binding, evidence, policy),
                _ => Truth::False,
            }
        }
        Guard::CallerDeadlineCurrent => match lookup.and_then(|lookup| lookup.deadline.as_ref()) {
            Some(deadline) => lease_live(deadline, evidence, policy),
            None => Truth::unknown("caller_deadline_unavailable", "lookup caller"),
        },
        Guard::LookupFailureCurrent => match &event.input {
            Input::LookupDeadlineElapsed(_) => conjunction([
                Truth::known(deadline_for(record, event).is_some()),
                match (deadline_for(record, event), evidence.clock.as_ref()) {
                    (Some(deadline), Some(clock)) => deadline.elapsed(clock),
                    (None, _) => Truth::False,
                    (_, None) => Truth::unknown("relay_clock_unavailable", "Relay clock"),
                },
            ]),
            Input::DirectoryRefreshFailed(failure) => conjunction([
                refresh_current(record, event, evidence, policy),
                Truth::known(lookup.is_some_and(|lookup| {
                    lookup.refresh == failure.refresh && lookup.host == failure.host
                })),
            ]),
            _ => Truth::False,
        },
    }
}

fn resolved(
    record: &Record,
    event: &Event,
    evidence: &Evidence,
    state: State,
) -> Result<Resolved, Rejection> {
    let lookup = parsed_lookup(record, event)
        .ok_or_else(|| Rejection::new(RejectionCode::InvalidInput, "missing original lookup"))?;
    let address = exact_address(Some(lookup))
        .ok_or_else(|| Rejection::new(RejectionCode::InvalidInput, "invalid_address"))?;
    let publication = selected_publication(record, event);
    let candidates: Vec<_> = matches(publication, Some(&address))
        .into_iter()
        .cloned()
        .collect();
    let status = match state {
        State::Unique => ResolutionStatus::Unique,
        State::LookupAbsent => ResolutionStatus::Absent,
        State::Ambiguous => ResolutionStatus::Ambiguous,
        State::Unavailable => ResolutionStatus::Unavailable,
        _ => {
            return Err(Rejection::new(
                RejectionCode::InvalidInput,
                "nonterminal lookup result",
            ));
        }
    };
    let binding = if status == ResolutionStatus::Unique {
        match candidates.as_slice() {
            [binding] => Some(binding.clone()),
            _ => {
                return Err(Rejection::new(
                    RejectionCode::InvalidInput,
                    "Unique has no exact binding",
                ));
            }
        }
    } else {
        None
    };
    Ok(Resolved {
        lookup: lookup.identity.clone(),
        address,
        status,
        reason: match status {
            ResolutionStatus::Unavailable => Some("recipient_or_directory_unavailable".to_owned()),
            ResolutionStatus::Ambiguous => Some("recipient_ambiguous".to_owned()),
            ResolutionStatus::Absent | ResolutionStatus::Unique => None,
        },
        cardinality: candidates.len(),
        coverage: publication
            .map(|publication| publication.coverage.clone())
            .unwrap_or_else(|| Coverage::Incomplete {
                gap: EvidenceGap {
                    cause: "directory_unavailable".to_owned(),
                    owner: "M15 watcher".to_owned(),
                    subject: Some(record.subject.clone()),
                },
            }),
        publication: publication.map(|publication| publication.generation),
        binding,
        candidates,
        evidence: evidence.references.clone(),
    })
}

/// Select and materialize the exact permitted M15 next state and effect set.
/// Network, provider verification, clock reads and CAS belong to its adapters.
#[implements("FR-1575-AC-1", "FR-1575-AC-2", "FR-1575-AC-4")]
pub fn transition(
    record: &Record,
    event: &Event,
    evidence: &Evidence,
    policy: &Policy,
) -> Result<Transition, Rejection> {
    event.identity.validate()?;
    event.actor_identity.validate()?;
    event.subject.validate()?;
    if event.subject != record.subject || event.expected_revision != record.revision {
        return Err(Rejection::new(
            RejectionCode::StaleRevision,
            "subject or expected revision changed",
        ));
    }
    if let Input::LookupRequested(lookup) = &event.input
        && lookup.identity != record.subject
    {
        return Err(Rejection::new(
            RejectionCode::InvalidIdentity,
            "lookup names another individual subject",
        ));
    }
    if policy.model_revision.as_deref() != Some(machine::SPEC_REVISION)
        || event.model_revision != machine::SPEC_REVISION
    {
        return Err(Rejection::new(
            RejectionCode::ModelUnavailable,
            "approved immutable M15 model binding unavailable",
        ));
    }
    if let Input::RegistrationChanged { change, .. } = &event.input
        && !matches!(
            change,
            InputKind::RegistrationVerified
                | InputKind::RegistrationExpired
                | InputKind::RegistrationReplaced
                | InputKind::RegistrationRelinked
                | InputKind::RegistrationRetired
                | InputKind::RegistrationPruned
        )
    {
        return Err(Rejection::new(
            RejectionCode::InvalidInput,
            "invalid M16 change kind",
        ));
    }
    if let (Some(current), Input::DirectoryPublished(candidate)) =
        (&record.publication, &event.input)
        && current.generation == candidate.generation
        && current != candidate.as_ref()
    {
        return Err(Rejection::new(
            RejectionCode::IdentityConflict,
            "same publication generation changed content",
        ));
    }
    let table = operating_table()?;
    let row = machine::select(
        &table,
        &record.state,
        &event.input.kind(),
        event.actor,
        |guard| evaluate(*guard, record, event, evidence, policy),
    )?;
    if row.effects.contains(&EffectKind::RefuseInvalidAddress) {
        let mut refusal = Rejection::new(RejectionCode::InvalidInput, "invalid_address");
        refusal.rows.push(row.id.clone());
        return Err(refusal);
    }
    let mut next = record.clone();
    next.state = row.target.unwrap_or(record.state);
    next.revision = record
        .revision
        .checked_add(1)
        .ok_or_else(|| Rejection::new(RejectionCode::InvalidInput, "subject revision overflow"))?;
    if let Input::LookupRequested(lookup) = &event.input {
        next.lookup = Some(lookup.clone());
    }
    for effect in &row.effects {
        match effect {
            EffectKind::WritePublication => {
                let Input::DirectoryPublished(publication) = &event.input else {
                    return Err(Rejection::new(
                        RejectionCode::InvalidInput,
                        "publication effect has no source",
                    ));
                };
                if let Some(previous) = &next.publication {
                    let mut ended = previous.deadline.clone();
                    ended.ended_by = Some(event.identity.clone());
                    next.retired_deadlines.push(ended);
                }
                next.publication = Some(publication.as_ref().clone());
                next.dirty = false;
            }
            EffectKind::RequestRefresh | EffectKind::StartRefreshDeadline => {
                match &event.input {
                    Input::DirectoryRefreshRequested(refresh) => {
                        next.refresh = Some(refresh.clone())
                    }
                    Input::LookupRequested(lookup) if next.refresh.is_none() => {
                        let Some(caller) = lookup.deadline.as_ref() else {
                            return Err(Rejection::new(
                                RejectionCode::EvidenceUnknown,
                                "caller deadline unavailable",
                            ));
                        };
                        let Some(watcher) = policy.watcher.as_ref() else {
                            return Err(Rejection::new(
                                RejectionCode::EvidenceUnknown,
                                "owning watcher unavailable",
                            ));
                        };
                        let mut identity =
                            machine::derived_identity(&event.identity, "M15/refresh");
                        identity.kind = "directory_refresh".to_owned();
                        let mut deadline = caller.clone();
                        deadline.identity =
                            machine::derived_identity(&identity, "refresh-deadline");
                        deadline.identity.kind = "deadline".to_owned();
                        deadline.subject = publication_subject(&lookup.host, watcher);
                        deadline.purpose = ClockPurpose::Refresh;
                        deadline.start_event = event.identity.clone();
                        next.refresh = Some(Refresh {
                            identity,
                            host: lookup.host.clone(),
                            publication_generation: record
                                .publication
                                .as_ref()
                                .map(|publication| publication.generation),
                            deadline,
                        });
                    }
                    Input::LookupRequested(_) => {}
                    _ => {
                        return Err(Rejection::new(
                            RejectionCode::InvalidInput,
                            "refresh effect has no original request",
                        ));
                    }
                }
                if let (Some(lookup), Some(refresh)) = (&mut next.lookup, &next.refresh) {
                    lookup.refresh = Some(refresh.identity.clone());
                }
            }
            EffectKind::CompleteRefresh | EffectKind::FinishRefresh => {
                if let Some(previous) = &next.refresh {
                    let mut ended = previous.deadline.clone();
                    ended.ended_by = Some(event.identity.clone());
                    next.retired_deadlines.push(ended);
                }
                next.refresh = None;
            }
            EffectKind::MarkPublicationDirty => next.dirty = true,
            EffectKind::ReturnBinding
            | EffectKind::ReturnAbsent
            | EffectKind::ReturnAmbiguous
            | EffectKind::ReturnUnavailable => {
                next.resolved = Some(resolved(record, event, evidence, next.state)?)
            }
            EffectKind::InvalidatePublication => {
                if let Some(publication) = &mut next.publication {
                    publication.deadline.ended_by = Some(event.identity.clone());
                }
            }
            EffectKind::JoinRefresh => {
                if let (Some(lookup), Some(refresh)) = (&mut next.lookup, &next.refresh) {
                    lookup.refresh = Some(refresh.identity.clone());
                }
            }
            EffectKind::StartPublicationLease => {}
            EffectKind::RefuseInvalidAddress => {
                return Err(Rejection::new(
                    RejectionCode::InvalidInput,
                    "invalid_address",
                ));
            }
        }
    }
    let publication_update = if row.effects.contains(&EffectKind::RequestRefresh)
        && matches!(event.input, Input::LookupRequested(_))
    {
        let mut host = evidence.publication_owner.clone().ok_or_else(|| {
            Rejection::new(
                RejectionCode::EvidenceUnknown,
                "owning publication unavailable",
            )
        })?;
        host.revision = host.revision.checked_add(1).ok_or_else(|| {
            Rejection::new(
                RejectionCode::InvalidInput,
                "owning publication revision exhausted",
            )
        })?;
        host.state = State::RefreshRequested;
        host.refresh = next.refresh.clone();
        Some(host)
    } else {
        None
    };
    let effects = row
        .effects
        .iter()
        .map(|kind| AuthorizedEffect {
            kind: *kind,
            input: event.input.clone(),
            resolved: next.resolved.clone(),
            refresh: next.refresh.clone().or_else(|| record.refresh.clone()),
            publication_update: if *kind == EffectKind::RequestRefresh {
                publication_update.clone()
            } else {
                None
            },
        })
        .collect();
    let emitted_events = row
        .emits
        .iter()
        .map(|kind| {
            let purpose = format!("M15/{}/{kind:?}", row.id);
            Emission {
                identity: machine::derived_identity(&event.identity, &purpose),
                kind: *kind,
                causation: event.identity.clone(),
                input: event.input.clone(),
                resolved: next.resolved.clone(),
                refresh: next.refresh.clone().or_else(|| record.refresh.clone()),
            }
        })
        .collect();
    Ok(Transition {
        source: row.source.clone(),
        row: row.id.clone(),
        next_state: next,
        effects,
        emitted_events,
        evidence: evidence.references.clone(),
    })
}

/// One canonical host-publication subject constructor shared by all adapters.
pub fn publication_subject(host: &MachineName, watcher: &IdentityRef) -> IdentityRef {
    IdentityRef {
        kind: "directory_publication".to_owned(),
        issuer: watcher.issuer.clone(),
        id: host.as_str().to_owned(),
    }
}

/// Monotonic publication fence assigned by the relay to an owning observer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Fence {
    /// Observer ownership generation.
    pub epoch: u64,
    /// Observation number within that generation.
    pub revision: u64,
}

/// Address ownership proven by one complete local topology observation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Binding<S> {
    /// Exactly one verified root session owns this address.
    Unique(S),
    /// Multiple live sessions claim this address; routing is prohibited.
    Ambiguous,
}

/// A machine's atomic directory publication; times use the relay clock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot<S> {
    /// Publication order, independent of the publishing machine's clock.
    pub fence: Fence,
    /// Relay-clock lease deadline, exclusive.
    pub expires_at: u64,
    /// Complete canonical address ownership map; omitted addresses are absent.
    pub bindings: BTreeMap<String, Binding<S>>,
}

/// Result of resolving an address without any Herdr or SSH operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution<'a, S> {
    /// No successful observation has been published.
    Unknown,
    /// The last observation's lease expired; request a local watcher refresh.
    Expired,
    /// A complete fresh observation contains no owner for this address.
    Absent,
    /// A fresh observation contains conflicting owners.
    Ambiguous,
    /// A uniquely owned address, fenced for atomic enqueue validation.
    Unique {
        /// Genuine session owner.
        session: &'a S,
        /// Enqueue must compare this fence and recheck the lease.
        fence: Fence,
    },
}

/// Accepted topology state. Failed observations do not mutate this state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Directory<S> {
    current: Option<Snapshot<S>>,
    observing: Option<Fence>,
}

impl<S> Default for Directory<S> {
    fn default() -> Self {
        Self {
            current: None,
            observing: None,
        }
    }
}

impl<S> Directory<S> {
    /// Start an ordered observation before reading topology. A newer start
    /// fences delayed publishers without invalidating the accepted snapshot.
    pub fn begin_observation(&mut self, fence: Fence) -> bool {
        if self.observing.is_some_and(|previous| fence <= previous) {
            return false;
        }
        self.observing = Some(fence);
        true
    }

    /// Accepts a complete observation only if it is newer and already fresh.
    /// Replays cannot renew a lease; callers must allocate fences at the relay.
    pub fn publish(&mut self, snapshot: Snapshot<S>, now: u64) -> bool {
        if self.observing != Some(snapshot.fence)
            || snapshot.expires_at <= now
            || self
                .current
                .as_ref()
                .is_some_and(|old| snapshot.fence <= old.fence)
        {
            return false;
        }
        self.current = Some(snapshot);
        true
    }

    /// Resolves solely from the accepted directory state.
    pub fn resolve(&self, address: &str, now: u64) -> Resolution<'_, S> {
        let Some(snapshot) = &self.current else {
            return Resolution::Unknown;
        };
        if now >= snapshot.expires_at {
            return Resolution::Expired;
        }
        match snapshot.bindings.get(address) {
            None => Resolution::Absent,
            Some(Binding::Ambiguous) => Resolution::Ambiguous,
            Some(Binding::Unique(session)) => Resolution::Unique {
                session,
                fence: snapshot.fence,
            },
        }
    }

    /// The enqueue linearization guard: neither an old fence nor an expired
    /// lease authorizes routing, even if resolution previously succeeded.
    pub fn permits_enqueue(&self, address: &str, fence: Fence, now: u64) -> bool {
        matches!(self.resolve(address, now), Resolution::Unique { fence: current, .. } if current == fence)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(epoch: u64, revision: u64, owner: Option<Binding<u8>>) -> Snapshot<u8> {
        Snapshot {
            fence: Fence { epoch, revision },
            expires_at: 10,
            bindings: owner
                .into_iter()
                .map(|owner| ("host-c:QSL:plan".into(), owner))
                .collect(),
        }
    }

    #[test]
    fn expiry_and_replacement_fence_the_enqueue_race() {
        let mut directory = Directory::default();
        directory.begin_observation(Fence {
            epoch: 1,
            revision: 1,
        });
        assert!(directory.publish(snapshot(1, 1, Some(Binding::Unique(1))), 0));
        let old = Fence {
            epoch: 1,
            revision: 1,
        };
        assert!(directory.permits_enqueue("host-c:QSL:plan", old, 9));
        assert!(!directory.permits_enqueue("host-c:QSL:plan", old, 10));
        directory.begin_observation(Fence {
            epoch: 1,
            revision: 2,
        });
        assert!(directory.publish(snapshot(1, 2, Some(Binding::Unique(2))), 1));
        assert!(!directory.permits_enqueue("host-c:QSL:plan", old, 1));
        assert!(!directory.publish(snapshot(1, 1, Some(Binding::Unique(1))), 1));
    }

    #[test]
    fn empty_and_ambiguous_observations_never_authorize_enqueue() {
        let mut directory = Directory::default();
        directory.begin_observation(Fence {
            epoch: 1,
            revision: 1,
        });
        assert!(directory.publish(snapshot(1, 1, Some(Binding::Ambiguous)), 0));
        assert_eq!(
            directory.resolve("host-c:QSL:plan", 0),
            Resolution::Ambiguous
        );
        directory.begin_observation(Fence {
            epoch: 1,
            revision: 2,
        });
        assert!(directory.publish(snapshot(1, 2, None), 0));
        assert_eq!(directory.resolve("host-c:QSL:plan", 0), Resolution::Absent);
    }

    #[test]
    fn bounded_event_sequences_preserve_publication_and_enqueue_invariants() {
        // Exhaustively explore four-event sequences over competing epochs,
        // revisions, owners, closure, ambiguity, clock advance, and failed reads.
        fn explore(directory: Directory<u8>, now: u64, depth: u8) {
            if depth == 0 {
                return;
            }
            for event in 0..14 {
                let mut next = directory.clone();
                let next_now = if event == 12 { now + 5 } else { now };
                if event < 12 {
                    let epoch = u64::from(event / 6 + 1);
                    let revision = u64::from(event % 3 + 1);
                    let owner = match event % 4 {
                        0 => None,
                        1 => Some(Binding::Ambiguous),
                        n => Some(Binding::Unique(n)),
                    };
                    let candidate = snapshot(epoch, revision, owner);
                    next.begin_observation(candidate.fence);
                    let before = next.clone();
                    let accepted = next.publish(candidate.clone(), now);
                    if accepted {
                        assert_eq!(next.current.as_ref(), Some(&candidate));
                        assert!(candidate.expires_at > now);
                        assert!(
                            before
                                .current
                                .as_ref()
                                .is_none_or(|old| old.fence < candidate.fence)
                        );
                    } else {
                        assert_eq!(next, before);
                    }
                }
                // Event 13 is a failed/incomplete read: no publication.
                for epoch in 1..=2 {
                    for revision in 1..=3 {
                        let fence = Fence { epoch, revision };
                        if next.permits_enqueue("host-c:QSL:plan", fence, next_now) {
                            let current = next.current.as_ref().unwrap();
                            assert!(next_now < current.expires_at);
                            assert_eq!(current.fence, fence);
                            assert!(matches!(
                                current.bindings.get("host-c:QSL:plan"),
                                Some(Binding::Unique(_))
                            ));
                        }
                    }
                }
                explore(next, next_now, depth - 1);
            }
        }
        explore(Directory::default(), 0, 4);
    }
}
