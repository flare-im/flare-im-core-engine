import Foundation

/// GENERATED. Do not edit by hand.
public final class DefaultEventsApi: EventsApiProtocol {
    private let bridge: any NativeBridgeProtocol
    private var subscriptions: [Int: DefaultEventSubscription] = [:]
    private var nextId = 1

    public init(bridge: any NativeBridgeProtocol) {
        self.bridge = bridge
    }

    public func subscribeEvents(_ request: [String: AnySendable]) async throws -> [String: AnySendable] {
        try await invokeMap(bridge, descriptor: NativeCallMap.eventSubscribe, request: requestWithDefaultHandler(request))
    }

    public func subscribeEventsBatch(_ request: [String: AnySendable]) async throws -> [String: AnySendable] {
        try await invokeMap(bridge, descriptor: NativeCallMap.eventSubscribeBatch, request: requestWithDefaultHandler(request))
    }

    public func unsubscribe(_ request: [String: AnySendable]) async throws {
        try await invokeVoid(bridge, descriptor: NativeCallMap.eventUnsubscribe, request: AnySendable(request))
    }

    public func unsubscribeAll() async throws {
        subscriptions.removeAll()
        try await invokeVoid(bridge, descriptor: NativeCallMap.eventUnsubscribeAll, request: nil)
    }

    public func emit(_ event: Any) {
        for subscription in subscriptions.values {
            subscription.dispatch(event)
        }
    }

    private func requestWithDefaultHandler(_ request: [String: AnySendable]) -> [String: AnySendable] {
        if request["handler"] != nil { return request }
        var next = request
        next["handler"] = AnySendable({ [weak self] eventType, payload in
            self?.emitNativeEvent(eventType: eventType, payload: payload)
        } as (Int, Any?) -> Void)
        return next
    }

    private func emitNativeEvent(eventType: Int, payload: Any?) {
        do {
            emit(try nativeEventFromCode(eventType: eventType, payload: payload))
        } catch {
            emit(LifecycleEvent(
                name: .initFailed,
                operation: "event.decode",
                error: sdkErrorPayload(from: error, operation: "event.decode")
            ))
        }
    }

    public func addEventListener(_ listener: any FlareImEventListener) -> any EventSubscription {
        register(handler: listener)
    }

    public func removeEventListener(_ subscription: any EventSubscription) {
        subscription.unsubscribe()
    }
    public func onInitializing(_ listener: @escaping EventCallback<LifecycleEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .initializing }
    }
    public func onInitialized(_ listener: @escaping EventCallback<LifecycleEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .initialized }
    }
    public func onInitFailed(_ listener: @escaping EventCallback<LifecycleEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .initFailed }
    }
    public func onLoginSucceeded(_ listener: @escaping EventCallback<LifecycleEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .loginSucceeded }
    }
    public func onLoginFailed(_ listener: @escaping EventCallback<LifecycleEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .loginFailed }
    }
    public func onLoggedOut(_ listener: @escaping EventCallback<LifecycleEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .loggedOut }
    }
    public func onDisposed(_ listener: @escaping EventCallback<LifecycleEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .disposed }
    }
    public func onConnectionStatusChanged(_ listener: @escaping EventCallback<ConnectionStatus>) -> any EventSubscription {
        registerTyped(listener)
    }
    public func onConnectionSyncStateChanged(_ listener: @escaping EventCallback<ConnectionSyncStateEvent>) -> any EventSubscription {
        registerTyped(listener)
    }
    public func onServerClockChanged(_ listener: @escaping EventCallback<ServerClockResponse>) -> any EventSubscription {
        registerTyped(listener)
    }
    public func onMessageReceived(_ listener: @escaping EventCallback<MessageReceivedEvent>) -> any EventSubscription {
        registerTyped(listener)
    }
    public func onMessageReceivedBatch(_ listener: @escaping EventCallback<MessageReceivedBatchEvent>) -> any EventSubscription {
        registerTyped(listener)
    }
    public func onMessageSendAck(_ listener: @escaping EventCallback<MessageSendAckEvent>) -> any EventSubscription {
        registerTyped(listener)
    }
    public func onMessageSendFailed(_ listener: @escaping EventCallback<MessageSendFailedEvent>) -> any EventSubscription {
        registerTyped(listener)
    }
    public func onMessageRecalled(_ listener: @escaping EventCallback<MessageMutationEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .recalled }
    }
    public func onMessageEdited(_ listener: @escaping EventCallback<MessageMutationEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .edited }
    }
    public func onMessageDeleted(_ listener: @escaping EventCallback<MessageMutationEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .deleted }
    }
    public func onMessageReadReceipt(_ listener: @escaping EventCallback<ReadReceiptEvent>) -> any EventSubscription {
        registerTyped(listener)
    }
    public func onMessageReactionChanged(_ listener: @escaping EventCallback<ReactionChangedEvent>) -> any EventSubscription {
        registerTyped(listener)
    }
    public func onInputStatusChanged(_ listener: @escaping EventCallback<TypingEvent>) -> any EventSubscription {
        registerTyped(listener)
    }
    public func onTypingAggregateChanged(_ listener: @escaping EventCallback<TypingAggregateEvent>) -> any EventSubscription {
        registerTyped(listener)
    }
    public func onMessageRetentionScheduled(_ listener: @escaping EventCallback<MessageMutationEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .retentionScheduled }
    }
    public func onMessageRetentionExpired(_ listener: @escaping EventCallback<MessageMutationEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .retentionExpired }
    }
    public func onMessageRetentionPurged(_ listener: @escaping EventCallback<MessageMutationEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .retentionPurged }
    }
    public func onMessagePinned(_ listener: @escaping EventCallback<MessageMutationEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .pinned }
    }
    public func onMessageUnpinned(_ listener: @escaping EventCallback<MessageMutationEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .unpinned }
    }
    public func onMessageMarked(_ listener: @escaping EventCallback<MessageMutationEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .marked }
    }
    public func onMessageUnmarked(_ listener: @escaping EventCallback<MessageMutationEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .unmarked }
    }
    public func onMessagePluginStateChanged(_ listener: @escaping EventCallback<MessageMutationEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .pluginStateChanged }
    }
    public func onMessageReadSummariesChanged(_ listener: @escaping EventCallback<ReadSummariesChangedEvent>) -> any EventSubscription {
        registerTyped(listener)
    }
    public func onPresenceChanged(_ listener: @escaping EventCallback<PresenceChangedEvent>) -> any EventSubscription {
        registerTyped(listener)
    }
    public func onMessageCustomEvent(_ listener: @escaping EventCallback<MessageCustomEvent>) -> any EventSubscription {
        registerTyped(listener)
    }
    public func onViewUpdated(_ listener: @escaping EventCallback<ViewUpdate>) -> any EventSubscription {
        registerTyped(listener)
    }
    public func onNewConversation(_ listener: @escaping EventCallback<ConversationEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .created }
    }
    public func onConversationsSynced(_ listener: @escaping EventCallback<ConversationEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .synced }
    }
    public func onConversationChanged(_ listener: @escaping EventCallback<ConversationEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .updated }
    }
    public func onTotalUnreadMessageCountChanged(_ listener: @escaping EventCallback<ConversationEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .unreadCountChanged }
    }
    public func onConversationDeleted(_ listener: @escaping EventCallback<ConversationEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .deleted }
    }
    public func onSyncServerStart(_ listener: @escaping EventCallback<SyncEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .started }
    }
    public func onSyncServerFinish(_ listener: @escaping EventCallback<SyncEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .finished }
    }
    public func onSyncServerFailed(_ listener: @escaping EventCallback<SyncEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .failed }
    }
    public func onSyncProgress(_ listener: @escaping EventCallback<ProgressEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .syncProgress }
    }
    public func onSyncTaskCompleted(_ listener: @escaping EventCallback<SyncEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .taskCompleted }
    }
    public func onSyncStateChanged(_ listener: @escaping EventCallback<SyncEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .stateChanged }
    }
    public func onSyncResyncNeeded(_ listener: @escaping EventCallback<SyncEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .resyncNeeded }
    }
    public func onSyncReadiness(_ listener: @escaping EventCallback<SyncEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .readiness }
    }
    public func onUploadProgress(_ listener: @escaping EventCallback<ProgressEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .uploadProgress }
    }
    public func onDownloadProgress(_ listener: @escaping EventCallback<ProgressEvent>) -> any EventSubscription {
        registerTyped(listener) { $0.name == .downloadProgress }
    }
    public func onPluginRealtime(_ listener: @escaping EventCallback<PluginRealtimeEvent>) -> any EventSubscription {
        registerTyped(listener)
    }
    public func onPluginCatalogChanged(_ listener: @escaping EventCallback<PluginCatalogChangedEvent>) -> any EventSubscription {
        registerTyped(listener)
    }
    public func onPluginCapabilityRequest(_ listener: @escaping EventCallback<PluginCapabilityRequestEvent>) -> any EventSubscription {
        registerTyped(listener)
    }
    public func onPluginBundleEvent(_ listener: @escaping EventCallback<PluginBundleEvent>) -> any EventSubscription {
        registerTyped(listener)
    }
    public func onExtensionEvent(_ listener: @escaping EventCallback<ExtensionEvent>) -> any EventSubscription {
        registerTyped(listener)
    }
    public func onNotificationReceived(_ listener: @escaping EventCallback<NotificationReceivedEvent>) -> any EventSubscription {
        registerTyped(listener)
    }
    public func onNotificationPresent(_ listener: @escaping EventCallback<NotificationPresentation>) -> any EventSubscription {
        registerTyped(listener)
    }
    public func onNotificationClear(_ listener: @escaping EventCallback<NotificationClearEvent>) -> any EventSubscription {
        registerTyped(listener)
    }
    public func onNotificationBadge(_ listener: @escaping EventCallback<NotificationBadgeEvent>) -> any EventSubscription {
        registerTyped(listener)
    }
    public func onNotificationSettingsUpdated(_ listener: @escaping EventCallback<NotificationSettingsUpdatedEvent>) -> any EventSubscription {
        registerTyped(listener)
    }

    private func register(handler: Any) -> any EventSubscription {
        let id = nextId
        nextId += 1
        let subscription = DefaultEventSubscription(id: String(id), handler: handler) { [weak self] in
            self?.subscriptions.removeValue(forKey: id)
        }
        subscriptions[id] = subscription
        return subscription
    }

    private func registerTyped<T>(
        _ listener: @escaping EventCallback<T>,
        where matches: @escaping (T) -> Bool = { _ in true }
    ) -> any EventSubscription {
        register(handler: { (event: Any) in
            if let typed = event as? T, matches(typed) { listener(typed) }
        })
    }
}

private func nativeEventFromCode(eventType: Int, payload: Any?) throws -> Any {
    let json = jsonObjectMap(payload)
    switch eventType {
    case EventCode.connectionStatus:
        return try connectionStatusFromJson(json)
    case EventCode.connectionSyncStateChanged:
        return connectionSyncStateEventFromJson(json)
    case EventCode.connectionServerClock:
        return try serverClockResponseFromJson(json)
    case EventCode.messageSendAck:
        return MessageSendAckEvent(ack: try sendAckFromJson(jsonObjectMap(json["ack"]?.value)))
    case EventCode.messageSendFailed:
        return MessageSendFailedEvent(
            clientMsgId: try requiredString(json["clientMsgId"]?.value, "clientMsgId"),
            reason: try requiredString(json["reason"]?.value, "reason"),
            error: try sdkErrorPayloadFromJson(json["error"]?.value)
        )
    case EventCode.messageReceived:
        return MessageReceivedEvent(message: try messageFromJson(jsonObjectMap(json["message"]?.value)))
    case EventCode.messageReceivedBatch:
        let messages = try requiredListOfMaps(json["messages"]?.value, "messages").map { try messageFromJson($0) }
        return MessageReceivedBatchEvent(messages: messages)
    case EventCode.messageTyping:
        return TypingEvent(
            conversationId: try requiredString(json["conversationId"]?.value, "conversationId"),
            userId: try requiredString(json["userId"]?.value, "userId"),
            typing: try requiredBool(json["typing"]?.value, "typing")
        )
    case EventCode.messageTypingAggregate:
        return TypingAggregateEvent(
            conversationId: try requiredString(json["conversationId"]?.value, "conversationId"),
            typingUserIds: try requiredStringList(json["typingUserIds"]?.value, "typingUserIds", "TypingAggregateEvent"),
            typingCount: UInt32(try requiredUInt64(json["typingCount"]?.value, "typingCount"))
        )
    case EventCode.messageReadReceipt:
        return ReadReceiptEvent(
            conversationId: try requiredString(json["conversationId"]?.value, "conversationId"),
            userId: try requiredString(json["userId"]?.value, "userId"),
            readSeq: try requiredUInt64(json["readSeq"]?.value, "readSeq")
        )
    case EventCode.messageReactionChanged:
        return ReactionChangedEvent(
            conversationId: try requiredString(json["conversationId"]?.value, "conversationId"),
            serverMsgId: try requiredString(json["serverMsgId"]?.value, "serverMsgId"),
            userId: try requiredString(json["userId"]?.value, "userId"),
            emoji: try requiredString(json["emoji"]?.value, "emoji"),
            action: try requiredInt32(json["action"]?.value, "action")
        )
    case EventCode.messageRecalled:
        return try messageMutationFromPayload(.recalled, json)
    case EventCode.messageEdited:
        return try messageMutationFromPayload(.edited, json)
    case EventCode.messageDeleted:
        return try messageMutationFromPayload(.deleted, json)
    case EventCode.messagePinned:
        return try messageMutationFromPayload(.pinned, json)
    case EventCode.messageUnpinned:
        return try messageMutationFromPayload(.unpinned, json)
    case EventCode.messageMarked:
        return try messageMutationFromPayload(.marked, json)
    case EventCode.messageUnmarked:
        return try messageMutationFromPayload(.unmarked, json)
    case EventCode.messagePluginStateChanged:
        return try messageMutationFromPayload(.pluginStateChanged, json)
    case EventCode.messageRetentionScheduled:
        return try messageMutationFromPayload(.retentionScheduled, json)
    case EventCode.messageRetentionExpired:
        return try messageMutationFromPayload(.retentionExpired, json)
    case EventCode.messageRetentionPurged:
        return try messageMutationFromPayload(.retentionPurged, json)
    case EventCode.messagePresenceChanged:
        return PresenceChangedEvent(
            conversationId: try optionalString(json["conversationId"]?.value, "conversationId"),
            userId: try requiredString(json["userId"]?.value, "userId"),
            status: try requiredString(json["status"]?.value, "status"),
            display: try optionalString(json["display"]?.value, "display").map { raw in
                guard let display = PresenceDisplay(rawValue: raw) else {
                    try invalidEventField("display", "online, busy, away or offline")
                }
                return display
            },
            extra: try stringMap(json["extra"]?.value, "extra")
        )
    case EventCode.messageCustom:
        guard let body = json["payload"]?.value as? String else {
            try invalidEventField("payload", "base64 string")
        }
        return MessageCustomEvent(
            conversationId: try requiredString(json["conversationId"]?.value, "conversationId"),
            namespace: try requiredString(json["namespace"]?.value, "namespace"),
            name: try requiredString(json["name"]?.value, "name"),
            version: try optionalString(json["version"]?.value, "version"),
            payload: body,
            attributes: try stringMap(json["attributes"]?.value, "attributes")
        )
    case EventCode.messageReadSummariesChanged:
        return ReadSummariesChangedEvent(
            conversationId: try requiredString(json["conversationId"]?.value, "conversationId"),
            messageIds: try requiredStringList(json["messageIds"]?.value, "messageIds", "ReadSummariesChangedEvent")
        )
    case EventCode.notificationReceived:
        return NotificationReceivedEvent(message: try messageFromJson(json))
    case EventCode.conversationSynced,
         EventCode.conversationCreated,
         EventCode.conversationUpdated,
         EventCode.conversationUnreadCountChanged,
         EventCode.conversationDeleted:
        return try conversationEventFromCode(eventType, json)
    case EventCode.syncStarted,
         EventCode.syncFinished,
         EventCode.syncFailed,
         EventCode.syncTaskCompleted,
         EventCode.syncStateChanged,
         EventCode.syncResyncNeeded,
         EventCode.syncReadiness:
        return try syncEventFromCode(eventType, json)
    case EventCode.syncProgress:
        let task = try optionalString(json["task"]?.value, "task")
        return ProgressEvent(
            name: .syncProgress,
            operation: task ?? "sync",
            current: try requiredUInt64(json["progress"]?.value, "progress"),
            total: 100,
            taskId: task,
            detail: try optionalString(json["detail"]?.value, "detail")
        )
    case EventCode.pluginRealtime:
        return PluginRealtimeEvent(
            pluginId: try requiredString(json["pluginId"]?.value, "pluginId"),
            packetType: try requiredString(json["packetType"]?.value, "packetType"),
            conversationId: try requiredString(json["conversationId"]?.value, "conversationId"),
            payload: try requiredJsonObject(json["payload"]?.value, "payload"),
            deliveryId: try requiredString(json["deliveryId"]?.value, "deliveryId"),
            expiresAtMs: try requiredUInt64(json["expiresAtMs"]?.value, "expiresAtMs")
        )
    case EventCode.pluginCatalogChanged:
        return PluginCatalogChangedEvent(version: try requiredString(json["version"]?.value, "version"))
    case EventCode.pluginCapabilityRequest:
        return PluginCapabilityRequestEvent(
            requestId: try requiredUInt64(json["requestId"]?.value, "requestId"),
            method: try requiredString(json["method"]?.value, "method"),
            request: try requiredJsonObject(json["request"]?.value, "request")
        )
    case EventCode.pluginBundleEvent:
        return PluginBundleEvent(
            sessionId: try requiredString(json["sessionId"]?.value, "sessionId"),
            envelope: try optionalString(json["envelope"]?.value, "envelope"),
            close: try optionalString(json["close"]?.value, "close")
        )
    case EventCode.notificationPresent:
        return try notificationPresentationFromJson(plainMap(json))
    case EventCode.notificationClear:
        return NotificationClearEvent(
            all: try requiredBool(json["all"]?.value, "all"),
            collapseIds: try requiredStringList(json["collapseIds"]?.value, "collapseIds", "NotificationClearEvent")
        )
    case EventCode.notificationBadge:
        return NotificationBadgeEvent(count: UInt32(try requiredUInt64(json["count"]?.value, "count")))
    case EventCode.notificationSettingsUpdated:
        return NotificationSettingsUpdatedEvent(settingsVersion: try requiredUInt64(json["settingsVersion"]?.value, "settingsVersion"))
    case EventCode.viewUpdated:
        return try viewUpdateFromJson(json)
    case EventCode.extensionEvent:
        // Core also publishes binary payloads (as JSON byte arrays); those stay off onExtensionEvent.
        if let source = json["source"]?.value as? String,
           let extensionType = json["eventType"]?.value as? String,
           let body = try? requiredJsonObject(json["payload"]?.value, "payload") {
            return ExtensionEvent(source: source, eventType: extensionType, payload: body)
        }
        return [
            "type": "unknown",
            "name": "unknown",
            "event": "unknown",
            "eventType": eventType,
            "payload": json,
        ]
    default:
        return [
            "type": "unknown",
            "name": "unknown",
            "event": "unknown",
            "eventType": eventType,
            "payload": json,
        ]
    }
}

private func sdkErrorPayloadFromJson(_ value: Any?) throws -> SdkErrorPayload? {
    guard let value, !(value is NSNull) else {
        return nil
    }
    let json: [String: AnySendable]
    if let map = value as? [String: AnySendable] {
        json = map
    } else if let map = value as? [String: Any] {
        json = map.mapValues { AnySendable($0) }
    } else {
        try invalidEventField("error", "object")
    }
    return SdkErrorPayload(
        code: try requiredString(json["code"]?.value, "error.code"),
        machineReason: try machineReason(json["machineReason"]?.value),
        message: try requiredString(json["message"]?.value, "error.message"),
        operation: try optionalString(json["operation"]?.value, "error.operation"),
        retryable: try optionalBool(json["retryable"]?.value, "error.retryable"),
        details: try stringMap(json["details"]?.value, "error.details")
    )
}

/// The server's typed reason; empty for a local failure, which reads as no reason.
private func machineReason(_ value: Any?) throws -> String? {
    guard let value, !(value is NSNull) else { return nil }
    guard let text = value as? String else { try invalidEventField("error.machineReason", "string") }
    return text.isEmpty ? nil : text
}

private func messageMutationFromPayload(_ name: MessageEventName, _ json: [String: AnySendable]) throws -> MessageMutationEvent {
    MessageMutationEvent(
        name: name,
        conversationId: try requiredString(json["conversationId"]?.value, "conversationId"),
        messageId: try optionalString(json["messageId"]?.value, "messageId"),
        serverMsgId: try optionalString(json["serverMsgId"]?.value, "serverMsgId"),
        userId: try optionalString(json["userId"]?.value, "userId"),
        reason: try optionalString(json["reason"]?.value, "reason"),
        version: try optionalUInt64(json["version"]?.value, "version")
    )
}

private func conversationEventFromCode(_ eventType: Int, _ json: [String: AnySendable]) throws -> ConversationEvent {
    let name: ConversationEventName
    switch eventType {
    case EventCode.conversationSynced: name = .synced
    case EventCode.conversationCreated: name = .created
    case EventCode.conversationUpdated: name = .updated
    case EventCode.conversationUnreadCountChanged: name = .unreadCountChanged
    case EventCode.conversationDeleted: name = .deleted
    default:
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "invalid conversation event type: \(eventType)",
            operation: "event.decode",
            details: ["field": "eventType"]
        )
    }
    let conversationId = try optionalString(json["conversationId"]?.value, "conversationId")
    return ConversationEvent(
        name: name,
        conversationId: conversationId,
        conversationIds: try optionalStringList(json["conversationIds"]?.value, "conversationIds"),
        unreadCount: try optionalUInt32(json["unreadCount"]?.value, "unreadCount")
    )
}

private func syncEventFromCode(_ eventType: Int, _ json: [String: AnySendable]) throws -> SyncEvent {
    let name: SyncEventName
    switch eventType {
    case EventCode.syncStateChanged: name = .stateChanged
    case EventCode.syncStarted: name = .started
    case EventCode.syncFinished: name = .finished
    case EventCode.syncFailed: name = .failed
    case EventCode.syncTaskCompleted: name = .taskCompleted
    case EventCode.syncResyncNeeded: name = .resyncNeeded
    case EventCode.syncReadiness: name = .readiness
    default:
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "invalid sync event type: \(eventType)",
            operation: "event.decode",
            details: ["field": "eventType"]
        )
    }
    return SyncEvent(
        name: name,
        runId: try optionalString(json["runId"]?.value, "runId"),
        trigger: try optionalString(json["trigger"]?.value, "trigger"),
        scope: try optionalString(json["scope"]?.value, "scope"),
        visibility: try optionalString(json["visibility"]?.value, "visibility"),
        reason: try optionalString(json["reason"]?.value, "reason"),
        phase: try optionalString(json["phase"]?.value, "phase"),
        task: try optionalString(json["task"]?.value, "task"),
        stage: try optionalString(json["stage"]?.value, "stage"),
        progress: try optionalUInt32(json["progress"]?.value, "progress"),
        error: try sdkErrorPayloadFromJson(json["error"]?.value),
        droppedEvents: try optionalUInt64(json["droppedEvents"]?.value, "droppedEvents")
    )
}

private func invalidEventField(_ field: String, _ expected: String) throws -> Never {
    throw FlareSdkException(
        code: SdkErrorCodes.invalidParameter,
        message: "invalid event payload field: \(field)",
        operation: "event.decode",
        details: ["field": field, "expected": expected]
    )
}

private func requiredString(_ value: Any?, _ field: String) throws -> String {
    if let text = value as? String, !text.isEmpty { return text }
    try invalidEventField(field, "non-empty string")
}

private func optionalString(_ value: Any?, _ field: String) throws -> String? {
    guard let value, !(value is NSNull) else { return nil }
    if let text = value as? String, !text.isEmpty { return text }
    try invalidEventField(field, "non-empty string")
}

private func requiredUInt64(_ value: Any?, _ field: String) throws -> UInt64 {
    if let value = value as? UInt64 { return value }
    if let value = value as? UInt32 { return UInt64(value) }
    if let value = value as? UInt { return UInt64(value) }
    if let value = value as? Int, value >= 0 { return UInt64(value) }
    if let value = value as? Int64, value >= 0 { return UInt64(value) }
    if let value = value as? Int32, value >= 0 { return UInt64(value) }
    if let value = value as? Double, value.isFinite, value >= 0, value.rounded(.towardZero) == value {
        return UInt64(value)
    }
    if let value = value as? NSNumber, !(value is Bool) {
        let number = value.doubleValue
        if number.isFinite, number >= 0, number.rounded(.towardZero) == number {
            return UInt64(number)
        }
    }
    try invalidEventField(field, "unsigned integer")
}

private func optionalUInt64(_ value: Any?, _ field: String) throws -> UInt64? {
    guard let value, !(value is NSNull) else { return nil }
    return try requiredUInt64(value, field)
}

private func optionalUInt32(_ value: Any?, _ field: String) throws -> UInt32? {
    guard let value, !(value is NSNull) else { return nil }
    let number = try requiredUInt64(value, field)
    guard number <= UInt64(UInt32.max) else {
        try invalidEventField(field, "uint32")
    }
    return UInt32(number)
}

private func requiredInt32(_ value: Any?, _ field: String) throws -> Int32 {
    let number = try requiredUInt64(value, field)
    guard number <= UInt64(Int32.max) else {
        try invalidEventField(field, "int32")
    }
    return Int32(number)
}

private func requiredBool(_ value: Any?, _ field: String) throws -> Bool {
    if let value = value as? Bool { return value }
    try invalidEventField(field, "boolean")
}

private func optionalBool(_ value: Any?, _ field: String) throws -> Bool? {
    guard let value, !(value is NSNull) else { return nil }
    return try requiredBool(value, field)
}

private func requiredJsonObject(_ value: Any?, _ field: String) throws -> [String: AnySendable] {
    if let map = value as? [String: AnySendable] { return map }
    if let map = value as? [String: Any] { return map.mapValues { AnySendable($0) } }
    try invalidEventField(field, "object")
}

private func requiredListOfMaps(_ value: Any?, _ field: String) throws -> [[String: Any]] {
    guard let items = value as? [Any] else {
        try invalidEventField(field, "array")
    }
    return try items.enumerated().map { index, item in
        guard let map = item as? [String: Any] else {
            try invalidEventField("\(field).\(index)", "object")
        }
        return map
    }
}

private func optionalStringList(_ value: Any?, _ field: String) throws -> [String] {
    guard let value, !(value is NSNull) else { return [] }
    guard let items = value as? [Any] else {
        try invalidEventField(field, "array")
    }
    return try items.enumerated().map { index, item in
        try requiredString(item, "\(field).\(index)")
    }
}

private func stringMap(_ value: Any?, _ field: String) throws -> [String: String] {
    guard let value, !(value is NSNull) else { return [:] }
    let raw: [String: Any]
    if let map = value as? [String: Any] {
        raw = map
    } else if let map = value as? [String: AnySendable] {
        raw = map.mapValues { $0.value }
    } else {
        try invalidEventField(field, "object")
    }
    var out: [String: String] = [:]
    for (key, item) in raw {
        guard let text = item as? String else {
            try invalidEventField("\(field).\(key)", "string")
        }
        out[key] = text
    }
    return out
}

private final class DefaultEventSubscription: EventSubscription, @unchecked Sendable {
    let id: String
    private let onDispose: @Sendable () -> Void
    let handler: Any

    init(id: String, handler: Any, onDispose: @escaping @Sendable () -> Void) {
        self.id = id
        self.handler = handler
        self.onDispose = onDispose
    }

    public func unsubscribe() { onDispose() }

    func dispatch(_ event: Any) {
        if let listener = handler as? any FlareImEventListener {
            dispatchToListener(listener, event: event)
            return
        }
        if let callback = handler as? (Any) -> Void {
            callback(event)
        }
    }
}

/// The object listener gets each event through the same match as its `on*` registration.
private func dispatchToListener(_ listener: any FlareImEventListener, event: Any) {
    if let typed = event as? LifecycleEvent, typed.name == .initializing { listener.onInitializing(typed); return }
    if let typed = event as? LifecycleEvent, typed.name == .initialized { listener.onInitialized(typed); return }
    if let typed = event as? LifecycleEvent, typed.name == .initFailed { listener.onInitFailed(typed); return }
    if let typed = event as? LifecycleEvent, typed.name == .loginSucceeded { listener.onLoginSucceeded(typed); return }
    if let typed = event as? LifecycleEvent, typed.name == .loginFailed { listener.onLoginFailed(typed); return }
    if let typed = event as? LifecycleEvent, typed.name == .loggedOut { listener.onLoggedOut(typed); return }
    if let typed = event as? LifecycleEvent, typed.name == .disposed { listener.onDisposed(typed); return }
    if let typed = event as? ConnectionStatus { listener.onConnectionStatusChanged(typed); return }
    if let typed = event as? ConnectionSyncStateEvent { listener.onConnectionSyncStateChanged(typed); return }
    if let typed = event as? ServerClockResponse { listener.onServerClockChanged(typed); return }
    if let typed = event as? MessageReceivedEvent { listener.onMessageReceived(typed); return }
    if let typed = event as? MessageReceivedBatchEvent { listener.onMessageReceivedBatch(typed); return }
    if let typed = event as? MessageSendAckEvent { listener.onMessageSendAck(typed); return }
    if let typed = event as? MessageSendFailedEvent { listener.onMessageSendFailed(typed); return }
    if let typed = event as? MessageMutationEvent, typed.name == .recalled { listener.onMessageRecalled(typed); return }
    if let typed = event as? MessageMutationEvent, typed.name == .edited { listener.onMessageEdited(typed); return }
    if let typed = event as? MessageMutationEvent, typed.name == .deleted { listener.onMessageDeleted(typed); return }
    if let typed = event as? ReadReceiptEvent { listener.onMessageReadReceipt(typed); return }
    if let typed = event as? ReactionChangedEvent { listener.onMessageReactionChanged(typed); return }
    if let typed = event as? TypingEvent { listener.onInputStatusChanged(typed); return }
    if let typed = event as? TypingAggregateEvent { listener.onTypingAggregateChanged(typed); return }
    if let typed = event as? MessageMutationEvent, typed.name == .retentionScheduled { listener.onMessageRetentionScheduled(typed); return }
    if let typed = event as? MessageMutationEvent, typed.name == .retentionExpired { listener.onMessageRetentionExpired(typed); return }
    if let typed = event as? MessageMutationEvent, typed.name == .retentionPurged { listener.onMessageRetentionPurged(typed); return }
    if let typed = event as? MessageMutationEvent, typed.name == .pinned { listener.onMessagePinned(typed); return }
    if let typed = event as? MessageMutationEvent, typed.name == .unpinned { listener.onMessageUnpinned(typed); return }
    if let typed = event as? MessageMutationEvent, typed.name == .marked { listener.onMessageMarked(typed); return }
    if let typed = event as? MessageMutationEvent, typed.name == .unmarked { listener.onMessageUnmarked(typed); return }
    if let typed = event as? MessageMutationEvent, typed.name == .pluginStateChanged { listener.onMessagePluginStateChanged(typed); return }
    if let typed = event as? ReadSummariesChangedEvent { listener.onMessageReadSummariesChanged(typed); return }
    if let typed = event as? PresenceChangedEvent { listener.onPresenceChanged(typed); return }
    if let typed = event as? MessageCustomEvent { listener.onMessageCustomEvent(typed); return }
    if let typed = event as? ViewUpdate { listener.onViewUpdated(typed); return }
    if let typed = event as? ConversationEvent, typed.name == .created { listener.onNewConversation(typed); return }
    if let typed = event as? ConversationEvent, typed.name == .synced { listener.onConversationsSynced(typed); return }
    if let typed = event as? ConversationEvent, typed.name == .updated { listener.onConversationChanged(typed); return }
    if let typed = event as? ConversationEvent, typed.name == .unreadCountChanged { listener.onTotalUnreadMessageCountChanged(typed); return }
    if let typed = event as? ConversationEvent, typed.name == .deleted { listener.onConversationDeleted(typed); return }
    if let typed = event as? SyncEvent, typed.name == .started { listener.onSyncServerStart(typed); return }
    if let typed = event as? SyncEvent, typed.name == .finished { listener.onSyncServerFinish(typed); return }
    if let typed = event as? SyncEvent, typed.name == .failed { listener.onSyncServerFailed(typed); return }
    if let typed = event as? ProgressEvent, typed.name == .syncProgress { listener.onSyncProgress(typed); return }
    if let typed = event as? SyncEvent, typed.name == .taskCompleted { listener.onSyncTaskCompleted(typed); return }
    if let typed = event as? SyncEvent, typed.name == .stateChanged { listener.onSyncStateChanged(typed); return }
    if let typed = event as? SyncEvent, typed.name == .resyncNeeded { listener.onSyncResyncNeeded(typed); return }
    if let typed = event as? SyncEvent, typed.name == .readiness { listener.onSyncReadiness(typed); return }
    if let typed = event as? ProgressEvent, typed.name == .uploadProgress { listener.onUploadProgress(typed); return }
    if let typed = event as? ProgressEvent, typed.name == .downloadProgress { listener.onDownloadProgress(typed); return }
    if let typed = event as? PluginRealtimeEvent { listener.onPluginRealtime(typed); return }
    if let typed = event as? PluginCatalogChangedEvent { listener.onPluginCatalogChanged(typed); return }
    if let typed = event as? PluginCapabilityRequestEvent { listener.onPluginCapabilityRequest(typed); return }
    if let typed = event as? PluginBundleEvent { listener.onPluginBundleEvent(typed); return }
    if let typed = event as? ExtensionEvent { listener.onExtensionEvent(typed); return }
    if let typed = event as? NotificationReceivedEvent { listener.onNotificationReceived(typed); return }
    if let typed = event as? NotificationPresentation { listener.onNotificationPresent(typed); return }
    if let typed = event as? NotificationClearEvent { listener.onNotificationClear(typed); return }
    if let typed = event as? NotificationBadgeEvent { listener.onNotificationBadge(typed); return }
    if let typed = event as? NotificationSettingsUpdatedEvent { listener.onNotificationSettingsUpdated(typed); return }
}
