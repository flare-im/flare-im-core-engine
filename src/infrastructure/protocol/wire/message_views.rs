//! JSON representations of the published Engine models.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::domain::message::model::receipt::{
    MessageReadSummary, MessageReceiptStatus, MessageReceiptView,
};
use crate::domain::message::model::references::{
    ConfirmationRequest, MessageKey, SendConfirmation,
};
use crate::domain::message::policy::actions::MessageActionAvailability;
use crate::domain::message::{
    ForwardMessagesRequest, ForwardMessagesResponse, ForwardRefusal, ForwardRefusalScope,
    MessageSendFailureKind, SendFailure,
};
use crate::error::ErrorCode;

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "MessageReceiptStatus", rename_all = "camelCase")]
#[schemars(rename = "MessageReceiptStatus")]
enum MessageReceiptStatusWire {
    /// 本地已构建、尚未进入发送。
    Pending,
    /// 发送中（含媒体上传中），尚无服务端序号。
    Sending,
    /// 服务端已接受。
    Sent,
    /// 单聊对方已读；群聊全部已读。
    Read,
    /// 发送失败，可重试。
    Failed,
}

/// 群聊里本人一条消息的已读情况（不含发送者本人）。`total = readCount + unreadCount`。
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "MessageReadSummary", rename_all = "camelCase")]
#[schemars(rename = "MessageReadSummary")]
struct MessageReadSummaryWire {
    pub read_count: u32,
    pub unread_count: u32,
    pub total: u32,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "MessageReceiptView", rename_all = "camelCase")]
#[schemars(rename = "MessageReceiptView")]
struct MessageReceiptViewWire {
    pub status: MessageReceiptStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_summary: Option<MessageReadSummary>,
}

/// Scoped client identity, stable from local enqueue through durable ACK.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "MessageKey", rename_all = "camelCase")]
#[schemars(rename = "MessageKey")]
struct MessageKeyWire {
    pub conversation_id: String,
    pub sender_id: String,
    pub client_msg_id: String,
}

/// Remote outcome of a message that `send` accepted locally. `send` returns once the
/// message and its outbox entry are committed on this device; this reports what the
/// server decided.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "SendConfirmation", tag = "state", rename_all = "camelCase")]
#[schemars(rename = "SendConfirmation")]
enum SendConfirmationWire {
    /// The server committed the message; the local row now carries its coordinates.
    #[serde(rename_all = "camelCase")]
    Persisted {
        server_id: String,
        conversation_seq: u64,
    },
    /// Terminal failure. A retryable rejection keeps the message queued instead.
    #[serde(rename_all = "camelCase")]
    Failed { reason: String },
}

/// Which queued message to wait for, and for how long.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ConfirmationRequest", rename_all = "camelCase")]
#[schemars(rename = "ConfirmationRequest")]
struct ConfirmationRequestWire {
    #[serde(flatten)]
    pub key: MessageKey,
    pub timeout_ms: u64,
}

/// `message.forward` request.
#[derive(Serialize, Deserialize)]
#[serde(remote = "ForwardMessagesRequest", rename_all = "camelCase")]
struct ForwardMessagesRequestWire {
    /// Conversations to forward to, in the order they are served.
    pub target_ids: Vec<String>,
    /// The picked messages (client or server ids), in the order they go out.
    pub source_message_ids: Vec<String>,
    #[serde(default)]
    pub merge: bool,
    /// Title of a merged record; empty lets the kit name it.
    #[serde(default)]
    pub forward_title: String,
    /// `deliveredKeys` of an earlier answer for the same pick: those forwards are not sent again.
    #[serde(default)]
    pub delivered_keys: Vec<String>,
}

/// Whether Core refused some of the picked messages (the rest could go) or all of them.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ForwardRefusalScope", rename_all = "camelCase")]
#[schemars(rename = "ForwardRefusalScope")]
enum ForwardRefusalScopeWire {
    Some,
    All,
}

/// Core refused the forward; nothing was sent this round.
#[derive(Serialize, Deserialize)]
#[serde(remote = "ForwardRefusal", rename_all = "camelCase")]
struct ForwardRefusalWire {
    pub scope: ForwardRefusalScope,
    /// The refused sources as Core names them (server id, else client id).
    pub message_ids: Vec<String>,
}

/// `message.forward` answer.
#[derive(Serialize, Deserialize)]
#[serde(remote = "ForwardMessagesResponse", rename_all = "camelCase")]
struct ForwardMessagesResponseWire {
    /// Targets that did not get every forward, in request order.
    pub failed_target_ids: Vec<String>,
    /// Every forward of this pick sent so far (the request's plus this round's); pass back to retry.
    pub delivered_keys: Vec<String>,
    /// Set when Core refused some or all sources.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal: Option<ForwardRefusal>,
}

/// 一条消息此刻可用的动作。
#[derive(Serialize, Deserialize)]
#[serde(remote = "MessageActionAvailability", rename_all = "camelCase")]
struct MessageActionAvailabilityWire {
    pub can_reply: bool,
    pub can_forward: bool,
    pub can_copy: bool,
    pub can_edit: bool,
    pub can_delete: bool,
    pub can_recall: bool,
    pub can_pin: bool,
    pub can_unpin: bool,
    pub can_react: bool,
    pub can_multi_select: bool,
    pub can_save: bool,
    pub can_resend: bool,
}

/// What a failed send means for the person who sent it; the kit picks the words.
///
/// - `notConnected`: the link was down, nothing reached the server; sending again once
///   connected is safe.
/// - `unknown`: the server may or may not have it (timeouts, uncertain network); confirm
///   through sync before sending again.
/// - `rejected`: refused, by the server or by a local check.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "MessageSendFailureKind", rename_all = "camelCase")]
#[schemars(rename = "MessageSendFailureKind")]
enum MessageSendFailureKindWire {
    NotConnected,
    Rejected,
    Unknown,
}

/// Why a message could not be sent, for hosts to act on without parsing text.
///
/// Wire (camelCase): `{code, machineReason, message, operation, retryable, details, kind}`.
/// - `code`: the core error code wire name; for a server rejection it is mapped from
///   `ErrorDetail.code` (`PERMISSION_DENIED`), for a local failure it says what went
///   wrong on this side (`OPERATION_TIMEOUT`, `MESSAGE_SEND_FAILED`).
/// - `machineReason`: the server's typed reason, `ErrorDetail.reason` as sent (for
///   example a PreSend rejection `EXAMPLE_POLICY_REJECTED`); empty for local failures.
/// - `message`: for people, never to be parsed.
/// - `details`: `remoteCode` (the server's numeric code) when the server rejected.
#[derive(Serialize, Deserialize)]
#[serde(remote = "SendFailure", rename_all = "camelCase")]
struct SendFailureWire {
    pub code: String,
    #[serde(default)]
    pub machine_reason: String,
    pub message: String,
    pub operation: String,
    pub retryable: bool,
    #[serde(default)]
    pub details: BTreeMap<String, String>,
    /// [`MessageSendFailureKind`] of `code`.
    #[serde(default)]
    pub kind: MessageSendFailureKind,
}

model_wire!(MessageReceiptStatus, MessageReceiptStatusWire);
model_wire!(MessageReadSummary, MessageReadSummaryWire);
model_wire!(MessageReceiptView, MessageReceiptViewWire);
model_wire!(MessageKey, MessageKeyWire);
model_wire!(SendConfirmation, SendConfirmationWire);
model_wire!(ConfirmationRequest, ConfirmationRequestWire);
model_json!(ForwardMessagesRequest, ForwardMessagesRequestWire);
model_wire!(ForwardRefusalScope, ForwardRefusalScopeWire);
model_json!(ForwardRefusal, ForwardRefusalWire);
model_json!(ForwardMessagesResponse, ForwardMessagesResponseWire);
model_json!(MessageActionAvailability, MessageActionAvailabilityWire);
model_wire!(MessageSendFailureKind, MessageSendFailureKindWire);
model_json!(SendFailure, SendFailureWire);
