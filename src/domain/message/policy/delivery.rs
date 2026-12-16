use crate::domain::message::model::{IMMessage, MessageLocalState, MessageStatus};
use std::collections::BTreeMap;

use crate::error::{CoreSdkError, ErrorCode};

pub const REASON_PENDING_ANOTHER_ACCOUNT: &str = "pending message belongs to another account";
pub const REASON_MAX_RETRIES_EXCEEDED: &str = "max retries exceeded";
pub const REASON_TIMEOUT_AFTER_RETRIES: &str = "timeout after retries";
pub const REASON_RECONCILED_FAILED: &str = "in-flight reconciled to failed by local terminal state";
pub const REASON_SEND_FAILED_BEFORE_ACK_MAX_RETRIES: &str =
    "send failed before ack; max retries exceeded";
pub const REASON_ORPHAN_RECOVERED: &str = "orphan sending message reconciled during queue recovery";

/// 服务端暂时性拒绝后重发的退避基准与上限（毫秒）：第 n 次重发约等 `基准 × 2^(n-1)`，
/// 封顶后再取 ±20% 抖动，免得服务恢复的那一刻所有客户端同时重发。
pub const RETRYABLE_ACK_BACKOFF_BASE_MS: u64 = 1_000;
pub const RETRYABLE_ACK_BACKOFF_MAX_MS: u64 = 30_000;

/// 应用被停用或删除中的类型化原因；它不是暂时性的，重发只会再被拒。
pub(crate) const APP_UNAVAILABLE_REASON: &str = "APP_UNAVAILABLE";

/// The operation a send failure belongs to.
pub const SEND_FAILURE_OPERATION: &str = "message.send";

/// What a failed send means for the person who sent it; the kit picks the words.
///
/// - `notConnected`: the link was down, nothing reached the server; sending again once
///   connected is safe.
/// - `unknown`: the server may or may not have it (timeouts, uncertain network); confirm
///   through sync before sending again.
/// - `rejected`: refused, by the server or by a local check.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MessageSendFailureKind {
    NotConnected,
    Rejected,
    #[default]
    Unknown,
}

impl MessageSendFailureKind {
    pub fn of(code: ErrorCode) -> Self {
        match code {
            ErrorCode::NotConnected
            | ErrorCode::ConnectionClosed
            | ErrorCode::ConnectionFailed
            | ErrorCode::ConnectionReconnecting
            | ErrorCode::ConnectionRefused
            | ErrorCode::NetworkConnectionLost
            | ErrorCode::NetworkError
            | ErrorCode::NetworkUnreachable => Self::NotConnected,
            ErrorCode::NetworkUncertain
            | ErrorCode::OperationTimeout
            | ErrorCode::NetworkTimeout
            | ErrorCode::ConnectionTimeout => Self::Unknown,
            _ => Self::Rejected,
        }
    }

    /// The wire value (`notConnected`, `rejected`, `unknown`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotConnected => "notConnected",
            Self::Rejected => "rejected",
            Self::Unknown => "unknown",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [Self::NotConnected, Self::Rejected, Self::Unknown]
            .into_iter()
            .find(|kind| kind.as_str() == value)
    }
}

/// Error param naming the [`MessageSendFailureKind`] of a failed send; the bindings
/// hand it out as the error's `sendFailureKind`.
pub const SEND_FAILURE_KIND_PARAM: &str = "sendFailureKind";

/// `error` as a send returns it: tagged with its [`MessageSendFailureKind`], the same
/// classification `message.send_failed` carries, so hosts never map codes themselves.
pub fn classified_send_error(error: CoreSdkError) -> CoreSdkError {
    let kind = MessageSendFailureKind::of(error.code().unwrap_or(ErrorCode::InternalError));
    match error {
        CoreSdkError::Localized {
            code,
            reason,
            details,
            params,
            timestamp,
        } => {
            let mut params = params.unwrap_or_default();
            params.insert(SEND_FAILURE_KIND_PARAM.to_owned(), kind.as_str().to_owned());
            CoreSdkError::Localized {
                code,
                reason,
                details,
                params: Some(params),
                timestamp,
            }
        }
        // System and IO errors carry no code; they travel as INTERNAL_ERROR anyway, so
        // they become that localized error to carry the kind too.
        other => classified_send_error(CoreSdkError::localized(
            ErrorCode::InternalError,
            other.reason().to_owned(),
        )),
    }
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendFailure {
    pub code: String,
    pub machine_reason: String,
    pub message: String,
    pub operation: String,
    pub retryable: bool,
    pub details: BTreeMap<String, String>,
    /// [`MessageSendFailureKind`] of `code`.
    pub kind: MessageSendFailureKind,
}

impl SendFailure {
    /// A failure on this side, with no server reason.
    pub fn local(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code: code.as_str().to_owned(),
            machine_reason: String::new(),
            message: message.into(),
            operation: SEND_FAILURE_OPERATION.to_owned(),
            retryable: false,
            details: BTreeMap::new(),
            kind: MessageSendFailureKind::of(code),
        }
    }

    /// The local failure behind one of the queue's reason strings: timeouts are
    /// `OPERATION_TIMEOUT`, everything else `MESSAGE_SEND_FAILED`.
    pub fn local_reason(reason: &str) -> Self {
        let code = if reason == REASON_TIMEOUT_AFTER_RETRIES || reason.contains("timeout") {
            ErrorCode::OperationTimeout
        } else {
            ErrorCode::MessageSendFailed
        };
        Self::local(code, reason)
    }

    /// The failure an SDK error stands for. A server code the error carries in its
    /// params (`machineReason`) travels as the machine reason.
    pub fn from_error(error: &CoreSdkError) -> Self {
        let code = error.code().unwrap_or(ErrorCode::InternalError);
        let mut failure = Self::local(code, error.to_string());
        failure.retryable = error.is_retryable();
        if let CoreSdkError::Localized {
            params: Some(params),
            ..
        } = error
            && let Some(reason) = params.get("machineReason")
        {
            failure.machine_reason = reason.trim().to_owned();
        }
        failure
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryLocalSnapshot {
    pub status: MessageStatus,
    pub server_id: String,
    pub seq: u64,
    pub conversation_id: String,
}

impl From<&IMMessage> for DeliveryLocalSnapshot {
    fn from(message: &IMMessage) -> Self {
        Self {
            status: message.status,
            server_id: message.server_id.clone(),
            seq: message.conversation_seq,
            conversation_id: message.conversation_id.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingDispatchDecision {
    DropAsCrossAccount { reason: &'static str },
    DropAsTerminal,
    FailMaxRetries { reason: &'static str },
    SendNow,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RetryDecision {
    Retry { next_retry_count: u32 },
    Fail { reason: &'static str },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InFlightReconcileDecision {
    KeepWaiting,
    MarkFailed { reason: &'static str },
    SynthesizeAck { snapshot: DeliveryLocalSnapshot },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IncomingMessageConvergenceDecision {
    EmitReceived,
    MergePendingAndAck,
    DropDuplicate,
}

pub struct MessageDeliveryService;

impl MessageDeliveryService {
    pub fn normalize_incoming_server_state(message: &mut IMMessage) {
        let has_server_identity =
            !message.server_id.trim().is_empty() && message.conversation_seq > 0;
        let is_pending_wire_status = message.status <= MessageStatus::Created;
        if has_server_identity && is_pending_wire_status {
            message.status = MessageStatus::Sent;
        }
    }

    fn apply_send_ack_state(message: &mut IMMessage) {
        message.local_state = MessageLocalState {
            sending: false,
            failed: false,
            is_local: false,
            uploading: false,
            upload_progress: 0,
            sort_ts: message.local_state.sort_ts,
            pending_uploads: Vec::new(),
            send_original: false,
        };
        message.status = MessageStatus::Sent;
        message.is_read = false;
    }

    pub fn decide_pending_dispatch(
        connected_user_id: &str,
        client_msg_id: &str,
        entry_sender_id: &str,
        local: Option<&DeliveryLocalSnapshot>,
        retries: u32,
        max_retries: u32,
    ) -> PendingDispatchDecision {
        if !connected_user_id.is_empty()
            && (entry_sender_id.trim().is_empty() || entry_sender_id != connected_user_id)
        {
            return PendingDispatchDecision::DropAsCrossAccount {
                reason: REASON_PENDING_ANOTHER_ACCOUNT,
            };
        }

        if let Some(local) = local {
            let already_final_success = local.status >= MessageStatus::Sent
                && !local.server_id.trim().is_empty()
                && local.server_id != client_msg_id;
            let already_failed = local.status == MessageStatus::Failed;
            if already_final_success || already_failed {
                return PendingDispatchDecision::DropAsTerminal;
            }
        }

        if retries >= max_retries {
            return PendingDispatchDecision::FailMaxRetries {
                reason: REASON_MAX_RETRIES_EXCEEDED,
            };
        }

        PendingDispatchDecision::SendNow
    }

    pub fn decide_send_attempt_failure(retries: u32, max_retries: u32) -> RetryDecision {
        let next_retry_count = retries.saturating_add(1);
        if next_retry_count >= max_retries {
            RetryDecision::Fail {
                reason: REASON_SEND_FAILED_BEFORE_ACK_MAX_RETRIES,
            }
        } else {
            RetryDecision::Retry { next_retry_count }
        }
    }

    /// SendAck 带的是服务端的暂时性拒绝（见 [`Self::is_retryable_ack_error`]）时是否再发一次。
    ///
    /// 与发送失败共用同一份重试预算（`max_retries` 是一条消息的总尝试次数），预算用完即判失败，
    /// 失败原因由调用方取服务端给的错误文本。
    pub fn decide_retryable_ack_error(retries: u32, max_retries: u32) -> RetryDecision {
        Self::decide_send_attempt_failure(retries, max_retries)
    }

    /// 第 `retry` 次（从 1 起）重发前的退避区间（毫秒，含两端）。
    pub fn retryable_ack_backoff_bounds_ms(retry: u32) -> (u64, u64) {
        let shift = retry.saturating_sub(1).min(16);
        let nominal = RETRYABLE_ACK_BACKOFF_BASE_MS
            .saturating_mul(1_u64 << shift)
            .min(RETRYABLE_ACK_BACKOFF_MAX_MS);
        let min = nominal.saturating_mul(80) / 100;
        let max = (nominal.saturating_mul(120) / 100).min(RETRYABLE_ACK_BACKOFF_MAX_MS);
        (min, max.max(min))
    }

    pub fn decide_timeout_expiry(retries: u32, max_retries: u32) -> RetryDecision {
        if retries >= max_retries {
            RetryDecision::Fail {
                reason: REASON_TIMEOUT_AFTER_RETRIES,
            }
        } else {
            RetryDecision::Retry {
                next_retry_count: retries.saturating_add(1),
            }
        }
    }

    pub fn reconcile_in_flight(
        local: Option<&DeliveryLocalSnapshot>,
        client_msg_id: &str,
    ) -> InFlightReconcileDecision {
        let Some(local) = local else {
            return InFlightReconcileDecision::KeepWaiting;
        };

        if local.status == MessageStatus::Failed {
            return InFlightReconcileDecision::MarkFailed {
                reason: REASON_RECONCILED_FAILED,
            };
        }

        let local_sent_like = local.status >= MessageStatus::Sent
            && !local.server_id.trim().is_empty()
            && local.server_id != client_msg_id;
        if local_sent_like {
            return InFlightReconcileDecision::SynthesizeAck {
                snapshot: local.clone(),
            };
        }

        InFlightReconcileDecision::KeepWaiting
    }

    pub fn decide_incoming_message_convergence(
        current_user_id: &str,
        incoming: &IMMessage,
        local_by_client: Option<&IMMessage>,
        local_by_server: Option<&IMMessage>,
    ) -> IncomingMessageConvergenceDecision {
        if local_by_server.is_some() {
            return IncomingMessageConvergenceDecision::DropDuplicate;
        }

        if current_user_id.is_empty()
            || incoming.client_msg_id.trim().is_empty()
            || incoming.sender_id.trim().is_empty()
            || incoming.sender_id != current_user_id
        {
            return IncomingMessageConvergenceDecision::EmitReceived;
        }

        let Some(local) = local_by_client else {
            return IncomingMessageConvergenceDecision::EmitReceived;
        };
        if local.conversation_id != incoming.conversation_id
            || local.sender_id != incoming.sender_id
        {
            return IncomingMessageConvergenceDecision::EmitReceived;
        }
        let local_pending_like = local.server_id == local.client_msg_id
            || local.local_state.is_local
            || local.local_state.sending
            || local.status < MessageStatus::Sent;
        if local_pending_like {
            IncomingMessageConvergenceDecision::MergePendingAndAck
        } else {
            IncomingMessageConvergenceDecision::EmitReceived
        }
    }

    pub fn mark_failed(message: &IMMessage) -> IMMessage {
        let mut failed_message = message.clone();
        crate::domain::enforce_retention_visibility(&mut failed_message);
        failed_message.server_id = failed_message.client_msg_id.clone();
        failed_message.local_state = MessageLocalState {
            sending: false,
            failed: true,
            is_local: true,
            uploading: false,
            upload_progress: 0,
            sort_ts: failed_message.local_state.sort_ts,
            pending_uploads: std::mem::take(&mut failed_message.local_state.pending_uploads),
            send_original: failed_message.local_state.send_original,
        };
        failed_message.status = MessageStatus::Failed;
        failed_message
    }

    /// 服务端确认落库后的本地消息：带上服务端 id、会话 seq 与服务端时间，发送态清掉。
    pub fn mark_sent(
        message: &IMMessage,
        server_msg_id: &str,
        conversation_seq: u64,
        server_time: i64,
    ) -> IMMessage {
        let mut sent_message = message.clone();
        super::retention::project_sender_ack(&mut sent_message, server_time);
        crate::domain::enforce_retention_visibility(&mut sent_message);
        if !server_msg_id.is_empty() {
            sent_message.server_id = server_msg_id.to_string();
        }
        sent_message.conversation_seq = conversation_seq;
        // 与下行消息时间轴对齐；否则 ACK 后仍持客户端建消息时间，`sort_ts`/首屏排序可能弱于服务端历史而掉出 LIMIT。
        if server_time > 0 {
            sent_message.created_at = server_time as u64;
            sent_message.client_created_at = server_time as u64;
        }
        Self::apply_send_ack_state(&mut sent_message);
        sent_message
    }

    pub fn merge_incoming_as_sent(local: Option<&IMMessage>, incoming: &IMMessage) -> IMMessage {
        let mut merged = incoming.clone();
        merged.local_state = MessageLocalState {
            sending: false,
            failed: false,
            is_local: false,
            uploading: false,
            upload_progress: 0,
            sort_ts: local
                .map(|message| message.local_state.sort_ts)
                .unwrap_or(incoming.local_state.sort_ts.max(incoming.created_at)),
            pending_uploads: Vec::new(),
            send_original: false,
        };
        Self::apply_send_ack_state(&mut merged);
        merged
    }

    pub fn sanitize_send_ack_message(message: &IMMessage) -> IMMessage {
        let mut sanitized = message.clone();
        Self::apply_send_ack_state(&mut sanitized);
        sanitized
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/domain/message/policy/delivery/tests.rs"]
mod tests;
