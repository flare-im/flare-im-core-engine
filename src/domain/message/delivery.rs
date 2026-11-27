use crate::domain::message::model::{IMMessage, MessageLocalState, MessageStatus};
use serde::{Deserialize, Serialize};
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

/// 租户被停用或删除中的类型化原因；它不是暂时性的，重发只会再被拒。
pub(crate) const TENANT_UNAVAILABLE_REASON: &str = "TENANT_UNAVAILABLE";

/// The operation a send failure belongs to.
pub const SEND_FAILURE_OPERATION: &str = "message.send";

/// What a failed send means for the person who sent it; the kit picks the words.
///
/// - `notConnected`: the link was down, nothing reached the server; sending again once
///   connected is safe.
/// - `unknown`: the server may or may not have it (timeouts, uncertain network); confirm
///   through sync before sending again.
/// - `rejected`: refused, by the server or by a local check.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "camelCase")]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendFailure {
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
    pub status: i32,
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
        let is_pending_wire_status = message.status <= MessageStatus::Created as i32;
        if has_server_identity && is_pending_wire_status {
            message.status = MessageStatus::Sent as i32;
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
        };
        message.status = MessageStatus::Sent as i32;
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
            let already_final_success = local.status >= MessageStatus::Sent as i32
                && !local.server_id.trim().is_empty()
                && local.server_id != client_msg_id;
            let already_failed = local.status == MessageStatus::Failed as i32;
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

        if local.status == MessageStatus::Failed as i32 {
            return InFlightReconcileDecision::MarkFailed {
                reason: REASON_RECONCILED_FAILED,
            };
        }

        let local_sent_like = local.status >= MessageStatus::Sent as i32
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
            || local.status < MessageStatus::Sent as i32;
        if local_pending_like {
            IncomingMessageConvergenceDecision::MergePendingAndAck
        } else {
            IncomingMessageConvergenceDecision::EmitReceived
        }
    }

    pub fn mark_failed(message: &IMMessage) -> IMMessage {
        let mut failed_message = message.clone();
        failed_message.server_id = failed_message.client_msg_id.clone();
        failed_message.local_state = MessageLocalState {
            sending: false,
            failed: true,
            is_local: true,
            uploading: false,
            upload_progress: 0,
            sort_ts: failed_message.local_state.sort_ts,
        };
        failed_message.status = MessageStatus::Failed as i32;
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
mod tests {
    use super::{
        DeliveryLocalSnapshot, InFlightReconcileDecision, IncomingMessageConvergenceDecision,
        MessageDeliveryService, PendingDispatchDecision, RetryDecision, SendFailure,
    };
    use crate::domain::message::model::{IMMessage, MessageStatus};

    /// 暂时性拒绝与发送失败共用一份预算：`max_retries` 是一条消息的总尝试次数。
    #[test]
    fn retryable_ack_errors_share_the_bounded_retry_budget() {
        assert_eq!(
            MessageDeliveryService::decide_retryable_ack_error(0, 3),
            RetryDecision::Retry {
                next_retry_count: 1
            }
        );
        assert_eq!(
            MessageDeliveryService::decide_retryable_ack_error(1, 3),
            RetryDecision::Retry {
                next_retry_count: 2
            }
        );
        assert!(matches!(
            MessageDeliveryService::decide_retryable_ack_error(2, 3),
            RetryDecision::Fail { .. }
        ));
        assert!(matches!(
            MessageDeliveryService::decide_retryable_ack_error(0, 1),
            RetryDecision::Fail { .. }
        ));
    }

    #[test]
    fn retryable_ack_backoff_doubles_with_jitter_and_is_capped() {
        assert_eq!(
            MessageDeliveryService::retryable_ack_backoff_bounds_ms(1),
            (800, 1_200)
        );
        assert_eq!(
            MessageDeliveryService::retryable_ack_backoff_bounds_ms(2),
            (1_600, 2_400)
        );
        assert_eq!(
            MessageDeliveryService::retryable_ack_backoff_bounds_ms(3),
            (3_200, 4_800)
        );
        assert_eq!(
            MessageDeliveryService::retryable_ack_backoff_bounds_ms(6),
            (24_000, 30_000)
        );
        assert_eq!(
            MessageDeliveryService::retryable_ack_backoff_bounds_ms(u32::MAX),
            (24_000, 30_000)
        );
    }

    #[test]
    fn local_send_failures_carry_a_local_code_and_no_machine_reason() {
        let timeout = SendFailure::local_reason(super::REASON_TIMEOUT_AFTER_RETRIES);
        assert_eq!(timeout.code, "OPERATION_TIMEOUT");
        assert_eq!(timeout.machine_reason, "");
        assert_eq!(timeout.message, super::REASON_TIMEOUT_AFTER_RETRIES);
        let other = SendFailure::local_reason(super::REASON_PENDING_ANOTHER_ACCOUNT);
        assert_eq!(other.code, "MESSAGE_SEND_FAILED");
        assert_eq!(other.machine_reason, "");
    }

    #[test]
    fn mark_failed_sets_failed_status_and_local_state() {
        // mark_failed 必须产出 proto MessageStatus::Failed(4) + local_state.failed,
        // 前端 messageStateToNumber 据此显示失败/重发指示(而非单勾已送达)。
        let mut msg = IMMessage::new(flare_proto::common::Message::default());
        msg.client_msg_id = "client-1".to_string();
        msg.status = MessageStatus::Sent as i32;
        msg.local_state.sending = true;

        let failed = MessageDeliveryService::mark_failed(&msg);
        assert_eq!(failed.status, MessageStatus::Failed as i32);
        assert!(failed.local_state.failed);
        assert!(!failed.local_state.sending);
    }

    #[test]
    fn pending_dispatch_drops_cross_account_entry() {
        let decision =
            MessageDeliveryService::decide_pending_dispatch("u1", "c1", "u2", None, 0, 3);

        assert!(matches!(
            decision,
            PendingDispatchDecision::DropAsCrossAccount { .. }
        ));
    }

    #[test]
    fn pending_dispatch_drops_terminal_local_entry() {
        let local = DeliveryLocalSnapshot {
            status: MessageStatus::Sent as i32,
            server_id: "s1".to_string(),
            seq: 1,
            conversation_id: "c1".to_string(),
        };
        let decision =
            MessageDeliveryService::decide_pending_dispatch("u1", "c1", "u1", Some(&local), 0, 3);

        assert_eq!(decision, PendingDispatchDecision::DropAsTerminal);
    }

    #[test]
    fn timeout_decision_retries_before_max() {
        let decision = MessageDeliveryService::decide_timeout_expiry(1, 3);

        assert_eq!(
            decision,
            RetryDecision::Retry {
                next_retry_count: 2
            }
        );
    }

    #[test]
    fn reconcile_in_flight_synthesizes_ack_for_sent_like_local() {
        let local = DeliveryLocalSnapshot {
            status: MessageStatus::Sent as i32,
            server_id: "server-1".to_string(),
            seq: 9,
            conversation_id: "c1".to_string(),
        };

        let decision = MessageDeliveryService::reconcile_in_flight(Some(&local), "client-1");

        match decision {
            InFlightReconcileDecision::SynthesizeAck { snapshot } => {
                assert_eq!(snapshot.server_id, "server-1");
                assert_eq!(snapshot.seq, 9);
            }
            _ => panic!("expected synthetic ack decision"),
        }
    }

    #[test]
    fn incoming_ack_requires_the_same_conversation_and_sender() {
        let mut local = IMMessage::new(Default::default());
        local.server_id = "local".into();
        local.client_msg_id = "local".into();
        local.sender_id = "me".into();
        local.conversation_id = "c".into();
        local.local_state.is_local = true;
        let mut incoming = local.clone();
        incoming.server_id = "server".into();
        assert_eq!(
            MessageDeliveryService::decide_incoming_message_convergence(
                "me",
                &incoming,
                Some(&local),
                None
            ),
            IncomingMessageConvergenceDecision::MergePendingAndAck
        );
        incoming.conversation_id = "other".into();
        assert_eq!(
            MessageDeliveryService::decide_incoming_message_convergence(
                "me",
                &incoming,
                Some(&local),
                None
            ),
            IncomingMessageConvergenceDecision::EmitReceived
        );
        incoming.conversation_id = "c".into();
        local.sender_id = "other".into();
        assert_eq!(
            MessageDeliveryService::decide_incoming_message_convergence(
                "me",
                &incoming,
                Some(&local),
                None
            ),
            IncomingMessageConvergenceDecision::EmitReceived
        );
    }

    #[test]
    fn incoming_duplicate_by_server_id_is_dropped() {
        let mut incoming = IMMessage::new(flare_proto::common::Message::default());
        incoming.server_id = "server-1".to_string();
        incoming.sender_id = "u2".to_string();

        let decision = MessageDeliveryService::decide_incoming_message_convergence(
            "u1",
            &incoming,
            None,
            Some(&incoming),
        );

        assert_eq!(decision, IncomingMessageConvergenceDecision::DropDuplicate);
    }

    #[test]
    fn incoming_server_backed_created_status_is_normalized_to_sent() {
        let mut incoming = IMMessage::new(flare_proto::common::Message::default());
        incoming.server_id = "server-1".to_string();
        incoming.conversation_seq = 7;
        incoming.status = MessageStatus::Created as i32;

        MessageDeliveryService::normalize_incoming_server_state(&mut incoming);

        assert_eq!(incoming.status, MessageStatus::Sent as i32);

        let mut local_only = IMMessage::new(flare_proto::common::Message::default());
        local_only.status = MessageStatus::Created as i32;

        MessageDeliveryService::normalize_incoming_server_state(&mut local_only);

        assert_eq!(local_only.status, MessageStatus::Created as i32);
    }

    #[test]
    fn incoming_self_echo_is_send_ack_not_read_receipt() {
        let mut local = IMMessage::new(flare_proto::common::Message::default());
        local.client_msg_id = "client-1".to_string();
        local.server_id = "client-1".to_string();
        local.sender_id = "u1".to_string();
        local.status = MessageStatus::Created as i32;
        local.is_read = false;
        local.local_state.sending = true;
        local.local_state.is_local = true;
        local.local_state.sort_ts = 42;

        let mut incoming = IMMessage::new(flare_proto::common::Message::default());
        incoming.client_msg_id = "client-1".to_string();
        incoming.server_id = "server-1".to_string();
        incoming.sender_id = "u1".to_string();
        incoming.conversation_seq = 7;
        incoming.status = MessageStatus::Persisted as i32;
        incoming.is_read = true;

        let merged = MessageDeliveryService::merge_incoming_as_sent(Some(&local), &incoming);

        assert_eq!(merged.server_id, "server-1");
        assert_eq!(merged.conversation_seq, 7);
        assert_eq!(merged.status, MessageStatus::Sent as i32);
        assert!(!merged.is_read);
        assert!(!merged.local_state.sending);
        assert!(!merged.local_state.is_local);
        assert_eq!(merged.local_state.sort_ts, 42);
    }

    #[test]
    fn send_ack_sanitizer_never_preserves_read_state() {
        let mut message = IMMessage::new(flare_proto::common::Message::default());
        message.status = MessageStatus::Persisted as i32;
        message.is_read = true;
        message.local_state.sending = true;
        message.local_state.is_local = true;

        let sanitized = MessageDeliveryService::sanitize_send_ack_message(&message);

        assert_eq!(sanitized.status, MessageStatus::Sent as i32);
        assert!(!sanitized.is_read);
        assert!(!sanitized.local_state.sending);
        assert!(!sanitized.local_state.is_local);
    }
}
