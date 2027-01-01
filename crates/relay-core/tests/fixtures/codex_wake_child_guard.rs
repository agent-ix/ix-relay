//! Exercise both production wake transactions against a private Redis instance.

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
    let mut new_epochs = scope.clone();
    new_epochs.tickets.insert("A-2".into(), scope.set_at_ms + 1);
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
    let journal = serde_json::json!({
        "schema": 2,
        "revision": 1,
        "coverage": { "program": "SWM", "binding": &recipient,
            "hook_digest": "a".repeat(64), "established_at_ms": 1 },
        "calls": [],
        "repairs": [],
        "conflicting": false,
    });
    let exact = serde_json::to_string_pretty(&journal).unwrap();
    let guard = CodexWakeChildGuard {
        journal_json: &exact,
        scope: &scope,
    };
    let scoped = bus.relay.scoped_codex_wake_prefix("SWM").unwrap();
    let inbox = format!("{scoped}inbox:{}", registration.name);
    assert!(lease.rebind(&mut bus.relay, &replacement, guard).is_none());
    assert_eq!(
        lease.recover(&mut bus.relay, &recovery, guard),
        RecoveryOutcome::Refused
    );
    let mut wrong_version = journal.clone();
    wrong_version["schema"] = serde_json::json!(3);
    let mut foreign = journal.clone();
    foreign["coverage"]["binding"]["session"] = serde_json::json!("another-thread");
    let mut wrong_program = journal.clone();
    wrong_program["coverage"]["program"] = serde_json::json!("OTHER");
    let mut wrong_address = journal.clone();
    wrong_address["coverage"]["binding"]["address"] = serde_json::json!("host-c:swm:foreign");
    let mut malformed = journal.clone();
    malformed["calls"] = serde_json::Value::Null;
    for invalid in [
        wrong_version,
        foreign,
        wrong_program,
        wrong_address,
        malformed,
    ] {
        let stored = invalid.to_string();
        bus.raw.set::<_, _, ()>(&journal_key, &stored).unwrap();
        let guard = CodexWakeChildGuard {
            journal_json: &stored,
            scope: &scope,
        };
        assert!(lease.rebind(&mut bus.relay, &replacement, guard).is_none());
        assert_eq!(
            lease.recover(&mut bus.relay, &recovery, guard),
            RecoveryOutcome::Refused
        );
        assert_eq!(
            bus.raw.get::<_, String>(&lease_key).unwrap(),
            original_lease
        );
        assert!(bus.relay.recovery_spent(LANE).unwrap().is_empty());
        assert_eq!(bus.raw.llen::<_, usize>(&inbox).unwrap(), 0);
    }
    for stored in [
        format!("{exact} "),
        format!("{exact}{}", " ".repeat(2 * 1024 * 1024)),
    ] {
        bus.raw.set::<_, _, ()>(&journal_key, stored).unwrap();
        assert!(lease.rebind(&mut bus.relay, &replacement, guard).is_none());
        assert_eq!(
            lease.recover(&mut bus.relay, &recovery, guard),
            RecoveryOutcome::Refused
        );
        assert_eq!(
            bus.raw.get::<_, String>(&lease_key).unwrap(),
            original_lease
        );
        assert!(bus.relay.recovery_spent(LANE).unwrap().is_empty());
        assert_eq!(bus.raw.llen::<_, usize>(&inbox).unwrap(), 0);
    }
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
    let mut changed = journal;
    changed["revision"] = serde_json::json!(2);
    let changed = changed.to_string();
    exercise_invalid_assignment(&mut bus, &lease, &replacement, &recovery, guard, &inbox);

    // These changes keep the old comparison valid until the production EXEC.
    let updated_epochs = serde_json::to_string(&new_epochs).unwrap();
    for (key, value, restore) in [
        (&journal_key, &changed, None),
        (&epoch_key, &updated_epochs, None),
        (&journal_key, &changed, Some(exact.as_str())),
    ] {
        let (mut connection, proxy) = intercept_change(&bus, key, value, &epoch_key, restore);
        let refused = lease.rebind(&mut connection, &replacement, guard);
        drop(connection);
        proxy.join().unwrap();
        assert!(refused.is_none());
        assert_eq!(
            bus.raw.get::<_, String>(&lease_key).unwrap(),
            original_lease
        );
        assert_preserved_change(&mut bus, key, restore.unwrap_or(value), &epoch_key);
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
    for (key, value, restore) in [
        (&journal_key, &changed, None),
        (&epoch_key, &updated_epochs, None),
        (&journal_key, &changed, Some(exact.as_str())),
    ] {
        let (mut connection, proxy) = intercept_change(&bus, key, value, &epoch_key, restore);
        let refused = rebound.recover(&mut connection, &recovery, guard);
        drop(connection);
        proxy.join().unwrap();
        assert_eq!(refused, RecoveryOutcome::Refused);
        assert!(bus.relay.recovery_spent(LANE).unwrap().is_empty());
        assert_eq!(bus.raw.llen::<_, usize>(&inbox).unwrap(), 0);
        assert_preserved_change(&mut bus, key, restore.unwrap_or(value), &epoch_key);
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

fn exercise_invalid_assignment(
    bus: &mut relay_test_support::Bus,
    lease: &Lease,
    replacement: &WorkBinding,
    recovery: &RecoveryRequest,
    guard: CodexWakeChildGuard<'_>,
    inbox: &str,
) {
    const EPOCH_FIELD: &str = "epoch:host-c:swm:code";
    let lease_key = bus.key("codex-wake:host-c:swm:code");
    let scope_key = bus.key("lane:scope");
    let epoch_key = bus.key("lane:scope-versions");
    let valid_scope: String = bus.raw.hget(&scope_key, LANE).unwrap();
    let valid_epochs: String = bus.raw.hget(&epoch_key, EPOCH_FIELD).unwrap();
    let original_lease: String = bus.raw.get(&lease_key).unwrap();
    let assert_refused = |bus: &mut relay_test_support::Bus, guard| {
        assert!(lease.rebind(&mut bus.relay, replacement, guard).is_none());
        assert_eq!(
            lease.recover(&mut bus.relay, recovery, guard),
            RecoveryOutcome::Refused
        );
        assert_eq!(
            bus.raw.get::<_, String>(&lease_key).unwrap(),
            original_lease
        );
        assert!(bus.relay.recovery_spent(LANE).unwrap().is_empty());
        assert_eq!(bus.raw.llen::<_, usize>(inbox).unwrap(), 0);
    };

    let encoded = serde_json::to_string(guard.scope).unwrap();
    for id in ["A-1", "a-1"] {
        let duplicate = encoded.replacen("\"tickets\":{", &format!("\"tickets\":{{\"{id}\":1,"), 1);
        assert_ne!(duplicate, encoded);
        bus.raw
            .hset::<_, _, _, ()>(&epoch_key, EPOCH_FIELD, duplicate)
            .unwrap();
        assert_refused(bus, guard);
    }
    bus.raw
        .hset::<_, _, _, ()>(
            &epoch_key,
            EPOCH_FIELD,
            format!("{}{}", " ".repeat(17 * 1024), valid_epochs),
        )
        .unwrap();
    assert_refused(bus, guard);
    bus.raw
        .hset::<_, _, _, ()>(&epoch_key, EPOCH_FIELD, &valid_epochs)
        .unwrap();

    // Both lane fields agree. Selecting the first of multiple verified spellings
    // still cannot establish one unambiguous source record for the commit.
    let alias = LANE.to_ascii_lowercase();
    bus.raw
        .hset::<_, _, _, ()>(&scope_key, &alias, &valid_scope)
        .unwrap();
    assert_refused(bus, guard);
    bus.raw.hdel::<_, _, ()>(&scope_key, &alias).unwrap();
    bus.raw
        .hset::<_, _, _, ()>(
            &scope_key,
            LANE,
            format!("{}{}", " ".repeat(129 * 1024), valid_scope),
        )
        .unwrap();
    assert_refused(bus, guard);

    let mut oversized = guard.scope.clone();
    let mut current: serde_json::Value = serde_json::from_str(&valid_scope).unwrap();
    let refs = current["refs"].as_array_mut().unwrap();
    for n in 3..=51 {
        let id = format!("A-{n}");
        oversized.tickets.insert(id.clone(), oversized.set_at_ms);
        refs.push(serde_json::json!({"kind":"ticket","id":id,"label":null}));
    }
    bus.raw
        .hset::<_, _, _, ()>(&scope_key, LANE, current.to_string())
        .unwrap();
    bus.raw
        .hset::<_, _, _, ()>(
            &epoch_key,
            EPOCH_FIELD,
            serde_json::to_string(&oversized).unwrap(),
        )
        .unwrap();
    assert_refused(
        bus,
        CodexWakeChildGuard {
            scope: &oversized,
            ..guard
        },
    );

    bus.raw
        .hset::<_, _, _, ()>(&scope_key, LANE, valid_scope)
        .unwrap();
    bus.raw
        .hset::<_, _, _, ()>(&epoch_key, EPOCH_FIELD, valid_epochs)
        .unwrap();
}

fn intercept_change(
    bus: &relay_test_support::Bus,
    key: &str,
    value: &str,
    epoch_key: &str,
    restore: Option<&str>,
) -> (Relay, std::thread::JoinHandle<()>) {
    let mut writer = redis::Client::open(bus.url.as_str())
        .unwrap()
        .get_connection()
        .unwrap();
    let is_epoch = key == epoch_key;
    let (key, value) = (key.to_owned(), value.to_owned());
    let restore = restore.map(str::to_owned);
    redis_fault::intercept(&bus.url, &bus.prefix, "EXEC", move || {
        if is_epoch {
            writer
                .hset::<_, _, _, ()>(&key, "epoch:host-c:swm:code", &value)
                .unwrap();
            if let Some(restore) = restore {
                writer
                    .hset::<_, _, _, ()>(&key, "epoch:host-c:swm:code", restore)
                    .unwrap();
            }
        } else {
            writer.set::<_, _, ()>(&key, value).unwrap();
            if let Some(restore) = restore {
                writer.set::<_, _, ()>(&key, restore).unwrap();
            }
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
