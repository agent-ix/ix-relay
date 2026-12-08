// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Assigning work to a lane (FR-072), lane scopes following their lane, and the defects of
//! both.

use std::collections::BTreeMap;

use ix_trace_rs::implements;

use super::{Relay, Result};
use crate::{
    Address, LaneScope, Message,
    assignment::{AssignError, Assigned, FollowOutcome, MoveDefect, ProbeDefect, lane_address},
    fleet::fleet_registry,
    scope::validate_lane_scope,
};

/// Seconds the probe defect record keeps after the last refusal.
const DEFECTS_TTL_SECS: u64 = 604_800;

/// Moves one lane's scope to the lane's new address, or records why it cannot.
/// KEYS: 1 scope hash, 2 move defects hash. ARGV: 1 old lane, 2 new lane, 3 mode (`move`, or
/// `fail` to record a failure the caller saw), 4 the reason for `fail`.
/// Replies 1 moved; 0 the old lane holds no scope; -8 the new lane holds one already (a
/// defect is recorded, nothing else changed); 2 a `fail` was recorded.
const MOVE_SCOPE: &str = r"
local t = redis.call('TIME')
local ms = tonumber(t[1]) * 1000 + math.floor(tonumber(t[2]) / 1000)
local function fail(reason)
  redis.call('HSET', KEYS[2], ARGV[1] .. '>' .. ARGV[2],
    cjson.encode({from = ARGV[1], to = ARGV[2], reason = reason, at_ms = ms}))
end
if ARGV[3] == 'fail' then
  fail(ARGV[4])
  return 2
end
local scope = redis.call('HGET', KEYS[1], ARGV[1])
if not scope then return 0 end
if redis.call('HEXISTS', KEYS[1], ARGV[2]) == 1 then
  fail('target_occupied')
  return -8
end
redis.call('HSET', KEYS[1], ARGV[2], scope)
redis.call('HDEL', KEYS[1], ARGV[1])
redis.call('HDEL', KEYS[2], ARGV[1] .. '>' .. ARGV[2])
return 1
";

impl Relay {
    /// Assigns work to a lane: sends `message` through the ordinary transport, then stores
    /// `scope` as the lane's scope ([`Relay::set_lane_scope`]). The caller addresses the
    /// message to the lane's lead. Refused before anything is sent or written for a scope
    /// that is not valid, a lane that no registry lists, and a lane of a host whose lease has
    /// expired (the refusal raises the host's probe defect, see
    /// [`Relay::assignment_probe_defects`]). When the send fails nothing is written. The scope
    /// is stored under the lane the registry check resolved.
    ///
    /// # Errors
    /// [`crate::Error::Scope`] or [`crate::Error::Assign`] with the reason; the send's errors;
    /// [`crate::Error::Redis`] when Redis fails before the send. When the send succeeded and
    /// storing the scope then failed, [`AssignError::SentScopeNotStored`] with the recipients:
    /// the message went out and must not be sent again.
    #[implements("FR-072-AC-1", "FR-072-AC-2", "FR-072-AC-9", "FR-072-AC-10")]
    pub fn assign(&mut self, lane: &str, scope: &LaneScope, message: &Message) -> Result<Assigned> {
        validate_lane_scope(scope)?;
        let asked = lane_address(lane)?;
        // The registry's spelling of the address names the scope, so case never splits one.
        let (lane, stale) = self
            .registry_lane(&asked)?
            .ok_or_else(|| AssignError::UnknownLane(asked.to_string()))?;
        if stale {
            self.raise_probe_defect(lane.server())?;
            return Err(AssignError::HostRegistryStale(lane.to_string()).into());
        }
        let recipients = self.send(message)?;
        let lane = lane.to_string();
        let scope = match self.store_lane_scope(&lane, scope) {
            Ok(scope) => scope,
            Err(error) => {
                return Err(AssignError::SentScopeNotStored {
                    recipients,
                    reason: error.to_string(),
                }
                .into());
            }
        };
        Ok(Assigned {
            lane,
            recipients,
            scope,
        })
    }

    fn raise_probe_defect(&mut self, host: &str) -> Result<()> {
        let now_ms = self.relay_time_ms()?;
        let key = self.keys.assign_defects_key();
        redis::pipe()
            .hset(&key, host, now_ms)
            .hincr(&key, format!("count:{host}"), 1)
            .expire(&key, i64::try_from(DEFECTS_TTL_SECS).unwrap_or(i64::MAX))
            .query::<()>(&mut self.conn)?;
        Ok(())
    }

    /// `lane` as the fleet registry (the unexpired host lists and the registrations)
    /// spells it, folding case as [`Address`] equality does, and whether only an expired
    /// host lists it; `None` when no registry lists it.
    pub(super) fn registry_lane(&mut self, lane: &Address) -> Result<Option<(Address, bool)>> {
        let lists = self.lane_lists()?;
        let registrations: Vec<String> = self
            .agents()?
            .registrations
            .iter()
            .filter_map(|r| {
                r.verified_place()
                    .map(|p| p.address(&r.machine).to_string())
            })
            .collect();
        Ok(fleet_registry(&lists.lists, &registrations, lists.now_ms)
            .into_iter()
            .find_map(|l| {
                let listed = lane_address(&l.address).ok()?;
                (listed == *lane).then_some((listed, l.stale))
            }))
    }

    /// Moves the scope of `from` to `to` after a lane's move or rename (FR-043). The
    /// addresses are compared as written: a case-only rename moves the scope.
    ///
    /// A scope that cannot follow (`to` already holds one, as when two lanes swap tab names,
    /// or the store fails) stays under `from`: the outcome is [`FollowOutcome::Failed`] and a
    /// [`MoveDefect`] is recorded when the store takes it; no scope is overwritten.
    ///
    /// # Errors
    /// [`crate::Error::Assign`] for an address that is not a lane.
    #[implements("FR-057-AC-10")]
    pub fn lane_scope_follow(&mut self, from: &str, to: &str) -> Result<FollowOutcome> {
        let (from, to) = (
            lane_address(from)?.to_string(),
            lane_address(to)?.to_string(),
        );
        if from == to {
            return Ok(FollowOutcome::Unchanged);
        }
        Ok(match self.run_move(&from, &to, "move", "") {
            Ok(1) => FollowOutcome::Moved,
            Ok(0) => FollowOutcome::NoScope,
            Ok(-8) => FollowOutcome::Failed("target_occupied".into()),
            Ok(other) => FollowOutcome::Failed(format!("unexpected move reply {other}")),
            Err(error) => {
                let reason = error.to_string();
                let _unrecorded = self.run_move(&from, &to, "fail", &reason);
                FollowOutcome::Failed(reason)
            }
        })
    }

    fn run_move(&mut self, from: &str, to: &str, mode: &str, reason: &str) -> Result<i64> {
        Ok(redis::Script::new(MOVE_SCOPE)
            .key(self.keys.lane_scope_key())
            .key(self.keys.scope_move_defects_key())
            .arg(from)
            .arg(to)
            .arg(mode)
            .arg(reason)
            .invoke(&mut self.conn)?)
    }

    /// The hosts whose stale lanes were assigned to and that have not refreshed since.
    ///
    /// # Errors
    /// [`crate::Error::Redis`] when Redis fails.
    pub fn assignment_probe_defects(&mut self) -> Result<Vec<ProbeDefect>> {
        let raw: BTreeMap<String, String> = redis::cmd("HGETALL")
            .arg(self.keys.assign_defects_key())
            .query(&mut self.conn)?;
        Ok(raw
            .iter()
            .filter(|(field, _)| !field.starts_with("count:"))
            .map(|(host, last)| ProbeDefect {
                host: host.clone(),
                refused: raw
                    .get(&format!("count:{host}"))
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(0),
                last_ms: last.parse().unwrap_or(0),
            })
            .collect())
    }

    /// The scopes that did not follow their lane and still stand. A defect whose old address
    /// no longer holds a scope is settled and removed here.
    ///
    /// # Errors
    /// [`crate::Error::Redis`] when Redis fails.
    #[implements("FR-057-AC-10")]
    pub fn scope_move_defects(&mut self) -> Result<Vec<MoveDefect>> {
        let key = self.keys.scope_move_defects_key();
        let raw: BTreeMap<String, String> =
            redis::cmd("HGETALL").arg(&key).query(&mut self.conn)?;
        let mut found = Vec::new();
        for (field, json) in raw {
            let Ok(defect) = serde_json::from_str::<MoveDefect>(&json) else {
                continue;
            };
            let held: bool = redis::cmd("HEXISTS")
                .arg(self.keys.lane_scope_key())
                .arg(&defect.from)
                .query(&mut self.conn)?;
            if held {
                found.push(defect);
            } else {
                redis::cmd("HDEL")
                    .arg(&key)
                    .arg(&field)
                    .query::<()>(&mut self.conn)?;
            }
        }
        found.sort_by(|a, b| (&a.from, &a.to).cmp(&(&b.from, &b.to)));
        Ok(found)
    }

    /// [`Relay::publish_lane_list`]'s companion: a host that lists its lanes again is
    /// no longer stale, so its probe defect ends.
    pub(super) fn host_refreshed(&mut self, machine: &str) -> Result<()> {
        let key = self.keys.assign_defects_key();
        redis::pipe()
            .hdel(&key, machine)
            .hdel(&key, format!("count:{machine}"))
            .query::<()>(&mut self.conn)?;
        Ok(())
    }

    /// A lane whose place changed keeps its scope under the new address. The registration
    /// has moved already and stays moved, so a follow that cannot happen is not an error of
    /// the move: it is logged here and recorded as a standing defect that `agent-msg doctor`
    /// reports, and the scope stays under the old address until a writer settles it.
    pub(super) fn follow_lane_scope(
        &mut self,
        old: Option<&crate::Place>,
        new: &crate::Place,
        machine: &crate::MachineName,
    ) {
        let Some(old) = old else { return };
        let (from, to) = (
            old.address(machine).to_string(),
            new.address(machine).to_string(),
        );
        match self.lane_scope_follow(&from, &to) {
            Ok(FollowOutcome::Failed(reason)) => {
                eprintln!(
                    "ix-relay: lane scope of {from} did not follow its lane to {to}: {reason}"
                );
            }
            Err(error) => {
                eprintln!(
                    "ix-relay: lane scope of {from} did not follow its lane to {to}: {error}"
                );
            }
            Ok(_) => {}
        }
    }
}
