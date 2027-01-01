// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2027 Agent-IX
//! One immutable genuine acquisition, separate from enrollment candidates.

use std::sync::Mutex;

use relay_core::{
    directory,
    directory_observation::{
        DirectoryObservation, DirectoryObservationOwner, DomainReadback, LocalWatcherBinding,
        ObservationAttempt, ObservationRequest, ObservationResult, SourceAssociation, SourceDomain,
    },
    machine::{Actor, AuthorityEvidence, EvidenceGap, EvidenceRef, IdentityRef},
    registration::PaneLocator,
};

use crate::herdr::{Layout, ProcessError};

#[derive(Debug, Default)]
struct State {
    binding: Option<LocalWatcherBinding>,
    frame: Option<(
        ObservationRequest,
        Result<DirectoryObservation, EvidenceGap>,
    )>,
}

/// A single actual local reader capability; clones of RealHerdr share this cut.
#[derive(Debug, Default)]
pub(crate) struct LocalDirectorySource {
    state: Mutex<State>,
}

pub(crate) struct Acquisition {
    pub(crate) layout: Result<Layout, ProcessError>,
    pub(crate) source: Option<IdentityRef>,
}

impl LocalDirectorySource {
    /// Policy identities are expected bindings; actual host and source instance
    /// come from this local reader, never MachineView or caller metadata.
    pub(crate) fn bind(&self, policy: &directory::Policy) {
        let (Some(watcher), Some(topology_owner)) = (&policy.watcher, &policy.topology_owner)
        else {
            return;
        };
        let Ok(host) = relay_core::directory_observation::physical_local_host() else {
            return;
        };
        if let Ok(mut state) = self.state.lock()
            && state.binding.is_none()
        {
            state.binding = Some(LocalWatcherBinding {
                host,
                watcher: watcher.clone(),
                topology_owner: topology_owner.clone(),
                source_instance: IdentityRef {
                    kind: "local_topology_source_instance".into(),
                    issuer: topology_owner.id.clone(),
                    id: uuid::Uuid::new_v4().to_string(),
                },
            });
        }
    }

    /// Retain the actual read. A native-domain roster must come from its own
    /// reader; known registrations are never supplied as that roster.
    pub(crate) fn capture(
        &self,
        attempt: &ObservationAttempt,
        layout: Result<Layout, ProcessError>,
        native: Result<(DomainReadback, Vec<SourceAssociation>), EvidenceGap>,
    ) -> Acquisition {
        let local = match self.local_binding() {
            Ok(local) if local == attempt.local => local,
            _ => {
                return Acquisition {
                    layout,
                    source: None,
                };
            }
        };
        let source = IdentityRef {
            kind: "local_topology_frame".into(),
            issuer: local.topology_owner.id.clone(),
            id: uuid::Uuid::new_v4().to_string(),
        };
        let request = ObservationRequest {
            attempt: attempt.clone(),
            source: source.clone(),
        };
        let reference = EvidenceRef {
            identity: source.clone(),
            subject: attempt.subject.clone(),
            revision: attempt.generation,
            generation: None,
        };
        let result = match &layout {
            Err(_) => Ok(ObservationResult::Failed {
                gap: gap(
                    "actual_local_Herdr_acquisition_failed",
                    Some(attempt.subject.clone()),
                ),
            }),
            Ok(layout) => self.complete(attempt, layout, &reference, native),
        }
        .map(|result| DirectoryObservation {
            request: request.clone(),
            authority: AuthorityEvidence {
                reference: EvidenceRef {
                    identity: IdentityRef {
                        kind: "watcher_acquisition".into(),
                        issuer: local.watcher.id.clone(),
                        id: source.id.clone(),
                    },
                    subject: attempt.subject.clone(),
                    revision: attempt.expected_revision,
                    generation: None,
                },
                actor: local.watcher,
                role: Actor::Watcher,
                scope: attempt.subject.clone(),
            },
            reference,
            result,
        });
        if let Ok(mut state) = self.state.lock() {
            state.frame = Some((request, result));
        }
        Acquisition {
            layout,
            source: Some(source),
        }
    }

    fn complete(
        &self,
        attempt: &ObservationAttempt,
        layout: &Layout,
        reference: &EvidenceRef,
        native: Result<(DomainReadback, Vec<SourceAssociation>), EvidenceGap>,
    ) -> Result<ObservationResult, EvidenceGap> {
        let view = layout.view.as_ref().ok_or_else(|| {
            gap(
                "genuine_Herdr_frame_unavailable",
                Some(attempt.subject.clone()),
            )
        })?;
        if view.dropped != 0 || view.machine != attempt.local.host {
            return Err(gap(
                "genuine_Herdr_frame_incomplete",
                Some(attempt.subject.clone()),
            ));
        }
        let mut associations = Vec::new();
        for agent in &view.agents {
            let session = agent.session_id.as_ref().ok_or_else(|| {
                gap(
                    "source_native_session_unresolved",
                    Some(attempt.subject.clone()),
                )
            })?;
            let place = layout.places.get(&agent.pane_id).ok_or_else(|| {
                gap(
                    "source_pane_location_unresolved",
                    Some(attempt.subject.clone()),
                )
            })?;
            let ids = place.herdr_ids.as_ref().ok_or_else(|| {
                gap(
                    "source_pane_coordinates_unresolved",
                    Some(attempt.subject.clone()),
                )
            })?;
            if &ids.session_id != session
                || ids.workspace != agent.workspace_id
                || ids.tab != agent.tab_id
                || ids.pane != agent.pane_id
            {
                return Err(gap(
                    "source_pane_association_inconsistent",
                    Some(attempt.subject.clone()),
                ));
            }
            let address = format!("{}:{}:{}", attempt.local.host, place.workspace, place.tab)
                .parse()
                .map_err(|_| gap("source_address_invalid", Some(attempt.subject.clone())))?;
            associations.push(SourceAssociation {
                domain: SourceDomain::Herdr,
                session: session.clone(),
                address,
                pane: Some(PaneLocator {
                    machine: attempt.local.host.clone(),
                    workspace: ids.workspace.clone(),
                    tab: ids.tab.clone(),
                    pane: ids.pane.clone(),
                }),
            });
        }
        let (native_read, native_sessions) = native?;
        associations.extend(native_sessions);
        let mut herdr_reference = reference.clone();
        herdr_reference.identity.kind = "complete_local_Herdr_read".into();
        Ok(ObservationResult::Complete {
            domains: vec![
                DomainReadback {
                    domain: SourceDomain::Herdr,
                    reference: herdr_reference,
                },
                native_read,
            ],
            associations,
        })
    }
}

impl DirectoryObservationOwner for LocalDirectorySource {
    fn local_binding(&self) -> Result<LocalWatcherBinding, EvidenceGap> {
        self.state
            .lock()
            .map_err(|_| gap("local_source_unreadable", None))?
            .binding
            .clone()
            .ok_or_else(|| gap("local_source_binding_unknown", None))
    }
    fn qualify(&self, request: &ObservationRequest) -> Result<DirectoryObservation, EvidenceGap> {
        let state = self.state.lock().map_err(|_| {
            gap(
                "local_source_unreadable",
                Some(request.attempt.subject.clone()),
            )
        })?;
        match &state.frame {
            Some((original, result)) if original == request => result.clone(),
            _ => Err(gap(
                "exact_acquired_frame_unavailable",
                Some(request.attempt.subject.clone()),
            )),
        }
    }
}

pub(crate) fn native_coverage_unknown(subject: &IdentityRef) -> EvidenceGap {
    EvidenceGap { cause: "NativeCoverageUnknown".into(), owner: "M26/Runtime actual complete provider-roster owner; per-registration readback is insufficient".into(), subject: Some(subject.clone()) }
}

fn gap(cause: &str, subject: Option<IdentityRef>) -> EvidenceGap {
    EvidenceGap {
        cause: cause.into(),
        owner: "actual local Herdr source".into(),
        subject,
    }
}
