//! M16 native admission and non-authoritative session-cache updates.
use super::{AgentName, Registration, Relay, Result, SESSION_TTL_SECS, SessionId};
use crate::{
    machine::{RegistrationStatus, Rejection, RejectionCode},
    native_start::RegistrationObservationKind,
};
use ix_trace_rs::implements;

/// Native observation and optional hook-cache changes from one hook invocation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IdentityCommit {
    /// Genuine native observation; this metadata alone cannot admit a binding.
    pub registration: Option<Registration>,
    /// Correlated admitted session to immutable queue hint.
    pub session_name: Option<(SessionId, AgentName)>,
    /// Non-lead session excluded from enrollment.
    pub suppress_session: Option<SessionId>,
}

/// Successful admitted observation/cache outcome.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct CommitOutcome;

impl Relay {
    /// Route an operator observation through M16. A kind string cannot authorize
    /// displacement, reserve an address, clear a fence or forward original mail.
    #[implements("FR-1576-AC-1", "FR-1576-AC-3")]
    pub fn claim_socket_placement(
        &mut self,
        displaced: &Registration,
        claimed: &Registration,
    ) -> Result<crate::registration::ReplacementIntent> {
        if displaced.name == claimed.name || displaced.full_address() != claimed.full_address() {
            return Err(Rejection::new(
                RejectionCode::InvalidIdentity,
                "claim must identify the exact old lane and a distinct proposed successor",
            )
            .into());
        }
        let mut observation = crate::native_start::RegistrationObservation::without_generation(
            RegistrationObservationKind::OperatorClaim,
            displaced,
        );
        observation.successor = Some(claimed.clone());
        let transition = self.observe_registration_source(observation)?.result?;
        transition.next.replacement.ok_or_else(|| {
            Rejection::new(
                RejectionCode::Blocked,
                "claim did not admit a replacement hold",
            )
            .into()
        })
    }

    /// Admit the genuine native observation first. Cache writes carry hints only;
    /// a cache cannot create/renew Live or supply a native generation.
    #[implements("FR-1576-AC-1", "FR-1576-AC-2")]
    pub fn commit_identity(&mut self, commit: &IdentityCommit) -> Result<CommitOutcome> {
        if let Some(registration) = &commit.registration {
            self.normalize_registration_observation(
                RegistrationObservationKind::NativeStart,
                registration,
            )?;
        }
        if let Some((session, name)) = &commit.session_name {
            let state = self.machine_binding_for_queue(name)?.ok_or_else(|| {
                Rejection::new(
                    RejectionCode::EvidenceUnknown,
                    "native session cache has no admitted M16 binding",
                )
            })?;
            if state.binding.native.subject.id != session.as_str()
                || matches!(
                    state.binding.status,
                    RegistrationStatus::Absent | RegistrationStatus::Pruned
                )
            {
                return Err(Rejection::new(
                    RejectionCode::InvalidIdentity,
                    "native session cache differs from its admitted M16 binding",
                )
                .into());
            }
        }
        let mut command = redis::pipe();
        command.atomic();
        if let Some((session, name)) = &commit.session_name {
            command
                .cmd("SET")
                .arg(self.keys.session_key(session))
                .arg(name.as_str())
                .arg("EX")
                .arg(SESSION_TTL_SECS)
                .ignore();
        }
        if let Some(session) = &commit.suppress_session {
            command
                .cmd("SET")
                .arg(self.keys.suppressed_key(session))
                .arg("1")
                .arg("EX")
                .arg(SESSION_TTL_SECS)
                .ignore();
        }
        if commit.session_name.is_some() || commit.suppress_session.is_some() {
            command.query::<()>(&mut self.conn)?;
        }
        Ok(CommitOutcome)
    }
}
