//! Atomic session enrollment and hook cache updates.
use super::{AgentName, Error, Registration, Relay, Result, SESSION_TTL_SECS, SessionId, encode};
use crate::CLAUDE_OPERATOR_DISPLACED_KIND;
use ix_trace_rs::implements;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
/// Verified enrollment changes applied together.
pub struct IdentityCommit {
    /// Current live session placement.
    pub registration: Option<Registration>,
    /// Genuine session to immutable queue identity.
    pub session_name: Option<(SessionId, AgentName)>,
    /// Non-lead session excluded from enrollment.
    pub suppress_session: Option<SessionId>,
}
#[derive(Debug, Default, PartialEq, Eq)]
/// Successful atomic enrollment outcome.
pub struct CommitOutcome;
impl Relay {
    /// Atomically records an operator-approved socket session at a verified
    /// pane while retaining the former registration for stranded-mail
    /// forwarding. The old session cache is removed only if it still points
    /// at the displaced registration.
    #[implements("FR-074-AC-1")]
    pub fn claim_socket_placement(
        &mut self,
        displaced: &Registration,
        claimed: &Registration,
    ) -> Result<()> {
        let old_session =
            displaced
                .session_id
                .as_ref()
                .ok_or_else(|| Error::UnverifiedEnrollment {
                    reason: "displaced registration has no session".into(),
                })?;
        if displaced.name != AgentName::for_session(&displaced.machine, old_session)
            || displaced.verified_place().is_none()
        {
            return Err(Error::UnverifiedEnrollment {
                reason: "displaced registration must be a verified canonical session queue".into(),
            });
        }
        let new_session =
            claimed
                .session_id
                .as_ref()
                .ok_or_else(|| Error::UnverifiedEnrollment {
                    reason: "claim has no session".into(),
                })?;
        if claimed.name != AgentName::for_session(&claimed.machine, new_session)
            || claimed.kind != crate::CLAUDE_OPERATOR_CLAIM_KIND
            || claimed.verified_place().is_none()
        {
            return Err(Error::UnverifiedEnrollment {
                reason:
                    "claim requires a canonical Claude session with explicit verified placement"
                        .into(),
            });
        }
        let mut displaced_marked = displaced.clone();
        displaced_marked.kind = CLAUDE_OPERATOR_DISPLACED_KIND.to_owned();
        let script = r#"
            local old = redis.call('HGET', KEYS[1], ARGV[1])
            if old ~= ARGV[2] then return 0 end
            local existing = redis.call('HGET', KEYS[1], ARGV[3])
            if existing and ARGV[3] ~= ARGV[1] then return -1 end
            local cached = redis.call('GET', KEYS[2])
            if cached == ARGV[1] then redis.call('DEL', KEYS[2]) end
            redis.call('HSET', KEYS[1], ARGV[1], ARGV[5])
            redis.call('HSET', KEYS[1], ARGV[3], ARGV[4])
            redis.call('SET', KEYS[3], ARGV[3], 'EX', ARGV[6])
            return 1
        "#;
        let result: i64 = redis::cmd("EVAL")
            .arg(script)
            .arg(3)
            .arg(self.keys.agents_key())
            .arg(self.keys.session_key(old_session))
            .arg(self.keys.session_key(new_session))
            .arg(displaced.name.as_str())
            .arg(encode(displaced))
            .arg(claimed.name.as_str())
            .arg(encode(claimed))
            .arg(encode(&displaced_marked))
            .arg(SESSION_TTL_SECS)
            .query(&mut self.conn)?;
        match result {
            1 => Ok(()),
            0 => Err(Error::UnverifiedEnrollment {
                reason: "displaced registration changed during claim".into(),
            }),
            _ => Err(Error::UnverifiedEnrollment {
                reason: "claimed session is already registered".into(),
            }),
        }
    }

    /// Commit registration and session cache together without partial writes.
    pub fn commit_identity(&mut self, commit: &IdentityCommit) -> Result<CommitOutcome> {
        // One request and one reply: a MULTI pipeline can wait out the socket
        // timeout once per queued reply when Redis accepts but never answers.
        let script = r#"
            if ARGV[1] ~= '' then
                local registration = ARGV[2]
                local existing = redis.call('HGET', KEYS[1], ARGV[1])
                if existing then
                    local previous_ok, previous = pcall(cjson.decode, existing)
                    local current_ok, current = pcall(cjson.decode, registration)
                    if previous_ok and current_ok
                        and type(previous) == 'table'
                        and type(current) == 'table'
                        and type(previous.name) == 'string'
                        and type(previous.machine) == 'string'
                        and type(previous.kind) == 'string'
                        and type(previous.session_id) == 'string'
                        and type(previous.codex_home) == 'string'
                        and #previous.codex_home > 0
                        and string.sub(previous.codex_home, 1, 1) == '/'
                        and not string.find(previous.codex_home, '%z')
                        and type(current.name) == 'string'
                        and type(current.machine) == 'string'
                        and type(current.kind) == 'string'
                        and type(current.session_id) == 'string'
                        and (current.codex_home == nil or current.codex_home == cjson.null)
                        and current.name == previous.name
                        and current.machine == previous.machine
                        and current.kind == 'codex'
                        and current.kind == previous.kind
                        and current.session_id == previous.session_id then
                        current.codex_home = previous.codex_home
                        registration = cjson.encode(current)
                    end
                end
                redis.call('HSET', KEYS[1], ARGV[1], registration)
            end
            if ARGV[3] ~= '' then
                redis.call('SET', KEYS[2], ARGV[3], 'EX', ARGV[4])
            end
            if ARGV[5] == '1' then
                redis.call('SET', KEYS[3], '1', 'EX', ARGV[4])
            end
            return 1
        "#;
        let (name, registration) = commit
            .registration
            .as_ref()
            .map(|r| (r.name.as_str(), encode(r)))
            .unwrap_or(("", String::new()));
        let (session_key, session_name) = commit
            .session_name
            .as_ref()
            .map(|(sid, id)| (self.keys.session_key(sid), id.as_str()))
            .unwrap_or((self.keys.agents_key(), ""));
        let suppressed_key = commit
            .suppress_session
            .as_ref()
            .map(|sid| self.keys.suppressed_key(sid))
            .unwrap_or_else(|| self.keys.agents_key());
        let _: i64 = redis::cmd("EVAL")
            .arg(script)
            .arg(3)
            .arg(self.keys.agents_key())
            .arg(session_key)
            .arg(suppressed_key)
            .arg(name)
            .arg(registration)
            .arg(session_name)
            .arg(SESSION_TTL_SECS)
            .arg(if commit.suppress_session.is_some() {
                "1"
            } else {
                "0"
            })
            .query(&mut self.conn)?;
        Ok(CommitOutcome)
    }
}
