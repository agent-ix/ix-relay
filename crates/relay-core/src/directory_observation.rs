// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2027 Agent-IX
//! Read-only owning source boundary for genuine M15 observations.

#[cfg(any(test, feature = "test-support"))]
pub mod fixture;

use ix_trace_rs::implements;
use serde::{Deserialize, Serialize};

use crate::{
    Address, MachineName, SessionId, directory,
    machine::{
        self, AuthorityEvidence, EvidenceGap, EvidenceRef, IdentityRef, Rejection, RejectionCode,
    },
    registration::PaneLocator,
};

/// Independently qualified local watcher/source binding, not a display label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalWatcherBinding {
    /// Actual local host read at the invoking source boundary.
    pub host: MachineName,
    /// Authenticated watcher instance operating this source capability.
    pub watcher: IdentityRef,
    /// Actual topology evidence owner.
    pub topology_owner: IdentityRef,
    /// Independently issued source-process instance.
    pub source_instance: IdentityRef,
}

/// Ordering/admission scope allocated before the one genuine source read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObservationAttempt {
    /// Actual local source capability checked before allocation.
    pub local: LocalWatcherBinding,
    /// Exact owning publication subject.
    pub subject: IdentityRef,
    /// Allocated observation fence; it is not completeness evidence.
    pub generation: u64,
    /// Expected owning revision before acquisition.
    pub expected_revision: u64,
    /// Stable original publication or failed-acquisition input identity.
    pub event: IdentityRef,
    /// Exact normalized owning contract.
    pub model_revision: String,
    /// Exact admitted refresh, if this acquisition services one.
    pub refresh: Option<directory::Refresh>,
    /// Previous publication scope serviced by this acquisition.
    pub publication_generation: Option<u64>,
}

/// Exact immutable source frame requested from the installed actual owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObservationRequest {
    /// Original admission and local/source coordinates.
    pub attempt: ObservationAttempt,
    /// Actual frame identity issued by the source, never the candidate array.
    pub source: IdentityRef,
}

/// Relevant source domains; known M16 rows are not a provider inventory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceDomain {
    /// Genuine local Herdr agent/workspace/tab read.
    Herdr,
    /// Actual native-only provider roster read.
    Native,
}

/// One actual complete domain readback, including genuine positive absence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DomainReadback {
    /// Exact provider domain covered by this read.
    pub domain: SourceDomain,
    /// Attributable original read and its exact observation scope.
    pub reference: EvidenceRef,
}

/// Source-issued association; native generation is joined independently at M16.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceAssociation {
    /// Actual domain that observed this session.
    pub domain: SourceDomain,
    /// Genuine native session association supplied by that source.
    pub session: SessionId,
    /// Observed canonical lane labels.
    pub address: Address,
    /// Actual source-issued pane coordinates, absent for native-only sessions.
    pub pane: Option<PaneLocator>,
}

/// Qualified result of one genuine acquisition, with no fabricated empty cut.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ObservationResult {
    /// Every relevant domain actually read successfully, including all entries.
    Complete {
        /// Exactly one actual readback for each relevant domain.
        domains: Vec<DomainReadback>,
        /// Every relevant genuine session/location association.
        associations: Vec<SourceAssociation>,
    },
    /// Actual authenticated acquisition failure, not missing configuration.
    Failed {
        /// Actual source failure for this exact attempt/refresh.
        gap: EvidenceGap,
    },
}

/// Exact authenticated source value retained with the canonical M15 receipt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DirectoryObservation {
    /// Exact attempt/source requested, unchanged after acquisition.
    pub request: ObservationRequest,
    /// Actual authenticated owning watcher proof.
    pub authority: AuthorityEvidence,
    /// Actual topology frame reference.
    pub reference: EvidenceRef,
    /// Complete relevant read or attributable actual failure.
    pub result: ObservationResult,
}

impl DirectoryObservation {
    /// Check complete relevant source readbacks against the exact publication.
    #[implements("FR-1575-AC-1", "FR-1575-AC-4")]
    pub fn validate_publication(
        &self,
        event: &directory::Event,
        policy: &directory::Policy,
    ) -> Result<(), Rejection> {
        self.validate_scope(event, policy)?;
        let directory::Input::DirectoryPublished(publication) = &event.input else {
            return Err(incomplete());
        };
        let ObservationResult::Complete {
            domains,
            associations,
        } = &self.result
        else {
            return Err(incomplete());
        };
        let attempt = &self.request.attempt;
        if publication.host != attempt.local.host
            || publication.generation != attempt.generation
            || publication.watcher != attempt.local.watcher
            || publication.coverage
                != (directory::Coverage::Complete {
                    host: publication.host.clone(),
                    proof: self.reference.clone(),
                })
            || domains.len() != 2
            || associations.len() != publication.bindings.len()
            || [SourceDomain::Herdr, SourceDomain::Native]
                .iter()
                .any(|domain| domains.iter().filter(|read| read.domain == *domain).count() != 1)
            || domains.iter().any(|read| {
                read.reference.identity.validate().is_err()
                    || read.reference.subject != attempt.subject
                    || read.reference.revision != attempt.generation
                    || read.reference.generation.is_some()
                    || (read.domain == SourceDomain::Herdr
                        && read.reference.identity.issuer != attempt.local.topology_owner.id)
            })
        {
            return Err(incomplete());
        }
        for (offset, source) in associations.iter().enumerate() {
            if source.address.server() != publication.host.as_str()
                || associations[..offset]
                    .iter()
                    .any(|previous| previous.session == source.session)
                || (source.domain == SourceDomain::Herdr) != source.pane.is_some()
                || source
                    .pane
                    .as_ref()
                    .is_some_and(|pane| pane.machine != publication.host)
                || publication
                    .bindings
                    .iter()
                    .filter(|binding| {
                        binding.native.subject.id == source.session.as_str()
                            && binding.address == source.address
                    })
                    .count()
                    != 1
            {
                return Err(incomplete());
            }
        }
        Ok(())
    }

    /// Check an actual failed acquisition for this exact admitted refresh/scope.
    #[implements("FR-1575-AC-1", "FR-1575-AC-4")]
    pub fn validate_failure(
        &self,
        event: &directory::Event,
        policy: &directory::Policy,
    ) -> Result<(), Rejection> {
        self.validate_scope(event, policy)?;
        let directory::Input::DirectoryRefreshFailed(failure) = &event.input else {
            return Err(incomplete());
        };
        let ObservationResult::Failed { gap } = &self.result else {
            return Err(incomplete());
        };
        let attempt = &self.request.attempt;
        if failure.host != attempt.local.host
            || failure.gap != *gap
            || failure.deadline.is_some()
            || failure.refresh.as_ref() != attempt.refresh.as_ref().map(|refresh| &refresh.identity)
            || failure.publication_generation != attempt.publication_generation
        {
            return Err(incomplete());
        }
        Ok(())
    }

    /// Validate source/host/event/model scope; this never qualifies caller arrays.
    #[implements("FR-1575-AC-1", "FR-1575-AC-4")]
    pub fn validate_scope(
        &self,
        event: &directory::Event,
        policy: &directory::Policy,
    ) -> Result<(), Rejection> {
        let attempt = &self.request.attempt;
        let local = &attempt.local;
        if attempt.model_revision != machine::SPEC_REVISION
            || event.model_revision != attempt.model_revision
            || policy.model_revision.as_deref() != Some(machine::SPEC_REVISION)
            || policy.watcher.as_ref() != Some(&local.watcher)
            || policy.topology_owner.as_ref() != Some(&local.topology_owner)
            || local.source_instance.validate().is_err()
            || self.request.source.validate().is_err()
            || attempt.event != event.identity
            || attempt.subject != event.subject
            || attempt.expected_revision != event.expected_revision
            || event.actor != machine::Actor::Watcher
            || event.actor_identity != local.watcher
            || event.identity.issuer != local.watcher.id
            || directory::publication_subject(&local.host, &local.watcher) != attempt.subject
            || self.reference.identity != self.request.source
            || self.reference.identity.issuer != local.topology_owner.id
            || self.reference.subject != attempt.subject
            || self.reference.revision != attempt.generation
            || self.reference.generation.is_some()
            || self.authority.actor != local.watcher
            || self.authority.role != machine::Actor::Watcher
            || self.authority.scope != attempt.subject
            || self.authority.reference.subject != attempt.subject
            || self.authority.reference.revision != attempt.expected_revision
            || self.authority.reference.identity.issuer != local.watcher.id
            || self.authority.reference.generation.is_some()
        {
            return Err(Rejection::new(
                RejectionCode::EvidenceUnknown,
                "owning observation source has a foreign or incomplete scope",
            ));
        }
        Ok(())
    }
}

/// Actual local source capability. Default/missing sources cannot admit work.
pub trait DirectoryObservationOwner: Send + Sync {
    /// Independently establish actual local watcher/host/source coordinates.
    fn local_binding(&self) -> Result<LocalWatcherBinding, EvidenceGap>;
    /// Qualify the exact immutable frame acquired by this owner, never raw rows.
    fn qualify(&self, request: &ObservationRequest) -> Result<DirectoryObservation, EvidenceGap>;
}

/// No source capability is inferred from configuration or native-v1 metadata.
pub struct UnavailableDirectoryOwner;

impl DirectoryObservationOwner for UnavailableDirectoryOwner {
    fn local_binding(&self) -> Result<LocalWatcherBinding, EvidenceGap> {
        Err(unavailable())
    }
    fn qualify(&self, _request: &ObservationRequest) -> Result<DirectoryObservation, EvidenceGap> {
        Err(unavailable())
    }
}

fn unavailable() -> EvidenceGap {
    EvidenceGap {
        cause: "genuine_local_directory_source_unavailable".into(),
        owner: "owning watcher/local topology source".into(),
        subject: None,
    }
}

fn incomplete() -> Rejection {
    Rejection::new(
        RejectionCode::EvidenceUnknown,
        "owning source does not qualify complete coverage or the exact failed acquisition",
    )
}

/// Read the normalized physical host directly; environment aliases confer no authority.
#[implements("FR-1575-AC-1")]
pub fn physical_local_host() -> Result<MachineName, EvidenceGap> {
    MachineName::new(&gethostname::gethostname().to_string_lossy()).map_err(|_| EvidenceGap {
        cause: "physical_local_host_unreadable".into(),
        owner: "actual local topology source".into(),
        subject: None,
    })
}
