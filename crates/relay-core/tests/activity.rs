//! Hook activity stream and last-activity record against real Redis (FR-068).
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test fixtures")]
use ix_trace_rs::trace;
use relay_core::{
    ACTIVITY_MAX_EVENTS, ActivityEvent, ActivityKind, Address, AgentName, Harness, HerdrPlaceIds,
    Place, Registration,
};
use relay_test_support::Bus;

fn lead(bus: &mut Bus, place: bool) -> Registration {
    let machine = "host-c".parse().unwrap();
    let session = "s-1".parse().unwrap();
    let name = AgentName::for_session(&machine, &session);
    let reg = Registration {
        name,
        machine,
        kind: "claude".into(),
        session_id: Some(session.clone()),
        cwd: None,
        codex_home: None,
        herdr_pane: Some("w1:p1".parse().unwrap()),
        place: place.then(|| Place {
            workspace: "SWM".into(),
            tab: "code".into(),
            herdr_ids: Some(HerdrPlaceIds {
                workspace: "w1".parse().unwrap(),
                tab: "w1:t1".parse().unwrap(),
                pane: "w1:p1".parse().unwrap(),
                session_id: session,
                verified_at_ms: 1,
            }),
        }),
        last_seen_ms: 1,
    };
    bus.relay.register(&reg).unwrap();
    reg
}

fn lane_of(reg: &Registration) -> Address {
    reg.verified_place().unwrap().address(&reg.machine)
}

fn event(kind: ActivityKind) -> ActivityEvent {
    ActivityEvent::new(kind, Harness::Claude, "s-1", 1_000)
}

#[trace("FR-079-AC-1", "FR-068-AC-17")]
#[test]
fn only_redacted_lifecycle_invalidations_reach_coordination() {
    let Some(mut bus) = Bus::connect("coord-activity") else {
        return;
    };
    let lane = lane_of(&lead(&mut bus, true));
    let mut tool = event(ActivityKind::PostTool);
    tool.tool = Some("Bash".into());
    bus.relay.record_activity(&lane, &tool).unwrap();
    tool.tool = Some("Agent".into());
    tool.cwd = "sensitive".into();
    for _ in 0..2 {
        bus.relay
            .record_spooled_activity(&lane, &tool, 100, "worker-1")
            .unwrap();
    }
    bus.relay
        .record_activity(&lane, &event(ActivityKind::Stop))
        .unwrap();
    let stream = bus.key("coord-events");
    let page: redis::streams::StreamRangeReply = redis::cmd("XRANGE")
        .arg(&stream)
        .arg("-")
        .arg("+")
        .query(&mut bus.raw)
        .unwrap();
    assert_eq!(page.ids.len(), 2);
    assert_eq!(
        page.ids[0].get::<String>("subject").unwrap(),
        "worker_dispatch"
    );
    assert_eq!(page.ids[1].get::<String>("subject").unwrap(), "stop");
    assert_eq!(page.ids[0].get::<String>("lane").unwrap(), lane.to_string());
    assert!(
        page.ids[0].get::<i64>("at_ms").unwrap() < page.ids[0].get::<i64>("observed_ms").unwrap()
    );
    assert!(!format!("{page:?}").contains("sensitive"));
    let ttl: i64 = redis::Commands::ttl(&mut bus.raw, &stream).unwrap();
    assert!((1..=86400).contains(&ttl));
    redis::Commands::set::<_, _, ()>(&mut bus.raw, &stream, "broken").unwrap();
    assert!(
        bus.relay
            .record_activity(&lane, &event(ActivityKind::Idle))
            .unwrap()
    );
}

#[test]
#[trace("FR-068-AC-17")]
fn spooled_retry_is_idempotent_and_old_event_does_not_replace_new_last_activity() {
    let Some(mut bus) = Bus::connect("spooled-activity") else {
        return;
    };
    let lane = lane_of(&lead(&mut bus, true));
    bus.relay
        .record_activity(&lane, &event(ActivityKind::PostTool))
        .unwrap();
    let before = bus.relay.activity_last(&lane).unwrap();
    assert!(
        bus.relay
            .record_spooled_activity(&lane, &event(ActivityKind::PostTool), 30_000, "record-1")
            .unwrap()
    );
    assert!(
        bus.relay
            .record_spooled_activity(&lane, &event(ActivityKind::PostTool), 30_000, "record-1")
            .unwrap()
    );
    assert_eq!(bus.relay.activity_len().unwrap(), 2);
    assert_eq!(bus.relay.activity_last(&lane).unwrap(), before);
    assert!(
        !bus.relay
            .record_spooled_activity(
                &lane,
                &event(ActivityKind::PostTool),
                relay_core::activity_spool::MAX_REPLAY_AGE_MS.unsigned_abs() + 1,
                "record-old"
            )
            .unwrap()
    );
    assert_eq!(bus.relay.activity_len().unwrap(), 2);
}

#[test]
#[trace("FR-068-AC-17")]
fn failed_spooled_publication_never_acknowledges_an_unwritten_event() {
    use redis::Commands;
    let Some(mut bus) = Bus::connect("spooled-wrong-type") else {
        return;
    };
    let lane = lane_of(&lead(&mut bus, true));
    let key = bus.key("activity");
    let _: () = bus.raw.set(&key, "wrong-type").unwrap();
    assert!(
        bus.relay
            .record_spooled_activity(&lane, &event(ActivityKind::PostTool), 10, "retry-id")
            .is_err()
    );
    let _: () = bus.raw.del(&key).unwrap();
    assert!(
        bus.relay
            .record_spooled_activity(&lane, &event(ActivityKind::PostTool), 20, "retry-id")
            .unwrap()
    );
    assert_eq!(bus.relay.activity_len().unwrap(), 1);
    assert!(
        bus.relay
            .record_spooled_activity(&lane, &event(ActivityKind::PostTool), 30, "retry-id")
            .unwrap()
    );
    assert_eq!(bus.relay.activity_len().unwrap(), 1);
}

#[test]
#[trace("FR-068-AC-17")]
fn partial_spooled_publication_resumes_without_duplicate_append_or_freshened_time() {
    use redis::Commands;
    let Some(mut bus) = Bus::connect("spooled-partial-write") else {
        return;
    };
    let lane = lane_of(&lead(&mut bus, true));
    let last = bus.key(&format!("activity-last:{lane}"));
    let _: () = bus
        .raw
        .hset(&last, "any", r#"{"server_ms":"broken"}"#)
        .unwrap();
    let _: () = bus
        .raw
        .hset(&last, "kind:post_tool", r#"{"server_ms":{}}"#)
        .unwrap();
    // A first attempt appended the event and stopped before the last record: its progress
    // key holds the capture time it used.
    let captured = 1_700_000_000_000_i64;
    let progress = bus.key("activity:spooled:partial-id");
    let _: () = bus
        .raw
        .set(&progress, format!("appended:{captured}"))
        .unwrap();
    assert!(
        bus.relay
            .record_spooled_activity(&lane, &event(ActivityKind::PostTool), 40_000, "partial-id")
            .unwrap()
    );
    assert_eq!(bus.relay.activity_len().unwrap(), 0, "no second append");
    let last = bus.relay.activity_last(&lane).unwrap();
    for field in ["any", "kind:post_tool"] {
        let value: serde_json::Value = serde_json::from_str(&last[field]).unwrap();
        assert_eq!(value["server_ms"].as_i64(), Some(captured), "{field}");
    }
}

#[trace("FR-068-AC-1", "FR-068-AC-2")]
#[test]
fn an_event_is_stored_with_the_lane_address_and_server_time() {
    let Some(mut bus) = Bus::connect("activity-shape") else {
        return;
    };
    let lane = lane_of(&lead(&mut bus, true));
    let mut e = event(ActivityKind::PostTool);
    e.tool = Some("Edit".into());
    assert!(bus.relay.record_activity(&lane, &e).unwrap());
    let stored = bus.relay.activity_events(10).unwrap();
    assert_eq!(stored.len(), 1);
    let v: serde_json::Value = serde_json::from_str(&stored[0]).unwrap();
    assert_eq!(v["addr"], "host-c:SWM:code");
    assert_eq!(v["kind"], "post_tool");
    assert_eq!(v["tool"], "Edit");
    assert_eq!(v["session"], "s-1");
    assert_eq!(v["ts"], 1_000);
    assert!(v["server_ms"].as_i64().unwrap() > 1_700_000_000_000);
    assert!(stored[0].len() <= relay_core::ACTIVITY_MAX_EVENT_BYTES);
}

#[trace("FR-068-AC-9")]
#[test]
fn an_unverified_lead_has_no_address_and_an_overlong_address_writes_nothing() {
    let Some(mut bus) = Bus::connect("activity-no-address") else {
        return;
    };
    let unplaced = lead(&mut bus, false);
    assert!(unplaced.verified_place().is_none());
    let long = Address::new("host-c", &"w".repeat(100), Some("code"));
    assert!(
        !bus.relay
            .record_activity(&long, &event(ActivityKind::Prompt))
            .unwrap()
    );
    assert_eq!(bus.relay.activity_len().unwrap(), 0);
}

/// The session probe returns the remembered name's registration in its one
/// request, so the hook can take the lane address without another.
#[trace("FR-068-AC-1")]
#[test]
fn the_session_probe_carries_the_registration_of_the_cached_name() {
    let Some(mut bus) = Bus::connect("activity-probe") else {
        return;
    };
    let reg = lead(&mut bus, true);
    let session = reg.session_id.clone().unwrap();
    assert_eq!(
        bus.relay.probe_session(&session).unwrap().registration,
        None
    );
    bus.relay
        .commit_identity(&relay_core::IdentityCommit {
            registration: Some(reg.clone()),
            session_name: Some((session.clone(), reg.name.clone())),
            ..relay_core::IdentityCommit::default()
        })
        .unwrap();
    let probe = bus.relay.probe_session(&session).unwrap();
    assert_eq!(probe.name.as_ref(), Some(&reg.name));
    assert_eq!(probe.registration.as_ref(), Some(&reg));
    assert_eq!(lane_of(&probe.registration.unwrap()), lane_of(&reg));
}

#[trace("FR-068-AC-7", "FR-079-AC-1")]
#[test]
fn the_stream_holds_at_most_20000_events_and_the_last_record_survives() {
    let Some(mut bus) = Bus::connect("activity-cap") else {
        return;
    };
    let lane = lane_of(&lead(&mut bus, true));
    bus.relay
        .record_activity(&lane, &event(ActivityKind::Stop))
        .unwrap();
    bus.relay
        .record_activity(&lane, &event(ActivityKind::Idle))
        .unwrap();
    for i in 0..ACTIVITY_MAX_EVENTS {
        let kind = if i < 4096 {
            ActivityKind::Prompt
        } else {
            ActivityKind::PreTool
        };
        bus.relay.record_activity(&lane, &event(kind)).unwrap();
    }
    let changes: usize = redis::cmd("XLEN")
        .arg(bus.key("coord-events"))
        .query(&mut bus.raw)
        .unwrap();
    assert_eq!(changes, 4096);
    assert_eq!(bus.relay.activity_len().unwrap(), ACTIVITY_MAX_EVENTS);
    // The stop and idle events were trimmed from the stream; the record keeps them.
    let last = bus.relay.activity_last(&lane).unwrap();
    for kind in ["stop", "idle", "pre_tool"] {
        assert!(
            last.contains_key(&format!("kind:{kind}")),
            "{kind}: {last:?}"
        );
    }
    assert!(last["any"].contains("pre_tool"));
    let ttl: i64 = redis::cmd("TTL")
        .arg(format!("{}activity-last:host-c:SWM:code", bus.prefix))
        .query(&mut bus.raw)
        .unwrap();
    assert!((1..=7 * 24 * 3600).contains(&ttl), "ttl {ttl}");
}

#[trace("FR-068-AC-7")]
#[test]
fn events_older_than_24_hours_are_dropped_on_the_next_write() {
    let Some(mut bus) = Bus::connect("activity-age") else {
        return;
    };
    let lane = lane_of(&lead(&mut bus, true));
    let now_ms: i64 = {
        let (s, us): (i64, i64) = redis::cmd("TIME").query(&mut bus.raw).unwrap();
        s * 1000 + us / 1000
    };
    let key = bus.key("activity");
    for age_h in [48_i64, 25] {
        let id = format!("{}-0", now_ms - age_h * 3_600_000);
        let _: String = redis::cmd("XADD")
            .arg(&key)
            .arg(&id)
            .arg("event")
            .arg("{}")
            .query(&mut bus.raw)
            .unwrap();
    }
    let _: String = redis::cmd("XADD")
        .arg(&key)
        .arg(format!("{}-0", now_ms - 3_600_000))
        .arg("event")
        .arg("{}")
        .query(&mut bus.raw)
        .unwrap();
    assert_eq!(bus.relay.activity_len().unwrap(), 3);
    bus.relay
        .record_activity(&lane, &event(ActivityKind::Prompt))
        .unwrap();
    // The 25 h and 48 h events are gone; the 1 h one and the new one stay.
    assert_eq!(bus.relay.activity_len().unwrap(), 2);
}

#[trace("FR-068-AC-2")]
#[test]
fn the_records_of_many_lanes_are_read_in_order_in_batches_and_a_spent_budget_is_a_timeout() {
    let Some(mut bus) = Bus::connect("activity-many") else {
        return;
    };
    // 130 lanes cross the 128-lane batch; every third one has an event.
    let lanes: Vec<Address> = (0..130)
        .map(|n| Address::new("host-c", "SWM", Some(&format!("t{n}"))))
        .collect();
    for lane in lanes.iter().step_by(3) {
        assert!(
            bus.relay
                .record_activity(lane, &event(ActivityKind::Prompt))
                .unwrap()
        );
    }
    let records = bus
        .relay
        .activity_last_many(&lanes, std::time::Duration::from_secs(5))
        .unwrap();
    assert_eq!(records.len(), 130);
    for (n, record) in records.iter().enumerate() {
        assert_eq!(record.contains_key("any"), n % 3 == 0, "lane {n}");
    }
    let spent = bus
        .relay
        .activity_last_many(&lanes, std::time::Duration::ZERO);
    assert!(spent.unwrap_err().is_timeout());
    // The connection's own timeout is back and the connection is usable.
    assert!(
        bus.relay
            .activity_last_many(&lanes[..1], std::time::Duration::from_secs(5))
            .is_ok()
    );
}
