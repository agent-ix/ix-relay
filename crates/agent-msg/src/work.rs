// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Explicit session work reporting CLI; no message delivery or tracker writes.

use crate::BoxError;
use clap::{Args, Subcommand};
use ix_board::{
    Clock, LinearGraphQlSource, ReadPolicy, ReadService, ScopeSelection, WorkspaceSnapshot,
    WorkspaceSource,
};
use ix_trace_rs::implements;
use relay_core::{
    Relay, SessionId, TicketId,
    work::{AgentWork, FocusTicketFreshness, WorkFocus, WorkScope, WorkStatus},
};
use relay_ops::work::{resolve_work_scope, resolve_work_target};
use std::{io::Write, time::Duration};

#[derive(Args)]
pub(crate) struct WorkArgs {
    /// Target lead's Herdr address; omitted means the calling pane.
    #[arg(long)]
    lead: Option<String>,
    /// Expected native session ID; refuse a different occupant.
    #[arg(long)]
    session: Option<SessionId>,
    #[command(subcommand)]
    command: WorkCommand,
}

#[derive(Subcommand)]
enum WorkCommand {
    /// Set whole-team scope or resolve narrower selectors against Linear.
    Scope {
        /// Clear narrower selectors and monitor the lead's whole team.
        #[arg(long, conflicts_with_all = ["initiatives", "projects", "tickets"], required_unless_present_any = ["initiatives", "projects", "tickets"])]
        all_team: bool,
        /// Initiative UUID or exact name; repeatable.
        #[arg(long = "initiative")]
        initiatives: Vec<String>,
        /// Project UUID, identifier or exact name; repeatable.
        #[arg(long = "project")]
        projects: Vec<String>,
        /// Ticket UUID or identifier, including descendants; repeatable.
        #[arg(long = "ticket")]
        tickets: Vec<String>,
    },
    /// Report the lead's current focus and optionally related tickets.
    Focus {
        /// Short plain-language action.
        summary: String,
        /// Ticket identifier; repeatable.
        #[arg(long = "ticket")]
        tickets: Vec<TicketId>,
    },
    /// Report one agent's assignment or completion without marking a ticket done.
    Agent {
        /// Native agent ID, or stable assignment ID for a pane worker.
        id: String,
        /// Display name; defaults to the assignment ID.
        #[arg(long)]
        name: Option<String>,
        /// Ticket identifier.
        #[arg(long)]
        ticket: TicketId,
        /// Role such as coder, reviewer or researcher.
        #[arg(long)]
        role: String,
        /// Reported status: running, waiting, done, failed or canceled.
        #[arg(long, value_parser = parse_status)]
        status: WorkStatus,
        /// Herdr address for a separate pane worker; captures its native session.
        #[arg(long)]
        worker: Option<String>,
    },
    /// Remove a finished assignment from this session's bounded report.
    Remove {
        /// Agent assignment ID to remove.
        id: String,
    },
    /// Print the current session-qualified report as structured JSON.
    Show,
    /// Print verified current scope/assignments without private focus text.
    Snapshot,
    /// Read bounded transition history as JSON, without resolving a caller pane.
    Events {
        /// Exclusive Redis stream cursor from the previous page.
        #[arg(long, default_value = "0-0")]
        after: String,
        /// Maximum transitions in this page (1..1000).
        #[arg(long, default_value_t = 500)]
        limit: usize,
    },
    /// Explicitly pause expected activity for the bound scope.
    Pause,
    /// Remove the explicit pause; actual execution still requires observation.
    Resume,
}

fn parse_status(value: &str) -> Result<WorkStatus, String> {
    serde_json::from_value(serde_json::Value::String(value.to_owned()))
        .map_err(|error| error.to_string())
}

/// Oldest source snapshot scope resolution and ticket verification accept, measured from when
/// its source read began.
const SNAPSHOT_MAX_AGE: Duration = Duration::from_secs(300);

/// Bound on the whole read, from the moment the credentials are ready.
const READ_DEADLINE: Duration = Duration::from_secs(120);

fn source_snapshot() -> Result<WorkspaceSnapshot, ix_board::Error> {
    // The credentials are resolved before the deadline starts: obtaining them can wait for
    // the user's keychain.
    let source = LinearGraphQlSource::from_env()?;
    let mut service = ReadService::open_default(source)?;
    Ok(fresh_snapshot(&mut service)?)
}

/// A snapshot read within [`READ_DEADLINE`] that is at most [`SNAPSHOT_MAX_AGE`] old. When
/// that cannot be established, because the refresh failed or the deadline passed, the error is
/// returned and no older snapshot stands in: a scope or ticket is never written against
/// evidence of unknown age.
fn fresh_snapshot<S: WorkspaceSource, C: Clock>(
    service: &mut ReadService<S, C>,
) -> Result<WorkspaceSnapshot, ix_board::Error> {
    service.workspace_snapshot_bounded(&ReadPolicy {
        max_age: SNAPSHOT_MAX_AGE,
        deadline: READ_DEADLINE,
    })
}

fn verify_tickets(tickets: &[TicketId]) -> Result<(), BoxError> {
    if tickets.is_empty() {
        return Ok(());
    }
    ix_board::select_scope(
        &source_snapshot()?,
        &ScopeSelection {
            tickets: tickets.iter().map(|t| t.as_str().to_owned()).collect(),
            ..Default::default()
        },
    )?;
    Ok(())
}

/// A server-reserve refusal blocks tracker verification, but it does not invalidate the lead's
/// locally known focus. Other read failures retain the existing fail-closed behavior.
#[implements("FR-048-AC-11")]
fn focus_ticket_freshness(
    tickets: &[TicketId],
    snapshot: Result<WorkspaceSnapshot, ix_board::Error>,
) -> Result<(FocusTicketFreshness, Option<ix_board::quota::QuotaDecision>), ix_board::Error> {
    if tickets.is_empty() {
        return Ok((FocusTicketFreshness::NotRequested, None));
    }
    match snapshot {
        Ok(snapshot) => {
            ix_board::select_scope(
                &snapshot,
                &ScopeSelection {
                    tickets: tickets
                        .iter()
                        .map(|ticket| ticket.as_str().to_owned())
                        .collect(),
                    ..Default::default()
                },
            )?;
            Ok((FocusTicketFreshness::Verified, None))
        }
        Err(ix_board::Error::QuotaAdmissionRefused { decision })
            if decision.state == ix_board::quota::QuotaState::ServerReserveHeld =>
        {
            Ok((FocusTicketFreshness::Unrefreshed, Some(*decision)))
        }
        Err(error) => Err(error),
    }
}

/// Formats only the timing and ownership evidence actually present in the reserve decision.
#[implements("FR-048-AC-11")]
fn reserve_notice(decision: &ix_board::quota::QuotaDecision) -> String {
    let held: Vec<_> = decision
        .blockers
        .iter()
        .filter(|blocker| blocker.state == ix_board::quota::QuotaState::ServerReserveHeld)
        .collect();
    let dimensions = held
        .iter()
        .filter_map(|blocker| blocker.dimension)
        .map(|dimension| match dimension {
            ix_board::quota::QuotaDimension::Requests => "requests",
            ix_board::quota::QuotaDimension::Complexity => "complexity units",
            ix_board::quota::QuotaDimension::EndpointRequests => "endpoint requests",
        })
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let dimensions = if dimensions.is_empty() {
        "budget dimension unknown".to_owned()
    } else {
        dimensions.join(", ")
    };
    let deadline = held.iter().filter_map(|blocker| blocker.deadline).min();
    let deadline = deadline
        .map(relay_ops::clock)
        .filter(|time| time != "?")
        .map_or_else(
            || "reevaluation time unknown".to_owned(),
            |time| format!("reevaluate around {time} local"),
        );
    format!(
        "ticket details unrefreshed: server reserve held ({dimensions}); {deadline}; budget consumer attribution unavailable"
    )
}

#[implements("FR-048-AC-11")]
pub(crate) fn run(
    args: WorkArgs,
    relay: &mut Relay,
    settings: &relay_core::config::CoreSettings,
    out: &mut impl Write,
) -> Result<(), BoxError> {
    if let WorkCommand::Events { after, limit } = &args.command {
        crate::json::write_line(out, &relay.work_events(after, *limit)?)?;
        return Ok(());
    }
    let runner = herdr_cli::RealProcessRunner;
    let observation = resolve_work_target(&runner, args.lead.as_deref(), &settings.machine.value)?;
    let binding = observation.binding;
    if args.session.is_some_and(|id| id != binding.session) {
        return Err(relay_ops::OpsError::WorkSessionReplaced.into());
    }
    let now = crate::now_ms();
    match args.command {
        WorkCommand::Scope {
            all_team,
            initiatives,
            projects,
            tickets,
        } => {
            let scope = if all_team {
                WorkScope {
                    reported_at_ms: now,
                    ..Default::default()
                }
            } else {
                resolve_work_scope(
                    &source_snapshot()?,
                    &ScopeSelection {
                        initiatives,
                        projects,
                        tickets,
                        ..Default::default()
                    },
                    now,
                )?
            };
            relay.report_work_scope(&binding, &scope)?;
        }
        WorkCommand::Focus { summary, tickets } => {
            let (ticket_freshness, reserve_decision) = if tickets.is_empty() {
                (FocusTicketFreshness::NotRequested, None)
            } else {
                focus_ticket_freshness(&tickets, source_snapshot())?
            };
            relay.report_work_focus(
                &binding,
                &WorkFocus {
                    summary,
                    tickets,
                    ticket_freshness,
                    reported_at_ms: now,
                },
            )?;
            if let Some(decision) = reserve_decision.as_ref() {
                writeln!(out, "{}", reserve_notice(decision))?;
            }
        }
        WorkCommand::Agent {
            id,
            name,
            ticket,
            role,
            status,
            worker,
        } => {
            verify_tickets(std::slice::from_ref(&ticket))?;
            let worker = worker
                .as_deref()
                .map(|target| resolve_work_target(&runner, Some(target), &settings.machine.value))
                .transpose()?;
            if worker
                .as_ref()
                .is_some_and(|w| w.binding.machine != binding.machine)
            {
                return Err(relay_ops::OpsError::WorkWorkerMachine.into());
            }
            let agent = AgentWork {
                name: name.unwrap_or_else(|| id.clone()),
                agent_id: id,
                ticket,
                role,
                status,
                pane: worker.as_ref().map(|w| w.binding.pane.clone()),
                session: worker.map(|w| w.binding.session),
                reported_at_ms: now,
            };
            relay.report_work_agent(&binding, &agent)?;
        }
        WorkCommand::Remove { id } => relay.remove_work_agent(&binding, &id)?,
        WorkCommand::Pause => relay.report_work_activity(&binding, true)?,
        WorkCommand::Resume => relay.report_work_activity(&binding, false)?,
        WorkCommand::Events { .. } => unreachable!("history returned before binding"),
        WorkCommand::Snapshot => {
            crate::json::write_line(out, &relay.work_snapshot(&binding, crate::now_ms())?)?;
            return Ok(());
        }
        WorkCommand::Show => {
            crate::json::write_line(out, &relay.work_report(&binding)?)?;
            return Ok(());
        }
    }
    writeln!(
        out,
        "reported for {} ({})",
        binding.address, binding.session
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering},
    };

    use clap::Parser;
    use ix_board::{Clock, Deadline, Error, ReadService, WorkspaceSnapshot, WorkspaceSource};
    use ix_trace_rs::trace;

    use super::{
        READ_DEADLINE, SNAPSHOT_MAX_AGE, focus_ticket_freshness, fresh_snapshot, reserve_notice,
    };
    use relay_core::work::FocusTicketFreshness;

    const START: i64 = 1_800_000_000;

    /// A wall clock that moves only when a test says so.
    #[derive(Clone)]
    struct EpochClock(Arc<AtomicI64>);

    impl Clock for EpochClock {
        fn now_epoch_seconds(&self) -> i64 {
            self.0.load(Ordering::SeqCst)
        }
    }

    /// A workspace source that honors the bounded read, counts its reads and can be down.
    struct BoundedSource {
        down: Arc<AtomicBool>,
        reads: Arc<AtomicUsize>,
    }

    impl WorkspaceSource for BoundedSource {
        fn fetch_workspace(&self) -> Result<WorkspaceSnapshot, Error> {
            Err(Error::BoundUnsupported)
        }

        fn supports_bounded_read(&self) -> bool {
            true
        }

        fn fetch_workspace_bounded(
            &self,
            _deadline: &Deadline<'_>,
        ) -> Result<WorkspaceSnapshot, Error> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            if self.down.load(Ordering::SeqCst) {
                Err(Error::GraphQl {
                    messages: "down".into(),
                })
            } else {
                Ok(WorkspaceSnapshot::default())
            }
        }
    }

    /// A real read service over a private cache, already holding one snapshot read at START.
    struct Seeded {
        _directory: tempfile::TempDir,
        service: ReadService<BoundedSource, EpochClock>,
        clock: EpochClock,
        down: Arc<AtomicBool>,
        reads: Arc<AtomicUsize>,
    }

    impl Seeded {
        fn new() -> Self {
            let directory = tempfile::tempdir().unwrap();
            let clock = EpochClock(Arc::new(AtomicI64::new(START)));
            let down = Arc::new(AtomicBool::new(false));
            let reads = Arc::new(AtomicUsize::new(0));
            let source = BoundedSource {
                down: Arc::clone(&down),
                reads: Arc::clone(&reads),
            };
            let mut service = ReadService::with_clock(
                source,
                &directory.path().join("cache.sqlite3"),
                clock.clone(),
            )
            .unwrap();
            fresh_snapshot(&mut service).expect("the seeding read succeeds");
            assert_eq!(reads.load(Ordering::SeqCst), 1);
            Self {
                _directory: directory,
                service,
                clock,
                down,
                reads,
            }
        }

        fn pass(&self, seconds: i64) {
            self.clock.0.fetch_add(seconds, Ordering::SeqCst);
        }

        fn reads(&self) -> usize {
            self.reads.load(Ordering::SeqCst)
        }
    }

    /// The contract is five minutes of age and a 120-second read, whatever the code derives.
    /// A snapshot read four minutes ago is inside the bound and is used without another
    /// source read, even while the source is down.
    #[trace("FR-048-AC-3")]
    #[test]
    fn work_accepts_a_snapshot_read_within_five_minutes_without_a_refresh() {
        assert_eq!(SNAPSHOT_MAX_AGE, std::time::Duration::from_secs(300));
        assert_eq!(READ_DEADLINE, std::time::Duration::from_secs(120));
        let mut seeded = Seeded::new();
        seeded.pass(240);
        seeded.down.store(true, Ordering::SeqCst);
        fresh_snapshot(&mut seeded.service).expect("a fresh cache entry is accepted");
        assert_eq!(seeded.reads(), 1, "no refresh was needed");
    }

    /// Past five minutes the snapshot must be refreshed. When that refresh fails the error is
    /// returned and the retained snapshot is not used, so `work scope`, `work focus` and
    /// `work agent` stop before they resolve a scope or verify a ticket and write no report.
    #[trace("FR-048-AC-3")]
    #[test]
    fn work_fails_closed_when_a_snapshot_older_than_five_minutes_cannot_be_refreshed() {
        let mut seeded = Seeded::new();
        seeded.pass(301);
        seeded.down.store(true, Ordering::SeqCst);
        let refused = fresh_snapshot(&mut seeded.service).expect_err("no stale stand-in");
        assert!(matches!(refused, Error::GraphQl { .. }), "{refused}");
        assert_eq!(seeded.reads(), 2, "a refresh was attempted once");

        seeded.down.store(false, Ordering::SeqCst);
        fresh_snapshot(&mut seeded.service).expect("a healthy source refreshes it");
        assert_eq!(seeded.reads(), 3);
    }

    fn reserve_decision() -> ix_board::quota::QuotaDecision {
        use ix_board::quota::{QuotaBlocker, QuotaDecision, QuotaDimension, QuotaState};

        QuotaDecision {
            state: QuotaState::ServerReserveHeld,
            blockers: vec![QuotaBlocker {
                state: QuotaState::ServerReserveHeld,
                dimension: Some(QuotaDimension::Requests),
                deadline: Some(1_800_000_060_000),
                capacity: Some(100),
                reserve: Some(10),
                estimated_charge: Some(1),
                local_usage: Some(0),
                outstanding_charge: Some(1),
                effective_remaining: Some(9),
                observation_id: Some(7),
                observed_at: Some(1_800_000_000_000),
                paired_reset: true,
            }],
            evidence: vec![],
            evaluated_at: 1_800_000_000_000,
            next_reevaluation_at: Some(1_800_000_060_000),
            estimated_complexity: 1,
            endpoint: "graphql".into(),
            legacy_pending_reservations: 0,
            local_generation: 1,
            local_window_reset_at: 1_800_000_060_000,
        }
    }

    /// The typed server-reserve state permits only the local focus report; other holds remain
    /// errors and the ticket details retain an explicit unrefreshed state.
    #[trace("FR-048-AC-11")]
    #[test]
    fn focus_ticket_verification_falls_back_only_for_server_reserve_holds() {
        let ticket = "SWM-12".parse().unwrap();
        let decision = reserve_decision();
        let (freshness, held) = focus_ticket_freshness(
            std::slice::from_ref(&ticket),
            Err(ix_board::Error::QuotaAdmissionRefused {
                decision: Box::new(decision.clone()),
            }),
        )
        .unwrap();
        assert_eq!(freshness, FocusTicketFreshness::Unrefreshed);
        assert_eq!(held, Some(decision));

        let mut other = reserve_decision();
        other.state = ix_board::quota::QuotaState::LocalWindowHeld;
        other.blockers[0].state = ix_board::quota::QuotaState::LocalWindowHeld;
        let refused = focus_ticket_freshness(
            std::slice::from_ref(&ticket),
            Err(ix_board::Error::QuotaAdmissionRefused {
                decision: Box::new(other),
            }),
        )
        .expect_err("local allocation remains protected");
        assert!(matches!(
            refused,
            ix_board::Error::QuotaAdmissionRefused { .. }
        ));

        let mut rate_limited = reserve_decision();
        rate_limited.state = ix_board::quota::QuotaState::ServerBackoff;
        rate_limited.blockers[0].state = ix_board::quota::QuotaState::ServerBackoff;
        let refused = focus_ticket_freshness(
            std::slice::from_ref(&ticket),
            Err(ix_board::Error::QuotaAdmissionRefused {
                decision: Box::new(rate_limited),
            }),
        )
        .expect_err("server backoff remains protected");
        assert!(matches!(
            refused,
            ix_board::Error::QuotaAdmissionRefused { .. }
        ));

        let refused = focus_ticket_freshness(
            std::slice::from_ref(&ticket),
            Err(ix_board::Error::GraphQl {
                messages: "unavailable".into(),
            }),
        )
        .expect_err("source failures remain protected");
        assert!(matches!(refused, ix_board::Error::GraphQl { .. }));
    }

    /// The notice uses the blocker deadline and does not invent budget-consumer identity.
    #[trace("FR-048-AC-11")]
    #[test]
    fn reserve_notice_reports_readable_release_evidence_and_unknown_attribution() {
        let notice = reserve_notice(&reserve_decision());
        assert!(
            notice.contains("server reserve held (requests)"),
            "{notice}"
        );
        assert!(notice.contains("reevaluate around "), "{notice}");
        assert!(notice.contains("local"), "{notice}");
        assert!(
            notice.contains("budget consumer attribution unavailable"),
            "{notice}"
        );

        let mut unknown = reserve_decision();
        unknown.blockers[0].deadline = None;
        unknown.blockers[0].dimension = None;
        let notice = reserve_notice(&unknown);
        assert!(notice.contains("budget dimension unknown"), "{notice}");
        assert!(notice.contains("reevaluation time unknown"), "{notice}");
    }

    /// Older Redis report shapes omit freshness evidence and must not imply verification.
    #[trace("FR-048-AC-11")]
    #[test]
    fn legacy_focus_report_freshness_decodes_as_unknown() {
        let focus: super::WorkFocus = serde_json::from_value(serde_json::json!({
            "summary": "Review credentials",
            "tickets": ["SWM-12"],
            "reported_at_ms": 100
        }))
        .unwrap();
        assert_eq!(focus.ticket_freshness, FocusTicketFreshness::Unknown);
    }

    /// Trace: FR-048-AC-9
    #[test]
    fn whole_team_scope_requires_an_explicit_exclusive_choice() {
        assert!(crate::Cli::try_parse_from(["agent-msg", "work", "scope"]).is_err());
        assert!(
            crate::Cli::try_parse_from([
                "agent-msg",
                "work",
                "scope",
                "--all-team",
                "--project",
                "p"
            ])
            .is_err()
        );
        let parsed =
            crate::Cli::try_parse_from(["agent-msg", "work", "scope", "--all-team"]).unwrap();
        assert!(matches!(
            parsed.cmd,
            crate::Cmd::Work(super::WorkArgs {
                command: super::WorkCommand::Scope { all_team: true, .. },
                ..
            })
        ));
    }
}
