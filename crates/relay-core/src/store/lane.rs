// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Lane-keyed scope (FR-057) and operator pause (FR-076) records.

use std::collections::BTreeMap;

use ix_trace_rs::implements;
use redis::Commands;

use super::{decode_bytes, encode};
use crate::{
    LaneError, LanePause, LaneScope, Relay, Result,
    lane_registry::{LaneWriter, PauseEnd, canonical_lane, validate_operator_pause},
    scope::{ScopeError, validate_lane_scope},
};

/// Settles the move defects whose new address is the lane given a scope, then stores it.
/// KEYS: 1 scope hash, 2 move defects hash. ARGV: 1 lane, 2 scope JSON.
const SET_SCOPE: &str = r"
local all = redis.call('HGETALL', KEYS[2])
for i = 1, #all, 2 do
  local ok, defect = pcall(cjson.decode, all[i + 1])
  if ok and defect.to == ARGV[1] then redis.call('HDEL', KEYS[2], all[i]) end
end
redis.call('HSET', KEYS[1], ARGV[1], ARGV[2])
return 1
";

impl Relay {
    /// The lane's address as the fleet registry spells it when the registry lists it, else
    /// its canonical text: the one field a lane's scope is stored under.
    pub(super) fn scope_lane(&mut self, lane: &str) -> Result<String> {
        let address = crate::assignment::lane_address(lane).map_err(|_| ScopeError::InvalidLane)?;
        Ok(self
            .registry_lane(&address)?
            .map_or(address, |(listed, _)| listed)
            .to_string())
    }

    /// Replaces one lane's scope; other lanes are unchanged. The refs are stored in the order
    /// given, already resolved by the writer; `set_at_ms` is replaced by relay time. Returns
    /// the record as stored.
    ///
    /// # Errors
    /// [`crate::ScopeError`] for a lane that is not a full address or a scope that is not
    /// valid (see [`validate_lane_scope`]), with nothing written; Redis failures.
    #[implements("FR-057-AC-1", "FR-057-AC-2", "FR-057-AC-10")]
    pub fn set_lane_scope(&mut self, lane: &str, scope: &LaneScope) -> Result<LaneScope> {
        validate_lane_scope(scope)?;
        let lane = self.scope_lane(lane)?;
        self.store_lane_scope(&lane, scope)
    }

    /// Stores a valid `scope` under `lane`, already spelled as [`Relay::scope_lane`] gives it,
    /// with relay time as `set_at_ms`, and settles the move defects onto that lane.
    pub(super) fn store_lane_scope(&mut self, lane: &str, scope: &LaneScope) -> Result<LaneScope> {
        let stored = LaneScope {
            set_at_ms: self.relay_time_ms()?,
            ..scope.clone()
        };
        let _: i64 = redis::Script::new(SET_SCOPE)
            .key(self.keys.lane_scope_key())
            .key(self.keys.scope_move_defects_key())
            .arg(lane)
            .arg(encode(&stored))
            .invoke(&mut self.conn)?;
        Ok(stored)
    }

    /// Removes one lane's scope; returns whether there was one.
    ///
    /// # Errors
    /// [`crate::ScopeError::InvalidLane`] and Redis failures.
    #[implements("FR-057-AC-3")]
    pub fn clear_lane_scope(&mut self, lane: &str) -> Result<bool> {
        let lane = self.scope_lane(lane)?;
        let removed: usize = self.conn.hdel(self.keys.lane_scope_key(), lane)?;
        Ok(removed > 0)
    }

    /// One lane's scope, if set. Changes nothing.
    ///
    /// # Errors
    /// [`crate::ScopeError::InvalidLane`], a stored record that does not decode, and Redis
    /// failures.
    #[implements("FR-057-AC-1")]
    pub fn lane_scope(&mut self, lane: &str) -> Result<Option<LaneScope>> {
        let lane = self.scope_lane(lane)?;
        let key = self.keys.lane_scope_key();
        let raw: Option<Vec<u8>> = self.conn.hget(&key, &lane)?;
        raw.map(|bytes| decode_bytes::<LaneScope>(&key, &bytes))
            .transpose()
    }

    /// Every lane's scope, by lane. Changes nothing.
    ///
    /// # Errors
    /// A stored record that does not decode, and Redis failures.
    #[implements("FR-057-AC-1", "FR-057-AC-4")]
    pub fn lane_scopes(&mut self) -> Result<BTreeMap<String, LaneScope>> {
        let key = self.keys.lane_scope_key();
        let raw: Vec<(String, Vec<u8>)> = self.conn.hgetall(&key)?;
        raw.into_iter()
            .map(|(lane, value)| Ok((lane, decode_bytes::<LaneScope>(&key, &value)?)))
            .collect()
    }

    /// The relay clock, in Unix milliseconds: the one clock every writer and reader of lane
    /// scope and pause records uses.
    ///
    /// # Errors
    /// Redis failures.
    pub fn relay_now_ms(&mut self) -> Result<i64> {
        self.relay_time_ms()
    }

    /// Records an operator pause of another lane, replacing any earlier one. The end, the
    /// 14-day cap and `at_ms` all come from the relay clock. Refused, with nothing written,
    /// when `lane` is the writer's own lane (the guard lives here, so every caller has it).
    ///
    /// # Errors
    /// [`crate::LaneError`] for the writer's own lane, a lane that
    /// is not a full address, or a pause that is not valid (see [`validate_operator_pause`]);
    /// Redis failures.
    #[implements("FR-076-AC-1", "FR-076-AC-2")]
    pub fn pause_lane(
        &mut self,
        writer: &LaneWriter,
        lane: &str,
        end: PauseEnd,
        reason: &str,
    ) -> Result<LanePause> {
        let address = crate::assignment::lane_address(lane).map_err(|_| LaneError::InvalidLane)?;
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

    /// Ends an operator pause of `lane` early; returns whether one was stored.
    ///
    /// # Errors
    /// [`crate::LaneError::InvalidLane`] and Redis failures.
    #[implements("FR-076-AC-3")]
    pub fn resume_lane(&mut self, lane: &str) -> Result<bool> {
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
