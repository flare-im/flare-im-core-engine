import Foundation

func pluginUiEvaluationRequestToMap(_ request: PluginUiEvaluationRequest) -> [String: AnySendable] {
    ["payload": wrapSendable(request.payload)]
}

func pluginCommandRequestToMap(_ request: PluginCommandRequest) -> [String: AnySendable] {
    ["payload": wrapSendable(request.payload)]
}

func messageReadReceiptMembersRequestToMap(_ request: MessageReadReceiptMembersRequest) -> [String: AnySendable] {
    ["payload": wrapSendable(request.payload)]
}

/// GENERATED. Do not edit by hand.

func unwrapRequest(_ value: AnySendable) -> [String: AnySendable]? {
    value.value as? [String: AnySendable]
}

func wrapSendable(_ value: Any?) -> AnySendable {
    AnySendable(value as Any)
}

func invokeVoid(_ bridge: any NativeBridgeProtocol, descriptor: NativeCallDescriptor, request: AnySendable?) async throws {
    _ = try await bridge.invoke(descriptor, request: request)
}

func invokeBool(_ bridge: any NativeBridgeProtocol, descriptor: NativeCallDescriptor, request: AnySendable?) async throws -> Bool {
    let value = try await bridge.invoke(descriptor, request: request)
    guard let bool = value.value as? Bool else {
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "native response must be a boolean",
            operation: descriptor.operation,
            details: ["expected": "boolean"]
        )
    }
    return bool
}

func invokeMap(_ bridge: any NativeBridgeProtocol, descriptor: NativeCallDescriptor, request: [String: AnySendable]?) async throws -> [String: AnySendable] {
    let payload = request.map { dict in AnySendable(dict.mapValues { $0.value }) }
    let value = try await bridge.invoke(descriptor, request: payload)
    if let map = value.value as? [String: AnySendable] {
        return map
    }
    if let map = value.value as? [String: Any] {
        return map.mapValues { AnySendable($0) }
    }
    throw FlareSdkException(
        code: SdkErrorCodes.invalidParameter,
        message: "native response must be an object",
        operation: descriptor.operation,
        details: ["expected": "object"]
    )
}

func sdkErrorPayload(from error: Error, operation: String) -> SdkErrorPayload {
    let message = (error as? LocalizedError)?.errorDescription ?? String(describing: error)
    return SdkErrorPayload(
        code: "internal",
        message: message,
        operation: operation,
        retryable: false,
        details: ["type": String(describing: type(of: error))]
    )
}

func userIdFromRequest(_ request: [String: AnySendable]) -> String? {
    request["userId"]?.value as? String
}

private let MESSAGE_SEARCH_KIND_WIRE_ORDER: [MessageSearchKind] = [.message, .text, .media, .image, .video, .audio, .file]
private let SDK_EVENT_KIND_WIRE_ORDER: [SdkEventKind] = [.lifecycle, .connection, .message, .notification, .conversation, .sync, .`extension`, .extensionEvent, .presence, .media, .plugin, .view]
private let LIFECYCLE_EVENT_NAME_WIRE_ORDER: [LifecycleEventName] = [.initializing, .initialized, .initFailed, .loginSucceeded, .loginFailed, .loggedOut, .disposed]
private let CONNECTION_EVENT_NAME_WIRE_ORDER: [ConnectionEventName] = [.status, .syncStateChanged]
private let MESSAGE_EVENT_NAME_WIRE_ORDER: [MessageEventName] = [.received, .receivedBatch, .sendAck, .sendFailed, .recalled, .typing, .typingAggregate, .edited, .reactionChanged, .deleted, .readReceipt, .burnScheduled, .burned, .hardDeleted, .pinned, .unpinned, .marked, .unmarked, .retentionScheduled, .retentionExpired, .retentionPurged, .presenceChanged, .custom, .pluginStateChanged, .readSummariesChanged]
private let CONVERSATION_EVENT_NAME_WIRE_ORDER: [ConversationEventName] = [.synced, .created, .updated, .unreadCountChanged, .deleted]
private let SYNC_EVENT_NAME_WIRE_ORDER: [SyncEventName] = [.stateChanged, .started, .finished, .failed, .progress, .taskCompleted, .resyncNeeded]
private let PROGRESS_EVENT_NAME_WIRE_ORDER: [ProgressEventName] = [.syncProgress, .uploadProgress, .downloadProgress]

func setAppStateRequestToMap(_ request: SetAppStateRequest) -> [String: AnySendable] {
    [
        "appState": wrapSendable(request.appState.rawValue),
    ]
}
func setHeartbeatNatTimeoutRequestToMap(_ request: SetHeartbeatNatTimeoutRequest) -> [String: AnySendable] {
    [
        "natTimeoutSecs": wrapSendable(request.natTimeoutSecs),
    ]
}
/// Unset optional fields are left out (a nil inside the map would make JSONSerialization reject the
/// whole request); `capabilities` always goes as a list.
func pushTokenInputToMap(_ request: PushTokenInput) -> [String: AnySendable] {
    var map: [String: AnySendable] = [
        "provider": wrapSendable(request.provider),
        "platform": wrapSendable(request.platform),
        "token": wrapSendable(request.token),
    ]
    if let appBundle = request.appBundle { map["appBundle"] = wrapSendable(appBundle) }
    if let environment = request.environment { map["environment"] = wrapSendable(environment) }
    if let locale = request.locale { map["locale"] = wrapSendable(locale) }
    if let timeZone = request.timeZone { map["timeZone"] = wrapSendable(timeZone) }
    if let appVersion = request.appVersion { map["appVersion"] = wrapSendable(appVersion) }
    if let capabilities = request.capabilities { map["capabilities"] = wrapSendable(capabilities) }
    return map
}
/// `payload` goes as a JSON object of strings.
func handleRemoteMessageRequestToMap(_ request: HandleRemoteMessageRequest) -> [String: AnySendable] {
    var map: [String: AnySendable] = [
        "provider": wrapSendable(request.provider),
        "payload": wrapSendable(request.payload),
    ]
    if let budgetMs = request.budgetMs { map["budgetMs"] = wrapSendable(budgetMs) }
    return map
}
func resolveNotificationTapRequestToMap(_ request: ResolveNotificationTapRequest) -> [String: AnySendable] {
    ["payload": wrapSendable(request.payload)]
}
/// No conversation open: the key is left out.
func setNotificationFocusRequestToMap(_ request: SetNotificationFocusRequest) -> [String: AnySendable] {
    var map: [String: AnySendable] = [:]
    if let conversationId = request.conversationId { map["conversationId"] = wrapSendable(conversationId) }
    return map
}
func setBackgroundPresenterRequestToMap(_ request: SetBackgroundPresenterRequest) -> [String: AnySendable] {
    ["attached": wrapSendable(request.attached)]
}
/// No directory: the key is left out (the engine stops writing the snapshot).
func setNotificationSnapshotDirectoryRequestToMap(_ request: SetNotificationSnapshotDirectoryRequest) -> [String: AnySendable] {
    var map: [String: AnySendable] = [:]
    if let directory = request.directory { map["directory"] = wrapSendable(directory) }
    return map
}
func setBadgeContributionRequestToMap(_ request: SetBadgeContributionRequest) -> [String: AnySendable] {
    ["key": wrapSendable(request.key), "count": wrapSendable(request.count)]
}
func backgroundRefreshRequestToMap(_ request: BackgroundRefreshRequest) -> [String: AnySendable] {
    ["budgetMs": wrapSendable(request.budgetMs)]
}
func wakeRequestToMap(_ request: WakeRequest) -> [String: AnySendable] {
    ["budgetMs": wrapSendable(request.budgetMs)]
}
/// Unset facts are left out: the engine keeps their last reported value.
func reachFactsToMap(_ request: ReachFacts) -> [String: AnySendable] {
    var map: [String: AnySendable] = [:]
    if let value = request.residentSwitch { map["residentSwitch"] = wrapSendable(value) }
    if let value = request.residentRunning { map["residentRunning"] = wrapSendable(value) }
    if let value = request.powerSaver { map["powerSaver"] = wrapSendable(value) }
    return map
}
/// Facts the platform could not read are left out: the engine leaves out their checks.
func reachDiagnosisRequestToMap(_ request: ReachDiagnosisRequest) -> [String: AnySendable] {
    var map: [String: AnySendable] = [:]
    if let value = request.notificationPermission { map["notificationPermission"] = wrapSendable(value) }
    if let value = request.batteryExempt { map["batteryExempt"] = wrapSendable(value) }
    if let value = request.backgroundRestricted { map["backgroundRestricted"] = wrapSendable(value) }
    if let value = request.autoStartSettings { map["autoStartSettings"] = wrapSendable(value) }
    if let value = request.standbyBucket { map["standbyBucket"] = wrapSendable(value) }
    if let value = request.lastExit { map["lastExit"] = wrapSendable(value) }
    if let value = request.lastExitAtMs { map["lastExitAtMs"] = wrapSendable(value) }
    return map
}
/// Unset fields are left out: a nil inside the map would make JSONSerialization reject the whole
/// request, and the core treats a missing field as its documented default.
func setProtocolModeRequestToMap(_ request: SetProtocolModeRequest) -> [String: AnySendable] {
    ["mode": AnySendable(request.mode)]
}

func coreEndpointsToMap(_ request: CoreEndpoints) -> [String: AnySendable] {
    var map = ["baseUrl": wrapSendable(request.baseUrl), "websocketUrl": wrapSendable(request.websocketUrl)]
    if let value = request.quicUrl { map["quicUrl"] = wrapSendable(value) }
    if let value = request.mediaBaseUrl { map["mediaBaseUrl"] = wrapSendable(value) }
    if !request.serviceBaseUrls.isEmpty { map["serviceBaseUrls"] = wrapSendable(request.serviceBaseUrls) }
    return map
}

func endpointUpdateFromJson(_ value: [String: AnySendable]) throws -> EndpointUpdate {
    let json = plainMap(value)
    return EndpointUpdate(
        changed: try requiredBoolField(json, "changed", "EndpointUpdate"),
        revision: try requiredUInt32Field(json, "revision", "EndpointUpdate")
    )
}

func networkChangeRequestToMap(_ request: NetworkChangeRequest) -> [String: AnySendable] {
    var map: [String: AnySendable] = [:]
    if let available = request.available { map["available"] = wrapSendable(available) }
    if let interface = request.interface { map["interface"] = wrapSendable(interface.rawValue) }
    if let expensive = request.expensive { map["expensive"] = wrapSendable(expensive) }
    if let metered = request.metered { map["metered"] = wrapSendable(metered) }
    if let reason = request.reason { map["reason"] = wrapSendable(reason) }
    if let fingerprintHint = request.fingerprintHint { map["fingerprintHint"] = wrapSendable(fingerprintHint) }
    return map
}
func updateConversationDraftRequestToMap(_ request: UpdateConversationDraftRequest) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "draft": wrapSendable(request.draft),
    ]
}
func heartbeatEffectiveIntervalResponseToMap(_ request: HeartbeatEffectiveIntervalResponse) -> [String: AnySendable] {
    [
        "connected": wrapSendable(request.connected),
        "intervalMs": wrapSendable(request.intervalMs),
        "intervalSecs": wrapSendable(request.intervalSecs),
    ]
}
func runtimeHealthResponseToMap(_ request: RuntimeHealthResponse) -> [String: AnySendable] {
    [
        "metricsEnabled": wrapSendable(request.metricsEnabled),
        "state": wrapSendable(request.state),
        "stateCode": wrapSendable(request.stateCode),
        "sessionGeneration": wrapSendable(request.sessionGeneration),
        "rawSubscriberDroppedTotal": wrapSendable(request.rawSubscriberDroppedTotal),
        "metricsJson": wrapSendable(request.metricsJson),
    ]
}
func conversationParticipantToMap(_ request: ConversationParticipant) -> [String: AnySendable] {
    [
        "userId": wrapSendable(request.userId),
        "roles": wrapSendable(request.roles),
        "muted": wrapSendable(request.muted),
        "pinned": wrapSendable(request.pinned),
        "attributes": wrapSendable(request.attributes),
        "joinedAt": wrapSendable(request.joinedAt),
        "nickname": wrapSendable(request.nickname),
        "name": wrapSendable(displayNameToMap(request.name).mapValues { $0.value }),
    ]
}
func displayNameToMap(_ request: DisplayName) -> [String: AnySendable] {
    var out: [String: AnySendable] = ["kind": AnySendable(request.kind.rawValue)]
    if let text = request.text { out["text"] = AnySendable(text) }
    if let source = request.source { out["source"] = AnySendable(source.rawValue) }
    if let names = request.names { out["names"] = AnySendable(names) }
    if let total = request.total { out["total"] = AnySendable(total) }
    if let entity = request.entity { out["entity"] = AnySendable(entity.rawValue) }
    if let idTail = request.idTail { out["idTail"] = AnySendable(idTail) }
    return out
}
func messagePreviewToMap(_ request: MessagePreview) -> [String: AnySendable] {
    [
        "messageId": wrapSendable(request.messageId),
        "senderId": wrapSendable(request.senderId),
        "type": wrapSendable(request.type),
        "text": wrapSendable(request.text),
        "time": wrapSendable(request.time),
    ]
}
func conversationToMap(_ request: Conversation) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "conversationType": wrapSendable(request.conversationType.rawValue),
        "businessType": wrapSendable(request.businessType),
        "channelId": wrapSendable(request.channelId),
        "membersCount": wrapSendable(request.membersCount),
        "displayName": wrapSendable(request.displayName),
        "title": wrapSendable(displayNameToMap(request.title).mapValues { $0.value }),
        "avatarUrl": wrapSendable(request.avatarUrl),
        "remark": wrapSendable(request.remark),
        "description": wrapSendable(request.description),
        "lastMessageId": wrapSendable(request.lastMessageId),
        "lastSenderId": wrapSendable(request.lastSenderId),
        "lastMessageAt": wrapSendable(request.lastMessageAt),
        "lastMessagePreview": wrapSendable(request.lastMessagePreview),
        "lastMessage": wrapSendable(request.lastMessage),
        "lastSenderNickname": wrapSendable(request.lastSenderNickname),
        "lastSender": wrapSendable(request.lastSender.map { displayNameToMap($0).mapValues { $0.value } }),
        "lastSenderAvatarUrl": wrapSendable(request.lastSenderAvatarUrl),
        "unreadCount": wrapSendable(request.unreadCount),
        "lastReadSeq": wrapSendable(request.lastReadSeq),
        "peerReadSeq": wrapSendable(request.peerReadSeq),
        "maxSeq": wrapSendable(request.maxSeq),
        "visibleAfterSeq": wrapSendable(request.visibleAfterSeq),
        "isPinned": wrapSendable(request.isPinned),
        "isMuted": wrapSendable(request.isMuted),
        "isArchived": wrapSendable(request.isArchived),
        "version": wrapSendable(request.version),
        "updatedAt": wrapSendable(request.updatedAt),
        "createdAt": wrapSendable(request.createdAt),
        "updatedAtTs": wrapSendable(request.updatedAtTs),
        "ext": wrapSendable(request.ext),
        "participantVersion": wrapSendable(request.participantVersion),
        "memberPreview": AnySendable(request.memberPreview.map { conversationParticipantToMap($0).mapValues { $0.value } }),
        "draft": wrapSendable(request.draft),
        "mentionCount": wrapSendable(request.mentionCount),
        "mentionMe": wrapSendable(request.mentionMe),
        "badge": wrapSendable(request.badge),
        "role": wrapSendable(request.role),
        "participants": AnySendable(request.participants.map { conversationParticipantToMap($0).mapValues { $0.value } }),
    ]
}
func conversationListQueryToMap(_ request: ConversationListQuery) -> [String: AnySendable] {
    [
        "keyword": wrapSendable(request.keyword),
        "includeArchived": wrapSendable(request.includeArchived),
        "unreadOnly": wrapSendable(request.unreadOnly),
        "mentionMeOnly": wrapSendable(request.mentionMeOnly),
        "pinnedOnly": wrapSendable(request.pinnedOnly),
        "mutedOnly": wrapSendable(request.mutedOnly),
        "hasDraftOnly": wrapSendable(request.hasDraftOnly),
        "hasMarkedMessages": wrapSendable(request.hasMarkedMessages),
        "conversationTypes": wrapSendable(request.conversationTypes.map(\.rawValue)),
        "cursor": wrapSendable(request.cursor),
        "limit": wrapSendable(request.limit),
    ]
}
func listConversationsResponseToMap(_ request: ListConversationsResponse) -> [String: AnySendable] {
    [
        "conversations": AnySendable(request.conversations.map { conversationToMap($0).mapValues { $0.value } }),
    ]
}
func bootstrapHomeTimelineRequestToMap(_ request: BootstrapHomeTimelineRequest) -> [String: AnySendable] {
    [
        "conversationLimit": wrapSendable(request.conversationLimit),
    ]
}
func openConversationTimelineRequestToMap(_ request: OpenConversationTimelineRequest) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "messageLimit": wrapSendable(request.messageLimit),
    ]
}
func homeTimelineSnapshotToMap(_ request: HomeTimelineSnapshot) -> [String: AnySendable] {
    [
        "conversations": AnySendable(request.conversations.map { conversationToMap($0).mapValues { $0.value } }),
        "totalUnread": wrapSendable(request.totalUnread),
        "syncState": wrapSendable(request.syncState.rawValue),
    ]
}
func conversationTimelineSnapshotToMap(_ request: ConversationTimelineSnapshot) -> [String: AnySendable] {
    [
        "conversation": wrapSendable(request.conversation),
        "messages": AnySendable(request.messages.map { messageToWireMap($0).mapValues { $0.value } }),
        "hasMore": wrapSendable(request.hasMore),
    ]
}
func openTimelineViewRequestToMap(_ request: OpenTimelineViewRequest) -> [String: AnySendable] {
    var out: [String: AnySendable] = [
        "conversationId": wrapSendable(request.conversationId),
        "messageLimit": wrapSendable(request.messageLimit),
    ]
    if let anchor = request.anchor {
        var map: [String: AnySendable] = [:]
        if let messageId = anchor.messageId {
            map["messageId"] = wrapSendable(messageId)
        }
        if let seq = anchor.seq {
            map["seq"] = wrapSendable(seq)
        }
        out["anchor"] = AnySendable(map.mapValues { $0.value })
    }
    return out
}
func loadOlderTimelineViewRequestToMap(_ request: LoadOlderTimelineViewRequest) -> [String: AnySendable] {
    [
        "viewId": wrapSendable(request.viewId),
        "messageLimit": wrapSendable(request.messageLimit),
    ]
}
func loadNewerTimelineViewRequestToMap(_ request: LoadNewerTimelineViewRequest) -> [String: AnySendable] {
    [
        "viewId": wrapSendable(request.viewId),
        "messageLimit": wrapSendable(request.messageLimit),
    ]
}
func timelineViewRequestToMap(_ request: TimelineViewRequest) -> [String: AnySendable] {
    [
        "viewId": wrapSendable(request.viewId),
    ]
}
func prefetchGalleryRequestToMap(_ request: PrefetchGalleryRequest) -> [String: AnySendable] {
    [
        "viewId": wrapSendable(request.viewId),
        "messageId": wrapSendable(request.messageId),
    ]
}
func openConversationListViewRequestToMap(_ request: OpenConversationListViewRequest) -> [String: AnySendable] {
    [
        "conversationLimit": wrapSendable(request.conversationLimit),
    ]
}
func closeViewRequestToMap(_ request: CloseViewRequest) -> [String: AnySendable] {
    [
        "viewId": wrapSendable(request.viewId),
    ]
}
func viewSnapshotToMap(_ request: ViewSnapshot) -> [String: AnySendable] {
    [
        "viewType": wrapSendable(request.viewType),
        "data": wrapSendable(plainJsonObject(request.data)),
    ]
}
func viewOpenResponseToMap(_ request: ViewOpenResponse) -> [String: AnySendable] {
    [
        "viewId": wrapSendable(request.viewId),
        "revision": wrapSendable(request.revision),
        "snapshot": AnySendable(viewSnapshotToMap(request.snapshot).mapValues { $0.value }),
    ]
}
func viewDeltaOpToMap(_ request: ViewDeltaOp) -> [String: AnySendable] {
    var out: [String: AnySendable] = [
        "op": wrapSendable(request.op),
        "key": wrapSendable(request.key),
        "index": wrapSendable(request.index),
    ]
    if let fromIndex = request.fromIndex {
        out["fromIndex"] = wrapSendable(fromIndex)
    }
    if let item = request.item {
        out["item"] = wrapSendable(plainJsonObject(item))
    }
    return out
}
func viewDeltaToMap(_ request: ViewDelta) -> [String: AnySendable] {
    var out: [String: AnySendable] = [
        "viewType": wrapSendable(request.viewType),
    ]
    if let ops = request.ops {
        out["ops"] = AnySendable(ops.map { viewDeltaOpToMap($0).mapValues { $0.value } })
    }
    for (name, rows) in [("prepend", request.prepend), ("append", request.append), ("upsert", request.upsert)] {
        if let rows {
            out[name] = AnySendable(rows.map { messageToWireMap($0).mapValues { $0.value } })
        }
    }
    if let remove = request.remove {
        out["remove"] = wrapSendable(remove)
    }
    if let reorder = request.reorder {
        out["reorder"] = wrapSendable(reorder)
    }
    if let hasOlder = request.hasOlder {
        out["hasOlder"] = wrapSendable(hasOlder)
    }
    if let hasNewer = request.hasNewer {
        out["hasNewer"] = wrapSendable(hasNewer)
    }
    if let attachedToLatest = request.attachedToLatest {
        out["attachedToLatest"] = wrapSendable(attachedToLatest)
    }
    if let conversation = request.conversation {
        out["conversation"] = AnySendable(conversationToMap(conversation).mapValues { $0.value })
    }
    if let totalUnread = request.totalUnread {
        out["totalUnread"] = wrapSendable(totalUnread)
    }
    if let syncState = request.syncState {
        out["syncState"] = wrapSendable(syncState)
    }
    return out
}
func viewUpdateToMap(_ request: ViewUpdate) -> [String: AnySendable] {
    var out: [String: AnySendable] = [
        "viewId": wrapSendable(request.viewId),
        "revision": wrapSendable(request.revision),
        "kind": wrapSendable(request.kind),
    ]
    if let snapshot = request.snapshot {
        out["snapshot"] = AnySendable(viewSnapshotToMap(snapshot).mapValues { $0.value })
    }
    if let delta = request.delta {
        out["delta"] = AnySendable(viewDeltaToMap(delta).mapValues { $0.value })
    }
    return out
}
func closeViewResponseToMap(_ request: CloseViewResponse) -> [String: AnySendable] {
    [
        "closed": wrapSendable(request.closed),
    ]
}
func conversationVersionToMap(_ request: ConversationVersion) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "version": wrapSendable(request.version),
    ]
}
func syncConversationSummariesRequestToMap(_ request: SyncConversationSummariesRequest) -> [String: AnySendable] {
    [
        "knownVersions": AnySendable(request.knownVersions.map { conversationVersionToMap($0).mapValues { $0.value } }),
    ]
}
func syncConversationSummariesResponseToMap(_ request: SyncConversationSummariesResponse) -> [String: AnySendable] {
    [
        "changedConversations": AnySendable(request.changedConversations.map { conversationVersionToMap($0).mapValues { $0.value } }),
    ]
}
func startupHomeSyncRequestToMap(_ request: StartupHomeSyncRequest) -> [String: AnySendable] {
    [
        "backfillVisibleHistories": AnySendable(request.backfillVisibleHistories),
        "conversationLimit": AnySendable(request.conversationLimit),
        "historyBackfillLimit": AnySendable(request.historyBackfillLimit),
        "historyBackfillMaxConversations": AnySendable(request.historyBackfillMaxConversations),
        "historyBackfillMaxPagesPerConversation": AnySendable(request.historyBackfillMaxPagesPerConversation),
        "startBackgroundConvergence": AnySendable(request.startBackgroundConvergence),
    ]
}

func startupHomeSyncResponseFromJson(_ value: [String: AnySendable]) throws -> StartupHomeSyncResponse {
    let json = plainMap(value)
    return StartupHomeSyncResponse(
        backgroundConvergenceStarted: (json["backgroundConvergenceStarted"] as? Bool) ?? false,
        coldSyncPerformed: (json["coldSyncPerformed"] as? Bool) ?? false,
        degradedReason: json["degradedReason"] as? String,
        servedFromLocal: (json["servedFromLocal"] as? Bool) ?? false,
        snapshot: try homeTimelineSnapshotFromJson(jsonObjectMap(json["snapshot"]))
    )
}

func conversationHistoryBackfillRequestToMap(_ request: ConversationHistoryBackfillRequest) -> [String: AnySendable] {
    var out: [String: AnySendable] = ["conversationId": AnySendable(request.conversationId)]
    if let limit = request.limit { out["limit"] = AnySendable(limit) }
    if let maxPages = request.maxPages { out["maxPages"] = AnySendable(maxPages) }
    return out
}

func conversationHistoryBackfillResponseFromJson(_ value: [String: AnySendable]) throws -> ConversationHistoryBackfillResponse {
    let json = plainMap(value)
    return ConversationHistoryBackfillResponse(
        conversationId: try stringValue(json["conversationId"]),
        pagesLoaded: UInt32(try intValue(json["pagesLoaded"])),
        oldestSeqBefore: try intValue(json["oldestSeqBefore"]),
        oldestSeqAfter: try intValue(json["oldestSeqAfter"]),
        hasMore: try boolValue(json["hasMore"]),
        completed: try boolValue(json["completed"])
    )
}

func reactionEntryToMap(_ request: ReactionEntry) -> [String: AnySendable] {
    [
        "emoji": wrapSendable(request.emoji),
        "userIds": wrapSendable(request.userIds),
        "count": wrapSendable(request.count),
    ]
}
func messageLocalStateToMap(_ request: MessageLocalState) -> [String: AnySendable] {
    [
        "sending": wrapSendable(request.sending),
        "failed": wrapSendable(request.failed),
        "isLocal": wrapSendable(request.isLocal),
        "pendingUploads": AnySendable(request.pendingUploads.map { mediaSourceToMap($0).mapValues { $0.value } }),
        "sendOriginal": wrapSendable(request.sendOriginal),
        "sortTs": wrapSendable(request.sortTs),
        "uploadProgress": wrapSendable(request.uploadProgress),
        "uploading": wrapSendable(request.uploading),
    ]
}
func mediaSourceToMap(_ request: MediaSource) -> [String: AnySendable] {
    [
        "kind": wrapSendable(request.kind.rawValue),
        "value": wrapSendable(request.value),
    ]
}
func messageContentToMap(_ request: MessageContent) -> [String: AnySendable] {
    [
        "contentType": wrapSendable(request.contentType.rawValue),
        "data": wrapSendable(plainJsonObject(request.data)),
    ]
}
func createTextMessageRequestToMap(_ request: CreateTextMessageRequest) -> [String: AnySendable] {
    var map = [
        "conversationId": wrapSendable(request.conversationId),
        "text": wrapSendable(request.text),
    ]
    if let value = request.mentionUsers { map["mentionUsers"] = wrapSendable(value) }
    if let value = request.mentionAll { map["mentionAll"] = wrapSendable(value) }
    return map
}
func sendMessageResponseToMap(_ request: SendMessageResponse) -> [String: AnySendable] {
    [
        "serverId": wrapSendable(request.serverId),
        "clientMsgId": wrapSendable(request.clientMsgId),
        "conversationId": wrapSendable(request.conversationId),
        "seq": wrapSendable(request.seq),
        "timestamp": wrapSendable(request.timestamp),
    ]
}
func listMessagesRequestToMap(_ request: ListMessagesRequest) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "beforeSeq": wrapSendable(request.beforeSeq),
        "limit": wrapSendable(request.limit),
    ]
}
func listMessagesResponseToMap(_ request: ListMessagesResponse) -> [String: AnySendable] {
    [
        "messages": AnySendable(request.messages.map { messageToWireMap($0).mapValues { $0.value } }),
    ]
}
func messageSearchQueryToMap(_ request: MessageSearchQuery) -> [String: AnySendable] {
    [
        "keyword": wrapSendable(request.keyword),
        "conversationId": wrapSendable(request.conversationId),
        "senderId": wrapSendable(request.senderId),
        "fromTime": wrapSendable(request.fromTime),
        "toTime": wrapSendable(request.toTime),
        "kinds": wrapSendable(request.kinds.map(\.rawValue)),
        "limit": wrapSendable(request.limit),
        "includeRecalled": wrapSendable(request.includeRecalled),
    ]
}
func mediaSourceInfoToMap(_ request: MediaSourceInfo) -> [String: AnySendable] {
    [
        "uuid": wrapSendable(request.uuid),
        "imageId": wrapSendable(request.imageId),
        "url": wrapSendable(request.url),
        "mimeType": wrapSendable(request.mimeType),
        "size": wrapSendable(request.size),
        "width": wrapSendable(request.width),
        "height": wrapSendable(request.height),
        "durationMs": wrapSendable(request.durationMs),
    ]
}
func textContentPayloadToMap(_ request: TextContentPayload) -> [String: AnySendable] {
    [
        "text": wrapSendable(request.text),
    ]
}
func imageContentPayloadToMap(_ request: ImageContentPayload) -> [String: AnySendable] {
    [
        "imageId": wrapSendable(request.imageId),
        "source": wrapSendable(optionalPlainWireMap(request.source, mediaSourceInfoToMap)),
        "thumbnail": wrapSendable(optionalPlainWireMap(request.thumbnail, mediaSourceInfoToMap)),
        "description": wrapSendable(request.description),
    ]
}
func imageGroupItemToMap(_ request: ImageGroupItem) -> [String: AnySendable] {
    [
        "source": AnySendable(mediaSourceToMap(request.source).mapValues { $0.value }),
        "url": wrapSendable(request.url),
        "title": wrapSendable(request.title),
        "width": wrapSendable(request.width),
        "height": wrapSendable(request.height),
    ]
}
func imageGroupContentPayloadToMap(_ request: ImageGroupContentPayload) -> [String: AnySendable] {
    [
        "images": AnySendable(request.images.map { imageGroupItemToMap($0).mapValues { $0.value } }),
        "title": wrapSendable(request.title),
    ]
}
func videoContentPayloadToMap(_ request: VideoContentPayload) -> [String: AnySendable] {
    [
        "videoId": wrapSendable(request.videoId),
        "source": wrapSendable(optionalPlainWireMap(request.source, mediaSourceInfoToMap)),
        "cover": wrapSendable(optionalPlainWireMap(request.cover, mediaSourceInfoToMap)),
        "description": wrapSendable(request.description),
    ]
}
func audioContentPayloadToMap(_ request: AudioContentPayload) -> [String: AnySendable] {
    [
        "audioId": wrapSendable(request.audioId),
        "source": wrapSendable(optionalPlainWireMap(request.source, mediaSourceInfoToMap)),
        "durationMs": wrapSendable(request.durationMs),
    ]
}
func fileContentPayloadToMap(_ request: FileContentPayload) -> [String: AnySendable] {
    [
        "fileId": wrapSendable(request.fileId),
        "name": wrapSendable(request.name),
        "url": wrapSendable(request.url),
        "mimeType": wrapSendable(request.mimeType),
        "size": wrapSendable(request.size),
    ]
}
func emojiContentPayloadToMap(_ request: EmojiContentPayload) -> [String: AnySendable] {
    [
        "emoji": wrapSendable(request.emoji),
    ]
}
func stickerContentPayloadToMap(_ request: StickerContentPayload) -> [String: AnySendable] {
    [
        "stickerId": wrapSendable(request.stickerId),
        "packageId": wrapSendable(request.packageId),
        "url": wrapSendable(request.url),
        "width": wrapSendable(request.width),
        "height": wrapSendable(request.height),
        "format": wrapSendable(request.format),
    ]
}
func forwardSourceMessageToMap(_ request: ForwardSourceMessage) -> [String: AnySendable] {
    [
        "sourceMessageId": wrapSendable(request.sourceMessageId),
        "sourceConversationId": wrapSendable(request.sourceConversationId),
        "sourceSenderId": wrapSendable(request.sourceSenderId),
        "plainText": wrapSendable(request.plainText),
    ]
}
func forwardContentPayloadToMap(_ request: ForwardContentPayload) -> [String: AnySendable] {
    [
        "merge": wrapSendable(request.merge),
        "title": wrapSendable(request.title),
        "sourceMessages": AnySendable(request.sourceMessages.map { forwardSourceMessageToMap($0).mapValues { $0.value } }),
    ]
}
func messageBuildCatalogEntryToMap(_ request: MessageBuildCatalogEntry) -> [String: AnySendable] {
    [
        "op": wrapSendable(request.op.rawValue),
        "method": wrapSendable(request.method),
        "requestType": wrapSendable(request.requestType),
        "contentType": wrapSendable(request.contentType.rawValue),
        "messageType": wrapSendable(request.messageType),
        "summary": wrapSendable(request.summary),
        "stability": wrapSendable(request.stability),
    ]
}
func listMessageBuildCatalogResponseToMap(_ request: ListMessageBuildCatalogResponse) -> [String: AnySendable] {
    [
        "entries": AnySendable(request.entries.map { messageBuildCatalogEntryToMap($0).mapValues { $0.value } }),
    ]
}
func buildTypedMessageRequestToMap(_ request: BuildTypedMessageRequest) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "op": wrapSendable(request.op.rawValue),
        "data": wrapSendable(optionalPlainJsonObject(request.data)),
    ]
}
func buildTextMessageRequestToMap(_ request: BuildTextMessageRequest) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "text": wrapSendable(request.text),
        "mentionUsers": wrapSendable(request.mentionUsers ?? []),
        "mentionAll": wrapSendable(request.mentionAll ?? false),
    ]
}
func buildQuoteMessageRequestToMap(_ request: BuildQuoteMessageRequest) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "quotedMessageId": wrapSendable(request.quotedMessageId),
        "text": wrapSendable(request.text),
        "quotedSenderId": wrapSendable(request.quotedSenderId),
        "quotedTextPreview": wrapSendable(request.quotedTextPreview),
        "quotedContent": AnySendable(messageContentToWireMap(request.quotedContent).mapValues { $0.value }),
    ]
}
func buildThreadReplyMessageRequestToMap(_ request: BuildThreadReplyMessageRequest) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "threadId": wrapSendable(request.threadId),
        "text": wrapSendable(request.text),
    ]
}
func buildForwardMessageRequestToMap(_ request: BuildForwardMessageRequest) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "merge": wrapSendable(request.merge),
        "title": wrapSendable(request.title),
                // sourceMessages 是**完整消息**而不是 id 存根：转发载荷要把原文嵌进去，
        // 核心侧 forward_item_from_source 会读 content / senderId / conversationId。
        // 上面 forwardContentPayloadToMap 里有一段长得一模一样的代码，**那处本来就该**
        // 用 id 存根 —— 只有这里要改，别改错位置。
        "sourceMessages": AnySendable(request.sourceMessages.map { messageToWireMap($0).mapValues { $0.value } }),
    ]
}
func buildImageMessageRequestToMap(_ request: BuildImageMessageRequest) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "source": AnySendable(mediaSourceToMap(request.source).mapValues { $0.value }),
        "payload": wrapSendable(optionalPlainWireMap(request.payload, imageContentPayloadToMap)),
        "sendOriginal": wrapSendable(request.sendOriginal ?? false),
    ]
}
func buildImageGroupMessageRequestToMap(_ request: BuildImageGroupMessageRequest) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "payload": AnySendable(imageGroupContentPayloadToMap(request.payload).mapValues { $0.value }),
        "sendOriginal": wrapSendable(request.sendOriginal ?? false),
    ]
}
func buildVideoMessageRequestToMap(_ request: BuildVideoMessageRequest) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "source": AnySendable(mediaSourceToMap(request.source).mapValues { $0.value }),
        "payload": wrapSendable(optionalPlainWireMap(request.payload, videoContentPayloadToMap)),
    ]
}
func buildAudioMessageRequestToMap(_ request: BuildAudioMessageRequest) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "source": AnySendable(mediaSourceToMap(request.source).mapValues { $0.value }),
        "payload": wrapSendable(optionalPlainWireMap(request.payload, audioContentPayloadToMap)),
    ]
}
func buildFileMessageRequestToMap(_ request: BuildFileMessageRequest) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "source": AnySendable(mediaSourceToMap(request.source).mapValues { $0.value }),
        "payload": wrapSendable(optionalPlainWireMap(request.payload, fileContentPayloadToMap)),
    ]
}
func buildEmojiMessageRequestToMap(_ request: BuildEmojiMessageRequest) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "emoji": wrapSendable(request.emoji),
    ]
}
func buildLocationMessageRequestToMap(_ request: BuildLocationMessageRequest) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "latitude": wrapSendable(request.latitude),
        "longitude": wrapSendable(request.longitude),
        "title": wrapSendable(request.title),
        "address": wrapSendable(request.address),
    ]
}
func buildStickerMessageRequestToMap(_ request: BuildStickerMessageRequest) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "stickerId": wrapSendable(request.stickerId),
        "packageId": wrapSendable(request.packageId),
        "payload": wrapSendable(optionalPlainWireMap(request.payload, stickerContentPayloadToMap)),
    ]
}
func buildLinkCardMessageRequestToMap(_ request: BuildLinkCardMessageRequest) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "url": wrapSendable(request.url),
        "title": wrapSendable(request.title),
        "description": wrapSendable(request.description),
        "thumbnailUrl": wrapSendable(request.thumbnailUrl),
        "siteName": wrapSendable(request.siteName),
    ]
}
func buildCardMessageRequestToMap(_ request: BuildCardMessageRequest) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "id": wrapSendable(request.id),
        "cardType": wrapSendable(request.cardType),
        "title": wrapSendable(request.title),
        "subtitle": wrapSendable(request.subtitle),
        "avatar": wrapSendable(request.avatar),
        "attributes": wrapSendable(request.attributes),
    ]
}
func buildRichDocMessageRequestToMap(_ request: BuildRichDocMessageRequest) -> [String: AnySendable] {
    [
        "conversationId": wrapSendable(request.conversationId),
        "docJson": wrapSendable(request.docJson),
        "contentSchema": wrapSendable(request.contentSchema),
        "plainText": wrapSendable(request.plainText),
        "inputFormat": wrapSendable(request.inputFormat),
        "inputFormatVersion": wrapSendable(request.inputFormatVersion),
        "sourcePayload": wrapSendable(request.sourcePayload),
        "title": wrapSendable(request.title),
        "searchText": wrapSendable(request.searchText),
        "renderHintsJson": wrapSendable(request.renderHintsJson),
    ]
}
func normalizeRichDocFromMarkdownRequestToMap(_ request: NormalizeRichDocFromMarkdownRequest) -> [String: AnySendable] {
    [
        "markdown": wrapSendable(request.markdown),
    ]
}
