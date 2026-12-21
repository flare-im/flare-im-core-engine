func timelineFreshnessFromJson(_ value: Any?) throws -> TimelineFreshness {
    let json = value as? [String: Any] ?? [:]
    return TimelineFreshness(
        firstSyncComplete: try boolValue(json["firstSyncComplete"] ?? false),
        lastSyncedAt: try optionalUInt64Value(json["lastSyncedAt"]),
        localVersion: try optionalUInt64Value(json["localVersion"])
    )
}

public func homeTimelineSnapshotFromJson(_ value: [String: AnySendable]) throws -> HomeTimelineSnapshot {
    let json = plainMap(value)
    var conversations: [Conversation] = []
    for item in try requiredListOfMaps(json["conversations"], "conversations", "HomeTimelineSnapshot") {
        conversations.append(try conversationFromJson(item))
    }
    return HomeTimelineSnapshot(
        conversations: conversations,
        freshness: try timelineFreshnessFromJson(json["freshness"]),
        syncState: try timelineSyncStateFromJson(json["syncState"]),
        totalUnread: try intValue(json["totalUnread"])
    )
}

public func conversationTimelineSnapshotFromJson(_ value: [String: AnySendable]) throws -> ConversationTimelineSnapshot {
    let json = plainMap(value)
    let conversation: Conversation?
    if let rawConversation = json["conversation"] as? [String: Any] {
        conversation = try conversationFromJson(rawConversation)
    } else {
        conversation = nil
    }
    var messages: [Message] = []
    for item in try requiredListOfMaps(json["messages"], "messages", "ConversationTimelineSnapshot") {
        messages.append(try messageFromJson(item))
    }
    return ConversationTimelineSnapshot(
        conversation: conversation,
        freshness: try timelineFreshnessFromJson(json["freshness"]),
        hasMore: try boolValue(json["hasMore"]),
        messages: messages
    )
}

func viewSnapshotFromJson(_ value: Any?) throws -> ViewSnapshot {
    let json: [String: Any]
    if let map = value as? [String: AnySendable] {
        json = plainMap(map)
    } else {
        json = value as? [String: Any] ?? [:]
    }
    let viewType = try viewTypeFromJson(json["viewType"], "ViewSnapshot")
    return ViewSnapshot(
        viewType: viewType,
        data: jsonObjectMap(json["data"])
    )
}

func viewTypeFromJson(_ value: Any?, _ context: String) throws -> String {
    let raw = try stringValue(value).trimmingCharacters(in: .whitespacesAndNewlines)
    if raw == "timeline" || raw == "conversationList" {
        return raw
    }
    throw FlareSdkException(
        code: SdkErrorCodes.invalidParameter,
        message: "invalid view type: \(raw.isEmpty ? "<empty>" : raw)",
        operation: "wire.view.decode",
        details: ["field": "\(context).viewType"]
    )
}

func viewOpenResponseFromJson(_ value: [String: AnySendable]) throws -> ViewOpenResponse {
    let json = plainMap(value)
    return ViewOpenResponse(
        viewId: try requiredStringField(json, "viewId", "ViewOpenResponse"),
        revision: try requiredUInt64Field(json, "revision", "ViewOpenResponse"),
        snapshot: try viewSnapshotFromJson(json["snapshot"])
    )
}

/// Decodes `ViewSnapshot.data` of a timeline view.
public func timelineViewSnapshotFromJson(_ value: [String: AnySendable]) throws -> TimelineViewSnapshot {
    let json = plainMap(value)
    let conversation: Conversation?
    if let rawConversation = json["conversation"] as? [String: Any] {
        conversation = try conversationFromJson(rawConversation)
    } else {
        conversation = nil
    }
    var messages: [Message] = []
    for item in try requiredListOfMaps(json["messages"], "messages", "TimelineViewSnapshot") {
        messages.append(try messageFromJson(item))
    }
    let anchorKey = (json["anchorKey"] as? String).flatMap { $0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : $0 }
    return TimelineViewSnapshot(
        conversation: conversation,
        messages: messages,
        hasOlder: try boolValue(json["hasOlder"]),
        hasNewer: try boolValue(json["hasNewer"]),
        attachedToLatest: try boolValue(json["attachedToLatest"]),
        anchorKey: anchorKey,
        freshness: try (json["freshness"] as? [String: Any]).map(timelineFreshnessFromJson)
    )
}

func timelineViewPageResponseFromJson(_ value: [String: AnySendable]) throws -> TimelineViewPageResponse {
    let json = plainMap(value)
    return TimelineViewPageResponse(
        viewId: try requiredStringField(json, "viewId", "TimelineViewPageResponse"),
        loadedCount: UInt32(try requiredUInt64Field(json, "loadedCount", "TimelineViewPageResponse")),
        revision: try requiredUInt64Field(json, "revision", "TimelineViewPageResponse")
    )
}

func viewDeltaOpKindFromJson(_ value: Any?) throws -> String {
    let raw = try stringValue(value).trimmingCharacters(in: .whitespacesAndNewlines)
    if raw == "insert" || raw == "update" || raw == "remove" || raw == "move" {
        return raw
    }
    throw FlareSdkException(
        code: SdkErrorCodes.invalidParameter,
        message: "invalid view delta op: \(raw.isEmpty ? "<empty>" : raw)",
        operation: "wire.view.decode",
        details: ["field": "ViewDeltaOp.op"]
    )
}

func viewDeltaOpFromJson(_ value: Any?) throws -> ViewDeltaOp {
    let json: [String: Any]
    if let map = value as? [String: AnySendable] {
        json = plainMap(map)
    } else {
        json = value as? [String: Any] ?? [:]
    }
    let rawFromIndex = json["fromIndex"]
    let rawItem = json["item"]
    if rawItem != nil && !(rawItem is [String: Any]) && !(rawItem is [String: AnySendable]) {
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "ViewDeltaOp.item must be an object",
            operation: "wire.view.decode",
            details: ["field": "ViewDeltaOp.item", "expected": "object"]
        )
    }
    return ViewDeltaOp(
        op: try viewDeltaOpKindFromJson(json["op"]),
        key: try requiredStringField(json, "key", "ViewDeltaOp"),
        index: UInt32(try requiredUInt64Field(json, "index", "ViewDeltaOp")),
        fromIndex: rawFromIndex == nil ? nil : UInt32(try requiredUInt64Field(json, "fromIndex", "ViewDeltaOp")),
        item: rawItem == nil ? nil : jsonObjectMap(rawItem)
    )
}

func viewDeltaRowKeys(_ value: Any?, _ field: String) throws -> [String] {
    guard let list = value as? [Any], list.allSatisfy({ $0 is String }) else {
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "ViewDelta.\(field) must be a list of row keys",
            operation: "wire.view.decode",
            details: ["field": "ViewDelta.\(field)", "expected": "string[]"]
        )
    }
    return list.compactMap { $0 as? String }
}

/// Timeline deltas use the message `timelineKey` (server ID for confirmed rows;
/// ACK migrates the local row identity): remove, upsert in place, prepend, append, then
/// reorder when present. Conversation-list deltas keep the indexed `ops`.
func viewDeltaFromJson(_ value: Any?) throws -> ViewDelta {
    let json: [String: Any]
    if let map = value as? [String: AnySendable] {
        json = plainMap(map)
    } else {
        json = value as? [String: Any] ?? [:]
    }
    let viewType = try viewTypeFromJson(json["viewType"], "ViewDelta")
    if viewType == "conversationList" {
        let rawTotalUnread = json["totalUnread"]
        let rawSyncState = json["syncState"]
        return ViewDelta(
            viewType: viewType,
            ops: try requiredListOfMaps(json["ops"], "ops", "ViewDelta").map { try viewDeltaOpFromJson($0) },
            totalUnread: rawTotalUnread == nil ? nil : try intValue(rawTotalUnread),
            syncState: rawSyncState == nil ? nil : try stringValue(rawSyncState)
        )
    }
    let rawConversation = json["conversation"]
    let conversation: Conversation?
    if let map = rawConversation as? [String: AnySendable] {
        conversation = try conversationFromJson(plainMap(map))
    } else if let map = rawConversation as? [String: Any] {
        conversation = try conversationFromJson(map)
    } else {
        conversation = nil
    }
    func rows(_ name: String) throws -> [Message] {
        guard json[name] != nil, !(json[name] is NSNull) else { return [] }
        return try requiredListOfMaps(json[name], name, "ViewDelta").map { try messageFromJson($0) }
    }
    let rawRemove = json["remove"]
    let rawReorder = json["reorder"]
    return ViewDelta(
        viewType: viewType,
        prepend: try rows("prepend"),
        append: try rows("append"),
        upsert: try rows("upsert"),
        remove: rawRemove == nil || rawRemove is NSNull ? [] : try viewDeltaRowKeys(rawRemove, "remove"),
        reorder: rawReorder == nil || rawReorder is NSNull ? nil : try viewDeltaRowKeys(rawReorder, "reorder"),
        hasOlder: (json["hasOlder"] as? Bool) ?? false,
        hasNewer: (json["hasNewer"] as? Bool) ?? false,
        attachedToLatest: (json["attachedToLatest"] as? Bool) ?? false,
        conversation: conversation
    )
}

func viewUpdateFromJson(_ value: [String: AnySendable]) throws -> ViewUpdate {
    let json = plainMap(value)
    let kind = try stringValue(json["kind"]).trimmingCharacters(in: .whitespacesAndNewlines)
    if kind != "snapshot" && kind != "delta" {
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "invalid view update kind: \(kind.isEmpty ? "<empty>" : kind)",
            operation: "view.update.decode",
            details: ["field": "kind"]
        )
    }
    return ViewUpdate(
        viewId: try requiredStringField(json, "viewId", "ViewUpdate"),
        revision: try requiredUInt64Field(json, "revision", "ViewUpdate"),
        kind: kind,
        snapshot: kind == "delta" ? nil : try viewSnapshotFromJson(json["snapshot"]),
        delta: kind == "delta" ? try viewDeltaFromJson(json["delta"]) : nil
    )
}

func closeViewResponseFromJson(_ value: [String: AnySendable]) throws -> CloseViewResponse {
    let json = plainMap(value)
    return CloseViewResponse(closed: try boolValue(json["closed"]))
}

func messageContentTypeFromJson(_ value: Any?) throws -> MessageContentType {
    let raw = try stringValue(value).trimmingCharacters(in: .whitespacesAndNewlines)
    if let contentType = MessageContentType(rawValue: raw) { return contentType }
    throw FlareSdkException(
        code: SdkErrorCodes.invalidParameter,
        message: "invalid message content type: \(raw.isEmpty ? "<empty>" : raw)",
        operation: "wire.message.decode",
        details: ["field": "content.contentType"]
    )
}

func messageContentDataFromJson(_ rawContent: [String: Any]) -> [String: AnySendable] {
    var out: [String: AnySendable] = [:]
    for (key, value) in rawContent {
        if key == "contentType" || key == "messageType" { continue }
        out[key] = AnySendable(value)
    }
    return out
}

func optionalStringMap(_ value: Any?) throws -> [String: String]? {
    guard value != nil else { return nil }
    return try stringMap(value)
}

func optionalJsonObjectMap(_ value: Any?) -> [String: AnySendable]? {
    guard value != nil else { return nil }
    return jsonObjectMap(value)
}

func reactionEntryFromJson(_ json: [String: Any]) throws -> ReactionEntry {
    try ReactionEntry(
        count: UInt32(requiredUInt64Field(json, "count", "ReactionEntry")),
        emoji: requiredStringField(json, "emoji", "ReactionEntry"),
        userIds: requiredStringList(json["userIds"], "userIds", "ReactionEntry")
    )
}

func reactionList(_ value: Any?) throws -> [ReactionEntry] {
    try requiredListOfMaps(value, "reactions", "Message").map { try reactionEntryFromJson($0) }
}

func messageLocalStateFromJson(_ value: Any?) throws -> MessageLocalState? {
    guard let json = value as? [String: Any] else { return nil }
    return MessageLocalState(
        failed: try boolValue(json["failed"]),
        isLocal: try boolValue(json["isLocal"]),
        pendingUploads: try requiredListOfMaps(json["pendingUploads"], "pendingUploads", "MessageLocalState").map(mediaSourceFromJson),
        sendOriginal: json["sendOriginal"] as? Bool ?? false,
        sending: try boolValue(json["sending"]),
        sortTs: try intValue(json["sortTs"]),
        uploadProgress: try requiredUInt32Field(json, "uploadProgress", "MessageLocalState"),
        uploading: try boolValue(json["uploading"])
    )
}

func mediaSourceFromJson(_ json: [String: Any]) throws -> MediaSource {
    let raw = try requiredStringField(json, "kind", "MediaSource")
    guard let kind = MediaSourceKind(rawValue: raw) else {
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "MediaSource.kind has an unknown value",
            operation: "wire.decode",
            details: ["field": "MediaSource.kind", "expected": "MediaSourceKind"]
        )
    }
    return MediaSource(kind: kind, value: try requiredStringField(json, "value", "MediaSource"))
}

/// The core's receipt projection; nil when absent or malformed (an older core).
func messageReceiptViewFromJson(_ value: Any?) -> MessageReceiptView? {
    guard let json = value as? [String: Any],
          let raw = json["status"] as? String,
          let status = MessageReceiptStatus(rawValue: raw) else { return nil }
    func count(_ summary: [String: Any], _ key: String) -> UInt32? {
        guard let number = summary[key] as? NSNumber, number.int64Value >= 0,
              number.int64Value <= Int64(UInt32.max) else { return nil }
        return UInt32(number.int64Value)
    }
    var readSummary: MessageReadSummary?
    if let summary = json["readSummary"] as? [String: Any],
       let readCount = count(summary, "readCount"),
       let unreadCount = count(summary, "unreadCount"),
       let total = count(summary, "total"), total > 0 {
        readSummary = MessageReadSummary(readCount: readCount, unreadCount: unreadCount, total: total)
    }
    return MessageReceiptView(status: status, readSummary: readSummary)
}

private let UNKNOWN_PERSON_NAME = DisplayName(kind: .unnamed, entity: .person, idTail: "")

/// A projected name: conversation `title` and `lastSender`, message `sender`, participant `name`. An absent value
/// reads as nil; `requiredDisplayNameField` reads the names every value carries. A value that is there never fails, by
/// the rule the kits read names with: an unknown `entity` reads as `person`, an unknown `kind`, a `named` value without
/// text or a value that is not an object reads as an unnamed person without an id tail, an unknown `source` is dropped.
func displayNameFromJson(_ value: Any?) -> DisplayName? {
    guard let value, !(value is NSNull) else { return nil }
    let json: [String: Any]
    if let wrapped = value as? [String: AnySendable] {
        json = plainMap(wrapped)
    } else if let map = value as? [String: Any] {
        json = map
    } else {
        return UNKNOWN_PERSON_NAME
    }
    switch json["kind"] as? String {
    case DisplayNameKind.named.rawValue:
        guard let text = json["text"] as? String else { return UNKNOWN_PERSON_NAME }
        return DisplayName(kind: .named, text: text, source: (json["source"] as? String).flatMap(NameSource.init(rawValue:)))
    case DisplayNameKind.members.rawValue:
        return DisplayName(
            kind: .members,
            names: (json["names"] as? [Any])?.compactMap { $0 as? String } ?? [],
            total: displayNameTotal(json["total"])
        )
    case DisplayNameKind.unnamed.rawValue:
        return DisplayName(
            kind: .unnamed,
            entity: (json["entity"] as? String).flatMap(NameEntity.init(rawValue:)) ?? .person,
            idTail: json["idTail"] as? String ?? ""
        )
    default:
        return UNKNOWN_PERSON_NAME
    }
}

private func displayNameTotal(_ value: Any?) -> UInt32 {
    guard let number = value as? NSNumber, CFGetTypeID(number) != CFBooleanGetTypeID() else { return 0 }
    let total = number.doubleValue
    guard total.isFinite, total >= 0 else { return 0 }
    return total >= Double(UInt32.max) ? UInt32.max : UInt32(total.rounded(.towardZero))
}

/// A name the value always carries: conversation `title`, message `sender`, participant `name`. The core and this
/// package ship together and the core writes these on every value, so a value without one is a contract error, as
/// with any other required field.
func requiredDisplayNameField(_ json: [String: Any], _ key: String, _ context: String) throws -> DisplayName {
    guard let name = displayNameFromJson(json[key]) else {
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "\(context).\(key) is required",
            operation: "wire.decode",
            details: ["field": "\(context).\(key)", "expected": "DisplayName"]
        )
    }
    return name
}

func messagePreviewFromJson(_ value: Any?) throws -> MessagePreview? {
    guard let json = value as? [String: Any] else { return nil }
    return try MessagePreview(
        messageId: requiredStringField(json, "messageId", "MessagePreview"),
        senderId: requiredStringField(json, "senderId", "MessagePreview"),
        text: requiredStringField(json, "text", "MessagePreview"),
        time: requiredUInt64Field(json, "time", "MessagePreview"),
        type: Int32(requiredUInt64Field(json, "type", "MessagePreview"))
    )
}

func conversationParticipantFromJson(_ json: [String: Any]) throws -> ConversationParticipant {
    try ConversationParticipant(
        attributes: requiredStringMap(json["attributes"], "attributes", "ConversationParticipant"),
        joinedAt: requiredUInt64Field(json, "joinedAt", "ConversationParticipant"),
        muted: requiredBoolField(json, "muted", "ConversationParticipant"),
        name: requiredDisplayNameField(json, "name", "ConversationParticipant"),
        nickname: requiredStringField(json, "nickname", "ConversationParticipant"),
        pinned: requiredBoolField(json, "pinned", "ConversationParticipant"),
        roles: requiredStringList(json["roles"], "roles", "ConversationParticipant"),
        userId: requiredStringField(json, "userId", "ConversationParticipant")
    )
}

func conversationParticipantList(_ value: Any?, _ field: String, _ context: String) throws -> [ConversationParticipant] {
    try requiredListOfMaps(value, field, context).map { try conversationParticipantFromJson($0) }
}

func richDocV2NormalizedFromJson(_ value: [String: AnySendable]) throws -> RichDocV2Normalized {
    let json = plainMap(value)
    return RichDocV2Normalized(
        docJson: try stringValue(json["docJson"]),
        contentSchema: try stringValue(json["contentSchema"]),
        version: UInt32(try intValue(json["version"])),
        plainText: try stringValue(json["plainText"]),
        searchText: try stringValue(json["searchText"]),
        renderHints: jsonObjectMap(json["renderHints"]),
        inputFormat: json["inputFormat"] as? String,
        sourcePayload: optionalJsonObjectMap(json["sourcePayload"])
    )
}

private func retentionStateFromJson(_ value: Any?) throws -> MessageRetentionState? {
    if isWireNull(value) { return nil }
    let context = "MessageRetentionState"
    guard let json = value as? [String: Any] else { throw wireFieldError("Message", "retentionState", "an object") }
    guard let lifecycle = MessageRetentionLifecycle(rawValue: try requiredStringField(json, "lifecycle", context)),
          let visibility = ContentVisibility(rawValue: try requiredStringField(json, "contentVisibility", context))
    else { throw wireFieldError("Message", "retentionState", "a known lifecycle and visibility") }
    func timestamp(_ key: String) throws -> Int64? {
        guard let value = try optionalUInt64Field(json, key, context) else { return nil }
        guard let result = Int64(exactly: value) else { throw wireFieldError(context, key, "a timestamp") }
        return result
    }
    return try MessageRetentionState(lifecycle: lifecycle, contentVisibility: visibility,
        firstTriggeredAt: timestamp("firstTriggeredAt"), expireAt: timestamp("expireAt"),
        expiredAt: timestamp("expiredAt"), purgedAt: timestamp("purgedAt"))
}

public func messageFromJson(_ value: Any) throws -> Message {
    let json: [String: Any]
    if let wrapped = value as? [String: AnySendable] {
        json = plainMap(wrapped)
    } else {
        json = (value as? [String: Any]) ?? [:]
    }
    var content: MessageContent?
    if let rawContent = json["content"] as? [String: Any] {
        let contentType = try messageContentTypeFromJson(rawContent["contentType"])
        let data = messageContentDataFromJson(rawContent)
        content = MessageContent(contentType: contentType, data: data)
    }
    return Message(
        attributes: try requiredStringMap(json["attributes"], "attributes", "Message"),
        channelId: try requiredStringField(json, "channelId", "Message"),
        clientCreatedAt: try requiredUInt64Field(json, "clientCreatedAt", "Message"),
        clientMsgId: try requiredStringField(json, "clientMsgId", "Message"),
        content: content,
        conversationId: try requiredStringField(json, "conversationId", "Message"),
        conversationSeq: try requiredUInt64Field(json, "conversationSeq", "Message"),
        conversationType: Int32(try requiredUInt64Field(json, "conversationType", "Message")),
        createdAt: try requiredUInt64Field(json, "createdAt", "Message"),
        extensions: jsonObjectMap(json["extensions"]).mapValues { value in
            if let bytes = value.value as? [UInt8] { return bytes }
            return []
        },
        isEdited: try requiredBoolField(json, "isEdited", "Message"),
        isRead: try requiredBoolField(json, "isRead", "Message"),
        isRecalled: try requiredBoolField(json, "isRecalled", "Message"),
        localState: try messageLocalStateFromJson(json["localState"]),
        mentionAll: try requiredBoolField(json, "mentionAll", "Message"),
        mentionUsers: try requiredStringList(json["mentionUsers"], "mentionUsers", "Message"),
        messageType: Int32(try requiredUInt64Field(json, "messageType", "Message")),
        quotePreview: json["quotePreview"] as? String,
        reactions: try reactionList(json["reactions"]),
        replyTo: json["replyTo"] as? String,
        retentionPolicy: try optionalStringField(json, "retentionPolicy", "Message"),
        retentionState: try retentionStateFromJson(json["retentionState"]),
        sender: try requiredDisplayNameField(json, "sender", "Message"),
        senderAvatar: try requiredStringField(json, "senderAvatar", "Message"),
        senderAvatarLocalPath: json["senderAvatarLocalPath"] as? String,
        senderDisplayName: try requiredStringField(json, "senderDisplayName", "Message"),
        senderId: try requiredStringField(json, "senderId", "Message"),
        senderName: try requiredStringField(json, "senderName", "Message"),
        serverId: try requiredStringField(json, "serverId", "Message"),
        source: Int32(try requiredUInt64Field(json, "source", "Message")),
        status: Int32(try requiredUInt64Field(json, "status", "Message")),
        textPreview: try requiredStringField(json, "textPreview", "Message"),
        threadId: json["threadId"] as? String,
        updatedAt: try requiredUInt64Field(json, "updatedAt", "Message"),
        version: try requiredUInt64Field(json, "version", "Message"),
        bodyLinks: try json["bodyLinks"].flatMap { value in
            if isWireNull(value) { return nil }
            guard let links = value as? [[String: Any]] else {
                throw wireFieldError("Message", "bodyLinks", "an array of objects")
            }
            return try JSONDecoder().decode([BodyLink].self, from: JSONSerialization.data(withJSONObject: links))
        },
        timelineKey: try requiredStringField(json, "timelineKey", "Message"),
        timelineSortTs: try requiredUInt64Field(json, "timelineSortTs", "Message"),
        receipt: messageReceiptViewFromJson(json["receipt"])
    )
}

func sendAckFromJson(_ value: [String: AnySendable]) throws -> SendMessageResponse {
    let json = plainMap(value)
    return SendMessageResponse(
        ackId: try requiredStringField(json, "ackId", "SendMessageResponse"),
        serverId: try requiredStringField(json, "serverId", "SendMessageResponse"),
        clientMsgId: try requiredStringField(json, "clientMsgId", "SendMessageResponse"),
        conversationId: try requiredStringField(json, "conversationId", "SendMessageResponse"),
        seq: try requiredUInt64Field(json, "seq", "SendMessageResponse"),
        timestamp: try requiredUInt64Field(json, "timestamp", "SendMessageResponse"),
        success: try boolValue(json["success"]),
        stage: (json["stage"] as? String).flatMap(MessageSendStage.init(rawValue:)),
        errorCode: Int32(try intValue(json["errorCode"])),
        errorMessage: try stringValue(json["errorMessage"]),
        errorDetail: try json["errorDetail"].flatMap { $0 is NSNull ? nil : try sendErrorDetailFromJson($0) }
    )
}

func sendErrorDetailFromJson(_ value: Any) throws -> SendErrorDetail {
    let json = try wireObject(value, "SendMessageResponse.errorDetail")
    return SendErrorDetail(
        code: try wireInt32(json, "code", "SendErrorDetail"),
        reason: try requiredStringField(json, "reason", "SendErrorDetail"),
        message: try requiredStringField(json, "message", "SendErrorDetail"),
        track: try requiredStringField(json, "track", "SendErrorDetail")
    )
}

func messageActionAvailabilityRequestToMap(_ request: MessageActionAvailabilityRequest) -> [String: AnySendable] {
    [
        "messageId": wrapSendable(request.messageId),
        "multiSelectMode": wrapSendable(request.multiSelectMode),
        "isPending": wrapSendable(request.isPending),
        "isFailed": wrapSendable(request.isFailed),
        "isPinned": wrapSendable(request.isPinned),
        "isConnected": wrapSendable(request.isConnected),
    ]
}

func messageActionAvailabilityFromJson(_ value: [String: AnySendable]) throws -> MessageActionAvailability {
    let json = plainMap(value)
    let c = "MessageActionAvailability"
    return MessageActionAvailability(
        canReply: try requiredBoolField(json, "canReply", c),
        canForward: try requiredBoolField(json, "canForward", c),
        canCopy: try requiredBoolField(json, "canCopy", c),
        canEdit: try requiredBoolField(json, "canEdit", c),
        canDelete: try requiredBoolField(json, "canDelete", c),
        canRecall: try requiredBoolField(json, "canRecall", c),
        canPin: try requiredBoolField(json, "canPin", c),
        canUnpin: try requiredBoolField(json, "canUnpin", c),
        canReact: try requiredBoolField(json, "canReact", c),
        canMultiSelect: try requiredBoolField(json, "canMultiSelect", c),
        canSave: try requiredBoolField(json, "canSave", c),
        canResend: try requiredBoolField(json, "canResend", c)
    )
}

func conversationVersionFromJson(_ value: [String: AnySendable]) throws -> ConversationVersion {
    try conversationVersionFromJson(plainMap(value))
}

func conversationVersionFromJson(_ json: [String: Any]) throws -> ConversationVersion {
    ConversationVersion(
        conversationId: try requiredStringField(json, "conversationId", "ConversationVersion"),
        version: try requiredUInt64Field(json, "version", "ConversationVersion")
    )
}

func syncConversationSummariesResponseFromJson(_ value: [String: AnySendable]) throws -> SyncConversationSummariesResponse {
    let json = plainMap(value)
    var changedConversations: [ConversationVersion] = []
    for item in try requiredListOfMaps(json["changedConversations"], "changedConversations", "SyncConversationSummariesResponse") {
        changedConversations.append(try conversationVersionFromJson(item))
    }
    return SyncConversationSummariesResponse(changedConversations: changedConversations)
}

func listConversationsResponseFromJson(_ value: [String: AnySendable]) throws -> ListConversationsResponse {
    let json = plainMap(value)
    var conversations: [Conversation] = []
    for item in try requiredListOfMaps(json["conversations"], "conversations", "ListConversationsResponse") {
        conversations.append(try conversationFromJson(item))
    }
    return ListConversationsResponse(conversations: conversations, freshness: try timelineFreshnessFromJson(json["freshness"]))
}

func listMessagesResponseFromJson(_ value: [String: AnySendable]) throws -> ListMessagesResponse {
    let json = plainMap(value)
    var messages: [Message] = []
    for item in try requiredListOfMaps(json["messages"], "messages", "ListMessagesResponse") {
        messages.append(try messageFromJson(item))
    }
    return ListMessagesResponse(messages: messages, freshness: try timelineFreshnessFromJson(json["freshness"]))
}

public func conversationFromJson(_ value: [String: AnySendable]) throws -> Conversation {
    try conversationFromJson(plainMap(value))
}

public func conversationFromJson(_ json: [String: Any]) throws -> Conversation {
    let rawConversationType = try stringValue(json["conversationType"]).trimmingCharacters(in: .whitespacesAndNewlines)
    guard let conversationType = ConversationType(rawValue: rawConversationType) else {
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "invalid conversation type: \(rawConversationType.isEmpty ? "<empty>" : rawConversationType)",
            operation: "wire.conversation.decode",
            details: ["field": "conversationType"]
        )
    }
    return Conversation(
        avatarLocalPath: json["avatarLocalPath"] as? String,
        avatarUrl: try requiredStringField(json, "avatarUrl", "Conversation"),
        badge: json["badge"] as? String,
        businessType: try requiredStringField(json, "businessType", "Conversation"),
        channelId: try requiredStringField(json, "channelId", "Conversation"),
        conversationId: try requiredStringField(json, "conversationId", "Conversation"),
        conversationType: conversationType,
        createdAt: try requiredUInt64Field(json, "createdAt", "Conversation"),
        description: json["description"] as? String,
        displayName: try requiredStringField(json, "displayName", "Conversation"),
        draft: json["draft"] as? String,
        ext: try requiredStringMap(json["ext"], "ext", "Conversation"),
        isArchived: try requiredBoolField(json, "isArchived", "Conversation"),
        isMentionOnly: json["isMentionOnly"] as? Bool,
        isMuted: try requiredBoolField(json, "isMuted", "Conversation"),
        isPinned: try requiredBoolField(json, "isPinned", "Conversation"),
        lastMessage: try messagePreviewFromJson(json["lastMessage"]),
        lastMessageAt: try optionalUInt64Value(json["lastMessageAt"]),
        lastMessageId: json["lastMessageId"] as? String,
        lastMessagePreview: json["lastMessagePreview"] as? String,
        lastReadSeq: try requiredUInt64Field(json, "lastReadSeq", "Conversation"),
        lastSender: displayNameFromJson(json["lastSender"]),
        lastSenderAvatarUrl: try requiredStringField(json, "lastSenderAvatarUrl", "Conversation"),
        lastSenderId: json["lastSenderId"] as? String,
        lastSenderNickname: try requiredStringField(json, "lastSenderNickname", "Conversation"),
        maxSeq: try requiredUInt64Field(json, "maxSeq", "Conversation"),
        memberPreview: try conversationParticipantList(json["memberPreview"], "memberPreview", "Conversation"),
        membersCount: UInt32(try requiredUInt64Field(json, "membersCount", "Conversation")),
        mentionCount: UInt32(try requiredUInt64Field(json, "mentionCount", "Conversation")),
        mentionMe: try requiredBoolField(json, "mentionMe", "Conversation"),
        notifyAll: (json["notifyAll"] as? Bool) ?? false,
        participantVersion: try requiredUInt64Field(json, "participantVersion", "Conversation"),
        participants: try conversationParticipantList(json["participants"], "participants", "Conversation"),
        peerReadSeq: try requiredUInt64Field(json, "peerReadSeq", "Conversation"),
        remark: json["remark"] as? String,
        role: json["role"] as? String,
        title: try requiredDisplayNameField(json, "title", "Conversation"),
        unreadCount: UInt32(try requiredUInt64Field(json, "unreadCount", "Conversation")),
        unreadState: try conversationUnreadStateFromJson(json["unreadState"]),
        updatedAt: try requiredUInt64Field(json, "updatedAt", "Conversation"),
        updatedAtTs: try optionalUInt64Value(json["updatedAtTs"]),
        version: try requiredUInt64Field(json, "version", "Conversation"),
        visibleAfterSeq: try requiredUInt64Field(json, "visibleAfterSeq", "Conversation")
    )
}

