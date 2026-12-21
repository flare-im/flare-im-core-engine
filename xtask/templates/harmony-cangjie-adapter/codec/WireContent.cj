public func messageContentToJson(request: MessageContent): String {
    let json = CjJsonObject()
    jsonPutString(json, "contentType", messageContentTypeWireValue(request.contentType))
    jsonPutRaw(json, "data", request.data)
    return json.toJsonString()
}

public func messageContentFromJson(raw: String): MessageContent {
    return messageContentFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func messageContentFromObject(object: CjJsonObject): MessageContent {
    let contentType = jsonMessageContentTypeField(object, "contentType", MessageContentType.Custom)
    let data = jsonRawField(object, "data", "{}")
    return MessageContent(
        contentType: contentType,
        data: data
    )
}

public func messageToJson(request: Message): String {
    let json = CjJsonObject()
    jsonPutString(json, "serverId", request.serverId)
    jsonPutString(json, "clientMsgId", request.clientMsgId)
    jsonPutString(json, "conversationId", request.conversationId)
    jsonPutInt(json, "conversationType", Int64(request.conversationType))
    jsonPutString(json, "channelId", request.channelId)
    jsonPutString(json, "senderId", request.senderId)
    jsonPutInt(json, "source", Int64(request.source))
    jsonPutInt(json, "conversationSeq", Int64(request.conversationSeq))
    jsonPutInt(json, "createdAt", Int64(request.createdAt))
    jsonPutInt(json, "clientCreatedAt", Int64(request.clientCreatedAt))
    jsonPutInt(json, "messageType", Int64(request.messageType))
    match (request.content) {
        case Some(value) => jsonPutRaw(json, "content", messageContentToJson(value))
        case None => ()
    }
    jsonPutString(json, "senderName", request.senderName)
    jsonPutString(json, "senderAvatar", request.senderAvatar)
    match (request.senderAvatarLocalPath) {
        case Some(value) => jsonPutString(json, "senderAvatarLocalPath", value)
        case None => ()
    }
    jsonPutString(json, "senderDisplayName", request.senderDisplayName)
    match (request.replyTo) {
        case Some(value) => jsonPutString(json, "replyTo", value)
        case None => ()
    }
    match (request.quotePreview) {
        case Some(value) => jsonPutString(json, "quotePreview", value)
        case None => ()
    }
    match (request.threadId) {
        case Some(value) => jsonPutString(json, "threadId", value)
        case None => ()
    }
    jsonPutInt(json, "status", Int64(request.status))
    jsonPutBool(json, "isRead", request.isRead)
    jsonPutBool(json, "isRecalled", request.isRecalled)
    jsonPutBool(json, "isEdited", request.isEdited)
    jsonPutRaw(json, "mentionUsers", request.mentionUsers)
    jsonPutBool(json, "mentionAll", request.mentionAll)
    jsonPutRaw(json, "attributes", request.attributes)
    jsonPutRaw(json, "extensions", request.extensions)
    jsonPutRaw(json, "reactions", request.reactions)
    jsonPutString(json, "textPreview", request.textPreview)
    jsonPutInt(json, "version", Int64(request.version))
    jsonPutInt(json, "updatedAt", Int64(request.updatedAt))
    match (request.localState) {
        case Some(value) => jsonPutRaw(json, "localState", messageLocalStateToJson(value))
        case None => ()
    }
    jsonPutString(json, "timelineKey", request.timelineKey)
    jsonPutInt(json, "timelineSortTs", Int64(request.timelineSortTs))
    return json.toJsonString()
}

public func messageFromJson(raw: String): Message {
    return messageFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func messageFromObject(object: CjJsonObject): Message {
    let serverId = jsonStringField(object, "serverId", "")
    let clientMsgId = jsonStringField(object, "clientMsgId", "")
    let conversationId = jsonStringField(object, "conversationId", "")
    let conversationType = Int32(jsonIntField(object, "conversationType", 0))
    let channelId = jsonStringField(object, "channelId", "")
    let senderId = jsonStringField(object, "senderId", "")
    let source = Int32(jsonIntField(object, "source", 0))
    let conversationSeq = UInt64(jsonIntField(object, "conversationSeq", 0))
    let createdAt = UInt64(jsonIntField(object, "createdAt", 0))
    let clientCreatedAt = UInt64(jsonIntField(object, "clientCreatedAt", 0))
    let messageType = Int32(jsonIntField(object, "messageType", 0))
    let content: ?MessageContent = match (object.get("content")) {
            case Some(value) => Some(messageContentFromObject(value.asObject()))
            case None => None
        }
    let senderName = jsonStringField(object, "senderName", "")
    let senderAvatar = jsonStringField(object, "senderAvatar", "")
    let senderAvatarLocalPath: ?String = jsonOptionalStringField(object, "senderAvatarLocalPath")
    let senderDisplayName = jsonStringField(object, "senderDisplayName", "")
    let sender = displayNameField(object, "sender")
    let replyTo: ?String = jsonOptionalStringField(object, "replyTo")
    let quotePreview: ?String = jsonOptionalStringField(object, "quotePreview")
    let threadId: ?String = jsonOptionalStringField(object, "threadId")
    let status = Int32(jsonIntField(object, "status", 0))
    let isRead = jsonBoolField(object, "isRead", false)
    let isRecalled = jsonBoolField(object, "isRecalled", false)
    let isEdited = jsonBoolField(object, "isEdited", false)
    let mentionUsers = jsonRawField(object, "mentionUsers", "[]")
    let mentionAll = jsonBoolField(object, "mentionAll", false)
    let attributes = jsonRawField(object, "attributes", "{}")
    let extensions = jsonRawField(object, "extensions", "{}")
    let reactions = jsonRawField(object, "reactions", "[]")
    let textPreview = jsonStringField(object, "textPreview", "")
    let version = UInt64(jsonIntField(object, "version", 0))
    let updatedAt = UInt64(jsonIntField(object, "updatedAt", 0))
    let localState: ?MessageLocalState = match (object.get("localState")) {
            case Some(value) => Some(messageLocalStateFromObject(value.asObject()))
            case None => None
        }
    let timelineKey = jsonStringField(object, "timelineKey", "")
    let timelineSortTs = UInt64(jsonIntField(object, "timelineSortTs", 0))
    let receipt: ?MessageReceiptView = match (object.get("receipt")) {
            case Some(value) => messageReceiptViewFromValue(value)
            case None => None
        }
    let bodyLinks: ?String = match (object.get("bodyLinks")) {
        case Some(_) => Some(jsonRawField(object, "bodyLinks", "[]"))
        case None => None
    }
    return Message(
        serverId: serverId,
        clientMsgId: clientMsgId,
        conversationId: conversationId,
        conversationType: conversationType,
        channelId: channelId,
        senderId: senderId,
        source: source,
        conversationSeq: conversationSeq,
        createdAt: createdAt,
        clientCreatedAt: clientCreatedAt,
        messageType: messageType,
        bodyLinks: bodyLinks,
        content: content,
        senderName: senderName,
        senderAvatar: senderAvatar,
        senderAvatarLocalPath: senderAvatarLocalPath,
        senderDisplayName: senderDisplayName,
        sender: sender,
        replyTo: replyTo,
        quotePreview: quotePreview,
        threadId: threadId,
        status: status,
        isRead: isRead,
        isRecalled: isRecalled,
        isEdited: isEdited,
        mentionUsers: mentionUsers,
        mentionAll: mentionAll,
        attributes: attributes,
        extensions: extensions,
        reactions: reactions,
        textPreview: textPreview,
        version: version,
        updatedAt: updatedAt,
        localState: localState,
        timelineKey: timelineKey,
        timelineSortTs: timelineSortTs,
        receipt: receipt
    )
}

public func createTextMessageRequestToJson(request: CreateTextMessageRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    jsonPutString(json, "text", request.text)
    return json.toJsonString()
}

public func createTextMessageRequestFromJson(raw: String): CreateTextMessageRequest {
    return createTextMessageRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func createTextMessageRequestFromObject(object: CjJsonObject): CreateTextMessageRequest {
    let conversationId = jsonStringField(object, "conversationId", "")
    let text = jsonStringField(object, "text", "")
    return CreateTextMessageRequest(
        conversationId: conversationId,
        text: text
    )
}

public func sendMessageRequestToJson(request: SendMessageRequest): String {
    let json = CjJsonObject()
    jsonPutRaw(json, "message", messageToJson(request.message))
    match (request.expectedUserId) {
        case Some(value) => jsonPutString(json, "expectedUserId", value)
        case None => ()
    }
    return json.toJsonString()
}

public func sendMessageRequestFromJson(raw: String): SendMessageRequest {
    return sendMessageRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func sendMessageRequestFromObject(object: CjJsonObject): SendMessageRequest {
    let message = match (object.get("message")) {
            case Some(value) => messageFromObject(value.asObject())
            case None => messageFromJson("{}")
        }
    return SendMessageRequest(
        message: message
    )
}

public func sendMessageResponseToJson(request: SendMessageResponse): String {
    let json = CjJsonObject()
    jsonPutString(json, "serverId", request.serverId)
    jsonPutString(json, "clientMsgId", request.clientMsgId)
    jsonPutString(json, "conversationId", request.conversationId)
    jsonPutInt(json, "seq", Int64(request.seq))
    jsonPutInt(json, "timestamp", Int64(request.timestamp))
    return json.toJsonString()
}

public func sendMessageResponseFromJson(raw: String): SendMessageResponse {
    return sendMessageResponseFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func sendMessageResponseFromObject(object: CjJsonObject): SendMessageResponse {
    let serverId = jsonStringField(object, "serverId", "")
    let clientMsgId = jsonStringField(object, "clientMsgId", "")
    let conversationId = jsonStringField(object, "conversationId", "")
    let seq = UInt64(jsonIntField(object, "seq", 0))
    let timestamp = UInt64(jsonIntField(object, "timestamp", 0))
    let stage: ?MessageSendStage = match (jsonStringField(object, "stage", "")) {
        case "queued" => Some(MessageSendStage.Queued)
        case "accepted" => Some(MessageSendStage.Accepted)
        case "persisted" => Some(MessageSendStage.Persisted)
        case "failed" => Some(MessageSendStage.Failed)
        case _ => None
    }
    return SendMessageResponse(
        ackId: jsonStringField(object, "ackId", ""),
        serverId: serverId,
        clientMsgId: clientMsgId,
        conversationId: conversationId,
        seq: seq,
        timestamp: timestamp,
        success: jsonBoolField(object, "success", false),
        stage: stage,
        errorCode: Int32(jsonIntField(object, "errorCode", 0)),
        errorMessage: jsonStringField(object, "errorMessage", "")
    )
}

public func listMessagesRequestToJson(request: ListMessagesRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    jsonPutInt(json, "beforeSeq", Int64(request.beforeSeq))
    jsonPutInt(json, "limit", Int64(request.limit))
    return json.toJsonString()
}

public func listMessagesRequestFromJson(raw: String): ListMessagesRequest {
    return listMessagesRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func listMessagesRequestFromObject(object: CjJsonObject): ListMessagesRequest {
    let conversationId = jsonStringField(object, "conversationId", "")
    let beforeSeq = UInt64(jsonIntField(object, "beforeSeq", 0))
    let limit = UInt32(jsonIntField(object, "limit", 0))
    return ListMessagesRequest(
        conversationId: conversationId,
        beforeSeq: beforeSeq,
        limit: limit
    )
}

public func listMessagesResponseToJson(request: ListMessagesResponse): String {
    let json = CjJsonObject()
    jsonPutRaw(json, "messages", request.messages)
    jsonPutRaw(json, "freshness", timelineFreshnessToJson(request.freshness))
    return json.toJsonString()
}

public func listMessagesResponseFromJson(raw: String): ListMessagesResponse {
    return listMessagesResponseFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func listMessagesResponseFromObject(object: CjJsonObject): ListMessagesResponse {
    let messages = jsonRawField(object, "messages", "[]")
    return ListMessagesResponse(
        messages: messages,
        freshness: timelineFreshnessFromObject(object)
    )
}

public func messageSearchQueryToJson(request: MessageSearchQuery): String {
    let json = CjJsonObject()
    match (request.keyword) {
        case Some(value) => jsonPutString(json, "keyword", value)
        case None => ()
    }
    match (request.conversationId) {
        case Some(value) => jsonPutString(json, "conversationId", value)
        case None => ()
    }
    match (request.senderId) {
        case Some(value) => jsonPutString(json, "senderId", value)
        case None => ()
    }
    match (request.fromTime) {
        case Some(value) => jsonPutInt(json, "fromTime", Int64(value))
        case None => ()
    }
    match (request.toTime) {
        case Some(value) => jsonPutInt(json, "toTime", Int64(value))
        case None => ()
    }
    jsonPutRaw(json, "kinds", request.kinds)
    jsonPutInt(json, "limit", Int64(request.limit))
    jsonPutBool(json, "includeRecalled", request.includeRecalled)
    return json.toJsonString()
}

public func messageSearchQueryFromJson(raw: String): MessageSearchQuery {
    return messageSearchQueryFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func messageSearchQueryFromObject(object: CjJsonObject): MessageSearchQuery {
    let keyword: ?String = jsonOptionalStringField(object, "keyword")
    let conversationId: ?String = jsonOptionalStringField(object, "conversationId")
    let senderId: ?String = jsonOptionalStringField(object, "senderId")
    let fromTime: ?UInt64 = jsonOptionalUInt64Field(object, "fromTime")
    let toTime: ?UInt64 = jsonOptionalUInt64Field(object, "toTime")
    let kinds = jsonRawField(object, "kinds", "[]")
    let limit = UInt32(jsonIntField(object, "limit", 0))
    let includeRecalled = jsonBoolField(object, "includeRecalled", false)
    return MessageSearchQuery(
        keyword: keyword,
        conversationId: conversationId,
        senderId: senderId,
        fromTime: fromTime,
        toTime: toTime,
        kinds: kinds,
        limit: limit,
        includeRecalled: includeRecalled
    )
}

public func mediaSourceInfoToJson(request: MediaSourceInfo): String {
    let json = CjJsonObject()
    match (request.uuid) {
        case Some(value) => jsonPutString(json, "uuid", value)
        case None => ()
    }
    match (request.imageId) {
        case Some(value) => jsonPutString(json, "imageId", value)
        case None => ()
    }
    match (request.url) {
        case Some(value) => jsonPutString(json, "url", value)
        case None => ()
    }
    match (request.mimeType) {
        case Some(value) => jsonPutString(json, "mimeType", value)
        case None => ()
    }
    match (request.size) {
        case Some(value) => jsonPutInt(json, "size", Int64(value))
        case None => ()
    }
    match (request.width) {
        case Some(value) => jsonPutInt(json, "width", Int64(value))
        case None => ()
    }
    match (request.height) {
        case Some(value) => jsonPutInt(json, "height", Int64(value))
        case None => ()
    }
    match (request.durationMs) {
        case Some(value) => jsonPutInt(json, "durationMs", Int64(value))
        case None => ()
    }
    return json.toJsonString()
}

public func mediaSourceInfoFromJson(raw: String): MediaSourceInfo {
    return mediaSourceInfoFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func mediaSourceInfoFromObject(object: CjJsonObject): MediaSourceInfo {
    let uuid: ?String = jsonOptionalStringField(object, "uuid")
    let imageId: ?String = jsonOptionalStringField(object, "imageId")
    let url: ?String = jsonOptionalStringField(object, "url")
    let mimeType: ?String = jsonOptionalStringField(object, "mimeType")
    let size: ?UInt64 = jsonOptionalUInt64Field(object, "size")
    let width: ?Int32 = jsonOptionalInt32Field(object, "width")
    let height: ?Int32 = jsonOptionalInt32Field(object, "height")
    let durationMs: ?Int32 = jsonOptionalInt32Field(object, "durationMs")
    return MediaSourceInfo(
        uuid: uuid,
        imageId: imageId,
        url: url,
        mimeType: mimeType,
        size: size,
        width: width,
        height: height,
        durationMs: durationMs
    )
}

public func textContentPayloadToJson(request: TextContentPayload): String {
    let json = CjJsonObject()
    jsonPutString(json, "text", request.text)
    return json.toJsonString()
}

public func textContentPayloadFromJson(raw: String): TextContentPayload {
    return textContentPayloadFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func textContentPayloadFromObject(object: CjJsonObject): TextContentPayload {
    let text = jsonStringField(object, "text", "")
    return TextContentPayload(
        text: text
    )
}

public func imageContentPayloadToJson(request: ImageContentPayload): String {
    let json = CjJsonObject()
    match (request.imageId) {
        case Some(value) => jsonPutString(json, "imageId", value)
        case None => ()
    }
    match (request.source) {
        case Some(value) => jsonPutRaw(json, "source", mediaSourceInfoToJson(value))
        case None => ()
    }
    match (request.thumbnail) {
        case Some(value) => jsonPutRaw(json, "thumbnail", mediaSourceInfoToJson(value))
        case None => ()
    }
    match (request.description) {
        case Some(value) => jsonPutString(json, "description", value)
        case None => ()
    }
    return json.toJsonString()
}

public func imageContentPayloadFromJson(raw: String): ImageContentPayload {
    return imageContentPayloadFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func imageContentPayloadFromObject(object: CjJsonObject): ImageContentPayload {
    let imageId: ?String = jsonOptionalStringField(object, "imageId")
    let source: ?MediaSourceInfo = match (object.get("source")) {
            case Some(value) => Some(mediaSourceInfoFromObject(value.asObject()))
            case None => None
        }
    let thumbnail: ?MediaSourceInfo = match (object.get("thumbnail")) {
            case Some(value) => Some(mediaSourceInfoFromObject(value.asObject()))
            case None => None
        }
    let description: ?String = jsonOptionalStringField(object, "description")
    return ImageContentPayload(
        imageId: imageId,
        source: source,
        thumbnail: thumbnail,
        description: description
    )
}

public func imageGroupItemToJson(request: ImageGroupItem): String {
    let json = CjJsonObject()
    jsonPutString(json, "imageId", request.imageId)
    match (request.url) {
        case Some(value) => jsonPutString(json, "url", value)
        case None => ()
    }
    match (request.title) {
        case Some(value) => jsonPutString(json, "title", value)
        case None => ()
    }
    match (request.width) {
        case Some(value) => jsonPutInt(json, "width", Int64(value))
        case None => ()
    }
    match (request.height) {
        case Some(value) => jsonPutInt(json, "height", Int64(value))
        case None => ()
    }
    return json.toJsonString()
}

public func imageGroupItemFromJson(raw: String): ImageGroupItem {
    return imageGroupItemFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func imageGroupItemFromObject(object: CjJsonObject): ImageGroupItem {
    let imageId = jsonStringField(object, "imageId", "")
    let url: ?String = jsonOptionalStringField(object, "url")
    let title: ?String = jsonOptionalStringField(object, "title")
    let width: ?Int32 = jsonOptionalInt32Field(object, "width")
    let height: ?Int32 = jsonOptionalInt32Field(object, "height")
    return ImageGroupItem(
        imageId: imageId,
        url: url,
        title: title,
        width: width,
        height: height
    )
}

public func imageGroupContentPayloadToJson(request: ImageGroupContentPayload): String {
    let json = CjJsonObject()
    jsonPutRaw(json, "images", request.images)
    match (request.title) {
        case Some(value) => jsonPutString(json, "title", value)
        case None => ()
    }
    return json.toJsonString()
}

public func imageGroupContentPayloadFromJson(raw: String): ImageGroupContentPayload {
    return imageGroupContentPayloadFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func imageGroupContentPayloadFromObject(object: CjJsonObject): ImageGroupContentPayload {
    let images = jsonRawField(object, "images", "[]")
    let title: ?String = jsonOptionalStringField(object, "title")
    return ImageGroupContentPayload(
        images: images,
        title: title
    )
}

public func videoContentPayloadToJson(request: VideoContentPayload): String {
    let json = CjJsonObject()
    match (request.videoId) {
        case Some(value) => jsonPutString(json, "videoId", value)
        case None => ()
    }
    match (request.source) {
        case Some(value) => jsonPutRaw(json, "source", mediaSourceInfoToJson(value))
        case None => ()
    }
    match (request.cover) {
        case Some(value) => jsonPutRaw(json, "cover", mediaSourceInfoToJson(value))
        case None => ()
    }
    match (request.description) {
        case Some(value) => jsonPutString(json, "description", value)
        case None => ()
    }
    return json.toJsonString()
}

public func videoContentPayloadFromJson(raw: String): VideoContentPayload {
    return videoContentPayloadFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func videoContentPayloadFromObject(object: CjJsonObject): VideoContentPayload {
    let videoId: ?String = jsonOptionalStringField(object, "videoId")
    let source: ?MediaSourceInfo = match (object.get("source")) {
            case Some(value) => Some(mediaSourceInfoFromObject(value.asObject()))
            case None => None
        }
    let cover: ?MediaSourceInfo = match (object.get("cover")) {
            case Some(value) => Some(mediaSourceInfoFromObject(value.asObject()))
            case None => None
        }
    let description: ?String = jsonOptionalStringField(object, "description")
    return VideoContentPayload(
        videoId: videoId,
        source: source,
        cover: cover,
        description: description
    )
}

public func audioContentPayloadToJson(request: AudioContentPayload): String {
    let json = CjJsonObject()
    match (request.audioId) {
        case Some(value) => jsonPutString(json, "audioId", value)
        case None => ()
    }
    match (request.source) {
        case Some(value) => jsonPutRaw(json, "source", mediaSourceInfoToJson(value))
        case None => ()
    }
    match (request.durationMs) {
        case Some(value) => jsonPutInt(json, "durationMs", Int64(value))
        case None => ()
    }
    return json.toJsonString()
}

public func audioContentPayloadFromJson(raw: String): AudioContentPayload {
    return audioContentPayloadFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func audioContentPayloadFromObject(object: CjJsonObject): AudioContentPayload {
    let audioId: ?String = jsonOptionalStringField(object, "audioId")
    let source: ?MediaSourceInfo = match (object.get("source")) {
            case Some(value) => Some(mediaSourceInfoFromObject(value.asObject()))
            case None => None
        }
    let durationMs: ?Int32 = jsonOptionalInt32Field(object, "durationMs")
    return AudioContentPayload(
        audioId: audioId,
        source: source,
        durationMs: durationMs
    )
}

public func fileContentPayloadToJson(request: FileContentPayload): String {
    let json = CjJsonObject()
    match (request.fileId) {
        case Some(value) => jsonPutString(json, "fileId", value)
        case None => ()
    }
    match (request.name) {
        case Some(value) => jsonPutString(json, "name", value)
        case None => ()
    }
    match (request.url) {
        case Some(value) => jsonPutString(json, "url", value)
        case None => ()
    }
    match (request.mimeType) {
        case Some(value) => jsonPutString(json, "mimeType", value)
        case None => ()
    }
    match (request.size) {
        case Some(value) => jsonPutInt(json, "size", Int64(value))
        case None => ()
    }
    return json.toJsonString()
}

public func fileContentPayloadFromJson(raw: String): FileContentPayload {
    return fileContentPayloadFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func fileContentPayloadFromObject(object: CjJsonObject): FileContentPayload {
    let fileId: ?String = jsonOptionalStringField(object, "fileId")
    let name: ?String = jsonOptionalStringField(object, "name")
    let url: ?String = jsonOptionalStringField(object, "url")
    let mimeType: ?String = jsonOptionalStringField(object, "mimeType")
    let size: ?UInt64 = jsonOptionalUInt64Field(object, "size")
    return FileContentPayload(
        fileId: fileId,
        name: name,
        url: url,
        mimeType: mimeType,
        size: size
    )
}

public func emojiContentPayloadToJson(request: EmojiContentPayload): String {
    let json = CjJsonObject()
    jsonPutString(json, "emoji", request.emoji)
    return json.toJsonString()
}

public func emojiContentPayloadFromJson(raw: String): EmojiContentPayload {
    return emojiContentPayloadFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func emojiContentPayloadFromObject(object: CjJsonObject): EmojiContentPayload {
    let emoji = jsonStringField(object, "emoji", "")
    return EmojiContentPayload(
        emoji: emoji
    )
}

public func stickerContentPayloadToJson(request: StickerContentPayload): String {
    let json = CjJsonObject()
    jsonPutString(json, "stickerId", request.stickerId)
    match (request.packageId) {
        case Some(value) => jsonPutString(json, "packageId", value)
        case None => ()
    }
    match (request.url) {
        case Some(value) => jsonPutString(json, "url", value)
        case None => ()
    }
    match (request.width) {
        case Some(value) => jsonPutInt(json, "width", Int64(value))
        case None => ()
    }
    match (request.height) {
        case Some(value) => jsonPutInt(json, "height", Int64(value))
        case None => ()
    }
    match (request.format) {
        case Some(value) => jsonPutString(json, "format", value)
        case None => ()
    }
    return json.toJsonString()
}

public func stickerContentPayloadFromJson(raw: String): StickerContentPayload {
    return stickerContentPayloadFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func stickerContentPayloadFromObject(object: CjJsonObject): StickerContentPayload {
    let stickerId = jsonStringField(object, "stickerId", "")
    let packageId: ?String = jsonOptionalStringField(object, "packageId")
    let url: ?String = jsonOptionalStringField(object, "url")
    let width: ?Int32 = jsonOptionalInt32Field(object, "width")
    let height: ?Int32 = jsonOptionalInt32Field(object, "height")
    let format: ?String = jsonOptionalStringField(object, "format")
    return StickerContentPayload(
        stickerId: stickerId,
        packageId: packageId,
        url: url,
        width: width,
        height: height,
        format: format
    )
}

public func forwardSourceMessageToJson(request: ForwardSourceMessage): String {
    let json = CjJsonObject()
    jsonPutString(json, "sourceMessageId", request.sourceMessageId)
    match (request.sourceConversationId) {
        case Some(value) => jsonPutString(json, "sourceConversationId", value)
        case None => ()
    }
    match (request.sourceSenderId) {
        case Some(value) => jsonPutString(json, "sourceSenderId", value)
        case None => ()
    }
    match (request.plainText) {
        case Some(value) => jsonPutString(json, "plainText", value)
        case None => ()
    }
    return json.toJsonString()
}

public func forwardSourceMessageFromJson(raw: String): ForwardSourceMessage {
    return forwardSourceMessageFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func forwardSourceMessageFromObject(object: CjJsonObject): ForwardSourceMessage {
    let sourceMessageId = jsonStringField(object, "sourceMessageId", "")
    let sourceConversationId: ?String = jsonOptionalStringField(object, "sourceConversationId")
    let sourceSenderId: ?String = jsonOptionalStringField(object, "sourceSenderId")
    let plainText: ?String = jsonOptionalStringField(object, "plainText")
    return ForwardSourceMessage(
        sourceMessageId: sourceMessageId,
        sourceConversationId: sourceConversationId,
        sourceSenderId: sourceSenderId,
        plainText: plainText
    )
}

public func forwardContentPayloadToJson(request: ForwardContentPayload): String {
    let json = CjJsonObject()
    match (request.merge) {
        case Some(value) => jsonPutBool(json, "merge", value)
        case None => ()
    }
    match (request.title) {
        case Some(value) => jsonPutString(json, "title", value)
        case None => ()
    }
    jsonPutRaw(json, "sourceMessages", request.sourceMessages)
    return json.toJsonString()
}

public func forwardContentPayloadFromJson(raw: String): ForwardContentPayload {
    return forwardContentPayloadFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func forwardContentPayloadFromObject(object: CjJsonObject): ForwardContentPayload {
    let merge: ?Bool = jsonOptionalBoolField(object, "merge")
    let title: ?String = jsonOptionalStringField(object, "title")
    let sourceMessages = jsonRawField(object, "sourceMessages", "[]")
    return ForwardContentPayload(
        merge: merge,
        title: title,
        sourceMessages: sourceMessages
    )
}
