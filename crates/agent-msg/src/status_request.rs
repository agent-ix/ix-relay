//! Fixed-form status requests, replies, and lane registry views.

use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
};

use clap::Args;
use ix_trace_rs::implements;
use relay_core::{
    AgentName, LaneState, MachineName, Message, StatusItem, StatusReply, StatusRequestId, Target,
};
use serde::Serialize;

use crate::{BoxError, Since, now_ms};

/// CLI fields for one fixed-form reply.
#[derive(Args)]
pub(super) struct StatusReplyArgs {
    /// Request ID from `status-request`.
    request_id: String,
    /// Current Linear ticket IDs; repeat for multiple tickets.
    #[arg(long = "ticket")]
    tickets: Vec<String>,
    /// Current pull request URLs or IDs; repeat for multiple PRs.
    #[arg(long = "pull-request")]
    pull_requests: Vec<String>,
    /// Blocking Linear ticket IDs; repeat for multiple blockers.
    #[arg(long = "blocker-ticket")]
    blocker_ticket_ids: Vec<String>,
    /// Lane state: active, idle, or blocked.
    #[arg(long, value_parser = ["active", "idle", "blocked"])]
    state: String,
    /// Number of coder slots currently free in this lane.
    #[arg(long)]
    spare_coder_slots: u32,
    /// Decisions required from the project owner; repeat if needed.
    #[arg(long = "owner-decision")]
    owner_decisions: Vec<String>,
}

/// Opens a request, snapshots its recipients, then enqueues one notice per lane.
#[implements("FR-056-AC-1")]
pub(super) fn request<R: herdr_cli::ProcessRunner>(
    lanes: String,
    relay: &mut relay_core::Relay,
    machine: &MachineName,
    out: &mut impl Write,
    source: &crate::identity::CallerSource<R>,
) -> Result<(), BoxError> {
    let requester = lead_name(relay, machine, source)?;
    let registrations = relay.agents()?.into_registrations_reporting(|skipped| {
        eprintln!("agent-msg status-request: skipped {skipped}");
    });
    let expected_agents = if lanes.eq_ignore_ascii_case("all") {
        let mut live = BTreeSet::new();
        let mut machines = BTreeSet::new();
        for registration in &registrations {
            machines.insert(registration.machine.clone());
        }
        for machine in machines {
            if let Some(entries) = relay.directory_entries(&machine)? {
                live.extend(entries.into_iter().map(|registration| registration.name));
            }
        }
        registrations
            .iter()
            .map(|registration| registration.name.clone())
            .filter(|agent| agent != &requester && live.contains(agent))
            .collect::<Vec<_>>()
    } else {
        let mut selected = Vec::new();
        for raw in lanes
            .split(',')
            .map(str::trim)
            .filter(|raw| !raw.is_empty())
        {
            let found = registrations.iter().find(|registration| {
                registration.name.as_str().eq_ignore_ascii_case(raw)
                    || registration
                        .full_address()
                        .is_some_and(|address| address.to_string().eq_ignore_ascii_case(raw))
            });
            let registration = found.ok_or_else(|| {
                format!("unknown lane {raw:?}; use a registered address or `all`")
            })?;
            if registration.name == requester {
                return Err("a status request cannot target its own lane".into());
            }
            if selected.contains(&registration.name) {
                return Err(format!("duplicate lane {raw:?}").into());
            }
            selected.push(registration.name.clone());
        }
        selected
    };

    let sender = sender_address(relay, &requester)?;
    let request = relay.create_status_request(requester.clone(), expected_agents.clone())?;
    let mut deliveries = Vec::with_capacity(expected_agents.len());
    for agent in &expected_agents {
        let message = Message {
            from: sender.clone(),
            to: Target::Agent(agent.clone()),
            text: format!(
                "Program review status request {}. Reply with `agent-msg status-reply {}` and the fixed form: tickets, pull requests, blocker ticket IDs, lane state, spare coder slots, and owner decisions.",
                request.id, request.id
            ),
            sent_at_ms: now_ms(),
            forwarded: false,
            assignment: None,
        };
        let outcome = match relay.send(&message) {
            Ok(_) => "queued".to_owned(),
            Err(relay_core::Error::UnknownAgent(_)) => {
                "not queued: lane is no longer registered".to_owned()
            }
            Err(error) => format!(
                "enqueue outcome unknown: {}",
                relay_core::text::sanitise_line(&error.to_string())
            ),
        };
        deliveries.push(Delivery {
            agent: agent.clone(),
            outcome,
        });
    }
    let report = RequestReport {
        request_id: request.id,
        created_at_ms: request.created_at_ms,
        requested: expected_agents,
        deliveries,
    };
    serde_json::to_writer(&mut *out, &report)?;
    writeln!(out)?;
    Ok(())
}

/// Stores one lane's first response for a status request.
pub(super) fn reply<R: herdr_cli::ProcessRunner>(
    args: StatusReplyArgs,
    relay: &mut relay_core::Relay,
    machine: &MachineName,
    out: &mut impl Write,
    source: &crate::identity::CallerSource<R>,
) -> Result<(), BoxError> {
    let StatusReplyArgs {
        request_id,
        tickets,
        pull_requests,
        blocker_ticket_ids,
        state,
        spare_coder_slots,
        owner_decisions,
    } = args;
    let id: StatusRequestId = request_id.parse()?;
    let agent = lead_name(relay, machine, source)?;
    let lane_state = match state.as_str() {
        "active" => LaneState::Active,
        "idle" => LaneState::Idle,
        "blocked" => LaneState::Blocked,
        _ => return Err("state must be active, idle, or blocked".into()),
    };
    let reply = StatusReply {
        request_id: id,
        agent,
        tickets: items(tickets)?,
        pull_requests: items(pull_requests)?,
        blocker_ticket_ids: items(blocker_ticket_ids)?,
        lane_state,
        spare_coder_slots: u16::try_from(spare_coder_slots)
            .map_err(|_| "spare coder slots must be at most 65535")?,
        owner_decisions: items(owner_decisions)?,
        submitted_at_ms: 0,
    };
    let outcome = relay.submit_status_reply(reply)?;
    writeln!(
        out,
        "{}",
        match outcome {
            relay_core::ReplyOutcome::Stored => "reply recorded",
            relay_core::ReplyOutcome::AlreadySubmitted =>
                "reply already recorded; the first reply was kept",
        }
    )?;
    Ok(())
}

/// Prints the request snapshot, replies, and explicit nonresponders as JSON.
pub(super) fn replies(
    request_id: String,
    relay: &mut relay_core::Relay,
    out: &mut impl Write,
) -> Result<(), BoxError> {
    let id: StatusRequestId = request_id.parse()?;
    let Some((request, replies)) = relay.status_snapshot(&id)? else {
        return Err(format!("status request {id} was not found or has expired").into());
    };
    let answered = replies
        .iter()
        .map(|reply| reply.agent.clone())
        .collect::<BTreeSet<_>>();
    let nonresponders = request
        .expected_agents
        .iter()
        .filter(|agent| !answered.contains(*agent))
        .cloned()
        .collect();
    serde_json::to_writer(
        &mut *out,
        &RepliesReport {
            request_id: request.id,
            created_at_ms: request.created_at_ms,
            requested: request.expected_agents,
            replies,
            nonresponders,
        },
    )?;
    writeln!(out)?;
    Ok(())
}

/// Displays every registered lane's scope, or says it is unset, and marks old scopes stale
/// without hiding them. Lanes are named by address; a scope is the lane's, whichever session
/// is there now.
#[implements("FR-057-AC-4", "FR-057-AC-7")]
pub(super) fn scope_list(
    relay: &mut relay_core::Relay,
    stale_after: Since,
    out: &mut impl Write,
) -> Result<(), BoxError> {
    let registrations = relay.agents()?.into_registrations_reporting(|skipped| {
        eprintln!("agent-msg who: skipped {skipped}");
    });
    let scopes = relay.lane_scopes()?;
    let max_age_ms = u64::try_from(stale_after.0.as_millis()).unwrap_or(u64::MAX);
    let now = now_ms();
    for registration in registrations {
        let lane = registration.full_address().map(|place| place.to_string());
        let address = lane
            .clone()
            .unwrap_or_else(|| registration.name.to_string());
        let scope = lane.as_ref().and_then(|lane| {
            scopes
                .iter()
                .find(|(stored, _)| stored.eq_ignore_ascii_case(lane))
                .map(|(_, scope)| scope)
        });
        match scope {
            Some(scope) => {
                let stale = relay_core::scope::scope_is_stale(now, scope.set_at_ms, max_age_ms);
                writeln!(
                    out,
                    "{}  {}  set by {} {}{}",
                    address,
                    relay_core::scope::describe(scope),
                    relay_core::text::sanitise_line(&scope.set_by),
                    crate::clock(scope.set_at_ms),
                    if stale { "  STALE" } else { "" }
                )?;
            }
            None => writeln!(out, "{address}  scope unset")?,
        }
    }
    Ok(())
}

/// One operator pause as `who` shows it.
#[implements("FR-076-AC-4")]
pub(super) fn pause_text(pause: &relay_core::LanePause) -> String {
    let line = relay_core::text::sanitise_line;
    let until = pause
        .until_ms
        .map_or_else(|| "resumed".to_owned(), crate::clock);
    format!(
        "PAUSED until {until} by {} at {}: {}",
        line(&pause.by),
        crate::clock(pause.at_ms),
        line(pause.reason.as_deref().unwrap_or("no reason")),
    )
}

/// Stores operator-entered capacity for a build server.
pub(super) fn set_capacity(
    server: String,
    cores: u32,
    ram_gib: u32,
    max_agents: Option<u32>,
    owner_rules: Vec<String>,
    relay: &mut relay_core::Relay,
    out: &mut impl Write,
) -> Result<(), BoxError> {
    let machine: MachineName = server.parse()?;
    let ram_mib = u64::from(ram_gib)
        .checked_mul(1_024)
        .ok_or("RAM value overflow")?;
    let capacity = relay.set_server_capacity(&machine, cores, ram_mib, max_agents, owner_rules)?;
    writeln!(
        out,
        "capacity recorded for {} ({} cores, {} MiB RAM)",
        capacity.machine, capacity.cores, capacity.ram_mib
    )?;
    Ok(())
}

/// Clears operator-entered capacity for one server.
pub(super) fn clear_capacity(
    server: String,
    relay: &mut relay_core::Relay,
    out: &mut impl Write,
) -> Result<(), BoxError> {
    let machine: MachineName = server.parse()?;
    relay.clear_server_capacity(&machine)?;
    writeln!(out, "capacity cleared for {machine}")?;
    Ok(())
}

/// Groups registrations by server and joins explicit capacity records.
#[implements("FR-058-AC-3")]
pub(super) fn server_list(
    relay: &mut relay_core::Relay,
    out: &mut impl Write,
) -> Result<(), BoxError> {
    let registrations = relay.agents()?.into_registrations_reporting(|skipped| {
        eprintln!("agent-msg who: skipped {skipped}");
    });
    let capacities = relay
        .server_capacities()?
        .into_iter()
        .map(|capacity| (capacity.machine.clone(), capacity))
        .collect::<BTreeMap<_, _>>();
    let mut lanes = BTreeMap::<MachineName, Vec<relay_core::Address>>::new();
    for registration in registrations {
        if let Some(address) = registration.full_address() {
            lanes.entry(registration.machine).or_default().push(address);
        }
    }
    let servers = lanes
        .keys()
        .chain(capacities.keys())
        .cloned()
        .collect::<BTreeSet<_>>();
    for server in servers {
        let names = lanes.get(&server).map(Vec::as_slice).unwrap_or_default();
        let lane_list = if names.is_empty() {
            "none".to_owned()
        } else {
            names
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        };
        match capacities.get(&server) {
            Some(capacity) => {
                let max = capacity
                    .max_agents
                    .map_or_else(|| "unset".to_owned(), |n| n.to_string());
                let rules = if capacity.owner_rules.is_empty() {
                    "none".to_owned()
                } else {
                    capacity
                        .owner_rules
                        .iter()
                        .map(|rule| relay_core::text::sanitise_line(rule))
                        .collect::<Vec<_>>()
                        .join("; ")
                };
                writeln!(
                    out,
                    "{server}: cores={}, RAM={} MiB, max-agents={max}, rules={rules}, lanes=[{lane_list}]",
                    capacity.cores, capacity.ram_mib
                )?;
            }
            None => writeln!(out, "{server}: capacity unset, lanes=[{lane_list}]")?,
        }
    }
    Ok(())
}

fn lead_name<R: herdr_cli::ProcessRunner>(
    relay: &mut relay_core::Relay,
    machine: &MachineName,
    source: &crate::identity::CallerSource<R>,
) -> Result<AgentName, BoxError> {
    Ok(crate::identity::derive_with_source(relay, machine, source)?
        .ok_or("no verified lead location; run this session in Herdr")?
        .name)
}

fn sender_address(relay: &mut relay_core::Relay, agent: &AgentName) -> Result<AgentName, BoxError> {
    relay
        .agent(agent)?
        .and_then(|record| record.full_address())
        .ok_or("sender has no verified tab address")?
        .to_string()
        .parse()
        .map_err(Into::into)
}

fn items(values: Vec<String>) -> Result<Vec<StatusItem>, BoxError> {
    values
        .into_iter()
        .map(StatusItem::new)
        .collect::<Result<Vec<_>, _>>()
        .map_err(Into::into)
}

#[derive(Serialize)]
struct Delivery {
    agent: AgentName,
    outcome: String,
}

#[derive(Serialize)]
struct RequestReport {
    request_id: StatusRequestId,
    created_at_ms: u64,
    requested: Vec<AgentName>,
    deliveries: Vec<Delivery>,
}

#[derive(Serialize)]
struct RepliesReport {
    request_id: StatusRequestId,
    created_at_ms: u64,
    requested: Vec<AgentName>,
    replies: Vec<StatusReply>,
    nonresponders: Vec<AgentName>,
}

/// The `who --json` document: every registration as stored, and every operator pause in
/// force, by lane, including lanes with no live binding.
#[derive(Serialize)]
pub(super) struct WhoJson {
    pub(super) registrations: Vec<relay_core::Registration>,
    pub(super) pauses: Vec<relay_work_wire::LanePauseRecord>,
}

/// The `who --json` document. Operator pauses name lanes, not sessions, so a gone lane's
/// pause is listed too; whether one is in force is judged by the relay clock.
#[implements("FR-076-AC-6")]
pub(super) fn who_json(
    relay: &mut relay_core::Relay,
    registrations: Vec<relay_core::Registration>,
) -> Result<WhoJson, BoxError> {
    let now = relay.relay_now_ms()?;
    let pauses = relay
        .lane_pauses(now)?
        .into_iter()
        .map(|(lane, pause)| relay_work_wire::LanePauseRecord::new(lane, pause))
        .collect();
    Ok(WhoJson {
        registrations,
        pauses,
    })
}
