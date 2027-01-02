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

/// Exact M57 admission needed to begin one cycle. The constructor is private
/// to this crate and is intended only for an authenticated M57 owner adapter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdmittedRunClaim {
    cycle_key: String,
    allotment: Duration,
    quantum: Duration,
}

impl AdmittedRunClaim {
    /// Construct from the original authenticated M57 E246 and live claim.
    #[allow(
        dead_code,
        reason = "the M57 owner source is unavailable in this revision"
    )]
    pub(crate) fn from_owner(
        cycle_key: String,
        allotment: Duration,
        quantum: Duration,
    ) -> Result<Self, &'static str> {
        if cycle_key.is_empty() {
            return Err("M57 cycle key is empty");
        }
        Budget::new(allotment, quantum)?;
        Ok(Self {
            cycle_key,
            allotment,
            quantum,
        })
    }
}

/// Immutable step-3 registry/topology handoff. Only the authenticated step-3
/// owner adapter may construct a usable snapshot, and later steps verify the
/// cycle key before consuming it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CycleSnapshot {
    cycle_key: String,
    registry_revision: String,
    verified_coverage: Vec<String>,
}

impl CycleSnapshot {
    /// Construct from step 3's independently verified owner read.
    #[allow(
        dead_code,
        reason = "the M57 and M16 snapshot owner adapters are unavailable"
    )]
    pub(crate) fn from_verified_owner_read(
        cycle_key: String,
        registry_revision: String,
        verified_coverage: Vec<String>,
    ) -> Result<Self, &'static str> {
        if cycle_key.is_empty() || registry_revision.is_empty() {
            return Err("watcher topology snapshot lacks its cycle or registry revision");
        }
        Ok(Self {
            cycle_key,
            registry_revision,
            verified_coverage,
        })
    }

    /// Coverage keys verified by the step-3 owner read.
    pub fn verified_coverage(&self) -> &[String] {
        &self.verified_coverage
    }
}

/// Result of one step owner call, including the optional sealed step-3 handoff.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepExecution {
    /// Exact step result to retain and persist.
    pub result: StepResult,
    /// Present only for a successful, verified step-3 snapshot.
    pub snapshot: Option<CycleSnapshot>,
}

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

/// Existing owner adapters required by the admitted cycle. An implementation
/// must re-read the exact M57 claim before each step and must refuse any step
/// whose machine owner cannot provide its accepted evidence.
pub trait StepOwners {
    /// Compare the exact original claim with the current live M57 claim.
    fn recheck_claim(&mut self, claim: &AdmittedRunClaim) -> Result<(), &'static str>;

    /// Execute one owner step within the supplied cap. No default action is
    /// provided for unavailable owners.
    fn execute_step(
        &mut self,
        claim: &AdmittedRunClaim,
        step: StepKind,
        cap: Duration,
        snapshot: Option<&CycleSnapshot>,
    ) -> Result<StepExecution, &'static str>;

    /// Durably record the exact result before another step starts. A result
    /// must be idempotently reconcilable under the same original cycle/step.
    fn persist_step_result(
        &mut self,
        claim: &AdmittedRunClaim,
        result: &StepResult,
    ) -> Result<(), &'static str>;

    /// Commit the exact 14-step E378 only after all per-step results are durable.
    fn finish_cycle(
        &mut self,
        claim: &AdmittedRunClaim,
        results: &Results,
    ) -> Result<(), &'static str>;
}

/// Explicit production adapter while M57 and the owning step readers/writers
/// are absent. Every operation refuses without performing a side effect.
pub struct UnavailableOwners;

impl StepOwners for UnavailableOwners {
    fn recheck_claim(&mut self, _claim: &AdmittedRunClaim) -> Result<(), &'static str> {
        Err("M57 live claim recheck owner is unavailable")
    }

    fn execute_step(
        &mut self,
        _claim: &AdmittedRunClaim,
        _step: StepKind,
        _cap: Duration,
        _snapshot: Option<&CycleSnapshot>,
    ) -> Result<StepExecution, &'static str> {
        Err("watcher step owner adapter is unavailable")
    }

    fn persist_step_result(
        &mut self,
        _claim: &AdmittedRunClaim,
        _result: &StepResult,
    ) -> Result<(), &'static str> {
        Err("durable watcher step-result owner is unavailable")
    }

    fn finish_cycle(
        &mut self,
        _claim: &AdmittedRunClaim,
        _results: &Results,
    ) -> Result<(), &'static str> {
        Err("durable E378 cycle writer is unavailable")
    }
}

/// Handoff from M57 admission to the cycle runner. A refused admission never
/// reaches any claim or step port.
pub fn run_after_admission(
    admission: Result<AdmittedRunClaim, &'static str>,
    owners: &mut impl StepOwners,
) -> Result<Results, &'static str> {
    let claim = admission?;
    run_admitted_cycle(&claim, owners)
}

/// Run the 14 step owners in the fixed order, with one fixed budget derived
/// from the admitted claim. The runner does not emit or persist E378/E379;
/// that remains gated on the unavailable durable owner writer.
pub fn run_admitted_cycle(
    claim: &AdmittedRunClaim,
    owners: &mut impl StepOwners,
) -> Result<Results, &'static str> {
    let start = std::time::Instant::now();
    let budget = Budget::new(claim.allotment, claim.quantum)?;
    let mut results = Results::default();
    let mut snapshot = None;
    let mut connect_verified = false;
    for (ordinal, step) in ORDER.into_iter().enumerate() {
        owners.recheck_claim(claim)?;
        let step_cap = budget
            .cap(ordinal)
            .ok_or("watcher cycle step has no admitted budget")?;
        let remaining = claim.allotment.saturating_sub(start.elapsed());
        let cap = step_cap.min(remaining);
        if cap.is_zero() {
            let result = skipped(step, "original M57 execution allotment elapsed");
            results.record(result.clone())?;
            owners.persist_step_result(claim, &result)?;
            continue;
        }
        let needs_snapshot = matches!(
            step,
            StepKind::RefreshPlaces | StepKind::DeliverMail | StepKind::SubmitWakes
        );
        if needs_snapshot && snapshot.is_none() {
            let result = skipped(step, "verified step-3 snapshot is unavailable");
            results.record(result.clone())?;
            owners.persist_step_result(claim, &result)?;
            continue;
        }
        if ordinal > 0 && !connect_verified {
            let result = skipped(step, "step-1 Relay connection was not verified");
            results.record(result.clone())?;
            owners.persist_step_result(claim, &result)?;
            continue;
        }
        let step_snapshot = matches!(ordinal, 3 | 7 | 8)
            .then_some(snapshot.as_ref())
            .flatten();
        let execution = owners.execute_step(claim, step, cap, step_snapshot)?;
        let result = execution.result;
        if result.step != step || result.duration > cap {
            return Err("watcher step result does not match its admitted step budget");
        }
        match (step, execution.snapshot) {
            (StepKind::SnapshotRegistryTopology, Some(sealed))
                if sealed.cycle_key == claim.cycle_key && !sealed.registry_revision.is_empty() =>
            {
                snapshot = Some(sealed);
            }
            (StepKind::SnapshotRegistryTopology, None) if result.outcome != Outcome::Done => {
                snapshot = None;
            }
            (StepKind::SnapshotRegistryTopology, _) => {
                return Err("step-3 result has no exact verified snapshot handoff");
            }
            (_, Some(_)) => return Err("only step 3 may seal a cycle snapshot"),
            (_, None) => {}
        }
        if step == StepKind::Connect {
            connect_verified = result.outcome == Outcome::Done;
        }
        results.record(result.clone())?;
        owners.persist_step_result(claim, &result)?;
    }
    owners.finish_cycle(claim, &results)?;
    Ok(results)
}

fn skipped(step: StepKind, cause: &str) -> StepResult {
    StepResult {
        step,
        outcome: Outcome::Skipped,
        duration: Duration::ZERO,
        cause: Some(cause.into()),
        consequence: None,
    }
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

    #[test]
    fn refused_admission_never_calls_claim_or_step_ports() {
        #[derive(Default)]
        struct CountingOwners(usize);
        impl StepOwners for CountingOwners {
            fn recheck_claim(&mut self, _claim: &AdmittedRunClaim) -> Result<(), &'static str> {
                self.0 += 1;
                Ok(())
            }

            fn execute_step(
                &mut self,
                _claim: &AdmittedRunClaim,
                step: StepKind,
                _cap: Duration,
                _snapshot: Option<&CycleSnapshot>,
            ) -> Result<StepExecution, &'static str> {
                self.0 += 1;
                Ok(StepExecution {
                    result: StepResult {
                        step,
                        outcome: Outcome::Done,
                        duration: Duration::ZERO,
                        cause: None,
                        consequence: None,
                    },
                    snapshot: None,
                })
            }

            fn persist_step_result(
                &mut self,
                _claim: &AdmittedRunClaim,
                _result: &StepResult,
            ) -> Result<(), &'static str> {
                self.0 += 1;
                Ok(())
            }

            fn finish_cycle(
                &mut self,
                _claim: &AdmittedRunClaim,
                _results: &Results,
            ) -> Result<(), &'static str> {
                self.0 += 1;
                Ok(())
            }
        }

        let mut owners = CountingOwners::default();
        assert_eq!(
            run_after_admission(Err("M57 claim unavailable"), &mut owners),
            Err("M57 claim unavailable")
        );
        assert_eq!(owners.0, 0);
    }
}
