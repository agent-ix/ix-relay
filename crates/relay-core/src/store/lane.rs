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

const SET_SCOPE: &str = concat!(
    include_str!("lua/coord.lua"),
    "\n",
    include_str!("lua/lane_key.lua"),
    "\n",
    include_str!("lua/scope_write.lua"),
    "\nreturn write_scope(ARGV[1], ARGV[2], ARGV[3], ARGV[4], cjson.decode(ARGV[5]))"
);

#[implements("FR-057-AC-11", "FR-072-AC-12", "FR-079-AC-3", "FR-079-AC-5")]
pub(super) fn scope_reply((status, value): (i64, String)) -> Result<Option<String>> {
    use crate::assignment::AssignError;
    match status {
        1 => Ok(Some(value)),
        0 => Ok(None),
        -2 => Err(AssignError::Reserved(value).into()),
        -3 => Err(AssignError::SessionChanged(value).into()),
        -4 => Err(AssignError::Paused(value).into()),
        -5 => Err(AssignError::ApprovalChanged.into()),
        -6 => Err(AssignError::DeliveryPending.into()),
        _ => Err(AssignError::StaleScope.into()),
    }
}

#[implements("FR-057-AC-11")]
pub(super) fn revision_key(lane: &str) -> String {
    lane.chars().flat_map(char::to_lowercase).collect()
}

impl Relay {
    /// Lua compares the exact current labels against this spelling table. The
    /// proof covers lane identity only, so unrelated heartbeat times may change.
    #[implements("FR-057-AC-11", "FR-072-AC-12")]
    pub(super) fn lane_spellings(&mut self, assignment: bool) -> Result<String> {
        let mut names: Vec<String> = self.conn.hkeys(self.keys.lane_scope_key())?;
        if assignment {
            let pauses: Vec<String> = self.conn.hkeys(self.keys.lane_pause_key())?;
            names.extend(pauses);
            names.extend(self.agents()?.registrations.into_iter().filter_map(|reg| {
                reg.place
                    .as_ref()
                    .map(|p| p.tab_address(&reg.machine).to_string())
            }));
        }
        let spellings: BTreeMap<_, _> = names
            .into_iter()
            .filter(|name| !name.is_ascii())
            .map(|name| {
                let key = revision_key(&name);
                (name, key)
            })
            .collect();
        Ok(encode(&spellings))
    }

    /// The lane's address as the fleet registry spells it when the registry lists it, else
    /// its canonical text: the one field a lane's scope is stored under.
    #[implements("FR-057-AC-1", "FR-057-AC-11")]
    pub(super) fn scope_lane(&mut self, lane: &str) -> Result<String> {
        let address = crate::assignment::lane_address(lane).map_err(|_| ScopeError::InvalidLane)?;
        let names: Vec<String> = self.conn.hkeys(self.keys.lane_scope_key())?;
        if let Some(name) = names
            .into_iter()
            .find(|name| crate::assignment::lane_address(name).is_ok_and(|other| other == address))
        {
            return Ok(name);
        }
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
    #[implements("FR-057-AC-1", "FR-057-AC-2", "FR-057-AC-10", "FR-057-AC-11")]
    pub fn set_lane_scope(
        &mut self,
        lane: &str,
        scope: &LaneScope,
        expected_revision: u64,
    ) -> Result<LaneScope> {
        validate_lane_scope(scope)?;
        let lane = self.scope_lane(lane)?;
        let stored = LaneScope {
            set_at_ms: self.relay_time_ms()?,
            ..scope.clone()
        };
        self.change_scope(&lane, &encode(&stored), expected_revision)?;
        Ok(stored)
    }

    #[implements("FR-057-AC-11", "FR-079-AC-2")]
    fn change_scope(&mut self, lane: &str, raw: &str, expected_revision: u64) -> Result<bool> {
        let reply = redis::Script::new(SET_SCOPE)
            .key(self.keys.coord_events_key())
            .key(self.keys.lane_scope_key())
            .key(self.keys.scope_move_defects_key())
            .key(self.keys.scope_versions_key())
            .arg(lane)
            .arg(raw)
            .arg(expected_revision)
            .arg(revision_key(lane))
            .arg(self.lane_spellings(false)?)
            .invoke(&mut self.conn)?;
        Ok(scope_reply(reply)?.is_some())
    }

    /// Clear only the revision the caller read. Clearing an absent lane returns false.
    ///
    /// # Errors
    /// Invalid lane, stale revision or Redis failures.
    #[implements("FR-057-AC-3", "FR-057-AC-11")]
    pub fn clear_lane_scope(&mut self, lane: &str, expected_revision: u64) -> Result<bool> {
        let lane = self.scope_lane(lane)?;
        self.change_scope(&lane, "", expected_revision)
    }

    /// Read a scope and its revision together. An absent lane may have been cleared,
    /// so use the returned revision even when the scope is absent.
    ///
    /// # Errors
    /// Invalid lane, unreadable scope or Redis failure.
    #[implements("FR-057-AC-11")]
    pub fn lane_scope_versioned(&mut self, lane: &str) -> Result<(Option<LaneScope>, u64)> {
        self.read_scope_versioned(lane, true)
    }

    /// Read under the caller's WATCH of both scope hashes. An inner EXEC
    /// would consume that fence before the handoff transaction can use it.
    #[implements("FR-067-AC-11", "FR-067-AC-13")]
    pub(super) fn watched_scope_versioned(
        &mut self,
        lane: &str,
    ) -> Result<(Option<LaneScope>, u64)> {
        self.read_scope_versioned(lane, false)
    }

    fn read_scope_versioned(
        &mut self,
        lane: &str,
        atomic: bool,
    ) -> Result<(Option<LaneScope>, u64)> {
        let lane = self.scope_lane(lane)?;
        let key = self.keys.lane_scope_key();
        let mut request = redis::pipe();
        if atomic {
            request.atomic();
        }
        let (raw, version): (Option<Vec<u8>>, Option<u64>) = request
            .hget(&key, &lane)
            .hget(self.keys.scope_versions_key(), revision_key(&lane))
            .query(&mut self.conn)?;
        let scope = raw
            .map(|bytes| decode_bytes::<LaneScope>(&key, &bytes))
            .transpose()?;
        Ok((scope, version.unwrap_or(0)))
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
    #[implements("FR-076-AC-1", "FR-076-AC-2", "FR-079-AC-2")]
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
        self.change_pause(&lane, &encode(&pause))?;
        Ok(pause)
    }

    /// Ends an operator pause of `lane` early; returns whether one was stored.
    ///
    /// # Errors
    /// [`crate::LaneError::InvalidLane`] and Redis failures.
    #[implements("FR-076-AC-3", "FR-079-AC-2")]
    pub fn resume_lane(&mut self, lane: &str) -> Result<bool> {
        let lane = canonical_lane(lane)?;
        self.change_pause(&lane, "")
    }

    #[implements("FR-079-AC-2")]
    fn change_pause(&mut self, lane: &str, raw: &str) -> Result<bool> {
        let script = concat!(
            include_str!("lua/coord.lua"),
            r"
if ARGV[2] == '' then
    if redis.call('HDEL', KEYS[1], ARGV[1]) == 0 then return 0 end
    invalidate(KEYS[2], 'pause', ARGV[1], '', 'resume')
else
    redis.call('HSET', KEYS[1], ARGV[1], ARGV[2])
    invalidate(KEYS[2], 'pause', ARGV[1], '', 'pause')
end
return 1"
        );
        Ok(redis::Script::new(script)
            .key(self.keys.lane_pause_key())
            .key(self.keys.coord_events_key())
            .arg(lane)
            .arg(raw)
            .invoke(&mut self.conn)?)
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
