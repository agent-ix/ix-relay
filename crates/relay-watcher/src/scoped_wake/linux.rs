// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Agent-IX

use std::{
    collections::HashSet,
    fs,
    num::NonZeroUsize,
    os::{
        linux::net::SocketAddrExt,
        unix::{
            fs::{DirBuilderExt, MetadataExt},
            net::{SocketAddr, UnixListener},
        },
    },
    path::Path,
    sync::atomic::Ordering,
    time::Duration,
};

use herdr_cli::RealProcessRunner;
use ix_trace_rs::implements;
use relay_core::{
    Address, AddressBook, AgentName, Claim, DirectoryRead, MachineName, Now, Popper, Relay,
    config::{CoreFlags, CoreSettings, load_core},
    program::{ProgramDoc, is_program_name},
    receipts::{DeadLetterReason, DeliveryEvidence},
    socket_status::proc_start_time,
    work::WorkBinding,
};
use relay_ops::work::{observe_work_binding, resolve_work_snapshot_target, resolve_work_target};
use uuid::Uuid;

use super::Args;
use crate::{
    MAX_PROMPT_BYTES, REDIS_TIMEOUT,
    codex::CodexDeliverer,
    deliver::{BatchTarget, DeliverError, SettleAction},
    herdr::codex_home,
};

const TICK: Duration = Duration::from_secs(1);
const MESSAGE_LIMIT: NonZeroUsize = NonZeroUsize::MIN;
const RECOVERY_SENDER: &str = "ix-board-recovery";

fn scoped_wake_route(
    snapshot: &relay_core::delivery::DeliverySnapshot,
) -> relay_core::route::RouteDecision {
    relay_core::route::select_route(relay_core::route::RouteFacts {
        message: relay_core::route::MessageRouteKind::ScopedWake,
        recipient: relay_core::route::RecipientRouteKind::Other,
        harness: relay_core::route::HarnessRouteKind::Codex,
        socket_connected: false,
        codex_app_server_reachable: true,
        codex_home_resolved: true,
        r04_qualified: false,
        opencode_plugin_receipt: false,
        forced_herdr: false,
        pane_ready: false,
        managed_authority: relay_core::route::managed_authority(&snapshot.states),
    })
}

struct Coordinator {
    binding: WorkBinding,
    start_time: String,
}

impl Coordinator {
    #[implements("FR-078-AC-5")]
    fn verify_caller(machine: &MachineName) -> Result<Self, &'static str> {
        let codex_thread = std::env::var("CODEX_THREAD_ID").ok();
        let binding = resolve_work_target(&RealProcessRunner, None, machine)
            .map_err(|_| "launch from the verified local Claude or Codex coordinator")?
            .binding;
        if !genuine_caller(&binding, codex_thread.as_deref(), has_ancestor) {
            return Err("launch from the verified local Claude or Codex coordinator");
        }
        let start_time = proc_start_time(binding.process_id)
            .ok_or("cannot verify coordinator process incarnation")?;
        Ok(Self {
            binding,
            start_time,
        })
    }

    fn live(&self) -> Result<bool, &'static str> {
        if proc_start_time(self.binding.process_id).as_ref() != Some(&self.start_time) {
            return Err("the verified coordinator process ended or was replaced");
        }
        Ok(
            observe_work_binding(&RealProcessRunner, &self.binding, &self.binding.machine)
                .is_ok_and(|observation| observation.binding == self.binding),
        )
    }
}

fn genuine_caller(
    binding: &WorkBinding,
    codex_thread: Option<&str>,
    ancestor: impl FnOnce(u32) -> bool,
) -> bool {
    let harness_matches = match binding.kind.as_str() {
        // resolve_work_target already requires Herdr's native session and exact foreground PID.
        "claude" => true,
        "codex" => codex_thread == Some(binding.session.as_str()),
        _ => false,
    };
    harness_matches && ancestor(binding.process_id)
}

fn has_ancestor(expected: u32) -> bool {
    let mut pid = std::process::id();
    for _ in 0..32 {
        let Some(parent) = fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|line| {
                line.rsplit_once(')')?
                    .1
                    .split_whitespace()
                    .nth(1)?
                    .parse()
                    .ok()
            })
        else {
            return false;
        };
        if parent == expected {
            return true;
        }
        if parent <= 1 || parent == pid {
            return false;
        }
        pid = parent;
    }
    false
}

fn addresses(lanes: &[String], machine: &MachineName) -> Result<Vec<Address>, &'static str> {
    let mut seen = HashSet::new();
    lanes
        .iter()
        .map(|lane| {
            let lane: Address = lane
                .parse()
                .map_err(|_| "expected a full local lane address")?;
            if lane.server() != machine.as_str() || !seen.insert(lane.clone()) {
                return Err("each configured lane must be local and unique");
            }
            Ok(lane)
        })
        .collect()
}

fn program_allows(program: &ProgramDoc, coordinator: &WorkBinding, lanes: &[Address]) -> bool {
    let address: Option<Address> = coordinator.address.parse().ok();
    let registered: Option<Address> = program.body["coordinator"]
        .as_str()
        .and_then(|lane| lane.parse().ok());
    address.is_some()
        && registered == address
        && program.body["lanes"].as_array().is_some_and(|members| {
            let members: HashSet<Address> = members
                .iter()
                .filter_map(|member| member["address"].as_str()?.parse().ok())
                .collect();
            lanes.iter().all(|lane| members.contains(lane))
        })
}

pub(super) fn serve(
    args: Args,
    url: Option<String>,
    prefix: Option<String>,
) -> Result<(), &'static str> {
    if !is_program_name(&args.program) {
        return Err("invalid program name");
    }
    let settings = load_core(CoreFlags {
        url,
        prefix,
        ..CoreFlags::default()
    })
    .map_err(|_| "cannot load relay connection settings")?;
    let lanes = addresses(&args.lanes, &settings.machine.value)?;
    let coordinator = Coordinator::verify_caller(&settings.machine.value)?;
    let mut base = connect(&settings, &settings.prefix.value).map_err(|_| "relay unavailable")?;
    let program = base
        .program_doc(&args.program)
        .map_err(|_| "cannot read the operator's program registration")?
        .filter(|program| program_allows(program, &coordinator.binding, &lanes))
        .ok_or("caller must be the program coordinator and all lanes must be in its scope")?;
    let queue_prefix = base
        .scoped_codex_wake_prefix(&program.name)
        .map_err(|_| "cannot resolve the program queue namespace")?;
    let mut queue = connect(&settings, &queue_prefix).map_err(|_| "scoped queue unavailable")?;
    let namespace = Uuid::new_v5(&Uuid::NAMESPACE_OID, queue_prefix.as_bytes());
    let _owner = lock(namespace)?;
    private_directory(&args.state_dir)?;
    let state = args.state_dir.join(namespace.to_string());
    private_directory(&state)?;
    let delivery = CodexDeliverer::scoped(state, &queue_prefix);
    let stop = crate::install_signal_handlers();
    let mut unavailable = false;
    let mut ready = false;
    let mut refused = false;
    let mut rotation = 0;
    while !stop.load(Ordering::Relaxed) {
        if !coordinator.live()? {
            if ready {
                eprintln!("relay-watcher codex-wake: coordinator topology unavailable");
                ready = false;
            }
            std::thread::sleep(TICK);
            continue;
        }
        match publish(&mut base, &program.name, &coordinator.binding, &lanes).and_then(|allowed| {
            if !allowed {
                return Ok(false);
            }
            if !ready {
                eprintln!("relay-watcher codex-wake: ready lanes={}", lanes.len());
                ready = true;
            }
            for lane in lanes.iter().cycle().skip(rotation).take(lanes.len()) {
                poll_lane(
                    &mut base,
                    &mut queue,
                    &delivery,
                    &program.name,
                    &coordinator.binding,
                    lane,
                )?;
            }
            Ok(true)
        }) {
            Ok(false) => {
                if !refused {
                    eprintln!(
                        "relay-watcher codex-wake: readiness refused for the configured program or lanes"
                    );
                    refused = true;
                }
                ready = false;
            }
            Ok(true) => {
                unavailable = false;
                refused = false;
            }
            Err(_) => {
                if !unavailable {
                    eprintln!("relay-watcher codex-wake: relay unavailable, retrying scoped queue");
                    unavailable = true;
                    ready = false;
                }
                if let (Ok(next_base), Ok(next_queue)) = (
                    connect(&settings, &settings.prefix.value),
                    connect(&settings, &queue_prefix),
                ) {
                    base = next_base;
                    queue = next_queue;
                }
            }
        }
        rotation = (rotation + 1) % lanes.len();
        std::thread::sleep(TICK);
    }
    Ok(())
}

fn lock(namespace: Uuid) -> Result<UnixListener, &'static str> {
    // This socket is only an exclusive host lock. It is never polled or used for I/O.
    let name = format!("ix-relay-codex-wake-{}-{namespace}", nix::unistd::geteuid());
    let address = SocketAddr::from_abstract_name(name.as_bytes())
        .map_err(|_| "cannot name the scoped consumer lock")?;
    UnixListener::bind_addr(&address).map_err(|_| "program's scoped consumer is already running")
}

fn private_directory(path: &Path) -> Result<(), &'static str> {
    if !path.is_absolute() {
        return Err("consumer state directory must be absolute");
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .map_err(|_| "cannot create private scoped consumer state")?;
    let metadata =
        fs::symlink_metadata(path).map_err(|_| "cannot inspect scoped consumer state")?;
    if !metadata.is_dir()
        || metadata.uid() != nix::unistd::geteuid().as_raw()
        || metadata.mode() & 0o077 != 0
    {
        return Err("consumer state must be a private directory owned by this user");
    }
    Ok(())
}

fn connect(settings: &CoreSettings, prefix: &str) -> relay_core::Result<Relay> {
    Ok(Relay::connect(&settings.url.value, REDIS_TIMEOUT)?.with_prefix(prefix.to_owned()))
}

#[implements("FR-078-AC-5")]
fn publish(
    base: &mut Relay,
    program: &str,
    coordinator: &WorkBinding,
    lanes: &[Address],
) -> relay_core::Result<bool> {
    if !base
        .program_doc(program)?
        .is_some_and(|doc| program_allows(&doc, coordinator, lanes))
    {
        return Ok(false);
    }
    for lane in lanes {
        if !base.renew_scoped_codex_wake(program, &lane.to_string(), coordinator)? {
            return Ok(false);
        }
    }
    Ok(true)
}

#[implements("FR-078-AC-6", "FR-081-AC-5")]
fn poll_lane(
    base: &mut Relay,
    queue: &mut Relay,
    delivery: &CodexDeliverer,
    program: &str,
    coordinator: &WorkBinding,
    lane: &Address,
) -> relay_core::Result<()> {
    let DirectoryRead::Unique(target) = base.directory_recipient(lane)? else {
        return Ok(());
    };
    let registration = target.registration;
    if registration.kind != "codex" || registration.machine != coordinator.machine {
        return Ok(());
    }
    let Some(session) = registration.session_id.as_ref() else {
        return Ok(());
    };
    let lead = AgentName::for_session(&coordinator.machine, session);
    if lead != registration.name {
        return Ok(());
    }
    let label = lane.to_string();
    if delivery.holds(lead.as_str()) {
        if let Ok(observed) =
            resolve_work_snapshot_target(&RealProcessRunner, Some(&label), &coordinator.machine)
            && observed.binding.session == *session
            && registration.herdr_pane.as_ref() == Some(&observed.binding.pane)
            && let Ok(home) =
                codex_home::resolve_scoped(&RealProcessRunner, &observed.binding, program, false)
        {
            settle(queue, delivery, &lead, &home)?;
        }
        return Ok(());
    }
    queue.reap_expired(&lead, Now::Server)?;
    if queue.inbox_len(&lead)? == 0 {
        return Ok(());
    }
    let before = base.scoped_codex_wake_recipient(program, &label, coordinator)?;
    let popped = queue.pop_inbox_budget(
        &lead,
        MESSAGE_LIMIT,
        MAX_PROMPT_BYTES,
        Claim::new(Popper::Watcher).scoped_codex_wake(),
    )?;
    let Some(batch) = popped.batch else {
        return Ok(());
    };
    let ([message], [_redelivered]) = (popped.messages.as_slice(), popped.redelivered.as_slice())
    else {
        queue.dead_letter_batch(
            &lead,
            batch,
            Popper::Watcher,
            DeadLetterReason::ReceiverDenied,
        )?;
        eprintln!("relay-watcher codex-wake: invalid batches=1");
        return Ok(());
    };
    if message.from.as_str() != RECOVERY_SENDER || message.forwarded {
        queue.dead_letter_batch(
            &lead,
            batch,
            Popper::Watcher,
            DeadLetterReason::ReceiverDenied,
        )?;
        eprintln!("relay-watcher codex-wake: invalid batches=1");
        return Ok(());
    }
    let after = base.scoped_codex_wake_recipient(program, &label, coordinator)?;
    let recipient = after.filter(|binding| {
        before.as_ref() == Some(binding)
            && binding.session == *session
            && binding.kind == "codex"
            && binding.machine == coordinator.machine
            && registration.herdr_pane.as_ref() == Some(&binding.pane)
    });
    let Some(recipient) = recipient else {
        queue.requeue_batch(&lead, batch, Popper::Watcher)?;
        return Ok(());
    };
    let Ok(home) = codex_home::resolve_scoped(&RealProcessRunner, &recipient, program, true) else {
        queue.requeue_batch(&lead, batch, Popper::Watcher)?;
        return Ok(());
    };
    if base
        .scoped_codex_wake_recipient(program, &label, coordinator)?
        .as_ref()
        != Some(&recipient)
    {
        queue.requeue_batch(&lead, batch, Popper::Watcher)?;
        return Ok(());
    }
    let target = BatchTarget {
        lead: lead.as_str(),
        kind: "codex",
        session: Some(session),
        batch,
        senders: RECOVERY_SENDER,
    };
    let mut prepared = None;
    let mut prepare = || {
        if codex_home::resolve_scoped(&RealProcessRunner, &recipient, program, true)? != home {
            return Err(crate::deliver::DeliverError::NotSent(
                "scoped wake recipient changed during native preflight".into(),
            ));
        }
        if base
            .scoped_codex_wake_recipient(program, &label, coordinator)
            .map_err(|error| crate::deliver::DeliverError::NotSent(error.to_string()))?
            .as_ref()
            != Some(&recipient)
        {
            return Err(crate::deliver::DeliverError::NotSent(
                "scoped wake authority changed during native preflight".into(),
            ));
        }
        let snapshot = queue
            .prepare_delivery(&lead, batch, Popper::Watcher)
            .map_err(|error| crate::deliver::DeliverError::NotSent(error.to_string()))?;
        if base
            .scoped_codex_wake_recipient(program, &label, coordinator)
            .map_err(|error| crate::deliver::DeliverError::Deferred(error.to_string()))?
            .as_ref()
            != Some(&recipient)
        {
            return Err(crate::deliver::DeliverError::NotSent(
                "scoped wake authority changed after final preparation".into(),
            ));
        }
        let decision = scoped_wake_route(&snapshot);
        match decision {
            relay_core::route::RouteDecision::Select(relay_core::route::RouteId::R14) => {}
            relay_core::route::RouteDecision::Hold(why) => {
                return Err(crate::deliver::DeliverError::Deferred(format!(
                    "scoped wake route held after final preparation: {why:?}"
                )));
            }
            relay_core::route::RouteDecision::Refuse(why) => {
                return Err(crate::deliver::DeliverError::NotSent(format!(
                    "scoped wake route refused after final preparation: {why:?}"
                )));
            }
            other => {
                return Err(crate::deliver::DeliverError::Deferred(format!(
                    "scoped wake adapter cannot carry route decision {other:?}"
                )));
            }
        }
        let text =
            (!snapshot.messages.is_empty()).then(|| snapshot.render(&AddressBook::default()));
        prepared = Some(snapshot);
        Ok(text.map(Into::into))
    };
    let result = delivery.deliver_prepared(&target, Some(&home), &mut prepare);
    if prepared
        .as_ref()
        .is_some_and(|snapshot| snapshot.messages.is_empty())
    {
        eprintln!("relay-watcher codex-wake: final preparation withheld all entries; nothing sent");
        return Ok(());
    }
    match result {
        Ok(()) => {
            let ack = queue.ack_delivered(
                &lead,
                batch,
                Popper::Watcher,
                DeliveryEvidence::CodexQueued,
            )?;
            delivery.acknowledged(&target, ack);
            eprintln!(
                "relay-watcher codex-wake: native accepted=1 acknowledged={}",
                usize::from(ack)
            );
        }
        Err(DeliverError::NotSent(_) | DeliverError::Deferred(_)) => {
            let moved = queue.requeue_batch(&lead, batch, Popper::Watcher)?;
            eprintln!("relay-watcher codex-wake: native retry={moved}");
        }
        Err(_) => eprintln!("relay-watcher codex-wake: native reconciliation pending=1"),
    }
    Ok(())
}

fn settle(
    queue: &mut Relay,
    delivery: &CodexDeliverer,
    lead: &AgentName,
    home: &Path,
) -> relay_core::Result<()> {
    for settlement in delivery.settle_scoped(lead.as_str(), home) {
        let result = match settlement.action {
            SettleAction::AckQueued => queue
                .ack_delivered(
                    lead,
                    settlement.batch,
                    Popper::Watcher,
                    DeliveryEvidence::CodexQueued,
                )
                .map(usize::from),
            SettleAction::Renew(lease) => {
                queue.renew_batch(lead, settlement.batch, lease, Now::Server, Popper::Watcher)
            }
            _ => continue,
        };
        delivery.applied(
            &settlement,
            &result.as_ref().copied().map_err(|_| String::new()),
        );
        let moved = result?;
        if settlement.action == SettleAction::AckQueued {
            eprintln!("relay-watcher codex-wake: reconciled=1 acknowledged={moved}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use ix_trace_rs::trace;
    use serde_json::json;

    use super::*;

    fn coordinator() -> WorkBinding {
        WorkBinding {
            address: "titan:Dev:coord".into(),
            kind: "codex".into(),
            machine: "titan".parse().unwrap(),
            pane: "w11:p1".parse().unwrap(),
            process_id: 2957023,
            session: "01a2c3b2-2b55-7583-813a-72189606510d".parse().unwrap(),
        }
    }

    #[test]
    #[trace("FR-078-AC-5")]
    fn scoped_caller_needs_ancestry_even_with_the_right_inherited_thread_and_pane() {
        let binding = coordinator();
        let belongs = |pid| pid == binding.process_id;
        assert!(genuine_caller(
            &binding,
            Some(binding.session.as_str()),
            belongs
        ));
        assert!(!genuine_caller(
            &binding,
            Some(binding.session.as_str()),
            |_| { false }
        ));
        assert!(!genuine_caller(&binding, Some("stale-thread"), belongs));
        assert!(!genuine_caller(&binding, None, belongs));
    }

    #[test]
    #[trace("FR-078-AC-5")]
    fn scoped_claude_coordinator_requires_its_current_herdr_process_as_ancestor() {
        let binding = WorkBinding {
            address: "titan:dev:aidlc-coord".into(),
            kind: "claude".into(),
            ..coordinator()
        };
        let belongs = |pid| pid == binding.process_id;
        assert!(genuine_caller(&binding, None, belongs));
        assert!(!genuine_caller(&binding, None, |_| false));
        let replaced = WorkBinding {
            process_id: binding.process_id + 1,
            ..binding.clone()
        };
        assert!(!genuine_caller(&replaced, None, belongs));
    }

    #[test]
    #[trace("FR-078-AC-5")]
    fn scoped_lanes_must_be_distinct_local_members_of_the_callers_program() {
        let coordinator = coordinator();
        let member = "titan:DEV:coder".to_owned();
        let stranger = "titan:Other:coder".to_owned();
        let program = ProgramDoc {
            name: "AIDLC".into(),
            revision: 1,
            body: json!({"coordinator":"Titan:dev:coord","lanes":[{"address":"titan:dev:coder"}]}),
            updated_by: "owner".into(),
            updated_at_ms: 1,
        };
        let single = addresses(std::slice::from_ref(&member), &coordinator.machine).unwrap();
        assert!(program_allows(&program, &coordinator, &single));
        let mixed = addresses(&[member.clone(), stranger], &coordinator.machine).unwrap();
        assert!(!program_allows(&program, &coordinator, &mixed));
        assert!(addresses(&[member, "Titan:dev:CODER".into()], &coordinator.machine).is_err());
        assert!(addresses(&["luna:dev:coder".into()], &coordinator.machine).is_err());
        assert!(addresses(&["titan:dev".into()], &coordinator.machine).is_err());
        let fake = WorkBinding {
            address: "titan:Dev:coder".into(),
            ..coordinator
        };
        assert!(!program_allows(&program, &fake, &single));
    }

    #[test]
    #[trace("FR-078-AC-6")]
    fn scoped_program_route_has_one_local_consumer() {
        let namespace = Uuid::new_v5(&Uuid::NAMESPACE_OID, &std::process::id().to_ne_bytes());
        let current = lock(namespace).unwrap();
        assert!(lock(namespace).is_err());
        assert!(lock(Uuid::new_v5(&namespace, b"another program")).is_ok());
        drop(current);
        assert!(lock(namespace).is_ok());
    }

    #[test]
    #[trace("FR-1582-AC-4", "FR-078-AC-6")]
    fn scoped_wake_adapter_uses_r14_only_for_known_current_preparation() {
        use relay_core::delivery::AssignmentState as A;
        use relay_core::route::{RouteDecision as D, RouteHold as H, RouteId, RouteRefusal as R};

        let rows = [
            (vec![A::Unmanaged], D::Select(RouteId::R14)),
            (
                vec![A::AuthorityUncertain],
                D::Hold(H::ManagedAuthorityUnknown),
            ),
            (vec![A::Superseded], D::Refuse(R::ManagedScopeMismatch)),
            (vec![], D::Hold(H::ManagedAuthorityUnknown)),
        ];
        for (states, expected) in rows {
            let snapshot = relay_core::delivery::DeliverySnapshot {
                states,
                ..Default::default()
            };
            assert_eq!(scoped_wake_route(&snapshot), expected);
        }
    }
}
