//! The in-flight list: a popped batch stays recorded until its delivery is
//! acknowledged (FR-020, FR-040, AGE-2032).
//!
//! # Scope
//!
//! Covers what `agent-msg hook` and `relay-watcher` deliver. The opencode
//! plugin's `agent-msg inbox --json` still pops outright and is at-most-once
//! (AGE-2051 gives it a claim and an acknowledgement).
//!
//! # Keys
//!
//! | Key | Type | Holds |
//! |---|---|---|
//! | `<prefix>inflight:<lead>` | list | one row per popped entry, in the order the entries were first popped: `<batch id> <popper> <deadline ms> <entry>` |
//! | `<prefix>deadletter:<lead>` | list | entries whose redeliveries ran out, oldest first, capped |
//! | `<prefix>inflight-seq` | integer | counter batch ids are drawn from |
//!
//! Every operation is one `EVAL` (or one pipeline of them), so the pop, the
//! move to the in-flight list, the reap and the acknowledgement are each atomic.
//! Lease deadlines are on the Redis server's clock, so machines whose clocks
//! differ agree on what has expired.
//!
//! # Redelivery counts
//!
//! An entry redelivered `n` times is stored with `n` trailing spaces (a stored
//! [`crate::Message`] is JSON and never ends in one, and `serde_json` ignores
//! trailing whitespace, so every reader still decodes it). The count therefore
//! travels with the entry through the inbox, a requeue and a re-pop, and an
//! identical entry sent afresh starts at zero. Nothing else stores counts, so
//! nothing can leak or expire.
//!
//! # Failure discipline
//!
//! Redis does not undo what a script wrote before it errored. Every script
//! therefore checks the type of every key it may write before its first write,
//! and refuses with [`Error::InflightUnreadable`] having changed nothing; and it
//! writes the destination of each move before it deletes the source, so nothing
//! is ever deleted that was not first written elsewhere. A dead-letter key of the
//! wrong type does not make a lead unreadable: rows that would be dead-lettered
//! stay in flight and are counted as stuck ([`Reaped::stuck`]).
//!
//! # Order
//!
//! Messages keep their order within a batch and from one pop to the next. A
//! redelivered batch is marked and comes back on its own lease, so it may arrive
//! after newer mail (and a batch with a longer lease after one with a shorter): the
//! marker is what tells the recipient. Due rows are returned in the order the
//! entries were first popped.

use std::{collections::BTreeMap, fmt, num::NonZeroUsize, sync::LazyLock, time::Duration};

use ix_trace_rs::implements;
use redis::Value;

use super::{BudgetPopResult, LOG_CAP, PopResult, Relay, decode_entries};
use crate::{
    error::{Error, Result},
    name::AgentName,
};

/// How long a hook may hold a batch before it is redelivered.
///
/// A hook's whole budget is at most 3.3 s (`agent-msg`'s `hook_deadline_budget`), so
/// 20 s is six times the longest a live hook holds a batch: a slow delivery is not
/// redelivered, and one whose hook was killed returns by the lead's next hook after
/// at most 20 s. Longer only delays recovery; shorter risks a duplicate for a hook
/// that is merely slow.
pub const HOOK_LEASE: Duration = Duration::from_secs(20);

/// How long the watcher may hold a batch before it is redelivered.
///
/// `herdr agent prompt` times out after 10 s, so 60 s is six times the longest a
/// live delivery takes, and a watcher that crashed between the pop and the
/// prompt returns its batch to the sweep (every 15 s) within about 75 s.
pub const WATCHER_LEASE: Duration = Duration::from_secs(60);

/// The longest lease a [`Claim`] can hold: a longer one is clamped to it, so a
/// huge value can neither overflow a deadline nor make a row that cannot be read.
pub const MAX_LEASE: Duration = Duration::from_secs(24 * 60 * 60);

/// How many times an entry whose lease expired is returned to the inbox before
/// the next expiry sends it to the dead-letter list: at most four deliveries.
pub const MAX_REDELIVERIES: u32 = 3;

/// P12 count threshold per destination. M22 removes only after reporting.
pub const DEAD_LETTER_CAP: usize = 10_000;

/// The most unacknowledged batches one lead may have in flight: a pop that would
/// make one more takes nothing.
pub const MAX_INFLIGHT_BATCHES: usize = 16;

/// The most bytes of in-flight rows one lead may have: a pop that would take it
/// past this takes nothing. What a pop would add is counted as each entry's
/// length plus [`INFLIGHT_ROW_OVERHEAD`], which is never less than the rows it
/// would write.
pub const MAX_INFLIGHT_BYTES: usize = 1024 * 1024;

/// What the byte cap counts on top of each entry's length: the row header
/// (`<batch id> <popper> <deadline> `) is at most 20 + 1 + 1 + 1 + 20 + 1 bytes.
pub const INFLIGHT_ROW_OVERHEAD: usize = 64;

/// The most keys a scan for stranded in-flight rows looks at, per pattern.
pub const BACKLOG_SCAN_BOUND: usize = 1_000;

/// A script body as sent: the shared helpers and the script's own text, with the
/// comments, indentation and blank lines removed (a hook sends the pop's body on
/// every call, so the bytes are worth saving; Lua does not care).
pub(super) fn script(common: &str, own: &str) -> String {
    stripped(
        common
            .lines()
            .chain(include_str!("lua/receipt_core.lua").lines())
            .chain(include_str!("lua/receipts.lua").lines())
            .chain(own.lines()),
    )
}

/// The body of a script that writes only receipt events: the clock, the type check
/// and the receipt core, without the entry parsing and the pop helpers. Hook
/// activity writes and the deadline scan send theirs often, so they stay small.
pub(super) fn slim_script(own: &str) -> String {
    stripped(
        include_str!("lua/slim_prelude.lua")
            .lines()
            .chain(include_str!("lua/receipt_core.lua").lines())
            .chain(own.lines()),
    )
}

fn stripped<'a>(lines: impl Iterator<Item = &'a str>) -> String {
    lines
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("--"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// A script sent by its SHA-1, with its body only when the server does not know it.
/// Redis caches a body it runs with `EVAL`, so the fallback costs one extra request
/// once per server start, never one per call.
pub(super) struct CachedScript {
    body: String,
    sha: String,
}

impl CachedScript {
    pub(super) fn new(body: String) -> Self {
        let sha = redis::Script::new(&body).get_hash().to_owned();
        Self { body, sha }
    }

    /// The body as sent on a cache miss.
    #[cfg(test)]
    pub(super) fn body(&self) -> &str {
        &self.body
    }

    /// Runs the script with the arguments `args` adds to the command (the key count
    /// first): `EVALSHA`, then `EVAL` when the server answers `NOSCRIPT`.
    pub(super) fn run<T: redis::FromRedisValue>(
        &self,
        conn: &mut impl redis::ConnectionLike,
        args: impl Fn(&mut redis::Cmd),
    ) -> redis::RedisResult<T> {
        let mut by_sha = redis::cmd("EVALSHA");
        by_sha.arg(&self.sha);
        args(&mut by_sha);
        match by_sha.query(conn) {
            Err(e) if e.kind() == redis::ErrorKind::Server(redis::ServerErrorKind::NoScript) => {
                let mut by_body = redis::cmd("EVAL");
                by_body.arg(&self.body);
                args(&mut by_body);
                by_body.query(conn)
            }
            other => other,
        }
    }
}

static POP_SCRIPT: LazyLock<String> = LazyLock::new(|| {
    script(
        include_str!("lua/common.lua"),
        concat!(
            include_str!("lua/recovery_pop.lua"),
            "\n",
            include_str!("lua/pop.lua")
        ),
    )
});
pub(super) static ACK_SCRIPT: LazyLock<String> =
    LazyLock::new(|| script(include_str!("lua/common.lua"), include_str!("lua/ack.lua")));
pub(super) static REQUEUE_SCRIPT: LazyLock<String> = LazyLock::new(|| {
    script(
        include_str!("lua/common.lua"),
        include_str!("lua/requeue.lua"),
    )
});
static DEAD_LETTER_SCRIPT: LazyLock<String> = LazyLock::new(|| {
    script(
        include_str!("lua/common.lua"),
        include_str!("lua/deadletter.lua"),
    )
});
static QUARANTINE_UNDECODABLE_SCRIPT: LazyLock<String> = LazyLock::new(|| {
    script(
        include_str!("lua/common.lua"),
        include_str!("lua/quarantine_undecodable.lua"),
    )
});
static RENEW_SCRIPT: LazyLock<String> = LazyLock::new(|| {
    script(
        include_str!("lua/common.lua"),
        include_str!("lua/renew.lua"),
    )
});
static REAP_SCRIPT: LazyLock<String> =
    LazyLock::new(|| script(include_str!("lua/common.lua"), include_str!("lua/reap.lua")));

/// Who popped a batch: recorded with it, and picks its default lease.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Popper {
    /// `agent-msg hook`, delivering on stdout.
    Hook,
    /// `relay-watcher`, typing into the pane.
    Watcher,
}

impl Popper {
    pub(super) fn letter(self) -> char {
        match self {
            Self::Hook => 'h',
            Self::Watcher => 'w',
        }
    }

    /// How long this popper holds a batch by default.
    #[must_use]
    pub const fn lease(self) -> Duration {
        match self {
            Self::Hook => HOOK_LEASE,
            Self::Watcher => WATCHER_LEASE,
        }
    }
}

/// The clock a lease is measured on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Now {
    /// The Redis server's own clock (`TIME`): what every real caller uses.
    #[default]
    Server,
    /// This Unix time in milliseconds: how a test expires a lease without
    /// waiting for it.
    AtMs(i64),
}

impl Now {
    /// The script argument: empty for the server's clock.
    pub(super) fn arg(self) -> String {
        match self {
            Self::Server => String::new(),
            Self::AtMs(ms) => ms.to_string(),
        }
    }
}

/// How a pop claims what it takes: who is popping, for how long it may hold the
/// batch, and on which clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Claim {
    popper: Popper,
    lease: Duration,
    now: Now,
    scoped_codex_wake: bool,
}

impl Claim {
    /// `popper`'s own lease, on the server's clock.
    #[must_use]
    pub const fn new(popper: Popper) -> Self {
        Self {
            popper,
            lease: popper.lease(),
            now: Now::Server,
            scoped_codex_wake: false,
        }
    }

    /// This claim with another lease, clamped to [`MAX_LEASE`].
    #[must_use]
    pub fn with_lease(mut self, lease: Duration) -> Self {
        self.lease = lease.min(MAX_LEASE);
        self
    }

    /// This claim measured on another clock.
    #[must_use]
    pub const fn at(mut self, now: Now) -> Self {
        self.now = now;
        self
    }

    /// Accept only an entry carrying a scoped Codex wake fence. Use with the program's
    /// dedicated wake namespace, where other entries are invalid.
    #[must_use]
    #[implements("FR-078-AC-6")]
    pub const fn scoped_codex_wake(mut self) -> Self {
        self.scoped_codex_wake = true;
        self
    }

    /// How long the batch may stay unacknowledged.
    #[must_use]
    pub const fn lease(&self) -> Duration {
        self.lease
    }

    /// The popper as an in-flight row names it.
    pub(super) fn popper_letter(self) -> String {
        self.popper.letter().to_string()
    }
}

/// The id of one popped batch: what an acknowledgement names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BatchId(u64);

impl BatchId {
    /// The batch numbered `id`, as an acknowledgement or a test names one.
    #[must_use]
    pub const fn new(id: u64) -> Self {
        Self(id)
    }

    /// The number, for logs.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

impl fmt::Display for BatchId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// What one reap did to one lead.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Reaped {
    /// Entries returned to the front of the inbox.
    pub requeued: usize,
    /// Entries moved to the dead-letter list, their redeliveries spent.
    pub dead: usize,
    /// Entries whose redeliveries are spent and that could not be dead-lettered
    /// (the dead-letter key holds the wrong type): left in flight.
    pub stuck: usize,
    /// Entries evicted by legacy policy. M22 transition writers report zero here.
    pub evicted: usize,
}

/// What a sweep found ([`Relay::reap_and_inbox_lens`]).
#[derive(Debug)]
pub struct Sweep {
    /// What the reap did to each lead it was asked about, in that order.
    pub reaped: Vec<Result<Reaped>>,
    /// Each asked-about inbox's length after the reap, in the order given.
    pub lens: Vec<Result<usize>>,
}

/// One lead's in-flight and dead-letter entry counts, as found by
/// [`Relay::backlog`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeadBacklog {
    /// The lead's key suffix: a registered name, or one that no longer is.
    pub lead: String,
    /// Entries in flight.
    pub in_flight: usize,
    /// Dead letters.
    pub dead: usize,
    /// Whether one of its two keys holds a value of the wrong type, so the counts
    /// above cannot be trusted (shown as unreadable, not as zero).
    pub unreadable: bool,
}

/// Every lead with in-flight entries or dead letters, registered or not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Backlog {
    /// The leads, by name.
    pub leads: Vec<LeadBacklog>,
    /// Whether the scan stopped at [`BACKLOG_SCAN_BOUND`] keys and may have
    /// missed some.
    pub truncated: bool,
}

impl Relay {
    /// Clears legacy list expiries so M22 can report each original before purge.
    /// The bounded scan never removes a dead letter.
    ///
    /// # Errors
    /// Fails when Redis cannot read the keyspace or apply an expiry.
    #[implements("FR-040-AC-4")]
    pub fn retain_dead_letters(&mut self, cursor: u64) -> Result<u64> {
        let pattern = format!(
            "{}*",
            super::scan::glob_escape(&self.keys.dead_letter_stem())
        );
        let (next, keys): (u64, Vec<String>) = redis::cmd("SCAN")
            .arg(cursor)
            .arg("MATCH")
            .arg(pattern)
            .arg("COUNT")
            .arg(100)
            .query(&mut self.conn)?;
        if keys.is_empty() {
            return Ok(next);
        }
        let maintenance_keys = keys.clone();
        let body = script(
            include_str!("lua/common.lua"),
            "for _, key in ipairs(KEYS) do if redis.call('TYPE', key)['ok'] == 'list' then retain_dead_letters(key) end end return 1",
        );
        let mut cmd = redis::cmd("EVAL");
        cmd.arg(body).arg(keys.len());
        for key in keys {
            cmd.arg(key);
        }
        let _: i64 = cmd.query(&mut self.conn)?;
        let stem = self.keys.dead_letter_stem();
        for key in maintenance_keys {
            let Some(queue) = key.strip_prefix(&stem).and_then(|name| name.parse().ok()) else {
                continue;
            };
            self.maintain_m22_dead_letters(&queue)?;
        }
        Ok(next)
    }
    /// Removes and returns pending messages for `agent`, oldest first, keeping
    /// the running total of their *rendered* size at or under `max_bytes` —
    /// except the first message, which is always taken even if it alone exceeds
    /// the budget, so a caller is never stuck behind one oversized entry.
    /// Never takes more than `max_count`.
    ///
    /// What it takes is not gone: the same script records the batch as in
    /// flight under `claim`, and it stays there until [`Relay::ack`] names its
    /// [`BudgetPopResult::batch`], or [`Relay::requeue_batch`] puts it back, or
    /// its lease runs out (see the module docs). Before it pops, the script
    /// returns every due batch of `agent` to the front of the inbox, so those
    /// are what this pop takes first. A pop that would put more than
    /// [`MAX_INFLIGHT_BATCHES`] batches or [`MAX_INFLIGHT_BYTES`] bytes in
    /// flight takes nothing and sets [`BudgetPopResult::at_cap`].
    ///
    /// The budget exists to bound what an agent is shown, so the batch is
    /// counted the way it is printed: each message weighs at least
    /// `Message::rendered_len_max` (its signature with the longest sender
    /// label and the redelivery marker, its text with every line feed
    /// indented, and the byte that joins it to the next). The script cannot
    /// call Rust, so it computes a weight from the stored JSON that is never
    /// smaller: the JSON length, plus the fixed overhead the rendering can add
    /// over the smallest stored form, plus what the text grows by when rendered
    /// (`\n` is 2 bytes stored and 5 printed; `\r`, `\b`, `\f`, DEL, other C1
    /// and raw control bytes and U+061C are shorter than the 3-byte replacement
    /// they print as). Text this over-counts only makes a batch a little
    /// smaller. So a batch printed with [`crate::AddressBook::render_marked`]
    /// and joined by one newline per gap is at most `max_bytes` long, unless its
    /// first message alone is longer.
    ///
    /// One Lua script does the reap, the peek, the budget walk and the move, so
    /// it is a single atomic Redis command: concurrent consumers never see the
    /// same message twice, and nothing leaves the inbox that is not recorded in
    /// flight. A call that fails *before* Redis runs it changes nothing; one
    /// whose reply is lost or late (a read timeout) has already recorded the
    /// batch, which the lease returns. It is always exactly one round trip.
    ///
    /// [`BudgetPopResult::pending`] is how many messages remain in the inbox
    /// right after the pop, so a caller can tell the agent more is waiting.
    ///
    /// An undecodable entry is quarantined in the dead-letter list and reported
    /// in `rejected`; acknowledging the batch cannot erase its original bytes.
    ///
    /// # Errors
    ///
    /// [`Error::InflightUnreadable`] when the inbox, the in-flight list or the
    /// batch counter holds a value of the wrong type: nothing was changed.
    #[implements("FR-078-AC-3", "FR-078-AC-6", "FR-19430-AC-4")]
    pub fn pop_inbox_budget(
        &mut self,
        agent: &AgentName,
        max_count: NonZeroUsize,
        max_bytes: usize,
        claim: Claim,
    ) -> Result<BudgetPopResult> {
        let key = self.keys.inbox_key(agent);
        let lease_ms = u64::try_from(claim.lease.as_millis()).unwrap_or(u64::MAX);
        // `EVAL` with the body, never `EVALSHA`: `Script::invoke` falls back to
        // `SCRIPT LOAD` plus a second `EVALSHA` on a cold server, three
        // sequential replies where a hook's pop-safety window
        // (`agent-msg`'s `pop_window`) assumes one.
        let mut command = redis::cmd("EVAL");
        command
            .arg(POP_SCRIPT.as_str())
            .arg(4)
            .arg(&key)
            .arg(self.keys.inflight_key(agent))
            .arg(self.keys.dead_letter_key(agent))
            .arg(self.keys.inflight_seq_key())
            .arg(max_count.get())
            .arg(max_bytes)
            .arg(crate::message::WEIGHT_SLACK)
            .arg(claim.popper.letter().to_string())
            .arg(lease_ms)
            .arg(claim.now.arg())
            .arg(MAX_REDELIVERIES)
            .arg(DEAD_LETTER_CAP)
            .arg(MAX_INFLIGHT_BATCHES)
            .arg(MAX_INFLIGHT_BYTES)
            .arg(INFLIGHT_ROW_OVERHEAD)
            .arg(crate::message::FORWARDED_NOTICE_MAX)
            .arg(agent.as_str());
        if claim.scoped_codex_wake {
            command.arg("scoped_codex_wake");
        }
        command.arg(self.keys.route_attempt_batch_prefix());
        let (status, pending, id, raw, counts, stuck, evicted): PopReply = command
            .arg(self.keys.receipt_stream_key())
            .arg(self.keys.receipt_meta_key())
            .query(&mut self.conn)?;
        if status < 0 {
            return Err(Error::InflightUnreadable {
                lead: agent.clone(),
            });
        }
        let deferred = if id == 0 {
            Default::default()
        } else {
            self.prepare_handoff_delivery(agent, BatchId(id), claim.popper, &raw)?
        };
        let (raw, counts): (Vec<_>, Vec<_>) = if deferred.is_empty() {
            (raw, counts)
        } else {
            raw.into_iter()
                .zip(counts)
                .filter(|(entry, _)| {
                    !super::handoff::handoff_original(entry)
                        .is_some_and(|id| deferred.contains(&id))
                })
                .unzip()
        };
        let batch = (id != 0 && !raw.is_empty()).then_some(BatchId(id));
        let observation_claims = raw
            .iter()
            .filter_map(|entry| {
                let (_, metadata) = super::receipts::decode_delivery_entry(entry).ok()?;
                let metadata = metadata?;
                Some(crate::delivery::DeliveryClaim {
                    original_id: metadata.original,
                    attempt_id: metadata.attempt?,
                })
            })
            .collect();
        let (messages, redelivered, original_ids, rejected, undecodable) =
            decode_claimed(&key, raw, &counts);
        if let Some(batch) = batch
            && !undecodable.is_empty()
        {
            self.quarantine_undecodable(agent, batch, claim.popper, &undecodable)?;
        }
        if let Some(batch) = batch {
            self.observe_delivery_phase(
                batch,
                crate::delivery_observation::DeliveryPhase::Claimed,
                observation_claims,
            );
        }
        Ok(BudgetPopResult {
            messages,
            redelivered,
            original_ids,
            rejected,
            pending: pending.saturating_add(deferred.len()),
            batch,
            at_cap: status == 1,
            stuck,
            evicted,
        })
    }

    /// Acknowledges a delivery: deletes exactly the in-flight batch `batch` that `popper`
    /// popped (another consumer's batch under the same id is left alone).
    /// Returns whether it deleted anything: `false` for a batch already
    /// acknowledged, requeued or returned by its lease expiring, which an
    /// acknowledgement must not disturb (a stale acknowledgement never deletes a
    /// newer batch: ids are never reused).
    ///
    /// # Errors
    ///
    /// [`Error::InflightUnreadable`] when the in-flight key holds a value of
    /// the wrong type.
    pub fn ack(&mut self, agent: &AgentName, batch: BatchId, popper: Popper) -> Result<bool> {
        self.settle_batch(agent, batch, popper, None, &[])
    }

    /// Records successful transport delivery and acknowledges its matching batch in one request.
    /// The delivered receipt precedes the atomic acknowledged receipt and in-flight removal.
    /// A stale batch or mismatched popper returns `false` without recording either outcome.
    /// Repeated settlement creates no duplicate receipts, including after a lost reply.
    ///
    /// # Errors
    ///
    /// Wrong-type in-flight or receipt keys return [`Error::InflightUnreadable`] without
    /// mutation. An entry remains in flight until its receipt writes succeed.
    /// If some handoffs lost authority, the eligible rows are acknowledged and
    /// the retained handoffs produce an error.
    pub fn ack_delivered(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        popper: Popper,
        evidence: crate::receipts::DeliveryEvidence,
    ) -> Result<bool> {
        self.settle_batch(agent, batch, popper, Some(evidence), &[])
    }

    /// Atomically records route terminal states with the matching M18 delivered receipt and ack.
    pub fn ack_delivered_with_route_attempts(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        popper: Popper,
        evidence: crate::receipts::DeliveryEvidence,
        settlements: &[crate::route::RouteAttemptSettlement],
    ) -> Result<bool> {
        self.settle_batch(agent, batch, popper, Some(evidence), settlements)
    }

    fn settle_batch(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        popper: Popper,
        evidence: Option<crate::receipts::DeliveryEvidence>,
        settlements: &[crate::route::RouteAttemptSettlement],
    ) -> Result<bool> {
        if self.handoff_route(agent, batch, popper)? {
            if !settlements.is_empty() {
                return Err(Error::DeliveryPreparation(
                    "M19 route settlement cannot bypass the native handoff owner",
                ));
            }
            let removed = self.observe_handoff_delivery(agent, batch, popper, evidence, true)?;
            self.handoff_batches.remove(&batch);
            return Ok(removed > 0);
        }
        let route_values = self.route_settlement_values(batch, settlements)?;
        let mut command = redis::cmd("EVAL");
        command
            .arg(ACK_SCRIPT.as_str())
            .arg(2)
            .arg(self.keys.inflight_key(agent))
            .arg(self.keys.route_attempts_key())
            .arg(batch.0)
            .arg(popper.letter().to_string())
            .arg(evidence.map_or("", crate::receipts::DeliveryEvidence::code))
            .arg(route_values.len());
        for (field, expected, next) in &route_values {
            command.arg(field).arg(expected).arg(next);
        }
        command
            .arg(self.keys.receipt_stream_key())
            .arg(self.keys.receipt_meta_key());
        let removed: i64 = command.query(&mut self.conn)?;
        if removed < 0 {
            return Err(Error::InflightUnreadable {
                lead: agent.clone(),
            });
        }
        self.handoff_batches.remove(&batch);
        Ok(removed > 0)
    }

    /// Puts the in-flight batch `batch` back at the front of `agent`'s inbox in
    /// its original order, for a consumer that knows the delivery did not
    /// happen. Not a redelivery: the entries keep the counts they had. Returns
    /// how many entries moved: none for a batch that is no longer in flight.
    ///
    /// Also appends a wake entry (field `requeued`, no `msg`) to the message log
    /// in the same script, so a watcher blocked on the log looks at the inbox now
    /// instead of at its next sweep; [`Relay::log`] skips it.
    ///
    /// # Errors
    ///
    /// [`Error::InflightUnreadable`] when the in-flight list, the inbox or the
    /// log holds a value of the wrong type: nothing was changed.
    pub fn requeue_batch(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        popper: Popper,
    ) -> Result<usize> {
        self.requeue_batch_with_marker(agent, batch, popper, false)
    }

    /// Requeues the exact M18 claim while committing its M19 terminal transition in the same Lua turn.
    pub fn requeue_batch_with_route_attempts(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        popper: Popper,
        settlements: &[crate::route::RouteAttemptSettlement],
    ) -> Result<usize> {
        self.requeue_batch_with_marker_and_routes(agent, batch, popper, false, settlements)
    }

    /// Requeues a batch after its receiver disappeared, marking every entry as
    /// redelivered because transcript confirmation may have been unavailable.
    #[implements("FR-044-AC-22")]
    pub fn redeliver_batch(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        popper: Popper,
    ) -> Result<usize> {
        self.requeue_batch_with_marker(agent, batch, popper, true)
    }

    fn requeue_batch_with_marker(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        popper: Popper,
        redelivered: bool,
    ) -> Result<usize> {
        self.requeue_batch_with_marker_and_routes(agent, batch, popper, redelivered, &[])
    }

    fn requeue_batch_with_marker_and_routes(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        popper: Popper,
        redelivered: bool,
        settlements: &[crate::route::RouteAttemptSettlement],
    ) -> Result<usize> {
        let route_values = self.route_settlement_values(batch, settlements)?;
        let mut command = redis::cmd("EVAL");
        command
            .arg(REQUEUE_SCRIPT.as_str())
            .arg(4)
            .arg(self.keys.inflight_key(agent))
            .arg(self.keys.inbox_key(agent))
            .arg(self.keys.log_key())
            .arg(self.keys.route_attempts_key())
            .arg(batch.0)
            .arg(agent.as_str())
            .arg(LOG_CAP)
            .arg(popper.letter().to_string())
            .arg(if redelivered {
                "receiver_gone"
            } else {
                "definitely_not_sent"
            })
            .arg(route_values.len());
        for (field, expected, next) in &route_values {
            command.arg(field).arg(expected).arg(next);
        }
        command
            .arg(self.keys.receipt_stream_key())
            .arg(self.keys.receipt_meta_key());
        let moved: i64 = command.query(&mut self.conn)?;
        usize::try_from(moved).map_err(|_| Error::InflightUnreadable {
            lead: agent.clone(),
        })
    }

    /// Moves the in-flight batch `batch` (popped by `popper`; another consumer's batch
    /// under the same id is left alone) to `agent`'s dead-letter list, for a
    /// consumer that knows it will never be delivered (a receiver that denied it).
    /// The entries keep their text; the caller records why. Returns how many
    /// entries moved: none for a batch that is no longer in flight.
    ///
    /// # Errors
    ///
    /// [`Error::InflightUnreadable`] when the in-flight or dead-letter key holds a
    /// value of the wrong type: nothing was changed.
    pub fn dead_letter_batch(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        popper: Popper,
        reason: crate::receipts::DeadLetterReason,
    ) -> Result<usize> {
        self.dead_letter_batch_with_route_attempts(agent, batch, popper, reason, &[])
    }

    /// Dead-letters the exact M18 claim while committing its M19 terminal transition in one Lua turn.
    pub fn dead_letter_batch_with_route_attempts(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        popper: Popper,
        reason: crate::receipts::DeadLetterReason,
        settlements: &[crate::route::RouteAttemptSettlement],
    ) -> Result<usize> {
        let route_values = self.route_settlement_values(batch, settlements)?;
        let mut command = redis::cmd("EVAL");
        command
            .arg(DEAD_LETTER_SCRIPT.as_str())
            .arg(3)
            .arg(self.keys.inflight_key(agent))
            .arg(self.keys.dead_letter_key(agent))
            .arg(self.keys.route_attempts_key())
            .arg(batch.0)
            .arg(DEAD_LETTER_CAP)
            .arg(popper.letter().to_string())
            .arg(reason.code())
            .arg(route_values.len());
        for (field, expected, next) in &route_values {
            command.arg(field).arg(expected).arg(next);
        }
        command
            .arg(self.keys.receipt_stream_key())
            .arg(self.keys.receipt_meta_key());
        let moved: i64 = command.query(&mut self.conn)?;
        usize::try_from(moved).map_err(|_| Error::InflightUnreadable {
            lead: agent.clone(),
        })
    }

    /// Retain exact raw entries rejected by the message decoder. They are removed
    /// from this claim only after the dead-letter destination and receipt state commit.
    #[implements("FR-1581-M18-T04", "FR-1585-M22-T18")]
    fn quarantine_undecodable(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        popper: Popper,
        raw_entries: &[Vec<u8>],
    ) -> Result<usize> {
        let mut command = redis::cmd("EVAL");
        command
            .arg(QUARANTINE_UNDECODABLE_SCRIPT.as_str())
            .arg(4)
            .arg(self.keys.inflight_key(agent))
            .arg(self.keys.dead_letter_key(agent))
            .arg(self.keys.receipt_stream_key())
            .arg(self.keys.receipt_meta_key())
            .arg(batch.0)
            .arg(popper.letter().to_string())
            .arg(DEAD_LETTER_CAP)
            .arg(raw_entries.len());
        for entry in raw_entries {
            command.arg(entry);
        }
        let moved: i64 = command
            .arg(self.keys.receipt_stream_key())
            .arg(self.keys.receipt_meta_key())
            .query(&mut self.conn)?;
        let moved = usize::try_from(moved).map_err(|_| Error::InflightUnreadable {
            lead: agent.clone(),
        })?;
        if moved != raw_entries.len() {
            return Err(Error::DeliveryPreparation(
                "undecodable claim changed before raw quarantine completed",
            ));
        }
        Ok(moved)
    }

    /// Extends the lease of the in-flight batch `batch` (popped by `popper`; another
    /// consumer's batch under the same id is left alone) to `lease` from `now`
    /// (never shortening it, and at most [`MAX_LEASE`]), for a consumer that knows the
    /// batch is being held elsewhere (a receiver's approval prompt) and must not have
    /// it returned to the inbox or popped by another consumer meanwhile. Returns how
    /// many entries still match the batch, including entries whose deadline already
    /// covers the lease. Zero means the batch is no longer owned by this consumer,
    /// rather than merely that the requested extension was unnecessary.
    ///
    /// # Errors
    ///
    /// [`Error::InflightUnreadable`] when the in-flight key holds a value of the wrong
    /// type: nothing was changed.
    pub fn renew_batch(
        &mut self,
        agent: &AgentName,
        batch: BatchId,
        lease: Duration,
        now: Now,
        popper: Popper,
    ) -> Result<usize> {
        let moved: i64 = redis::cmd("EVAL")
            .arg(RENEW_SCRIPT.as_str())
            .arg(1)
            .arg(self.keys.inflight_key(agent))
            .arg(batch.0)
            .arg(now.arg())
            .arg(u64::try_from(lease.as_millis()).unwrap_or(u64::MAX))
            .arg(u64::try_from(MAX_LEASE.as_millis()).unwrap_or(u64::MAX))
            .arg(popper.letter().to_string())
            .arg(self.keys.receipt_stream_key())
            .arg(self.keys.receipt_meta_key())
            .query(&mut self.conn)?;
        usize::try_from(moved).map_err(|_| Error::InflightUnreadable {
            lead: agent.clone(),
        })
    }

    /// The reap for `agent` alone, on `now`'s clock.
    ///
    /// # Errors
    ///
    /// [`Error::InflightUnreadable`] when the inbox or the in-flight list holds
    /// a value of the wrong type: nothing was changed.
    pub fn reap_expired(&mut self, agent: &AgentName, now: Now) -> Result<Reaped> {
        let replies: Vec<ReapReply> = self.reap_cmd(&[agent], now).query(&mut self.conn)?;
        reaped_of(agent, replies.first().copied())
    }

    /// One `EVAL` that reaps every lead of `agents`, its three keys each.
    fn reap_cmd(&self, agents: &[&AgentName], now: Now) -> redis::Cmd {
        let mut cmd = redis::cmd("EVAL");
        cmd.arg(REAP_SCRIPT.as_str()).arg(agents.len() * 3);
        for agent in agents {
            cmd.arg(self.keys.inbox_key(agent))
                .arg(self.keys.inflight_key(agent))
                .arg(self.keys.dead_letter_key(agent));
        }
        cmd.arg(now.arg())
            .arg(MAX_REDELIVERIES)
            .arg(DEAD_LETTER_CAP)
            .arg(self.keys.route_attempt_batch_prefix())
            .arg(self.keys.receipt_stream_key())
            .arg(self.keys.receipt_meta_key());
        cmd
    }

    /// One request that reaps every lead in `reap` and then reads the length of
    /// every inbox in `lens`: the watcher's sweep pays one round trip for both,
    /// and the lengths already include what the reap returned. A lead whose keys
    /// hold a value of the wrong type is that entry's [`Error::InflightUnreadable`]
    /// (nothing of it was changed); only a failure of the connection itself fails
    /// the call.
    pub fn reap_and_inbox_lens(
        &mut self,
        reap: &[&AgentName],
        lens: &[&AgentName],
        now: Now,
    ) -> Result<Sweep> {
        let mut pipe = redis::pipe();
        pipe.ignore_errors();
        if !reap.is_empty() {
            pipe.add_command(self.reap_cmd(reap, now));
        }
        for agent in lens {
            pipe.cmd("LLEN").arg(self.keys.inbox_key(agent));
        }
        if reap.is_empty() && lens.is_empty() {
            return Ok(Sweep {
                reaped: Vec::new(),
                lens: Vec::new(),
            });
        }
        let mut values: Vec<redis::RedisResult<Value>> = pipe.query(&mut self.conn)?;
        let lens_values = values.split_off(usize::from(!reap.is_empty()));
        let reaped = match values.pop() {
            None => Vec::new(),
            Some(reply) => match convert::<Vec<ReapReply>>(reply) {
                Ok(replies) => reap
                    .iter()
                    .zip(replies.into_iter().map(Some).chain(std::iter::repeat(None)))
                    .map(|(agent, reply)| reaped_of(agent, reply))
                    .collect(),
                // The whole script failed (not one lead): the first lead reports
                // why, and the rest that they could not be read.
                Err(e) => {
                    let mut first = Some(e);
                    reap.iter()
                        .map(|agent| {
                            first.take().map_or_else(
                                || {
                                    Err(Error::InflightUnreadable {
                                        lead: (*agent).clone(),
                                    })
                                },
                                Err,
                            )
                        })
                        .collect()
                }
            },
        };
        Ok(Sweep {
            reaped,
            lens: lens_values.into_iter().map(convert).collect(),
        })
    }

    /// The most recent `max` dead letters of `agent`, oldest first, without
    /// removing them. An entry that does not decode is reported in `rejected`.
    pub fn dead_letters(&mut self, agent: &AgentName, max: NonZeroUsize) -> Result<PopResult> {
        let key = self.keys.dead_letter_key(agent);
        let stop = i64::try_from(max.get()).unwrap_or(i64::MAX);
        let raw: Vec<Vec<u8>> = redis::cmd("LRANGE")
            .arg(&key)
            .arg(-stop)
            .arg(-1)
            .query(&mut self.conn)?;
        let (messages, rejected) = decode_entries(&key, raw);
        Ok(PopResult { messages, rejected })
    }

    /// How many entries (not batches) are in flight for `agent`.
    pub fn inflight_len(&mut self, agent: &AgentName) -> Result<usize> {
        let len: usize = redis::cmd("LLEN")
            .arg(self.keys.inflight_key(agent))
            .query(&mut self.conn)?;
        Ok(len)
    }

    /// Every lead with in-flight entries or dead letters, found by scanning the
    /// keys, so that a lead that was pruned or renamed while it had a batch in
    /// flight is listed too. The scan looks at no more than
    /// [`BACKLOG_SCAN_BOUND`] keys per kind; past that the answer is marked
    /// [`Backlog::truncated`].
    pub fn backlog(&mut self) -> Result<Backlog> {
        let mut found: BTreeMap<String, (usize, usize, bool)> = BTreeMap::new();
        let mut truncated = false;
        for dead in [false, true] {
            let head = if dead {
                self.keys.dead_letter_stem()
            } else {
                self.keys.inflight_stem()
            };
            let scanned = self.scan_prefixed(&head, BACKLOG_SCAN_BOUND)?;
            truncated |= scanned.cut.is_some();
            let keys = scanned.keys;
            let mut pipe = redis::pipe();
            pipe.ignore_errors();
            for key in &keys {
                pipe.cmd("LLEN").arg(key);
            }
            let lens: Vec<redis::RedisResult<usize>> = if keys.is_empty() {
                Vec::new()
            } else {
                pipe.query(&mut self.conn)?
            };
            for (key, len) in keys.iter().zip(lens) {
                let Some(lead) = key.strip_prefix(&head) else {
                    continue;
                };
                let entry = found.entry(lead.to_owned()).or_default();
                let Ok(len) = len else {
                    entry.2 = true;
                    continue;
                };
                if dead {
                    entry.1 = len;
                } else {
                    entry.0 = len;
                }
            }
        }
        Ok(Backlog {
            leads: found
                .into_iter()
                .filter(|(_, (in_flight, dead, unreadable))| in_flight + dead > 0 || *unreadable)
                .map(|(lead, (in_flight, dead, unreadable))| LeadBacklog {
                    lead,
                    in_flight,
                    dead,
                    unreadable,
                })
                .collect(),
            truncated,
        })
    }
}

/// The pop script's reply: status, pending, batch id, entries, redelivery
/// counts, stuck rows, evicted dead letters.
type PopReply = (i64, usize, u64, Vec<Vec<u8>>, Vec<u32>, usize, usize);

/// One lead's reply of the reap script: requeued (`-1` for an unreadable lead),
/// dead-lettered, stuck, evicted.
type ReapReply = (i64, usize, usize, usize);

/// [`decode_entries`] for a claimed batch, keeping each decoded message's
/// redelivery flag aligned with it.
#[implements("FR-19430-AC-4")]
fn decode_claimed(
    key: &str,
    raw: Vec<Vec<u8>>,
    counts: &[u32],
) -> (
    Vec<crate::Message>,
    Vec<bool>,
    Vec<Option<String>>,
    Vec<Error>,
    Vec<Vec<u8>>,
) {
    let mut messages = Vec::new();
    let mut redelivered = Vec::new();
    let mut original_ids = Vec::new();
    let mut rejected = Vec::new();
    let mut undecodable = Vec::new();
    for (entry, count) in raw.into_iter().zip(counts) {
        match super::receipts::decode_message_with_original(&entry) {
            Ok((message, original_id)) => {
                messages.push(message);
                redelivered.push(*count > 0);
                original_ids.push(original_id);
            }
            Err(source) => {
                rejected.push(Error::Decode {
                    key: key.to_owned(),
                    source,
                });
                undecodable.push(entry);
            }
        }
    }
    (messages, redelivered, original_ids, rejected, undecodable)
}

/// One lead's reply of the reap script, as this crate's answer.
fn reaped_of(agent: &AgentName, reply: Option<ReapReply>) -> Result<Reaped> {
    reply
        .and_then(|(requeued, dead, stuck, evicted)| {
            Some(Reaped {
                requeued: usize::try_from(requeued).ok()?,
                dead,
                stuck,
                evicted,
            })
        })
        .ok_or_else(|| Error::InflightUnreadable {
            lead: agent.clone(),
        })
}

/// One entry of a pipelined reply, decoded, its failure as this crate's error.
fn convert<T: redis::FromRedisValue>(value: redis::RedisResult<Value>) -> Result<T> {
    redis::from_redis_value(value?).map_err(|e| Error::Redis(redis::RedisError::from(e)))
}
