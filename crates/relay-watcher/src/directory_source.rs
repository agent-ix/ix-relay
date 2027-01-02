// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2027 Agent-IX
//! One immutable genuine acquisition, separate from enrollment candidates.

use ix_trace_rs::implements;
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
    #[implements("FR-1575-AC-1")]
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
    #[implements("FR-1575-AC-1", "FR-1575-AC-4")]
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
        if self.state.lock().is_ok_and(|state| {
            state
                .frame
                .as_ref()
                .is_some_and(|(request, _)| request.attempt.generation >= attempt.generation)
        }) {
            return Acquisition {
                layout,
                source: None,
            };
        }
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
        let local = self
            .state
            .lock()
            .map_err(|_| gap("local_source_unreadable", None))?
            .binding
            .clone()
            .ok_or_else(|| gap("local_source_binding_unknown", None))?;
        if relay_core::directory_observation::physical_local_host()? != local.host {
            return Err(gap("physical_host_changed_from_bound_source", None));
        }
        Ok(local)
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

#[cfg(test)]
mod tests {
    use std::{
        sync::{Arc, Mutex},
        time::Duration,
    };

    use ix_trace_rs::trace;
    use relay_core::{
        DirectoryRead, MachineName,
        directory_observation::{DirectoryObservationOwner, DomainReadback, SourceDomain},
        machine::{EvidenceRef, RejectionCode},
    };

    use super::*;
    use crate::stranded::tests::fixture::{NativeRecord, QualifiedBus, id, policies};

    struct Lists {
        empty: bool,
        calls: Arc<Mutex<Vec<Vec<String>>>>,
    }
    impl herdr_cli::ProcessRunner for Lists {
        fn run(
            &self,
            program: &str,
            args: &[&str],
            _timeout: Duration,
        ) -> Result<herdr_cli::Output, ProcessError> {
            assert_eq!(program, "herdr");
            self.calls
                .lock()
                .unwrap()
                .push(args.iter().map(|arg| (*arg).to_owned()).collect());
            let value = match args {
                ["agent", "list"] if self.empty => serde_json::json!({"result":{"agents":[]}}),
                ["agent", "list"] => {
                    serde_json::json!({"result":{"agents":[{"agent":"claude","agent_session":{"agent":"claude","kind":"id","source":"controlled-native-owner","value":"source-native"},"agent_status":"idle","pane_id":"w1:p1","tab_id":"w1:t1","workspace_id":"w1"}]}})
                }
                ["workspace", "list"] => {
                    serde_json::json!({"result":{"workspaces":[{"workspace_id":"w1","label":"work","tab_count":2}]}})
                }
                ["tab", "list"] => {
                    serde_json::json!({"result":{"tabs":[{"tab_id":"w1:t1","label":"code"}]}})
                }
                _ => panic!("unexpected remote/profile/source command: {args:?}"),
            };
            Ok(herdr_cli::Output {
                status_code: 0,
                success: true,
                stdout: serde_json::to_vec(&value).unwrap(),
                stderr: Vec::new(),
            })
        }
    }
    fn provider_empty(attempt: &ObservationAttempt) -> (DomainReadback, Vec<SourceAssociation>) {
        // An independent controlled provider models an actually empty native-only domain.
        // This is neither M16 inventory nor qualification of the production M26 backend.
        (
            DomainReadback {
                domain: SourceDomain::Native,
                reference: EvidenceRef {
                    identity: id(
                        "provider_roster_read",
                        "native-owner",
                        &uuid::Uuid::new_v4().to_string(),
                    ),
                    subject: attempt.subject.clone(),
                    revision: attempt.generation,
                    generation: None,
                },
            },
            Vec::new(),
        )
    }

    #[test]
    #[trace("FR-1575-AC-1", "FR-1575-AC-4", "FR-036-AC-9")]
    fn genuine_three_list_frame_drives_publication_and_original_replay_without_new_source_read() {
        let host = relay_core::directory_observation::physical_local_host().unwrap();
        let mut world = QualifiedBus::new("genuine-source-publication");
        let source = Arc::new(LocalDirectorySource::default());
        source.bind(&policies().directory.unwrap());
        world.bus.relay.install_directory_owner(source.clone());
        let attempt = world.bus.relay.begin_directory_observation(&host).unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let (layout, dropped) = crate::herdr::read_layout(
            Lists {
                empty: false,
                calls: calls.clone(),
            },
            &host,
            Duration::from_secs(1),
        )
        .unwrap();
        assert_eq!(dropped, 0);
        assert_eq!(calls.lock().unwrap().len(), 3);
        let acquired = source.capture(&attempt, Ok(layout), Ok(provider_empty(&attempt)));
        let source_id = acquired.source.unwrap();
        let layout = acquired.layout.unwrap();
        let metadata = relay_ops::enrollment::registrations(layout.view.as_ref().unwrap())
            .unwrap()
            .remove(0);
        let record = NativeRecord::new(metadata);
        let live = world.live(&record);
        assert!(
            world
                .bus
                .relay
                .publish_directory(&attempt, &source_id, std::slice::from_ref(&record.metadata))
                .unwrap()
        );
        let DirectoryRead::Unique(recipient) = world
            .bus
            .relay
            .directory_recipient(&live.binding.address)
            .unwrap()
        else {
            panic!("actual qualified source plus current M16 must resolve Unique");
        };
        assert_eq!(recipient.proof.binding.as_ref(), Some(&live.binding));
        let original_request = ObservationRequest {
            attempt: attempt.clone(),
            source: source_id.clone(),
        };
        let next = world.bus.relay.begin_directory_observation(&host).unwrap();
        let unknown = source.capture(
            &next,
            Ok(Layout::default()),
            Err(native_coverage_unknown(&next.subject)),
        );
        assert!(unknown.source.is_some());
        assert!(source.qualify(&original_request).is_err());
        let before = world.hash();
        assert!(
            world
                .bus
                .relay
                .publish_directory(&attempt, &source_id, std::slice::from_ref(&record.metadata))
                .unwrap()
        );
        assert_eq!(world.hash(), before);
        assert_eq!(
            calls.lock().unwrap().len(),
            3,
            "replay reads canonical source/result, not another provider snapshot"
        );
    }

    #[test]
    #[trace("FR-1575-AC-1", "FR-1575-AC-4")]
    fn genuine_empty_local_domains_prove_absence_but_foreign_and_missing_native_domains_do_not() {
        let host = relay_core::directory_observation::physical_local_host().unwrap();
        let mut world = QualifiedBus::new("genuine-empty-source");
        let source = Arc::new(LocalDirectorySource::default());
        source.bind(&policies().directory.unwrap());
        world.bus.relay.install_directory_owner(source.clone());
        let before = world.bus.keys();
        let foreign: MachineName = format!("{host}-unobserved").parse().unwrap();
        assert!(
            matches!(world.bus.relay.begin_directory_observation(&foreign), Err(relay_core::Error::Machine(ref rejection)) if rejection.code == RejectionCode::EvidenceUnknown)
        );
        assert_eq!(
            world.bus.keys(),
            before,
            "foreign empty input cannot allocate a fence"
        );
        let attempt = world.bus.relay.begin_directory_observation(&host).unwrap();
        let (layout, dropped) = crate::herdr::read_layout(
            Lists {
                empty: true,
                calls: Arc::new(Mutex::new(Vec::new())),
            },
            &host,
            Duration::from_secs(1),
        )
        .unwrap();
        assert_eq!(dropped, 0);
        let missing = source.capture(
            &attempt,
            Ok(layout.clone()),
            Err(native_coverage_unknown(&attempt.subject)),
        );
        let before = world.hash();
        assert!(
            matches!(world.bus.relay.publish_directory(&attempt, &missing.source.unwrap(), &[]), Err(relay_core::Error::Machine(ref rejection)) if rejection.code == RejectionCode::EvidenceUnknown && rejection.gaps.iter().any(|gap| gap.cause == "NativeCoverageUnknown"))
        );
        assert_eq!(world.hash(), before);
        let next = world.bus.relay.begin_directory_observation(&host).unwrap();
        let (fresh_layout, _) = crate::herdr::read_layout(
            Lists {
                empty: true,
                calls: Arc::new(Mutex::new(Vec::new())),
            },
            &host,
            Duration::from_secs(1),
        )
        .unwrap();
        let complete = source.capture(&next, Ok(fresh_layout), Ok(provider_empty(&next)));
        assert!(
            world
                .bus
                .relay
                .publish_directory(&next, &complete.source.unwrap(), &[])
                .unwrap()
        );
        let address = format!("{host}:work:absent").parse().unwrap();
        assert!(matches!(
            world.bus.relay.directory_recipient(&address).unwrap(),
            DirectoryRead::Absent
        ));
    }
}
