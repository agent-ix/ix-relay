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
