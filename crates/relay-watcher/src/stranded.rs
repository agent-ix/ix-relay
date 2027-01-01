//! Mail stranded in the inbox of a registration whose session left its pane
//! (FR-053).
//!
//! Once per place-refresh period, from the `agent list` that refresh already
//! read, [`pass`] looks at each local registration with a pane, a session id and
//! queued mail whose pane no longer hosts its session:
//!
//! - exactly one other registration of the machine has its address, and herdr
//!   verifies that registration's session in its pane: the mail moves to that
//!   registration ([`Relay::forward_stranded`]), marked as sent to a prior session;
//! - none does and the registration is old enough for the pruning rule: the mail
//!   moves to the dead-letter list and the registration is pruned
//!   ([`Relay::dead_letter_stranded`]), so that mail never waits for a session
//!   that never registers;
//! - anything else (more than one registration has the address, the holder's
//!   session is not verified yet, the registration is too young): nothing moves.
//!
//! A pane that hosts its session, an answer from herdr that lists nothing or names
//! no session for the pane, a registration without a session or a pane, and every
//! registration of another machine are never touched. Both moves are
//! compare-and-sets against the registrations the pass read, so a lead pruned or
//! registered again meanwhile stays as it is.

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::PathBuf,
};

use ix_trace_rs::implements;
use relay_core::{Address, AgentName, Buried, MachineName, Registration, Relay};

use crate::{
    herdr::Layout,
    relink::{Verdict, judge, pane_has_current_location},
};

/// File name, inside [`relay_core::config::state_dir`], of the addresses the pass keeps
/// across a restart.
pub const FILE_NAME: &str = "stranded-addresses.json";

/// What the pass remembers between place refreshes.
#[derive(Debug, Default)]
pub struct Stranded {
    /// Where each local lead last verifiably sat. A registration whose session left
    /// its pane loses its recorded place in the same refresh that finds it gone, so
    /// this is the only record of the address its mail was written to when the
    /// session is gone (when it was replaced, herdr's layout names the address).
    /// One entry per registered lead at most.
    addresses: HashMap<AgentName, Address>,
    /// Where `addresses` is kept so a restart does not forget them: a lead name to its
    /// address, rewritten whenever they change. `None` keeps them in memory only.
    file: Option<PathBuf>,
    /// Leads left alone by the next pass: sessions known to be alive while herdr's
    /// listing cannot be relied on.
    spared: HashSet<AgentName>,
    /// Leads whose last move failed for a lasting reason, reported once.
    trouble: HashSet<AgentName>,
}

/// How a registration's session left its pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Left {
    /// The pane hosts another session.
    Replaced,
    /// herdr lists no agent in the pane and no pane hosting the session.
    Gone,
}

/// Whether, and how, the listing shows `reg`'s session to have left its pane. `None`
/// for a session that is home and for everything herdr's answer leaves unknown.
#[implements("FR-074-AC-1")]
fn left(reg: &Registration, layout: &Layout) -> Option<Left> {
    let (session, pane) = (reg.session_id.as_ref()?, reg.herdr_pane.as_ref()?);
    // herdr listed no agent at all (it is restarting): everything is unknown.
    if layout.sessions.is_empty() {
        return None;
    }
    match judge(session, pane, &layout.sessions) {
        Verdict::Replaced => Some(Left::Replaced),
        Verdict::Unknown
            if !layout.sessions.contains_key(pane)
                && !layout
                    .sessions
                    .values()
                    .any(|s| s.as_ref() == Some(session)) =>
        {
            Some(Left::Gone)
        }
        Verdict::Alive | Verdict::Relink(_) | Verdict::Ambiguous | Verdict::Unknown => None,
    }
}

/// What the registrations of `machine` other than `stranded` say about who holds
/// `address` now.
enum Holder<'a> {
    /// No registration has the address.
    None,
    /// Exactly one does, and herdr verifies its session in its pane.
    Verified(&'a Registration),
    /// One that herdr does not verify (yet), or more than one: not resolved by guessing.
    Unresolved,
}

fn holder<'a>(
    stranded: &Registration,
    address: &Address,
    regs: &'a [Registration],
    layout: &Layout,
) -> Holder<'a> {
    let mut sharing = regs.iter().filter(|r| {
        r.machine == stranded.machine
            && r.name != stranded.name
            && r.full_address().is_some_and(|a| a == *address)
    });
    match (sharing.next(), sharing.next()) {
        (None, _) => Holder::None,
        (Some(one), None) if pane_has_current_location(one, layout) => Holder::Verified(one),
        _ => Holder::Unresolved,
    }
}

impl Stranded {
    /// A pass that keeps its remembered addresses in `file`, starting from what the file
    /// holds (nothing, when it is missing or unreadable).
    #[must_use]
    pub fn persisted(file: PathBuf) -> Self {
        let saved: HashMap<String, String> = fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let addresses = saved
            .into_iter()
            .filter_map(|(lead, address)| Some((lead.parse().ok()?, address.parse().ok()?)))
            .collect();
        Self {
            addresses,
            file: Some(file),
            spared: HashSet::new(),
            trouble: HashSet::new(),
        }
    }

    /// The leads the next pass leaves alone.
    pub fn spare(&mut self, leads: HashSet<AgentName>) {
        self.spared = leads;
    }

    /// Remembers the address of each lead on `machine` that has one now: called by
    /// the refresh before it drops the places of registrations whose session left.
    pub fn observe(&mut self, regs: &[Registration], machine: &MachineName) {
        let before = self.addresses.clone();
        for reg in regs.iter().filter(|r| r.machine == *machine) {
            if let Some(address) = reg.full_address() {
                self.addresses.insert(reg.name.clone(), address);
            }
        }
        self.addresses
            .retain(|name, _| regs.iter().any(|r| r.name == *name));
        self.trouble
            .retain(|name| regs.iter().any(|r| r.name == *name));
        if self.addresses != before {
            self.save();
        }
    }

    /// Writes the addresses to the file, atomically. A failure is not fatal: the
    /// addresses stay in memory and the next change tries again.
    fn save(&self) {
        let Some(file) = &self.file else { return };
        let saved: std::collections::BTreeMap<&str, String> = self
            .addresses
            .iter()
            .map(|(lead, address)| (lead.as_str(), address.to_string()))
            .collect();
        let write = || -> std::io::Result<()> {
            if let Some(dir) = file.parent() {
                fs::create_dir_all(dir)?;
            }
            let mut tmp = file.clone().into_os_string();
            tmp.push(format!(".{}.tmp", std::process::id()));
            fs::write(
                &tmp,
                serde_json::to_vec(&saved).map_err(std::io::Error::other)?,
            )?;
            fs::rename(&tmp, file)
        };
        if let Err(e) = write() {
            eprintln!("relay-watcher: could not keep stranded-mail addresses: {e}");
        }
    }
}

/// The address `reg`'s mail was written to. When its session was replaced the pane now
/// hosts another session whose place herdr just listed, and that is the address; else
/// the last one remembered.
fn address_of(
    reg: &Registration,
    how: Left,
    layout: &Layout,
    remembered: &HashMap<AgentName, Address>,
) -> Option<Address> {
    let current = || {
        let place = layout.places.get(reg.herdr_pane.as_ref()?)?;
        Some(place.tab_address(&reg.machine))
    };
    match how {
        Left::Replaced => current().or_else(|| remembered.get(&reg.name).cloned()),
        Left::Gone => remembered.get(&reg.name).cloned(),
    }
}

/// Runs the pass over the registrations of `machine` in `regs`, removing from
/// `regs` the ones it pruned (so the rest of the tick does not act on them).
///
/// A failure of one lead's move is logged once per episode; only a
/// connection-level Redis error is returned, so the tick ends and Redis is dialled
/// again.
///
/// # Errors
///
/// A connection-level Redis error.
#[implements("FR-074-AC-1")]
pub fn pass(
    state: &mut Stranded,
    relay: &mut Relay,
    layout: &Layout,
    regs: &mut Vec<Registration>,
    machine: &MachineName,
    log: &mut impl FnMut(String),
) -> relay_core::Result<()> {
    let candidates: Vec<(Registration, Left)> = regs
        .iter()
        .filter(|r| r.machine == *machine)
        .filter(|r| !state.spared.contains(&r.name))
        .filter_map(|r| Some((r.clone(), left(r, layout)?)))
        .collect();
    if candidates.is_empty() {
        return Ok(());
    }
    let names: Vec<&AgentName> = candidates.iter().map(|(r, _)| &r.name).collect();
    let lens = relay.inbox_lens(&names)?;
    let mut pruned = Vec::new();
    for ((reg, how), len) in candidates.iter().zip(lens) {
        if !matches!(len, Ok(n) if n > 0) {
            continue;
        }
        let address = address_of(reg, *how, layout, &state.addresses);
        let verdict = match address.map(|a| holder(reg, &a, regs, layout)) {
            Some(Holder::Verified(to)) => Move::Forward(to),
            Some(Holder::Unresolved) => continue,
            // Nobody has the address, or it is no longer known: the mail waits only
            // as long as the pruning rule makes a registration wait.
            Some(Holder::None) | None => Move::Bury,
        };
        let done = match verdict {
            Move::Forward(to) => forward(relay, reg, to, *how, log),
            Move::Bury => bury(relay, reg, *how, log),
        };
        match done {
            Ok(Done::Pruned) => pruned.push(reg.name.clone()),
            Ok(Done::Kept) => {
                state.trouble.remove(&reg.name);
            }
            Err(e) if e.is_connection() => return Err(e),
            Err(e) => {
                if state.trouble.insert(reg.name.clone()) {
                    log(format!(
                        "{}: could not move its stranded mail: {e}",
                        reg.name
                    ));
                }
            }
        }
    }
    regs.retain(|r| !pruned.contains(&r.name));
    Ok(())
}

enum Move<'a> {
    Forward(&'a Registration),
    Bury,
}

enum Done {
    /// The registration is gone from the bus.
    Pruned,
    /// The registration stays (it was forwarded from, or nothing changed).
    Kept,
}

fn forward(
    relay: &mut Relay,
    from: &Registration,
    to: &Registration,
    how: Left,
    log: &mut impl FnMut(String),
) -> relay_core::Result<Done> {
    if let Some(moved) = relay.forward_stranded(from, to)?
        && moved > 0
    {
        log(format!(
            "{}: its session {} its pane; forwarded {moved} queued message(s) to {}, which \
             now holds the address",
            from.name,
            match how {
                Left::Replaced => "was replaced in",
                Left::Gone => "is gone from",
            },
            to.name
        ));
    }
    Ok(Done::Kept)
}

fn bury(
    relay: &mut Relay,
    reg: &Registration,
    how: Left,
    log: &mut impl FnMut(String),
) -> relay_core::Result<Done> {
    match relay.dead_letter_stranded(reg)? {
        Buried::Done(moved) => {
            if moved > 0 {
                log(format!(
                    "{}: its session {} its pane and no registration holds its address; \
                     dead-lettered {moved} queued message(s), reason recipient-pruned",
                    reg.name,
                    match how {
                        Left::Replaced => "was replaced in",
                        Left::Gone => "is gone from",
                    },
                ));
            }
            log(format!("{}: stranded registration pruned", reg.name));
            Ok(Done::Pruned)
        }
        Buried::Changed | Buried::InFlight => Ok(Done::Kept),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ix_trace_rs::trace;
    use relay_core::{
        Claim, Message, Popper, Target,
        machine::{Output, RegistrationStatus as Status},
        registration::{EffectKind as F, EmissionKind as O},
    };
    use std::{collections::BTreeMap, num::NonZeroUsize};

    /// Shared synthetic owner-port component evidence, not native-platform proof.
    pub(crate) mod fixture {
        use redis::Commands;
        use relay_core::{
            AgentName, IdentityCommit, Registration, Relay,
            config::MachinePolicies,
            directory,
            machine::{
                Actor, AuthorityEvidence, DurationPolicy, EvidenceGap, EvidenceRef, GenerationRef,
                IdentityRef, OutboxRecord, Output, RegistrationStatus as Status, SPEC_REVISION,
            },
            native_start::{
                RegistrationAdmission, RegistrationObservation,
                RegistrationObservationKind as Purpose, RegistrationOwnerPort,
            },
            registration::{
                BusinessRequest, Coverage, EffectKind as F, Event, Evidence, HeartbeatEvidence,
                Holder, HomeEvidence, Kind, NativeEvidence, Policy, ReplacementObservationEvidence,
                ReplacementRequest, RoleOwner, StartEvidence, State, TopologyEvidence,
            },
        };
        use relay_test_support::Bus;
        use std::{
            collections::BTreeMap,
            sync::{Arc, Mutex},
            time::Duration,
        };
        use uuid::Uuid;
        pub(crate) fn id(kind: &str, issuer: &str, value: &str) -> IdentityRef {
            IdentityRef {
                kind: kind.into(),
                issuer: issuer.into(),
                id: value.into(),
            }
        }
        pub(crate) fn owner(name: &str) -> IdentityRef {
            id("authority", "synthetic-watcher-root", name)
        }
        fn duration(name: &str) -> DurationPolicy {
            DurationPolicy {
                identity: id("duration", "policy-owner", name),
                approval: id("approval", "policy-owner", name),
                model_revision: SPEC_REVISION.into(),
                duration_ms: 60_000,
            }
        }
        pub(crate) fn policies() -> MachinePolicies {
            MachinePolicies {
                registration: Some(Policy {
                    model_revision: SPEC_REVISION.into(),
                    scope: id("scope", "relay-owner", "qualified-watcher"),
                    roles: [
                        Actor::NativeHook,
                        Actor::NativeOwner,
                        Actor::Watcher,
                        Actor::Clock,
                    ]
                    .into_iter()
                    .map(|role| RoleOwner {
                        role,
                        identity: owner(&format!("{role:?}-authority")),
                    })
                    .collect(),
                    native_owner: Some(owner("native-owner")),
                    start_owner: Some(owner("start-owner")),
                    launcher_owner: Some(owner("launcher-owner")),
                    topology_owner: Some(owner("topology-owner")),
                    home_owner: Some(owner("home-owner")),
                    home_qualifications: vec![id(
                        "qualification",
                        "policy-owner",
                        "synthetic-home",
                    )],
                    registration_owner: Some(owner("relay-owner")),
                    operator_owner: Some(owner("operator-owner")),
                    custody_owner: Some(owner("custody-owner")),
                    lane_owner: Some(owner("lane-owner")),
                    clock_authority: Some(owner("redis-clock")),
                    clock_domain: Some("qualified-watcher-clock".into()),
                    policy_owner: Some(owner("policy-owner")),
                    verification: Some(duration("P17")),
                    relink: Some(duration("P17-relink")),
                    heartbeat: Some(duration("P15")),
                    stale: Some(duration("P16")),
                    displaced: Some(duration("displaced")),
                }),
                directory: Some(directory::Policy {
                    model_revision: Some(SPEC_REVISION.into()),
                    watcher: Some(owner("directory-watcher")),
                    resolver: Some(owner("directory-resolver")),
                    clock: Some(owner("redis-clock")),
                    clock_domain: Some("qualified-watcher-clock".into()),
                    registration_authority: Some(owner("relay-owner")),
                    topology_owner: Some(owner("topology-owner")),
                    policy_owner: Some(owner("policy-owner")),
                    publication_lease: Some(duration("P13")),
                    refresh: Some(duration("P14")),
                }),
            }
        }
        #[derive(Clone)]
        pub(crate) struct NativeRecord {
            pub(crate) metadata: Registration,
            pub(crate) subject: IdentityRef,
            pub(crate) native: GenerationRef,
            pub(crate) request: BusinessRequest,
            pub(crate) process: IdentityRef,
            pub(crate) thread: IdentityRef,
        }
        impl NativeRecord {
            /// Metadata supplies independently observed session/pane/place;
            /// generation and original record identities are issued separately.
            pub(crate) fn new(mut metadata: Registration) -> Self {
                let session = metadata
                    .session_id
                    .as_ref()
                    .expect("qualified fixture requires a native session");
                metadata.name = AgentName::for_session(&metadata.machine, session);
                if metadata.kind == "codex" {
                    metadata.codex_home = Some("/synthetic/qualified-watcher/home".into());
                }
                let native = GenerationRef {
                    subject: id("native_session", "native-owner", session.as_str()),
                    generation: id(
                        "native_generation",
                        "native-owner",
                        &Uuid::new_v4().to_string(),
                    ),
                };
                Self {
                    subject: id("registration", "relay-owner", &Uuid::new_v4().to_string()),
                    request: BusinessRequest {
                        original: id(
                            "original_request",
                            "native-owner",
                            &Uuid::new_v4().to_string(),
                        ),
                        scope: policies().registration.expect("synthetic policy").scope,
                        address: metadata.full_address().expect("qualified observed place"),
                        native: native.clone(),
                        declared_home: "/synthetic/qualified-watcher/home".into(),
                        correlation: id(
                            "native_start",
                            "native-owner",
                            &Uuid::new_v4().to_string(),
                        ),
                        topology: id("topology", "topology-owner", &Uuid::new_v4().to_string()),
                    },
                    metadata,
                    native,
                    process: id("process", "native-owner", &Uuid::new_v4().to_string()),
                    thread: id("thread", "native-owner", &Uuid::new_v4().to_string()),
                }
            }
        }
        #[derive(Clone)]
        struct ReplacementSource {
            request: ReplacementRequest,
            native: NativeEvidence,
            topology: TopologyEvidence,
        }
        #[derive(Default)]
        pub(crate) struct Owner {
            records: Mutex<BTreeMap<String, NativeRecord>>,
            replacements: Mutex<BTreeMap<IdentityRef, ReplacementSource>>,
            calls: Mutex<Vec<Purpose>>,
        }
        impl Owner {
            pub(crate) fn set_source(&self, record: &NativeRecord) {
                self.records
                    .lock()
                    .expect("independent native source")
                    .insert(record.native.subject.id.clone(), record.clone());
            }
            pub(crate) fn calls(&self) -> Vec<Purpose> {
                self.calls.lock().expect("actual owner calls").clone()
            }
        }
        fn same_metadata(source: &Registration, observed: &Registration) -> bool {
            let normalize = |metadata: &Registration| {
                let mut metadata = metadata.clone();
                metadata.last_seen_ms = 0;
                if let Some(ids) = metadata
                    .place
                    .as_mut()
                    .and_then(|place| place.herdr_ids.as_mut())
                {
                    ids.verified_at_ms = 0;
                }
                metadata
            };
            // Diagnostic capture times cannot qualify native identity or location.
            normalize(source) == normalize(observed)
        }
        impl RegistrationOwnerPort for Owner {
            fn qualify(
                &self,
                observation: &RegistrationObservation,
                current: Option<&State>,
            ) -> Result<RegistrationAdmission, EvidenceGap> {
                self.calls
                    .lock()
                    .expect("actual owner calls")
                    .push(observation.purpose);
                let gap = |cause: &str| EvidenceGap {
                    cause: cause.into(),
                    owner: "qualified synthetic watcher owner".into(),
                    subject: current.map(|state| state.binding.identity.clone()),
                };
                let records = self.records.lock().expect("independent native sources");
                let record = observation
                    .registration
                    .session_id
                    .as_ref()
                    .and_then(|session| records.get(session.as_str()))
                    .filter(|record| same_metadata(&record.metadata, &observation.registration))
                    .ok_or_else(|| gap("native_metadata_not_qualified"))?;
                if current.is_some_and(|state| {
                    state.binding.identity != record.subject
                        || state.binding.native != record.native
                }) {
                    return Err(gap("native_generation_changed"));
                }
                let replacement = self
                    .replacements
                    .lock()
                    .expect("independent replacement observation")
                    .get(&record.subject)
                    .cloned();
                let moved = current.is_some_and(|state| {
                    record.metadata.full_address().as_ref() != Some(&state.binding.address)
                        || relay_core::registration::pane_projection(&record.metadata)
                            .ok()
                            .as_ref()
                            != Some(&state.pane)
                });
                let (kind, actor) = match (
                    observation.purpose,
                    current.map(|state| state.binding.status),
                ) {
                    (Purpose::NativeStart, None) => {
                        (Kind::RegistrationRequested, Actor::NativeHook)
                    }
                    (Purpose::NativeStart, Some(Status::Verified)) => {
                        (Kind::NativeSessionStarted, Actor::NativeOwner)
                    }
                    (Purpose::Topology, Some(Status::Pending)) => {
                        (Kind::RegistrationVerified, Actor::Watcher)
                    }
                    (Purpose::Topology, Some(Status::Live | Status::Unverified))
                        if replacement.is_some() =>
                    {
                        (Kind::ReplacementObserved, Actor::Watcher)
                    }
                    (Purpose::Topology, Some(Status::Live)) if moved => {
                        (Kind::DirectoryPublished, Actor::Watcher)
                    }
                    (Purpose::Topology, Some(Status::Relinking)) if moved => {
                        (Kind::RegistrationRelinked, Actor::Watcher)
                    }
                    (Purpose::NativePresence, Some(Status::Live)) => {
                        (Kind::RegistrationRenewed, Actor::Watcher)
                    }
                    (Purpose::Prune, _) => {
                        return Err(gap("retention_custody_qualification_unavailable"));
                    }
                    _ => return Err(gap("independent_topology_or_native_source_unavailable")),
                };
                let revision = current.map_or(0, |state| state.binding.revision);
                let reference = |issuer: &str| EvidenceRef {
                    identity: id("evidence", issuer, &observation.identity.id),
                    subject: record.subject.clone(),
                    revision,
                    generation: Some(record.native.clone()),
                };
                let actor_identity = id(
                    "actor",
                    "synthetic-authentication",
                    &observation.identity.issuer,
                );
                let event = Event {
                    identity: observation.identity.clone(),
                    subject: record.subject.clone(),
                    expected_revision: revision,
                    model_revision: SPEC_REVISION.into(),
                    kind,
                    actor,
                    actor_identity: actor_identity.clone(),
                    native: record.native.clone(),
                    request: (kind == Kind::RegistrationRequested).then(|| record.request.clone()),
                    deadline: None,
                    resolution: None,
                    replacement: (kind == Kind::ReplacementObserved).then(|| {
                        replacement
                            .as_ref()
                            .expect("qualified replacement source")
                            .request
                            .clone()
                    }),
                };
                let mut evidence = Evidence {
                    pane: relay_core::registration::pane_projection(&record.metadata)
                        .map_err(|_| gap("independent_pane_source_partial"))?
                        .map(
                            |current_pane| relay_core::registration::PaneLocationEvidence {
                                reference: reference("topology-owner"),
                                native: record.native.clone(),
                                process: record.process.clone(),
                                thread: record.thread.clone(),
                                previous: current.and_then(|state| state.pane.clone()),
                                current: current_pane,
                            },
                        ),
                    authority: Some(AuthorityEvidence {
                        reference: reference(&format!("{actor:?}-authority")),
                        actor: actor_identity,
                        role: actor,
                        scope: record.request.scope.clone(),
                    }),
                    native: Some(NativeEvidence {
                        reference: reference("native-owner"),
                        current: record.native.clone(),
                        superseded: Vec::new(),
                        process: record.process.clone(),
                        thread: record.thread.clone(),
                        ended: None,
                    }),
                    start: (kind == Kind::RegistrationRequested).then(|| StartEvidence {
                        reference: reference("start-owner"),
                        request: record.request.clone(),
                        process: record.process.clone(),
                        thread: record.thread.clone(),
                    }),
                    topology: matches!(
                        kind,
                        Kind::RegistrationVerified
                            | Kind::DirectoryPublished
                            | Kind::RegistrationRelinked
                    )
                    .then(|| TopologyEvidence {
                        reference: reference("topology-owner"),
                        coverage: Coverage::Complete,
                        holders: vec![Holder {
                            native: record.native.clone(),
                            process: record.process.clone(),
                            thread: record.thread.clone(),
                            address: record
                                .metadata
                                .full_address()
                                .expect("independently observed place"),
                        }],
                    }),
                    home: (kind == Kind::RegistrationVerified).then(|| HomeEvidence {
                        reference: reference("home-owner"),
                        qualification: id("qualification", "policy-owner", "synthetic-home"),
                        process: record.process.clone(),
                        thread: record.thread.clone(),
                        declared: record.request.declared_home.clone(),
                        canonical: record.request.declared_home.clone(),
                    }),
                    heartbeat: matches!(
                        kind,
                        Kind::NativeSessionStarted
                            | Kind::RegistrationRenewed
                            | Kind::RegistrationRelinked
                    )
                    .then(|| HeartbeatEvidence {
                        reference: reference(&format!("{actor:?}-authority")),
                        event: event.identity.clone(),
                    }),
                    ..Evidence::default()
                };
                if kind == Kind::ReplacementObserved {
                    let source = replacement.expect("independent current candidate proof");
                    evidence.replacement_observation = Some(ReplacementObservationEvidence {
                        reference: reference("relay-owner"),
                        request: source.request,
                        native: source.native,
                        topology: source.topology,
                    });
                }
                Ok(RegistrationAdmission { event, evidence })
            }
        }
        pub(crate) struct QualifiedBus {
            pub(crate) bus: Bus,
            pub(crate) owner: Arc<Owner>,
            pub(crate) directory: Arc<relay_test_support::directory::DirectorySource>,
        }
        impl QualifiedBus {
            pub(crate) fn new(label: &str) -> Self {
                std::env::var("IX_RELAY_TEST_URL").expect(
                    "qualified watcher tests require explicit disposable IX_RELAY_TEST_URL",
                );
                let mut bus =
                    Bus::connect(label).expect("explicit test Redis; no skipped contract");
                bus.prefix = format!("test:qualified-watcher:{label}:{}:", Uuid::new_v4());
                let owner = Arc::new(Owner::default());
                let directory = Arc::new(relay_test_support::directory::DirectorySource::new(
                    relay_core::directory_observation::LocalWatcherBinding {
                        host: "hub".parse().unwrap(),
                        watcher: self::owner("directory-watcher"),
                        topology_owner: self::owner("topology-owner"),
                        source_instance: id(
                            "source_instance",
                            "topology-owner",
                            &Uuid::new_v4().to_string(),
                        ),
                    },
                    self::owner("native-owner"),
                ));
                bus.relay = Relay::connect(&bus.url, Duration::from_secs(3))
                    .expect("test Relay")
                    .with_prefix(bus.prefix.clone())
                    .with_machine_policies(policies())
                    .with_registration_owner(owner.clone())
                    .with_directory_owner(directory.clone());
                Self {
                    bus,
                    owner,
                    directory,
                }
            }
            pub(crate) fn set_source(&self, record: &NativeRecord) {
                self.owner.set_source(record);
                let session = record.native.subject.id.parse().unwrap();
                let (Ok(pane), Some(address)) = (
                    relay_core::registration::pane_projection(&record.metadata),
                    record.metadata.full_address(),
                ) else {
                    self.directory.unresolved(
                        session,
                        EvidenceGap {
                            cause: "independent_source_location_unknown".into(),
                            owner: "controlled watcher source".into(),
                            subject: Some(record.subject.clone()),
                        },
                    );
                    return;
                };
                self.directory
                    .observe(relay_core::directory_observation::SourceAssociation {
                        domain: if pane.is_some() {
                            relay_core::directory_observation::SourceDomain::Herdr
                        } else {
                            relay_core::directory_observation::SourceDomain::Native
                        },
                        session,
                        address,
                        pane,
                    });
            }
            pub(crate) fn state(&mut self, record: &NativeRecord) -> State {
                self.bus
                    .relay
                    .registration_state(&record.subject)
                    .expect("owning M16 read")
                    .expect("actual committed registration")
            }
            pub(crate) fn hash(&mut self) -> BTreeMap<String, String> {
                self.bus
                    .raw
                    .hgetall(self.bus.key("machine-authority:v2"))
                    .expect("actual machine authority")
            }
            pub(crate) fn outboxes(&mut self) -> Vec<OutboxRecord> {
                self.hash()
                    .iter()
                    .filter(|(field, _)| field.starts_with("outbox/"))
                    .map(|(_, raw)| {
                        let stored: serde_json::Value =
                            serde_json::from_str(raw).expect("stored schema");
                        serde_json::from_value(stored["value"].clone())
                            .expect("shared actual outbox")
                    })
                    .collect()
            }
            pub(crate) fn transition(
                &mut self,
                state: &State,
            ) -> relay_core::registration::Transition {
                let original = self
                    .bus
                    .relay
                    .registration_revision_original(&state.binding.identity, state.binding.revision)
                    .unwrap()
                    .unwrap();
                let field = format!(
                    "event/{}",
                    serde_json::to_string(&original.event.identity).unwrap()
                );
                let raw = self
                    .hash()
                    .remove(&field)
                    .expect("actual canonical original receipt");
                let receipt: serde_json::Value = serde_json::from_str(&raw).unwrap();
                let transition: relay_core::registration::Transition =
                    serde_json::from_value(receipt["value"]["committed"]["result"]["Ok"].clone())
                        .unwrap();
                assert_eq!(transition.disposition, original.disposition);
                transition
            }
            pub(crate) fn verified(&mut self, record: &NativeRecord) -> State {
                self.set_source(record);
                self.bus
                    .relay
                    .register(&record.metadata)
                    .expect("normal Pending producer");
                let pending = self.state(record);
                assert_eq!(pending.binding.status, Status::Pending);
                assert_eq!(pending.binding.revision, 1);
                assert_eq!(pending.deadlines().count(), 1);
                let original_deadline = pending.clocks.verification.clone().unwrap();
                self.bus
                    .relay
                    .observe_registration_topology(&record.metadata)
                    .expect("normal topology producer qualifies native/home/source records");
                let verified = self.state(record);
                assert_eq!(verified.binding.status, Status::Verified);
                assert_eq!(verified.binding.revision, 2);
                assert!(verified.clocks.verification.is_none());
                let original = self
                    .bus
                    .relay
                    .registration_revision_original(
                        &verified.binding.identity,
                        verified.binding.revision,
                    )
                    .unwrap()
                    .unwrap();
                let cause = &original.event.identity;
                let outputs: Vec<_> = self
                    .outboxes()
                    .into_iter()
                    .filter(|item| item.causation == *cause)
                    .collect();
                assert_eq!(outputs.len(), 3);
                for kind in [F::BindRegistration, F::CancelVerificationDeadline] {
                    assert_eq!(outputs.iter().filter(|item| matches!(&item.output, Output::RegistrationEffect(effect) if effect.kind == kind && effect.binding == verified.binding)).count(), 1);
                }
                let mut closed = original_deadline;
                closed.ended_by = Some(cause.clone());
                assert_eq!(outputs.iter().filter(|item| matches!(&item.output, Output::RegistrationEffect(effect) if effect.kind == F::CancelVerificationDeadline && effect.deadline.as_ref() == Some(&closed))).count(), 1);
                assert_eq!(outputs.iter().filter(|item| matches!(&item.output, Output::RegistrationEvent(event) if event.kind == relay_core::registration::EmissionKind::RegistrationVerified && event.binding == verified.binding)).count(), 1);
                verified
            }
            pub(crate) fn admit_live(&mut self, record: &NativeRecord) -> State {
                let verified = self.state(record);
                assert_eq!(verified.binding.status, Status::Verified);
                self.bus
                    .relay
                    .commit_identity(&IdentityCommit {
                        registration: Some(record.metadata.clone()),
                        ..Default::default()
                    })
                    .expect("normal T05 first presence");
                let live = self.state(record);
                assert_eq!(live.binding.status, Status::Live);
                assert_eq!(live.binding.revision, 3);
                assert_eq!(live.binding.native, record.native);
                assert_eq!(live.admission, verified.admission);
                assert_eq!(live.clocks, verified.clocks);
                let original = self
                    .bus
                    .relay
                    .registration_revision_original(&live.binding.identity, live.binding.revision)
                    .unwrap()
                    .unwrap();
                let cause = &original.event.identity;
                let outputs: Vec<_> = self
                    .outboxes()
                    .into_iter()
                    .filter(|item| item.causation == *cause)
                    .collect();
                assert_eq!(outputs.len(), 3);
                for kind in [
                    F::AdmitLive,
                    F::RenewRegistrationLease,
                    F::MarkPublicationDirty,
                ] {
                    assert_eq!(outputs.iter().filter(|item| matches!(&item.output, Output::RegistrationEffect(effect) if effect.kind == kind && effect.binding == live.binding)).count(), 1);
                }
                live
            }
            pub(crate) fn live(&mut self, record: &NativeRecord) -> State {
                self.verified(record);
                self.admit_live(record)
            }
            pub(crate) fn replacement(
                &self,
                old: &State,
                candidate: &State,
                record: &NativeRecord,
            ) -> ReplacementRequest {
                assert_eq!(old.binding.status, Status::Live);
                assert_eq!(candidate.binding.status, Status::Verified);
                assert_eq!(candidate.binding.native, record.native);
                let cause = id(
                    "native_replacement",
                    "native-owner",
                    &Uuid::new_v4().to_string(),
                );
                let request = ReplacementRequest {
                    identity: id("replacement", "relay-owner", &Uuid::new_v4().to_string()),
                    cause: cause.clone(),
                    old: old.binding.clone(),
                    successor: candidate.binding.clone(),
                };
                let reference = |issuer: &str| EvidenceRef {
                    identity: id("evidence", issuer, &cause.id),
                    subject: candidate.binding.identity.clone(),
                    revision: candidate.binding.revision,
                    generation: Some(record.native.clone()),
                };
                self.owner
                    .replacements
                    .lock()
                    .expect("independent replacement source")
                    .insert(
                        old.binding.identity.clone(),
                        ReplacementSource {
                            request: request.clone(),
                            native: NativeEvidence {
                                reference: reference("native-owner"),
                                current: record.native.clone(),
                                superseded: Vec::new(),
                                process: record.process.clone(),
                                thread: record.thread.clone(),
                                ended: None,
                            },
                            topology: TopologyEvidence {
                                reference: reference("topology-owner"),
                                coverage: Coverage::Complete,
                                holders: vec![Holder {
                                    native: record.native.clone(),
                                    process: record.process.clone(),
                                    thread: record.thread.clone(),
                                    address: record
                                        .metadata
                                        .full_address()
                                        .expect("observed candidate address"),
                                }],
                            },
                        },
                    );
                request
            }
            pub(crate) fn restart(&mut self) {
                self.bus.relay = Relay::connect(&self.bus.url, Duration::from_secs(3))
                    .expect("new qualified client")
                    .with_prefix(self.bus.prefix.clone())
                    .with_machine_policies(policies())
                    .with_registration_owner(self.owner.clone())
                    .with_directory_owner(self.directory.clone());
            }
            pub(crate) fn native_v1(&mut self) {
                self.bus.relay = Relay::connect(&self.bus.url, Duration::from_secs(3))
                    .expect("native v1 client")
                    .with_prefix(self.bus.prefix.clone())
                    .with_machine_policies(policies());
            }
        }
    }
    use fixture::{NativeRecord, QualifiedBus};

    fn hub() -> MachineName {
        "hub".parse().expect("fixture host")
    }
    fn pane(value: &str) -> relay_core::PaneId {
        value.parse().expect("fixture pane")
    }
    fn session(value: &str) -> relay_core::SessionId {
        value.parse().expect("fixture session")
    }
    fn place(pane_id: &str, native: &str, tab: &str) -> relay_core::Place {
        relay_core::Place {
            workspace: "EA".into(),
            tab: tab.into(),
            herdr_ids: Some(relay_core::HerdrPlaceIds {
                workspace: "w1".parse().expect("workspace"),
                tab: "w1:t1".parse().expect("tab"),
                pane: pane(pane_id),
                session_id: session(native),
                verified_at_ms: 1,
            }),
        }
    }
    fn metadata(machine: &str, native: &str, pane_id: &str, tab: &str, at: i64) -> Registration {
        let machine: MachineName = machine.parse().expect("fixture host");
        Registration {
            name: AgentName::for_session(&machine, &session(native)),
            machine,
            kind: relay_core::CLAUDE_KIND.into(),
            session_id: Some(session(native)),
            cwd: None,
            codex_home: None,
            herdr_pane: Some(pane(pane_id)),
            place: Some(place(pane_id, native, tab)),
            last_seen_ms: at,
        }
    }
    fn layout(rows: &[(&str, Option<&str>, &str)]) -> Layout {
        let mut layout = Layout::default();
        for (pane_id, native, tab) in rows {
            layout.sessions.insert(pane(pane_id), native.map(session));
            if let Some(native) = native {
                layout
                    .places
                    .insert(pane(pane_id), place(pane_id, native, tab));
            }
        }
        layout
    }
    fn record(
        bus: &mut QualifiedBus,
        machine: &str,
        native: &str,
        pane_id: &str,
        tab: &str,
    ) -> NativeRecord {
        NativeRecord::new(metadata(
            machine,
            native,
            pane_id,
            tab,
            bus.bus.relay.relay_now_ms().expect("actual Redis TIME"),
        ))
    }
    fn queue(bus: &mut QualifiedBus, record: &NativeRecord, texts: &[&str], in_flight: bool) {
        let entries: Vec<_> = texts
            .iter()
            .map(|text| {
                let message = Message {
                    from: "hub:EA:sender".parse().expect("sender address"),
                    to: Target::Agent(record.metadata.name.clone()),
                    text: (*text).into(),
                    sent_at_ms: 1_700_000_000_000,
                    forwarded: false,
                    assignment: None,
                };
                let raw = serde_json::to_vec(&message).expect("shared original codec");
                relay_core::receipts::InboxEntry::try_from(raw.as_slice())
                    .expect("shared original entry")
            })
            .collect();
        bus.bus
            .relay
            .requeue_front(&record.metadata.name, &entries)
            .expect("actual original queue producer");
        if in_flight {
            let popped = bus
                .bus
                .relay
                .pop_inbox_budget(
                    &record.metadata.name,
                    NonZeroUsize::MIN,
                    16 * 1024,
                    Claim::new(Popper::Watcher),
                )
                .expect("actual original claim producer");
            assert_eq!(popped.messages.len(), 1);
        }
    }
    fn custody(bus: &mut QualifiedBus) -> BTreeMap<String, Vec<u8>> {
        let keys = bus.bus.keys();
        let observation_sequence = bus.bus.key("directory-sequence:");
        keys.into_iter()
            .filter(|key| {
                !key.ends_with("machine-authority:v2") && !key.starts_with(&observation_sequence)
            })
            .map(|key| {
                let value = relay_test_support::canonical_dump(&mut bus.bus.raw, &key);
                (key, value)
            })
            .collect()
    }
    fn run(
        state: &mut Stranded,
        bus: &mut QualifiedBus,
        regs: &mut Vec<Registration>,
        listed: &Layout,
    ) -> Vec<String> {
        let mut log = Vec::new();
        pass(
            state,
            &mut bus.bus.relay,
            listed,
            regs,
            &hub(),
            &mut |line| log.push(line),
        )
        .expect("watcher pass handles per-lead refusals");
        log
    }
    fn world(
        label: &str,
    ) -> (
        QualifiedBus,
        NativeRecord,
        NativeRecord,
        relay_core::registration::State,
        relay_core::registration::State,
        Layout,
    ) {
        let mut bus = QualifiedBus::new(label);
        let old = record(&mut bus, "hub", "old-native", "w1:p1", "code");
        let old_live = bus.live(&old);
        let candidate = record(&mut bus, "hub", "new-native", "w1:p1", "code");
        let candidate_verified = bus.verified(&candidate);
        let listed = layout(&[("w1:p1", Some("new-native"), "code")]);
        (bus, old, candidate, old_live, candidate_verified, listed)
    }

    #[test]
    #[trace("FR-053-AC-4", "FR-053-AC-5")]
    fn topology_classification_preserves_unknown_alive_moved_and_ambiguous_evidence() {
        let old = metadata("hub", "s1", "w1:p1", "code", 1);
        for listed in [
            Layout::default(),
            layout(&[("w1:p1", None, "code")]),
            layout(&[("w1:p1", Some("s1"), "code")]),
            layout(&[("w1:p2", Some("s1"), "code")]),
            layout(&[("w1:p2", Some("s1"), "code"), ("w1:p3", Some("s1"), "code")]),
        ] {
            assert_eq!(left(&old, &listed), None);
        }
        assert_eq!(
            left(&old, &layout(&[("w1:p1", Some("s2"), "code")])),
            Some(Left::Replaced)
        );
        assert_eq!(
            left(&old, &layout(&[("w1:p2", Some("s2"), "other")])),
            Some(Left::Gone)
        );
        let mut no_session = old.clone();
        no_session.session_id = None;
        let mut no_pane = old.clone();
        no_pane.herdr_pane = None;
        for incomplete in [no_session, no_pane] {
            assert_eq!(
                left(&incomplete, &layout(&[("w1:p1", Some("s2"), "code")])),
                None
            );
        }
    }

    #[test]
    #[trace("FR-053-AC-5", "FR-053-AC-14")]
    fn holder_selection_requires_one_exact_local_verified_session_without_granting_custody() {
        let old = metadata("hub", "s1", "w1:p1", "code", 1);
        let candidate = metadata("hub", "s2", "w1:p2", "code", 1);
        let twin = metadata("hub", "s3", "w1:p3", "code", 1);
        let foreign = metadata("elsewhere", "s4", "w1:p2", "code", 1);
        let address = old.full_address().expect("original address");
        let verified = layout(&[("w1:p2", Some("s2"), "code")]);
        assert!(matches!(
            holder(&old, &address, &[old.clone(), foreign], &verified),
            Holder::None
        ));
        assert!(matches!(
            holder(
                &old,
                &address,
                &[old.clone(), candidate.clone(), twin],
                &verified
            ),
            Holder::Unresolved
        ));
        assert!(matches!(
            holder(
                &old,
                &address,
                std::slice::from_ref(&candidate),
                &layout(&[("w1:p2", Some("s9"), "code")])
            ),
            Holder::Unresolved
        ));
        let candidates = [candidate.clone()];
        let Holder::Verified(selected) = holder(&old, &address, &candidates, &verified) else {
            panic!("exact one current native location")
        };
        assert_eq!(selected, &candidate);
    }

    #[test]
    #[trace("FR-053-AC-15")]
    fn persisted_addresses_remain_bounded_and_recover_gone_address_without_movement_authority() {
        let dir = tempfile::tempdir().expect("fixture directory");
        let file = dir.path().join(FILE_NAME);
        let old = metadata("hub", "s1", "w1:p1", "code", 1);
        let next = metadata("hub", "s2", "w1:p2", "next", 1);
        let mut state = Stranded::persisted(file.clone());
        state.observe(&[old.clone(), next.clone()], &hub());
        let restarted = Stranded::persisted(file.clone());
        assert_eq!(restarted.addresses.len(), 2);
        let gone = layout(&[("w1:p2", Some("s2"), "next")]);
        let mut dropped = old.clone();
        dropped.place = None;
        assert_eq!(
            address_of(&dropped, Left::Gone, &gone, &restarted.addresses),
            old.full_address()
        );
        let replaced = layout(&[("w1:p1", Some("s9"), "observed-now")]);
        assert_eq!(
            address_of(&dropped, Left::Replaced, &replaced, &restarted.addresses),
            Some("hub:EA:observed-now".parse().expect("listed address"))
        );
        state.observe(std::slice::from_ref(&next), &hub());
        let kept: HashMap<String, String> =
            serde_json::from_slice(&fs::read(&file).expect("saved addresses"))
                .expect("address codec");
        assert_eq!(kept.len(), 1);
        assert!(kept.contains_key(next.name.as_str()));
        fs::write(&file, b"not json").expect("unreadable fixture");
        assert!(Stranded::persisted(file).addresses.is_empty());
    }

    #[test]
    #[trace(
        "FR-1576-AC-2",
        "FR-1576-AC-4",
        "FR-053-AC-6",
        "FR-053-AC-11",
        "FR-053-AC-15"
    )]
    fn qualified_replacement_fences_once_but_m22_unknown_preserves_every_original_across_restart() {
        let (mut bus, old, candidate, live, verified, listed) =
            world("stranded-qualified-replacement");
        let request = bus.replacement(&live, &verified, &candidate);
        queue(&mut bus, &old, &["one", "two", "three"], true);
        queue(&mut bus, &candidate, &["candidate's own original"], false);
        let originals = custody(&mut bus);
        let dir = tempfile::tempdir().expect("address file fixture");
        let file = dir.path().join(FILE_NAME);
        let mut state = Stranded::persisted(file.clone());
        let mut regs = vec![old.metadata.clone(), candidate.metadata.clone()];
        state.observe(&regs, &hub());
        let log = run(&mut state, &mut bus, &mut regs, &listed);
        assert_eq!(log.len(), 1, "unconfirmed M22 outcome is reported once");
        assert!(
            !log[0].contains("forwarded ")
                && !log[0].contains("dead-lettered ")
                && !log[0].contains("registration pruned")
        );
        let held = bus.state(&old);
        let mut expected = live.binding.clone();
        expected.status = Status::Unverified;
        expected.revision = 4;
        assert_eq!(held.binding, expected);
        assert_eq!(held.admission, live.admission);
        assert_eq!(held.clocks, live.clocks);
        let intent = held.replacement.as_ref().expect("actual produced hold");
        assert_eq!(intent.request, request);
        assert_eq!(
            intent.phase,
            relay_core::registration::ReplacementPhase::Held
        );
        assert_eq!(held.fence.as_ref(), Some(&intent.fence));
        assert_eq!(bus.state(&candidate), verified);
        let original = bus
            .bus
            .relay
            .registration_revision_original(&held.binding.identity, held.binding.revision)
            .unwrap()
            .unwrap();
        let cause = &original.event.identity;
        let outputs: Vec<_> = bus
            .outboxes()
            .into_iter()
            .filter(|item| item.causation == *cause)
            .collect();
        assert_eq!(outputs.len(), 4);
        for kind in [
            F::FenceGeneration,
            F::HoldNewAttempts,
            F::ReserveReplacementAdmission,
            F::CancelRelinkDeadline,
        ] {
            assert_eq!(outputs.iter().filter(|item| matches!(&item.output, Output::RegistrationEffect(effect) if effect.kind == kind && effect.binding == held.binding)).count(), 1);
        }
        assert!(
            bus.bus
                .relay
                .current_registration(&old.metadata.name)
                .expect("fenced readback")
                .is_none()
        );
        assert!(
            bus.bus
                .relay
                .current_registration(&candidate.metadata.name)
                .expect("candidate not yet Live")
                .is_none()
        );
        assert_eq!(custody(&mut bus), originals);
        assert_eq!(regs, [old.metadata.clone(), candidate.metadata.clone()]);
        let outboxes = bus.outboxes();
        assert!(
            run(&mut state, &mut bus, &mut regs, &listed).is_empty(),
            "one diagnostic per unresolved episode"
        );
        assert_eq!(bus.state(&old), held);
        assert_eq!(bus.outboxes(), outboxes);
        bus.restart();
        let mut restarted = Stranded::persisted(file);
        assert_eq!(run(&mut restarted, &mut bus, &mut regs, &listed).len(), 1);
        assert_eq!(bus.state(&old), held);
        assert_eq!(bus.outboxes(), outboxes);
        assert_eq!(custody(&mut bus), originals);
        assert!(!outboxes.iter().any(|item| matches!(&item.output, Output::RegistrationEvent(event) if event.kind == O::RegistrationReplaced)));
    }

    #[test]
    #[trace("FR-053-AC-6", "FR-053-AC-11", "FR-1576-AC-4")]
    fn native_v1_unknown_never_forwards_from_a_qualified_original_or_settles_its_open_claim() {
        let (mut bus, old, candidate, live, verified, listed) = world("stranded-native-v1");
        queue(&mut bus, &old, &["one", "two"], true);
        let originals = custody(&mut bus);
        let outputs = bus.outboxes();
        bus.native_v1();
        assert!(
            matches!(bus.bus.relay.forward_stranded(&old.metadata, &candidate.metadata), Err(relay_core::Error::Machine(ref refusal)) if refusal.code == relay_core::machine::RejectionCode::EvidenceUnknown)
        );
        let mut state = Stranded::default();
        let mut regs = vec![old.metadata.clone(), candidate.metadata.clone()];
        state.observe(&regs, &hub());
        assert_eq!(run(&mut state, &mut bus, &mut regs, &listed).len(), 1);
        assert_eq!(bus.state(&old), live);
        assert_eq!(bus.state(&candidate), verified);
        assert_eq!(bus.outboxes(), outputs);
        assert_eq!(custody(&mut bus), originals);
    }

    #[test]
    #[trace("FR-053-AC-10", "FR-053-AC-13", "FR-1576-AC-2", "FR-1576-AC-4")]
    fn ancient_last_seen_and_missing_holder_cannot_authorize_burial_or_prune() {
        let mut bus = QualifiedBus::new("stranded-age-is-not-retention");
        let mut observed = metadata("hub", "old-native", "w1:p1", "code", 1);
        observed.last_seen_ms = 1;
        let old = NativeRecord::new(observed);
        let live = bus.live(&old);
        assert!(
            live.binding
                .lease
                .as_ref()
                .expect("actual P15 clock")
                .started
                .now_ms
                > old.metadata.last_seen_ms
        );
        queue(&mut bus, &old, &["queued", "open claim"], true);
        let originals = custody(&mut bus);
        let outputs = bus.outboxes();
        let refusal = bus
            .bus
            .relay
            .dead_letter_stranded(&old.metadata)
            .expect_err("retention/current complete custody proof is missing");
        assert!(
            matches!(refusal, relay_core::Error::Machine(ref refusal) if refusal.code == relay_core::machine::RejectionCode::EvidenceUnknown && refusal.gaps.iter().any(|gap| gap.cause == "retention_custody_qualification_unavailable"))
        );
        let mut regs = vec![old.metadata.clone()];
        let mut state = Stranded::default();
        state.observe(&regs, &hub());
        let gone = layout(&[("w1:p9", Some("another-native"), "other")]);
        assert_eq!(left(&old.metadata, &gone), Some(Left::Gone));
        assert_eq!(run(&mut state, &mut bus, &mut regs, &gone).len(), 1);
        assert!(run(&mut state, &mut bus, &mut regs, &gone).is_empty());
        assert_eq!(regs.as_slice(), std::slice::from_ref(&old.metadata));
        assert_eq!(bus.state(&old), live);
        assert_eq!(bus.outboxes(), outputs);
        assert_eq!(custody(&mut bus), originals);
    }

    #[test]
    #[trace("FR-053-AC-4", "FR-053-AC-5", "FR-1576-AC-4")]
    fn alive_or_unknown_layout_never_invokes_owner_or_changes_qualified_custody() {
        let mut bus = QualifiedBus::new("stranded-layout-refusal");
        let old = record(&mut bus, "hub", "s1", "w1:p1", "code");
        let live = bus.live(&old);
        queue(&mut bus, &old, &["one", "two"], true);
        let originals = custody(&mut bus);
        let machine = bus.hash();
        let calls = bus.owner.calls();
        for listed in [
            Layout::default(),
            layout(&[("w1:p1", None, "code")]),
            layout(&[("w1:p1", Some("s1"), "code")]),
            layout(&[("w1:p2", Some("s1"), "code")]),
        ] {
            let mut state = Stranded::default();
            let mut regs = vec![old.metadata.clone()];
            state.observe(&regs, &hub());
            assert!(run(&mut state, &mut bus, &mut regs, &listed).is_empty());
            assert_eq!(bus.state(&old), live);
            assert_eq!(custody(&mut bus), originals);
            assert_eq!(bus.hash(), machine);
            assert_eq!(bus.owner.calls(), calls);
        }
    }

    #[test]
    #[trace("FR-053-AC-7", "FR-1576-AC-4")]
    fn changed_snapshot_cannot_become_a_new_owner_observation() {
        let (mut bus, old, candidate, live, verified, listed) = world("stranded-stale-metadata");
        queue(&mut bus, &old, &["one", "two"], true);
        let originals = custody(&mut bus);
        let machine = bus.hash();
        let calls = bus.owner.calls();
        let mut stale = old.metadata.clone();
        stale.last_seen_ms -= 1;
        let mut regs = vec![stale, candidate.metadata.clone()];
        let mut state = Stranded::default();
        state.observe(&regs, &hub());
        assert!(run(&mut state, &mut bus, &mut regs, &listed).is_empty());
        assert_eq!(bus.state(&old), live);
        assert_eq!(bus.state(&candidate), verified);
        assert_eq!(custody(&mut bus), originals);
        assert_eq!(bus.hash(), machine);
        assert_eq!(bus.owner.calls(), calls);
    }

    #[test]
    #[trace("FR-053-AC-9", "FR-1576-AC-4")]
    fn another_machine_is_not_observed_even_when_its_pane_and_session_match() {
        let mut bus = QualifiedBus::new("stranded-other-machine");
        let old = record(&mut bus, "elsewhere", "s1", "w1:p1", "code");
        let live = bus.live(&old);
        queue(&mut bus, &old, &["one", "two"], true);
        let originals = custody(&mut bus);
        let machine = bus.hash();
        let calls = bus.owner.calls();
        let mut regs = vec![old.metadata.clone()];
        let mut state = Stranded::default();
        state.observe(&regs, &old.metadata.machine);
        let listed = layout(&[("w1:p1", Some("replacement"), "code")]);
        assert!(run(&mut state, &mut bus, &mut regs, &listed).is_empty());
        assert_eq!(bus.state(&old), live);
        assert_eq!(custody(&mut bus), originals);
        assert_eq!(bus.hash(), machine);
        assert_eq!(bus.owner.calls(), calls);
    }

    #[test]
    #[trace("FR-053-AC-11", "FR-1576-AC-4")]
    fn an_open_claim_without_queued_mail_is_not_replayed_by_the_stranded_pass() {
        let (mut bus, old, candidate, live, verified, listed) = world("stranded-open-only");
        queue(&mut bus, &old, &["only open original"], true);
        assert_eq!(
            bus.bus
                .relay
                .inbox_len(&old.metadata.name)
                .expect("queued count"),
            0
        );
        assert_eq!(
            bus.bus
                .relay
                .inflight_len(&old.metadata.name)
                .expect("original open count"),
            1
        );
        let originals = custody(&mut bus);
        let machine = bus.hash();
        let calls = bus.owner.calls();
        let mut regs = vec![old.metadata.clone(), candidate.metadata.clone()];
        let mut state = Stranded::default();
        state.observe(&regs, &hub());
        assert!(run(&mut state, &mut bus, &mut regs, &listed).is_empty());
        assert_eq!(bus.state(&old), live);
        assert_eq!(bus.state(&candidate), verified);
        assert_eq!(custody(&mut bus), originals);
        assert_eq!(bus.hash(), machine);
        assert_eq!(bus.owner.calls(), calls);
    }

    struct UnavailableHerdr;
    impl crate::herdr::Herdr for UnavailableHerdr {
        fn directory_observations(&self) -> bool {
            true
        }
        fn get(
            &self,
            _: &relay_core::PaneId,
        ) -> Result<Option<crate::herdr::AgentGet>, crate::herdr::ProcessError> {
            panic!("a failed layout cannot authorize a pane read or delivery")
        }
        fn notify(&self, _: &str, _: &str) -> Result<(), crate::herdr::ProcessError> {
            Ok(())
        }
        fn layout(&self, _: &MachineName) -> Result<Layout, crate::herdr::ProcessError> {
            Err(crate::herdr::ProcessError::Timeout {
                program: "herdr".into(),
                secs: 10,
            })
        }
    }

    #[test]
    #[trace("FR-053-AC-5", "FR-1576-AC-4")]
    fn failed_herdr_refresh_preserves_qualified_state_and_original_custody() {
        let mut bus = QualifiedBus::new("stranded-herdr-failure");
        let old = record(&mut bus, "hub", "s1", "w1:p1", "code");
        let live = bus.live(&old);
        queue(&mut bus, &old, &["one", "two"], true);
        let originals = custody(&mut bus);
        let calls = bus.owner.calls();
        let mut regs = vec![old.metadata.clone()];
        let mut watcher = crate::WatcherState::default();
        let mut log = Vec::new();
        for _ in 0..2 {
            assert!(
                crate::refresh_places(
                    &mut bus.bus.relay,
                    &UnavailableHerdr,
                    &mut regs,
                    &hub(),
                    &mut watcher,
                    &mut |line| log.push(line)
                )
                .expect("layout failure is an observation gap")
                .is_empty()
            );
        }
        assert_eq!(
            log.len(),
            1,
            "one failure episode, no forwarding or burial completion"
        );
        assert_eq!(bus.state(&old), live);
        assert_eq!(custody(&mut bus), originals);
        assert_eq!(bus.owner.calls(), calls);
        assert_eq!(regs.as_slice(), std::slice::from_ref(&old.metadata));
    }

    #[test]
    #[trace("FR-053-AC-5", "FR-053-AC-14", "FR-1576-AC-4")]
    fn ambiguous_holders_leave_actual_qualified_originals_and_binding_untouched() {
        let (mut bus, old, candidate, live, verified, _) = world("stranded-ambiguous");
        let twin = record(&mut bus, "hub", "third-native", "w1:p2", "code");
        let twin_verified = bus.verified(&twin);
        queue(&mut bus, &old, &["one", "two"], true);
        let originals = custody(&mut bus);
        let machine = bus.hash();
        let calls = bus.owner.calls();
        let listed = layout(&[
            ("w1:p1", Some("new-native"), "code"),
            ("w1:p2", Some("third-native"), "code"),
        ]);
        let mut regs = vec![
            old.metadata.clone(),
            candidate.metadata.clone(),
            twin.metadata.clone(),
        ];
        let mut state = Stranded::default();
        state.observe(&regs, &hub());
        assert!(run(&mut state, &mut bus, &mut regs, &listed).is_empty());
        assert_eq!(bus.state(&old), live);
        assert_eq!(bus.state(&candidate), verified);
        assert_eq!(bus.state(&twin), twin_verified);
        assert_eq!(custody(&mut bus), originals);
        assert_eq!(bus.hash(), machine);
        assert_eq!(bus.owner.calls(), calls);
    }
}
