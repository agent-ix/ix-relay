// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Observations at actual delivery producer boundaries; these grant no authority.

use std::sync::Arc;

use crate::{BatchId, delivery::DeliveryClaim};

/// The producer boundary actually reached by a delivery attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveryPhase {
    /// Exact originals moved into one consumer's custody.
    Claimed,
    /// Final authority and validity preparation started.
    Preparing,
    /// Provider submission was entered.
    Submitted,
    /// Attributable provider acceptance was observed.
    Accepted,
    /// Current native consumption proof is outstanding.
    ConsumptionPending,
    /// Submission outcome is uncertain.
    Unconfirmed,
    /// Exact current consumption committed.
    Consumed,
    /// Terminal logical failure committed, retaining possible-effect fences.
    Failed,
    /// Definitely unsent originals returned to the inbox.
    Requeued,
    /// Proven replacement or ordinary validity removed an unsent original.
    Suppressed,
}

/// Ordered observation of a real producer operation and its original claims.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryObservation {
    /// Exact consumer batch.
    pub batch: BatchId,
    /// Boundary emitted by the executing producer.
    pub phase: DeliveryPhase,
    /// Original/attempt identities available at that boundary.
    pub claims: Vec<DeliveryClaim>,
}

/// Per-instance observation sink; callbacks cannot replace producer decisions.
#[derive(Clone)]
pub struct DeliveryObserver(Arc<dyn Fn(DeliveryObservation) + Send + Sync>);

impl std::fmt::Debug for DeliveryObserver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeliveryObserver").finish_non_exhaustive()
    }
}

impl DeliveryObserver {
    /// Attach a consumer without global or process environment state.
    pub fn new(callback: impl Fn(DeliveryObservation) + Send + Sync + 'static) -> Self {
        Self(Arc::new(callback))
    }

    /// Record an executing producer's boundary.
    pub fn observe(&self, observation: DeliveryObservation) {
        (self.0)(observation);
    }
}
