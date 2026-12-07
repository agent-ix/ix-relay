// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Lane-keyed focus (FR-057) and operator pause (FR-076) records.

use std::collections::BTreeMap;

use ix_trace_rs::implements;
use redis::Commands;

use super::{decode_bytes, encode};
use crate::{
    FocusTarget, LaneError, LaneFocus, LanePause, Relay, Result, SessionId,
    assignment::{AssignWriter, lane_address},
    lane_registry::{PauseEnd, canonical_lane, validate_lane_focus, validate_operator_pause},
};

impl Relay {
    /// Replaces one lane's focus, stamped with relay time; other lanes are unchanged.
    ///
    /// # Errors
    /// [`crate::LaneError`] for a lane that is not a full address or a field out of bounds, and
    /// Redis failures.
    #[implements("FR-057-AC-1")]
    pub fn set_lane_focus(
        &mut self,
        lane: &str,
        session: &SessionId,
        target: &FocusTarget,
        summary: Option<&str>,
    ) -> Result<LaneFocus> {
        let focus = LaneFocus {
            lane: canonical_lane(lane)?,
            session: session.to_string(),
            target: target.clone(),
            summary: summary.map(str::to_owned),
            set_at_ms: self.relay_time_ms()?,
        };
        validate_lane_focus(&focus)?;
        let (): () = self
            .conn
            .hset(self.keys.lane_focus_key(), &focus.lane, encode(&focus))?;
        Ok(focus)
    }

    /// Removes one lane's focus; returns whether there was one.
    ///
    /// # Errors
    /// [`crate::LaneError::InvalidLane`] and Redis failures.
    #[implements("FR-057-AC-2")]
    pub fn clear_lane_focus(&mut self, lane: &str) -> Result<bool> {
        let lane = canonical_lane(lane)?;
        let removed: usize = self.conn.hdel(self.keys.lane_focus_key(), lane)?;
        Ok(removed > 0)
    }

    /// One lane's focus, if set.
    ///
    /// # Errors
    /// [`crate::LaneError::InvalidLane`], a stored record that does not decode, and Redis failures.
    #[implements("FR-057-AC-9")]
    pub fn lane_focus(&mut self, lane: &str) -> Result<Option<LaneFocus>> {
        let lane = canonical_lane(lane)?;
        let key = self.keys.lane_focus_key();
        let raw: Option<Vec<u8>> = self.conn.hget(&key, &lane)?;
        raw.map(|bytes| decode_bytes::<LaneFocus>(&key, &bytes))
            .transpose()
    }

    /// Every lane focus, sorted by lane.
    ///
    /// # Errors
    /// A stored record that does not decode, and Redis failures.
    #[implements("FR-057-AC-3")]
    pub fn lane_focuses(&mut self) -> Result<Vec<LaneFocus>> {
        let key = self.keys.lane_focus_key();
        let raw: Vec<(Vec<u8>, Vec<u8>)> = self.conn.hgetall(&key)?;
        let mut records = raw
            .into_iter()
            .map(|(_, value)| decode_bytes::<LaneFocus>(&key, &value))
            .collect::<Result<Vec<_>>>()?;
        records.sort_by(|a, b| a.lane.cmp(&b.lane));
        Ok(records)
    }

    /// The relay clock, in Unix milliseconds: the one clock every writer and reader of lane
    /// focus and pause records uses.
    ///
    /// # Errors
    /// Redis failures.
    pub fn relay_now_ms(&mut self) -> Result<i64> {
        self.relay_time_ms()
    }

    /// Records an operator pause of another lane, replacing any earlier one. The end, the
    /// 14-day cap and `at_ms` all come from the relay clock. Refused, with nothing written,
    /// unless `writer` holds the orchestrator role (the guard lives here, as for
    /// [`Relay::assign`]) and `lane` is not the writer's own lane.
    ///
    /// # Errors
    /// [`crate::LaneError`] for a writer without the role, the writer's own lane, a lane that
    /// is not a full address, or a pause that is not valid (see [`validate_operator_pause`]);
    /// Redis failures.
    #[implements("FR-076-AC-1", "FR-076-AC-2")]
    pub fn pause_lane(
        &mut self,
        writer: &AssignWriter,
        lane: &str,
        end: PauseEnd,
        reason: &str,
    ) -> Result<LanePause> {
        let address = lane_address(lane).map_err(|_| LaneError::InvalidLane)?;
        if !writer.orchestrator {
            return Err(LaneError::NotOrchestrator.into());
        }
        if writer
            .caller_lane
            .as_ref()
            .is_some_and(|own| own.to_string().eq_ignore_ascii_case(&address.to_string()))
        {
            return Err(LaneError::OwnLane.into());
        }
        let lane = canonical_lane(lane)?;
        let now_ms = self.relay_time_ms()?;
        let pause = LanePause {
            until_ms: Some(end.at(now_ms)),
            reason: Some(reason.to_owned()),
            by: writer.name.clone(),
            at_ms: now_ms,
        };
        validate_operator_pause(&pause, now_ms)?;
        let (): () = self
            .conn
            .hset(self.keys.lane_pause_key(), lane, encode(&pause))?;
        Ok(pause)
    }

    /// Ends an operator pause of `lane` early; returns whether one was stored. Refused unless
    /// `writer` holds the orchestrator role.
    ///
    /// # Errors
    /// [`crate::LaneError::NotOrchestrator`], [`crate::LaneError::InvalidLane`] and Redis
    /// failures.
    #[implements("FR-076-AC-3")]
    pub fn resume_lane(&mut self, writer: &AssignWriter, lane: &str) -> Result<bool> {
        if !writer.orchestrator {
            return Err(LaneError::NotOrchestrator.into());
        }
        let lane = canonical_lane(lane)?;
        let removed: usize = self.conn.hdel(self.keys.lane_pause_key(), lane)?;
        Ok(removed > 0)
    }

    /// Operator pauses in force at `now_ms`, by lane. An expired pause is not returned, and
    /// is removed only by the next pause or resume of its lane.
    ///
    /// # Errors
    /// A stored record that does not decode, and Redis failures.
    #[implements("FR-076-AC-4")]
    pub fn lane_pauses(&mut self, now_ms: i64) -> Result<BTreeMap<String, LanePause>> {
        let key = self.keys.lane_pause_key();
        let raw: Vec<(String, Vec<u8>)> = self.conn.hgetall(&key)?;
        let mut pauses = BTreeMap::new();
        for (lane, value) in raw {
            let pause: LanePause = decode_bytes(&key, &value)?;
            if pause.in_force(now_ms) {
                pauses.insert(lane, pause);
            }
        }
        Ok(pauses)
    }

    /// The operator pause of `lane` in force at `now_ms`, if any.
    ///
    /// # Errors
    /// [`crate::LaneError::InvalidLane`], a stored record that does not decode, and Redis failures.
    #[implements("FR-076-AC-4")]
    pub fn lane_pause(&mut self, lane: &str, now_ms: i64) -> Result<Option<LanePause>> {
        let lane = canonical_lane(lane)?;
        let key = self.keys.lane_pause_key();
        let raw: Option<Vec<u8>> = self.conn.hget(&key, &lane)?;
        Ok(raw
            .map(|bytes| decode_bytes::<LanePause>(&key, &bytes))
            .transpose()?
            .filter(|pause| pause.in_force(now_ms)))
    }
}
