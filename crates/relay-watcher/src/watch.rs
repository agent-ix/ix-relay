//! One lead, one tick: decide whether to type its queued messages in.
//!
//! Kept separate from `main`'s Redis-polling loop so [`try_deliver`] can be
//! unit-tested against a fake [`Herdr`] with no live herdr session or Redis.

use std::cell::RefCell;

use ix_trace_rs::implements;
#[cfg(test)]
use relay_core::OpenShellRecipient;
use relay_core::{BatchId, Message, PaneId, SessionId};

use crate::{
    deliver::{BatchTarget, DeliverError, Deliverer, PreparedDelivery, Route},
    episodes::{EpisodeKind, Notice},
    herdr::{AgentStatus, Herdr, ProcessError},
};

/// A batch popped off a lead's inbox and rendered for `herdr agent prompt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoppedBatch {
    /// The in-flight batch these messages are recorded under: what the
    /// acknowledgement or the requeue names.
    pub batch: BatchId,
    /// The messages that make up this batch, oldest first.
    pub messages: Vec<Message>,
    /// `messages`, rendered and joined, ready to hand to `herdr agent prompt`.
    pub rendered: String,
    /// The distinct sender addresses of `messages`, joined with `, `, as they
    /// read in `rendered`.
    pub senders: String,
}

/// What popping a lead's inbox produced, for [`try_deliver`].
#[derive(Debug)]
pub enum PopOutcome {
    /// Something to deliver.
    Popped(PoppedBatch),
    /// The inbox was already empty — another consumer (the lead's own hook)
    /// got there first.
    Empty,
    /// Nothing was popped because the lead has as much in flight as one more pop
    /// may add to: the mail is waiting for a lease to free room.
    AtCap,
    /// The pop itself failed (a Redis error), distinct from `Empty` so it is
    /// never logged as "emptied by its hook" (AGE-2013's PR review, finding 8).
    Failed(String),
}

/// The inbox operations `try_deliver` needs around one lead's popped batch:
/// pop it, acknowledge it once delivered, and put it back if delivery turns out
/// to have failed. A trait
/// (rather than two separate closures) so both can share one mutable borrow
/// of the caller's `Relay` — two `FnMut`/`FnOnce` closures both capturing
/// `&mut Relay` can't coexist, since the borrow checker can't see that
/// `try_deliver` only ever calls one of them.
pub trait Inbox {
    /// Persist E135's route, exact current recipient binding and claim identity.
    fn prepare_route_attempt(
        &mut self,
        _batch: relay_core::BatchId,
        _claim: &relay_core::delivery::DeliveryClaim,
        _route: relay_core::route::RouteId,
        _delegate: Option<relay_core::route::RouteId>,
    ) -> Result<(), DeliverError> {
        Ok(())
    }
    /// Persist the adapter's possible-submission boundary for one exact attempt.
    fn submitting_route_attempt(
        &mut self,
        _claim: &relay_core::delivery::DeliveryClaim,
    ) -> Result<(), DeliverError> {
        Ok(())
    }
    /// Persist the adapter result while preserving the original M18/M20 writer.
    fn settle_route_attempt(
        &mut self,
        _claim: &relay_core::delivery::DeliveryClaim,
        _state: relay_core::route::RouteAttemptState,
    ) -> Result<(), DeliverError> {
        Ok(())
    }
    /// Recheck a persisted recovery fence and exact claim before an R15 submit.
    fn validate_recovery(
        &mut self,
        _claims: &[relay_core::delivery::DeliveryClaim],
    ) -> Result<bool, DeliverError> {
        Ok(false)
    }
    /// Fence the original prepared messages before any native Fleet submission.
    fn reserve_fleet(
        &mut self,
        _batch: BatchId,
        _session: &SessionId,
        _claims: &[relay_core::delivery::DeliveryClaim],
        _submission: &relay_core::receipts::CodexSubmission,
    ) -> Result<(), DeliverError> {
        Err(DeliverError::NotSent(
            "Fleet reservation is unavailable".into(),
        ))
    }
    /// Render using the address evidence of the actual consumer.
    fn render_prepared(&self, snapshot: &relay_core::delivery::DeliverySnapshot) -> String {
        snapshot.render(&relay_core::AddressBook::default())
    }
    /// Final authority check; a pure test inbox may retain its existing snapshot.
    fn prepare(
        &mut self,
        _batch: &PoppedBatch,
    ) -> Result<Option<relay_core::delivery::DeliverySnapshot>, DeliverError> {
        Ok(None)
    }
    /// Pops the batch to deliver. Called at most once, only after both
    /// readiness checks pass.
    fn pop(&mut self) -> PopOutcome;
    /// Whether the lane's current assignment order waits in the inbox.
    fn order_waiting(&mut self) -> bool {
        false
    }
    /// Takes the lane's current assignment order alone, when its sender may give it.
    fn pop_order(&mut self) -> OrderPop {
        OrderPop::Absent
    }
    /// Acknowledges `batch`: the transport reported success, so its in-flight
    /// record is dropped. Never called for a failed or ambiguous delivery, whose
    /// batch stays in flight and is redelivered when its lease expires.
    fn ack(
        &mut self,
        batch: &PoppedBatch,
        _evidence: relay_core::receipts::DeliveryEvidence,
    ) -> bool;
    /// Commits M19 terminal rows with the M18 acknowledgement in one store operation.
    fn ack_with_route_settlements(
        &mut self,
        batch: &PoppedBatch,
        evidence: relay_core::receipts::DeliveryEvidence,
        _settlements: &[relay_core::route::RouteAttemptSettlement],
    ) -> bool {
        self.ack(batch, evidence)
    }
    /// Puts `batch` back at the front of the inbox. Called only when the
    /// transport is certain no input was sent for it.
    fn requeue(&mut self, batch: &PoppedBatch);
    /// Commits M19 terminal rows with the M18 requeue in one store operation.
    fn requeue_with_route_settlements(
        &mut self,
        batch: &PoppedBatch,
        _settlements: &[relay_core::route::RouteAttemptSettlement],
    ) {
        self.requeue(batch)
    }
    /// Moves `batch` to the lead's dead letters. Called only when the transport
    /// knows it will never be delivered (the receiver's user denied it).
    fn dead_letter(&mut self, batch: &PoppedBatch, reason: relay_core::receipts::DeadLetterReason);
    /// Commits M19 terminal rows with the M18 dead-letter move in one store operation.
    fn dead_letter_with_route_settlements(
        &mut self,
        batch: &PoppedBatch,
        reason: relay_core::receipts::DeadLetterReason,
        _settlements: &[relay_core::route::RouteAttemptSettlement],
    ) {
        self.dead_letter(batch, reason)
    }
    /// Sends a completed native turn's final answer to the original senders.
    /// The correlation includes both the popped batch and the exact Codex thread.
    #[cfg(test)]
    fn reply(&mut self, _batch: &PoppedBatch, _thread_id: &str, _text: &str) -> bool {
        false
    }
}

/// What [`Inbox::pop_order`] found.
#[derive(Debug)]
pub enum OrderPop {
    /// No current order waits.
    Absent,
    /// One waits, and may not enter a running turn: why.
    Refused(String),
    /// The inbox could not be read, or the order could not be taken.
    Failed(String),
    /// The order, in flight as a batch of its own.
    Popped(PoppedBatch),
}

/// What happened trying to deliver to one lead this tick.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Preparation failed before any send; settlement is unknown or the lease retains mail.
    PreparationFailed {
        /// Concrete failure; never a fabricated requeue/delivery/ack result.
        why: String,
    },
    /// Every entry was explicitly suppressed or retained without any transport send.
    Withheld {
        /// Proven replacements removed with removal-only evidence.
        suppressed: usize,
        /// Uncertain-recipient instructions retained.
        retained: usize,
    },
    /// Typed `messages` messages into the pane.
    Delivered {
        /// How many messages were in the batch.
        messages: usize,
    },
    /// The lead is mid-turn. Its own `PostToolUse`/`Stop` hook will deliver.
    SkippedWorking,
    /// herdr could not classify the lead's status confidently. Distinct from
    /// `SkippedWorking` only for logging (AGE-2013's PR review, finding 9):
    /// both wait for the lead's own hook.
    SkippedUnknown,
    /// The pane's occupant doesn't match who we registered (different herdr
    /// session id, or either side is missing one): typing in would go to the
    /// wrong agent, so this is skipped (AGE-2013's PR review, finding 4).
    /// Logged once per episode; see [`Outcome::episode`].
    StaleRegistration,
    /// The lead is waiting on an approval or question dialog and the operator has
    /// been told (this tick or an earlier one of the same stretch).
    SkippedBlocked,
    /// The lead is blocked, an earlier notification failed, and the retry is
    /// not due yet: herdr was not called.
    NotifyPending,
    /// herdr's own notification call failed while the lead was blocked.
    NotifyFailed(ProcessError),
    /// The lead's Claude Code holds the batch behind an approval prompt
    /// (FR-044). It stays in flight; `notified` says whether the operator was told this
    /// tick (they are told once per episode).
    SocketHeld {
        /// Why it is held.
        why: String,
        /// Whether a notification was shown this tick.
        notified: bool,
    },
    /// A transport holds mail for this lead and asked for none to be popped: the
    /// mail waits in the inbox. Part of the held episode, so it is logged once.
    SocketHeldQuiet,
    /// The lead has, or may have, an inbox socket that cannot take mail now (FR-044):
    /// nothing is popped and nothing is typed.
    SocketWaiting {
        /// Why it waits.
        why: String,
    },
    /// The lead's Codex thread cannot read new mail next: nothing is popped.
    CodexWaiting {
        /// Why it waits.
        why: String,
    },
    /// The lead is on the terminal route and nothing may be typed: herdr's output is in
    /// a shape ix-relay cannot read (FR-036). Nothing is popped.
    TerminalBlocked,
    /// The socket certainly did not take the batch: it was put back, to be posted
    /// again. It is never typed.
    SocketNotSent {
        /// How many messages were put back.
        requeued: usize,
        /// Why it was not sent.
        why: String,
    },
    /// The socket took the batch and consumption is not confirmed yet: it stays in
    /// flight with its lease renewed.
    SocketPending(String),
    /// A socket post whose outcome is uncertain: it stays with the socket, never typed.
    SocketAmbiguous {
        /// Why the delivery might have failed.
        error: DeliverError,
        /// Whether `herdr notification show` succeeded.
        notified: bool,
    },
    /// The transport chose not to try the batch now: it was put back at the front
    /// of the inbox unmarked.
    SocketDeferred {
        /// How many messages were put back.
        requeued: usize,
        /// Why it was not tried.
        why: String,
    },
    /// The transport did not post the batch because its time on sockets this tick is spent:
    /// it was put back unmarked. Says nothing about the lead: no episode, no notification.
    SocketPostponed {
        /// How many messages were put back.
        requeued: usize,
    },
    /// The receiver's user denied the message within the wait: the batch was
    /// dead-lettered.
    SocketDenied {
        /// How many messages were dead-lettered.
        dead: usize,
    },
    /// The lead started a new turn between the readiness check and the
    /// prompt (its `state_change_seq` moved). Its own hook will deliver.
    SkippedSeqChanged,
    /// Another consumer (the lead's own hook) emptied the inbox between our
    /// `inbox_len` check and the pop.
    RaceEmptied,
    /// The lead already has too much in flight for another pop (unacknowledged
    /// batches of its own hook or of this watcher): its mail waits for a lease to
    /// expire. An episode: logged once when it starts and once when it ends.
    InflightFull,
    /// Popping the inbox itself failed (a Redis error). The messages, if
    /// any, are still in the inbox — nothing was lost.
    PopFailed(String),
    /// The registered pane has no agent (exited, replaced, or never one there).
    NoAgent,
    /// `herdr agent get` failed.
    GetFailed(ProcessError),
    /// The transport failed in a way it is certain sent no input (for herdr:
    /// `agent_blocked`, `agent_not_found`, or the binary never ran at all).
    /// The popped batch was requeued at the front of the inbox, so it will be
    /// retried.
    PromptRejected {
        /// How many messages were requeued.
        requeued: usize,
        /// Why the delivery was rejected.
        error: DeliverError,
    },
    /// The transport failed in a way that does *not* guarantee no input was
    /// sent (a timeout, an unrecognized error, a bare nonzero exit). The batch
    /// is neither acknowledged nor requeued — either could lose or double-type
    /// it — so it stays in flight and returns to the inbox, marked as a
    /// redelivery, when its lease expires. `notified` says whether the "check on
    /// this lead" notification to the operator went through.
    PromptAmbiguous {
        /// Why the delivery might have failed.
        error: DeliverError,
        /// Whether `herdr notification show` succeeded.
        notified: bool,
    },
}

impl Outcome {
    /// The episode this outcome belongs to, if it is a condition that persists
    /// across ticks and so is logged once per stretch rather than every tick.
    /// Outcomes that are events (a delivery, a lead mid-turn, a race) are not.
    #[must_use]
    pub fn episode(&self) -> Option<EpisodeKind> {
        match self {
            Self::Withheld { .. } | Self::PreparationFailed { .. } => None,
            Self::SkippedBlocked => Some(EpisodeKind::Blocked),
            Self::StaleRegistration => Some(EpisodeKind::Stale),
            Self::NoAgent => Some(EpisodeKind::NoAgent),
            Self::GetFailed(_) => Some(EpisodeKind::GetFailed),
            Self::NotifyFailed(_) | Self::NotifyPending => Some(EpisodeKind::NotifyFailed),
            Self::SocketHeld { .. } | Self::SocketHeldQuiet | Self::SocketDenied { .. } => {
                Some(EpisodeKind::SocketHeld)
            }
            Self::SocketWaiting { .. }
            | Self::CodexWaiting { .. }
            | Self::SocketNotSent { .. }
            | Self::SocketDeferred { .. } => Some(EpisodeKind::SocketWaiting),
            Self::InflightFull => Some(EpisodeKind::InflightFull),
            Self::TerminalBlocked => Some(EpisodeKind::HerdrShape),
            Self::SocketPostponed { .. }
            | Self::SocketPending(_)
            | Self::SocketAmbiguous { .. }
            | Self::Delivered { .. }
            | Self::SkippedWorking
            | Self::SkippedUnknown
            | Self::SkippedSeqChanged
            | Self::RaceEmptied
            | Self::PopFailed(_)
            | Self::PromptRejected { .. }
            | Self::PromptAmbiguous { .. } => None,
        }
    }

    /// One line describing the outcome, for the per-delivery stderr log.
    pub fn log_line(&self, lead: &str, pane: &PaneId) -> String {
        match self {
            Self::PreparationFailed { why } => format!(
                "{lead}: final preparation failed before transport: {why}; retained state/settlement must be reconciled, nothing sent"
            ),
            Self::Withheld {
                suppressed,
                retained,
            } => format!(
                "{lead}: suppressed {suppressed} superseded assignment(s); retained {retained} pending entry(s); nothing sent"
            ),
            Self::Delivered { messages } => {
                format!("delivered {messages} message(s) to {lead} ({pane})")
            }
            Self::SkippedWorking => format!("{lead} ({pane}) is working; left for its hook"),
            Self::SkippedUnknown => {
                format!("{lead} ({pane}) has unknown status; left for its hook")
            }
            Self::StaleRegistration => {
                format!("{lead}'s registration for {pane} is stale (session id mismatch); skipped")
            }
            Self::SkippedBlocked => format!("{lead} ({pane}) is blocked; the operator notified"),
            Self::NotifyPending => {
                format!("{lead} ({pane}) is blocked; notification retry not due")
            }
            Self::NotifyFailed(e) => {
                format!("{lead} ({pane}) is blocked; notification failed: {e}")
            }
            Self::SocketPostponed { requeued } => format!(
                "{lead} ({pane}): the socket's time this tick is spent; put {requeued} message(s) \
                 back unmarked for the next tick"
            ),
            Self::SocketDenied { dead } => format!(
                "{lead} ({pane}): the receiver's user denied the message; dead-lettered {dead} message(s)"
            ),
            Self::SocketHeldQuiet => format!(
                "{lead} ({pane}): a batch sent earlier is not settled yet; mail waits in the inbox"
            ),
            Self::SocketWaiting { why } => format!(
                "{lead} ({pane}): mail waits for the inbox socket ({why}); nothing popped, \
                 nothing typed"
            ),
            Self::CodexWaiting { why } => {
                format!("{lead} ({pane}): mail waits in the inbox: {why}")
            }
            Self::SocketNotSent { requeued, why } => format!(
                "{lead} ({pane}): the inbox socket did not take the batch ({why}); put \
                 {requeued} message(s) back to post again; nothing typed"
            ),
            Self::TerminalBlocked => format!(
                "{lead} ({pane}): herdr's output is in a shape ix-relay cannot read; nothing \
                 popped, nothing typed, its mail waits"
            ),
            Self::SocketPending(why) => format!("{lead} ({pane}): {why}"),
            Self::SocketAmbiguous { error, notified } => format!(
                "{lead} ({pane}): socket delivery may have failed ({error}); left in flight with \
                 the socket, nothing typed; the operator {}",
                if *notified {
                    "notified"
                } else {
                    "notification also failed"
                }
            ),
            Self::SocketDeferred { requeued, why } => {
                format!("{lead} ({pane}): {why}; put {requeued} message(s) back unmarked")
            }
            Self::SocketHeld { why, notified } => format!(
                "{lead} ({pane}): Claude Code holds relay mail for approval ({why}); left in \
                 flight; the operator {}",
                if *notified {
                    "notified"
                } else {
                    "already told (or the notification failed)"
                }
            ),
            Self::SkippedSeqChanged => {
                format!("{lead} ({pane}) started a turn just before prompting; left for its hook")
            }
            Self::RaceEmptied => format!("{lead} ({pane}) inbox was emptied by its hook first"),
            Self::InflightFull => {
                format!(
                    "{lead}: in-flight cap reached; its mail waits until a lease expires or a batch is acknowledged"
                )
            }
            Self::PopFailed(e) => format!("{lead}: failed to pop inbox: {e}"),
            Self::NoAgent => format!("{lead}'s pane {pane} has no agent; skipped"),
            Self::GetFailed(e) => format!("{lead} ({pane}): herdr agent get failed: {e}"),
            Self::PromptRejected { requeued, error } => format!(
                "{lead} ({pane}): herdr agent prompt rejected ({error}); requeued {requeued} message(s)"
            ),
            Self::PromptAmbiguous { error, notified } => format!(
                "{lead} ({pane}): delivery may have failed ({error}); left in flight, redelivered when its lease expires; the operator {}",
                if *notified {
                    "notified"
                } else {
                    "notification also failed"
                }
            ),
        }
    }
}

/// Whether a pane's occupant matches who we think is registered there.
/// `false` (stale) whenever either side is missing an id — an unknown
/// occupant is never safe to type into.
pub(crate) fn session_matches(registered: Option<&SessionId>, live: Option<&SessionId>) -> bool {
    matches!((registered, live), (Some(r), Some(l)) if r == l)
}

/// Tries to deliver to one lead whose inbox is known non-empty (the caller
/// checks `Relay::inbox_len` before calling this, so an idle lead with
/// nothing queued never costs a `herdr agent get`).
///
/// The transport is asked for the lead's [`Route`] first, and nothing is popped
/// for a lead on neither.
///
/// - [`Route::Socket`]: posted to the session's inbox socket whatever its pane is
///   doing, with no pane read, and never typed.
/// - [`Route::Codex`]: submitted to the daemon queue once the thread can read it next
///   ([`Readiness`](crate::deliver::Readiness)); until then nothing is popped but an
///   assignment order for the running turn (the `order` module). A failure retains mail.
/// - [`Route::Terminal`]: nothing while `terminal_blocked` (herdr's output cannot be
///   read, FR-036); otherwise typed, in this order: get, check the session id and
///   readiness (including native mid-turn input support), recheck state and
///   `state_change_seq`, only then `pop`, only then `prompt`, so
///   a lead that starts a turn (or gets replaced) between the check and the prompt
///   never gets typed into.
///
/// `inbox` performs the actual pop (a Redis call in production), the
/// acknowledgement when the [`Deliverer`] reports success, and, if it is certain
/// nothing was delivered ([`DeliverError::NotSent`]), the requeue. An ambiguous
/// failure does neither: the batch stays in flight (FR-020).
#[derive(Debug, Clone, Copy)]
pub struct DeliveryContext<'a> {
    /// Registered recipient name.
    pub lead: &'a str,
    /// Registered harness kind.
    pub kind: &'a str,
    /// Registered pane, used only when terminal delivery is selected.
    pub pane: &'a PaneId,
    /// Session identity from the same registration.
    pub registered_session_id: Option<&'a SessionId>,
    /// Verified Codex home from the same registration, when it names one.
    pub registered_codex_home: Option<&'a std::path::Path>,
}

#[implements(
    "FR-014-AC-1",
    "FR-014-AC-5",
    "FR-075-AC-4",
    "FR-081-AC-4",
    "FR-081-AC-5"
)]
pub fn try_deliver<H: Herdr + Deliverer>(
    herdr: &H,
    context: DeliveryContext<'_>,
    notice: Notice,
    terminal_blocked: bool,
    inbox: &mut impl Inbox,
) -> Outcome {
    let DeliveryContext {
        lead,
        kind,
        pane,
        registered_session_id,
        registered_codex_home,
    } = context;
    if herdr.holds(lead, registered_session_id) {
        return Outcome::SocketHeldQuiet;
    }
    let mut home = LaneHome::default();
    let availability = herdr.route(lead, kind, registered_session_id);
    let mut codex_app_server_reachable = false;
    let mut pane_ready = false;
    let via = match availability {
        Route::Wait(why) => return Outcome::SocketWaiting { why },
        Route::Socket => Via::Socket,
        Route::Codex => {
            match lane_codex_home(herdr, pane, registered_session_id, registered_codex_home) {
                Ok(known) => home = known,
                Err(why) => return Outcome::CodexWaiting { why },
            }
            let lane = (registered_session_id, &home);
            if let Some(held) = order::before_hand_over(
                herdr,
                lead,
                kind,
                pane,
                lane,
                inbox,
                &mut codex_app_server_reachable,
            ) {
                return held;
            }
            Via::Codex
        }
        Route::Terminal => {
            if terminal_blocked {
                return Outcome::TerminalBlocked;
            }
            if let Some(skip) = pane_not_ready(
                herdr,
                lead,
                pane,
                registered_session_id,
                notice,
                herdr.accepts_midturn_input(kind),
            ) {
                return skip;
            }
            pane_ready = true;
            Via::Terminal
        }
    };
    let batch = match inbox.pop() {
        PopOutcome::Empty => return Outcome::RaceEmptied,
        PopOutcome::AtCap => return Outcome::InflightFull,
        PopOutcome::Failed(e) => return Outcome::PopFailed(e),
        PopOutcome::Popped(batch) => batch,
    };
    let target = BatchTarget {
        lead,
        kind,
        session: registered_session_id,
        batch: batch.batch,
        senders: &batch.senders,
    };
    let mut prepared = None;
    let mut preparation_failed = None;
    let mut route_attempts = Vec::new();
    let inbox = RefCell::new(inbox);
    let mut reserve = |claims: &[relay_core::delivery::DeliveryClaim],
                       submission: &relay_core::receipts::CodexSubmission| {
        let session = registered_session_id
            .ok_or_else(|| DeliverError::NotSent("Fleet native session is unavailable".into()))?;
        inbox
            .borrow_mut()
            .reserve_fleet(batch.batch, session, claims, submission)
    };
    let mut prepare = || {
        let mut inbox_guard = inbox.borrow_mut();
        let snapshot = match inbox_guard.prepare(&batch) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                preparation_failed = Some(error.to_string());
                return Err(error);
            }
        };
        let Some(snapshot_ref) = snapshot.as_ref() else {
            return Err(DeliverError::Deferred(
                "delivery authority is unavailable before the route decision".into(),
            ));
        };
        if snapshot_ref.messages.is_empty() {
            prepared = snapshot;
            return Ok(None);
        }
        drop(inbox_guard);
        let messages = &snapshot_ref.messages;
        let recovery_orders = &snapshot_ref.recovery_orders;
        if recovery_orders.len() != messages.len() {
            return Err(DeliverError::Deferred(
                "prepared recovery fence rows do not align with surviving messages".into(),
            ));
        }
        if snapshot_ref.states.len() != messages.len() {
            return Err(DeliverError::Deferred(
                "prepared authority rows do not align with surviving messages".into(),
            ));
        }
        let recovery_claims = recovery_orders
            .iter()
            .enumerate()
            .filter_map(|(index, is_recovery)| {
                is_recovery
                    .then(|| {
                        snapshot_ref
                            .claims
                            .get(index)
                            .and_then(Option::as_ref)
                            .cloned()
                    })
                    .flatten()
            })
            .collect::<Vec<_>>();
        if recovery_claims.len()
            != recovery_orders
                .iter()
                .filter(|is_recovery| **is_recovery)
                .count()
        {
            return Err(DeliverError::NotSent(
                "recovery route lacks an exact original and claim identity".into(),
            ));
        }
        if !recovery_claims.is_empty() {
            let claims = recovery_claims;
            if !inbox.borrow_mut().validate_recovery(&claims)? {
                return Err(DeliverError::Deferred(
                    "recovery fence or current M14 binding changed before submit".into(),
                ));
            }
        }
        let recipient = if kind.eq_ignore_ascii_case(relay_core::OPENSHELL_KIND) {
            relay_core::route::RecipientRouteKind::OpenShell
        } else if kind.eq_ignore_ascii_case("opencode") {
            relay_core::route::RecipientRouteKind::OpenCode
        } else {
            relay_core::route::RecipientRouteKind::Other
        };
        let harness = if kind.eq_ignore_ascii_case("claude") {
            relay_core::route::HarnessRouteKind::Claude
        } else if kind.eq_ignore_ascii_case("codex") {
            relay_core::route::HarnessRouteKind::Codex
        } else {
            relay_core::route::HarnessRouteKind::Other
        };
        let mut recovery_codex_delegate = false;
        for (index, message) in messages.iter().enumerate() {
            let route_message = if recovery_orders[index] {
                relay_core::route::MessageRouteKind::RecoveryOrder
            } else if message.event_kind() == relay_core::EventKind::AssignmentOrder {
                relay_core::route::MessageRouteKind::ManagedAssignment
            } else {
                relay_core::route::MessageRouteKind::Ordinary
            };
            let decision = relay_core::route::select_route(relay_core::route::RouteFacts {
                message: route_message,
                recipient,
                harness,
                socket_connected: matches!(via, Via::Socket),
                codex_app_server_reachable,
                codex_home_resolved: home.path.is_some(),
                r04_qualified: false,
                opencode_plugin_receipt: false,
                forced_herdr: herdr.forced_herdr_delivery(),
                pane_ready,
                managed_authority: relay_core::route::managed_authority(std::slice::from_ref(
                    &snapshot_ref.states[index],
                )),
            });
            let (attempt_route, delegate) = match decision {
                relay_core::route::RouteDecision::Select(route) => (route, None),
                relay_core::route::RouteDecision::SelectDelegate { route, delegate } => {
                    (route, Some(delegate))
                }
                relay_core::route::RouteDecision::Hold(_)
                | relay_core::route::RouteDecision::Refuse(_) => {
                    (relay_core::route::RouteId::R16, None)
                }
            };
            if matches!(
                decision,
                relay_core::route::RouteDecision::Select(_)
                    | relay_core::route::RouteDecision::SelectDelegate { .. }
            ) {
                let claim = snapshot_ref
                    .claims
                    .get(index)
                    .and_then(Option::as_ref)
                    .ok_or_else(|| {
                        DeliverError::NotSent(
                            "selected M19 route has no exact original claim".into(),
                        )
                    })?;
                inbox.borrow_mut().prepare_route_attempt(
                    batch.batch,
                    claim,
                    attempt_route,
                    delegate,
                )?;
                if attempt_route != relay_core::route::RouteId::R16 {
                    route_attempts.push((claim.clone(), attempt_route));
                }
            }
            let selected_via = match decision {
                relay_core::route::RouteDecision::Select(relay_core::route::RouteId::R01) => {
                    Some(Via::Socket)
                }
                relay_core::route::RouteDecision::Select(relay_core::route::RouteId::R03) => {
                    Some(Via::Codex)
                }
                relay_core::route::RouteDecision::Select(relay_core::route::RouteId::R06) => {
                    Some(Via::Terminal)
                }
                relay_core::route::RouteDecision::SelectDelegate {
                    route: relay_core::route::RouteId::R15,
                    delegate: relay_core::route::RouteId::R01,
                } => Some(Via::Socket),
                relay_core::route::RouteDecision::SelectDelegate {
                    route: relay_core::route::RouteId::R15,
                    delegate: relay_core::route::RouteId::R03,
                } => Some(Via::Codex),
                relay_core::route::RouteDecision::SelectDelegate { .. } => {
                    return Err(DeliverError::Deferred(format!(
                        "prepared delegated route requires a separate adapter: {decision:?}"
                    )));
                }
                relay_core::route::RouteDecision::Select(_) => {
                    return Err(DeliverError::Deferred(format!(
                        "prepared route requires a separate adapter: {decision:?}"
                    )));
                }
                relay_core::route::RouteDecision::Hold(_) => {
                    return Err(DeliverError::Deferred(format!(
                        "prepared route is held: {decision:?}"
                    )));
                }
                relay_core::route::RouteDecision::Refuse(_) => {
                    return Err(DeliverError::NotSent(format!(
                        "prepared route was refused: {decision:?}"
                    )));
                }
            };
            if selected_via != Some(via) {
                return Err(DeliverError::Deferred(format!(
                    "prepared route decision does not authorize the available transport: {decision:?}"
                )));
            }
            recovery_codex_delegate |= matches!(
                decision,
                relay_core::route::RouteDecision::SelectDelegate {
                    route: relay_core::route::RouteId::R15,
                    delegate: relay_core::route::RouteId::R03,
                }
            );
        }
        if recovery_codex_delegate {
            exact_process(herdr, pane, registered_session_id, &home)?;
        }
        let requires_native_turn =
            matches!(via, Via::Codex) && relay_core::route::requires_managed_custody(messages);
        if matches!(via, Via::Codex) {
            for stamp in messages
                .iter()
                .filter_map(|message| message.assignment.as_deref())
            {
                if registered_session_id != Some(&stamp.session) || lead != stamp.recipient.as_str()
                {
                    return Err(DeliverError::NotSent(
                        "Fleet assignment does not name the registered Codex recipient".into(),
                    ));
                }
            }
        }
        let fleet_claims = if requires_native_turn {
            let claims = snapshot
                .as_ref()
                .and_then(|value| {
                    (value.claims.len() == messages.len())
                        .then(|| value.claims.iter().cloned().collect::<Option<Vec<_>>>())
                        .flatten()
                })
                .ok_or_else(|| {
                    DeliverError::NotSent(
                        "Fleet preparation lacks an exact original and claim identity".into(),
                    )
                })?;
            Some(claims)
        } else {
            None
        };
        let delivery = (!messages.is_empty()).then(|| PreparedDelivery {
            text: snapshot.as_ref().map_or_else(
                || batch.rendered.clone(),
                |value| inbox.borrow().render_prepared(value),
            ),
            fleet_claims,
            route_claims: route_attempts
                .iter()
                .map(|(claim, _)| claim.clone())
                .collect(),
        });
        for (claim, _) in &route_attempts {
            inbox.borrow_mut().submitting_route_attempt(claim)?;
        }
        prepared = snapshot;
        Ok(delivery)
    };
    let mut result = match via {
        Via::Socket => herdr.post_prepared(&target, &mut prepare),
        Via::Codex if batch.messages.iter().any(|msg| msg.assignment.is_some()) => {
            exact_process(herdr, pane, registered_session_id, &home).and_then(|()| {
                herdr.post_codex_prepared(&target, home.path.as_deref(), &mut prepare, &mut reserve)
            })
        }
        Via::Codex => home
            .path
            .as_deref()
            .ok_or_else(|| DeliverError::NotSent("no Codex home is known".into()))
            .and_then(|home| {
                herdr.post_codex_prepared(&target, Some(home), &mut prepare, &mut reserve)
            }),
        Via::Terminal => herdr.deliver_to_prepared(&target, pane, &mut prepare),
        Via::OpenShell => unreachable!("OpenShell delivery has its own entry point"),
    };
    let provider_result = result.clone();
    let mut route_recording_failed = false;
    let mut route_settlements = Vec::new();
    for (claim, route) in &route_attempts {
        let transition = if prepared.is_none() {
            vec![relay_core::route::RouteAttemptState::NotSent]
        } else {
            match &provider_result {
                Err(DeliverError::NotSent(_)) => {
                    vec![relay_core::route::RouteAttemptState::NotSent]
                }
                Err(DeliverError::Denied(_)) => {
                    vec![relay_core::route::RouteAttemptState::Denied]
                }
                Err(DeliverError::Undeliverable(_)) => {
                    vec![relay_core::route::RouteAttemptState::Undeliverable]
                }
                Err(DeliverError::Postponed(_) | DeliverError::Deferred(_)) => {
                    vec![relay_core::route::RouteAttemptState::NotSent]
                }
                Err(_) => vec![relay_core::route::RouteAttemptState::Ambiguous],
                Ok(relay_core::receipts::DeliveryEvidence::SocketConfirmed) => vec![
                    relay_core::route::RouteAttemptState::Accepted,
                    relay_core::route::RouteAttemptState::AwaitingProof,
                    relay_core::route::RouteAttemptState::Consumed,
                ],
                Ok(relay_core::receipts::DeliveryEvidence::HerdrPrompt) => vec![
                    relay_core::route::RouteAttemptState::Accepted,
                    if *route == relay_core::route::RouteId::R06 {
                        relay_core::route::RouteAttemptState::AcceptedTerminal
                    } else {
                        relay_core::route::RouteAttemptState::AwaitingProof
                    },
                ],
                Ok(relay_core::receipts::DeliveryEvidence::HookStdout)
                | Ok(relay_core::receipts::DeliveryEvidence::CodexQueued)
                | Ok(relay_core::receipts::DeliveryEvidence::SocketUnconfirmed) => vec![
                    relay_core::route::RouteAttemptState::Accepted,
                    relay_core::route::RouteAttemptState::AwaitingProof,
                ],
                Ok(relay_core::receipts::DeliveryEvidence::InboxRead) => vec![
                    relay_core::route::RouteAttemptState::Accepted,
                    relay_core::route::RouteAttemptState::AcceptedTerminal,
                ],
            }
        };
        for state in transition {
            if matches!(
                state,
                relay_core::route::RouteAttemptState::Consumed
                    | relay_core::route::RouteAttemptState::NotSent
                    | relay_core::route::RouteAttemptState::Denied
                    | relay_core::route::RouteAttemptState::Expired
                    | relay_core::route::RouteAttemptState::Undeliverable
                    | relay_core::route::RouteAttemptState::AcceptedTerminal
            ) {
                route_settlements.push(relay_core::route::RouteAttemptSettlement {
                    claim: claim.clone(),
                    state,
                });
                continue;
            }
            if inbox
                .borrow_mut()
                .settle_route_attempt(claim, state)
                .is_err()
            {
                route_recording_failed = true;
                break;
            }
        }
    }
    if route_recording_failed {
        result = Err(DeliverError::Ambiguous(
            "one or more route outcomes could not be durably recorded after the provider call"
                .into(),
        ));
    }
    if prepared
        .as_ref()
        .is_some_and(|snapshot| !relay_core::route::requires_managed_custody(&snapshot.messages))
        && matches!(
            &result,
            Ok(relay_core::receipts::DeliveryEvidence::CodexQueued
                | relay_core::receipts::DeliveryEvidence::SocketUnconfirmed)
        )
    {
        result = Err(DeliverError::Pending(
            "route acceptance is retained while exact consumption proof is pending".into(),
        ));
    }
    let inbox = inbox.into_inner();
    if let Some(why) = preparation_failed {
        return Outcome::PreparationFailed { why };
    }
    if let Some(snapshot) = prepared {
        if snapshot.messages.is_empty() {
            return Outcome::Withheld {
                suppressed: snapshot.suppressed,
                retained: snapshot.withheld,
            };
        }
        let surviving = PoppedBatch {
            messages: snapshot.messages,
            ..batch.clone()
        };
        conclude(
            herdr,
            lead,
            (via, notice),
            inbox,
            &target,
            &surviving,
            result,
            &route_settlements,
        )
    } else {
        conclude(
            herdr,
            lead,
            (via, notice),
            inbox,
            &target,
            &batch,
            result,
            &route_settlements,
        )
    }
}

/// Delivers to a registered OpenShell recipient without consulting Herdr pane state.
/// Native identity is checked by the transport from the exact saved SPAWN handle.
#[implements("FR-081-AC-5")]
#[cfg(test)]
pub fn try_deliver_openshell<H: Herdr + Deliverer>(
    herdr: &H,
    lead: &str,
    recipient: &OpenShellRecipient,
    exec_env: &[relay_core::OpenShellExecEnv],
    inbox: &mut impl Inbox,
) -> Outcome {
    let batch = match inbox.pop() {
        PopOutcome::Empty => return Outcome::RaceEmptied,
        PopOutcome::AtCap => return Outcome::InflightFull,
        PopOutcome::Failed(e) => return Outcome::PopFailed(e),
        PopOutcome::Popped(batch) => batch,
    };
    let mut prepared = None;
    let mut preparation_failed = None;
    let result = herdr.deliver_openshell_prepared(recipient, exec_env, &mut || {
        let snapshot = match inbox.prepare(&batch) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                preparation_failed = Some(error.to_string());
                return Err(error);
            }
        };
        let text = snapshot.as_ref().map_or_else(
            || Some(batch.rendered.clone()),
            |snapshot| (!snapshot.messages.is_empty()).then(|| inbox.render_prepared(snapshot)),
        );
        prepared = snapshot;
        Ok(text.map(Into::into))
    });
    if let Some(why) = preparation_failed {
        return Outcome::PreparationFailed { why };
    }
    let batch = if let Some(snapshot) = prepared {
        if snapshot.messages.is_empty() {
            return Outcome::Withheld {
                suppressed: snapshot.suppressed,
                retained: snapshot.withheld,
            };
        }
        PoppedBatch {
            messages: snapshot.messages,
            ..batch
        }
    } else {
        batch
    };
    let target = BatchTarget {
        lead,
        kind: relay_core::OPENSHELL_KIND,
        session: None,
        batch: batch.batch,
        senders: &batch.senders,
    };
    let result = result.map(|delivery| {
        let _ = inbox.reply(&batch, &recipient.thread_id, &delivery.reply);
        delivery.evidence
    });
    conclude(
        herdr,
        lead,
        (Via::OpenShell, Notice::Done),
        inbox,
        &target,
        &batch,
        result,
        &[],
    )
}

/// The Codex home a lane's mail goes to in one delivery attempt.
#[derive(Debug, Default)]
struct LaneHome {
    path: Option<std::path::PathBuf>,
    /// The lane's live process was verified in this attempt and named the home.
    live: bool,
}

/// Verifies that the process a lane works in now is the one its home was registered for.
/// A managed assignment and a Board recovery wake are for that process only, whether they go
/// into its queue, its running turn or its terminal.
///
/// The process is asked at most once per attempt: a second question could not be answered
/// within the same tick when Herdr is slow, and nothing would ever be delivered.
///
/// # Errors
///
/// [`DeliverError`]: nothing may be sent now.
#[implements("FR-082-AC-3")]
fn exact_process<H: Herdr + Deliverer>(
    herdr: &H,
    pane: &PaneId,
    session: Option<&SessionId>,
    home: &LaneHome,
) -> Result<(), DeliverError> {
    let registered = home
        .path
        .as_deref()
        .ok_or_else(|| DeliverError::NotSent("no Codex home is known".into()))?;
    let session = session.ok_or_else(|| {
        DeliverError::Deferred("unverified Codex session for native work delivery".into())
    })?;
    if home.live {
        return Ok(());
    }
    let live = herdr.codex_home_of(pane, session, herdr.codex_home_job(pane, session))?;
    if live.is_some_and(|live| live != registered) {
        return Err(DeliverError::Deferred(
            "Codex recovery foreground home changed since registration".into(),
        ));
    }
    Ok(())
}

/// The Codex home of a lane. A registration without one was written before homes were
/// recorded, or by a process that could not name it: the lane's live process then says
/// which home it works in, and when that cannot be read it is the shared daemon's, which a
/// Codex without `CODEX_HOME` uses. A thread that is not in that home is refused there.
///
/// # Errors
///
/// Why the home is not known: the answer is not in yet, or the process or its session could
/// not be verified. That process may well have a home of its own, so the mail waits.
#[implements("FR-075-AC-10", "FR-082-AC-2")]
fn lane_codex_home<H: Herdr + Deliverer>(
    herdr: &H,
    pane: &PaneId,
    session: Option<&SessionId>,
    registered: Option<&std::path::Path>,
) -> Result<LaneHome, String> {
    let of = |path, live| Ok(LaneHome { path, live });
    if let Some(home) = registered {
        return of(Some(home.to_owned()), false);
    }
    let Some(session) = session else {
        return of(herdr.shared_codex_home(), false);
    };
    let live = herdr
        .codex_home_of(pane, session, herdr.codex_home_job(pane, session))
        .map_err(|error| format!("the lane's Codex home is not known: {error}"))?;
    of(live.or_else(|| herdr.shared_codex_home()), true)
}

/// The transport a popped batch was handed to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Via {
    Socket,
    Codex,
    Terminal,
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the synchronous OpenShell settlement harness is test-only; production settles its off-tick worker"
        )
    )]
    OpenShell,
}

/// The readiness checks of a lead that is about to be typed into: why nothing may
/// be typed now, or `None` when it may.
#[implements("FR-014-AC-1", "FR-014-AC-5")]
fn pane_not_ready<H: Herdr>(
    herdr: &H,
    lead: &str,
    pane: &PaneId,
    registered_session_id: Option<&SessionId>,
    notice: Notice,
    accepts_midturn_input: bool,
) -> Option<Outcome> {
    let first = match herdr.get(pane) {
        Ok(Some(info)) => info,
        Ok(None) => return Some(Outcome::NoAgent),
        Err(e) => return Some(Outcome::GetFailed(e)),
    };
    if !session_matches(registered_session_id, first.session_id.as_ref()) {
        return Some(Outcome::StaleRegistration);
    }
    match first.status {
        AgentStatus::Working if !accepts_midturn_input => return Some(Outcome::SkippedWorking),
        AgentStatus::Unknown => return Some(Outcome::SkippedUnknown),
        AgentStatus::Blocked => {
            match notice {
                Notice::Done => return Some(Outcome::SkippedBlocked),
                Notice::RetryLater => return Some(Outcome::NotifyPending),
                Notice::Needed => {}
            }
            let title = format!("ix-relay: {lead} is blocked");
            let body = "A queued message is waiting; approve or dismiss the dialog to receive it.";
            return Some(match herdr.notify(&title, body) {
                Ok(()) => Outcome::SkippedBlocked,
                Err(e) => Outcome::NotifyFailed(e),
            });
        }
        AgentStatus::Idle | AgentStatus::Done | AgentStatus::Working => {}
    }
    let recheck = match herdr.get(pane) {
        Ok(Some(info)) => info,
        Ok(None) => return Some(Outcome::NoAgent),
        Err(e) => return Some(Outcome::GetFailed(e)),
    };
    if !session_matches(registered_session_id, recheck.session_id.as_ref()) {
        return Some(Outcome::StaleRegistration);
    }
    (recheck.state_change_seq != first.state_change_seq || recheck.status != first.status)
        .then_some(Outcome::SkippedSeqChanged)
}

/// Settles a popped batch by what its transport reported.
#[implements("FR-075-AC-2")]
fn conclude<H: Herdr + Deliverer>(
    herdr: &H,
    lead: &str,
    (via, notice): (Via, Notice),
    inbox: &mut impl Inbox,
    target: &BatchTarget<'_>,
    batch: &PoppedBatch,
    result: Result<relay_core::receipts::DeliveryEvidence, DeliverError>,
    route_settlements: &[relay_core::route::RouteAttemptSettlement],
) -> Outcome {
    let messages = batch.messages.len();
    let error = match result {
        Ok(evidence) => {
            let confirmed = inbox.ack_with_route_settlements(batch, evidence, route_settlements);
            herdr.acknowledged(target, confirmed);
            return Outcome::Delivered { messages };
        }
        Err(error) => error,
    };
    match error {
        DeliverError::NotSent(_) => {
            inbox.requeue_with_route_settlements(batch, route_settlements);
            match via {
                Via::Socket | Via::Codex | Via::OpenShell => Outcome::SocketNotSent {
                    requeued: messages,
                    why: error.to_string(),
                },
                Via::Terminal => Outcome::PromptRejected {
                    requeued: messages,
                    error,
                },
            }
        }
        DeliverError::Denied(_) => {
            inbox.dead_letter_with_route_settlements(
                batch,
                relay_core::receipts::DeadLetterReason::ReceiverDenied,
                route_settlements,
            );
            Outcome::SocketDenied { dead: messages }
        }
        DeliverError::Undeliverable(_) => {
            inbox.dead_letter_with_route_settlements(
                batch,
                relay_core::receipts::DeadLetterReason::Undeliverable,
                route_settlements,
            );
            Outcome::SocketDenied { dead: messages }
        }
        DeliverError::Postponed(_) => {
            inbox.requeue_with_route_settlements(batch, route_settlements);
            Outcome::SocketPostponed { requeued: messages }
        }
        DeliverError::Deferred(why) => {
            inbox.requeue_with_route_settlements(batch, route_settlements);
            Outcome::SocketDeferred {
                requeued: messages,
                why,
            }
        }
        DeliverError::Held(why) => {
            let notified = notice == Notice::Needed && {
                let title = format!("ix-relay: {lead} is in bypass mode");
                let body = "Claude Code holds relay mail behind an approval prompt: set \
                            crossSessionInbound to accept in that session's settings.";
                herdr.notify(&title, body).is_ok()
            };
            Outcome::SocketHeld { why, notified }
        }
        DeliverError::Pending(why) => Outcome::SocketPending(why),
        DeliverError::Ambiguous(_) => {
            let title = format!("ix-relay: delivery to {lead} may have failed");
            let body = match via {
                Via::Socket => format!(
                    "{error}. The batch stays with the inbox socket and is never typed; it is \
                     acknowledged when the transcript shows it, or dead-lettered if it never \
                     does (agent-msg inbox --dead)."
                ),
                Via::Codex => format!(
                    "{error}. The batch stays in flight while Codex queue and history are \
                     checked; a possible duplicate is never typed through Herdr."
                ),
                Via::OpenShell => format!(
                    "{error}. The batch stays in flight because the OpenShell thread resume \
                     outcome is unknown; it will not be sent through Herdr."
                ),
                Via::Terminal => format!(
                    "{error}. The batch stays in flight and is redelivered, marked, if its \
                     lease expires; see `agent-msg inbox --dead` if it never is."
                ),
            };
            let notified = herdr.notify(&title, &body).is_ok();
            match via {
                Via::Socket | Via::Codex | Via::OpenShell => {
                    Outcome::SocketAmbiguous { error, notified }
                }
                Via::Terminal => Outcome::PromptAmbiguous { error, notified },
            }
        }
    }
}

mod order;

#[cfg(test)]
mod evidence;

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, collections::VecDeque};

    use ix_trace_rs::trace;
    use relay_core::PaneId;

    use super::*;
    use crate::herdr::AgentGet;

    /// A scripted [`Herdr`] and [`Deliverer`]: each call to `get` returns the
    /// next queued response; `deliver`/`notify` record their calls and return
    /// a canned result (a herdr failure is classified as the real transport
    /// classifies it).
    struct FakeHerdr {
        gets: RefCell<VecDeque<Result<Option<AgentGet>, ProcessError>>>,
        prompt_result: Result<(), ProcessError>,
        notify_result: Result<(), ProcessError>,
        prompts: RefCell<Vec<(String, String)>>,
        notifies: RefCell<Vec<(String, String)>>,
        /// The route the transport puts the lead on.
        route: Route,
        /// What a socket post answers when no other answer is scripted.
        post_result: Option<DeliverError>,
        /// The text of every socket post.
        posts: RefCell<Vec<String>>,
        /// When set, the transport reports the batch held for approval.
        held: Option<String>,
        /// When set, the transport is holding mail for the lead.
        holds: bool,
        /// When set, the transport defers the batch.
        deferred: bool,
        /// When set, the transport postpones the batch (its time this tick is spent).
        postponed: bool,
        /// The (lead, session, senders) each `deliver_to` was asked for.
        targets: RefCell<Vec<(String, Option<String>, String)>>,
        openshell_targets: RefCell<Vec<(String, String)>>,
        openshell_result: Option<DeliverError>,
        midturn: bool,
        queue_homes: RefCell<Vec<std::path::PathBuf>>,
        foreground_codex_home: RefCell<Result<Option<std::path::PathBuf>, DeliverError>>,
        shared_codex_home: Option<std::path::PathBuf>,
        codex_home_checks: RefCell<Vec<(String, String)>>,
    }

    impl FakeHerdr {
        fn with_gets(gets: Vec<Result<Option<AgentGet>, ProcessError>>) -> Self {
            Self {
                gets: RefCell::new(gets.into()),
                prompt_result: Ok(()),
                notify_result: Ok(()),
                prompts: RefCell::default(),
                notifies: RefCell::default(),
                route: Route::Terminal,
                post_result: None,
                posts: RefCell::default(),
                held: None,
                holds: false,
                deferred: false,
                postponed: false,
                targets: RefCell::default(),
                openshell_targets: RefCell::default(),
                openshell_result: None,
                midturn: false,
                queue_homes: RefCell::default(),
                foreground_codex_home: RefCell::new(Err(DeliverError::Deferred(
                    "test has no foreground Codex home".into(),
                ))),
                shared_codex_home: None,
                codex_home_checks: RefCell::default(),
            }
        }
    }

    impl Herdr for FakeHerdr {
        fn get(&self, _pane: &PaneId) -> Result<Option<AgentGet>, ProcessError> {
            self.gets
                .borrow_mut()
                .pop_front()
                .expect("test provided enough scripted get() calls")
        }

        fn notify(&self, title: &str, body: &str) -> Result<(), ProcessError> {
            self.notifies
                .borrow_mut()
                .push((title.to_owned(), body.to_owned()));
            self.notify_result.clone()
        }

        fn codex_home(
            &self,
            pane: &PaneId,
            session: &SessionId,
        ) -> Result<Option<std::path::PathBuf>, DeliverError> {
            self.codex_home_checks
                .borrow_mut()
                .push((pane.to_string(), session.to_string()));
            self.foreground_codex_home.borrow().clone()
        }
    }

    impl Deliverer for FakeHerdr {
        fn accepts_midturn_input(&self, _kind: &str) -> bool {
            self.midturn
        }
        fn route(&self, _lead: &str, _kind: &str, _session: Option<&SessionId>) -> Route {
            self.route.clone()
        }
        fn shared_codex_home(&self) -> Option<std::path::PathBuf> {
            self.shared_codex_home.clone()
        }

        fn post(
            &self,
            target: &BatchTarget<'_>,
            text: &str,
        ) -> Result<relay_core::receipts::DeliveryEvidence, DeliverError> {
            self.targets.borrow_mut().push((
                target.lead.to_owned(),
                target.session.map(ToString::to_string),
                target.senders.to_owned(),
            ));
            self.posts.borrow_mut().push(text.to_owned());
            if self.postponed {
                return Err(DeliverError::Postponed("spent".into()));
            }
            if self.deferred {
                return Err(DeliverError::Deferred("held".into()));
            }
            if let Some(why) = &self.held {
                return Err(DeliverError::Held(why.clone()));
            }
            match &self.post_result {
                Some(error) => Err(error.clone()),
                None => Ok(relay_core::receipts::DeliveryEvidence::SocketConfirmed),
            }
        }

        fn post_codex(
            &self,
            target: &BatchTarget<'_>,
            text: &str,
        ) -> Result<relay_core::receipts::DeliveryEvidence, DeliverError> {
            self.post(target, text)
        }

        fn post_codex_home(
            &self,
            target: &BatchTarget<'_>,
            text: &str,
            home: Option<&std::path::Path>,
        ) -> Result<relay_core::receipts::DeliveryEvidence, DeliverError> {
            self.queue_homes
                .borrow_mut()
                .push(home.unwrap().to_path_buf());
            self.post(target, text)
        }

        fn deliver(&self, pane: &PaneId, text: &str) -> Result<(), DeliverError> {
            self.prompts
                .borrow_mut()
                .push((pane.to_string(), text.to_owned()));
            self.prompt_result.clone().map_err(DeliverError::from)
        }

        fn deliver_to(
            &self,
            target: &BatchTarget<'_>,
            pane: &PaneId,
            text: &str,
        ) -> Result<relay_core::receipts::DeliveryEvidence, DeliverError> {
            self.targets.borrow_mut().push((
                target.lead.to_owned(),
                target.session.map(ToString::to_string),
                target.senders.to_owned(),
            ));
            self.deliver(pane, text)
                .map(|()| relay_core::receipts::DeliveryEvidence::HerdrPrompt)
        }

        fn deliver_openshell(
            &self,
            recipient: &OpenShellRecipient,
            _exec_env: &[relay_core::OpenShellExecEnv],
            _text: &str,
        ) -> Result<crate::deliver::OpenShellDelivery, DeliverError> {
            self.openshell_targets
                .borrow_mut()
                .push((recipient.sandbox_id.clone(), recipient.thread_id.clone()));
            match &self.openshell_result {
                Some(error) => Err(error.clone()),
                None => Ok(crate::deliver::OpenShellDelivery {
                    evidence: relay_core::receipts::DeliveryEvidence::CodexQueued,
                    reply: "acknowledged".into(),
                    output: Vec::new(),
                    recipient_unavailable: None,
                }),
            }
        }

        fn holds(&self, _lead: &str, _session: Option<&SessionId>) -> bool {
            self.holds
        }
    }

    /// Tracing: TC-044-17
    /// ACs: FR-044-AC-17
    ///
    /// A lead on the socket is posted to without one pane read (`gets` is empty, so any
    /// read panics) and nothing is ever typed, whatever the socket answers: delivered,
    /// certainly not sent, pending, ambiguous, held, deferred, postponed or denied.
    #[test]
    fn tc_044_17_a_socket_lead_is_never_read_or_typed_into_whatever_the_socket_answers() {
        let why = || "why".to_owned();
        for answer in [
            None,
            Some(DeliverError::NotSent(why())),
            Some(DeliverError::Pending(why())),
            Some(DeliverError::Ambiguous(why())),
            Some(DeliverError::Held(why())),
            Some(DeliverError::Deferred(why())),
            Some(DeliverError::Postponed(why())),
            Some(DeliverError::Denied(why())),
            Some(DeliverError::Undeliverable(why())),
        ] {
            let mut herdr = FakeHerdr::with_gets(Vec::new());
            herdr.route = Route::Socket;
            herdr.post_result = answer.clone();
            let mut inbox = FakeInbox::once(PopOutcome::Popped(batch("hi")));
            let outcome = deliver(&herdr, Notice::Needed, &mut inbox);
            assert!(herdr.prompts.borrow().is_empty(), "{answer:?}: typed");
            assert_eq!(herdr.posts.borrow().len(), 1, "{answer:?}");
            // Acknowledged only when delivered; requeued only when certainly not sent or
            // never tried; kept in flight when it may have arrived.
            let (acked, requeued, dead) = match answer {
                None => (1, 0, 0),
                Some(
                    DeliverError::NotSent(_)
                    | DeliverError::Deferred(_)
                    | DeliverError::Postponed(_),
                ) => (0, 1, 0),
                Some(DeliverError::Denied(_) | DeliverError::Undeliverable(_)) => (0, 0, 1),
                Some(
                    DeliverError::Pending(_) | DeliverError::Ambiguous(_) | DeliverError::Held(_),
                ) => (0, 0, 0),
            };
            assert_eq!(
                (inbox.acked.len(), inbox.requeued.len(), inbox.dead.len()),
                (acked, requeued, dead),
                "{outcome:?}"
            );
        }
    }

    #[test]
    fn openshell_delivery_uses_the_pinned_handle_and_never_types_into_herdr() {
        let herdr = FakeHerdr::with_gets(Vec::new());
        let recipient = OpenShellRecipient {
            gateway: "swm1363-b".into(),
            workspace: "default".into(),
            sandbox_name: "swm1458-assigned".into(),
            sandbox_id: "sandbox-id".into(),
            thread_id: "01a2c006-b93d-7671-b427-f0970a5fc1c3".into(),
            lane: "titan:dev:aidlc-sandbox".into(),
        };
        let mut inbox = FakeInbox::once(PopOutcome::Popped(batch("mail")));
        let outcome = try_deliver_openshell(&herdr, "native-lead", &recipient, &[], &mut inbox);
        assert_eq!(outcome, Outcome::Delivered { messages: 1 });
        assert_eq!(
            *herdr.openshell_targets.borrow(),
            vec![("sandbox-id".into(), recipient.thread_id.clone())]
        );
        assert!(herdr.prompts.borrow().is_empty());
        assert_eq!(inbox.acked.len(), 1);
        assert_eq!(inbox.replies.len(), 1);
        assert_eq!(inbox.replies[0].1, recipient.thread_id);
        assert_eq!(inbox.replies[0].2, "acknowledged");
    }

    #[test]
    #[trace("FR-081-AC-4", "FR-081-AC-5")]
    fn openshell_final_preparation_withholding_and_failure_never_send_reply_or_ack() {
        for failure in [false, true] {
            let herdr = FakeHerdr::with_gets(Vec::new());
            let recipient = OpenShellRecipient {
                gateway: "fixture".into(),
                workspace: "default".into(),
                sandbox_name: "fixture-native".into(),
                sandbox_id: "immutable-fixture".into(),
                thread_id: SID.into(),
                lane: "fixture:work:code".into(),
            };
            let mut inbox = FakeInbox::once(PopOutcome::Popped(batch("must not send")));
            inbox.prepared = Some(if failure {
                Err(DeliverError::NotSent("authority store unavailable".into()))
            } else {
                Ok(relay_core::delivery::DeliverySnapshot {
                    suppressed: 1,
                    ..Default::default()
                })
            });
            let outcome = try_deliver_openshell(&herdr, "native-lead", &recipient, &[], &mut inbox);
            assert!(herdr.openshell_targets.borrow().is_empty());
            assert!(
                inbox.acked.is_empty() && inbox.replies.is_empty() && inbox.requeued.is_empty()
            );
            assert!(if failure {
                matches!(outcome, Outcome::PreparationFailed { .. })
            } else {
                matches!(
                    outcome,
                    Outcome::Withheld {
                        suppressed: 1,
                        retained: 0
                    }
                )
            });
        }
    }

    #[test]
    fn stopped_openshell_target_is_dead_lettered_as_undeliverable() {
        let mut herdr = FakeHerdr::with_gets(Vec::new());
        herdr.openshell_result = Some(DeliverError::Undeliverable("stopped".into()));
        let recipient = OpenShellRecipient {
            gateway: "swm1363-b".into(),
            workspace: "default".into(),
            sandbox_name: "swm1458-assigned".into(),
            sandbox_id: "sandbox-id".into(),
            thread_id: "01a2c006-b93d-7671-b427-f0970a5fc1c3".into(),
            lane: "titan:dev:aidlc-sandbox".into(),
        };
        let mut inbox = FakeInbox::once(PopOutcome::Popped(batch("mail")));
        let outcome = try_deliver_openshell(&herdr, "native-lead", &recipient, &[], &mut inbox);
        assert_eq!(outcome, Outcome::SocketDenied { dead: 1 });
        assert_eq!(inbox.dead, vec![batch("mail").batch]);
        assert!(inbox.requeued.is_empty());
    }

    /// Tracing: TC-044-17
    /// ACs: FR-044-AC-17
    #[test]
    fn tc_044_17_a_waiting_lead_has_nothing_popped_read_or_typed() {
        let mut herdr = FakeHerdr::with_gets(Vec::new());
        herdr.route = Route::Wait("parked".into());
        // `none()` panics on a pop.
        let outcome = deliver(&herdr, Notice::Needed, &mut FakeInbox::none());
        assert_eq!(
            outcome,
            Outcome::SocketWaiting {
                why: "parked".into()
            }
        );
        assert_eq!(outcome.episode(), Some(EpisodeKind::SocketWaiting));
        assert!(herdr.prompts.borrow().is_empty() && herdr.posts.borrow().is_empty());
    }

    const SID: &str = "sess-1";

    fn ready(status: AgentStatus, seq: u64) -> Result<Option<AgentGet>, ProcessError> {
        ready_with_session(status, seq, Some(SID))
    }

    fn ready_with_session(
        status: AgentStatus,
        seq: u64,
        session_id: Option<&str>,
    ) -> Result<Option<AgentGet>, ProcessError> {
        Ok(Some(AgentGet {
            status,
            state_change_seq: seq,
            session_id: session_id.map(|s| s.parse().unwrap()),
        }))
    }

    fn batch(text: &str) -> PoppedBatch {
        PoppedBatch {
            batch: relay_core::BatchId::new(7),
            messages: vec![relay_core::Message {
                from: "qsl-lead".parse().unwrap(),
                to: "tl-lead".parse().unwrap(),
                text: text.into(),
                sent_at_ms: 0,
                forwarded: false,
                assignment: None,
            }],
            rendered: format!("[ix-relay] from qsl-lead: {text}"),
            senders: "qsl-lead".into(),
        }
    }

    fn mixed_current_order_batch(order_first: bool) {
        let recipient: relay_core::AgentName = "tl-lead".parse().unwrap();
        let lane: relay_core::Address = "fixture:work:code".parse().unwrap();
        let session: SessionId = SID.parse().unwrap();
        let mut ordinary = batch("ordinary mail").messages.remove(0);
        ordinary.to = relay_core::Target::Agent(recipient.clone());
        let mut current_order = batch("current assignment").messages.remove(0);
        current_order.to = relay_core::Target::Agent(recipient);
        current_order.assignment = Some(Box::new(relay_core::delivery::ManagedAssignmentStamp {
            schema: relay_core::delivery::AssignmentSchema::V1,
            authority: Some(lane.clone()),
            lane,
            recipient: "tl-lead".parse().unwrap(),
            session: session.clone(),
            revision: 1,
            digest: "a".repeat(64),
        }));
        let messages = if order_first {
            vec![current_order, ordinary]
        } else {
            vec![ordinary, current_order]
        };
        let batch = PoppedBatch {
            batch: relay_core::BatchId::new(9),
            messages: messages.clone(),
            rendered: String::new(),
            senders: "qsl-lead".into(),
        };
        let mut inbox = FakeInbox::once(PopOutcome::Popped(batch));
        inbox.prepared = Some(Ok(relay_core::delivery::DeliverySnapshot {
            messages,
            states: vec![
                if order_first {
                    relay_core::delivery::AssignmentState::Current
                } else {
                    relay_core::delivery::AssignmentState::Unmanaged
                },
                if order_first {
                    relay_core::delivery::AssignmentState::Unmanaged
                } else {
                    relay_core::delivery::AssignmentState::Current
                },
            ],
            recovery_orders: vec![false, false],
            claims: if order_first {
                vec![
                    Some(relay_core::delivery::DeliveryClaim {
                        original_id: "managed-original".into(),
                        attempt_id: "managed-claim".into(),
                    }),
                    Some(relay_core::delivery::DeliveryClaim {
                        original_id: "ordinary-original".into(),
                        attempt_id: "ordinary-claim".into(),
                    }),
                ]
            } else {
                vec![
                    Some(relay_core::delivery::DeliveryClaim {
                        original_id: "ordinary-original".into(),
                        attempt_id: "ordinary-claim".into(),
                    }),
                    Some(relay_core::delivery::DeliveryClaim {
                        original_id: "managed-original".into(),
                        attempt_id: "managed-claim".into(),
                    }),
                ]
            },
            ..Default::default()
        }));
        let mut herdr = FakeHerdr::with_gets(Vec::new());
        herdr.route = Route::Socket;
        let outcome = try_deliver(
            &herdr,
            DeliveryContext {
                lead: "tl-lead",
                kind: "claude",
                pane: &"w1:p1".parse().unwrap(),
                registered_session_id: None,
                registered_codex_home: None,
            },
            Notice::Needed,
            false,
            &mut inbox,
        );
        assert_eq!(outcome, Outcome::Delivered { messages: 2 });
        assert_eq!(inbox.acked, [relay_core::BatchId::new(9)]);
        assert!(inbox.requeued.is_empty());
        assert_eq!(herdr.posts.borrow().len(), 1);
        let settlements = inbox.route_settlements.last().expect("route settlements");
        assert_eq!(settlements.len(), 2);
        let mut claims = settlements
            .iter()
            .map(|settlement| settlement.claim.attempt_id.as_str())
            .collect::<Vec<_>>();
        claims.sort_unstable();
        assert_eq!(claims, ["managed-claim", "ordinary-claim"]);
        assert!(settlements.iter().all(|settlement| {
            settlement.state == relay_core::route::RouteAttemptState::Consumed
        }));
    }

    #[test]
    #[trace("FR-075-AC-17", "FR-1582-AC-1", "FR-1582-AC-4", "FR-081-AC-5")]
    fn watcher_settles_ordinary_then_current_order_in_one_shared_batch() {
        mixed_current_order_batch(false);
    }

    #[test]
    #[trace("FR-075-AC-17", "FR-1582-AC-1", "FR-1582-AC-4", "FR-081-AC-5")]
    fn watcher_settles_current_order_then_ordinary_in_one_shared_batch() {
        mixed_current_order_batch(true);
    }

    #[test]
    #[trace("FR-1582-AC-4")]
    fn one_route_record_write_failure_does_not_hide_another_claims_provider_result() {
        let recipient: relay_core::AgentName = "ea-lead".parse().unwrap();
        let mut first = batch("first ordinary").messages.remove(0);
        first.to = relay_core::Target::Agent(recipient.clone());
        let mut second = batch("second ordinary").messages.remove(0);
        second.to = relay_core::Target::Agent(recipient);
        let messages = vec![first, second];
        let popped = PoppedBatch {
            batch: relay_core::BatchId::new(11),
            messages: messages.clone(),
            rendered: String::new(),
            senders: "qsl-lead".into(),
        };
        let mut inbox = FakeInbox::once(PopOutcome::Popped(popped));
        inbox.prepared = Some(Ok(relay_core::delivery::DeliverySnapshot {
            messages,
            states: vec![
                relay_core::delivery::AssignmentState::Unmanaged,
                relay_core::delivery::AssignmentState::Unmanaged,
            ],
            recovery_orders: vec![false, false],
            claims: vec![
                Some(relay_core::delivery::DeliveryClaim {
                    original_id: "first-original".into(),
                    attempt_id: "first-claim".into(),
                }),
                Some(relay_core::delivery::DeliveryClaim {
                    original_id: "second-original".into(),
                    attempt_id: "second-claim".into(),
                }),
            ],
            ..Default::default()
        }));
        inbox.fail_route_claim = Some("first-claim".into());
        let mut herdr = FakeHerdr::with_gets(Vec::new());
        herdr.route = Route::Socket;
        assert!(matches!(
            try_deliver(
                &herdr,
                DeliveryContext {
                    lead: "tl-lead",
                    kind: "claude",
                    pane: &"w1:p1".parse().unwrap(),
                    registered_session_id: None,
                    registered_codex_home: None,
                },
                Notice::Needed,
                false,
                &mut inbox,
            ),
            Outcome::SocketAmbiguous { .. }
        ));
        assert_eq!(herdr.posts.borrow().len(), 1);
        assert_eq!(
            inbox
                .route_events
                .iter()
                .filter(|(_, state)| *state == relay_core::route::RouteAttemptState::Accepted)
                .count(),
            1
        );
        assert_eq!(
            inbox
                .route_events
                .iter()
                .filter(|(_, state)| *state == relay_core::route::RouteAttemptState::AwaitingProof)
                .count(),
            1
        );
    }

    #[test]
    #[trace("FR-075-AC-10")]
    fn board_recovery_payload_uses_the_foreground_codex_home_without_typing() {
        let raw = include_str!("../fixtures/codex-recovery/board-wake.txt").trim_end();
        let home = std::path::PathBuf::from("/fixture/dedicated-codex-home");
        let mut herdr = FakeHerdr::with_gets(Vec::new());
        herdr.route = Route::Codex;
        *herdr.foreground_codex_home.borrow_mut() = Ok(Some(home.clone()));
        let mut wake = batch(raw);
        wake.messages[0].from = "ix-board-recovery".parse().unwrap();
        wake.rendered = raw.into();
        let mut inbox = FakeInbox::once(PopOutcome::Popped(wake));
        assert_eq!(
            try_deliver(
                &herdr,
                DeliveryContext {
                    lead: "tl-lead",
                    kind: "codex",
                    pane: &"w1:p1".parse().unwrap(),
                    registered_session_id: Some(&SID.parse().unwrap()),
                    registered_codex_home: Some(&home),
                },
                Notice::Needed,
                false,
                &mut inbox,
            ),
            Outcome::Delivered { messages: 1 }
        );
        assert_eq!(&*herdr.queue_homes.borrow(), &[home]);
        assert_eq!(&*herdr.posts.borrow(), &[raw]);
        assert!(herdr.prompts.borrow().is_empty());
        assert_eq!(
            &*herdr.codex_home_checks.borrow(),
            &[("w1:p1".into(), SID.into())]
        );
    }

    #[test]
    #[trace("FR-075-AC-10", "FR-075-AC-11")]
    fn fleet_delivery_refuses_stale_foreground_home_before_reserving() {
        let pane: PaneId = "w1:p1".parse().unwrap();
        let session: SessionId = SID.parse().unwrap();
        let machine: relay_core::MachineName = "hub".parse().unwrap();
        let recipient = relay_core::AgentName::for_session(&machine, &session);
        let lane: relay_core::Address = "hub:EA:code".parse().unwrap();
        let mut fleet_batch = batch("perform the managed task");
        fleet_batch.messages[0].assignment =
            Some(Box::new(relay_core::delivery::ManagedAssignmentStamp {
                schema: relay_core::delivery::AssignmentSchema::V1,
                authority: Some(lane.clone()),
                lane,
                recipient: recipient.clone(),
                session: session.clone(),
                revision: 1,
                digest: "a".repeat(64),
            }));
        let claim = relay_core::delivery::DeliveryClaim {
            original_id: "original-1".into(),
            attempt_id: "attempt-1".into(),
        };
        let mut inbox = FakeInbox::once(PopOutcome::Popped(fleet_batch.clone()));
        inbox.prepared = Some(Ok(relay_core::delivery::DeliverySnapshot {
            messages: fleet_batch.messages.clone(),
            claims: vec![Some(claim)],
            ..Default::default()
        }));
        let mut herdr = FakeHerdr::with_gets(Vec::new());
        herdr.route = Route::Codex;
        *herdr.foreground_codex_home.borrow_mut() = Ok(Some(std::path::PathBuf::from(
            "/fixture/replacement-codex-home",
        )));
        let registered_home = std::path::PathBuf::from("/fixture/dedicated-codex-home");

        let outcome = try_deliver(
            &herdr,
            DeliveryContext {
                lead: recipient.as_str(),
                kind: "codex",
                pane: &pane,
                registered_session_id: Some(&session),
                registered_codex_home: Some(&registered_home),
            },
            Notice::Needed,
            false,
            &mut inbox,
        );

        assert_eq!(
            outcome,
            Outcome::SocketDeferred {
                requeued: 1,
                why: "Codex recovery foreground home changed since registration".into(),
            }
        );
        assert_eq!(
            &*herdr.codex_home_checks.borrow(),
            &[(pane.to_string(), session.to_string())]
        );
        assert!(
            herdr.posts.borrow().is_empty(),
            "stale process is not submitted"
        );
        assert!(herdr.queue_homes.borrow().is_empty());
        assert!(
            inbox.reservations.is_empty(),
            "stale process never reserves Fleet claims"
        );
        assert!(inbox.prepared.is_some(), "final preparation did not run");
        assert_eq!(inbox.requeued.len(), 1);
        assert!(inbox.acked.is_empty());
    }

    /// A scripted [`Inbox`]: `pop` returns each queued outcome in turn
    /// (panicking if `try_deliver` asks for more than were scripted, so an
    /// unexpected pop call fails loudly); `ack` and `requeue` record what they
    /// were given.
    #[derive(Default)]
    struct FakeInbox {
        prepared: Option<Result<relay_core::delivery::DeliverySnapshot, DeliverError>>,
        pops: VecDeque<PopOutcome>,
        requeued: Vec<Vec<Message>>,
        acked: Vec<relay_core::BatchId>,
        dead: Vec<relay_core::BatchId>,
        replies: Vec<(relay_core::BatchId, String, String)>,
        reservations: Vec<(relay_core::BatchId, String, usize)>,
        route_events: Vec<(String, relay_core::route::RouteAttemptState)>,
        route_settlements: Vec<Vec<relay_core::route::RouteAttemptSettlement>>,
        fail_route_claim: Option<String>,
    }

    impl FakeInbox {
        fn once(outcome: PopOutcome) -> Self {
            Self {
                pops: VecDeque::from([outcome]),
                prepared: None,
                requeued: Vec::new(),
                acked: Vec::new(),
                dead: Vec::new(),
                replies: Vec::new(),
                reservations: Vec::new(),
                route_events: Vec::new(),
                route_settlements: Vec::new(),
                fail_route_claim: None,
            }
        }

        fn none() -> Self {
            Self::default()
        }
    }

    impl Inbox for FakeInbox {
        fn prepare_route_attempt(
            &mut self,
            _batch: relay_core::BatchId,
            _claim: &relay_core::delivery::DeliveryClaim,
            route: relay_core::route::RouteId,
            _delegate: Option<relay_core::route::RouteId>,
        ) -> Result<(), DeliverError> {
            self.route_events.push((
                format!("selected:{route:?}"),
                relay_core::route::RouteAttemptState::Prepared,
            ));
            Ok(())
        }

        fn submitting_route_attempt(
            &mut self,
            _claim: &relay_core::delivery::DeliveryClaim,
        ) -> Result<(), DeliverError> {
            self.route_events.push((
                "submitting".into(),
                relay_core::route::RouteAttemptState::Submitting,
            ));
            Ok(())
        }

        fn settle_route_attempt(
            &mut self,
            claim: &relay_core::delivery::DeliveryClaim,
            state: relay_core::route::RouteAttemptState,
        ) -> Result<(), DeliverError> {
            if self.fail_route_claim.as_deref() == Some(claim.attempt_id.as_str()) {
                return Err(DeliverError::Ambiguous(
                    "injected exact-claim write failure".into(),
                ));
            }
            self.route_events
                .push((format!("settled:{state:?}"), state));
            Ok(())
        }

        fn reserve_fleet(
            &mut self,
            batch: relay_core::BatchId,
            session: &SessionId,
            claims: &[relay_core::delivery::DeliveryClaim],
            _submission: &relay_core::receipts::CodexSubmission,
        ) -> Result<(), DeliverError> {
            self.reservations
                .push((batch, session.to_string(), claims.len()));
            Ok(())
        }

        fn prepare(
            &mut self,
            _batch: &PoppedBatch,
        ) -> Result<Option<relay_core::delivery::DeliverySnapshot>, DeliverError> {
            self.prepared.take().transpose()
        }
        fn pop(&mut self) -> PopOutcome {
            self.pops
                .pop_front()
                .expect("try_deliver popped more times than the test scripted")
        }

        fn ack(
            &mut self,
            batch: &PoppedBatch,
            _evidence: relay_core::receipts::DeliveryEvidence,
        ) -> bool {
            self.acked.push(batch.batch);
            true
        }

        fn ack_with_route_settlements(
            &mut self,
            batch: &PoppedBatch,
            evidence: relay_core::receipts::DeliveryEvidence,
            settlements: &[relay_core::route::RouteAttemptSettlement],
        ) -> bool {
            self.route_settlements.push(settlements.to_vec());
            self.ack(batch, evidence)
        }

        fn requeue(&mut self, batch: &PoppedBatch) {
            self.requeued.push(batch.messages.clone());
        }

        fn dead_letter(
            &mut self,
            batch: &PoppedBatch,
            _reason: relay_core::receipts::DeadLetterReason,
        ) {
            self.dead.push(batch.batch);
        }

        fn reply(&mut self, batch: &PoppedBatch, thread_id: &str, text: &str) -> bool {
            self.replies
                .push((batch.batch, thread_id.to_owned(), text.to_owned()));
            true
        }
    }

    fn deliver<H: Herdr + Deliverer>(herdr: &H, notice: Notice, inbox: &mut FakeInbox) -> Outcome {
        try_deliver(
            herdr,
            DeliveryContext {
                lead: "tl-lead",
                kind: "claude",
                pane: &"w1:p1".parse().unwrap(),
                registered_session_id: Some(&SID.parse().unwrap()),
                registered_codex_home: Some(std::path::Path::new("/registration-home")),
            },
            notice,
            false,
            inbox,
        )
    }

    #[test]
    #[trace("FR-1582-AC-1", "FR-1582-AC-4")]
    fn selected_route_attempt_is_persisted_before_submission_and_terminal_receipt() {
        let mut herdr = FakeHerdr::with_gets(vec![
            ready(AgentStatus::Idle, 10),
            ready(AgentStatus::Idle, 10),
        ]);
        herdr.route = Route::Socket;
        let mut inbox = FakeInbox::once(PopOutcome::Popped(batch("hello")));
        inbox.prepared = Some(Ok(relay_core::delivery::DeliverySnapshot {
            messages: vec![batch("hello").messages.remove(0)],
            redelivered: vec![false],
            states: vec![relay_core::delivery::AssignmentState::Unmanaged],
            recovery_orders: vec![false],
            claims: vec![Some(relay_core::delivery::DeliveryClaim {
                original_id: "original-1".into(),
                attempt_id: "attempt-1".into(),
            })],
            checked_at_ms: Some(1_800_000_000_000),
            ..Default::default()
        }));
        assert_eq!(
            deliver(&herdr, Notice::Needed, &mut inbox),
            Outcome::Delivered { messages: 1 }
        );
        assert_eq!(
            inbox.route_events,
            vec![
                (
                    "selected:R01".into(),
                    relay_core::route::RouteAttemptState::Prepared
                ),
                (
                    "submitting".into(),
                    relay_core::route::RouteAttemptState::Submitting
                ),
                (
                    "settled:Accepted".into(),
                    relay_core::route::RouteAttemptState::Accepted
                ),
                (
                    "settled:AwaitingProof".into(),
                    relay_core::route::RouteAttemptState::AwaitingProof
                ),
            ]
        );
        assert_eq!(inbox.acked, vec![relay_core::BatchId::new(7)]);
        assert_eq!(
            inbox.route_settlements,
            vec![vec![relay_core::route::RouteAttemptSettlement {
                claim: relay_core::delivery::DeliveryClaim {
                    original_id: "original-1".into(),
                    attempt_id: "attempt-1".into(),
                },
                state: relay_core::route::RouteAttemptState::Consumed,
            }]]
        );
    }

    #[test]
    fn codex_delivery_uses_each_registration_home() {
        for (lead, home) in [
            ("lead-a", std::path::Path::new("/private/home-a")),
            ("lead-b", std::path::Path::new("/private/home-b")),
        ] {
            let mut herdr = FakeHerdr::with_gets(Vec::new());
            herdr.route = Route::Codex;
            let mut inbox = FakeInbox::once(PopOutcome::Popped(batch("hello")));
            let outcome = try_deliver(
                &herdr,
                DeliveryContext {
                    lead,
                    kind: "codex",
                    pane: &"w1:p1".parse().unwrap(),
                    registered_session_id: Some(&SID.parse().unwrap()),
                    registered_codex_home: Some(home),
                },
                Notice::Needed,
                false,
                &mut inbox,
            );
            assert_eq!(outcome, Outcome::Delivered { messages: 1 });
            assert_eq!(herdr.queue_homes.borrow().as_slice(), &[home.to_path_buf()]);
        }
    }

    #[test]
    #[trace("FR-081-AC-4", "FR-081-AC-5")]
    fn final_preparation_withholding_and_failure_never_send_or_ack_on_any_route() {
        for route in [Route::Terminal, Route::Socket, Route::Codex] {
            for failure in [false, true] {
                let gets = if route == Route::Terminal {
                    vec![ready(AgentStatus::Idle, 1), ready(AgentStatus::Idle, 1)]
                } else {
                    Vec::new()
                };
                let mut herdr = FakeHerdr::with_gets(gets);
                herdr.route = route.clone();
                let mut inbox = FakeInbox::once(PopOutcome::Popped(batch("must not send")));
                inbox.prepared = Some(if failure {
                    Err(DeliverError::NotSent("authority store unavailable".into()))
                } else {
                    Ok(relay_core::delivery::DeliverySnapshot {
                        suppressed: 1,
                        ..Default::default()
                    })
                });
                let outcome = deliver(&herdr, Notice::Needed, &mut inbox);
                assert!(
                    herdr.posts.borrow().is_empty() && herdr.prompts.borrow().is_empty(),
                    "{route:?}: {outcome:?}"
                );
                assert!(inbox.acked.is_empty());
                if failure {
                    assert!(
                        inbox.requeued.is_empty(),
                        "failed/unknown preparation must not fabricate a requeue"
                    );
                    assert!(matches!(outcome, Outcome::PreparationFailed { .. }));
                } else {
                    assert_eq!(
                        outcome,
                        Outcome::Withheld {
                            suppressed: 1,
                            retained: 0
                        }
                    );
                    assert!(inbox.requeued.is_empty());
                }
            }
        }
    }

    #[test]
    #[trace("FR-081-AC-1", "FR-081-AC-5")]
    fn a_message_left_behind_a_long_turn_is_age_marked_when_the_recipient_becomes_ready() {
        let mut pending = batch("queued yesterday");
        pending.messages[0].from = "hub:work:plan".parse().unwrap();
        pending.messages[0].sent_at_ms = 1_800_000_000_000;
        let snapshot = relay_core::delivery::DeliverySnapshot {
            messages: pending.messages.clone(),
            redelivered: vec![true],
            states: vec![relay_core::delivery::AssignmentState::Unmanaged],
            checked_at_ms: Some(1_800_086_400_000),
            ..Default::default()
        };
        let mut inbox = FakeInbox::once(PopOutcome::Popped(pending));
        inbox.prepared = Some(Ok(snapshot));
        let busy = FakeHerdr::with_gets(vec![ready(AgentStatus::Working, 1)]);
        assert_eq!(
            deliver(&busy, Notice::Needed, &mut inbox),
            Outcome::SkippedWorking
        );
        assert!(
            inbox.prepared.is_some(),
            "busy check must leave the message and final preparation for later"
        );
        let ready = FakeHerdr::with_gets(vec![
            ready(AgentStatus::Idle, 2),
            ready(AgentStatus::Idle, 2),
        ]);
        assert_eq!(
            deliver(&ready, Notice::Needed, &mut inbox),
            Outcome::Delivered { messages: 1 }
        );
        let sent = &ready.prompts.borrow()[0].1;
        assert!(
            sent.contains("age 86400s")
                && sent.contains("STALE; verify current scope before acting")
        );
        assert!(sent.contains("(redelivered)"));
    }

    /// Tracing: TC-075-02
    /// ACs: FR-075-AC-2, FR-075-AC-5
    #[test]
    #[trace("FR-075-AC-2", "FR-075-AC-5")]
    fn codex_route_uses_the_daemon_without_reading_or_typing_in_the_pane() {
        let mut herdr = FakeHerdr::with_gets(Vec::new());
        herdr.route = Route::Codex;
        let mut inbox = FakeInbox::once(PopOutcome::Popped(batch("wake this session")));

        let outcome = try_deliver(
            &herdr,
            DeliveryContext {
                lead: "tl-lead",
                kind: "codex",
                pane: &"w1:p1".parse().unwrap(),
                registered_session_id: Some(&SID.parse().unwrap()),
                registered_codex_home: Some(std::path::Path::new("/registration-home")),
            },
            Notice::Needed,
            false,
            &mut inbox,
        );

        assert_eq!(outcome, Outcome::Delivered { messages: 1 });
        assert_eq!(herdr.posts.borrow().len(), 1);
        assert!(herdr.prompts.borrow().is_empty());
        assert_eq!(inbox.acked, vec![relay_core::BatchId::new(7)]);
    }

    /// Tracing: TC-075-04
    /// ACs: FR-075-AC-4
    #[test]
    #[trace("FR-075-AC-4")]
    fn codex_definite_not_sent_retains_mail_without_touching_the_composer() {
        let mut herdr = FakeHerdr::with_gets(vec![
            ready(AgentStatus::Idle, 10),
            ready(AgentStatus::Idle, 10),
        ]);
        herdr.route = Route::Codex;
        herdr.post_result = Some(DeliverError::NotSent("daemon is absent".into()));
        let mut inbox = FakeInbox::once(PopOutcome::Popped(batch("deliver safely")));

        let outcome = try_deliver(
            &herdr,
            DeliveryContext {
                lead: "tl-lead",
                kind: "codex",
                pane: &"w1:p1".parse().unwrap(),
                registered_session_id: Some(&SID.parse().unwrap()),
                registered_codex_home: Some(std::path::Path::new("/registration-home")),
            },
            Notice::Needed,
            false,
            &mut inbox,
        );

        assert!(matches!(
            outcome,
            Outcome::SocketNotSent { requeued: 1, .. }
        ));
        assert_eq!(herdr.posts.borrow().len(), 1);
        assert!(herdr.prompts.borrow().is_empty());
        assert!(inbox.acked.is_empty());
        assert_eq!(inbox.requeued.len(), 1);
        assert_eq!(inbox.requeued[0].len(), 1);
    }

    #[test]
    #[trace("FR-075-AC-1", "FR-075-AC-4")]
    fn native_failures_never_read_or_write_terminal_input_even_when_terminal_is_blocked() {
        for blocked in [false, true] {
            for reason in [
                "socket absent",
                "dangling symlink",
                "protocol incompatible",
                "request rejected",
            ] {
                let mut herdr = FakeHerdr::with_gets(Vec::new());
                herdr.route = Route::Codex;
                herdr.post_result = Some(DeliverError::NotSent(reason.into()));
                let mut inbox = FakeInbox::once(PopOutcome::Popped(batch("preserve the draft")));
                let outcome = try_deliver(
                    &herdr,
                    DeliveryContext {
                        lead: "lead",
                        kind: "codex",
                        pane: &"w1:p1".parse().unwrap(),
                        registered_session_id: Some(&SID.parse().unwrap()),
                        registered_codex_home: Some(std::path::Path::new("/registration-home")),
                    },
                    Notice::Needed,
                    blocked,
                    &mut inbox,
                );
                assert!(
                    matches!(outcome, Outcome::SocketNotSent { requeued: 1, .. }),
                    "{outcome:?}"
                );
                assert!(herdr.prompts.borrow().is_empty());
                assert!(inbox.acked.is_empty());
                assert_eq!(inbox.requeued.len(), 1);
            }
        }
    }

    /// Tracing: TC-075-04
    /// ACs: FR-075-AC-4
    #[test]
    #[trace("FR-075-AC-4")]
    fn codex_ambiguous_submission_never_falls_back_to_terminal_input() {
        let mut herdr = FakeHerdr::with_gets(Vec::new());
        herdr.route = Route::Codex;
        herdr.post_result = Some(DeliverError::Ambiguous("response was lost".into()));
        let mut inbox = FakeInbox::once(PopOutcome::Popped(batch("do not duplicate")));

        let outcome = try_deliver(
            &herdr,
            DeliveryContext {
                lead: "tl-lead",
                kind: "codex",
                pane: &"w1:p1".parse().unwrap(),
                registered_session_id: Some(&SID.parse().unwrap()),
                registered_codex_home: Some(std::path::Path::new("/registration-home")),
            },
            Notice::Needed,
            false,
            &mut inbox,
        );

        assert!(matches!(outcome, Outcome::SocketAmbiguous { .. }));
        assert_eq!(herdr.posts.borrow().len(), 1);
        assert!(herdr.prompts.borrow().is_empty());
        assert!(inbox.acked.is_empty() && inbox.requeued.is_empty());
    }

    /// Tracing: TC-075-03
    /// ACs: FR-075-AC-3
    #[test]
    #[trace("FR-075-AC-3")]
    fn codex_reconciliation_hold_prevents_another_inbox_pop() {
        let mut herdr = FakeHerdr::with_gets(Vec::new());
        herdr.route = Route::Codex;
        herdr.holds = true;
        let mut inbox = FakeInbox::none();

        let outcome = try_deliver(
            &herdr,
            DeliveryContext {
                lead: "tl-lead",
                kind: "codex",
                pane: &"w1:p1".parse().unwrap(),
                registered_session_id: Some(&SID.parse().unwrap()),
                registered_codex_home: Some(std::path::Path::new("/registration-home")),
            },
            Notice::Needed,
            false,
            &mut inbox,
        );

        assert_eq!(outcome, Outcome::SocketHeldQuiet);
        assert!(inbox.acked.is_empty() && inbox.requeued.is_empty());
        assert!(herdr.posts.borrow().is_empty() && herdr.prompts.borrow().is_empty());
    }

    #[test]
    fn idle_lead_is_delivered_to() {
        let herdr = FakeHerdr::with_gets(vec![
            ready(AgentStatus::Idle, 10),
            ready(AgentStatus::Idle, 10),
        ]);
        let mut inbox = FakeInbox::once(PopOutcome::Popped(batch("hi")));
        let outcome = deliver(&herdr, Notice::Needed, &mut inbox);
        assert_eq!(outcome, Outcome::Delivered { messages: 1 });
        assert!(inbox.requeued.is_empty());
        assert_eq!(inbox.acked, vec![relay_core::BatchId::new(7)]);
        assert_eq!(
            herdr.prompts.into_inner(),
            vec![(
                "w1:p1".to_owned(),
                "[ix-relay] from qsl-lead: hi".to_owned()
            )]
        );
    }

    /// Tracing: TC-044-05
    /// ACs: FR-044-AC-5
    ///
    /// A batch a transport reports held stays in flight: not acknowledged, not
    /// requeued, and the operator is told once, on the first tick of the episode.
    #[test]
    fn tc_044_05_a_held_batch_stays_in_flight_and_notifies_once_per_episode() {
        let held = |notice| {
            let mut herdr = FakeHerdr::with_gets(vec![
                ready(AgentStatus::Idle, 10),
                ready(AgentStatus::Idle, 10),
            ]);
            herdr.route = Route::Socket;
            herdr.held = Some("bypass".into());
            let mut inbox = FakeInbox::once(PopOutcome::Popped(batch("hi")));
            let outcome = deliver(&herdr, notice, &mut inbox);
            assert!(inbox.acked.is_empty() && inbox.requeued.is_empty());
            assert!(
                herdr.prompts.borrow().is_empty(),
                "no other transport is tried"
            );
            (outcome, herdr)
        };
        let (first, herdr) = held(Notice::Needed);
        assert_eq!(
            first,
            Outcome::SocketHeld {
                why: "bypass".into(),
                notified: true
            }
        );
        let notes = herdr.notifies.borrow();
        assert_eq!(notes.len(), 1);
        assert!(notes[0].0.contains("bypass mode"), "{notes:?}");
        assert!(notes[0].1.contains("crossSessionInbound"), "{notes:?}");
        assert_eq!(first.episode(), Some(EpisodeKind::SocketHeld));
        let (again, herdr) = held(Notice::Done);
        assert_eq!(
            again,
            Outcome::SocketHeld {
                why: "bypass".into(),
                notified: false
            }
        );
        assert!(herdr.notifies.borrow().is_empty());
    }

    /// Tracing: TC-044-05
    /// ACs: FR-044-AC-5
    ///
    /// While the transport holds mail for a lead nothing is popped for it: the
    /// mail waits in the inbox, and no other transport is tried.
    #[test]
    fn tc_044_05_a_lead_the_transport_holds_has_nothing_popped() {
        let mut herdr = FakeHerdr::with_gets(vec![
            ready(AgentStatus::Idle, 10),
            ready(AgentStatus::Idle, 10),
        ]);
        herdr.route = Route::Socket;
        herdr.holds = true;
        // `none()` panics on a pop: any pop fails the test.
        let outcome = deliver(&herdr, Notice::Needed, &mut FakeInbox::none());
        assert_eq!(outcome, Outcome::SocketHeldQuiet);
        assert_eq!(outcome.episode(), Some(EpisodeKind::SocketHeld));
        assert!(herdr.prompts.borrow().is_empty() && herdr.notifies.borrow().is_empty());
    }

    /// Tracing: TC-044-05
    /// ACs: FR-044-AC-5
    ///
    /// A batch the transport defers goes back to the front unmarked: not
    /// acknowledged, not typed by another transport, no notification.
    #[test]
    fn tc_044_05_a_deferred_batch_is_requeued_without_herdr_and_without_a_redelivery() {
        let mut herdr = FakeHerdr::with_gets(vec![
            ready(AgentStatus::Idle, 10),
            ready(AgentStatus::Idle, 10),
        ]);
        herdr.route = Route::Socket;
        herdr.deferred = true;
        let mut inbox = FakeInbox::once(PopOutcome::Popped(batch("hi")));
        let outcome = deliver(&herdr, Notice::Needed, &mut inbox);
        assert_eq!(
            outcome,
            Outcome::SocketDeferred {
                requeued: 1,
                why: "held".into()
            }
        );
        assert_eq!(inbox.requeued.len(), 1);
        assert!(inbox.acked.is_empty());
        assert!(herdr.prompts.borrow().is_empty() && herdr.notifies.borrow().is_empty());
    }

    /// Tracing: TC-044-14
    /// ACs: FR-044-AC-14
    ///
    /// A batch the transport postpones (its time this tick is spent) is put back with no
    /// episode and no notification, so it never marks the lead notified: when the next
    /// tick finds the mail held (bypass mode) the notification is still sent, once.
    #[test]
    fn tc_044_14_a_postponed_batch_does_not_swallow_the_bypass_notification() {
        let name: relay_core::AgentName = "tl-lead".parse().unwrap();
        let mut episodes = crate::episodes::Episodes::default();
        let now = std::time::Instant::now();
        let mut herdr = FakeHerdr::with_gets(vec![
            ready(AgentStatus::Idle, 10),
            ready(AgentStatus::Idle, 10),
        ]);
        herdr.route = Route::Socket;
        herdr.postponed = true;
        let mut inbox = FakeInbox::once(PopOutcome::Popped(batch("hi")));
        let first = deliver(&herdr, episodes.notice(&name, now), &mut inbox);
        assert_eq!(first, Outcome::SocketPostponed { requeued: 1 });
        assert_eq!(first.episode(), None, "no episode");
        assert!(herdr.notifies.borrow().is_empty(), "no notification");
        assert!(
            !first
                .log_line("tl-lead", &"w1:p1".parse().unwrap())
                .contains("held")
        );
        assert!(inbox.acked.is_empty());
        assert_eq!(inbox.requeued.len(), 1);
        episodes.observe(&name, first.episode());
        // The next tick: held. Nobody was told yet, so the notice is still needed.
        let mut herdr = FakeHerdr::with_gets(vec![
            ready(AgentStatus::Idle, 10),
            ready(AgentStatus::Idle, 10),
        ]);
        herdr.route = Route::Socket;
        herdr.held = Some("bypass".into());
        let mut inbox = FakeInbox::once(PopOutcome::Popped(batch("hi")));
        let second = deliver(&herdr, episodes.notice(&name, now), &mut inbox);
        assert_eq!(
            second,
            Outcome::SocketHeld {
                why: "bypass".into(),
                notified: true
            }
        );
        assert_eq!(herdr.notifies.borrow().len(), 1, "exactly one notification");
    }

    /// Tracing: TC-044-03
    /// ACs: FR-044-AC-3
    ///
    /// The transport is told whom the batch is for: the lead, the session it
    /// registered under and the sender addresses.
    #[test]
    fn tc_044_03_the_transport_is_told_the_lead_the_session_and_the_senders() {
        let herdr = FakeHerdr::with_gets(vec![
            ready(AgentStatus::Idle, 10),
            ready(AgentStatus::Idle, 10),
        ]);
        let mut inbox = FakeInbox::once(PopOutcome::Popped(batch("hi")));
        deliver(&herdr, Notice::Needed, &mut inbox);
        assert_eq!(
            *herdr.targets.borrow(),
            [(
                "tl-lead".to_owned(),
                Some(SID.to_owned()),
                "qsl-lead".to_owned()
            )]
        );
    }

    #[test]
    fn done_lead_is_also_delivered_to() {
        let herdr = FakeHerdr::with_gets(vec![
            ready(AgentStatus::Done, 3),
            ready(AgentStatus::Done, 3),
        ]);
        let mut inbox = FakeInbox::once(PopOutcome::Popped(batch("hi")));
        let outcome = deliver(&herdr, Notice::Needed, &mut inbox);
        assert_eq!(outcome, Outcome::Delivered { messages: 1 });
    }

    #[test]
    fn working_lead_is_skipped_without_a_second_get() {
        let herdr = FakeHerdr::with_gets(vec![ready(AgentStatus::Working, 5)]);
        let outcome = deliver(&herdr, Notice::Needed, &mut FakeInbox::none());
        assert_eq!(outcome, Outcome::SkippedWorking);
    }

    #[test]
    #[trace("FR-014-AC-5")]
    fn working_native_input_is_submitted_once_without_interrupting() {
        let mut herdr = FakeHerdr::with_gets(vec![
            ready(AgentStatus::Working, 5),
            ready(AgentStatus::Working, 5),
        ]);
        herdr.midturn = true;
        let mut inbox = FakeInbox::once(PopOutcome::Popped(batch("direct order")));
        assert_eq!(
            deliver(&herdr, Notice::Needed, &mut inbox),
            Outcome::Delivered { messages: 1 }
        );
        assert_eq!(
            *herdr.prompts.borrow(),
            [(
                "w1:p1".into(),
                "[ix-relay] from qsl-lead: direct order".into()
            )]
        );
        assert_eq!(inbox.acked.len(), 1);
        assert!(inbox.requeued.is_empty());
    }

    /// Opt-in acceptance fixture. The caller must create its own scratch session
    /// and supply its pane, genuine session id, kind and unique canary text.
    #[test]
    #[ignore = "requires an explicitly selected scratch Herdr session in a running turn"]
    #[trace("FR-014-AC-5")]
    fn live_native_midturn_delivery() {
        let pane: PaneId = std::env::var("IX_RELAY_LIVE_PANE")
            .unwrap()
            .parse()
            .unwrap();
        let session: SessionId = std::env::var("IX_RELAY_LIVE_SESSION")
            .unwrap()
            .parse()
            .unwrap();
        let kind = std::env::var("IX_RELAY_LIVE_KIND").unwrap();
        let text = std::env::var("IX_RELAY_LIVE_MESSAGE").unwrap();
        let herdr = crate::socket::Routed::herdr_only(crate::herdr::RealHerdr::default());
        assert!(herdr.accepts_midturn_input(&kind));
        let before = herdr.get(&pane).unwrap().unwrap();
        assert_eq!(before.session_id.as_ref(), Some(&session));
        assert_eq!(before.status, AgentStatus::Working);
        let mut inbox = FakeInbox::once(PopOutcome::Popped(batch(&text)));
        let outcome = try_deliver(
            &herdr,
            DeliveryContext {
                lead: "scratch",
                kind: &kind,
                pane: &pane,
                registered_session_id: Some(&session),
                registered_codex_home: Some(std::path::Path::new("/registration-home")),
            },
            Notice::Needed,
            false,
            &mut inbox,
        );
        assert_eq!(outcome, Outcome::Delivered { messages: 1 });
        assert_eq!(inbox.acked.len(), 1);
        println!(
            "native input submitted: kind={kind} pane={pane} session={session}; consumption must be checked in the transcript"
        );
    }

    #[test]
    #[trace("FR-014-AC-1", "FR-014-AC-5")]
    fn native_input_still_refuses_changed_session_state_and_dialogs() {
        for second in [
            ready_with_session(AgentStatus::Working, 5, Some("replacement")),
            ready(AgentStatus::Working, 6),
            ready(AgentStatus::Blocked, 5),
            ready(AgentStatus::Unknown, 5),
        ] {
            let mut herdr = FakeHerdr::with_gets(vec![ready(AgentStatus::Working, 5), second]);
            herdr.midturn = true;
            deliver(&herdr, Notice::Needed, &mut FakeInbox::none());
            assert!(herdr.prompts.borrow().is_empty());
        }
        let mut herdr = FakeHerdr::with_gets(vec![ready(AgentStatus::Blocked, 5)]);
        herdr.midturn = true;
        assert_eq!(
            deliver(&herdr, Notice::Needed, &mut FakeInbox::none()),
            Outcome::SkippedBlocked
        );
    }

    #[test]
    fn unknown_status_is_logged_distinctly_from_working() {
        let herdr = FakeHerdr::with_gets(vec![ready(AgentStatus::Unknown, 5)]);
        let outcome = deliver(&herdr, Notice::Needed, &mut FakeInbox::none());
        assert_eq!(outcome, Outcome::SkippedUnknown);
        assert_ne!(
            outcome.log_line("tl-lead", &"w1:p1".parse().unwrap()),
            Outcome::SkippedWorking.log_line("tl-lead", &"w1:p1".parse().unwrap())
        );
    }

    #[test]
    fn blocked_lead_notifies_once_per_episode() {
        let herdr = FakeHerdr::with_gets(vec![ready(AgentStatus::Blocked, 1)]);
        let outcome = deliver(&herdr, Notice::Needed, &mut FakeInbox::none());
        assert_eq!(outcome, Outcome::SkippedBlocked);
        assert_eq!(herdr.notifies.borrow().len(), 1);

        // Second tick of the same episode: already notified, so no second call.
        let herdr = FakeHerdr::with_gets(vec![ready(AgentStatus::Blocked, 1)]);
        let outcome = deliver(&herdr, Notice::Done, &mut FakeInbox::none());
        assert_eq!(outcome, Outcome::SkippedBlocked);
        assert!(herdr.notifies.borrow().is_empty());
    }

    /// Tracing: TC-N003-M-06 (NFR-003-M-6). Evidence: unit test.
    #[test]
    fn a_blocked_lead_whose_notification_retry_is_not_due_does_not_call_herdr() {
        let herdr = FakeHerdr::with_gets(vec![ready(AgentStatus::Blocked, 1)]);
        let outcome = deliver(&herdr, Notice::RetryLater, &mut FakeInbox::none());
        assert_eq!(outcome, Outcome::NotifyPending);
        assert!(herdr.notifies.borrow().is_empty());
    }

    #[test]
    fn seq_change_between_checks_skips_without_popping() {
        let herdr = FakeHerdr::with_gets(vec![
            ready(AgentStatus::Idle, 10),
            ready(AgentStatus::Working, 11),
        ]);
        let outcome = deliver(&herdr, Notice::Needed, &mut FakeInbox::none());
        assert_eq!(outcome, Outcome::SkippedSeqChanged);
    }

    #[test]
    fn prompt_rejected_before_input_is_requeued_in_order() {
        let mut herdr = FakeHerdr::with_gets(vec![
            ready(AgentStatus::Idle, 10),
            ready(AgentStatus::Idle, 10),
        ]);
        herdr.prompt_result = Err(ProcessError::Reported {
            code: "agent_blocked".into(),
            message: "blocked".into(),
        });
        let b = batch("hi");
        let expected_messages = b.messages.clone();
        let mut inbox = FakeInbox::once(PopOutcome::Popped(b));
        let outcome = deliver(&herdr, Notice::Needed, &mut inbox);
        assert_eq!(
            outcome,
            Outcome::PromptRejected {
                requeued: 1,
                error: DeliverError::NotSent(
                    ProcessError::Reported {
                        code: "agent_blocked".into(),
                        message: "blocked".into(),
                    }
                    .to_string()
                ),
            }
        );
        assert_eq!(inbox.requeued, vec![expected_messages]);
        // agent_blocked is a submission rejection, not a "the lead is
        // blocked" episode; no notification for it here.
        assert!(herdr.notifies.borrow().is_empty());
    }

    #[test]
    fn prompt_ambiguous_failure_is_not_requeued_and_notifies() {
        let mut herdr = FakeHerdr::with_gets(vec![
            ready(AgentStatus::Idle, 10),
            ready(AgentStatus::Idle, 10),
        ]);
        herdr.prompt_result = Err(ProcessError::Timeout {
            program: "herdr".into(),
            secs: 10,
        });
        let mut inbox = FakeInbox::once(PopOutcome::Popped(batch("hi")));
        let outcome = deliver(&herdr, Notice::Needed, &mut inbox);
        assert_eq!(
            outcome,
            Outcome::PromptAmbiguous {
                error: DeliverError::Ambiguous(
                    ProcessError::Timeout {
                        program: "herdr".into(),
                        secs: 10,
                    }
                    .to_string()
                ),
                notified: true,
            }
        );
        assert!(
            inbox.requeued.is_empty(),
            "ambiguous failures are never requeued"
        );
        assert_eq!(herdr.notifies.borrow().len(), 1);
    }

    #[test]
    fn spawn_failure_on_prompt_is_also_requeued() {
        let mut herdr = FakeHerdr::with_gets(vec![
            ready(AgentStatus::Idle, 10),
            ready(AgentStatus::Idle, 10),
        ]);
        herdr.prompt_result = Err(ProcessError::Spawn {
            program: "herdr".into(),
            reason: "enoent".into(),
        });
        let mut inbox = FakeInbox::once(PopOutcome::Popped(batch("hi")));
        let outcome = deliver(&herdr, Notice::Needed, &mut inbox);
        assert_eq!(
            outcome,
            Outcome::PromptRejected {
                requeued: 1,
                error: DeliverError::NotSent(
                    ProcessError::Spawn {
                        program: "herdr".into(),
                        reason: "enoent".into(),
                    }
                    .to_string()
                ),
            }
        );
        assert_eq!(inbox.requeued.len(), 1);
    }

    #[test]
    fn no_agent_in_the_pane_is_reported_and_never_pops() {
        let herdr = FakeHerdr::with_gets(vec![Ok(None)]);
        let outcome = deliver(&herdr, Notice::Needed, &mut FakeInbox::none());
        assert_eq!(outcome, Outcome::NoAgent);
    }

    #[test]
    fn get_error_is_reported() {
        let timeout = ProcessError::Timeout {
            program: "herdr".into(),
            secs: 10,
        };
        let herdr = FakeHerdr::with_gets(vec![Err(timeout.clone())]);
        let outcome = deliver(&herdr, Notice::Needed, &mut FakeInbox::none());
        assert_eq!(outcome, Outcome::GetFailed(timeout));
    }

    #[test]
    fn race_with_the_hook_emptying_the_inbox_is_reported() {
        let herdr = FakeHerdr::with_gets(vec![
            ready(AgentStatus::Idle, 10),
            ready(AgentStatus::Idle, 10),
        ]);
        let outcome = deliver(
            &herdr,
            Notice::Needed,
            &mut FakeInbox::once(PopOutcome::Empty),
        );
        assert_eq!(outcome, Outcome::RaceEmptied);
        assert!(herdr.prompts.borrow().is_empty());
    }

    #[test]
    fn pop_failure_is_reported_distinctly_from_a_race() {
        let herdr = FakeHerdr::with_gets(vec![
            ready(AgentStatus::Idle, 10),
            ready(AgentStatus::Idle, 10),
        ]);
        let mut inbox = FakeInbox::once(PopOutcome::Failed("redis: connection refused".into()));
        let outcome = deliver(&herdr, Notice::Needed, &mut inbox);
        assert_eq!(
            outcome,
            Outcome::PopFailed("redis: connection refused".into())
        );
        assert_ne!(outcome, Outcome::RaceEmptied);
        assert!(herdr.prompts.borrow().is_empty());
    }

    #[test]
    fn mismatched_session_id_is_stale_and_never_gets() {
        let herdr = FakeHerdr::with_gets(vec![ready_with_session(
            AgentStatus::Idle,
            10,
            Some("other-sess"),
        )]);
        let outcome = deliver(&herdr, Notice::Needed, &mut FakeInbox::none());
        assert_eq!(outcome, Outcome::StaleRegistration);

        // The same stale registration on the next tick is the same outcome; the
        // caller's episode tracking, not this function, keeps it out of the log.
        let herdr = FakeHerdr::with_gets(vec![ready_with_session(
            AgentStatus::Idle,
            10,
            Some("other-sess"),
        )]);
        let outcome = deliver(&herdr, Notice::Needed, &mut FakeInbox::none());
        assert_eq!(outcome, Outcome::StaleRegistration);
    }

    #[test]
    fn missing_session_id_on_either_side_is_also_stale() {
        let herdr = FakeHerdr::with_gets(vec![ready_with_session(AgentStatus::Idle, 10, None)]);
        let outcome = deliver(&herdr, Notice::Needed, &mut FakeInbox::none());
        assert_eq!(outcome, Outcome::StaleRegistration);

        let herdr = FakeHerdr::with_gets(vec![ready(AgentStatus::Idle, 10)]);
        let outcome = try_deliver(
            &herdr,
            DeliveryContext {
                lead: "tl-lead",
                kind: "claude",
                pane: &"w1:p1".parse().unwrap(),
                registered_session_id: None,
                registered_codex_home: None,
            },
            Notice::Needed,
            false,
            &mut FakeInbox::none(),
        );
        assert_eq!(outcome, Outcome::StaleRegistration);
    }
}
