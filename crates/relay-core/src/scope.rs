// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! The lane scope record (FR-057): the work one lane covers, as initiative, project and
//! ticket refs plus an optional description.
//!
//! The refs arrive already resolved: `ix-board scope set` reads the tracker and is the only
//! writer. The relay checks only their shape and stores them in order, one record per lane
//! (see [`crate::Relay::set_lane_scope`]).

use ix_trace_rs::implements;

pub use relay_work_wire::{LaneScope, ScopeRef, ScopeRefKind};

/// Most refs one scope holds.
pub const MAX_SCOPE_REFS: usize = 50;
/// Longest ticket identifier, in bytes.
pub const MAX_SCOPE_TICKET_BYTES: usize = 64;
/// Longest ref label, in bytes.
pub const MAX_SCOPE_LABEL_BYTES: usize = 256;
/// Longest description, in bytes.
pub const MAX_SCOPE_DESCRIPTION_BYTES: usize = 1_024;
/// Longest `set_by`, in bytes.
pub const MAX_SCOPE_SET_BY_BYTES: usize = 256;

/// Why a lane scope was refused. Nothing was written.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ScopeError {
    /// The lane is not a full `server:workspace:tab` address.
    #[error("invalid_lane: expected a full server:workspace:tab address")]
    InvalidLane,
    /// A scope names at least one ref.
    #[error("no_refs: a scope names at least one initiative, project or ticket")]
    NoRefs,
    /// A scope holds at most [`MAX_SCOPE_REFS`] refs.
    #[error("too_many_refs: a scope holds at most 50 refs")]
    TooManyRefs,
    /// A ref's id does not have the shape of its kind.
    #[error(
        "invalid_ref: {kind} {id:?} is not a {expected}",
        kind = .kind.as_str()
    )]
    InvalidRef {
        /// The ref's kind.
        kind: ScopeRefKind,
        /// The id as given.
        id: String,
        /// The shape the kind needs.
        expected: &'static str,
    },
    /// The same ref appears twice.
    #[error("duplicate_ref: {kind} {id} appears more than once", kind = .kind.as_str())]
    DuplicateRef {
        /// The ref's kind.
        kind: ScopeRefKind,
        /// The repeated id.
        id: String,
    },
    /// A label, the description or `set_by` is empty, unsafe to display or too long.
    #[error("invalid_field: {0} is empty, too long, or unsafe to display")]
    InvalidField(&'static str),
}

fn bounded(value: &str, field: &'static str, max: usize) -> Result<(), ScopeError> {
    if value.trim().is_empty() || value.len() > max || value != crate::text::sanitise_line(value) {
        return Err(ScopeError::InvalidField(field));
    }
    Ok(())
}

/// Whether `id` is a ticket identifier: an uppercase letter, then uppercase letters or
/// digits, `-`, and one or more digits (`^[A-Z][A-Z0-9]*-\d+$`).
#[must_use]
pub fn is_ticket_id(id: &str) -> bool {
    let Some((team, number)) = id.split_once('-') else {
        return false;
    };
    let mut team_chars = team.chars();
    id.len() <= MAX_SCOPE_TICKET_BYTES
        && team_chars.next().is_some_and(|c| c.is_ascii_uppercase())
        && team_chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        && !number.is_empty()
        && number.chars().all(|c| c.is_ascii_digit())
}

/// Whether `id` is a UUID in its hyphenated text form (8-4-4-4-12 hex digits).
#[must_use]
pub fn is_uuid(id: &str) -> bool {
    let groups: Vec<&str> = id.split('-').collect();
    groups.len() == 5
        && groups
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(group, len)| group.len() == len && group.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Checks one ref: the id has the shape of its kind and the label is a bounded safe line.
///
/// # Errors
/// [`ScopeError::InvalidRef`] or [`ScopeError::InvalidField`].
#[implements("FR-057-AC-2")]
pub fn validate_scope_ref(scope_ref: &ScopeRef) -> Result<(), ScopeError> {
    let (ok, expected) = match scope_ref.kind {
        ScopeRefKind::Ticket => (
            is_ticket_id(&scope_ref.id),
            "ticket identifier such as SWM-753",
        ),
        ScopeRefKind::Project | ScopeRefKind::Initiative => (is_uuid(&scope_ref.id), "UUID"),
    };
    if !ok {
        return Err(ScopeError::InvalidRef {
            kind: scope_ref.kind,
            id: crate::text::sanitise_line(&scope_ref.id),
            expected,
        });
    }
    if let Some(label) = &scope_ref.label {
        bounded(label, "ref label", MAX_SCOPE_LABEL_BYTES)?;
    }
    Ok(())
}

/// Checks a whole scope: one to [`MAX_SCOPE_REFS`] well-shaped refs with no repeats, a
/// bounded description and a writer.
///
/// # Errors
/// [`ScopeError`] naming the first problem.
#[implements("FR-057-AC-2")]
pub fn validate_lane_scope(scope: &LaneScope) -> Result<(), ScopeError> {
    if scope.refs.is_empty() {
        return Err(ScopeError::NoRefs);
    }
    if scope.refs.len() > MAX_SCOPE_REFS {
        return Err(ScopeError::TooManyRefs);
    }
    let mut seen = std::collections::BTreeSet::new();
    for scope_ref in &scope.refs {
        validate_scope_ref(scope_ref)?;
        if !seen.insert((scope_ref.kind, scope_ref.id.to_ascii_lowercase())) {
            return Err(ScopeError::DuplicateRef {
                kind: scope_ref.kind,
                id: scope_ref.id.clone(),
            });
        }
    }
    if let Some(description) = &scope.description {
        bounded(description, "description", MAX_SCOPE_DESCRIPTION_BYTES)?;
    }
    bounded(&scope.set_by, "set_by", MAX_SCOPE_SET_BY_BYTES)
}

/// The tracker selection a lane scope names, for the monitor: its initiative, project and
/// ticket ids, each in the scope's order.
#[must_use]
#[implements("FR-048-AC-9")]
pub fn work_scope(scope: &LaneScope) -> crate::work::WorkScope {
    let mut selection = crate::work::WorkScope {
        reported_at_ms: scope.set_at_ms,
        ..Default::default()
    };
    for scope_ref in &scope.refs {
        let ids = match scope_ref.kind {
            ScopeRefKind::Initiative => &mut selection.initiatives,
            ScopeRefKind::Project => &mut selection.projects,
            ScopeRefKind::Ticket => &mut selection.tickets,
        };
        ids.push(scope_ref.id.clone());
    }
    selection
}

/// One line for a lane scope: each ref as `kind id (label)`, then the description.
#[must_use]
pub fn describe(scope: &LaneScope) -> String {
    let line = crate::text::sanitise_line;
    let refs: Vec<String> = scope
        .refs
        .iter()
        .map(|r| match &r.label {
            Some(label) => format!("{} {} ({})", r.kind.as_str(), line(&r.id), line(label)),
            None => format!("{} {}", r.kind.as_str(), line(&r.id)),
        })
        .collect();
    match &scope.description {
        Some(description) => format!("{} \u{2014} {}", refs.join(", "), line(description)),
        None => refs.join(", "),
    }
}

/// Whether a scope set at `set_at_ms` is older than `max_age_ms` at `now_ms`. A future set
/// time is fresh, which tolerates small clock skew.
#[must_use]
#[implements("FR-057-AC-4", "FR-057-AC-5")]
pub fn scope_is_stale(now_ms: i64, set_at_ms: i64, max_age_ms: u64) -> bool {
    now_ms
        .checked_sub(set_at_ms)
        .is_some_and(|age| age >= 0 && u64::try_from(age).is_ok_and(|age| age > max_age_ms))
}

#[cfg(test)]
mod tests {
    use ix_trace_rs::trace;

    use super::*;

    const UUID: &str = "0a1b2c3d-4e5f-6a7b-8c9d-0e1f2a3b4c5d";

    fn r(kind: ScopeRefKind, id: &str) -> ScopeRef {
        ScopeRef {
            kind,
            id: id.to_owned(),
            label: None,
        }
    }

    fn scope(refs: Vec<ScopeRef>) -> LaneScope {
        LaneScope {
            refs,
            description: None,
            set_by: "host-a:SWM:plan".into(),
            set_at_ms: 1,
        }
    }

    #[test]
    #[trace("FR-057-AC-2")]
    fn ticket_ids_and_uuids_have_their_shapes() {
        for good in ["SWM-753", "A-1", "Q2X-10"] {
            assert!(is_ticket_id(good), "{good}");
        }
        for bad in [
            "swm-753", "SWM753", "SWM-", "-1", "1SWM-2", "SWM-1a", "SWM-1-2", "",
        ] {
            assert!(!is_ticket_id(bad), "{bad}");
        }
        assert!(is_uuid(UUID));
        assert!(is_uuid(&UUID.to_uppercase()));
        for bad in [
            "0a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d",
            "0a1b2c3d-4e5f-6a7b-8c9d-0e1f2a3b4c5",
            "zzzzzzzz-4e5f-6a7b-8c9d-0e1f2a3b4c5d",
        ] {
            assert!(!is_uuid(bad), "{bad}");
        }
    }

    #[test]
    #[trace("FR-057-AC-2")]
    fn a_scope_needs_well_shaped_unique_refs_and_bounded_text() {
        let good = scope(vec![
            r(ScopeRefKind::Initiative, UUID),
            r(ScopeRefKind::Ticket, "SWM-1"),
        ]);
        assert_eq!(validate_lane_scope(&good), Ok(()));
        assert_eq!(validate_lane_scope(&scope(vec![])), Err(ScopeError::NoRefs));
        let many = (0..=MAX_SCOPE_REFS)
            .map(|n| r(ScopeRefKind::Ticket, &format!("T-{n}")))
            .collect();
        assert_eq!(
            validate_lane_scope(&scope(many)),
            Err(ScopeError::TooManyRefs)
        );
        assert!(matches!(
            validate_lane_scope(&scope(vec![r(ScopeRefKind::Project, "Relay")])),
            Err(ScopeError::InvalidRef {
                kind: ScopeRefKind::Project,
                ..
            })
        ));
        assert!(matches!(
            validate_lane_scope(&scope(vec![r(ScopeRefKind::Ticket, UUID)])),
            Err(ScopeError::InvalidRef {
                kind: ScopeRefKind::Ticket,
                ..
            })
        ));
        let twice = scope(vec![
            r(ScopeRefKind::Project, UUID),
            r(ScopeRefKind::Project, &UUID.to_uppercase()),
        ]);
        assert!(matches!(
            validate_lane_scope(&twice),
            Err(ScopeError::DuplicateRef { .. })
        ));
        let mut labelled = good.clone();
        labelled.refs[0].label = Some("bad\u{1b}[31m".into());
        assert_eq!(
            validate_lane_scope(&labelled),
            Err(ScopeError::InvalidField("ref label"))
        );
        let mut described = good.clone();
        described.description = Some("x".repeat(MAX_SCOPE_DESCRIPTION_BYTES + 1));
        assert_eq!(
            validate_lane_scope(&described),
            Err(ScopeError::InvalidField("description"))
        );
        let mut nobody = good;
        nobody.set_by = " ".into();
        assert_eq!(
            validate_lane_scope(&nobody),
            Err(ScopeError::InvalidField("set_by"))
        );
    }

    #[test]
    #[trace("FR-057-AC-1")]
    fn the_record_has_the_stable_json_field_names() {
        let mut record = scope(vec![ScopeRef {
            kind: ScopeRefKind::Project,
            id: UUID.into(),
            label: Some("Relay".into()),
        }]);
        record.description = Some("lane cleanup".into());
        let json = serde_json::to_value(&record).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "refs": [{"kind": "project", "id": UUID, "label": "Relay"}],
                "description": "lane cleanup",
                "set_by": "host-a:SWM:plan",
                "set_at_ms": 1
            })
        );
        let back: LaneScope = serde_json::from_value(json).unwrap();
        assert_eq!(back, record);
    }

    #[test]
    #[trace("FR-057-AC-8")]
    fn the_monitor_selection_keeps_each_kind_in_order() {
        let selection = work_scope(&scope(vec![
            r(ScopeRefKind::Ticket, "SWM-2"),
            r(ScopeRefKind::Project, UUID),
            r(ScopeRefKind::Ticket, "SWM-1"),
        ]));
        assert_eq!(selection.tickets, ["SWM-2", "SWM-1"]);
        assert_eq!(selection.projects, [UUID]);
        assert!(selection.initiatives.is_empty());
        assert_eq!(selection.reported_at_ms, 1);
    }

    #[test]
    #[trace("FR-057-AC-4", "FR-057-AC-5")]
    fn staleness_is_strictly_over_the_threshold_and_future_is_fresh() {
        assert!(!scope_is_stale(40_000, 10_000, 30_000));
        assert!(scope_is_stale(40_001, 10_000, 30_000));
        assert!(!scope_is_stale(9_000, 10_000, 30_000));
    }
}
