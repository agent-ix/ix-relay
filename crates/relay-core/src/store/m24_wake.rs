//! Durable Relay custody and Runtime E126 consumption for M24 wake transport.

use ix_trace_rs::implements;
use redis::Commands;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{PublicationFence, Relay, decode, encode};
use crate::{
    Error, Message, Result, Target,
    machine::{GenerationRef, IdentityRef, RegistrationBindingRef, RegistrationStatus},
};

const INVALID: Error = Error::DeliveryPreparation("M24 wake custody is unverifiable");
const E121: &str = "ix://agent-ix/ix-runtime/E121";
const E124: &str = "ix://agent-ix/dev-team/E124";
const E125: &str = "ix://agent-ix/ix-relay/E125";
const E126: &str = "ix://agent-ix/ix-runtime/E126";
const E376: &str = "ix://agent-ix/ix-relay/E376";
const NATIVE_RESUME: &str = "ix://agent-ix/ix-runtime/m24_native_resume_receipt";
const RUNTIME_M24: &str = "ix://agent-ix/ix-runtime/M24";
const RELAY_M24: &str = "ix://agent-ix/ix-relay/M24";

/// One original Runtime due event and its exact current M16 target for a Relay
/// wake delivery. `message.to` must name `binding.queue`.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct M24WakeRequest {
    /// Original Runtime E121 input identity.
    pub original_wait: IdentityRef,
    /// Runtime's derived wait identity (`original_wait` + `wait:original`).
    pub wait: IdentityRef,
    /// Original committed Runtime E124 due identity.
    pub due: IdentityRef,
    /// Runtime Publication.input for E124 (the exact terminal or timer fact).
    pub due_input: IdentityRef,
    /// Runtime Publication.evidence in producer order: current read, trigger.
    pub due_evidence: [IdentityRef; 2],
    /// Exact T09/T10 selector arm and source fact used by Runtime's publication.
    pub due_source: RuntimeM24DueSource,
    /// Exact M16 binding observed for the target before the send.
    pub binding: RegistrationBindingRef,
    /// Typed Relay message to the bound native queue.
    pub message: Message,
}

/// The two source shapes emitted by Runtime T09/T10. Build input is E165 while
/// evidence[1] is the selector's terminal reference; timer input and evidence[1]
/// are the same exact expiry fact.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RuntimeM24DueSource {
    /// Runtime's verified early or ordinary exact provider terminal.
    Build {
        /// Selector's declared terminal reference (Publication.evidence[1]).
        terminal_selector: IdentityRef,
        /// Verified ix-build E165 (Publication.input).
        terminal_event: IdentityRef,
    },
    /// Runtime's current timer expiry selector and fact.
    Timer {
        /// Exact timer expiry fact (Publication.input and evidence[1]).
        expiry_fact: IdentityRef,
    },
}

/// Durable E125/E376 source custody retained until the exact Runtime E126.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct M24WakeCustody {
    /// Record format version.
    pub version: u8,
    /// Exact original E121/E124 and M16 target binding.
    pub request: M24WakeRequest,
    /// Relay M24 E125 publication that committed the one-use claim.
    pub claim_event: IdentityRef,
    /// Claim reference carried by E125 and repeated by Runtime E126 evidence[1].
    pub claim: IdentityRef,
    /// Stable key passed to `send_once_with_binding`.
    pub delivery_key: String,
    /// Relay M24 E376 identity, absent only while an exact same-key send is being reconciled.
    pub receipt: Option<IdentityRef>,
    /// Original Relay message id returned by the exact send-once outbox.
    pub message_id: Option<String>,
    /// Exact committed Runtime E126 Publication, if it released custody.
    pub resumed: Option<RuntimeM24Resume>,
}

/// Runtime's T15 Publication fields, in the exact order produced by
/// `wait_registration.rs`: `turn`, E125 claim, E376 receipt, current Runtime
/// read proof. `event` and `input` map to Publication.reference/input.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RuntimeM24Resume {
    /// Runtime E126 Publication.reference, derived from the original E121.
    pub event: IdentityRef,
    /// Runtime Publication.input (`m24_native_resume_receipt`).
    pub input: IdentityRef,
    /// Runtime outcome's exact original wait identity.
    pub wait: IdentityRef,
    /// Runtime Publication.evidence in its producer-defined four-item order.
    pub evidence: [IdentityRef; 4],
    /// Runtime's current native target generation at the T15 commit.
    pub target: GenerationRef,
}

/// Exact result of consuming one Runtime E126. Same-event replay returns the
/// same original custody with `replayed = true`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct M24ResumeOutcome {
    /// Original E125/E376 transport custody.
    pub custody: M24WakeCustody,
    /// Whether this call read back the previously committed E126 disposition.
    pub replayed: bool,
}

impl M24WakeRequest {
    fn validate(&self) -> Result<()> {
        let derived_wait_id = format!(
            "{}:{}{}:original",
            self.original_wait.issuer.len(),
            self.original_wait.issuer,
            self.original_wait.id
        );
        if self.original_wait.kind != E121
            || self.wait.kind != "wait"
            || self.wait.issuer != RUNTIME_M24
            || self.wait.id != derived_wait_id
            || self.due.kind != E124
            || self.due.issuer != RUNTIME_M24
            || runtime_child_revision(&self.original_wait, &self.due.id).is_none()
            || self.wait.id.is_empty()
            || self.due.id.is_empty()
            || self.binding.status != RegistrationStatus::Live
            || self.binding.native.subject.id.is_empty()
            || self.binding.native.generation.id.is_empty()
            || !matches!(&self.message.to, Target::Agent(queue) if queue == &self.binding.queue)
        {
            return Err(INVALID);
        }
        self.original_wait.validate().map_err(|_| INVALID)?;
        self.wait.validate().map_err(|_| INVALID)?;
        self.due.validate().map_err(|_| INVALID)?;
        self.due_input.validate().map_err(|_| INVALID)?;
        if self
            .due_evidence
            .iter()
            .any(|proof| proof.validate().is_err())
            || self.due_evidence[0].issuer != RUNTIME_M24
        {
            return Err(INVALID);
        }
        let due_source_matches = match &self.due_source {
            RuntimeM24DueSource::Build {
                terminal_selector,
                terminal_event,
            } => {
                terminal_selector == &self.due_evidence[1]
                    && terminal_event == &self.due_input
                    && terminal_event.kind == "ix://agent-ix/ix-build/E165"
            }
            RuntimeM24DueSource::Timer { expiry_fact } => {
                expiry_fact == &self.due_input && expiry_fact == &self.due_evidence[1]
            }
        };
        if !due_source_matches {
            return Err(INVALID);
        }
        Ok(())
    }
}

fn delivery_key(request: &M24WakeRequest) -> String {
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
    hex(&digest.finalize())
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn claim_event_ref(key: &str) -> IdentityRef {
    IdentityRef {
        kind: E125.into(),
        issuer: RELAY_M24.into(),
        id: key.to_owned(),
    }
}

fn claim_ref(key: &str) -> IdentityRef {
    IdentityRef {
        kind: "wake_claim".into(),
        issuer: RELAY_M24.into(),
        id: key.to_owned(),
    }
}

fn record_field() -> &'static str {
    "custody:v1"
}

fn runtime_child_revision(reference: &IdentityRef, child_id: &str) -> Option<u64> {
    child_id
        .strip_prefix(&format!(
            "{}:{}{}:",
            reference.issuer.len(),
            reference.issuer,
            reference.id
        ))?
        .parse()
        .ok()
}

fn resume_matches(custody: &M24WakeCustody, resume: &RuntimeM24Resume) -> bool {
    resume.event.kind == E126
        && resume.event.issuer == RUNTIME_M24
        && resume.input.kind == NATIVE_RESUME
        && resume.input.issuer == RUNTIME_M24
        && resume.wait.kind == "wait"
        && resume.wait.issuer == RUNTIME_M24
        && resume.event.validate().is_ok()
        && resume.input.validate().is_ok()
        && resume.wait.validate().is_ok()
        && resume
            .evidence
            .iter()
            .all(|evidence| evidence.validate().is_ok())
        && resume.evidence[1].kind == "wake_claim"
        && resume.evidence[1].issuer == RELAY_M24
        && resume.evidence[2].kind == E376
        && resume.evidence[2].issuer == RELAY_M24
        && resume.evidence[3].issuer == RUNTIME_M24
        && custody.receipt.is_some()
        && custody.request.wait == resume.wait
        && runtime_child_revision(&custody.request.original_wait, &resume.event.id).is_some()
        && custody.request.wait.issuer == resume.event.issuer
        && custody.claim == resume.evidence[1]
        && custody.receipt.as_ref() == Some(&resume.evidence[2])
        && custody.request.binding.native == resume.target
}

impl Relay {
    /// Reserve the exact E125 and send the M24 wake through the existing
    /// `send_once_with_binding` owner. A retry reconciles the same outbox key;
    /// it cannot create a second claim or enqueue.
    #[implements("FR-1587-AC-5", "FR-1587-AC-7")]
    pub fn deliver_m24_wake(&mut self, request: &M24WakeRequest) -> Result<M24WakeCustody> {
        request.validate()?;
        let Some(current) = self.current_registration(&request.binding.queue)? else {
            return Err(INVALID);
        };
        if current.binding != request.binding {
            return Err(INVALID);
        }

        let key = delivery_key(request);
        let storage_key = self.keys.m24_wake_key(&request.wait);
        let proposed = M24WakeCustody {
            version: 1,
            request: request.clone(),
            claim_event: claim_event_ref(&key),
            claim: claim_ref(&key),
            delivery_key: key.clone(),
            receipt: None,
            message_id: None,
            resumed: None,
        };
        let proposed_raw = encode(&proposed);
        let existing: Option<String> = self.conn.hget(&storage_key, record_field())?;
        let mut custody = if let Some(raw) = existing {
            let existing: M24WakeCustody = decode(&storage_key, &raw)?;
            if existing.request != *request || existing.delivery_key != key {
                return Err(INVALID);
            }
            if existing.receipt.is_some() {
                return Ok(existing);
            }
            existing
        } else {
            let Some((current, fences)) =
                self.current_registration_with_fences(&request.binding.queue)?
            else {
                return Err(INVALID);
            };
            if current.binding != request.binding {
                return Err(INVALID);
            }
            let mut transaction = redis::pipe();
            transaction.atomic();
            transaction
                .cmd("HSET")
                .arg(&storage_key)
                .arg(record_field())
                .arg(&proposed_raw)
                .ignore();
            let mut reservation_fences = fences;
            reservation_fences.push((
                storage_key.clone(),
                PublicationFence::HashFieldAbsent {
                    field: record_field().into(),
                },
            ));
            if self
                .execute_machine_handoff(&transaction, &reservation_fences)
                .is_err()
            {
                let Some(raw): Option<String> = self.conn.hget(&storage_key, record_field())?
                else {
                    return Err(INVALID);
                };
                let existing: M24WakeCustody = decode(&storage_key, &raw)?;
                if existing.request != *request || existing.delivery_key != key {
                    return Err(INVALID);
                }
                if existing.receipt.is_some() {
                    return Ok(existing);
                }
                existing
            } else {
                proposed
            }
        };

        // This is the actual outbox operation and receipt source. If the reply
        // is lost, the durable claim plus this same key permits exact readback.
        let (message_id, _) = self.send_once_with_binding(
            &request.message,
            &key,
            &request.binding,
            Default::default(),
        )?;
        let expected: String = self.conn.hget(&storage_key, record_field())?;
        let latest: M24WakeCustody = decode(&storage_key, &expected)?;
        if latest.request != *request || latest.claim != custody.claim {
            return Err(INVALID);
        }
        if latest.receipt.is_some() {
            return if latest.receipt.as_ref().is_some_and(|receipt| {
                receipt.kind == E376 && receipt.issuer == RELAY_M24 && receipt.id == message_id
            }) && latest.message_id.as_deref() == Some(message_id.as_str())
            {
                Ok(latest)
            } else {
                Err(INVALID)
            };
        }
        if latest.resumed.is_some() {
            return Err(INVALID);
        }
        custody = latest;
        custody.message_id = Some(message_id.clone());
        custody.receipt = Some(IdentityRef {
            kind: E376.into(),
            issuer: RELAY_M24.into(),
            id: message_id,
        });
        let updated = encode(&custody);
        self.replace_record(&storage_key, &expected, &updated, &request.binding)?;
        Ok(custody)
    }

    /// Consume Runtime's exact T15 Publication against the durable E125/E376
    /// record. Only the original four proof references and live target binding
    /// can release this custody; replay of the identical E126 reads back the
    /// same original result.
    #[implements("FR-1587-AC-5")]
    pub fn consume_m24_resume(&mut self, resume: &RuntimeM24Resume) -> Result<M24ResumeOutcome> {
        let storage_key = self.keys.m24_wake_key(&resume.wait);
        let raw: String = self
            .conn
            .hget(&storage_key, record_field())
            .map_err(|_| INVALID)?;
        let mut custody: M24WakeCustody = decode(&storage_key, &raw)?;
        if !resume_matches(&custody, resume)
            || resume.target.subject != custody.request.binding.native.subject
        {
            return Err(INVALID);
        }
        if let Some(original) = custody.resumed.as_ref() {
            return if original == resume {
                Ok(M24ResumeOutcome {
                    custody,
                    replayed: true,
                })
            } else {
                Err(INVALID)
            };
        }
        let Some((current, fences)) =
            self.current_registration_with_fences(&custody.request.binding.queue)?
        else {
            return Err(INVALID);
        };
        if current.binding != custody.request.binding {
            return Err(INVALID);
        }
        let expected = raw;
        custody.resumed = Some(resume.clone());
        let updated = encode(&custody);
        self.replace_record_with_fences(&storage_key, &expected, &updated, fences)?;
        Ok(M24ResumeOutcome {
            custody,
            replayed: false,
        })
    }

    fn replace_record(
        &mut self,
        key: &str,
        expected: &str,
        updated: &str,
        binding: &RegistrationBindingRef,
    ) -> Result<()> {
        let Some((current, fences)) = self.current_registration_with_fences(&binding.queue)? else {
            return Err(INVALID);
        };
        if current.binding != *binding {
            return Err(INVALID);
        }
        self.replace_record_with_fences(key, expected, updated, fences)
    }

    fn replace_record_with_fences(
        &mut self,
        key: &str,
        expected: &str,
        updated: &str,
        mut fences: Vec<(String, PublicationFence)>,
    ) -> Result<()> {
        let mut transaction = redis::pipe();
        transaction.atomic();
        transaction
            .cmd("HSET")
            .arg(key)
            .arg(record_field())
            .arg(updated)
            .ignore();
        fences.push((
            key.to_owned(),
            PublicationFence::HashFieldEquals {
                field: record_field().into(),
                value: expected.into(),
            },
        ));
        self.execute_machine_handoff(&transaction, &fences)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Address, AgentName, Target};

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
        let native = GenerationRef {
            subject: identity("native-session", "native-owner", "session-01"),
            generation: identity("generation", "native-owner", "generation-01"),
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
            due_input: identity("ix://agent-ix/ix-build/E165", "ix-build", "terminal-01"),
            due_evidence: [
                identity("runtime-read", RUNTIME_M24, "due-read-01"),
                identity(
                    "terminal-selector",
                    "ix://agent-ix/ix-runtime/M24",
                    "selector-01",
                ),
            ],
            due_source: RuntimeM24DueSource::Build {
                terminal_selector: identity("terminal-selector", RUNTIME_M24, "selector-01"),
                terminal_event: identity("ix://agent-ix/ix-build/E165", "ix-build", "terminal-01"),
            },
            binding: RegistrationBindingRef {
                identity: identity("registration", "ix://agent-ix/ix-relay/M16", "reg-01"),
                revision: 7,
                address: Address::new("host-a", "ix-relay", Some("code")),
                native,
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

    fn custody(request: M24WakeRequest) -> M24WakeCustody {
        let key = delivery_key(&request);
        M24WakeCustody {
            version: 1,
            claim_event: claim_event_ref(&key),
            claim: claim_ref(&key),
            request,
            delivery_key: key,
            receipt: Some(identity(E376, RELAY_M24, "message-01")),
            message_id: Some("message-01".into()),
            resumed: None,
        }
    }

    fn resume(custody: &M24WakeCustody) -> RuntimeM24Resume {
        RuntimeM24Resume {
            event: identity(
                E126,
                RUNTIME_M24,
                &format!(
                    "{}:{}{}:9",
                    custody.request.original_wait.issuer.len(),
                    custody.request.original_wait.issuer,
                    custody.request.original_wait.id
                ),
            ),
            input: identity(NATIVE_RESUME, RUNTIME_M24, "native-resume-01"),
            wait: custody.request.wait.clone(),
            evidence: [
                identity("native-turn", "native-owner", "turn-01"),
                custody.claim.clone(),
                custody.receipt.clone().unwrap(),
                identity("runtime-read", RUNTIME_M24, "read-01"),
            ],
            target: custody.request.binding.native.clone(),
        }
    }

    #[test]
    fn runtime_t15_publication_matches_exact_wait_claim_receipt_and_generation() {
        let custody = custody(request());
        let resume = resume(&custody);
        assert!(resume_matches(&custody, &resume));

        let mut wrong_order = resume.clone();
        wrong_order.evidence.swap(1, 2);
        assert!(!resume_matches(&custody, &wrong_order));

        let mut wrong_wait = resume.clone();
        wrong_wait.wait.id.push_str("-other");
        assert!(!resume_matches(&custody, &wrong_wait));

        let mut wrong_generation = resume;
        wrong_generation.target.generation.id.push_str("-other");
        assert!(!resume_matches(&custody, &wrong_generation));
    }

    #[test]
    fn m24_request_requires_runtime_derived_wait_and_bound_message_target() {
        let request = request();
        assert!(request.validate().is_ok());

        let mut wrong_wait = request.clone();
        wrong_wait.wait.id.push_str("-other");
        assert!(wrong_wait.validate().is_err());

        let mut wrong_target = request;
        wrong_target.message.to = Target::Agent("other-queue".parse().unwrap());
        assert!(wrong_target.validate().is_err());
    }

    #[test]
    fn m24_request_refuses_a_due_publication_for_another_original_wait() {
        let mut wrong_due = request();
        wrong_due.due.id = "other-wait:8".into();
        assert!(wrong_due.validate().is_err());

        let mut request = request();
        request.due_input.id.push_str("-other");
        assert!(request.validate().is_err());
    }
}
