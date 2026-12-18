public func sdkErrorPayloadToJson(request: SdkErrorPayload): String {
    let json = CjJsonObject()
    jsonPutString(json, "code", request.code)
    jsonPutString(json, "message", request.message)
    match (request.operation) {
        case Some(value) => jsonPutString(json, "operation", value)
        case None => ()
    }
    match (request.retryable) {
        case Some(value) => jsonPutBool(json, "retryable", value)
        case None => ()
    }
    jsonPutRaw(json, "details", request.details)
    return json.toJsonString()
}

public func sdkErrorPayloadFromJson(raw: String): SdkErrorPayload {
    return sdkErrorPayloadFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func sdkErrorPayloadFromObject(object: CjJsonObject): SdkErrorPayload {
    let code = jsonStringField(object, "code", "")
    let message = jsonStringField(object, "message", "")
    let operation: ?String = jsonOptionalStringField(object, "operation")
    let retryable: ?Bool = jsonOptionalBoolField(object, "retryable")
    let details = jsonRawField(object, "details", "{}")
    return SdkErrorPayload(
        code: code,
        message: message,
        operation: operation,
        retryable: retryable,
        details: details
    )
}

public func sdkEventEnvelopeToJson(request: SdkEventEnvelope): String {
    let json = CjJsonObject()
    jsonPutString(json, "eventId", request.eventId)
    jsonPutInt(json, "kind", enumWireIndex(SDK_EVENT_KIND_WIRE_ORDER, request.kind))
    jsonPutString(json, "name", request.name)
    jsonPutInt(json, "occurredAt", Int64(request.occurredAt))
    match (request.traceId) {
        case Some(value) => jsonPutString(json, "traceId", value)
        case None => ()
    }
    jsonPutRaw(json, "payload", request.payload)
    return json.toJsonString()
}

public func sdkEventEnvelopeFromJson(raw: String): SdkEventEnvelope {
    return sdkEventEnvelopeFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func sdkEventEnvelopeFromObject(object: CjJsonObject): SdkEventEnvelope {
    let eventId = jsonStringField(object, "eventId", "")
    let kind = jsonEnumField(SDK_EVENT_KIND_WIRE_ORDER, object, "kind", SdkEventKind.Lifecycle)
    let name = jsonStringField(object, "name", "")
    let occurredAt = UInt64(jsonIntField(object, "occurredAt", 0))
    let traceId: ?String = jsonOptionalStringField(object, "traceId")
    let payload = jsonRawField(object, "payload", "{}")
    return SdkEventEnvelope(
        eventId: eventId,
        kind: kind,
        name: name,
        occurredAt: occurredAt,
        traceId: traceId,
        payload: payload
    )
}

public func lifecycleEventToJson(request: LifecycleEvent): String {
    let json = CjJsonObject()
    jsonPutInt(json, "name", enumWireIndex(LIFECYCLE_EVENT_NAME_WIRE_ORDER, request.name))
    jsonPutString(json, "operation", request.operation)
    match (request.userId) {
        case Some(value) => jsonPutString(json, "userId", value)
        case None => ()
    }
    match (request.sessionId) {
        case Some(value) => jsonPutString(json, "sessionId", value)
        case None => ()
    }
    match (request.error) {
        case Some(value) => jsonPutRaw(json, "error", sdkErrorPayloadToJson(value))
        case None => ()
    }
    return json.toJsonString()
}

public func lifecycleEventFromJson(raw: String): LifecycleEvent {
    return lifecycleEventFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func lifecycleEventFromObject(object: CjJsonObject): LifecycleEvent {
    let name = jsonEnumField(LIFECYCLE_EVENT_NAME_WIRE_ORDER, object, "name", LifecycleEventName.Initializing)
    let operation = jsonStringField(object, "operation", "")
    let userId: ?String = jsonOptionalStringField(object, "userId")
    let sessionId: ?String = jsonOptionalStringField(object, "sessionId")
    let error: ?SdkErrorPayload = match (object.get("error")) {
            case Some(value) => Some(sdkErrorPayloadFromObject(value.asObject()))
            case None => None
        }
    return LifecycleEvent(
        name: name,
        operation: operation,
        userId: userId,
        sessionId: sessionId,
        error: error
    )
}

public func messageReceivedEventToJson(request: MessageReceivedEvent): String {
    let json = CjJsonObject()
    jsonPutRaw(json, "message", messageToJson(request.message))
    return json.toJsonString()
}

public func messageReceivedEventFromJson(raw: String): MessageReceivedEvent {
    return messageReceivedEventFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func messageReceivedEventFromObject(object: CjJsonObject): MessageReceivedEvent {
    let message = match (object.get("message")) {
            case Some(value) => messageFromObject(value.asObject())
            case None => messageFromJson("{}")
        }
    return MessageReceivedEvent(
        message: message
    )
}

public func messageReceivedBatchEventToJson(request: MessageReceivedBatchEvent): String {
    let json = CjJsonObject()
    jsonPutRaw(json, "messages", request.messages)
    return json.toJsonString()
}

public func messageReceivedBatchEventFromJson(raw: String): MessageReceivedBatchEvent {
    return messageReceivedBatchEventFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func messageReceivedBatchEventFromObject(object: CjJsonObject): MessageReceivedBatchEvent {
    let messages = jsonRawField(object, "messages", "[]")
    return MessageReceivedBatchEvent(
        messages: messages
    )
}

public func messageSendAckEventToJson(request: MessageSendAckEvent): String {
    let json = CjJsonObject()
    jsonPutRaw(json, "ack", sendMessageResponseToJson(request.ack))
    return json.toJsonString()
}

public func messageSendAckEventFromJson(raw: String): MessageSendAckEvent {
    return messageSendAckEventFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func messageSendAckEventFromObject(object: CjJsonObject): MessageSendAckEvent {
    let ack = match (object.get("ack")) {
            case Some(value) => sendMessageResponseFromObject(value.asObject())
            case None => sendMessageResponseFromJson("{}")
        }
    return MessageSendAckEvent(
        ack: ack
    )
}

public func messageSendFailedEventToJson(request: MessageSendFailedEvent): String {
    let json = CjJsonObject()
    jsonPutString(json, "clientMsgId", request.clientMsgId)
    jsonPutString(json, "reason", request.reason)
    match (request.error) {
        case Some(value) => jsonPutRaw(json, "error", sdkErrorPayloadToJson(value))
        case None => ()
    }
    return json.toJsonString()
}

public func messageSendFailedEventFromJson(raw: String): MessageSendFailedEvent {
    return messageSendFailedEventFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func messageSendFailedEventFromObject(object: CjJsonObject): MessageSendFailedEvent {
    let clientMsgId = jsonStringField(object, "clientMsgId", "")
    let reason = jsonStringField(object, "reason", "")
    let error: ?SdkErrorPayload = match (object.get("error")) {
            case Some(value) => Some(sdkErrorPayloadFromObject(value.asObject()))
            case None => None
        }
    return MessageSendFailedEvent(
        clientMsgId: clientMsgId,
        reason: reason,
        error: error
    )
}

public func messageMutationEventToJson(request: MessageMutationEvent): String {
    let json = CjJsonObject()
    jsonPutInt(json, "name", enumWireIndex(MESSAGE_EVENT_NAME_WIRE_ORDER, request.name))
    jsonPutString(json, "conversationId", request.conversationId)
    match (request.messageId) {
        case Some(value) => jsonPutString(json, "messageId", value)
        case None => ()
    }
    match (request.serverMsgId) {
        case Some(value) => jsonPutString(json, "serverMsgId", value)
        case None => ()
    }
    match (request.userId) {
        case Some(value) => jsonPutString(json, "userId", value)
        case None => ()
    }
    match (request.reason) {
        case Some(value) => jsonPutString(json, "reason", value)
        case None => ()
    }
    return json.toJsonString()
}

public func messageMutationEventFromJson(raw: String): MessageMutationEvent {
    return messageMutationEventFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func messageMutationEventFromObject(object: CjJsonObject): MessageMutationEvent {
    let name = jsonEnumField(MESSAGE_EVENT_NAME_WIRE_ORDER, object, "name", MessageEventName.Received)
    let conversationId = jsonStringField(object, "conversationId", "")
    let messageId: ?String = jsonOptionalStringField(object, "messageId")
    let serverMsgId: ?String = jsonOptionalStringField(object, "serverMsgId")
    let userId: ?String = jsonOptionalStringField(object, "userId")
    let reason: ?String = jsonOptionalStringField(object, "reason")
    return MessageMutationEvent(
        name: name,
        conversationId: conversationId,
        messageId: messageId,
        serverMsgId: serverMsgId,
        userId: userId,
        reason: reason
    )
}

public func typingEventToJson(request: TypingEvent): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    jsonPutString(json, "userId", request.userId)
    jsonPutBool(json, "typing", request.typing)
    return json.toJsonString()
}

public func typingEventFromJson(raw: String): TypingEvent {
    return typingEventFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func typingEventFromObject(object: CjJsonObject): TypingEvent {
    let conversationId = jsonStringField(object, "conversationId", "")
    let userId = jsonStringField(object, "userId", "")
    let typing = jsonBoolField(object, "typing", false)
    return TypingEvent(
        conversationId: conversationId,
        userId: userId,
        typing: typing
    )
}

public func readReceiptEventToJson(request: ReadReceiptEvent): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    jsonPutString(json, "userId", request.userId)
    jsonPutInt(json, "readSeq", Int64(request.readSeq))
    return json.toJsonString()
}

public func readReceiptEventFromJson(raw: String): ReadReceiptEvent {
    return readReceiptEventFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func readReceiptEventFromObject(object: CjJsonObject): ReadReceiptEvent {
    let conversationId = jsonStringField(object, "conversationId", "")
    let userId = jsonStringField(object, "userId", "")
    let readSeq = UInt64(jsonIntField(object, "readSeq", 0))
    return ReadReceiptEvent(
        conversationId: conversationId,
        userId: userId,
        readSeq: readSeq
    )
}

public func reactionChangedEventToJson(request: ReactionChangedEvent): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    jsonPutString(json, "serverMsgId", request.serverMsgId)
    jsonPutString(json, "userId", request.userId)
    jsonPutString(json, "emoji", request.emoji)
    jsonPutInt(json, "action", Int64(request.action))
    return json.toJsonString()
}

public func reactionChangedEventFromJson(raw: String): ReactionChangedEvent {
    return reactionChangedEventFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func reactionChangedEventFromObject(object: CjJsonObject): ReactionChangedEvent {
    let conversationId = jsonStringField(object, "conversationId", "")
    let serverMsgId = jsonStringField(object, "serverMsgId", "")
    let userId = jsonStringField(object, "userId", "")
    let emoji = jsonStringField(object, "emoji", "")
    let action = Int32(jsonIntField(object, "action", 0))
    return ReactionChangedEvent(
        conversationId: conversationId,
        serverMsgId: serverMsgId,
        userId: userId,
        emoji: emoji,
        action: action
    )
}

public func conversationEventToJson(request: ConversationEvent): String {
    let json = CjJsonObject()
    jsonPutInt(json, "name", enumWireIndex(CONVERSATION_EVENT_NAME_WIRE_ORDER, request.name))
    match (request.conversationId) {
        case Some(value) => jsonPutString(json, "conversationId", value)
        case None => ()
    }
    jsonPutRaw(json, "conversationIds", request.conversationIds)
    match (request.unreadCount) {
        case Some(value) => jsonPutInt(json, "unreadCount", Int64(value))
        case None => ()
    }
    return json.toJsonString()
}

public func conversationEventFromJson(raw: String): ConversationEvent {
    return conversationEventFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func conversationEventFromObject(object: CjJsonObject): ConversationEvent {
    let name = jsonEnumField(CONVERSATION_EVENT_NAME_WIRE_ORDER, object, "name", ConversationEventName.Synced)
    let conversationId: ?String = jsonOptionalStringField(object, "conversationId")
    let conversationIds = jsonRawField(object, "conversationIds", "[]")
    let unreadCount: ?UInt32 = jsonOptionalUInt32Field(object, "unreadCount")
    return ConversationEvent(
        name: name,
        conversationId: conversationId,
        conversationIds: conversationIds,
        unreadCount: unreadCount
    )
}

public func presenceChangedEventToJson(request: PresenceChangedEvent): String {
    let json = CjJsonObject()
    match (request.conversationId) {
        case Some(value) => jsonPutString(json, "conversationId", value)
        case None => ()
    }
    jsonPutString(json, "userId", request.userId)
    jsonPutString(json, "status", request.status)
    jsonPutRaw(json, "extra", request.extra)
    return json.toJsonString()
}

public func presenceChangedEventFromJson(raw: String): PresenceChangedEvent {
    return presenceChangedEventFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func presenceChangedEventFromObject(object: CjJsonObject): PresenceChangedEvent {
    let conversationId: ?String = jsonOptionalStringField(object, "conversationId")
    let userId = jsonStringField(object, "userId", "")
    let status = jsonStringField(object, "status", "")
    let extra = jsonRawField(object, "extra", "{}")
    return PresenceChangedEvent(
        conversationId: conversationId,
        userId: userId,
        status: status,
        extra: extra
    )
}

public func progressEventToJson(request: ProgressEvent): String {
    let json = CjJsonObject()
    jsonPutInt(json, "name", enumWireIndex(PROGRESS_EVENT_NAME_WIRE_ORDER, request.name))
    jsonPutString(json, "operation", request.operation)
    jsonPutInt(json, "current", Int64(request.current))
    jsonPutInt(json, "total", Int64(request.total))
    match (request.taskId) {
        case Some(value) => jsonPutString(json, "taskId", value)
        case None => ()
    }
    match (request.detail) {
        case Some(value) => jsonPutString(json, "detail", value)
        case None => ()
    }
    return json.toJsonString()
}

public func progressEventFromJson(raw: String): ProgressEvent {
    return progressEventFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func progressEventFromObject(object: CjJsonObject): ProgressEvent {
    let name = jsonEnumField(PROGRESS_EVENT_NAME_WIRE_ORDER, object, "name", ProgressEventName.SyncProgress)
    let operation = jsonStringField(object, "operation", "")
    let current = UInt64(jsonIntField(object, "current", 0))
    let total = UInt64(jsonIntField(object, "total", 0))
    let taskId: ?String = jsonOptionalStringField(object, "taskId")
    let detail: ?String = jsonOptionalStringField(object, "detail")
    return ProgressEvent(
        name: name,
        operation: operation,
        current: current,
        total: total,
        taskId: taskId,
        detail: detail
    )
}

public func syncEventToJson(request: SyncEvent): String {
    let json = CjJsonObject()
    jsonPutInt(json, "name", enumWireIndex(SYNC_EVENT_NAME_WIRE_ORDER, request.name))
    match (request.trigger) {
        case Some(value) => jsonPutString(json, "trigger", value)
        case None => ()
    }
    match (request.phase) {
        case Some(value) => jsonPutString(json, "phase", value)
        case None => ()
    }
    match (request.task) {
        case Some(value) => jsonPutString(json, "task", value)
        case None => ()
    }
    match (request.progress) {
        case Some(value) => jsonPutInt(json, "progress", Int64(value))
        case None => ()
    }
    match (request.error) {
        case Some(value) => jsonPutRaw(json, "error", sdkErrorPayloadToJson(value))
        case None => ()
    }
    return json.toJsonString()
}

public func syncEventFromJson(raw: String): SyncEvent {
    return syncEventFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func syncEventFromObject(object: CjJsonObject): SyncEvent {
    let name = jsonEnumField(SYNC_EVENT_NAME_WIRE_ORDER, object, "name", SyncEventName.StateChanged)
    let trigger: ?String = jsonOptionalStringField(object, "trigger")
    let phase: ?String = jsonOptionalStringField(object, "phase")
    let task: ?String = jsonOptionalStringField(object, "task")
    let progress: ?UInt32 = jsonOptionalUInt32Field(object, "progress")
    let error: ?SdkErrorPayload = match (object.get("error")) {
            case Some(value) => Some(sdkErrorPayloadFromObject(value.asObject()))
            case None => None
        }
    return SyncEvent(
        name: name,
        trigger: trigger,
        phase: phase,
        task: task,
        progress: progress,
        error: error
    )
}

public func messageFromEnvelopeJson(raw: String): Message {
    let object = wireDecodeResponseObject(jsonObjectFromRaw(raw))
    return match (object.get("message")) {
        case Some(value) => messageFromObject(value.asObject())
        case None => messageFromObject(object)
    }
}



public func messageKeyToJson(request: MessageKey): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    jsonPutString(json, "senderId", request.senderId)
    jsonPutString(json, "clientMsgId", request.clientMsgId)
    return json.toJsonString()
}

public func mediaUploadRecoveryRequestToJson(request: MediaUploadRecoveryRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "sourceKind", request.sourceKind)
    return json.toJsonString()
}

public func mediaTransferRequestToJson(request: MediaTransferRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "transferId", request.transferId)
    return json.toJsonString()
}

public func planAttachmentsRequestToJson(request: PlanAttachmentsRequest): String {
    let json = CjJsonObject()
    json.put("candidates", jsonValueFromRaw(request.candidates).asArray())
    return json.toJsonString()
}

public func copyableImageRequestToJson(request: CopyableImageRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "messageId", request.messageId)
    match (request.imageIndex) {
        case Some(value) => jsonPutInt(json, "imageIndex", Int64(value))
        case None => ()
    }
    match (request.quoted) {
        case Some(value) => jsonPutBool(json, "quoted", value)
        case None => ()
    }
    return json.toJsonString()
}

public func mediaUploadRecoveryFromJson(raw: String): MediaUploadRecovery {
    let object = wireDecodeResponseObject(jsonObjectFromRaw(raw))
    return MediaUploadRecovery(sameSession: jsonBoolField(object, "sameSession", false), afterRestart: jsonBoolField(object, "afterRestart", false), requiresSourceReselection: jsonBoolField(object, "requiresSourceReselection", false))
}

public func mediaTransferCancellationFromJson(raw: String): MediaTransferCancellation {
    let object = wireDecodeResponseObject(jsonObjectFromRaw(raw))
    return MediaTransferCancellation(cancelled: jsonBoolField(object, "cancelled", false))
}

public func messageLookupResponseFromJson(raw: String): MessageLookupResponse {
    let object = wireDecodeResponseObject(jsonObjectFromRaw(raw))
    let message: ?Message = match (jsonOptionalRawField(object, "message")) {
        case Some(value) => if (value == "null") { None } else { Some(messageFromJson(value)) }
        case None => None
    }
    return MessageLookupResponse(message: message, freshness: timelineFreshnessFromObject(object))
}

public func conversationLookupResponseFromJson(raw: String): ConversationLookupResponse {
    let object = wireDecodeResponseObject(jsonObjectFromRaw(raw))
    let conversation: ?Conversation = match (jsonOptionalRawField(object, "conversation")) {
        case Some(value) => if (value == "null") { None } else { Some(conversationFromObject(jsonObjectFromRaw(value))) }
        case None => None
    }
    return ConversationLookupResponse(conversation: conversation, freshness: timelineFreshnessFromObject(object))
}

public func conversationMemberRequestToJson(request: ConversationMemberRequest): String {
    let json = CjJsonObject()
    let user = CjJsonObject()
    jsonPutString(user, "userId", request.user.userId)
    jsonPutString(json, "conversationId", request.conversationId)
    json.put("user", user)
    return json.toJsonString()
}

public func conversationMemberResponseFromJson(raw: String): ConversationMemberResponse {
    let object = wireDecodeResponseObject(jsonObjectFromRaw(raw))
    let member: ?ConversationParticipant = match (jsonOptionalRawField(object, "member")) {
        case Some(value) => if (value == "null") { None } else { Some(conversationParticipantFromJson(value)) }
        case None => None
    }
    return ConversationMemberResponse(member: member, freshness: timelineFreshnessFromObject(object))
}

public func confirmationRequestToJson(request: ConfirmationRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    jsonPutString(json, "senderId", request.senderId)
    jsonPutString(json, "clientMsgId", request.clientMsgId)
    jsonPutInt(json, "timeoutMs", Int64(request.timeoutMs))
    return json.toJsonString()
}

private func confirmationField(object: CjJsonObject, key: String): String {
    match (jsonOptionalStringField(object, key)) {
        case Some(value) => return value
        case None => throw Exception("SendConfirmation.${key} must be a string")
    }
}

public func sendConfirmationFromJson(raw: String): SendConfirmation {
    let object = wireDecodeResponseObject(jsonObjectFromRaw(raw))
    match (confirmationField(object, "state")) {
        case "persisted" =>
            let seq = match (jsonOptionalInt64Field(object, "conversationSeq")) {
                case Some(value) => if (value >= 0) { UInt64(value) } else {
                    throw Exception("SendConfirmation.conversationSeq must be unsigned")
                }
                case None => throw Exception("SendConfirmation.conversationSeq is required")
            }
            return SendConfirmation(
                state: SendConfirmationState.Persisted,
                serverId: Some(confirmationField(object, "serverId")),
                conversationSeq: Some(seq)
            )
        case "failed" => return SendConfirmation(
            state: SendConfirmationState.Failed,
            reason: Some(confirmationField(object, "reason"))
        )
        case _ => throw Exception("SendConfirmation.state is unknown")
    }
}

// RUST-OWNED WIRE BOUNDARY: BEGIN
public func wireEncodeRequest(raw: String): String {
    return raw
}

public func wireDecodeResponse(raw: String): String {
    return raw
}

public func wireDecodeResponseObject(object: CjJsonObject): CjJsonObject {
    return object
}
// RUST-OWNED WIRE BOUNDARY: END
