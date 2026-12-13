//! Assigning work to a lane against real Redis (FR-072): the message and the lane scope.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test fixtures")]
use std::num::NonZeroUsize;

use ix_trace_rs::trace;
use relay_core::{
    Address, AgentName, Error, HerdrPlaceIds, LaneScope, Message, Place, Registration, ScopeRef,
    ScopeRefKind, Target, assignment::AssignError, fleet::HostLaneList,
};
use relay_test_support::Bus;

const LANE: &str = "host-c:SWM:code";

fn scope(ids: &[&str]) -> LaneScope {
    LaneScope {
        refs: ids
            .iter()
            .map(|id| ScopeRef {
                kind: ScopeRefKind::Ticket,
                id: (*id).into(),
                label: Some(format!("title of {id}")),
            })
            .collect(),
        description: None,
        set_by: "host-c:SWM:plan".into(),
        set_at_ms: 0,
    }
}

fn place_of(session: &relay_core::SessionId, pane: &str, tab: &str) -> Place {
    Place {
        workspace: "SWM".into(),
        tab: tab.into(),
        herdr_ids: Some(HerdrPlaceIds {
            workspace: "w1".parse().unwrap(),
            tab: format!("w1:t-{pane}").parse().unwrap(),
            pane: pane.parse().unwrap(),
            session_id: session.clone(),
            verified_at_ms: 1,
        }),
    }
}

fn lead(bus: &mut Bus, session: &str, pane: &str, tab: &str) -> Registration {
    let machine: relay_core::MachineName = "host-c".parse().unwrap();
    let session: relay_core::SessionId = session.parse().unwrap();
    let reg = Registration {
        name: AgentName::for_session(&machine, &session),
        machine,
        kind: "claude".into(),
        session_id: Some(session.clone()),
        cwd: None,
        herdr_pane: Some(pane.parse().unwrap()),
        place: Some(place_of(&session, pane, tab)),
        last_seen_ms: 1,
    };
    bus.relay.register(&reg).unwrap();
    reg
}

fn message(to: &Registration, text: &str) -> Message {
    Message {
        from: "ix-board".parse().unwrap(),
        to: Target::Agent(to.name.clone()),
        text: text.into(),
        sent_at_ms: 1,
        forwarded: false,
    }
}

fn queued(bus: &mut Bus, reg: &Registration) -> usize {
    bus.relay.inbox_len(&reg.name).unwrap()
}

fn refused(result: Result<impl std::fmt::Debug, Error>) -> Error {
    match result {
        Err(error) => error,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[trace("FR-072-AC-1")]
#[test]
fn an_assignment_sends_the_message_and_stores_the_scope() {
    let Some(mut bus) = Bus::connect("assign-send") else {
        return;
    };
    let reg = lead(&mut bus, "s-1", "w1:p1", "code");
    assert!(bus.relay.touch_last_seen(&reg.name, 1, 2).unwrap());
    let mut place = reg.place.clone().unwrap();
    place.herdr_ids.as_mut().unwrap().verified_at_ms = 3;
    bus.relay.refresh_place(&reg.name, &place, 3, true).unwrap();
    let done = bus
        .relay
        .assign(
            LANE,
            &scope(&["A-1", "B-2"]),
            &message(&reg, "take A-1 then B-2"),
            0,
        )
        .unwrap();
    assert_eq!(done.lane, LANE);
    assert_eq!(done.recipients, std::slice::from_ref(&reg.name));
    assert!(done.scope.set_at_ms > 0);
    let ids: Vec<&str> = done.scope.refs.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["A-1", "B-2"]);
    assert_eq!(bus.relay.lane_scope(LANE).unwrap(), Some(done.scope));
    let peek = bus
        .relay
        .peek_inbox(&reg.name, NonZeroUsize::new(10).unwrap())
        .unwrap();
    assert_eq!(peek.messages.len(), 1);
    assert_eq!(peek.messages[0].text, "take A-1 then B-2");
}

#[trace("FR-072-AC-2")]
#[test]
fn a_bad_scope_or_an_unlisted_lane_sends_nothing_and_stores_nothing() {
    let Some(mut bus) = Bus::connect("assign-refused") else {
        return;
    };
    let reg = lead(&mut bus, "s-1", "w1:p1", "code");
    let text = message(&reg, "work");
    assert!(matches!(
        refused(bus.relay.assign(LANE, &scope(&[]), &text, 0)),
        Error::Scope(relay_core::ScopeError::NoRefs)
    ));
    assert!(matches!(
        refused(bus.relay.assign(LANE, &scope(&["not-a-ticket"]), &text, 0)),
        Error::Scope(relay_core::ScopeError::InvalidRef { .. })
    ));
    assert!(matches!(
        refused(
            bus.relay
                .assign("nowhere:SWM:code", &scope(&["A-1"]), &text, 0)
        ),
        Error::Assign(AssignError::UnknownLane(_))
    ));
    assert!(matches!(
        refused(bus.relay.assign("host-c:SWM", &scope(&["A-1"]), &text, 0)),
        Error::Assign(AssignError::InvalidLane)
    ));
    assert_eq!(queued(&mut bus, &reg), 0);
    assert!(bus.relay.lane_scopes().unwrap().is_empty());
}

#[trace("FR-072-AC-10")]
#[test]
fn a_failed_send_stores_no_scope() {
    let Some(mut bus) = Bus::connect("assign-send-fails") else {
        return;
    };
    let reg = lead(&mut bus, "s-1", "w1:p1", "code");
    let machine: relay_core::MachineName = "host-c".parse().unwrap();
    let nobody = AgentName::for_session(&machine, &"s-gone".parse().unwrap());
    let mut text = message(&reg, "work");
    text.to = Target::Agent(nobody);
    let error = refused(bus.relay.assign(LANE, &scope(&["A-1"]), &text, 0));
    assert!(
        !matches!(error, Error::Assign(_) | Error::Scope(_)),
        "{error:?}"
    );
    assert_eq!(queued(&mut bus, &reg), 0);
    assert!(bus.relay.lane_scopes().unwrap().is_empty());
}

#[trace("FR-072-AC-10")]
#[test]
fn a_broken_scope_store_refuses_the_message_before_enqueue() {
    let Some(mut bus) = Bus::connect("assign-store-fails") else {
        return;
    };
    let reg = lead(&mut bus, "s-1", "w1:p1", "code");
    // A string where the scope hash belongs must fail before the send.
    let key = bus.key("lane:scope");
    redis::cmd("SET")
        .arg(&key)
        .arg("not a hash")
        .query::<()>(&mut bus.raw)
        .unwrap();
    let error = refused(
        bus.relay
            .assign(LANE, &scope(&["A-1"]), &message(&reg, "work"), 0),
    );
    assert!(error.to_string().contains("WRONGTYPE"), "{error}");
    assert_eq!(queued(&mut bus, &reg), 0);
    let held: String = redis::cmd("GET").arg(&key).query(&mut bus.raw).unwrap();
    assert_eq!(held, "not a hash");
}

#[trace("FR-072-AC-1")]
#[test]
fn any_spelling_of_an_address_stores_the_one_scope() {
    let Some(mut bus) = Bus::connect("assign-case") else {
        return;
    };
    let reg = lead(&mut bus, "s-1", "w1:p1", "code");
    bus.relay
        .assign("HOST-C:swm:CODE", &scope(&["A-1"]), &message(&reg, "go"), 0)
        .unwrap();
    assert_eq!(
        bus.relay.lane_scopes().unwrap().keys().collect::<Vec<_>>(),
        [LANE]
    );
    for spelling in [LANE, "HOST-C:swm:CODE", "host-c:SWM:Code"] {
        assert!(
            bus.relay.lane_scope(spelling).unwrap().is_some(),
            "{spelling}"
        );
    }
}

#[trace("FR-072-AC-9")]
#[test]
fn a_stale_host_refuses_raises_the_defect_and_a_refresh_restores_the_assignment() {
    let Some(mut bus) = Bus::connect("assign-stale") else {
        return;
    };
    let old = HostLaneList {
        machine: "oldhost".parse().unwrap(),
        refreshed_ms: 1,
        lanes: vec!["oldhost:SWM:code".into()],
    };
    bus.hset_raw(
        "fleet-lanes",
        "oldhost",
        &serde_json::to_string(&old).unwrap(),
    );
    let reg = lead(&mut bus, "s-1", "w1:p1", "code");
    let text = message(&reg, "go");
    assert!(matches!(
        refused(bus.relay.assign("oldhost:SWM:code", &scope(&["A-1"]), &text, 0)),
        Error::Assign(AssignError::HostRegistryStale(lane)) if lane == "oldhost:SWM:code"
    ));
    assert_eq!(bus.relay.lane_scope("oldhost:SWM:code").unwrap(), None);
    assert_eq!(queued(&mut bus, &reg), 0);
    let defects = bus.relay.assignment_probe_defects().unwrap();
    assert_eq!(defects.len(), 1);
    assert_eq!(
        (defects[0].host.as_str(), defects[0].refused),
        ("oldhost", 1)
    );
    assert!(defects[0].last_ms > 0);
    bus.relay
        .publish_lane_list(
            &"oldhost".parse().unwrap(),
            &["oldhost:SWM:code".to_owned()],
        )
        .unwrap();
    assert!(bus.relay.assignment_probe_defects().unwrap().is_empty());
    let mut restored = reg.clone();
    restored.machine = "oldhost".parse().unwrap();
    restored.name =
        AgentName::for_session(&restored.machine, restored.session_id.as_ref().unwrap());
    bus.relay.register(&restored).unwrap();
    bus.relay
        .assign(
            "oldhost:SWM:code",
            &scope(&["A-1"]),
            &message(&restored, "go"),
            0,
        )
        .unwrap();
    assert!(bus.relay.lane_scope("oldhost:SWM:code").unwrap().is_some());
}

#[trace("FR-072-AC-8")]
#[test]
fn an_assignment_alone_is_no_activity_or_work() {
    let Some(mut bus) = Bus::connect("assign-not-work") else {
        return;
    };
    let reg = lead(&mut bus, "s-1", "w1:p1", "code");
    bus.relay
        .assign(LANE, &scope(&["A-1"]), &message(&reg, "go"), 0)
        .unwrap();
    let lane: Address = LANE.parse().unwrap();
    assert_eq!(bus.relay.activity_len().unwrap(), 0);
    assert!(bus.relay.activity_last(&lane).unwrap().is_empty());
    assert!(bus.relay.activity_events(10).unwrap().is_empty());
    assert!(
        bus.keys()
            .iter()
            .all(|k| !k.contains(":work:") && !k.contains("work-events"))
    );
}

#[trace("FR-072-AC-10", "FR-072-AC-11")]
#[test]
fn receipt_failure_leaves_the_revision_retryable() {
    let Some(mut bus) = Bus::connect("assign-receipt") else {
        return;
    };
    let reg = lead(&mut bus, "s-1", "w1:p1", "code");
    let msg = message(&reg, "go");
    let first = scope(&["A-1"]);
    let key = bus.key("receipts");
    redis::cmd("SET")
        .arg(&key)
        .arg("wrong type")
        .query::<()>(&mut bus.raw)
        .unwrap();
    let err = refused(bus.relay.assign(LANE, &first, &msg, 0));
    assert!(err.to_string().contains("receipt history"), "{err}");
    assert_eq!(queued(&mut bus, &reg), 0);
    assert_eq!(bus.relay.lane_scope_versioned(LANE).unwrap(), (None, 0));
    redis::cmd("DEL")
        .arg(&key)
        .query::<()>(&mut bus.raw)
        .unwrap();
    bus.relay.assign(LANE, &first, &msg, 0).unwrap();
    bus.relay.assign(LANE, &first, &msg, 0).unwrap();
    assert_eq!(queued(&mut bus, &reg), 1);
    assert_eq!(
        redis::cmd("XLEN")
            .arg(&key)
            .query::<usize>(&mut bus.raw)
            .unwrap(),
        1
    );
}

#[trace("FR-057-AC-11", "FR-072-AC-11")]
#[test]
fn replay_and_stale_replacements_cannot_duplicate_or_reopen_work() {
    let Some(mut bus) = Bus::connect("assign-replay") else {
        return;
    };
    let reg = lead(&mut bus, "s-1", "w1:p1", "code");
    let mut msg = message(&reg, "go");
    let first = scope(&["A-1"]);
    let assigned = bus.relay.assign(LANE, &first, &msg, 0).unwrap();
    msg.sent_at_ms += 5;
    assert_eq!(
        bus.another_connection()
            .assign(LANE, &first, &msg, 0)
            .unwrap(),
        assigned
    );
    assert_eq!(bus.relay.assign(LANE, &first, &msg, 1).unwrap(), assigned);
    assert_eq!(queued(&mut bus, &reg), 1);
    let (stored, rev) = bus.relay.lane_scope_versioned("HOST-C:swm:code").unwrap();
    assert_eq!(stored, Some(assigned.scope));
    assert_eq!(rev, 1);
    assert!(matches!(
        bus.relay.assign(LANE, &scope(&["A-2"]), &msg, 0),
        Err(Error::Assign(AssignError::StaleScope))
    ));
    assert!(matches!(
        bus.relay.clear_lane_scope(LANE, 0),
        Err(Error::Assign(AssignError::StaleScope))
    ));
    bus.relay.clear_lane_scope(LANE, rev).unwrap();
    assert_eq!(bus.relay.lane_scope_versioned(LANE).unwrap(), (None, 2));
    assert!(matches!(
        bus.relay.assign(LANE, &first, &msg, 0),
        Err(Error::Assign(AssignError::StaleScope))
    ));
    assert!(matches!(
        bus.relay.set_lane_scope(LANE, &first, rev),
        Err(Error::Assign(AssignError::StaleScope))
    ));
    assert_eq!(queued(&mut bus, &reg), 1);
    bus.relay.assign(LANE, &first, &msg, 2).unwrap();
    assert_eq!(queued(&mut bus, &reg), 2);
}

#[trace("FR-072-AC-12")]
#[test]
fn a_pause_or_replaced_session_cannot_receive_an_assignment() {
    use relay_core::lane_registry::{LaneWriter, PauseEnd};
    let Some(mut bus) = Bus::connect("assign-pause") else {
        return;
    };
    let reg = lead(&mut bus, "s-1", "w1:p1", "code");
    let msg = message(&reg, "go");
    let proposed = scope(&["A-1"]);
    let operator = LaneWriter::new(&reg.machine, None);
    bus.relay
        .pause_lane(
            &operator,
            "host-c:swm:CODE",
            PauseEnd::After(60_000),
            "hold",
        )
        .unwrap();
    assert!(matches!(
        bus.relay.assign(LANE, &proposed, &msg, 0),
        Err(Error::Assign(AssignError::Paused(_)))
    ));
    bus.relay.resume_lane("host-c:swm:CODE").unwrap();
    let mut broadcast = msg.clone();
    broadcast.to = Target::All;
    assert!(matches!(
        bus.relay.assign(LANE, &proposed, &broadcast, 0),
        Err(Error::Assign(AssignError::SessionChanged(_)))
    ));
    let other = lead(&mut bus, "s-2", "w1:p2", "code");
    assert!(matches!(
        bus.relay.assign(LANE, &proposed, &msg, 0),
        Err(Error::Assign(AssignError::SessionChanged(_)))
    ));
    let session = reg.session_id.as_ref().unwrap();
    bus.relay
        .refresh_place(&reg.name, &place_of(session, "w1:p1", "moved"), 5, true)
        .unwrap();
    assert!(matches!(
        bus.relay.assign(LANE, &proposed, &msg, 0),
        Err(Error::Assign(AssignError::SessionChanged(_)))
    ));
    assert_eq!(queued(&mut bus, &reg), 0);
    assert_eq!(queued(&mut bus, &other), 0);
    assert_eq!(bus.relay.lane_scope_versioned(LANE).unwrap(), (None, 0));
}

#[trace("FR-057-AC-11", "FR-072-AC-11")]
#[test]
fn competing_assignments_reserve_a_ticket_and_enqueue_only_once() {
    let Some(mut bus) = Bus::connect("assign-race") else {
        return;
    };
    let a = lead(&mut bus, "s-1", "w1:p1", "code");
    let b = lead(&mut bus, "s-2", "w1:p2", "review");
    let gate = std::sync::Arc::new(std::sync::Barrier::new(2));
    let jobs = [(LANE, &a), ("host-c:SWM:review", &b)].map(|(lane, reg)| {
        let mut relay = bus.another_connection();
        let barrier = gate.clone();
        let msg = message(reg, "go");
        std::thread::spawn(move || {
            barrier.wait();
            relay.assign(lane, &scope(&["A-1"]), &msg, 0)
        })
    });
    let results = jobs.map(|job| job.join().unwrap());
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert!(
        results
            .iter()
            .any(|result| matches!(result, Err(Error::Assign(AssignError::Reserved(_)))))
    );
    assert_eq!(queued(&mut bus, &a) + queued(&mut bus, &b), 1);
    assert_eq!(bus.relay.lane_scopes().unwrap().len(), 1);
}

#[trace("FR-057-AC-11", "FR-072-AC-12")]
#[test]
fn unicode_aliases_cannot_bypass_a_pause_an_occupant_or_a_scope() {
    use relay_core::lane_registry::{LaneWriter, PauseEnd};
    let Some(mut bus) = Bus::connect("assign-unicode") else {
        return;
    };
    let lane = "host-c:SWM:Équipe";
    let alias = "host-c:SWM:équipe";
    let reg = lead(&mut bus, "s-1", "w1:p1", "Équipe");
    let msg = message(&reg, "go");
    let proposed = scope(&["A-1"]);
    let operator = LaneWriter::new(&reg.machine, None);
    bus.relay
        .pause_lane(&operator, alias, PauseEnd::After(60_000), "hold")
        .unwrap();
    assert!(matches!(
        bus.relay.assign(lane, &proposed, &msg, 0),
        Err(Error::Assign(AssignError::Paused(_)))
    ));
    bus.relay.resume_lane(alias).unwrap();
    let other = lead(&mut bus, "s-2", "w1:p2", "équipe");
    assert!(matches!(
        bus.relay.assign(lane, &proposed, &msg, 0),
        Err(Error::Assign(AssignError::SessionChanged(_)))
    ));
    assert_eq!(queued(&mut bus, &reg) + queued(&mut bus, &other), 0);
    bus.relay.set_lane_scope(lane, &proposed, 0).unwrap();
    assert!(
        bus.relay
            .set_lane_scope(alias, &scope(&["B-2"]), 0)
            .is_err()
    );
    bus.relay.set_lane_scope(LANE, &scope(&["B-2"]), 0).unwrap();
    assert!(matches!(
        bus.relay.lane_scope_follow(LANE, alias).unwrap(),
        relay_core::assignment::FollowOutcome::Failed(_)
    ));
    assert_eq!(bus.relay.lane_scopes().unwrap().len(), 2);
}
