//! Native topology observations for M16, with historical move diagnostics.
//!
//! Registration, address, fence and custody changes belong to the registration
//! owner and its atomic machine commit. The legacy diagnostic readers remain
//! available, but this adapter does not publish a second lifecycle stream.

use std::collections::BTreeMap;

use ix_trace_rs::implements;
use redis::{Commands, streams::StreamRangeReply};

use super::{Relay, Result};
use crate::{
    OpenShellRecipient,
    address::Place,
    ids::PaneId,
    machine::{EvidenceGap, RegistrationStatus, Rejection, RejectionCode},
    message::Registration,
    moves::{MoveEvent, MoveKind, PaneReplaced},
    name::AgentName,
    native_start::RegistrationObservationKind,
    registration::State,
};

/// What [`Relay::recent_moves`] read: usable historical events and unreadable entries.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Moves {
    /// The events, newest first.
    pub entries: Vec<MoveEvent>,
    /// Entries with a missing field or a record that does not decode.
    pub unreadable: usize,
}

/// What [`Relay::panes_replaced`] read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PanesReplaced {
    /// The historical markers, by the lead's bus name.
    pub found: BTreeMap<AgentName, PaneReplaced>,
    /// Markers that do not decode.
    pub unreadable: usize,
}

/// The committed place readback returned by [`Relay::refresh_place`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaceRefresh {
    /// No matching registration changed to the requested place.
    Unchanged,
    /// The exact M16 generation committed the requested place.
    Refreshed,
    /// The exact M16 generation committed a label change. This returned
    /// diagnostic does not append to the historical moves stream.
    Renamed(Box<MoveEvent>),
}

impl Relay {
    /// Submit a topology observation to M16. The caller's timestamp is only
    /// diagnostic metadata; it cannot renew a lease or issue a generation.
    /// A successful return requires the exact generation's committed readback.
    #[implements("FR-1576-AC-1", "FR-1576-AC-4")]
    pub fn refresh_place(
        &mut self,
        name: &AgentName,
        place: &Place,
        _at_ms: i64,
        record: bool,
    ) -> Result<PlaceRefresh> {
        let Some(seen) = self.machine_metadata(name)? else {
            return Ok(PlaceRefresh::Unchanged);
        };
        let mut observed = seen.clone();
        observed.place = Some(place.clone());
        if crate::registration::same_location_projection(&seen, &observed)? {
            return Ok(PlaceRefresh::Unchanged);
        }
        let before = self.registration_for_queue(name)?;
        self.normalize_registration_observation(RegistrationObservationKind::Topology, &observed)?;
        if !self.committed_place(&before, &observed)? {
            return Ok(PlaceRefresh::Unchanged);
        }
        let relabelled = seen
            .place
            .as_ref()
            .is_some_and(|old| old.workspace != place.workspace || old.tab != place.tab);
        if record
            && relabelled
            && let Some(diagnostic) = self.committed_move(&observed, MoveKind::Rename)?
        {
            return Ok(PlaceRefresh::Renamed(Box::new(diagnostic)));
        }
        Ok(PlaceRefresh::Refreshed)
    }

    /// Submit exact native placement recovery to the owner. A stored provider
    /// handle is compared for identity only; it is not M26 or home authority.
    #[implements("FR-1576-AC-1", "FR-1576-AC-4", "FR-19430-AC-1")]
    pub fn restore_openshell_place(
        &mut self,
        seen: &Registration,
        recipient: &OpenShellRecipient,
        place: &Place,
    ) -> Result<bool> {
        let address = recipient.validate()?;
        if seen.place.is_some()
            || seen.session_id.as_ref().map(crate::SessionId::as_str)
                != Some(recipient.thread_id.as_str())
            || seen.name != AgentName::for_session(&seen.machine, &recipient.thread_id.parse()?)
            || address.server() != seen.machine.as_str()
            || place.tab_address(&seen.machine) != address
        {
            return Ok(false);
        }
        if let Some(current) = self.machine_metadata(&seen.name)?
            && current != *seen
        {
            return Ok(false);
        }
        if let Some(current) = self.openshell_recipient(&seen.name)?
            && current != *recipient
        {
            return Ok(false);
        }
        let before = self.registration_for_queue(&seen.name)?;
        let mut observed = seen.clone();
        observed.place = Some(place.clone());
        self.normalize_registration_observation(RegistrationObservationKind::Topology, &observed)?;
        self.committed_place(&before, &observed)
    }

    /// Report loss of the exact registration's topology to M16. The owner
    /// decides whether it holds new attempts; cached metadata is not erased.
    #[implements("FR-1576-AC-1", "FR-1576-AC-4")]
    pub fn invalidate_place(&mut self, seen: &Registration) -> Result<bool> {
        if seen.place.is_none() {
            return Ok(false);
        }
        if let Some(current) = self.machine_metadata(&seen.name)?
            && current != *seen
        {
            return Ok(false);
        }
        let before = self.registration_for_queue(&seen.name)?;
        let mut observed = seen.clone();
        observed.place = None;
        self.normalize_registration_observation(RegistrationObservationKind::Topology, &observed)?;
        let after = self.registration_for_queue(&seen.name)?;
        Ok(same_changed_generation(&before, &after)
            && after.is_some_and(|state| state.binding.status == RegistrationStatus::Unverified))
    }

    /// Submit the genuine same-session pane observation to M16. This does not
    /// stamp freshness, clear a replacement fence, move mail, or publish a
    /// directory. The returned diagnostic describes an exact committed readback;
    /// durable move diagnostics must be projected by the M16 commit/outbox owner.
    #[implements("FR-1576-AC-1", "FR-1576-AC-4", "FR-043-AC-4")]
    pub fn relink_pane(
        &mut self,
        seen: &Registration,
        to: &PaneId,
        place: &Place,
        _at_ms: i64,
    ) -> Result<Option<MoveEvent>> {
        if seen.session_id.is_none() || seen.herdr_pane.as_ref() == Some(to) {
            return Ok(None);
        }
        if let Some(current) = self.machine_metadata(&seen.name)?
            && current != *seen
        {
            return Ok(None);
        }
        let before = self.registration_for_queue(&seen.name)?;
        let mut observed = seen.clone();
        observed.herdr_pane = Some(to.clone());
        observed.place = Some(place.clone());
        self.normalize_registration_observation(RegistrationObservationKind::Topology, &observed)?;
        if !self.committed_place(&before, &observed)? {
            return Ok(None);
        }
        self.committed_move(&observed, MoveKind::Relink)
    }

    fn committed_move(
        &mut self,
        observed: &Registration,
        kind: MoveKind,
    ) -> Result<Option<MoveEvent>> {
        Ok(self
            .registration_move_diagnostics(0, 1000)?
            .0
            .into_iter()
            .find(|diagnostic| {
                diagnostic.lead == observed.name
                    && diagnostic.kind == kind
                    && diagnostic.pane == observed.herdr_pane
                    && diagnostic.new_place == observed.place
            }))
    }

    /// Check the owning record and metadata without turning an accepted
    /// no-effect observation into a claim that the requested move happened.
    fn committed_place(&mut self, before: &Option<State>, observed: &Registration) -> Result<bool> {
        let after = self.registration_for_queue(&observed.name)?;
        if !same_changed_generation(before, &after) {
            return Ok(false);
        }
        let Some(after) = after else {
            return Ok(false);
        };
        if after.binding.status != RegistrationStatus::Live
            || after.fence.is_some()
            || observed.full_address().as_ref() != Some(&after.binding.address)
            || crate::registration::pane_projection(observed)? != after.pane
        {
            return Ok(false);
        }
        Ok(self
            .machine_metadata(&observed.name)?
            .is_some_and(|metadata| {
                metadata.name == observed.name
                    && metadata.machine == observed.machine
                    && metadata.session_id == observed.session_id
                    && crate::registration::same_location_projection(&metadata, observed)
                        == Ok(true)
            }))
    }

    /// Up to `max` historical events from the moves stream, newest first.
    pub fn recent_moves(&mut self, max: usize) -> Result<Moves> {
        let reply: StreamRangeReply =
            self.conn
                .xrevrange_count(self.keys.health_moves_key(), "+", "-", max)?;
        let mut moves = moves_of(&reply);
        moves
            .entries
            .extend(self.registration_move_diagnostics(0, max)?.0);
        moves
            .entries
            .sort_by_key(|entry| std::cmp::Reverse(entry.at_ms));
        moves.entries.dedup();
        moves.entries.truncate(max);
        Ok(moves)
    }

    /// Historical events at or after `since_ms`, newest first, and whether
    /// more than `max` stream entries matched.
    pub fn moves_since(&mut self, since_ms: i64, max: usize) -> Result<(Moves, bool)> {
        let start = since_ms.max(0).to_string();
        let reply: StreamRangeReply = self.conn.xrevrange_count(
            self.keys.health_moves_key(),
            "+",
            &start,
            max.saturating_add(1),
        )?;
        let mut moves = moves_of(&reply);
        let (committed, more_committed) =
            self.registration_move_diagnostics(since_ms, max.saturating_add(1))?;
        moves.entries.extend(committed);
        moves
            .entries
            .sort_by_key(|entry| std::cmp::Reverse(entry.at_ms));
        moves.entries.dedup();
        let more = reply.ids.len() > max || more_committed || moves.entries.len() > max;
        if more {
            moves.entries.truncate(max.saturating_sub(moves.unreadable));
        }
        Ok((moves, more))
    }

    /// Submit a replaced-pane finding to the actual topology owner. A pane or
    /// last-seen timestamp cannot identify a successor or authorize a fence.
    /// Historical markers are read separately; their production belongs in the
    /// same M16 commit/outbox as the actual replacement intent.
    #[implements("FR-1576-AC-1", "FR-1576-AC-4")]
    pub fn mark_pane_replaced(&mut self, name: &AgentName, found: &PaneReplaced) -> Result<bool> {
        let Some(seen) = self.machine_metadata(name)? else {
            return Err(missing_observation());
        };
        if !found.describes(&seen) {
            return Ok(false);
        }
        self.normalize_registration_observation(RegistrationObservationKind::Topology, &seen)?;
        Ok(self
            .registration_replaced_marker(name)?
            .flatten()
            .is_some_and(|marker| {
                marker.pane == found.pane && marker.seen_last_seen_ms == found.seen_last_seen_ms
            }))
    }

    /// Submit current topology for owner-qualified revalidation/cancellation.
    /// This call cannot clear an M16 fence or delete a historical diagnostic on
    /// the strength of an Alive classification or a lead name.
    #[implements("FR-1576-AC-1", "FR-1576-AC-4")]
    pub fn clear_pane_replaced(&mut self, name: &AgentName) -> Result<bool> {
        let Some(seen) = self.machine_metadata(name)? else {
            return Err(missing_observation());
        };
        self.normalize_registration_observation(RegistrationObservationKind::Topology, &seen)?;
        Ok(self.registration_replaced_marker(name)? == Some(None))
    }

    /// Read historical replaced-pane markers. No marker grants lifecycle or
    /// delivery authority; malformed values remain diagnostic unreadable entries.
    pub fn panes_replaced(&mut self, names: &[&AgentName]) -> Result<PanesReplaced> {
        let mut out = PanesReplaced::default();
        if names.is_empty() {
            return Ok(out);
        }
        let keys: Vec<String> = names
            .iter()
            .map(|n| self.keys.health_replaced_key(n))
            .collect();
        let raws: Vec<Option<Vec<u8>>> = redis::cmd("MGET").arg(&keys).query(&mut self.conn)?;
        for (name, raw) in names.iter().zip(raws) {
            if let Some(marker) = self.registration_replaced_marker(name)? {
                if let Some(marker) = marker {
                    out.found.insert((*name).clone(), marker);
                }
                continue;
            }
            let Some(raw) = raw else {
                continue;
            };
            match serde_json::from_slice::<PaneReplaced>(&raw) {
                Ok(marker) => {
                    out.found.insert((*name).clone(), marker);
                }
                Err(_) => out.unreadable += 1,
            }
        }
        Ok(out)
    }
}

fn same_changed_generation(before: &Option<State>, after: &Option<State>) -> bool {
    match (before, after) {
        (Some(before), Some(after)) => {
            before.binding.identity == after.binding.identity
                && before.binding.native == after.binding.native
                && before.binding.queue == after.binding.queue
                && after.binding.revision > before.binding.revision
        }
        _ => false,
    }
}

fn missing_observation() -> crate::Error {
    let mut rejection = Rejection::new(
        RejectionCode::EvidenceUnknown,
        "topology observation has no owning M16 registration metadata",
    );
    rejection.gaps.push(EvidenceGap {
        cause: "registration_owner_metadata_unavailable".into(),
        owner: "M16 registration and M26 native execution owner".into(),
        subject: None,
    });
    rejection.into()
}

#[cfg(test)]
fn move_diagnostic(
    before: &Registration,
    after: &Registration,
    kind: MoveKind,
    at_ms: i64,
) -> MoveEvent {
    MoveEvent {
        lead: before.name.clone(),
        machine: before.machine.clone(),
        kind,
        session_id: before.session_id.clone(),
        previous_pane: if kind == MoveKind::Relink {
            before.herdr_pane.clone()
        } else {
            None
        },
        pane: after.herdr_pane.clone(),
        old_place: before.place.clone(),
        new_place: after.place.clone(),
        at_ms,
    }
}

fn moves_of(reply: &StreamRangeReply) -> Moves {
    let mut entries = Vec::with_capacity(reply.ids.len());
    let mut unreadable = 0;
    for entry in &reply.ids {
        match entry
            .get::<String>("rec")
            .and_then(|rec| serde_json::from_str::<MoveEvent>(&rec).ok())
        {
            Some(event) => entries.push(event),
            None => unreadable += 1,
        }
    }
    Moves {
        entries,
        unreadable,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test fixtures")]
mod tests {
    use std::{num::NonZeroUsize, time::Duration};

    use ix_trace_rs::trace;

    use super::*;
    use crate::{Claim, Message, Popper, Target};

    struct Fixture {
        relay: Relay,
        prefix: String,
    }

    impl Fixture {
        fn new() -> Self {
            let url = std::env::var("IX_RELAY_TEST_URL").unwrap();
            let prefix = format!("test:m16-moves:{}:", uuid::Uuid::new_v4());
            Self {
                relay: Relay::connect(&url, Duration::from_secs(3))
                    .unwrap()
                    .with_prefix(prefix.clone()),
                prefix,
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let keys: Vec<String> = redis::cmd("KEYS")
                .arg(format!("{}*", self.prefix))
                .query(&mut self.relay.conn)
                .unwrap();
            if !keys.is_empty() {
                let _: redis::RedisResult<()> =
                    redis::cmd("DEL").arg(keys).query(&mut self.relay.conn);
            }
        }
    }

    fn registration() -> Registration {
        let machine = "hub".parse().unwrap();
        let session = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".parse().unwrap();
        Registration {
            name: AgentName::for_session(&machine, &session),
            machine,
            kind: crate::CLAUDE_KIND.into(),
            session_id: Some(session),
            cwd: None,
            codex_home: None,
            herdr_pane: Some("w1:p3".parse().unwrap()),
            place: Some(place("work")),
            last_seen_ms: 100,
        }
    }

    fn place(workspace: &str) -> Place {
        Place {
            workspace: workspace.into(),
            tab: "code".into(),
            herdr_ids: None,
        }
    }

    fn unknown<T: std::fmt::Debug>(result: Result<T>) {
        let error = result.unwrap_err();
        let crate::Error::Machine(rejection) = error else {
            panic!("expected owning machine refusal, got {error:?}");
        };
        assert_eq!(rejection.code, RejectionCode::EvidenceUnknown);
        assert!(rejection.gaps.iter().any(|gap| matches!(
            gap.cause.as_str(),
            "qualified_native_owner_observation_unavailable"
                | "registration_owner_metadata_unavailable"
        )));
    }

    /// Untrusted old registry rows are controlled persistence-boundary fixtures,
    /// not admitted M16 registrations or proof of a successful producer chain.
    #[test]
    #[trace("FR-1576-AC-4", "FR-043-AC-4")]
    fn legacy_registry_cannot_authorize_relink_invalidation_or_replacement() {
        let mut fixture = Fixture::new();
        let r = &mut fixture.relay;
        let seen = registration();
        let raw = super::super::encode(&seen);
        let _: () = r
            .conn
            .hset(r.keys.agents_key(), seen.name.as_str(), &raw)
            .unwrap();
        unknown(r.relink_pane(&seen, &"w2:p2".parse().unwrap(), &place("other"), i64::MAX));
        unknown(r.invalidate_place(&seen));
        assert_eq!(
            r.refresh_place(&seen.name, &place("other"), i64::MAX, true)
                .unwrap(),
            PlaceRefresh::Unchanged
        );
        let marker = PaneReplaced {
            pane: seen.herdr_pane.clone().unwrap(),
            seen_last_seen_ms: seen.last_seen_ms,
            since_ms: i64::MAX,
        };
        unknown(r.mark_pane_replaced(&seen.name, &marker));
        unknown(r.clear_pane_replaced(&seen.name));
        let after: String = r
            .conn
            .hget(r.keys.agents_key(), seen.name.as_str())
            .unwrap();
        assert_eq!(after, raw);
        assert!(r.registration_for_queue(&seen.name).unwrap().is_none());
        assert!(r.recent_moves(10).unwrap().entries.is_empty());
        assert!(r.panes_replaced(&[&seen.name]).unwrap().found.is_empty());
    }

    #[test]
    #[trace("FR-1576-AC-4", "FR-19430-AC-1")]
    fn native_place_and_kind_markers_cannot_replace_missing_owner_evidence() {
        let mut fixture = Fixture::new();
        let r = &mut fixture.relay;
        let mut seen = registration();
        let recipient = OpenShellRecipient {
            gateway: "fixture-gateway".into(),
            workspace: "default".into(),
            sandbox_name: "fixture-sandbox".into(),
            sandbox_id: "fixture-run-original".into(),
            thread_id: seen.session_id.clone().unwrap().to_string(),
            lane: "hub:work:code".into(),
        };
        seen.kind = crate::OPENSHELL_KIND.into();
        seen.place = None;
        unknown(r.restore_openshell_place(&seen, &recipient, &place("work")));
        for kind in [
            crate::CLAUDE_OPERATOR_CLAIM_KIND,
            crate::CLAUDE_OPERATOR_DISPLACED_KIND,
        ] {
            seen.kind = kind.into();
            seen.place = Some(place("work"));
            unknown(r.relink_pane(&seen, &"w2:p2".parse().unwrap(), &place("other"), 900));
        }
        assert!(r.registration_for_queue(&seen.name).unwrap().is_none());
        assert!(r.recent_moves(10).unwrap().entries.is_empty());
    }

    #[test]
    #[trace("FR-1576-AC-4", "FR-19430-AC-7", "FR-19430-AC-8")]
    fn refused_topology_preserves_queued_inflight_and_original_native_handle() {
        let mut fixture = Fixture::new();
        let r = &mut fixture.relay;
        let seen = registration();
        let sent_at_ms = r.relay_now_ms().unwrap();
        let messages = ["original-open", "original-queued"].map(|text| Message {
            from: "fixture-sender".parse().unwrap(),
            to: Target::Agent(seen.name.clone()),
            text: text.into(),
            sent_at_ms,
            forwarded: false,
            assignment: None,
        });
        let entries: Vec<_> = messages
            .iter()
            .map(|message| {
                let encoded = serde_json::to_vec(message).unwrap();
                crate::receipts::InboxEntry::try_from(encoded.as_slice()).unwrap()
            })
            .collect();
        r.requeue_front(&seen.name, &entries).unwrap();
        let popped = r
            .pop_inbox_budget(
                &seen.name,
                NonZeroUsize::new(1).unwrap(),
                16 * 1024,
                Claim::new(Popper::Watcher),
            )
            .unwrap();
        let batch = popped.batch.unwrap();
        assert_eq!(popped.messages.len(), 1);
        assert_eq!(popped.messages[0], messages[0]);
        let original_queue: Vec<Vec<u8>> =
            r.conn.lrange(r.keys.inbox_key(&seen.name), 0, -1).unwrap();
        let original_inflight: Vec<Vec<u8>> = r
            .conn
            .lrange(r.keys.inflight_key(&seen.name), 0, -1)
            .unwrap();
        let target = crate::OpenShellRegistration {
            recipient: OpenShellRecipient {
                gateway: "fixture-gateway".into(),
                workspace: "default".into(),
                sandbox_name: "original-sandbox".into(),
                sandbox_id: "original-run".into(),
                thread_id: seen.session_id.clone().unwrap().to_string(),
                lane: "hub:work:code".into(),
            },
            run_token_verifier: Some("retained-verifier".into()),
            client_profile: None,
            exec_env: Vec::new(),
        };
        let original_handle = super::super::encode(&target);
        let _: () = r
            .conn
            .hset(
                r.keys.openshell_recipients_key(),
                seen.name.as_str(),
                &original_handle,
            )
            .unwrap();
        unknown(r.relink_pane(&seen, &"w2:p2".parse().unwrap(), &place("other"), i64::MAX));
        unknown(r.invalidate_place(&seen));
        let after_queue: Vec<Vec<u8>> = r.conn.lrange(r.keys.inbox_key(&seen.name), 0, -1).unwrap();
        let after_inflight: Vec<Vec<u8>> = r
            .conn
            .lrange(r.keys.inflight_key(&seen.name), 0, -1)
            .unwrap();
        let after_handle: String = r
            .conn
            .hget(r.keys.openshell_recipients_key(), seen.name.as_str())
            .unwrap();
        assert_eq!(after_queue, original_queue);
        assert_eq!(after_inflight, original_inflight);
        assert_eq!(after_handle, original_handle);
        assert!(
            r.batch_is_inflight(&seen.name, batch, Popper::Watcher)
                .unwrap()
        );
        assert_eq!(r.inbox_len(&seen.name).unwrap(), 1);
        assert_eq!(r.inflight_len(&seen.name).unwrap(), 1);
        assert!(
            r.dead_letters(&seen.name, NonZeroUsize::new(10).unwrap())
                .unwrap()
                .messages
                .is_empty()
        );
    }

    #[test]
    #[trace("FR-043-AC-4", "FR-1576-AC-4")]
    fn historical_move_and_marker_readers_keep_diagnostics_without_lifecycle_authority() {
        let mut fixture = Fixture::new();
        let r = &mut fixture.relay;
        let before = registration();
        let mut after = before.clone();
        after.herdr_pane = Some("w2:p2".parse().unwrap());
        after.place = Some(place("other"));
        let event = move_diagnostic(&before, &after, MoveKind::Relink, 123);
        let _: String = redis::cmd("XADD")
            .arg(r.keys.health_moves_key())
            .arg("123-0")
            .arg("rec")
            .arg(super::super::encode(&event))
            .query(&mut r.conn)
            .unwrap();
        let _: String = redis::cmd("XADD")
            .arg(r.keys.health_moves_key())
            .arg("124-0")
            .arg("rec")
            .arg("broken")
            .query(&mut r.conn)
            .unwrap();
        let moves = r.recent_moves(10).unwrap();
        assert_eq!(moves.entries, [event.clone()]);
        assert_eq!(moves.unreadable, 1);
        let (since, more) = r.moves_since(123, 10).unwrap();
        assert_eq!(since, moves);
        assert!(!more);
        let marker = PaneReplaced {
            pane: before.herdr_pane.clone().unwrap(),
            seen_last_seen_ms: 100,
            since_ms: 122,
        };
        let _: () = r
            .conn
            .set(
                r.keys.health_replaced_key(&before.name),
                super::super::encode(&marker),
            )
            .unwrap();
        let unreadable: AgentName = "unreadable-marker".parse().unwrap();
        let _: () = r
            .conn
            .set(r.keys.health_replaced_key(&unreadable), "broken")
            .unwrap();
        let markers = r.panes_replaced(&[&before.name, &unreadable]).unwrap();
        assert_eq!(markers.found.get(&before.name), Some(&marker));
        assert_eq!(markers.unreadable, 1);
        unknown(r.clear_pane_replaced(&before.name));
        assert_eq!(
            r.panes_replaced(&[&before.name])
                .unwrap()
                .found
                .get(&before.name),
            Some(&marker)
        );
        assert!(r.registration_for_queue(&before.name).unwrap().is_none());
    }
}
