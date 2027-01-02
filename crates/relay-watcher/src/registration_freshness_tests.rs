//! Watcher freshness component contracts using independently issued owner records.
//! The qualified port is synthetic; these tests do not qualify a native M26 provider.

use std::{collections::BTreeMap, num::NonZeroUsize, time::Instant};

use ix_trace_rs::trace;
use relay_core::{
    AgentName, Claim, HerdrPlaceIds, MachineName, Message, PaneId, Place, Popper, Registration,
    SessionId, Target,
    machine::{ClockPurpose, Output, RegistrationStatus, Rejection, RejectionCode},
    native_start::RegistrationObservationKind,
    registration::{EffectKind, Kind, State},
};
use relay_ops::find::{HerdrAgent, HerdrTab, HerdrWorkspace, MachineView};

use crate::{
    WatcherState,
    deliver::{DeliverError, Deliverer},
    herdr::{AgentGet, AgentStatus, Herdr, Layout, ProcessError},
    stranded::tests::fixture::{NativeRecord, QualifiedBus},
};

fn host() -> MachineName {
    "hub".parse().unwrap()
}

fn pane() -> PaneId {
    "w1:p1".parse().unwrap()
}

fn metadata(session: Option<&str>, last_seen_ms: i64) -> Registration {
    let session_id = session.map(|value| value.parse::<SessionId>().unwrap());
    Registration {
        name: session_id.as_ref().map_or_else(
            || "identity-unverified-candidate".parse().unwrap(),
            |session| AgentName::for_session(&host(), session),
        ),
        machine: host(),
        kind: relay_core::CLAUDE_KIND.into(),
        session_id: session_id.clone(),
        cwd: None,
        codex_home: None,
        herdr_pane: Some(pane()),
        place: Some(Place {
            workspace: "work".into(),
            tab: "code".into(),
            herdr_ids: session_id.map(|session_id| HerdrPlaceIds {
                workspace: "w1".parse().unwrap(),
                tab: "w1:t1".parse().unwrap(),
                pane: pane(),
                session_id,
                verified_at_ms: 1,
            }),
        }),
        last_seen_ms,
    }
}

fn old_record(world: &mut QualifiedBus) -> NativeRecord {
    let now = world.bus.relay.relay_now_ms().unwrap();
    NativeRecord::new(metadata(
        Some("freshness-native"),
        now - 2 * 24 * 60 * 60 * 1000,
    ))
}

fn committed_metadata(world: &mut QualifiedBus, record: &NativeRecord) -> Registration {
    let current = world
        .bus
        .relay
        .current_registration(&record.metadata.name)
        .unwrap()
        .unwrap();
    assert_eq!(current.binding.native, record.native);
    assert_eq!(
        current.metadata.last_seen_ms,
        current.binding.lease.as_ref().unwrap().started.now_ms
    );
    let mut diagnostic = current.metadata.clone();
    diagnostic.last_seen_ms = record.metadata.last_seen_ms;
    assert_eq!(
        diagnostic, record.metadata,
        "T05 changes only diagnostic freshness while committing its own original P15"
    );
    current.metadata
}

/// Layout/list observations never issue the separately stored native generation.
struct ObservedHerdr {
    layout: Layout,
    occupant: Option<Option<SessionId>>,
}

impl ObservedHerdr {
    fn listed(session: Option<&str>, include_view: bool) -> Self {
        let occupant = session.map(|value| value.parse::<SessionId>().unwrap());
        let mut layout = Layout::default();
        layout.sessions.insert(pane(), occupant.clone());
        if let Some(session) = session {
            layout
                .places
                .insert(pane(), metadata(Some(session), 1).place.unwrap());
        }
        if include_view {
            layout.view = Some(MachineView {
                machine: host(),
                agents: vec![HerdrAgent {
                    kind: relay_core::CLAUDE_KIND.into(),
                    pane_id: pane(),
                    tab_id: "w1:t1".parse().unwrap(),
                    workspace_id: "w1".parse().unwrap(),
                    status: "idle".into(),
                    session_name: None,
                    session_id: occupant.clone(),
                }],
                workspaces: vec![HerdrWorkspace {
                    workspace_id: "w1".parse().unwrap(),
                    label: "work".into(),
                    tab_count: 2,
                }],
                tabs: vec![HerdrTab {
                    tab_id: "w1:t1".parse().unwrap(),
                    label: "code".into(),
                }],
                dropped: 0,
            });
        }
        Self {
            layout,
            occupant: Some(occupant),
        }
    }

    fn gone() -> Self {
        Self {
            layout: Layout::default(),
            occupant: None,
        }
    }
}

impl Herdr for ObservedHerdr {
    fn get(&self, _: &PaneId) -> Result<Option<AgentGet>, ProcessError> {
        Ok(self.occupant.clone().map(|session_id| AgentGet {
            status: AgentStatus::Idle,
            state_change_seq: 1,
            session_id,
        }))
    }

    fn notify(&self, _: &str, _: &str) -> Result<(), ProcessError> {
        Ok(())
    }

    fn layout(&self, _: &MachineName) -> Result<Layout, ProcessError> {
        Ok(self.layout.clone())
    }
}

impl Deliverer for ObservedHerdr {
    fn deliver(&self, _: &PaneId, _: &str) -> Result<(), DeliverError> {
        panic!("freshness observations must not deliver or settle an original")
    }
}

fn refresh(
    world: &mut QualifiedBus,
    herdr: &ObservedHerdr,
    regs: &mut Vec<Registration>,
) -> Vec<String> {
    let mut log = Vec::new();
    assert!(
        crate::refresh_places(
            &mut world.bus.relay,
            herdr,
            regs,
            &host(),
            &mut WatcherState::default(),
            &mut |line| log.push(line),
        )
        .expect("watcher isolates nonconnection owner refusals")
        .is_empty()
    );
    log
}

fn queue_originals(world: &mut QualifiedBus, registration: &Registration) {
    for (text, claim) in [("original in flight", true), ("original queued", false)] {
        let message = Message {
            from: "hub:work:sender".parse().unwrap(),
            to: Target::Agent(registration.name.clone()),
            text: text.into(),
            sent_at_ms: world.bus.relay.relay_now_ms().unwrap(),
            forwarded: false,
            assignment: None,
        };
        let raw = serde_json::to_vec(&message).unwrap();
        world
            .bus
            .relay
            .requeue_front(
                &registration.name,
                &[relay_core::receipts::InboxEntry::try_from(raw.as_slice()).unwrap()],
            )
            .unwrap();
        if claim {
            let popped = world
                .bus
                .relay
                .pop_inbox_budget(
                    &registration.name,
                    NonZeroUsize::MIN,
                    16 * 1024,
                    Claim::new(Popper::Watcher),
                )
                .unwrap();
            assert_eq!(popped.messages.len(), 1);
            assert!(popped.batch.is_some());
        }
    }
}

fn custody(world: &mut QualifiedBus) -> BTreeMap<String, Vec<u8>> {
    world
        .bus
        .keys()
        .into_iter()
        .filter(|key| {
            [
                "inbox:",
                "inflight:",
                "dead:",
                "lease:",
                "claim:",
                "receipt-meta",
                "inbox-meta",
            ]
            .iter()
            .any(|part| key.contains(part))
        })
        .map(|key| {
            let bytes = relay_test_support::canonical_dump(&mut world.bus.raw, &key);
            (key, bytes)
        })
        .collect()
}

fn receipts(world: &mut QualifiedBus) -> Vec<serde_json::Value> {
    world
        .hash()
        .iter()
        .filter(|(field, _)| field.starts_with("event/"))
        .map(|(_, raw)| {
            let stored: serde_json::Value = serde_json::from_str(raw).unwrap();
            stored["value"].clone()
        })
        .collect()
}

fn refusal_for(world: &mut QualifiedBus, registration: &Registration, cause: &str) {
    let observed = serde_json::to_value(registration).unwrap();
    assert!(
        receipts(world).iter().any(|receipt| {
            if receipt["envelope"]["registration"] != observed {
                return false;
            }
            let Ok(refusal) =
                serde_json::from_value::<Rejection>(receipt["committed"]["result"]["Err"].clone())
            else {
                return false;
            };
            refusal.code == RejectionCode::EvidenceUnknown
                && refusal.gaps.iter().any(|gap| gap.cause == cause)
        }),
        "actual immutable observation receipt must retain the named qualification gap: {cause}"
    );
}

fn assert_one_qualified_renewal(
    world: &mut QualifiedBus,
    record: &NativeRecord,
    before: &State,
    earliest: i64,
    latest: i64,
) {
    let current = world.state(record);
    assert_eq!(current.binding.status, RegistrationStatus::Live);
    assert_eq!(current.binding.revision, before.binding.revision + 1);
    assert_eq!(current.binding.identity, before.binding.identity);
    assert_eq!(current.binding.native, record.native);
    assert_eq!(current.binding.queue, before.binding.queue);
    assert_eq!(current.binding.address, before.binding.address);
    assert_eq!(current.pane, before.pane);
    assert_eq!(current.admission, before.admission);
    assert_eq!(current.home, before.home);
    assert_eq!(current.fence, before.fence);
    assert_eq!(current.replacement, before.replacement);
    let original = world
        .bus
        .relay
        .registration_revision_original(&current.binding.identity, current.binding.revision)
        .unwrap()
        .unwrap();
    assert_eq!(original.event.kind, Kind::RegistrationRenewed);
    assert_eq!(original.event.native, record.native);
    assert_eq!(original.event.expected_revision, before.binding.revision);
    assert_eq!(original.disposition.source, "M16-T06");
    let lease = current.binding.lease.as_ref().unwrap();
    assert_eq!(lease.purpose, ClockPurpose::Registration);
    assert_eq!(lease.start_event, original.event.identity);
    assert_eq!(lease.start_revision, current.binding.revision);
    assert_eq!(lease.generation.as_ref(), Some(&record.native));
    let policy = crate::stranded::tests::fixture::policies()
        .registration
        .unwrap();
    assert_eq!(lease.policy, policy.heartbeat.unwrap());
    assert_eq!(lease.started.authority, policy.clock_authority.unwrap());
    assert_eq!(Some(lease.started.domain.clone()), policy.clock_domain);
    assert!((earliest..=latest).contains(&lease.started.now_ms));
    assert_eq!(lease.ends_at_ms - lease.started.now_ms, 60_000);
    assert_eq!(
        current.clocks, before.clocks,
        "only the current P15 is replaced"
    );
    let outputs: Vec<_> = world
        .outboxes()
        .into_iter()
        .filter(|output| output.causation == original.event.identity)
        .collect();
    assert_eq!(
        outputs.len(),
        1,
        "T06 creates no movement/publication/custody emission"
    );
    let Output::RegistrationEffect(effect) = &outputs[0].output else {
        panic!("T06 must produce its one lease effect")
    };
    assert_eq!(effect.kind, EffectKind::RenewRegistrationLease);
    assert_eq!(effect.binding, current.binding);
    assert_eq!(effect.deadline.as_ref(), Some(lease));
    assert!(
        world
            .bus
            .relay
            .recent_moves(100)
            .unwrap()
            .entries
            .is_empty()
    );
    let receipt = receipts(world)
        .into_iter()
        .find(|receipt| {
            receipt["committed"]["event"] == serde_json::to_value(&original.event.identity).unwrap()
        })
        .unwrap();
    let mut ended = before.binding.lease.clone().unwrap();
    ended.ended_by = Some(original.event.identity.clone());
    assert_eq!(
        receipt["committed"]["result"]["Ok"]["clock_changes"],
        serde_json::to_value(vec![ended]).unwrap(),
        "exact old P15 closure remains in the canonical original, not current state history"
    );
    let evidence: relay_core::registration::Evidence =
        serde_json::from_value(receipt["envelope"]["admission"]["evidence"].clone()).unwrap();
    let native = evidence.native.unwrap();
    assert_eq!(native.current, record.native);
    assert_eq!(native.process, record.process);
    assert_eq!(native.thread, record.thread);
    assert_eq!(evidence.heartbeat.unwrap().event, original.event.identity);
}

#[test]
#[trace("FR-042-AC-3", "FR-042-AC-6")]
fn watcher_tick_refreshes_an_old_exact_session_only_with_independent_current_presence() {
    let mut world = QualifiedBus::new("freshness-exact-session-tick");
    let record = old_record(&mut world);
    let before = world.live(&record);
    let committed = committed_metadata(&mut world, &record);
    let calls = world.owner.calls().len();
    let outputs = world.outboxes().len();
    crate::tick(
        &mut world.bus.relay,
        &ObservedHerdr::listed(Some("freshness-native"), false),
        &host(),
        &mut WatcherState::default(),
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(
        world.state(&record),
        before,
        "a fresh T05 observation is not age-due on the immediate tick"
    );
    assert_eq!(world.outboxes().len(), outputs);
    assert!(!world.owner.calls()[calls..].contains(&RegistrationObservationKind::NativePresence));
    // The existing scheduling argument makes this committed snapshot age-due.
    // It supplies no M16 clock: the owning renewal still reads actual Redis TIME.
    let check_at = Instant::now();
    let diagnostic_now = committed
        .last_seen_ms
        .checked_add(i64::try_from(crate::last_seen::REFRESH_AFTER.as_millis()).unwrap())
        .unwrap();
    let mut liveness = crate::liveness::Liveness::default();
    assert!(liveness.touch_due(&committed, diagnostic_now, check_at));
    let calls = world.owner.calls().len();
    let earliest = world.bus.relay.relay_now_ms().unwrap();
    assert!(
        crate::last_seen::refresh_if_live(
            &mut world.bus.relay,
            &ObservedHerdr::listed(Some("freshness-native"), false),
            &mut liveness,
            &committed,
            &pane(),
            diagnostic_now,
            check_at
        )
        .unwrap()
    );
    let latest = world.bus.relay.relay_now_ms().unwrap();
    let observed = world
        .bus
        .relay
        .current_registration(&record.metadata.name)
        .unwrap()
        .unwrap()
        .metadata;
    assert!((earliest..=latest).contains(&observed.last_seen_ms));
    assert!(observed.last_seen_ms > record.metadata.last_seen_ms);
    assert_eq!(
        Registration {
            last_seen_ms: record.metadata.last_seen_ms,
            ..observed
        },
        record.metadata
    );
    assert_eq!(
        &world.owner.calls()[calls..],
        &[RegistrationObservationKind::NativePresence]
    );
    assert_eq!(world.outboxes().len(), outputs + 1);
    assert_one_qualified_renewal(&mut world, &record, &before, earliest, latest);
}

#[test]
#[trace("FR-042-AC-3")]
fn gone_old_pane_is_an_observation_gap_not_a_deadline_or_final_custody_decision() {
    let mut world = QualifiedBus::new("freshness-gone-custody");
    let record = old_record(&mut world);
    let before = world.live(&record);
    let committed = committed_metadata(&mut world, &record);
    queue_originals(&mut world, &committed);
    let originals = custody(&mut world);
    assert!(!originals.is_empty());
    let outputs = world.outboxes();
    let mut regs = vec![committed.clone()];
    refresh(&mut world, &ObservedHerdr::gone(), &mut regs);
    let diagnostic_now = committed
        .last_seen_ms
        .checked_add(2 * 24 * 60 * 60 * 1000)
        .unwrap();
    let check_at = Instant::now();
    let mut liveness = crate::liveness::Liveness::default();
    assert!(liveness.touch_due(&committed, diagnostic_now, check_at));
    assert!(
        !crate::last_seen::refresh_if_live(
            &mut world.bus.relay,
            &ObservedHerdr::gone(),
            &mut liveness,
            &committed,
            &pane(),
            diagnostic_now,
            check_at
        )
        .unwrap()
    );
    crate::maybe_prune(
        &mut world.bus.relay,
        &ObservedHerdr::gone(),
        &record.metadata.name,
        &pane(),
        committed.session_id.as_ref(),
        committed.last_seen_ms,
    )
    .unwrap();
    assert_eq!(
        world.state(&record),
        before,
        "two-day diagnostic age and absence cannot start/expire P16 or settle custody"
    );
    assert_eq!(world.outboxes(), outputs);
    assert_eq!(custody(&mut world), originals);
    assert_eq!(regs, vec![committed.clone()]);
    let mut gone = committed.clone();
    gone.place = None;
    refusal_for(&mut world, &gone, "native_metadata_not_qualified");
    assert!(
        world
            .owner
            .calls()
            .contains(&RegistrationObservationKind::Prune)
    );
    assert!(
        world
            .bus
            .relay
            .current_registration(&record.metadata.name)
            .unwrap()
            .is_some(),
        "Unknown preserves the existing eligible generation until an owning row changes it"
    );
}

#[test]
#[trace("FR-042-AC-6")]
fn another_or_unidentified_agent_in_the_pane_cannot_refresh_the_original_native() {
    for session in [None, Some("another-native")] {
        let mut world = QualifiedBus::new("freshness-other-pane-occupant");
        let record = old_record(&mut world);
        let before = world.live(&record);
        let committed = committed_metadata(&mut world, &record);
        queue_originals(&mut world, &committed);
        let originals = custody(&mut world);
        let outputs = world.outboxes();
        let calls = world.owner.calls().len();
        let herdr = ObservedHerdr::listed(session, false);
        let mut regs = vec![committed.clone()];
        refresh(&mut world, &herdr, &mut regs);
        assert!(
            !crate::last_seen::refresh_if_live(
                &mut world.bus.relay,
                &herdr,
                &mut crate::liveness::Liveness::default(),
                &committed,
                &pane(),
                i64::MAX,
                Instant::now(),
            )
            .unwrap()
        );
        assert_eq!(world.state(&record), before);
        assert_eq!(world.outboxes(), outputs);
        assert_eq!(custody(&mut world), originals);
        assert!(
            !world.owner.calls()[calls..].contains(&RegistrationObservationKind::NativePresence)
        );
        assert_eq!(
            world
                .bus
                .relay
                .current_registration(&record.metadata.name)
                .unwrap()
                .unwrap()
                .metadata,
            committed
        );
    }
}

#[test]
#[trace("FR-042-AC-6")]
fn matching_session_labels_cannot_refresh_a_different_native_generation() {
    let mut world = QualifiedBus::new("freshness-stale-native-generation");
    let record = old_record(&mut world);
    let before = world.live(&record);
    let committed = committed_metadata(&mut world, &record);
    queue_originals(&mut world, &committed);
    let originals = custody(&mut world);
    let outputs = world.outboxes();
    let mut changed = record.clone();
    changed.native.generation.id = "independently-observed-next-generation".into();
    assert_eq!(changed.metadata.session_id, record.metadata.session_id);
    world.set_source(&changed);
    let mut regs = vec![committed.clone()];
    refresh(
        &mut world,
        &ObservedHerdr::listed(Some("freshness-native"), true),
        &mut regs,
    );
    assert_eq!(world.state(&record), before);
    assert_eq!(world.outboxes(), outputs);
    assert_eq!(custody(&mut world), originals);
    refusal_for(&mut world, &committed, "native_generation_changed");
    assert_eq!(
        world
            .bus
            .relay
            .current_registration(&record.metadata.name)
            .unwrap()
            .unwrap()
            .metadata,
        committed
    );
}

#[test]
#[trace("FR-042-AC-6")]
fn missing_native_identity_or_generation_retains_unverified_observations_without_eligibility() {
    for session in [None, Some("native-v1-without-generation")] {
        let mut world = QualifiedBus::new("freshness-unverified-input");
        world.native_v1();
        let raw = metadata(session, 1);
        queue_originals(&mut world, &raw);
        let originals = custody(&mut world);
        let error = world.bus.relay.register(&raw).unwrap_err();
        assert!(
            matches!(error, relay_core::Error::Machine(ref refusal) if refusal.code == RejectionCode::EvidenceUnknown)
        );
        refusal_for(&mut world, &raw, "native_generation_not_produced_by_v1");
        let mut regs = vec![raw.clone()];
        refresh(
            &mut world,
            &ObservedHerdr::listed(Some("other-observed-session"), true),
            &mut regs,
        );
        assert!(
            world
                .bus
                .relay
                .registration_for_queue(&raw.name)
                .unwrap()
                .is_none()
        );
        assert!(
            world
                .bus
                .relay
                .current_registration(&raw.name)
                .unwrap()
                .is_none()
        );
        assert!(
            world
                .bus
                .relay
                .current_registration(&AgentName::for_session(
                    &host(),
                    &"other-observed-session".parse().unwrap()
                ))
                .unwrap()
                .is_none()
        );
        assert!(world.outboxes().is_empty());
        let machine = world.hash();
        assert!(
            machine
                .keys()
                .all(|field| !field.starts_with("registration/")
                    && !field.starts_with("address/")
                    && !field.starts_with("metadata/")),
            "raw diagnostics and list rows cannot mint an owning binding, clock, or index"
        );
        assert_eq!(custody(&mut world), originals);
    }
}

#[test]
#[trace("FR-042-AC-6")]
fn raw_future_timestamps_cannot_supply_native_presence_or_the_renewal_clock() {
    let mut world = QualifiedBus::new("freshness-future-diagnostic");
    let record = old_record(&mut world);
    let before = world.live(&record);
    let committed = committed_metadata(&mut world, &record);
    queue_originals(&mut world, &committed);
    let originals = custody(&mut world);
    let outputs = world.outboxes();
    world.native_v1();
    let herdr = ObservedHerdr::listed(Some("freshness-native"), false);
    assert!(
        !crate::last_seen::refresh_if_live(
            &mut world.bus.relay,
            &herdr,
            &mut crate::liveness::Liveness::default(),
            &committed,
            &pane(),
            i64::MAX,
            Instant::now(),
        )
        .unwrap()
    );
    assert_eq!(world.state(&record), before);
    assert_eq!(world.outboxes(), outputs);
    assert_eq!(custody(&mut world), originals);
    refusal_for(
        &mut world,
        &committed,
        "native_generation_not_produced_by_v1",
    );
    world.restart();
    let earliest = world.bus.relay.relay_now_ms().unwrap();
    assert!(
        crate::last_seen::refresh_if_live(
            &mut world.bus.relay,
            &herdr,
            &mut crate::liveness::Liveness::default(),
            &committed,
            &pane(),
            i64::MAX,
            Instant::now(),
        )
        .unwrap()
    );
    let latest = world.bus.relay.relay_now_ms().unwrap();
    assert_one_qualified_renewal(&mut world, &record, &before, earliest, latest);
    let current = world
        .bus
        .relay
        .current_registration(&record.metadata.name)
        .unwrap()
        .unwrap();
    assert!((earliest..=latest).contains(&current.metadata.last_seen_ms));
    assert_eq!(custody(&mut world), originals);
}
