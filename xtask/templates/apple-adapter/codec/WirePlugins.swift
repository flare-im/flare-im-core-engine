// MARK: - Plugin host profile, plugin upgrades and host capabilities

func pluginHostProfileToMap(_ request: PluginHostProfile) -> [String: AnySendable] {
    var map: [String: AnySendable] = [
        "platform": wrapSendable(request.platform),
        "kitVocabulary": wrapSendable(request.kitVocabulary),
    ]
    if let nativeAllowlist = request.nativeAllowlist {
        map["nativeAllowlist"] = wrapSendable(nativeAllowlist)
    }
    if let sealedKinds = request.sealedKinds {
        map["sealedKinds"] = wrapSendable(sealedKinds)
    }
    if let protectedViewer = request.protectedViewer {
        map["protectedViewer"] = wrapSendable(protectedViewer)
    }
    if let flowModalStack = request.flowModalStack {
        map["flowModalStack"] = wrapSendable(flowModalStack)
    }
    if let bundleRuntime = request.bundleRuntime {
        map["bundleRuntime"] = wrapSendable(bundleRuntime)
    }
    return map
}

func pluginCapabilityCompletionToMap(_ request: PluginCapabilityCompletion) -> [String: AnySendable] {
    var map: [String: AnySendable] = ["requestId": wrapSendable(request.requestId)]
    if let result = request.result {
        map["result"] = wrapSendable(result)
    }
    return map
}

func pluginProtectedFileReadRequestToMap(_ request: PluginProtectedFileReadRequest) -> [String: AnySendable] {
    ["requestId": wrapSendable(request.requestId)]
}

func pluginProtectedFileFromJson(_ value: [String: AnySendable]) throws -> PluginProtectedFile {
    let json = plainMap(value)
    let context = "PluginProtectedFile"
    guard let bytes = json["bytes"] as? [UInt32], bytes.allSatisfy({ $0 <= 255 }) else {
        throw FlareSdkException(code: "invalidParameter", message: "\(context).bytes must be an array of bytes", operation: "wire.decode")
    }
    return try PluginProtectedFile(contentType: requiredStringField(json, "contentType", context), bytes: bytes)
}

func messageKeyToMap(_ request: MessageKey) -> [String: AnySendable] {
    ["conversationId": wrapSendable(request.conversationId), "senderId": wrapSendable(request.senderId), "clientMsgId": wrapSendable(request.clientMsgId)]
}

func mediaUploadRecoveryRequestToMap(_ request: MediaUploadRecoveryRequest) -> [String: AnySendable] {
    ["sourceKind": wrapSendable(request.sourceKind)]
}

func mediaTransferRequestToMap(_ request: MediaTransferRequest) -> [String: AnySendable] {
    ["transferId": wrapSendable(request.transferId)]
}

func mediaUploadRecoveryFromJson(_ value: [String: AnySendable]) throws -> MediaUploadRecovery {
    let json = plainMap(value)
    return MediaUploadRecovery(
        sameSession: try requiredBoolField(json, "sameSession", "MediaUploadRecovery"),
        afterRestart: try requiredBoolField(json, "afterRestart", "MediaUploadRecovery"),
        requiresSourceReselection: try requiredBoolField(json, "requiresSourceReselection", "MediaUploadRecovery")
    )
}

func mediaTransferCancellationFromJson(_ value: [String: AnySendable]) throws -> MediaTransferCancellation {
    let json = plainMap(value)
    return MediaTransferCancellation(
        cancelled: try requiredBoolField(json, "cancelled", "MediaTransferCancellation")
    )
}

func messageLookupResponseFromJson(_ value: [String: AnySendable]) throws -> MessageLookupResponse {
    let json = plainMap(value)
    let message = try json["message"].flatMap { $0 is NSNull ? nil : try messageFromJson($0) }
    return MessageLookupResponse(message: message, freshness: try timelineFreshnessFromJson(json["freshness"]))
}

func conversationLookupResponseFromJson(_ value: [String: AnySendable]) throws -> ConversationLookupResponse {
    let json = plainMap(value)
    let conversation = try json["conversation"].flatMap {
        $0 is NSNull ? nil : try conversationFromJson(wireObject($0, "ConversationLookupResponse.conversation"))
    }
    return ConversationLookupResponse(conversation: conversation, freshness: try timelineFreshnessFromJson(json["freshness"]))
}

func conversationMemberRequestToMap(_ request: ConversationMemberRequest) -> [String: AnySendable] {
    ["conversationId": wrapSendable(request.conversationId), "user": wrapSendable(["userId": request.user.userId])]
}

func conversationMemberResponseFromJson(_ value: [String: AnySendable]) throws -> ConversationMemberResponse {
    let json = plainMap(value)
    let member = try json["member"].flatMap {
        $0 is NSNull ? nil : try conversationParticipantFromJson(wireObject($0, "ConversationMemberResponse.member"))
    }
    return ConversationMemberResponse(
        member: member,
        freshness: try timelineFreshnessFromJson(json["freshness"])
    )
}

func confirmationRequestToMap(_ request: ConfirmationRequest) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "senderId": wrapSendable(request.senderId),
        "clientMsgId": wrapSendable(request.clientMsgId),
        "timeoutMs": wrapSendable(request.timeoutMs),
    ]
}

func sendConfirmationFromJson(_ value: [String: AnySendable]) throws -> SendConfirmation {
    let context = "SendConfirmation"
    let json = plainMap(value)
    switch try requiredStringField(json, "state", context) {
    case "persisted":
        return SendConfirmation(
            state: .persisted,
            serverId: try requiredStringField(json, "serverId", context),
            conversationSeq: try requiredUInt64Field(json, "conversationSeq", context)
        )
    case "failed":
        return SendConfirmation(state: .failed, reason: try requiredStringField(json, "reason", context))
    default:
        throw FlareSdkException(code: "invalidParameter", message: "\(context).state is unknown", operation: "wire.decode")
    }
}

func forwardMessagesRequestToMap(_ request: ForwardMessagesRequest) -> [String: AnySendable] {
    var map = ["targetIds": wrapSendable(request.targetIds), "sourceMessageIds": wrapSendable(request.sourceMessageIds)]
    if let value = request.merge { map["merge"] = wrapSendable(value) }
    if let value = request.forwardTitle { map["forwardTitle"] = wrapSendable(value) }
    if let value = request.deliveredKeys { map["deliveredKeys"] = wrapSendable(value) }
    return map
}

func forwardMessagesResponseFromJson(_ value: [String: AnySendable]) throws -> ForwardMessagesResponse {
    let json = plainMap(value)
    var refusal: ForwardRefusal?
    if let raw = json["refusal"] as? [String: Any] {
        let scopeText = try requiredStringField(raw, "scope", "ForwardRefusal")
        guard let scope = ForwardRefusalScope(rawValue: scopeText) else {
            throw FlareSdkException(
                code: SdkErrorCodes.invalidParameter,
                message: "ForwardRefusal.scope has an unknown value",
                operation: "wire.decode",
                details: ["field": "ForwardRefusal.scope", "expected": "ForwardRefusalScope"]
            )
        }
        refusal = ForwardRefusal(
            scope: scope,
            messageIds: try requiredStringList(raw["messageIds"], "messageIds", "ForwardRefusal")
        )
    }
    return ForwardMessagesResponse(
        failedTargetIds: try requiredStringList(json["failedTargetIds"], "failedTargetIds", "ForwardMessagesResponse"),
        deliveredKeys: try requiredStringList(json["deliveredKeys"], "deliveredKeys", "ForwardMessagesResponse"),
        refusal: refusal
    )
}
private func wireObject(_ value: Any?, _ context: String) throws -> [String: Any] {
    if let map = value as? [String: AnySendable] { return plainMap(map) }
    if let map = value as? [String: Any] { return map }
    throw FlareSdkException(
        code: SdkErrorCodes.invalidParameter,
        message: "\(context) must be an object",
        operation: "wire.decode",
        details: ["field": context, "expected": "object"]
    )
}

private func wireInt64(_ json: [String: Any], _ key: String, _ context: String) throws -> Int64 {
    do { return try signedIntValue(json[key]) } catch {
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "\(context).\(key) must be an integer",
            operation: "wire.decode",
            details: ["field": "\(context).\(key)", "expected": "integer"]
        )
    }
}

private func wireInt32(_ json: [String: Any], _ key: String, _ context: String) throws -> Int32 {
    let value = try wireInt64(json, key, context)
    guard let narrow = Int32(exactly: value) else {
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "\(context).\(key) is out of range",
            operation: "wire.decode",
            details: ["field": "\(context).\(key)", "expected": "int32"]
        )
    }
    return narrow
}

private func wireUInt32(_ json: [String: Any], _ key: String, _ context: String) throws -> UInt32 {
    let value = try requiredUInt64Field(json, key, context)
    guard let narrow = UInt32(exactly: value) else {
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "\(context).\(key) is out of range",
            operation: "wire.decode",
            details: ["field": "\(context).\(key)", "expected": "uint32"]
        )
    }
    return narrow
}

private func wireDouble(_ json: [String: Any], _ key: String, _ context: String) throws -> Double {
    if let number = json[key] as? NSNumber, !(json[key] is Bool) { return number.doubleValue }
    throw FlareSdkException(
        code: SdkErrorCodes.invalidParameter,
        message: "\(context).\(key) must be a number",
        operation: "wire.decode",
        details: ["field": "\(context).\(key)", "expected": "number"]
    )
}

private func wireEnum<T: RawRepresentable>(_ json: [String: Any], _ key: String, _ context: String) throws -> T? where T.RawValue == String {
    guard let raw = json[key], !(raw is NSNull) else { return nil }
    guard let text = raw as? String, let value = T(rawValue: text) else {
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "\(context).\(key) has an unknown value",
            operation: "wire.decode",
            details: ["field": "\(context).\(key)", "expected": String(describing: T.self)]
        )
    }
    return value
}

/// The core projects it on every conversation read, so a missing or malformed one is a wire error.
func conversationUnreadStateFromJson(_ value: Any?) throws -> ConversationUnreadState {
    let context = "ConversationUnreadState"
    let json = try wireObject(value, context)
    return ConversationUnreadState(
        unreadCount: try wireUInt32(json, "unreadCount", context),
        mentionCount: try wireUInt32(json, "mentionCount", context),
        mentionMe: try requiredBoolField(json, "mentionMe", context),
        lastReadSeq: try requiredUInt64Field(json, "lastReadSeq", context),
        maxSeq: try requiredUInt64Field(json, "maxSeq", context),
        hasUnread: try requiredBoolField(json, "hasUnread", context),
        needsAttention: try requiredBoolField(json, "needsAttention", context)
    )
}

func deviceConnectionQualityFromJson(_ value: Any?) throws -> DeviceConnectionQuality {
    let context = "DeviceConnectionQuality"
    let json = try wireObject(value, context)
    return DeviceConnectionQuality(
        rttMs: try wireInt64(json, "rttMs", context),
        packetLossRate: try wireDouble(json, "packetLossRate", context),
        lastMeasuredAt: try wireInt64(json, "lastMeasuredAt", context),
        networkType: try requiredStringField(json, "networkType", context),
        signalStrength: try wireInt32(json, "signalStrength", context)
    )
}

func devicePresenceFromJson(_ value: Any?) throws -> DevicePresence {
    let context = "DevicePresence"
    let json = try wireObject(value, context)
    var quality: DeviceConnectionQuality?
    if let raw = json["connectionQuality"], !(raw is NSNull) {
        quality = try deviceConnectionQualityFromJson(raw)
    }
    return DevicePresence(
        deviceId: try requiredStringField(json, "deviceId", context),
        platform: try requiredStringField(json, "platform", context),
        model: try requiredStringField(json, "model", context),
        osVersion: try requiredStringField(json, "osVersion", context),
        lastActiveTimeMs: try wireInt64(json, "lastActiveTimeMs", context),
        priority: try wireInt32(json, "priority", context),
        tokenVersion: try wireInt64(json, "tokenVersion", context),
        connectionQuality: quality,
        conversationId: try requiredStringField(json, "conversationId", context),
        gatewayId: try requiredStringField(json, "gatewayId", context),
        serverId: try requiredStringField(json, "serverId", context)
    )
}

func userPresenceFromJson(_ value: Any?) throws -> UserPresence {
    let context = "UserPresence"
    let json = try wireObject(value, context)
    let freshness = json["freshness"] as? [String: Any] ?? [:]
    return UserPresence(
        userId: try requiredStringField(json, "userId", context),
        isOnline: try requiredBoolField(json, "isOnline", context),
        status: try requiredStringField(json, "status", context),
        lastSeenMs: try wireInt64(json, "lastSeenMs", context),
        devices: try requiredListOfMaps(json["devices"], "devices", context).map(devicePresenceFromJson),
        display: try wireEnum(json, "display", context),
        freshness: PresenceFreshness(
            localVersion: try optionalUInt64Value(freshness["localVersion"]),
            lastSyncedAt: (freshness["lastSyncedAt"] as? NSNumber)?.int64Value,
            firstSyncComplete: try boolValue(freshness["firstSyncComplete"] ?? false)
        )
    )
}

func batchGetUserPresenceResponseFromJson(_ value: Any?) throws -> BatchGetUserPresenceResponse {
    let context = "BatchGetUserPresenceResponse"
    let json = try wireObject(value, context)
    return BatchGetUserPresenceResponse(
        presences: try requiredListOfMaps(json["presences"], "presences", context).map(userPresenceFromJson)
    )
}

func saveMessageMediaRequestToMap(_ request: SaveMessageMediaRequest) -> [String: AnySendable] {
    var map = ["messageId": wrapSendable(request.messageId)]
    if let value = request.imageIndex { map["imageIndex"] = wrapSendable(value) }
    return map
}

func mediaSavedKeyRequestToMap(_ request: MediaSavedKeyRequest) -> [String: AnySendable] {
    ["messageId": wrapSendable(request.messageId)]
}

func savedMediaFileFromJson(_ value: Any?) throws -> SavedMediaFile {
    let context = "SavedMediaFile"
    let json = try wireObject(value, context)
    return SavedMediaFile(
        path: try requiredStringField(json, "path", context),
        directory: try requiredStringField(json, "directory", context),
        fileName: try requiredStringField(json, "fileName", context),
        sizeBytes: try requiredUInt64Field(json, "sizeBytes", context),
        fromCache: try requiredBoolField(json, "fromCache", context),
        downloadKey: try requiredStringField(json, "downloadKey", context)
    )
}

func saveMessageMediaResponseFromJson(_ value: [String: AnySendable]) throws -> SaveMessageMediaResponse {
    let context = "SaveMessageMediaResponse"
    let json = plainMap(value)
    return SaveMessageMediaResponse(
        saved: try requiredListOfMaps(json["saved"], "saved", context).map(savedMediaFileFromJson)
    )
}

func mediaSavedKeyResponseFromJson(_ value: [String: AnySendable]) throws -> MediaSavedKeyResponse {
    let json = plainMap(value)
    guard let raw = json["downloadKey"], !(raw is NSNull) else { return MediaSavedKeyResponse(downloadKey: nil) }
    return MediaSavedKeyResponse(downloadKey: try requiredStringField(json, "downloadKey", "MediaSavedKeyResponse"))
}

func mediaSavePlanItemFromJson(_ value: Any?) throws -> MediaSavePlanItem {
    let context = "MediaSavePlanItem"
    let json = try wireObject(value, context)
    guard let kind: MediaSaveKind = try wireEnum(json, "kind", context) else {
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "\(context).kind is required",
            operation: "wire.decode",
            details: ["field": "\(context).kind", "expected": "MediaSaveKind"]
        )
    }
    return MediaSavePlanItem(
        fileId: try optionalWireText(json, "fileId", context),
        url: try optionalWireText(json, "url", context),
        fileName: try requiredStringField(json, "fileName", context),
        downloadKey: try requiredStringField(json, "downloadKey", context),
        kind: kind
    )
}

func mediaSavePlanResponseFromJson(_ value: [String: AnySendable]) throws -> MediaSavePlanResponse {
    let json = plainMap(value)
    return MediaSavePlanResponse(
        items: try requiredListOfMaps(json["items"], "items", "MediaSavePlanResponse").map(mediaSavePlanItemFromJson)
    )
}

private func optionalWireText(_ json: [String: Any], _ key: String, _ context: String) throws -> String? {
    guard let raw = json[key], !(raw is NSNull) else { return nil }
    return try requiredStringField(json, key, context)
}

func notificationAlertPreferencesToMap(_ value: NotificationAlertPreferences) -> [String: AnySendable] {
    let quiet = value.quietHours
    let quietHours: [String: AnySendable] = [
        "enabled": wrapSendable(quiet.enabled),
        "startMinute": wrapSendable(quiet.startMinute),
        "endMinute": wrapSendable(quiet.endMinute),
        "weekdays": wrapSendable(quiet.weekdays),
        "allowMentions": wrapSendable(quiet.allowMentions),
    ]
    return [
        "quietHours": wrapSendable(plainJsonObject(quietHours)),
        "preview": wrapSendable(value.preview.rawValue),
        "multiDevice": wrapSendable(value.multiDevice.rawValue),
        "foregroundAlerts": wrapSendable(value.foregroundAlerts),
        "sound": wrapSendable(value.sound),
        "vibration": wrapSendable(value.vibration),
    ]
}

func notificationAlertPreferencesFromJson(_ value: [String: AnySendable]) throws -> NotificationAlertPreferences {
    try notificationAlertPreferencesFromWire(plainMap(value))
}

private func notificationAlertPreferencesFromWire(_ value: Any?) throws -> NotificationAlertPreferences {
    let context = "NotificationAlertPreferences"
    let json = try wireObject(value, context)
    let quiet = try wireObject(json["quietHours"], "\(context).quietHours")
    guard let preview: NotificationPreview = try wireEnum(json, "preview", context) else {
        throw wireFieldError(context, "preview", "full, senderOnly or hidden")
    }
    guard let multiDevice: MultiDeviceAlertPolicy = try wireEnum(json, "multiDevice", context) else {
        throw wireFieldError(context, "multiDevice", "delay, immediate or badgeOnly")
    }
    return NotificationAlertPreferences(
        foregroundAlerts: try requiredBoolField(json, "foregroundAlerts", context),
        multiDevice: multiDevice,
        preview: preview,
        quietHours: AlertQuietHours(
            allowMentions: try requiredBoolField(quiet, "allowMentions", "AlertQuietHours"),
            enabled: try requiredBoolField(quiet, "enabled", "AlertQuietHours"),
            endMinute: try wireUInt32(quiet, "endMinute", "AlertQuietHours"),
            startMinute: try wireUInt32(quiet, "startMinute", "AlertQuietHours"),
            weekdays: try wireUInt32(quiet, "weekdays", "AlertQuietHours")
        ),
        sound: try requiredBoolField(json, "sound", context),
        vibration: try requiredBoolField(json, "vibration", context)
    )
}

func notificationAlertSaveResultFromJson(_ value: [String: AnySendable]) throws -> NotificationAlertSaveResult {
    let context = "NotificationAlertSaveResult"
    let json = plainMap(value)
    return NotificationAlertSaveResult(
        saveFailed: try requiredBoolField(json, "saveFailed", context),
        superseded: try requiredBoolField(json, "superseded", context),
        value: try notificationAlertPreferencesFromWire(json["value"])
    )
}
