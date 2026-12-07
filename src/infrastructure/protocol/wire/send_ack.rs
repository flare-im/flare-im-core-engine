//! 读写 `SendAck`：服务端对一次发送的回执（受理、落库、拒发）。本地消息怎么随之变化在
//! [`MessageDeliveryService`]，这里只解释与合成回执这个 wire 包。

use flare_im_core_protocol_grpc_types::common::{
    ErrorCode as ProtoErrorCode, SendAccepted, SendAck, SendAckDurability, send_ack,
};

use crate::domain::message::model::IMMessage;
use crate::domain::message::{
    APP_UNAVAILABLE_REASON, DeliveryLocalSnapshot, MessageDeliveryService, SendFailure,
};
use crate::error::ErrorCode;

pub fn mark_sent_from_ack(message: &IMMessage, ack: &SendAck) -> IMMessage {
    match durable_accepted_from_ack(ack) {
        Some(accepted) => MessageDeliveryService::mark_sent(
            message,
            &accepted.server_msg_id,
            accepted.conversation_seq,
            accepted.server_time,
        ),
        None => message.clone(),
    }
}

pub fn accepted_from_ack(ack: &SendAck) -> Option<&SendAccepted> {
    match ack.result.as_ref() {
        Some(send_ack::Result::Accepted(accepted)) => Some(accepted),
        _ => None,
    }
}

pub fn durable_accepted_from_ack(ack: &SendAck) -> Option<&SendAccepted> {
    let accepted = accepted_from_ack(ack)?;
    match accepted.durability() {
        SendAckDurability::Persisted => Some(accepted),
        SendAckDurability::Unspecified
        | SendAckDurability::TransientAccepted
        | SendAckDurability::WalAccepted
        | SendAckDurability::BrokerAccepted => None,
    }
}

/// SendAck 的错误是否是服务端的暂时性拒绝：服务暂不可用、超时、限流或要求重试。
///
/// 这类拒绝用同一个 `client_msg_id` 稍后重发即可——message-ingest 按它做摄入幂等，重发
/// 不会多出一条消息（首发其实已成功时直接回放首发的结果；首发还在处理时回
/// `SERVICE_UNAVAILABLE` 让客户端稍后再来）。其余错误（参数非法、无权限、应用不可用、
/// 内部错误等）重发也不会变，按终态失败处理。
pub fn is_retryable_ack_error(ack: &SendAck) -> bool {
    let Some(send_ack::Result::Error(error)) = ack.result.as_ref() else {
        return false;
    };
    if error.reason.contains(APP_UNAVAILABLE_REASON)
        || error.message.contains(APP_UNAVAILABLE_REASON)
    {
        return false;
    }
    matches!(
        ProtoErrorCode::try_from(error.code),
        Ok(ProtoErrorCode::Unavailable
            | ProtoErrorCode::Timeout
            | ProtoErrorCode::RateLimited
            | ProtoErrorCode::SlowDown
            | ProtoErrorCode::NeedsRetry)
    )
}

pub fn error_message_from_ack(ack: &SendAck) -> Option<String> {
    match ack.result.as_ref() {
        Some(send_ack::Result::Error(error)) => {
            let detail = if error.message.trim().is_empty() {
                error.code.to_string()
            } else {
                error.message.clone()
            };
            Some(detail)
        }
        _ => None,
    }
}

/// The structured failure of a rejected SendAck: the server's code, its typed reason
/// (`ErrorDetail.reason`) and message. `None` when the ack is not a rejection.
pub fn send_failure_from_ack(ack: &SendAck) -> Option<SendFailure> {
    let Some(send_ack::Result::Error(error)) = ack.result.as_ref() else {
        return None;
    };
    let message = error_message_from_ack(ack).unwrap_or_default();
    let code = crate::error::from_rpc_status(error.code, message.clone())
        .code()
        .unwrap_or(ErrorCode::GeneralError);
    let mut failure = SendFailure::local(code, message);
    failure.machine_reason = error.reason.trim().to_owned();
    failure
        .details
        .insert("remoteCode".to_owned(), error.code.to_string());
    Some(failure)
}

pub fn synthetic_ack(client_msg_id: &str, snapshot: &DeliveryLocalSnapshot) -> SendAck {
    SendAck {
        client_msg_id: client_msg_id.to_string(),
        conversation_id: snapshot.conversation_id.clone(),
        result: Some(send_ack::Result::Accepted(SendAccepted {
            server_msg_id: snapshot.server_id.clone(),
            conversation_seq: snapshot.seq,
            server_time: 0,
            durability: SendAckDurability::Persisted as i32,
        })),
        ..Default::default()
    }
}

pub fn synthetic_ack_from_incoming(incoming: &IMMessage) -> SendAck {
    SendAck {
        client_msg_id: incoming.client_msg_id.clone(),
        conversation_id: incoming.conversation_id.clone(),
        result: Some(send_ack::Result::Accepted(SendAccepted {
            server_msg_id: incoming.server_id.clone(),
            conversation_seq: incoming.conversation_seq,
            server_time: incoming.created_at as i64,
            durability: SendAckDurability::Persisted as i32,
        })),
        ..Default::default()
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/infrastructure/protocol/wire/send_ack/tests.rs"]
mod tests;
