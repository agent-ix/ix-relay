//! Follows a lead's session to the pane that now hosts it (FR-043, FR-032).
//!
//! A registration names a herdr pane (`herdr_pane`) and the harness session
//! (`session_id`) it registered. herdr's own ids do not change when a workspace,
//! tab or pane is renamed, and a pane keeps its id when it moves to another tab
//! of its workspace. `pane move` to another workspace gives the pane a new id in
//! the new workspace, and it keeps its terminal and its session (measured on
//! herdr 0.9.1, `spec/reviews/herdr-id-stability.md`). The session id is
//! therefore the durable join key, and the pane id is a locator that can go stale.
//!
//! Once per place-refresh period, from the one `agent list` the refresh already
//! reads, [`judge`] decides for each local registration with a session id:
//!
//! - its pane hosts its session: alive, nothing to do;
//! - its pane is gone, or hosts a different session, and exactly one other pane
//!   hosts its session: relink the registration to that pane ([`Relay::relink_pane`]);
//! - its pane hosts a different session and its own is nowhere: the pane was
//!   replaced, recorded for `who` and `send` ([`Relay::mark_pane_replaced`]);
//! - anything else: unknown, and unknown changes nothing. A pane that shows an
//!   agent with no session (the harness has not reported yet), two panes claiming
//!   the session, or a herdr that cannot answer never relinks anything.
//!
//! The relink is a compare-and-set against the whole registration the watcher
//! read, so a lead pruned or registered again in the window stays as it is, and
//! only this machine's registrations are looked at, so another machine's pane ids
//! (which repeat, FR-009) never match.

use std::collections::{HashMap, HashSet};

use ix_trace_rs::implements;
use relay_core::moves::PaneReplaced;
use relay_core::{AgentName, MachineName, PaneId, PaneRef, Registration, Relay, SessionId};

use crate::herdr::Layout;

/// What herdr's agent list says about one registration's pane and session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// The registered pane hosts the registered session.
    Alive,
    /// The session is hosted by exactly this other pane, and the registered pane
    /// is gone or hosts a different session.
    Relink(PaneId),
    /// The registered pane hosts a different session and the registered one is on
    /// no pane of the machine.
    Replaced,
    /// Two or more other panes host the session: which one is the lead's cannot
    /// be told, so nothing is relinked.
    Ambiguous,
    /// Nothing can be concluded: the pane shows an agent with no session id, or
    /// neither pane nor session is shown.
    Unknown,
}

/// Decides what to do about a registration naming `pane` with session `session`,
/// given every listed pane of its machine and the session it reports (`None`: an
/// agent whose harness has not reported one). Pure: no herdr, no Redis.
#[must_use]
pub fn judge(
    session: &SessionId,
    pane: &PaneId,
    listed: &HashMap<PaneId, Option<SessionId>>,
) -> Verdict {
    let here = listed.get(pane);
    if here == Some(&Some(session.clone())) {
        return Verdict::Alive;
    }
    // A pane that shows an agent with no session may be the lead itself before
    // its harness reported: it proves nothing either way.
    if matches!(here, Some(None)) {
        return Verdict::Unknown;
    }
    let mut hosts: Vec<&PaneId> = listed
        .iter()
        .filter(|(other, s)| *other != pane && s.as_ref() == Some(session))
        .map(|(other, _)| other)
        .collect();
    match (hosts.len(), here) {
        (1, _) => hosts
            .pop()
            .map_or(Verdict::Unknown, |to| Verdict::Relink(to.clone())),
        (0, Some(Some(_))) => Verdict::Replaced,
        (0, _) => Verdict::Unknown,
        _ => Verdict::Ambiguous,
    }
}

/// Whether Herdr currently confirms the claimed pane and its workspace/tab for
/// this exact harness session, or the operator explicitly claimed a distinct
/// canonical Claude socket session there. A missing ordinary Herdr session id
/// is unknown evidence, not confirmation.
#[must_use]
#[implements("FR-074-AC-1")]
pub fn pane_has_current_location(reg: &Registration, layout: &Layout) -> bool {
    let (Some(pane), Some(session)) = (reg.herdr_pane.as_ref(), reg.session_id.as_ref()) else {
        return false;
    };
    let pane_ids_match = layout
        .places
        .get(pane)
        .and_then(|place| place.herdr_ids.as_ref())
        .is_some_and(|ids| &ids.pane == pane && &ids.session_id == session);
    pane_ids_match && matches!(layout.sessions.get(pane), Some(Some(live)) if live == session)
}

/// What was already reported, so a condition that lasts is logged once per
/// episode, not on every refresh.
#[derive(Debug, Default)]
pub struct Reported {
    /// Leads whose relink is refused for a lasting reason: two panes host the
    /// session, another registration of it holds the target, or the target has no
    /// place.
    trouble: HashSet<AgentName>,
    /// Leads whose replaced-pane marker could not be written, cleared or read.
    marker_trouble: HashSet<AgentName>,
    /// Leads whose owning relink commit is unavailable, independently of markers.
    relink_write_trouble: HashSet<AgentName>,
    /// Whether reading the markers is failing.
    marker_read_failing: bool,
}

/// Logs a failure that leaves the connection usable once per lead episode, and
/// returns a connection-level failure so the tick ends and Redis is redialled.
fn once_per_episode(
    seen: &mut HashSet<AgentName>,
    name: &AgentName,
    error: relay_core::Error,
    what: &str,
    log: &mut impl FnMut(String),
) -> relay_core::Result<()> {
    if error.is_connection() {
        return Err(error);
    }
    if seen.insert(name.clone()) {
        log(format!("{name}: {what}: {error}"));
    }
    Ok(())
}

/// Runs the relink pass over the registrations on `machine`, updating the ones it
/// relinked **in `regs`**, and returns their names.
///
/// The caller holds `regs` as the tick's snapshot and as the cached registry: a
/// relinked lead is changed there (pane, place, stamp) and left out of the rest of
/// the tick, so neither the tick nor the cache uses the pane it left, and a lead
/// that was just found alive is never pruned as if it were not.
///
/// A herdr answer that leaves anything unknown changes nothing. A failure of one
/// lead's write is that lead's alone, logged once per episode; only a
/// connection-level Redis error is returned.
///
/// # Errors
///
/// A connection-level Redis error, so the tick ends and the connection is
/// redialled.
pub fn relink_moved(
    relay: &mut Relay,
    layout: &Layout,
    regs: &mut [Registration],
    machine: &MachineName,
    now_ms: i64,
    reported: &mut Reported,
    log: &mut impl FnMut(String),
) -> relay_core::Result<HashSet<AgentName>> {
    let mut relinked = HashSet::new();
    // herdr listed no agent (a restart, or none running): every registration is
    // unknown, and unknown changes nothing, so there is nothing to read.
    if layout.sessions.is_empty() {
        return Ok(relinked);
    }
    let verdicts: Vec<(usize, Verdict)> = regs
        .iter()
        .enumerate()
        .filter(|(_, r)| r.machine == *machine)
        .filter_map(|(i, r)| {
            Some((
                i,
                judge(
                    r.session_id.as_ref()?,
                    r.herdr_pane.as_ref()?,
                    &layout.sessions,
                ),
            ))
        })
        .collect();
    let markers = markers_of_alive(relay, regs, &verdicts, reported, log)?;
    for (i, verdict) in verdicts {
        let reg = regs[i].clone();
        let (name, Some(pane)) = (&reg.name, reg.herdr_pane.as_ref()) else {
            continue;
        };
        // A refusal that ended (the session is home again, or unknown) can be
        // reported again if it comes back; one that lasts is reported once.
        if matches!(
            verdict,
            Verdict::Alive | Verdict::Replaced | Verdict::Unknown
        ) {
            reported.trouble.remove(name);
        }
        if !matches!(verdict, Verdict::Relink(_)) {
            reported.relink_write_trouble.remove(name);
        }
        match verdict {
            Verdict::Alive => {
                if markers.contains(name) {
                    match relay.clear_pane_replaced(name) {
                        Ok(_) => {
                            reported.marker_trouble.remove(name);
                        }
                        Err(e) => once_per_episode(
                            &mut reported.marker_trouble,
                            name,
                            e,
                            "could not clear its replaced-pane marker",
                            log,
                        )?,
                    }
                }
            }
            Verdict::Relink(to) => {
                if let Some(moved) =
                    relink_one(relay, layout, regs, &reg, &to, now_ms, reported, log)?
                {
                    regs[i].herdr_pane = moved.pane;
                    regs[i].place = moved.new_place;
                    relinked.insert(name.clone());
                }
            }
            Verdict::Replaced => {
                let found = PaneReplaced {
                    pane: pane.clone(),
                    seen_last_seen_ms: reg.last_seen_ms,
                    since_ms: now_ms,
                };
                match relay.mark_pane_replaced(name, &found) {
                    Ok(wrote) => {
                        reported.marker_trouble.remove(name);
                        if wrote {
                            log(format!(
                                "{name}: its pane {pane} now hosts another session; the \
                                 registration is kept and shown as replaced"
                            ));
                        }
                    }
                    Err(e) => once_per_episode(
                        &mut reported.marker_trouble,
                        name,
                        e,
                        "could not record its replaced pane",
                        log,
                    )?,
                }
            }
            Verdict::Ambiguous => {
                if reported.trouble.insert(name.clone()) {
                    log(format!(
                        "{name}: its session is hosted by more than one pane, so its \
                         registration is not moved"
                    ));
                }
            }
            Verdict::Unknown => {}
        }
    }
    let live: HashSet<&AgentName> = regs
        .iter()
        .filter(|r| r.machine == *machine)
        .map(|r| &r.name)
        .collect();
    reported.trouble.retain(|name| live.contains(name));
    reported.marker_trouble.retain(|name| live.contains(name));
    reported
        .relink_write_trouble
        .retain(|name| live.contains(name));
    Ok(relinked)
}

/// The leads with a live pane among `verdicts` that have a replaced-pane marker,
/// read in one request. A read that fails is logged once per episode and reads as
/// no markers.
fn markers_of_alive(
    relay: &mut Relay,
    regs: &[Registration],
    verdicts: &[(usize, Verdict)],
    reported: &mut Reported,
    log: &mut impl FnMut(String),
) -> relay_core::Result<HashSet<AgentName>> {
    let alive: Vec<&AgentName> = verdicts
        .iter()
        .filter(|(_, v)| *v == Verdict::Alive)
        .map(|(i, _)| &regs[*i].name)
        .collect();
    match relay.panes_replaced(&alive) {
        Ok(found) => {
            reported.marker_read_failing = false;
            Ok(found.found.into_keys().collect())
        }
        Err(e) if e.is_connection() => Err(e),
        Err(e) => {
            if !std::mem::replace(&mut reported.marker_read_failing, true) {
                log(format!("could not read the replaced-pane markers: {e}"));
            }
            Ok(HashSet::new())
        }
    }
}

/// Relinks `reg` to `to`, unless `to`'s place is unknown or another registration
/// of the same session already names `to`; each such lasting refusal is logged
/// once. Returns the event when the registration moved.
fn relink_one(
    relay: &mut Relay,
    layout: &Layout,
    regs: &[Registration],
    reg: &Registration,
    to: &PaneId,
    now_ms: i64,
    reported: &mut Reported,
    log: &mut impl FnMut(String),
) -> relay_core::Result<Option<relay_core::moves::MoveEvent>> {
    let name = &reg.name;
    // A relink records the new place with the new pane; without one the
    // registration would name a pane and an address that disagree.
    let Some(place) = layout.places.get(to) else {
        if reported.trouble.insert(name.clone()) {
            log(format!(
                "{name}: its session is on pane {to}, which herdr gave no workspace or tab \
                 label, so its registration is not moved"
            ));
        }
        return Ok(None);
    };
    let target = PaneRef::new(reg.machine.clone(), to.clone());
    let held = regs.iter().any(|other| {
        other.name != reg.name
            && other.session_id == reg.session_id
            && other.pane_ref().as_ref() == Some(&target)
    });
    if held {
        if reported.trouble.insert(name.clone()) {
            log(format!(
                "{name}: pane {to} is already registered by another lead with the same \
                 session, so its registration is not moved"
            ));
        }
        return Ok(None);
    }
    match relay.relink_pane(reg, to, place, now_ms) {
        Ok(Some(event)) => {
            reported.trouble.remove(name);
            reported.relink_write_trouble.remove(name);
            reported.marker_trouble.remove(name);
            log(format!(
                "{name}: its session moved from pane {} to {to}; registration relinked",
                reg.herdr_pane.as_ref().map_or("-", PaneId::as_str)
            ));
            Ok(Some(event))
        }
        Ok(None) => Ok(None),
        Err(e) => {
            once_per_episode(
                &mut reported.relink_write_trouble,
                name,
                e,
                "could not relink its registration",
                log,
            )?;
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use herdr_cli::{Output, ProcessRunner};
    use ix_trace_rs::trace;
    use proptest::prelude::*;
    use redis::Commands;
    use relay_core::{
        Place,
        machine::{Output as MachineOutput, RegistrationStatus as Status, RejectionCode},
        moves::MoveKind,
    };

    use super::*;
    use crate::{
        WatcherState,
        herdr::{AgentGet, Herdr, ProcessError, read_layout},
        refresh_places,
        stranded::tests::fixture::{NativeRecord, QualifiedBus, policies},
        test_support::{Fault, FaultProxy},
    };

    fn sid(s: &str) -> SessionId {
        s.parse().unwrap()
    }

    fn pane(s: &str) -> PaneId {
        s.parse().unwrap()
    }

    /// Tracing: TC-043-02
    /// ACs: FR-043-AC-2
    #[test]
    #[trace("FR-043-AC-2")]
    fn address_location_requires_a_matching_herdr_session_id() {
        let reg = Registration {
            name: name("lead"),
            machine: hub(),
            kind: "codex".into(),
            session_id: Some(sid("session-current")),
            cwd: None,
            codex_home: None,
            herdr_pane: Some(pane("wB:p1")),
            place: None,
            last_seen_ms: 1,
        };
        let layout = |session| Layout {
            sessions: [(pane("wB:p1"), session)].into_iter().collect(),
            ..Layout::default()
        };
        let with_place = |session| {
            let mut layout = layout(session);
            layout.places.insert(
                pane("wB:p1"),
                relay_core::Place {
                    workspace: "EA".into(),
                    tab: "code".into(),
                    herdr_ids: Some(relay_core::HerdrPlaceIds {
                        workspace: "wB".parse().unwrap(),
                        tab: "wB:t1".parse().unwrap(),
                        pane: "wB:p1".parse().unwrap(),
                        session_id: "session-current".parse().unwrap(),
                        verified_at_ms: 1,
                    }),
                },
            );
            layout
        };
        assert!(pane_has_current_location(
            &reg,
            &with_place(Some(sid("session-current")))
        ));
        assert!(!pane_has_current_location(
            &reg,
            &with_place(Some(sid("session-old")))
        ));
        let mut mismatched_proof = with_place(Some(sid("session-current")));
        mismatched_proof
            .places
            .get_mut(&pane("wB:p1"))
            .unwrap()
            .herdr_ids
            .as_mut()
            .unwrap()
            .session_id = sid("session-old");
        assert!(!pane_has_current_location(&reg, &mismatched_proof));
        assert!(!pane_has_current_location(&reg, &with_place(None)));
        let mut unplaced = reg;
        unplaced.session_id = None;
        assert!(!pane_has_current_location(
            &unplaced,
            &with_place(Some(sid("session-current")))
        ));
    }

    fn name(s: &str) -> AgentName {
        s.parse().unwrap()
    }

    fn hub() -> MachineName {
        "hub".parse().unwrap()
    }

    fn listed(rows: &[(&str, Option<&str>)]) -> HashMap<PaneId, Option<SessionId>> {
        rows.iter().map(|(p, s)| (pane(p), s.map(sid))).collect()
    }

    // -- the pure decision --------------------------------------------------

    /// Tracing: TC-043-01
    /// ACs: FR-043-AC-1
    #[test]
    #[trace("FR-043-AC-1")]
    fn tc_043_01_a_session_on_another_pane_is_followed_only_when_the_old_pane_is_gone_or_replaced()
    {
        let s = sid("s1");
        let old = pane("w1:p3");
        // Measured on herdr 0.9.1: a cross-workspace move gives `w1:p3` the id `w2:p2`.
        assert_eq!(
            judge(
                &s,
                &old,
                &listed(&[("w2:p2", Some("s1")), ("w1:p1", Some("s0"))])
            ),
            Verdict::Relink(pane("w2:p2"))
        );
        // The old pane now hosts someone else and the session is elsewhere.
        assert_eq!(
            judge(
                &s,
                &old,
                &listed(&[("w1:p3", Some("s9")), ("w2:p2", Some("s1"))])
            ),
            Verdict::Relink(pane("w2:p2"))
        );
        // Still hosted where registered: nothing to do, even if a twin exists.
        assert_eq!(
            judge(
                &s,
                &old,
                &listed(&[("w1:p3", Some("s1")), ("w2:p2", Some("s1"))])
            ),
            Verdict::Alive
        );
    }

    /// Tracing: TC-043-02
    /// ACs: FR-043-AC-2
    #[test]
    #[trace("FR-043-AC-2")]
    fn tc_043_02_anything_uncertain_relinks_nothing() {
        let s = sid("s1");
        let old = pane("w1:p3");
        // The old pane shows an agent with no session yet: it may be the lead.
        assert_eq!(
            judge(&s, &old, &listed(&[("w1:p3", None), ("w2:p2", Some("s1"))])),
            Verdict::Unknown
        );
        // Two panes claim the session.
        assert_eq!(
            judge(
                &s,
                &old,
                &listed(&[("w2:p2", Some("s1")), ("w3:p1", Some("s1"))])
            ),
            Verdict::Ambiguous
        );
        // Neither pane nor session is shown (herdr just restarted).
        assert_eq!(judge(&s, &old, &listed(&[])), Verdict::Unknown);
        // Another session is in the pane and nobody hosts ours: replaced.
        assert_eq!(
            judge(&s, &old, &listed(&[("w1:p3", Some("s9"))])),
            Verdict::Replaced
        );
    }

    fn arbitrary_listing() -> impl Strategy<Value = HashMap<PaneId, Option<SessionId>>> {
        proptest::collection::hash_map(
            (1..4_u8, 1..4_u8).prop_map(|(w, p)| pane(&format!("w{w}:p{p}"))),
            proptest::option::of((1..4_u8).prop_map(|n| sid(&format!("s{n}")))),
            0..9,
        )
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            failure_persistence: None,
            ..ProptestConfig::default()
        })]

        /// Whatever herdr lists, a relink target hosts exactly the registered
        /// session, is the only pane that does, and is not the registered pane.
        ///
        /// Tracing: TC-043-01
        /// ACs: FR-043-AC-1, FR-033-AC-3
        #[test]
        #[trace("FR-043-AC-1", "FR-033-AC-3")]
        fn tc_043_01_a_relink_target_always_hosts_the_registered_session_alone(
            listing in arbitrary_listing(),
            session in (1..4_u8).prop_map(|n| sid(&format!("s{n}"))),
            registered in (1..4_u8, 1..4_u8).prop_map(|(w, p)| pane(&format!("w{w}:p{p}"))),
        ) {
            let hosts = |s: &SessionId| listing.iter().filter(|(_, v)| v.as_ref() == Some(s)).count();
            match judge(&session, &registered, &listing) {
                Verdict::Relink(to) => {
                    prop_assert_eq!(listing.get(&to), Some(&Some(session.clone())));
                    prop_assert!(to != registered);
                    prop_assert_eq!(listing.iter().filter(|(p, v)| **p != registered && v.as_ref() == Some(&session)).count(), 1);
                    // The registered pane is gone or hosts a *different* session.
                    prop_assert!(matches!(listing.get(&registered), None | Some(Some(_))));
                    prop_assert!(listing.get(&registered) != Some(&Some(session.clone())));
                }
                Verdict::Alive => prop_assert_eq!(listing.get(&registered), Some(&Some(session.clone()))),
                Verdict::Replaced => {
                    prop_assert_eq!(hosts(&session), 0);
                    prop_assert!(matches!(listing.get(&registered), Some(Some(other)) if *other != session));
                }
                Verdict::Ambiguous => prop_assert!(hosts(&session) >= 2),
                Verdict::Unknown => {}
            }
        }
    }

    // -- against a real Redis, replaying a real herdr's output ---------------

    /// One recorded state of a private herdr 0.9.1 server as its three listings
    /// (`agent list`, `workspace list`, `tab list`); see
    /// `spec/reviews/herdr-id-stability.md`.
    macro_rules! snapshot {
        ($name:literal) => {
            [
                include_str!(concat!(
                    "../fixtures/herdr-0.9.1/",
                    $name,
                    ".agent-list.json"
                )),
                include_str!(concat!(
                    "../fixtures/herdr-0.9.1/",
                    $name,
                    ".workspace-list.json"
                )),
                include_str!(concat!("../fixtures/herdr-0.9.1/", $name, ".tab-list.json")),
            ]
        };
    }

    fn recorded(name: &str) -> [&'static str; 3] {
        match name {
            "start" => snapshot!("start"),
            "workspace-renamed" => snapshot!("workspace-renamed"),
            "tab-renamed" => snapshot!("tab-renamed"),
            "pane-moved-same-workspace" => snapshot!("pane-moved-same-workspace"),
            "pane-moved-other-workspace" => snapshot!("pane-moved-other-workspace"),
            "neighbours-closed" => snapshot!("neighbours-closed"),
            "server-restarted" => snapshot!("server-restarted"),
            "path-kind" => snapshot!("path-kind"),
            other => panic!("no recording named {other}"),
        }
    }

    /// Replays a recorded state as the process runner herdr's listings go through.
    struct Replay(&'static str);

    impl ProcessRunner for Replay {
        fn run(
            &self,
            _program: &str,
            args: &[&str],
            _timeout: Duration,
        ) -> Result<Output, ProcessError> {
            let [agents, workspaces, tabs] = recorded(self.0);
            let text = match args {
                ["agent", "list"] => agents,
                ["workspace", "list"] => workspaces,
                ["tab", "list"] => tabs,
                other => panic!("the watcher ran an unexpected herdr command: {other:?}"),
            };
            Ok(Output {
                status_code: 0,
                success: true,
                stdout: text.as_bytes().to_vec(),
                stderr: Vec::new(),
            })
        }
    }

    fn layout_of(snapshot: &'static str) -> Layout {
        read_layout(Replay(snapshot), &hub(), Duration::from_secs(1))
            .expect("a real herdr's output decodes")
            .0
    }

    /// A herdr whose layout is what `layout` says, or a failure when it is `Err`.
    struct FakeHerdr(Result<Layout, ()>);

    impl Herdr for FakeHerdr {
        fn directory_observations(&self) -> bool {
            true
        }
        fn get(&self, _pane: &PaneId) -> Result<Option<AgentGet>, ProcessError> {
            Ok(None)
        }
        fn notify(&self, _title: &str, _body: &str) -> Result<(), ProcessError> {
            Ok(())
        }
        fn layout(&self, _machine: &MachineName) -> Result<Layout, ProcessError> {
            self.0.clone().map_err(|()| ProcessError::Timeout {
                program: "herdr".into(),
                secs: 10,
            })
        }
    }

    fn layout_with(rows: &[(&str, Option<&str>)], places: &[(&str, Place)]) -> Layout {
        let sessions = listed(rows);
        let mut places: HashMap<PaneId, Place> = places
            .iter()
            .map(|(pane, place)| (self::pane(pane), place.clone()))
            .collect();
        for (pane, place) in &mut places {
            if let Some(Some(session)) = sessions.get(pane) {
                place.herdr_ids = Some(relay_core::HerdrPlaceIds {
                    workspace: "test-workspace".parse().unwrap(),
                    tab: "test-tab".parse().unwrap(),
                    pane: pane.clone(),
                    session_id: session.clone(),
                    verified_at_ms: 1,
                });
            }
        }
        Layout {
            places,
            sessions,
            view: None,
        }
    }

    fn place(workspace: &str, tab: &str) -> Place {
        Place {
            workspace: workspace.into(),
            tab: tab.into(),
            herdr_ids: None,
        }
    }

    fn record(
        world: &mut QualifiedBus,
        session: &str,
        pane_id: &str,
        workspace: &str,
        tab: &str,
    ) -> NativeRecord {
        let layout = layout_with(
            &[(pane_id, Some(session))],
            &[(pane_id, place(workspace, tab))],
        );
        NativeRecord::new(Registration {
            name: AgentName::for_session(&hub(), &sid(session)),
            machine: hub(),
            kind: relay_core::CLAUDE_KIND.into(),
            session_id: Some(sid(session)),
            cwd: None,
            codex_home: None,
            herdr_pane: Some(pane(pane_id)),
            place: layout.places.get(&pane(pane_id)).cloned(),
            last_seen_ms: world.bus.relay.relay_now_ms().unwrap(),
        })
    }

    fn candidate(record: &NativeRecord, pane_id: &str, workspace: &str, tab: &str) -> NativeRecord {
        let mut moved = record.clone();
        let session = record.metadata.session_id.as_ref().unwrap().as_str();
        let layout = layout_with(
            &[(pane_id, Some(session))],
            &[(pane_id, place(workspace, tab))],
        );
        moved.metadata.herdr_pane = Some(pane(pane_id));
        moved.metadata.place = layout.places.get(&pane(pane_id)).cloned();
        moved
    }

    fn run_pass(
        world: &mut QualifiedBus,
        layout: &Layout,
        regs: &mut [Registration],
        reported: &mut Reported,
    ) -> (HashSet<AgentName>, Vec<String>) {
        let mut log = Vec::new();
        let relinked = relink_moved(
            &mut world.bus.relay,
            layout,
            regs,
            &hub(),
            9_000_000_000_000,
            reported,
            &mut |line| log.push(line),
        )
        .unwrap();
        (relinked, log)
    }

    fn queue_original(world: &mut QualifiedBus, record: &NativeRecord) {
        let message = relay_core::Message {
            from: "hub:work:sender".parse().unwrap(),
            to: relay_core::Target::Agent(record.metadata.name.clone()),
            text: "unchanged original".into(),
            sent_at_ms: world.bus.relay.relay_now_ms().unwrap(),
            forwarded: false,
            assignment: None,
        };
        let bytes = serde_json::to_vec(&message).unwrap();
        world
            .bus
            .relay
            .requeue_front(
                &record.metadata.name,
                &[relay_core::receipts::InboxEntry::try_from(bytes.as_slice()).unwrap()],
            )
            .unwrap();
        world
            .bus
            .relay
            .pop_inbox_budget(
                &record.metadata.name,
                std::num::NonZeroUsize::new(1).unwrap(),
                16 * 1024,
                relay_core::Claim::new(relay_core::Popper::Watcher),
            )
            .unwrap();
        let second = relay_core::Message {
            from: "hub:work:sender".parse().unwrap(),
            to: relay_core::Target::Agent(record.metadata.name.clone()),
            text: "queued original".into(),
            sent_at_ms: world.bus.relay.relay_now_ms().unwrap(),
            forwarded: false,
            assignment: None,
        };
        let bytes = serde_json::to_vec(&second).unwrap();
        world
            .bus
            .relay
            .requeue_front(
                &record.metadata.name,
                &[relay_core::receipts::InboxEntry::try_from(bytes.as_slice()).unwrap()],
            )
            .unwrap();
    }

    fn custody(world: &mut QualifiedBus) -> std::collections::BTreeMap<String, Vec<u8>> {
        world
            .bus
            .keys()
            .into_iter()
            .filter(|key| {
                [
                    "inbox:",
                    "inflight:",
                    "dead:",
                    "lease:",
                    "claim:",
                    "receipt-meta",
                    "inbox-meta",
                ]
                .iter()
                .any(|part| key.contains(part))
            })
            .map(|key| {
                let bytes = relay_test_support::canonical_dump(&mut world.bus.raw, &key);
                (key, bytes)
            })
            .collect()
    }

    struct QualifiedRead<'a> {
        herdr: &'a FakeHerdr,
        source: std::sync::Arc<relay_test_support::directory::DirectorySource>,
    }
    impl Herdr for QualifiedRead<'_> {
        fn directory_observations(&self) -> bool {
            true
        }
        fn get(&self, pane: &PaneId) -> Result<Option<AgentGet>, ProcessError> {
            self.herdr.get(pane)
        }
        fn notify(&self, title: &str, body: &str) -> Result<(), ProcessError> {
            self.herdr.notify(title, body)
        }
        fn layout(&self, machine: &MachineName) -> Result<Layout, ProcessError> {
            self.herdr.layout(machine)
        }
        fn acquire_directory(
            &self,
            attempt: &relay_core::directory_observation::ObservationAttempt,
        ) -> crate::directory_source::Acquisition {
            let layout = self.herdr.layout(&attempt.local.host);
            let source = match &layout {
                Err(_) => self
                    .source
                    .fail(
                        attempt,
                        relay_core::machine::EvidenceGap {
                            cause: "actual_controlled_Herdr_read_failed".into(),
                            owner: "controlled local Herdr reader".into(),
                            subject: Some(attempt.subject.clone()),
                        },
                    )
                    .ok(),
                Ok(layout) if layout.view.as_ref().is_some_and(|view| view.dropped == 0) => {
                    self.source.acquire(attempt).ok()
                }
                Ok(_) => None,
            };
            crate::directory_source::Acquisition { layout, source }
        }
    }

    fn refresh(
        world: &mut QualifiedBus,
        herdr: &FakeHerdr,
        state: &mut WatcherState,
        regs: &mut Vec<Registration>,
    ) -> (relay_core::Result<HashSet<AgentName>>, Vec<String>) {
        state.last_place_refresh = None;
        let mut log = Vec::new();
        let acquired = QualifiedRead {
            herdr,
            source: world.directory.clone(),
        };
        let result = refresh_places(
            &mut world.bus.relay,
            &acquired,
            regs,
            &hub(),
            state,
            &mut |line| log.push(line),
        );
        (result, log)
    }

    fn one_session(snapshot: &'static str, session: &str) -> Layout {
        let mut layout = layout_of(snapshot);
        let view = layout.view.as_mut().unwrap();
        view.agents.retain(|agent| {
            agent
                .session_id
                .as_ref()
                .is_some_and(|actual| actual.as_str() == session)
        });
        let panes: HashSet<_> = view
            .agents
            .iter()
            .map(|agent| agent.pane_id.clone())
            .collect();
        layout.sessions.retain(|pane, _| panes.contains(pane));
        layout.places.retain(|pane, _| panes.contains(pane));
        layout
    }

    fn observed_record(original: &NativeRecord, layout: &Layout) -> NativeRecord {
        let mut record = original.clone();
        record.metadata = relay_ops::enrollment::registrations(layout.view.as_ref().unwrap())
            .unwrap()
            .into_iter()
            .find(|metadata| metadata.name == original.metadata.name)
            .unwrap();
        if record.metadata.kind == "codex" {
            record
                .metadata
                .codex_home
                .clone_from(&original.metadata.codex_home);
        }
        record
    }

    #[test]
    #[trace("FR-043-AC-2")]
    fn recorded_herdr_session_kinds_do_not_turn_paths_into_native_identity() {
        for snapshot in [
            "start",
            "workspace-renamed",
            "tab-renamed",
            "pane-moved-same-workspace",
            "pane-moved-other-workspace",
            "neighbours-closed",
            "server-restarted",
            "path-kind",
        ] {
            let layout = layout_of(snapshot);
            for (pane, session) in &layout.sessions {
                if let Some(session) = session {
                    let ids = layout.places.get(pane).unwrap().herdr_ids.as_ref().unwrap();
                    assert_eq!(&ids.pane, pane);
                    assert_eq!(&ids.session_id, session);
                }
            }
        }
        let path = layout_of("path-kind");
        assert_eq!(path.sessions.get(&pane("w1:p1")), Some(&None));
        assert_eq!(
            path.sessions.get(&pane("w1:p2")),
            Some(&Some(sid("sess-P2")))
        );
    }

    #[test]
    #[trace("FR-1576-AC-1", "FR-1576-AC-4", "FR-1575-AC-4")]
    fn real_watcher_enrollment_requires_qualified_native_topology_home_and_first_presence() {
        let mut world = QualifiedBus::new("relink-normal-startup");
        let layout = one_session("start", "sess-A3");
        let metadata = relay_ops::enrollment::registrations(layout.view.as_ref().unwrap())
            .unwrap()
            .remove(0);
        let record = NativeRecord::new(metadata);
        world.set_source(&record);
        assert!(
            world
                .bus
                .relay
                .registration_for_queue(&record.metadata.name)
                .unwrap()
                .is_none()
        );
        let mut state = WatcherState::default();
        let mut regs = Vec::new();
        let (result, _) = refresh(&mut world, &FakeHerdr(Ok(layout)), &mut state, &mut regs);
        result.unwrap();
        let live = world.state(&record);
        assert_eq!(live.binding.status, Status::Live);
        assert_eq!(live.binding.native, record.native);
        assert_eq!(live.binding.queue, record.metadata.name);
        assert_eq!(
            (1..=3)
                .map(|revision| world
                    .bus
                    .relay
                    .registration_revision_original(&live.binding.identity, revision)
                    .unwrap()
                    .unwrap()
                    .disposition
                    .source)
                .collect::<Vec<_>>(),
            ["M16-T01", "M16-T03", "M16-T05"]
        );
        let current = world
            .bus
            .relay
            .current_registration(&record.metadata.name)
            .unwrap()
            .unwrap();
        assert_eq!(current.binding, live.binding);
        assert_eq!(regs.len(), 1);
        assert_eq!(regs[0].name, current.metadata.name);
        let relay_core::DirectoryRead::Unique(proof) = world
            .bus
            .relay
            .directory_recipient(&live.binding.address)
            .unwrap()
        else {
            panic!("actual complete watcher publication must resolve the admitted generation");
        };
        assert_eq!(proof.proof.binding.as_ref(), Some(&live.binding));
        assert!(
            world
                .bus
                .raw
                .hlen::<_, usize>(world.bus.key("agents"))
                .unwrap()
                == 0
        );
    }

    #[test]
    #[trace("FR-1576-AC-1", "FR-1576-AC-4", "FR-1575-AC-4")]
    fn native_v1_watcher_cannot_auto_enroll_or_publish_from_genuine_layout_alone() {
        let mut world = QualifiedBus::new("relink-native-v1");
        world.native_v1();
        let layout = one_session("start", "sess-A3");
        let metadata = relay_ops::enrollment::registrations(layout.view.as_ref().unwrap())
            .unwrap()
            .remove(0);
        let mut state = WatcherState::default();
        let mut regs = Vec::new();
        let (result, log) = refresh(&mut world, &FakeHerdr(Ok(layout)), &mut state, &mut regs);
        assert!(
            matches!(result, Err(relay_core::Error::Machine(ref refusal)) if refusal.code == RejectionCode::EvidenceUnknown)
        );
        assert!(
            log.iter()
                .any(|line| line.contains("owning registration observation refused"))
        );
        assert!(
            world
                .bus
                .relay
                .registration_for_queue(&metadata.name)
                .unwrap()
                .is_none()
        );
        assert!(world.bus.relay.agents().unwrap().registrations.is_empty());
        assert!(!world.bus.relay.directory_available(&hub()).unwrap());
        assert!(world.hash().keys().all(|key| {
            !["registration/", "metadata/", "address/", "outbox/"]
                .iter()
                .any(|prefix| key.starts_with(prefix))
        }));
        assert!(regs.is_empty());
    }

    #[test]
    #[trace(
        "FR-043-AC-1",
        "FR-043-AC-3",
        "FR-043-AC-4",
        "FR-1576-AC-2",
        "FR-1576-AC-4"
    )]
    fn qualified_relink_holds_then_commits_one_original_without_minting_generation_or_moving_custody()
     {
        let mut world = QualifiedBus::new("relink-qualified");
        let record = record(&mut world, "native-moved", "w1:p1", "old-work", "code");
        let live = world.live(&record);
        queue_original(&mut world, &record);
        let originals = custody(&mut world);
        let moved = candidate(&record, "w2:p2", "new-work", "plan");
        world.set_source(&moved);
        let layout = layout_with(
            &[("w2:p2", Some("native-moved"))],
            &[("w2:p2", moved.metadata.place.clone().unwrap())],
        );
        let mut regs = vec![record.metadata.clone()];
        let mut reported = Reported::default();
        let (first, _) = run_pass(&mut world, &layout, &mut regs, &mut reported);
        assert!(first.is_empty());
        let held = world.state(&record);
        assert_eq!(held.binding.status, Status::Relinking);
        assert_eq!(held.binding.native, live.binding.native);
        assert_eq!(held.binding.queue, live.binding.queue);
        assert_eq!(regs.as_slice(), std::slice::from_ref(&record.metadata));
        assert!(
            world
                .bus
                .relay
                .recent_moves(100)
                .unwrap()
                .entries
                .is_empty()
        );
        let deadline = held
            .deadlines()
            .find(|deadline| {
                deadline.purpose == relay_core::machine::ClockPurpose::Relink
                    && deadline.ended_by.is_none()
            })
            .unwrap()
            .clone();
        assert_ne!(deadline.started.now_ms, 9_000_000_000_000);
        let (second, log) = run_pass(&mut world, &layout, &mut regs, &mut reported);
        assert_eq!(second, [record.metadata.name.clone()].into_iter().collect());
        let current = world.state(&record);
        assert_eq!(current.binding.status, Status::Live);
        assert_eq!(current.binding.native, live.binding.native);
        assert_eq!(current.binding.queue, live.binding.queue);
        assert_eq!(
            current.binding.address,
            moved.metadata.full_address().unwrap()
        );
        let retained = world
            .transition(&current)
            .clock_changes
            .into_iter()
            .find(|clock| clock.identity == deadline.identity)
            .unwrap();
        assert_eq!(retained.started, deadline.started);
        assert_eq!(retained.ends_at_ms, deadline.ends_at_ms);
        assert!(retained.ended_by.is_some());
        assert_eq!(regs[0].herdr_pane, moved.metadata.herdr_pane);
        assert_eq!(regs[0].place, moved.metadata.place);
        assert!(
            log.iter()
                .any(|line| line.contains("registration relinked"))
        );
        let diagnostics = world.bus.relay.recent_moves(100).unwrap().entries;
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].kind, MoveKind::Relink);
        assert_eq!(diagnostics[0].previous_pane, record.metadata.herdr_pane);
        assert_eq!(diagnostics[0].pane, moved.metadata.herdr_pane);
        assert_eq!(custody(&mut world), originals);
        let original_state = world.state(&record);
        let original_outputs = world.outboxes();
        regs[0] = world
            .bus
            .relay
            .current_registration(&record.metadata.name)
            .unwrap()
            .unwrap()
            .metadata;
        assert!(
            run_pass(&mut world, &layout, &mut regs, &mut reported)
                .0
                .is_empty()
        );
        assert_eq!(world.state(&record), original_state);
        assert_eq!(world.outboxes(), original_outputs);
        assert_eq!(
            world.bus.relay.recent_moves(100).unwrap().entries,
            diagnostics
        );
    }

    #[test]
    #[trace("FR-043-AC-2", "FR-1576-AC-4")]
    fn uncertain_or_foreign_location_classification_never_invokes_an_owner_or_mutates_originals() {
        let mut world = QualifiedBus::new("relink-guards");
        let record = record(&mut world, "native-guard", "w1:p1", "work", "code");
        let live = world.live(&record);
        queue_original(&mut world, &record);
        let originals = custody(&mut world);
        let calls = world.owner.calls().len();
        let outputs = world.outboxes();
        let cases = [
            Layout::default(),
            layout_with(
                &[("w1:p1", None), ("w2:p2", Some("native-guard"))],
                &[("w2:p2", place("elsewhere", "plan"))],
            ),
            layout_with(
                &[
                    ("w2:p2", Some("native-guard")),
                    ("w3:p3", Some("native-guard")),
                ],
                &[
                    ("w2:p2", place("elsewhere", "plan")),
                    ("w3:p3", place("third", "plan")),
                ],
            ),
            layout_with(&[("w2:p2", Some("native-guard"))], &[]),
        ];
        for layout in cases {
            let mut regs = vec![record.metadata.clone()];
            let mut reported = Reported::default();
            assert!(
                run_pass(&mut world, &layout, &mut regs, &mut reported)
                    .0
                    .is_empty()
            );
            assert_eq!(regs.as_slice(), std::slice::from_ref(&record.metadata));
        }
        let mut foreign = record.metadata.clone();
        foreign.machine = "other-host".parse().unwrap();
        let layout = layout_with(
            &[("w2:p2", Some("native-guard"))],
            &[("w2:p2", place("elsewhere", "plan"))],
        );
        let mut regs = vec![foreign.clone()];
        assert!(
            run_pass(&mut world, &layout, &mut regs, &mut Reported::default())
                .0
                .is_empty()
        );
        assert_eq!(regs, [foreign]);
        assert_eq!(world.owner.calls().len(), calls);
        assert_eq!(world.state(&record), live);
        assert_eq!(world.outboxes(), outputs);
        assert_eq!(custody(&mut world), originals);
    }

    #[test]
    #[trace("FR-033-AC-3", "FR-043-AC-1", "FR-043-AC-3", "FR-1576-AC-4")]
    fn tc_033_03_identical_labels_never_move_a_registration_only_the_session_does() {
        let mut world = QualifiedBus::new("relink-identical-labels-qualified");
        let record = record(
            &mut world,
            "native-identical-labels",
            "w1:p1",
            "work",
            "code",
        );
        let live = world.live(&record);
        queue_original(&mut world, &record);
        let originals = custody(&mut world);
        let moved = candidate(&record, "w2:p2", "work", "code");
        assert_eq!(
            moved.metadata.full_address(),
            record.metadata.full_address()
        );
        world.set_source(&moved);
        let layout = layout_with(
            &[("w2:p2", Some("native-identical-labels"))],
            &[("w2:p2", moved.metadata.place.clone().unwrap())],
        );
        let mut regs = vec![record.metadata.clone()];
        let mut reported = Reported::default();
        assert!(
            run_pass(&mut world, &layout, &mut regs, &mut reported)
                .0
                .is_empty()
        );
        let held = world.state(&record);
        assert_eq!(
            held.binding.status,
            Status::Relinking,
            "qualified same-address pane movement must enter the owning relink row"
        );
        assert_eq!(held.binding.address, live.binding.address);
        assert_eq!(held.binding.native, live.binding.native);
        let relinked = run_pass(&mut world, &layout, &mut regs, &mut reported).0;
        assert!(relinked.contains(&record.metadata.name));
        let current = world.state(&record);
        assert_eq!(current.binding.status, Status::Live);
        assert_eq!(current.binding.address, live.binding.address);
        assert_eq!(current.binding.native, live.binding.native);
        assert_eq!(current.binding.queue, live.binding.queue);
        assert_eq!(regs[0].herdr_pane, moved.metadata.herdr_pane);
        let events = world.bus.relay.recent_moves(100).unwrap().entries;
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, MoveKind::Relink);
        assert_eq!(events[0].previous_pane, record.metadata.herdr_pane);
        assert_eq!(events[0].pane, moved.metadata.herdr_pane);
        assert_eq!(custody(&mut world), originals);
    }

    #[test]
    #[trace("FR-1576-AC-4", "FR-043-AC-3", "FR-043-AC-4")]
    fn unchanged_physical_location_dispatches_only_independent_native_presence() {
        let mut world = QualifiedBus::new("relink-unchanged-physical-location");
        let layout = one_session("start", "sess-A3");
        let metadata = relay_ops::enrollment::registrations(layout.view.as_ref().unwrap())
            .unwrap()
            .remove(0);
        let record = NativeRecord::new(metadata);
        let live = world.live(&record);
        let calls = world.owner.calls().len();
        let mut later = record.clone();
        later.metadata.last_seen_ms += 1000;
        later
            .metadata
            .place
            .as_mut()
            .unwrap()
            .herdr_ids
            .as_mut()
            .unwrap()
            .verified_at_ms += 1000;
        world.set_source(&later);
        let mut regs = vec![later.metadata.clone()];
        let mut state = WatcherState::default();
        refresh(&mut world, &FakeHerdr(Ok(layout)), &mut state, &mut regs)
            .0
            .unwrap();
        let current = world.state(&record);
        assert_eq!(current.pane, live.pane);
        assert_eq!(current.binding.native, live.binding.native);
        assert_eq!(world.transition(&current).source, "M16-T06");
        assert_eq!(
            &world.owner.calls()[calls..],
            &[relay_core::native_start::RegistrationObservationKind::NativePresence]
        );
        assert!(
            world
                .bus
                .relay
                .recent_moves(100)
                .unwrap()
                .entries
                .is_empty()
        );
        assert!(
            world
                .hash()
                .keys()
                .all(|field| !field.starts_with("scope-follow/"))
        );
    }

    #[test]
    #[trace("FR-1576-AC-4", "FR-043-AC-4")]
    fn unchanged_location_and_new_timestamp_cannot_replace_native_presence_or_policy() {
        for missing_policy in [false, true] {
            let mut world = QualifiedBus::new("relink-no-presence-authority");
            let layout = one_session("start", "sess-A3");
            let metadata = relay_ops::enrollment::registrations(layout.view.as_ref().unwrap())
                .unwrap()
                .remove(0);
            let record = NativeRecord::new(metadata);
            let live = world.live(&record);
            if missing_policy {
                let mut unapproved = policies();
                unapproved.registration.as_mut().unwrap().heartbeat = None;
                world.bus.relay = Relay::connect(&world.bus.url, Duration::from_secs(3))
                    .unwrap()
                    .with_prefix(world.bus.prefix.clone())
                    .with_machine_policies(unapproved)
                    .with_registration_owner(world.owner.clone());
            } else {
                world.native_v1();
            }
            let mut later = record.clone();
            later.metadata.last_seen_ms += 1000;
            later
                .metadata
                .place
                .as_mut()
                .unwrap()
                .herdr_ids
                .as_mut()
                .unwrap()
                .verified_at_ms += 1000;
            world.set_source(&later);
            let mut regs = vec![later.metadata];
            let (result, lines) = refresh(
                &mut world,
                &FakeHerdr(Ok(layout)),
                &mut WatcherState::default(),
                &mut regs,
            );
            if let Err(error) = result {
                assert!(
                    matches!(error, relay_core::Error::Machine(ref refusal) if refusal.code == RejectionCode::EvidenceUnknown)
                );
            }
            assert!(
                lines
                    .iter()
                    .any(|line| line.contains("owning registration observation refused"))
            );
            assert_eq!(world.state(&record), live);
            assert!(
                world
                    .bus
                    .relay
                    .recent_moves(100)
                    .unwrap()
                    .entries
                    .is_empty()
            );
            assert!(
                world
                    .hash()
                    .keys()
                    .all(|field| !field.starts_with("scope-follow/"))
            );
        }
    }

    #[test]
    #[trace("FR-043-AC-2", "FR-043-AC-6", "FR-1576-AC-4")]
    fn unqualified_relink_and_replacement_observations_log_once_and_preserve_the_committed_generation()
     {
        let mut world = QualifiedBus::new("relink-unknown");
        let record = record(&mut world, "native-unknown", "w1:p1", "work", "code");
        let live = world.live(&record);
        queue_original(&mut world, &record);
        let originals = custody(&mut world);
        let outputs = world.outboxes();
        world.native_v1();
        let moved = layout_with(
            &[("w2:p2", Some("native-unknown"))],
            &[("w2:p2", place("elsewhere", "plan"))],
        );
        let mut regs = vec![record.metadata.clone()];
        let mut reported = Reported::default();
        let mut lines = Vec::new();
        for _ in 0..3 {
            lines.extend(run_pass(&mut world, &moved, &mut regs, &mut reported).1);
        }
        assert_eq!(
            lines
                .iter()
                .filter(|line| line.contains("could not relink its registration"))
                .count(),
            1
        );
        let replaced = layout_with(
            &[("w1:p1", Some("different-native"))],
            &[("w1:p1", place("untrusted", "tab"))],
        );
        let mut lines = Vec::new();
        for _ in 0..3 {
            lines.extend(run_pass(&mut world, &replaced, &mut regs, &mut reported).1);
        }
        assert_eq!(
            lines
                .iter()
                .filter(|line| line.contains("could not record its replaced pane"))
                .count(),
            1
        );
        assert_eq!(world.state(&record), live);
        assert_eq!(world.outboxes(), outputs);
        assert!(
            world
                .bus
                .relay
                .panes_replaced(&[&record.metadata.name])
                .unwrap()
                .found
                .is_empty()
        );
        assert_eq!(custody(&mut world), originals);
    }

    #[test]
    #[trace("FR-043-AC-4", "FR-043-AC-6", "FR-1576-AC-4")]
    fn interrupted_relink_read_and_stale_snapshot_cannot_overwrite_the_qualified_original() {
        let mut world = QualifiedBus::new("relink-read-cut");
        let record = record(&mut world, "native-cut", "w1:p1", "work", "code");
        let live = world.live(&record);
        queue_original(&mut world, &record);
        let originals = custody(&mut world);
        let outputs = world.outboxes();
        let moved = candidate(&record, "w2:p2", "elsewhere", "plan");
        world.set_source(&moved);
        let proxy = FaultProxy::start(&world.bus.url, |command| {
            if command.starts_with("EVAL") {
                Fault::Cut
            } else {
                Fault::Forward
            }
        });
        let mut cut = relay_core::Relay::connect(&proxy.url, Duration::from_millis(400))
            .unwrap()
            .with_prefix(world.bus.prefix.clone())
            .with_machine_policies(policies())
            .with_registration_owner(world.owner.clone());
        let error = cut
            .relink_pane(
                &record.metadata,
                moved.metadata.herdr_pane.as_ref().unwrap(),
                moved.metadata.place.as_ref().unwrap(),
                5,
            )
            .unwrap_err();
        assert!(error.is_connection());
        drop(cut);
        drop(proxy);
        assert_eq!(world.state(&record), live);
        assert_eq!(world.outboxes(), outputs);
        assert_eq!(custody(&mut world), originals);
        let layout = layout_with(
            &[("w2:p2", Some("native-cut"))],
            &[("w2:p2", moved.metadata.place.clone().unwrap())],
        );
        let mut reported = Reported::default();
        let mut regs = vec![record.metadata.clone()];
        run_pass(&mut world, &layout, &mut regs, &mut reported);
        run_pass(&mut world, &layout, &mut regs, &mut reported);
        let committed = world.state(&record);
        assert_eq!(committed.binding.status, Status::Live);
        let original_outputs = world.outboxes();
        let mut stale = vec![record.metadata.clone()];
        let elsewhere = layout_with(
            &[("w3:p3", Some("native-cut"))],
            &[("w3:p3", place("another", "place"))],
        );
        assert!(
            run_pass(&mut world, &elsewhere, &mut stale, &mut Reported::default())
                .0
                .is_empty()
        );
        assert_eq!(world.state(&record), committed);
        assert_eq!(world.outboxes(), original_outputs);
        assert_eq!(custody(&mut world), originals);
    }

    #[test]
    #[trace("FR-043-AC-6", "FR-1576-AC-4", "FR-1575-AC-4")]
    fn unreadable_herdr_refresh_has_one_episode_and_preserves_actual_native_and_mail_custody() {
        let mut world = QualifiedBus::new("relink-herdr-failure");
        let record = record(&mut world, "native-layout", "w1:p1", "work", "code");
        let live = world.live(&record);
        queue_original(&mut world, &record);
        let originals = custody(&mut world);
        let outputs: Vec<_> = world
            .outboxes()
            .into_iter()
            .filter(|entry| {
                matches!(
                    entry.output,
                    MachineOutput::RegistrationEffect(_) | MachineOutput::RegistrationEvent(_)
                )
            })
            .collect();
        let calls = world.owner.calls().len();
        let mut state = WatcherState::default();
        let mut regs = vec![record.metadata.clone()];
        let mut lines = Vec::new();
        for _ in 0..3 {
            let (result, log) = refresh(&mut world, &FakeHerdr(Err(())), &mut state, &mut regs);
            result.unwrap();
            lines.extend(log);
        }
        assert_eq!(
            lines
                .iter()
                .filter(|line| line.contains("could not read herdr's layout"))
                .count(),
            1
        );
        assert_eq!(world.state(&record), live);
        assert_eq!(world.owner.calls().len(), calls);
        assert_eq!(
            world
                .outboxes()
                .into_iter()
                .filter(|entry| matches!(
                    entry.output,
                    MachineOutput::RegistrationEffect(_) | MachineOutput::RegistrationEvent(_)
                ))
                .collect::<Vec<_>>(),
            outputs
        );
        assert_eq!(custody(&mut world), originals);
    }

    #[test]
    #[trace("FR-043-AC-3", "FR-1576-AC-4", "FR-1575-AC-4")]
    fn qualified_recorded_moves_keep_native_identity_and_suppress_only_visible_renames_inside_the_gap()
     {
        let mut world = QualifiedBus::new("relink-recorded-flow");
        let initial = one_session("start", "sess-A3");
        let metadata = relay_ops::enrollment::registrations(initial.view.as_ref().unwrap())
            .unwrap()
            .remove(0);
        let mut record = NativeRecord::new(metadata);
        world.set_source(&record);
        let mut state = WatcherState::default();
        let mut regs = Vec::new();
        refresh(&mut world, &FakeHerdr(Ok(initial)), &mut state, &mut regs)
            .0
            .unwrap();
        let original = world.state(&record);
        queue_original(&mut world, &record);
        let originals = custody(&mut world);
        for snapshot in [
            "workspace-renamed",
            "tab-renamed",
            "pane-moved-same-workspace",
            "pane-moved-other-workspace",
        ] {
            let layout = one_session(snapshot, "sess-A3");
            record = observed_record(&record, &layout);
            world.set_source(&record);
            let (result, lines) = refresh(
                &mut world,
                &FakeHerdr(Ok(layout.clone())),
                &mut state,
                &mut regs,
            );
            assert!(result.is_ok(), "{snapshot}: {result:?}; {lines:?}");
            let current = world.state(&record);
            assert_eq!(current.binding.status, Status::Live);
            assert_eq!(current.binding.native, original.binding.native);
            assert_eq!(current.binding.queue, original.binding.queue);
            assert_eq!(
                current.binding.address,
                record.metadata.full_address().unwrap()
            );
            assert_eq!(
                world
                    .bus
                    .relay
                    .current_registration(&record.metadata.name)
                    .unwrap()
                    .unwrap()
                    .metadata
                    .herdr_pane,
                record.metadata.herdr_pane
            );
            let relay_core::DirectoryRead::Unique(proof) = world
                .bus
                .relay
                .directory_recipient(&current.binding.address)
                .unwrap()
            else {
                panic!("only actual complete current topology may authorize the moved address");
            };
            assert_eq!(proof.proof.binding.as_ref(), Some(&current.binding));
        }
        let diagnostics = world.bus.relay.recent_moves(100).unwrap().entries;
        assert_eq!(
            diagnostics
                .iter()
                .filter(|entry| entry.kind == MoveKind::Rename)
                .count(),
            1
        );
        assert_eq!(
            diagnostics
                .iter()
                .filter(|entry| entry.kind == MoveKind::Relink)
                .count(),
            1
        );
        let retained = world.outboxes();
        let layout = one_session("pane-moved-other-workspace", "sess-A3");
        for _ in 0..10 {
            refresh(
                &mut world,
                &FakeHerdr(Ok(layout.clone())),
                &mut state,
                &mut regs,
            )
            .0
            .unwrap();
        }
        assert_eq!(
            world.bus.relay.recent_moves(100).unwrap().entries,
            diagnostics
        );
        for original in retained {
            let mut current = world
                .bus
                .relay
                .machine_outbox(&original.identity)
                .unwrap()
                .unwrap();
            if original.acknowledgement.is_none()
                && let Some(acknowledgement) = &current.acknowledgement
            {
                assert!(
                    matches!(&original.output,
                    MachineOutput::RegistrationEffect(effect) if effect.kind == relay_core::registration::EffectKind::MarkPublicationDirty)
                        || matches!(&original.output, MachineOutput::DirectoryEffect(effect) if matches!(effect.kind,
                        relay_core::directory::EffectKind::MarkPublicationDirty | relay_core::directory::EffectKind::RequestRefresh))
                );
                assert_eq!(
                    original.consumer.as_ref().unwrap().id,
                    acknowledgement.identity.issuer
                );
                current.acknowledgement = None;
            }
            assert_eq!(
                current, original,
                "publication acknowledgment preserves the immutable original"
            );
        }
        assert_eq!(custody(&mut world), originals);
    }
}
