//! Every Redis key the crate produces, each built by exactly one function here.
//!
//! No other code formats a key (the `keys_are_built_only_here` test greps for
//! it), and every builder that takes an id takes the typed id
//! ([`AgentName`], [`EscalationId`], [`SessionId`], [`MachineName`]), never a
//! `&str`: a raw string cannot reach a key. Adding a key means adding a builder
//! here and a row to `KEY_TABLE`, which the tests hold to the builders.

use ix_trace_rs::implements;
use sha2::{Digest, Sha256};

use crate::{
    address::Address,
    escalation::EscalationId,
    handoff_grant::HandoffOperationId,
    ids::{MachineName, SessionId},
    name::AgentName,
    status::StatusRequestId,
};

/// The key namespace of one bus: the prefix plus one builder per key.
#[derive(Debug, Clone)]
pub(super) struct Keys {
    prefix: String,
}

impl Keys {
    pub(super) fn owns(&self, key: &str) -> bool {
        key.starts_with(&self.prefix)
    }
    /// Single M15/M16 CAS domain: states, original dispositions and outbox fields.
    #[implements("FR-1575-AC-4", "FR-1576-AC-4")]
    pub(super) fn machine_authority_key(&self) -> String {
        format!("{}machine-authority:v2", self.prefix)
    }
    #[implements("FR-079-AC-1", "FR-079-AC-2")]
    pub(super) fn coord_events_key(&self) -> String {
        format!("{}coord-events", self.prefix)
    }

    pub(super) fn work_activity_key(
        &self,
        machine: &MachineName,
        session: &SessionId,
        process_id: u32,
    ) -> String {
        format!(
            "{}work-activity:{machine}:{session}:{process_id}",
            self.prefix
        )
    }

    pub(super) fn work_events_key(&self) -> String {
        format!("{}work-events", self.prefix)
    }

    /// The capped stream of hook activity events (FR-068).
    pub(super) fn activity_key(&self) -> String {
        format!("{}activity", self.prefix)
    }

    /// One lane's last-activity hash: the newest event of each kind and overall.
    pub(super) fn activity_last_key(&self, lane: &Address) -> String {
        format!("{}activity-last:{lane}", self.prefix)
    }

    /// What every [`Keys::activity_last_key`] starts with, for the script that
    /// derives the lane address server-side.
    pub(super) fn activity_last_stem(&self) -> String {
        format!("{}activity-last:", self.prefix)
    }

    pub(super) fn work_events_start_key(&self) -> String {
        format!("{}work-events-start", self.prefix)
    }
    pub(super) fn new(prefix: impl Into<String>) -> Self {
        Self {
            prefix: prefix.into(),
        }
    }

    pub(super) fn directory_key(&self, machine: &MachineName) -> String {
        format!("{}directory:{machine}", self.prefix)
    }

    pub(super) fn directory_sequence_key(&self, machine: &MachineName) -> String {
        format!("{}directory-sequence:{machine}", self.prefix)
    }

    pub(super) fn work_key(
        &self,
        machine: &MachineName,
        session: &SessionId,
        process_id: u32,
    ) -> String {
        format!("{}work:{machine}:{session}:{process_id}", self.prefix)
    }

    pub(super) fn inbox_key(&self, agent: &AgentName) -> String {
        format!("{}inbox:{agent}", self.prefix)
    }

    pub(super) fn codex_fleet_key(&self, agent: &AgentName) -> String {
        format!("{}codex-fleet:{agent}", self.prefix)
    }

    pub(super) fn codex_fleet_receipt_key(
        &self,
        agent: &AgentName,
        claim: &crate::delivery::DeliveryClaim,
    ) -> String {
        format!(
            "{}codex-fleet-receipt:v1:{agent}:{}/{}",
            self.prefix, claim.original_id, claim.attempt_id
        )
    }

    pub(super) fn codex_fleet_unresolved_key(
        &self,
        agent: &AgentName,
        session: &SessionId,
    ) -> String {
        format!("{}codex-fleet-unresolved:{agent}:{session}", self.prefix)
    }

    pub(super) fn agents_key(&self) -> String {
        format!("{}agents", self.prefix)
    }

    /// OpenShell execution identity for native recipients, keyed by relay name.
    pub(super) fn openshell_recipients_key(&self) -> String {
        format!("{}openshell:recipients", self.prefix)
    }

    /// Current OpenShell registration name per lane; superseded queues stay intact.
    pub(super) fn openshell_lanes_key(&self) -> String {
        format!("{}openshell:lanes", self.prefix)
    }

    /// Idempotency markers for replies emitted by one native lead turn.
    pub(super) fn openshell_replies_key(&self) -> String {
        format!("{}openshell:replies", self.prefix)
    }

    /// Lane address to its [`crate::LaneScope`] JSON (FR-057).
    pub(super) fn lane_scope_key(&self) -> String {
        format!("{}lane:scope", self.prefix)
    }

    /// Per-lane revisions and the digest of each lane's latest committed assignment.
    #[implements("FR-057-AC-11")]
    pub(super) fn scope_versions_key(&self) -> String {
        format!("{}lane:scope-versions", self.prefix)
    }

    /// Lane scopes that did not follow their lane: field `from>to`, a
    /// [`crate::assignment::MoveDefect`] JSON.
    pub(super) fn scope_move_defects_key(&self) -> String {
        format!("{}lane:scope-move-defects", self.prefix)
    }

    pub(super) fn lane_pause_key(&self) -> String {
        format!("{}lane:pause", self.prefix)
    }

    pub(super) fn server_capacity_key(&self) -> String {
        format!("{}lane:server-capacity", self.prefix)
    }

    pub(super) fn fleet_lanes_key(&self) -> String {
        format!("{}fleet-lanes", self.prefix)
    }

    /// Program document (FR-077) and spent ticket sets for live approvals (FR-079).
    pub(super) fn program_doc_key(&self, name: &str) -> String {
        format!("{}program:{name}", self.prefix)
    }

    /// Board's protected child journal for an exact native parent thread.
    pub(super) fn declared_child_journal_key(
        &self,
        program: &str,
        lane: &Address,
        session: &SessionId,
    ) -> String {
        format!(
            "{}board:declared-child:v2:{}:{}:{session}",
            self.prefix,
            program.to_ascii_lowercase(),
            lane.to_string().to_ascii_lowercase()
        )
    }

    /// The names of every program document (FR-077).
    pub(super) fn program_index_key(&self) -> String {
        format!("{}programs", self.prefix)
    }

    /// Hosts whose stale lanes were written to, until the host refreshes its lanes.
    pub(super) fn assign_defects_key(&self) -> String {
        format!("{}assign-defects", self.prefix)
    }

    pub(super) fn status_sequence_key(&self) -> String {
        format!("{}status:sequence", self.prefix)
    }

    pub(super) fn status_request_key(&self, id: &StatusRequestId) -> String {
        format!("{}status:request:{id}", self.prefix)
    }

    pub(super) fn status_reply_key(&self, id: &StatusRequestId, agent: &AgentName) -> String {
        format!("{}status:reply:{id}:{agent}", self.prefix)
    }

    pub(super) fn log_key(&self) -> String {
        format!("{}log", self.prefix)
    }

    pub(super) fn receipt_stream_key(&self) -> String {
        format!("{}receipts", self.prefix)
    }

    pub(super) fn receipt_meta_key(&self) -> String {
        format!("{}receipt-meta", self.prefix)
    }

    pub(super) fn native_operations_key(&self) -> String {
        format!("{}native-operations", self.prefix)
    }

    /// Durable M19 route attempts, keyed by the exact original and claim IDs.
    pub(super) fn route_attempts_key(&self) -> String {
        format!("{}route-attempts:v1", self.prefix)
    }

    /// Bounded-by-batch lookup used by the M18 reaper to retain possible-effect custody.
    pub(super) fn route_attempt_batch_key(&self, batch: u64) -> String {
        format!("{}route-attempts:batch:v1:{batch}", self.prefix)
    }

    pub(super) fn route_attempt_batch_prefix(&self) -> String {
        format!("{}route-attempts:batch:v1:", self.prefix)
    }

    pub(super) fn validity_notices_key(&self) -> String {
        format!("{}validity-notices", self.prefix)
    }

    /// Expiring reservation and committed reference for one protected operation.
    #[implements("FR-067-AC-13")]
    pub(super) fn handoff_operation_key(&self, operation: &HandoffOperationId<'_>) -> String {
        format!("{}handoff-operation:{}", self.prefix, operation.as_str())
    }

    pub(super) fn health_hooks_key(&self) -> String {
        format!("{}health:hooks", self.prefix)
    }

    /// The ids of the hook failure records already shipped to `health:hooks`.
    pub(super) fn health_hooks_shipped_key(&self) -> String {
        format!("{}health:hooks-shipped", self.prefix)
    }

    pub(super) fn esc_key(&self, id: &EscalationId) -> String {
        format!("{}esc:{id}", self.prefix)
    }

    pub(super) fn esc_attempts_key(&self, id: &EscalationId) -> String {
        format!("{}esc:{id}:attempts", self.prefix)
    }

    pub(super) fn esc_seq_key(&self) -> String {
        format!("{}esc:seq", self.prefix)
    }

    pub(super) fn esc_index_key(&self) -> String {
        format!("{}esc:index", self.prefix)
    }

    /// Exact M65 owner-command readback keyed by Panel's stable lookup.
    pub(super) fn m65_owner_lookup_key(&self, lookup: uuid::Uuid) -> String {
        format!("{}m65:owner:lookup:{lookup}", self.prefix)
    }

    pub(super) fn session_key(&self, session_id: &SessionId) -> String {
        format!("{}session:{session_id}", self.prefix)
    }

    pub(super) fn suppressed_key(&self, session_id: &SessionId) -> String {
        format!("{}suppressed:{session_id}", self.prefix)
    }

    /// The once-per-window mark of a session whose herdr failure was recorded.
    pub(super) fn herdr_failed_key(&self, session_id: &SessionId) -> String {
        format!("{}herdr-failed:{session_id}", self.prefix)
    }

    pub(super) fn inflight_key(&self, agent: &AgentName) -> String {
        format!("{}inflight:{agent}", self.prefix)
    }

    /// What every [`Keys::inflight_key`] starts with, for the key scan.
    pub(super) fn inflight_stem(&self) -> String {
        format!("{}inflight:", self.prefix)
    }

    pub(super) fn dead_letter_key(&self, agent: &AgentName) -> String {
        format!("{}deadletter:{agent}", self.prefix)
    }

    /// What every [`Keys::dead_letter_key`] starts with, for the key scan.
    pub(super) fn dead_letter_stem(&self) -> String {
        format!("{}deadletter:", self.prefix)
    }

    pub(super) fn inflight_seq_key(&self) -> String {
        format!("{}inflight-seq", self.prefix)
    }

    pub(super) fn health_watcher_key(&self, machine: &MachineName) -> String {
        format!("{}health:watcher:{machine}", self.prefix)
    }

    /// Version 1 recovery support, expiring with the exact heartbeat advertised.
    #[implements("FR-078-AC-4")]
    pub(super) fn recovery_watcher_key(&self, machine: &MachineName) -> String {
        format!("{}recovery-v1:{machine}", self.prefix)
    }

    pub(super) fn codex_wake_key(&self, folded_lane: &str) -> String {
        format!("{}codex-wake:{folded_lane}", self.prefix)
    }

    pub(super) fn scoped_codex_wake_prefix(&self, program: &str) -> String {
        format!("{}codex-build-wake:{program}:", self.prefix)
    }

    pub(super) fn codex_wake_ready_key(&self, lane: &Address) -> String {
        format!("{}ready:{}", self.prefix, lane.to_string().to_lowercase())
    }

    /// Durable M24 wait/claim/delivery custody for one issuer-qualified Runtime wait.
    pub(super) fn m24_wake_key(&self, wait: &crate::machine::IdentityRef) -> String {
        let mut digest = Sha256::new();
        for part in [
            wait.kind.as_bytes(),
            wait.issuer.as_bytes(),
            wait.id.as_bytes(),
        ] {
            digest.update(part.len().to_be_bytes());
            digest.update(part);
        }
        let mut suffix = String::with_capacity(64);
        for byte in digest.finalize() {
            use std::fmt::Write as _;
            let _ = write!(suffix, "{byte:02x}");
        }
        format!("{}m24-wake:v1:{suffix}", self.prefix)
    }

    /// What every [`Keys::health_watcher_key`] starts with, for the key scan.
    pub(super) fn health_watcher_stem(&self) -> String {
        format!("{}health:watcher:", self.prefix)
    }

    /// The non-expiring marker of each machine's last tick: a hash of machine to
    /// milliseconds, one field per machine that ever ran a heartbeat-writing
    /// watcher.
    pub(super) fn health_seen_key(&self) -> String {
        format!("{}health:watcher-seen", self.prefix)
    }

    /// The capped stream of relinks and renames (FR-043).
    pub(super) fn health_moves_key(&self) -> String {
        format!("{}health:moves", self.prefix)
    }

    /// One lead's [`crate::moves::PaneReplaced`] marker, a string with an expiry
    /// (FR-032).
    pub(super) fn health_replaced_key(&self, lead: &AgentName) -> String {
        format!("{}health:replaced:{lead}", self.prefix)
    }
}

#[cfg(test)]
impl Keys {
    /// A head under this namespace that no builder uses, for the scan tests.
    pub(super) fn scratch_head(&self, tail: &str) -> String {
        format!("{}{tail}", self.prefix)
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path};

    use super::*;

    /// Prefix used by the table; the real default would hide a builder that
    /// forgot `self.prefix`.
    const PREFIX: &str = "p:";

    fn sample_operation() -> HandoffOperationId<'static> {
        HandoffOperationId::new("0123456789abcdef0123456789abcdef").unwrap()
    }

    /// `(builder name, the exact key it must produce)`: every key the crate can
    /// write, read or scan. A builder missing from here fails
    /// `every_builder_is_in_the_table`.
    fn key_table() -> Vec<(&'static str, String)> {
        let relay = Keys::new(PREFIX);
        let agent: AgentName = "lead-a".parse().unwrap();
        let id: EscalationId = "e1".parse().unwrap();
        let sid: SessionId = "sid-1".parse().unwrap();
        let machine: MachineName = "node-a".parse().unwrap();
        let m24_wait = crate::machine::IdentityRef {
            kind: "wait".into(),
            issuer: "ix://agent-ix/ix-runtime/M24".into(),
            id: "w1".into(),
        };
        let request: StatusRequestId = "r1".parse().unwrap();
        let lane = Address::new("node-a", "EA", Some("code"));
        vec![
            ("machine_authority_key", relay.machine_authority_key()),
            ("directory_key", relay.directory_key(&machine)),
            (
                "directory_sequence_key",
                relay.directory_sequence_key(&machine),
            ),
            ("work_key", relay.work_key(&machine, &sid, 42)),
            (
                "work_activity_key",
                relay.work_activity_key(&machine, &sid, 42),
            ),
            ("activity_key", relay.activity_key()),
            ("activity_last_key", relay.activity_last_key(&lane)),
            ("activity_last_stem", relay.activity_last_stem()),
            ("work_events_key", relay.work_events_key()),
            ("coord_events_key", relay.coord_events_key()),
            ("work_events_start_key", relay.work_events_start_key()),
            ("inbox_key", relay.inbox_key(&agent)),
            ("agents_key", relay.agents_key()),
            ("openshell_recipients_key", relay.openshell_recipients_key()),
            ("openshell_lanes_key", relay.openshell_lanes_key()),
            ("openshell_replies_key", relay.openshell_replies_key()),
            ("lane_scope_key", relay.lane_scope_key()),
            ("scope_versions_key", relay.scope_versions_key()),
            ("scope_move_defects_key", relay.scope_move_defects_key()),
            ("lane_pause_key", relay.lane_pause_key()),
            ("server_capacity_key", relay.server_capacity_key()),
            ("fleet_lanes_key", relay.fleet_lanes_key()),
            ("program_doc_key", relay.program_doc_key("QSL")),
            (
                "declared_child_journal_key",
                relay.declared_child_journal_key("QSL", &lane, &sid),
            ),
            ("program_index_key", relay.program_index_key()),
            ("assign_defects_key", relay.assign_defects_key()),
            ("status_sequence_key", relay.status_sequence_key()),
            ("status_request_key", relay.status_request_key(&request)),
            ("status_reply_key", relay.status_reply_key(&request, &agent)),
            ("log_key", relay.log_key()),
            ("receipt_stream_key", relay.receipt_stream_key()),
            ("receipt_meta_key", relay.receipt_meta_key()),
            ("native_operations_key", relay.native_operations_key()),
            ("route_attempts_key", relay.route_attempts_key()),
            ("validity_notices_key", relay.validity_notices_key()),
            (
                "handoff_operation_key",
                relay.handoff_operation_key(&sample_operation()),
            ),
            ("health_hooks_key", relay.health_hooks_key()),
            ("health_hooks_shipped_key", relay.health_hooks_shipped_key()),
            ("esc_key", relay.esc_key(&id)),
            ("esc_attempts_key", relay.esc_attempts_key(&id)),
            ("esc_seq_key", relay.esc_seq_key()),
            ("esc_index_key", relay.esc_index_key()),
            (
                "m65_owner_lookup_key",
                relay.m65_owner_lookup_key(uuid::Uuid::nil()),
            ),
            ("session_key", relay.session_key(&sid)),
            ("suppressed_key", relay.suppressed_key(&sid)),
            ("herdr_failed_key", relay.herdr_failed_key(&sid)),
            ("inflight_key", relay.inflight_key(&agent)),
            ("inflight_stem", relay.inflight_stem()),
            ("dead_letter_key", relay.dead_letter_key(&agent)),
            ("dead_letter_stem", relay.dead_letter_stem()),
            ("inflight_seq_key", relay.inflight_seq_key()),
            ("health_watcher_key", relay.health_watcher_key(&machine)),
            ("recovery_watcher_key", relay.recovery_watcher_key(&machine)),
            ("codex_wake_key", relay.codex_wake_key("node-a:ea:code")),
            ("m24_wake_key", relay.m24_wake_key(&m24_wait)),
            (
                "scoped_codex_wake_prefix",
                relay.scoped_codex_wake_prefix("QSL"),
            ),
            ("codex_wake_ready_key", relay.codex_wake_ready_key(&lane)),
            ("health_watcher_stem", relay.health_watcher_stem()),
            ("health_seen_key", relay.health_seen_key()),
            ("health_moves_key", relay.health_moves_key()),
            ("health_replaced_key", relay.health_replaced_key(&agent)),
        ]
    }

    #[test]
    fn the_keys_are_the_documented_ones() {
        let want = [
            ("machine_authority_key", "p:machine-authority:v2"),
            ("directory_key", "p:directory:node-a"),
            ("directory_sequence_key", "p:directory-sequence:node-a"),
            ("work_key", "p:work:node-a:sid-1:42"),
            ("work_activity_key", "p:work-activity:node-a:sid-1:42"),
            ("activity_key", "p:activity"),
            ("activity_last_key", "p:activity-last:node-a:EA:code"),
            ("activity_last_stem", "p:activity-last:"),
            ("work_events_key", "p:work-events"),
            ("coord_events_key", "p:coord-events"),
            ("work_events_start_key", "p:work-events-start"),
            ("inbox_key", "p:inbox:lead-a"),
            ("agents_key", "p:agents"),
            ("openshell_recipients_key", "p:openshell:recipients"),
            ("openshell_lanes_key", "p:openshell:lanes"),
            ("openshell_replies_key", "p:openshell:replies"),
            ("lane_scope_key", "p:lane:scope"),
            ("scope_versions_key", "p:lane:scope-versions"),
            ("scope_move_defects_key", "p:lane:scope-move-defects"),
            ("lane_pause_key", "p:lane:pause"),
            ("server_capacity_key", "p:lane:server-capacity"),
            ("fleet_lanes_key", "p:fleet-lanes"),
            ("program_doc_key", "p:program:QSL"),
            (
                "declared_child_journal_key",
                "p:board:declared-child:v2:qsl:node-a:ea:code:sid-1",
            ),
            ("program_index_key", "p:programs"),
            ("assign_defects_key", "p:assign-defects"),
            ("status_sequence_key", "p:status:sequence"),
            ("status_request_key", "p:status:request:r1"),
            ("status_reply_key", "p:status:reply:r1:lead-a"),
            ("log_key", "p:log"),
            ("receipt_stream_key", "p:receipts"),
            ("receipt_meta_key", "p:receipt-meta"),
            ("native_operations_key", "p:native-operations"),
            ("route_attempts_key", "p:route-attempts:v1"),
            ("validity_notices_key", "p:validity-notices"),
            (
                "handoff_operation_key",
                "p:handoff-operation:0123456789abcdef0123456789abcdef",
            ),
            ("health_hooks_key", "p:health:hooks"),
            ("health_hooks_shipped_key", "p:health:hooks-shipped"),
            ("esc_key", "p:esc:e1"),
            ("esc_attempts_key", "p:esc:e1:attempts"),
            ("esc_seq_key", "p:esc:seq"),
            ("esc_index_key", "p:esc:index"),
            (
                "m65_owner_lookup_key",
                "p:m65:owner:lookup:00000000-0000-0000-0000-000000000000",
            ),
            ("session_key", "p:session:sid-1"),
            ("suppressed_key", "p:suppressed:sid-1"),
            ("herdr_failed_key", "p:herdr-failed:sid-1"),
            ("inflight_key", "p:inflight:lead-a"),
            ("inflight_stem", "p:inflight:"),
            ("dead_letter_key", "p:deadletter:lead-a"),
            ("dead_letter_stem", "p:deadletter:"),
            ("inflight_seq_key", "p:inflight-seq"),
            ("health_watcher_key", "p:health:watcher:node-a"),
            ("recovery_watcher_key", "p:recovery-v1:node-a"),
            ("codex_wake_key", "p:codex-wake:node-a:ea:code"),
            (
                "m24_wake_key",
                "p:m24-wake:v1:13b4aa92d376621fb5c45feb306ae7709ad9f1e865c24ee01d0d8b0669689957",
            ),
            ("scoped_codex_wake_prefix", "p:codex-build-wake:QSL:"),
            ("codex_wake_ready_key", "p:ready:node-a:ea:code"),
            ("health_watcher_stem", "p:health:watcher:"),
            ("health_seen_key", "p:health:watcher-seen"),
            ("health_moves_key", "p:health:moves"),
            ("health_replaced_key", "p:health:replaced:lead-a"),
        ];
        let got = key_table();
        assert_eq!(got.len(), want.len());
        for ((name, key), (want_name, want_key)) in got.iter().zip(want) {
            assert_eq!((name.to_owned(), key.as_str()), (want_name, want_key));
        }
    }

    /// Names of the functions this file defines that build a key.
    fn builders_in_source() -> Vec<String> {
        let src = include_str!("keys.rs");
        let code = src.split("#[cfg(test)]").next().unwrap_or(src);
        code.lines()
            .filter_map(|l| l.trim().strip_prefix("pub(super) fn "))
            .filter_map(|l| l.split('(').next())
            .filter(|name| *name != "new")
            .map(str::to_owned)
            .collect()
    }

    /// Every builder under another prefix: the prefix is the only thing that
    /// changes, so no builder hard-codes one or drops it.
    #[test]
    fn every_key_carries_its_prefix_and_nothing_else_changes() {
        let default: Vec<(&str, String)> = key_table();
        let other = Keys::new("other-prefix|");
        let agent: AgentName = "lead-a".parse().unwrap();
        let id: EscalationId = "e1".parse().unwrap();
        let sid: SessionId = "sid-1".parse().unwrap();
        let machine: MachineName = "node-a".parse().unwrap();
        let request: StatusRequestId = "r1".parse().unwrap();
        let lane = Address::new("node-a", "EA", Some("code"));
        let moved = [
            other.machine_authority_key(),
            other.directory_key(&machine),
            other.directory_sequence_key(&machine),
            other.work_key(&machine, &sid, 42),
            other.work_activity_key(&machine, &sid, 42),
            other.activity_key(),
            other.activity_last_key(&lane),
            other.activity_last_stem(),
            other.work_events_key(),
            other.coord_events_key(),
            other.work_events_start_key(),
            other.inbox_key(&agent),
            other.agents_key(),
            other.openshell_recipients_key(),
            other.openshell_lanes_key(),
            other.openshell_replies_key(),
            other.lane_scope_key(),
            other.scope_versions_key(),
            other.scope_move_defects_key(),
            other.lane_pause_key(),
            other.server_capacity_key(),
            other.fleet_lanes_key(),
            other.program_doc_key("QSL"),
            other.declared_child_journal_key("QSL", &lane, &sid),
            other.program_index_key(),
            other.assign_defects_key(),
            other.status_sequence_key(),
            other.status_request_key(&request),
            other.status_reply_key(&request, &agent),
            other.log_key(),
            other.receipt_stream_key(),
            other.receipt_meta_key(),
            other.native_operations_key(),
            other.validity_notices_key(),
            other.handoff_operation_key(&sample_operation()),
            other.health_hooks_key(),
            other.health_hooks_shipped_key(),
            other.esc_key(&id),
            other.esc_attempts_key(&id),
            other.esc_seq_key(),
            other.esc_index_key(),
            other.session_key(&sid),
            other.suppressed_key(&sid),
            other.herdr_failed_key(&sid),
            other.inflight_key(&agent),
            other.inflight_stem(),
            other.dead_letter_key(&agent),
            other.dead_letter_stem(),
            other.inflight_seq_key(),
            other.health_watcher_key(&machine),
            other.recovery_watcher_key(&machine),
            other.codex_wake_key("node-a:ea:code"),
            other.scoped_codex_wake_prefix("QSL"),
            other.codex_wake_ready_key(&lane),
            other.health_watcher_stem(),
            other.health_seen_key(),
            other.health_moves_key(),
            other.health_replaced_key(&agent),
        ];
        assert_eq!(default.len(), moved.len());
        for ((name, key), moved) in default.iter().zip(&moved) {
            assert_eq!(
                Some(moved.as_str()),
                key.strip_prefix(PREFIX)
                    .map(|tail| format!("other-prefix|{tail}"))
                    .as_deref(),
                "{name}"
            );
        }
    }

    #[test]
    fn every_builder_is_in_the_table() {
        let mut in_source = builders_in_source();
        let mut in_table: Vec<String> =
            key_table().into_iter().map(|(n, _)| n.to_owned()).collect();
        in_source.sort();
        in_table.sort();
        assert_eq!(in_source, in_table, "a key builder and KEY_TABLE disagree");
    }

    /// Rust files of this crate's `src`, with the test module stripped.
    fn production_sources(dir: &Path, out: &mut Vec<(String, String)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                production_sources(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                if name.ends_with("_tests.rs") || name == "keys.rs" || name == "test_env.rs" {
                    continue;
                }
                let text = fs::read_to_string(&path).unwrap();
                let code = text
                    .split("#[cfg(test)]\nmod tests")
                    .next()
                    .unwrap_or(&text)
                    .to_owned();
                out.push((path.display().to_string(), code));
            }
        }
    }

    /// Whether `line` calls a method on the result of a `keys.<builder>(..)` call.
    fn chained_on_a_key(line: &str) -> bool {
        let mut rest = line;
        while let Some(at) = rest.find("self.keys.") {
            rest = &rest[at + "self.keys.".len()..];
            let Some(open) = rest.find('(') else { break };
            let Some(close) = rest[open..].find(')') else {
                break;
            };
            let after = &rest[open + close + 1..];
            if after.starts_with('.') && !after.starts_with(".arg(") {
                return true;
            }
        }
        false
    }

    /// The guard itself: a mutant that derives a key from another builder is seen.
    #[test]
    fn the_guard_sees_a_key_derived_from_another_builder() {
        assert!(chained_on_a_key(
            r#"let k = self.keys.log_key().trim_end_matches("log");"#
        ));
        assert!(!chained_on_a_key(
            "pipe.cmd(\"GET\").arg(self.keys.agents_key())"
        ));
        assert!(!chained_on_a_key("let key = self.keys.agents_key();"));
    }

    #[test]
    fn keys_are_built_only_here() {
        let mut sources = Vec::new();
        // `src/store.rs` and everything under `src/store/`: the only code with a
        // connection, hence the only code that could build a key.
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        production_sources(&src.join("store"), &mut sources);
        let store = src.join("store.rs");
        sources.push((
            store.display().to_string(),
            fs::read_to_string(&store)
                .unwrap()
                .split("#[cfg(test)]\nmod tests")
                .next()
                .unwrap_or_default()
                .to_owned(),
        ));
        assert!(sources.len() > 4, "the guard found no sources to check");
        // The only mentions of the default prefix outside this file: its
        // definition, and the `Relay` constructor handing it to `Keys`.
        const ALLOWED: [&str; 2] = ["pub const DEFAULT_PREFIX", "Keys::new(DEFAULT_PREFIX)"];
        for (path, code) in sources {
            for (n, line) in code.lines().enumerate() {
                if line.trim_start().starts_with("//") {
                    continue;
                }
                let raw_key = !ALLOWED.iter().any(|a| line.contains(a))
                    && (line.contains(".prefix")
                        || line.contains("\"ixr:")
                        || line.contains("DEFAULT_PREFIX"));
                // A key is used whole. Deriving one from another builder's output
                // (`log_key().trim_end_matches("log")`, `format!("{}x", keys.log_key())`)
                // is a key formatted outside this file too.
                let derived =
                    line.contains("keys.") && (line.contains("format!") || chained_on_a_key(line));
                assert!(
                    !raw_key && !derived,
                    "{path}:{}: a Redis key is built outside keys.rs: {line}",
                    n + 1
                );
            }
        }
    }
}
