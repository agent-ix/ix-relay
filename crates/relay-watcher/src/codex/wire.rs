// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Agent-IX
//! Typed Codex 0.174 app-server wire contract, shared by adapter and its tests.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

#[derive(Debug, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RpcRequest<'a, P> {
    pub(super) id: u64,
    pub(super) method: &'a str,
    pub(super) params: P,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RpcResponse<T> {
    #[serde(rename = "id")]
    pub(super) _id: u64,
    pub(super) result: Option<T>,
    pub(super) error: Option<RpcFailure>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RpcFailure {
    #[serde(rename = "code")]
    pub(super) _code: Value,
    pub(super) message: String,
    #[serde(default, rename = "data")]
    pub(super) _data: Option<Value>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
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
#[serde(deny_unknown_fields)]
#[serde(rename_all = "camelCase")]
pub(super) struct QueueAddResult {
    pub(super) queued_submission: QueuedSubmission,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "camelCase")]
pub(super) struct QueuedSubmission {
    pub(super) id: String,
    pub(super) client_user_message_id: String,
    #[serde(rename = "input")]
    pub(super) _input: Vec<Value>,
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

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "camelCase")]
pub(super) struct RowsResult {
    pub(super) data: Vec<Value>,
    #[serde(default)]
    pub(super) next_cursor: Option<String>,
    #[serde(default, rename = "backwardsCursor")]
    pub(super) _backwards_cursor: Option<String>,
}
