//! Assigning work to a lane against real Redis (FR-072): the message and the lane scope.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test fixtures")]
use std::num::NonZeroUsize;

use ix_trace_rs::trace;
use relay_core::{
    Address, AgentName, Error, HerdrPlaceIds, LaneScope, Message, Place, Registration, ScopeRef,
    ScopeRefKind, Target,
    assignment::AssignError,
    directory_observation::{SourceAssociation, SourceDomain},
    fleet::HostLaneList,
};
use relay_test_support::{
    Bus as RedisBus,
    registration::{QualifiedRegistry, policies},
};

struct Bus {
    relay: relay_core::Relay,
    raw: redis::Connection,
    url: String,
    prefix: String,
    registry: QualifiedRegistry,
    registrations: Vec<Registration>,
    _support: Option<RedisBus>,
}

impl Bus {
    fn connect(test: &str) -> Option<Self> {
        let support = RedisBus::connect(test)?;
        let raw = redis::Client::open(support.url.as_str())
            .unwrap()
            .get_connection()
            .unwrap();
        let mut bus = Self::new(support.url.clone(), support.prefix.clone(), raw);
        bus._support = Some(support);
        Some(bus)
    }
    fn new(url: String, prefix: String, raw: redis::Connection) -> Self {
        let registry = QualifiedRegistry::new("host-c".parse().unwrap());
        let relay = registry.configure(
            relay_core::Relay::connect(&url, std::time::Duration::from_secs(2))
                .unwrap()
                .with_prefix(prefix.clone()),
        );
        Self {
            relay,
            raw,
            url,
            prefix,
            registry,
            registrations: Vec::new(),
            _support: None,
        }
    }
    fn key(&self, tail: &str) -> String {
        format!("{}{tail}", self.prefix)
    }
    fn keys(&mut self) -> Vec<String> {
        redis::cmd("KEYS")
            .arg(format!("{}*", self.prefix))
            .query(&mut self.raw)
            .unwrap()
    }
    fn another_connection(&self) -> relay_core::Relay {
        self.registry.configure(
            relay_core::Relay::connect(&self.url, std::time::Duration::from_secs(2))
                .unwrap()
                .with_prefix(self.prefix.clone()),
        )
    }
    fn hset_raw(&mut self, table: &str, field: &str, value: &str) {
        redis::cmd("HSET")
            .arg(self.key(table))
            .arg(field)
            .arg(value)
            .exec(&mut self.raw)
            .unwrap();
    }
    fn publish(&mut self) -> relay_core::directory_observation::ObservationAttempt {
        self.registry.publish(&mut self.relay, &self.registrations)
    }
}

#[path = "fixtures/redis_fault.rs"]
mod redis_fault;

#[path = "fixtures/codex_wake_v2.rs"]
mod codex_wake_v2;

#[path = "fixtures/codex_wake_child_guard.rs"]
mod codex_wake_child_guard;

const LANE: &str = "host-c:SWM:code";

struct PrivateRedis {
    child: std::process::Child,
    scratch: tempfile::TempDir,
}

impl PrivateRedis {
    fn start() -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let child = std::process::Command::new("redis-server")
            .args(["--port", "0", "--unixsocket"])
            .arg(scratch.path().join("redis.sock"))
            .args([
                "--unixsocketperm",
                "700",
                "--save",
                "",
                "--appendonly",
                "no",
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("native redis-server must be installed for assignment epoch tests");
        Self { child, scratch }
    }

    fn bus(&mut self) -> Bus {
        let url = format!(
            "redis+unix://{}",
            self.scratch.path().join("redis.sock").display()
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if let Ok(mut raw) =
                redis::Client::open(url.as_str()).and_then(|client| client.get_connection())
                && redis::cmd("PING")
                    .query::<String>(&mut raw)
                    .is_ok_and(|response| response == "PONG")
            {
                let prefix = "assignment-epoch:".to_owned();
                return Bus::new(url, prefix, raw);
            }
            assert!(
                self.child.try_wait().unwrap().is_none(),
                "private Redis exited"
            );
            assert!(
                std::time::Instant::now() < deadline,
                "private Redis was not ready"
            );
            std::thread::yield_now();
        }
    }
}

impl Drop for PrivateRedis {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn assignment_epoch(bus: &mut Bus) -> Option<String> {
    redis::Commands::hget(
        &mut bus.raw,
        format!("{}lane:scope-versions", bus.prefix),
        "epoch:host-c:swm:code",
    )
    .unwrap()
}

#[test]
#[trace("FR-072-AC-13", "FR-072-AC-11", "FR-057-AC-11")]
fn assignment_epoch_fresh_replay_replacement_and_invalidation_use_the_atomic_writer() {
    let mut server = PrivateRedis::start();
    let mut bus = server.bus();
    let reg = lead(&mut bus, "s-epoch", "w1:p1", "code");
    let request = scope(&["A-1", "B-2"]);
    let mail = message(&reg, "take the exact ticket assignment");
    let assigned = bus.relay.assign(LANE, &request, &mail, 0).unwrap();
    let original = assignment_epoch(&mut bus).expect("assign must write its epoch");
    let parsed: relay_work_wire::AssignmentEpochs = serde_json::from_str(&original).unwrap();
    assert_eq!(parsed.revision, "1");
    assert_eq!(parsed.set_at_ms, assigned.scope.set_at_ms);
    assert_eq!(
        parsed.tickets,
        std::collections::BTreeMap::from([
            ("A-1".into(), assigned.scope.set_at_ms),
            ("B-2".into(), assigned.scope.set_at_ms),
        ])
    );
    for revision in [0, 1] {
        assert_eq!(
            bus.relay.assign(LANE, &request, &mail, revision).unwrap(),
            assigned
        );
        assert_eq!(
            assignment_epoch(&mut bus).as_deref(),
            Some(original.as_str())
        );
        assert_eq!(queued(&mut bus, &reg), 1);
    }
    assert!(matches!(
        refused(bus.relay.assign(LANE, &scope(&["C-3"]), &mail, 0)),
        Error::Assign(AssignError::StaleScope)
    ));
    assert_eq!(
        assignment_epoch(&mut bus).as_deref(),
        Some(original.as_str())
    );
    let replacement = bus.relay.assign(LANE, &scope(&["C-3"]), &mail, 1).unwrap();
    let replacement_raw = assignment_epoch(&mut bus).unwrap();
    let replaced: relay_work_wire::AssignmentEpochs =
        serde_json::from_str(&replacement_raw).unwrap();
    assert_eq!(replaced.revision, "2");
    assert_eq!(replaced.set_at_ms, replacement.scope.set_at_ms);
    assert_eq!(
        replaced.tickets,
        std::collections::BTreeMap::from([("C-3".into(), replacement.scope.set_at_ms)])
    );
    assert!(bus.relay.assign(LANE, &request, &mail, 0).is_err());
    assert_eq!(
        assignment_epoch(&mut bus).as_deref(),
        Some(replacement_raw.as_str())
    );
    assert_eq!(queued(&mut bus, &reg), 2);

    let _: usize = redis::Commands::hdel(
        &mut bus.raw,
        format!("{}lane:scope-versions", bus.prefix),
        "epoch:host-c:swm:code",
    )
    .unwrap();
    assert_eq!(
        bus.relay.assign(LANE, &scope(&["C-3"]), &mail, 1).unwrap(),
        replacement
    );
    assert_eq!(
        assignment_epoch(&mut bus),
        None,
        "legacy replay must not heal an epoch"
    );
    let next = bus.relay.assign(LANE, &request, &mail, 2).unwrap();
    assert!(assignment_epoch(&mut bus).is_some());
    bus.relay.set_lane_scope(LANE, &next.scope, 3).unwrap();
    assert_eq!(assignment_epoch(&mut bus), None);
    bus.relay.assign(LANE, &request, &mail, 4).unwrap();
    assert!(assignment_epoch(&mut bus).is_some());
    bus.relay.clear_lane_scope(LANE, 5).unwrap();
    assert_eq!(assignment_epoch(&mut bus), None);
}

#[test]
#[trace("FR-072-AC-13", "FR-072-AC-2")]
fn assignment_epoch_non_ticket_scopes_clear_authority_and_empty_scopes_refuse() {
    let mut server = PrivateRedis::start();
    let mut bus = server.bus();
    let reg = lead(&mut bus, "s-scopes", "w1:p1", "code");
    let mail = message(&reg, "take this scope");
    let mut revision = 0;
    for kind in [ScopeRefKind::Project, ScopeRefKind::Initiative] {
        for mixed in [false, true] {
            bus.relay
                .assign(LANE, &scope(&["A-1"]), &mail, revision)
                .unwrap();
            revision += 1;
            assert!(assignment_epoch(&mut bus).is_some());
            let mut proposed = scope(&[]);
            proposed.refs.push(ScopeRef {
                kind,
                id: "12345678-1234-1234-1234-123456789abc".into(),
                label: None,
            });
            if mixed {
                proposed.refs.extend(scope(&["A-1"]).refs);
            }
            bus.relay.assign(LANE, &proposed, &mail, revision).unwrap();
            revision += 1;
            assert_eq!(assignment_epoch(&mut bus), None, "{kind:?}, mixed={mixed}");
        }
    }
    let held = bus.relay.lane_scope_versioned(LANE).unwrap();
    let before = queued(&mut bus, &reg);
    assert!(matches!(
        refused(bus.relay.assign(LANE, &scope(&[]), &mail, revision)),
        Error::Scope(relay_core::scope::ScopeError::NoRefs)
    ));
    assert_eq!(bus.relay.lane_scope_versioned(LANE).unwrap(), held);
    assert_eq!(queued(&mut bus, &reg), before);
    assert_eq!(assignment_epoch(&mut bus), None);
}

#[test]
#[trace("FR-072-AC-13", "FR-079-AC-3", "FR-079-AC-5")]
fn assignment_epoch_approved_append_retains_the_real_assign_generation() {
    let mut server = PrivateRedis::start();
    let mut bus = server.bus();
    let reg = lead(&mut bus, "s-append", "w1:p1", "code");
    let initial = bus
        .relay
        .assign(LANE, &scope(&["A-1"]), &message(&reg, "take A-1"), 0)
        .unwrap();
    assert!(assignment_epoch(&mut bus).is_some());
    let claimed = bus
        .relay
        .pop_inbox_budget(
            &reg.name,
            NonZeroUsize::new(1).unwrap(),
            8192,
            relay_core::Claim::new(relay_core::Popper::Watcher),
        )
        .unwrap();
    assert_eq!(claimed.messages.len(), 1);
    assert!(
        bus.relay
            .ack(
                &reg.name,
                claimed.batch.unwrap(),
                relay_core::Popper::Watcher
            )
            .unwrap()
    );
    let now = bus.relay.relay_now_ms().unwrap();
    let mut place = reg.place.clone().unwrap();
    place.herdr_ids.as_mut().unwrap().verified_at_ms = now;
    bus.relay
        .refresh_place(&reg.name, &place, now, true)
        .unwrap();
    bus.relay
        .put_program_doc(
            "SWM",
            None,
            &serde_json::json!({"program":"SWM"}),
            "planner",
        )
        .unwrap();
    let program = approval(&mut bus);
    let observed = bus.relay.lane_scopes().unwrap();
    let proposed = scope(&["A-1", "A-3"]);
    let appended = bus
        .relay
        .assign_approved(
            LANE, &proposed, &reg.name, 4, 1, &program, "lane", &observed,
        )
        .unwrap();
    let raw = assignment_epoch(&mut bus).unwrap();
    let epoch: relay_work_wire::AssignmentEpochs = serde_json::from_str(&raw).unwrap();
    assert_eq!(epoch.revision, "2");
    assert_eq!(epoch.set_at_ms, appended.scope.set_at_ms);
    assert_eq!(epoch.tickets["A-1"], initial.scope.set_at_ms);
    assert_eq!(epoch.tickets["A-3"], appended.scope.set_at_ms);
    assert_eq!(
        bus.relay
            .assign_approved(
                LANE, &proposed, &reg.name, 4, 1, &program, "lane", &observed
            )
            .unwrap(),
        appended
    );
    assert_eq!(assignment_epoch(&mut bus).as_deref(), Some(raw.as_str()));
    assert_eq!(queued(&mut bus, &reg), 0);
}

#[test]
#[trace("FR-072-AC-13")]
fn assignment_epoch_shared_record_preserves_existing_field_compatibility() {
    let canonical = serde_json::json!({"revision":"1","set_at_ms":42,"tickets":{"A-1":42}});
    let record: relay_work_wire::AssignmentEpochs =
        serde_json::from_value(canonical.clone()).unwrap();
    assert_eq!(serde_json::to_value(&record).unwrap(), canonical);
    let mut extended = canonical.clone();
    extended["future_field"] = serde_json::json!({"supported_by":"newer writer"});
    assert_eq!(
        serde_json::from_value::<relay_work_wire::AssignmentEpochs>(extended).unwrap(),
        record
    );
    for field in ["revision", "set_at_ms", "tickets"] {
        let mut missing = canonical.clone();
        missing.as_object_mut().unwrap().remove(field);
        assert!(
            serde_json::from_value::<relay_work_wire::AssignmentEpochs>(missing).is_err(),
            "missing {field}"
        );
        let mut wrong = canonical.clone();
        wrong[field] = serde_json::Value::Null;
        assert!(
            serde_json::from_value::<relay_work_wire::AssignmentEpochs>(wrong).is_err(),
            "wrong {field} type"
        );
    }
}

fn approval(bus: &mut Bus) -> relay_core::ProgramDoc {
    let body = serde_json::json!({
        "program": "SWM",
        "planner": "host-c:SWM:planner",
        "orchestrator": "host-c:SWM:plan",
        "lanes": [{"address":LANE},{"address":"host-c:SWM:other"}],
        "automation": {"queues":[{
            "name": "lane",
            "approval_id": "id-1",
            "approved_by": "host-c:SWM:planner",
            "lanes": [LANE,"host-c:SWM:other"],
            "tickets": ["A-2","A-3","A-4"]
        }]}
    });
    bus.relay
        .put_program_doc("SWM", Some(1), &body, "host-c:SWM:planner")
        .unwrap()
}

#[trace("FR-079-AC-2", "FR-079-AC-3", "FR-079-AC-4", "FR-079-AC-5")]
#[test]
fn approved_append_retains_epochs_and_claims_without_queuing_mail() {
    use relay_core::{RecoveryMode, RecoveryOutcome};
    let Some(mut bus) = Bus::connect("append") else {
        return;
    };
    let (reg, bound, mut req) = recovery::ready(&mut bus);
    let doc = approval(&mut bus);
    req.mode = RecoveryMode::Claim;
    req.program_revision = doc.revision;
    assert_eq!(
        bus.relay.recover_work(&req, &bound, false).unwrap(),
        RecoveryOutcome::Claimed
    );
    let next = scope(&["A-1", "A-3"]);
    let observed = bus.relay.lane_scopes().unwrap();
    let append = |bus: &mut Bus| {
        bus.relay
            .assign_approved(LANE, &next, &reg.name, 4, 1, &doc, "lane", &observed)
            .unwrap()
    };
    let assigned = append(&mut bus);
    assert!(assigned.recipients.is_empty());
    assert_eq!(append(&mut bus).scope, assigned.scope);
    assert_eq!(
        bus.relay.lane_scope_versioned(LANE).unwrap(),
        (Some(assigned.scope.clone()), 2)
    );
    assert_eq!(queued(&mut bus, &reg), 0);
    assert_eq!(bus.relay.spent_approvals(&doc, "lane").unwrap(), ["A-3"]);
    let versions = bus.key("lane:scope-versions");
    let raw: String =
        redis::Commands::hget(&mut bus.raw, versions, "epoch:host-c:swm:code").unwrap();
    let epoch: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(epoch["tickets"]["A-1"], req.scope_set_at_ms);
    assert_eq!(epoch["tickets"]["A-3"], assigned.scope.set_at_ms);
    assert_eq!(epoch["revision"], "2");
    req.scope_set_at_ms = assigned.scope.set_at_ms;
    req.assigned.push("A-3".into());
    req.observed_at_ms = bus.relay.relay_now_ms().unwrap();
    assert_eq!(
        bus.relay.recover_work(&req, &bound, false).unwrap(),
        RecoveryOutcome::Duplicate
    );
    let events: redis::streams::StreamRangeReply = redis::cmd("XRANGE")
        .arg(bus.key("coord-events"))
        .arg("-")
        .arg("+")
        .query(&mut bus.raw)
        .unwrap();
    let scopes: Vec<_> = events
        .ids
        .iter()
        .filter(|e| e.get::<String>("kind").as_deref() == Some("scope"))
        .collect();
    assert_eq!(scopes.len(), 2);
    assert_eq!(scopes[1].get::<String>("revision").unwrap(), "2");
    bus.relay.clear_lane_scope(LANE, 2).unwrap();
    refused(bus.relay.assign_approved(
        LANE,
        &scope(&["A-3"]),
        &reg.name,
        4,
        3,
        &doc,
        "lane",
        &Default::default(),
    ));
    assert_eq!(bus.relay.lane_scope_versioned(LANE).unwrap(), (None, 3));
    let refreshed = bus
        .relay
        .put_program_doc("SWM", Some(doc.revision), &doc.body, "planner")
        .unwrap();
    assert_eq!(
        bus.relay.spent_approvals(&refreshed, "lane").unwrap(),
        ["A-3"]
    );
    bus.relay
        .put_program_doc(
            "SWM",
            Some(refreshed.revision),
            &serde_json::json!({}),
            "planner",
        )
        .unwrap();
    assert!(
        bus.relay
            .spent_approvals(&refreshed, "lane")
            .unwrap()
            .is_empty()
    );
}

#[trace("FR-079-AC-2", "FR-079-AC-3", "FR-079-AC-4")]
#[test]
fn append_rejects_nonmembers_edits_pauses_and_revocation() {
    let Some(mut bus) = Bus::connect("append-refusal") else {
        return;
    };
    let (reg, bound, _) = recovery::ready(&mut bus);
    let doc = approval(&mut bus);
    let next = scope(&["A-1", "A-2"]);
    let observed = bus.relay.lane_scopes().unwrap();
    let mut forged_doc = doc.clone();
    forged_doc.body["automation"]["queues"][0]["tickets"] = serde_json::json!(["A-99"]);
    refused(bus.relay.assign_approved(
        LANE,
        &scope(&["A-1", "A-99"]),
        &reg.name,
        4,
        1,
        &forged_doc,
        "lane",
        &observed,
    ));
    refused(
        bus.relay
            .assign_approved(LANE, &next, &reg.name, 4, 0, &doc, "lane", &observed),
    );
    let try_append = |bus: &mut Bus, proposal: &LaneScope| {
        bus.relay
            .assign_approved(LANE, proposal, &reg.name, 4, 1, &doc, "lane", &observed)
    };
    let mut changed = next.clone();
    changed.description = Some("different".into());
    let mut forged = next.clone();
    forged.set_by = "host-c:SWM:other".into();
    for invalid in [
        changed,
        forged,
        scope(&["A-1"]),
        scope(&["A-2"]),
        scope(&["A-1", "A-9"]),
        scope(&["A-1", "A-3", "A-2"]),
    ] {
        assert!(matches!(
            refused(try_append(&mut bus, &invalid)),
            Error::Assign(AssignError::ApprovalChanged)
        ));
    }
    let pause = bus
        .relay
        .pause_lane(
            &relay_core::LaneWriter::new(&reg.machine, None),
            LANE,
            relay_core::PauseEnd::After(60000),
            "hold",
        )
        .unwrap();
    assert!(matches!(
        refused(try_append(&mut bus, &next)),
        Error::Assign(AssignError::Paused(_))
    ));
    bus.relay.resume_lane(LANE).unwrap();
    bus.relay
        .report_work_activity(&bound, Some(&pause))
        .unwrap();
    assert!(matches!(
        refused(try_append(&mut bus, &next)),
        Error::Assign(AssignError::Paused(_))
    ));
    bus.relay.report_work_activity(&bound, None).unwrap();
    bus.relay
        .set_lane_scope("host-c:SWM:other", &scope(&["A-100"]), 0)
        .unwrap();
    assert!(matches!(
        refused(try_append(&mut bus, &next)),
        Error::Assign(AssignError::StaleScope)
    ));
    bus.relay.clear_lane_scope("host-c:SWM:other", 1).unwrap();
    bus.relay
        .put_program_doc("SWM", Some(doc.revision), &serde_json::json!({}), "planner")
        .unwrap();
    assert!(matches!(
        refused(try_append(&mut bus, &next)),
        Error::Assign(AssignError::ApprovalChanged)
    ));
    assert_eq!(bus.relay.lane_scope_versioned(LANE).unwrap().1, 1);
    assert!(bus.relay.spent_approvals(&doc, "lane").unwrap().is_empty());
}

#[trace("FR-079-AC-3", "FR-079-AC-4", "FR-057-AC-11")]
#[test]
fn append_and_manual_reservation_have_one_winner() {
    let Some(mut bus) = Bus::connect("append-race") else {
        return;
    };
    let (reg, _, _) = recovery::ready(&mut bus);
    let doc = approval(&mut bus);
    let mut other = bus.another_connection();
    let observed = bus.relay.lane_scopes().unwrap();
    let (manual, append) = std::thread::scope(|s| {
        let manual = s.spawn(|| other.set_lane_scope("host-c:SWM:other", &scope(&["A-2"]), 0));
        let append = bus.relay.assign_approved(
            LANE,
            &scope(&["A-1", "A-2"]),
            &reg.name,
            4,
            1,
            &doc,
            "lane",
            &observed,
        );
        (manual.join().unwrap(), append)
    });
    assert_ne!(manual.is_ok(), append.is_ok());
    assert_eq!(
        bus.relay.spent_approvals(&doc, "lane").unwrap().len(),
        usize::from(append.is_ok())
    );
    assert_eq!(queued(&mut bus, &reg), 0);
}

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
    lead_of_kind(bus, session, pane, tab, "claude")
}

fn lead_of_kind(bus: &mut Bus, session: &str, pane: &str, tab: &str, kind: &str) -> Registration {
    let reg = registration(session, pane, tab, kind);
    let record = bus
        .registry
        .admit(reg.clone(), source(session, pane, tab), None);
    bus.registry.enroll(&mut bus.relay, &record);
    bus.registrations.push(reg.clone());
    bus.publish();
    let lanes: Vec<_> = bus
        .registrations
        .iter()
        .map(|registration| registration.full_address().unwrap().to_string())
        .collect();
    bus.relay.publish_lane_list(&reg.machine, &lanes).unwrap();
    reg
}

fn registration(session: &str, pane: &str, tab: &str, kind: &str) -> Registration {
    let machine: relay_core::MachineName = "host-c".parse().unwrap();
    let session: relay_core::SessionId = session.parse().unwrap();
    Registration {
        name: AgentName::for_session(&machine, &session),
        machine,
        kind: kind.into(),
        session_id: Some(session.clone()),
        cwd: None,
        codex_home: None,
        herdr_pane: Some(pane.parse().unwrap()),
        place: Some(place_of(&session, pane, tab)),
        last_seen_ms: 1,
    }
}

fn source(session: &str, pane: &str, tab: &str) -> SourceAssociation {
    SourceAssociation {
        domain: SourceDomain::Herdr,
        session: session.parse().unwrap(),
        address: format!("host-c:SWM:{tab}").parse().unwrap(),
        pane: Some(relay_core::registration::PaneLocator {
            machine: "host-c".parse().unwrap(),
            workspace: "w1".parse().unwrap(),
            tab: format!("w1:t-{pane}").parse().unwrap(),
            pane: pane.parse().unwrap(),
        }),
    }
}

fn competing_lead(
    bus: &mut Bus,
    previous: &Registration,
    session: &str,
    pane: &str,
    tab: &str,
) -> Registration {
    let lane = previous.full_address().unwrap().to_string();
    let scope = bus.relay.lane_scope_versioned(&lane).unwrap();
    let spent = bus.relay.recovery_spent(&lane).unwrap();
    let inbox = bus.key(&format!("inbox:{}", previous.name));
    let inflight = bus.key(&format!("inflight:{}", previous.name));
    let queued: Vec<Vec<u8>> = redis::Commands::lrange(&mut bus.raw, &inbox, 0, -1).unwrap();
    let claimed: Vec<Vec<u8>> = redis::Commands::lrange(&mut bus.raw, &inflight, 0, -1).unwrap();
    let original = bus
        .relay
        .registration_for_queue(&previous.name)
        .unwrap()
        .unwrap();
    let watcher = policies().directory.unwrap().watcher.unwrap();
    let subject = relay_core::directory::publication_subject(&previous.machine, &watcher);
    let publication = bus.relay.directory_state(&subject).unwrap();
    let candidate = registration(session, pane, tab, "claude");
    let record = bus
        .registry
        .admit(candidate.clone(), source(session, pane, tab), None);
    bus.relay.register(&candidate).unwrap();
    let pending = bus
        .relay
        .registration_state(&record.subject)
        .unwrap()
        .unwrap();
    assert_eq!(
        pending.binding.status,
        relay_core::machine::RegistrationStatus::Pending
    );
    assert!(
        matches!(bus.relay.observe_registration_topology(&candidate), Err(Error::Machine(ref refusal))
        if refusal.code == relay_core::machine::RejectionCode::Blocked)
    );
    assert_eq!(
        bus.relay.registration_state(&record.subject).unwrap(),
        Some(pending)
    );
    bus.relay.observe_registration_topology(previous).unwrap();
    let held = bus
        .relay
        .registration_for_queue(&previous.name)
        .unwrap()
        .unwrap();
    assert_eq!(
        held.binding.status,
        relay_core::machine::RegistrationStatus::Unverified
    );
    assert_eq!(held.binding.identity, original.binding.identity);
    assert_eq!(held.binding.native, original.binding.native);
    assert_eq!(held.binding.lease, original.binding.lease);
    assert_eq!(held.admission, original.admission);
    assert_eq!(held.home, original.home);
    assert_eq!(held.pane, original.pane);
    assert_eq!(bus.relay.directory_state(&subject).unwrap(), publication);
    assert_eq!(bus.relay.lane_scope_versioned(&lane).unwrap(), scope);
    assert_eq!(bus.relay.recovery_spent(&lane).unwrap(), spent);
    assert_eq!(
        redis::Commands::lrange::<_, Vec<Vec<u8>>>(&mut bus.raw, &inbox, 0, -1).unwrap(),
        queued
    );
    assert_eq!(
        redis::Commands::lrange::<_, Vec<Vec<u8>>>(&mut bus.raw, &inflight, 0, -1).unwrap(),
        claimed
    );
    bus.registrations.push(candidate.clone());
    candidate
}

fn message(to: &Registration, text: &str) -> Message {
    Message {
        from: "ix-board".parse().unwrap(),
        to: Target::Agent(to.name.clone()),
        text: text.into(),
        sent_at_ms: 1,
        forwarded: false,
        assignment: None,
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
    let original = bus.relay.registration_for_queue(&reg.name).unwrap();
    let mut place = reg.place.clone().unwrap();
    place.herdr_ids.as_mut().unwrap().verified_at_ms = 3;
    bus.relay.refresh_place(&reg.name, &place, 3, true).unwrap();
    assert_eq!(
        bus.relay.registration_for_queue(&reg.name).unwrap(),
        original
    );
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
    let registry = QualifiedRegistry::new("oldhost".parse().unwrap());
    bus.relay = registry.configure(bus.another_connection());
    let source = SourceAssociation {
        domain: SourceDomain::Herdr,
        session: "s-1".parse().unwrap(),
        address: "oldhost:SWM:code".parse().unwrap(),
        pane: Some(relay_core::registration::PaneLocator {
            machine: "oldhost".parse().unwrap(),
            workspace: "w1".parse().unwrap(),
            tab: "w1:t-w1:p1".parse().unwrap(),
            pane: "w1:p1".parse().unwrap(),
        }),
    };
    let record = registry.admit(restored.clone(), source, None);
    registry.enroll(&mut bus.relay, &record);
    registry.publish(&mut bus.relay, std::slice::from_ref(&restored));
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
    let other = competing_lead(&mut bus, &reg, "s-2", "w1:p2", "code");
    assert!(matches!(
        bus.relay.assign(LANE, &proposed, &msg, 0),
        Err(Error::Assign(AssignError::SessionChanged(_)))
    ));
    assert_eq!(queued(&mut bus, &reg), 0);
    assert_eq!(queued(&mut bus, &other), 0);
    assert_eq!(bus.relay.lane_scope_versioned(LANE).unwrap(), (None, 0));
    let Some(mut bus) = Bus::connect("assign-moved-session") else {
        return;
    };
    let reg = lead(&mut bus, "s-1", "w1:p1", "code");
    let msg = message(&reg, "go");
    let session = reg.session_id.as_ref().unwrap();
    let mut moved = reg.clone();
    moved.place = Some(place_of(session, "w1:p1", "moved"));
    let source = SourceAssociation {
        domain: SourceDomain::Herdr,
        session: "s-1".parse().unwrap(),
        address: "host-c:SWM:moved".parse().unwrap(),
        pane: Some(relay_core::registration::PaneLocator {
            machine: "host-c".parse().unwrap(),
            workspace: "w1".parse().unwrap(),
            tab: "w1:t-w1:p1".parse().unwrap(),
            pane: "w1:p1".parse().unwrap(),
        }),
    };
    bus.registry.relocate(&mut bus.relay, moved.clone(), source);
    *bus.registrations
        .iter_mut()
        .find(|candidate| candidate.name == reg.name)
        .unwrap() = moved;
    bus.publish();
    assert!(matches!(
        bus.relay.assign(LANE, &proposed, &msg, 0),
        Err(Error::Assign(AssignError::SessionChanged(_)))
    ));
    assert_eq!(queued(&mut bus, &reg), 0);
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
    let other = competing_lead(&mut bus, &reg, "s-2", "w1:p2", "équipe");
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

mod recovery {
    use super::*;
    use relay_core::{
        ActivityEvent, ActivityKind, Claim, CodexWakeCompletion, CodexWakeLease, CodexWakeRequest,
        Harness, LaneWriter, PauseEnd, Popper, RecoveryMode, RecoveryOutcome, RecoveryRequest,
        receipts::{DeliveryEvidence, ReceiptOutcome, ReceiptRequest},
        work::WorkBinding,
    };
    use sha2::{Digest, Sha256};

    pub(super) fn ready(bus: &mut Bus) -> (Registration, WorkBinding, RecoveryRequest) {
        ready_at(bus, "code")
    }

    fn ready_at(bus: &mut Bus, tab: &str) -> (Registration, WorkBinding, RecoveryRequest) {
        ready_of_kind(bus, tab, "claude")
    }

    fn ready_of_kind(
        bus: &mut Bus,
        tab: &str,
        kind: &str,
    ) -> (Registration, WorkBinding, RecoveryRequest) {
        let reg = lead_of_kind(bus, "s-1", "w1:p1", tab, kind);
        let lane = reg.full_address().unwrap().to_string();
        let now = bus.relay.relay_now_ms().unwrap();
        let heartbeat=serde_json::from_value(serde_json::json!({"machine":"host-c","pid":1,"version":"test","started_at_ms":1,"last_tick_ms":now,"sweep_secs":15,"herdr_ok":true,"redis_ok":true,"leads_watched":1})).unwrap();
        bus.relay
            .write_heartbeat(&heartbeat, std::time::Duration::from_secs(60))
            .unwrap();
        bus.relay
            .put_program_doc(
                "SWM",
                None,
                &serde_json::json!({"program":"SWM"}),
                "planner",
            )
            .unwrap();
        let bound = WorkBinding {
            machine: reg.machine.clone(),
            pane: reg.herdr_pane.clone().unwrap(),
            session: reg.session_id.clone().unwrap(),
            process_id: 4,
            kind: kind.into(),
            address: lane.clone(),
        };
        let held = bus
            .relay
            .set_lane_scope(&lane, &scope(&["A-1"]), 0)
            .unwrap();
        bus.relay
            .record_activity(
                &lane.parse().unwrap(),
                &ActivityEvent::new(
                    ActivityKind::Idle,
                    if kind == "codex" {
                        Harness::Codex
                    } else {
                        Harness::Claude
                    },
                    "s-1",
                    now,
                ),
            )
            .unwrap();
        let req = RecoveryRequest {
            version: 1,
            mode: RecoveryMode::Wake,
            program: "SWM".into(),
            program_revision: 1,
            lane,
            session: bound.session.clone(),
            pane: bound.pane.clone(),
            process_id: 4,
            assigned: vec!["A-1".into()],
            scope_set_at_ms: held.set_at_ms,
            ticket: "A-1".into(),
            claim: "a".repeat(64),
            observed_at_ms: bus.relay.relay_now_ms().unwrap(),
        };
        (reg, bound, req)
    }

    pub(super) fn codex_build_fixture(
        bus: &mut Bus,
    ) -> (
        Registration,
        WorkBinding,
        WorkBinding,
        RecoveryRequest,
        CodexWakeRequest,
    ) {
        codex_build_fixture_at(bus, "code")
    }

    fn codex_build_fixture_at(
        bus: &mut Bus,
        tab: &str,
    ) -> (
        Registration,
        WorkBinding,
        WorkBinding,
        RecoveryRequest,
        CodexWakeRequest,
    ) {
        let (recipient, binding, mut recovery) = ready_of_kind(bus, tab, "codex");
        let lane = binding.address.clone();
        let coordinator = lead(bus, "coordinator-session", "w1:p2", "coord");
        let now = bus.relay.relay_now_ms().unwrap();
        bus.relay
            .send(&message(
                &coordinator,
                "Initialize the existing receipt stream",
            ))
            .unwrap();
        bus.publish();
        let coordinator_lane = "host-c:SWM:coord";
        let watcher = WorkBinding {
            machine: coordinator.machine,
            pane: coordinator.herdr_pane.unwrap(),
            session: coordinator.session_id.unwrap(),
            process_id: 9,
            kind: coordinator.kind,
            address: coordinator_lane.into(),
        };
        let program = bus
            .relay
            .put_program_doc(
                "SWM",
                Some(recovery.program_revision),
                &serde_json::json!({
                    "program":"SWM",
                    "coordinator":coordinator_lane,
                    "planner":"host-c:SWM:planner",
                    "orchestrator":"host-c:SWM:plan",
                    "lanes":[{"address":lane}],
                    "automation":{"queues":[{
                        "name":"lane",
                        "approval_id":"follow-up",
                        "approved_by":"host-c:SWM:planner",
                        "lanes":[lane],
                        "tickets":["A-2"]
                    }]}
                }),
                coordinator_lane,
            )
            .unwrap();
        recovery.program_revision = program.revision;
        recovery.observed_at_ms = bus.relay.relay_now_ms().unwrap();
        let request = CodexWakeRequest {
            version: 1,
            program: "SWM".into(),
            program_revision: program.revision,
            lane,
            scope_set_at_ms: recovery.scope_set_at_ms,
            ticket: "A-1".into(),
            ticket_epoch_ms: recovery.scope_set_at_ms,
            attempt_sha256: "a".repeat(64),
            queued_at_ms: recovery.scope_set_at_ms,
            running_at_ms: now,
            observed_at_ms: recovery.observed_at_ms,
        };
        (recipient, binding, watcher, recovery, request)
    }

    fn ordinary_wake_claim(recovery: &RecoveryRequest) -> String {
        let encoded = serde_json::to_vec(&(
            "SWM",
            LANE.to_lowercase(),
            ["A-1"],
            recovery.scope_set_at_ms,
            "A-1",
            "CHECK_WORK",
            Some("build-aaaaaaaaaaaaaaaa-succeeded"),
        ))
        .unwrap();
        format!("{:x}", Sha256::digest(encoded))
    }

    #[test]
    #[trace("FR-078-AC-9")]
    fn resumed_placement_refuses_unicode_case_alias_in_owner_or_directory() {
        if std::env::var("IX_RELAY_CODEX_WAKE_ROUTE").as_deref() != Ok("scoped") {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "recovery::resumed_placement_refuses_unicode_case_alias_in_owner_or_directory",
                    "--nocapture",
                ])
                .env("IX_RELAY_CODEX_WAKE_ROUTE", "scoped")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        let Some(mut bus) = Bus::connect("scoped-resume-unicode") else {
            return;
        };
        let (registered, old, watcher, _, mut request) = codex_build_fixture_at(&mut bus, "Équipe");
        let lane = &old.address;
        let alias = "host-c:SWM:équipe";
        assert_eq!(
            lane.parse::<Address>().unwrap(),
            alias.parse::<Address>().unwrap()
        );
        assert!(!lane.eq_ignore_ascii_case(alias));
        let program = bus.relay.program_doc("SWM").unwrap().unwrap();
        let listed = bus.relay.lane_scopes().unwrap();
        let (_, revision) = bus.relay.lane_scope_versioned(lane).unwrap();
        let assigned = bus
            .relay
            .assign_approved(
                lane,
                &scope(&["A-1", "A-2"]),
                &registered.name,
                old.process_id,
                revision,
                &program,
                "lane",
                &listed,
            )
            .unwrap();
        request.scope_set_at_ms = assigned.scope.set_at_ms;
        request.observed_at_ms = bus.relay.relay_now_ms().unwrap();
        assert!(
            bus.relay
                .renew_scoped_codex_wake("SWM", lane, &watcher)
                .unwrap()
        );
        assert!(
            bus.relay
                .register_codex_wake(&request, &watcher, &old)
                .unwrap()
                .is_some()
        );
        let replacement = WorkBinding {
            process_id: old.process_id + 1,
            ..old.clone()
        };
        let place = registered.verified_place().unwrap().clone();
        let original = bus
            .relay
            .registration_for_queue(&registered.name)
            .unwrap()
            .unwrap();
        let watcher_owner = policies().directory.unwrap().watcher.unwrap();
        let subject = relay_core::directory::publication_subject(&old.machine, &watcher_owner);
        let publication = bus.relay.directory_state(&subject).unwrap().unwrap();
        let wake_key = bus.key("codex-wake:host-c:swm:équipe");
        let original_wake: Vec<u8> = redis::Commands::get(&mut bus.raw, &wake_key).unwrap();
        let expiry: i64 = redis::cmd("PEXPIRETIME")
            .arg(&wake_key)
            .query(&mut bus.raw)
            .unwrap();
        assert!(
            bus.relay
                .retains_codex_resume_registration(&replacement, "SWM")
                .unwrap()
        );

        let alias_binding = WorkBinding {
            address: alias.into(),
            ..replacement.clone()
        };
        assert!(
            !bus.relay
                .retains_codex_resume_registration(&alias_binding, "SWM")
                .unwrap()
        );
        let mut unissued_place = place.clone();
        unissued_place.tab = "équipe".into();
        assert!(
            matches!(bus.relay.observe_scoped_codex_resume(&alias_binding, &unissued_place),
            Err(Error::Machine(ref refusal)) if refusal.code == relay_core::machine::RejectionCode::EvidenceUnknown)
        );
        assert_eq!(
            bus.relay.registration_for_queue(&registered.name).unwrap(),
            Some(original.clone())
        );
        assert_eq!(
            bus.relay.directory_state(&subject).unwrap(),
            Some(publication)
        );
        let current = bus
            .relay
            .observe_scoped_codex_resume(&replacement, &place)
            .unwrap()
            .unwrap();
        assert_eq!(current.binding.identity, original.binding.identity);
        assert_eq!(current.binding.native, original.binding.native);
        bus.publish();
        assert!(matches!(
            bus.relay
                .directory_recipient(&lane.parse().unwrap())
                .unwrap(),
            relay_core::DirectoryRead::Unique(_)
        ));
        assert_eq!(
            redis::Commands::get::<_, Vec<u8>>(&mut bus.raw, &wake_key).unwrap(),
            original_wake
        );
        assert_eq!(
            redis::cmd("PEXPIRETIME")
                .arg(&wake_key)
                .query::<i64>(&mut bus.raw)
                .unwrap(),
            expiry
        );
    }

    #[trace("FR-078-AC-8", "FR-078-AC-9", "FR-078-AC-10")]
    #[test]
    fn scoped_build_wake_rebinds_only_the_exact_live_assignment() {
        let name = "recovery::scoped_build_wake_rebinds_only_the_exact_live_assignment";
        if std::env::var("IX_RELAY_CODEX_WAKE_ROUTE").as_deref() != Ok("scoped") {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", name, "--nocapture"])
                .env("IX_RELAY_CODEX_WAKE_ROUTE", "scoped")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        let Some(mut bus) = Bus::connect("scoped-wake-rebind") else {
            return;
        };
        let (recipient, old, watcher, mut recovery, mut request) = codex_build_fixture(&mut bus);
        let accepted_claim = ordinary_wake_claim(&recovery);
        let replacement = WorkBinding {
            process_id: old.process_id + 1,
            ..old.clone()
        };
        let renew = |bus: &mut Bus| {
            assert!(
                bus.relay
                    .renew_scoped_codex_wake("SWM", LANE, &watcher)
                    .unwrap()
            );
        };
        renew(&mut bus);
        let legacy_assignment = bus
            .relay
            .register_codex_wake(&request, &watcher, &old)
            .unwrap()
            .unwrap();
        assert!(
            bus.relay
                .rebind_scoped_codex_wake(&legacy_assignment, &replacement)
                .unwrap()
                .is_none()
        );

        // Approved append establishes the existing ticket's real assignment epoch.
        let program = bus.relay.program_doc("SWM").unwrap().unwrap();
        let observed = bus.relay.lane_scopes().unwrap();
        let (_, revision) = bus.relay.lane_scope_versioned(LANE).unwrap();
        let assigned = bus
            .relay
            .assign_approved(
                LANE,
                &scope(&["A-1", "A-2"]),
                &recipient.name,
                old.process_id,
                revision,
                &program,
                "lane",
                &observed,
            )
            .unwrap();
        request.scope_set_at_ms = assigned.scope.set_at_ms;
        request.observed_at_ms = request.running_at_ms;
        let lease = bus
            .relay
            .register_codex_wake(&request, &watcher, &old)
            .unwrap()
            .unwrap();
        let lease_key = bus.key("codex-wake:host-c:swm:code");
        let original_expiry: i64 = redis::cmd("PEXPIRETIME")
            .arg(&lease_key)
            .query(&mut bus.raw)
            .unwrap();
        let prefix = bus.relay.scoped_codex_wake_prefix("SWM").unwrap();
        let ready_key = format!("{prefix}ready:{}", LANE.to_lowercase());
        let _: () = redis::Commands::del(&mut bus.raw, &ready_key).unwrap();
        assert!(
            bus.relay
                .rebind_scoped_codex_wake(&lease, &replacement)
                .unwrap()
                .is_none()
        );
        renew(&mut bus);
        let watcher_owner = policies().directory.unwrap().watcher.unwrap();
        let subject = relay_core::directory::publication_subject(&old.machine, &watcher_owner);
        let publication = bus.relay.directory_state(&subject).unwrap().unwrap();
        let incomplete = bus.relay.begin_directory_observation(&old.machine).unwrap();
        assert!(
            matches!(bus.relay.publish_directory(&incomplete, &incomplete.event, &[]),
            Err(Error::Machine(ref refusal)) if refusal.code == relay_core::machine::RejectionCode::EvidenceUnknown)
        );
        assert_eq!(
            bus.relay.directory_state(&subject).unwrap(),
            Some(publication.clone())
        );
        let registered = bus
            .relay
            .registration_for_queue(&recipient.name)
            .unwrap()
            .unwrap();
        let place = recipient.verified_place().unwrap().clone();
        assert!(
            bus.relay
                .retains_codex_resume_registration(&replacement, "SWM")
                .unwrap()
        );
        let other_pane = WorkBinding {
            pane: "w21:p8".parse().unwrap(),
            ..replacement.clone()
        };
        assert!(
            !bus.relay
                .retains_codex_resume_registration(&other_pane, "SWM")
                .unwrap()
        );
        assert!(
            bus.relay
                .observe_scoped_codex_resume(&other_pane, &place)
                .unwrap()
                .is_none()
        );
        assert!(
            !bus.relay
                .retains_codex_resume_registration(&replacement, "OTHER")
                .unwrap()
        );
        let scoped_prefix = bus.relay.scoped_codex_wake_prefix("SWM").unwrap();
        let resume_before: Vec<u8> = redis::Commands::get(&mut bus.raw, &lease_key).unwrap();
        let current = bus
            .relay
            .observe_scoped_codex_resume(&replacement, &place)
            .unwrap()
            .unwrap();
        assert_eq!(current.binding.identity, registered.binding.identity);
        assert_eq!(current.binding.native, registered.binding.native);
        assert_eq!(current.binding.queue, registered.binding.queue);
        assert_eq!(
            bus.relay.directory_state(&subject).unwrap(),
            Some(publication.clone()),
            "resume source observation does not mint publication coverage or P13"
        );
        bus.publish();
        assert!(matches!(
            bus.relay
                .directory_recipient(&LANE.parse().unwrap())
                .unwrap(),
            relay_core::DirectoryRead::Unique(_)
        ));
        assert_eq!(
            redis::Commands::get::<_, Vec<u8>>(&mut bus.raw, &lease_key).unwrap(),
            resume_before
        );
        assert_eq!(
            redis::cmd("PEXPIRETIME")
                .arg(&lease_key)
                .query::<i64>(&mut bus.raw)
                .unwrap(),
            original_expiry,
            "resume observation and genuine publication do not renew wake custody"
        );

        let foreign = WorkBinding {
            session: "other-session".parse().unwrap(),
            ..replacement.clone()
        };
        let mut other_attempt = lease.clone();
        other_attempt.request.attempt_sha256 = "b".repeat(64);
        let mut other_epoch = lease.clone();
        other_epoch.request.ticket_epoch_ms += 1;
        for (expected, successor) in [
            (&lease, &foreign),
            (&lease, &old),
            (&other_attempt, &replacement),
            (&other_epoch, &replacement),
        ] {
            assert!(
                bus.relay
                    .rebind_scoped_codex_wake(expected, successor)
                    .unwrap()
                    .is_none()
            );
        }
        assert_eq!(
            bus.relay.read_codex_wake(LANE, &lease.id).unwrap(),
            Some(lease.clone())
        );
        let original_record: Vec<u8> = redis::Commands::get(&mut bus.raw, &lease_key).unwrap();
        let mut writer = redis::Client::open(bus.url.as_str())
            .unwrap()
            .get_connection()
            .unwrap();
        let (mut guarded, proxy) =
            redis_fault::intercept(&bus.url, &bus.prefix, "EXEC", move || {
                // Authority has been read. Remove readiness before forwarding EXEC.
                let removed: usize = redis::Commands::del(&mut writer, ready_key).unwrap();
                assert_eq!(removed, 1);
                false
            });
        guarded = guarded.with_machine_policies(policies());
        let refused = guarded.rebind_scoped_codex_wake(&lease, &replacement);
        drop(guarded);
        proxy.join().unwrap();
        assert_eq!(
            refused.unwrap(),
            None,
            "readiness removal must abort rebind"
        );
        let retained_record: Vec<u8> = redis::Commands::get(&mut bus.raw, &lease_key).unwrap();
        assert_eq!(
            retained_record, original_record,
            "retain the original lease"
        );
        let retained_expiry: i64 = redis::cmd("PEXPIRETIME")
            .arg(&lease_key)
            .query(&mut bus.raw)
            .unwrap();
        assert_eq!(
            retained_expiry, original_expiry,
            "retain the absolute expiry"
        );

        renew(&mut bus);
        let rebound = bus
            .relay
            .rebind_scoped_codex_wake(&lease, &replacement)
            .unwrap()
            .unwrap();
        assert_eq!(
            rebound,
            CodexWakeLease {
                recipient: replacement.clone(),
                ..lease.clone()
            }
        );
        let expiry: i64 = redis::cmd("PEXPIRETIME")
            .arg(&lease_key)
            .query(&mut bus.raw)
            .unwrap();
        assert_eq!(expiry, original_expiry);
        let competing = WorkBinding {
            process_id: replacement.process_id + 1,
            ..replacement.clone()
        };
        assert!(
            bus.relay
                .rebind_scoped_codex_wake(&lease, &competing)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            bus.relay
                .scoped_codex_wake_recipient("SWM", LANE, &watcher)
                .unwrap(),
            Some(replacement.clone())
        );

        let next = CodexWakeRequest {
            observed_at_ms: bus.relay.relay_now_ms().unwrap(),
            ..request.clone()
        };
        assert!(next.observed_at_ms > rebound.request.observed_at_ms);
        let different_attempt = CodexWakeRequest {
            attempt_sha256: "b".repeat(64),
            ..next.clone()
        };
        assert!(
            bus.relay
                .renew_scoped_codex_wake_lease(&rebound, &different_attempt)
                .unwrap()
                .is_none()
        );
        let record: Vec<u8> = redis::Commands::get(&mut bus.raw, &lease_key).unwrap();
        let mut writer = redis::Client::open(bus.url.as_str())
            .unwrap()
            .get_connection()
            .unwrap();
        let removing = lease_key.clone();
        let (mut guarded, proxy) =
            redis_fault::intercept(&bus.url, &bus.prefix, "EXEC", move || {
                let expired: i64 = redis::cmd("PEXPIREAT")
                    .arg(removing)
                    .arg(1)
                    .query(&mut writer)
                    .unwrap();
                assert_eq!(expired, 1);
                false
            });
        guarded = guarded.with_machine_policies(policies());
        let renewal = guarded.renew_scoped_codex_wake_lease(&rebound, &next);
        drop(guarded);
        proxy.join().unwrap();
        assert_eq!(renewal.unwrap(), None);
        assert_eq!(
            redis::Commands::get::<_, Option<Vec<u8>>>(&mut bus.raw, &lease_key).unwrap(),
            None
        );

        // Restore the fixture's exact pre-expiry bytes and deadline to exercise
        // the success case and its unchanged claim on the same assignment.
        let _: () = redis::cmd("SET")
            .arg(&lease_key)
            .arg(record)
            .arg("PXAT")
            .arg(original_expiry)
            .query(&mut bus.raw)
            .unwrap();
        let renewed = bus
            .relay
            .renew_scoped_codex_wake_lease(&rebound, &next)
            .unwrap()
            .unwrap();
        assert!(renewed.expires_at_ms > original_expiry);
        assert_eq!(
            renewed,
            CodexWakeLease {
                request: next,
                observed_at_ms: renewed.observed_at_ms,
                expires_at_ms: renewed.expires_at_ms,
                ..rebound.clone()
            }
        );

        let completion = CodexWakeCompletion {
            lease_id: lease.id,
            attempt_sha256: request.attempt_sha256,
            finished_at_ms: request.running_at_ms,
            terminal_state: "succeeded".into(),
        };
        recovery.scope_set_at_ms = assigned.scope.set_at_ms;
        recovery.assigned.push("A-2".into());
        recovery.observed_at_ms = bus.relay.relay_now_ms().unwrap();
        assert_eq!(
            bus.relay
                .recover_codex_wake(&recovery, &watcher, &old, true, &completion)
                .unwrap(),
            RecoveryOutcome::Refused
        );
        recovery.process_id = replacement.process_id;
        assert_eq!(
            bus.relay
                .recover_codex_wake(&recovery, &watcher, &replacement, true, &completion)
                .unwrap(),
            RecoveryOutcome::Queued
        );
        let queued: String = redis::Commands::lindex(
            &mut bus.raw,
            format!("{scoped_prefix}inbox:{}", recipient.name),
            0,
        )
        .unwrap();
        let queued: serde_json::Value = serde_json::from_str(&queued).unwrap();
        let command = format!(
            "ix-board lead check --program SWM --lane '{LANE}' --build-wake codex-wake-v2:{}",
            completion.lease_id
        );
        assert!(
            queued["text"]
                .as_str()
                .unwrap()
                .lines()
                .any(|line| line == command)
        );
        assert_eq!(
            bus.relay
                .recover_codex_wake(&recovery, &watcher, &replacement, true, &completion)
                .unwrap(),
            RecoveryOutcome::Duplicate
        );
        assert_eq!(bus.relay.recovery_spent(LANE).unwrap(), [accepted_claim]);
        let next = CodexWakeRequest {
            observed_at_ms: bus.relay.relay_now_ms().unwrap(),
            ..renewed.request.clone()
        };
        assert!(next.observed_at_ms > renewed.request.observed_at_ms);
        assert!(
            bus.relay
                .renew_scoped_codex_wake_lease(&renewed, &next)
                .unwrap()
                .is_none()
        );
        bus.relay
            .clear_lane_scope(LANE, rebound.scope_revision)
            .unwrap();
        assert!(
            bus.relay
                .rebind_scoped_codex_wake(&rebound, &competing)
                .unwrap()
                .is_none()
        );
    }

    #[trace("FR-078-AC-1", "FR-078-AC-2", "FR-078-AC-4")]
    #[test]
    fn registered_codex_build_wake_shares_the_original_recovery_fence() {
        let Some(mut bus) = Bus::connect("registered-codex-wake") else {
            return;
        };
        let (recipient, binding, watcher, mut recovery, request) = codex_build_fixture(&mut bus);
        let now = request.running_at_ms;
        let lease = bus
            .relay
            .register_codex_wake(&request, &watcher, &binding)
            .unwrap()
            .unwrap();
        let renewed = bus
            .relay
            .register_codex_wake(&request, &watcher, &binding)
            .unwrap()
            .unwrap();
        assert_eq!(lease.id, renewed.id);
        assert_eq!(
            bus.relay.read_codex_wake(LANE, &lease.id).unwrap(),
            Some(renewed)
        );
        let mut completion = CodexWakeCompletion {
            lease_id: lease.id,
            attempt_sha256: "b".repeat(64),
            finished_at_ms: now,
            terminal_state: "succeeded".into(),
        };
        assert_eq!(
            bus.relay
                .recover_codex_wake(&recovery, &watcher, &binding, true, &completion)
                .unwrap(),
            RecoveryOutcome::Refused,
        );
        assert_eq!(queued(&mut bus, &recipient), 0);
        completion.attempt_sha256 = request.attempt_sha256;
        recovery.claim = ordinary_wake_claim(&recovery);
        assert_eq!(
            bus.relay.recover_work(&recovery, &binding, true).unwrap(),
            RecoveryOutcome::Refused,
        );
        assert_eq!(queued(&mut bus, &recipient), 0);
        assert_eq!(
            bus.relay
                .recover_codex_wake(&recovery, &watcher, &binding, true, &completion)
                .unwrap(),
            RecoveryOutcome::Queued,
        );
        let lease_key = bus.key("codex-wake:host-c:swm:code");
        let (): () = redis::Commands::del(&mut bus.raw, lease_key).unwrap();
        assert_eq!(
            bus.relay.recover_work(&recovery, &binding, true).unwrap(),
            RecoveryOutcome::Duplicate,
        );
        assert_eq!(queued(&mut bus, &recipient), 1);
        let observed_at_ms = bus.relay.relay_now_ms().unwrap();
        let receipts = bus
            .relay
            .receipt_export(&ReceiptRequest {
                since_ms: now,
                until_ms: observed_at_ms,
                now_ms: observed_at_ms,
                page_size: 10,
                after: None,
            })
            .unwrap();
        let wakes: Vec<_> = receipts
            .events
            .iter()
            .filter(|row| row.event.sender == "ix-board-recovery")
            .collect();
        assert_eq!(wakes.len(), 1);
        assert_eq!(wakes[0].event.outcome, ReceiptOutcome::Queued);
        assert_eq!(wakes[0].event.target, recipient.name.as_str());
        bus.relay.clear_lane_scope(LANE, 1).unwrap();
        assert!(
            bus.relay
                .read_codex_wake(LANE, &completion.lease_id)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            bus.relay
                .recover_codex_wake(&recovery, &watcher, &binding, true, &completion)
                .unwrap(),
            RecoveryOutcome::Refused,
        );
        assert_eq!(queued(&mut bus, &recipient), 1);
    }

    #[trace("FR-1582-AC-1", "FR-1582-AC-4")]
    #[test]
    fn recovery_order_snapshot_rechecks_its_persisted_fence_and_m14_binding() {
        if std::env::var("IX_RELAY_CODEX_WAKE_ROUTE").as_deref() == Ok("scoped") {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "recovery::recovery_order_snapshot_rechecks_its_persisted_fence_and_m14_binding",
                    "--nocapture",
                ])
                .env_remove("IX_RELAY_CODEX_WAKE_ROUTE")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        let Some(mut bus) = Bus::connect("recovery-order-final-fence") else {
            return;
        };
        let (recipient, binding, watcher, mut recovery, request) = codex_build_fixture(&mut bus);
        recovery.claim = ordinary_wake_claim(&recovery);
        let lease = bus
            .relay
            .register_codex_wake(&request, &watcher, &binding)
            .unwrap()
            .unwrap();
        let completion = CodexWakeCompletion {
            lease_id: lease.id,
            attempt_sha256: request.attempt_sha256.clone(),
            finished_at_ms: request.running_at_ms,
            terminal_state: "succeeded".into(),
        };
        assert_eq!(
            bus.relay
                .recover_codex_wake(&recovery, &watcher, &binding, true, &completion)
                .unwrap(),
            RecoveryOutcome::Queued
        );

        let popped = bus
            .relay
            .pop_inbox_budget(
                &recipient.name,
                NonZeroUsize::new(1).unwrap(),
                8192,
                Claim::new(Popper::Watcher),
            )
            .unwrap();
        let batch = popped.batch.unwrap();
        let snapshot = bus
            .relay
            .prepare_delivery(&recipient.name, batch, Popper::Watcher)
            .unwrap();
        assert_eq!(snapshot.recovery_orders, [true]);
        let claim = snapshot.claims[0].as_ref().unwrap();
        assert!(
            bus.relay
                .recovery_order_current(&recipient.name, claim)
                .unwrap()
        );

        bus.relay.clear_lane_scope(LANE, 1).unwrap();
        assert!(
            !bus.relay
                .recovery_order_current(&recipient.name, claim)
                .unwrap()
        );
    }

    #[trace("FR-078-AC-5", "FR-078-AC-6", "FR-079-AC-5")]
    #[test]
    fn scoped_build_wake_uses_only_its_program_mailbox_and_preserves_the_fence() {
        // Exercise the production configuration without mutating this parallel test process.
        let name =
            "recovery::scoped_build_wake_uses_only_its_program_mailbox_and_preserves_the_fence";
        if std::env::var("IX_RELAY_CODEX_WAKE_ROUTE").as_deref() != Ok("scoped") {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", name, "--nocapture"])
                .env("IX_RELAY_CODEX_WAKE_ROUTE", "scoped")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }

        #[derive(Clone, Copy)]
        enum End {
            Delivered,
            Replaced,
            AbandonedQueued,
            AbandonedInFlight,
        }
        for end in [
            End::Delivered,
            End::Replaced,
            End::AbandonedQueued,
            End::AbandonedInFlight,
        ] {
            let Some(mut bus) = Bus::connect("scoped-wake-isolation") else {
                return;
            };
            let (recipient, binding, watcher, mut recovery, request) =
                codex_build_fixture(&mut bus);
            let prefix = bus.relay.scoped_codex_wake_prefix("SWM").unwrap();
            let ready_key = format!("{prefix}ready:{}", LANE.to_lowercase());
            let scoped_inbox = format!("{prefix}inbox:{}", recipient.name);
            let lease_key = bus.key("codex-wake:host-c:swm:code");
            let mut scoped = bus.another_connection().with_prefix(prefix);
            let mut unrelated = bus
                .another_connection()
                .with_prefix(bus.relay.scoped_codex_wake_prefix("SECOND").unwrap());
            let pop = |relay: &mut relay_core::Relay, claim| {
                relay
                    .pop_inbox_budget(&recipient.name, NonZeroUsize::new(1).unwrap(), 8192, claim)
                    .unwrap()
            };
            let normal_claim = Claim::new(Popper::Watcher);
            let scoped_claim = normal_claim.scoped_codex_wake();

            for (program, lane, coordinator) in [
                ("SWM", LANE, &binding),
                ("SWM", "host-c:SWM:other", &watcher),
                ("SECOND", LANE, &watcher),
            ] {
                assert!(
                    !bus.relay
                        .renew_scoped_codex_wake(program, lane, coordinator)
                        .unwrap()
                );
            }
            assert!(
                bus.relay
                    .register_codex_wake(&request, &watcher, &binding)
                    .unwrap()
                    .is_none()
            );
            let renew = |bus: &mut Bus| {
                assert!(
                    bus.relay
                        .renew_scoped_codex_wake("SWM", LANE, &watcher)
                        .unwrap()
                );
            };
            renew(&mut bus);
            let ttl: i64 = redis::Commands::pttl(&mut bus.raw, &ready_key).unwrap();
            assert!((1..=10_000).contains(&ttl), "{ttl}");
            let lease = bus
                .relay
                .register_codex_wake(&request, &watcher, &binding)
                .unwrap()
                .unwrap();
            assert_eq!(
                bus.relay
                    .scoped_codex_wake_recipient("SWM", LANE, &watcher)
                    .unwrap(),
                Some(binding.clone())
            );
            assert!(
                bus.relay
                    .scoped_codex_wake_recipient("SECOND", LANE, &watcher)
                    .unwrap()
                    .is_none()
            );
            assert!(
                bus.relay
                    .scoped_codex_wake_recipient("SWM", LANE, &binding)
                    .unwrap()
                    .is_none()
            );
            let completion = CodexWakeCompletion {
                lease_id: lease.id.clone(),
                attempt_sha256: request.attempt_sha256,
                finished_at_ms: request.running_at_ms,
                terminal_state: "succeeded".into(),
            };
            recovery.claim = ordinary_wake_claim(&recovery);
            let complete = |bus: &mut Bus| {
                bus.relay
                    .recover_codex_wake(&recovery, &watcher, &binding, true, &completion)
                    .unwrap()
            };

            // A stopped consumer cannot authorize a new wait or turn a completed one into
            // ordinary mail. Keep the old watcher-capability key absent for the whole run.
            let capability = bus.key("recovery-v1:host-c");
            let _: () = redis::Commands::del(&mut bus.raw, capability).unwrap();
            let _: () = redis::Commands::pexpire_at(&mut bus.raw, &ready_key, 0).unwrap();
            assert!(
                bus.relay
                    .read_codex_wake(LANE, &lease.id)
                    .unwrap()
                    .is_none()
            );
            assert_eq!(complete(&mut bus), RecoveryOutcome::Refused);
            assert_eq!(
                bus.relay.recover_work(&recovery, &binding, true).unwrap(),
                RecoveryOutcome::Refused
            );
            renew(&mut bus);

            bus.relay
                .send(&message(&recipient, "ordinary mail"))
                .unwrap();
            assert_eq!(complete(&mut bus), RecoveryOutcome::Refused);
            assert!(pop(&mut scoped, scoped_claim).messages.is_empty());
            let ordinary = pop(&mut bus.relay, normal_claim);
            assert_eq!(ordinary.messages[0].text, "ordinary mail");
            assert_eq!(complete(&mut bus), RecoveryOutcome::Refused);
            assert!(
                bus.relay
                    .ack(&recipient.name, ordinary.batch.unwrap(), Popper::Watcher)
                    .unwrap()
            );

            assert_eq!(complete(&mut bus), RecoveryOutcome::Queued);
            assert_eq!(complete(&mut bus), RecoveryOutcome::Duplicate);
            assert!(pop(&mut bus.relay, normal_claim).messages.is_empty());
            assert!(pop(&mut unrelated, scoped_claim).messages.is_empty());

            let program = bus.relay.program_doc("SWM").unwrap().unwrap();
            let observed = bus.relay.lane_scopes().unwrap();
            let append = |bus: &mut Bus| {
                bus.relay.assign_approved(
                    LANE,
                    &scope(&["A-1", "A-2"]),
                    &recipient.name,
                    binding.process_id,
                    1,
                    &program,
                    "lane",
                    &observed,
                )
            };
            assert!(matches!(
                append(&mut bus),
                Err(Error::Assign(AssignError::DeliveryPending))
            ));

            match end {
                End::Replaced => {
                    // The expired routed generation must be removed even if its replacement
                    // uses the legacy wire format.
                    let _: () = redis::Commands::set(
                        &mut bus.raw,
                        &lease_key,
                        serde_json::to_string(&lease).unwrap(),
                    )
                    .unwrap();
                    assert_eq!(complete(&mut bus), RecoveryOutcome::Refused);
                    assert!(pop(&mut scoped, scoped_claim).messages.is_empty());
                }
                End::Delivered => {
                    bus.relay
                        .send(&message(&recipient, "ordinary mail after wake"))
                        .unwrap();
                    let assert_deferred = |scoped: &mut relay_core::Relay| {
                        let deferred = pop(scoped, scoped_claim);
                        assert!(deferred.messages.is_empty());
                        assert!(deferred.batch.is_none());
                        assert_eq!(deferred.pending, 1);
                    };
                    assert_deferred(&mut scoped);
                    let ordinary = pop(&mut bus.relay, normal_claim);
                    assert_eq!(ordinary.messages[0].text, "ordinary mail after wake");
                    assert_deferred(&mut scoped);
                    assert!(
                        bus.relay
                            .ack(&recipient.name, ordinary.batch.unwrap(), Popper::Watcher)
                            .unwrap()
                    );
                    assert_eq!(complete(&mut bus), RecoveryOutcome::Duplicate);

                    for (index, recovery) in [serde_json::json!(true), serde_json::Value::Null]
                        .into_iter()
                        .enumerate()
                    {
                        let mut entry =
                            serde_json::to_value(message(&recipient, "malformed wake")).unwrap();
                        entry["from"] = serde_json::json!("ix-board-recovery");
                        entry["_relay"] = serde_json::json!({
                            "original": format!("malformed/{index}"),
                            "recipient": recipient.name.as_str(),
                            "recovery": recovery,
                        });
                        let _: () =
                            redis::Commands::lpush(&mut bus.raw, &scoped_inbox, entry.to_string())
                                .unwrap();
                        let removed = pop(&mut scoped, scoped_claim);
                        assert!(removed.messages.is_empty());
                        assert!(removed.batch.is_none());
                        assert_eq!(removed.pending, 1);
                    }

                    let claimed = pop(&mut scoped, scoped_claim);
                    assert_eq!(claimed.messages.len(), 1, "{claimed:?}");
                    assert_eq!(claimed.messages[0].from.as_str(), "ix-board-recovery");
                    assert!(claimed.messages[0].text.contains("Recheck A-1"));
                    assert!(matches!(
                        append(&mut bus),
                        Err(Error::Assign(AssignError::DeliveryPending))
                    ));
                    assert!(
                        scoped
                            .ack_delivered(
                                &recipient.name,
                                claimed.batch.unwrap(),
                                Popper::Watcher,
                                DeliveryEvidence::CodexQueued,
                            )
                            .unwrap()
                    );
                }
                End::AbandonedQueued | End::AbandonedInFlight => {
                    if matches!(end, End::AbandonedInFlight) {
                        let claim = scoped_claim.with_lease(std::time::Duration::ZERO);
                        assert_eq!(pop(&mut scoped, claim).messages.len(), 1);
                    } else {
                        assert_eq!(scoped.inbox_len(&recipient.name).unwrap(), 1);
                    }
                    for key in [&ready_key, &lease_key] {
                        let _: () = redis::Commands::pexpire_at(&mut bus.raw, key, 0).unwrap();
                    }
                    // The consumer never returned to drop or requeue this expired wake.
                }
            }
            assert_eq!(append(&mut bus).unwrap().scope.refs.len(), 2);
            assert!(pop(&mut scoped, scoped_claim).messages.is_empty());

            let now = bus.relay.relay_now_ms().unwrap();
            let receipts = ReceiptRequest {
                since_ms: request.running_at_ms,
                until_ms: now,
                now_ms: now,
                page_size: 20,
                after: None,
            };
            let (malformed, wakes): (Vec<_>, Vec<_>) = scoped
                .receipt_export(&receipts)
                .unwrap()
                .events
                .into_iter()
                .partition(|row| row.event.original_id.starts_with("malformed/"));
            let outcomes: Vec<_> = wakes.into_iter().map(|row| row.event.outcome).collect();
            if matches!(end, End::Delivered) {
                assert_eq!(malformed.len(), 2);
                for row in malformed {
                    assert_eq!(row.event.outcome, ReceiptOutcome::Removed);
                    assert_eq!(
                        row.event.reason.as_deref(),
                        Some("unexpected_scoped_message")
                    );
                    assert!(row.event.attempt_id.is_none());
                }
                assert_eq!(
                    outcomes,
                    [
                        ReceiptOutcome::Queued,
                        ReceiptOutcome::AttemptStarted,
                        ReceiptOutcome::Delivered,
                        ReceiptOutcome::Acknowledged
                    ]
                );
            } else {
                assert_eq!(outcomes.first(), Some(&ReceiptOutcome::Queued));
                assert_eq!(outcomes.last(), Some(&ReceiptOutcome::Removed));
            }
            assert!(
                !bus.relay
                    .receipt_export(&receipts)
                    .unwrap()
                    .events
                    .iter()
                    .any(|row| row.event.sender == "ix-board-recovery")
            );
        }
    }

    #[trace("FR-078-AC-1", "FR-078-AC-2")]
    #[test]
    fn stop_and_post_turn_share_an_atomic_claim_and_shadow_spends_nothing() {
        let Some(mut bus) = Bus::connect("recovery-race") else {
            return;
        };
        let (reg, bound, req) = ready(&mut bus);
        let mut other = bus.another_connection();
        let mut local = req.clone();
        local.mode = RecoveryMode::Observe;
        assert_eq!(
            other.recover_work(&local, &bound, true).unwrap(),
            RecoveryOutcome::Eligible
        );
        assert_eq!(queued(&mut bus, &reg), 0);
        local.mode = RecoveryMode::Claim;
        let outcomes = std::thread::scope(|s| {
            let stop = s.spawn(|| other.recover_work(&local, &bound, false).unwrap());
            let wake = bus.relay.recover_work(&req, &bound, true).unwrap();
            [stop.join().unwrap(), wake]
        });
        assert_eq!(
            outcomes
                .iter()
                .filter(|o| **o == RecoveryOutcome::Duplicate)
                .count(),
            1
        );
        assert!(
            outcomes.contains(&RecoveryOutcome::Queued)
                || outcomes.contains(&RecoveryOutcome::Claimed)
        );
        assert_eq!(
            queued(&mut bus, &reg),
            usize::from(outcomes.contains(&RecoveryOutcome::Queued))
        );
        assert_eq!(
            bus.relay.recover_work(&req, &bound, true).unwrap(),
            RecoveryOutcome::Duplicate
        );
        assert_eq!(bus.relay.lane_scope_versioned(LANE).unwrap().1, 1);
    }

    #[trace("FR-078-AC-1", "FR-078-AC-2")]
    #[test]
    fn stale_wrong_occupied_and_paused_requests_leave_the_budget_intact() {
        let Some(mut bus) = Bus::connect("recovery-stale") else {
            return;
        };
        let (reg, bound, req) = ready(&mut bus);
        for bad in [
            RecoveryRequest {
                observed_at_ms: req.observed_at_ms - 11000,
                ..req.clone()
            },
            RecoveryRequest {
                program_revision: 2,
                ..req.clone()
            },
            RecoveryRequest {
                session: "replacement".parse().unwrap(),
                ..req.clone()
            },
            RecoveryRequest {
                process_id: 5,
                ..req.clone()
            },
            RecoveryRequest {
                scope_set_at_ms: req.scope_set_at_ms - 1,
                ..req.clone()
            },
            RecoveryRequest {
                assigned: vec!["A-1".into(), "A-2".into()],
                ..req.clone()
            },
        ] {
            assert_eq!(
                bus.relay.recover_work(&bad, &bound, true).unwrap(),
                RecoveryOutcome::Refused
            );
        }
        assert_eq!(
            bus.relay.recover_work(&req, &bound, false).unwrap(),
            RecoveryOutcome::Refused
        );
        bus.relay
            .pause_lane(
                &LaneWriter::new(&reg.machine, None),
                "host-c:swm:CODE",
                PauseEnd::After(60000),
                "hold",
            )
            .unwrap();
        assert_eq!(
            bus.relay.recover_work(&req, &bound, true).unwrap(),
            RecoveryOutcome::Refused
        );
        bus.relay.resume_lane("host-c:swm:CODE").unwrap();
        assert_eq!(
            bus.relay.recover_work(&req, &bound, true).unwrap(),
            RecoveryOutcome::Queued
        );
        assert_eq!(queued(&mut bus, &reg), 1);
    }

    #[trace("FR-078-AC-2", "FR-078-AC-3")]
    #[test]
    fn requeued_wake_is_removed_after_a_pause_without_losing_ordinary_mail() {
        let Some(mut bus) = Bus::connect("recovery-requeue") else {
            return;
        };
        let (reg, bound, req) = ready(&mut bus);
        assert_eq!(
            bus.relay.recover_work(&req, &bound, true).unwrap(),
            RecoveryOutcome::Queued
        );
        let ten = NonZeroUsize::new(10).unwrap();
        let first = bus
            .relay
            .pop_inbox_budget(&reg.name, ten, 8192, Claim::new(Popper::Watcher))
            .unwrap();
        assert_eq!(first.messages.len(), 1, "{first:?}");
        let reminder = &first.messages[0].text;
        assert!(reminder.contains(&req.ticket));
        assert!(reminder.contains("ALREADY_PROMPTED"));
        assert!(reminder.contains("candidates"));
        bus.relay
            .requeue_batch(&reg.name, first.batch.unwrap(), Popper::Watcher)
            .unwrap();
        bus.relay
            .pause_lane(
                &LaneWriter::new(&reg.machine, None),
                "host-c:swm:CODE",
                PauseEnd::After(60000),
                "hold",
            )
            .unwrap();
        bus.relay.send(&message(&reg, "ordinary")).unwrap();
        let second = bus
            .relay
            .pop_inbox_budget(&reg.name, ten, 8192, Claim::new(Popper::Hook))
            .unwrap();
        assert_eq!(second.messages.len(), 1);
        assert_eq!(second.messages[0].text, "ordinary");
        assert_eq!(second.redelivered.len(), 1);
    }

    #[trace("FR-079-AC-5", "FR-078-AC-2")]
    #[test]
    fn approved_append_waits_for_queued_and_inflight_wake_acknowledgement() {
        let Some(mut bus) = Bus::connect("append-pending-wake") else {
            return;
        };
        let (reg, bound, mut req) = ready(&mut bus);
        let doc = approval(&mut bus);
        req.program_revision = doc.revision;
        let observed = bus.relay.lane_scopes().unwrap();
        let append = |bus: &mut Bus| {
            bus.relay.assign_approved(
                LANE,
                &scope(&["A-1", "A-2"]),
                &reg.name,
                4,
                1,
                &doc,
                "lane",
                &observed,
            )
        };
        assert_eq!(
            bus.relay.recover_work(&req, &bound, true).unwrap(),
            RecoveryOutcome::Queued
        );
        assert!(matches!(
            refused(append(&mut bus)),
            Error::Assign(AssignError::DeliveryPending)
        ));
        assert_eq!(bus.relay.lane_scope_versioned(LANE).unwrap().1, 1);
        let wake = bus
            .relay
            .pop_inbox_budget(
                &reg.name,
                NonZeroUsize::new(1).unwrap(),
                8192,
                Claim::new(Popper::Watcher),
            )
            .unwrap();
        assert_eq!(wake.messages.len(), 1);
        assert!(wake.messages[0].text.contains("A-1"));
        assert!(matches!(
            refused(append(&mut bus)),
            Error::Assign(AssignError::DeliveryPending)
        ));
        assert!(bus.relay.spent_approvals(&doc, "lane").unwrap().is_empty());
        assert!(
            bus.relay
                .ack(&reg.name, wake.batch.unwrap(), Popper::Watcher)
                .unwrap()
        );
        let appended = append(&mut bus).unwrap();
        assert_eq!(appended.scope.refs.len(), 2);
        assert_eq!(bus.relay.spent_approvals(&doc, "lane").unwrap(), ["A-2"]);
        assert_eq!(bus.relay.recovery_spent(LANE).unwrap(), vec![req.claim]);
        assert_eq!(queued(&mut bus, &reg), 0);
    }

    #[trace("FR-078-AC-3")]
    #[test]
    fn plain_pop_drops_a_withdrawn_assignment() {
        let Some(mut bus) = Bus::connect("recovery-withdrawal") else {
            return;
        };
        let (reg, bound, req) = ready(&mut bus);
        assert_eq!(
            bus.relay.recover_work(&req, &bound, true).unwrap(),
            RecoveryOutcome::Queued
        );
        bus.relay.clear_lane_scope(LANE, 1).unwrap();
        let result = bus
            .relay
            .pop_inbox(&reg.name, NonZeroUsize::new(1).unwrap())
            .unwrap();
        assert!(result.messages.is_empty());
        assert_eq!(queued(&mut bus, &reg), 0);
    }
}

#[trace("FR-078-AC-4")]
#[test]
fn wake_refuses_a_legacy_watcher_without_affecting_stop_claims() {
    let Some(mut bus) = Bus::connect("recovery-legacy") else {
        return;
    };
    let (reg, bound, mut req) = recovery::ready(&mut bus);
    redis::cmd("SET")
        .arg(bus.key("health:watcher:host-c"))
        .arg(r#"{"version":"old"}"#)
        .exec(&mut bus.raw)
        .unwrap();
    assert_eq!(
        bus.relay.recover_work(&req, &bound, true).unwrap(),
        relay_core::RecoveryOutcome::Refused
    );
    assert_eq!(queued(&mut bus, &reg), 0);
    req.mode = relay_core::RecoveryMode::Claim;
    assert_eq!(
        bus.relay.recover_work(&req, &bound, false).unwrap(),
        relay_core::RecoveryOutcome::Claimed
    );
    assert_eq!(bus.relay.recovery_spent(LANE).unwrap(), vec![req.claim]);
}

#[trace("FR-078-AC-3")]
#[test]
fn intervening_worker_event_cancels_pending_wake() {
    let Some(mut bus) = Bus::connect("recovery-worker") else {
        return;
    };
    let (reg, bound, req) = recovery::ready(&mut bus);
    assert_eq!(
        bus.relay.recover_work(&req, &bound, true).unwrap(),
        relay_core::RecoveryOutcome::Queued
    );
    bus.relay.remove_work_agent(&bound, "reviewer").unwrap();
    let result = bus
        .relay
        .pop_inbox_budget(
            &reg.name,
            NonZeroUsize::new(1).unwrap(),
            8192,
            relay_core::Claim::new(relay_core::Popper::Watcher),
        )
        .unwrap();
    assert!(result.messages.is_empty() && result.batch.is_none() && result.rejected.is_empty());
}

#[test]
#[trace("FR-078-AC-3")]
fn pop_rechecks_a_second_occupant_but_ignores_unrelated_unicode_pauses() {
    for plain in [true, false] {
        for ambiguous in [true, false] {
            let Some(mut bus) = Bus::connect("recovery-ambiguity") else {
                return;
            };
            let (reg, bound, req) = recovery::ready(&mut bus);
            assert_eq!(
                bus.relay.recover_work(&req, &bound, true).unwrap(),
                relay_core::RecoveryOutcome::Queued
            );
            let operator = relay_core::LaneWriter::new(&reg.machine, None);
            bus.relay
                .pause_lane(
                    &operator,
                    "host-c:SWM:Équipe",
                    relay_core::PauseEnd::After(60_000),
                    "hold",
                )
                .unwrap();
            if ambiguous {
                let key = bus.key(&format!("inbox:{}", reg.name));
                let original: Vec<Vec<u8>> =
                    redis::Commands::lrange(&mut bus.raw, &key, 0, -1).unwrap();
                let _pending = competing_lead(&mut bus, &reg, "s-2", "w1:p2", "CODE");
                assert_eq!(
                    redis::Commands::lrange::<_, Vec<Vec<u8>>>(&mut bus.raw, &key, 0, -1).unwrap(),
                    original,
                    "ambiguous source admission cannot rewrite original queued wake custody"
                );
            }
            let one = NonZeroUsize::new(1).unwrap();
            if plain {
                let pop = bus.relay.pop_inbox(&reg.name, one).unwrap();
                assert_eq!(pop.messages.len(), usize::from(!ambiguous));
                assert!(pop.rejected.is_empty());
            } else {
                let pop = bus
                    .relay
                    .pop_inbox_budget(
                        &reg.name,
                        one,
                        8192,
                        relay_core::Claim::new(relay_core::Popper::Watcher),
                    )
                    .unwrap();
                assert_eq!(pop.messages.len(), usize::from(!ambiguous));
                assert!(pop.rejected.is_empty());
            }
        }
    }
}
