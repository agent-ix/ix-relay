// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! The hook activity stream and the per-lane last-activity record (FR-068).

use std::{collections::BTreeMap, sync::LazyLock, time::Instant};

use ix_trace_rs::implements;
use redis::{Commands, streams::StreamRangeReply};

use super::{
    Relay, Result,
    inflight::{CachedScript, slim_script},
};
use crate::{
    Address, MAX_LABEL_BYTES,
    activity::{ACTIVITY_LAST_TTL_SECS, ACTIVITY_MAX_AGE_MS, ACTIVITY_MAX_EVENTS, ActivityEvent},
};

pub(super) static WRITE: LazyLock<CachedScript> = LazyLock::new(|| {
    CachedScript::new(slim_script(concat!(
        include_str!("lua/coord.lua"),
        "\n",
        include_str!("lua/activity.lua")
    )))
});

/// Only transitions worth re-reading native evidence. A tool return by itself
/// proves neither a child identity nor a successful dispatch or completion.
#[implements("FR-079-AC-1")]
fn subject(event: &ActivityEvent) -> &'static str {
    use crate::ActivityKind;
    match event.kind {
        ActivityKind::PreTool => "",
        ActivityKind::PostTool => match event.tool.as_deref() {
            Some("spawn_agent" | "Agent" | "Task") => "worker_dispatch",
            Some(
                "wait" | "wait_agent" | "close_agent" | "resume_agent" | "send_input"
                | "interrupt_agent" | "followup_task" | "TaskOutput" | "TaskStop",
            ) => "worker_update",
            _ => "",
        },
        kind => kind.as_str(),
    }
}

impl Relay {
    /// Appends `event` for the lane at `lane` to the activity stream and updates
    /// the lane's last-activity record, in one request. `lane` is the lead's
    /// verified address ([`crate::Registration::verified_place`]); the relay adds
    /// its own server time, trims the stream to its count and age caps in the
    /// same request, and renews the record's expiry.
    ///
    /// Returns `false`, writing nothing, when `lane` is longer than
    /// [`crate::MAX_LABEL_BYTES`], the longest address the bus prints.
    ///
    /// # Errors
    /// Fails when Redis cannot be reached or answers with an error.
    #[implements("FR-068-AC-1", "FR-068-AC-17")]
    pub fn record_activity(&mut self, lane: &Address, event: &ActivityEvent) -> Result<bool> {
        self.record_activity_inner(lane, event, None, "")
    }

    /// Publish a locally captured event without making replay look like fresh work.
    /// `id` is a private spool filename, used to deduplicate retry after a lost reply.
    #[implements("FR-068-AC-17")]
    pub fn record_spooled_activity(
        &mut self,
        lane: &Address,
        event: &ActivityEvent,
        age_ms: u64,
        id: &str,
    ) -> Result<bool> {
        if id.is_empty()
            || id.len() > 100
            || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || age_ms > u64::try_from(crate::activity_spool::MAX_REPLAY_AGE_MS).unwrap_or(0)
        {
            return Ok(false);
        }
        // Anchor to Redis before publishing. Subtract the entire TIME request
        // duration, including its return trip, so later network or queue delay can
        // never move the capture time forward.
        let started = Instant::now();
        let server_ms = self.relay_time_ms()?;
        let elapsed = u64::try_from(started.elapsed().as_millis())
            .unwrap_or(u64::MAX)
            .saturating_add(1);
        let captured_at = server_ms
            .saturating_sub(i64::try_from(age_ms.saturating_add(elapsed)).unwrap_or(i64::MAX));
        self.record_activity_inner(lane, event, Some(captured_at), id)
    }

    #[implements("FR-068-AC-17", "FR-079-AC-1")]
    fn record_activity_inner(
        &mut self,
        lane: &Address,
        event: &ActivityEvent,
        captured_at_ms: Option<i64>,
        id: &str,
    ) -> Result<bool> {
        let lane = lane.to_string();
        if lane.len() > MAX_LABEL_BYTES {
            return Ok(false);
        }
        // By SHA: the body goes only to a server that does not know it yet, so the
        // write is one small request, and two only on the first call after a server start.
        let (activity, last_stem) = (self.keys.activity_key(), self.keys.activity_last_stem());
        let encoded = event.encode();
        let reply: i64 = WRITE.run(&mut self.conn, |cmd| {
            cmd.arg(2)
                .arg(&activity)
                .arg(self.keys.coord_events_key())
                .arg(&lane)
                .arg(event.kind.as_str())
                .arg(&encoded)
                .arg(&last_stem)
                .arg(ACTIVITY_MAX_EVENTS)
                .arg(ACTIVITY_MAX_AGE_MS)
                .arg(ACTIVITY_LAST_TTL_SECS)
                .arg(captured_at_ms.map_or_else(String::new, |at| at.to_string()))
                .arg(if id.is_empty() {
                    String::new()
                } else {
                    format!("{activity}:spooled:{id}")
                })
                .arg(subject(event));
        })?;
        Ok(reply == 1)
    }

    /// The newest `count` activity events, oldest first, as stored JSON.
    ///
    /// # Errors
    /// Fails when Redis cannot be reached or answers with an error.
    pub fn activity_events(&mut self, count: usize) -> Result<Vec<String>> {
        let reply: StreamRangeReply =
            self.conn
                .xrevrange_count(self.keys.activity_key(), "+", "-", count)?;
        Ok(reply
            .ids
            .into_iter()
            .rev()
            .filter_map(|entry| entry.get::<String>("event"))
            .collect())
    }

    /// How many events the activity stream holds.
    ///
    /// # Errors
    /// Fails when Redis cannot be reached or answers with an error.
    pub fn activity_len(&mut self) -> Result<usize> {
        Ok(self.conn.xlen(self.keys.activity_key())?)
    }

    /// The lane's last-activity record: the newest event of each kind under
    /// `kind:<kind>` and the newest overall under `any`, as stored JSON.
    ///
    /// # Errors
    /// Fails when Redis cannot be reached or answers with an error.
    pub fn activity_last(&mut self, lane: &Address) -> Result<BTreeMap<String, String>> {
        Ok(self.conn.hgetall(self.keys.activity_last_key(lane))?)
    }
}

/// Most lanes one pipelined read of last-activity records carries.
const ACTIVITY_READ_BATCH: usize = 128;

impl Relay {
    /// The last-activity records of `lanes`, in order, read in pipelined batches
    /// of at most 128 lanes (one round trip each) under one total `budget`: the
    /// connection's timeout is re-armed to what is left before each batch and put
    /// back afterwards, and a budget that runs out is a timeout error.
    ///
    /// # Errors
    /// Fails when Redis cannot be reached, answers with an error, or the budget
    /// runs out.
    pub fn activity_last_many(
        &mut self,
        lanes: &[Address],
        budget: std::time::Duration,
    ) -> Result<Vec<BTreeMap<String, String>>> {
        let armed = self.timeout.get();
        let began = std::time::Instant::now();
        let read = (|| {
            let mut records = Vec::with_capacity(lanes.len());
            for batch in lanes.chunks(ACTIVITY_READ_BATCH) {
                let left = budget.saturating_sub(began.elapsed());
                if left.is_zero() {
                    return Err(crate::Error::Redis(redis::RedisError::from(
                        std::io::Error::new(std::io::ErrorKind::TimedOut, "activity read budget"),
                    )));
                }
                self.set_timeout(left)?;
                let mut pipe = redis::pipe();
                for lane in batch {
                    pipe.hgetall(self.keys.activity_last_key(lane));
                }
                let replies: Vec<BTreeMap<String, String>> = pipe.query(&mut self.conn)?;
                records.extend(replies);
            }
            Ok(records)
        })();
        let restored = self.set_timeout(armed);
        let records = read?;
        restored?;
        Ok(records)
    }
}
