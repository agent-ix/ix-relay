// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2027 Agent-IX
//! Controlled source-port fixture; it never reads publication candidates or M16.
#![expect(
    clippy::expect_used,
    reason = "controlled source fixture poisoning must fail a component test"
)]

use std::collections::BTreeMap;
use std::sync::{
    Mutex,
    atomic::{AtomicU64, Ordering},
};

use crate::{
    directory_observation::{
        DirectoryObservation, DirectoryObservationOwner, DomainReadback, LocalWatcherBinding,
        ObservationAttempt, ObservationRequest, ObservationResult, SourceAssociation, SourceDomain,
    },
    machine::{self, Actor, AuthorityEvidence, EvidenceGap, EvidenceRef, IdentityRef},
};

/// A synthetic independently maintained provider/Herdr roster for component tests.
/// This qualifies a port contract, never an actual native provider or watcher.
pub struct DirectorySource {
    local: LocalWatcherBinding,
    native_owner: IdentityRef,
    roster: Mutex<Vec<SourceAssociation>>,
    frame: Mutex<Option<DirectoryObservation>>,
    next: AtomicU64,
    unresolved: Mutex<BTreeMap<crate::SessionId, EvidenceGap>>,
}

impl DirectorySource {
    /// Explicit fixture source capability and independently owned native domain.
    pub fn new(local: LocalWatcherBinding, native_owner: IdentityRef) -> Self {
        Self {
            local,
            native_owner,
            roster: Mutex::new(Vec::new()),
            frame: Mutex::new(None),
            next: AtomicU64::new(0),
            unresolved: Mutex::new(BTreeMap::new()),
        }
    }
    /// Record an independently supplied source fact before any publication call.
    pub fn observe(&self, association: SourceAssociation) {
        self.unresolved
            .lock()
            .expect("source gaps")
            .remove(&association.session);
        let mut roster = self.roster.lock().expect("controlled source roster");
        roster.retain(|old| old.session != association.session);
        roster.push(association);
    }
    /// Retain a genuine unresolved source entry instead of filtering it to absence.
    pub fn unresolved(&self, session: crate::SessionId, gap: EvidenceGap) {
        self.unresolved
            .lock()
            .expect("source gaps")
            .insert(session, gap);
    }
    /// Acquire one immutable complete snapshot of the controlled source domains.
    pub fn acquire(&self, attempt: &ObservationAttempt) -> Result<IdentityRef, EvidenceGap> {
        self.capture(attempt, None)
    }
    /// Acquire one actual controlled failure for the exact admitted refresh.
    pub fn fail(
        &self,
        attempt: &ObservationAttempt,
        gap: EvidenceGap,
    ) -> Result<IdentityRef, EvidenceGap> {
        self.capture(attempt, Some(gap))
    }
    fn capture(
        &self,
        attempt: &ObservationAttempt,
        failure: Option<EvidenceGap>,
    ) -> Result<IdentityRef, EvidenceGap> {
        if attempt.local != self.local {
            return Err(gap());
        }
        let mut source = machine::derived_identity(
            &self.local.source_instance,
            &self.next.fetch_add(1, Ordering::Relaxed).to_string(),
        );
        source.issuer = self.local.topology_owner.id.clone();
        let reference = |issuer: &IdentityRef, label: &str, revision| EvidenceRef {
            identity: IdentityRef {
                kind: label.into(),
                issuer: issuer.id.clone(),
                id: source.id.clone(),
            },
            subject: attempt.subject.clone(),
            revision,
            generation: None,
        };
        let result = match failure {
            Some(gap) => ObservationResult::Failed { gap },
            None => {
                if let Some(gap) = self.unresolved.lock().expect("source gaps").values().next() {
                    return Err(gap.clone());
                }
                ObservationResult::Complete {
                    domains: vec![
                        DomainReadback {
                            domain: SourceDomain::Herdr,
                            reference: reference(
                                &self.local.topology_owner,
                                "herdr_domain_read",
                                attempt.generation,
                            ),
                        },
                        DomainReadback {
                            domain: SourceDomain::Native,
                            reference: reference(
                                &self.native_owner,
                                "native_domain_read",
                                attempt.generation,
                            ),
                        },
                    ],
                    associations: self
                        .roster
                        .lock()
                        .expect("independent source snapshot")
                        .clone(),
                }
            }
        };
        let observation = DirectoryObservation {
            request: ObservationRequest {
                attempt: attempt.clone(),
                source: source.clone(),
            },
            authority: AuthorityEvidence {
                reference: reference(
                    &self.local.watcher,
                    "watcher_acquisition",
                    attempt.expected_revision,
                ),
                actor: self.local.watcher.clone(),
                role: Actor::Watcher,
                scope: attempt.subject.clone(),
            },
            reference: EvidenceRef {
                identity: source.clone(),
                subject: attempt.subject.clone(),
                revision: attempt.generation,
                generation: None,
            },
            result,
        };
        *self.frame.lock().expect("immutable acquired frame") = Some(observation);
        Ok(source)
    }
}

impl DirectoryObservationOwner for DirectorySource {
    fn local_binding(&self) -> Result<LocalWatcherBinding, EvidenceGap> {
        Ok(self.local.clone())
    }
    fn qualify(&self, request: &ObservationRequest) -> Result<DirectoryObservation, EvidenceGap> {
        self.frame
            .lock()
            .expect("immutable acquired frame")
            .as_ref()
            .filter(|frame| &frame.request == request)
            .cloned()
            .ok_or_else(gap)
    }
}

fn gap() -> EvidenceGap {
    EvidenceGap {
        cause: "controlled_source_has_no_exact_acquired_frame".into(),
        owner: "independent component source fixture".into(),
        subject: None,
    }
}
