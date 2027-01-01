// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Explicit session work reporting and fenced continuation requests.

use crate::BoxError;
use clap::{Args, Subcommand};
use ix_board::{
    Clock, LinearGraphQlSource, ReadPolicy, ReadService, ScopeSelection, WorkspaceSnapshot,
    WorkspaceSource,
};
use ix_trace_rs::implements;
use relay_core::{
    LanePause, LaneWriter, PauseEnd, Relay, SessionId, TicketId,
    work::{AgentWork, WorkStatus},
};
use relay_ops::work::{resolve_work_snapshot_target, resolve_work_target};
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
    /// Print verified current assignments, the lane scope and the pause (snapshot version 3).
    Snapshot,
    /// Check or atomically claim a versioned ix-board continuation from JSON stdin.
    Recover,
    /// Read bounded transition history as JSON, without resolving a caller pane.
    Events {
        /// Exclusive Redis stream cursor from the previous page.
        #[arg(long, default_value = "0-0")]
        after: String,
        /// Maximum transitions in this page (1..1000).
        #[arg(long, default_value_t = 500)]
        limit: usize,
    },
    /// Pause expected activity: this session's own pause, or with `--lane` an operator pause
    /// of another lane.
    Pause {
        /// Lane to pause, a full server:workspace:tab address; needs --until and --reason.
        #[arg(long, requires_all = ["until", "reason"])]
        lane: Option<String>,
        /// When the operator pause ends: an RFC 3339 time or a duration such as 6h or 3d, at
        /// most 14 days away. The pause then ends on its own.
        #[arg(long, requires = "lane")]
        until: Option<String>,
        /// Why the lane is paused.
        #[arg(long, requires = "lane")]
        reason: Option<String>,
    },
    /// End a pause: this session's own, or with `--lane` an operator pause of that lane.
    /// Actual execution still requires observation.
    Resume {
        /// Lane whose operator pause ends now, a full server:workspace:tab address.
        #[arg(long)]
        lane: Option<String>,
    },
}

fn parse_status(value: &str) -> Result<WorkStatus, String> {
    serde_json::from_value(serde_json::Value::String(value.to_owned()))
        .map_err(|error| error.to_string())
}

/// Oldest source snapshot target resolution and ticket verification accept, measured from when
/// its source read began.
const SNAPSHOT_MAX_AGE: Duration = Duration::from_secs(300);

/// Bound on the whole read, from the moment the credentials are ready.
const READ_DEADLINE: Duration = Duration::from_secs(120);

/// A fresh tracker snapshot for verifying a ticket.
pub(crate) fn source_snapshot() -> Result<WorkspaceSnapshot, ix_board::Error> {
    // The credentials are resolved before the deadline starts: obtaining them can wait for
    // the user's keychain.
    let source = LinearGraphQlSource::from_env()?;
    let mut service = ReadService::open_default(source)?;
    fresh_snapshot(&mut service)
}

/// A snapshot read within [`READ_DEADLINE`] that is at most [`SNAPSHOT_MAX_AGE`] old. When
/// that cannot be established, because the refresh failed or the deadline passed, the error is
/// returned and no older snapshot stands in: a target or ticket is never written against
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

/// The end of an operator pause: an RFC 3339 time, or a duration such as `6h` or `3d`
/// counted by the relay from the time of the write.
#[implements("FR-076-AC-2")]
fn parse_until(text: &str) -> Result<PauseEnd, String> {
    if let Ok(at) = text.parse::<jiff::Timestamp>() {
        return Ok(PauseEnd::At(at.as_millisecond()));
    }
    let span = text.parse::<crate::Since>().map_err(|_| {
        format!("--until {text:?}: expected an RFC 3339 time or a duration such as 6h or 3d")
    })?;
    i64::try_from(span.0.as_millis())
        .map(PauseEnd::After)
        .map_err(|_| format!("--until {text:?}: too far away"))
}

/// The caller as the writer of an operator pause: its own lane when its session is a
/// registered lead with a verified place, so that the library can refuse a pause of it.
fn operator<R: herdr_cli::ProcessRunner>(
    relay: &mut Relay,
    settings: &relay_core::config::CoreSettings,
    source: &crate::identity::CallerSource<R>,
) -> Result<LaneWriter, BoxError> {
    let machine = &settings.machine.value;
    let caller = match crate::derive_or_hint(relay, machine, source)? {
        Some(id) => relay
            .agents()?
            .registrations
            .into_iter()
            .find(|r| r.name == id.name)
            .and_then(|r| r.verified_place().map(|p| p.address(&r.machine))),
        None => None,
    };
    Ok(LaneWriter::new(machine, caller))
}

/// Operator pause and resume of another lane: no Herdr binding, since the lane may be gone.
/// The own-lane and clock checks are the relay library's.
#[implements("FR-076-AC-1")]
fn operator_pause<R: herdr_cli::ProcessRunner>(
    command: WorkCommand,
    relay: &mut Relay,
    settings: &relay_core::config::CoreSettings,
    out: &mut impl Write,
    source: &crate::identity::CallerSource<R>,
) -> Result<(), BoxError> {
    let writer = operator(relay, settings, source)?;
    match command {
        WorkCommand::Pause {
            lane: Some(lane),
            until: Some(until),
            reason,
        } => {
            let end = parse_until(&until)?;
            let pause =
                relay.pause_lane(&writer, &lane, end, reason.as_deref().unwrap_or_default())?;
            let lane = relay_core::lane_registry::canonical_lane(&lane)?;
            writeln!(
                out,
                "paused {lane} until {}",
                relay_ops::clock(pause.until_ms.unwrap_or(pause.at_ms))
            )?;
        }
        WorkCommand::Resume { lane: Some(lane) } => {
            let ended = relay.resume_lane(&lane)?;
            let lane = relay_core::lane_registry::canonical_lane(&lane)?;
            if ended {
                writeln!(out, "resumed {lane}")?;
            } else {
                writeln!(out, "{lane} had no operator pause")?;
            }
        }
        _ => return Err("an operator pause needs --lane, --until and --reason".into()),
    }
    Ok(())
}

// Herdr leaves Codex at "done" after a normal turn. The relay still requires
// closed-turn activity for the same session before accepting a wake.
#[implements("FR-078-AC-1")]
fn recovery_idle(kind: &str, status: &str) -> bool {
    status == "idle" || (kind == "codex" && status == "done")
}

#[implements("FR-078-AC-1")]
pub(crate) fn run<R: herdr_cli::ProcessRunner>(
    args: WorkArgs,
    relay: &mut Relay,
    settings: &relay_core::config::CoreSettings,
    out: &mut impl Write,
    source: &crate::identity::CallerSource<R>,
) -> Result<(), BoxError> {
    if matches!(args.command, WorkCommand::Recover) {
        use std::io::Read;
        if args.lead.is_some() || args.session.is_some() {
            return Err("recover accepts only its JSON request".into());
        }
        let mut bytes = Vec::new();
        std::io::stdin().take(65_537).read_to_end(&mut bytes)?;
        if bytes.len() > 65_536 {
            return Err("recovery request too large".into());
        }
        let request: relay_core::RecoveryRequest = serde_json::from_slice(&bytes)?;
        let target =
            (request.mode != relay_core::RecoveryMode::Claim).then_some(request.lane.as_str());
        let observation = resolve_work_target(
            &herdr_cli::RealProcessRunner,
            target,
            &settings.machine.value,
        )?;
        let idle = recovery_idle(&observation.binding.kind, &observation.status);
        let outcome = relay.recover_work(&request, &observation.binding, idle)?;
        let spent = if outcome == relay_core::RecoveryOutcome::Duplicate {
            relay.recovery_spent(&request.lane)?
        } else {
            vec![]
        };
        crate::json::write_line(
            out,
            &serde_json::json!({"version":1,"outcome":outcome,"spent":spent}),
        )?;
        return Ok(());
    }
    if let WorkCommand::Events { after, limit } = &args.command {
        crate::json::write_line(out, &relay.work_events(after, *limit)?)?;
        return Ok(());
    }
    if let WorkCommand::Pause { lane: Some(_), .. } | WorkCommand::Resume { lane: Some(_) } =
        &args.command
    {
        if args.lead.is_some() || args.session.is_some() {
            return Err(
                "--lane names the lane to pause; it does not take --lead or --session".into(),
            );
        }
        return operator_pause(args.command, relay, settings, out, source);
    }
    let runner = herdr_cli::RealProcessRunner;
    let observation = if matches!(args.command, WorkCommand::Snapshot) {
        resolve_work_snapshot_target(&runner, args.lead.as_deref(), &settings.machine.value)?
    } else {
        resolve_work_target(&runner, args.lead.as_deref(), &settings.machine.value)?
    };
    let binding = observation.binding;
    if args.session.is_some_and(|id| id != binding.session) {
        return Err(relay_ops::OpsError::WorkSessionReplaced.into());
    }
    if let Some(proof) = observation.declared_resume
        && !relay.retains_codex_resume_registration(&binding, &proof.program)?
    {
        return Err(relay_ops::OpsError::WorkSessionUnavailable.into());
    }
    let now = crate::now_ms();
    match args.command {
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
        WorkCommand::Pause { .. } => {
            let pause = LanePause {
                until_ms: None,
                reason: None,
                by: binding.address.clone(),
                at_ms: relay.relay_now_ms()?,
            };
            relay.report_work_activity(&binding, Some(&pause))?;
        }
        WorkCommand::Resume { .. } => relay.report_work_activity(&binding, None)?,
        WorkCommand::Events { .. } | WorkCommand::Recover => unreachable!("handled before binding"),
        WorkCommand::Snapshot => {
            crate::json::write_line(out, &{
                let observed_at_ms = relay.relay_now_ms()?;
                relay.work_snapshot(&binding, observed_at_ms)?
            })?;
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

    use super::{READ_DEADLINE, SNAPSHOT_MAX_AGE, fresh_snapshot};

    #[trace("FR-078-AC-1")]
    #[test]
    fn recovery_accepts_done_only_for_codex() {
        assert!(super::recovery_idle("codex", "done"));
        assert!(!super::recovery_idle("claude", "done"));
        for kind in ["codex", "claude"] {
            assert!(super::recovery_idle(kind, "idle"));
            for status in ["working", "blocked", "unknown", ""] {
                assert!(!super::recovery_idle(kind, status));
            }
        }
    }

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
    /// returned and the retained snapshot is not used, so `work agent` stops before it
    /// verifies a ticket and writes no report.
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

    /// A duration counts from now; an RFC 3339 time is taken as given; anything else is
    /// refused.
    #[trace("FR-076-AC-2")]
    #[test]
    fn pause_until_reads_a_time_or_a_duration() {
        use relay_core::PauseEnd;
        assert_eq!(super::parse_until("6h"), Ok(PauseEnd::After(6 * 3_600_000)));
        assert_eq!(
            super::parse_until("2027-01-01T00:00:00Z"),
            Ok(PauseEnd::At(1_798_761_600_000))
        );
        assert_eq!(PauseEnd::After(5).at(10), 15);
        for bad in ["", "soon", "1w", "2027-13-01T00:00:00Z"] {
            assert!(super::parse_until(bad).is_err(), "{bad:?}");
        }
    }

    /// An operator pause names its lane with an end and a reason; self-pause takes none.
    #[trace("FR-076-AC-1")]
    #[test]
    fn operator_pause_needs_lane_until_and_reason_together() {
        let parse = |args: &[&str]| crate::Cli::try_parse_from(args);
        assert!(parse(&["agent-msg", "work", "pause"]).is_ok());
        assert!(
            parse(&[
                "agent-msg",
                "work",
                "pause",
                "--lane",
                "h:w:t",
                "--until",
                "6h",
                "--reason",
                "quota"
            ])
            .is_ok()
        );
        assert!(
            parse(&[
                "agent-msg",
                "work",
                "pause",
                "--lane",
                "h:w:t",
                "--until",
                "6h"
            ])
            .is_err()
        );
        assert!(
            parse(&[
                "agent-msg",
                "work",
                "pause",
                "--lane",
                "h:w:t",
                "--reason",
                "x"
            ])
            .is_err()
        );
        assert!(parse(&["agent-msg", "work", "pause", "--until", "6h"]).is_err());
        assert!(parse(&["agent-msg", "work", "resume", "--lane", "h:w:t"]).is_ok());
        assert!(parse(&["agent-msg", "work", "resume"]).is_ok());
    }

    /// agent-msg only reads scopes: `ix-board scope set` is the one writer, and the focus and
    /// assignment-list commands are gone.
    #[trace("FR-057-AC-9")]
    #[test]
    fn agent_msg_has_no_scope_writer_or_focus_command() {
        for args in [
            &["agent-msg", "scope", "set", "SWM-1"][..],
            &["agent-msg", "focus", "SWM-1"][..],
            &["agent-msg", "focuses", "list"][..],
            &["agent-msg", "assign", "show"][..],
            &["agent-msg", "who", "--focus"][..],
            &["agent-msg", "work", "scope", "--all-team"][..],
            &["agent-msg", "work", "focus", "Reviewing"][..],
        ] {
            assert!(crate::Cli::try_parse_from(args).is_err(), "{args:?}");
        }
    }
}
