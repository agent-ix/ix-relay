// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Assigning work to a lane (FR-072), lane scopes following their lane, and the defects of
//! both.

use std::collections::BTreeMap;

use ix_trace_rs::implements;
use relay_work_wire::AssignmentEpochs;

use super::{LOG_CAP, Relay, Result, decode, encode, lane::revision_key};
use sha2::{Digest, Sha256};
use std::sync::LazyLock;

static ASSIGN: LazyLock<String> = LazyLock::new(|| {
    super::inflight::script(
        include_str!("lua/common.lua"),
        concat!(
            "local function enqueue()\n",
            include_str!("lua/receipt_send.lua"),
            "\nend\n",
            include_str!("lua/coord.lua"),
            "\n",
            include_str!("lua/lane_key.lua"),
            "\n",
            include_str!("lua/scope_write.lua"),
            "\n",
            include_str!("lua/assign.lua"),
            "\nreturn write_scope(lane, raw, expected, key, spellings, claim, enqueue, nil, ARGV[14], ARGV[15])"
        ),
    )
});
use crate::{
    Address, LaneScope, Message,
    assignment::{AssignError, Assigned, FollowOutcome, MoveDefect, ProbeDefect, lane_address},
    fleet::fleet_registry,
    scope::{ScopeRefKind, validate_lane_scope},
};

/// Seconds the probe defect record keeps after the last refusal.
const DEFECTS_TTL_SECS: u64 = 604_800;

/// Moves one lane's scope to the lane's new address, or records why it cannot.
/// KEYS: 1 scope hash, 2 move defects hash, 3 revisions. ARGV: 1 old lane, 2 new lane, 3 mode (`move`, or
/// `fail` to record a failure the caller saw), 4 the reason for `fail`.
/// Replies 1 moved; 0 the old lane holds no scope; -8 the new lane holds one already (a
/// defect is recorded, nothing else changed); 2 a `fail` was recorded.
const MOVE_SCOPE: &str = concat!(
    include_str!("lua/coord.lua"),
    "\n",
    include_str!("lua/lane_key.lua"),
    r"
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
local spellings = cjson.decode(ARGV[7])
for _, lane in ipairs(redis.call('HKEYS', KEYS[1])) do
  if lane ~= ARGV[1] and lane_key(lane, spellings) == ARGV[6] then
    fail('target_occupied')
    return -8
  end
end
redis.call('HLEN', KEYS[2])
local old = redis.call('HGET', KEYS[3], ARGV[5]) or '0'
local new = redis.call('HGET', KEYS[3], ARGV[6]) or '0'
if not string.match(old, '^%d+$') or not string.match(new, '^%d+$')
    or tonumber(old) >= 9007199254740991 or tonumber(new) >= 9007199254740991 then
  return redis.error_reply('invalid scope revision')
end
redis.call('HINCRBY', KEYS[3], ARGV[5], 1)
if ARGV[5] ~= ARGV[6] then redis.call('HINCRBY', KEYS[3], ARGV[6], 1) end
redis.call('HDEL', KEYS[3], 'claim:' .. ARGV[5], 'claim:' .. ARGV[6])
redis.call('HDEL', KEYS[3], 'epoch:' .. ARGV[5], 'epoch:' .. ARGV[6])
redis.call('HSET', KEYS[1], ARGV[2], scope)
redis.call('HDEL', KEYS[1], ARGV[1])
redis.call('HDEL', KEYS[2], ARGV[1] .. '>' .. ARGV[2])
invalidate(KEYS[4], 'scope', ARGV[1], '', 'move_from')
invalidate(KEYS[4], 'scope', ARGV[2], '', 'move_to')
return 1
"
);

impl Relay {
    /// Atomically assign work to the verified session, using the revision from
    /// [`Relay::lane_scope_versioned`]. Retry the same proposal with its original
    /// revision after an uncertain transport result.
    /// A ticket-only scope commits its exact assignment epochs in that transaction;
    /// a scope containing another reference kind invalidates earlier ticket epochs.
    ///
    /// # Errors
    /// Invalid scope, target or message, stale ownership, conflicting reservation,
    /// operator pause or Redis failure.
    #[implements(
        "FR-072-AC-1",
        "FR-072-AC-2",
        "FR-072-AC-9",
        "FR-072-AC-10",
        "FR-072-AC-11",
        "FR-072-AC-12",
        "FR-072-AC-13",
        "FR-057-AC-11",
        "FR-079-AC-2",
        "FR-081-AC-2"
    )]
    pub fn assign(
        &mut self,
        lane: &str,
        scope: &LaneScope,
        message: &Message,
        expected_revision: u64,
    ) -> Result<Assigned> {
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
        Self::validate_message(message)?;
        let crate::Target::Agent(target) = &message.to else {
            return Err(AssignError::SessionChanged(lane.to_string()).into());
        };
        let agents = self.keys.machine_authority_key();
        let crate::DirectoryRead::Unique(recipient) = self.directory_recipient(&lane)? else {
            return Err(AssignError::SessionChanged(lane.to_string()).into());
        };
        if recipient.registration.name != *target {
            return Err(AssignError::SessionChanged(lane.to_string()).into());
        }
        let proof = encode(&recipient.fences);
        let binding = recipient
            .proof
            .binding
            .as_ref()
            .ok_or(AssignError::SessionChanged(lane.to_string()))?;
        let bindings = encode(&BTreeMap::from([(target.as_str(), encode(binding))]));
        let registration = recipient.registration;
        if registration.full_address().as_ref() != Some(&lane)
            || registration.session_id.as_ref().is_none_or(|session| {
                crate::AgentName::for_session(&registration.machine, session) != *target
            })
        {
            return Err(AssignError::SessionChanged(lane.to_string()).into());
        }
        let lane = lane.to_string();
        let digest = format!(
            "{:x}",
            Sha256::digest(encode(&(
                &lane,
                &scope.refs,
                &scope.description,
                &scope.set_by,
                &message.from,
                target,
                &message.text,
                message.forwarded,
            )))
        );
        let stored = LaneScope {
            set_at_ms: self.relay_time_ms()?,
            ..scope.clone()
        };
        let next_revision = expected_revision
            .checked_add(1)
            .ok_or(AssignError::StaleScope)?;
        let (epoch_mode, epoch_record) = if stored
            .refs
            .iter()
            .all(|reference| reference.kind == ScopeRefKind::Ticket)
        {
            let epochs = AssignmentEpochs {
                revision: next_revision.to_string(),
                set_at_ms: stored.set_at_ms,
                tickets: stored
                    .refs
                    .iter()
                    .map(|reference| (reference.id.clone(), stored.set_at_ms))
                    .collect(),
            };
            ("write", encode(&epochs))
        } else {
            ("clear", String::new())
        };
        let mut stamp = crate::delivery::ManagedAssignmentStamp {
            schema: crate::delivery::AssignmentSchema::V1,
            authority: scope.set_by.parse().ok(),
            lane: lane.parse()?,
            recipient: target.clone(),
            session: registration
                .session_id
                .clone()
                .ok_or_else(|| AssignError::SessionChanged(lane.clone()))?,
            revision: next_revision,
            digest,
        };
        let version_key = self.keys.scope_versions_key();
        let folded_lane = revision_key(&lane);
        let (current_revision, previous_claim): (Option<u64>, Option<String>) = redis::pipe()
            .atomic()
            .hget(&version_key, &folded_lane)
            .hget(&version_key, format!("claim:{folded_lane}"))
            .query(&mut self.conn)?;
        let current_revision = current_revision.unwrap_or(0);
        let retry_window = expected_revision == current_revision
            || expected_revision.checked_add(1) == Some(current_revision);
        let mut claim = encode(&stamp);
        if retry_window && let Some(previous_claim) = previous_claim {
            if previous_claim == stamp.digest {
                // An upgraded writer can retry a legacy claim without inventing a stamp
                // for the already queued message. The atomic writer rechecks this claim.
                claim = previous_claim;
            } else if let Ok(previous) =
                serde_json::from_str::<crate::delivery::ManagedAssignmentStamp>(&previous_claim)
            {
                let mut same_operation = previous.clone();
                same_operation.revision = stamp.revision;
                if previous.valid()
                    && previous.revision == current_revision
                    && same_operation == stamp
                {
                    stamp = previous;
                    claim = previous_claim;
                }
            }
        }
        let public = Message {
            to: crate::Target::Agent(lane.parse()?),
            assignment: Some(Box::new(stamp)),
            ..message.clone()
        };
        let sender_queue = self.original_sender_queue(&public.from)?;
        let entry = super::receipts::admitted_entry(
            &public,
            self.relay_now_ms()?,
            Default::default(),
            sender_queue,
        )?;
        let scope_key = self.keys.lane_scope_key();
        let reply = redis::cmd("EVAL")
            .arg(ASSIGN.as_str())
            .arg(8)
            .arg(self.keys.inbox_key(target))
            .arg(self.keys.log_key())
            .arg(agents)
            .arg(self.keys.lane_pause_key())
            .arg(self.keys.coord_events_key())
            .arg(&scope_key)
            .arg(self.keys.scope_move_defects_key())
            .arg(self.keys.scope_versions_key())
            .arg(0)
            .arg(1)
            .arg(entry)
            .arg(LOG_CAP)
            .arg("")
            .arg(target.as_str())
            .arg(&lane)
            .arg(encode(&stored))
            .arg(expected_revision)
            .arg(claim)
            .arg(proof)
            .arg(revision_key(&lane))
            .arg(self.lane_spellings(true)?)
            .arg(epoch_mode)
            .arg(epoch_record)
            .arg(bindings)
            .arg(self.keys.receipt_stream_key())
            .arg(self.keys.receipt_meta_key())
            .query(&mut self.conn)?;
        let body = super::lane::scope_reply(reply)?.ok_or(AssignError::StaleScope)?;
        Ok(Assigned {
            lane,
            recipients: vec![target.clone()],
            scope: decode(&scope_key, &body)?,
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

    #[implements("FR-057-AC-10", "FR-057-AC-11", "FR-079-AC-2")]
    fn run_move(&mut self, from: &str, to: &str, mode: &str, reason: &str) -> Result<i64> {
        let from = self.scope_lane(from)?;
        if from == to && mode == "move" {
            return Ok(1);
        }
        Ok(redis::Script::new(MOVE_SCOPE)
            .key(self.keys.lane_scope_key())
            .key(self.keys.scope_move_defects_key())
            .key(self.keys.scope_versions_key())
            .key(self.keys.coord_events_key())
            .arg(&from)
            .arg(to)
            .arg(mode)
            .arg(reason)
            .arg(revision_key(&from))
            .arg(revision_key(to))
            .arg(self.lane_spellings(false)?)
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
    ) -> Result<()> {
        let Some(old) = old else { return Ok(()) };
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
                return Err(error);
            }
            Ok(_) => {}
        }
        Ok(())
    }
}
