//! The Redis-backed bus.
//!
//! Keys, all under one prefix:
//!
//! | Key | Type | Holds |
//! |---|---|---|
//! | `<prefix>inbox:<agent>` | list | pending [`Message`] JSON, oldest first |
//! | `<prefix>inflight:<agent>`, `deadletter:<agent>`, `inflight-seq` | list, list, integer | popped-but-unacknowledged batches and what becomes of them, see the `inflight` module |
//! | `<prefix>agents` | hash | agent name → [`Registration`] JSON |
//! | `<prefix>openshell:recipients` | hash | agent name → validated native OpenShell handle |
//! | `<prefix>openshell:lanes` | hash | lane address → one current native registration name |
//! | `<prefix>openshell:replies` | hash | native thread/batch/sender reply idempotency markers |
//! | `<prefix>log` | stream, capped | every sent [`Message`] JSON under field `msg` |
//! | `<prefix>coord-events` | stream, capped | redacted coordination invalidations (FR-079) |
//! | `<prefix>esc:seq` | integer | counter [`Relay::escalate`] draws ids from |
//! | `<prefix>esc:<id>` | hash | one [`Escalation`]: `meta` (JSON), plus plain `status`/`decision`/`revision` fields a transition script mutates without touching the JSON |
//! | `<prefix>esc:index` | sorted set | escalation id → `created_at_ms`, for [`Relay::list`] |
//! | `<prefix>health:watcher:<machine>` | string with expiry | the machine's [`crate::health::WatcherHeartbeat`] JSON; absent means no watcher has ticked there recently |
//! | `<prefix>health:moves` | stream, capped | one [`crate::moves::MoveEvent`] per relink or rename, written by the script that changes the registration: fields `machine`, `lead`, `rec` (FR-043) |
//! | `<prefix>health:replaced:<lead>` | string, expiring | one lead's [`crate::moves::PaneReplaced`] JSON: the lead's pane now hosts another session (FR-032) |
//! | `<prefix>health:hooks` | stream, capped | hook failure records flushed from each machine's local spool: fields `machine`, `lead`, `rec` (see [`Relay::push_hook_health`]) |
//! | `<prefix>lane:scope` | hash, no expiry | lane address → [`crate::LaneScope`] JSON: the work the lane covers (FR-057) |
//! | `<prefix>lane:scope-versions` | hash, no expiry | lane revisions and latest delivery claim digests |
//! | `<prefix>lane:scope-move-defects` | hash, no expiry | `from>to` → [`crate::assignment::MoveDefect`] JSON: a scope that did not follow its lane |
//! | `<prefix>assign-defects` | hash, expiring | host → last refused assignment time, and `count:<host>`: the probe defect of FR-072 |
//! | `<prefix>lane:pause` | hash, no expiry | lane address → operator [`crate::LanePause`] JSON; readers ignore a pause past its `until_ms` (FR-076) |
//! | `<prefix>program:<name>` | hash, no expiry | one program document (FR-077): `body` (JSON object), `revision`, `updated_by`, `updated_at_ms` |
//! | `<prefix>programs` | set, no expiry | the names of every program document |

use std::{
    cell::Cell,
    collections::{BTreeMap, HashMap},
    num::NonZeroUsize,
    time::Duration,
};

use ix_trace_rs::implements;
use redis::{Commands, IntoConnectionInfo, streams::StreamRangeReply};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    error::{Error, Result},
    escalation::{
        Escalation, EscalationFiling, EscalationId, EscalationList, EscalationMeta,
        EscalationStatus,
    },
    ids::{MachineName, PaneId, PaneRef, SessionId},
    m65_owner::{
        M65Cause, M65Command, M65Owner, M65OwnerCommand, M65OwnerCommit, M65OwnerReadback,
        M65Reason, M65Reference,
    },
    message::{Message, Registration},
    name::{AgentName, Target},
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct M17BroadcastAudience {
    version: u8,
    sender: String,
    request_fingerprint: String,
    recipients: Vec<M17BroadcastRecipient>,
    dispositions: BTreeMap<String, M17BroadcastDisposition>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct M17BroadcastRecipient {
    queue: AgentName,
    address: crate::Address,
    binding: crate::machine::RegistrationBindingRef,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
enum M17BroadcastDisposition {
    Pending,
    Queued { original_id: String },
    AlreadyQueued { original_id: String },
    Refused,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub(super) enum PublicationFence {
    HashFieldEquals { field: String, value: String },
    HashFieldAbsent { field: String },
    ClockBefore(String),
    ClockNotBefore(String),
}

fn openshell_run_token_verifier(token: &str) -> String {
    use sha2::{Digest, Sha256};

    let digest = Sha256::digest(format!("ix-relay:openshell-run-token:v1:{token}"));
    let mut verifier = String::with_capacity(67);
    verifier.push_str("sha256:");
    for byte in digest {
        use std::fmt::Write as _;
        // Writing into a String cannot fail.
        let _ = write!(&mut verifier, "{byte:02x}");
    }
    verifier
}

/// Key prefix used in production. Tests use their own so they can share one Redis.
pub const DEFAULT_PREFIX: &str = "ixr:v3:";

/// Roughly how many entries the history stream keeps (`XADD MAXLEN ~`).
const LOG_CAP: usize = 10_000;

/// Roughly how many entries the hook health stream keeps (`XADD MAXLEN ~`).
const HEALTH_HOOKS_CAP: usize = 1_000;

/// How long the bus remembers that a hook failure record was shipped (FR-030): the ids it
/// answers "already shipped" for, in milliseconds.
const HEALTH_HOOKS_SHIPPED_WINDOW_MS: u64 = 24 * 60 * 60 * 1000;

/// The most shipped record ids the bus remembers; the oldest go first (NFR-002).
const HEALTH_HOOKS_SHIPPED_MAX: usize = 2_000;

/// How long a session's remembered name or suppression lasts: 30 days, in
/// seconds. A harness session id is one-shot (never reused across restarts),
/// so entries would otherwise accumulate forever with nothing to clean them up.
const SESSION_TTL_SECS: u64 = 30 * 24 * 60 * 60;

/// How long a recorded Herdr failure is deduplicated: five minutes.
/// This never stops session verification or enrollment.
pub const HERDR_FAILED_TTL_SECS: u64 = 300;

mod activity;
mod approval;
mod assignment;
mod codex_wake;
mod codex_wake_route;
pub use codex_wake::{
    CodexWakeAdmission, CodexWakeAdmissionEvidence, CodexWakeChildGuard, CodexWakeCompletion,
    CodexWakeCompletionV2, CodexWakeLease, CodexWakeLeaseV2, CodexWakeProvider,
    CodexWakeRegistration, CodexWakeRequest, CodexWakeRequestV2, CodexWakeTerminalAdmission,
};
mod commit;
mod delivery;
mod directory;
mod fleet;
mod fleet_delivery;
mod handoff;
mod health;
mod inflight;
#[cfg(test)]
mod inflight_fault_tests;
mod keys;
mod lane;
mod m24_wake;
#[cfg(test)]
mod m65_owner_tests;
pub use m24_wake::{
    AuthenticatedM24ProviderAcceptance, AuthenticatedRuntimeM24Due, AuthenticatedRuntimeM24T15,
    M24ResumeOutcome, M24WakeCustody, M24WakeRequest, RuntimeM24DueSource, RuntimeM24Resume,
};
mod machine_commit;
mod moves;
mod native_credentials;
mod native_operation;
mod orders;
#[cfg(test)]
mod pop_budget_tests;
mod program;
mod recovery;
mod registration;
mod replay;
mod retention;
mod route_attempts;
mod validity;
pub use recovery::{RecoveryMode, RecoveryOutcome, RecoveryRequest};
pub use replay::ReplayRequest;
pub(crate) mod receipts;
mod scan;
mod status;
mod stranded;
mod work;

pub use commit::{CommitOutcome, IdentityCommit};
pub use directory::{DIRECTORY_LEASE, DirectoryRead, DirectoryRecipient};
pub use fleet::LaneLists;
pub use health::{
    Heartbeats, InboxOverview, LeadOverview, LeaseState, MAX_HEARTBEAT_KEYS, RecipientProbe,
};
pub use inflight::{
    BACKLOG_SCAN_BOUND, Backlog, BatchId, Claim, DEAD_LETTER_CAP, HOOK_LEASE,
    INFLIGHT_ROW_OVERHEAD, LeadBacklog, MAX_INFLIGHT_BATCHES, MAX_INFLIGHT_BYTES, MAX_LEASE,
    MAX_REDELIVERIES, Now, Popper, Reaped, Sweep, WATCHER_LEASE,
};
use keys::Keys;
pub use moves::{Moves, PanesReplaced, PlaceRefresh};
pub use orders::{ClaimedOrder, WaitingOrder};
pub use scan::ScanCut;
pub use status::ReplyOutcome;
use status::StatusStore;
pub use stranded::Buried;

/// Largest `text` a single [`Message`] may carry, in bytes. Enforced by
/// [`Relay::send`]. Keeps one message small enough that a budgeted pop (see
/// [`Relay::pop_inbox_budget`]) can always deliver at least one message
/// whole, never split mid-text.
pub const MAX_MESSAGE_BYTES: usize = 4 * 1024;

#[cfg(not(feature = "test-support"))]
type Connection = redis::Connection;
#[cfg(feature = "test-support")]
type Connection = crate::test_support::ObservedConnection;

/// A connection to the bus.
pub struct Relay {
    machine_policies: crate::config::MachinePolicies,
    registration_owner: std::sync::Arc<dyn crate::native_start::RegistrationOwnerPort>,
    directory_owner: std::sync::Arc<dyn crate::directory_observation::DirectoryObservationOwner>,
    delivery_observer: Option<crate::delivery_observation::DeliveryObserver>,
    conn: Connection,
    keys: Keys,
    /// Routing hints only. A connection without a hint reads the persisted attempt.
    handoff_batches: std::collections::BTreeMap<BatchId, bool>,
    /// The read/write timeout currently armed on `conn`, so a blocking call
    /// can widen it and put it back.
    timeout: Cell<Duration>,
    /// When a key scan must stop, if its caller has a fixed budget (see
    /// [`Relay::set_scan_deadline`]).
    scan_deadline: Cell<Option<std::time::Instant>>,
}

impl Relay {
    /// Fail closed at the public Panel handoff because Relay has no
    /// authenticated M65 invocation source in this build. The stable lookup
    /// still reserves and returns the exact refusal, so an uncertain caller
    /// can read back the original disposition and changed content conflicts.
    #[implements("FR-1580-AC-4", "FR-1586-AC-4")]
    pub fn forward_panel_owner_command(
        &mut self,
        command: M65OwnerCommand,
    ) -> Result<M65OwnerReadback> {
        let lookup_key = self.keys.m65_owner_lookup_key(command.lookup.0);
        let binding = encode(&command);
        let owner = match &command.command {
            M65Command::Message { .. } => M65Owner::M17,
            M65Command::Answer { .. } => M65Owner::M23,
        };
        const SCRIPT: &str = r#"
            if redis.call('EXISTS', KEYS[1]) == 1 then
                if redis.call('HGET', KEYS[1], 'binding') ~= ARGV[1] then
                    return 'conflict'
                end
                return 'replay'
            end
            redis.call('HSET', KEYS[1], 'binding', ARGV[1], 'state', 'refused',
                'reason', ARGV[2])
            return 'refused'
        "#;
        let reason = encode(&M65Reason {
            cause: M65Cause::MissingAuthority,
            owner,
            retry_at: None,
        });
        let result: String = redis::Script::new(SCRIPT)
            .key(&lookup_key)
            .arg(&binding)
            .arg(reason)
            .invoke(&mut self.conn)?;
        if result == "conflict" {
            return Err(Error::M65OwnerLookupConflict(command.lookup.0.to_string()));
        }
        let fields: HashMap<String, String> = self.conn.hgetall(&lookup_key)?;
        decode_m65_owner_readback(&command, &fields)
    }

    /// Install the actual local acquisition owner; configuration never supplies a frame.
    pub fn with_directory_owner(
        mut self,
        owner: std::sync::Arc<dyn crate::directory_observation::DirectoryObservationOwner>,
    ) -> Self {
        self.directory_owner = owner;
        self
    }
    /// Install the actual reader capability on an existing watcher connection.
    pub fn install_directory_owner(
        &mut self,
        owner: std::sync::Arc<dyn crate::directory_observation::DirectoryObservationOwner>,
    ) {
        self.directory_owner = owner;
    }
    /// Install the actual native/registration owning input port. All normal
    /// admission, observation, claim and retention adapters invoke this port.
    pub fn with_registration_owner(
        mut self,
        owner: std::sync::Arc<dyn crate::native_start::RegistrationOwnerPort>,
    ) -> Self {
        self.registration_owner = owner;
        self
    }
    /// Bind qualified owning policies to this adapter. The caller owns their
    /// approval/readback; no default or legacy registration can supply them.
    pub fn with_machine_policies(mut self, policies: crate::config::MachinePolicies) -> Self {
        self.machine_policies = policies;
        self
    }
    /// Attach a per-connection observer for actual delivery producer boundaries.
    pub fn with_delivery_observer(
        mut self,
        observer: crate::delivery_observation::DeliveryObserver,
    ) -> Self {
        self.delivery_observer = Some(observer);
        self
    }

    pub(super) fn observe_delivery_phase(
        &self,
        batch: BatchId,
        phase: crate::delivery_observation::DeliveryPhase,
        claims: Vec<crate::delivery::DeliveryClaim>,
    ) {
        if let Some(observer) = &self.delivery_observer {
            observer.observe(crate::delivery_observation::DeliveryObservation {
                batch,
                phase,
                claims,
            });
        }
    }
    /// Connects to `url` (e.g. `redis://127.0.0.1:6379`). `timeout` bounds the
    /// connect and every later read and write, so a dead tunnel fails fast instead
    /// of stalling the hook that called us.
    ///
    /// Connecting sends no command: redis-rs's `CLIENT SETINFO` handshake is
    /// skipped, because it is a whole extra round trip on every connection and
    /// a hook connects on every call (AGE-2028). The only cost is that the server's
    /// `CLIENT LIST` shows no library name.
    pub fn connect(url: &str, timeout: Duration) -> Result<Self> {
        let mut info = url.into_connection_info()?;
        let settings = info.redis_settings().clone().set_skip_set_lib_name();
        info = info.set_redis_settings(settings);
        let conn = redis::Client::open(info)?.get_connection_with_timeout(timeout)?;
        conn.set_read_timeout(Some(timeout))?;
        conn.set_write_timeout(Some(timeout))?;
        #[cfg(feature = "test-support")]
        let conn = Connection::new(conn);
        Ok(Self {
            machine_policies: Default::default(),
            registration_owner: std::sync::Arc::new(crate::native_start::NativeV1RegistrationPort),
            directory_owner: std::sync::Arc::new(
                crate::directory_observation::UnavailableDirectoryOwner,
            ),
            delivery_observer: None,
            conn,
            keys: Keys::new(DEFAULT_PREFIX),
            handoff_batches: std::collections::BTreeMap::new(),
            timeout: Cell::new(timeout),
            scan_deadline: Cell::new(None),
        })
    }

    /// Starts recording packed requests at the client call boundary for test assertions.
    /// Available only with the opt-in `test-support` feature; transport behavior is delegated.
    #[cfg(feature = "test-support")]
    pub fn observe_requests(&mut self) -> crate::test_support::RequestLog {
        self.conn.observe_requests()
    }

    /// Checks that `url` is a well-formed Redis URL without connecting, so a
    /// long-running caller can refuse a bad one at start-up instead of failing
    /// every connection attempt forever.
    ///
    /// # Errors
    ///
    /// [`Error::Redis`] (an invalid-client-config error) if `url` does not parse.
    pub fn validate_url(url: &str) -> Result<()> {
        redis::Client::open(url)?;
        Ok(())
    }

    /// Uses `prefix` instead of [`DEFAULT_PREFIX`] for every key.
    pub fn with_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.keys = Keys::new(prefix);
        self
    }

    /// Re-bounds every read and write from this point on to `timeout`. Lets a
    /// caller with a fixed total budget (e.g. a hook) shrink the timeout for each
    /// later call to whatever is left, instead of paying the full timeout again
    /// per operation.
    pub fn set_timeout(&self, timeout: Duration) -> Result<()> {
        self.conn.set_read_timeout(Some(timeout))?;
        self.conn.set_write_timeout(Some(timeout))?;
        self.timeout.set(timeout);
        Ok(())
    }

    /// Normalize an observed session through the owning M16 admission port.
    #[implements("FR-1576-AC-1", "FR-1576-AC-2")]
    pub fn register(&mut self, reg: &Registration) -> Result<()> {
        self.normalize_registration_observation(
            crate::native_start::RegistrationObservationKind::NativeStart,
            reg,
        )
    }

    /// Admit the exact SPAWN handle through M16 and retain its qualified private
    /// credential record. The owning watcher separately publishes M15.
    #[implements("FR-19430-AC-1", "FR-19430-AC-7")]
    pub fn register_openshell(
        &mut self,
        reg: &Registration,
        target: &crate::OpenShellRecipient,
        exec_env: &[crate::OpenShellExecEnv],
    ) -> Result<()> {
        self.register_openshell_record(reg, target, exec_env, None, None, None)
    }

    /// Registers the exact native recipient and mints a token scoped to this run.
    /// Only its verifier is persisted; the returned secret belongs in the run's
    /// owner-only local handle.
    #[implements("FR-19430-AC-1", "FR-19430-AC-7", "FR-19430-AC-8")]
    pub fn register_openshell_with_run_token(
        &mut self,
        reg: &Registration,
        target: &crate::OpenShellRecipient,
        exec_env: &[crate::OpenShellExecEnv],
        client_profile: Option<&crate::OpenShellClientProfile>,
        run_token: &str,
        prior_run_token: Option<&str>,
    ) -> Result<String> {
        if uuid::Uuid::parse_str(run_token).is_err() {
            return Err(Error::UnverifiedEnrollment {
                reason: "invalid OpenShell run token".into(),
            });
        }
        self.register_openshell_record(
            reg,
            target,
            exec_env,
            client_profile,
            Some(openshell_run_token_verifier(run_token)),
            prior_run_token,
        )?;
        Ok(run_token.to_owned())
    }

    /// Mints a bearer token for one OpenShell registration run.
    pub fn mint_openshell_run_token() -> String {
        uuid::Uuid::new_v4().to_string()
    }

    fn register_openshell_record(
        &mut self,
        reg: &Registration,
        target: &crate::OpenShellRecipient,
        exec_env: &[crate::OpenShellExecEnv],
        client_profile: Option<&crate::OpenShellClientProfile>,
        run_token_verifier: Option<String>,
        prior_run_token: Option<&str>,
    ) -> Result<()> {
        let address = target.validate()?;
        if reg.kind != crate::OPENSHELL_KIND
            || reg.machine.as_str() != address.server()
            || reg.session_id.as_ref().map(SessionId::as_str) != Some(target.thread_id.as_str())
            || reg.name != AgentName::for_session(&reg.machine, &target.thread_id.parse()?)
            || reg.full_address().as_ref() != Some(&address)
        {
            return Err(Error::UnverifiedEnrollment {
                reason: "OpenShell recipient registration does not match its handle".into(),
            });
        }
        let mut names = std::collections::HashSet::new();
        for value in exec_env {
            value.validate()?;
            if !names.insert(value.name.as_str()) {
                return Err(Error::UnverifiedEnrollment {
                    reason: "OpenShell exec environment repeats a variable".into(),
                });
            }
        }
        if let Some(profile) = client_profile {
            profile.validate()?;
        }
        let registration = crate::OpenShellRegistration {
            recipient: target.clone(),
            run_token_verifier,
            client_profile: client_profile.cloned(),
            exec_env: exec_env.to_vec(),
        };
        let mut observation = crate::native_start::RegistrationObservation::without_generation(
            crate::native_start::RegistrationObservationKind::NativeStart,
            reg,
        );
        observation.native_target = Some(target.clone());
        self.observe_registration_source(observation)?
            .result
            .map_err(Error::from)?;
        self.commit_native_credentials(&reg.name, &registration, prior_run_token)
    }

    /// Submit exact native/provider retirement evidence to M16. A selected
    /// retirement retains originals and requests M22 recovery without settlement.
    #[implements("FR-19430-AC-1", "FR-19430-AC-7", "FR-19430-AC-8")]
    pub fn unregister_openshell(
        &mut self,
        recipient: &crate::OpenShellRecipient,
        proof: &crate::OpenShellLifecycleProof,
    ) -> Result<(bool, usize, usize)> {
        self.unregister_openshell_with_run_token(recipient, proof, None)
    }

    /// Verify withdrawal consent transiently, then separately qualify the exact
    /// provider/native retirement evidence. A token or outage alone cannot retire.
    #[implements("FR-19430-AC-7", "FR-19430-AC-8")]
    pub fn unregister_openshell_with_run_token(
        &mut self,
        recipient: &crate::OpenShellRecipient,
        proof: &crate::OpenShellLifecycleProof,
        run_token: Option<&str>,
    ) -> Result<(bool, usize, usize)> {
        let address = recipient.validate()?;
        if proof.gateway != recipient.gateway
            || proof.workspace != recipient.workspace
            || proof.sandbox_name != recipient.sandbox_name
            || proof.sandbox_id != recipient.sandbox_id
        {
            return Err(Error::UnverifiedEnrollment {
                reason: "OpenShell provider readback does not match the exact spawn handle".into(),
            });
        }
        let machine: MachineName = address.server().parse()?;
        let session: SessionId = recipient.thread_id.parse()?;
        let name = AgentName::for_session(&machine, &session);
        let Some(registration) = self.machine_metadata(&name)? else {
            return Err(crate::machine::Rejection::new(
                crate::machine::RejectionCode::EvidenceUnknown,
                "native retirement has no current M16 metadata",
            )
            .into());
        };
        let Some(target) = self.machine_native_target(&name)? else {
            return Err(crate::machine::Rejection::new(
                crate::machine::RejectionCode::EvidenceUnknown,
                "native retirement has no exact owning provider target",
            )
            .into());
        };
        if target != *recipient {
            return Err(Error::UnverifiedEnrollment {
                reason: "retirement target changed native generation".into(),
            });
        }
        if let Some(state) = self.registration_for_queue(&name)?
            && state.binding.status == crate::machine::RegistrationStatus::Retired
            && self
                .registration_revision_original(&state.binding.identity, state.binding.revision)?
                .is_some_and(|original| {
                    original.event.kind == crate::registration::Kind::RegistrationRetired
                        && original.event.native == state.binding.native
                        && original.disposition.source == "M16-T19"
                        && original.disposition.status
                            == crate::machine::RegistrationStatus::Retired
                })
        {
            return Ok((true, 0, 0));
        }
        let mut observation = crate::native_start::RegistrationObservation::without_generation(
            crate::native_start::RegistrationObservationKind::Retirement,
            &registration,
        );
        observation.native_target = Some(target);
        observation.retirement = Some(proof.clone());
        observation.withdrawal = run_token
            .map(|credential| {
                self.registration_owner
                    .verify_withdrawal(recipient, credential)
            })
            .transpose()
            .map_err(|gap| {
                let mut rejection = crate::machine::Rejection::new(
                    crate::machine::RejectionCode::EvidenceUnknown,
                    "native owner withdrawal verification unavailable",
                );
                rejection.gaps.push(gap);
                Error::from(rejection)
            })?;
        let transition = self.observe_registration_source(observation)?.result?;
        // M22 retains settlement authority. Selecting retirement cannot claim
        // dead letters, provider termination or in-flight completion here.
        Ok((
            transition.next.binding.status == crate::machine::RegistrationStatus::Retired,
            0,
            0,
        ))
    }

    /// The names of the current native registrations, leaving retired queues available
    /// for already in-flight settlement without publishing their old lane bindings.
    pub fn current_openshell_names(&mut self) -> Result<std::collections::HashSet<AgentName>> {
        Ok(self
            .agents()?
            .registrations
            .into_iter()
            .filter(|registration| registration.kind == crate::OPENSHELL_KIND)
            .map(|registration| registration.name)
            .collect())
    }

    /// Non-Live native queues retain their immutable handle for original custody.
    pub fn retired_openshell_names(&mut self) -> Result<std::collections::HashSet<AgentName>> {
        let mut retired = std::collections::HashSet::new();
        for host in self.machine_hosts()? {
            for queue in self.machine_host_queues(&host)? {
                if self.machine_native_target(&queue)?.is_some()
                    && self.current_registration(&queue)?.is_none()
                {
                    retired.insert(queue);
                }
            }
        }
        Ok(retired)
    }

    /// Read the owning native handle, including a non-Live original's tombstone.
    pub fn openshell_recipient(
        &mut self,
        name: &AgentName,
    ) -> Result<Option<crate::OpenShellRecipient>> {
        self.machine_native_target(name)
    }

    /// Explicit launch environment of the exact owning native generation.
    pub fn openshell_exec_env(
        &mut self,
        name: &AgentName,
    ) -> Result<Option<Vec<crate::OpenShellExecEnv>>> {
        Ok(self
            .private_native_credentials(name)?
            .map(|target| target.exec_env))
    }

    /// Read the profile only for the exact owning native handle.
    pub fn openshell_client_profile(
        &mut self,
        recipient: &crate::OpenShellRecipient,
    ) -> Result<Option<crate::OpenShellClientProfile>> {
        let address = recipient.validate()?;
        let machine: MachineName = address.server().parse()?;
        let session: SessionId = recipient.thread_id.parse()?;
        let queue = AgentName::for_session(&machine, &session);
        let Some(target) = self.private_native_credentials(&queue)? else {
            return Ok(None);
        };
        if target.recipient != *recipient {
            return Err(Error::UnverifiedEnrollment {
                reason: "profile read names another native generation".into(),
            });
        }
        Ok(target.client_profile)
    }

    /// Stores explicitly supplied capacity for one server with a Redis timestamp.
    pub fn set_server_capacity(
        &mut self,
        machine: &MachineName,
        cores: u32,
        ram_mib: u64,
        max_agents: Option<u32>,
        owner_rules: Vec<String>,
    ) -> Result<crate::ServerCapacity> {
        let (seconds, microseconds): (u64, u64) = redis::cmd("TIME").query(&mut self.conn)?;
        let set_at_ms = seconds
            .checked_mul(1_000)
            .and_then(|millis| millis.checked_add(microseconds / 1_000))
            .and_then(|millis| i64::try_from(millis).ok())
            .ok_or_else(|| Error::InvalidName {
                name: "server capacity timestamp overflow".into(),
            })?;
        let capacity = crate::ServerCapacity::try_new(
            machine.clone(),
            cores,
            ram_mib,
            max_agents,
            owner_rules,
            set_at_ms,
        )
        .map_err(|error| Error::InvalidName {
            name: error.to_string(),
        })?;
        let (): () = self.conn.hset(
            self.keys.server_capacity_key(),
            machine.as_str(),
            encode(&capacity),
        )?;
        Ok(capacity)
    }

    /// Reads explicitly stored server capacity, sorted by server name.
    pub fn server_capacities(&mut self) -> Result<Vec<crate::ServerCapacity>> {
        let key = self.keys.server_capacity_key();
        let raw: Vec<(Vec<u8>, Vec<u8>)> = self.conn.hgetall(&key)?;
        let mut capacities = raw
            .into_iter()
            .map(|(_, value)| decode_bytes::<crate::ServerCapacity>(&key, &value))
            .collect::<Result<Vec<_>>>()?;
        capacities.sort_by(|a, b| a.machine.cmp(&b.machine));
        Ok(capacities)
    }

    /// Removes an explicit capacity record; no server is inferred to be empty or unlimited.
    pub fn clear_server_capacity(&mut self, machine: &MachineName) -> Result<()> {
        let _: usize = self
            .conn
            .hdel(self.keys.server_capacity_key(), machine.as_str())?;
        Ok(())
    }

    /// Opens a seven-day fixed-form status request for a snapshot of lanes.
    pub fn create_status_request(
        &mut self,
        requester: AgentName,
        expected_agents: Vec<AgentName>,
    ) -> std::result::Result<crate::StatusRequest, crate::StatusError> {
        StatusStore::new(&mut self.conn, &self.keys).create_new(requester, expected_agents)
    }

    /// Saves the first fixed-form reply from a requested lane.
    pub fn submit_status_reply(
        &mut self,
        reply: crate::StatusReply,
    ) -> std::result::Result<ReplyOutcome, crate::StatusError> {
        StatusStore::new(&mut self.conn, &self.keys).submit(reply)
    }

    /// Returns the request snapshot and replies collected so far.
    pub fn status_snapshot(
        &mut self,
        id: &crate::StatusRequestId,
    ) -> std::result::Result<
        Option<(crate::StatusRequest, Vec<crate::StatusReply>)>,
        crate::StatusError,
    > {
        StatusStore::new(&mut self.conn, &self.keys).snapshot(id)
    }

    /// Every registered lead that decodes, sorted by name, plus a report of the
    /// records that did not.
    ///
    /// One undecodable record (written by a binary whose format this one cannot
    /// read, or by hand) must not hide every other lead from a mixed-version
    /// fleet, so it is reported in [`AgentList::skipped`] and the rest come back.
    #[implements("FR-1576-AC-1", "FR-1576-AC-2", "FR-008-AC-4", "FR-008-AC-7")]
    pub fn agents(&mut self) -> Result<AgentList> {
        self.machine_inventory(None, true)
    }

    /// Current Live M16 metadata; legacy registry rows grant no authority.
    #[implements("FR-1576-AC-1", "FR-1576-AC-2")]
    pub fn agent(&mut self, name: &AgentName) -> Result<Option<Registration>> {
        Ok(self
            .current_registration(name)?
            .map(|current| current.metadata))
    }

    /// [`Relay::agent`] that tells "registered but unreadable" from an error:
    /// a record this binary refuses to decode (an id an older writer stored that
    /// breaks its type's rule, AGE-2027) is [`AgentSlot::Unreadable`], not a
    /// failure. The name is taken, and an older binary may still deliver to it.
    ///
    /// # Errors
    ///
    /// Any error other than [`Error::Decode`]: Redis failing or timing out.
    pub fn agent_slot(&mut self, name: &AgentName) -> Result<AgentSlot> {
        match self.agent(name) {
            Ok(None) => Ok(AgentSlot::Absent),
            Ok(Some(reg)) => Ok(AgentSlot::Registered(Box::new(reg))),
            Err(Error::Decode { .. }) => Ok(AgentSlot::Unreadable),
            Err(e) => Err(e),
        }
    }

    /// Every registration on `machine` whose `herdr_pane` is `pane`,
    /// most-recently-seen first (AGE-2018 PR review, finding 4): a command run
    /// directly in the agent's own shell, rather than through a hook, has no
    /// session transcript to re-derive a `/rename` title from — this is how it
    /// finds what the hook last registered *this pane* as instead, which does
    /// see one.
    ///
    /// Pane ids (`w1:p1`) are only unique within one machine's herdr, so the
    /// machine is part of the key: without it, two machines with the same pane
    /// id would resolve to each other's lead. A [`PaneRef`] is that pair, and
    /// its machine is normalised by construction. Ordinarily at most one registration
    /// matches; more than one (shouldn't happen — each pane hosts one lead at
    /// a time) resolves to whichever registered most recently. Records that
    /// fail to decode are skipped (see [`Relay::agents`]).
    pub fn registrations_for_pane(&mut self, pane: &PaneRef) -> Result<Vec<Registration>> {
        let mut regs = self.agents()?.registrations;
        regs.retain(|r| r.is_on(pane));
        regs.sort_by_key(|r| std::cmp::Reverse(r.last_seen_ms));
        Ok(regs)
    }

    /// Request M16 retention with a qualified final custody cut. The observed
    /// last-seen value remains diagnostic and supplies no removal authority.
    #[implements("FR-1576-AC-1", "FR-1576-AC-3")]
    pub fn prune(
        &mut self,
        name: &AgentName,
        seen_last_seen_ms: i64,
    ) -> Result<Option<Vec<AgentName>>> {
        self.prune_observed(name, seen_last_seen_ms, false)
    }

    /// Request the same M16 retention authority; empty lists alone cannot prove
    /// final managed/Fleet/native/wake custody or settle an original operation.
    ///
    /// # Errors
    /// Fails when Redis cannot inspect the registry or mail lists.
    #[implements("FR-1576-AC-1", "FR-1576-AC-3")]
    pub fn prune_if_empty(
        &mut self,
        name: &AgentName,
        seen_last_seen_ms: i64,
    ) -> Result<Option<Vec<AgentName>>> {
        self.prune_observed(name, seen_last_seen_ms, true)
    }

    #[implements("FR-008-AC-6")]
    fn prune_observed(
        &mut self,
        name: &AgentName,
        _seen_last_seen_ms: i64,
        _require_empty: bool,
    ) -> Result<Option<Vec<AgentName>>> {
        let Some(registration) = self.machine_metadata(name)? else {
            return Ok(None);
        };
        let observation = crate::native_start::RegistrationObservation::without_generation(
            crate::native_start::RegistrationObservationKind::Prune,
            &registration,
        );
        let transition = self.observe_registration_source(observation)?.result?;
        if transition
            .effects
            .iter()
            .any(|effect| effect.kind == crate::registration::EffectKind::RefuseCustody)
        {
            return Err(crate::machine::Rejection::new(
                crate::machine::RejectionCode::Blocked,
                "M16 retention refused unresolved custody",
            )
            .into());
        }
        Ok(
            (transition.next.binding.status == crate::machine::RegistrationStatus::Pruned)
                .then(|| vec![transition.next.binding.queue]),
        )
    }

    /// Read suppression and the session queue in one atomic request/reply.
    /// A cache miss never adopts a registry record or generates a name.
    ///
    /// Reading a session also renews the expiry of its remembered name and its
    /// suppression mark (30 days from now, in the same round trip): what is in
    /// use does not expire mid-session, and what is abandoned still does.
    ///
    /// A key of the wrong type reads as absent, as the `MGET` this replaced did,
    /// so one corrupt key cannot make every hook of a session fail; only the
    /// connection failing fails the call.
    pub fn probe_session(&mut self, session_id: &SessionId) -> Result<SessionProbe> {
        // One Redis reply is essential: a pipeline with five ignored errors
        // can consume five read timeouts when the peer accepts but never answers.
        const SCRIPT: &str = r#"
local cached = redis.pcall('GET', KEYS[2])
if type(cached) == 'table' and cached.err then cached = false end
local suppressed = redis.call('EXISTS', KEYS[1])
redis.call('EXPIRE', KEYS[1], ARGV[1])
redis.call('EXPIRE', KEYS[2], ARGV[1])
return {suppressed, cached}
"#;
        let (suppressed, name): (bool, Option<String>) = redis::cmd("EVAL")
            .arg(SCRIPT)
            .arg(2)
            .arg(self.keys.suppressed_key(session_id))
            .arg(self.keys.session_key(session_id))
            .arg(SESSION_TTL_SECS)
            .query(&mut self.conn)?;
        let name: Option<AgentName> = name.and_then(|name| name.parse().ok());
        let registration = name
            .as_ref()
            .map(|name| self.agent(name))
            .transpose()?
            .flatten()
            .filter(|registration| registration.session_id.as_ref() == Some(session_id));
        Ok(SessionProbe {
            suppressed,
            name: registration
                .as_ref()
                .map(|registration| registration.name.clone()),
            registration,
        })
    }

    /// Marks `session_id` as having had its herdr failure recorded for
    /// [`HERDR_FAILED_TTL_SECS`], unless it already is. Returns whether this
    /// call set the mark (record the failure) or an earlier one is still
    /// remembered (do not). Verification continues on every uncached hook, so a
    /// Herdr outage never prevents enrollment after it recovers.
    pub fn mark_session_herdr_failed(&mut self, session_id: &SessionId) -> Result<bool> {
        let key = self.keys.herdr_failed_key(session_id);
        let set: Option<String> = redis::cmd("SET")
            .arg(&key)
            .arg("1")
            .arg("NX")
            .arg("EX")
            .arg(HERDR_FAILED_TTL_SECS)
            .query(&mut self.conn)?;
        Ok(set.is_some())
    }

    /// Appends hook failure records to the capped `<prefix>health:hooks`
    /// stream, one entry per record, in **one atomic request**: only the records
    /// whose id the bus has not already recorded as shipped are added, and their ids
    /// are recorded in the same request (FR-030). So a flush that overlaps another, one
    /// that retries after a failed or partly applied ship, and a crash after shipping and
    /// before the spool is cleared never put a record on the stream twice, and the
    /// deduplication costs no round trip beyond the chunk's own. The record of shipped
    /// ids keeps the ids of the last 24 hours up to 2,000 of them (NFR-002); an entry with
    /// no id is always added. Each entry carries the record's JSON under `rec` and, as
    /// plain fields, the machine, the lead (when known) and the id, so a reader can
    /// attribute and count one without parsing it. The stream keeps roughly the newest
    /// thousand. Returns how many entries were added.
    ///
    /// Record text is untrusted: a record can carry a lead's message text
    /// (see `agent-msg`'s failed-requeue record), so anything that renders
    /// this stream must neutralise it first ([`crate::text::neutralise`]).
    ///
    /// # Errors
    ///
    /// [`Error::Redis`] when Redis fails or times out, or a key of another type is in
    /// the way (nothing is written then). Then nothing is known to have been appended
    /// and the caller keeps its records.
    pub fn push_hook_health(&mut self, entries: &[HookHealthEntry]) -> Result<usize> {
        // KEYS: the stream, the shipped ids (a sorted set scored by shipping time).
        // ARGV: stream cap, window ms, id cap, then per entry: id, machine, lead, rec.
        // Both keys are checked before anything is written.
        const SCRIPT: &str = r#"
for i = 1, 2 do
    local t = redis.call('TYPE', KEYS[i]).ok
    if t ~= 'none' and t ~= (i == 1 and 'stream' or 'zset') then
        return redis.error_reply('WRONGTYPE hook health key ' .. i)
    end
end
local t = redis.call('TIME')
local now = tonumber(t[1]) * 1000 + math.floor(tonumber(t[2]) / 1000)
local window = tonumber(ARGV[2])
redis.call('ZREMRANGEBYSCORE', KEYS[2], '-inf', now - window)
local added = 0
for i = 4, #ARGV, 4 do
    local id = ARGV[i]
    if id == '' or not redis.call('ZSCORE', KEYS[2], id) then
        redis.call('XADD', KEYS[1], 'MAXLEN', '~', ARGV[1], '*',
            'machine', ARGV[i + 1], 'lead', ARGV[i + 2], 'id', id, 'rec', ARGV[i + 3])
        if id ~= '' then redis.call('ZADD', KEYS[2], now, id) end
        added = added + 1
    end
end
local over = redis.call('ZCARD', KEYS[2]) - tonumber(ARGV[3])
if over > 0 then redis.call('ZREMRANGEBYRANK', KEYS[2], 0, over - 1) end
if redis.call('EXISTS', KEYS[2]) == 1 then redis.call('PEXPIRE', KEYS[2], window) end
return added
"#;
        if entries.is_empty() {
            return Ok(0);
        }
        let script = redis::Script::new(SCRIPT);
        let mut call = script.prepare_invoke();
        call.key(self.keys.health_hooks_key())
            .key(self.keys.health_hooks_shipped_key())
            .arg(HEALTH_HOOKS_CAP)
            .arg(HEALTH_HOOKS_SHIPPED_WINDOW_MS)
            .arg(HEALTH_HOOKS_SHIPPED_MAX);
        for entry in entries {
            call.arg(entry.id.as_deref().unwrap_or(""))
                .arg(entry.machine.as_str())
                .arg(entry.lead.as_deref().unwrap_or(""))
                .arg(&entry.record);
        }
        let added: usize = call.invoke(&mut self.conn)?;
        Ok(added)
    }

    /// Up to `max` entries from the hook health stream, oldest first: what
    /// [`Relay::push_hook_health`] appended.
    ///
    /// # Errors
    ///
    /// [`Error::Redis`] when Redis fails or times out.
    pub fn hook_health(&mut self, max: usize) -> Result<HookHealth> {
        let reply: StreamRangeReply =
            self.conn
                .xrange_count(self.keys.health_hooks_key(), "-", "+", max)?;
        Ok(hook_health_of(&reply))
    }

    /// Up to `max` entries from the hook health stream, **newest first**. The stream
    /// is capped approximately (`MAXLEN ~`), so it can hold more than `max`; a reader
    /// that wants the latest failures reads from this end.
    ///
    /// # Errors
    ///
    /// [`Error::Redis`] when Redis fails or times out.
    pub fn hook_health_newest(&mut self, max: usize) -> Result<HookHealth> {
        let reply: StreamRangeReply =
            self.conn
                .xrevrange_count(self.keys.health_hooks_key(), "+", "-", max)?;
        Ok(hook_health_of(&reply))
    }

    #[implements(
        "FR-010-AC-4",
        "FR-015-AC-1",
        "FR-015-AC-3",
        "FR-015-AC-4",
        "FR-015-AC-5"
    )]
    fn validate_message(msg: &Message) -> Result<()> {
        if msg.text.len() > MAX_MESSAGE_BYTES {
            return Err(Error::MessageTooLarge {
                len: msg.text.len(),
                max: MAX_MESSAGE_BYTES,
            });
        }
        if let Some((byte_offset, c)) = crate::text::first_unsafe(&msg.text) {
            return Err(Error::UnsafeMessageText {
                codepoint: u32::from(c),
                byte_offset,
            });
        }
        Ok(())
    }

    #[implements("FR-081-AC-2")]
    fn validate_external_message(msg: &Message) -> Result<()> {
        if msg.assignment.is_some() {
            return Err(Error::ExternalAssignmentStamp);
        }
        Ok(())
    }

    /// Queues `msg` for its target and records it in the log, in one transaction.
    /// Returns the recipient queue identities. A broadcast skips the sender.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownAgent`] when a single queue target
    /// has never registered, so a typo fails loudly instead of filling an
    /// inbox nobody reads.
    ///
    /// [`Error::MessageTooLarge`] when `msg.text` exceeds [`MAX_MESSAGE_BYTES`],
    /// checked before anything is queued.
    ///
    /// [`Error::UnsafeMessageText`] when `msg.text` holds a character
    /// [`crate::text::is_unsafe_char`] rejects, also checked before anything
    /// is queued.
    #[implements(
        "FR-010-AC-1",
        "FR-010-AC-3",
        "FR-010-AC-4",
        "FR-010-AC-5",
        "FR-015-AC-1"
    )]
    #[implements("FR-081-AC-2")]
    pub fn send(&mut self, msg: &Message) -> Result<Vec<AgentName>> {
        self.send_with_validity(msg, Default::default())
    }

    /// Send ordinary mail with a sender duration measured from Relay admission.
    #[implements("FR-081-AC-6")]
    pub fn send_with_validity(
        &mut self,
        msg: &Message,
        valid_for: crate::validity::ValidFor,
    ) -> Result<Vec<AgentName>> {
        Self::validate_external_message(msg)?;
        Self::validate_message(msg)?;
        match &msg.to {
            Target::All => self.send_directory_broadcast_with_validity(msg, valid_for),
            Target::Agent(queue) => {
                let current = self
                    .current_registration(queue)?
                    .ok_or_else(|| Error::UnknownAgent(queue.clone()))?;
                let DirectoryRead::Unique(recipient) =
                    self.directory_recipient(&current.binding.address)?
                else {
                    return Err(Error::DirectoryChanged);
                };
                if recipient.registration.name != *queue {
                    return Err(Error::DirectoryChanged);
                }
                self.send_directory_with_validity(msg, &recipient, valid_for)
            }
        }
    }

    /// Queues one direct message once for a stable operation key. The enqueue,
    /// receipt, and idempotency marker share the same Redis script.
    #[implements("FR-19430-AC-4", "FR-081-AC-2")]
    pub fn send_once(&mut self, msg: &Message, idempotency_key: &str) -> Result<bool> {
        Ok(self
            .send_once_with_validity(msg, idempotency_key, Default::default())?
            .1)
    }

    /// Queues one direct message once for a stable operation key, with the
    /// ordinary Relay validity policy. The inbox append, expiry metadata,
    /// receipt and idempotency marker share the same Redis script.
    #[implements("FR-081-AC-2", "FR-081-AC-6", "FR-1575-AC-2")]
    pub fn send_once_with_validity(
        &mut self,
        msg: &Message,
        idempotency_key: &str,
        valid_for: crate::validity::ValidFor,
    ) -> Result<(String, bool)> {
        self.send_once_with_expected_binding(msg, idempotency_key, None, valid_for)
    }

    /// Queues or reads back one direct message only for the exact M16
    /// generation observed by the owner lookup. The expected binding is
    /// compared with the persisted original on retries and with the current
    /// M16 read used to build the atomic enqueue fences.
    pub fn send_once_with_binding(
        &mut self,
        msg: &Message,
        idempotency_key: &str,
        expected_binding: &crate::machine::RegistrationBindingRef,
        valid_for: crate::validity::ValidFor,
    ) -> Result<(String, bool)> {
        self.send_once_with_expected_binding(
            msg,
            idempotency_key,
            Some(expected_binding),
            valid_for,
        )
    }

    fn send_once_with_expected_binding(
        &mut self,
        msg: &Message,
        idempotency_key: &str,
        expected_binding: Option<&crate::machine::RegistrationBindingRef>,
        valid_for: crate::validity::ValidFor,
    ) -> Result<(String, bool)> {
        Self::validate_external_message(msg)?;
        Self::validate_message(msg)?;
        if idempotency_key.is_empty()
            || idempotency_key.len() > 512
            || idempotency_key.chars().any(char::is_control)
        {
            return Err(Error::UnverifiedEnrollment {
                reason: "invalid relay send idempotency key".into(),
            });
        }
        let Target::Agent(name) = &msg.to else {
            return Err(Error::UnverifiedEnrollment {
                reason: "idempotent relay send requires one direct target".into(),
            });
        };
        let (sender, sender_fences) = self.current_send_sender(&msg.from)?;
        let sender_identity = encode(&sender.binding.identity);
        let operation_key = Self::scoped_send_key(idempotency_key, &sender_identity);
        if let Some(original_id) = self.send_request_original(&operation_key)? {
            let original_binding = self.validate_send_request_original(
                &original_id,
                msg,
                name,
                &operation_key,
                valid_for,
            )?;
            if expected_binding.is_some_and(|expected| expected != &original_binding) {
                return Err(Error::DeliveryPreparation(
                    "send retry expected a different M16 recipient generation",
                ));
            }
            return Ok((original_id, false));
        }
        let Some((current, current_fences)) = self.current_registration_with_fences(name)? else {
            return Err(Error::UnknownAgent(name.clone()));
        };
        if expected_binding.is_some_and(|expected| expected != &current.binding) {
            return Err(Error::DeliveryPreparation(
                "send expected M16 recipient generation is no longer current",
            ));
        }
        let DirectoryRead::Unique(recipient) =
            self.directory_recipient(&current.binding.address)?
        else {
            return Err(Error::DirectoryChanged);
        };
        if recipient.registration.name != *name
            || recipient.proof.binding.as_ref() != Some(&current.binding)
            || expected_binding
                .is_some_and(|expected| recipient.proof.binding.as_ref() != Some(expected))
        {
            return Err(Error::DirectoryChanged);
        }
        let mut stored = msg.clone();
        stored.to = Target::Agent(recipient.proof.address.to_string().parse()?);
        let mut fences = sender_fences;
        fences.extend(current_fences);
        fences.extend(recipient.fences.clone());
        let queued = self.enqueue_receipted_with_validity(
            &stored,
            std::slice::from_ref(name),
            &fences,
            Some(&operation_key),
            valid_for,
        )?;
        let original_id: Option<String> = redis::cmd("HGET")
            .arg(self.keys.openshell_replies_key())
            .arg(&operation_key)
            .query(&mut self.conn)?;
        let Some(original_id) = original_id else {
            return Err(Error::DirectoryChanged);
        };
        if !queued {
            let original_binding = self.validate_send_request_original(
                &original_id,
                msg,
                name,
                &operation_key,
                valid_for,
            )?;
            if expected_binding.is_some_and(|expected| expected != &original_binding) {
                return Err(Error::DeliveryPreparation(
                    "send retry expected a different M16 recipient generation",
                ));
            }
        }
        Ok((original_id, queued))
    }

    fn scoped_send_key(request_key: &str, sender_identity: &str) -> String {
        let mut digest = Sha256::new();
        digest.update(sender_identity.as_bytes());
        digest.update([0]);
        digest.update(request_key.as_bytes());
        let suffix = digest
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        format!("m17:{suffix}")
    }

    fn send_request_original(&mut self, key: &str) -> Result<Option<String>> {
        redis::cmd("HGET")
            .arg(self.keys.openshell_replies_key())
            .arg(key)
            .query(&mut self.conn)
            .map_err(Into::into)
    }

    fn validate_send_request_original(
        &mut self,
        original_id: &str,
        requested: &Message,
        recipient: &AgentName,
        operation_key: &str,
        valid_for: crate::validity::ValidFor,
    ) -> Result<crate::machine::RegistrationBindingRef> {
        let rows: redis::streams::StreamRangeReply = redis::cmd("XRANGE")
            .arg(self.keys.log_key())
            .arg(original_id)
            .arg(original_id)
            .arg("COUNT")
            .arg(1)
            .query(&mut self.conn)?;
        let original = rows
            .ids
            .first()
            .and_then(|row| row.get::<String>("msg"))
            .ok_or(Error::DeliveryPreparation(
                "send request original is unavailable",
            ))?;
        let original_bytes = original.as_bytes();
        let validity = receipts::entry_validity(original_bytes)?.ok_or(
            Error::DeliveryPreparation("send request original has no admitted validity"),
        )?;
        let original_duration = validity
            .expires_at_ms
            .checked_sub(validity.admitted_at_ms)
            .ok_or(Error::DeliveryPreparation(
                "send request original has invalid admitted validity",
            ))?;
        let original = receipts::decode_message(original_bytes)
            .map_err(|_| Error::DeliveryPreparation("send request original is unreadable"))?;
        let binding_raw: Option<String> = self.conn.hget(
            self.keys.openshell_replies_key(),
            format!("{operation_key}:recipient-binding"),
        )?;
        let binding_raw = binding_raw.ok_or(Error::DeliveryPreparation(
            "send request original has no persisted recipient binding",
        ))?;
        let pinned: crate::machine::RegistrationBindingRef = serde_json::from_str(&binding_raw)
            .map_err(|_| {
                Error::DeliveryPreparation("send request recipient binding is unreadable")
            })?;
        let target = self
            .queued_receipt_target(original_id)?
            .ok_or(Error::DeliveryPreparation(
                "send request original receipt is unavailable",
            ))?;
        let stored_target_matches = match &original.to {
            Target::Agent(target) => {
                target.as_str() == pinned.address.to_string() || target == recipient
            }
            Target::All => false,
        };
        if original.from != requested.from
            || original.text != requested.text
            || original.forwarded != requested.forwarded
            || original.assignment != requested.assignment
            || target != recipient.as_str()
            || !stored_target_matches
            || pinned.queue != *recipient
            || original_duration != valid_for.duration_ms()
        {
            return Err(Error::DeliveryPreparation(
                "send idempotency key conflicts with its original request",
            ));
        }
        if let Some(current) = self.current_registration(recipient)?
            && (pinned.address != current.binding.address
                || pinned.identity != current.binding.identity
                || pinned.native != current.binding.native)
        {
            return Err(Error::DeliveryPreparation(
                "send idempotency recipient binding changed since the original enqueue",
            ));
        }
        Ok(pinned)
    }

    fn current_send_sender(
        &mut self,
        sender: &AgentName,
    ) -> Result<(
        crate::machine::CurrentRegistration,
        Vec<(String, PublicationFence)>,
    )> {
        if let Some(current) = self.current_registration_with_fences(sender)? {
            return Ok(current);
        }
        let address = sender.as_str().parse().map_err(|_| {
            Error::DeliveryPreparation("send sender is not a verified full address")
        })?;
        self.current_registration_at_address(&address)?
            .ok_or(Error::DeliveryPreparation(
                "send sender has no unique current M16 binding",
            ))
    }

    /// Queues a broadcast against one persisted audience. A retry uses that
    /// original recipient set and resumes each direct operation independently.
    #[implements("FR-1580-AC-4", "FR-081-AC-2")]
    pub fn send_broadcast_once_with_validity(
        &mut self,
        msg: &Message,
        idempotency_key: &str,
        valid_for: crate::validity::ValidFor,
    ) -> Result<Vec<(AgentName, String, bool)>> {
        Self::validate_external_message(msg)?;
        Self::validate_message(msg)?;
        if msg.to != Target::All {
            return Err(Error::UnverifiedEnrollment {
                reason: "idempotent broadcast requires the all target".into(),
            });
        }
        if idempotency_key.is_empty()
            || idempotency_key.len() > 512
            || idempotency_key.chars().any(char::is_control)
        {
            return Err(Error::UnverifiedEnrollment {
                reason: "invalid relay send idempotency key".into(),
            });
        }
        let (sender, _) = self.current_send_sender(&msg.from)?;
        let sender_address = sender
            .metadata
            .full_address()
            .ok_or(Error::DeliveryPreparation(
                "send sender has no full address binding",
            ))?;
        let sender_identity = encode(&sender.binding.identity);
        let mut request_digest = Sha256::new();
        request_digest.update(msg.from.as_str().as_bytes());
        request_digest.update([0]);
        request_digest.update(msg.text.as_bytes());
        request_digest.update([u8::from(msg.forwarded)]);
        request_digest.update(encode(&msg.assignment).as_bytes());
        request_digest.update(valid_for.duration_ms().to_be_bytes());
        let request_fingerprint = request_digest
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let mut operation_digest = Sha256::new();
        operation_digest.update(sender_identity.as_bytes());
        operation_digest.update([0]);
        operation_digest.update(idempotency_key.as_bytes());
        let operation_id = operation_digest
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let record_key = format!("m17:broadcast-audience:{operation_id}");
        let audience_raw: Option<String> =
            self.conn.hget(self.keys.receipt_meta_key(), &record_key)?;
        let mut audience: Option<M17BroadcastAudience> = audience_raw
            .map(|raw| decode(&self.keys.receipt_meta_key(), &raw))
            .transpose()?;
        if audience.is_none() {
            let mut recipients = BTreeMap::new();
            for host in self.machine_hosts()? {
                for registration in self
                    .published_directory_registrations(&host)?
                    .unwrap_or_default()
                {
                    let Some(address) = registration.full_address() else {
                        continue;
                    };
                    if sender_address == address {
                        continue;
                    }
                    let Some(current) = self.current_registration(&registration.name)? else {
                        continue;
                    };
                    if current.binding.address != address {
                        continue;
                    }
                    recipients.insert(
                        registration.name.clone(),
                        M17BroadcastRecipient {
                            queue: registration.name.clone(),
                            address,
                            binding: current.binding,
                        },
                    );
                }
            }
            let candidate = M17BroadcastAudience {
                version: 1,
                sender: sender_identity.clone(),
                request_fingerprint: request_fingerprint.clone(),
                recipients: recipients.into_values().collect(),
                dispositions: BTreeMap::new(),
            };
            let _: bool = self.conn.hset_nx(
                self.keys.receipt_meta_key(),
                &record_key,
                encode(&candidate),
            )?;
            let audience_raw: Option<String> =
                self.conn.hget(self.keys.receipt_meta_key(), &record_key)?;
            audience = audience_raw
                .map(|raw| decode(&self.keys.receipt_meta_key(), &raw))
                .transpose()?;
        }
        let mut audience = audience.ok_or(Error::DeliveryPreparation(
            "broadcast audience record is unavailable",
        ))?;
        if audience.version != 1
            || audience.sender != sender_identity
            || audience.request_fingerprint != request_fingerprint
        {
            return Err(Error::DeliveryPreparation(
                "broadcast idempotency key conflicts with its original sender",
            ));
        }
        let mut results = Vec::with_capacity(audience.recipients.len());
        for retained in audience.recipients.clone() {
            let name = retained.queue.clone();
            match audience.dispositions.get(name.as_str()) {
                Some(M17BroadcastDisposition::Queued { original_id })
                | Some(M17BroadcastDisposition::AlreadyQueued { original_id }) => {
                    results.push((name, original_id.clone(), false));
                    continue;
                }
                Some(M17BroadcastDisposition::Refused) => {
                    return Err(Error::DeliveryPreparation(
                        "broadcast recipient was refused under the initial audience binding",
                    ));
                }
                Some(M17BroadcastDisposition::Pending) | None => {}
            }
            if let Some(current) = self.current_registration(&name)?
                && (current.binding.address != retained.address
                    || current.binding.identity != retained.binding.identity
                    || current.binding.native != retained.binding.native)
            {
                audience
                    .dispositions
                    .insert(name.to_string(), M17BroadcastDisposition::Refused);
                let _: usize =
                    self.conn
                        .hset(self.keys.receipt_meta_key(), &record_key, encode(&audience))?;
                return Err(Error::DeliveryPreparation(
                    "broadcast recipient binding changed since audience capture",
                ));
            }
            if !audience.dispositions.contains_key(name.as_str()) {
                audience
                    .dispositions
                    .insert(name.to_string(), M17BroadcastDisposition::Pending);
                let _: usize =
                    self.conn
                        .hset(self.keys.receipt_meta_key(), &record_key, encode(&audience))?;
            }
            let mut direct = msg.clone();
            direct.to = Target::Agent(name.clone());
            let mut digest = Sha256::new();
            digest.update(idempotency_key.as_bytes());
            digest.update([0]);
            digest.update(name.as_str().as_bytes());
            let suffix = digest
                .finalize()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>();
            let key = format!("agent-msg-broadcast:{suffix}");
            match self.send_once_with_validity(&direct, &key, valid_for) {
                Ok((original_id, queued)) => {
                    audience.dispositions.insert(
                        name.to_string(),
                        if queued {
                            M17BroadcastDisposition::Queued {
                                original_id: original_id.clone(),
                            }
                        } else {
                            M17BroadcastDisposition::AlreadyQueued {
                                original_id: original_id.clone(),
                            }
                        },
                    );
                    let _: usize = self.conn.hset(
                        self.keys.receipt_meta_key(),
                        &record_key,
                        encode(&audience),
                    )?;
                    results.push((name, original_id, queued));
                }
                Err(error) => {
                    // Keep Pending: the direct operation may have committed while
                    // its reply was lost. Retry the same operation key to reconcile it.
                    return Err(error);
                }
            }
        }
        Ok(results)
    }

    /// Enqueues one native reply only while its exact source registration is current.
    /// `None` means retirement/replacement won the race; `Some(false)` is an
    /// idempotent replay whose reply was already enqueued.
    #[implements("FR-19430-AC-4", "FR-19430-AC-7")]
    pub fn send_openshell_reply_once(
        &mut self,
        recipient: &crate::OpenShellRecipient,
        msg: &Message,
        idempotency_key: &str,
    ) -> Result<Option<bool>> {
        let address = recipient.validate()?;
        Self::validate_external_message(msg)?;
        Self::validate_message(msg)?;
        let Target::Agent(sender) = &msg.to else {
            return Err(Error::UnverifiedEnrollment {
                reason: "native reply must target one agent".into(),
            });
        };
        if idempotency_key.is_empty()
            || idempotency_key.len() > 512
            || idempotency_key.chars().any(char::is_control)
        {
            return Err(Error::UnverifiedEnrollment {
                reason: "invalid native reply idempotency key".into(),
            });
        }
        let replies = self.keys.openshell_replies_key();
        let already_sent: bool = self.conn.hexists(&replies, idempotency_key)?;
        if already_sent {
            return Ok(Some(false));
        }

        let machine: MachineName = address.server().parse()?;
        let session: SessionId = recipient.thread_id.parse()?;
        let name = AgentName::for_session(&machine, &session);
        let crate::DirectoryRead::Unique(source) = self.directory_recipient(&address)? else {
            return Ok(None);
        };
        if source.registration.name != name
            || source.registration.machine != machine
            || source.registration.session_id.as_ref() != Some(&session)
            || self.openshell_recipient(&name)?.as_ref() != Some(recipient)
        {
            return Ok(None);
        }
        let destination = self
            .current_registration(sender)?
            .ok_or_else(|| Error::UnknownAgent(sender.clone()))?;
        let crate::DirectoryRead::Unique(destination) =
            self.directory_recipient(&destination.binding.address)?
        else {
            return Err(Error::DirectoryChanged);
        };
        if destination.registration.name != *sender {
            return Err(Error::DirectoryChanged);
        }
        let mut publications = source.fences;
        publications.extend(destination.fences);
        if self.enqueue_receipted(
            msg,
            std::slice::from_ref(sender),
            &publications,
            Some(idempotency_key),
        )? {
            Ok(Some(true))
        } else {
            let already_sent: bool = self.conn.hexists(&replies, idempotency_key)?;
            Ok(already_sent.then_some(false))
        }
    }

    /// Whether this exact popped batch is still present for its original consumer.
    pub fn batch_is_inflight(
        &mut self,
        agent: &AgentName,
        batch: crate::BatchId,
        popper: crate::Popper,
    ) -> Result<bool> {
        let rows: Vec<Vec<u8>> = self.conn.lrange(self.keys.inflight_key(agent), 0, -1)?;
        let expected_batch = batch.to_string();
        let expected_popper = [popper.letter() as u8];
        Ok(rows.iter().any(|row| {
            let mut fields = row.splitn(4, |byte| *byte == b' ');
            fields.next() == Some(expected_batch.as_bytes())
                && fields.next() == Some(expected_popper.as_slice())
        }))
    }

    /// How many messages are waiting in `agent`'s inbox.
    ///
    /// Lets a poller (e.g. `relay-watcher`) skip the `herdr agent get` round trip
    /// for leads with nothing queued, and lets a caller (a hook, a plugin) check
    /// whether there is anything to deliver before doing something disruptive
    /// like starting a new turn.
    pub fn inbox_len(&mut self, agent: &AgentName) -> Result<usize> {
        let key = self.keys.inbox_key(agent);
        let len: usize = self.conn.llen(&key)?;
        Ok(len)
    }

    /// Reads up to `max` pending messages without changing `agent`'s inbox.
    /// Entries are returned oldest first; undecodable entries are reported and
    /// remain queued.
    #[implements("FR-012-AC-6")]
    pub fn peek_inbox(&mut self, agent: &AgentName, max: NonZeroUsize) -> Result<PeekResult> {
        let key = self.keys.inbox_key(agent);
        let stop = isize::try_from(max.get() - 1).unwrap_or(isize::MAX);
        let raw: Vec<Vec<u8>> = self.conn.lrange(&key, 0, stop)?;
        let (messages, rejected) = decode_entries(&key, raw);
        Ok(PeekResult { messages, rejected })
    }

    /// How many messages wait in each of `agents`' inboxes, in one pipelined
    /// request, in the order given (AGE-2028): a poller checking every lead pays
    /// one round trip, not one per lead. A failure on one inbox (a key of the
    /// wrong type) is that entry's error and leaves the others readable; only a
    /// failure of the connection itself fails the call.
    pub fn inbox_lens(&mut self, agents: &[&AgentName]) -> Result<Vec<Result<usize>>> {
        if agents.is_empty() {
            return Ok(Vec::new());
        }
        let mut pipe = redis::pipe();
        pipe.ignore_errors();
        for agent in agents {
            pipe.cmd("LLEN").arg(self.keys.inbox_key(agent));
        }
        let lens: Vec<redis::RedisResult<usize>> = pipe.query(&mut self.conn)?;
        Ok(lens
            .into_iter()
            .map(|len| len.map_err(Error::from))
            .collect())
    }

    /// The id of the newest entry of the message log, or `0-0` when there is
    /// none: where [`Relay::wait_for_log`] starts listening from. Read it
    /// *before* looking at the inboxes, so a message sent in between wakes the
    /// next wait instead of being missed.
    pub fn log_tail_id(&mut self) -> Result<String> {
        let reply: StreamRangeReply =
            self.conn
                .xrevrange_count(self.keys.log_key(), "+", "-", 1)?;
        Ok(reply
            .ids
            .into_iter()
            .next()
            .map_or_else(|| "0-0".to_owned(), |entry| entry.id))
    }

    /// Blocks up to `block` for an entry newer than `after` on the message log
    /// (`XREAD BLOCK`): every send appends one. Returns whether one arrived.
    /// The log is capped and shared by every machine's traffic, so an arrival
    /// says "look at your inboxes", not "your inbox has mail".
    ///
    /// The connection's read timeout is widened for the wait, so `block` may
    /// exceed it, and put back afterwards.
    pub fn wait_for_log(&mut self, after: &str, block: Duration) -> Result<bool> {
        /// Slack over `block` before the socket itself gives up.
        const SLACK: Duration = Duration::from_secs(1);
        let armed = self.timeout.get();
        self.conn.set_read_timeout(Some(block + SLACK))?;
        let reply = redis::cmd("XREAD")
            .arg("BLOCK")
            // `BLOCK 0` waits forever, so a sub-millisecond wait is one millisecond.
            .arg(u64::try_from(block.as_millis()).unwrap_or(u64::MAX).max(1))
            .arg("COUNT")
            .arg(1)
            .arg("STREAMS")
            .arg(self.keys.log_key())
            .arg(after)
            .query::<redis::Value>(&mut self.conn);
        // Put the timeout back even when the wait failed: a caller that keeps
        // the connection after a data error must not keep a widened timeout.
        let restored = self.conn.set_read_timeout(Some(armed));
        let reply = reply?;
        restored?;
        Ok(!matches!(reply, redis::Value::Nil))
    }

    /// Puts `messages` back at the front of `agent`'s inbox, in their original
    /// order, so a later pop sees them exactly as if they had never been
    /// popped. For a caller holding messages that no in-flight record covers (a
    /// message popped with [`Relay::pop_inbox`]); a claimed batch goes back with
    /// [`Relay::requeue_batch`], which does not depend on the caller still
    /// holding the messages.
    ///
    /// Also appends a wake entry (field `requeued`, no `msg`) to the message log
    /// in the same transaction, so a watcher blocked on the log looks at the
    /// inbox now instead of at its next sweep; [`Relay::log`] skips it.
    #[implements("FR-081-AC-2")]
    pub fn requeue_front(
        &mut self,
        agent: &AgentName,
        messages: &[crate::receipts::InboxEntry],
    ) -> Result<()> {
        for entry in messages {
            // The public projection is mutable; only the original bytes will be written.
            let original =
                receipts::decode_message(&entry.stored).map_err(|source| Error::Decode {
                    key: self.keys.inbox_key(agent),
                    source,
                })?;
            Self::validate_external_message(&original)?;
            Self::validate_external_message(&entry.message)?;
            self.validate_restored_validity(&entry.stored)?;
        }
        if messages.is_empty() {
            return Ok(());
        }
        let body = inflight::script(
            include_str!("store/lua/common.lua"),
            include_str!("store/lua/receipt_front.lua"),
        );
        let mut command = redis::cmd("EVAL");
        command
            .arg(body)
            .arg(2)
            .arg(self.keys.inbox_key(agent))
            .arg(self.keys.log_key())
            .arg(agent.as_str())
            .arg(LOG_CAP);
        for entry in messages {
            command.arg(&entry.stored);
        }
        let _: i64 = command
            .arg(self.keys.receipt_stream_key())
            .arg(self.keys.receipt_meta_key())
            .query(&mut self.conn)?;
        Ok(())
    }

    /// Removes and returns up to `max` pending messages for `agent`, oldest first.
    /// The pop is fenced against concurrent inbox changes, so two consumers never
    /// get the same message. Ticket handoffs remain available to a scoped claim.
    /// This is the plain pop behind `agent-msg inbox` (a human's read, and the
    /// opencode plugin's `inbox --json` delivery): it records nothing in flight, so
    /// what it pops is at-most-once. The opencode delivery needs a claim and an
    /// acknowledgement (AGE-2051); the hook and the watcher pop with
    /// [`Relay::pop_inbox_budget`].
    ///
    /// One undecodable entry (someone wrote to the inbox key by hand) does not
    /// lose the rest of the batch: it is popped and reported in `rejected`, while
    /// every entry that decoded cleanly still comes back in `messages`.
    #[implements("FR-078-AC-3", "FR-067-AC-12", "FR-081-AC-3", "FR-081-AC-4")]
    pub fn pop_inbox(&mut self, agent: &AgentName, max: NonZeroUsize) -> Result<PopResult> {
        let key = self.keys.inbox_key(agent);
        let fleet = self.keys.codex_fleet_key(agent);
        // Bytes, not `String`: the server has already removed the batch when
        // the reply is converted, so an entry that is not UTF-8 must be
        // reported as rejected, not fail the pop and lose its neighbours.
        let body = inflight::script(
            include_str!("store/lua/common.lua"),
            concat!(
                include_str!("store/lua/recovery_pop.lua"),
                "\n",
                include_str!("store/lua/receipt_plain_pop.lua")
            ),
        );
        let raw = self.watched_handoff(&[key.clone(), fleet.clone()], |relay| {
            let stop = isize::try_from(max.get().saturating_sub(1)).unwrap_or(isize::MAX);
            let rows: Vec<Vec<u8>> = relay.conn.lrange(&key, 0, stop)?;
            relay.watch_assignment_proofs(rows.iter().map(Vec::as_slice))?;
            let mut held: Vec<_> = rows
                .iter()
                .filter(|entry| handoff::handoff_original(entry).is_some())
                .collect();
            let mut txn = redis::pipe();
            txn.atomic();
            let mut suppressed = Vec::new();
            let mut events = Vec::new();
            let now = relay.relay_now_ms()?;
            let fleet_reserved: bool = relay.conn.exists(&fleet)?;
            for row in &rows {
                let Ok((message, metadata)) = receipts::decode_delivery_entry(row) else { continue; };
                if fleet_reserved && let Some(meta) = &metadata
                    && relay.conn.hexists::<_, _, bool>(&fleet, &meta.original)?
                {
                    if !held.contains(&row) { held.push(row); }
                    continue;
                }
                let Some(stamp) = &message.assignment else { continue; };
                match relay.check_assignment(agent, stamp)? {
                    crate::delivery::AssignmentState::Superseded => {
                        let metadata = metadata.ok_or(Error::DeliveryPreparation("managed entry has no receipt identity"))?;
                        txn.lrem(&key, 1, row).ignore();
                        events.push(crate::receipts::ReceiptEvent {
                            event_id: format!("{}/plain/superseded_assignment", metadata.original), original_id: metadata.original,
                            attempt_id: None, outcome: crate::receipts::ReceiptOutcome::Removed,
                            sender: message.from.to_string(), target: agent.to_string(), event_time_ms: Some(now), observed_at_ms: now,
                            evidence: None, reason: Some("superseded_assignment".into()), handoff: None,
                        });
                        suppressed.push(row);
                    }
                    crate::delivery::AssignmentState::RecipientUncertain => {
                        if !held.contains(&row) { held.push(row); }
                        eprintln!("ix-relay: retained a managed assignment for {agent}: native recipient proof unavailable");
                    }
                    _ => {
                        let unresolved = relay.keys.codex_fleet_unresolved_key(agent, &stamp.session);
                        if relay.conn.exists::<_, bool>(&unresolved)? && !held.contains(&row) {
                            held.push(row);
                        }
                    }
                }
            }
            if !events.is_empty() {
                redis::cmd("WATCH").arg(&[relay.keys.receipt_stream_key(), relay.keys.receipt_meta_key()]).exec(&mut relay.conn)?;
                relay.append_handoff_receipts(&mut txn, &events)?;
            }
            let count = rows.len().saturating_sub(held.len() + suppressed.len());
            for row in held {
                txn.lrem(&key, 1, row.as_slice())
                    .ignore()
                    .rpush(&key, row.as_slice())
                    .ignore();
            }
            if count == 0 {
                txn.cmd("PING").ignore();
                relay.execute_handoff(&txn)?;
                return Ok(Vec::new());
            }
            txn.cmd("EVAL")
                .arg(body)
                .arg(1)
                .arg(&key)
                .arg(count)
                .arg(relay.keys.receipt_stream_key())
                .arg(relay.keys.receipt_meta_key());
            let (raw,): (Vec<Vec<u8>>,) = txn
                .query::<Option<_>>(&mut relay.conn)?
                .ok_or(Error::HandoffRejected("inbox changed before plain read"))?;
            Ok(raw)
        })?;
        let (messages, rejected) = decode_entries(&key, raw);
        Ok(PopResult { messages, rejected })
    }

    /// Up to `max` logged messages sent at or after `since_ms` (Unix milliseconds,
    /// the log's own clock), oldest first. When more than `max` were sent in the
    /// window, returns the most recent `max` of them.
    pub fn log(&mut self, since_ms: i64, max: usize) -> Result<Vec<Message>> {
        let key = self.keys.log_key();
        let start = since_ms.max(0).to_string();
        // XREVRANGE walks newest-first, so a COUNT cap keeps the most recent
        // `max` entries instead of XRANGE's oldest `max`. Reverse back to
        // oldest-first for callers.
        let reply: StreamRangeReply = self.conn.xrevrange_count(&key, "+", start, max)?;
        reply
            .ids
            .iter()
            .rev()
            .filter_map(|entry| entry.get::<String>("msg"))
            .map(|json| {
                receipts::decode_message(json.as_bytes()).map_err(|source| Error::Decode {
                    key: key.clone(),
                    source,
                })
            })
            .collect()
    }

    /// Every retained logged message at or after `since_ms` (Unix milliseconds,
    /// the log's Redis stream clock), oldest first. The stream is already
    /// retention-capped, so this reads the complete retained window without a
    /// second caller-chosen limit.
    pub fn log_since(&mut self, since_ms: i64) -> Result<Vec<Message>> {
        let key = self.keys.log_key();
        let start = format!("{}-0", since_ms.max(0));
        let reply: StreamRangeReply = redis::cmd("XRANGE")
            .arg(&key)
            .arg(start)
            .arg("+")
            .query(&mut self.conn)?;
        reply
            .ids
            .iter()
            .filter_map(|entry| entry.get::<String>("msg"))
            .map(|json| {
                receipts::decode_message(json.as_bytes()).map_err(|source| Error::Decode {
                    key: key.clone(),
                    source,
                })
            })
            .collect()
    }

    /// Files a new escalation and returns it, status [`EscalationStatus::Waiting`].
    /// The id is drawn from an `INCR` counter (`e1`, `e2`, ...): short and
    /// human-typeable, unique for this bus regardless of prefix collisions
    /// between test runs sharing one Redis (each test uses its own prefix).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidSessionId`] when `new.session_id` doesn't look like a
    /// harness session id — it's eventually passed verbatim to `claude
    /// --resume <sid>` by `investigate`.
    ///
    /// [`Error::UnsafeEscalationText`] when `new.context`, one of
    /// `new.options`, or `new.recommendation` contains a control character
    /// other than `\n`/`\t` (see `escalation.rs`'s `validate_safe_text`
    /// for why). Checked before anything is written: a rejected escalation
    /// is never partially stored.
    pub fn escalate(&mut self, new: EscalationFiling) -> Result<Escalation> {
        new.validate()?;

        let n: u64 = self.conn.incr(self.keys.esc_seq_key(), 1)?;
        let id = EscalationId::from_counter(n);
        let meta = EscalationMeta {
            id: id.clone(),
            filing: new,
        };
        let created_at_ms = meta.filing.created_at_ms;
        let meta_json = encode(&meta);
        let fields: [(&str, &str); 4] = [
            ("meta", meta_json.as_str()),
            ("status", EscalationStatus::Waiting.as_str()),
            ("decision", ""),
            ("revision", "1"),
        ];
        let mut pipe = redis::pipe();
        pipe.atomic();
        pipe.hset_multiple(self.keys.esc_key(&id), &fields).ignore();
        pipe.zadd(self.keys.esc_index_key(), id.as_str(), created_at_ms)
            .ignore();
        let () = pipe.query(&mut self.conn)?;
        Ok(meta.into_escalation(EscalationStatus::Waiting, None, 1))
    }

    /// Looks up one escalation by id.
    ///
    /// # Errors
    ///
    /// [`Error::EscalationNotFound`] when no such id exists.
    pub fn get(&mut self, id: &EscalationId) -> Result<Escalation> {
        let key = self.keys.esc_key(id);
        let fields: HashMap<String, String> = self.conn.hgetall(&key)?;
        if fields.is_empty() {
            return Err(Error::EscalationNotFound(id.to_string()));
        }
        decode_escalation(id, &fields)
    }

    /// Every escalation, oldest first, optionally filtered to one `status`.
    ///
    /// One entry that fails to decode (a hand-edited or half-written hash;
    /// shouldn't happen — the index and the hash are written together in
    /// `escalate`'s atomic pipe and nothing ever deletes one without the
    /// other) does not lose the rest of the listing: it's reported in
    /// [`EscalationList::rejected`] instead, same as a bad inbox entry is in
    /// [`PopResult::rejected`].
    pub fn list(&mut self, status: Option<EscalationStatus>) -> Result<EscalationList> {
        let raw_ids: Vec<String> = self.conn.zrange(self.keys.esc_index_key(), 0, -1)?;
        // An index entry that is not a valid id could alias another key
        // (`seq`, `index`): report it, never look it up.
        let mut ids = Vec::with_capacity(raw_ids.len());
        let mut rejected = Vec::new();
        for raw in raw_ids {
            match raw.parse::<EscalationId>() {
                Ok(id) => ids.push(id),
                Err(e) => rejected.push((raw, e)),
            }
        }
        if ids.is_empty() && rejected.is_empty() {
            return Ok(EscalationList::default());
        }
        // One pipelined round trip for every hash, rather than one HGETALL
        // per id: a listing with N escalations costs one round trip instead
        // of N.
        let mut pipe = redis::pipe();
        for id in &ids {
            pipe.hgetall(self.keys.esc_key(id));
        }
        let all_fields: Vec<HashMap<String, String>> = pipe.query(&mut self.conn)?;

        let mut escalations = Vec::with_capacity(ids.len());
        for (id, fields) in ids.into_iter().zip(all_fields) {
            if fields.is_empty() {
                rejected.push((
                    id.to_string(),
                    Error::CorruptEscalation {
                        id: id.to_string(),
                        reason: "indexed but the hash is empty or missing".to_owned(),
                    },
                ));
                continue;
            }
            match decode_escalation(&id, &fields) {
                Ok(esc) if status.is_none_or(|s| s == esc.status) => escalations.push(esc),
                Ok(_) => {}
                Err(e) => rejected.push((id.to_string(), e)),
            }
        }
        Ok(EscalationList {
            escalations,
            rejected,
        })
    }

    /// The next attempt number for investigating `id`, starting at 1. Backs
    /// `investigate`'s herdr agent name (`esc-<id>-<attempt>`): herdr agent
    /// names must be unique among live agents, and `investigate` can be run
    /// more than once on the same escalation (a second investigation is
    /// allowed — see [`Relay::set_investigating`]), so a fixed name would
    /// collide with the first attempt's still-open pane.
    pub fn next_investigation_attempt(&mut self, id: &EscalationId) -> Result<u64> {
        let key = self.keys.esc_attempts_key(id);
        let n: u64 = self.conn.incr(key, 1)?;
        Ok(n)
    }

    /// Delivers a notice from `from` to `human`, bypassing the
    /// registered-recipient check [`Relay::send`] enforces for every other
    /// target. Deliberately narrow — takes a specific `human` `AgentName`
    /// rather than a whole [`Message`] with a [`Target`] that could be
    /// [`Target::All`], so there's no broadcast-to-everyone case to refuse at
    /// runtime. The only caller is `escalate`/`resolve` notifying the operator, who
    /// runs no hook and so never registers on the bus the way a lead does.
    /// Anything else that wants to reach an unregistered name should not use
    /// this.
    ///
    /// Still enforces [`MAX_MESSAGE_BYTES`], and still logs the message, same
    /// as [`Relay::send`].
    ///
    /// # Errors
    ///
    /// [`Error::MessageTooLarge`] when `text` exceeds [`MAX_MESSAGE_BYTES`].
    pub fn notify_human(
        &mut self,
        from: &AgentName,
        human: &AgentName,
        text: &str,
        sent_at_ms: i64,
    ) -> Result<()> {
        if text.len() > MAX_MESSAGE_BYTES {
            return Err(Error::MessageTooLarge {
                len: text.len(),
                max: MAX_MESSAGE_BYTES,
            });
        }
        let msg = Message {
            from: from.clone(),
            to: Target::Agent(human.clone()),
            text: text.to_owned(),
            sent_at_ms,
            forwarded: false,
            assignment: None,
        };
        let json = encode(&msg);
        let mut pipe = redis::pipe();
        pipe.atomic();
        pipe.rpush(self.keys.inbox_key(human), &json).ignore();
        pipe.cmd("XADD")
            .arg(self.keys.log_key())
            .arg("MAXLEN")
            .arg("~")
            .arg(LOG_CAP)
            .arg("*")
            .arg("msg")
            .arg(&json)
            .ignore();
        let () = pipe.query(&mut self.conn)?;
        Ok(())
    }

    /// Marks `id` as [`EscalationStatus::Investigating`]. Allowed from
    /// `Waiting` or `Investigating` (a second investigation is fine — the operator
    /// starting a second look doesn't change anything); refused once
    /// resolved.
    ///
    /// # Errors
    ///
    /// [`Error::EscalationNotFound`] when no such id exists.
    /// [`Error::EscalationAlreadyResolved`] when it was already resolved.
    pub fn set_investigating(&mut self, id: &EscalationId) -> Result<Escalation> {
        self.transition(
            id,
            &[EscalationStatus::Waiting, EscalationStatus::Investigating],
            EscalationStatus::Investigating,
            None,
            None,
        )
    }

    /// Marks `id` as [`EscalationStatus::Resolved`] with `decision`, atomically.
    /// Allowed from `Waiting` or `Investigating`; resolution is terminal.
    ///
    /// The transition runs as one Lua script server-side, so two concurrent
    /// `resolve` calls on the same id can never both succeed: Redis executes
    /// scripts one at a time, so whichever runs first wins and the second
    /// observes the already-`resolved` status and gets
    /// [`Error::EscalationAlreadyResolved`].
    ///
    /// # Errors
    ///
    /// [`Error::EmptyDecision`] when `decision` is empty or only whitespace (a
    /// resolved escalation always records a real one). Checked before Redis is touched.
    /// [`Error::EscalationNotFound`] when no such id exists.
    /// [`Error::EscalationAlreadyResolved`] when it was already resolved.
    pub fn resolve(&mut self, id: &EscalationId, decision: &str) -> Result<Escalation> {
        if decision.trim().is_empty() {
            return Err(Error::EmptyDecision { id: id.to_string() });
        }
        self.transition(
            id,
            &[EscalationStatus::Waiting, EscalationStatus::Investigating],
            EscalationStatus::Resolved,
            Some(("decision", decision)),
            None,
        )
    }

    /// Resolves an escalation only if its status still matches the caller's
    /// exact status and revision observation. The status and revision checks
    /// and decision write remain one Redis operation. This is a concurrency
    /// fence; existing operator authorization is still enforced by the caller.
    #[implements("FR-1586-AC-1", "FR-1586-AC-4")]
    pub fn resolve_if_status(
        &mut self,
        id: &EscalationId,
        expected_status: EscalationStatus,
        expected_revision: u64,
        decision: &str,
    ) -> Result<Escalation> {
        if decision.trim().is_empty() {
            return Err(Error::EmptyDecision { id: id.to_string() });
        }
        if expected_status == EscalationStatus::Resolved {
            return Err(Error::EscalationAlreadyResolved(id.to_string()));
        }
        self.transition(
            id,
            &[expected_status],
            EscalationStatus::Resolved,
            Some(("decision", decision)),
            Some(expected_revision),
        )
    }

    /// Apply or read back one exact M65 owner command by its stable lookup.
    ///
    /// This internal owner operation is not an authentication boundary. Only
    /// an authenticated Panel handoff may call it; no such ingress currently
    /// exists in Relay, so the method is crate-private and the M17 `Message`
    /// command records a refusal until M16 sender/recipient evidence is
    /// available. M23 answers atomically compare the exact subject revision
    /// and expected status while storing the terminal owner readback.
    #[implements("FR-1586-AC-4")]
    #[allow(
        dead_code,
        reason = "positive M65 owner operation stays internal until authenticated Panel ingress exists"
    )]
    pub(crate) fn apply_m65_owner_command(
        &mut self,
        command: M65OwnerCommand,
    ) -> Result<M65OwnerCommit> {
        if command.original.owner != M65Owner::Panel {
            return Err(Error::M65OwnerLookupConflict(command.lookup.0.to_string()));
        }
        let binding = encode(&command);
        let lookup_key = self.keys.m65_owner_lookup_key(command.lookup.0);

        let is_answer = matches!(&command.command, M65Command::Answer { .. });
        let answer = match &command.command {
            M65Command::Message { recipient, .. } => {
                if recipient.owner != M65Owner::M16 || recipient.revision == 0 {
                    return Err(Error::M65OwnerLookupConflict(command.lookup.0.to_string()));
                }
                None
            }
            M65Command::Answer {
                escalation,
                expected_status,
                decision,
            } => {
                if escalation.owner != M65Owner::M23 {
                    return Err(Error::M65OwnerLookupConflict(command.lookup.0.to_string()));
                }
                let id: EscalationId = escalation.id.parse()?;
                if decision.trim().is_empty() {
                    return Err(Error::EmptyDecision { id: id.to_string() });
                }
                crate::escalation::validate_safe_text("decision", decision)?;
                Some((
                    id,
                    expected_status.as_str(),
                    decision.as_str(),
                    escalation.revision,
                ))
            }
        };
        let (escalation_key, expected_revision, expected_status, decision) = match answer {
            Some((id, status, decision, revision)) => (
                self.keys.esc_key(&id),
                revision.to_string(),
                status.to_owned(),
                decision.to_owned(),
            ),
            None => (String::new(), String::new(), String::new(), String::new()),
        };

        // The lookup reservation, exact command bytes, refusal or M23 CAS and
        // applied receipt are one Redis script. A retry with identical bytes
        // returns the stored readback; changing any M65 coordinate conflicts.
        const SCRIPT: &str = r#"
            if redis.call('EXISTS', KEYS[1]) == 1 then
                if redis.call('HGET', KEYS[1], 'binding') ~= ARGV[1] then
                    return 'conflict'
                end
                return 'replay'
            end
            if ARGV[5] == 'message' then
                redis.call('HSET', KEYS[1], 'binding', ARGV[1], 'state', 'refused',
                    'reason', '{\"cause\":\"unknown_evidence\",\"owner\":\"m17\",\"retry_at\":null}')
                return 'refused'
            end
            if redis.call('EXISTS', KEYS[2]) == 0 then
                redis.call('HSET', KEYS[1], 'binding', ARGV[1], 'state', 'refused',
                    'reason', '{\"cause\":\"absent\",\"owner\":\"m23\",\"retry_at\":null}')
                return 'refused'
            end
            local revision = redis.call('HGET', KEYS[2], 'revision')
            local status = redis.call('HGET', KEYS[2], 'status')
            local max_revision = '9223372036854775807'
            local function valid_revision(value)
                if not value or not string.match(value, '^[1-9][0-9]*$') then return false end
                if #value > #max_revision then return false end
                if #value == #max_revision and value > max_revision then return false end
                return true
            end
            if not valid_revision(revision) or not valid_revision(ARGV[2]) then
                redis.call('HSET', KEYS[1], 'binding', ARGV[1], 'state', 'refused',
                    'reason', '{\"cause\":\"unknown_evidence\",\"owner\":\"m23\",\"retry_at\":null}')
                return 'refused'
            end
            if revision ~= ARGV[2] then
                redis.call('HSET', KEYS[1], 'binding', ARGV[1], 'state', 'refused',
                    'reason', '{\"cause\":\"wrong_binding\",\"owner\":\"m23\",\"retry_at\":null}')
                return 'refused'
            end
            if status ~= ARGV[3] or (status ~= 'waiting' and status ~= 'investigating') then
                redis.call('HSET', KEYS[1], 'binding', ARGV[1], 'state', 'refused',
                    'reason', '{\"cause\":\"wrong_binding\",\"owner\":\"m23\",\"retry_at\":null}')
                return 'refused'
            end
            if revision == max_revision then
                redis.call('HSET', KEYS[1], 'binding', ARGV[1], 'state', 'refused',
                    'reason', '{\"cause\":\"unknown_evidence\",\"owner\":\"m23\",\"retry_at\":null}')
                return 'refused'
            end
            local index = #revision
            while index > 0 and string.byte(revision, index) == 57 do index = index - 1 end
            local next_revision
            if index == 0 then
                next_revision = '1' .. string.rep('0', #revision)
            else
                next_revision = string.sub(revision, 1, index - 1) ..
                    string.char(string.byte(revision, index) + 1) ..
                    string.rep('0', #revision - index)
            end
            redis.call('HSET', KEYS[2], 'status', 'resolved', 'decision', ARGV[4], 'revision', next_revision)
            redis.call('HSET', KEYS[1], 'binding', ARGV[1], 'state', 'applied',
                'receipt_revision', next_revision)
            return 'applied'
        "#;
        let kind = if is_answer { "answer" } else { "message" };
        let result: String = redis::Script::new(SCRIPT)
            .key(&lookup_key)
            .key(&escalation_key)
            .arg(&binding)
            .arg(&expected_revision)
            .arg(&expected_status)
            .arg(&decision)
            .arg(kind)
            .invoke(&mut self.conn)?;
        if result == "conflict" {
            return Err(Error::M65OwnerLookupConflict(command.lookup.0.to_string()));
        }
        let fields: HashMap<String, String> = self.conn.hgetall(&lookup_key)?;
        let readback = decode_m65_owner_readback(&command, &fields)?;
        Ok(M65OwnerCommit {
            readback,
            committed_now: result == "applied",
        })
    }

    /// The one atomic status transition both `set_investigating` and
    /// `resolve` build on: refuses unless the escalation's current status is
    /// in `allowed`, then sets `status` to `to` and, when `extra` is given,
    /// one more hash field — all in a single Lua script, so no other caller
    /// can observe or race past the check.
    #[implements("FR-1586-AC-1")]
    fn transition(
        &mut self,
        id: &EscalationId,
        allowed: &[EscalationStatus],
        to: EscalationStatus,
        extra: Option<(&str, &str)>,
        expected_revision: Option<u64>,
    ) -> Result<Escalation> {
        // Returns "ok", "not_found", or "blocked:<current status>".
        const SCRIPT: &str = r"
            if redis.call('EXISTS', KEYS[1]) == 0 then return 'not_found' end
            local status = redis.call('HGET', KEYS[1], 'status')
            if status == 'resolved' then return 'already_resolved' end
            local allowed = {}
            for s in string.gmatch(ARGV[1], '[^,]+') do allowed[s] = true end
            if not allowed[status] then return 'blocked:' .. status end
            local revision = redis.call('HGET', KEYS[1], 'revision')
            local max_revision = '9223372036854775807'
            if not revision then
                revision = '0'
            elseif not string.match(revision, '^[1-9][0-9]*$') or
                #revision > #max_revision or
                (#revision == #max_revision and revision > max_revision) then
                return 'invalid_revision'
            end
            if ARGV[5] ~= '' and revision ~= ARGV[5] then
                return 'revision_changed:' .. revision
            end
            if revision == max_revision then return 'revision_exhausted' end
            local index = #revision
            while index > 0 and string.byte(revision, index) == 57 do index = index - 1 end
            local next_revision
            if index == 0 then
                next_revision = '1' .. string.rep('0', #revision)
            else
                next_revision = string.sub(revision, 1, index - 1) ..
                    string.char(string.byte(revision, index) + 1) ..
                    string.rep('0', #revision - index)
            end
            if ARGV[3] ~= '' then
                redis.call('HSET', KEYS[1], 'status', ARGV[2], ARGV[3], ARGV[4], 'revision', next_revision)
            else
                redis.call('HSET', KEYS[1], 'status', ARGV[2], 'revision', next_revision)
            end
            return 'ok'
        ";
        let key = self.keys.esc_key(id);
        let allowed_arg = allowed
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join(",");
        let (field, value) = extra.unwrap_or(("", ""));
        let outcome: String = redis::Script::new(SCRIPT)
            .key(&key)
            .arg(&allowed_arg)
            .arg(to.as_str())
            .arg(field)
            .arg(value)
            .arg(expected_revision.map_or_else(String::new, |revision| revision.to_string()))
            .invoke(&mut self.conn)?;
        match outcome.as_str() {
            "ok" => self.get(id),
            "not_found" => Err(Error::EscalationNotFound(id.to_string())),
            "already_resolved" => Err(Error::EscalationAlreadyResolved(id.to_string())),
            "invalid_revision" => Err(Error::CorruptEscalation {
                id: id.to_string(),
                reason: "missing or malformed M23 revision".to_owned(),
            }),
            "revision_exhausted" => Err(Error::EscalationRevisionExhausted(id.to_string())),
            value if value.starts_with("revision_changed:") => {
                let actual = value
                    .strip_prefix("revision_changed:")
                    .and_then(|revision| revision.parse::<u64>().ok())
                    .ok_or_else(|| Error::CorruptEscalation {
                        id: id.to_string(),
                        reason: "invalid current revision returned by compare-and-set".to_owned(),
                    })?;
                let expected = expected_revision.ok_or_else(|| Error::CorruptEscalation {
                    id: id.to_string(),
                    reason: "revision mismatch returned without an expected revision".to_owned(),
                })?;
                Err(Error::EscalationRevisionChanged {
                    id: id.to_string(),
                    expected,
                    actual,
                })
            }
            // Only `resolved` is ever excluded from `allowed` today (both
            // callers allow Waiting and Investigating), so this is always a
            // double resolve/investigate; kept as a match on the prefix
            // rather than assuming, so a future third status is refused
            // loudly instead of silently mis-reported.
            other => {
                let blocked_status = other.strip_prefix("blocked:").unwrap_or(other);
                if blocked_status == EscalationStatus::Resolved.as_str()
                    && allowed.contains(&EscalationStatus::Waiting)
                    && allowed.contains(&EscalationStatus::Investigating)
                {
                    Err(Error::EscalationAlreadyResolved(id.to_string()))
                } else if blocked_status.parse::<EscalationStatus>().is_err() {
                    Err(Error::CorruptEscalation {
                        id: id.to_string(),
                        reason: format!("unexpected transition script reply {other:?}"),
                    })
                } else {
                    let expected = allowed
                        .iter()
                        .map(|status| status.as_str())
                        .collect::<Vec<_>>()
                        .join(" or ");
                    Err(Error::EscalationStatusChanged {
                        id: id.to_string(),
                        expected,
                        actual: blocked_status.to_owned(),
                    })
                }
            }
        }
    }
}

/// Decodes one escalation hash (`meta` JSON plus plain `status`/`decision`
/// fields) into an [`Escalation`].
#[implements("FR-1586-AC-1")]
fn decode_escalation(id: &EscalationId, fields: &HashMap<String, String>) -> Result<Escalation> {
    let meta_json = fields.get("meta").ok_or_else(|| Error::CorruptEscalation {
        id: id.to_string(),
        reason: "missing meta field".to_owned(),
    })?;
    let key = format!("esc:{id}");
    let meta: EscalationMeta = decode(&key, meta_json)?;
    let status_raw = fields
        .get("status")
        .ok_or_else(|| Error::CorruptEscalation {
            id: id.to_string(),
            reason: "missing status field".to_owned(),
        })?;
    let status: EscalationStatus = status_raw.parse()?;
    let revision = fields
        .get("revision")
        .and_then(|raw| raw.parse::<u64>().ok())
        .filter(|revision| *revision > 0)
        .unwrap_or(0);
    let decision = fields.get("decision").filter(|d| !d.is_empty()).cloned();
    Ok(meta.into_escalation(status, decision, revision))
}

fn decode_m65_owner_readback(
    command: &M65OwnerCommand,
    fields: &HashMap<String, String>,
) -> Result<M65OwnerReadback> {
    let state = fields
        .get("state")
        .ok_or_else(|| Error::CorruptEscalation {
            id: command.lookup.0.to_string(),
            reason: "M65 lookup has no terminal state".to_owned(),
        })?;
    let readback = match state.as_str() {
        "applied" => {
            let id = match &command.command {
                M65Command::Answer { escalation, .. } => escalation.id.clone(),
                M65Command::Message { .. } => {
                    return Err(Error::CorruptEscalation {
                        id: command.lookup.0.to_string(),
                        reason: "M17 message has an applied receipt without sender binding"
                            .to_owned(),
                    });
                }
            };
            let revision = fields
                .get("receipt_revision")
                .and_then(|raw| raw.parse::<u64>().ok())
                .filter(|revision| *revision > 0)
                .ok_or_else(|| Error::CorruptEscalation {
                    id: command.lookup.0.to_string(),
                    reason: "M65 applied receipt has no valid revision".to_owned(),
                })?;
            M65OwnerReadback::Command {
                lookup: command.lookup,
                original: command.original,
                command: command.command.clone(),
                receipt: M65Reference {
                    owner: M65Owner::M23,
                    id,
                    revision,
                },
            }
        }
        "refused" => {
            let raw = fields
                .get("reason")
                .ok_or_else(|| Error::CorruptEscalation {
                    id: command.lookup.0.to_string(),
                    reason: "M65 refusal has no reason".to_owned(),
                })?;
            let reason: M65Reason = serde_json::from_str(raw).map_err(|source| Error::Decode {
                key: format!("m65-owner:{}", command.lookup.0),
                source,
            })?;
            M65OwnerReadback::Refused {
                lookup: command.lookup,
                original: command.original,
                reason,
            }
        }
        other => {
            return Err(Error::CorruptEscalation {
                id: command.lookup.0.to_string(),
                reason: format!("unexpected M65 lookup state {other:?}"),
            });
        }
    };
    Ok(readback)
}

/// What [`Relay::agents`] found: the registrations that decoded, and the
/// records that did not.
#[derive(Debug, Default)]
pub struct AgentList {
    /// Registered leads, sorted by name.
    pub registrations: Vec<Registration>,
    /// Records skipped because they did not decode, sorted by hash field.
    pub skipped: Vec<SkippedRegistration>,
}

/// One registry record [`Relay::agents`] could not decode.
#[derive(Debug)]
pub struct SkippedRegistration {
    /// The registry hash field (the name the record was stored under).
    pub field: String,
    /// Why it failed to decode.
    pub error: Error,
    /// Legacy diagnostic bytes for [`SkippedRegistration::salvage`]. Authoritative
    /// machine-record reports leave this empty and cannot become a salvage grant.
    pub raw: Vec<u8>,
}

/// What can be read from a registry record this binary refuses to decode, enough
/// for the watcher to apply its prune rule to it (AGE-2027): a record an older
/// binary wrote with an id outside its type's rule must not live forever.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Salvage {
    /// The registry field, as a bus name.
    pub name: AgentName,
    /// When the lead last registered or was seen, Unix milliseconds.
    pub last_seen_ms: i64,
    /// The machine the record names, normalised.
    pub machine: MachineName,
    /// What the record holds for `herdr_pane`.
    pub pane: Salvaged<PaneId>,
    /// What the record holds for `session_id`.
    pub session: Salvaged<SessionId>,
}

/// One optional id of a [`Salvage`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Salvaged<T> {
    /// The record has none (absent or `null`).
    Absent,
    /// The record has one and it is a valid id.
    Valid(T),
    /// The record has one that breaks its type's rule (or is not text): no
    /// herdr can have issued it.
    Refused,
}

impl SkippedRegistration {
    /// The fields the prune rule needs, read from the raw JSON without the id
    /// rules, or `None` when the record is not an object with a bus name field, a
    /// machine that is a machine name and a numeric `last_seen_ms`.
    #[must_use]
    pub fn salvage(&self) -> Option<Salvage> {
        let value: serde_json::Value = serde_json::from_slice(&self.raw).ok()?;
        let object = value.as_object()?;
        Some(Salvage {
            name: self.field.parse().ok()?,
            last_seen_ms: object.get("last_seen_ms")?.as_i64()?,
            machine: MachineName::new(object.get("machine")?.as_str()?).ok()?,
            pane: salvage_id(object.get("herdr_pane")),
            session: salvage_id(object.get("session_id")),
        })
    }
}

/// One optional id member of a record, read for [`Salvage`].
fn salvage_id<T: std::str::FromStr>(member: Option<&serde_json::Value>) -> Salvaged<T> {
    match member {
        None | Some(serde_json::Value::Null) => Salvaged::Absent,
        Some(serde_json::Value::String(s)) => s.parse().map_or(Salvaged::Refused, Salvaged::Valid),
        Some(_) => Salvaged::Refused,
    }
}

impl std::fmt::Display for SkippedRegistration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "skipped registry record {:?}: {}",
            self.field, self.error
        )
    }
}

impl AgentList {
    /// The decodable registrations, after reporting each skipped record to
    /// `report` — for a caller that wants to log them and carry on.
    pub fn into_registrations_reporting(
        self,
        mut report: impl FnMut(&SkippedRegistration),
    ) -> Vec<Registration> {
        self.skipped.iter().for_each(&mut report);
        self.registrations
    }
}

/// What [`Relay::agent_slot`] found under a name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentSlot {
    /// Nobody has registered the name.
    Absent,
    /// A registration that decodes.
    Registered(Box<Registration>),
    /// A record is there but this binary refuses to decode it.
    Unreadable,
}

/// One entry of the hook health stream: a failure record and where it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookHealthEntry {
    /// The record's id, minted when it was appended to the spool: unique to the record.
    /// The bus ships a record once however often it is offered, and readers count one id
    /// once ([`HookHealth::distinct`]). `None` for an entry written without one.
    pub id: Option<String>,
    /// The machine that spooled it, normalised.
    pub machine: MachineName,
    /// The lead's bus name, when the hook knew it.
    pub lead: Option<String>,
    /// The record, as one line of JSON.
    pub record: String,
}

/// What popping an inbox found: the messages that decoded cleanly, and any raw
/// entries that did not.
#[derive(Debug, Default)]
pub struct PopResult {
    /// Messages ready for the caller, oldest first. Already removed from Redis.
    pub messages: Vec<crate::receipts::InboxEntry>,
    /// Entries popped alongside `messages` that failed to decode. Also already
    /// removed from Redis; the caller decides how to surface them.
    pub rejected: Vec<Error>,
}

/// What a non-destructive inbox peek found: the messages that decoded cleanly,
/// and any raw entries that did not. No entries are removed from Redis.
#[derive(Debug, Default)]
pub struct PeekResult {
    /// Messages waiting in the inbox, oldest first.
    pub messages: Vec<crate::receipts::InboxEntry>,
    /// Entries that failed to decode and remain in the inbox.
    pub rejected: Vec<Error>,
}

/// What the session cache holds for one session ([`Relay::probe_session`]). The
/// default is a session nothing is known about.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionProbe {
    /// Whether the session is suppressed: it never joins the bus.
    pub suppressed: bool,
    /// The bus name remembered for the session, if any.
    pub name: Option<AgentName>,
    /// The remembered name's registration, read in the same request, when it
    /// is there and decodes. The hook takes the lane address of its activity
    /// event from it.
    pub registration: Option<Registration>,
}

/// The usable entries of a hook health stream reply, in reply order, and how many
/// it could not use.
fn hook_health_of(reply: &StreamRangeReply) -> HookHealth {
    let mut entries = Vec::with_capacity(reply.ids.len());
    let mut unreadable = 0;
    for entry in &reply.ids {
        // An entry a reader cannot use (a missing field, or a machine outside
        // its type's rule) is counted, never silently dropped.
        let read = (|| {
            let record = entry.get::<String>("rec")?;
            Some(HookHealthEntry {
                // The stream's own `id` field, else the record's: the one rule every
                // reader counts a failure by (FR-030).
                id: entry
                    .get::<String>("id")
                    .filter(|id| !id.is_empty())
                    .or_else(|| record_id(&record)),
                machine: entry.get::<String>("machine")?.parse().ok()?,
                lead: entry.get::<String>("lead").filter(|l| !l.is_empty()),
                record,
            })
        })();
        match read {
            Some(e) => entries.push(e),
            None => unreadable += 1,
        }
    }
    HookHealth {
        entries,
        unreadable,
    }
}

/// The `id` member of a failure record's JSON, when it has a non-empty one.
fn record_id(record: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(record)
        .ok()?
        .get("id")?
        .as_str()
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}

impl HookHealth {
    /// The entries with each record id counted once, in order: a second stream entry whose id
    /// was already seen adds nothing (FR-030). An entry with no id is always kept.
    #[must_use]
    pub fn distinct(&self) -> Vec<&HookHealthEntry> {
        let mut seen = std::collections::HashSet::new();
        self.entries
            .iter()
            .filter(|e| e.id.as_deref().is_none_or(|id| seen.insert(id)))
            .collect()
    }
}

/// What [`Relay::hook_health`] read: the usable entries, and how many it could not use.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HookHealth {
    /// The entries, oldest first.
    pub entries: Vec<HookHealthEntry>,
    /// Entries the read left out: a missing field, or a machine that is not a
    /// machine name.
    pub unreadable: usize,
}

/// What a budgeted pop ([`Relay::pop_inbox_budget`]) found: the messages that
/// decoded cleanly, any raw entries that did not, how many messages are still
/// queued in the inbox right after this pop, and the batch to acknowledge.
#[derive(Debug, Default)]
pub struct BudgetPopResult {
    /// Messages ready for the caller, oldest first. Recorded in flight until
    /// [`Relay::ack`]ed (see [`Relay::pop_inbox_budget`]).
    pub messages: Vec<Message>,
    /// For each of `messages`, whether it is a redelivery: it was popped before
    /// and its lease expired without an acknowledgement. Same length as `messages`.
    pub redelivered: Vec<bool>,
    /// Stable receipt identity for each decoded message, when the stored entry
    /// has a receipt envelope. Values align with `messages` and survive requeue
    /// and lease-based redelivery.
    pub original_ids: Vec<Option<String>>,
    /// Whether nothing was taken because the lead already has too much in
    /// flight for this pop (see [`Relay::pop_inbox_budget`]): mail is waiting and
    /// the leases will free the room.
    pub at_cap: bool,
    /// Entries whose redeliveries are spent and that could not be dead-lettered
    /// because the lead's dead-letter key has the wrong type: left in flight.
    pub stuck: usize,
    /// Older dead letters dropped by this pop's reap to keep the list capped.
    pub evicted: usize,
    /// Entries popped alongside `messages` that failed to decode. They are in
    /// the same batch: acknowledging it drops them.
    pub rejected: Vec<Error>,
    /// How many messages are left in the inbox immediately after this pop.
    pub pending: usize,
    /// The in-flight batch to acknowledge once the messages are delivered;
    /// `None` when nothing was popped.
    pub batch: Option<BatchId>,
}

/// Decodes popped inbox entries: the messages that decode, in order, and an
/// error for each entry that does not (not JSON, an unknown member, or not
/// UTF-8).
fn decode_entries(key: &str, raw: Vec<Vec<u8>>) -> (Vec<crate::receipts::InboxEntry>, Vec<Error>) {
    let mut messages = Vec::new();
    let mut rejected = Vec::new();
    for entry in raw {
        match crate::receipts::InboxEntry::try_from(entry.as_slice()) {
            Ok(m) => messages.push(m),
            Err(source) => rejected.push(Error::Decode {
                key: key.to_owned(),
                source,
            }),
        }
    }
    (messages, rejected)
}

fn encode<T: serde::Serialize>(value: &T) -> String {
    // Our types are plain structs of strings and integers; serializing them to a
    // String cannot fail.
    #[expect(
        clippy::expect_used,
        reason = "every encoded type is plain strings, integers and vecs with string keys: serialization is infallible, and a Result here would be an error variant with no producer"
    )]
    serde_json::to_string(value).expect("relay types always serialize")
}

/// [`decode`] for bytes read from Redis, which need not be UTF-8: those fail
/// as a corrupt record like any other undecodable one.
fn decode_bytes<T: serde::de::DeserializeOwned>(key: &str, bytes: &[u8]) -> Result<T> {
    serde_json::from_slice(bytes).map_err(|source| Error::Decode {
        key: key.to_owned(),
        source,
    })
}

fn decode<T: serde::de::DeserializeOwned>(key: &str, json: &str) -> Result<T> {
    serde_json::from_str(json).map_err(|source| Error::Decode {
        key: key.to_owned(),
        source,
    })
}
