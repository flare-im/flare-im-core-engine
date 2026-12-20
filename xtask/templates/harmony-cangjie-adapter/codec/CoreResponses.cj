package flare_core_harmony_cangjie_sdk.adapter

import encoding.json.JsonObject as CjJsonObject
import encoding.json.JsonValue as CjJsonValue
import flare_core_harmony_cangjie_sdk.model.*

// GENERATED. Do not edit by hand.

private func coreValue(object: CjJsonObject, key: String): CjJsonValue {
    return match (object.get(key)) {
        case Some(value) => value
        case None => throw Exception("SDK response requires ${key}")
    }
}

private func optionalCoreValue(object: CjJsonObject, key: String): ?CjJsonValue {
    return match (object.get(key)) {
        case Some(value) => if (value.toJsonString() == "null") { None } else { Some(value) }
        case None => None
    }
}

private func coreUInt(value: CjJsonValue): UInt64 {
    let v = value.asInt().getValue()
    if (v < 0) { throw Exception("SDK response requires an unsigned integer") }
    return UInt64(v)
}

private func coreStrings(value: CjJsonValue): Array<String> {
    let items = value.asArray().getItems()
    return Array<String>(items.size, { index => items[index].asString().getValue() })
}

private func copyImageUInt32(value: CjJsonValue): UInt32 {
    let size = coreUInt(value)
    if (size > 0xffffffff) { throw Exception("SDK response exceeds UInt32") }
    return UInt32(size)
}

public func attachmentPlanFromJson(raw: String): AttachmentPlan {
    let json = wireDecodeResponseObject(jsonObjectFromRaw(raw))
    return AttachmentPlan(
        album: coreValue(json, "album").asArray().toJsonString(),
        messages: coreValue(json, "messages").asArray().toJsonString(),
        rejected: coreValue(json, "rejected").asArray().toJsonString()
    )
}

public func copyableImageResponseFromJson(raw: String): CopyableImageResponse {
    let json = wireDecodeResponseObject(jsonObjectFromRaw(raw))
    return CopyableImageResponse(
        pngBase64: coreValue(json, "pngBase64").asString().getValue(),
        width: copyImageUInt32(coreValue(json, "width")),
        height: copyImageUInt32(coreValue(json, "height"))
    )
}

private func coreSummary(value: CjJsonValue): MessageReadSummary {
    return match (messageReadSummaryFromValue(value)) {
        case Some(summary) => summary
        case None => throw Exception("SDK response requires a valid read summary")
    }
}

public func openedMessageFromJson(raw: String): OpenedMessage {
    let json = wireDecodeResponseObject(jsonObjectFromRaw(raw))
    return OpenedMessage(
        expired: coreValue(json, "expired").asBool().getValue(),
        text: match (optionalCoreValue(json, "text")) {
            case Some(value) => Some(value.asString().getValue())
            case None => None
        },
        imageBase64: match (optionalCoreValue(json, "imageBase64")) {
            case Some(value) => Some(value.asString().getValue())
            case None => None
        },
        firstTriggeredAt: match (optionalCoreValue(json, "firstTriggeredAt")) {
            case Some(value) => Some(value.asInt().getValue())
            case None => None
        },
        expireAt: match (optionalCoreValue(json, "expireAt")) {
            case Some(value) => Some(value.asInt().getValue())
            case None => None
        },
        remainingMs: coreValue(json, "remainingMs").asInt().getValue()
    )
}

public func mediaUploadResponseFromJson(raw: String): MediaUploadResponse {
    let json = wireDecodeResponseObject(jsonObjectFromRaw(raw))
    return MediaUploadResponse(
        fileId: coreValue(json, "fileId").asString().getValue(),
        fileName: coreValue(json, "fileName").asString().getValue(),
        mimeType: coreValue(json, "mimeType").asString().getValue(),
        size: coreValue(json, "size").asInt().getValue(),
        url: match (optionalCoreValue(json, "url")) {
            case Some(value) => Some(value.asString().getValue())
            case None => None
        },
        cdnUrl: match (optionalCoreValue(json, "cdnUrl")) {
            case Some(value) => Some(value.asString().getValue())
            case None => None
        }
    )
}

public func deleteMediaFileResponseFromJson(raw: String): DeleteMediaFileResponse {
    let json = wireDecodeResponseObject(jsonObjectFromRaw(raw))
    return DeleteMediaFileResponse(
        deleted: coreValue(json, "deleted").asBool().getValue()
    )
}

public func mediaAccessUrlFromJson(raw: String): MediaAccessUrl {
    let json = wireDecodeResponseObject(jsonObjectFromRaw(raw))
    return MediaAccessUrl(
        url: coreValue(json, "url").asString().getValue(),
        cdnUrl: match (optionalCoreValue(json, "cdnUrl")) {
            case Some(value) => Some(value.asString().getValue())
            case None => None
        }
    )
}

public func mediaResolvedAccessFromJson(raw: String): MediaResolvedAccess {
    let json = wireDecodeResponseObject(jsonObjectFromRaw(raw))
    return MediaResolvedAccess(
        source: coreValue(json, "source").asString().getValue(),
        localPath: match (optionalCoreValue(json, "localPath")) {
            case Some(value) => Some(value.asString().getValue())
            case None => None
        },
        remote: match (optionalCoreValue(json, "remote")) {
            case Some(value) => Some(mediaAccessUrlFromJson(value.toJsonString()))
            case None => None
        }
    )
}

public func mediaCacheEntryFromJson(raw: String): MediaCacheEntry {
    let json = wireDecodeResponseObject(jsonObjectFromRaw(raw))
    return MediaCacheEntry(
        fileId: coreValue(json, "fileId").asString().getValue(),
        localPath: coreValue(json, "localPath").asString().getValue(),
        mimeType: coreValue(json, "mimeType").asString().getValue(),
        sizeBytes: coreValue(json, "sizeBytes").asInt().getValue(),
        updatedAtMs: coreValue(json, "updatedAtMs").asInt().getValue()
    )
}

public func watchMediaCacheRequestToJson(request: WatchMediaCacheRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "url", request.url)
    return json.toJsonString()
}

public func waitMediaCacheCommitRequestToJson(request: WaitMediaCacheCommitRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "subscriptionId", request.subscriptionId)
    jsonPutString(json, "afterRevision", request.afterRevision)
    return json.toJsonString()
}

public func closeMediaCacheWatchRequestToJson(request: CloseMediaCacheWatchRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "subscriptionId", request.subscriptionId)
    return json.toJsonString()
}

public func mediaCacheWatchSnapshotFromJson(raw: String): MediaCacheWatchSnapshot {
    let json = wireDecodeResponseObject(jsonObjectFromRaw(raw))
    return MediaCacheWatchSnapshot(
        subscriptionId: coreValue(json, "subscriptionId").asString().getValue(),
        sessionGeneration: coreValue(json, "sessionGeneration").asString().getValue(),
        mediaKey: coreValue(json, "mediaKey").asString().getValue(),
        revision: coreValue(json, "revision").asString().getValue(),
        entry: match (optionalCoreValue(json, "entry")) {
            case Some(value) => Some(mediaCacheEntryFromJson(value.toJsonString()))
            case None => None
        }
    )
}

public func mediaCacheCommitWaitFromJson(raw: String): MediaCacheCommitWait {
    let json = wireDecodeResponseObject(jsonObjectFromRaw(raw))
    return MediaCacheCommitWait(
        snapshot: match (optionalCoreValue(json, "snapshot")) {
            case Some(value) => Some(mediaCacheWatchSnapshotFromJson(value.toJsonString()))
            case None => None
        }
    )
}

public func closeMediaCacheWatchResponseFromJson(raw: String): CloseMediaCacheWatchResponse {
    let json = wireDecodeResponseObject(jsonObjectFromRaw(raw))
    return CloseMediaCacheWatchResponse(closed: coreValue(json, "closed").asBool().getValue())
}

public func mediaCacheStatsFromJson(raw: String): MediaCacheStats {
    let json = wireDecodeResponseObject(jsonObjectFromRaw(raw))
    return MediaCacheStats(
        effectiveRoot: coreValue(json, "effectiveRoot").asString().getValue(),
        defaultRoot: coreValue(json, "defaultRoot").asString().getValue(),
        maxBytes: coreUInt(coreValue(json, "maxBytes")),
        maxBytesIsDefault: coreValue(json, "maxBytesIsDefault").asBool().getValue(),
        totalBytes: coreValue(json, "totalBytes").asInt().getValue(),
        entryCount: coreValue(json, "entryCount").asInt().getValue(),
        cacheApiAvailable: match (optionalCoreValue(json, "cacheApiAvailable")) {
            case Some(value) => Some(value.asBool().getValue())
            case None => None
        }
    )
}

public func userDownloadSubfolderResponseFromJson(raw: String): UserDownloadSubfolderResponse {
    let json = wireDecodeResponseObject(jsonObjectFromRaw(raw))
    return UserDownloadSubfolderResponse(
        subfolder: coreValue(json, "subfolder").asString().getValue()
    )
}

public func userDownloadSavedPathResponseFromJson(raw: String): UserDownloadSavedPathResponse {
    let json = wireDecodeResponseObject(jsonObjectFromRaw(raw))
    return UserDownloadSavedPathResponse(
        path: match (optionalCoreValue(json, "path")) {
            case Some(value) => Some(value.asString().getValue())
            case None => None
        }
    )
}

public func userDownloadDirectoryFromJson(raw: String): UserDownloadDirectory {
    let json = wireDecodeResponseObject(jsonObjectFromRaw(raw))
    return UserDownloadDirectory(
        directory: coreValue(json, "directory").asString().getValue(),
        defaultDirectory: coreValue(json, "defaultDirectory").asString().getValue(),
        customDirectory: match (optionalCoreValue(json, "customDirectory")) {
            case Some(value) => Some(value.asString().getValue())
            case None => None
        },
        isCustom: coreValue(json, "isCustom").asBool().getValue(),
        subfolder: coreValue(json, "subfolder").asString().getValue()
    )
}

public func userFileDownloadResultFromJson(raw: String): UserFileDownloadResult {
    let json = wireDecodeResponseObject(jsonObjectFromRaw(raw))
    return UserFileDownloadResult(
        path: coreValue(json, "path").asString().getValue(),
        directory: coreValue(json, "directory").asString().getValue(),
        fileName: coreValue(json, "fileName").asString().getValue(),
        sizeBytes: coreUInt(coreValue(json, "sizeBytes")),
        fromCache: coreValue(json, "fromCache").asBool().getValue(),
        downloadKey: coreValue(json, "downloadKey").asString().getValue()
    )
}

public func sdkVersionFromJson(raw: String): SdkVersion {
    let json = wireDecodeResponseObject(jsonObjectFromRaw(raw))
    return SdkVersion(
        version: coreValue(json, "version").asString().getValue(),
        runtime: match (optionalCoreValue(json, "runtime")) {
            case Some(value) => Some(value.asString().getValue())
            case None => None
        }
    )
}

public func ffiContractVersionFromJson(raw: String): FfiContractVersion {
    let json = wireDecodeResponseObject(jsonObjectFromRaw(raw))
    return FfiContractVersion(
        version: coreValue(json, "version").asString().getValue()
    )
}

public func dataRootResponseFromJson(raw: String): DataRootResponse {
    let json = wireDecodeResponseObject(jsonObjectFromRaw(raw))
    return DataRootResponse(
        dataRoot: coreValue(json, "dataRoot").asString().getValue(),
        developmentMode: match (optionalCoreValue(json, "developmentMode")) {
            case Some(value) => Some(value.asBool().getValue())
            case None => None
        },
        appId: match (optionalCoreValue(json, "appId")) {
            case Some(value) => Some(value.asString().getValue())
            case None => None
        }
    )
}

public func currentUserIdResponseFromJson(raw: String): CurrentUserIdResponse {
    let json = wireDecodeResponseObject(jsonObjectFromRaw(raw))
    return CurrentUserIdResponse(
        userId: coreValue(json, "userId").asString().getValue()
    )
}

public func readReceiptMembersPageFromJson(raw: String): ReadReceiptMembersPage {
    let json = wireDecodeResponseObject(jsonObjectFromRaw(raw))
    return ReadReceiptMembersPage(
        conversationId: coreValue(json, "conversationId").asString().getValue(),
        serverMsgId: coreValue(json, "serverMsgId").asString().getValue(),
        available: coreValue(json, "available").asBool().getValue(),
        summary: match (optionalCoreValue(json, "summary")) {
            case Some(value) => Some(coreSummary(value))
            case None => None
        },
        userIds: coreStrings(coreValue(json, "userIds")),
        nextCursor: match (optionalCoreValue(json, "nextCursor")) {
            case Some(value) => Some(value.asString().getValue())
            case None => None
        },
        hasMore: coreValue(json, "hasMore").asBool().getValue()
    )
}

public func createClientResponseFromJson(raw: String): CreateClientResponse {
    let json = wireDecodeResponseObject(jsonObjectFromRaw(raw))
    return CreateClientResponse(handle: coreUInt(coreValue(json, "handle")))
}
