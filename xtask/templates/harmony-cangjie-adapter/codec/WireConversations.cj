// A projected name: conversation `title` and `lastSender`, message `sender`, participant `name`. A value that is
// there never fails, by the rule the kits read names with: an unknown `entity` reads as `person`, an unknown `kind`, a
// `named` value without text or a value that is not an object reads as an unnamed person without an id tail, an
// unknown `source` is dropped. This decoder reads every field it does not find as that field's default, and an absent
// `title`, `sender` or `name` as an unnamed person without an id tail.
func unknownPersonName(): DisplayName {
    return DisplayName(
        kind: DisplayNameKind.Unnamed,
        text: None,
        source: None,
        names: None,
        total: None,
        entity: Some(NameEntity.Person),
        idTail: Some("")
    )
}

func jsonStringOrNone(object: CjJsonObject, key: String): ?String {
    match (object.get(key)) {
        case Some(value) =>
            try {
                return Some(value.asString().getValue())
            } catch (_) {
                return None
            }
        case None => return None
    }
}

func nameSourceFromWire(raw: String): ?NameSource {
    if (raw == "alias") { return Some(NameSource.Alias) }
    if (raw == "memberNickname") { return Some(NameSource.MemberNickname) }
    if (raw == "profile") { return Some(NameSource.Profile) }
    if (raw == "snapshot") { return Some(NameSource.Snapshot) }
    if (raw == "remark") { return Some(NameSource.Remark) }
    if (raw == "name") { return Some(NameSource.Name) }
    return None
}

func nameSourceWireValue(value: NameSource): String {
    return match (value) {
        case NameSource.Alias => "alias"
        case NameSource.MemberNickname => "memberNickname"
        case NameSource.Profile => "profile"
        case NameSource.Snapshot => "snapshot"
        case NameSource.Remark => "remark"
        case NameSource.Name => "name"
    }
}

func nameEntityFromWire(raw: String): NameEntity {
    if (raw == "group") { return NameEntity.Group }
    if (raw == "system") { return NameEntity.System }
    if (raw == "ai") { return NameEntity.Ai }
    if (raw == "customer") { return NameEntity.Customer }
    if (raw == "channel") { return NameEntity.Channel }
    if (raw == "broadcast") { return NameEntity.Broadcast }
    if (raw == "temp") { return NameEntity.Temp }
    return NameEntity.Person
}

func nameEntityWireValue(value: NameEntity): String {
    return match (value) {
        case NameEntity.Person => "person"
        case NameEntity.Group => "group"
        case NameEntity.System => "system"
        case NameEntity.Ai => "ai"
        case NameEntity.Customer => "customer"
        case NameEntity.Channel => "channel"
        case NameEntity.Broadcast => "broadcast"
        case NameEntity.Temp => "temp"
    }
}

func displayNameKindWireValue(value: DisplayNameKind): String {
    return match (value) {
        case DisplayNameKind.Named => "named"
        case DisplayNameKind.Members => "members"
        case DisplayNameKind.Unnamed => "unnamed"
    }
}

func displayNameTotalFromValue(value: CjJsonValue): UInt32 {
    try {
        let total = value.asInt().getValue()
        if (total < 0) {
            return 0
        }
        if (total > 4294967295) {
            return UInt32(4294967295)
        }
        return UInt32(total)
    } catch (_) {
        return 0
    }
}

func jsonObjectOrNone(value: CjJsonValue): ?CjJsonObject {
    try {
        return Some(value.asObject())
    } catch (_) {
        return None
    }
}

public func displayNameFromValue(value: CjJsonValue): DisplayName {
    let object = match (jsonObjectOrNone(value)) {
        case Some(found) => found
        case None => return unknownPersonName()
    }
    let kind = match (jsonStringOrNone(object, "kind")) {
        case Some(found) => found
        case None => ""
    }
    if (kind == "named") {
        return match (jsonStringOrNone(object, "text")) {
            case Some(text) =>
                let source: ?NameSource = match (jsonStringOrNone(object, "source")) {
                    case Some(raw) => nameSourceFromWire(raw)
                    case None => None
                }
                DisplayName(
                    kind: DisplayNameKind.Named,
                    text: Some(text),
                    source: source,
                    names: None,
                    total: None,
                    entity: None,
                    idTail: None
                )
            case None => unknownPersonName()
        }
    }
    if (kind == "members") {
        let names = match (object.get("names")) {
            case Some(found) => found.toJsonString()
            case None => "[]"
        }
        let total: UInt32 = match (object.get("total")) {
            case Some(found) => displayNameTotalFromValue(found)
            case None => 0
        }
        return DisplayName(
            kind: DisplayNameKind.Members,
            text: None,
            source: None,
            names: Some(names),
            total: Some(total),
            entity: None,
            idTail: None
        )
    }
    if (kind == "unnamed") {
        let entity = match (jsonStringOrNone(object, "entity")) {
            case Some(raw) => nameEntityFromWire(raw)
            case None => NameEntity.Person
        }
        let idTail = match (jsonStringOrNone(object, "idTail")) {
            case Some(found) => found
            case None => ""
        }
        return DisplayName(
            kind: DisplayNameKind.Unnamed,
            text: None,
            source: None,
            names: None,
            total: None,
            entity: Some(entity),
            idTail: Some(idTail)
        )
    }
    return unknownPersonName()
}

public func displayNameField(object: CjJsonObject, key: String): DisplayName {
    return match (object.get(key)) {
        case Some(value) => displayNameFromValue(value)
        case None => unknownPersonName()
    }
}

public func optionalDisplayNameField(object: CjJsonObject, key: String): ?DisplayName {
    return match (object.get(key)) {
        case Some(value) => Some(displayNameFromValue(value))
        case None => None
    }
}

public func displayNameToJson(request: DisplayName): String {
    let json = CjJsonObject()
    jsonPutString(json, "kind", displayNameKindWireValue(request.kind))
    match (request.text) {
        case Some(value) => jsonPutString(json, "text", value)
        case None => ()
    }
    match (request.source) {
        case Some(value) => jsonPutString(json, "source", nameSourceWireValue(value))
        case None => ()
    }
    match (request.names) {
        case Some(value) => jsonPutRaw(json, "names", value)
        case None => ()
    }
    match (request.total) {
        case Some(value) => jsonPutInt(json, "total", Int64(value))
        case None => ()
    }
    match (request.entity) {
        case Some(value) => jsonPutString(json, "entity", nameEntityWireValue(value))
        case None => ()
    }
    match (request.idTail) {
        case Some(value) => jsonPutString(json, "idTail", value)
        case None => ()
    }
    return json.toJsonString()
}

public func conversationParticipantToJson(request: ConversationParticipant): String {
    let json = CjJsonObject()
    jsonPutString(json, "userId", request.userId)
    jsonPutRaw(json, "roles", request.roles)
    jsonPutBool(json, "muted", request.muted)
    jsonPutBool(json, "pinned", request.pinned)
    jsonPutRaw(json, "attributes", request.attributes)
    jsonPutInt(json, "joinedAt", Int64(request.joinedAt))
    jsonPutString(json, "nickname", request.nickname)
    jsonPutRaw(json, "name", displayNameToJson(request.name))
    return json.toJsonString()
}

public func conversationParticipantFromJson(raw: String): ConversationParticipant {
    return conversationParticipantFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func conversationParticipantFromObject(object: CjJsonObject): ConversationParticipant {
    let userId = jsonStringField(object, "userId", "")
    let roles = jsonRawField(object, "roles", "[]")
    let muted = jsonBoolField(object, "muted", false)
    let pinned = jsonBoolField(object, "pinned", false)
    let attributes = jsonRawField(object, "attributes", "{}")
    let joinedAt = UInt64(jsonIntField(object, "joinedAt", 0))
    let nickname = jsonStringField(object, "nickname", "")
    let name = displayNameField(object, "name")
    return ConversationParticipant(
        userId: userId,
        roles: roles,
        muted: muted,
        pinned: pinned,
        attributes: attributes,
        joinedAt: joinedAt,
        nickname: nickname,
        name: name
    )
}

public func messagePreviewToJson(request: MessagePreview): String {
    let json = CjJsonObject()
    jsonPutString(json, "messageId", request.messageId)
    jsonPutString(json, "senderId", request.senderId)
    jsonPutInt(json, "type", Int64(request.type))
    jsonPutString(json, "text", request.text)
    jsonPutInt(json, "time", Int64(request.time))
    return json.toJsonString()
}

public func messagePreviewFromJson(raw: String): MessagePreview {
    return messagePreviewFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func messagePreviewFromObject(object: CjJsonObject): MessagePreview {
    let messageId = jsonStringField(object, "messageId", "")
    let senderId = jsonStringField(object, "senderId", "")
    let type = Int32(jsonIntField(object, "type", 0))
    let text = jsonStringField(object, "text", "")
    let time = UInt64(jsonIntField(object, "time", 0))
    return MessagePreview(
        messageId: messageId,
        senderId: senderId,
        type: type,
        text: text,
        time: time
    )
}

public func conversationToJson(request: Conversation): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    jsonPutString(json, "conversationType", conversationTypeWireValue(request.conversationType))
    jsonPutString(json, "businessType", request.businessType)
    jsonPutString(json, "channelId", request.channelId)
    jsonPutInt(json, "membersCount", Int64(request.membersCount))
    jsonPutString(json, "displayName", request.displayName)
    jsonPutRaw(json, "title", displayNameToJson(request.title))
    jsonPutString(json, "avatarUrl", request.avatarUrl)
    match (request.remark) {
        case Some(value) => jsonPutString(json, "remark", value)
        case None => ()
    }
    match (request.description) {
        case Some(value) => jsonPutString(json, "description", value)
        case None => ()
    }
    match (request.lastMessageId) {
        case Some(value) => jsonPutString(json, "lastMessageId", value)
        case None => ()
    }
    match (request.lastSenderId) {
        case Some(value) => jsonPutString(json, "lastSenderId", value)
        case None => ()
    }
    match (request.lastMessageAt) {
        case Some(value) => jsonPutInt(json, "lastMessageAt", Int64(value))
        case None => ()
    }
    match (request.lastMessagePreview) {
        case Some(value) => jsonPutString(json, "lastMessagePreview", value)
        case None => ()
    }
    match (request.lastMessage) {
        case Some(value) => jsonPutRaw(json, "lastMessage", messagePreviewToJson(value))
        case None => ()
    }
    jsonPutString(json, "lastSenderNickname", request.lastSenderNickname)
    match (request.lastSender) {
        case Some(value) => jsonPutRaw(json, "lastSender", displayNameToJson(value))
        case None => ()
    }
    jsonPutString(json, "lastSenderAvatarUrl", request.lastSenderAvatarUrl)
    jsonPutInt(json, "unreadCount", Int64(request.unreadCount))
    jsonPutInt(json, "lastReadSeq", Int64(request.lastReadSeq))
    jsonPutInt(json, "peerReadSeq", Int64(request.peerReadSeq))
    jsonPutInt(json, "maxSeq", Int64(request.maxSeq))
    jsonPutInt(json, "visibleAfterSeq", Int64(request.visibleAfterSeq))
    jsonPutBool(json, "isPinned", request.isPinned)
    jsonPutBool(json, "isMuted", request.isMuted)
    jsonPutBool(json, "isArchived", request.isArchived)
    jsonPutInt(json, "version", Int64(request.version))
    jsonPutInt(json, "updatedAt", Int64(request.updatedAt))
    jsonPutInt(json, "createdAt", Int64(request.createdAt))
    match (request.updatedAtTs) {
        case Some(value) => jsonPutInt(json, "updatedAtTs", Int64(value))
        case None => ()
    }
    jsonPutRaw(json, "ext", request.ext)
    jsonPutInt(json, "participantVersion", Int64(request.participantVersion))
    jsonPutRaw(json, "memberPreview", request.memberPreview)
    match (request.draft) {
        case Some(value) => jsonPutString(json, "draft", value)
        case None => ()
    }
    jsonPutInt(json, "mentionCount", Int64(request.mentionCount))
    jsonPutBool(json, "mentionMe", request.mentionMe)
    match (request.badge) {
        case Some(value) => jsonPutString(json, "badge", value)
        case None => ()
    }
    match (request.role) {
        case Some(value) => jsonPutString(json, "role", value)
        case None => ()
    }
    jsonPutRaw(json, "participants", request.participants)
    return json.toJsonString()
}

public func conversationFromJson(raw: String): Conversation {
    return conversationFromObject(jsonObjectFromRaw(raw))
}

public func conversationFromObject(object: CjJsonObject): Conversation {
    let unread = jsonObjectFromRaw(jsonRawField(object, "unreadState", "null"))
    let unreadState = ConversationUnreadState(
        unreadCount: UInt32(jsonIntField(unread, "unreadCount", 0)),
        mentionCount: UInt32(jsonIntField(unread, "mentionCount", 0)),
        mentionMe: jsonBoolField(unread, "mentionMe", false),
        lastReadSeq: UInt64(jsonIntField(unread, "lastReadSeq", 0)),
        maxSeq: UInt64(jsonIntField(unread, "maxSeq", 0)),
        hasUnread: jsonBoolField(unread, "hasUnread", false),
        needsAttention: jsonBoolField(unread, "needsAttention", false)
    )
    let conversationId = jsonStringField(object, "conversationId", "")
    let conversationType = jsonConversationTypeField(object, "conversationType", ConversationType.Unspecified)
    let businessType = jsonStringField(object, "businessType", "")
    let channelId = jsonStringField(object, "channelId", "")
    let membersCount = UInt32(jsonIntField(object, "membersCount", 0))
    let displayName = jsonStringField(object, "displayName", "")
    let title = displayNameField(object, "title")
    let avatarUrl = jsonStringField(object, "avatarUrl", "")
    let remark: ?String = jsonOptionalStringField(object, "remark")
    let description: ?String = jsonOptionalStringField(object, "description")
    let lastMessageId: ?String = jsonOptionalStringField(object, "lastMessageId")
    let lastSenderId: ?String = jsonOptionalStringField(object, "lastSenderId")
    let lastMessageAt: ?UInt64 = jsonOptionalUInt64Field(object, "lastMessageAt")
    let lastMessagePreview: ?String = jsonOptionalStringField(object, "lastMessagePreview")
    let lastMessage: ?MessagePreview = match (object.get("lastMessage")) {
            case Some(value) => Some(messagePreviewFromObject(value.asObject()))
            case None => None
        }
    let lastSenderNickname = jsonStringField(object, "lastSenderNickname", "")
    let lastSender: ?DisplayName = optionalDisplayNameField(object, "lastSender")
    let lastSenderAvatarUrl = jsonStringField(object, "lastSenderAvatarUrl", "")
    let unreadCount = UInt32(jsonIntField(object, "unreadCount", 0))
    let lastReadSeq = UInt64(jsonIntField(object, "lastReadSeq", 0))
    let peerReadSeq = UInt64(jsonIntField(object, "peerReadSeq", 0))
    let maxSeq = UInt64(jsonIntField(object, "maxSeq", 0))
    let visibleAfterSeq = UInt64(jsonIntField(object, "visibleAfterSeq", 0))
    let isPinned = jsonBoolField(object, "isPinned", false)
    let isMuted = jsonBoolField(object, "isMuted", false)
    let isMentionOnly: ?Bool = if (jsonRawField(object, "isMentionOnly", "null") == "null") {
        None
    } else {
        jsonOptionalBoolField(object, "isMentionOnly")
    }
    let isArchived = jsonBoolField(object, "isArchived", false)
    let version = UInt64(jsonIntField(object, "version", 0))
    let updatedAt = UInt64(jsonIntField(object, "updatedAt", 0))
    let createdAt = UInt64(jsonIntField(object, "createdAt", 0))
    let updatedAtTs: ?UInt64 = jsonOptionalUInt64Field(object, "updatedAtTs")
    let ext = jsonRawField(object, "ext", "{}")
    let participantVersion = UInt64(jsonIntField(object, "participantVersion", 0))
    let memberPreview = jsonRawField(object, "memberPreview", "[]")
    let draft: ?String = jsonOptionalStringField(object, "draft")
    let mentionCount = UInt32(jsonIntField(object, "mentionCount", 0))
    let mentionMe = jsonBoolField(object, "mentionMe", false)
    let badge: ?String = jsonOptionalStringField(object, "badge")
    let role: ?String = jsonOptionalStringField(object, "role")
    let participants = jsonRawField(object, "participants", "[]")
    return Conversation(
        conversationId: conversationId,
        conversationType: conversationType,
        businessType: businessType,
        channelId: channelId,
        membersCount: membersCount,
        displayName: displayName,
        title: title,
        avatarUrl: avatarUrl,
        remark: remark,
        description: description,
        lastMessageId: lastMessageId,
        lastSenderId: lastSenderId,
        lastMessageAt: lastMessageAt,
        lastMessagePreview: lastMessagePreview,
        lastMessage: lastMessage,
        lastSenderNickname: lastSenderNickname,
        lastSender: lastSender,
        lastSenderAvatarUrl: lastSenderAvatarUrl,
        unreadCount: unreadCount,
        unreadState: unreadState,
        lastReadSeq: lastReadSeq,
        peerReadSeq: peerReadSeq,
        maxSeq: maxSeq,
        visibleAfterSeq: visibleAfterSeq,
        isPinned: isPinned,
        isMuted: isMuted,
        isMentionOnly: isMentionOnly,
        notifyAll: jsonBoolField(object, "notifyAll", false),
        isArchived: isArchived,
        version: version,
        updatedAt: updatedAt,
        createdAt: createdAt,
        updatedAtTs: updatedAtTs,
        ext: ext,
        participantVersion: participantVersion,
        memberPreview: memberPreview,
        draft: draft,
        mentionCount: mentionCount,
        mentionMe: mentionMe,
        badge: badge,
        role: role,
        participants: participants
    )
}

public func conversationListQueryToJson(request: ConversationListQuery): String {
    let json = CjJsonObject()
    match (request.keyword) {
        case Some(value) => jsonPutString(json, "keyword", value)
        case None => ()
    }
    jsonPutBool(json, "includeArchived", request.includeArchived)
    jsonPutBool(json, "unreadOnly", request.unreadOnly)
    jsonPutBool(json, "mentionMeOnly", request.mentionMeOnly)
    jsonPutBool(json, "pinnedOnly", request.pinnedOnly)
    match (request.mutedOnly) {
        case Some(value) => jsonPutBool(json, "mutedOnly", value)
        case None => ()
    }
    jsonPutBool(json, "hasDraftOnly", request.hasDraftOnly)
    jsonPutBool(json, "hasMarkedMessages", request.hasMarkedMessages)
    jsonPutRaw(json, "conversationTypes", request.conversationTypes)
    match (request.cursor) {
        case Some(value) => jsonPutString(json, "cursor", value)
        case None => ()
    }
    match (request.limit) {
        case Some(value) => jsonPutInt(json, "limit", Int64(value))
        case None => ()
    }
    return json.toJsonString()
}

public func conversationListQueryFromJson(raw: String): ConversationListQuery {
    return conversationListQueryFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func conversationListQueryFromObject(object: CjJsonObject): ConversationListQuery {
    let keyword: ?String = jsonOptionalStringField(object, "keyword")
    let includeArchived = jsonBoolField(object, "includeArchived", false)
    let unreadOnly = jsonBoolField(object, "unreadOnly", false)
    let mentionMeOnly = jsonBoolField(object, "mentionMeOnly", false)
    let pinnedOnly = jsonBoolField(object, "pinnedOnly", false)
    let mutedOnly: ?Bool = jsonOptionalBoolField(object, "mutedOnly")
    let hasDraftOnly = jsonBoolField(object, "hasDraftOnly", false)
    let hasMarkedMessages = jsonBoolField(object, "hasMarkedMessages", false)
    let conversationTypes = jsonRawField(object, "conversationTypes", "[]")
    let cursor: ?String = jsonOptionalStringField(object, "cursor")
    let limit: ?UInt32 = jsonOptionalUInt32Field(object, "limit")
    return ConversationListQuery(
        keyword: keyword,
        includeArchived: includeArchived,
        unreadOnly: unreadOnly,
        mentionMeOnly: mentionMeOnly,
        pinnedOnly: pinnedOnly,
        mutedOnly: mutedOnly,
        hasDraftOnly: hasDraftOnly,
        hasMarkedMessages: hasMarkedMessages,
        conversationTypes: conversationTypes,
        cursor: cursor,
        limit: limit
    )
}

public func listConversationsResponseToJson(request: ListConversationsResponse): String {
    let json = CjJsonObject()
    jsonPutRaw(json, "conversations", request.conversations)
    jsonPutRaw(json, "freshness", timelineFreshnessToJson(request.freshness))
    return json.toJsonString()
}

public func listConversationsResponseFromJson(raw: String): ListConversationsResponse {
    return listConversationsResponseFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func listConversationsResponseFromObject(object: CjJsonObject): ListConversationsResponse {
    let conversations = jsonRawField(object, "conversations", "[]")
    return ListConversationsResponse(
        conversations: conversations,
        freshness: timelineFreshnessFromObject(object)
    )
}

public func bootstrapHomeTimelineRequestToJson(request: BootstrapHomeTimelineRequest): String {
    let json = CjJsonObject()
    jsonPutInt(json, "conversationLimit", Int64(request.conversationLimit))
    return json.toJsonString()
}

public func bootstrapHomeTimelineRequestFromJson(raw: String): BootstrapHomeTimelineRequest {
    return bootstrapHomeTimelineRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func bootstrapHomeTimelineRequestFromObject(object: CjJsonObject): BootstrapHomeTimelineRequest {
    let conversationLimit = UInt32(jsonIntField(object, "conversationLimit", 0))
    return BootstrapHomeTimelineRequest(
        conversationLimit: conversationLimit
    )
}

public func openConversationTimelineRequestToJson(request: OpenConversationTimelineRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    jsonPutInt(json, "messageLimit", Int64(request.messageLimit))
    return json.toJsonString()
}

public func openConversationTimelineRequestFromJson(raw: String): OpenConversationTimelineRequest {
    return openConversationTimelineRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func openConversationTimelineRequestFromObject(object: CjJsonObject): OpenConversationTimelineRequest {
    let conversationId = jsonStringField(object, "conversationId", "")
    let messageLimit = UInt32(jsonIntField(object, "messageLimit", 0))
    return OpenConversationTimelineRequest(
        conversationId: conversationId,
        messageLimit: messageLimit
    )
}

func timelineFreshnessToJson(request: TimelineFreshness): String {
    let json = CjJsonObject()
    jsonPutBool(json, "firstSyncComplete", request.firstSyncComplete)
    match (request.lastSyncedAt) {
        case Some(value) => jsonPutInt(json, "lastSyncedAt", Int64(value))
        case None => ()
    }
    match (request.localVersion) {
        case Some(value) => jsonPutInt(json, "localVersion", Int64(value))
        case None => ()
    }
    return json.toJsonString()
}

func timelineFreshnessFromObject(object: CjJsonObject): TimelineFreshness {
    let freshness = jsonObjectFromRaw(jsonRawField(object, "freshness", "{}"))
    return TimelineFreshness(
        firstSyncComplete: jsonBoolField(freshness, "firstSyncComplete", false),
        lastSyncedAt: jsonOptionalUInt64Field(freshness, "lastSyncedAt"),
        localVersion: jsonOptionalUInt64Field(freshness, "localVersion")
    )
}

public func homeTimelineSnapshotToJson(request: HomeTimelineSnapshot): String {
    let json = CjJsonObject()
    jsonPutRaw(json, "conversations", request.conversations)
    jsonPutRaw(json, "freshness", timelineFreshnessToJson(request.freshness))
    jsonPutInt(json, "totalUnread", Int64(request.totalUnread))
    jsonPutString(json, "syncState", timelineSyncStateWireValue(request.syncState))
    return json.toJsonString()
}

public func homeTimelineSnapshotFromJson(raw: String): HomeTimelineSnapshot {
    return homeTimelineSnapshotFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func homeTimelineSnapshotFromObject(object: CjJsonObject): HomeTimelineSnapshot {
    let conversations = jsonRawField(object, "conversations", "[]")
    let totalUnread = UInt64(jsonIntField(object, "totalUnread", 0))
    let syncState = jsonTimelineSyncStateField(object, "syncState", TimelineSyncState.LocalReady)
    return HomeTimelineSnapshot(
        conversations: conversations,
        freshness: timelineFreshnessFromObject(object),
        totalUnread: totalUnread,
        syncState: syncState
    )
}

public func conversationTimelineSnapshotToJson(request: ConversationTimelineSnapshot): String {
    let json = CjJsonObject()
    match (request.conversation) {
        case Some(value) => jsonPutRaw(json, "conversation", conversationToJson(value))
        case None => ()
    }
    jsonPutRaw(json, "messages", request.messages)
    jsonPutRaw(json, "freshness", timelineFreshnessToJson(request.freshness))
    jsonPutBool(json, "hasMore", request.hasMore)
    return json.toJsonString()
}

public func conversationTimelineSnapshotFromJson(raw: String): ConversationTimelineSnapshot {
    return conversationTimelineSnapshotFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func conversationTimelineSnapshotFromObject(object: CjJsonObject): ConversationTimelineSnapshot {
    let conversation: ?Conversation = match (object.get("conversation")) {
            case Some(value) => Some(conversationFromObject(value.asObject()))
            case None => None
        }
    let messages = jsonRawField(object, "messages", "[]")
    let hasMore = jsonBoolField(object, "hasMore", false)
    return ConversationTimelineSnapshot(
        conversation: conversation,
        freshness: timelineFreshnessFromObject(object),
        messages: messages,
        hasMore: hasMore
    )
}

public func conversationVersionToJson(request: ConversationVersion): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    jsonPutInt(json, "version", Int64(request.version))
    return json.toJsonString()
}

public func conversationVersionFromJson(raw: String): ConversationVersion {
    return conversationVersionFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func conversationVersionFromObject(object: CjJsonObject): ConversationVersion {
    let conversationId = jsonStringField(object, "conversationId", "")
    let version = UInt64(jsonIntField(object, "version", 0))
    return ConversationVersion(
        conversationId: conversationId,
        version: version
    )
}

public func syncConversationSummariesRequestToJson(request: SyncConversationSummariesRequest): String {
    let json = CjJsonObject()
    jsonPutRaw(json, "knownVersions", request.knownVersions)
    return json.toJsonString()
}

public func syncConversationSummariesRequestFromJson(raw: String): SyncConversationSummariesRequest {
    return syncConversationSummariesRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func syncConversationSummariesRequestFromObject(object: CjJsonObject): SyncConversationSummariesRequest {
    let knownVersions = jsonRawField(object, "knownVersions", "[]")
    return SyncConversationSummariesRequest(
        knownVersions: knownVersions
    )
}

public func syncConversationSummariesResponseToJson(request: SyncConversationSummariesResponse): String {
    let json = CjJsonObject()
    jsonPutRaw(json, "changedConversations", request.changedConversations)
    return json.toJsonString()
}

public func syncConversationSummariesResponseFromJson(raw: String): SyncConversationSummariesResponse {
    return syncConversationSummariesResponseFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func syncConversationSummariesResponseFromObject(object: CjJsonObject): SyncConversationSummariesResponse {
    let changedConversations = jsonRawField(object, "changedConversations", "[]")
    return SyncConversationSummariesResponse(
        changedConversations: changedConversations
    )
}

public func reactionEntryToJson(request: ReactionEntry): String {
    let json = CjJsonObject()
    jsonPutString(json, "emoji", request.emoji)
    jsonPutRaw(json, "userIds", request.userIds)
    jsonPutInt(json, "count", Int64(request.count))
    return json.toJsonString()
}

public func reactionEntryFromJson(raw: String): ReactionEntry {
    return reactionEntryFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func reactionEntryFromObject(object: CjJsonObject): ReactionEntry {
    let emoji = jsonStringField(object, "emoji", "")
    let userIds = jsonRawField(object, "userIds", "[]")
    let count = UInt32(jsonIntField(object, "count", 0))
    return ReactionEntry(
        emoji: emoji,
        userIds: userIds,
        count: count
    )
}

public func messageLocalStateToJson(request: MessageLocalState): String {
    let json = CjJsonObject()
    jsonPutBool(json, "sending", request.sending)
    jsonPutBool(json, "failed", request.failed)
    jsonPutBool(json, "isLocal", request.isLocal)
    jsonPutBool(json, "sendOriginal", request.sendOriginal)
    jsonPutInt(json, "sortTs", Int64(request.sortTs))
    jsonPutInt(json, "uploadProgress", Int64(request.uploadProgress))
    jsonPutBool(json, "uploading", request.uploading)
    return json.toJsonString()
}

public func messageLocalStateFromJson(raw: String): MessageLocalState {
    return messageLocalStateFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

// The core's receipt projection; None when absent or malformed (an older core).
public func messageReceiptViewFromValue(value: CjJsonValue): ?MessageReceiptView {
    try {
        let object = value.asObject()
        let raw = jsonStringField(object, "status", "")
        var status: ?MessageReceiptStatus = None
        if (raw == "pending") { status = Some(MessageReceiptStatus.Pending) }
        if (raw == "sending") { status = Some(MessageReceiptStatus.Sending) }
        if (raw == "sent") { status = Some(MessageReceiptStatus.Sent) }
        if (raw == "read") { status = Some(MessageReceiptStatus.Read) }
        if (raw == "failed") { status = Some(MessageReceiptStatus.Failed) }
        let readSummary: ?MessageReadSummary = match (object.get("readSummary")) {
            case Some(summary) => messageReadSummaryFromValue(summary)
            case None => None
        }
        return match (status) {
            case Some(found) => Some(MessageReceiptView(status: found, readSummary: readSummary))
            case None => None
        }
    } catch (_) {
        return None
    }
}

func messageReadSummaryFromValue(value: CjJsonValue): ?MessageReadSummary {
    try {
        let object = value.asObject()
        let readCount = jsonIntField(object, "readCount", -1)
        let unreadCount = jsonIntField(object, "unreadCount", -1)
        let total = jsonIntField(object, "total", -1)
        if (readCount < 0 || unreadCount < 0 || total <= 0 || total > 4294967295
            || readCount > total || unreadCount > total) {
            return None
        }
        return Some(MessageReadSummary(
            readCount: UInt32(readCount),
            unreadCount: UInt32(unreadCount),
            total: UInt32(total)
        ))
    } catch (_) {
        return None
    }
}

public func messageLocalStateFromObject(object: CjJsonObject): MessageLocalState {
    let sending = jsonBoolField(object, "sending", false)
    let failed = jsonBoolField(object, "failed", false)
    let isLocal = jsonBoolField(object, "isLocal", false)
    let sortTs = UInt64(jsonIntField(object, "sortTs", 0))
    return MessageLocalState(
        sending: sending,
        failed: failed,
        isLocal: isLocal,
        sendOriginal: jsonBoolField(object, "sendOriginal", false),
        sortTs: sortTs,
        uploadProgress: UInt32(jsonIntField(object, "uploadProgress", 0)),
        uploading: jsonBoolField(object, "uploading", false)
    )
}
