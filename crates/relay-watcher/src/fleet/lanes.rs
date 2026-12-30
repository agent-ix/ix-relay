//! This host's lanes (FR-069): every herdr pane that runs an agent plus every
//! lead registration of the host, keyed by address `server:workspace:tab`. The watcher
//! publishes facts about them; it does not classify them.

use std::collections::BTreeMap;

use ix_trace_rs::implements;
use relay_core::{Address, MachineName, Registration};
use relay_ops::find::{MachineView, join};

/// The most lanes exported per push; more are counted in `lane.dropped`.
pub const MAX_LANES: usize = 50;

/// One lane of this host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lane {
    /// `server:workspace:tab`, the join key of every lane series.
    pub address: String,
    /// herdr's status for the pane, when a pane was seen.
    pub herdr_status: Option<String>,
}

/// The lane registry of `machine`: the union by address of the agent panes in
/// `view` and the registrations of `machine` that have a place. Sorted by
/// address; a pane wins over a registration of the same address.
#[must_use]
#[implements("FR-069-AC-11")]
pub fn lanes_of(machine: &MachineName, view: &MachineView, regs: &[Registration]) -> Vec<Lane> {
    let mut by_address: BTreeMap<String, Lane> = BTreeMap::new();
    for row in join(std::slice::from_ref(view), regs) {
        if row.machine != *machine {
            continue;
        }
        let address = match (&row.workspace_label, &row.tab_label) {
            (Some(ws), Some(tab)) => Address::new(machine.as_str(), ws, Some(tab)).to_string(),
            _ => format!("{machine}:{}:{}", row.workspace_id, row.tab_id),
        };
        by_address.entry(address.clone()).or_insert(Lane {
            address,
            herdr_status: Some(row.herdr_status),
        });
    }
    for reg in regs.iter().filter(|r| r.machine == *machine) {
        let Some(place) = reg.verified_place() else {
            continue;
        };
        let address = place.tab_address(machine).to_string();
        by_address.entry(address.clone()).or_insert(Lane {
            address,
            herdr_status: None,
        });
    }
    by_address.into_values().collect()
}

#[cfg(test)]
mod tests {
    use ix_trace_rs::trace;
    use relay_ops::find::{HerdrAgent, HerdrTab, HerdrWorkspace};

    use super::*;

    fn view() -> MachineView {
        let agent = |pane: &str, tab: &str, kind: &str| HerdrAgent {
            kind: kind.into(),
            pane_id: pane.parse().unwrap(),
            tab_id: tab.parse().unwrap(),
            workspace_id: "w1".parse().unwrap(),
            status: "working".into(),
            session_name: None,
            session_id: None,
        };
        MachineView {
            machine: "hub".parse().unwrap(),
            agents: vec![
                agent("w1:p1", "w1:t1", "claude"),
                agent("w1:p2", "w1:t2", "codex"),
            ],
            workspaces: vec![HerdrWorkspace {
                workspace_id: "w1".parse().unwrap(),
                label: "QSL".into(),
                tab_count: 2,
            }],
            tabs: vec![
                HerdrTab {
                    tab_id: "w1:t1".parse().unwrap(),
                    label: "plan".into(),
                },
                HerdrTab {
                    tab_id: "w1:t2".parse().unwrap(),
                    label: "code".into(),
                },
            ],
            dropped: 0,
        }
    }

    fn reg(name: &str, machine: &str, workspace: &str, tab: &str) -> Registration {
        Registration {
            name: name.parse().unwrap(),
            machine: machine.parse().unwrap(),
            kind: "claude".into(),
            session_id: Some("session-one".parse().unwrap()),
            cwd: None,
            codex_home: None,
            herdr_pane: Some("w2:p1".parse().unwrap()),
            place: Some(relay_core::Place {
                workspace: workspace.into(),
                tab: tab.into(),
                herdr_ids: Some(relay_core::HerdrPlaceIds {
                    workspace: "w2".parse().unwrap(),
                    tab: "w2:t1".parse().unwrap(),
                    pane: "w2:p1".parse().unwrap(),
                    session_id: "session-one".parse().unwrap(),
                    verified_at_ms: 1,
                }),
            }),
            last_seen_ms: 0,
        }
    }

    #[trace("FR-069-AC-11")]
    #[test]
    fn tc_069_11_the_registry_is_the_union_of_panes_and_registrations_by_address() {
        let hub: MachineName = "hub".parse().unwrap();
        let regs = [
            reg("qsl-plan", "hub", "QSL", "plan"), // same address as a pane
            reg("only-reg", "hub", "EA", "review"), // verified registration outside the pane snapshot
            reg("elsewhere", "other", "QSL", "x"),  // another host
        ];
        let lanes = lanes_of(&hub, &view(), &regs);
        let addresses: Vec<&str> = lanes.iter().map(|l| l.address.as_str()).collect();
        assert_eq!(addresses, ["hub:EA:review", "hub:QSL:code", "hub:QSL:plan"]);
        let code = lanes.iter().find(|l| l.address == "hub:QSL:code").unwrap();
        assert_eq!(code.herdr_status.as_deref(), Some("working"));
        let review = lanes.iter().find(|l| l.address == "hub:EA:review").unwrap();
        assert!(review.herdr_status.is_none());
    }

    #[trace("FR-069-AC-11", "FR-047-AC-2", "FR-047-AC-4")]
    #[test]
    fn fleet_registration_labels_without_a_verified_session_do_not_publish_a_lane() {
        let machine = "hub".parse().unwrap();
        let mut legacy = reg("legacy", "hub", "old", "code");
        legacy.place.as_mut().unwrap().herdr_ids = None;
        let mut mismatch = reg("mismatch", "hub", "other", "code");
        mismatch.session_id = Some("different-session".parse().unwrap());
        let lanes = lanes_of(&machine, &view(), &[legacy, mismatch]);
        assert_eq!(
            lanes
                .iter()
                .map(|lane| lane.address.as_str())
                .collect::<Vec<_>>(),
            ["hub:QSL:code", "hub:QSL:plan"]
        );
    }
}
