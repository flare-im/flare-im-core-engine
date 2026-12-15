package com.flare.im.adapter.codec

import com.flare.im.bridge.FlareSdkException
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
