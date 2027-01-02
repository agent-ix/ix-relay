// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Sender-requested ordinary validity and Relay-owned admission clocks (FR-081).

use std::str::FromStr;

use ix_trace_rs::implements;
use serde::{Deserialize, Serialize};

/// Default ordinary-mail validity, independent of the stale warning.
pub const DEFAULT_VALIDITY_MS: i64 = 12 * 60 * 60 * 1_000;

/// A positive, checked validity duration requested by the sender.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValidFor(i64);

impl ValidFor {
    /// Requested validity duration in milliseconds for durable idempotency checks.
    pub(crate) const fn duration_ms(self) -> i64 {
        self.0
    }
}

/// Why a sender validity request was refused before enqueue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ValidityError {
    /// The request is not a positive duration in milliseconds, seconds, minutes or hours.
    #[error("valid-for must be a positive integer followed by ms, s, m or h")]
    InvalidDuration,
    /// Duration arithmetic would overflow the Relay clock.
    #[error("valid-for exceeds the Relay clock range")]
    ClockOverflow,
}

impl Default for ValidFor {
    fn default() -> Self {
        Self(DEFAULT_VALIDITY_MS)
    }
}

impl FromStr for ValidFor {
    type Err = ValidityError;

    #[implements("FR-081-AC-6")]
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let (number, factor) = if let Some(number) = value.strip_suffix("ms") {
            (number, 1)
        } else if let Some(number) = value.strip_suffix('s') {
            (number, 1_000)
        } else if let Some(number) = value.strip_suffix('m') {
            (number, 60_000)
        } else if let Some(number) = value.strip_suffix('h') {
            (number, 3_600_000)
        } else {
            return Err(ValidityError::InvalidDuration);
        };
        if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(ValidityError::InvalidDuration);
        }
        let duration = number
            .parse::<i64>()
            .ok()
            .and_then(|number| number.checked_mul(factor))
            .filter(|duration| *duration > 0)
            .ok_or(ValidityError::InvalidDuration)?;
        Ok(Self(duration))
    }
}

/// Internal admission evidence; public message inputs cannot supply this record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AdmittedValidity {
    policy: ValidityPolicy,
    pub(crate) admitted_at_ms: i64,
    pub(crate) expires_at_ms: i64,
}

impl AdmittedValidity {
    #[implements("FR-081-AC-6")]
    pub(crate) fn new(now: i64, duration: ValidFor) -> Result<Self, ValidityError> {
        Ok(Self {
            policy: ValidityPolicy::RelayAdmissionV1,
            admitted_at_ms: now,
            expires_at_ms: now
                .checked_add(duration.0)
                .ok_or(ValidityError::ClockOverflow)?,
        })
    }

    #[implements("FR-081-AC-7")]
    pub(crate) fn expired(&self, now: i64) -> bool {
        now >= self.expires_at_ms
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum ValidityPolicy {
    #[serde(rename = "relay_admission_v1")]
    RelayAdmissionV1,
}

/// Durable notification intent for one original that expired before submission.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExpiryNotice {
    pub(crate) reason: ExpiryNoticeReason,
    pub(crate) original_id: String,
    pub(crate) sender: crate::AgentName,
    pub(crate) sender_queue: Option<crate::AgentName>,
    pub(crate) target: crate::AgentName,
    pub(crate) expires_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) detail: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ExpiryNoticeReason {
    OrdinaryValidity,
    ManagedNotConsumed,
    DeadLetter,
}

#[cfg(test)]
mod tests {
    use super::*;
    use ix_trace_rs::trace;

    #[test]
    #[trace("FR-081-AC-6", "FR-081-AC-7")]
    fn validity_uses_admission_and_expires_at_equality() {
        let admitted = AdmittedValidity::new(50, ValidFor::default()).unwrap();
        assert_eq!(admitted.expires_at_ms, 50 + DEFAULT_VALIDITY_MS);
        assert!(!admitted.expired(admitted.expires_at_ms - 1));
        assert!(admitted.expired(admitted.expires_at_ms));
        assert_eq!("12h".parse::<ValidFor>().unwrap(), ValidFor::default());
        assert_eq!("1ms".parse::<ValidFor>().unwrap(), ValidFor(1));
        for invalid in ["", "0s", "-1h", "+1s", "1", "1.5h", "99999999999999999h"] {
            assert!(invalid.parse::<ValidFor>().is_err(), "{invalid}");
        }
        assert!(AdmittedValidity::new(i64::MAX, ValidFor::default()).is_err());
    }
}
