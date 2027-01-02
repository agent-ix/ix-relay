//! Ordered, budgeted watcher-cycle plan.
//!
//! The M57 claim adapter is intentionally separate. Until it can provide the
//! authenticated live claim, production cannot create or persist a cycle.

use std::time::Duration;

/// The fixed step order in `spec/processes/watcher-cycle.md`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepKind {
    /// Verify Relay connectivity.
    Connect,
    /// Settle native proofs and old attempts.
    SettleNativeProofs,
    /// Seal the one registry and topology snapshot.
    SnapshotRegistryTopology,
    /// Refresh qualified native places.
    RefreshPlaces,
    /// Publish the current directory.
    PublishDirectory,
    /// Evaluate exact delivery and wait deadlines.
    EvaluateDeadlines,
    /// Flush owner activity.
    FlushActivity,
    /// Deliver mail through qualified routes.
    DeliverMail,
    /// Submit qualified scoped wakes.
    SubmitWakes,
    /// Recover retained mail.
    RecoverRetainedMail,
    /// Read retired native leads.
    ReadRetiredNativeLeads,
    /// Prune and retain records under their owners.
    PruneAndRetain,
    /// Notify waiting senders.
    NotifyWaiting,
    /// Publish metrics and heartbeat.
    PublishMetricsHeartbeat,
}

/// The one accepted order; ordinals are stable within an admitted cycle.
pub const ORDER: [StepKind; 14] = [
    StepKind::Connect,
    StepKind::SettleNativeProofs,
    StepKind::SnapshotRegistryTopology,
    StepKind::RefreshPlaces,
    StepKind::PublishDirectory,
    StepKind::EvaluateDeadlines,
    StepKind::FlushActivity,
    StepKind::DeliverMail,
    StepKind::SubmitWakes,
    StepKind::RecoverRetainedMail,
    StepKind::ReadRetiredNativeLeads,
    StepKind::PruneAndRetain,
    StepKind::NotifyWaiting,
    StepKind::PublishMetricsHeartbeat,
];

const SHARE_PERCENT: [u32; 13] = [15, 10, 10, 5, 10, 5, 25, 5, 5, 3, 3, 2, 2];

/// A fixed per-step cap derived once from the admitted M57 allotment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Budget {
    allotment: Duration,
    quantum: Duration,
    caps: [Duration; 14],
}

impl Budget {
    /// Compute the 2 second connection reservation and the fixed percentage
    /// caps from the remaining admitted allotment. Each cap rounds down to
    /// `quantum`; no remainder is redistributed.
    pub fn new(allotment: Duration, quantum: Duration) -> Result<Self, &'static str> {
        let quantum_nanos = quantum.as_nanos();
        let reserve = Duration::from_secs(2);
        if quantum_nanos == 0 || allotment <= reserve {
            return Err("M57 allotment or clock quantum is unusable");
        }
        let remainder = allotment.as_nanos() - reserve.as_nanos();
        let mut caps = [Duration::ZERO; 14];
        caps[0] = reserve;
        for (index, share) in SHARE_PERCENT.iter().enumerate() {
            let raw = remainder.saturating_mul(u128::from(*share)) / 100;
            let rounded = raw / quantum_nanos * quantum_nanos;
            if rounded == 0 {
                return Err("M57 allotment rounds a required watcher step to zero");
            }
            caps[index + 1] = duration_from_nanos(rounded)?;
        }
        Ok(Self {
            allotment,
            quantum,
            caps,
        })
    }

    /// The unchanged admitted allotment.
    pub fn allotment(&self) -> Duration {
        self.allotment
    }

    /// The declared clock quantum.
    pub fn quantum(&self) -> Duration {
        self.quantum
    }

    /// Maximum allotment for an ordered step.
    pub fn cap(&self, ordinal: usize) -> Option<Duration> {
        self.caps.get(ordinal).copied()
    }
}

fn duration_from_nanos(nanos: u128) -> Result<Duration, &'static str> {
    let seconds = u64::try_from(nanos / 1_000_000_000)
        .map_err(|_| "M57 step cap exceeds the supported duration range")?;
    let subsec = (nanos % 1_000_000_000) as u32;
    Ok(Duration::new(seconds, subsec))
}

/// Per-step result accepted by the durable cycle recorder once M57 admission
/// and the E378/E379 owner write path are available.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepResult {
    /// Exact stable workflow step.
    pub step: StepKind,
    /// Observed result classification.
    pub outcome: Outcome,
    /// Monotonic duration measured in the cycle clock domain.
    pub duration: Duration,
    /// Required for partial, failed and skipped outcomes.
    pub cause: Option<String>,
    /// Required for a failed outcome.
    pub consequence: Option<String>,
}

/// E378 step outcome classification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Scoped work completed and was verified.
    Done,
    /// Some scoped work completed; the named remainder is preserved.
    Partial,
    /// An attributable step failure was observed.
    Failed,
    /// Work never started and remains owned elsewhere.
    Skipped,
}

/// Ordered in-memory receipt under construction. This never grants the right
/// to emit E378/E379 or persist a step; those writes require the unavailable
/// M57 run claim and the owning event-envelope path.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Results {
    steps: Vec<StepResult>,
}

impl Results {
    /// Append one result only at its exact workflow ordinal.
    pub fn record(&mut self, result: StepResult) -> Result<(), &'static str> {
        let ordinal = self.steps.len();
        if ordinal >= ORDER.len() || ORDER[ordinal] != result.step {
            return Err("watcher cycle result is out of order or duplicated");
        }
        if result.outcome == Outcome::Skipped {
            if !result.duration.is_zero() || result.cause.as_deref().is_none_or(str::is_empty) {
                return Err("unstarted watcher step needs zero duration and a skip cause");
            }
        } else if matches!(result.outcome, Outcome::Partial | Outcome::Failed)
            && result.cause.as_deref().is_none_or(str::is_empty)
        {
            return Err("partial or failed watcher step needs an observed cause");
        }
        if result.outcome == Outcome::Failed
            && result.consequence.as_deref().is_none_or(str::is_empty)
        {
            return Err("failed watcher step needs its consequence");
        }
        self.steps.push(result);
        Ok(())
    }

    /// Results recorded so far, in their stable order.
    pub fn steps(&self) -> &[StepResult] {
        &self.steps
    }

    /// Whether all 14 steps have a disposition.
    pub fn is_complete(&self) -> bool {
        self.steps.len() == ORDER.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn m57_budget_uses_fixed_remainder_shares_and_rounds_down() {
        let budget = Budget::new(Duration::from_secs(102), Duration::from_millis(10)).unwrap();
        assert_eq!(budget.cap(0), Some(Duration::from_secs(2)));
        assert_eq!(budget.cap(1), Some(Duration::from_secs(15)));
        assert_eq!(budget.cap(7), Some(Duration::from_secs(25)));
        assert_eq!(budget.cap(13), Some(Duration::from_secs(2)));
        assert_eq!(budget.cap(14), None);
        assert!(Budget::new(Duration::from_secs(2), Duration::from_millis(1)).is_err());
        assert!(Budget::new(Duration::from_secs(3), Duration::from_secs(1)).is_err());
    }

    #[test]
    fn cycle_results_require_all_fourteen_steps_in_order_and_cause() {
        let mut results = Results::default();
        assert!(
            results
                .record(StepResult {
                    step: StepKind::SettleNativeProofs,
                    outcome: Outcome::Done,
                    duration: Duration::ZERO,
                    cause: None,
                    consequence: None,
                })
                .is_err()
        );
        results
            .record(StepResult {
                step: StepKind::Connect,
                outcome: Outcome::Done,
                duration: Duration::from_millis(1),
                cause: None,
                consequence: None,
            })
            .unwrap();
        assert!(!results.is_complete());
        assert!(
            results
                .record(StepResult {
                    step: StepKind::SettleNativeProofs,
                    outcome: Outcome::Skipped,
                    duration: Duration::from_millis(1),
                    cause: Some("connect failed".into()),
                    consequence: None,
                })
                .is_err()
        );
        assert!(
            results
                .record(StepResult {
                    step: StepKind::SettleNativeProofs,
                    outcome: Outcome::Skipped,
                    duration: Duration::ZERO,
                    cause: Some("connect failed".into()),
                    consequence: None,
                })
                .is_ok()
        );
    }
}
