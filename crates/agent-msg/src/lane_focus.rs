// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! `agent-msg focus`: what this lane is on now, as a typed target and an optional summary
//! (FR-057).
//!
//! A target is a ticket id (`SWM-753`), `project:<id|name>`, `initiative:<id|name>`, or
//! `focus:<id|name>` for a named focus of `agent-msg focuses`. Tickets, projects and initiatives
//! are resolved against Linear through the shared ix-board read service; a named focus is
//! resolved against the relay's definitions. Nothing is written until the target resolved.

use std::io::Write;

use clap::Args;
use ix_board::{ScopeSelection, WorkspaceSnapshot};
use ix_trace_rs::implements;
use relay_core::{
    FocusTarget, FocusTargetKind, LaneFocus, Relay, SessionId, TicketId,
    lane_registry::{MAX_FOCUS_TARGET_BYTES, canonical_lane},
};
use serde::Serialize;

use crate::BoxError;

#[derive(Args)]
pub(crate) struct FocusArgs {
    /// What this lane is on now: a ticket id (SWM-753), project:<id|name>,
    /// initiative:<id|name>, or focus:<id|name> for a named focus from `agent-msg focuses`.
    #[arg(
        required_unless_present_any = ["clear", "show"],
        conflicts_with_all = ["clear", "show"]
    )]
    target: Option<String>,
    /// A plain-language summary of the work on the target.
    #[arg(long, requires = "target")]
    summary: Option<String>,
    /// Clear this lane's focus.
    #[arg(long, conflicts_with = "show")]
    clear: bool,
    /// Print a lane's focus instead of setting it.
    #[arg(long)]
    show: bool,
    /// With --show: the lane to read, a full server:workspace:tab address; defaults to this
    /// lane.
    #[arg(long, conflicts_with_all = ["target", "clear"])]
    lane: Option<String>,
    /// With --show: print the record as JSON (`null` when unset).
    #[arg(long, conflicts_with_all = ["target", "clear"])]
    json: bool,
}

/// A target as typed by the caller, before resolution.
#[derive(Debug, PartialEq, Eq)]
struct Selector {
    kind: FocusTargetKind,
    text: String,
}

/// Types a target by its syntax alone: a prefix, or the ticket-id pattern.
#[implements("FR-057-AC-8")]
fn selector(target: &str) -> Result<Selector, String> {
    let prefixed = [
        ("project:", FocusTargetKind::Project),
        ("initiative:", FocusTargetKind::Initiative),
        ("focus:", FocusTargetKind::Named),
    ]
    .into_iter()
    .find_map(|(prefix, kind)| target.strip_prefix(prefix).map(|rest| (kind, rest)));
    let (kind, text) = match prefixed {
        Some((kind, rest)) => (kind, rest.trim()),
        None if target.parse::<TicketId>().is_ok() => (FocusTargetKind::Ticket, target),
        None => {
            return Err(format!(
                "unknown focus target {target:?}: use a ticket id such as SWM-753, \
                 project:<id|name>, initiative:<id|name>, or focus:<id|name>"
            ));
        }
    };
    if text.is_empty() {
        return Err(format!(
            "focus target {target:?} names nothing after its prefix"
        ));
    }
    Ok(Selector {
        kind,
        text: text.to_owned(),
    })
}

/// Tracker text made safe to store as a one-line label, cut to the label bound.
fn label(text: &str) -> Option<String> {
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut line = relay_core::text::sanitise_line(&words);
    if line.len() > MAX_FOCUS_TARGET_BYTES {
        let mut end = MAX_FOCUS_TARGET_BYTES;
        while !line.is_char_boundary(end) {
            end -= 1;
        }
        line.truncate(end);
    }
    (!line.is_empty()).then_some(line)
}

fn unique<T>(kind: &'static str, value: &str, mut found: Vec<T>) -> Result<T, ix_board::Error> {
    if found.len() == 1
        && let Some(only) = found.pop()
    {
        return Ok(only);
    }
    Err(ix_board::Error::ScopeSelection {
        kind,
        identifier: value.to_owned(),
        matches: found.len(),
    })
}

/// Resolves a ticket, project or initiative selector to its stable id and tracker name.
#[implements("FR-057-AC-8")]
fn resolve_tracker(
    selector: &Selector,
    snapshot: &WorkspaceSnapshot,
) -> Result<FocusTarget, ix_board::Error> {
    let value = selector.text.as_str();
    let (id, name) = match selector.kind {
        FocusTargetKind::Ticket => {
            let issue = unique(
                "ticket",
                value,
                snapshot
                    .issues
                    .iter()
                    .filter(|issue| issue.identifier.eq_ignore_ascii_case(value))
                    .collect(),
            )?;
            (issue.identifier.clone(), issue.title.as_str())
        }
        FocusTargetKind::Project => {
            let selected = ix_board::select_scope(
                snapshot,
                &ScopeSelection {
                    projects: vec![value.to_owned()],
                    ..Default::default()
                },
            )?;
            let project = unique(
                "project",
                value,
                snapshot
                    .projects
                    .iter()
                    .filter(|project| selected.project_ids.contains(&project.id))
                    .collect(),
            )?;
            (project.id.0.clone(), project.name.as_str())
        }
        FocusTargetKind::Initiative => {
            let mut matches: Vec<&ix_board::Initiative> = Vec::new();
            for initiative in snapshot.projects.iter().flat_map(|p| &p.initiatives) {
                let named = initiative.id == value
                    || initiative.identifier.eq_ignore_ascii_case(value)
                    || initiative.name.eq_ignore_ascii_case(value);
                if named && !matches.iter().any(|m| m.id == initiative.id) {
                    matches.push(initiative);
                }
            }
            let initiative = unique("initiative", value, matches)?;
            (initiative.id.clone(), initiative.name.as_str())
        }
        FocusTargetKind::Named => unreachable!("named focuses are resolved by the relay"),
    };
    Ok(FocusTarget {
        kind: selector.kind,
        id,
        label: label(name),
    })
}

/// Whether a selector is already the stable id the tracker would resolve it to: a ticket
/// identifier, or a project or initiative UUID. Only such a target may be stored unresolved;
/// a name could not be matched by the monitor later, so it is refused (fail closed).
#[implements("FR-057-AC-11")]
fn stable_by_syntax(selector: &Selector) -> bool {
    match selector.kind {
        FocusTargetKind::Ticket => true,
        FocusTargetKind::Project | FocusTargetKind::Initiative => is_uuid(&selector.text),
        FocusTargetKind::Named => false,
    }
}

/// Whether `text` is a UUID in its hyphenated form, as Linear gives project and initiative ids.
#[implements("FR-057-AC-11")]
fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.char_indices().all(|(at, c)| match at {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// Resolves a tracker selector. A typed server-reserve hold does not block the focus: the
/// target is stored by its syntax, with the selector as id and no label, and the decision is
/// returned so the caller can say so. Every other read failure refuses the focus.
#[implements("FR-057-AC-11")]
fn tracker_target(
    selector: &Selector,
    snapshot: Result<WorkspaceSnapshot, ix_board::Error>,
) -> Result<(FocusTarget, Option<ix_board::quota::QuotaDecision>), ix_board::Error> {
    match snapshot {
        Ok(snapshot) => Ok((resolve_tracker(selector, &snapshot)?, None)),
        Err(ix_board::Error::QuotaAdmissionRefused { decision })
            if decision.state == ix_board::quota::QuotaState::ServerReserveHeld
                && stable_by_syntax(selector) =>
        {
            Ok((
                FocusTarget {
                    kind: selector.kind,
                    id: selector.text.clone(),
                    label: None,
                },
                Some(*decision),
            ))
        }
        Err(error) => Err(error),
    }
}

/// Formats only the timing and ownership evidence actually present in the reserve decision.
#[implements("FR-057-AC-11")]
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
        "target details unrefreshed: server reserve held ({dimensions}); {deadline}; budget consumer attribution unavailable"
    )
}

/// The caller's lane address and native session, from its verified registration.
fn caller_lane(
    relay: &mut Relay,
    settings: &relay_core::config::CoreSettings,
) -> Result<(String, SessionId), BoxError> {
    let identity = crate::derive_or_hint(relay, &settings.machine.value)?
        .ok_or("no verified lead location; run this session in Herdr")?;
    let registration = relay
        .agent(&identity.name)?
        .ok_or("this lane is not registered on the bus")?;
    let lane = registration
        .full_address()
        .ok_or("this lane has no verified server:workspace:tab address")?
        .to_string();
    let session = registration
        .session_id
        .ok_or("this lane's registration has no native session")?;
    Ok((lane, session))
}

/// One line describing a focus, used by `focus --show` and `who --focus`.
pub(crate) fn describe(focus: &LaneFocus) -> String {
    let line = relay_core::text::sanitise_line;
    let mut text = format!("{} {}", focus.target.kind.as_str(), line(&focus.target.id));
    if let Some(label) = &focus.target.label {
        text.push_str(&format!(" ({})", line(label)));
    }
    if let Some(summary) = &focus.summary {
        text.push_str(&format!(": {}", line(summary)));
    }
    text
}

/// The `--show --json` document: the lane and its record, `null` when unset.
#[derive(Serialize)]
struct Shown<'a> {
    lane: &'a str,
    focus: Option<&'a LaneFocus>,
    /// Whether the focus was set by the session registered at the lane now; false when unset.
    current: bool,
}

/// The session registered at `lane` now: the most recently seen registration there.
pub(crate) fn registered_session(
    relay: &mut Relay,
    lane: &str,
) -> Result<Option<SessionId>, BoxError> {
    let registrations = relay.agents()?.into_registrations_reporting(|skipped| {
        eprintln!("agent-msg focus: skipped {skipped}");
    });
    Ok(registrations
        .into_iter()
        .filter(|r| {
            r.full_address()
                .is_some_and(|address| address.to_string().eq_ignore_ascii_case(lane))
        })
        .max_by_key(|r| r.last_seen_ms)
        .and_then(|r| r.session_id))
}

/// The marker a focus set by an earlier session of its lane carries wherever it is shown.
pub(crate) const PREVIOUS_SESSION: &str = "stale (previous session)";

#[implements("FR-057-AC-1")]
pub(crate) fn run(
    args: FocusArgs,
    relay: &mut Relay,
    settings: &relay_core::config::CoreSettings,
    out: &mut impl Write,
) -> Result<(), BoxError> {
    if args.show {
        return show(args, relay, settings, out);
    }
    let (lane, session) = caller_lane(relay, settings)?;
    if args.clear {
        relay.clear_lane_focus(&lane)?;
        writeln!(out, "focus cleared for {lane}")?;
        return Ok(());
    }
    let target = args
        .target
        .ok_or("provide a focus target, --clear or --show")?;
    let selector = selector(&target)?;
    let (target, held) = if selector.kind == FocusTargetKind::Named {
        let resolved = relay.focus_resolve(&selector.text)?;
        let definition = relay.focus_get(&crate::focuses::codec::IxBoardCodec, &resolved.id)?;
        (
            FocusTarget {
                kind: FocusTargetKind::Named,
                id: resolved.id.to_string(),
                label: label(&definition.summary.meta.name),
            },
            None,
        )
    } else {
        tracker_target(&selector, crate::work::source_snapshot())?
    };
    let focus = relay.set_lane_focus(&lane, &session, &target, args.summary.as_deref())?;
    writeln!(out, "focus set for {lane}: {}", describe(&focus))?;
    if let Some(decision) = held.as_ref() {
        writeln!(out, "{}", reserve_notice(decision))?;
    }
    Ok(())
}

/// `focus --show`: one lane's focus, marked when an earlier session of the lane set it.
#[implements("FR-057-AC-9", "FR-057-AC-12")]
fn show(
    args: FocusArgs,
    relay: &mut Relay,
    settings: &relay_core::config::CoreSettings,
    out: &mut impl Write,
) -> Result<(), BoxError> {
    let (lane, session) = match args.lane {
        Some(lane) => {
            let lane = canonical_lane(&lane)?;
            let session = registered_session(relay, &lane)?;
            (lane, session)
        }
        None => {
            let (lane, session) = caller_lane(relay, settings)?;
            (lane, Some(session))
        }
    };
    let focus = relay.lane_focus(&lane)?;
    let current = focus
        .as_ref()
        .is_some_and(|focus| relay_core::focus_is_current(focus, session.as_ref()));
    if args.json {
        crate::json::write_line(
            out,
            &Shown {
                lane: &lane,
                focus: focus.as_ref(),
                current,
            },
        )?;
    } else if let Some(focus) = focus {
        writeln!(
            out,
            "{lane}  {}  set {}  session {}{}",
            describe(&focus),
            crate::clock(focus.set_at_ms),
            focus.session,
            if current {
                String::new()
            } else {
                format!("  {PREVIOUS_SESSION}")
            }
        )?;
    } else {
        writeln!(out, "{lane}  focus unset")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use clap::Parser;
    use ix_board::{Initiative, Issue, Project, WorkspaceSnapshot};
    use ix_trace_rs::trace;
    use relay_core::{FocusTarget, FocusTargetKind};

    use super::{Selector, label, reserve_notice, resolve_tracker, selector, tracker_target};

    fn issue(id: &str, identifier: &str, title: &str) -> Issue {
        serde_json::from_value(serde_json::json!({
            "id": id, "identifier": identifier, "title": title, "description": null,
            "state": "s", "state_name": "Todo", "state_type": "unstarted", "parent_id": null,
            "team_key": "SWM", "assignee_id": null, "assignee_name": null, "project_id": null,
            "project_milestone_id": null, "priority": 0.0, "sort_order": 0.0, "blocked_by": [],
            "created_at": null, "updated_at": null, "attachment_urls": [],
            "attachments_complete": true, "started_at": null, "completed_at": null,
            "pull_requests": []
        }))
        .unwrap_or_else(|error| panic!("issue fixture: {error}"))
    }

    fn project(id: &str, name: &str, initiatives: &[(&str, &str, &str)]) -> Project {
        let initiatives: Vec<Initiative> = initiatives
            .iter()
            .map(|(id, identifier, name)| Initiative {
                id: (*id).into(),
                identifier: (*identifier).into(),
                name: (*name).into(),
            })
            .collect();
        serde_json::from_value(serde_json::json!({
            "id": id, "identifier": null, "name": name, "updated_at": null, "description": "",
            "content": null, "status": "started", "status_name": null,
            "status_category": "started", "priority": 0, "sort_order": 0.0,
            "target_date": null, "team_keys": ["SWM"], "milestones": [],
            "initiatives": initiatives
        }))
        .unwrap_or_else(|error| panic!("project fixture: {error}"))
    }

    fn snapshot() -> WorkspaceSnapshot {
        WorkspaceSnapshot {
            projects: vec![
                project("p-1", "Relay focus", &[("i-1", "I-10", "Unify domains")]),
                project("p-2", "Board", &[("i-1", "I-10", "Unify domains")]),
                project("p-3", "Twin", &[]),
                project("p-4", "Twin", &[]),
            ],
            issues: vec![issue("u-753", "SWM-753", "Operator lane pause")],
            fetched_at: 0,
        }
    }

    fn sel(kind: FocusTargetKind, text: &str) -> Selector {
        Selector {
            kind,
            text: text.into(),
        }
    }

    /// A target is typed by its syntax: ticket ids, three prefixes, nothing else.
    #[trace("FR-057-AC-8")]
    #[test]
    fn a_target_is_typed_by_prefix_or_ticket_id() {
        assert_eq!(
            selector("SWM-753"),
            Ok(sel(FocusTargetKind::Ticket, "SWM-753"))
        );
        assert_eq!(
            selector("project:Relay focus"),
            Ok(sel(FocusTargetKind::Project, "Relay focus"))
        );
        assert_eq!(
            selector("initiative:I-10"),
            Ok(sel(FocusTargetKind::Initiative, "I-10"))
        );
        assert_eq!(
            selector("focus:alpha"),
            Ok(sel(FocusTargetKind::Named, "alpha"))
        );
        for bad in [
            "reviewing credentials",
            "swm-753",
            "project:",
            "focus: ",
            "",
        ] {
            assert!(selector(bad).is_err(), "{bad:?}");
        }
    }

    /// Tickets resolve to their identifier and title; projects and initiatives to their UUID
    /// and name. Unknown and ambiguous selectors are refused.
    #[trace("FR-057-AC-8")]
    #[test]
    fn tracker_targets_resolve_to_stable_ids_and_names() {
        let snapshot = snapshot();
        let ticket = resolve_tracker(&sel(FocusTargetKind::Ticket, "swm-753"), &snapshot);
        assert_eq!(
            ticket.ok(),
            Some(FocusTarget {
                kind: FocusTargetKind::Ticket,
                id: "SWM-753".into(),
                label: Some("Operator lane pause".into()),
            })
        );
        let project = resolve_tracker(&sel(FocusTargetKind::Project, "Relay focus"), &snapshot);
        assert_eq!(
            project.ok().map(|t| (t.id, t.label)),
            Some(("p-1".into(), Some("Relay focus".into())))
        );
        for name in ["I-10", "unify domains", "i-1"] {
            let initiative = resolve_tracker(&sel(FocusTargetKind::Initiative, name), &snapshot);
            assert_eq!(
                initiative.ok().map(|t| (t.id, t.label)),
                Some(("i-1".into(), Some("Unify domains".into()))),
                "{name}"
            );
        }
        for (kind, text) in [
            (FocusTargetKind::Ticket, "SWM-1"),
            (FocusTargetKind::Project, "Missing"),
            (FocusTargetKind::Project, "Twin"),
            (FocusTargetKind::Initiative, "Missing"),
        ] {
            assert!(
                matches!(
                    resolve_tracker(&sel(kind, text), &snapshot),
                    Err(ix_board::Error::ScopeSelection { .. })
                ),
                "{text}"
            );
        }
    }

    /// Labels are one safe line within the bound.
    #[trace("FR-057-AC-1")]
    #[test]
    fn labels_are_single_bounded_lines() {
        assert_eq!(label("  a\nb  ").as_deref(), Some("a b"));
        assert_eq!(label("é".repeat(300).as_str()).map(|l| l.len()), Some(256));
        assert_eq!(label("   "), None);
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

    /// Only the typed server-reserve hold stores the target by its syntax; other holds and
    /// source failures refuse the focus.
    #[trace("FR-057-AC-11")]
    #[test]
    fn a_server_reserve_hold_stores_the_target_by_syntax_only() {
        let ticket = sel(FocusTargetKind::Ticket, "SWM-12");
        let decision = reserve_decision();
        let (target, held) = tracker_target(
            &ticket,
            Err(ix_board::Error::QuotaAdmissionRefused {
                decision: Box::new(decision.clone()),
            }),
        )
        .unwrap_or_else(|error| panic!("reserve hold: {error}"));
        assert_eq!(
            target,
            FocusTarget {
                kind: FocusTargetKind::Ticket,
                id: "SWM-12".into(),
                label: None,
            }
        );
        assert_eq!(held, Some(decision));
        let held_error = || {
            Err(ix_board::Error::QuotaAdmissionRefused {
                decision: Box::new(reserve_decision()),
            })
        };
        let uuid = "0a1b2c3d-4e5f-6a7b-8c9d-0e1f2a3b4c5d";
        for kind in [FocusTargetKind::Project, FocusTargetKind::Initiative] {
            let (target, _) = tracker_target(&sel(kind, uuid), held_error()).unwrap();
            assert_eq!(target.id, uuid);
            for name in [
                "Program",
                "0a1b2c3d-4e5f-6a7b-8c9d-0e1f2a3b4c5",
                "0a1b2c3d_4e5f-6a7b-8c9d-0e1f2a3b4c5d",
            ] {
                assert!(
                    matches!(
                        tracker_target(&sel(kind, name), held_error()),
                        Err(ix_board::Error::QuotaAdmissionRefused { .. })
                    ),
                    "a {kind:?} named {name:?} is refused rather than stored by name"
                );
            }
        }

        for state in [
            ix_board::quota::QuotaState::LocalWindowHeld,
            ix_board::quota::QuotaState::ServerBackoff,
        ] {
            let mut other = reserve_decision();
            other.state = state;
            other.blockers[0].state = state;
            let refused = tracker_target(
                &ticket,
                Err(ix_board::Error::QuotaAdmissionRefused {
                    decision: Box::new(other),
                }),
            );
            assert!(matches!(
                refused,
                Err(ix_board::Error::QuotaAdmissionRefused { .. })
            ));
        }
        let refused = tracker_target(
            &ticket,
            Err(ix_board::Error::GraphQl {
                messages: "unavailable".into(),
            }),
        );
        assert!(matches!(refused, Err(ix_board::Error::GraphQl { .. })));
    }

    /// The notice uses the blocker deadline and does not invent budget-consumer identity.
    #[trace("FR-057-AC-11")]
    #[test]
    fn reserve_notice_reports_readable_release_evidence_and_unknown_attribution() {
        let notice = reserve_notice(&reserve_decision());
        assert!(
            notice.contains("server reserve held (requests)"),
            "{notice}"
        );
        assert!(notice.contains("reevaluate around "), "{notice}");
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

    /// One focus command: set, clear and show; the free-text form is gone.
    #[trace("FR-057-AC-10")]
    #[test]
    fn focus_takes_a_target_clear_or_show() {
        let parse = |args: &[&str]| crate::Cli::try_parse_from(args);
        assert!(parse(&["agent-msg", "focus", "SWM-753", "--summary", "pausing"]).is_ok());
        assert!(parse(&["agent-msg", "focus", "--clear"]).is_ok());
        assert!(parse(&["agent-msg", "focus", "--show", "--lane", "h:w:t", "--json"]).is_ok());
        assert!(parse(&["agent-msg", "focus"]).is_err());
        assert!(parse(&["agent-msg", "focus", "SWM-753", "--clear"]).is_err());
        assert!(parse(&["agent-msg", "focus", "--summary", "x"]).is_err());
        assert!(parse(&["agent-msg", "focus", "--lane", "h:w:t"]).is_err());
    }
}
