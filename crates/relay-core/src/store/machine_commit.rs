// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Conditional commit of the existing protected handoff/delivery command set.
//! Rust supplies selected effects. Lua compares their exact authority read set
//! and original clock bounds before executing any custody command.
use super::{PublicationFence, Relay, encode, inflight::script};
use crate::{Error, Result};
use ix_trace_rs::implements;
use redis::{Arg, Pipeline};
use std::{collections::BTreeSet, sync::LazyLock};
pub(super) type RegistrationCut = (
    crate::machine::CurrentRegistration,
    Vec<(String, PublicationFence)>,
);

static COMMIT: LazyLock<String> = LazyLock::new(|| {
    script(
        include_str!("lua/common.lua"),
        r"
if not machine_cut_valid(KEYS[1], ARGV[1]) then return 0 end
local commands, cursor = {}, 3
local count = tonumber(ARGV[2])
if not count or count > 4096 then return redis.error_reply('protected command bound') end
for i = 1, count do
  local expected, argc = ARGV[cursor], tonumber(ARGV[cursor+1])
  if not argc or argc < 1 then return redis.error_reply('protected command shape') end
  cursor = cursor + 2
  local command = {}
  for j = 1, argc do command[j] = ARGV[cursor]; cursor = cursor + 1 end
  if expected ~= '' and not readable(command[2], expected) then return redis.error_reply('protected custody key type') end
  commands[i] = command
end
local guard_count = tonumber(ARGV[cursor])
if not guard_count or guard_count < 0 or guard_count > 1 then
  return redis.error_reply('protected guard shape')
end
cursor = cursor + 1
local guard
if guard_count == 1 then
  local guard_key = tonumber(ARGV[cursor])
  if not guard_key or guard_key < 2 or guard_key > #KEYS then
    return redis.error_reply('protected M18 key index')
  end
  guard = { key = KEYS[guard_key], batch = tonumber(ARGV[cursor+1]),
    popper = ARGV[cursor+2], original = ARGV[cursor+3], attempt = ARGV[cursor+4] }
  cursor = cursor + 5
  if not guard.batch or guard.key == '' or guard.popper == ''
    or guard.original == '' or guard.attempt == '' then
    return redis.error_reply('protected M18 guard shape')
  end
end
if cursor ~= #ARGV + 1 then return redis.error_reply('protected trailing input') end
if guard then
  if not readable(guard.key, 'list') then return 0 end
  local now = now_ms('')
  local exact = 0
  for _, row in ipairs(redis.call('LRANGE', guard.key, 0, -1)) do
    local id, who, deadline, entry = parse(row)
    if id == guard.batch and who == guard.popper and deadline and entry then
      local ok, message = pcall(cjson.decode, entry)
      if ok and type(message) == 'table' and type(message._relay) == 'table'
        and message._relay.original == guard.original
        and message._relay.attempt == guard.attempt then
        if deadline <= now then return 0 end
        exact = exact + 1
      end
    end
  end
  if exact ~= 1 then return 0 end
end
for _, command in ipairs(commands) do redis.call(unpack(command)) end
return 1
",
    )
});

impl Relay {
    /// Preserve existing WATCH reads, while making clock admission conditional
    /// inside the sole mutating script. No Redis expiry key grants authority.
    #[implements("FR-1575-AC-2", "FR-1576-AC-2", "FR-081-AC-5")]
    pub(super) fn execute_machine_handoff(
        &mut self,
        transaction: &Pipeline,
        fences: &[(String, PublicationFence)],
    ) -> Result<()> {
        self.execute_machine_handoff_guarded(transaction, fences, None)
    }

    /// Same protected command commit, with the M18 claim checked against Redis
    /// time in the mutating script immediately before commands are applied.
    pub(super) fn execute_machine_handoff_with_claim(
        &mut self,
        transaction: &Pipeline,
        fences: &[(String, PublicationFence)],
        key: &str,
        batch: u64,
        popper: char,
        original: &str,
        attempt: &str,
    ) -> Result<()> {
        self.execute_machine_handoff_guarded(
            transaction,
            fences,
            Some((key, batch, popper, original, attempt)),
        )
    }

    fn execute_machine_handoff_guarded(
        &mut self,
        transaction: &Pipeline,
        fences: &[(String, PublicationFence)],
        claim: Option<(&str, u64, char, &str, &str)>,
    ) -> Result<()> {
        if fences.is_empty() {
            return Err(Error::HandoffRejected("owning machine cut unavailable"));
        }
        let mut keys = BTreeSet::new();
        let mut commands = Vec::new();
        let mut bytes = 0_usize;
        for command in transaction.cmd_iter() {
            let args: Vec<_> = command
                .args_iter()
                .map(|arg| match arg {
                    Arg::Simple(bytes) => Ok(bytes),
                    _ => Err(Error::HandoffRejected(
                        "protected cursor command is unsupported",
                    )),
                })
                .collect::<Result<_>>()?;
            let name = args
                .first()
                .ok_or(Error::HandoffRejected("empty protected command"))?;
            let kind = match *name {
                b"HSET" | b"HSETNX" | b"HDEL" => "hash",
                b"LREM" | b"LSET" | b"LPUSH" | b"RPUSH" => "list",
                b"XADD" | b"XTRIM" => "stream",
                b"SET" => "string",
                b"PING" => "",
                _ => {
                    return Err(Error::HandoffRejected(
                        "protected command is outside the custody set",
                    ));
                }
            };
            if !kind.is_empty() {
                let key = args
                    .get(1)
                    .ok_or(Error::HandoffRejected("protected command lacks key"))?;
                let key = std::str::from_utf8(key)
                    .map_err(|_| Error::HandoffRejected("protected key is not text"))?;
                if !self.keys.owns(key) {
                    return Err(Error::HandoffRejected(
                        "protected key is outside its namespace",
                    ));
                }
                keys.insert(key.to_owned());
            }
            bytes = args
                .iter()
                .try_fold(bytes, |bytes, arg| bytes.checked_add(arg.len()))
                .ok_or(Error::HandoffRejected("protected command size overflow"))?;
            if bytes > 16 * 1024 * 1024 || commands.len() >= 4096 || args.len() > 1024 {
                return Err(Error::HandoffRejected("protected command bound exceeded"));
            }
            commands.push((kind, args));
        }
        if let Some((key, ..)) = claim {
            if !self.keys.owns(key) {
                return Err(Error::HandoffRejected(
                    "protected M18 key is outside its namespace",
                ));
            }
            keys.insert(key.to_owned());
        }
        let data_keys: Vec<_> = keys.into_iter().collect();
        let mut command = redis::cmd("EVAL");
        command
            .arg(COMMIT.as_str())
            .arg(data_keys.len() + 1)
            .arg(self.keys.machine_authority_key());
        for key in &data_keys {
            command.arg(key);
        }
        command.arg(encode(&fences)).arg(commands.len());
        for (kind, args) in commands {
            command.arg(kind).arg(args.len());
            for arg in args {
                command.arg(arg);
            }
        }
        let guard_key_index = claim
            .map(|(key, ..)| {
                data_keys
                    .iter()
                    .position(|candidate| candidate == key)
                    .map(|index| index + 2)
                    .ok_or(Error::HandoffRejected("protected M18 key is not declared"))
            })
            .transpose()?;
        if let Some((_key, batch, popper, original, attempt)) = claim {
            command
                .arg(1)
                .arg(guard_key_index.ok_or(Error::HandoffRejected(
                    "protected M18 key index unavailable",
                ))?)
                .arg(batch)
                .arg(popper.to_string())
                .arg(original)
                .arg(attempt);
        } else {
            command.arg(0);
        }
        let mut protected = redis::pipe();
        protected.atomic().add_command(command);
        let result: Option<(i64,)> = protected.query(&mut self.conn)?;
        if result != Some((1,)) {
            return Err(Error::HandoffRejected(
                "machine authority or original lease changed before commit",
            ));
        }
        Ok(())
    }
}
