// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Pure M16 registration authority (FR-1576). The pinned operating table selects
//! every move; source records establish guards and adapters commit exact effects.

#[cfg(any(test, feature = "test-support"))]
pub mod fixture;

use ix_trace_rs::implements;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub use crate::machine::AuthorityEvidence;

use crate::{
    Address, MachineName, PaneId, Registration, TabId, WorkspaceId,
    machine::{
        self, Actor, ClockEvidence, ClockPurpose, Deadline, DurationPolicy, EvidenceRef,
        GenerationRef, IdentityRef, OperatingTable, RegistrationBindingRef, RegistrationStatus,
        Rejection, RejectionCode, Truth,
    },
};

/// Closed input vocabulary of the normalized M16 operating table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Original E112 delivery.
    RegistrationRequested,
    /// Separately authorized resolution of an original unresolved admission.
    PolicyResolved,
    /// E113 exact verification evidence.
    RegistrationVerified,
    /// Original verification clock elapsed.
    VerificationDeadlineElapsed,
    /// E114 current heartbeat.
    RegistrationRenewed,
    /// M26 current native start.
    NativeSessionStarted,
    /// E133 current topology failure.
    DirectoryRefreshFailed,
    /// E363 current publication expiry.
    PublicationDeadlineElapsed,
    /// E115 original registration lease elapsed.
    RegistrationDeadlineElapsed,
    /// E131 observed same-session relocation.
    DirectoryPublished,
    /// E117 verified same-session relocation.
    RegistrationRelinked,
    /// Original relink clock elapsed.
    RelinkDeadlineElapsed,
    /// E118 exact operator claim/reclaim.
    RegistrationClaimed,
    /// E116 independently verified successor.
    RegistrationReplaced,
    /// Current unique native replacement observation, before successor admission.
    ReplacementObserved,
    /// Exact operator-authorized cancellation of a held replacement.
    ReplacementCancelled,
    /// Original displaced wait elapsed.
    DisplacedDeadlineElapsed,
    /// E119 provider/lane retirement.
    RegistrationRetired,
    /// M26 exact native end.
    NativeSessionEnded,
    /// Retention's final custody recheck.
    PruneRequested,
}

/// Immutable E112 business payload; transport identity and timestamps are absent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BusinessRequest {
    /// Genuine original SessionStart/launch request reference.
    pub original: IdentityRef,
    /// Exact M16 authority scope.
    pub scope: IdentityRef,
    /// Original requested lane.
    pub address: Address,
    /// M26-issued native subject and generation.
    pub native: GenerationRef,
    /// Session-declared canonical home, verified separately before binding.
    pub declared_home: String,
    /// Original genuine start or authorized launch grant.
    pub correlation: IdentityRef,
    /// Original request's topology observation; later observations do not replace it.
    pub topology: IdentityRef,
}

/// Immutable event envelope plus its typed optional payloads. Validation refuses
/// payloads that do not belong to the declared input kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    /// Issuer-qualified transport event identity.
    pub identity: IdentityRef,
    /// Exact registration subject.
    pub subject: IdentityRef,
    /// Expected owning binding revision at reservation.
    pub expected_revision: u64,
    /// Exact compiled model binding.
    pub model_revision: String,
    /// Closed local input kind.
    pub kind: Kind,
    /// Claimed role; authority is independently established by evidence.
    pub actor: Actor,
    /// Exact authenticated producer instance.
    pub actor_identity: IdentityRef,
    /// Native generation named by this event, including known stale evidence.
    pub native: GenerationRef,
    /// E112 or authorized policy resolution's immutable request.
    pub request: Option<BusinessRequest>,
    /// Exact original deadline for a clock input.
    pub deadline: Option<IdentityRef>,
    /// Separately recorded policy/evidence resolution authority.
    pub resolution: Option<IdentityRef>,
    /// Original immutable replacement business intent, never an event-ID alias.
    pub replacement: Option<ReplacementRequest>,
}

impl Event {
    /// Compare the complete typed envelope representation. Business address
    /// equality is case insensitive; transport identity still rejects changed
    /// label bytes under the same event ID. The wire adapter additionally keeps
    /// its original encoded envelope at admission.
    pub fn same_envelope(&self, other: &Self) -> Result<bool, Rejection> {
        let encode = |event: &Self| {
            serde_json::to_vec(event)
                .map_err(|error| Rejection::new(RejectionCode::InvalidInput, &error.to_string()))
        };
        Ok(encode(self)? == encode(other)?)
    }
}

/// Stable disposition kept with the original business request and event ledger.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Disposition {
    /// Original input identity, preserved across transport retries.
    pub event: IdentityRef,
    /// Selected source row.
    pub source: String,
    /// Selected normalized row variant.
    pub variant: String,
    /// Lifecycle outcome of that original decision.
    pub status: RegistrationStatus,
    /// Exact owning binding revision produced or preserved by this decision.
    pub revision: u64,
    /// Original effect identities; these are never redispatched by a replay.
    pub effects: Vec<IdentityRef>,
    /// Original outbox identities; these are never regenerated by a replay.
    pub emissions: Vec<IdentityRef>,
}

/// One original business admission, including explicitly unresolved admissions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BusinessRequestRecord {
    /// Immutable equality payload and business key.
    pub request: BusinessRequest,
    /// Original authenticated envelope.
    pub original_event: Box<Event>,
    /// Accepted original disposition, if admission committed.
    pub disposition: Option<Disposition>,
    /// Original held diagnostic, if policy/evidence prevented Pending.
    pub unresolved: Option<Rejection>,
    /// Producing Pending revision, absent for unresolved admission.
    pub admission_revision: Option<u64>,
    /// Actual accepted Pending-producing input, distinct from an earlier refusal.
    pub pending_event: Option<IdentityRef>,
}

/// Bounded pointer to the one existing canonical business admission.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdmissionRef {
    /// Immutable business original.
    pub original: IdentityRef,
    /// Original authenticated input, including an unresolved admission.
    pub event: IdentityRef,
    /// Actual accepted Pending producer when separately resolved/admitted.
    pub pending_event: Option<IdentityRef>,
    /// Actual Pending revision, absent before admission.
    pub pending_revision: Option<u64>,
}

impl BusinessRequestRecord {
    /// Exact bounded reference used by the current owning state.
    pub fn reference(&self) -> AdmissionRef {
        AdmissionRef {
            original: self.request.original.clone(),
            event: self.original_event.identity.clone(),
            pending_event: self.pending_event.clone(),
            pending_revision: self.admission_revision,
        }
    }
}

/// Exact accepted event and its original result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordedEvent {
    /// Exact bytes represented by the shared typed envelope.
    pub event: Box<Event>,
    /// Original result, independent of subsequent lifecycle movement.
    pub disposition: Disposition,
}

/// Exact readback from the canonical original-event ledger.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum OriginalLookup {
    /// No qualified readback was supplied.
    #[default]
    Unknown,
    /// Absence of this exact event and subject was included in the owning CAS.
    Absent {
        /// Exact input identity whose ledger key was read.
        event: IdentityRef,
        /// Exact owning subject.
        subject: IdentityRef,
    },
    /// Exact immutable accepted envelope and original disposition.
    Present(Box<RecordedEvent>),
    /// Exact immutable refused envelope and diagnostic from the same ledger.
    Rejected {
        /// Original normalized input whose exact refusal was committed.
        event: Box<Event>,
        /// Original typed refusal, never upgraded by later evidence/policy.
        rejection: Rejection,
    },
}

/// Exact immutable replacement-business phase read at the owning cut.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum ReplacementOriginalLookup {
    /// No qualified phase-key readback.
    #[default]
    Unknown,
    /// This exact intent/kind/actor has no canonical original yet.
    Absent {
        /// Stable original business intent.
        intent: IdentityRef,
        /// Closed normalized input kind.
        kind: Kind,
        /// Authenticated role defining the phase.
        actor: Actor,
    },
    /// Exact immutable original for this phase.
    Present(Box<RecordedEvent>),
}

/// Fixed current non-registration clock slots; originals remain in receipts.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegistrationClocks {
    /// Current original P17, if still active.
    pub verification: Option<Deadline>,
    /// Current original relink deadline, if still active.
    pub relink: Option<Deadline>,
    /// Current original stale age, if still active.
    pub stale: Option<Deadline>,
}

/// Immutable registration snapshot loaded by an adapter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    /// Shared authoritative status, address, queue, native identity and revision.
    pub binding: RegistrationBindingRef,
    /// Exact reference to the canonical original business admission.
    pub admission: Option<AdmissionRef>,
    /// Fixed current clocks, excluding binding.lease and the separate displaced wait.
    pub clocks: RegistrationClocks,
    /// Exact current generation fence, if any.
    pub fence: Option<IdentityRef>,
    /// Last qualified process/thread/home binding; never a path-only assertion.
    pub home: Option<HomeEvidence>,
    /// Original held/completed replacement, projected from the M16 intent ledger.
    pub replacement: Option<ReplacementIntent>,
    /// Sole committed physical location, bound by the qualified topology owner.
    pub pane: Option<PaneLocator>,
}

impl State {
    /// Current owning clocks only, never accumulated creation/closure history.
    pub fn deadlines(&self) -> impl Iterator<Item = &Deadline> {
        self.clocks
            .verification
            .iter()
            .chain(self.clocks.relink.iter())
            .chain(self.clocks.stale.iter())
            .chain(self.binding.lease.iter())
    }

    /// Current exact clock for a purpose owned by this state.
    pub fn deadline(&self, purpose: ClockPurpose) -> Option<&Deadline> {
        self.deadlines()
            .find(|deadline| deadline.purpose == purpose && deadline.ended_by.is_none())
    }
}

/// Source-issued physical coordinates, independent of labels and observation time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaneLocator {
    /// Owning Herdr host.
    pub machine: MachineName,
    /// Source-issued workspace identity.
    pub workspace: WorkspaceId,
    /// Source-issued tab identity.
    pub tab: TabId,
    /// Source-issued pane identity.
    pub pane: PaneId,
}

/// Attributable current topology location tied to the exact committed old cut.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaneLocationEvidence {
    /// Topology-owner reference to this subject, revision and generation.
    pub reference: EvidenceRef,
    /// Independently issued native generation.
    pub native: GenerationRef,
    /// Native process associated by the topology owner.
    pub process: IdentityRef,
    /// Native thread associated by the topology owner.
    pub thread: IdentityRef,
    /// Exact previously committed coordinate, absent only before initial binding.
    pub previous: Option<PaneLocator>,
    /// Current independently qualified topology coordinate.
    pub current: PaneLocator,
}

/// Extract an observation candidate, without qualifying native or location authority.
/// Partial or inconsistent pane associations never become a known absent location.
#[implements("FR-1576-AC-4", "FR-043-AC-4")]
pub fn pane_projection(metadata: &Registration) -> Result<Option<PaneLocator>, Rejection> {
    match (
        &metadata.herdr_pane,
        metadata
            .place
            .as_ref()
            .and_then(|place| place.herdr_ids.as_ref()),
    ) {
        (None, None) => Ok(None),
        (Some(pane), Some(ids))
            if *pane == ids.pane && metadata.session_id.as_ref() == Some(&ids.session_id) =>
        {
            Ok(Some(PaneLocator {
                machine: metadata.machine.clone(),
                workspace: ids.workspace.clone(),
                tab: ids.tab.clone(),
                pane: pane.clone(),
            }))
        }
        _ => Err(Rejection::new(
            RejectionCode::EvidenceUnknown,
            "partial or inconsistent pane projection",
        )),
    }
}

/// Compare only canonical address and physical coordinates of two candidates.
/// This supplies no native presence, heartbeat, generation or topology authority.
#[implements("FR-1576-AC-4", "FR-043-AC-4")]
pub fn same_location_projection(
    left: &Registration,
    right: &Registration,
) -> Result<bool, Rejection> {
    let (Some(left_address), Some(right_address)) = (left.full_address(), right.full_address())
    else {
        return Err(Rejection::new(
            RejectionCode::EvidenceUnknown,
            "location address unavailable",
        ));
    };
    Ok(left_address == right_address && pane_projection(left)? == pane_projection(right)?)
}

impl State {
    /// Read-only projection consumed by M15 and atomic enqueue checks.
    pub fn binding_ref(&self) -> &RegistrationBindingRef {
        &self.binding
    }
}

/// Genuine native origin and original request correlation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartEvidence {
    /// Native owner or M25 launch-grant observation.
    pub reference: EvidenceRef,
    /// Original business payload authenticated by the source.
    pub request: BusinessRequest,
    /// Exact native process identity.
    pub process: IdentityRef,
    /// Exact native thread/session identity.
    pub thread: IdentityRef,
}

/// M26 current generation and explicitly superseded generations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeEvidence {
    /// M26 owner observation at the current decision cut.
    pub reference: EvidenceRef,
    /// Current M26-issued generation.
    pub current: GenerationRef,
    /// Generations M26 has positively declared superseded.
    pub superseded: Vec<GenerationRef>,
    /// Exact current process identity.
    pub process: IdentityRef,
    /// Exact current thread identity.
    pub thread: IdentityRef,
    /// Original exact end observation, when the native owner reports ended.
    pub ended: Option<IdentityRef>,
}

/// Completeness of a topology observation, never inferred from one matching pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Coverage {
    /// All relevant local holders were read successfully.
    Complete,
    /// A known partial read cannot establish a unique holder.
    Partial,
}

/// One holder in an attributable complete topology cut.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Holder {
    /// Exact native identity and generation.
    pub native: GenerationRef,
    /// Native process bound to this location.
    pub process: IdentityRef,
    /// Native thread bound to this location.
    pub thread: IdentityRef,
    /// Observed lane address.
    pub address: Address,
}

/// Watcher-owned topology proof.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TopologyEvidence {
    /// Exact topology source/current cut.
    pub reference: EvidenceRef,
    /// Complete or known partial coverage.
    pub coverage: Coverage,
    /// All relevant holders; cardinality is evaluated by the reducer.
    pub holders: Vec<Holder>,
}

/// Platform-qualified process/thread/home proof.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeEvidence {
    /// Exact approved verifier observation.
    pub reference: EvidenceRef,
    /// Approved D-049 platform qualification, not mere path existence.
    pub qualification: IdentityRef,
    /// Exact process identity checked by the verifier.
    pub process: IdentityRef,
    /// Exact thread identity checked by the verifier.
    pub thread: IdentityRef,
    /// Session's declared home.
    pub declared: String,
    /// Trusted canonical home bound to that process and thread.
    pub canonical: String,
}

/// Current heartbeat binds the actual input, subject and native generation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeartbeatEvidence {
    /// Current heartbeat observation.
    pub reference: EvidenceRef,
    /// Exact heartbeat/native-start input.
    pub event: IdentityRef,
}

/// Host's exact current loss observation, independent of watcher health.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TopologyLossEvidence {
    /// Watcher/publication clock's current failure observation.
    pub reference: EvidenceRef,
    /// Exact input that reported the loss.
    pub event: IdentityRef,
}

/// Authenticated operator decision about this exact registration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimEvidence {
    /// Exact operator decision and current cut.
    pub reference: EvidenceRef,
    /// Operator who issued the input.
    pub operator: IdentityRef,
    /// Exact native generation receiving the claim.
    pub claimant: GenerationRef,
}

/// Independently current successor proof; an address/name alone is insufficient.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SuccessorEvidence {
    /// Registration owner's observation of the successor at this cut.
    pub reference: EvidenceRef,
    /// Independently current Live successor.
    pub binding: RegistrationBindingRef,
}

/// Committed old-generation fence acknowledged before replacement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FenceEvidence {
    /// Exact owning registration's fence receipt.
    pub reference: EvidenceRef,
    /// Immutable admitted fence identity.
    pub fence: IdentityRef,
}

/// Positive retirement sources; an outage cannot deserialize as retirement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RetirementReason {
    /// Native owner confirms exact provider identity is gone.
    ProviderGone {
        /// Exact gone provider observation.
        observation: IdentityRef,
    },
    /// Exact native end and M09 retired lane agree.
    EndedAndLaneRetired {
        /// Native owner's end observation.
        end: IdentityRef,
        /// M09's current lane retirement receipt.
        lane_retirement: Box<EvidenceRef>,
    },
}

/// Attributable provider/lane retirement proof.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetirementEvidence {
    /// Exact native provider observation.
    pub reference: EvidenceRef,
    /// Qualified positive retirement cause.
    pub reason: RetirementReason,
}

/// Complete M22 custody cut with every retained obligation represented.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustodyEvidence {
    /// M22's current final-disposition observation.
    pub reference: EvidenceRef,
    /// Queue items still held.
    pub queued: u64,
    /// Existing attempt claims still held.
    pub in_flight: u64,
    /// Managed-work rows still held.
    pub managed: u64,
    /// Fleet rows still held.
    pub fleet: u64,
    /// Native operations still held, including uncertain outcomes.
    pub native_operations: u64,
    /// Wake leases still held.
    pub wakes: u64,
    /// Final owner acknowledgement; empty counts without it remain unknown.
    pub final_acknowledgement: Option<IdentityRef>,
}

/// Explicit current absence of a successor, from the registration owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SuccessorAbsenceEvidence {
    /// Complete current address-index observation.
    pub reference: EvidenceRef,
    /// All current successors observed at this cut.
    pub successors: Vec<RegistrationBindingRef>,
}

/// Complete current address index used by an atomic Live admission.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddressIndexEvidence {
    /// Registration owner's complete current index cut.
    pub reference: EvidenceRef,
    /// Exact address whose Live ownership the adapter must compare atomically.
    pub address: Address,
    /// Every current Live holder, including this registration when already Live.
    pub live: Vec<RegistrationBindingRef>,
    /// Exact reservation which prevents another candidate taking an empty index.
    pub hold: Option<ReplacementAdmissionHold>,
    /// Durable generation-scoped revocations, retained after releasing a hold.
    pub revoked: Vec<GenerationRef>,
}

/// Immutable original replacement payload. A changed event ID changes none of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplacementRequest {
    /// Stable original native observation or operator intent identity.
    pub identity: IdentityRef,
    /// Original attributable observation/decision, independent of transport ID.
    pub cause: IdentityRef,
    /// Exact original binding, including source revision and native generation.
    pub old: RegistrationBindingRef,
    /// Independently observed intended candidate; never a synthesized Live record.
    pub successor: RegistrationBindingRef,
}

/// M16 operation phase; this is not another registration lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplacementPhase {
    /// Old holder fenced; only the original candidate can be admitted.
    Held,
    /// Actual candidate Live admission committed against the original token.
    Admitted,
    /// Candidate capability revoked; old holder still requires revalidation.
    CancelAuthorized,
    /// Original holder revalidated after produced cancellation.
    Cancelled,
    /// Actual successor observed Live and final replacement committed.
    Completed,
    /// T19 closed the exact admission obligation for retirement.
    Finalized,
}

/// One original intent and its durable operation receipts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplacementIntent {
    /// Immutable business payload.
    pub request: ReplacementRequest,
    /// Intent-ledger revision, compared independently of binding revision.
    pub revision: u64,
    /// Exact old-generation fence created by its producing transition.
    pub fence: IdentityRef,
    /// Exact single-use admission capability for the intended candidate.
    pub token: IdentityRef,
    /// Current committed phase.
    pub phase: ReplacementPhase,
    /// Original fence/admission disposition, retained across business retries.
    pub disposition: Option<Disposition>,
    /// Produced operator cancellation receipt, never inferred from absence.
    pub cancellation: Option<IdentityRef>,
    /// Producing completion/finalization/cancellation-completion receipt.
    pub finality: Option<IdentityRef>,
}

/// Address reservation owned by the same M16 commit as its original intent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplacementAdmissionHold {
    /// Current complete original intent and exact token/fence.
    pub intent: ReplacementIntent,
    /// Exact old record at the current owner cut.
    pub old: RegistrationBindingRef,
    /// Current old-generation fence; a label cannot substitute for it.
    pub old_fence: IdentityRef,
}

/// Complete current registration-owner read of related replacement obligations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplacementReadback {
    /// Exact current old/candidate/index/intent cut bound to this decision.
    pub reference: EvidenceRef,
    /// All related original intents; empty is meaningful only in this complete read.
    pub intents: Vec<ReplacementIntent>,
    /// Exact old binding at this cut, when an intent exists.
    pub old: Option<RegistrationBindingRef>,
    /// Current old-generation fence, when an intent exists.
    pub old_fence: Option<IdentityRef>,
    /// Actual current candidate binding; absence is an explicit owner read.
    pub candidate: Option<RegistrationBindingRef>,
    /// Pending original admissions that still refer to this binding/generation.
    pub pending: Vec<GenerationRef>,
}

/// Independent execution-owner and unique-topology proof for a proposed successor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplacementObservationEvidence {
    /// Registration owner's current exact original/candidate cut.
    pub reference: EvidenceRef,
    /// Immutable original business intent being qualified.
    pub request: ReplacementRequest,
    /// M26-issued candidate generation and native process/thread identity.
    pub native: NativeEvidence,
    /// Complete current unique topology for that exact candidate generation.
    pub topology: TopologyEvidence,
}

/// Operator decision produced before candidate token revocation and old reclaim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplacementCancellationEvidence {
    /// Current exact operator decision about the original intent.
    pub reference: EvidenceRef,
    /// Exact original intent being cancelled.
    pub intent: IdentityRef,
    /// Exact token to revoke at the same CAS as this cancellation.
    pub token: IdentityRef,
}

/// Authorized resolution of a held original request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResolutionEvidence {
    /// Exact policy owner's separately recorded decision.
    pub reference: EvidenceRef,
    /// Original unresolved business request being resumed.
    pub original: IdentityRef,
}

/// M16's CAS-persisted original displaced wait, created from exact native end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DisplacedWaitEvidence {
    /// Current readback of the owning observation/deadline ledger.
    pub reference: EvidenceRef,
    /// Exact original native-end observation.
    pub end: IdentityRef,
    /// Original separate displaced clock, never restarted by readback.
    pub deadline: Deadline,
}

/// Immutable input records. Absence means unknown, never a false guard bit.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    /// Exact accepted original or proven absent input key in the current CAS.
    pub original: OriginalLookup,
    /// Matching canonical original business admission, never another State.
    pub admission: Option<BusinessRequestRecord>,
    /// Exact current clock producers, at most five and no embedded old State.
    pub producers: Vec<RecordedEvent>,
    /// Matching replacement kind/actor phase original from the canonical ledger.
    pub replacement_original: ReplacementOriginalLookup,
    /// Verified producer authority.
    pub authority: Option<AuthorityEvidence>,
    /// Genuine native start/launch correlation.
    pub start: Option<StartEvidence>,
    /// Current execution-owner generation/process/thread evidence.
    pub native: Option<NativeEvidence>,
    /// Complete relevant watcher topology.
    pub topology: Option<TopologyEvidence>,
    /// Independently qualified current pane and exact committed old location.
    pub pane: Option<PaneLocationEvidence>,
    /// Qualified canonical-home proof.
    pub home: Option<HomeEvidence>,
    /// Exact current heartbeat.
    pub heartbeat: Option<HeartbeatEvidence>,
    /// Exact current host failure.
    pub topology_loss: Option<TopologyLossEvidence>,
    /// Operator decision.
    pub claim: Option<ClaimEvidence>,
    /// Independently verified replacement.
    pub successor: Option<SuccessorEvidence>,
    /// Current committed old-generation fence.
    pub fence: Option<FenceEvidence>,
    /// Positive provider/lane retirement.
    pub retirement: Option<RetirementEvidence>,
    /// Complete custody cut.
    pub custody: Option<CustodyEvidence>,
    /// Positive complete no-successor observation.
    pub successor_absence: Option<SuccessorAbsenceEvidence>,
    /// Separate authorization to resume an original unresolved admission.
    pub resolution: Option<ResolutionEvidence>,
    /// Complete current address index for Live admission.
    pub address_index: Option<AddressIndexEvidence>,
    /// Exact separately persisted displaced-end wait.
    pub displaced_wait: Option<DisplacedWaitEvidence>,
    /// Attributable durable time; never host wall clock.
    pub clock: Option<ClockEvidence>,
    /// Complete M16-owned current related-intent cut, including proof of none.
    pub replacement: Option<ReplacementReadback>,
    /// Independently authorized current proposed successor observation.
    pub replacement_observation: Option<ReplacementObservationEvidence>,
    /// Actual authenticated operator cancellation decision.
    pub replacement_cancellation: Option<ReplacementCancellationEvidence>,
}

/// Exact role owner configured and qualified by the hosting adapter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleOwner {
    /// Role this owner may authenticate.
    pub role: Actor,
    /// Exact issuing authority; evidence issuer must equal this identity's ID.
    pub identity: IdentityRef,
}

/// Approved policies and external bindings. None never acquires a default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    /// Exact model revision approved for this input.
    pub model_revision: String,
    /// Exact M16 scope.
    pub scope: IdentityRef,
    /// Qualified role authentication owners.
    pub roles: Vec<RoleOwner>,
    /// Execution generation/process authority.
    pub native_owner: Option<IdentityRef>,
    /// Genuine native start authority.
    pub start_owner: Option<IdentityRef>,
    /// M25 authorized-launch authority.
    pub launcher_owner: Option<IdentityRef>,
    /// Local complete topology authority.
    pub topology_owner: Option<IdentityRef>,
    /// Qualified home-proof authority.
    pub home_owner: Option<IdentityRef>,
    /// Approved platform/home qualification identities.
    pub home_qualifications: Vec<IdentityRef>,
    /// M16 address index/fence authority.
    pub registration_owner: Option<IdentityRef>,
    /// Exact operator-decision authority.
    pub operator_owner: Option<IdentityRef>,
    /// Complete custody/final acknowledgement authority.
    pub custody_owner: Option<IdentityRef>,
    /// M09 lane-retirement authority.
    pub lane_owner: Option<IdentityRef>,
    /// Durable clock authority and domain.
    pub clock_authority: Option<IdentityRef>,
    /// Exact durable domain approved for clock-producing commits.
    pub clock_domain: Option<String>,
    /// Authority that approves each actual duration policy.
    pub policy_owner: Option<IdentityRef>,
    /// Approved original verification duration.
    pub verification: Option<DurationPolicy>,
    /// Approved original relink duration.
    pub relink: Option<DurationPolicy>,
    /// Approved registration heartbeat lease.
    pub heartbeat: Option<DurationPolicy>,
    /// Approved retention interval, measured from entering Stale.
    pub stale: Option<DurationPolicy>,
    /// Separately approved displaced wait policy.
    pub displaced: Option<DurationPolicy>,
}

/// Closed table guard vocabulary; callers cannot supply its truth values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Guard {
    /// Exact authenticated actor/scope/current cut.
    ActorAuthorized,
    /// Genuine original native start or authorized launch.
    GenuineStart,
    /// Exact request native/address identity.
    ExactIdentity,
    /// M26 current generation equals event and record.
    CurrentGeneration,
    /// Unused business key or authorized original resolution.
    NewRequest,
    /// Approved P17 and current durable clock.
    VerificationPolicy,
    /// Positively invalid genuine request.
    RequestInvalid,
    /// Exactly one current native topology holder.
    TopologyVerified,
    /// Qualified native process/thread/home proof.
    HomeVerified,
    /// Exact original active T01 verification clock.
    VerificationDeadlineCurrent,
    /// Exact original deadline elapsed.
    DeadlineElapsed,
    /// Heartbeat binds this input/current generation.
    HeartbeatCurrent,
    /// Approved P15 and current durable clock.
    HeartbeatPolicy,
    /// Exact current topology-loss event.
    TopologyLossCurrent,
    /// Exact current original P15 lease.
    RegistrationDeadlineCurrent,
    /// Same native session and generation.
    SameSession,
    /// Unique same-session holder at a different location.
    SameSessionMoved,
    /// Approved relink P17 and current durable clock.
    RelinkPolicy,
    /// Exact original active relink deadline.
    RelinkDeadlineCurrent,
    /// Exact authenticated operator decision.
    ClaimAuthorized,
    /// Claim names a different native subject/generation.
    ClaimOtherSession,
    /// Independently verified Live successor.
    SuccessorVerified,
    /// Current old-generation fence receipt.
    PriorFenced,
    /// Positive M26 native end.
    NativeEndVerified,
    /// Exact separately approved displaced deadline.
    DisplacedDeadlineCurrent,
    /// Complete current successor absence.
    NoSuccessor,
    /// Qualified provider/lane retirement.
    RetirementVerified,
    /// Exact approved Stale-age deadline elapsed.
    StaleAgeElapsed,
    /// Complete current final custody settlement.
    CustodyAccounted,
    /// Exact original business key, correlation and payload.
    SameBusinessRequest,
    /// M26 positively establishes this generation is old.
    OldGeneration,
    /// Complete current sole-Live index permits this exact candidate/reservation.
    LiveAdmissionAvailable,
    /// No active original replacement/fence affects ordinary revalidation.
    UnfencedRegistration,
    /// T14's exact intended candidate has independent native/unique-topology proof.
    ClaimSuccessorQualified,
    /// Exact current original intent, old fence and actual successor admission.
    ReplacementIntentCurrent,
    /// Current authorized unique successor observation and original old revision.
    ReplacementObservationVerified,
    /// Complete current read establishes no competing intent or address hold.
    NoActiveReplacement,
    /// Produced operator decision can fence the exact non-Live candidate token.
    ReplacementCancellationVerified,
    /// Current produced cancellation reserves admission for the original holder.
    ReplacementReclaimAuthorized,
    /// No obligation, actual admitted successor, or produced revoked-token cancellation.
    ReplacementRetirementFinality,
    /// Already-produced finality and no active hold or pending admission.
    ReplacementObligationsFinal,
}

/// Closed effects permitted by the owning table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectKind {
    /// Commit original business request and admission.
    PersistRequest,
    /// Commit original T01 verification clock with Pending.
    StartVerificationDeadline,
    /// Record invalid request without registration creation.
    RefuseRequest,
    /// Commit qualified native/address/home binding.
    BindRegistration,
    /// Cancel and retain original verification clock.
    CancelVerificationDeadline,
    /// Remove only the original pending request.
    RemoveRequest,
    /// Mark the exact original clock consumed.
    ConsumeDeadline,
    /// Atomically admit the sole current Live address holder.
    AdmitLive,
    /// Start/renew only this generation's approved P15.
    RenewRegistrationLease,
    /// Ask the owning watcher to republish.
    MarkPublicationDirty,
    /// Fence new delivery attempts; existing custody remains.
    HoldNewAttempts,
    /// Durably request M22 recovery of original open custody.
    RequestOpenCustodyRecovery,
    /// Start approved retention at this Stale entry.
    StartStaleAge,
    /// Start distinct approved same-session relink clock.
    StartRelinkDeadline,
    /// Move only the same session/generation/queue binding.
    UpdatePlace,
    /// Cancel and retain original relink clock.
    CancelRelinkDeadline,
    /// Commit old-generation fence before replacement delivery.
    FenceGeneration,
    /// Cancel all active clocks of the retired/replaced generation.
    CancelRegistrationDeadlines,
    /// Request exact successor custody; do not settle it.
    RequestSuccessorCustody,
    /// Remove only this generation's authorized fence.
    RemoveFence,
    /// Request exact retirement disposition from M22.
    RequestRetiredCustody,
    /// Delete only after atomic complete custody recheck.
    RemoveBinding,
    /// Record known outstanding custody refusal.
    RefuseCustody,
    /// Return original business disposition without replaying its effects.
    ReturnOriginalDisposition,
    /// Commit the original exact intended candidate reservation with the old fence.
    ReserveReplacementAdmission,
    /// Finish only the exact original replacement after actual successor Live.
    CompleteReplacementIntent,
    /// Revoke candidate token/generation, reserving the old holder's revalidation.
    CancelReplacementAdmission,
    /// Finish the produced cancellation at qualified original Live admission.
    FinishReplacementCancellation,
    /// Close the exact final admission obligation atomically with retirement.
    FinalizeReplacementAdmission,
}

/// Closed catalogue emissions permitted by M16.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmissionKind {
    /// E113 verification committed.
    RegistrationVerified,
    /// E120 request/binding pruned.
    RegistrationPruned,
    /// E115 exact registration expiry committed.
    RegistrationExpired,
    /// E117 same-session move committed.
    RegistrationRelinked,
    /// E118 operator claim/reclaim committed.
    RegistrationClaimed,
    /// E116 replacement committed.
    RegistrationReplaced,
    /// E119 retirement committed.
    RegistrationRetired,
}

/// Complete reserved effect payload. Its identity is stable for exact replay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Effect {
    /// Stable immutable intent identity.
    pub identity: IdentityRef,
    /// Sole operation authorized by selection.
    pub kind: EffectKind,
    /// Exact owning registration binding after the selected move.
    pub binding: RegistrationBindingRef,
    /// Original request reference, when admitted or held.
    pub original_request: Option<IdentityRef>,
    /// Exact created/cancelled/consumed clock, when applicable.
    pub deadline: Option<Deadline>,
    /// Exact prior fence or newly reserved fence identity.
    pub fence: Option<IdentityRef>,
    /// Independently verified successor for M22 custody requests.
    pub successor: Option<RegistrationBindingRef>,
    /// Exact source records/custody cut which admission must compare.
    pub evidence: Vec<EvidenceRef>,
    /// Exact M16 intent mutation selected by this effect, if any.
    pub replacement: Option<ReplacementIntent>,
}

/// Stable outbox item emitted only after the exact move commits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Emission {
    /// Stable original outbox identity.
    pub identity: IdentityRef,
    /// Catalogue fact kind.
    pub kind: EmissionKind,
    /// Original cause event.
    pub cause: IdentityRef,
    /// Exact committed binding/status/generation.
    pub binding: RegistrationBindingRef,
    /// Exact evidence references used by the move.
    pub evidence: Vec<EvidenceRef>,
}

/// Pure selected move; no field proves an external effect was executed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transition {
    /// Proposed next immutable owning snapshot.
    pub next: State,
    /// Original source row, or original replay disposition row.
    pub source: String,
    /// Exact normalized variant selected.
    pub variant: String,
    /// Exact permitted effects; adapters may not add operations.
    pub effects: Vec<Effect>,
    /// Exact stable committed outbox payloads.
    pub emissions: Vec<Emission>,
    /// Attributable records used by guard evaluation.
    pub evidence: Vec<EvidenceRef>,
    /// Original business admission/disposition, including held unknowns.
    pub original: Option<BusinessRequestRecord>,
    /// Exact original event result, including its original reserved intent IDs.
    pub disposition: Disposition,
    /// Exact-envelope replay returns original result without any new effects.
    pub replay: bool,
    /// Finite exact clock closures produced by this move, retained in its receipt.
    pub clock_changes: Vec<Deadline>,
}

/// Runtime reader of the one pinned normalized owning table.
pub type Table = OperatingTable<RegistrationStatus, Kind, Guard, EffectKind, EmissionKind>;

/// Decode the compiled operating table with closed vocabularies and pins.
pub fn operating_table() -> Result<Table, Rejection> {
    Table::try_from_json(
        include_str!("../../../spec/machines/m16-operating.json"),
        "M16",
    )
}

fn unknown(cause: &str, owner: &str) -> Truth {
    Truth::unknown(cause, owner)
}

fn check_reference(
    reference: &EvidenceRef,
    owner: Option<&IdentityRef>,
    state: &State,
    generation: bool,
) -> Truth {
    let Some(owner) = owner else {
        return unknown("authority_unbound", "external_owner");
    };
    if reference.identity.validate().is_err() || owner.validate().is_err() {
        return unknown("authority_identity_invalid", &owner.id);
    }
    if reference.identity.issuer != owner.id
        || reference.subject != state.binding.identity
        || reference.revision != state.binding.revision
    {
        return unknown("evidence_foreign_or_stale", &owner.id);
    }
    if generation && reference.generation.as_ref() != Some(&state.binding.native) {
        return unknown("evidence_generation_unverified", &owner.id);
    }
    Truth::True
}

fn and(left: Truth, right: impl FnOnce() -> Truth) -> Truth {
    match left {
        Truth::True => right(),
        Truth::False => Truth::False,
        Truth::Unknown(gap) => match right() {
            Truth::False => Truth::False,
            _ => Truth::Unknown(gap),
        },
    }
}

fn same_subject(left: &RegistrationBindingRef, right: &RegistrationBindingRef) -> bool {
    left.identity == right.identity
        && left.native == right.native
        && left.address == right.address
        && left.queue == right.queue
}

fn binding_reference(
    reference: &EvidenceRef,
    binding: &RegistrationBindingRef,
    owner: &IdentityRef,
) -> bool {
    reference.identity.validate().is_ok()
        && reference.identity.issuer == owner.id
        && reference.subject == binding.identity
        && reference.revision == binding.revision
        && reference.generation.as_ref() == Some(&binding.native)
}

fn intent_final(intent: &ReplacementIntent) -> bool {
    matches!(
        intent.phase,
        ReplacementPhase::Cancelled | ReplacementPhase::Completed | ReplacementPhase::Finalized
    ) && intent.finality.is_some()
}

struct Context<'a> {
    state: &'a State,
    event: &'a Event,
    evidence: &'a Evidence,
    policy: &'a Policy,
}

impl Context<'_> {
    fn authority(&self) -> Truth {
        let Some(proof) = &self.evidence.authority else {
            return unknown("actor_authority_missing", "role_owner");
        };
        let mut owners = self
            .policy
            .roles
            .iter()
            .filter(|owner| owner.role == self.event.actor);
        let Some(owner) = owners.next() else {
            return unknown("actor_owner_unbound", "role_owner");
        };
        if owners.next().is_some() {
            return unknown("actor_owner_ambiguous", "role_owner");
        }
        and(
            check_reference(&proof.reference, Some(&owner.identity), self.state, false),
            || {
                Truth::known(
                    proof.actor == self.event.actor_identity
                        && proof.role == self.event.actor
                        && proof.scope == self.policy.scope
                        && self.event.identity.issuer == proof.actor.id,
                )
            },
        )
    }

    fn native(&self, old: bool) -> Truth {
        let Some(proof) = &self.evidence.native else {
            return unknown("native_generation_missing", "M26");
        };
        and(
            check_reference(
                &proof.reference,
                self.policy.native_owner.as_ref(),
                self.state,
                false,
            ),
            || {
                let Some(owner) = &self.policy.native_owner else {
                    return unknown("native_owner_unbound", "M26");
                };
                if proof.current.generation.issuer != owner.id
                    || proof.current.subject.validate().is_err()
                    || proof.current.generation.validate().is_err()
                    || proof.reference.generation.as_ref() != Some(&proof.current)
                {
                    return unknown("native_generation_unqualified", "M26");
                }
                if old {
                    Truth::known(
                        proof.superseded.contains(&self.event.native)
                            && proof.current != self.event.native,
                    )
                } else {
                    Truth::known(
                        proof.current == self.event.native
                            && proof.current == self.state.binding.native,
                    )
                }
            },
        )
    }

    fn start(&self) -> Truth {
        let Some(request) = &self.event.request else {
            return Truth::False;
        };
        let Some(proof) = &self.evidence.start else {
            return unknown("genuine_start_missing", "M25_M26");
        };
        let owner = match self.event.actor {
            Actor::NativeHook => self.policy.start_owner.as_ref(),
            Actor::Launcher => self.policy.launcher_owner.as_ref(),
            _ => return Truth::False,
        };
        and(
            check_reference(&proof.reference, owner, self.state, true),
            || {
                if proof.process.validate().is_err() || proof.thread.validate().is_err() {
                    return unknown("native_process_thread_missing", "M26");
                }
                and(self.native(false), || {
                    Truth::known(
                        &proof.request == request
                            && self.evidence.native.as_ref().is_some_and(|native| {
                                native.process == proof.process && native.thread == proof.thread
                            }),
                    )
                })
            },
        )
    }

    fn exact_identity(&self) -> Truth {
        let Some(request) = &self.event.request else {
            return Truth::False;
        };
        Truth::known(
            request.scope == self.policy.scope
                && request.native == self.event.native
                && request.native == self.state.binding.native
                && request.address == self.state.binding.address
                && !request.declared_home.is_empty()
                && request.declared_home.starts_with('/')
                && !request.declared_home.chars().any(char::is_control),
        )
    }

    fn new_request(&self) -> Truth {
        match &self.evidence.admission {
            None => Truth::known(self.event.kind == Kind::RegistrationRequested),
            Some(original)
                if original.disposition.is_none()
                    && original.unresolved.is_some()
                    && self.event.kind == Kind::PolicyResolved =>
            {
                let Some(proof) = &self.evidence.resolution else {
                    return unknown("policy_resolution_missing", "policy_owner");
                };
                and(
                    check_reference(
                        &proof.reference,
                        self.policy.policy_owner.as_ref(),
                        self.state,
                        true,
                    ),
                    || {
                        Truth::known(
                            self.event.request.as_ref() == Some(&original.request)
                                && self.event.resolution.as_ref()
                                    == Some(&proof.reference.identity)
                                && proof.original == original.request.original,
                        )
                    },
                )
            }
            Some(_) => Truth::False,
        }
    }

    fn duration(&self, policy: Option<&DurationPolicy>) -> Truth {
        let (Some(duration), Some(owner), Some(clock), Some(clock_owner), Some(domain)) = (
            policy,
            &self.policy.policy_owner,
            &self.evidence.clock,
            &self.policy.clock_authority,
            &self.policy.clock_domain,
        ) else {
            return unknown("clock_policy_unavailable", "D-048_P16");
        };
        if duration.identity.validate().is_err()
            || duration.approval.validate().is_err()
            || duration.approval.issuer != owner.id
            || duration.model_revision != machine::SPEC_REVISION
            || duration.duration_ms == 0
            || i64::try_from(duration.duration_ms).is_err()
            || clock
                .now_ms
                .checked_add(i64::try_from(duration.duration_ms).unwrap_or(i64::MAX))
                .is_none()
            || clock.authority != *clock_owner
            || clock.domain != *domain
            || domain.is_empty()
        {
            return unknown("clock_policy_unqualified", &owner.id);
        }
        Truth::True
    }

    fn topology(&self, moved: bool) -> Truth {
        let (Some(topology), Some(native)) = (&self.evidence.topology, &self.evidence.native)
        else {
            return unknown("topology_native_missing", "watcher_M26");
        };
        and(
            check_reference(
                &topology.reference,
                self.policy.topology_owner.as_ref(),
                self.state,
                true,
            ),
            || {
                if topology.coverage != Coverage::Complete {
                    return unknown("topology_incomplete", "watcher");
                }
                and(self.native(false), || {
                    let relevant: Vec<_> = topology
                        .holders
                        .iter()
                        .filter(|holder| {
                            holder.native == self.state.binding.native
                                || holder.address == self.state.binding.address
                        })
                        .collect();
                    let [holder] = relevant.as_slice() else {
                        return Truth::False;
                    };
                    and(
                        Truth::known(
                            holder.native == self.state.binding.native
                                && holder.process == native.process
                                && holder.thread == native.thread
                                && (moved
                                    || holder.address == self.state.binding.address
                                    || self.state.binding.status == RegistrationStatus::Relinking),
                        ),
                        || {
                            let location = self.pane_location(&holder.address);
                            and(location, || {
                                if !moved || holder.address != self.state.binding.address {
                                    return Truth::True;
                                }
                                match (&self.state.pane, &self.evidence.pane) {
                                    (Some(previous), Some(proof)) => {
                                        Truth::known(*previous != proof.current)
                                    }
                                    _ => unknown("pane_move_evidence_missing", "topology_owner"),
                                }
                            })
                        },
                    )
                })
            },
        )
    }

    fn pane_location(&self, address: &Address) -> Truth {
        let Some(proof) = &self.evidence.pane else {
            return if self.state.pane.is_some() {
                unknown("current_pane_evidence_missing", "topology_owner")
            } else {
                Truth::True
            };
        };
        and(
            check_reference(
                &proof.reference,
                self.policy.topology_owner.as_ref(),
                self.state,
                true,
            ),
            || {
                let Some(native) = &self.evidence.native else {
                    return unknown("pane_native_missing", "M26");
                };
                Truth::known(
                    proof.native == self.state.binding.native
                        && proof.process == native.process
                        && proof.thread == native.thread
                        && proof.previous == self.state.pane
                        && proof.current.machine.as_str() == address.server(),
                )
            },
        )
    }

    fn home(&self) -> Truth {
        let (Some(home), Some(native), Some(request)) = (
            &self.evidence.home,
            &self.evidence.native,
            &self.evidence.admission,
        ) else {
            return unknown("home_unverified", "D-049");
        };
        and(
            check_reference(
                &home.reference,
                self.policy.home_owner.as_ref(),
                self.state,
                true,
            ),
            || {
                if !self
                    .policy
                    .home_qualifications
                    .contains(&home.qualification)
                {
                    return unknown("home_platform_unqualified", "D-049");
                }
                Truth::known(
                    home.process == native.process
                        && home.thread == native.thread
                        && home.declared == request.request.declared_home
                        && home.canonical == home.declared,
                )
            },
        )
    }

    fn deadline(&self, purpose: ClockPurpose) -> Option<&Deadline> {
        if purpose == ClockPurpose::Displaced {
            return self
                .evidence
                .displaced_wait
                .as_ref()
                .map(|wait| &wait.deadline);
        }
        self.state.deadline(purpose)
    }

    fn deadline_current(&self, purpose: ClockPurpose) -> Truth {
        let Some(deadline) = self.deadline(purpose) else {
            return Truth::False;
        };
        if self.event.deadline.as_ref() != Some(&deadline.identity) {
            return Truth::False;
        }
        if purpose == ClockPurpose::Displaced {
            let Some(wait) = &self.evidence.displaced_wait else {
                return Truth::False;
            };
            let proof = check_reference(
                &wait.reference,
                self.policy.registration_owner.as_ref(),
                self.state,
                true,
            );
            if proof != Truth::True {
                return proof;
            }
            if deadline.purpose != ClockPurpose::Displaced
                || deadline.start_event != wait.end
                || self
                    .evidence
                    .native
                    .as_ref()
                    .and_then(|native| native.ended.as_ref())
                    != Some(&wait.end)
            {
                return Truth::False;
            }
        }
        let duration = i64::try_from(deadline.policy.duration_ms)
            .ok()
            .filter(|duration| *duration > 0);
        if deadline.subject != self.state.binding.identity
            || deadline.generation.as_ref() != Some(&self.state.binding.native)
            || deadline.policy.model_revision != machine::SPEC_REVISION
            || duration.and_then(|duration| deadline.started.now_ms.checked_add(duration))
                != Some(deadline.ends_at_ms)
        {
            return unknown("deadline_binding_unverified", "clock_owner");
        }
        if purpose == ClockPurpose::Registration
            && self.state.binding.lease.as_ref() != Some(deadline)
        {
            return Truth::False;
        }
        if matches!(purpose, ClockPurpose::Relink | ClockPurpose::Registration) {
            let producer = self
                .evidence
                .producers
                .iter()
                .find(|recorded| recorded.event.identity == deadline.start_event);
            let valid = producer.is_some_and(|recorded| match purpose {
                ClockPurpose::Relink => {
                    recorded.disposition.source == "M16-T11"
                        && recorded.disposition.revision == deadline.start_revision
                }
                ClockPurpose::Registration => {
                    matches!(
                        recorded.disposition.source.as_str(),
                        "M16-T05" | "M16-T06" | "M16-T08" | "M16-T10" | "M16-T12" | "M16-T16"
                    ) && recorded.disposition.revision == deadline.start_revision
                }
                _ => false,
            });
            if !valid {
                return unknown(
                    "original_clock_producer_unavailable",
                    "M16 canonical original ledger",
                );
            }
        }
        if purpose == ClockPurpose::Verification {
            let Some(request) = &self.evidence.admission else {
                return unknown("original_admission_unavailable", "M16 canonical admission");
            };
            if request.admission_revision != Some(deadline.start_revision)
                || request.pending_event.as_ref() != Some(&deadline.start_event)
                || request
                    .disposition
                    .as_ref()
                    .is_none_or(|result| result.source != "M16-T01")
            {
                return Truth::False;
            }
            if !self.evidence.producers.iter().any(|producer| {
                producer.event.identity == deadline.start_event
                    && producer.event.subject == self.state.binding.identity
                    && producer.event.native == self.state.binding.native
                    && producer.disposition.source == "M16-T01"
                    && producer.disposition.revision == deadline.start_revision
            }) {
                return unknown(
                    "pending_producer_unavailable",
                    "M16 canonical original ledger",
                );
            }
        }
        let Some(owner) = &self.policy.policy_owner else {
            return unknown("deadline_policy_owner_missing", "D-048");
        };
        if deadline.policy.approval.issuer != owner.id {
            return unknown("deadline_policy_unqualified", &owner.id);
        }
        Truth::True
    }

    fn elapsed(&self) -> Truth {
        let Some(reference) = &self.event.deadline else {
            return Truth::False;
        };
        let deadline = self
            .state
            .deadlines()
            .find(|deadline| &deadline.identity == reference)
            .or_else(|| {
                self.evidence
                    .displaced_wait
                    .as_ref()
                    .map(|wait| &wait.deadline)
                    .filter(|deadline| &deadline.identity == reference)
            });
        let Some(deadline) = deadline else {
            return Truth::False;
        };
        let Some(clock) = &self.evidence.clock else {
            return unknown("original_clock_unavailable", &deadline.started.authority.id);
        };
        deadline.elapsed(clock)
    }

    fn claim(&self) -> Truth {
        let Some(claim) = &self.evidence.claim else {
            return unknown("operator_claim_missing", "operator");
        };
        and(
            check_reference(
                &claim.reference,
                self.policy.operator_owner.as_ref(),
                self.state,
                true,
            ),
            || Truth::known(claim.operator == self.event.actor_identity),
        )
    }

    fn native_end(&self) -> Truth {
        let Some(native) = &self.evidence.native else {
            return unknown("native_end_missing", "M26");
        };
        and(self.native(false), || match &native.ended {
            Some(end) => Truth::known(
                end.validate().is_ok()
                    && self
                        .policy
                        .native_owner
                        .as_ref()
                        .is_some_and(|owner| end.issuer == owner.id),
            ),
            None => Truth::False,
        })
    }

    fn live_admission(&self, address: &Address) -> Truth {
        let Some(index) = &self.evidence.address_index else {
            return unknown("live_address_index_unreadable", "M16");
        };
        and(
            check_reference(
                &index.reference,
                self.policy.registration_owner.as_ref(),
                self.state,
                true,
            ),
            || {
                let base = Truth::known(
                    index.address == *address
                        && !index.revoked.contains(&self.state.binding.native)
                        && index.live.len() <= 1
                        && index.live.iter().all(|holder| {
                            holder.status == RegistrationStatus::Live
                                && holder.address == *address
                                && holder.identity == self.state.binding.identity
                                && holder.native == self.state.binding.native
                        }),
                );
                and(base, || match &index.hold {
                    None => self.no_related_active_intent(),
                    Some(hold) => and(self.hold_current(hold), || {
                        let original = &hold.intent.request;
                        let candidate = same_subject(&original.successor, &self.state.binding);
                        let reclaim = same_subject(&original.old, &self.state.binding)
                            && hold.intent.phase == ReplacementPhase::CancelAuthorized
                            && hold.intent.cancellation.is_some()
                            && index.revoked.contains(&original.successor.native);
                        Truth::known(
                            (candidate && hold.intent.phase == ReplacementPhase::Held) || reclaim,
                        )
                    }),
                })
            },
        )
    }

    fn replacement_cut(&self) -> Result<&ReplacementReadback, Truth> {
        let Some(cut) = &self.evidence.replacement else {
            return Err(unknown("replacement_obligations_unreadable", "M16"));
        };
        match check_reference(
            &cut.reference,
            self.policy.registration_owner.as_ref(),
            self.state,
            true,
        ) {
            Truth::True => Ok(cut),
            other => Err(other),
        }
    }

    fn no_related_active_intent(&self) -> Truth {
        let cut = match self.replacement_cut() {
            Ok(cut) => cut,
            Err(value) => return value,
        };
        Truth::known(cut.pending.is_empty() && cut.intents.iter().all(intent_final))
    }

    fn hold_current(&self, hold: &ReplacementAdmissionHold) -> Truth {
        let cut = match self.replacement_cut() {
            Ok(cut) => cut,
            Err(value) => return value,
        };
        Truth::known(
            cut.intents
                .iter()
                .filter(|intent| intent.request.identity == hold.intent.request.identity)
                .count()
                == 1
                && cut.intents.contains(&hold.intent)
                && cut.old.as_ref() == Some(&hold.old)
                && cut.old_fence.as_ref() == Some(&hold.old_fence)
                && hold.old_fence == hold.intent.fence
                && same_subject(&hold.old, &hold.intent.request.old)
                && hold.old.status != RegistrationStatus::Live
                && !intent_final(&hold.intent)
                && hold.intent.token.validate().is_ok()
                && hold.intent.fence.validate().is_ok(),
        )
    }

    fn replacement_observed(&self) -> Truth {
        let (Some(request), Some(observation)) = (
            &self.event.replacement,
            &self.evidence.replacement_observation,
        ) else {
            return unknown("replacement_observation_missing", "M26_M16_topology");
        };
        let Some(native_owner) = &self.policy.native_owner else {
            return unknown("replacement_native_owner_missing", "M26");
        };
        let Some(topology_owner) = &self.policy.topology_owner else {
            return unknown("replacement_topology_owner_missing", "topology");
        };
        let candidate = &request.successor;
        let native = &observation.native;
        let topology = &observation.topology;
        let qualified = and(
            check_reference(
                &observation.reference,
                self.policy.registration_owner.as_ref(),
                self.state,
                true,
            ),
            || {
                Truth::known(
                    observation.request == *request
                        && request.old == self.state.binding
                        && request.identity.validate().is_ok()
                        && request.cause.validate().is_ok()
                        && request.old.address == candidate.address
                        && candidate.native != self.state.binding.native
                        && candidate.identity != self.state.binding.identity
                        && !matches!(
                            candidate.status,
                            RegistrationStatus::Live
                                | RegistrationStatus::Replaced
                                | RegistrationStatus::Retired
                                | RegistrationStatus::Pruned
                        )
                        && binding_reference(&native.reference, candidate, native_owner)
                        && native.current == candidate.native
                        && native.current.generation.issuer == native_owner.id
                        && native.ended.is_none()
                        && native.process.validate().is_ok()
                        && native.thread.validate().is_ok()
                        && binding_reference(&topology.reference, candidate, topology_owner),
                )
            },
        );
        and(qualified, || {
            if topology.coverage != Coverage::Complete {
                return unknown("replacement_topology_partial", "topology");
            }
            let holders: Vec<_> = topology
                .holders
                .iter()
                .filter(|holder| holder.address == candidate.address)
                .collect();
            Truth::known(matches!(holders.as_slice(), [holder]
                if holder.native == candidate.native && holder.process == native.process && holder.thread == native.thread))
        })
    }

    fn no_active_replacement(&self) -> Truth {
        let Some(index) = &self.evidence.address_index else {
            return unknown("replacement_address_index_missing", "M16");
        };
        and(
            check_reference(
                &index.reference,
                self.policy.registration_owner.as_ref(),
                self.state,
                true,
            ),
            || {
                and(self.no_related_active_intent(), || {
                    Truth::known(
                        index.address == self.state.binding.address
                            && index.hold.is_none()
                            && self.event.replacement.as_ref().is_none_or(|request| {
                                !index.revoked.contains(&request.successor.native)
                            })
                            && index.live.len() <= 1
                            && index
                                .live
                                .iter()
                                .all(|binding| binding == &self.state.binding)
                            && self.state.fence.is_none()
                            && self.state.replacement.as_ref().is_none_or(intent_final),
                    )
                })
            },
        )
    }

    fn replacement_current(&self) -> Truth {
        let Some(intent) = &self.state.replacement else {
            return unknown("original_replacement_missing", "M16");
        };
        let Some(index) = &self.evidence.address_index else {
            return unknown("replacement_index_missing", "M16");
        };
        let Some(hold) = &index.hold else {
            return Truth::False;
        };
        and(self.hold_current(hold), || {
            Truth::known(
                self.event.replacement.as_ref() == Some(&intent.request)
                    && hold.intent.request == intent.request
                    && hold.intent.phase == ReplacementPhase::Admitted
                    && self.state.fence.as_ref() == Some(&hold.intent.fence)
                    && same_subject(&self.state.binding, &hold.intent.request.old)
                    && index.live.len() == 1
                    && self.evidence.successor.as_ref().is_some_and(|successor| {
                        same_subject(&successor.binding, &intent.request.successor)
                            && index.live.first() == Some(&successor.binding)
                            && self
                                .evidence
                                .replacement
                                .as_ref()
                                .and_then(|cut| cut.candidate.as_ref())
                                == Some(&successor.binding)
                    }),
            )
        })
    }

    fn replacement_cancel(&self) -> Truth {
        let Some(intent) = &self.state.replacement else {
            return unknown("original_replacement_missing", "M16");
        };
        let Some(decision) = &self.evidence.replacement_cancellation else {
            return unknown("replacement_cancellation_missing", "operator");
        };
        let Some(index) = &self.evidence.address_index else {
            return unknown("replacement_index_missing", "M16");
        };
        let Some(hold) = &index.hold else {
            return Truth::False;
        };
        and(
            check_reference(
                &decision.reference,
                self.policy.operator_owner.as_ref(),
                self.state,
                true,
            ),
            || {
                and(self.hold_current(hold), || {
                    Truth::known(
                        self.event.replacement.as_ref() == Some(&intent.request)
                            && hold.intent.request == intent.request
                            && matches!(
                                hold.intent.phase,
                                ReplacementPhase::Held | ReplacementPhase::Admitted
                            )
                            && decision.intent == intent.request.identity
                            && decision.token == intent.token
                            && index.live.is_empty()
                            && self.evidence.replacement.as_ref().is_some_and(|cut| {
                                (hold.intent.phase == ReplacementPhase::Held
                                    || cut.candidate.is_some())
                                    && cut.candidate.as_ref().is_none_or(|candidate| {
                                        same_subject(candidate, &intent.request.successor)
                                            && candidate.status != RegistrationStatus::Live
                                    })
                            }),
                    )
                })
            },
        )
    }

    fn replacement_reclaim(&self) -> Truth {
        let Some(index) = &self.evidence.address_index else {
            return unknown("replacement_index_missing", "M16");
        };
        let Some(hold) = &index.hold else {
            return Truth::False;
        };
        and(self.hold_current(hold), || {
            Truth::known(
                same_subject(&hold.intent.request.old, &self.state.binding)
                    && self.state.fence.as_ref() == Some(&hold.intent.fence)
                    && hold.intent.phase == ReplacementPhase::CancelAuthorized
                    && hold.intent.cancellation.is_some()
                    && index
                        .revoked
                        .contains(&hold.intent.request.successor.native)
                    && index.live.is_empty(),
            )
        })
    }

    fn replacement_finality(&self, retirement: bool) -> Truth {
        let cut = match self.replacement_cut() {
            Ok(cut) => cut,
            Err(value) => return value,
        };
        let Some(index) = &self.evidence.address_index else {
            return unknown("replacement_index_missing", "M16");
        };
        and(
            check_reference(
                &index.reference,
                self.policy.registration_owner.as_ref(),
                self.state,
                true,
            ),
            || {
                if !cut.pending.is_empty() {
                    return Truth::False;
                }
                if cut.intents.is_empty() {
                    return Truth::known(index.hold.is_none() && self.state.replacement.is_none());
                }
                if !retirement {
                    return Truth::known(
                        index.hold.is_none() && cut.intents.iter().all(intent_final),
                    );
                }
                if index.hold.is_none() {
                    return Truth::known(cut.intents.iter().all(intent_final));
                }
                let Some(hold) = &index.hold else {
                    return Truth::False;
                };
                and(self.hold_current(hold), || {
                    if cut.intents.iter().any(|other| {
                        other.request.identity != hold.intent.request.identity
                            && !intent_final(other)
                    }) {
                        return Truth::False;
                    }
                    let original = &hold.intent.request;
                    let admitted = hold.intent.phase == ReplacementPhase::Admitted
                        && cut.candidate.as_ref().is_some_and(|candidate| {
                            same_subject(candidate, &original.successor)
                                && candidate.status == RegistrationStatus::Live
                                && index.live.as_slice() == [candidate.clone()]
                        });
                    let cancelled = hold.intent.phase == ReplacementPhase::CancelAuthorized
                        && hold.intent.cancellation.is_some()
                        && index.revoked.contains(&original.successor.native)
                        && cut.candidate.as_ref().is_none_or(|candidate| {
                            same_subject(candidate, &original.successor)
                                && candidate.status != RegistrationStatus::Live
                        })
                        && index.live.is_empty();
                    Truth::known(
                        same_subject(&self.state.binding, &original.old) && (admitted || cancelled),
                    )
                })
            },
        )
    }

    fn evaluate(&self, guard: &Guard) -> Truth {
        match guard {
            Guard::ActorAuthorized => self.authority(),
            Guard::LiveAdmissionAvailable => {
                let address = if self.event.kind == Kind::RegistrationRelinked {
                    self.evidence
                        .topology
                        .as_ref()
                        .and_then(|topology| {
                            topology
                                .holders
                                .iter()
                                .find(|holder| holder.native == self.state.binding.native)
                        })
                        .map(|holder| &holder.address)
                        .unwrap_or(&self.state.binding.address)
                } else {
                    &self.state.binding.address
                };
                self.live_admission(address)
            }
            Guard::UnfencedRegistration => and(self.no_related_active_intent(), || {
                Truth::known(
                    self.state.fence.is_none()
                        && self
                            .evidence
                            .address_index
                            .as_ref()
                            .is_some_and(|index| index.hold.is_none()),
                )
            }),
            Guard::ClaimSuccessorQualified => {
                and(self.replacement_observed(), || self.no_active_replacement())
            }
            Guard::ReplacementObservationVerified => self.replacement_observed(),
            Guard::NoActiveReplacement => self.no_active_replacement(),
            Guard::ReplacementIntentCurrent => self.replacement_current(),
            Guard::ReplacementCancellationVerified => self.replacement_cancel(),
            Guard::ReplacementReclaimAuthorized => self.replacement_reclaim(),
            Guard::ReplacementRetirementFinality => self.replacement_finality(true),
            Guard::ReplacementObligationsFinal => self.replacement_finality(false),
            Guard::GenuineStart => self.start(),
            Guard::ExactIdentity => self.exact_identity(),
            Guard::CurrentGeneration => self.native(false),
            Guard::OldGeneration => self.native(true),
            Guard::NewRequest => self.new_request(),
            Guard::VerificationPolicy => self.duration(self.policy.verification.as_ref()),
            Guard::RequestInvalid => match (self.start(), self.exact_identity()) {
                (Truth::False, _) | (_, Truth::False) => Truth::True,
                (Truth::Unknown(gap), _) | (_, Truth::Unknown(gap)) => Truth::Unknown(gap),
                (Truth::True, Truth::True) => Truth::False,
            },
            Guard::TopologyVerified => self.topology(false),
            Guard::HomeVerified => self.home(),
            Guard::VerificationDeadlineCurrent => self.deadline_current(ClockPurpose::Verification),
            Guard::DeadlineElapsed => self.elapsed(),
            Guard::HeartbeatCurrent => match &self.evidence.heartbeat {
                None => unknown("heartbeat_missing", "M26_watcher"),
                Some(heartbeat) => and(
                    check_reference(
                        &heartbeat.reference,
                        self.policy
                            .roles
                            .iter()
                            .find(|owner| owner.role == self.event.actor)
                            .map(|owner| &owner.identity),
                        self.state,
                        true,
                    ),
                    || Truth::known(heartbeat.event == self.event.identity),
                ),
            },
            Guard::HeartbeatPolicy => self.duration(self.policy.heartbeat.as_ref()),
            Guard::TopologyLossCurrent => match &self.evidence.topology_loss {
                None => unknown("topology_loss_missing", "watcher"),
                Some(loss) => and(
                    check_reference(
                        &loss.reference,
                        self.policy.topology_owner.as_ref(),
                        self.state,
                        true,
                    ),
                    || Truth::known(loss.event == self.event.identity),
                ),
            },
            Guard::RegistrationDeadlineCurrent => self.deadline_current(ClockPurpose::Registration),
            Guard::SameSession => self.native(false),
            Guard::SameSessionMoved => self.topology(true),
            Guard::RelinkPolicy => self.duration(self.policy.relink.as_ref()),
            Guard::RelinkDeadlineCurrent => self.deadline_current(ClockPurpose::Relink),
            Guard::ClaimAuthorized => self.claim(),
            Guard::ClaimOtherSession => match &self.evidence.claim {
                Some(claim) => and(self.claim(), || {
                    Truth::known(claim.claimant != self.state.binding.native)
                }),
                None => unknown("operator_claim_missing", "operator"),
            },
            Guard::SuccessorVerified => match &self.evidence.successor {
                None => unknown("successor_unverified", "M16"),
                Some(successor) => and(
                    check_reference(
                        &successor.reference,
                        self.policy.registration_owner.as_ref(),
                        self.state,
                        true,
                    ),
                    || {
                        Truth::known(
                            successor.binding.status == RegistrationStatus::Live
                                && successor.binding.address == self.state.binding.address
                                && successor.binding.native != self.state.binding.native
                                && successor.binding.identity != self.state.binding.identity
                                && successor.binding.lease.as_ref().is_some_and(|lease| {
                                    lease.ended_by.is_none()
                                        && lease.generation.as_ref()
                                            == Some(&successor.binding.native)
                                        && self.evidence.clock.as_ref().is_some_and(|clock| {
                                            lease.elapsed(clock) == Truth::False
                                        })
                                }),
                        )
                    },
                ),
            },
            Guard::PriorFenced => match &self.evidence.fence {
                None => unknown("prior_generation_fence_missing", "M16"),
                Some(fence) => and(
                    check_reference(
                        &fence.reference,
                        self.policy.registration_owner.as_ref(),
                        self.state,
                        true,
                    ),
                    || Truth::known(self.state.fence.as_ref() == Some(&fence.fence)),
                ),
            },
            Guard::NativeEndVerified => self.native_end(),
            Guard::DisplacedDeadlineCurrent => self.deadline_current(ClockPurpose::Displaced),
            Guard::NoSuccessor => match &self.evidence.successor_absence {
                None => unknown("successor_coverage_missing", "M16"),
                Some(absence) => and(
                    check_reference(
                        &absence.reference,
                        self.policy.registration_owner.as_ref(),
                        self.state,
                        true,
                    ),
                    || Truth::known(absence.successors.is_empty()),
                ),
            },
            Guard::RetirementVerified => match &self.evidence.retirement {
                None => unknown("retirement_unverified", "native_provider_M09"),
                Some(retirement) => and(
                    check_reference(
                        &retirement.reference,
                        self.policy.native_owner.as_ref(),
                        self.state,
                        true,
                    ),
                    || match &retirement.reason {
                        RetirementReason::ProviderGone { observation } => Truth::known(
                            observation.validate().is_ok()
                                && self
                                    .policy
                                    .native_owner
                                    .as_ref()
                                    .is_some_and(|owner| observation.issuer == owner.id),
                        ),
                        RetirementReason::EndedAndLaneRetired {
                            end,
                            lane_retirement,
                        } => and(self.native_end(), || {
                            and(
                                check_reference(
                                    lane_retirement,
                                    self.policy.lane_owner.as_ref(),
                                    self.state,
                                    true,
                                ),
                                || {
                                    Truth::known(
                                        self.evidence
                                            .native
                                            .as_ref()
                                            .and_then(|native| native.ended.as_ref())
                                            == Some(end),
                                    )
                                },
                            )
                        }),
                    },
                ),
            },
            Guard::StaleAgeElapsed => {
                let Some(deadline) = self.deadline(ClockPurpose::Stale) else {
                    return unknown("stale_start_unverified", "P16");
                };
                let producer = self
                    .evidence
                    .producers
                    .iter()
                    .find(|recorded| recorded.event.identity == deadline.start_event);
                let Some(owner) = &self.policy.policy_owner else {
                    return unknown("stale_policy_unqualified", "P16");
                };
                let duration = i64::try_from(deadline.policy.duration_ms)
                    .ok()
                    .filter(|duration| *duration > 0);
                if deadline.subject != self.state.binding.identity
                    || deadline.generation.as_ref() != Some(&self.state.binding.native)
                    || deadline.policy.model_revision != machine::SPEC_REVISION
                    || deadline.policy.approval.issuer != owner.id
                    || duration.and_then(|duration| deadline.started.now_ms.checked_add(duration))
                        != Some(deadline.ends_at_ms)
                    || !producer.is_some_and(|recorded| {
                        matches!(recorded.disposition.source.as_str(), "M16-T09" | "M16-T17")
                            && recorded.disposition.revision == deadline.start_revision
                    })
                {
                    return unknown("stale_clock_unverified", "P16");
                }
                match &self.evidence.clock {
                    Some(clock) => deadline.elapsed(clock),
                    None => unknown("stale_clock_missing", "P16"),
                }
            }
            Guard::CustodyAccounted => match &self.evidence.custody {
                None => unknown("custody_unreadable", "M22"),
                Some(custody) => and(
                    check_reference(
                        &custody.reference,
                        self.policy.custody_owner.as_ref(),
                        self.state,
                        true,
                    ),
                    || {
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
                            return Truth::False;
                        }
                        match (&custody.final_acknowledgement, &self.policy.custody_owner) {
                            (Some(ack), Some(owner))
                                if ack.validate().is_ok() && ack.issuer == owner.id =>
                            {
                                Truth::True
                            }
                            _ => unknown("custody_final_ack_missing", "M22"),
                        }
                    },
                ),
            },
            Guard::SameBusinessRequest => match (&self.evidence.admission, &self.event.request) {
                (Some(original), Some(request)) => Truth::known(&original.request == request),
                _ => Truth::False,
            },
        }
    }
}

fn stable_identity(seed: &IdentityRef, subject: &IdentityRef, label: &str) -> IdentityRef {
    let mut hash = Sha256::new();
    for value in [
        &seed.kind,
        &seed.issuer,
        &seed.id,
        &subject.kind,
        &subject.issuer,
        &subject.id,
        label,
    ] {
        hash.update(value.len().to_string().as_bytes());
        hash.update(b":");
        hash.update(value.as_bytes());
    }
    IdentityRef {
        kind: "m16_intent".into(),
        issuer: subject.issuer.clone(),
        id: format!("{:x}", hash.finalize()),
    }
}

fn evidence_refs(evidence: &Evidence) -> Vec<EvidenceRef> {
    let mut refs = Vec::new();
    macro_rules! collect { ($($field:ident),+ $(,)?) => { $(if let Some(value) = &evidence.$field { refs.push(value.reference.clone()); })+ }; }
    collect!(
        authority,
        start,
        native,
        topology,
        pane,
        home,
        heartbeat,
        topology_loss,
        claim,
        successor,
        fence,
        retirement,
        custody,
        successor_absence,
        resolution,
        address_index,
        displaced_wait,
        replacement,
        replacement_observation,
        replacement_cancellation
    );
    refs
}

fn validate(state: &State, event: &Event, policy: &Policy) -> Result<(), Rejection> {
    for identity in [
        &state.binding.identity,
        &event.identity,
        &event.subject,
        &event.actor_identity,
        &event.native.subject,
        &event.native.generation,
        &policy.scope,
    ] {
        identity.validate()?;
    }
    if event.subject != state.binding.identity {
        return Err(Rejection::new(
            RejectionCode::InvalidIdentity,
            "event names another registration",
        ));
    }
    if event.model_revision != machine::SPEC_REVISION
        || policy.model_revision != machine::SPEC_REVISION
    {
        return Err(Rejection::new(
            RejectionCode::ModelUnavailable,
            "M16 model binding unavailable",
        ));
    }
    let request_input = matches!(
        event.kind,
        Kind::RegistrationRequested | Kind::PolicyResolved
    );
    let clock_input = matches!(
        event.kind,
        Kind::VerificationDeadlineElapsed
            | Kind::RegistrationDeadlineElapsed
            | Kind::RelinkDeadlineElapsed
            | Kind::DisplacedDeadlineElapsed
    );
    let replacement_input = matches!(
        event.kind,
        Kind::ReplacementObserved | Kind::ReplacementCancelled | Kind::RegistrationReplaced
    );
    if event.request.is_some() != request_input
        || event.deadline.is_some() != clock_input
        || event.resolution.is_some() != (event.kind == Kind::PolicyResolved)
        || (replacement_input && event.replacement.is_none())
        || (event.replacement.is_some()
            && !replacement_input
            && event.kind != Kind::RegistrationClaimed)
    {
        return Err(Rejection::new(
            RejectionCode::InvalidInput,
            "payload does not belong to input kind",
        ));
    }
    if let Some(request) = &event.replacement {
        for identity in [
            &request.identity,
            &request.cause,
            &request.old.identity,
            &request.successor.identity,
            &request.old.native.subject,
            &request.old.native.generation,
            &request.successor.native.subject,
            &request.successor.native.generation,
        ] {
            identity.validate()?;
        }
    }
    if let Some(request) = &event.request {
        for identity in [
            &request.original,
            &request.scope,
            &request.correlation,
            &request.topology,
            &request.native.subject,
            &request.native.generation,
        ] {
            identity.validate()?;
        }
    }
    Ok(())
}

fn reject_truth(truth: Truth, message: &str) -> Result<(), Rejection> {
    match truth {
        Truth::True => Ok(()),
        Truth::False => Err(Rejection::new(RejectionCode::Blocked, message)),
        Truth::Unknown(gap) => Err(Rejection {
            code: RejectionCode::EvidenceUnknown,
            message: message.into(),
            gaps: vec![gap],
            rows: Vec::new(),
        }),
    }
}

/// Qualify a held original E112 for the durable admission ledger. This helper
/// grants no lifecycle, address-index, deadline or delivery effect. The adapter
/// still atomically reserves the original business key and expected revision.
#[implements("FR-1576-AC-2", "FR-1576-AC-4")]
pub fn unresolved_admission(
    state: &State,
    event: &Event,
    evidence: &Evidence,
    policy: &Policy,
    rejection: &Rejection,
) -> Result<BusinessRequestRecord, Rejection> {
    validate(state, event, policy)?;
    if state.binding.status != RegistrationStatus::Absent
        || state.admission.is_some()
        || evidence.admission.is_some()
        || event.kind != Kind::RegistrationRequested
        || rejection.code != RejectionCode::EvidenceUnknown
        || event.expected_revision != state.binding.revision
    {
        return Err(Rejection::new(
            RejectionCode::Blocked,
            "not an unresolved original creation admission",
        ));
    }
    let context = Context {
        state,
        event,
        evidence,
        policy,
    };
    for guard in [
        Guard::ActorAuthorized,
        Guard::GenuineStart,
        Guard::ExactIdentity,
        Guard::CurrentGeneration,
    ] {
        reject_truth(
            context.evaluate(&guard),
            "unverified origin cannot reserve the business key",
        )?;
    }
    match transition(state, event, evidence, policy) {
        Err(actual) if actual == *rejection => {}
        _ => {
            return Err(Rejection::new(
                RejectionCode::Blocked,
                "diagnostic is not the original reducer refusal",
            ));
        }
    }
    let request = event
        .request
        .clone()
        .ok_or_else(|| Rejection::new(RejectionCode::InvalidInput, "missing request"))?;
    Ok(BusinessRequestRecord {
        request,
        original_event: Box::new(event.clone()),
        disposition: None,
        unresolved: Some(rejection.clone()),
        admission_revision: None,
        pending_event: None,
    })
}

/// Qualify the origin of replacement business metadata without authorizing a
/// fence, admission, clock or lifecycle move. Rejected authenticated originals
/// remain immutable even when a later delivery supplies different evidence.
#[implements("FR-1576-AC-2", "FR-1576-AC-4")]
pub(crate) fn qualified_replacement_origin(
    state: &State,
    event: &Event,
    evidence: &Evidence,
    policy: &Policy,
) -> Result<(), Rejection> {
    validate(state, event, policy)?;
    let allowed = matches!(
        (event.kind, event.actor),
        (Kind::ReplacementObserved, Actor::Watcher) | (Kind::RegistrationClaimed, Actor::Operator)
    );
    let Some(request) = &event.replacement else {
        return Err(Rejection::new(
            RejectionCode::InvalidInput,
            "replacement business payload is missing",
        ));
    };
    if !allowed
        || request.old.identity != state.binding.identity
        || request.old.native != state.binding.native
        || event.native != state.binding.native
    {
        return Err(Rejection::new(
            RejectionCode::InvalidIdentity,
            "replacement original is outside this exact registration generation",
        ));
    }
    reject_truth(
        Context {
            state,
            event,
            evidence,
            policy,
        }
        .authority(),
        "replacement origin is unauthenticated",
    )
}

/// Qualify the original native-end observation's separate displaced wait. The
/// adapter CAS-persists this clock and observation without a lifecycle move.
/// An existing exact readback is returned unchanged, even after restart.
#[implements("FR-1576-AC-2", "FR-1576-AC-4")]
pub fn displaced_wait_deadline(
    state: &State,
    event: &Event,
    evidence: &Evidence,
    policy: &Policy,
) -> Result<Deadline, Rejection> {
    validate(state, event, policy)?;
    if state.binding.status != RegistrationStatus::Displaced
        || event.kind != Kind::NativeSessionEnded
        || event.actor != Actor::NativeOwner
        || event.expected_revision != state.binding.revision
    {
        return Err(Rejection::new(
            RejectionCode::Blocked,
            "not an exact displaced native-end observation",
        ));
    }
    let context = Context {
        state,
        event,
        evidence,
        policy,
    };
    reject_truth(context.authority(), "native-end actor unverified")?;
    reject_truth(context.native_end(), "native-end observation unverified")?;
    let end = evidence
        .native
        .as_ref()
        .and_then(|native| native.ended.as_ref())
        .ok_or_else(|| {
            Rejection::new(
                RejectionCode::EvidenceUnknown,
                "native-end observation unavailable",
            )
        })?;
    if let Some(wait) = &evidence.displaced_wait {
        reject_truth(
            check_reference(
                &wait.reference,
                policy.registration_owner.as_ref(),
                state,
                true,
            ),
            "displaced clock readback unverified",
        )?;
        if wait.end != *end
            || wait.deadline.start_event != *end
            || wait.deadline.subject != state.binding.identity
            || wait.deadline.generation.as_ref() != Some(&state.binding.native)
            || wait.deadline.purpose != ClockPurpose::Displaced
        {
            return Err(Rejection::new(
                RejectionCode::IdentityConflict,
                "displaced clock changed original end observation",
            ));
        }
        return Ok(wait.deadline.clone());
    }
    reject_truth(
        context.duration(policy.displaced.as_ref()),
        "separate approved displaced wait unavailable",
    )?;
    let (Some(duration), Some(clock)) = (&policy.displaced, &evidence.clock) else {
        return Err(Rejection::new(
            RejectionCode::EvidenceUnknown,
            "displaced clock unavailable",
        ));
    };
    Deadline::try_start(
        stable_identity(end, &state.binding.identity, "deadline:Displaced"),
        state.binding.identity.clone(),
        Some(state.binding.native.clone()),
        ClockPurpose::Displaced,
        end.clone(),
        state.binding.revision,
        duration.clone(),
        clock.clone(),
    )
}

fn create_deadline(
    context: &Context<'_>,
    purpose: ClockPurpose,
    revision: u64,
) -> Result<Deadline, Rejection> {
    let duration = match purpose {
        ClockPurpose::Verification => context.policy.verification.as_ref(),
        ClockPurpose::Relink => context.policy.relink.as_ref(),
        ClockPurpose::Registration => context.policy.heartbeat.as_ref(),
        ClockPurpose::Stale => context.policy.stale.as_ref(),
        ClockPurpose::Displaced => context.policy.displaced.as_ref(),
        ClockPurpose::Publication | ClockPurpose::Refresh | ClockPurpose::Lookup => None,
    };
    reject_truth(
        context.duration(duration),
        "approved clock policy unavailable",
    )?;
    let (Some(duration), Some(clock)) = (duration, &context.evidence.clock) else {
        return Err(Rejection::new(
            RejectionCode::EvidenceUnknown,
            "clock unavailable",
        ));
    };
    let seed = if purpose == ClockPurpose::Verification {
        context
            .event
            .request
            .as_ref()
            .map(|request| &request.original)
            .unwrap_or(&context.event.identity)
    } else {
        &context.event.identity
    };
    Deadline::try_start(
        stable_identity(
            seed,
            &context.state.binding.identity,
            &format!("deadline:{purpose:?}"),
        ),
        context.state.binding.identity.clone(),
        Some(context.state.binding.native.clone()),
        purpose,
        context.event.identity.clone(),
        revision,
        duration.clone(),
        clock.clone(),
    )
}

fn cancel_deadlines(
    state: &mut State,
    event: &Event,
    purpose: Option<ClockPurpose>,
    changes: &mut Vec<Deadline>,
) {
    for slot in [
        &mut state.clocks.verification,
        &mut state.clocks.relink,
        &mut state.clocks.stale,
    ] {
        if slot.as_ref().is_some_and(|deadline| {
            deadline.generation.as_ref() == Some(&state.binding.native)
                && deadline.ended_by.is_none()
                && purpose.is_none_or(|purpose| purpose == deadline.purpose)
        }) && let Some(mut ended) = slot.take()
        {
            ended.ended_by = Some(event.identity.clone());
            changes.push(ended);
        }
    }
    if let Some(lease) = &mut state.binding.lease
        && purpose.is_none_or(|purpose| purpose == ClockPurpose::Registration)
        && lease.ended_by.is_none()
    {
        lease.ended_by = Some(event.identity.clone());
        changes.push(lease.clone());
    }
}

/// Qualify an unchanged current source without selecting a lifecycle move.
#[implements("FR-078-AC-9", "FR-1576-AC-1", "FR-1576-AC-4")]
pub(crate) fn qualify_unchanged_topology(
    state: &State,
    event: &Event,
    evidence: &Evidence,
    policy: &Policy,
) -> Result<(), Rejection> {
    event.identity.validate()?;
    if policy.model_revision != machine::SPEC_REVISION
        || event.model_revision != machine::SPEC_REVISION
    {
        return Err(Rejection::new(
            RejectionCode::ModelUnavailable,
            "current topology model binding unavailable",
        ));
    }
    if state.binding.status != RegistrationStatus::Live
        || state.fence.is_some()
        || event.subject != state.binding.identity
        || event.expected_revision != state.binding.revision
        || event.native != state.binding.native
        || event.actor != Actor::Watcher
        || event.kind != Kind::DirectoryPublished
        || event.request.is_some()
        || event.deadline.is_some()
        || event.resolution.is_some()
        || event.replacement.is_some()
    {
        return Err(Rejection::new(
            RejectionCode::StaleRevision,
            "unchanged topology does not name the exact current Live binding",
        ));
    }
    let context = Context {
        state,
        event,
        evidence,
        policy,
    };
    for guard in [
        Guard::ActorAuthorized,
        Guard::CurrentGeneration,
        Guard::TopologyVerified,
    ] {
        match context.evaluate(&guard) {
            Truth::True => {}
            Truth::False => {
                return Err(Rejection::new(
                    RejectionCode::Blocked,
                    "current owning topology proof contradicts the binding",
                ));
            }
            Truth::Unknown(gap) => {
                let mut rejection = Rejection::new(
                    RejectionCode::EvidenceUnknown,
                    "current owning topology proof unavailable",
                );
                rejection.gaps.push(gap);
                return Err(rejection);
            }
        }
    }
    if evidence.pane.as_ref().map(|proof| &proof.current) != state.pane.as_ref() {
        return Err(Rejection::new(
            RejectionCode::Blocked,
            "current source locator changed",
        ));
    }
    let (Some(home), Some(native), Some(owner), Some(lease), Some(clock)) = (
        &state.home,
        &evidence.native,
        &policy.home_owner,
        &state.binding.lease,
        &evidence.clock,
    ) else {
        return Err(Rejection::new(
            RejectionCode::EvidenceUnknown,
            "canonical home or original lease proof unavailable",
        ));
    };
    if home.reference.identity.validate().is_err()
        || home.reference.identity.issuer != owner.id
        || home.reference.subject != state.binding.identity
        || home.reference.generation.as_ref() != Some(&state.binding.native)
        || !policy.home_qualifications.contains(&home.qualification)
        || home.canonical != home.declared
        || home.process != native.process
        || home.thread != native.thread
        || native.ended.is_some()
        || policy.clock_authority.as_ref() != Some(&clock.authority)
        || policy.clock_domain.as_deref() != Some(clock.domain.as_str())
        || lease.subject != state.binding.identity
        || lease.generation.as_ref() != Some(&state.binding.native)
        || lease.purpose != ClockPurpose::Registration
        || lease.ended_by.is_some()
        || clock.now_ms < lease.started.now_ms
        || lease.elapsed(clock) != Truth::False
    {
        return Err(Rejection::new(
            RejectionCode::EvidenceUnknown,
            "canonical home/native/original lease proof changed or is unqualified",
        ));
    }
    Ok(())
}

/// Select only the existing lifecycle row and its permitted effects.
#[implements("FR-1576-AC-1", "FR-1576-AC-2", "FR-1576-AC-4")]
pub fn transition(
    state: &State,
    event: &Event,
    evidence: &Evidence,
    policy: &Policy,
) -> Result<Transition, Rejection> {
    if let OriginalLookup::Rejected {
        event: original,
        rejection,
    } = &evidence.original
    {
        if original.identity != event.identity || original.subject != state.binding.identity {
            return Err(Rejection::new(
                RejectionCode::EvidenceUnknown,
                "refused original lookup names a foreign event or subject",
            ));
        }
        if !original.same_envelope(event)? {
            return Err(Rejection::new(
                RejectionCode::IdentityConflict,
                "event identity changed its original refused envelope",
            ));
        }
        return Err(rejection.clone());
    }
    if let OriginalLookup::Present(recorded) = &evidence.original {
        if recorded.event.identity != event.identity
            || recorded.event.subject != state.binding.identity
            || recorded.event.model_revision != machine::SPEC_REVISION
        {
            return Err(Rejection::new(
                RejectionCode::EvidenceUnknown,
                "original lookup names a foreign event or subject",
            ));
        }
        if !recorded.event.same_envelope(event)? {
            return Err(Rejection::new(
                RejectionCode::IdentityConflict,
                "event identity changed immutable envelope",
            ));
        }
        return Ok(Transition {
            next: state.clone(),
            source: recorded.disposition.source.clone(),
            variant: recorded.disposition.variant.clone(),
            effects: Vec::new(),
            emissions: Vec::new(),
            evidence: Vec::new(),
            original: evidence.admission.clone(),
            disposition: recorded.disposition.clone(),
            replay: true,
            clock_changes: Vec::new(),
        });
    }
    if !matches!(&evidence.original, OriginalLookup::Absent { event: original, subject } if original == &event.identity && subject == &state.binding.identity)
    {
        return Err(Rejection::new(
            RejectionCode::EvidenceUnknown,
            "exact original-event absence was not read at the owning cut",
        ));
    }
    validate(state, event, policy)?;
    if evidence.producers.len() > 5
        || state.admission.as_ref().is_some_and(|reference| {
            evidence
                .admission
                .as_ref()
                .map(BusinessRequestRecord::reference)
                .as_ref()
                != Some(reference)
        })
        || (state.admission.is_none()
            && evidence.admission.is_some()
            && state.binding.status != RegistrationStatus::Absent)
    {
        return Err(Rejection::new(
            RejectionCode::EvidenceUnknown,
            "canonical admission or bounded clock-producer cut is unavailable",
        ));
    }
    for (slot, purpose) in [
        (&state.clocks.verification, ClockPurpose::Verification),
        (&state.clocks.relink, ClockPurpose::Relink),
        (&state.clocks.stale, ClockPurpose::Stale),
    ] {
        if slot
            .as_ref()
            .is_some_and(|deadline| deadline.purpose != purpose || deadline.ended_by.is_some())
        {
            return Err(Rejection::new(
                RejectionCode::EvidenceUnknown,
                "current clock slot has a foreign purpose or closed original",
            ));
        }
    }
    if evidence.admission.as_ref().is_some_and(|record| {
        record.request.native != state.binding.native
            || record.original_event.subject != state.binding.identity
    }) || evidence.producers.iter().any(|producer| {
        producer.event.subject != state.binding.identity
            || producer.event.native != state.binding.native
    }) {
        return Err(Rejection::new(
            RejectionCode::EvidenceUnknown,
            "canonical original evidence has a foreign subject or generation",
        ));
    }
    if event.expected_revision != state.binding.revision {
        return Err(Rejection::new(
            RejectionCode::StaleRevision,
            "registration expected revision changed",
        ));
    }
    let context = Context {
        state,
        event,
        evidence,
        policy,
    };
    if let Some(request) = &event.replacement {
        reject_truth(context.authority(), "replacement actor is unverified")?;
        if state.replacement.as_ref().is_some_and(|original| {
            original.request.identity == request.identity && original.request != *request
        }) || event.native != request.old.native
        {
            return Err(Rejection::new(
                RejectionCode::IdentityConflict,
                "replacement business identity changed its original payload",
            ));
        }
        let disposition = match &evidence.replacement_original {
            ReplacementOriginalLookup::Absent {
                intent,
                kind,
                actor,
            } if intent == &request.identity && kind == &event.kind && actor == &event.actor => {
                None
            }
            ReplacementOriginalLookup::Present(recorded)
                if recorded.event.subject == state.binding.identity
                    && recorded.event.kind == event.kind
                    && recorded.event.actor == event.actor
                    && recorded.event.replacement.as_ref() == Some(request) =>
            {
                Some(recorded.disposition.clone())
            }
            _ => {
                return Err(Rejection::new(
                    RejectionCode::EvidenceUnknown,
                    "exact replacement-business phase original is unavailable",
                ));
            }
        };
        if let Some(disposition) = disposition {
            return Ok(Transition {
                next: state.clone(),
                source: disposition.source.clone(),
                variant: disposition.variant.clone(),
                effects: Vec::new(),
                emissions: Vec::new(),
                evidence: Vec::new(),
                original: evidence.admission.clone(),
                disposition,
                replay: true,
                clock_changes: Vec::new(),
            });
        }
    }
    if let (Some(original), Some(request)) = (&evidence.admission, &event.request) {
        reject_truth(context.authority(), "request actor is unverified")?;
        if request.scope == original.request.scope
            && request.native == original.request.native
            && request != &original.request
        {
            return Err(Rejection::new(
                RejectionCode::IdentityConflict,
                "registration business request changed original payload or correlation",
            ));
        }
        if state.binding.status == RegistrationStatus::Absent
            && event.kind == Kind::RegistrationRequested
            && request == &original.request
            && original.unresolved.is_some()
        {
            return Err(original.unresolved.clone().ok_or_else(|| {
                Rejection::new(
                    RejectionCode::InvalidInput,
                    "missing original unresolved admission",
                )
            })?);
        }
    }
    let table = operating_table()?;
    let row = machine::select(
        &table,
        &state.binding.status,
        &event.kind,
        event.actor,
        |guard| context.evaluate(guard),
    )?;
    if row.effects.as_slice() == [EffectKind::ReturnOriginalDisposition] {
        let original = evidence.admission.as_ref().ok_or_else(|| {
            Rejection::new(
                RejectionCode::EvidenceUnknown,
                "original business admission unavailable",
            )
        })?;
        let disposition = original.disposition.clone().ok_or_else(|| {
            Rejection::new(
                RejectionCode::EvidenceUnknown,
                "original business disposition unavailable",
            )
        })?;
        let refs = evidence_refs(evidence);
        return Ok(Transition {
            next: state.clone(),
            source: row.source.clone(),
            variant: row.id.clone(),
            effects: vec![Effect {
                identity: stable_identity(
                    &original.original_event.identity,
                    &state.binding.identity,
                    "return-original-disposition",
                ),
                kind: EffectKind::ReturnOriginalDisposition,
                binding: state.binding.clone(),
                original_request: Some(original.request.original.clone()),
                deadline: None,
                fence: state.fence.clone(),
                successor: None,
                evidence: refs.clone(),
                replacement: state.replacement.clone(),
            }],
            emissions: Vec::new(),
            evidence: refs,
            original: Some(original.clone()),
            disposition,
            replay: false,
            clock_changes: Vec::new(),
        });
    }
    if row.effects.contains(&EffectKind::AdmitLive) {
        let address = if row.effects.contains(&EffectKind::UpdatePlace) {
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
        reject_truth(
            context.live_admission(address),
            "Live admission requires exact sole address holder",
        )?;
        reject_truth(
            context.pane_location(address),
            "Live admission requires qualified current location",
        )?;
        if row.source == "M16-T05"
            && state.pane.is_some()
            && evidence
                .pane
                .as_ref()
                .is_some_and(|proof| Some(&proof.current) != state.pane.as_ref())
        {
            return Err(Rejection::new(
                RejectionCode::Blocked,
                "native start cannot relocate committed pane",
            ));
        }
    }
    if row.source == "M16-T06"
        && evidence
            .pane
            .as_ref()
            .is_some_and(|proof| Some(&proof.current) != state.pane.as_ref())
    {
        return Err(Rejection::new(
            RejectionCode::Blocked,
            "heartbeat cannot relocate committed pane",
        ));
    }
    if row.source == "M16-T06" && evidence.pane.is_some() {
        reject_truth(
            context.pane_location(&state.binding.address),
            "heartbeat pane proof must retain exact location",
        )?;
    }
    let refs = evidence_refs(evidence);
    let mut next = state.clone();
    let mut original = evidence.admission.clone();
    let mut clock_changes = Vec::new();
    let protected = row.effects.iter().any(|kind| {
        !matches!(
            kind,
            EffectKind::ReturnOriginalDisposition
                | EffectKind::RefuseRequest
                | EffectKind::RefuseCustody
        )
    });
    if protected {
        next.binding.revision = state.binding.revision.checked_add(1).ok_or_else(|| {
            Rejection::new(
                RejectionCode::InvalidInput,
                "registration revision exhausted",
            )
        })?;
    }
    if let Some(status) = row.target {
        next.binding.status = status;
    }
    if row.effects.contains(&EffectKind::StartStaleAge) {
        cancel_deadlines(
            &mut next,
            event,
            Some(ClockPurpose::Registration),
            &mut clock_changes,
        );
        if let Some(wait) = &evidence.displaced_wait {
            let mut consumed = wait.deadline.clone();
            consumed.ended_by = Some(event.identity.clone());
            clock_changes.push(consumed);
        }
    }
    let mut effects = Vec::new();
    for kind in &row.effects {
        let mut deadline = None;
        match kind {
            EffectKind::PersistRequest => {
                let request = event.request.clone().ok_or_else(|| {
                    Rejection::new(RejectionCode::InvalidInput, "missing original request")
                })?;
                let original_event = original
                    .as_ref()
                    .map(|record| record.original_event.clone())
                    .unwrap_or_else(|| Box::new(event.clone()));
                let unresolved = original
                    .as_ref()
                    .and_then(|record| record.unresolved.clone());
                original = Some(BusinessRequestRecord {
                    request,
                    original_event,
                    disposition: None,
                    unresolved,
                    admission_revision: Some(next.binding.revision),
                    pending_event: Some(event.identity.clone()),
                });
            }
            EffectKind::StartVerificationDeadline
            | EffectKind::StartRelinkDeadline
            | EffectKind::RenewRegistrationLease
            | EffectKind::StartStaleAge => {
                let purpose = match kind {
                    EffectKind::StartVerificationDeadline => ClockPurpose::Verification,
                    EffectKind::StartRelinkDeadline => ClockPurpose::Relink,
                    EffectKind::RenewRegistrationLease => ClockPurpose::Registration,
                    EffectKind::StartStaleAge => ClockPurpose::Stale,
                    _ => {
                        return Err(Rejection::new(
                            RejectionCode::InvalidInput,
                            "non-clock effect in clock arm",
                        ));
                    }
                };
                cancel_deadlines(&mut next, event, Some(purpose), &mut clock_changes);
                let created = create_deadline(&context, purpose, next.binding.revision)?;
                match purpose {
                    ClockPurpose::Verification => next.clocks.verification = Some(created.clone()),
                    ClockPurpose::Relink => next.clocks.relink = Some(created.clone()),
                    ClockPurpose::Stale => next.clocks.stale = Some(created.clone()),
                    ClockPurpose::Registration => next.binding.lease = Some(created.clone()),
                    _ => {
                        return Err(Rejection::new(
                            RejectionCode::InvalidInput,
                            "non-current purpose in owning clock effect",
                        ));
                    }
                }
                deadline = Some(created);
            }
            EffectKind::CancelVerificationDeadline | EffectKind::CancelRelinkDeadline => {
                let purpose = if *kind == EffectKind::CancelVerificationDeadline {
                    ClockPurpose::Verification
                } else {
                    ClockPurpose::Relink
                };
                if context.deadline(purpose).is_none()
                    && !(purpose == ClockPurpose::Relink
                        && state.binding.status != RegistrationStatus::Relinking)
                {
                    return Err(Rejection::new(
                        RejectionCode::EvidenceUnknown,
                        "original producing clock unavailable",
                    ));
                }
                cancel_deadlines(&mut next, event, Some(purpose), &mut clock_changes);
                deadline = clock_changes
                    .iter()
                    .find(|clock| {
                        clock.purpose == purpose && clock.ended_by.as_ref() == Some(&event.identity)
                    })
                    .cloned();
            }
            EffectKind::ConsumeDeadline => {
                let purpose = next
                    .deadlines()
                    .find(|clock| event.deadline.as_ref() == Some(&clock.identity))
                    .map(|clock| clock.purpose);
                if let Some(purpose) = purpose {
                    cancel_deadlines(&mut next, event, Some(purpose), &mut clock_changes);
                    deadline = clock_changes
                        .iter()
                        .find(|clock| event.deadline.as_ref() == Some(&clock.identity))
                        .cloned();
                }
            }
            EffectKind::UpdatePlace => {
                let Some(topology) = &evidence.topology else {
                    return Err(Rejection::new(
                        RejectionCode::EvidenceUnknown,
                        "relink topology unavailable",
                    ));
                };
                let Some(holder) = topology
                    .holders
                    .iter()
                    .find(|holder| holder.native == state.binding.native)
                else {
                    return Err(Rejection::new(
                        RejectionCode::EvidenceUnknown,
                        "relink holder unavailable",
                    ));
                };
                next.binding.address = holder.address.clone();
                next.pane = evidence.pane.as_ref().map(|proof| proof.current.clone());
            }
            EffectKind::FenceGeneration => {
                if next.fence.is_none() {
                    next.fence = Some(stable_identity(
                        &event.identity,
                        &state.binding.identity,
                        "fence",
                    ));
                }
            }
            EffectKind::RemoveFence => {
                next.fence = None;
            }
            EffectKind::ReserveReplacementAdmission => {
                let request = event.replacement.clone().ok_or_else(|| {
                    Rejection::new(
                        RejectionCode::InvalidInput,
                        "replacement effect lacks original intent",
                    )
                })?;
                let fence = next.fence.clone().ok_or_else(|| {
                    Rejection::new(
                        RejectionCode::InvalidInput,
                        "replacement reserve lacks producing fence",
                    )
                })?;
                next.replacement = Some(ReplacementIntent {
                    token: stable_identity(
                        &request.identity,
                        &state.binding.identity,
                        "candidate-admission",
                    ),
                    request,
                    revision: 1,
                    fence,
                    phase: ReplacementPhase::Held,
                    disposition: None,
                    cancellation: None,
                    finality: None,
                });
            }
            EffectKind::CompleteReplacementIntent
            | EffectKind::CancelReplacementAdmission
            | EffectKind::FinishReplacementCancellation
            | EffectKind::FinalizeReplacementAdmission => {
                let current = evidence
                    .address_index
                    .as_ref()
                    .and_then(|index| index.hold.as_ref())
                    .map(|hold| &hold.intent)
                    .or(state.replacement.as_ref());
                if let Some(current) = current {
                    let mut intent = current.clone();
                    intent.revision = intent.revision.checked_add(1).ok_or_else(|| {
                        Rejection::new(RejectionCode::InvalidInput, "intent revision exhausted")
                    })?;
                    match kind {
                        EffectKind::CompleteReplacementIntent => {
                            intent.phase = ReplacementPhase::Completed;
                            intent.finality = Some(event.identity.clone());
                        }
                        EffectKind::CancelReplacementAdmission => {
                            intent.phase = ReplacementPhase::CancelAuthorized;
                            intent.cancellation = Some(event.identity.clone());
                        }
                        EffectKind::FinishReplacementCancellation => {
                            intent.phase = ReplacementPhase::Cancelled;
                            intent.finality = Some(event.identity.clone());
                        }
                        EffectKind::FinalizeReplacementAdmission => {
                            intent.phase = ReplacementPhase::Finalized;
                            intent.finality = Some(event.identity.clone());
                        }
                        _ => {
                            return Err(Rejection::new(
                                RejectionCode::InvalidInput,
                                "invalid replacement effect",
                            ));
                        }
                    }
                    next.replacement = Some(intent);
                } else if *kind != EffectKind::FinalizeReplacementAdmission {
                    return Err(Rejection::new(
                        RejectionCode::EvidenceUnknown,
                        "replacement effect lacks current original intent",
                    ));
                }
            }
            EffectKind::CancelRegistrationDeadlines => {
                cancel_deadlines(&mut next, event, None, &mut clock_changes)
            }
            EffectKind::AdmitLive => {
                cancel_deadlines(
                    &mut next,
                    event,
                    Some(ClockPurpose::Stale),
                    &mut clock_changes,
                );
                if evidence.home.is_some() {
                    next.home = evidence.home.clone();
                }
                if let Some(proof) = &evidence.pane {
                    next.pane = Some(proof.current.clone());
                }
            }
            EffectKind::BindRegistration => {
                next.home = evidence.home.clone();
                next.pane = evidence.pane.as_ref().map(|proof| proof.current.clone());
            }
            EffectKind::RemoveRequest
            | EffectKind::RefuseRequest
            | EffectKind::MarkPublicationDirty
            | EffectKind::HoldNewAttempts
            | EffectKind::RequestOpenCustodyRecovery
            | EffectKind::RequestSuccessorCustody
            | EffectKind::RequestRetiredCustody
            | EffectKind::RemoveBinding
            | EffectKind::RefuseCustody
            | EffectKind::ReturnOriginalDisposition => {}
        }
        effects.push(Effect {
            identity: stable_identity(
                &event.identity,
                &state.binding.identity,
                &format!("effect:{kind:?}"),
            ),
            kind: *kind,
            binding: next.binding.clone(),
            original_request: original
                .as_ref()
                .map(|request| request.request.original.clone()),
            deadline,
            fence: next.fence.clone(),
            successor: evidence
                .successor
                .as_ref()
                .map(|successor| successor.binding.clone()),
            evidence: refs.clone(),
            replacement: next.replacement.clone(),
        });
    }
    for effect in &mut effects {
        effect.binding = next.binding.clone();
        effect.fence = next.fence.clone();
        effect.replacement = next.replacement.clone();
        if effect.kind == EffectKind::AdmitLive
            && let Some(hold) = evidence
                .address_index
                .as_ref()
                .and_then(|index| index.hold.as_ref())
            && same_subject(&hold.intent.request.successor, &state.binding)
        {
            let mut admitted = hold.intent.clone();
            admitted.revision = admitted.revision.checked_add(1).ok_or_else(|| {
                Rejection::new(RejectionCode::InvalidInput, "intent revision exhausted")
            })?;
            admitted.phase = ReplacementPhase::Admitted;
            effect.replacement = Some(admitted);
        }
    }
    let emissions: Vec<_> = row
        .emits
        .iter()
        .map(|kind| Emission {
            identity: stable_identity(
                &event.identity,
                &state.binding.identity,
                &format!("emission:{kind:?}"),
            ),
            kind: *kind,
            cause: event.identity.clone(),
            binding: next.binding.clone(),
            evidence: refs.clone(),
        })
        .collect();
    let disposition = Disposition {
        event: event.identity.clone(),
        source: row.source.clone(),
        variant: row.id.clone(),
        status: next.binding.status,
        revision: next.binding.revision,
        effects: effects
            .iter()
            .map(|effect| effect.identity.clone())
            .collect(),
        emissions: emissions
            .iter()
            .map(|emission| emission.identity.clone())
            .collect(),
    };
    if row.effects.contains(&EffectKind::PersistRequest)
        && let Some(request) = &mut original
    {
        request.disposition = Some(disposition.clone());
        next.admission = Some(request.reference());
    }
    if row
        .effects
        .contains(&EffectKind::ReserveReplacementAdmission)
        && let Some(intent) = &mut next.replacement
    {
        intent.disposition = Some(disposition.clone());
        for effect in &mut effects {
            effect.replacement = Some(intent.clone());
        }
    }
    Ok(Transition {
        original,
        disposition,
        next,
        source: row.source.clone(),
        variant: row.id.clone(),
        effects,
        emissions,
        evidence: refs,
        replay: false,
        clock_changes,
    })
}
