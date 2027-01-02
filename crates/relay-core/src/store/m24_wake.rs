//! M24 wake request types and fail-closed boundaries.

use ix_trace_rs::implements;
use redis::Commands;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{PublicationFence, Relay, decode, encode};
use crate::{
    Error, Message, Result, Target,
    machine::{GenerationRef, IdentityRef, RegistrationBindingRef, RegistrationStatus},
};

const UNAVAILABLE: Error =
    Error::DeliveryPreparation("authenticated Runtime M24 owner result is unavailable");
const E126: &str = "ix://agent-ix/ix-runtime/E126";
const NATIVE_RESUME: &str = "ix://agent-ix/ix-runtime/m24_native_resume_receipt";
const RUNTIME_M24: &str = "ix://agent-ix/ix-runtime/M24";
const RELAY_M24: &str = "ix://agent-ix/ix-relay/M24";
const E376: &str = "ix://agent-ix/ix-relay/E376";
const E121: &str = "ix://agent-ix/ix-runtime/E121";
const E124: &str = "ix://agent-ix/dev-team/E124";
const IX_BUILD_E165: &str = "ix://agent-ix/ix-build/E165";

fn record_field() -> &'static str {
    "custody:v1"
}

fn claim_key(request: &M24WakeRequest) -> String {
    let mut digest = Sha256::new();
    for part in [
        request.wait.issuer.as_bytes(),
        request.wait.id.as_bytes(),
        request.due.issuer.as_bytes(),
        request.due.id.as_bytes(),
    ] {
        digest.update(part.len().to_be_bytes());
        digest.update(part);
    }
    digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<Vec<_>>()
        .join("")
}

/// One original Runtime due event and its exact proposed M16 target.
///
/// This projection is not Runtime claim authority. Relay currently has no
/// authenticated `Registry::submit` adapter, so it cannot use this value to
/// reserve or enqueue a wake.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct M24WakeRequest {
    /// Original Runtime E121 input identity.
    pub original_wait: IdentityRef,
    /// Runtime's derived wait identity (`original_wait` + `wait:original`).
    pub wait: IdentityRef,
    /// Original committed Runtime E124 due identity.
    pub due: IdentityRef,
    /// Runtime Publication.input for E124.
    pub due_input: IdentityRef,
    /// Runtime Publication.evidence in producer order.
    pub due_evidence: [IdentityRef; 2],
    /// Exact T09/T10 selector arm and source fact.
    pub due_source: RuntimeM24DueSource,
    /// Proposed M16 binding for the target.
    pub binding: RegistrationBindingRef,
    /// Typed Relay message proposed for the native queue.
    pub message: Message,
}

impl M24WakeRequest {
    fn validate_projection(&self) -> Result<()> {
        let derived_wait = format!(
            "{}:{}{}:original",
            self.original_wait.issuer.len(),
            self.original_wait.issuer,
            self.original_wait.id
        );
        let due_prefix = format!(
            "{}:{}{}:",
            self.original_wait.issuer.len(),
            self.original_wait.issuer,
            self.original_wait.id
        );
        if self.original_wait.kind != E121
            || self.wait.kind != "wait"
            || self.wait.issuer != RUNTIME_M24
            || self.wait.id != derived_wait
            || self.due.kind != E124
            || self.due.issuer != RUNTIME_M24
            || self
                .due
                .id
                .strip_prefix(&due_prefix)
                .is_none_or(|revision| {
                    revision.is_empty() || !revision.bytes().all(|byte| byte.is_ascii_digit())
                })
            || self.binding.status != RegistrationStatus::Live
            || !matches!(&self.message.to, Target::Agent(queue) if queue == &self.binding.queue)
            || self.original_wait.validate().is_err()
            || self.wait.validate().is_err()
            || self.due.validate().is_err()
            || self.due_input.validate().is_err()
            || self
                .due_evidence
                .iter()
                .any(|evidence| evidence.validate().is_err())
            || self.due_evidence[0].issuer != RUNTIME_M24
        {
            return Err(UNAVAILABLE);
        }
        let source_matches = match &self.due_source {
            RuntimeM24DueSource::Build {
                terminal_selector,
                terminal_event,
            } => {
                terminal_selector == &self.due_evidence[1]
                    && terminal_event == &self.due_input
                    && terminal_event.kind == IX_BUILD_E165
            }
            RuntimeM24DueSource::Timer { expiry_fact } => {
                expiry_fact == &self.due_input && expiry_fact == &self.due_evidence[1]
            }
        };
        if source_matches {
            Ok(())
        } else {
            Err(UNAVAILABLE)
        }
    }
}

/// Runtime due data read from an authenticated owner adapter. Its private
/// request field prevents external callers from presenting an E124-shaped
/// payload as Runtime registry authority.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthenticatedRuntimeM24Due {
    request: M24WakeRequest,
}

impl AuthenticatedRuntimeM24Due {
    /// Construct only after the Runtime owner verifies E124 and T13 admission.
    #[allow(
        dead_code,
        reason = "Runtime 62cf1440 has no Relay-readable M24 submission adapter yet"
    )]
    pub(crate) fn from_owner_result(request: M24WakeRequest) -> Result<Self> {
        request.validate_projection()?;
        Ok(Self { request })
    }
}

/// Provider acceptance read back from its authenticated owner. The exact key,
/// E125 claim, receipt identity and observed native generation are private so
/// a queue acknowledgement cannot be promoted into E376.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthenticatedM24ProviderAcceptance {
    wait: IdentityRef,
    claim: IdentityRef,
    delivery_key: String,
    receipt: IdentityRef,
    observed_target: GenerationRef,
}

impl AuthenticatedM24ProviderAcceptance {
    /// Construct only after the provider owner has read back accepted delivery.
    #[allow(
        dead_code,
        reason = "no qualified M24 provider acceptance adapter exists in this revision"
    )]
    pub(crate) fn from_owner_result(
        wait: IdentityRef,
        claim: IdentityRef,
        delivery_key: String,
        receipt: IdentityRef,
        observed_target: GenerationRef,
    ) -> Self {
        Self {
            wait,
            claim,
            delivery_key,
            receipt,
            observed_target,
        }
    }
}

/// The two source shapes emitted by Runtime T09/T10.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RuntimeM24DueSource {
    /// Runtime's verified provider terminal selector and ix-build E165.
    Build {
        /// Selector's declared terminal reference.
        terminal_selector: IdentityRef,
        /// Verified ix-build E165 publication input.
        terminal_event: IdentityRef,
    },
    /// Runtime's timer expiry selector and fact.
    Timer {
        /// Exact timer expiry fact.
        expiry_fact: IdentityRef,
    },
}

/// Shape reserved for durable E125/E376 custody once authenticated owner
/// adapters exist. No current production path may construct this from a queue
/// acknowledgement or caller-provided Runtime projection.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct M24WakeCustody {
    /// Record format version.
    pub version: u8,
    /// Exact original E121/E124 and target binding.
    pub request: M24WakeRequest,
    /// Relay M24 E125 publication.
    pub claim_event: IdentityRef,
    /// Claim reference carried by E125.
    pub claim: IdentityRef,
    /// Stable key passed to the native transport owner.
    pub delivery_key: String,
    /// E376 only after authenticated provider acceptance.
    pub receipt: Option<IdentityRef>,
    /// Original message id from the transport owner, if accepted.
    pub message_id: Option<String>,
    /// Exact committed Runtime E126 publication, if read from its owner.
    pub resumed: Option<RuntimeM24Resume>,
}

/// Runtime's T15 publication projection. It is not authenticated merely by
/// being well formed and is therefore refused by `consume_m24_resume`.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RuntimeM24Resume {
    /// Runtime E126 Publication.reference.
    pub event: IdentityRef,
    /// Runtime Publication.input.
    pub input: IdentityRef,
    /// Runtime outcome's exact original wait identity.
    pub wait: IdentityRef,
    /// Runtime Publication.evidence in its producer-defined order.
    pub evidence: [IdentityRef; 4],
    /// Runtime's native target generation at the T15 commit.
    pub target: GenerationRef,
}

/// T15 readback created only by a trusted Runtime owner adapter after reading
/// the committed T15 outcome under its protected registry cut. The fields are
/// private so a caller cannot turn an arbitrary E126-shaped projection into
/// owner evidence. No such adapter is present in the current Runtime revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthenticatedRuntimeM24T15 {
    publication: RuntimeM24Resume,
}

impl AuthenticatedRuntimeM24T15 {
    /// Construct only inside the crate's authenticated Runtime owner adapter.
    #[allow(
        dead_code,
        reason = "Runtime 62cf1440 has no Relay-readable T15 owner adapter yet"
    )]
    pub(crate) fn from_committed_t15(publication: RuntimeM24Resume) -> Self {
        Self { publication }
    }
}

fn resume_matches(custody: &M24WakeCustody, resume: &RuntimeM24Resume) -> bool {
    custody.request.validate_projection().is_ok()
        && custody.claim_event.kind == "ix://agent-ix/ix-relay/E125"
        && custody.claim_event.issuer == RELAY_M24
        && custody.claim.kind == "wake_claim"
        && custody.claim.issuer == RELAY_M24
        && custody.claim.id == custody.claim_event.id
        && custody.delivery_key == custody.claim.id
        && custody.receipt.as_ref().is_some_and(|receipt| {
            receipt.kind == E376 && receipt.issuer == RELAY_M24 && !receipt.id.is_empty()
        })
        && resume.event.kind == E126
        && resume.event.issuer == RUNTIME_M24
        && resume.input.kind == NATIVE_RESUME
        && resume.input.issuer == RUNTIME_M24
        && resume.wait == custody.request.wait
        && resume.event.validate().is_ok()
        && resume.input.validate().is_ok()
        && resume.wait.validate().is_ok()
        && resume.evidence.iter().all(|proof| proof.validate().is_ok())
        && resume.evidence[1] == custody.claim
        && custody.receipt.as_ref() == Some(&resume.evidence[2])
        && resume.evidence[2].kind == E376
        && resume.evidence[2].issuer == RELAY_M24
        && resume.evidence[3].issuer == RUNTIME_M24
        && custody.request.binding.native == resume.target
        && runtime_child_revision(&custody.request.original_wait, &resume.event.id).is_some()
}

fn runtime_child_revision(reference: &IdentityRef, child_id: &str) -> Option<u64> {
    let revision = child_id.strip_prefix(&format!(
        "{}:{}{}:",
        reference.issuer.len(),
        reference.issuer,
        reference.id
    ))?;
    if revision.is_empty() || !revision.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    revision.parse().ok()
}

/// Exact result of consuming one Runtime E126.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct M24ResumeOutcome {
    /// Original E125/E376 transport custody.
    pub custody: M24WakeCustody,
    /// Whether this call read back a previously committed E126 disposition.
    pub replayed: bool,
}

impl Relay {
    /// Durably reserves the Relay E125 claim only after an authenticated
    /// Runtime owner result is supplied. This does not enqueue a message or
    /// create E376; provider acceptance remains a separate owner transition.
    #[implements("FR-1587-AC-5")]
    pub fn reserve_m24_wake(
        &mut self,
        owner_due: &AuthenticatedRuntimeM24Due,
    ) -> Result<M24WakeCustody> {
        let request = &owner_due.request;
        request.validate_projection()?;
        let Some((current, mut fences)) =
            self.current_registration_with_fences(&request.binding.queue)?
        else {
            return Err(UNAVAILABLE);
        };
        if current.binding != request.binding {
            return Err(UNAVAILABLE);
        }
        let key = claim_key(request);
        let proposed = M24WakeCustody {
            version: 1,
            request: request.clone(),
            claim_event: IdentityRef {
                kind: "ix://agent-ix/ix-relay/E125".into(),
                issuer: RELAY_M24.into(),
                id: key.clone(),
            },
            claim: IdentityRef {
                kind: "wake_claim".into(),
                issuer: RELAY_M24.into(),
                id: key.clone(),
            },
            delivery_key: key,
            receipt: None,
            message_id: None,
            resumed: None,
        };
        let storage_key = self.keys.m24_wake_key(&request.wait);
        let encoded = encode(&proposed);
        let mut transaction = redis::pipe();
        transaction.atomic();
        transaction
            .cmd("HSET")
            .arg(&storage_key)
            .arg(record_field())
            .arg(encoded)
            .ignore();
        fences.push((
            storage_key.clone(),
            PublicationFence::HashFieldAbsent {
                field: record_field().into(),
            },
        ));
        if self.execute_machine_handoff(&transaction, &fences).is_ok() {
            return Ok(proposed);
        }
        let raw: Option<String> = self.conn.hget(&storage_key, record_field())?;
        let Some(raw) = raw else {
            return Err(UNAVAILABLE);
        };
        let previous: M24WakeCustody = decode(&storage_key, &raw)?;
        if previous.request == *request && previous.delivery_key == proposed.delivery_key {
            Ok(previous)
        } else {
            Err(UNAVAILABLE)
        }
    }

    /// Commit E376 only from authenticated provider acceptance for the exact
    /// E125 claim, delivery key and observed M16 generation. Queue receipts
    /// cannot enter this method because only the provider adapter can create
    /// the opaque owner result.
    #[implements("FR-1587-AC-5", "FR-1587-AC-7")]
    pub fn record_m24_provider_acceptance(
        &mut self,
        accepted: &AuthenticatedM24ProviderAcceptance,
    ) -> Result<M24WakeCustody> {
        let storage_key = self.keys.m24_wake_key(&accepted.wait);
        let raw: String = self
            .conn
            .hget(&storage_key, record_field())
            .map_err(|_| UNAVAILABLE)?;
        let mut custody: M24WakeCustody = decode(&storage_key, &raw)?;
        if accepted.wait != custody.request.wait
            || accepted.claim != custody.claim
            || accepted.delivery_key != custody.delivery_key
            || accepted.receipt.kind != E376
            || accepted.receipt.issuer != RELAY_M24
            || accepted.receipt.id.is_empty()
            || accepted.observed_target != custody.request.binding.native
        {
            return Err(UNAVAILABLE);
        }
        if let Some(receipt) = custody.receipt.as_ref() {
            return if receipt == &accepted.receipt {
                Ok(custody)
            } else {
                Err(UNAVAILABLE)
            };
        }
        let Some((current, mut fences)) =
            self.current_registration_with_fences(&custody.request.binding.queue)?
        else {
            return Err(UNAVAILABLE);
        };
        if current.binding != custody.request.binding {
            return Err(UNAVAILABLE);
        }
        custody.receipt = Some(accepted.receipt.clone());
        let updated = encode(&custody);
        let mut transaction = redis::pipe();
        transaction.atomic();
        transaction
            .cmd("HSET")
            .arg(&storage_key)
            .arg(record_field())
            .arg(updated)
            .ignore();
        fences.push((
            storage_key,
            PublicationFence::HashFieldEquals {
                field: record_field().into(),
                value: raw,
            },
        ));
        self.execute_machine_handoff(&transaction, &fences)?;
        Ok(custody)
    }

    /// Refuses until Relay can read an authenticated Runtime
    /// `Registry::submit` result. A caller-built E124 projection and queue
    /// acknowledgement do not authorize E125/E376 production.
    #[implements("FR-1587-AC-5", "FR-1587-AC-7")]
    pub fn deliver_m24_wake(&mut self, request: &M24WakeRequest) -> Result<M24WakeCustody> {
        request.validate_projection()?;
        Err(UNAVAILABLE)
    }

    /// Consume only a Runtime T15 result constructed by an authenticated
    /// owner adapter. The exact four references must match the durable E125,
    /// provider E376 and current native generation; identical E126 replay
    /// returns the same custody. Raw caller projections are not accepted.
    #[implements("FR-1587-AC-5")]
    pub fn consume_m24_resume(
        &mut self,
        owner_result: &AuthenticatedRuntimeM24T15,
    ) -> Result<M24ResumeOutcome> {
        let resume = &owner_result.publication;
        let storage_key = self.keys.m24_wake_key(&resume.wait);
        let raw: String = self
            .conn
            .hget(&storage_key, record_field())
            .map_err(|_| UNAVAILABLE)?;
        let mut custody: M24WakeCustody = decode(&storage_key, &raw)?;
        if !resume_matches(&custody, resume) {
            return Err(UNAVAILABLE);
        }
        if let Some(previous) = custody.resumed.as_ref() {
            return if previous == resume {
                Ok(M24ResumeOutcome {
                    custody,
                    replayed: true,
                })
            } else {
                Err(UNAVAILABLE)
            };
        }
        let Some((current, mut fences)) =
            self.current_registration_with_fences(&custody.request.binding.queue)?
        else {
            return Err(UNAVAILABLE);
        };
        if current.binding != custody.request.binding {
            return Err(UNAVAILABLE);
        }
        custody.resumed = Some(resume.clone());
        let updated = encode(&custody);
        let mut transaction = redis::pipe();
        transaction.atomic();
        transaction
            .cmd("HSET")
            .arg(&storage_key)
            .arg(record_field())
            .arg(updated)
            .ignore();
        fences.push((
            storage_key,
            PublicationFence::HashFieldEquals {
                field: record_field().into(),
                value: raw,
            },
        ));
        self.execute_machine_handoff(&transaction, &fences)?;
        Ok(M24ResumeOutcome {
            custody,
            replayed: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Address, AgentName};

    fn identity(kind: &str, issuer: &str, id: &str) -> IdentityRef {
        IdentityRef {
            kind: kind.into(),
            issuer: issuer.into(),
            id: id.into(),
        }
    }

    fn request() -> M24WakeRequest {
        let original_wait = identity(E121, "ix://agent-ix/ix-board/M24", "wait-01");
        let wait = identity(
            "wait",
            RUNTIME_M24,
            &format!(
                "{}:{}{}:original",
                original_wait.issuer.len(),
                original_wait.issuer,
                original_wait.id
            ),
        );
        let queue: AgentName = "native-queue".parse().unwrap();
        let due_source = RuntimeM24DueSource::Build {
            terminal_selector: identity("terminal-selector", RUNTIME_M24, "selector-01"),
            terminal_event: identity(IX_BUILD_E165, "ix-build", "terminal-01"),
        };
        M24WakeRequest {
            original_wait: original_wait.clone(),
            wait,
            due: identity(
                E124,
                RUNTIME_M24,
                &format!(
                    "{}:{}{}:8",
                    original_wait.issuer.len(),
                    original_wait.issuer,
                    original_wait.id
                ),
            ),
            due_input: identity(IX_BUILD_E165, "ix-build", "terminal-01"),
            due_evidence: [
                identity("runtime-read", RUNTIME_M24, "due-read-01"),
                identity("terminal-selector", RUNTIME_M24, "selector-01"),
            ],
            due_source,
            binding: RegistrationBindingRef {
                identity: identity("registration", "ix://agent-ix/ix-relay/M16", "reg-01"),
                revision: 7,
                address: Address::new("host-a", "ix-relay", Some("code")),
                native: GenerationRef {
                    subject: identity("native-session", "native-owner", "session-01"),
                    generation: identity("generation", "native-owner", "generation-01"),
                },
                queue: queue.clone(),
                status: RegistrationStatus::Live,
                lease: None,
            },
            message: Message {
                from: "host-a:ix-relay:code".parse().unwrap(),
                to: Target::Agent(queue),
                text: "wake".into(),
                sent_at_ms: 10,
                forwarded: false,
                assignment: None,
            },
        }
    }

    #[test]
    fn due_projection_is_bound_to_the_original_wait_and_trigger() {
        let request = request();
        assert!(request.validate_projection().is_ok());

        let mut wrong_due = request.clone();
        wrong_due.due.id.push_str("-other");
        assert!(wrong_due.validate_projection().is_err());

        let mut wrong_trigger = request;
        wrong_trigger.due_input.id.push_str("-other");
        assert!(wrong_trigger.validate_projection().is_err());
    }

    #[test]
    fn t15_projection_must_match_exact_claim_receipt_wait_and_generation() {
        let request = request();
        let custody = M24WakeCustody {
            version: 1,
            request: request.clone(),
            claim_event: identity("ix://agent-ix/ix-relay/E125", RELAY_M24, "claim-01"),
            claim: identity("wake_claim", RELAY_M24, "claim-01"),
            delivery_key: "claim-01".into(),
            receipt: Some(identity(E376, RELAY_M24, "provider-receipt-01")),
            message_id: None,
            resumed: None,
        };
        let resume = RuntimeM24Resume {
            event: identity(
                E126,
                RUNTIME_M24,
                &format!(
                    "{}:{}{}:9",
                    request.original_wait.issuer.len(),
                    request.original_wait.issuer,
                    request.original_wait.id
                ),
            ),
            input: identity(NATIVE_RESUME, RUNTIME_M24, "native-resume-01"),
            wait: request.wait.clone(),
            evidence: [
                identity("native-turn", "native-owner", "turn-01"),
                custody.claim.clone(),
                custody.receipt.clone().unwrap(),
                identity("runtime-read", RUNTIME_M24, "read-01"),
            ],
            target: request.binding.native.clone(),
        };
        assert!(resume_matches(&custody, &resume));

        let mut wrong_claim = resume.clone();
        wrong_claim.evidence[1].id.push_str("-other");
        assert!(!resume_matches(&custody, &wrong_claim));

        let mut wrong_receipt = resume.clone();
        wrong_receipt.evidence[2].id.push_str("-other");
        assert!(!resume_matches(&custody, &wrong_receipt));

        let mut wrong_wait = resume.clone();
        wrong_wait.wait.id.push_str("-other");
        assert!(!resume_matches(&custody, &wrong_wait));

        let mut wrong_generation = resume;
        wrong_generation.target.generation.id.push_str("-other");
        assert!(!resume_matches(&custody, &wrong_generation));
    }
}
