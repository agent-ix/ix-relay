//! Exercise both production wake transactions against a private Redis instance.

use std::collections::BTreeMap;

use redis::Commands;
use relay_core::{
    CodexWakeChildGuard, CodexWakeCompletion, CodexWakeLease, CodexWakeLeaseV2,
    CodexWakeTerminalAdmission, RecoveryOutcome, RecoveryRequest, Relay, work::WorkBinding,
};
use relay_work_wire::AssignmentEpochs;

use super::{LANE, PrivateRedis, assignment_epoch, codex_wake_v2, queued, redis_fault, trace};

enum Lease {
    V1(CodexWakeLease),
    V2(CodexWakeLeaseV2),
}

impl Lease {
    fn rebind(
        &self,
        relay: &mut Relay,
        replacement: &WorkBinding,
        guard: CodexWakeChildGuard<'_>,
    ) -> Option<Self> {
        match self {
            Self::V1(lease) => relay
                .rebind_scoped_codex_wake_guarded(lease, replacement, guard)
                .unwrap()
                .map(Self::V1),
            Self::V2(lease) => relay
                .rebind_scoped_codex_wake_v2_guarded(lease, replacement, guard)
                .unwrap()
                .map(Self::V2),
        }
    }

    fn recover(
        &self,
        relay: &mut Relay,
        request: &RecoveryRequest,
        guard: CodexWakeChildGuard<'_>,
    ) -> RecoveryOutcome {
        match self {
            Self::V1(lease) => relay.recover_codex_wake_guarded(
                request,
                &lease.watcher,
                &lease.recipient,
                true,
                &CodexWakeCompletion {
                    lease_id: lease.id.clone(),
                    attempt_sha256: lease.request.attempt_sha256.clone(),
                    terminal_state: "succeeded".into(),
                    finished_at_ms: lease.request.running_at_ms,
                },
                guard,
            ),
            Self::V2(lease) => relay.recover_codex_wake_v2_guarded(
                request,
                lease,
                true,
                &codex_wake_v2::terminal(
                    &lease.request,
                    request,
                    "cancelled",
                    CodexWakeTerminalAdmission::NeverAdmitted,
                ),
                guard,
            ),
        }
        .unwrap()
    }
}

#[test]
#[trace("FR-078-AC-8", "FR-078-AC-13", "FR-078-AC-14")]
fn child_journal_and_assignment_are_fenced_at_rebind_and_enqueue() {
    if !codex_wake_v2::scoped(
        "codex_wake_child_guard::child_journal_and_assignment_are_fenced_at_rebind_and_enqueue",
    ) {
        return;
    }
    exercise_guarded_wake(false);
    exercise_guarded_wake(true);
}

fn exercise_guarded_wake(version_two: bool) {
    let mut private = PrivateRedis::start();
    let mut bus = private.bus();
    let (registration, recipient, watcher, mut recovery, running) =
        codex_wake_v2::assigned(&mut bus);
    assert!(
        bus.relay
            .renew_scoped_codex_wake("SWM", LANE, &watcher)
            .unwrap()
    );
    let lease = if version_two {
        let request = codex_wake_v2::source(&running);
        Lease::V2(
            bus.relay
                .register_codex_wake_v2(&request, &watcher, &recipient)
                .unwrap()
                .unwrap(),
        )
    } else {
        Lease::V1(
            bus.relay
                .register_codex_wake(&running, &watcher, &recipient)
                .unwrap()
                .unwrap(),
        )
    };
    let replacement = WorkBinding {
        process_id: recipient.process_id + 1,
        ..recipient.clone()
    };
    let raw_scope = assignment_epoch(&mut bus).unwrap();
    let scope: AssignmentEpochs = serde_json::from_str(&raw_scope).unwrap();
    let new_epochs = AssignmentEpochs {
        tickets: BTreeMap::from([
            ("A-1".into(), scope.tickets["A-1"]),
            ("A-2".into(), scope.set_at_ms + 1),
        ]),
        ..scope.clone()
    };
    let journal_key = bus.key(&format!(
        "board:declared-child:v2:swm:host-c:swm:code:{}",
        recipient.session
    ));
    let lease_key = bus.key("codex-wake:host-c:swm:code");
    let epoch_key = bus.key("lane:scope-versions");
    let original_lease: String = bus.raw.get(&lease_key).unwrap();
    let original_expiry: i64 = redis::cmd("PEXPIRETIME")
        .arg(&lease_key)
        .query(&mut bus.raw)
        .unwrap();
    let mut journal = serde_json::json!({
        "schema": 2,
        "revision": 1,
        "coverage": { "program": "SWM", "binding": &recipient },
        "attempts": {},
        "children": {},
    });
    let exact = journal.to_string();
    let guard = CodexWakeChildGuard {
        journal_json: &exact,
        scope: &scope,
    };
    assert!(lease.rebind(&mut bus.relay, &replacement, guard).is_none());
    journal["schema"] = serde_json::json!(3);
    let wrong_version = journal.to_string();
    bus.raw
        .set::<_, _, ()>(&journal_key, &wrong_version)
        .unwrap();
    assert!(
        lease
            .rebind(
                &mut bus.relay,
                &replacement,
                CodexWakeChildGuard {
                    journal_json: &wrong_version,
                    scope: &scope
                }
            )
            .is_none()
    );
    journal["schema"] = serde_json::json!(2);
    journal["coverage"]["binding"]["session"] = serde_json::json!("another-thread");
    let foreign = journal.to_string();
    bus.raw.set::<_, _, ()>(&journal_key, &foreign).unwrap();
    assert!(
        lease
            .rebind(
                &mut bus.relay,
                &replacement,
                CodexWakeChildGuard {
                    journal_json: &foreign,
                    scope: &scope
                }
            )
            .is_none()
    );
    bus.raw.set::<_, _, ()>(&journal_key, &exact).unwrap();
    assert!(
        lease
            .rebind(
                &mut bus.relay,
                &replacement,
                CodexWakeChildGuard {
                    journal_json: &exact,
                    scope: &new_epochs
                }
            )
            .is_none()
    );
    let mut changed = serde_json::from_str::<serde_json::Value>(&exact).unwrap();
    changed["revision"] = serde_json::json!(2);
    let changed = changed.to_string();

    // These changes keep the old comparison valid until the production EXEC.
    let updated_epochs = serde_json::to_string(&new_epochs).unwrap();
    for change in [(&journal_key, &changed), (&epoch_key, &updated_epochs)] {
        let (mut connection, proxy) = intercept_change(&bus, change.0, change.1, &epoch_key);
        let refused = lease.rebind(&mut connection, &replacement, guard);
        drop(connection);
        proxy.join().unwrap();
        assert!(refused.is_none());
        assert_eq!(
            bus.raw.get::<_, String>(&lease_key).unwrap(),
            original_lease
        );
        assert_preserved_change(&mut bus, change.0, change.1, &epoch_key);
        bus.raw.set::<_, _, ()>(&journal_key, &exact).unwrap();
        bus.raw
            .hset::<_, _, _, ()>(&epoch_key, "epoch:host-c:swm:code", &raw_scope)
            .unwrap();
    }
    let rebound = lease.rebind(&mut bus.relay, &replacement, guard).unwrap();
    assert!(lease.rebind(&mut bus.relay, &replacement, guard).is_none());
    let expiry: i64 = redis::cmd("PEXPIRETIME")
        .arg(&lease_key)
        .query(&mut bus.raw)
        .unwrap();
    assert_eq!(expiry, original_expiry);

    recovery.process_id = replacement.process_id;
    recovery.observed_at_ms = bus.relay.relay_now_ms().unwrap();
    let scoped = bus.relay.scoped_codex_wake_prefix("SWM").unwrap();
    let inbox = format!("{scoped}inbox:{}", registration.name);
    for change in [(&journal_key, &changed), (&epoch_key, &updated_epochs)] {
        let (mut connection, proxy) = intercept_change(&bus, change.0, change.1, &epoch_key);
        let refused = rebound.recover(&mut connection, &recovery, guard);
        drop(connection);
        proxy.join().unwrap();
        assert_eq!(refused, RecoveryOutcome::Refused);
        assert!(bus.relay.recovery_spent(LANE).unwrap().is_empty());
        assert_eq!(bus.raw.llen::<_, usize>(&inbox).unwrap(), 0);
        assert_preserved_change(&mut bus, change.0, change.1, &epoch_key);
        bus.raw.set::<_, _, ()>(&journal_key, &exact).unwrap();
        bus.raw
            .hset::<_, _, _, ()>(&epoch_key, "epoch:host-c:swm:code", &raw_scope)
            .unwrap();
    }
    assert_eq!(
        rebound.recover(&mut bus.relay, &recovery, guard),
        RecoveryOutcome::Queued
    );
    assert_eq!(
        rebound.recover(&mut bus.relay, &recovery, guard),
        RecoveryOutcome::Duplicate
    );
    assert_eq!(bus.relay.recovery_spent(LANE).unwrap().len(), 1);
    assert_eq!(bus.raw.llen::<_, usize>(&inbox).unwrap(), 1);
    assert_eq!(queued(&mut bus, &registration), 0);
    assert!(bus.raw.pexpire_at::<_, bool>(&lease_key, 0).unwrap());
    assert_eq!(
        rebound.recover(&mut bus.relay, &recovery, guard),
        RecoveryOutcome::Refused
    );
    assert_eq!(bus.raw.llen::<_, usize>(&inbox).unwrap(), 1);
}

fn intercept_change(
    bus: &relay_test_support::Bus,
    key: &str,
    value: &str,
    epoch_key: &str,
) -> (Relay, std::thread::JoinHandle<()>) {
    let mut writer = redis::Client::open(bus.url.as_str())
        .unwrap()
        .get_connection()
        .unwrap();
    let is_epoch = key == epoch_key;
    let (key, value) = (key.to_owned(), value.to_owned());
    redis_fault::intercept(&bus.url, &bus.prefix, "EXEC", move || {
        if is_epoch {
            writer
                .hset::<_, _, _, ()>(key, "epoch:host-c:swm:code", value)
                .unwrap();
        } else {
            writer.set::<_, _, ()>(key, value).unwrap();
        }
        false
    })
}

fn assert_preserved_change(
    bus: &mut relay_test_support::Bus,
    key: &str,
    value: &str,
    epoch_key: &str,
) {
    let stored: String = if key == epoch_key {
        bus.raw.hget(key, "epoch:host-c:swm:code").unwrap()
    } else {
        bus.raw.get(key).unwrap()
    };
    assert_eq!(stored, value);
}
