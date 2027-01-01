//! Real Redis continuity tests for the versioned accepted-request wake.

use super::*;
use relay_core::{
    Claim, CodexWakeAdmission, CodexWakeAdmissionEvidence, CodexWakeCompletion,
    CodexWakeCompletionV2, CodexWakeProvider, CodexWakeRegistration, CodexWakeRequest,
    CodexWakeRequestV2, CodexWakeTerminalAdmission, Popper, RecoveryOutcome, RecoveryRequest,
    work::WorkBinding,
};
use sha2::{Digest, Sha256};

pub(super) fn scoped(test: &str) -> bool {
    if std::env::var("IX_RELAY_CODEX_WAKE_ROUTE").as_deref() == Ok("scoped") {
        return true;
    }
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture"])
        .env("IX_RELAY_CODEX_WAKE_ROUTE", "scoped")
        .status()
        .unwrap();
    assert!(status.success());
    false
}

pub(super) fn source(v1: &CodexWakeRequest) -> CodexWakeRequestV2 {
    CodexWakeRequestV2 {
        version: 2,
        program: v1.program.clone(),
        program_revision: v1.program_revision,
        lane: v1.lane.clone(),
        scope_set_at_ms: v1.scope_set_at_ms,
        ticket: v1.ticket.clone(),
        ticket_epoch_ms: v1.ticket_epoch_ms,
        case_id: "case-a-1".into(),
        request_id: "exact-store:r51".into(),
        provider: CodexWakeProvider {
            host: "host-c".into(),
            store_id: "exact-store".into(),
        },
        queued_at_ms: v1.queued_at_ms,
        observed_at_ms: v1.observed_at_ms,
    }
}

pub(super) fn assigned(
    bus: &mut Bus,
) -> (
    Registration,
    WorkBinding,
    WorkBinding,
    RecoveryRequest,
    CodexWakeRequest,
) {
    let (recipient, binding, watcher, mut recovery, mut legacy) =
        recovery::codex_build_fixture(bus);
    let program = bus.relay.program_doc("SWM").unwrap().unwrap();
    let observed = bus.relay.lane_scopes().unwrap();
    let (_, revision) = bus.relay.lane_scope_versioned(LANE).unwrap();
    let assigned = bus
        .relay
        .assign_approved(
            LANE,
            &scope(&["A-1", "A-2"]),
            &recipient.name,
            binding.process_id,
            revision,
            &program,
            "lane",
            &observed,
        )
        .unwrap();
    let now = bus.relay.relay_now_ms().unwrap();
    legacy.scope_set_at_ms = assigned.scope.set_at_ms;
    legacy.observed_at_ms = now;
    recovery.scope_set_at_ms = assigned.scope.set_at_ms;
    recovery.observed_at_ms = now;
    recovery.assigned.push("A-2".into());
    (recipient, binding, watcher, recovery, legacy)
}

pub(super) fn terminal(
    request: &CodexWakeRequestV2,
    recovery: &RecoveryRequest,
    state: &str,
    admission: CodexWakeTerminalAdmission,
) -> CodexWakeCompletionV2 {
    CodexWakeCompletionV2 {
        request_id: request.request_id.clone(),
        provider: request.provider.clone(),
        terminal_observed_at_ms: recovery.observed_at_ms,
        accepted_nonterminal_observed_at_ms: request.observed_at_ms,
        accepted_nonterminal_next_event_sequence: 98,
        terminal_event_sequence: 98,
        // The terminal update can land after the nonterminal snapshot but before
        // its wall time is captured. The same-store cut proves their order.
        finished_at_ms: request.queued_at_ms,
        terminal_state: state.into(),
        admission,
    }
}

#[test]
#[trace(
    "FR-078-AC-8",
    "FR-078-AC-10",
    "FR-078-AC-11",
    "FR-078-AC-12",
    "FR-078-AC-13"
)]
fn queued_request_reconciles_admission_and_wakes_once_after_rebind() {
    if !scoped("codex_wake_v2::queued_request_reconciles_admission_and_wakes_once_after_rebind") {
        return;
    }
    let Some(mut bus) = Bus::connect("queued-v2-admission") else {
        return;
    };
    let (recipient, original, watcher, mut recovery, legacy) = assigned(&mut bus);
    let request = source(&legacy);
    assert!(
        bus.relay
            .renew_scoped_codex_wake("SWM", LANE, &watcher)
            .unwrap()
    );
    let registered = bus
        .relay
        .register_codex_wake_v2(&request, &watcher, &original)
        .unwrap()
        .unwrap();
    assert_eq!(registered.admission, None);
    assert_eq!(
        bus.relay.read_current_codex_wake(LANE).unwrap(),
        Some(CodexWakeRegistration::V2(registered.clone()))
    );
    assert_eq!(
        bus.relay
            .register_codex_wake_v2(&request, &watcher, &original)
            .unwrap(),
        Some(registered.clone())
    );
    let different = CodexWakeRequestV2 {
        request_id: "exact-store:r52".into(),
        ..request.clone()
    };
    assert!(
        bus.relay
            .register_codex_wake_v2(&different, &watcher, &original)
            .unwrap()
            .is_none()
    );
    assert!(
        bus.relay
            .register_codex_wake(&legacy, &watcher, &original)
            .unwrap()
            .is_none()
    );
    assert!(
        bus.relay
            .read_codex_wake(LANE, &registered.id)
            .unwrap()
            .is_none()
    );

    let digest = format!("{:x}", Sha256::digest(request.request_id.as_bytes()));
    let admission = CodexWakeAdmission {
        job_id: digest[..16].into(),
        attempt_sha256: digest,
        evidence: CodexWakeAdmissionEvidence::RunningAt(request.queued_at_ms),
    };
    recovery.observed_at_ms = bus.relay.relay_now_ms().unwrap();
    let mut completion = terminal(
        &request,
        &recovery,
        "succeeded",
        CodexWakeTerminalAdmission::Admitted(admission.clone()),
    );
    assert_eq!(
        bus.relay
            .recover_codex_wake_v2(&recovery, &registered, true, &completion)
            .unwrap(),
        RecoveryOutcome::Refused
    );
    let invalid = CodexWakeAdmission {
        job_id: "0123456789abcdef".into(),
        ..admission.clone()
    };
    assert!(
        bus.relay
            .bind_codex_wake_admission_v2(&registered, &invalid)
            .unwrap()
            .is_none()
    );

    let prefix = bus.relay.scoped_codex_wake_prefix("SWM").unwrap();
    let ready_key = format!("{prefix}ready:{}", LANE.to_lowercase());
    let mut writer = redis::Client::open(bus.url.as_str())
        .unwrap()
        .get_connection()
        .unwrap();
    let (mut guarded, proxy) = redis_fault::intercept(&bus.url, &bus.prefix, "EXEC", move || {
        assert_eq!(
            redis::Commands::del::<_, usize>(&mut writer, ready_key).unwrap(),
            1
        );
        false
    });
    guarded = guarded.with_machine_policies(policies());
    assert!(
        guarded
            .bind_codex_wake_admission_v2(&registered, &admission)
            .unwrap()
            .is_none()
    );
    drop(guarded);
    proxy.join().unwrap();
    assert!(
        bus.relay
            .renew_scoped_codex_wake("SWM", LANE, &watcher)
            .unwrap()
    );
    assert_eq!(
        bus.relay.read_codex_wake_v2(LANE, &registered.id).unwrap(),
        Some(registered.clone())
    );

    let bound = bus
        .relay
        .bind_codex_wake_admission_v2(&registered, &admission)
        .unwrap()
        .unwrap();
    assert_eq!(
        bound,
        relay_core::CodexWakeLeaseV2 {
            admission: Some(admission.clone()),
            ..registered.clone()
        }
    );
    let admitted = CodexWakeAdmission {
        evidence: CodexWakeAdmissionEvidence::AdmittedAt(request.queued_at_ms),
        ..admission
    };
    assert!(
        bus.relay
            .bind_codex_wake_admission_v2(&registered, &admitted)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        bus.relay
            .bind_codex_wake_admission_v2(&bound, &admitted)
            .unwrap(),
        Some(bound.clone())
    );
    completion.admission = CodexWakeTerminalAdmission::Admitted(admitted);

    let successor = WorkBinding {
        process_id: original.process_id + 1,
        ..original.clone()
    };
    let before_rebind = RecoveryRequest {
        process_id: successor.process_id,
        observed_at_ms: bus.relay.relay_now_ms().unwrap(),
        ..recovery.clone()
    };
    assert_eq!(
        bus.relay
            .scoped_codex_wake_recipient("SWM", LANE, &watcher)
            .unwrap(),
        Some(original)
    );
    assert_eq!(
        bus.relay
            .recover_work(&before_rebind, &successor, true)
            .unwrap(),
        RecoveryOutcome::Refused,
        "the same native thread retains its scoped route before the new PID is bound"
    );
    assert!(bus.relay.recovery_spent(LANE).unwrap().is_empty());
    let foreign = WorkBinding {
        session: "foreign-session".parse().unwrap(),
        ..successor.clone()
    };
    assert!(
        bus.relay
            .rebind_scoped_codex_wake_v2(&bound, &foreign)
            .unwrap()
            .is_none()
    );
    let rebound = bus
        .relay
        .rebind_scoped_codex_wake_v2(&bound, &successor)
        .unwrap()
        .unwrap();
    assert_eq!(
        rebound,
        relay_core::CodexWakeLeaseV2 {
            recipient: successor.clone(),
            ..bound
        }
    );
    assert_eq!(
        bus.relay
            .scoped_codex_wake_recipient("SWM", LANE, &watcher)
            .unwrap(),
        Some(successor.clone())
    );
    assert!(
        bus.relay
            .retains_codex_resume_registration(&successor, "SWM")
            .unwrap()
    );

    std::thread::sleep(std::time::Duration::from_millis(2));
    let next = CodexWakeRequestV2 {
        observed_at_ms: bus.relay.relay_now_ms().unwrap(),
        ..request
    };
    let mut different_provider = next.clone();
    different_provider.provider.store_id = "other-store".into();
    assert!(
        bus.relay
            .renew_scoped_codex_wake_lease_v2(&rebound, &different_provider)
            .unwrap()
            .is_none()
    );
    let renewed = bus
        .relay
        .renew_scoped_codex_wake_lease_v2(&rebound, &next)
        .unwrap()
        .unwrap();
    assert!(renewed.expires_at_ms > rebound.expires_at_ms);
    assert_eq!(
        renewed,
        relay_core::CodexWakeLeaseV2 {
            request: next.clone(),
            observed_at_ms: renewed.observed_at_ms,
            expires_at_ms: renewed.expires_at_ms,
            ..rebound.clone()
        }
    );

    recovery.process_id = successor.process_id;
    recovery.observed_at_ms = bus.relay.relay_now_ms().unwrap();
    assert_eq!(
        bus.relay
            .recover_codex_wake_v2(&recovery, &rebound, true, &completion)
            .unwrap(),
        RecoveryOutcome::Refused
    );
    assert_eq!(
        bus.relay.recover_work(&recovery, &successor, true).unwrap(),
        RecoveryOutcome::Refused
    );
    assert_eq!(
        bus.relay
            .recover_codex_wake_v2(&recovery, &renewed, true, &completion)
            .unwrap(),
        RecoveryOutcome::Queued
    );
    completion.terminal_state = "failed".into();
    assert_eq!(
        bus.relay
            .recover_codex_wake_v2(&recovery, &renewed, true, &completion)
            .unwrap(),
        RecoveryOutcome::Duplicate
    );
    assert_eq!(
        bus.relay.recovery_spent(LANE).unwrap(),
        std::slice::from_ref(&renewed.claim)
    );
    assert_eq!(queued(&mut bus, &recipient), 0);
    let mut scoped_inbox = bus.another_connection().with_prefix(prefix);
    let delivery = scoped_inbox
        .pop_inbox_budget(
            &recipient.name,
            NonZeroUsize::new(1).unwrap(),
            8192,
            Claim::new(Popper::Watcher).scoped_codex_wake(),
        )
        .unwrap();
    assert!(delivery.messages[0].text.lines().any(|line| line
        == format!(
            "ix-board lead check --program SWM --lane '{LANE}' --build-wake codex-wake-v2:{}",
            renewed.id
        )));

    let mut after_spent = next;
    after_spent.observed_at_ms = bus.relay.relay_now_ms().unwrap();
    assert!(
        bus.relay
            .renew_scoped_codex_wake_lease_v2(&renewed, &after_spent)
            .unwrap()
            .is_none()
    );
    let lease_key = bus.key("codex-wake:host-c:swm:code");
    assert!(redis::Commands::pexpire_at::<_, bool>(&mut bus.raw, lease_key, 0).unwrap());
    assert!(
        bus.relay
            .read_codex_wake_v2(LANE, &renewed.id)
            .unwrap()
            .is_none()
    );
    assert!(
        bus.relay
            .register_codex_wake_v2(&after_spent, &watcher, &successor)
            .unwrap()
            .is_none()
    );
}

#[test]
#[trace("FR-078-AC-13")]
fn exact_queued_cancel_or_refusal_needs_no_admission_pair() {
    if !scoped("codex_wake_v2::exact_queued_cancel_or_refusal_needs_no_admission_pair") {
        return;
    }
    for state in ["cancelled", "refused"] {
        let Some(mut bus) = Bus::connect("queued-v2-terminal") else {
            return;
        };
        let (_, recipient, watcher, recovery, legacy) = assigned(&mut bus);
        let request = source(&legacy);
        assert!(
            bus.relay
                .renew_scoped_codex_wake("SWM", LANE, &watcher)
                .unwrap()
        );
        let lease = bus
            .relay
            .register_codex_wake_v2(&request, &watcher, &recipient)
            .unwrap()
            .unwrap();
        let result = terminal(
            &request,
            &recovery,
            state,
            CodexWakeTerminalAdmission::NeverAdmitted,
        );
        for contradicted in [
            CodexWakeCompletionV2 {
                request_id: "exact-store:r52".into(),
                ..result.clone()
            },
            CodexWakeCompletionV2 {
                provider: CodexWakeProvider {
                    host: "other-host".into(),
                    ..result.provider.clone()
                },
                ..result.clone()
            },
            CodexWakeCompletionV2 {
                terminal_event_sequence: 97,
                ..result.clone()
            },
            CodexWakeCompletionV2 {
                accepted_nonterminal_next_event_sequence: 0,
                ..result.clone()
            },
            CodexWakeCompletionV2 {
                terminal_state: "succeeded".into(),
                ..result.clone()
            },
        ] {
            assert_eq!(
                bus.relay
                    .recover_codex_wake_v2(&recovery, &lease, true, &contradicted)
                    .unwrap(),
                RecoveryOutcome::Refused
            );
        }
        assert_eq!(
            bus.relay
                .recover_codex_wake_v2(&recovery, &lease, true, &result)
                .unwrap(),
            RecoveryOutcome::Queued
        );
        assert_eq!(
            bus.relay
                .recover_codex_wake_v2(&recovery, &lease, true, &result)
                .unwrap(),
            RecoveryOutcome::Duplicate
        );
        assert_eq!(
            bus.relay
                .read_codex_wake_v2(LANE, &lease.id)
                .unwrap()
                .unwrap()
                .admission,
            None
        );
    }
}

#[test]
#[trace("FR-078-AC-10")]
fn v2_expiry_during_renewal_does_not_recreate_the_accepted_wait() {
    if !scoped("codex_wake_v2::v2_expiry_during_renewal_does_not_recreate_the_accepted_wait") {
        return;
    }
    let Some(mut bus) = Bus::connect("queued-v2-expiry-race") else {
        return;
    };
    let (_, binding, watcher, mut recovery, legacy) = assigned(&mut bus);
    let source = source(&legacy);
    assert!(
        bus.relay
            .renew_scoped_codex_wake("SWM", LANE, &watcher)
            .unwrap()
    );
    let registered = bus
        .relay
        .register_codex_wake_v2(&source, &watcher, &binding)
        .unwrap()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(2));
    let next = CodexWakeRequestV2 {
        observed_at_ms: bus.relay.relay_now_ms().unwrap(),
        ..source.clone()
    };
    let key = bus.key("codex-wake:host-c:swm:code");
    let mut writer = redis::Client::open(bus.url.as_str())
        .unwrap()
        .get_connection()
        .unwrap();
    let (mut guarded, proxy) = redis_fault::intercept(&bus.url, &bus.prefix, "EXEC", move || {
        assert!(redis::Commands::pexpire_at::<_, bool>(&mut writer, &key, 0).unwrap());
        false
    });
    guarded = guarded.with_machine_policies(policies());
    assert!(
        guarded
            .renew_scoped_codex_wake_lease_v2(&registered, &next)
            .unwrap()
            .is_none()
    );
    drop(guarded);
    proxy.join().unwrap();
    assert!(
        bus.relay
            .renew_scoped_codex_wake_lease_v2(&registered, &next)
            .unwrap()
            .is_none()
    );
    assert!(bus.relay.read_current_codex_wake(LANE).unwrap().is_none());
    let successor = WorkBinding {
        process_id: binding.process_id + 1,
        ..binding
    };
    assert!(
        bus.relay
            .rebind_scoped_codex_wake_v2(&registered, &successor)
            .unwrap()
            .is_none()
    );
    recovery.observed_at_ms = bus.relay.relay_now_ms().unwrap();
    let completion = terminal(
        &source,
        &recovery,
        "cancelled",
        CodexWakeTerminalAdmission::NeverAdmitted,
    );
    assert_eq!(
        bus.relay
            .recover_codex_wake_v2(&recovery, &registered, true, &completion)
            .unwrap(),
        RecoveryOutcome::Refused
    );
    assert!(bus.relay.recovery_spent(LANE).unwrap().is_empty());
}

#[test]
#[trace("FR-078-AC-11")]
fn v1_scoped_wait_releases_its_slot_after_its_own_delivery_is_settled() {
    if !scoped("codex_wake_v2::v1_scoped_wait_releases_its_slot_after_its_own_delivery_is_settled")
    {
        return;
    }
    let Some(mut bus) = Bus::connect("queued-v2-version-settlement") else {
        return;
    };
    let (recipient, binding, watcher, recovery, legacy) = assigned(&mut bus);
    let request = source(&legacy);
    assert!(
        bus.relay
            .renew_scoped_codex_wake("SWM", LANE, &watcher)
            .unwrap()
    );
    let lease = bus
        .relay
        .register_codex_wake(&legacy, &watcher, &binding)
        .unwrap()
        .unwrap();
    let prior = CodexWakeRegistration::V1(lease.clone());
    assert_eq!(
        bus.relay.read_current_codex_wake(LANE).unwrap(),
        Some(prior.clone())
    );
    assert!(
        bus.relay
            .register_codex_wake_v2(&request, &watcher, &binding)
            .unwrap()
            .is_none()
    );
    assert!(!bus.relay.release_settled_codex_wake(&prior).unwrap());
    let completion = CodexWakeCompletion {
        lease_id: lease.id.clone(),
        attempt_sha256: legacy.attempt_sha256,
        finished_at_ms: legacy.running_at_ms,
        terminal_state: "succeeded".into(),
    };
    assert_eq!(
        bus.relay
            .recover_codex_wake(&recovery, &watcher, &binding, true, &completion)
            .unwrap(),
        RecoveryOutcome::Queued
    );
    assert!(!bus.relay.release_settled_codex_wake(&prior).unwrap());
    let prefix = bus.relay.scoped_codex_wake_prefix("SWM").unwrap();
    let mut scoped_inbox = bus.another_connection().with_prefix(prefix);
    let delivery = scoped_inbox
        .pop_inbox_budget(
            &recipient.name,
            NonZeroUsize::new(1).unwrap(),
            8192,
            Claim::new(Popper::Watcher).scoped_codex_wake(),
        )
        .unwrap();
    assert_eq!(delivery.messages.len(), 1);
    assert!(!bus.relay.release_settled_codex_wake(&prior).unwrap());
    assert!(
        scoped_inbox
            .ack(&recipient.name, delivery.batch.unwrap(), Popper::Watcher)
            .unwrap()
    );
    bus.relay
        .send(&message(&recipient, "unrelated ordinary traffic"))
        .unwrap();
    assert!(bus.relay.release_settled_codex_wake(&prior).unwrap());
    assert!(
        bus.relay
            .register_codex_wake_v2(&request, &watcher, &binding)
            .unwrap()
            .is_some()
    );
    assert!(!bus.relay.release_settled_codex_wake(&prior).unwrap());
    assert_eq!(queued(&mut bus, &recipient), 1);
}
