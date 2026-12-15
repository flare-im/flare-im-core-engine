//! `messages.sendMessage` in the native map adapters: the one method whose adapter also reports
//! the outcome to a direct `MessageSendCallback`, so its body is not the plain invoke/decode shape.

use serde_json::Value;

use crate::{json_quote, str_field};

pub(super) fn is_send_message_with_callback(module: &Value, method: &Value) -> bool {
    str_field(module, "key") == "messages" && str_field(method, "name") == "sendMessage"
}

pub(super) fn kotlin_send_message(descriptor: &str, operation: &str) -> Vec<String> {
    [
        "    override suspend fun sendMessage(request: SendMessageRequest, callback: MessageSendCallback?): SendMessageResponse {".to_string(),
        "        val wireRequest = sendMessageRequestToMap(request).toMutableMap()".to_string(),
        "        request.message.retentionPolicy?.let { policy ->".to_string(),
        "            wireRequest[\"message\"] = messageToWireMap(request.message) + (\"retentionPolicy\" to policy)".to_string(),
        "        }".to_string(),
        "        try {".to_string(),
        format!("            val ack = invokeSendAck(bridge, NativeCallMap.{descriptor}, wireRequest)"),
        "            callback?.onSuccess(MessageSendAckEvent(ack = ack))".to_string(),
        "            return ack".to_string(),
        "        } catch (error: Throwable) {".to_string(),
        format!("            val payload = sdkErrorPayloadFromThrowable(error, {})", json_quote(operation)),
        "            callback?.onFailure(".to_string(),
        "                MessageSendFailedEvent(".to_string(),
        "                    clientMsgId = request.message.clientMsgId,".to_string(),
        "                    reason = payload.message,".to_string(),
        "                    error = payload,".to_string(),
        "                ),".to_string(),
        "            )".to_string(),
        "            throw error".to_string(),
        "        }".to_string(),
        "    }".to_string(),
    ]
    .into()
}

pub(super) fn swift_send_message(descriptor: &str, operation: &str) -> Vec<String> {
    [
        "    public func sendMessage(_ request: SendMessageRequest, callback: (any MessageSendCallback)?) async throws -> SendMessageResponse {".to_string(),
        "        let wireRequest = messageToWireMap(request.message)".to_string(),
        "        do {".to_string(),
        format!("            let raw = try await invokeMap(bridge, descriptor: NativeCallMap.{descriptor}, request: wireRequest)"),
        "            let ack = try sendAckFromJson(raw)".to_string(),
        "            callback?.onSuccess(MessageSendAckEvent(ack: ack))".to_string(),
        "            return ack".to_string(),
        "        } catch {".to_string(),
        format!("            let payload = sdkErrorPayload(from: error, operation: {})", json_quote(operation)),
        "            callback?.onFailure(MessageSendFailedEvent(".to_string(),
        "                clientMsgId: request.message.clientMsgId,".to_string(),
        "                reason: payload.message,".to_string(),
        "                error: payload".to_string(),
        "            ))".to_string(),
        "            throw error".to_string(),
        "        }".to_string(),
        "    }".to_string(),
    ]
    .into()
}

pub(super) fn arkts_send_message(descriptor: &str, operation: &str) -> Vec<String> {
    [
        "  async sendMessage(request: SendMessageRequest, callback?: MessageSendCallback): Promise<SendMessageResponse> {".to_string(),
        "    const wireRequest = sendMessageRequestToMap(request);".to_string(),
        "    if (request.message.retentionPolicy !== undefined) {".to_string(),
        "      const message = wireRequest['message'] as Record<string, Object>;".to_string(),
        "      message['retentionPolicy'] = request.message.retentionPolicy;".to_string(),
        "    }".to_string(),
        "    try {".to_string(),
        format!("      const ack = await invokeSendAck(this.bridge, NativeCallMap.{descriptor}, wireRequest);"),
        "      callback?.onSuccess?.({ ack });".to_string(),
        "      return ack;".to_string(),
        "    } catch (error) {".to_string(),
        format!("      const payload = sdkErrorPayloadFromError(error as Object, {});", json_quote(operation)),
        "      callback?.onFailure?.({".to_string(),
        "        clientMsgId: request.message.clientMsgId,".to_string(),
        "        reason: payload.message,".to_string(),
        "        error: payload,".to_string(),
        "      });".to_string(),
        "      throw error;".to_string(),
        "    }".to_string(),
        "  }".to_string(),
    ]
    .into()
}

/// Cangjie's `MessagesApi` declares only `sendMessage(request)`; the callback overload sits beside it.
pub(super) fn cangjie_send_message(descriptor: &str) -> Vec<String> {
    [
        "    public func sendMessage(request: SendMessageRequest): SendMessageResponse {".to_string(),
        "        return sendMessage(request, None)".to_string(),
        "    }".to_string(),
        String::new(),
        "    public func sendMessage(request: SendMessageRequest, callback: ?MessageSendCallback): SendMessageResponse {".to_string(),
        "        let body = sendMessageRequestToJson(request)".to_string(),
        "        let wireRequest = match (request.message.retentionPolicy) {".to_string(),
        "            case Some(policy) =>".to_string(),
        "                let envelope = jsonObjectFromRaw(body)".to_string(),
        "                let message = jsonObjectFromRaw(jsonRawField(envelope, \"message\", \"{}\"))".to_string(),
        "                jsonPutString(message, \"retentionPolicy\", policy)".to_string(),
        "                jsonPutRaw(envelope, \"message\", message.toJsonString())".to_string(),
        "                envelope.toJsonString()".to_string(),
        "            case None => body".to_string(),
        "        }".to_string(),
        format!("        let raw = bridge.invoke(descriptor: NativeCallMap.{descriptor}, requestJson: wireEncodeRequest(wireRequest))"),
        "        let ack = sendMessageResponseFromJson(raw)".to_string(),
        "        match (callback) {".to_string(),
        "            case Some(cb) => cb.onSuccess(MessageSendAckEvent(ack: ack))".to_string(),
        "            case None => ()".to_string(),
        "        }".to_string(),
        "        return ack".to_string(),
        "    }".to_string(),
    ]
    .into()
}
