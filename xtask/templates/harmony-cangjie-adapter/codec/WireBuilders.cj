public func messageBuildCatalogEntryToJson(request: MessageBuildCatalogEntry): String {
    let json = CjJsonObject()
    jsonPutString(json, "op", messageBuildOpWireValue(request.op))
    jsonPutString(json, "method", request.method)
    jsonPutString(json, "requestType", request.requestType)
    jsonPutString(json, "contentType", messageContentTypeWireValue(request.contentType))
    jsonPutInt(json, "messageType", Int64(request.messageType))
    jsonPutString(json, "summary", request.summary)
    jsonPutString(json, "stability", request.stability)
    return json.toJsonString()
}

public func messageBuildCatalogEntryFromJson(raw: String): MessageBuildCatalogEntry {
    return messageBuildCatalogEntryFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func messageBuildCatalogEntryFromObject(object: CjJsonObject): MessageBuildCatalogEntry {
    let op = jsonMessageBuildOpField(object, "op", MessageBuildOp.CreateText)
    let method = jsonStringField(object, "method", "")
    let requestType = jsonStringField(object, "requestType", "")
    let contentType = jsonMessageContentTypeField(object, "contentType", MessageContentType.Custom)
    let messageType = Int32(jsonIntField(object, "messageType", 0))
    let summary = jsonStringField(object, "summary", "")
    let stability = jsonStringField(object, "stability", "")
    return MessageBuildCatalogEntry(
        op: op,
        method: method,
        requestType: requestType,
        contentType: contentType,
        messageType: messageType,
        summary: summary,
        stability: stability
    )
}

public func listMessageBuildCatalogResponseToJson(request: ListMessageBuildCatalogResponse): String {
    let json = CjJsonObject()
    jsonPutRaw(json, "entries", request.entries)
    return json.toJsonString()
}

public func listMessageBuildCatalogResponseFromJson(raw: String): ListMessageBuildCatalogResponse {
    return listMessageBuildCatalogResponseFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func listMessageBuildCatalogResponseFromObject(object: CjJsonObject): ListMessageBuildCatalogResponse {
    let entries = jsonRawField(object, "entries", "[]")
    return ListMessageBuildCatalogResponse(
        entries: entries
    )
}

public func buildTypedMessageRequestToJson(request: BuildTypedMessageRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    jsonPutString(json, "op", messageBuildOpWireValue(request.op))
    match (request.data) {
        case Some(value) => jsonPutRaw(json, "data", value)
        case None => ()
    }
    return json.toJsonString()
}

public func buildTypedMessageRequestFromJson(raw: String): BuildTypedMessageRequest {
    return buildTypedMessageRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func buildTypedMessageRequestFromObject(object: CjJsonObject): BuildTypedMessageRequest {
    let conversationId = jsonStringField(object, "conversationId", "")
    let op = jsonMessageBuildOpField(object, "op", MessageBuildOp.CreateText)
    let data: ?String = jsonOptionalRawField(object, "data")
    return BuildTypedMessageRequest(
        conversationId: conversationId,
        op: op,
        data: data
    )
}

public func buildTextMessageRequestToJson(request: BuildTextMessageRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    jsonPutString(json, "text", request.text)
    return json.toJsonString()
}

public func buildTextMessageRequestFromJson(raw: String): BuildTextMessageRequest {
    return buildTextMessageRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func buildTextMessageRequestFromObject(object: CjJsonObject): BuildTextMessageRequest {
    let conversationId = jsonStringField(object, "conversationId", "")
    let text = jsonStringField(object, "text", "")
    return BuildTextMessageRequest(
        conversationId: conversationId,
        text: text
    )
}

public func buildQuoteMessageRequestToJson(request: BuildQuoteMessageRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    jsonPutString(json, "quotedMessageId", request.quotedMessageId)
    jsonPutString(json, "text", request.text)
    match (request.quotedSenderId) {
        case Some(value) => jsonPutString(json, "quotedSenderId", value)
        case None => ()
    }
    match (request.quotedTextPreview) {
        case Some(value) => jsonPutString(json, "quotedTextPreview", value)
        case None => ()
    }
    return json.toJsonString()
}

public func buildQuoteMessageRequestFromJson(raw: String): BuildQuoteMessageRequest {
    return buildQuoteMessageRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func buildQuoteMessageRequestFromObject(object: CjJsonObject): BuildQuoteMessageRequest {
    let conversationId = jsonStringField(object, "conversationId", "")
    let quotedMessageId = jsonStringField(object, "quotedMessageId", "")
    let text = jsonStringField(object, "text", "")
    let quotedSenderId: ?String = jsonOptionalStringField(object, "quotedSenderId")
    let quotedTextPreview: ?String = jsonOptionalStringField(object, "quotedTextPreview")
    return BuildQuoteMessageRequest(
        conversationId: conversationId,
        quotedMessageId: quotedMessageId,
        text: text,
        quotedSenderId: quotedSenderId,
        quotedTextPreview: quotedTextPreview
    )
}

public func buildThreadReplyMessageRequestToJson(request: BuildThreadReplyMessageRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    jsonPutString(json, "threadId", request.threadId)
    jsonPutString(json, "text", request.text)
    return json.toJsonString()
}

public func buildThreadReplyMessageRequestFromJson(raw: String): BuildThreadReplyMessageRequest {
    return buildThreadReplyMessageRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func buildThreadReplyMessageRequestFromObject(object: CjJsonObject): BuildThreadReplyMessageRequest {
    let conversationId = jsonStringField(object, "conversationId", "")
    let threadId = jsonStringField(object, "threadId", "")
    let text = jsonStringField(object, "text", "")
    return BuildThreadReplyMessageRequest(
        conversationId: conversationId,
        threadId: threadId,
        text: text
    )
}

public func buildForwardMessageRequestToJson(request: BuildForwardMessageRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    match (request.merge) {
        case Some(value) => jsonPutBool(json, "merge", value)
        case None => ()
    }
    jsonPutString(json, "title", request.title)
    jsonPutRaw(json, "sourceMessages", request.sourceMessages)
    return json.toJsonString()
}

public func buildForwardMessageRequestFromJson(raw: String): BuildForwardMessageRequest {
    return buildForwardMessageRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func buildForwardMessageRequestFromObject(object: CjJsonObject): BuildForwardMessageRequest {
    let conversationId = jsonStringField(object, "conversationId", "")
    let merge: ?Bool = jsonOptionalBoolField(object, "merge")
    let title = jsonStringField(object, "title", "")
    let sourceMessages = jsonRawField(object, "sourceMessages", "[]")
    return BuildForwardMessageRequest(
        conversationId: conversationId,
        merge: merge,
        title: title,
        sourceMessages: sourceMessages
    )
}

public func buildImageMessageRequestToJson(request: BuildImageMessageRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    jsonPutString(json, "imageId", request.imageId)
    match (request.payload) {
        case Some(value) => jsonPutRaw(json, "payload", imageContentPayloadToJson(value))
        case None => ()
    }
    jsonPutBool(json, "sendOriginal", request.sendOriginal ?? false)
    return json.toJsonString()
}

public func buildImageMessageRequestFromJson(raw: String): BuildImageMessageRequest {
    return buildImageMessageRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func buildImageMessageRequestFromObject(object: CjJsonObject): BuildImageMessageRequest {
    let conversationId = jsonStringField(object, "conversationId", "")
    let imageId = jsonStringField(object, "imageId", "")
    let payload: ?ImageContentPayload = match (object.get("payload")) {
            case Some(value) => Some(imageContentPayloadFromObject(value.asObject()))
            case None => None
        }
    return BuildImageMessageRequest(
        conversationId: conversationId,
        imageId: imageId,
        payload: payload
    )
}

public func buildImageGroupMessageRequestToJson(request: BuildImageGroupMessageRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    jsonPutRaw(json, "payload", imageGroupContentPayloadToJson(request.payload))
    jsonPutBool(json, "sendOriginal", request.sendOriginal ?? false)
    return json.toJsonString()
}

public func buildImageGroupMessageRequestFromJson(raw: String): BuildImageGroupMessageRequest {
    return buildImageGroupMessageRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func buildImageGroupMessageRequestFromObject(object: CjJsonObject): BuildImageGroupMessageRequest {
    let conversationId = jsonStringField(object, "conversationId", "")
    let payload = match (object.get("payload")) {
            case Some(value) => imageGroupContentPayloadFromObject(value.asObject())
            case None => imageGroupContentPayloadFromJson("{}")
        }
    return BuildImageGroupMessageRequest(
        conversationId: conversationId,
        payload: payload
    )
}

public func buildVideoMessageRequestToJson(request: BuildVideoMessageRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    jsonPutString(json, "videoId", request.videoId)
    match (request.payload) {
        case Some(value) => jsonPutRaw(json, "payload", videoContentPayloadToJson(value))
        case None => ()
    }
    return json.toJsonString()
}

public func buildVideoMessageRequestFromJson(raw: String): BuildVideoMessageRequest {
    return buildVideoMessageRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func buildVideoMessageRequestFromObject(object: CjJsonObject): BuildVideoMessageRequest {
    let conversationId = jsonStringField(object, "conversationId", "")
    let videoId = jsonStringField(object, "videoId", "")
    let payload: ?VideoContentPayload = match (object.get("payload")) {
            case Some(value) => Some(videoContentPayloadFromObject(value.asObject()))
            case None => None
        }
    return BuildVideoMessageRequest(
        conversationId: conversationId,
        videoId: videoId,
        payload: payload
    )
}

public func buildAudioMessageRequestToJson(request: BuildAudioMessageRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    jsonPutString(json, "audioId", request.audioId)
    match (request.payload) {
        case Some(value) => jsonPutRaw(json, "payload", audioContentPayloadToJson(value))
        case None => ()
    }
    return json.toJsonString()
}

public func buildAudioMessageRequestFromJson(raw: String): BuildAudioMessageRequest {
    return buildAudioMessageRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func buildAudioMessageRequestFromObject(object: CjJsonObject): BuildAudioMessageRequest {
    let conversationId = jsonStringField(object, "conversationId", "")
    let audioId = jsonStringField(object, "audioId", "")
    let payload: ?AudioContentPayload = match (object.get("payload")) {
            case Some(value) => Some(audioContentPayloadFromObject(value.asObject()))
            case None => None
        }
    return BuildAudioMessageRequest(
        conversationId: conversationId,
        audioId: audioId,
        payload: payload
    )
}

public func buildFileMessageRequestToJson(request: BuildFileMessageRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    jsonPutString(json, "fileId", request.fileId)
    match (request.payload) {
        case Some(value) => jsonPutRaw(json, "payload", fileContentPayloadToJson(value))
        case None => ()
    }
    return json.toJsonString()
}

public func buildFileMessageRequestFromJson(raw: String): BuildFileMessageRequest {
    return buildFileMessageRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func buildFileMessageRequestFromObject(object: CjJsonObject): BuildFileMessageRequest {
    let conversationId = jsonStringField(object, "conversationId", "")
    let fileId = jsonStringField(object, "fileId", "")
    let payload: ?FileContentPayload = match (object.get("payload")) {
            case Some(value) => Some(fileContentPayloadFromObject(value.asObject()))
            case None => None
        }
    return BuildFileMessageRequest(
        conversationId: conversationId,
        fileId: fileId,
        payload: payload
    )
}

public func buildEmojiMessageRequestToJson(request: BuildEmojiMessageRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    jsonPutString(json, "emoji", request.emoji)
    return json.toJsonString()
}

public func buildEmojiMessageRequestFromJson(raw: String): BuildEmojiMessageRequest {
    return buildEmojiMessageRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func buildEmojiMessageRequestFromObject(object: CjJsonObject): BuildEmojiMessageRequest {
    let conversationId = jsonStringField(object, "conversationId", "")
    let emoji = jsonStringField(object, "emoji", "")
    return BuildEmojiMessageRequest(
        conversationId: conversationId,
        emoji: emoji
    )
}

public func buildLocationMessageRequestToJson(request: BuildLocationMessageRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    jsonPutFloat(json, "latitude", request.latitude)
    jsonPutFloat(json, "longitude", request.longitude)
    match (request.title) {
        case Some(value) => jsonPutString(json, "title", value)
        case None => ()
    }
    match (request.address) {
        case Some(value) => jsonPutString(json, "address", value)
        case None => ()
    }
    return json.toJsonString()
}

public func buildLocationMessageRequestFromJson(raw: String): BuildLocationMessageRequest {
    return buildLocationMessageRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func buildLocationMessageRequestFromObject(object: CjJsonObject): BuildLocationMessageRequest {
    let conversationId = jsonStringField(object, "conversationId", "")
    let latitude = jsonFloatField(object, "latitude", 0.0)
    let longitude = jsonFloatField(object, "longitude", 0.0)
    let title: ?String = jsonOptionalStringField(object, "title")
    let address: ?String = jsonOptionalStringField(object, "address")
    return BuildLocationMessageRequest(
        conversationId: conversationId,
        latitude: latitude,
        longitude: longitude,
        title: title,
        address: address
    )
}

public func buildStickerMessageRequestToJson(request: BuildStickerMessageRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    jsonPutString(json, "stickerId", request.stickerId)
    match (request.packageId) {
        case Some(value) => jsonPutString(json, "packageId", value)
        case None => ()
    }
    match (request.payload) {
        case Some(value) => jsonPutRaw(json, "payload", stickerContentPayloadToJson(value))
        case None => ()
    }
    return json.toJsonString()
}

public func buildStickerMessageRequestFromJson(raw: String): BuildStickerMessageRequest {
    return buildStickerMessageRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func buildStickerMessageRequestFromObject(object: CjJsonObject): BuildStickerMessageRequest {
    let conversationId = jsonStringField(object, "conversationId", "")
    let stickerId = jsonStringField(object, "stickerId", "")
    let packageId: ?String = jsonOptionalStringField(object, "packageId")
    let payload: ?StickerContentPayload = match (object.get("payload")) {
            case Some(value) => Some(stickerContentPayloadFromObject(value.asObject()))
            case None => None
        }
    return BuildStickerMessageRequest(
        conversationId: conversationId,
        stickerId: stickerId,
        packageId: packageId,
        payload: payload
    )
}

public func buildLinkCardMessageRequestToJson(request: BuildLinkCardMessageRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    jsonPutString(json, "url", request.url)
    match (request.title) {
        case Some(value) => jsonPutString(json, "title", value)
        case None => ()
    }
    match (request.description) {
        case Some(value) => jsonPutString(json, "description", value)
        case None => ()
    }
    return json.toJsonString()
}

public func buildLinkCardMessageRequestFromJson(raw: String): BuildLinkCardMessageRequest {
    return buildLinkCardMessageRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func buildLinkCardMessageRequestFromObject(object: CjJsonObject): BuildLinkCardMessageRequest {
    let conversationId = jsonStringField(object, "conversationId", "")
    let url = jsonStringField(object, "url", "")
    let title: ?String = jsonOptionalStringField(object, "title")
    let description: ?String = jsonOptionalStringField(object, "description")
    return BuildLinkCardMessageRequest(
        conversationId: conversationId,
        url: url,
        title: title,
        description: description
    )
}

public func buildCardMessageRequestToJson(request: BuildCardMessageRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    jsonPutString(json, "id", request.id)
    match (request.cardType) {
        case Some(value) => jsonPutString(json, "cardType", value)
        case None => ()
    }
    match (request.title) {
        case Some(value) => jsonPutString(json, "title", value)
        case None => ()
    }
    match (request.subtitle) {
        case Some(value) => jsonPutString(json, "subtitle", value)
        case None => ()
    }
    match (request.avatar) {
        case Some(value) => jsonPutString(json, "avatar", value)
        case None => ()
    }
    match (request.attributes) {
        case Some(value) => jsonPutRaw(json, "attributes", value)
        case None => ()
    }
    return json.toJsonString()
}

public func buildCardMessageRequestFromJson(raw: String): BuildCardMessageRequest {
    return buildCardMessageRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func buildCardMessageRequestFromObject(object: CjJsonObject): BuildCardMessageRequest {
    let conversationId = jsonStringField(object, "conversationId", "")
    let id = jsonStringField(object, "id", "")
    let cardType: ?String = jsonOptionalStringField(object, "cardType")
    let title: ?String = jsonOptionalStringField(object, "title")
    let subtitle: ?String = jsonOptionalStringField(object, "subtitle")
    let avatar: ?String = jsonOptionalStringField(object, "avatar")
    let attributes: ?String = jsonOptionalRawField(object, "attributes")
    return BuildCardMessageRequest(
        conversationId: conversationId,
        id: id,
        cardType: cardType,
        title: title,
        subtitle: subtitle,
        avatar: avatar,
        attributes: attributes
    )
}

public func buildRichDocMessageRequestToJson(request: BuildRichDocMessageRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    match (request.docJson) {
        case Some(value) => jsonPutString(json, "docJson", value)
        case None => ()
    }
    match (request.markdown) {
        case Some(value) => jsonPutString(json, "markdown", value)
        case None => ()
    }
    match (request.html) {
        case Some(value) => jsonPutString(json, "html", value)
        case None => ()
    }
    return json.toJsonString()
}

public func buildRichDocMessageRequestFromJson(raw: String): BuildRichDocMessageRequest {
    return buildRichDocMessageRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func buildRichDocMessageRequestFromObject(object: CjJsonObject): BuildRichDocMessageRequest {
    let conversationId = jsonStringField(object, "conversationId", "")
    let docJson: ?String = jsonOptionalStringField(object, "docJson")
    let markdown: ?String = jsonOptionalStringField(object, "markdown")
    let html: ?String = jsonOptionalStringField(object, "html")
    return BuildRichDocMessageRequest(
        conversationId: conversationId,
        docJson: docJson,
        markdown: markdown,
        html: html
    )
}

public func normalizeRichDocFromMarkdownRequestToJson(request: NormalizeRichDocFromMarkdownRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "markdown", request.markdown)
    return json.toJsonString()
}

public func normalizeRichDocFromMarkdownRequestFromJson(raw: String): NormalizeRichDocFromMarkdownRequest {
    return normalizeRichDocFromMarkdownRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func normalizeRichDocFromMarkdownRequestFromObject(object: CjJsonObject): NormalizeRichDocFromMarkdownRequest {
    let markdown = jsonStringField(object, "markdown", "")
    return NormalizeRichDocFromMarkdownRequest(
        markdown: markdown
    )
}

public func normalizeRichDocFromHtmlRequestToJson(request: NormalizeRichDocFromHtmlRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "html", request.html)
    return json.toJsonString()
}

public func normalizeRichDocFromHtmlRequestFromJson(raw: String): NormalizeRichDocFromHtmlRequest {
    return normalizeRichDocFromHtmlRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func normalizeRichDocFromHtmlRequestFromObject(object: CjJsonObject): NormalizeRichDocFromHtmlRequest {
    let html = jsonStringField(object, "html", "")
    return NormalizeRichDocFromHtmlRequest(
        html: html
    )
}

public func normalizeRichDocFromDocJsonRequestToJson(request: NormalizeRichDocFromDocJsonRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "docJson", request.docJson)
    return json.toJsonString()
}

public func normalizeRichDocFromDocJsonRequestFromJson(raw: String): NormalizeRichDocFromDocJsonRequest {
    return normalizeRichDocFromDocJsonRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func normalizeRichDocFromDocJsonRequestFromObject(object: CjJsonObject): NormalizeRichDocFromDocJsonRequest {
    let docJson = jsonStringField(object, "docJson", "")
    return NormalizeRichDocFromDocJsonRequest(
        docJson: docJson
    )
}

public func richDocV2NormalizedToJson(request: RichDocV2Normalized): String {
    let json = CjJsonObject()
    jsonPutString(json, "docJson", request.docJson)
    jsonPutString(json, "contentSchema", request.contentSchema)
    jsonPutInt(json, "version", Int64(request.version))
    jsonPutString(json, "plainText", request.plainText)
    jsonPutString(json, "searchText", request.searchText)
    jsonPutRaw(json, "renderHints", request.renderHints)
    match (request.inputFormat) {
        case Some(value) => jsonPutString(json, "inputFormat", value)
        case None => ()
    }
    match (request.sourcePayload) {
        case Some(value) => jsonPutRaw(json, "sourcePayload", value)
        case None => ()
    }
    return json.toJsonString()
}

public func richDocV2NormalizedFromJson(raw: String): RichDocV2Normalized {
    return richDocV2NormalizedFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func richDocV2NormalizedFromObject(object: CjJsonObject): RichDocV2Normalized {
    let docJson = jsonStringField(object, "docJson", "")
    let contentSchema = jsonStringField(object, "contentSchema", "")
    let version = UInt32(jsonIntField(object, "version", 0))
    let plainText = jsonStringField(object, "plainText", "")
    let searchText = jsonStringField(object, "searchText", "")
    let renderHints = jsonRawField(object, "renderHints", "{}")
    let inputFormat: ?String = jsonOptionalStringField(object, "inputFormat")
    let sourcePayload: ?String = jsonOptionalRawField(object, "sourcePayload")
    return RichDocV2Normalized(
        docJson: docJson,
        contentSchema: contentSchema,
        version: version,
        plainText: plainText,
        searchText: searchText,
        renderHints: renderHints,
        inputFormat: inputFormat,
        sourcePayload: sourcePayload
    )
}

public func buildSystemMessageRequestToJson(request: BuildSystemMessageRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    jsonPutString(json, "text", request.text)
    return json.toJsonString()
}

public func buildSystemMessageRequestFromJson(raw: String): BuildSystemMessageRequest {
    return buildSystemMessageRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func buildSystemMessageRequestFromObject(object: CjJsonObject): BuildSystemMessageRequest {
    let conversationId = jsonStringField(object, "conversationId", "")
    let text = jsonStringField(object, "text", "")
    return BuildSystemMessageRequest(
        conversationId: conversationId,
        text: text
    )
}

public func buildNotificationMessageRequestToJson(request: BuildNotificationMessageRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    jsonPutString(json, "text", request.text)
    return json.toJsonString()
}

public func buildNotificationMessageRequestFromJson(raw: String): BuildNotificationMessageRequest {
    return buildNotificationMessageRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func buildNotificationMessageRequestFromObject(object: CjJsonObject): BuildNotificationMessageRequest {
    let conversationId = jsonStringField(object, "conversationId", "")
    let text = jsonStringField(object, "text", "")
    return BuildNotificationMessageRequest(
        conversationId: conversationId,
        text: text
    )
}

public func buildCustomMessageRequestToJson(request: BuildCustomMessageRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    jsonPutString(json, "typeKey", request.typeKey)
    jsonPutRaw(json, "data", request.data)
    return json.toJsonString()
}

public func buildCustomMessageRequestFromJson(raw: String): BuildCustomMessageRequest {
    return buildCustomMessageRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func buildCustomMessageRequestFromObject(object: CjJsonObject): BuildCustomMessageRequest {
    let conversationId = jsonStringField(object, "conversationId", "")
    let typeKey = jsonStringField(object, "typeKey", "")
    let data = jsonRawField(object, "data", "{}")
    return BuildCustomMessageRequest(
        conversationId: conversationId,
        typeKey: typeKey,
        data: data
    )
}

public func buildPlaceholderMessageRequestToJson(request: BuildPlaceholderMessageRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    match (request.hint) {
        case Some(value) => jsonPutString(json, "hint", value)
        case None => ()
    }
    return json.toJsonString()
}

public func buildPlaceholderMessageRequestFromJson(raw: String): BuildPlaceholderMessageRequest {
    return buildPlaceholderMessageRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func buildPlaceholderMessageRequestFromObject(object: CjJsonObject): BuildPlaceholderMessageRequest {
    let conversationId = jsonStringField(object, "conversationId", "")
    let hint: ?String = jsonOptionalStringField(object, "hint")
    return BuildPlaceholderMessageRequest(
        conversationId: conversationId,
        hint: hint
    )
}

public func buildWithContentMessageRequestToJson(request: BuildWithContentMessageRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    jsonPutRaw(json, "content", messageContentToJson(request.content))
    return json.toJsonString()
}

public func buildWithContentMessageRequestFromJson(raw: String): BuildWithContentMessageRequest {
    return buildWithContentMessageRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func buildWithContentMessageRequestFromObject(object: CjJsonObject): BuildWithContentMessageRequest {
    let conversationId = jsonStringField(object, "conversationId", "")
    let content = match (object.get("content")) {
            case Some(value) => messageContentFromObject(value.asObject())
            case None => messageContentFromJson("{}")
        }
    return BuildWithContentMessageRequest(
        conversationId: conversationId,
        content: content
    )
}
