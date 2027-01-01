// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Private exact native credential custody. This store cannot grant M16 Live,
//! publish M15 or infer provider termination from token possession.

use ix_trace_rs::implements;
use redis::Commands;

use super::{Relay, decode, encode, inflight::script, openshell_run_token_verifier};
use crate::{
    AgentName, OpenShellRegistration, Result,
    machine::{EvidenceRef, RegistrationBindingRef, Rejection, RejectionCode},
};

pub(super) type NativeCredentialCut = (
    RegistrationBindingRef,
    Vec<(String, super::PublicationFence)>,
);

fn qualified(
    reference: &EvidenceRef,
    binding: &RegistrationBindingRef,
    owner: Option<&crate::machine::IdentityRef>,
) -> bool {
    owner.is_some_and(|owner| reference.identity.issuer == owner.id)
        && reference.subject == binding.identity
        && reference.generation.as_ref() == Some(&binding.native)
        && reference.revision <= binding.revision
}

fn refusal(cause: &'static str) -> crate::Error {
    Rejection::new(RejectionCode::EvidenceUnknown, cause).into()
}

impl Relay {
    #[implements("FR-19430-AC-8", "FR-1576-AC-2")]
    pub(super) fn commit_native_credentials(
        &mut self,
        queue: &AgentName,
        proposed: &OpenShellRegistration,
        prior_token: Option<&str>,
    ) -> Result<()> {
        let Some((binding, fences)) = self.native_credential_cut(queue)? else {
            return Err(refusal(
                "native credential store has no exact admitted generation",
            ));
        };
        if self.machine_native_target(queue)?.as_ref() != Some(&proposed.recipient) {
            return Err(refusal(
                "native credential target differs from its owning generation",
            ));
        }
        let key = self.keys.openshell_recipients_key();
        let proof_field = format!("proof:{queue}");
        let (old, original_proof): (Option<String>, Option<String>) = redis::pipe()
            .hget(&key, queue.as_str())
            .hget(&key, &proof_field)
            .query(&mut self.conn)?;
        if let Some(raw) = &old {
            let proof: EvidenceRef = decode(
                &key,
                original_proof.as_deref().ok_or_else(|| {
                    refusal("native credential store has no qualified original proof")
                })?,
            )?;
            let owner = self
                .machine_policies
                .registration
                .as_ref()
                .and_then(|policy| policy.native_owner.as_ref());
            if !qualified(&proof, &binding, owner) {
                return Err(refusal(
                    "native credential store belongs to another original generation",
                ));
            }
            let current: OpenShellRegistration = decode(&key, raw)?;
            if current.recipient != proposed.recipient || current.exec_env != proposed.exec_env {
                return Err(Rejection::new(
                    RejectionCode::IdentityConflict,
                    "native credential store changed its original target or approved environment",
                )
                .into());
            }
            if current.run_token_verifier.is_some()
                && (proposed.run_token_verifier.is_none()
                    || current.run_token_verifier == proposed.run_token_verifier)
            {
                return Ok(());
            }
            if current.run_token_verifier.is_some()
                && prior_token.map(openshell_run_token_verifier) != current.run_token_verifier
            {
                return Err(Rejection::new(
                    RejectionCode::Blocked,
                    "native credential rotation requires its exact current run token",
                )
                .into());
            }
            if current == *proposed {
                return Ok(());
            }
        }
        let proof = self
            .registration_owner
            .qualify_native_credential(&proposed.recipient, &binding)
            .map_err(|gap| {
                let mut rejection = Rejection::new(
                    RejectionCode::EvidenceUnknown,
                    "native credential owner qualification unavailable",
                );
                rejection.gaps.push(gap);
                rejection
            })?;
        proof.identity.validate()?;
        proof.subject.validate()?;
        let owner = self
            .machine_policies
            .registration
            .as_ref()
            .and_then(|policy| policy.native_owner.as_ref());
        if !qualified(&proof, &binding, owner) || proof.revision != binding.revision {
            return Err(refusal(
                "native credential qualification is outside the exact current generation",
            ));
        }
        let encoded = encode(proposed);
        if encoded.len() > 1024 * 1024 || proposed.exec_env.len() > 128 {
            return Err(refusal(
                "native credential record exceeds its bounded private format",
            ));
        }
        let command = script(
            include_str!("lua/common.lua"),
            r"
if not machine_cut_valid(KEYS[1], ARGV[1]) then return 0 end
if not readable(KEYS[2], 'hash') then return -1 end
local old = redis.call('HGET', KEYS[2], ARGV[2])
if (old or '') ~= ARGV[3] then return 0 end
if (redis.call('HGET', KEYS[2], ARGV[5]) or '') ~= ARGV[7] then return 0 end
redis.call('HSET', KEYS[2], ARGV[2], ARGV[4], ARGV[5], ARGV[6])
return 1
",
        );
        let status: i64 = redis::cmd("EVAL")
            .arg(command)
            .arg(2)
            .arg(self.keys.machine_authority_key())
            .arg(&key)
            .arg(encode(&fences))
            .arg(queue.as_str())
            .arg(old.as_deref().unwrap_or(""))
            .arg(encoded)
            .arg(proof_field)
            .arg(encode(&proof))
            .arg(original_proof.as_deref().unwrap_or(""))
            .query(&mut self.conn)?;
        if status != 1 {
            return Err(Rejection::new(
                RejectionCode::StaleRevision,
                "native generation or original credential changed before credential commit",
            )
            .into());
        }
        Ok(())
    }

    pub(super) fn private_native_credentials(
        &mut self,
        queue: &AgentName,
    ) -> Result<Option<OpenShellRegistration>> {
        let Some((binding, _)) = self.native_credential_cut(queue)? else {
            return Ok(None);
        };
        let Some(target) = self.machine_native_target(queue)? else {
            return Ok(None);
        };
        let key = self.keys.openshell_recipients_key();
        let (raw, proof): (Option<String>, Option<String>) = redis::pipe()
            .hget(&key, queue.as_str())
            .hget(&key, format!("proof:{queue}"))
            .query(&mut self.conn)?;
        let (Some(raw), Some(proof)) = (raw, proof) else {
            return Ok(None);
        };
        let record: OpenShellRegistration = decode(&key, &raw)?;
        let proof: EvidenceRef = decode(&key, &proof)?;
        let owner = self
            .machine_policies
            .registration
            .as_ref()
            .and_then(|policy| policy.native_owner.as_ref());
        if record.recipient != target || !qualified(&proof, &binding, owner) {
            return Err(refusal(
                "private native credentials have no qualified exact generation",
            ));
        }
        for value in &record.exec_env {
            value.validate()?;
        }
        if let Some(profile) = &record.client_profile {
            profile.validate()?;
        }
        Ok(Some(record))
    }
}
