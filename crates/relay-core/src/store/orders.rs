// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Taking a lane's current assignment order out of its inbox ahead of other mail.

use std::sync::LazyLock;

use ix_trace_rs::implements;

use super::{
    Relay,
    handoff::handoff_original,
    inflight::{Claim, MAX_INFLIGHT_BATCHES, script},
    lane::revision_key,
    receipts::decode_delivery_entry,
};
use crate::{
    Address, AgentName, BatchId, Message,
    assignment::lane_address,
    delivery::{AssignmentState, ManagedAssignmentStamp},
    error::{Error, Result},
};

static FIND_ORDER: LazyLock<String> = LazyLock::new(|| {
    script(
        include_str!("lua/common.lua"),
        include_str!("lua/find_order.lua"),
    )
});
static POP_ORDER: LazyLock<String> = LazyLock::new(|| {
    script(
        include_str!("lua/common.lua"),
        include_str!("lua/pop_order.lua"),
    )
});

/// The lane's current assignment order, still waiting in its inbox.
#[derive(Debug, Clone)]
pub struct WaitingOrder {
    /// The decoded order.
    pub message: Message,
    entry: Vec<u8>,
}

/// One order taken into flight.
#[derive(Debug, Clone)]
pub struct ClaimedOrder {
    /// The order.
    pub message: Message,
    /// The in-flight batch that holds it alone.
    pub batch: BatchId,
}

impl Relay {
    /// The order behind the lane's current assignment claim, when it still waits in
    /// `agent`'s inbox. An order a later one replaced is never returned: the claim
    /// names one order. Changes nothing.
    ///
    /// # Errors
    /// An inbox of the wrong type, a stored record that does not decode and Redis
    /// failures.
    #[implements("FR-075-AC-16")]
    pub fn waiting_order(
        &mut self,
        agent: &AgentName,
        lane: &Address,
    ) -> Result<Option<WaitingOrder>> {
        // One request: the watcher asks this for every busy lead with mail.
        let found: Option<(String, Vec<u8>)> = redis::cmd("EVAL")
            .arg(FIND_ORDER.as_str())
            .arg(2)
            .arg(self.keys.inbox_key(agent))
            .arg(self.keys.scope_versions_key())
            .arg(format!("claim:{}", revision_key(&lane.to_string())))
            .arg(self.keys.receipt_stream_key())
            .arg(self.keys.receipt_meta_key())
            .query(&mut self.conn)?;
        let Some((claim, entry)) = found else {
            return Ok(None);
        };
        let Ok(active) = serde_json::from_str::<ManagedAssignmentStamp>(&claim) else {
            return Ok(None);
        };
        // A handed-off order carries its own delivery fence, which only an ordinary
        // pop checks.
        if handoff_original(&entry).is_some() {
            return Ok(None);
        }
        let Ok((message, _)) = decode_delivery_entry(&entry) else {
            return Ok(None);
        };
        if message.assignment.as_deref() != Some(&active)
            || self.check_assignment(agent, &active)? != AssignmentState::Current
        {
            return Ok(None);
        }
        Ok(Some(WaitingOrder { message, entry }))
    }

    /// Whether the order was sent, and its scope authorized, by the orchestrator of a
    /// program whose roster holds the order's lane.
    ///
    /// # Errors
    /// Redis failures. A program record that does not decode names no orchestrator.
    #[implements("FR-075-AC-16")]
    pub fn order_from_orchestrator(&mut self, message: &Message) -> Result<bool> {
        let Some(stamp) = message.assignment.as_deref() else {
            return Ok(false);
        };
        let Some(authority) = stamp.authority.as_ref() else {
            return Ok(false);
        };
        if lane_address(message.from.as_str()).ok().as_ref() != Some(authority) {
            return Ok(false);
        }
        let names = |value: &serde_json::Value| value.as_str().and_then(|s| lane_address(s).ok());
        Ok(self.program_doc_results()?.into_iter().any(|(_, doc)| {
            doc.is_ok_and(|doc| {
                names(&doc.body["orchestrator"]).as_ref() == Some(authority)
                    && doc.body["lanes"].as_array().is_some_and(|lanes| {
                        lanes
                            .iter()
                            .any(|lane| names(&lane["address"]).as_ref() == Some(&stamp.lane))
                    })
            })
        }))
    }

    /// Takes `order` into flight as a batch of its own, leaving the rest of the inbox in
    /// place. `None` when it left the inbox since it was read, or the lead already has
    /// too many batches in flight.
    ///
    /// # Errors
    /// [`Error::InflightUnreadable`] when a key of the lead holds a value of the wrong
    /// type, with nothing changed; Redis failures.
    #[implements("FR-075-AC-16")]
    pub fn claim_order(
        &mut self,
        agent: &AgentName,
        order: &WaitingOrder,
        claim: Claim,
    ) -> Result<Option<ClaimedOrder>> {
        let (id, entry): (i64, Vec<u8>) = redis::cmd("EVAL")
            .arg(POP_ORDER.as_str())
            .arg(3)
            .arg(self.keys.inbox_key(agent))
            .arg(self.keys.inflight_key(agent))
            .arg(self.keys.inflight_seq_key())
            .arg(&order.entry)
            .arg(claim.popper_letter())
            .arg(u64::try_from(claim.lease().as_millis()).unwrap_or(u64::MAX))
            .arg(agent.as_str())
            .arg(MAX_INFLIGHT_BATCHES)
            .arg(self.keys.receipt_stream_key())
            .arg(self.keys.receipt_meta_key())
            .query(&mut self.conn)?;
        let id = u64::try_from(id).map_err(|_| Error::InflightUnreadable {
            lead: agent.clone(),
        })?;
        if id == 0 {
            return Ok(None);
        }
        let batch = BatchId::new(id);
        let Ok((message, _)) = decode_delivery_entry(&entry) else {
            return Ok(None);
        };
        Ok(Some(ClaimedOrder { message, batch }))
    }
}
