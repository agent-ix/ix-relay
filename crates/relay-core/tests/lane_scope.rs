//! The lane scope record against real Redis (FR-057).
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test fixtures")]
use ix_trace_rs::trace;
use relay_core::{
    AgentName, Error, HerdrPlaceIds, LaneScope, Place, Registration, ScopeError, ScopeRef,
    ScopeRefKind, assignment::FollowOutcome,
};
use relay_test_support::Bus;

const UUID: &str = "0a1b2c3d-4e5f-6a7b-8c9d-0e1f2a3b4c5d";

fn r(kind: ScopeRefKind, id: &str) -> ScopeRef {
    ScopeRef {
        kind,
        id: id.into(),
        label: None,
    }
}

fn scope(refs: Vec<ScopeRef>) -> LaneScope {
    LaneScope {
        refs,
        description: Some("relay cleanup".into()),
        set_by: "host-a:SWM:plan".into(),
        set_at_ms: 7,
    }
}

fn ids(scope: &LaneScope) -> Vec<&str> {
    scope.refs.iter().map(|r| r.id.as_str()).collect()
}

#[trace("FR-057-AC-1", "FR-057-AC-3")]
#[test]
fn a_scope_is_set_read_and_cleared_per_lane_in_order() {
    let Some(mut bus) = Bus::connect("scope-lanes") else {
        return;
    };
    let ordered = scope(vec![
        r(ScopeRefKind::Ticket, "SWM-2"),
        r(ScopeRefKind::Initiative, UUID),
        r(ScopeRefKind::Ticket, "SWM-1"),
    ]);
    let a = bus
        .relay
        .set_lane_scope("host-a:SWM:code", &ordered, 0)
        .unwrap();
    assert_eq!(ids(&a), ["SWM-2", UUID, "SWM-1"]);
    assert_eq!(a.description.as_deref(), Some("relay cleanup"));
    assert_eq!(a.set_by, "host-a:SWM:plan");
    assert_ne!(a.set_at_ms, 7, "set_at_ms is relay time");
    assert!(a.set_at_ms > 0);
    let b = bus
        .relay
        .set_lane_scope(
            "host-a:SWM:review",
            &scope(vec![r(ScopeRefKind::Project, UUID)]),
            0,
        )
        .unwrap();
    let all = bus.relay.lane_scopes().unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all["host-a:SWM:code"], a);
    assert_eq!(all["host-a:SWM:review"], b);
    assert!(bus.relay.clear_lane_scope("host-a:SWM:review", 1).unwrap());
    assert!(!bus.relay.clear_lane_scope("host-a:SWM:review", 2).unwrap());
    assert_eq!(bus.relay.lane_scope("host-a:SWM:review").unwrap(), None);
    assert_eq!(bus.relay.lane_scope("host-a:SWM:code").unwrap(), Some(a));
}

#[trace("FR-057-AC-2")]
#[test]
fn a_bad_scope_or_lane_is_refused_and_nothing_is_written() {
    let Some(mut bus) = Bus::connect("scope-refused") else {
        return;
    };
    let good = scope(vec![r(ScopeRefKind::Ticket, "SWM-1")]);
    let before = bus
        .relay
        .set_lane_scope("host-a:SWM:code", &good, 0)
        .unwrap();
    let twice = scope(vec![
        r(ScopeRefKind::Ticket, "SWM-1"),
        r(ScopeRefKind::Ticket, "SWM-1"),
    ]);
    for (lane, bad) in [
        ("host-a:SWM", good.clone()),
        ("host-a:SWM:code:p1", good.clone()),
        ("host-a:SWM:code", scope(vec![])),
        (
            "host-a:SWM:code",
            scope(vec![r(ScopeRefKind::Project, "Relay")]),
        ),
        (
            "host-a:SWM:code",
            scope(vec![r(ScopeRefKind::Ticket, "swm-1")]),
        ),
        ("host-a:SWM:code", twice),
    ] {
        assert!(
            matches!(
                bus.relay.set_lane_scope(lane, &bad, 0),
                Err(Error::Scope(_))
            ),
            "{lane} {bad:?}"
        );
    }
    assert!(matches!(
        bus.relay.lane_scope("host-a:SWM"),
        Err(Error::Scope(ScopeError::InvalidLane))
    ));
    assert_eq!(
        bus.relay
            .lane_scopes()
            .unwrap()
            .into_values()
            .collect::<Vec<_>>(),
        [before]
    );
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
        codex_home: None,
        herdr_pane: Some(pane.parse().unwrap()),
        place: Some(place_of(&session, pane, tab)),
        last_seen_ms: 1,
    };
    bus.relay.register(&reg).unwrap();
    reg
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

#[trace("FR-057-AC-10", "FR-057-AC-11")]
#[test]
fn a_renamed_lane_carries_its_scope_including_a_case_only_rename() {
    let Some(mut bus) = Bus::connect("scope-rename") else {
        return;
    };
    let reg = lead(&mut bus, "s-1", "w1:p1", "code");
    let session = reg.session_id.clone().unwrap();
    let set = bus
        .relay
        .set_lane_scope(
            "host-c:SWM:code",
            &scope(vec![r(ScopeRefKind::Ticket, "A-1")]),
            0,
        )
        .unwrap();
    bus.relay
        .refresh_place(&reg.name, &place_of(&session, "w1:p1", "review"), 5, true)
        .unwrap();
    let all = bus.relay.lane_scopes().unwrap();
    assert_eq!(all.keys().collect::<Vec<_>>(), ["host-c:SWM:review"]);
    bus.relay
        .refresh_place(&reg.name, &place_of(&session, "w1:p1", "REVIEW"), 6, true)
        .unwrap();
    let all = bus.relay.lane_scopes().unwrap();
    assert_eq!(all.keys().collect::<Vec<_>>(), ["host-c:SWM:REVIEW"]);
    assert_eq!(all["host-c:SWM:REVIEW"], set);
    assert_eq!(
        bus.relay.lane_scope_versioned("HOST-C:swm:CODE").unwrap(),
        (None, 2)
    );
    assert_eq!(
        bus.relay.lane_scope_versioned("host-c:SWM:review").unwrap(),
        (Some(set), 2)
    );
    assert!(bus.relay.clear_lane_scope("host-c:SWM:review", 1).is_err());
    assert_eq!(
        bus.relay
            .lane_scope_follow("host-c:SWM:gone", "host-c:SWM:x")
            .unwrap(),
        FollowOutcome::NoScope
    );
}

#[trace("FR-057-AC-10")]
#[test]
fn a_move_onto_an_occupied_address_changes_no_scope_and_stands_until_settled() {
    let Some(mut bus) = Bus::connect("scope-move-occupied") else {
        return;
    };
    let (from, to) = ("host-a:SWM:code", "host-a:SWM:review");
    let a = bus
        .relay
        .set_lane_scope(from, &scope(vec![r(ScopeRefKind::Ticket, "A-1")]), 0)
        .unwrap();
    let b = bus
        .relay
        .set_lane_scope(to, &scope(vec![r(ScopeRefKind::Ticket, "B-2")]), 0)
        .unwrap();
    assert_eq!(
        bus.relay.lane_scope_follow(from, to).unwrap(),
        FollowOutcome::Failed("target_occupied".into())
    );
    assert_eq!(bus.relay.lane_scope(from).unwrap(), Some(a));
    assert_eq!(bus.relay.lane_scope(to).unwrap(), Some(b.clone()));
    let defects = bus.relay.scope_move_defects().unwrap();
    assert_eq!(defects.len(), 1);
    assert_eq!(
        (
            defects[0].from.as_str(),
            defects[0].to.as_str(),
            defects[0].reason.as_str()
        ),
        (from, to, "target_occupied")
    );
    assert!(defects[0].at_ms > 0);
    // Setting the scope of the lane at the new address settles it.
    bus.relay.set_lane_scope(to, &b, 1).unwrap();
    assert!(bus.relay.scope_move_defects().unwrap().is_empty());
    // So does clearing the scope left under the old address.
    bus.relay.lane_scope_follow(from, to).unwrap();
    assert_eq!(bus.relay.scope_move_defects().unwrap().len(), 1);
    bus.relay.clear_lane_scope(from, 1).unwrap();
    assert!(bus.relay.scope_move_defects().unwrap().is_empty());
}
