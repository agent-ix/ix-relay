// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Agent-IX
//! Typed Codex app-server wire contract, shared by adapter and its tests.
//!
//! Requests are ours and stay closed. Responses come from a daemon that adds
//! fields between releases, so response types ignore fields they do not name
//! while still rejecting a missing required field or a malformed one.
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RpcRequest<'a, P> {
    pub(super) id: u64,
    pub(super) method: &'a str,
    pub(super) params: P,
}

#[derive(Debug, Deserialize)]
pub(super) struct RpcResponse<T> {
    #[serde(rename = "id")]
    pub(super) _id: u64,
    pub(super) result: Option<T>,
    pub(super) error: Option<RpcFailure>,
}

#[derive(Debug, Deserialize)]
pub(super) struct RpcFailure {
    #[serde(rename = "code")]
    pub(super) _code: Value,
    pub(super) message: String,
    #[serde(default, rename = "data")]
    pub(super) _data: Option<Value>,
}

#[derive(Debug, Deserialize)]
pub(super) struct InitializeResult {
    #[serde(rename = "userAgent")]
    pub(super) _user_agent: String,
    #[serde(rename = "codexHome")]
    pub(super) _codex_home: PathBuf,
    #[serde(rename = "platformFamily")]
    pub(super) _platform_family: String,
    #[serde(rename = "platformOs")]
    pub(super) _platform_os: String,
}

#[derive(Debug, Serialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "camelCase")]
pub(super) struct InitializeParams {
    pub(super) client_info: ClientInfo,
    pub(super) capabilities: ClientCapabilities,
}

#[derive(Debug, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ClientInfo {
    pub(super) name: &'static str,
    pub(super) title: &'static str,
    pub(super) version: &'static str,
}

#[derive(Debug, Serialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "camelCase")]
pub(super) struct ClientCapabilities {
    pub(super) experimental_api: bool,
}

#[derive(Debug, Serialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "camelCase")]
pub(super) struct QueueAddParams<'a> {
    pub(super) thread_id: &'a str,
    pub(super) input: [QueueInput<'a>; 1],
    pub(super) client_user_message_id: &'a str,
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum QueueInput<'a> {
    Text {
        text: &'a str,
        text_elements: [&'static str; 0],
    },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct QueueAddResult {
    pub(super) queued_submission: QueuedSubmission,
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct QueuedSubmission {
    pub(super) id: String,
    pub(super) client_user_message_id: String,
    pub(super) input: Vec<Value>,
    #[serde(default)]
    #[serde(rename = "responsesapiClientMetadata")]
    pub(super) _responses_api_client_metadata: Option<Value>,
}

#[derive(Debug, Serialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "camelCase")]
pub(super) struct ThreadParams<'a> {
    pub(super) thread_id: &'a str,
    pub(super) limit: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) items_view: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) cursor: Option<&'a str>,
}

#[derive(Debug, Serialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "camelCase")]
pub(super) struct QueueDeleteParams<'a> {
    pub(super) thread_id: &'a str,
    pub(super) queued_submission_id: &'a str,
}

#[derive(Debug, Deserialize)]
pub(super) struct QueueDeleteResult {
    /// False when the item had already left the queue.
    pub(super) deleted: bool,
}

/// One page of `thread/queue/list`, `thread/turns/list` or `thread/items/list`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RowsResult<T> {
    pub(super) data: Vec<T>,
    #[serde(default)]
    pub(super) next_cursor: Option<String>,
    #[serde(default, rename = "backwardsCursor")]
    pub(super) _backwards_cursor: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "camelCase")]
pub(super) struct ThreadReadParams<'a> {
    pub(super) thread_id: &'a str,
}

#[derive(Debug, Deserialize)]
pub(super) struct ThreadReadResult {
    pub(super) thread: ThreadRow,
}

#[derive(Debug, Deserialize)]
pub(super) struct ThreadRow {
    pub(super) status: ThreadStatus,
}

/// Whether the daemon holds a thread, and what the thread does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub(super) enum ThreadStatus {
    NotLoaded,
    Idle,
    Active,
    /// A failed thread, or a status a later release adds.
    #[serde(other)]
    Other,
}

/// Adds input to a running turn. The daemon refuses it when another turn, or none, runs.
#[derive(Debug, Serialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "camelCase")]
pub(super) struct TurnSteerParams<'a> {
    pub(super) thread_id: &'a str,
    pub(super) expected_turn_id: &'a str,
    pub(super) input: [QueueInput<'a>; 1],
    pub(super) client_user_message_id: &'a str,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TurnSteerResult {
    pub(super) turn_id: String,
}

/// Asks for one page of everything a turn holds, oldest first.
#[derive(Debug, Serialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "camelCase")]
pub(super) struct ItemsParams<'a> {
    pub(super) thread_id: &'a str,
    pub(super) turn_id: &'a str,
    pub(super) limit: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) cursor: Option<&'a str>,
}

/// One row of `thread/items/list`.
#[derive(Debug, Deserialize)]
pub(super) struct ItemRow {
    pub(super) item: Value,
}

/// One turn of `thread/turns/list`, newest first by default.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TurnRow {
    /// Absent from rows that carry only items.
    #[serde(default)]
    pub(super) id: Option<String>,
    pub(super) items: Vec<Value>,
    /// Unix seconds; absent while the turn runs and in older history.
    #[serde(default)]
    pub(super) completed_at: Option<i64>,
}
