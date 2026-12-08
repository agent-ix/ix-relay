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
    let done = bus
        .relay
        .assign(
            LANE,
            &scope(&["A-1", "B-2"]),
            &message(&reg, "take A-1 then B-2"),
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
        refused(bus.relay.assign(LANE, &scope(&[]), &text)),
        Error::Scope(relay_core::ScopeError::NoRefs)
    ));
    assert!(matches!(
        refused(bus.relay.assign(LANE, &scope(&["not-a-ticket"]), &text)),
        Error::Scope(relay_core::ScopeError::InvalidRef { .. })
    ));
    assert!(matches!(
        refused(
            bus.relay
                .assign("nowhere:SWM:code", &scope(&["A-1"]), &text)
        ),
        Error::Assign(AssignError::UnknownLane(_))
    ));
    assert!(matches!(
        refused(bus.relay.assign("host-c:SWM", &scope(&["A-1"]), &text)),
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
    let error = refused(bus.relay.assign(LANE, &scope(&["A-1"]), &text));
    assert!(
        !matches!(error, Error::Assign(_) | Error::Scope(_)),
        "{error:?}"
    );
    assert_eq!(queued(&mut bus, &reg), 0);
    assert!(bus.relay.lane_scopes().unwrap().is_empty());
}

#[trace("FR-072-AC-10")]
#[test]
fn a_sent_message_whose_scope_cannot_be_stored_says_so_with_its_recipients() {
    let Some(mut bus) = Bus::connect("assign-store-fails") else {
        return;
    };
    let reg = lead(&mut bus, "s-1", "w1:p1", "code");
    // A string where the scope hash belongs makes the store fail after the send.
    let key = bus.key("lane:scope");
    redis::cmd("SET")
        .arg(&key)
        .arg("not a hash")
        .query::<()>(&mut bus.raw)
        .unwrap();
    let error = refused(
        bus.relay
            .assign(LANE, &scope(&["A-1"]), &message(&reg, "work")),
    );
    match error {
        Error::Assign(AssignError::SentScopeNotStored { recipients, reason }) => {
            assert_eq!(recipients, std::slice::from_ref(&reg.name));
            assert!(reason.contains("WRONGTYPE"), "{reason}");
        }
        other => panic!("expected sent_scope_not_stored, got {other:?}"),
    }
    assert_eq!(queued(&mut bus, &reg), 1);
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
        .assign("HOST-C:swm:CODE", &scope(&["A-1"]), &message(&reg, "go"))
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
        refused(bus.relay.assign("oldhost:SWM:code", &scope(&["A-1"]), &text)),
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
    bus.relay
        .assign("oldhost:SWM:code", &scope(&["A-1"]), &text)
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
        .assign(LANE, &scope(&["A-1"]), &message(&reg, "go"))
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
