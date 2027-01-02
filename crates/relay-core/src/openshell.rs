//! Native OpenShell recipient identity emitted by the managed lead spawner.

use std::{collections::BTreeMap, fmt};

use ix_trace_rs::implements;
use serde::{Deserialize, Deserializer, Serialize, de};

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
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenShellRegistration {
    /// The six-field handle emitted by SPAWN.
    pub recipient: OpenShellRecipient,
    /// SHA-256 verifier for the token minted by the registering run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_token_verifier: Option<String>,
    /// Exact client executable and XDG roots used by this registering run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_profile: Option<OpenShellClientProfile>,
    /// Explicitly approved process environment from the launch manifest.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exec_env: Vec<OpenShellExecEnv>,
}

impl std::fmt::Debug for OpenShellRegistration {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("OpenShellRegistration")
            .field("recipient", &self.recipient)
            .field("run_token_verifier", &"[redacted]")
            .field("client_profile", &"[private]")
            .field("exec_env", &"[redacted]")
            .finish()
    }
}

/// Client profile captured when this native registration was created.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenShellClientProfile {
    /// Absolute executable path resolved by the registering run.
    pub executable: String,
    /// Home directory used when this client profile was registered.
    pub home: String,
    /// XDG configuration root for the OpenShell client.
    pub xdg_config_home: String,
    /// XDG data root for the OpenShell client.
    pub xdg_data_home: String,
    /// XDG state root for the OpenShell client.
    pub xdg_state_home: String,
}

impl OpenShellClientProfile {
    /// Validates that all client paths are explicit absolute paths.
    pub fn validate(&self) -> Result<()> {
        if [
            &self.executable,
            &self.home,
            &self.xdg_config_home,
            &self.xdg_data_home,
            &self.xdg_state_home,
        ]
        .iter()
        .any(|path| {
            path.is_empty()
                || path.len() > 4096
                || path.chars().any(char::is_control)
                || !std::path::Path::new(path).is_absolute()
        }) {
            return Err(Error::InvalidName {
                name: "invalid OpenShell client profile".into(),
            });
        }
        Ok(())
    }
}

/// Lifecycle state from an authenticated exact-sandbox read, or a transport
/// failure reaching its recorded gateway.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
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
    #[implements("FR-19430-AC-3")]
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
            ) || fixture_token
                || (matches!(self.name.as_str(), "SQLITE_TMPDIR" | "TMPDIR")
                    && self.value == OpenShellFixtureLaunch::TEMP_DIR))
        {
            return Err(Error::InvalidName {
                name: "unsupported OpenShell exec environment value".into(),
            });
        }
        Ok(())
    }
}

/// Owner-declared inputs for the loopback-only synthetic model fixture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenShellFixtureLaunch {
    /// Actor-local certificate authority for the synthetic endpoint.
    pub ca_file: String,
    /// Explicit synthetic credential environment name.
    pub token_env: String,
    /// Locally generated fixture value, never an external provider credential.
    pub synthetic_token: String,
    /// Optional declaration of the fixed private actor temporary directory.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "declared_temp_dir"
    )]
    pub temp_dir: Option<String>,
}

#[implements("FR-19430-AC-3")]
fn declared_temp_dir<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<String>, D::Error> {
    String::deserialize(deserializer).map(Some)
}

impl OpenShellFixtureLaunch {
    /// The only temporary directory the fixture may approve for native exec.
    pub const TEMP_DIR: &str = "/sandbox/.aidlc/codex/tmp";

    /// Build the exact environment approved by this declaration.
    #[implements("FR-19430-AC-3")]
    pub fn environment(&self) -> Result<BTreeMap<String, String>> {
        if !self.token_env.starts_with("SWM")
            || !self.token_env.contains("FIXTURE")
            || !self.token_env.ends_with("_TOKEN")
            || self
                .temp_dir
                .as_deref()
                .is_some_and(|path| path != Self::TEMP_DIR)
        {
            return Err(Error::InvalidName {
                name: "unsupported OpenShell fixture declaration".into(),
            });
        }
        let mut env = BTreeMap::from([
            ("SSL_CERT_FILE".into(), self.ca_file.clone()),
            (self.token_env.clone(), self.synthetic_token.clone()),
            ("NO_PROXY".into(), "127.0.0.1,localhost".into()),
            ("no_proxy".into(), "127.0.0.1,localhost".into()),
        ]);
        if let Some(path) = &self.temp_dir {
            env.insert("SQLITE_TMPDIR".into(), path.clone());
            env.insert("TMPDIR".into(), path.clone());
        }
        for (name, value) in &env {
            OpenShellExecEnv {
                name: name.clone(),
                value: value.clone(),
            }
            .validate()?;
        }
        Ok(env)
    }

    /// Refuse malformed, duplicate or undeclared sidecar values before registration.
    #[implements("FR-19430-AC-3")]
    pub fn approved_exec_env(&self, bytes: &[u8]) -> Result<Vec<OpenShellExecEnv>> {
        let invalid = || Error::InvalidName {
            name: "OpenShell fixture environment does not match its launch manifest".into(),
        };
        if bytes.len() > 16 * 1024 {
            return Err(invalid());
        }
        let FixtureEnvironment(actual) = serde_json::from_slice(bytes).map_err(|_| invalid())?;
        let expected = self.environment()?;
        if actual != expected {
            return Err(invalid());
        }
        Ok(expected
            .into_iter()
            .map(|(name, value)| OpenShellExecEnv { name, value })
            .collect())
    }
}

struct FixtureEnvironment(BTreeMap<String, String>);

impl<'de> Deserialize<'de> for FixtureEnvironment {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct EnvironmentVisitor;
        impl<'de> de::Visitor<'de> for EnvironmentVisitor {
            type Value = FixtureEnvironment;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("an object of distinct fixture environment strings")
            }

            fn visit_map<A: de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut values = BTreeMap::new();
                while let Some((name, value)) = map.next_entry::<String, String>()? {
                    if values.len() == 6 || values.insert(name, value).is_some() {
                        return Err(de::Error::custom(
                            "duplicate or extra fixture environment field",
                        ));
                    }
                }
                Ok(FixtureEnvironment(values))
            }
        }
        deserializer.deserialize_map(EnvironmentVisitor)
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
    use ix_trace_rs::trace;

    use super::*;

    fn fixture(temp: bool) -> OpenShellFixtureLaunch {
        OpenShellFixtureLaunch {
            ca_file: "/sandbox/fixture-tls/ca.crt".into(),
            token_env: "SWM1465_FIXTURE_TOKEN".into(),
            synthetic_token: "synthetic-test-only".into(),
            temp_dir: temp.then(|| OpenShellFixtureLaunch::TEMP_DIR.into()),
        }
    }

    #[test]
    #[trace("FR-19430-AC-3")]
    fn fixture_env_preserves_four_fields_or_requires_the_declared_six() {
        let absent = fixture(false);
        let four = absent.environment().unwrap();
        assert_eq!(
            four.keys().map(String::as_str).collect::<Vec<_>>(),
            [
                "NO_PROXY",
                "SSL_CERT_FILE",
                "SWM1465_FIXTURE_TOKEN",
                "no_proxy"
            ]
        );
        assert!(
            !serde_json::to_value(&absent)
                .unwrap()
                .as_object()
                .unwrap()
                .contains_key("temp_dir")
        );
        assert_eq!(
            absent
                .approved_exec_env(&serde_json::to_vec(&four).unwrap())
                .unwrap()
                .len(),
            4
        );
        let declared = fixture(true);
        let six = declared.environment().unwrap();
        assert_eq!(six.len(), 6);
        for name in ["SQLITE_TMPDIR", "TMPDIR"] {
            assert_eq!(six[name], OpenShellFixtureLaunch::TEMP_DIR);
        }
        assert_eq!(
            declared
                .approved_exec_env(&serde_json::to_vec(&six).unwrap())
                .unwrap()
                .len(),
            6
        );
        assert!(
            absent
                .approved_exec_env(&serde_json::to_vec(&six).unwrap())
                .is_err()
        );
        assert!(
            declared
                .approved_exec_env(&serde_json::to_vec(&four).unwrap())
                .is_err()
        );
    }

    #[test]
    #[trace("FR-19430-AC-3")]
    fn fixture_env_refuses_partial_mismatched_unknown_duplicate_and_oversized_values() {
        let declaration = fixture(true);
        let original = declaration.environment().unwrap();
        for name in ["SQLITE_TMPDIR", "TMPDIR", "NO_PROXY"] {
            let mut partial = original.clone();
            partial.remove(name);
            assert!(
                declaration
                    .approved_exec_env(&serde_json::to_vec(&partial).unwrap())
                    .is_err()
            );
        }
        for name in ["SQLITE_TMPDIR", "TMPDIR"] {
            let mut changed = original.clone();
            changed.insert(name.into(), "/tmp".into());
            assert!(
                declaration
                    .approved_exec_env(&serde_json::to_vec(&changed).unwrap())
                    .is_err()
            );
        }
        let mut extra = original.clone();
        extra.insert("DOCKER_CONFIG".into(), "/sandbox/unused".into());
        assert!(
            declaration
                .approved_exec_env(&serde_json::to_vec(&extra).unwrap())
                .is_err()
        );
        let bytes = serde_json::to_string(&original).unwrap();
        let duplicate = format!(
            "{},\"TMPDIR\":\"{}\"}}",
            &bytes[..bytes.len() - 1],
            OpenShellFixtureLaunch::TEMP_DIR
        );
        assert!(declaration.approved_exec_env(duplicate.as_bytes()).is_err());
        let mut typed = serde_json::to_value(&original).unwrap();
        typed["TMPDIR"] = serde_json::Value::Bool(false);
        assert!(
            declaration
                .approved_exec_env(&serde_json::to_vec(&typed).unwrap())
                .is_err()
        );
        assert!(
            declaration
                .approved_exec_env(&vec![b' '; 16 * 1024 + 1])
                .is_err()
        );
    }

    #[test]
    #[trace("FR-19430-AC-3")]
    fn fixture_env_refuses_declaration_skew_and_all_alternate_temp_paths() {
        let valid = fixture(true);
        for value in [
            serde_json::Value::Null,
            serde_json::json!(false),
            serde_json::json!({}),
        ] {
            let mut json = serde_json::to_value(&valid).unwrap();
            json["temp_dir"] = value;
            assert!(serde_json::from_value::<OpenShellFixtureLaunch>(json).is_err());
        }
        let mut unknown = serde_json::to_value(&valid).unwrap();
        unknown["host_tmpdir"] = serde_json::json!("/tmp");
        assert!(serde_json::from_value::<OpenShellFixtureLaunch>(unknown).is_err());
        let json = serde_json::to_string(&valid).unwrap();
        let duplicate = format!(
            "{},\"temp_dir\":\"{}\"}}",
            &json[..json.len() - 1],
            OpenShellFixtureLaunch::TEMP_DIR
        );
        assert!(serde_json::from_str::<OpenShellFixtureLaunch>(&duplicate).is_err());
        for path in [
            "",
            "/tmp",
            "/host/home/tmp",
            "/sandbox/.aidlc/codex/tmp/",
            "/sandbox/.aidlc/codex/other/../tmp",
            "relative",
            "\n",
        ] {
            let mut declaration = valid.clone();
            declaration.temp_dir = Some(path.into());
            assert!(declaration.environment().is_err());
            for name in ["SQLITE_TMPDIR", "TMPDIR"] {
                assert!(
                    OpenShellExecEnv {
                        name: name.into(),
                        value: path.into()
                    }
                    .validate()
                    .is_err()
                );
            }
        }
        for name in ["SQLITE_TMPDIR", "TMPDIR"] {
            assert!(
                OpenShellExecEnv {
                    name: name.into(),
                    value: OpenShellFixtureLaunch::TEMP_DIR.into()
                }
                .validate()
                .is_ok()
            );
        }
        assert!(
            OpenShellExecEnv {
                name: "HOME".into(),
                value: OpenShellFixtureLaunch::TEMP_DIR.into()
            }
            .validate()
            .is_err()
        );
    }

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
