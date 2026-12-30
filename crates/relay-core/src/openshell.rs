//! Native OpenShell recipient identity emitted by the managed lead spawner.

use serde::{Deserialize, Serialize};

use crate::{Address, Error, Result};

/// Exact OpenShell and Codex identity needed to resume one managed lead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenShellRecipient {
    /// OpenShell gateway name.
    pub gateway: String,
    /// OpenShell workspace name.
    pub workspace: String,
    /// Native sandbox name.
    pub sandbox_name: String,
    /// Immutable ID returned by `sandbox get` at spawn time.
    pub sandbox_id: String,
    /// Codex thread started inside that sandbox.
    pub thread_id: String,
    /// Verified Herdr lane address from the launch assignment.
    pub lane: String,
}

/// Native recipient plus explicitly approved non-secret launch environment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenShellRegistration {
    /// The six-field handle emitted by SPAWN.
    pub recipient: OpenShellRecipient,
    /// SHA-256 verifier for the token minted by the registering run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_token_verifier: Option<String>,
    /// Explicitly approved process environment from the launch manifest.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exec_env: Vec<OpenShellExecEnv>,
}

/// Lifecycle state from an authenticated exact-sandbox read, or a transport
/// failure reaching its recorded gateway.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenShellLifecycleState {
    /// Provider reports the sandbox is active; it cannot be retired with in-flight mail.
    Active,
    /// Provider reports the sandbox is stopped.
    Stopped,
    /// A successful provider listing confirms the immutable sandbox ID is absent.
    Absent,
    /// The exact gateway could not be reached for provider readback.
    GatewayUnreachable,
}

/// Exact provider coordinates and state read back before native unregister.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenShellLifecycleProof {
    /// Gateway read from the provider command scope.
    pub gateway: String,
    /// Workspace read from the provider command scope.
    pub workspace: String,
    /// Sandbox name returned by the provider or requested for an absence check.
    pub sandbox_name: String,
    /// Immutable sandbox ID from the owner-only spawn handle.
    pub sandbox_id: String,
    /// Provider lifecycle state or recorded-gateway connectivity result.
    pub state: OpenShellLifecycleState,
}

/// One launch-manifest-approved environment value for a native exec.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenShellExecEnv {
    /// Environment variable name.
    pub name: String,
    /// Value approved by the launch manifest.
    pub value: String,
}

impl OpenShellExecEnv {
    /// Validate a narrowly scoped set of non-host launch values.
    pub fn validate(&self) -> Result<()> {
        let valid_name = self.name == "no_proxy"
            || self.name.bytes().enumerate().all(|(index, byte)| {
                byte == b'_' || byte.is_ascii_uppercase() || (index > 0 && byte.is_ascii_digit())
            });
        let fixture_token = self.name.starts_with("SWM")
            && self.name.contains("FIXTURE")
            && self.name.ends_with("_TOKEN");
        if !valid_name
            || self.value.len() > 4096
            || self.value.chars().any(char::is_control)
            || !(matches!(
                self.name.as_str(),
                "SSL_CERT_FILE" | "NO_PROXY" | "no_proxy"
            ) || fixture_token)
        {
            return Err(Error::InvalidName {
                name: "unsupported OpenShell exec environment value".into(),
            });
        }
        Ok(())
    }
}

impl OpenShellRecipient {
    /// Reject incomplete or unsafe handle data before it can become a relay route.
    pub fn validate(&self) -> Result<Address> {
        if [&self.gateway, &self.workspace, &self.sandbox_id]
            .iter()
            .any(|value| {
                value.is_empty() || value.len() > 256 || value.chars().any(char::is_control)
            })
            || self.sandbox_name.is_empty()
            || self.sandbox_name.len() > 19
            || !self
                .sandbox_name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            || !uuid_shape(&self.thread_id)
        {
            return Err(Error::InvalidName {
                name: "invalid OpenShell recipient handle".into(),
            });
        }
        let address: Address = self.lane.parse()?;
        if address.tab().is_none() {
            return Err(Error::InvalidName {
                name: "OpenShell recipient lane must be server:workspace:tab".into(),
            });
        }
        Ok(address)
    }
}

fn uuid_shape(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recipient() -> OpenShellRecipient {
        OpenShellRecipient {
            gateway: "swm1363-b".into(),
            workspace: "default".into(),
            sandbox_name: "swm1458-assigned".into(),
            sandbox_id: "sandbox-id-1".into(),
            thread_id: "01a2c006-b93d-7671-b427-f0970a5fc1c3".into(),
            lane: "titan:dev:aidlc-sandbox".into(),
        }
    }

    #[test]
    fn validates_native_handle_without_confusing_gateway_workspace_and_lane() {
        let target = recipient();
        let address = target.validate().unwrap();
        assert_eq!(address.to_string(), "titan:dev:aidlc-sandbox");
    }

    #[test]
    fn rejects_legacy_or_malformed_native_handles() {
        let mut target = recipient();
        target.thread_id = "not-a-thread".into();
        assert!(target.validate().is_err());
        target = recipient();
        target.lane = "titan:dev".into();
        assert!(target.validate().is_err());
        target = recipient();
        target.sandbox_name = "bad/name".into();
        assert!(target.validate().is_err());
    }
}
