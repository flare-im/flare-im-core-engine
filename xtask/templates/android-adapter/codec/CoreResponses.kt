package com.flare.im.adapter.codec

import com.flare.im.bridge.FlareSdkException
import com.flare.im.contract.SdkErrorCodes
import com.flare.im.model.command.*
import com.flare.im.model.common.enums.*
import com.flare.im.model.entity.*
import com.flare.im.model.response.*

// GENERATED. Do not edit by hand.

private inline fun <reified T> requiredCoreField(json: Map<*, *>, key: String, context: String): T {
    return json[key] as? T
        ?: throw FlareSdkException("invalidParameter", "$context.$key has the wrong type", "wire.decode")
}

private fun coreResponseObject(value: Any?, context: String): Map<*, *> {
    return value as? Map<*, *>
        ?: throw FlareSdkException("invalidParameter", "$context must be an object", "wire.decode")
}

private fun coreLong(json: Map<*, *>, key: String, context: String, unsigned: Boolean = false): Long {
    val value = when (val raw = json[key]) {
        is Int -> raw.toLong()
        is Long -> raw
        else -> throw FlareSdkException("invalidParameter", "$context.$key must be an exact integer", "wire.decode")
    }
    if (unsigned && value < 0) {
        throw FlareSdkException("invalidParameter", "$context.$key must be unsigned", "wire.decode")
    }
    return value
}

fun openedMessageFromJson(value: Any?): OpenedMessage {
    val context = "OpenedMessage"
    val json = coreResponseObject(value, context)
    return OpenedMessage(
        expired = requiredCoreField(json, "expired", context),
        text = json["text"]?.let { requiredCoreField<String>(json, "text", context) },
        imageBase64 = json["imageBase64"]?.let { requiredCoreField<String>(json, "imageBase64", context) },
        firstTriggeredAt = json["firstTriggeredAt"]?.let { coreLong(json, "firstTriggeredAt", context, true) },
        expireAt = json["expireAt"]?.let { coreLong(json, "expireAt", context, true) },
        remainingMs = coreLong(json, "remainingMs", context, true),
    )
}

private fun messageReadSummaryFromJson(value: Any?): MessageReadSummary {
    val context = "MessageReadSummary"
    val json = coreResponseObject(value, context)
    return MessageReadSummary(
        readCount = coreCount(json, "readCount", context),
        unreadCount = coreCount(json, "unreadCount", context),
        total = coreCount(json, "total", context),
    )
}

private fun coreCount(json: Map<*, *>, key: String, context: String): Int {
    val value = coreLong(json, key, context, true)
    if (value > Int.MAX_VALUE) {
        throw FlareSdkException("invalidParameter", "$context.$key is out of range", "wire.decode")
    }
    return value.toInt()
}

fun mediaUploadResponseFromJson(value: Any?): MediaUploadResponse {
    val context = "MediaUploadResponse"
    val json = coreResponseObject(value, context)
    return MediaUploadResponse(
        fileId = requiredCoreField<String>(json, "fileId", context),
        fileName = requiredCoreField<String>(json, "fileName", context),
        mimeType = requiredCoreField<String>(json, "mimeType", context),
        size = coreLong(json, "size", context),
        url = json["url"]?.let { requiredCoreField<String>(json, "url", context) },
        cdnUrl = json["cdnUrl"]?.let { requiredCoreField<String>(json, "cdnUrl", context) },
    )
}

fun deleteMediaFileResponseFromJson(value: Any?): DeleteMediaFileResponse {
    val context = "DeleteMediaFileResponse"
    val json = coreResponseObject(value, context)
    return DeleteMediaFileResponse(
        deleted = requiredCoreField<Boolean>(json, "deleted", context),
    )
}

fun mediaAccessUrlFromJson(value: Any?): MediaAccessUrl {
    val context = "MediaAccessUrl"
    val json = coreResponseObject(value, context)
    return MediaAccessUrl(
        url = requiredCoreField<String>(json, "url", context),
        cdnUrl = json["cdnUrl"]?.let { requiredCoreField<String>(json, "cdnUrl", context) },
    )
}

fun mediaResolvedAccessFromJson(value: Any?): MediaResolvedAccess {
    val context = "MediaResolvedAccess"
    val json = coreResponseObject(value, context)
    return MediaResolvedAccess(
        source = requiredCoreField<String>(json, "source", context),
        localPath = json["localPath"]?.let { requiredCoreField<String>(json, "localPath", context) },
        remote = json["remote"]?.let { mediaAccessUrlFromJson(json["remote"]) },
    )
}

fun mediaCacheEntryFromJson(value: Any?): MediaCacheEntry {
    val context = "MediaCacheEntry"
    val json = coreResponseObject(value, context)
    return MediaCacheEntry(
        fileId = requiredCoreField<String>(json, "fileId", context),
        localPath = requiredCoreField<String>(json, "localPath", context),
        mimeType = requiredCoreField<String>(json, "mimeType", context),
        sizeBytes = coreLong(json, "sizeBytes", context),
        updatedAtMs = coreLong(json, "updatedAtMs", context),
    )
}

fun watchMediaCacheRequestToMap(request: WatchMediaCacheRequest): Map<String, Any?> =
    mapOf("url" to request.url)

fun waitMediaCacheCommitRequestToMap(request: WaitMediaCacheCommitRequest): Map<String, Any?> =
    mapOf("subscriptionId" to request.subscriptionId, "afterRevision" to request.afterRevision)

fun closeMediaCacheWatchRequestToMap(request: CloseMediaCacheWatchRequest): Map<String, Any?> =
    mapOf("subscriptionId" to request.subscriptionId)

fun mediaCacheWatchSnapshotFromJson(value: Any?): MediaCacheWatchSnapshot {
    val context = "MediaCacheWatchSnapshot"
    val json = coreResponseObject(value, context)
    return MediaCacheWatchSnapshot(
        subscriptionId = requiredCoreField(json, "subscriptionId", context),
        sessionGeneration = requiredCoreField(json, "sessionGeneration", context),
        mediaKey = requiredCoreField(json, "mediaKey", context),
        revision = requiredCoreField(json, "revision", context),
        entry = json["entry"]?.let(::mediaCacheEntryFromJson),
    )
}

fun mediaCacheCommitWaitFromJson(value: Any?): MediaCacheCommitWait {
    val json = coreResponseObject(value, "MediaCacheCommitWait")
    return MediaCacheCommitWait(snapshot = json["snapshot"]?.let(::mediaCacheWatchSnapshotFromJson))
}

fun closeMediaCacheWatchResponseFromJson(value: Any?): CloseMediaCacheWatchResponse {
    val context = "CloseMediaCacheWatchResponse"
    return CloseMediaCacheWatchResponse(closed = requiredCoreField(coreResponseObject(value, context), "closed", context))
}

fun mediaCacheStatsFromJson(value: Any?): MediaCacheStats {
    val context = "MediaCacheStats"
    val json = coreResponseObject(value, context)
    return MediaCacheStats(
        effectiveRoot = requiredCoreField<String>(json, "effectiveRoot", context),
        defaultRoot = requiredCoreField<String>(json, "defaultRoot", context),
        maxBytes = coreLong(json, "maxBytes", context, true),
        maxBytesIsDefault = requiredCoreField<Boolean>(json, "maxBytesIsDefault", context),
        totalBytes = coreLong(json, "totalBytes", context),
        entryCount = coreLong(json, "entryCount", context),
        cacheApiAvailable = json["cacheApiAvailable"]?.let { requiredCoreField<Boolean>(json, "cacheApiAvailable", context) },
    )
}

fun userDownloadSubfolderResponseFromJson(value: Any?): UserDownloadSubfolderResponse {
    val context = "UserDownloadSubfolderResponse"
    val json = coreResponseObject(value, context)
    return UserDownloadSubfolderResponse(
        subfolder = requiredCoreField<String>(json, "subfolder", context),
    )
}

fun userDownloadSavedPathResponseFromJson(value: Any?): UserDownloadSavedPathResponse {
    val context = "UserDownloadSavedPathResponse"
    val json = coreResponseObject(value, context)
    return UserDownloadSavedPathResponse(
        path = json["path"]?.let { requiredCoreField<String>(json, "path", context) },
    )
}

fun userDownloadDirectoryFromJson(value: Any?): UserDownloadDirectory {
    val context = "UserDownloadDirectory"
    val json = coreResponseObject(value, context)
    return UserDownloadDirectory(
        directory = requiredCoreField<String>(json, "directory", context),
        defaultDirectory = requiredCoreField<String>(json, "defaultDirectory", context),
        customDirectory = json["customDirectory"]?.let { requiredCoreField<String>(json, "customDirectory", context) },
        isCustom = requiredCoreField<Boolean>(json, "isCustom", context),
        subfolder = requiredCoreField<String>(json, "subfolder", context),
    )
}

fun userFileDownloadResultFromJson(value: Any?): UserFileDownloadResult {
    val context = "UserFileDownloadResult"
    val json = coreResponseObject(value, context)
    return UserFileDownloadResult(
        path = requiredCoreField<String>(json, "path", context),
        directory = requiredCoreField<String>(json, "directory", context),
        fileName = requiredCoreField<String>(json, "fileName", context),
        sizeBytes = coreLong(json, "sizeBytes", context, true),
        fromCache = requiredCoreField<Boolean>(json, "fromCache", context),
        downloadKey = requiredCoreField<String>(json, "downloadKey", context),
    )
}

fun sdkVersionFromJson(value: Any?): SdkVersion {
    val context = "SdkVersion"
    val json = coreResponseObject(value, context)
    return SdkVersion(
        version = requiredCoreField<String>(json, "version", context),
        runtime = json["runtime"]?.let { requiredCoreField<String>(json, "runtime", context) },
    )
}

fun ffiContractVersionFromJson(value: Any?): FfiContractVersion {
    val context = "FfiContractVersion"
    val json = coreResponseObject(value, context)
    return FfiContractVersion(
        version = requiredCoreField<String>(json, "version", context),
    )
}

fun dataRootResponseFromJson(value: Any?): DataRootResponse {
    val context = "DataRootResponse"
    val json = coreResponseObject(value, context)
    return DataRootResponse(
        dataRoot = requiredCoreField<String>(json, "dataRoot", context),
        developmentMode = json["developmentMode"]?.let { requiredCoreField<Boolean>(json, "developmentMode", context) },
        appId = json["appId"]?.let { requiredCoreField<String>(json, "appId", context) },
    )
}

fun currentUserIdResponseFromJson(value: Any?): CurrentUserIdResponse {
    val context = "CurrentUserIdResponse"
    val json = coreResponseObject(value, context)
    return CurrentUserIdResponse(
        userId = requiredCoreField<String>(json, "userId", context),
    )
}

fun readReceiptMembersPageFromJson(value: Any?): ReadReceiptMembersPage {
    val context = "ReadReceiptMembersPage"
    val json = coreResponseObject(value, context)
    return ReadReceiptMembersPage(
        conversationId = requiredCoreField<String>(json, "conversationId", context),
        serverMsgId = requiredCoreField<String>(json, "serverMsgId", context),
        available = requiredCoreField<Boolean>(json, "available", context),
        summary = json["summary"]?.let { messageReadSummaryFromJson(json["summary"]) },
        userIds = requiredCoreField<List<*>>(json, "userIds", context).map { it as? String ?: throw FlareSdkException("invalidParameter", "$context.userIds must contain strings", "wire.decode") },
        nextCursor = json["nextCursor"]?.let { requiredCoreField<String>(json, "nextCursor", context) },
        hasMore = requiredCoreField<Boolean>(json, "hasMore", context),
    )
}

fun createClientResponseFromJson(value: Any?): CreateClientResponse {
    val context = "CreateClientResponse"
    val json = coreResponseObject(value, context)
    return CreateClientResponse(handle = coreLong(json, "handle", context, true))
}

fun notificationSettingsReadFromJson(value: Any?): NotificationSettingsRead {
    val json = coreResponseObject(value, "NotificationSettingsRead")
    return NotificationSettingsRead(
        value = json["value"]?.let(::userNotificationSettingsFromJson),
        freshness = timelineFreshnessFromJson(json["freshness"]),
    )
}

fun notificationAlertPreferencesReadFromJson(value: Any?): NotificationAlertPreferencesRead {
    val json = coreResponseObject(value, "NotificationAlertPreferencesRead")
    return NotificationAlertPreferencesRead(
        value = json["value"]?.let(::notificationAlertPreferencesFromJson),
        freshness = timelineFreshnessFromJson(json["freshness"]),
    )
}

fun quietHoursToMap(value: QuietHours): Map<String, Any?> = buildMap {
    put("startMinute", value.startMinute)
    put("endMinute", value.endMinute)
    put("weekdays", value.weekdays)
    put("allowMentions", value.allowMentions)
}

fun notificationPreviewWireValue(value: NotificationPreview): String = when (value) {
    NotificationPreview.FULL -> "full"
    NotificationPreview.SENDER_ONLY -> "senderOnly"
    NotificationPreview.HIDDEN -> "hidden"
}

fun multiDeviceAlertPolicyWireValue(value: MultiDeviceAlertPolicy): String = when (value) {
    MultiDeviceAlertPolicy.DELAY -> "delay"
    MultiDeviceAlertPolicy.IMMEDIATE -> "immediate"
    MultiDeviceAlertPolicy.BADGE_ONLY -> "badgeOnly"
}

/** Items the update leaves alone are left out. */
fun updateUserNotificationSettingsRequestToMap(request: UpdateUserNotificationSettingsRequest): Map<String, Any?> = buildMap {
    request.quietHours?.let { put("quietHours", quietHoursToMap(it)) }
    put("clearQuietHours", request.clearQuietHours)
    request.preview?.let { put("preview", notificationPreviewWireValue(it)) }
    request.multiDevice?.let { put("multiDevice", multiDeviceAlertPolicyWireValue(it)) }
    request.sound?.let { put("sound", it) }
    request.vibration?.let { put("vibration", it) }
    put("baseSettingsVersion", request.baseSettingsVersion)
}

fun notificationPresentationFromJson(value: Any?): NotificationPresentation {
    val context = "NotificationPresentation"
    val json = mapValue(value)
    return NotificationPresentation(
        body = requiredStringField(json, "body", context),
        channel = requiredStringField(json, "channel", context),
        collapseId = requiredStringField(json, "collapseId", context),
        conversationId = requiredStringField(json, "conversationId", context),
        count = java.lang.Math.toIntExact(requiredLongField(json, "count", context)),
        messageId = requiredStringField(json, "messageId", context),
        seq = requiredLongField(json, "seq", context),
        sound = requiredBooleanField(json, "sound", context),
        vibrate = requiredBooleanField(json, "vibrate", context),
        threadId = requiredStringField(json, "threadId", context),
        title = requiredStringField(json, "title", context),
        route = optionalWireString(json, "route", context),
    )
}

fun userNotificationSettingsFromJson(value: Any?): UserNotificationSettings {
    val context = "UserNotificationSettings"
    val json = mapValue(value)
    return UserNotificationSettings(
        sound = requiredBooleanField(json, "sound", context),
        vibration = requiredBooleanField(json, "vibration", context),
        multiDevice = when (val wire = requiredStringField(json, "multiDevice", context)) {
            "delay" -> MultiDeviceAlertPolicy.DELAY
            "immediate" -> MultiDeviceAlertPolicy.IMMEDIATE
            "badgeOnly" -> MultiDeviceAlertPolicy.BADGE_ONLY
            else -> throw unknownWireValue(context, "multiDevice", wire)
        },
        preview = when (val wire = requiredStringField(json, "preview", context)) {
            "full" -> NotificationPreview.FULL
            "senderOnly" -> NotificationPreview.SENDER_ONLY
            "hidden" -> NotificationPreview.HIDDEN
            else -> throw unknownWireValue(context, "preview", wire)
        },
        quietHours = json["quietHours"]?.let {
            quietHoursFromJson(requiredWireObject(it, "$context.quietHours"))
        },
        settingsVersion = requiredLongField(json, "settingsVersion", context),
    )
}

fun quietHoursFromJson(value: Any?): QuietHours {
    val context = "QuietHours"
    val json = mapValue(value)
    return QuietHours(
        allowMentions = requiredBooleanField(json, "allowMentions", context),
        endMinute = java.lang.Math.toIntExact(requiredLongField(json, "endMinute", context)),
        startMinute = java.lang.Math.toIntExact(requiredLongField(json, "startMinute", context)),
        weekdays = java.lang.Math.toIntExact(requiredLongField(json, "weekdays", context)),
    )
}

private fun unknownWireValue(context: String, key: String, value: String): FlareSdkException =
    FlareSdkException(
        SdkErrorCodes.INVALIDPARAMETER,
        "$context.$key has an unknown value",
        operation = "wire.decode",
        details = mapOf("field" to "$context.$key", "value" to value),
    )

fun alertQuietHoursToMap(value: AlertQuietHours): Map<String, Any?> = mapOf(
    "enabled" to value.enabled,
    "startMinute" to value.startMinute,
    "endMinute" to value.endMinute,
    "weekdays" to value.weekdays,
    "allowMentions" to value.allowMentions,
)

fun notificationAlertPreferencesToMap(value: NotificationAlertPreferences): Map<String, Any?> = mapOf(
    "quietHours" to alertQuietHoursToMap(value.quietHours),
    "preview" to notificationPreviewWireValue(value.preview),
    "multiDevice" to multiDeviceAlertPolicyWireValue(value.multiDevice),
    "sound" to value.sound,
    "vibration" to value.vibration,
)

fun notificationAlertPreferencesFromJson(value: Any?): NotificationAlertPreferences {
    val context = "NotificationAlertPreferences"
    val json = requiredWireObject(value, context)
    val quiet = requiredWireObject(json["quietHours"], "$context.quietHours")
    return NotificationAlertPreferences(
        sound = requiredBooleanField(json, "sound", context),
        vibration = requiredBooleanField(json, "vibration", context),
        quietHours = AlertQuietHours(
            allowMentions = requiredBooleanField(quiet, "allowMentions", "AlertQuietHours"),
            enabled = requiredBooleanField(quiet, "enabled", "AlertQuietHours"),
            endMinute = java.lang.Math.toIntExact(requiredLongField(quiet, "endMinute", "AlertQuietHours")),
            startMinute = java.lang.Math.toIntExact(requiredLongField(quiet, "startMinute", "AlertQuietHours")),
            weekdays = java.lang.Math.toIntExact(requiredLongField(quiet, "weekdays", "AlertQuietHours")),
        ),
        preview = when (val wire = requiredStringField(json, "preview", context)) {
            "full" -> NotificationPreview.FULL
            "senderOnly" -> NotificationPreview.SENDER_ONLY
            "hidden" -> NotificationPreview.HIDDEN
            else -> throw unknownWireValue(context, "preview", wire)
        },
        multiDevice = when (val wire = requiredStringField(json, "multiDevice", context)) {
            "delay" -> MultiDeviceAlertPolicy.DELAY
            "immediate" -> MultiDeviceAlertPolicy.IMMEDIATE
            "badgeOnly" -> MultiDeviceAlertPolicy.BADGE_ONLY
            else -> throw unknownWireValue(context, "multiDevice", wire)
        },
    )
}

fun notificationAlertSaveResultFromJson(value: Any?): NotificationAlertSaveResult {
    val context = "NotificationAlertSaveResult"
    val json = requiredWireObject(value, context)
    return NotificationAlertSaveResult(
        value = notificationAlertPreferencesFromJson(json["value"]),
        saveFailed = requiredBooleanField(json, "saveFailed", context),
        superseded = requiredBooleanField(json, "superseded", context),
    )
}

private fun bytesMap(value: Any?): Map<String, ByteArray> =
    when (value) {
        is Map<*, *> -> value.entries.mapNotNull { (k, v) ->
            val bytes = when (v) {
                is ByteArray -> v
                is List<*> -> v.mapNotNull { item ->
                    when (item) {
                        is Number -> item.toInt().takeIf { it in 0..255 }?.toByte()
                        else -> null
                    }
                }.toByteArray()
                else -> null
            }
            bytes?.let { k.toString() to it }
        }.toMap()
        else -> emptyMap()
    }

fun messageContentTypeFromJson(value: Any?): MessageContentType = when (value) {
    is String -> MessageContentType.entries.firstOrNull { it.name.lowercase() == value.lowercase() }
        ?: throw FlareSdkException(
            SdkErrorCodes.INVALIDPARAMETER,
            "invalid message content type: ${value.ifBlank { "<empty>" }}",
            operation = "wire.message.decode",
            details = mapOf("field" to "content.contentType"),
        )
    else -> throw FlareSdkException(
        SdkErrorCodes.INVALIDPARAMETER,
        "invalid message content type: <empty>",
        operation = "wire.message.decode",
        details = mapOf("field" to "content.contentType"),
    )
}

fun messageContentDataFromJson(rawContent: Map<String, Any?>): Map<String, Any?> {
    return rawContent.filterKeys { key -> key != "contentType" && key != "messageType" }
}

private fun messageRetentionStateFromJson(value: Any): MessageRetentionState {
    val context = "MessageRetentionState"
    val json = requiredWireObject(value, context)
    val lifecycle = requiredStringField(json, "lifecycle", context)
    val visibility = requiredStringField(json, "contentVisibility", context)
    return MessageRetentionState(
        lifecycle = MessageRetentionLifecycle.entries.firstOrNull { it.name.lowercase() == lifecycle }
            ?: throw unknownWireValue(context, "lifecycle", lifecycle),
        contentVisibility = ContentVisibility.entries.firstOrNull { it.name.lowercase() == visibility }
            ?: throw unknownWireValue(context, "contentVisibility", visibility),
        firstTriggeredAt = optionalWireUnsigned(json, "firstTriggeredAt", context),
        expireAt = optionalWireUnsigned(json, "expireAt", context),
        expiredAt = optionalWireUnsigned(json, "expiredAt", context),
        purgedAt = optionalWireUnsigned(json, "purgedAt", context),
    )
}

private fun bodyLinkFromJson(json: Map<String, Any?>): BodyLink {
    val target = coreResponseObject(json["target"], "BodyLink.target")
    val activation = when (requiredCoreField<String>(target, "activation", "BodyLinkTarget")) {
        "direct" -> BodyLinkActivation.DIRECT
        "confirmHidden" -> BodyLinkActivation.CONFIRM_HIDDEN
        "confirmSuspicious" -> BodyLinkActivation.CONFIRM_SUSPICIOUS
        else -> throw FlareSdkException("invalidParameter", "Unknown BodyLinkTarget.activation", "wire.decode")
    }
    val range = json["range"]?.let {
        val map = coreResponseObject(it, "BodyLink.range")
        fun index(key: String): Int {
            val value = coreLong(map, key, "BodyLinkRange", unsigned = true)
            if (value > Int.MAX_VALUE) {
                throw FlareSdkException("invalidParameter", "BodyLinkRange.$key is out of range", "wire.decode")
            }
            return value.toInt()
        }
        BodyLinkRange(start = index("start"), length = index("length"))
    }
    return BodyLink(
        path = requiredStringField(json, "path", "BodyLink"),
        range = range,
        rawUrl = requiredStringField(json, "rawUrl", "BodyLink"),
        target = BodyLinkTarget(
            url = requiredCoreField(target, "url", "BodyLinkTarget"),
            host = requiredCoreField(target, "host", "BodyLinkTarget"),
            activation = activation,
        ),
    )
}

fun messageFromJson(value: Any?): Message {
    val json = value as? Map<String, Any?> ?: emptyMap()
    val rawContent = field(json, "content") as? Map<String, Any?>
    val content = rawContent?.let {
        MessageContent(
            contentType = messageContentTypeFromJson(it["contentType"]),
            data = messageContentDataFromJson(it),
        )
    }
    return Message(
        attributes = requiredStringMap(field(json, "attributes"), "attributes", "Message"),
        bodyLinks = json["bodyLinks"]?.let { requiredListOfMaps(it, "bodyLinks", "Message").map(::bodyLinkFromJson) },
        channelId = requiredStringField(json, "channelId", "Message"),
        clientCreatedAt = requiredLongField(json, "clientCreatedAt", "Message"),
        clientMsgId = requiredStringField(json, "clientMsgId", "Message"),
        content = content,
        conversationId = requiredStringField(json, "conversationId", "Message"),
        conversationSeq = requiredLongField(json, "conversationSeq", "Message"),
        conversationType = requiredLongField(json, "conversationType", "Message").toInt(),
        createdAt = requiredLongField(json, "createdAt", "Message"),
        extensions = bytesMap(field(json, "extensions")),
        isEdited = requiredBooleanField(json, "isEdited", "Message"),
        isRead = requiredBooleanField(json, "isRead", "Message"),
        isRecalled = requiredBooleanField(json, "isRecalled", "Message"),
        localState = messageLocalStateFromJson(field(json, "localState")),
        mentionAll = requiredBooleanField(json, "mentionAll", "Message"),
        mentionUsers = requiredStringList(field(json, "mentionUsers"), "mentionUsers", "Message"),
        messageType = requiredLongField(json, "messageType", "Message").toInt(),
        quotePreview = field(json, "quotePreview")?.toString(),
        reactions = requiredListOfMaps(field(json, "reactions"), "reactions", "Message").map(::reactionEntryFromJson),
        replyTo = field(json, "replyTo")?.toString(),
        retentionPolicy = optionalWireString(json, "retentionPolicy", "Message"),
        retentionState = field(json, "retentionState")?.let(::messageRetentionStateFromJson),
        threadId = field(json, "threadId")?.toString(),
        sender = requiredDisplayNameField(json, "sender", "Message"),
        senderAvatar = field(json, "senderAvatar")?.let(::stringValue).orEmpty(),
        senderAvatarLocalPath = field(json, "senderAvatarLocalPath")?.let(::stringValue),
        senderDisplayName = field(json, "senderDisplayName")?.let(::stringValue).orEmpty(),
        senderId = requiredStringField(json, "senderId", "Message"),
        senderName = field(json, "senderName")?.let(::stringValue).orEmpty(),
        serverId = field(json, "serverId")?.let(::stringValue).orEmpty(),
        source = requiredLongField(json, "source", "Message").toInt(),
        status = requiredLongField(json, "status", "Message").toInt(),
        textPreview = field(json, "textPreview")?.let(::stringValue).orEmpty(),
        updatedAt = requiredLongField(json, "updatedAt", "Message"),
        version = requiredLongField(json, "version", "Message"),
        timelineKey = field(json, "timelineKey")?.let(::stringValue).orEmpty(),
        timelineSortTs = requiredLongField(json, "timelineSortTs", "Message"),
        receipt = messageReceiptViewFromJson(field(json, "receipt")),
    )
}

fun sendAckFromJson(value: Any?): SendMessageResponse {
    val json = value as? Map<String, Any?> ?: emptyMap()
    return SendMessageResponse(
        ackId = requiredStringField(json, "ackId", "SendMessageResponse"),
        serverId = field(json, "serverId")?.let(::stringValue).orEmpty(),
        clientMsgId = requiredStringField(json, "clientMsgId", "SendMessageResponse"),
        conversationId = requiredStringField(json, "conversationId", "SendMessageResponse"),
        seq = requiredLongField(json, "seq", "SendMessageResponse"),
        timestamp = requiredLongField(json, "timestamp", "SendMessageResponse"),
        success = requiredBooleanField(json, "success", "SendMessageResponse"),
        stage = MessageSendStage.entries.firstOrNull { it.name.lowercase() == json["stage"] },
        errorCode = requiredLongField(json, "errorCode", "SendMessageResponse").toInt(),
        errorMessage = stringValue(field(json, "errorMessage")),
        errorDetail = field(json, "errorDetail")?.let(::sendErrorDetailFromJson),
    )
}

fun sendErrorDetailFromJson(value: Any?): SendErrorDetail {
    val json = requiredWireObject(value, "SendMessageResponse.errorDetail")
    return SendErrorDetail(
        code = wireInt(json, "code", "SendErrorDetail"),
        reason = requiredStringField(json, "reason", "SendErrorDetail"),
        message = requiredStringField(json, "message", "SendErrorDetail"),
        track = requiredStringField(json, "track", "SendErrorDetail"),
    )
}

fun messageActionAvailabilityRequestToMap(request: MessageActionAvailabilityRequest): Map<String, Any?> = buildMap {
    put("messageId", request.messageId)
    put("multiSelectMode", request.multiSelectMode)
    put("isPending", request.isPending)
    put("isFailed", request.isFailed)
    put("isPinned", request.isPinned)
    put("isConnected", request.isConnected)
}

fun messageActionAvailabilityFromJson(value: Any?): MessageActionAvailability {
    val json = requiredWireObject(value, "MessageActionAvailability")
    val c = "MessageActionAvailability"
    return MessageActionAvailability(
        canReply = requiredBooleanField(json, "canReply", c),
        canForward = requiredBooleanField(json, "canForward", c),
        canCopy = requiredBooleanField(json, "canCopy", c),
        canEdit = requiredBooleanField(json, "canEdit", c),
        canDelete = requiredBooleanField(json, "canDelete", c),
        canRecall = requiredBooleanField(json, "canRecall", c),
        canPin = requiredBooleanField(json, "canPin", c),
        canUnpin = requiredBooleanField(json, "canUnpin", c),
        canReact = requiredBooleanField(json, "canReact", c),
        canMultiSelect = requiredBooleanField(json, "canMultiSelect", c),
        canSave = requiredBooleanField(json, "canSave", c),
        canResend = requiredBooleanField(json, "canResend", c),
    )
}

fun conversationVersionFromJson(value: Any?): ConversationVersion {
    val json = mapValue(value)
    return ConversationVersion(
        conversationId = requiredStringField(json, "conversationId", "ConversationVersion"),
        version = requiredLongField(json, "version", "ConversationVersion"),
    )
}

fun syncConversationSummariesResponseFromJson(value: Any?): SyncConversationSummariesResponse {
    val json = mapValue(value)
    return SyncConversationSummariesResponse(
        changedConversations = requiredListOfMaps(
            field(json, "changedConversations"),
            "changedConversations",
            "SyncConversationSummariesResponse",
        ).map(::conversationVersionFromJson),
    )
}

fun listConversationsResponseFromJson(value: Any?): ListConversationsResponse {
    val json = value as? Map<String, Any?> ?: emptyMap()
    return ListConversationsResponse(
        conversations = requiredListOfMaps(
            field(json, "conversations"),
            "conversations",
            "ListConversationsResponse",
        ).map(::conversationFromJson),
        freshness = timelineFreshnessFromJson(field(json, "freshness")),
    )
}

internal fun timelineFreshnessFromJson(value: Any?): TimelineFreshness {
    val json = mapValue(value)
    return TimelineFreshness(
        firstSyncComplete = field(json, "firstSyncComplete") as? Boolean ?: false,
        lastSyncedAt = optionalWireUnsigned(json, "lastSyncedAt", "TimelineFreshness"),
        localVersion = optionalWireUnsigned(json, "localVersion", "TimelineFreshness"),
    )
}

fun homeTimelineSnapshotFromJson(value: Any?): HomeTimelineSnapshot {
    val json = mapValue(value)
    return HomeTimelineSnapshot(
        freshness = timelineFreshnessFromJson(field(json, "freshness")),
        conversations = requiredListOfMaps(
            field(json, "conversations"),
            "conversations",
            "HomeTimelineSnapshot",
        ).map(::conversationFromJson),
        syncState = timelineSyncStateFromJson(field(json, "syncState")),
        totalUnread = requiredLongField(json, "totalUnread", "HomeTimelineSnapshot"),
    )
}

fun conversationTimelineSnapshotFromJson(value: Any?): ConversationTimelineSnapshot {
    val json = mapValue(value)
    val conversationRaw = field(json, "conversation")
    return ConversationTimelineSnapshot(
        freshness = timelineFreshnessFromJson(field(json, "freshness")),
        conversation = if (conversationRaw is Map<*, *>) conversationFromJson(mapValue(conversationRaw)) else null,
        hasMore = requiredBooleanField(json, "hasMore", "ConversationTimelineSnapshot"),
        messages = requiredListOfMaps(
            field(json, "messages"),
            "messages",
            "ConversationTimelineSnapshot",
        ).map(::messageFromJson),
    )
}

fun conversationFromJson(json: Map<String, Any?>): Conversation {
    val typeRaw = field(json, "conversationType")
    val rawType = if (typeRaw is String) typeRaw.trim() else ""
    val conversationType = when (rawType) {
        "unspecified" -> ConversationType.UNSPECIFIED
        "single" -> ConversationType.SINGLE
        "group" -> ConversationType.GROUP
        "ai" -> ConversationType.AI
        "system" -> ConversationType.SYSTEM
        "customer" -> ConversationType.CUSTOMER
        "temp" -> ConversationType.TEMP
        "channel" -> ConversationType.CHANNEL
        "broadcast" -> ConversationType.BROADCAST
        else -> throw FlareSdkException(
            SdkErrorCodes.INVALIDPARAMETER,
            "invalid conversation type: ${rawType.ifEmpty { "<empty>" }}",
            operation = "wire.conversation.decode",
            details = mapOf("field" to "conversationType"),
        )
    }
    return Conversation(
        avatarLocalPath = field(json, "avatarLocalPath")?.let(::stringValue),
        avatarUrl = field(json, "avatarUrl")?.let(::stringValue).orEmpty(),
        badge = field(json, "badge")?.toString(),
        businessType = field(json, "businessType")?.let(::stringValue).orEmpty(),
        channelId = requiredStringField(json, "channelId", "Conversation"),
        conversationId = requiredStringField(json, "conversationId", "Conversation"),
        conversationType = conversationType,
        createdAt = requiredLongField(json, "createdAt", "Conversation"),
        description = field(json, "description")?.toString(),
        displayName = field(json, "displayName")?.let(::stringValue).orEmpty(),
        draft = field(json, "draft")?.toString(),
        ext = requiredStringMap(field(json, "ext"), "ext", "Conversation"),
        isArchived = requiredBooleanField(json, "isArchived", "Conversation"),
        isMentionOnly = field(json, "isMentionOnly") as? Boolean,
        isMuted = requiredBooleanField(json, "isMuted", "Conversation"),
        isPinned = requiredBooleanField(json, "isPinned", "Conversation"),
        lastMessage = messagePreviewFromJson(field(json, "lastMessage")),
        lastMessageAt = field(json, "lastMessageAt")?.let { intValue(it) },
        lastMessageId = field(json, "lastMessageId")?.toString(),
        lastMessagePreview = field(json, "lastMessagePreview")?.toString(),
        lastReadSeq = requiredLongField(json, "lastReadSeq", "Conversation"),
        lastSenderAvatarUrl = field(json, "lastSenderAvatarUrl")?.let(::stringValue).orEmpty(),
        lastSenderId = field(json, "lastSenderId")?.toString(),
        lastSenderNickname = field(json, "lastSenderNickname")?.let(::stringValue).orEmpty(),
        lastSender = displayNameFromJson(field(json, "lastSender")),
        maxSeq = requiredLongField(json, "maxSeq", "Conversation"),
        memberPreview = requiredListOfMaps(field(json, "memberPreview"), "memberPreview", "Conversation").map(::conversationParticipantFromJson),
        membersCount = requiredLongField(json, "membersCount", "Conversation").toInt(),
        mentionCount = requiredLongField(json, "mentionCount", "Conversation").toInt(),
        mentionMe = requiredBooleanField(json, "mentionMe", "Conversation"),
        notifyAll = field(json, "notifyAll") as? Boolean ?: false,
        participantVersion = requiredLongField(json, "participantVersion", "Conversation"),
        participants = requiredListOfMaps(field(json, "participants"), "participants", "Conversation").map(::conversationParticipantFromJson),
        peerReadSeq = requiredLongField(json, "peerReadSeq", "Conversation"),
        remark = field(json, "remark")?.toString(),
        role = field(json, "role")?.toString(),
        title = requiredDisplayNameField(json, "title", "Conversation"),
        unreadCount = requiredLongField(json, "unreadCount", "Conversation").toInt(),
        unreadState = conversationUnreadStateFromJson(field(json, "unreadState")),
        updatedAt = requiredLongField(json, "updatedAt", "Conversation"),
        updatedAtTs = field(json, "updatedAtTs")?.let { intValue(it) },
        version = requiredLongField(json, "version", "Conversation"),
        visibleAfterSeq = requiredLongField(json, "visibleAfterSeq", "Conversation"),
    )
}

fun listMessagesResponseFromJson(value: Any?): ListMessagesResponse {
    val json = value as? Map<String, Any?> ?: emptyMap()
    return ListMessagesResponse(
        messages = requiredListOfMaps(
            field(json, "messages"),
            "messages",
            "ListMessagesResponse",
        ).map(::messageFromJson),
        freshness = timelineFreshnessFromJson(field(json, "freshness")),
    )
}

fun viewSnapshotFromJson(value: Any?): ViewSnapshot {
    val json = mapValue(value)
    return ViewSnapshot(
        viewType = viewTypeFromJson(field(json, "viewType"), "ViewSnapshot"),
        data = mapValue(field(json, "data")),
    )
}

fun viewTypeFromJson(value: Any?, context: String): String {
    val raw = if (value is String) value.trim() else ""
    return when (raw) {
        "timeline", "conversationList" -> raw
        else -> throw FlareSdkException(
            SdkErrorCodes.INVALIDPARAMETER,
            "invalid view type: ${raw.ifEmpty { "<empty>" }}",
            operation = "wire.view.decode",
            details = mapOf("field" to "$context.viewType"),
        )
    }
}

fun viewOpenResponseFromJson(value: Any?): ViewOpenResponse {
    val json = mapValue(value)
    return ViewOpenResponse(
        viewId = requiredStringField(json, "viewId", "ViewOpenResponse"),
        revision = requiredLongField(json, "revision", "ViewOpenResponse"),
        snapshot = viewSnapshotFromJson(field(json, "snapshot")),
    )
}

/** Decodes `ViewSnapshot.data` of a timeline view. */
fun timelineViewSnapshotFromJson(value: Any?): TimelineViewSnapshot {
    val json = mapValue(value)
    val anchorKey = field(json, "anchorKey") as? String
    return TimelineViewSnapshot(
        freshness = field(json, "freshness")?.let(::timelineFreshnessFromJson),
        conversation = field(json, "conversation")?.let { conversationFromJson(mapValue(it)) },
        messages = requiredListOfMaps(field(json, "messages"), "messages", "TimelineViewSnapshot").map(::messageFromJson),
        hasOlder = requiredBooleanField(json, "hasOlder", "TimelineViewSnapshot"),
        hasNewer = requiredBooleanField(json, "hasNewer", "TimelineViewSnapshot"),
        attachedToLatest = requiredBooleanField(json, "attachedToLatest", "TimelineViewSnapshot"),
        anchorKey = anchorKey?.takeIf { it.isNotBlank() },
    )
}

fun timelineViewPageResponseFromJson(value: Any?): TimelineViewPageResponse {
    val json = mapValue(value)
    return TimelineViewPageResponse(
        viewId = requiredStringField(json, "viewId", "TimelineViewPageResponse"),
        loadedCount = requiredLongField(json, "loadedCount", "TimelineViewPageResponse").toInt(),
        revision = requiredLongField(json, "revision", "TimelineViewPageResponse"),
    )
}

fun viewDeltaOpKindFromJson(value: Any?): String {
    val raw = if (value is String) value.trim() else ""
    return when (raw) {
        "insert", "update", "remove", "move" -> raw
        else -> throw FlareSdkException(
            SdkErrorCodes.INVALIDPARAMETER,
            "invalid view delta op: ${raw.ifEmpty { "<empty>" }}",
            operation = "wire.view.decode",
            details = mapOf("field" to "ViewDeltaOp.op"),
        )
    }
}

fun viewDeltaOpFromJson(value: Any?): ViewDeltaOp {
    val json = mapValue(value)
    val fromIndex = field(json, "fromIndex")
    val item = field(json, "item")
    if (item != null && item !is Map<*, *>) {
        throw FlareSdkException(
            SdkErrorCodes.INVALIDPARAMETER,
            "ViewDeltaOp.item must be an object",
            operation = "wire.view.decode",
            details = mapOf("field" to "ViewDeltaOp.item", "expected" to "object"),
        )
    }
    return ViewDeltaOp(
        op = viewDeltaOpKindFromJson(field(json, "op")),
        key = requiredStringField(json, "key", "ViewDeltaOp"),
        index = requiredLongField(json, "index", "ViewDeltaOp").toInt(),
        fromIndex = fromIndex?.let { requiredLongField(json, "fromIndex", "ViewDeltaOp").toInt() },
        item = item?.let(::mapValue),
    )
}

private fun viewDeltaRowKeys(value: Any?, field: String): List<String> {
    val list = value as? List<*>
    if (list == null || list.any { it !is String }) {
        throw FlareSdkException(
            SdkErrorCodes.INVALIDPARAMETER,
            "ViewDelta.$field must be a list of row keys",
            operation = "wire.view.decode",
            details = mapOf("field" to "ViewDelta.$field", "expected" to "string[]"),
        )
    }
    return list.map { it as String }
}

/**
 * Timeline deltas use the message `timelineKey` (server ID for confirmed rows;
 * ACK migrates the local row identity): remove, upsert in place, prepend, append, then reorder
 * when present. Conversation-list deltas keep the indexed `ops`.
 */
fun viewDeltaFromJson(value: Any?): ViewDelta {
    val json = mapValue(value)
    val viewType = viewTypeFromJson(field(json, "viewType"), "ViewDelta")
    if (viewType == "conversationList") {
        return ViewDelta(
            viewType = viewType,
            ops = requiredListOfMaps(field(json, "ops"), "ops", "ViewDelta").map(::viewDeltaOpFromJson),
            totalUnread = field(json, "totalUnread")?.let(::intValue),
            syncState = field(json, "syncState")?.let(::stringValue),
        )
    }
    fun rows(name: String): List<Message> =
        field(json, name)?.let { requiredListOfMaps(it, name, "ViewDelta").map(::messageFromJson) } ?: emptyList()
    return ViewDelta(
        viewType = viewType,
        prepend = rows("prepend"),
        append = rows("append"),
        upsert = rows("upsert"),
        remove = field(json, "remove")?.let { viewDeltaRowKeys(it, "remove") } ?: emptyList(),
        reorder = field(json, "reorder")?.let { viewDeltaRowKeys(it, "reorder") },
        hasOlder = field(json, "hasOlder") as? Boolean ?: false,
        hasNewer = field(json, "hasNewer") as? Boolean ?: false,
        attachedToLatest = field(json, "attachedToLatest") as? Boolean ?: false,
        conversation = field(json, "conversation")?.let { conversationFromJson(mapValue(it)) },
    )
}

fun viewUpdateFromJson(value: Any?): ViewUpdate {
    val json = mapValue(value)
    val kind = when (val raw = stringValue(field(json, "kind"))) {
        "snapshot", "delta" -> raw
        else -> throw FlareSdkException(
            SdkErrorCodes.INVALIDPARAMETER,
            "invalid view update kind: ${if (raw.isEmpty()) "<empty>" else raw}",
            operation = "event.decode",
            details = mapOf("field" to "kind"),
        )
    }
    return ViewUpdate(
        viewId = requiredStringField(json, "viewId", "ViewUpdate"),
        revision = requiredLongField(json, "revision", "ViewUpdate"),
        kind = kind,
        snapshot = if (kind == "delta") null else viewSnapshotFromJson(field(json, "snapshot")),
        delta = if (kind == "delta") viewDeltaFromJson(field(json, "delta")) else null,
    )
}

fun closeViewResponseFromJson(value: Any?): CloseViewResponse {
    val json = mapValue(value)
    return CloseViewResponse(closed = requiredBooleanField(json, "closed", "CloseViewResponse"))
}


// Plugin host profile, plugin upgrades and host capabilities.


fun messageKeyToMap(request: MessageKey): Map<String, Any?> = mapOf(
    "conversationId" to request.conversationId,
    "senderId" to request.senderId,
    "clientMsgId" to request.clientMsgId,
)

fun mediaUploadRecoveryRequestToMap(request: MediaUploadRecoveryRequest): Map<String, Any?> = mapOf(
    "sourceKind" to request.sourceKind,
)

fun mediaTransferRequestToMap(request: MediaTransferRequest): Map<String, Any?> = mapOf(
    "transferId" to request.transferId,
)

fun mediaUploadRecoveryFromJson(value: Any?): MediaUploadRecovery {
    val json = mapValue(value)
    return MediaUploadRecovery(
        sameSession = requiredBooleanField(json, "sameSession", "MediaUploadRecovery"),
        afterRestart = requiredBooleanField(json, "afterRestart", "MediaUploadRecovery"),
        requiresSourceReselection = requiredBooleanField(json, "requiresSourceReselection", "MediaUploadRecovery"),
    )
}

fun mediaTransferCancellationFromJson(value: Any?): MediaTransferCancellation {
    val json = mapValue(value)
    return MediaTransferCancellation(
        cancelled = requiredBooleanField(json, "cancelled", "MediaTransferCancellation"),
    )
}

fun messageLookupResponseFromJson(value: Any?): MessageLookupResponse {
    val json = requiredWireObject(value, "MessageLookupResponse")
    return MessageLookupResponse(
        message = json["message"]?.let(::messageFromJson),
        freshness = timelineFreshnessFromJson(json["freshness"]),
    )
}

fun conversationLookupResponseFromJson(value: Any?): ConversationLookupResponse {
    val json = requiredWireObject(value, "ConversationLookupResponse")
    return ConversationLookupResponse(
        conversation = json["conversation"]?.let { conversationFromJson(requiredWireObject(it, "ConversationLookupResponse.conversation")) },
        freshness = timelineFreshnessFromJson(json["freshness"]),
    )
}

fun conversationMemberRequestToMap(request: ConversationMemberRequest): Map<String, Any?> = mapOf(
    "conversationId" to request.conversationId,
    "user" to mapOf("userId" to request.user.userId),
)

fun conversationMemberResponseFromJson(value: Any?): ConversationMemberResponse {
    val json = requiredWireObject(value, "ConversationMemberResponse")
    return ConversationMemberResponse(
        member = json["member"]?.let(::conversationParticipantFromJson),
        freshness = timelineFreshnessFromJson(json["freshness"]),
    )
}

fun confirmationRequestToMap(request: ConfirmationRequest): Map<String, Any?> = mapOf(
    "conversationId" to request.conversationId,
    "senderId" to request.senderId,
    "clientMsgId" to request.clientMsgId,
    "timeoutMs" to request.timeoutMs,
)

fun sendConfirmationFromJson(value: Any?): SendConfirmation {
    val context = "SendConfirmation"
    val json = requiredWireObject(value, context)
    return when (requiredStringField(json, "state", context)) {
        "persisted" -> {
            val sequence = field(json, "conversationSeq")
            if (sequence is Float || sequence is Double) {
                throw FlareSdkException("invalidParameter", "$context.conversationSeq must be an exact integer", "wire.decode")
            }
            SendConfirmation(
                state = SendConfirmationState.PERSISTED,
                serverId = requiredStringField(json, "serverId", context),
                conversationSeq = requiredLongField(json, "conversationSeq", context),
            )
        }
        "failed" -> SendConfirmation(
            state = SendConfirmationState.FAILED,
            reason = requiredStringField(json, "reason", context),
        )
        else -> throw FlareSdkException("invalidParameter", "$context.state is unknown", "wire.decode")
    }
}

fun forwardMessagesRequestToMap(request: ForwardMessagesRequest): Map<String, Any?> = buildMap {
    put("targetIds", request.targetIds)
    put("sourceMessageIds", request.sourceMessageIds)
    request.merge?.let { put("merge", it) }
    request.forwardTitle?.let { put("forwardTitle", it) }
    request.deliveredKeys?.let { put("deliveredKeys", it) }
}

fun forwardMessagesResponseFromJson(value: Any?): ForwardMessagesResponse {
    val json = mapValue(value)
    val refusal = json["refusal"]?.let { raw ->
        val refusal = requiredWireObject(raw, "ForwardMessagesResponse.refusal")
        ForwardRefusal(
            scope = when (val scope = requiredStringField(refusal, "scope", "ForwardRefusal")) {
                "some" -> ForwardRefusalScope.SOME
                "all" -> ForwardRefusalScope.ALL
                else -> throw FlareSdkException(
                    SdkErrorCodes.INVALIDPARAMETER,
                    "ForwardRefusal.scope has an unknown value",
                    operation = "wire.decode",
                    details = mapOf("field" to "ForwardRefusal.scope", "expected" to "ForwardRefusalScope", "actual" to scope),
                )
            },
            messageIds = requiredStringList(refusal["messageIds"], "messageIds", "ForwardRefusal"),
        )
    }
    return ForwardMessagesResponse(
        failedTargetIds = requiredStringList(json["failedTargetIds"], "failedTargetIds", "ForwardMessagesResponse"),
        deliveredKeys = requiredStringList(json["deliveredKeys"], "deliveredKeys", "ForwardMessagesResponse"),
        refusal = refusal,
    )
}

private fun wireInt(json: Map<String, Any?>, key: String, context: String): Int {
    val value = requiredSignedLongField(json, key, context)
    if (value < Int.MIN_VALUE || value > Int.MAX_VALUE) {
        throw FlareSdkException(
            SdkErrorCodes.INVALIDPARAMETER,
            "$context.$key is out of range",
            operation = "wire.decode",
            details = mapOf("field" to "$context.$key", "expected" to "int32"),
        )
    }
    return value.toInt()
}

private fun wireDouble(json: Map<String, Any?>, key: String, context: String): Double {
    val value = field(json, key)
    if (value is Number) return value.toDouble()
    throw FlareSdkException(
        SdkErrorCodes.INVALIDPARAMETER,
        "$context.$key must be a number",
        operation = "wire.decode",
        details = mapOf("field" to "$context.$key", "expected" to "number"),
    )
}

private fun presenceDisplayValue(json: Map<String, Any?>, context: String): PresenceDisplay? =
    when (val raw = field(json, "display")) {
        null -> null
        "online" -> PresenceDisplay.ONLINE
        "busy" -> PresenceDisplay.BUSY
        "away" -> PresenceDisplay.AWAY
        "offline" -> PresenceDisplay.OFFLINE
        else -> throw FlareSdkException(
            SdkErrorCodes.INVALIDPARAMETER,
            "$context.display has an unknown value",
            operation = "wire.decode",
            details = mapOf("field" to "$context.display", "expected" to "PresenceDisplay", "actual" to raw.toString()),
        )
    }

/** The core projects it on every conversation read, so a missing or malformed one is a wire error. */
fun conversationUnreadStateFromJson(value: Any?): ConversationUnreadState {
    val context = "ConversationUnreadState"
    val json = requiredWireObject(value, context)
    return ConversationUnreadState(
        unreadCount = wireInt(json, "unreadCount", context),
        mentionCount = wireInt(json, "mentionCount", context),
        mentionMe = requiredBooleanField(json, "mentionMe", context),
        lastReadSeq = requiredLongField(json, "lastReadSeq", context),
        maxSeq = requiredLongField(json, "maxSeq", context),
        hasUnread = requiredBooleanField(json, "hasUnread", context),
        needsAttention = requiredBooleanField(json, "needsAttention", context),
    )
}

fun deviceConnectionQualityFromJson(value: Any?): DeviceConnectionQuality {
    val context = "DeviceConnectionQuality"
    val json = requiredWireObject(value, context)
    return DeviceConnectionQuality(
        rttMs = requiredSignedLongField(json, "rttMs", context),
        packetLossRate = wireDouble(json, "packetLossRate", context),
        lastMeasuredAt = requiredSignedLongField(json, "lastMeasuredAt", context),
        networkType = requiredStringField(json, "networkType", context),
        signalStrength = wireInt(json, "signalStrength", context),
    )
}

fun devicePresenceFromJson(value: Any?): DevicePresence {
    val context = "DevicePresence"
    val json = requiredWireObject(value, context)
    return DevicePresence(
        deviceId = requiredStringField(json, "deviceId", context),
        platform = requiredStringField(json, "platform", context),
        model = requiredStringField(json, "model", context),
        osVersion = requiredStringField(json, "osVersion", context),
        lastActiveTimeMs = requiredSignedLongField(json, "lastActiveTimeMs", context),
        priority = wireInt(json, "priority", context),
        tokenVersion = requiredSignedLongField(json, "tokenVersion", context),
        connectionQuality = field(json, "connectionQuality")?.let(::deviceConnectionQualityFromJson),
        conversationId = requiredStringField(json, "conversationId", context),
        gatewayId = requiredStringField(json, "gatewayId", context),
        serverId = requiredStringField(json, "serverId", context),
    )
}

fun userPresenceFromJson(value: Any?): UserPresence {
    val context = "UserPresence"
    val json = requiredWireObject(value, context)
    val freshness = mapValue(json["freshness"])
    return UserPresence(
        userId = requiredStringField(json, "userId", context),
        isOnline = requiredBooleanField(json, "isOnline", context),
        status = requiredStringField(json, "status", context),
        lastSeenMs = requiredSignedLongField(json, "lastSeenMs", context),
        devices = requiredListOfMaps(json["devices"], "devices", context).map(::devicePresenceFromJson),
        display = presenceDisplayValue(json, context),
        freshness = PresenceFreshness(
            localVersion = optionalWireUnsigned(freshness, "localVersion", "PresenceFreshness"),
            lastSyncedAt = optionalWireSignedLong(freshness, "lastSyncedAt", "PresenceFreshness"),
            firstSyncComplete = field(freshness, "firstSyncComplete") as? Boolean ?: false,
        ),
    )
}

fun batchGetUserPresenceResponseFromJson(value: Any?): BatchGetUserPresenceResponse {
    val context = "BatchGetUserPresenceResponse"
    val json = requiredWireObject(value, context)
    return BatchGetUserPresenceResponse(
        presences = requiredListOfMaps(json["presences"], "presences", context).map(::userPresenceFromJson),
    )
}

fun saveMessageMediaRequestToMap(request: SaveMessageMediaRequest): Map<String, Any?> = buildMap {
    put("messageId", request.messageId)
    request.imageIndex?.let { put("imageIndex", it) }
    request.targetDirectory?.let { put("targetDirectory", it) }
}

fun mediaSavedKeyRequestToMap(request: MediaSavedKeyRequest): Map<String, Any?> = mapOf(
    "messageId" to request.messageId,
)

fun mediaSavePlanItemFromJson(value: Any?): MediaSavePlanItem {
    val context = "MediaSavePlanItem"
    val json = requiredWireObject(value, context)
    return MediaSavePlanItem(
        fileId = optionalWireString(json, "fileId", context),
        url = optionalWireString(json, "url", context),
        fileName = requiredStringField(json, "fileName", context),
        downloadKey = requiredStringField(json, "downloadKey", context),
        kind = when (val kind = requiredStringField(json, "kind", context)) {
            "image" -> MediaSaveKind.IMAGE
            "video" -> MediaSaveKind.VIDEO
            "audio" -> MediaSaveKind.AUDIO
            "file" -> MediaSaveKind.FILE
            else -> throw FlareSdkException(
                SdkErrorCodes.INVALIDPARAMETER,
                "$context.kind has an unknown value",
                operation = "wire.decode",
                details = mapOf("field" to "$context.kind", "expected" to "MediaSaveKind", "actual" to kind),
            )
        },
    )
}

fun mediaSavePlanResponseFromJson(value: Any?): MediaSavePlanResponse {
    val context = "MediaSavePlanResponse"
    val json = requiredWireObject(value, context)
    return MediaSavePlanResponse(
        items = requiredListOfMaps(json["items"], "items", context).map(::mediaSavePlanItemFromJson),
    )
}

fun savedMediaFileFromJson(value: Any?): SavedMediaFile {
    val context = "SavedMediaFile"
    val json = requiredWireObject(value, context)
    return SavedMediaFile(
        path = requiredStringField(json, "path", context),
        directory = requiredStringField(json, "directory", context),
        fileName = requiredStringField(json, "fileName", context),
        sizeBytes = requiredLongField(json, "sizeBytes", context),
        fromCache = requiredBooleanField(json, "fromCache", context),
        downloadKey = requiredStringField(json, "downloadKey", context),
    )
}

fun saveMessageMediaResponseFromJson(value: Any?): SaveMessageMediaResponse {
    val context = "SaveMessageMediaResponse"
    val json = requiredWireObject(value, context)
    return SaveMessageMediaResponse(
        saved = requiredListOfMaps(json["saved"], "saved", context).map(::savedMediaFileFromJson),
    )
}

fun mediaSavedKeyResponseFromJson(value: Any?): MediaSavedKeyResponse {
    val context = "MediaSavedKeyResponse"
    return MediaSavedKeyResponse(downloadKey = optionalWireString(requiredWireObject(value, context), "downloadKey", context))
}

private fun attachmentSourceWireValue(value: AttachmentSource): String = when (value) {
    AttachmentSource.PASTE -> "paste"
    AttachmentSource.DROP -> "drop"
    AttachmentSource.SELECTION -> "selection"
}

private fun attachmentCandidateToMap(candidate: AttachmentCandidate): Map<String, Any?> = buildMap {
    put("name", candidate.name)
    candidate.mimeType?.let { put("mimeType", it) }
    put("sizeBytes", candidate.sizeBytes)
    put("headerBase64", candidate.headerBase64)
    put("source", attachmentSourceWireValue(candidate.source))
}

fun planAttachmentsRequestToMap(request: PlanAttachmentsRequest): Map<String, Any?> = mapOf(
    "candidates" to request.candidates.map(::attachmentCandidateToMap),
)

fun copyableImageRequestToMap(request: CopyableImageRequest): Map<String, Any?> = buildMap {
    put("messageId", request.messageId)
    request.imageIndex?.let { put("imageIndex", it) }
    request.quoted?.let { put("quoted", it) }
}

private fun wireUnsignedIntValue(value: Any?, field: String): Int {
    val number = when (value) {
        is Byte -> value.toLong()
        is Short -> value.toLong()
        is Int -> value.toLong()
        is Long -> value
        is Float -> if (value.isFinite() && value >= 0 && value % 1.0f == 0.0f) value.toLong() else null
        is Double -> if (value.isFinite() && value >= 0 && value % 1.0 == 0.0) value.toLong() else null
        else -> null
    }
    if (number == null || number < 0 || number > Int.MAX_VALUE) {
        throw FlareSdkException(
            SdkErrorCodes.INVALIDPARAMETER,
            "$field must be an unsigned integer",
            operation = "wire.decode",
            details = mapOf("field" to field, "expected" to "uint32"),
        )
    }
    return number.toInt()
}

private fun attachmentPlanMessageFromJson(value: Any?): AttachmentPlanMessage {
    val context = "AttachmentPlanMessage"
    val json = requiredWireObject(value, context)
    return AttachmentPlanMessage(
        index = wireUnsignedIntValue(json["index"], "$context.index"),
        kind = when (val kind = requiredStringField(json, "kind", context)) {
            "video" -> AttachmentMessageKind.VIDEO
            "file" -> AttachmentMessageKind.FILE
            else -> throw unknownWireValue(context, "kind", kind)
        },
    )
}

private fun attachmentRejectionFromJson(value: Any?): AttachmentRejection {
    val context = "AttachmentRejection"
    val json = requiredWireObject(value, context)
    return AttachmentRejection(
        index = wireUnsignedIntValue(json["index"], "$context.index"),
        reasonCode = requiredStringField(json, "reasonCode", context),
        limit = json["limit"]?.let { wireUnsignedIntValue(it, "$context.limit") },
    )
}

fun attachmentPlanFromJson(value: Any?): AttachmentPlan {
    val context = "AttachmentPlan"
    val json = requiredWireObject(value, context)
    val albumRaw = json["album"] as? List<*> ?: throw FlareSdkException(
        SdkErrorCodes.INVALIDPARAMETER,
        "$context.album must be an array",
        operation = "wire.decode",
        details = mapOf("field" to "$context.album", "expected" to "array"),
    )
    return AttachmentPlan(
        album = albumRaw.mapIndexed { idx, item -> wireUnsignedIntValue(item, "$context.album[$idx]") },
        messages = requiredListOfMaps(json["messages"], "messages", context).map(::attachmentPlanMessageFromJson),
        rejected = requiredListOfMaps(json["rejected"], "rejected", context).map(::attachmentRejectionFromJson),
    )
}

fun copyableImageResponseFromJson(value: Any?): CopyableImageResponse {
    val context = "CopyableImageResponse"
    val json = requiredWireObject(value, context)
    return CopyableImageResponse(
        pngBase64 = requiredStringField(json, "pngBase64", context),
        width = wireUnsignedIntValue(json["width"], "$context.width"),
        height = wireUnsignedIntValue(json["height"], "$context.height"),
    )
}
