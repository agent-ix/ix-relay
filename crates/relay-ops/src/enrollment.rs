//! Session-bound enrollment from current Herdr topology. No names or aliases.
use crate::find::{self, MachineView, RealFindHerdr};
use ix_trace_rs::implements;
use relay_core::{
    Address, AgentName, CLAUDE_KIND, MachineName, PaneId, Registration, Relay, SessionId,
};
use std::time::Duration;

/// Failure to verify a live lead or enroll its session.
pub type EnrollmentError = Box<dyn std::error::Error>;

/// Builds registrations only where Herdr provides an exact session association.
pub fn registrations(view: &MachineView) -> Result<Vec<Registration>, EnrollmentError> {
    if view.dropped != 0 {
        return Err(
            "Herdr topology contains undecodable entries; cannot verify a unique lead".into(),
        );
    }
    let places = find::places(view);
    let mut registrations = Vec::new();
    for agent in &view.agents {
        let Some(session) = &agent.session_id else {
            continue;
        };
        let Some(place) = places.get(&agent.pane_id) else {
            continue;
        };
        if place.tab.starts_with("esc-") {
            continue;
        }
        let address = place.tab_address(&view.machine);
        if validate_address(&address.to_string()).is_err() {
            continue;
        }
        registrations.push(Registration {
            name: AgentName::for_session(&view.machine, session),
            machine: view.machine.clone(),
            kind: agent.kind.clone(),
            session_id: Some(session.clone()),
            cwd: None,
            codex_home: None,
            herdr_pane: Some(agent.pane_id.clone()),
            place: Some(place.clone()),
            last_seen_ms: now_ms(),
        });
    }
    Ok(registrations)
}

/// Public lead addresses always contain exactly server, workspace, and tab.
pub fn validate_address(input: &str) -> Result<Address, EnrollmentError> {
    let parts: Vec<_> = input.split(':').collect();
    if parts.len() != 3
        || parts
            .iter()
            .any(|p| p.is_empty() || p.chars().any(char::is_control))
        || input.len() > relay_core::MAX_LABEL_BYTES
    {
        return Err(format!("invalid lead address {input:?}; use server:workspace:tab").into());
    }
    Ok(input.parse()?)
}

/// Submits a genuine session observation to the registration owner. Topology
/// metadata alone cannot admit a binding or prime a session's hook cache.
#[implements("FR-1576-AC-1", "FR-1576-AC-4")]
pub fn enroll(relay: &mut Relay, registration: &Registration) -> relay_core::Result<()> {
    let session =
        registration
            .session_id
            .clone()
            .ok_or_else(|| relay_core::Error::UnverifiedEnrollment {
                reason: "enrollment requires a genuine session".into(),
            })?;
    if registration.verified_place().is_none()
        || registration.name != AgentName::for_session(&registration.machine, &session)
    {
        return Err(relay_core::Error::UnverifiedEnrollment {
            reason: "enrollment requires a verified canonical session queue".into(),
        });
    }
    let previous = relay.agent(&registration.name)?;
    let registration = preserve_registered_codex_home(registration, previous.as_ref());
    relay.commit_identity(&relay_core::IdentityCommit {
        registration: Some(registration.clone()),
        session_name: Some((session, registration.name.clone())),
        ..Default::default()
    })?;
    Ok(())
}

fn preserve_registered_codex_home(
    registration: &Registration,
    previous: Option<&Registration>,
) -> Registration {
    let mut registration = registration.clone();
    if registration.kind == "codex"
        && registration.codex_home.is_none()
        && let Some(previous) = previous.filter(|previous| {
            previous.kind == registration.kind && previous.session_id == registration.session_id
        })
    {
        registration.codex_home = previous.codex_home.clone();
    }
    registration
}

/// Local session identity is proved by the live session ID, never a pane claim.
pub fn current(
    machine: &MachineName,
    session: &SessionId,
    timeout: Duration,
) -> Result<Registration, EnrollmentError> {
    current_with(
        &RealFindHerdr::new(),
        machine,
        session,
        timeout,
        std::env::var_os("CODEX_HOME"),
        std::env::var_os("HOME"),
    )
}

/// Resolve the same current-session enrollment with an explicit topology port
/// and the registering process's declared environment. This does not accept a
/// caller-created registration or infer another process's home.
#[implements("FR-075-AC-10")]
pub fn current_with(
    herdr: &impl find::FindHerdr,
    machine: &MachineName,
    session: &SessionId,
    timeout: Duration,
    codex_home: Option<std::ffi::OsString>,
    process_home: Option<std::ffi::OsString>,
) -> Result<Registration, EnrollmentError> {
    let view = find::gather_machine_view(herdr, None, machine, timeout)?;
    if view
        .agents
        .iter()
        .filter(|agent| agent.session_id.as_ref() == Some(session))
        .count()
        > 1
    {
        return Err("this session appears in multiple Herdr panes".into());
    }
    if let Some(agent) = view
        .agents
        .iter()
        .find(|agent| agent.session_id.as_ref() == Some(session))
        && let Some(place) = find::places(&view).get(&agent.pane_id)
    {
        validate_address(&place.tab_address(machine).to_string())?;
    }
    let live = registrations(&view)?;
    let mut matches = live
        .iter()
        .filter(|r| r.session_id.as_ref() == Some(session));
    let found = matches.next().ok_or("this session has no verified Herdr placement; start the terminal lead with codex --no-daemon")?;
    if matches.next().is_some() {
        return Err("this session appears in multiple Herdr panes".into());
    }
    if live
        .iter()
        .filter(|r| r.full_address() == found.full_address())
        .count()
        != 1
    {
        return Err("multiple live leads share this tab; use separate tabs".into());
    }
    let mut registration = found.clone();
    registration.codex_home = verified_codex_home(
        (&registration.kind == "codex")
            .then(|| declared_codex_home(codex_home, process_home))
            .flatten(),
    );
    Ok(registration)
}

/// The home that a Codex process with these variables uses: `CODEX_HOME`, or the standard
/// `~/.codex` without it. Its hooks inherit the variable, so for them unset means standard.
#[implements("FR-075-AC-10")]
fn declared_codex_home(
    codex_home: Option<std::ffi::OsString>,
    home: Option<std::ffi::OsString>,
) -> Option<std::ffi::OsString> {
    codex_home.or_else(|| home.map(|home| std::path::Path::new(&home).join(".codex").into()))
}

/// Resolve the home declared by the registering Codex process. Callers that
/// only observe another process's topology must leave this unset.
fn verified_codex_home(home: Option<std::ffi::OsString>) -> Option<std::path::PathBuf> {
    home.and_then(|home| std::path::PathBuf::from(home).canonicalize().ok())
        .filter(|home| home.is_dir())
}

/// Claim an explicitly named live pane for a distinct, socket-backed Claude
/// session. The operator's pane/address choice is the attachment assertion;
/// this function verifies both endpoints and never infers a window-to-job link.
#[implements("FR-074-AC-1", "FR-1576-AC-1")]
pub fn claim_socket_placement(
    relay: &mut Relay,
    machine: &MachineName,
    session: &SessionId,
    address: &Address,
    pane: &PaneId,
    timeout: Duration,
) -> Result<relay_core::registration::ReplacementIntent, EnrollmentError> {
    if address.server() != machine.as_str() || address.tab().is_none() || address.pane().is_some() {
        return Err("claim address must be this machine's server:workspace:tab address".into());
    }
    let view = find::gather_machine_view(&RealFindHerdr::new(), None, machine, timeout)?;
    if view.dropped != 0 {
        return Err("Herdr topology contains undecodable entries; cannot verify the pane".into());
    }
    if !view.agents.iter().any(|agent| &agent.pane_id == pane) {
        return Err("the named pane is not present in the current Herdr layout".into());
    }
    let place = find::places(&view)
        .remove(pane)
        .ok_or("the named pane has no verified workspace and tab")?;
    if place.tab_address(machine) != *address {
        return Err(format!(
            "the named pane currently resolves to {}, not {address}",
            place.tab_address(machine)
        )
        .into());
    }
    let pane_ref = relay_core::PaneRef::new(machine.clone(), pane.clone());
    let mut same_pane = relay.registrations_for_pane(&pane_ref)?;
    same_pane.retain(|r| r.full_address().as_ref() == Some(address));
    if same_pane.len() != 1 {
        return Err(
            "the named address must have exactly one prior registration in this pane".into(),
        );
    }
    let displaced = same_pane.remove(0);
    if displaced.session_id.as_ref() == Some(session) {
        return Err("the caller is already registered at this placement".into());
    }
    let named: Vec<_> = relay
        .agents()?
        .registrations
        .into_iter()
        .filter(|r| r.machine == *machine && r.full_address().as_ref() == Some(address))
        .collect();
    if named.len() != 1 || named[0] != displaced {
        return Err("the named address has multiple or conflicting registrations".into());
    }
    let claimed = Registration {
        name: AgentName::for_session(machine, session),
        machine: machine.clone(),
        kind: CLAUDE_KIND.to_owned(),
        session_id: Some(session.clone()),
        cwd: None,
        codex_home: None,
        herdr_pane: Some(pane.clone()),
        place: Some(place),
        last_seen_ms: now_ms(),
    };
    Ok(relay.claim_socket_placement(&displaced, &claimed)?)
}

/// Requests the owning watcher's next local topology observation. The watcher
/// supplies publication authority; a resolver cannot gather or publish it.
#[implements("FR-1575-AC-1", "FR-1575-AC-4")]
pub fn refresh_local_directory(
    relay: &mut Relay,
    machine: &MachineName,
) -> Result<(), EnrollmentError> {
    relay.request_directory_refresh(machine)?;
    Ok(())
}

/// Returns the directory authority's current result. An unavailable result
/// requests the owning watcher without creating a separate wait deadline.
#[implements("FR-1575-AC-1", "FR-1575-AC-2", "FR-1575-AC-4")]
pub fn recipient(
    relay: &mut Relay,
    local: &MachineName,
    address: &Address,
) -> Result<relay_core::DirectoryRecipient, EnrollmentError> {
    validate_address(&address.to_string())?;
    let machine: MachineName = address.server().parse()?;
    match relay.directory_recipient(address)? {
        relay_core::DirectoryRead::Unique(recipient) => Ok(*recipient),
        relay_core::DirectoryRead::Ambiguous => {
            Err(format!("multiple live leads at {address}; use separate tabs").into())
        }
        relay_core::DirectoryRead::Absent | relay_core::DirectoryRead::Unavailable => {
            if machine == *local {
                refresh_local_directory(relay, local)?;
            } else {
                relay.request_directory_refresh(&machine)?;
            }
            Err(format!("no fresh verified relay directory entry for {address}; destination watcher on {machine} must refresh its local Herdr topology; nothing queued").into())
        }
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test fixtures")]
mod tests {
    use ix_trace_rs::trace;

    use super::*;

    struct EnrollmentRunner {
        session: SessionId,
        fail: bool,
    }

    impl herdr_cli::ProcessRunner for EnrollmentRunner {
        fn run(
            &self,
            program: &str,
            args: &[&str],
            _: Duration,
        ) -> Result<herdr_cli::Output, herdr_cli::ProcessError> {
            assert_eq!(program, "herdr");
            if self.fail {
                return Err(herdr_cli::ProcessError::Spawn {
                    program: program.into(),
                    reason: "fixture unavailable".into(),
                });
            }
            let result = match args {
                ["agent", "list"] => serde_json::json!({"agents":[{
                    "agent":"codex", "pane_id":"w1:p1", "tab_id":"w1:t1", "workspace_id":"w1",
                    "agent_status":"idle", "agent_session":{"kind":"id", "value":self.session}}]}),
                ["workspace", "list"] => serde_json::json!({"workspaces":[{
                    "workspace_id":"w1", "label":"work", "tab_count":1}]}),
                ["tab", "list"] => {
                    serde_json::json!({"tabs":[{"tab_id":"w1:t1", "label":"code"}]})
                }
                other => panic!("unexpected enrollment producer call: {other:?}"),
            };
            Ok(herdr_cli::Output {
                status_code: 0,
                success: true,
                stdout: serde_json::to_vec(&serde_json::json!({"result":result})).unwrap(),
                stderr: Vec::new(),
            })
        }
    }

    #[test]
    #[trace("FR-075-AC-10")]
    fn current_observes_declared_and_standard_home_without_admitting_a_registration() {
        for explicit in [false, true] {
            let process_home = tempfile::tempdir().unwrap();
            let standard = process_home.path().join(".codex");
            std::fs::create_dir(&standard).unwrap();
            let private = tempfile::tempdir().unwrap();
            let session: SessionId = format!("enrollment-{}-{explicit}", std::process::id())
                .parse()
                .unwrap();
            let machine: MachineName = "fixture".parse().unwrap();
            let herdr = RealFindHerdr::with_runner(EnrollmentRunner {
                session: session.clone(),
                fail: false,
            });
            let registration = current_with(
                &herdr,
                &machine,
                &session,
                Duration::from_secs(2),
                explicit.then(|| private.path().as_os_str().to_owned()),
                Some(process_home.path().as_os_str().to_owned()),
            )
            .unwrap();
            let expected = if explicit { private.path() } else { &standard }
                .canonicalize()
                .unwrap();
            assert_eq!(registration.codex_home.as_ref(), Some(&expected));
            let view =
                find::gather_machine_view(&herdr, None, &machine, Duration::from_secs(2)).unwrap();
            let refresh = registrations(&view).unwrap().remove(0);
            assert!(refresh.codex_home.is_none());
            assert_eq!(
                preserve_registered_codex_home(&refresh, Some(&registration))
                    .codex_home
                    .as_ref(),
                Some(&expected)
            );
            let failed = RealFindHerdr::with_runner(EnrollmentRunner {
                session: session.clone(),
                fail: true,
            });
            assert!(
                current_with(
                    &failed,
                    &machine,
                    &session,
                    Duration::from_secs(2),
                    None,
                    None
                )
                .is_err()
            );
        }
    }

    #[test]
    fn verified_codex_home_requires_an_existing_directory_and_canonicalizes_it() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join(".");
        assert_eq!(
            verified_codex_home(Some(path.into_os_string())),
            Some(home.path().canonicalize().unwrap())
        );
        assert_eq!(verified_codex_home(None), None);
        assert_eq!(
            verified_codex_home(Some(home.path().join("missing").into_os_string())),
            None
        );
    }

    #[test]
    #[trace("FR-075-AC-10")]
    fn a_codex_process_without_codex_home_declares_the_standard_home() {
        let user = tempfile::tempdir().unwrap();
        let standard = user.path().join(".codex");
        std::fs::create_dir(&standard).unwrap();
        let home = || Some(user.path().as_os_str().to_owned());
        assert_eq!(
            verified_codex_home(declared_codex_home(None, home())),
            Some(standard.canonicalize().unwrap())
        );
        let own = tempfile::tempdir().unwrap();
        assert_eq!(
            verified_codex_home(declared_codex_home(
                Some(own.path().as_os_str().to_owned()),
                home()
            )),
            Some(own.path().canonicalize().unwrap())
        );
        assert_eq!(declared_codex_home(None, None), None);
    }

    #[test]
    #[trace("FR-075-AC-10")]
    fn topology_observation_keeps_home_only_for_the_same_registered_session() {
        let session: SessionId = "codex-refresh-session".parse().unwrap();
        let view = MachineView {
            machine: "host-b".parse().unwrap(),
            dropped: 0,
            agents: vec![find::HerdrAgent {
                kind: "codex".into(),
                pane_id: "w1:p1".parse().unwrap(),
                tab_id: "w1:t1".parse().unwrap(),
                workspace_id: "w1".parse().unwrap(),
                status: "idle".into(),
                session_name: Some("codex-refresh-session".into()),
                session_id: Some(session),
            }],
            workspaces: vec![find::HerdrWorkspace {
                workspace_id: "w1".parse().unwrap(),
                label: "Dev".into(),
                tab_count: 1,
            }],
            tabs: vec![find::HerdrTab {
                tab_id: "w1:t1".parse().unwrap(),
                label: "lane".into(),
            }],
        };
        let observation = registrations(&view).unwrap().remove(0);
        let mut previous = observation.clone();
        previous.codex_home = Some("/registered/codex-home".into());
        let preserved = preserve_registered_codex_home(&observation, Some(&previous));
        assert_eq!(
            preserved.codex_home.as_deref(),
            Some(std::path::Path::new("/registered/codex-home"))
        );
        previous.session_id = Some("another-native-session".parse().unwrap());
        assert!(
            preserve_registered_codex_home(&observation, Some(&previous))
                .codex_home
                .is_none()
        );
        previous.session_id = observation.session_id.clone();
        previous.kind = "claude".into();
        assert!(
            preserve_registered_codex_home(&observation, Some(&previous))
                .codex_home
                .is_none()
        );
    }

    #[test]
    #[trace("FR-1576-AC-4")]
    fn native_v1_enrollment_refuses_without_generation_and_writes_no_registration() {
        let mut bus = relay_test_support::Bus::connect("enrollment-native-v1-refusal").unwrap();
        let machine: MachineName = "fixture".parse().unwrap();
        let session: SessionId = "unqualified-native-v1-session".parse().unwrap();
        let herdr = RealFindHerdr::with_runner(EnrollmentRunner {
            session: session.clone(),
            fail: false,
        });
        let registration = current_with(
            &herdr,
            &machine,
            &session,
            Duration::from_secs(2),
            None,
            None,
        )
        .unwrap();
        let error = enroll(&mut bus.relay, &registration).unwrap_err();
        let relay_core::Error::Machine(rejection) = error else {
            panic!("native v1 must return a typed machine refusal: {error:?}");
        };
        assert_eq!(
            rejection.code,
            relay_core::machine::RejectionCode::EvidenceUnknown
        );
        assert!(rejection.gaps.iter().any(|gap| {
            gap.cause == "native_generation_not_produced_by_v1"
                && gap.owner == "M26 native execution owner (SWM-1655)"
        }));
        assert!(bus.relay.agent(&registration.name).unwrap().is_none());
        assert!(bus.relay.agents().unwrap().registrations.is_empty());
        assert!(
            matches!(bus.relay.directory_available(&machine), Err(relay_core::Error::Machine(ref refusal)) if refusal.code == relay_core::machine::RejectionCode::EvidenceUnknown)
        );
        assert!(!bus.keys().iter().any(|key| key.contains("session:")));
    }

    #[test]
    #[trace("FR-1575-AC-2", "FR-1575-AC-4")]
    fn missing_refresh_policy_refuses_without_local_enrollment_or_publication() {
        let mut bus =
            relay_test_support::Bus::connect("enrollment-refresh-policy-refusal").unwrap();
        let local: MachineName = "fixture".parse().unwrap();
        let remote: MachineName = "other-fixture".parse().unwrap();
        let error = refresh_local_directory(&mut bus.relay, &local).unwrap_err();
        assert!(matches!(
            error.downcast_ref::<relay_core::Error>(),
            Some(relay_core::Error::Machine(rejection))
                if rejection.code == relay_core::machine::RejectionCode::EvidenceUnknown
        ));
        for machine in [&local, &remote] {
            let address: Address = format!("{machine}:work:code").parse().unwrap();
            let error = recipient(&mut bus.relay, &local, &address).unwrap_err();
            assert!(matches!(
                error.downcast_ref::<relay_core::Error>(),
                Some(relay_core::Error::Machine(rejection))
                    if rejection.code == relay_core::machine::RejectionCode::EvidenceUnknown
            ));
            assert!(
                matches!(bus.relay.directory_available(machine), Err(relay_core::Error::Machine(ref refusal)) if refusal.code == relay_core::machine::RejectionCode::EvidenceUnknown)
            );
        }
        assert!(bus.relay.agents().unwrap().registrations.is_empty());
    }

    #[test]
    #[trace("FR-1575-AC-4")]
    fn recipient_rejects_noncanonical_address_before_creating_lookup_or_refresh() {
        let mut bus = relay_test_support::Bus::connect("enrollment-invalid-address").unwrap();
        let before = bus.keys();
        let error = validate_address("fixture:work").unwrap_err();
        assert!(error.to_string().contains("use server:workspace:tab"));
        assert_eq!(bus.keys(), before);
    }

    #[test]
    fn directory_preserves_harness_kind_and_requires_genuine_session_for_every_adapter() {
        for kind in ["claude", "codex", "opencode"] {
            let session: SessionId = format!("{kind}-genuine-session").parse().unwrap();
            let mut view = MachineView {
                machine: "host-b".parse().unwrap(),
                dropped: 0,
                agents: vec![find::HerdrAgent {
                    kind: kind.into(),
                    pane_id: "w1:p1".parse().unwrap(),
                    tab_id: "w1:t1".parse().unwrap(),
                    workspace_id: "w1".parse().unwrap(),
                    status: "idle".into(),
                    session_name: Some("legacy-alias".into()),
                    session_id: Some(session.clone()),
                }],
                workspaces: vec![find::HerdrWorkspace {
                    workspace_id: "w1".parse().unwrap(),
                    label: "IR".into(),
                    tab_count: 1,
                }],
                tabs: vec![find::HerdrTab {
                    tab_id: "w1:t1".parse().unwrap(),
                    label: "plan".into(),
                }],
            };
            let entries = registrations(&view).unwrap();
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].kind, kind);
            assert_eq!(entries[0].session_id, Some(session));
            assert_eq!(
                entries[0].full_address().unwrap().to_string(),
                "host-b:IR:plan"
            );
            view.agents[0].session_id = None;
            assert!(registrations(&view).unwrap().is_empty());
        }
    }
}
