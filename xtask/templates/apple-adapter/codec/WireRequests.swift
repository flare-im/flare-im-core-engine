func normalizeRichDocFromHtmlRequestToMap(_ request: NormalizeRichDocFromHtmlRequest) -> [String: AnySendable] {
    [
        "html": wrapSendable(request.html),
    ]
}
func normalizeRichDocFromDocJsonRequestToMap(_ request: NormalizeRichDocFromDocJsonRequest) -> [String: AnySendable] {
    [
        "docJson": wrapSendable(request.docJson),
    ]
}
func richDocV2NormalizedToMap(_ request: RichDocV2Normalized) -> [String: AnySendable] {
    [
        "docJson": wrapSendable(request.docJson),
        "contentSchema": wrapSendable(request.contentSchema),
        "version": wrapSendable(request.version),
        "plainText": wrapSendable(request.plainText),
        "searchText": wrapSendable(request.searchText),
        "renderHints": wrapSendable(plainJsonObject(request.renderHints)),
        "inputFormat": wrapSendable(request.inputFormat),
        "sourcePayload": wrapSendable(optionalPlainJsonObject(request.sourcePayload)),
    ]
}
func buildSystemMessageRequestToMap(_ request: BuildSystemMessageRequest) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "eventKind": wrapSendable(request.eventKind),
        "body": wrapSendable(request.body),
    ]
}
func buildNotificationMessageRequestToMap(_ request: BuildNotificationMessageRequest) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "title": wrapSendable(request.title),
        "body": wrapSendable(request.body),
    ]
}
func buildCustomMessageRequestToMap(_ request: BuildCustomMessageRequest) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "type": wrapSendable(request.type),
    ]
}
func buildPlaceholderMessageRequestToMap(_ request: BuildPlaceholderMessageRequest) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "reason": wrapSendable(request.reason),
    ]
}
func buildWithContentMessageRequestToMap(_ request: BuildWithContentMessageRequest) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "content": AnySendable(messageContentToWireMap(request.content).mapValues { $0.value }),
    ]
}
func sdkErrorPayloadToMap(_ request: SdkErrorPayload) -> [String: AnySendable] {
    [
        "code": wrapSendable(request.code),
        "machineReason": wrapSendable(request.machineReason),
        "message": wrapSendable(request.message),
        "operation": wrapSendable(request.operation),
        "retryable": wrapSendable(request.retryable),
        "details": wrapSendable(request.details),
    ]
}
func sdkEventEnvelopeToMap(_ request: SdkEventEnvelope) -> [String: AnySendable] {
    [
        "eventId": wrapSendable(request.eventId),
        "kind": wrapSendable(request.kind.rawValue),
        "name": wrapSendable(request.name),
        "occurredAt": wrapSendable(request.occurredAt),
        "traceId": wrapSendable(request.traceId),
        "payload": wrapSendable(plainJsonObject(request.payload)),
    ]
}
func lifecycleEventToMap(_ request: LifecycleEvent) -> [String: AnySendable] {
    [
        "name": wrapSendable(request.name.rawValue),
        "operation": wrapSendable(request.operation),
        "userId": wrapSendable(request.userId),
        "sessionId": wrapSendable(request.sessionId),
        "error": wrapSendable(request.error),
    ]
}
func messageReceivedEventToMap(_ request: MessageReceivedEvent) -> [String: AnySendable] {
    [
        "message": wrapSendable(request.message),
    ]
}
func messageReceivedBatchEventToMap(_ request: MessageReceivedBatchEvent) -> [String: AnySendable] {
    [
        "messages": AnySendable(request.messages.map { messageToWireMap($0).mapValues { $0.value } }),
    ]
}
func messageSendAckEventToMap(_ request: MessageSendAckEvent) -> [String: AnySendable] {
    [
        "ack": wrapSendable(request.ack),
    ]
}
func messageSendFailedEventToMap(_ request: MessageSendFailedEvent) -> [String: AnySendable] {
    [
        "clientMsgId": wrapSendable(request.clientMsgId),
        "reason": wrapSendable(request.reason),
        "error": wrapSendable(request.error),
    ]
}
func messageMutationEventToMap(_ request: MessageMutationEvent) -> [String: AnySendable] {
    [
        "name": wrapSendable(request.name.rawValue),
        "conversationId": wrapSendable(request.conversationId),
        "messageId": wrapSendable(request.messageId),
        "serverMsgId": wrapSendable(request.serverMsgId),
        "userId": wrapSendable(request.userId),
        "reason": wrapSendable(request.reason),
    ]
}
func typingEventToMap(_ request: TypingEvent) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "userId": wrapSendable(request.userId),
        "typing": wrapSendable(request.typing),
    ]
}
func readReceiptEventToMap(_ request: ReadReceiptEvent) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "userId": wrapSendable(request.userId),
        "readSeq": wrapSendable(request.readSeq),
    ]
}
func reactionChangedEventToMap(_ request: ReactionChangedEvent) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "serverMsgId": wrapSendable(request.serverMsgId),
        "userId": wrapSendable(request.userId),
        "emoji": wrapSendable(request.emoji),
        "action": wrapSendable(request.action),
    ]
}
func conversationEventToMap(_ request: ConversationEvent) -> [String: AnySendable] {
    [
        "name": wrapSendable(request.name.rawValue),
        "conversationId": wrapSendable(request.conversationId),
        "conversationIds": wrapSendable(request.conversationIds),
        "unreadCount": wrapSendable(request.unreadCount),
    ]
}
func presenceChangedEventToMap(_ request: PresenceChangedEvent) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "userId": wrapSendable(request.userId),
        "status": wrapSendable(request.status),
        "extra": wrapSendable(request.extra),
    ]
}
func progressEventToMap(_ request: ProgressEvent) -> [String: AnySendable] {
    [
        "name": wrapSendable(request.name.rawValue),
        "operation": wrapSendable(request.operation),
        "current": wrapSendable(request.current),
        "total": wrapSendable(request.total),
        "taskId": wrapSendable(request.taskId),
        "detail": wrapSendable(request.detail),
    ]
}
func syncEventToMap(_ request: SyncEvent) -> [String: AnySendable] {
    [
        "name": wrapSendable(request.name.rawValue),
        "trigger": wrapSendable(request.trigger),
        "phase": wrapSendable(request.phase),
        "task": wrapSendable(request.task),
        "progress": wrapSendable(request.progress),
        "error": wrapSendable(request.error),
    ]
}

func sendMessageRequestToMap(_ request: SendMessageRequest) -> [String: AnySendable] {
    var result: [String: AnySendable] = ["message": AnySendable(messageToWireMap(request.message))]
    if let expected = request.expectedUserId { result["expectedUserId"] = AnySendable(expected) }
    return result
}

func messageContentToWireMap(_ content: MessageContent) -> [String: AnySendable] {
    var out = content.data.mapValues { AnySendable($0) }
    out["contentType"] = AnySendable(content.contentType.rawValue)
    return out
}

func messageToWireMap(_ message: Message) -> [String: AnySendable] {
    var out: [String: AnySendable] = [
        "serverId": AnySendable(message.serverId),
        "clientMsgId": AnySendable(message.clientMsgId),
        "conversationId": AnySendable(message.conversationId),
        "conversationType": AnySendable(message.conversationType),
        "channelId": AnySendable(message.channelId),
        "senderId": AnySendable(message.senderId),
        "source": AnySendable(message.source),
        "conversationSeq": AnySendable(message.conversationSeq),
        "createdAt": AnySendable(message.createdAt),
        "clientCreatedAt": AnySendable(message.clientCreatedAt),
        "messageType": AnySendable(message.messageType),
        "senderName": AnySendable(message.senderName),
        "senderAvatar": AnySendable(message.senderAvatar),
        "senderDisplayName": AnySendable(message.senderDisplayName),
        "status": AnySendable(message.status),
        "isRead": AnySendable(message.isRead),
        "isRecalled": AnySendable(message.isRecalled),
        "isEdited": AnySendable(message.isEdited),
        "mentionUsers": AnySendable(message.mentionUsers),
        "mentionAll": AnySendable(message.mentionAll),
        "attributes": AnySendable(message.attributes),
        "extensions": AnySendable(message.extensions),
        "reactions": AnySendable(message.reactions.map { reactionEntryToMap($0).mapValues { $0.value } }),
        "version": AnySendable(message.version),
        "updatedAt": AnySendable(message.updatedAt),
        "textPreview": AnySendable(message.textPreview),
        "timelineKey": AnySendable(message.timelineKey),
        "timelineSortTs": AnySendable(message.timelineSortTs),
    ]
    if let content = message.content { out["content"] = AnySendable(messageContentToWireMap(content).mapValues { $0.value }) }
    if let policy = message.retentionPolicy { out["retentionPolicy"] = AnySendable(policy) }
    if let replyTo = message.replyTo { out["replyTo"] = AnySendable(replyTo) }
    if let quotePreview = message.quotePreview { out["quotePreview"] = AnySendable(quotePreview) }
    if let threadId = message.threadId { out["threadId"] = AnySendable(threadId) }
    if let localState = message.localState { out["localState"] = AnySendable(messageLocalStateToMap(localState).mapValues { $0.value }) }
    return out
}

func intValue(_ value: Any?) throws -> UInt64 {
    if let number = value as? UInt64 { return number }
    if let number = value as? UInt { return UInt64(number) }
    if let number = value as? Int, number >= 0 { return UInt64(number) }
    if let number = value as? Int64, number >= 0 { return UInt64(number) }
    if let number = value as? Double, number.isFinite, number >= 0, number.rounded(.towardZero) == number {
        return UInt64(number)
    }
    throw FlareSdkException(
        code: SdkErrorCodes.invalidParameter,
        message: "wire field must be an unsigned integer",
        operation: "wire.decode",
        details: ["expected": "unsigned integer"]
    )
}

func signedIntValue(_ value: Any?) throws -> Int64 {
    if let number = value as? Int64 { return number }
    if let number = value as? Int { return Int64(number) }
    if let number = value as? UInt64, number <= UInt64(Int64.max) { return Int64(number) }
    if let number = value as? UInt, UInt64(number) <= UInt64(Int64.max) { return Int64(number) }
    if let number = value as? Double, number.isFinite, number.rounded(.towardZero) == number,
       number >= -9_223_372_036_854_775_808, number < 9_223_372_036_854_775_808 {
        return Int64(number)
    }
    throw FlareSdkException(
        code: SdkErrorCodes.invalidParameter,
        message: "wire field must be an integer",
        operation: "wire.decode",
        details: ["expected": "integer"]
    )
}

func listOfMaps(_ value: Any?) -> [[String: Any]] {
    guard let items = value as? [Any] else { return [] }
    return items.compactMap { $0 as? [String: Any] }
}

func requiredListOfMaps(_ value: Any?, _ field: String, _ context: String) throws -> [[String: Any]] {
    guard let items = value as? [Any] else {
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "\(context).\(field) must be an array",
            operation: "wire.decode",
            details: ["field": "\(context).\(field)", "expected": "array"]
        )
    }
    return try items.enumerated().map { index, item in
        guard let map = item as? [String: Any] else {
            throw FlareSdkException(
                code: SdkErrorCodes.invalidParameter,
                message: "\(context).\(field)[\(index)] must be an object",
                operation: "wire.decode",
                details: ["field": "\(context).\(field)[\(index)]", "expected": "object"]
            )
        }
        return map
    }
}

func requiredStringField(_ json: [String: Any], _ key: String, _ context: String) throws -> String {
    guard let text = json[key] as? String else {
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "\(context).\(key) is required",
            operation: "wire.decode",
            details: ["field": "\(context).\(key)", "expected": "string"]
        )
    }
    return text
}

func requiredUInt64Field(_ json: [String: Any], _ key: String, _ context: String) throws -> UInt64 {
    guard let value = json[key] else {
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "\(context).\(key) is required",
            operation: "wire.decode",
            details: ["field": "\(context).\(key)", "expected": "unsigned integer"]
        )
    }
    if let number = value as? UInt64 { return number }
    if let number = value as? UInt { return UInt64(number) }
    if let number = value as? Int, number >= 0 { return UInt64(number) }
    if let number = value as? Int64, number >= 0 { return UInt64(number) }
    if let number = value as? Double, number.isFinite, number >= 0, number.rounded(.towardZero) == number {
        return UInt64(number)
    }
    throw FlareSdkException(
        code: SdkErrorCodes.invalidParameter,
        message: "\(context).\(key) must be an unsigned integer",
        operation: "wire.decode",
        details: ["field": "\(context).\(key)", "expected": "unsigned integer"]
    )
}

func requiredBoolField(_ json: [String: Any], _ key: String, _ context: String) throws -> Bool {
    guard let value = json[key] else {
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "\(context).\(key) is required",
            operation: "wire.decode",
            details: ["field": "\(context).\(key)", "expected": "boolean"]
        )
    }
    guard let bool = value as? Bool else {
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "\(context).\(key) must be a boolean",
            operation: "wire.decode",
            details: ["field": "\(context).\(key)", "expected": "boolean"]
        )
    }
    return bool
}

func requiredStringList(_ value: Any?, _ field: String, _ context: String) throws -> [String] {
    guard let items = value as? [Any] else {
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "\(context).\(field) must be an array",
            operation: "wire.decode",
            details: ["field": "\(context).\(field)", "expected": "array"]
        )
    }
    return try items.enumerated().map { index, item in
        guard let text = item as? String else {
            throw FlareSdkException(
                code: SdkErrorCodes.invalidParameter,
                message: "\(context).\(field)[\(index)] must be a string",
                operation: "wire.decode",
                details: ["field": "\(context).\(field)[\(index)]", "expected": "string"]
            )
        }
        return text
    }
}

func requiredStringMap(_ value: Any?, _ field: String, _ context: String) throws -> [String: String] {
    guard let map = value as? [String: Any] else {
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "\(context).\(field) must be an object",
            operation: "wire.decode",
            details: ["field": "\(context).\(field)", "expected": "object"]
        )
    }
    return try map.reduce(into: [String: String]()) { out, item in
        guard let value = item.value as? String else {
            throw FlareSdkException(
                code: SdkErrorCodes.invalidParameter,
                message: "\(context).\(field).\(item.key) must be a string",
                operation: "wire.decode",
                details: ["field": "\(context).\(field).\(item.key)", "expected": "string"]
            )
        }
        out[item.key] = value
    }
}

func plainMap(_ value: [String: AnySendable]) -> [String: Any] {
    value.mapValues { $0.value }
}

func plainJsonObject(_ value: [String: AnySendable]) -> [String: Any] {
    value.mapValues { $0.value }
}

func optionalPlainJsonObject(_ value: [String: AnySendable]?) -> [String: Any]? {
    value.map { plainJsonObject($0) }
}

func optionalPlainWireMap<T>(
    _ value: T?,
    _ encode: (T) -> [String: AnySendable]
) -> [String: Any]? {
    value.map { encode($0).mapValues { $0.value } }
}

func jsonObjectMap(_ value: Any?) -> [String: AnySendable] {
    if let map = value as? [String: AnySendable] { return map }
    guard let map = value as? [String: Any] else { return [:] }
    return map.mapValues { AnySendable($0) }
}

func stringValue(_ value: Any?) throws -> String {
    guard let text = value as? String else {
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "wire field must be a string",
            operation: "wire.decode",
            details: ["expected": "string"]
        )
    }
    return text
}

func stringMap(_ value: Any?) throws -> [String: String] {
    guard let map = value as? [String: Any] else {
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "wire field must be a string map",
            operation: "wire.decode",
            details: ["expected": "string map"]
        )
    }
    return try map.reduce(into: [String: String]()) { out, item in
        out[item.key] = try stringValue(item.value)
    }
}

func stringList(_ value: Any?) throws -> [String] {
    if let items = value as? [String] { return items }
    guard let items = value as? [Any] else {
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "wire field must be a string array",
            operation: "wire.decode",
            details: ["expected": "string array"]
        )
    }
    return try items.enumerated().map { index, item in
        guard let text = item as? String else {
            throw FlareSdkException(
                code: SdkErrorCodes.invalidParameter,
                message: "wire string array item \(index) must be a string",
                operation: "wire.decode",
                details: ["expected": "string"]
            )
        }
        return text
    }
}

func bytesMap(_ value: Any?) -> [String: [UInt8]] {
    if let map = value as? [String: [UInt8]] { return map }
    guard let map = value as? [String: Any] else { return [:] }
    return map.reduce(into: [String: [UInt8]]()) { out, item in
        if let bytes = item.value as? [UInt8] {
            out[item.key] = bytes
        } else if let numbers = item.value as? [Any] {
            out[item.key] = numbers.compactMap { element in
                if let byte = element as? UInt8 { return byte }
                if let number = element as? Int, (0...255).contains(number) { return UInt8(number) }
                if let number = element as? UInt64, number <= 255 { return UInt8(number) }
                return nil
            }
        } else if let text = item.value as? String, let data = Data(base64Encoded: text) {
            out[item.key] = Array(data)
        }
    }
}

func boolValue(_ value: Any?) throws -> Bool {
    guard let bool = value as? Bool else {
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "wire field must be a boolean",
            operation: "wire.decode",
            details: ["expected": "boolean"]
        )
    }
    return bool
}

func optionalUInt64Value(_ value: Any?) throws -> UInt64? {
    guard let value, !(value is NSNull) else { return nil }
    return try intValue(value)
}

func timelineSyncStateFromJson(_ value: Any?) throws -> TimelineSyncState {
    let raw = try stringValue(value).trimmingCharacters(in: .whitespacesAndNewlines)
    if let state = TimelineSyncState(rawValue: raw) { return state }
    throw FlareSdkException(
        code: SdkErrorCodes.invalidParameter,
        message: "invalid timeline sync state: \(raw.isEmpty ? "<empty>" : raw)",
        operation: "wire.timeline.decode",
        details: ["field": "syncState"]
    )
}

func heartbeatEffectiveIntervalResponseFromJson(_ value: [String: AnySendable]) throws -> HeartbeatEffectiveIntervalResponse {
    let json = plainMap(value)
    return HeartbeatEffectiveIntervalResponse(
        connected: try boolValue(json["connected"]),
        intervalMs: try optionalUInt64Value(json["intervalMs"]),
        intervalSecs: try optionalUInt64Value(json["intervalSecs"])
    )
}

func serverClockResponseFromJson(_ value: [String: AnySendable]) throws -> ServerClockResponse {
    let json = plainMap(value)
    return ServerClockResponse(
        offsetMs: try signedIntValue(json["offsetMs"]),
        estimated: try boolValue(json["estimated"])
    )
}

func remoteMessageOutcomeFromJson(_ value: [String: AnySendable]) throws -> RemoteMessageOutcome {
    let context = "RemoteMessageOutcome"
    let json = plainMap(value)
    var clearCollapseIds: [String] = []
    if !isWireNull(json["clearCollapseIds"]) {
        clearCollapseIds = try requiredStringList(json["clearCollapseIds"], "clearCollapseIds", context)
    }
    var presentation: NotificationPresentation?
    if !isWireNull(json["presentation"]) {
        presentation = try notificationPresentationFromJson(try requiredObjectField(json, "presentation", context))
    }
    return RemoteMessageOutcome(
        action: try requiredStringField(json, "action", context),
        badge: try optionalUInt32Field(json, "badge", context),
        clearCollapseIds: clearCollapseIds,
        presentation: presentation,
        reason: try optionalStringField(json, "reason", context)
    )
}

func quietHoursToMap(_ value: QuietHours) -> [String: AnySendable] {
    [
        "startMinute": wrapSendable(value.startMinute),
        "endMinute": wrapSendable(value.endMinute),
        "weekdays": wrapSendable(value.weekdays),
        "allowMentions": wrapSendable(value.allowMentions),
    ]
}
/// Items the update leaves alone are left out (a nil inside the map would make JSONSerialization
/// reject the whole request).
func updateUserNotificationSettingsRequestToMap(_ request: UpdateUserNotificationSettingsRequest) -> [String: AnySendable] {
    var map: [String: AnySendable] = [
        "clearQuietHours": wrapSendable(request.clearQuietHours),
        "baseSettingsVersion": wrapSendable(request.baseSettingsVersion),
    ]
    if let quietHours = request.quietHours { map["quietHours"] = wrapSendable(plainJsonObject(quietHoursToMap(quietHours))) }
    if let preview = request.preview { map["preview"] = wrapSendable(preview.rawValue) }
    if let multiDevice = request.multiDevice { map["multiDevice"] = wrapSendable(multiDevice.rawValue) }
    if let foregroundAlerts = request.foregroundAlerts { map["foregroundAlerts"] = wrapSendable(foregroundAlerts) }
    if let sound = request.sound { map["sound"] = wrapSendable(sound) }
    if let vibration = request.vibration { map["vibration"] = wrapSendable(vibration) }
    return map
}

func notificationPresentationFromJson(_ json: [String: Any]) throws -> NotificationPresentation {
    let context = "NotificationPresentation"
    return NotificationPresentation(
        body: try requiredStringField(json, "body", context),
        channel: try requiredStringField(json, "channel", context),
        collapseId: try requiredStringField(json, "collapseId", context),
        conversationId: try requiredStringField(json, "conversationId", context),
        count: try requiredUInt32Field(json, "count", context),
        messageId: try requiredStringField(json, "messageId", context),
        route: try optionalStringField(json, "route", context),
        seq: try requiredUInt64Field(json, "seq", context),
        sound: try requiredBoolField(json, "sound", context),
        surface: try requiredStringField(json, "surface", context),
        threadId: try requiredStringField(json, "threadId", context),
        title: try requiredStringField(json, "title", context),
        vibrate: try requiredBoolField(json, "vibrate", context)
    )
}

func userNotificationSettingsFromJson(_ value: [String: AnySendable]) throws -> UserNotificationSettings {
    let context = "UserNotificationSettings"
    let json = plainMap(value)
    var quietHours: QuietHours?
    if !isWireNull(json["quietHours"]) {
        quietHours = try quietHoursFromJson(try requiredObjectField(json, "quietHours", context))
    }
    guard let preview = NotificationPreview(rawValue: try requiredStringField(json, "preview", context)) else {
        throw wireFieldError(context, "preview", "full, senderOnly or hidden")
    }
    guard let multiDevice = MultiDeviceAlertPolicy(rawValue: try requiredStringField(json, "multiDevice", context)) else {
        throw wireFieldError(context, "multiDevice", "delay, immediate or badgeOnly")
    }
    return UserNotificationSettings(
        foregroundAlerts: try requiredBoolField(json, "foregroundAlerts", context),
        multiDevice: multiDevice,
        preview: preview,
        quietHours: quietHours,
        settingsVersion: try requiredUInt64Field(json, "settingsVersion", context),
        sound: try requiredBoolField(json, "sound", context),
        vibration: try requiredBoolField(json, "vibration", context)
    )
}

func quietHoursFromJson(_ json: [String: Any]) throws -> QuietHours {
    let context = "QuietHours"
    return QuietHours(
        allowMentions: try requiredBoolField(json, "allowMentions", context),
        endMinute: try requiredUInt32Field(json, "endMinute", context),
        startMinute: try requiredUInt32Field(json, "startMinute", context),
        weekdays: try requiredUInt32Field(json, "weekdays", context)
    )
}

func backgroundRefreshResultFromJson(_ value: [String: AnySendable]) throws -> BackgroundRefreshResult {
    let context = "BackgroundRefreshResult"
    let json = plainMap(value)
    return BackgroundRefreshResult(
        completed: try requiredBoolField(json, "completed", context)
    )
}

func wakeResultFromJson(_ value: [String: AnySendable]) throws -> WakeResult {
    let context = "WakeResult"
    let json = plainMap(value)
    return WakeResult(
        nextWakeInMs: try optionalUInt64Field(json, "nextWakeInMs", context),
        online: try requiredBoolField(json, "online", context)
    )
}

/// A level this SDK does not know reads as foreground.
func reachPlanFromJson(_ value: [String: AnySendable]) throws -> ReachPlan {
    let context = "ReachPlan"
    let json = plainMap(value)
    return ReachPlan(
        backgroundLink: try requiredBoolField(json, "backgroundLink", context),
        level: (json["level"] as? String).flatMap(ReachLevel.init(rawValue:)) ?? .foreground,
        periodicCatchUp: try requiredBoolField(json, "periodicCatchUp", context)
    )
}

func notificationTapResultFromJson(_ value: [String: AnySendable]) throws -> NotificationTapResult {
    let context = "NotificationTapResult"
    let json = plainMap(value)
    return NotificationTapResult(
        conversationId: try optionalStringField(json, "conversationId", context),
        messageId: try optionalStringField(json, "messageId", context),
        route: try optionalStringField(json, "route", context),
        seq: try optionalUInt64Field(json, "seq", context)
    )
}

private func wireFieldError(_ context: String, _ key: String, _ expected: String, missing: Bool = false) -> FlareSdkException {
    FlareSdkException(
        code: SdkErrorCodes.invalidParameter,
        message: missing ? "\(context).\(key) is required" : "\(context).\(key) must be \(expected)",
        operation: "wire.decode",
        details: ["field": "\(context).\(key)", "expected": expected]
    )
}

/// Optional wire fields: absent and JSON null both read as nil; a present value must have the right type.
private func isWireNull(_ value: Any?) -> Bool {
    guard let value else { return true }
    return value is NSNull
}

private func optionalStringField(_ json: [String: Any], _ key: String, _ context: String) throws -> String? {
    let value = json[key]
    if isWireNull(value) { return nil }
    guard let text = value as? String else { throw wireFieldError(context, key, "a string") }
    return text
}

private func optionalUInt64Field(_ json: [String: Any], _ key: String, _ context: String) throws -> UInt64? {
    let value = json[key]
    if isWireNull(value) { return nil }
    guard let number = try? intValue(value) else { throw wireFieldError(context, key, "an unsigned integer") }
    return number
}

private func optionalUInt32Field(_ json: [String: Any], _ key: String, _ context: String) throws -> UInt32? {
    guard let number = try optionalUInt64Field(json, key, context) else { return nil }
    guard number <= UInt64(UInt32.max) else { throw wireFieldError(context, key, "a uint32") }
    return UInt32(number)
}

private func requiredUInt32Field(_ json: [String: Any], _ key: String, _ context: String) throws -> UInt32 {
    let number = try requiredUInt64Field(json, key, context)
    guard number <= UInt64(UInt32.max) else { throw wireFieldError(context, key, "a uint32") }
    return UInt32(number)
}

private func optionalInt64Field(_ json: [String: Any], _ key: String, _ context: String) throws -> Int64? {
    let value = json[key]
    if isWireNull(value) { return nil }
    guard let number = try? signedIntValue(value) else { throw wireFieldError(context, key, "an integer") }
    return number
}

private func requiredInt64Field(_ json: [String: Any], _ key: String, _ context: String) throws -> Int64 {
    let value = json[key]
    if isWireNull(value) { throw wireFieldError(context, key, "an integer", missing: true) }
    guard let number = try? signedIntValue(value) else { throw wireFieldError(context, key, "an integer") }
    return number
}

private func optionalDoubleField(_ json: [String: Any], _ key: String, _ context: String) throws -> Double? {
    let value = json[key]
    if isWireNull(value) { return nil }
    guard let number = value as? Double, number.isFinite else { throw wireFieldError(context, key, "a number") }
    return number
}

private func requiredObjectField(_ json: [String: Any], _ key: String, _ context: String) throws -> [String: Any] {
    let value = json[key]
    if let map = value as? [String: AnySendable] { return plainMap(map) }
    if let map = value as? [String: Any] { return map }
    throw wireFieldError(context, key, "an object", missing: isWireNull(value))
}

private func connectionPhaseField(_ json: [String: Any], _ key: String, _ context: String) throws -> ConnectionPhase {
    let raw = try requiredStringField(json, key, context)
    if let phase = ConnectionPhase(rawValue: raw) { return phase }
    throw FlareSdkException(
        code: SdkErrorCodes.invalidParameter,
        message: "invalid connection phase: \(raw.isEmpty ? "<empty>" : raw)",
        operation: "wire.decode",
        details: ["field": "\(context).\(key)"]
    )
}

private func optionalConnectionQualityField(_ json: [String: Any], _ key: String, _ context: String) throws -> ConnectionQuality? {
    guard let raw = try optionalStringField(json, key, context) else { return nil }
    if let quality = ConnectionQuality(rawValue: raw) { return quality }
    throw FlareSdkException(
        code: SdkErrorCodes.invalidParameter,
        message: "invalid connection quality: \(raw.isEmpty ? "<empty>" : raw)",
        operation: "wire.decode",
        details: ["field": "\(context).\(key)"]
    )
}

/// `connection://status` and `connection.getStatus`: every field is on the wire, null without a value.
func connectionStatusFromJson(_ value: [String: AnySendable]) throws -> ConnectionStatus {
    let json = plainMap(value)
    let context = "ConnectionStatus"
    return ConnectionStatus(
        phase: try connectionPhaseField(json, "phase", context),
        quality: try optionalConnectionQualityField(json, "quality", context),
        protocol: try optionalStringField(json, "protocol", context),
        endpointRevision: try optionalUInt32Field(json, "endpointRevision", context),
        rttMs: try optionalUInt32Field(json, "rttMs", context),
        attempt: try requiredUInt32Field(json, "attempt", context),
        nextRetryAt: try optionalInt64Field(json, "nextRetryAt", context),
        reason: try optionalStringField(json, "reason", context),
        developmentMode: try requiredBoolField(json, "developmentMode", context)
    )
}

/// The coarse sync state hint has no listener; it decodes leniently and never fails.
func connectionSyncStateEventFromJson(_ value: [String: AnySendable]) -> ConnectionSyncStateEvent {
    ConnectionSyncStateEvent(state: value["state"]?.value as? String ?? "")
}

func runtimeHealthResponseFromJson(_ value: [String: AnySendable]) throws -> RuntimeHealthResponse {
    let json = plainMap(value)
    return RuntimeHealthResponse(
        metricsEnabled: try boolValue(json["metricsEnabled"]),
        state: try stringValue(json["state"]),
        stateCode: Int32(try intValue(json["stateCode"])),
        sessionGeneration: try intValue(json["sessionGeneration"]),
        rawSubscriberDroppedTotal: try intValue(json["rawSubscriberDroppedTotal"]),
        metricsJson: try stringValue(json["metricsJson"])
    )
}

