import Foundation

// GENERATED. Do not edit by hand.

private func coreResponseObject(_ value: Any, _ context: String) throws -> [String: Any] {
    guard let object = value as? [String: Any] else {
        throw FlareSdkException(code: "invalidParameter", message: "\(context) must be an object", operation: "wire.decode")
    }
    return object
}

private func coreInt64(_ json: [String: Any], _ key: String, _ context: String) throws -> Int64 {
    if let value = json[key] as? Int64 { return value }
    throw FlareSdkException(code: "invalidParameter", message: "\(context).\(key) must be an exact integer", operation: "wire.decode")
}

func openedMessageFromJson(_ value: [String: AnySendable]) throws -> OpenedMessage {
    let json = plainMap(value)
    let data = try JSONSerialization.data(withJSONObject: json)
    return try JSONDecoder().decode(OpenedMessage.self, from: data)
}

private func coreReadSummary(_ value: Any) throws -> MessageReadSummary {
    let context = "MessageReadSummary"
    let json = try coreResponseObject(value, context)
    return try MessageReadSummary(
        readCount: coreCount(json, "readCount", context),
        unreadCount: coreCount(json, "unreadCount", context),
        total: coreCount(json, "total", context)
    )
}

private func coreCount(_ json: [String: Any], _ key: String, _ context: String) throws -> UInt32 {
    guard let value = try UInt32(exactly: requiredUInt64Field(json, key, context)) else {
        throw FlareSdkException(code: "invalidParameter", message: "\(context).\(key) is out of range", operation: "wire.decode")
    }
    return value
}

private func coreStringList(_ json: [String: Any], _ key: String, _ context: String) throws -> [String] {
    guard let values = json[key] as? [String] else {
        throw FlareSdkException(code: "invalidParameter", message: "\(context).\(key) must be an array of strings", operation: "wire.decode")
    }
    return values
}

func mediaUploadResponseFromJson(_ value: [String: AnySendable]) throws -> MediaUploadResponse {
    let context = "MediaUploadResponse"
    let json = plainMap(value)
    return try MediaUploadResponse(
        fileId: requiredStringField(json, "fileId", context),
        fileName: requiredStringField(json, "fileName", context),
        mimeType: requiredStringField(json, "mimeType", context),
        size: coreInt64(json, "size", context),
        url: json["url"].flatMap { $0 is NSNull ? nil : $0 }.map { _ in try requiredStringField(json, "url", context) },
        cdnUrl: json["cdnUrl"].flatMap { $0 is NSNull ? nil : $0 }.map { _ in try requiredStringField(json, "cdnUrl", context) }
    )
}

func deleteMediaFileResponseFromJson(_ value: [String: AnySendable]) throws -> DeleteMediaFileResponse {
    let context = "DeleteMediaFileResponse"
    let json = plainMap(value)
    return try DeleteMediaFileResponse(
        deleted: requiredBoolField(json, "deleted", context)
    )
}

func mediaAccessUrlFromJson(_ value: [String: AnySendable]) throws -> MediaAccessUrl {
    let context = "MediaAccessUrl"
    let json = plainMap(value)
    return try MediaAccessUrl(
        url: requiredStringField(json, "url", context),
        cdnUrl: json["cdnUrl"].flatMap { $0 is NSNull ? nil : $0 }.map { _ in try requiredStringField(json, "cdnUrl", context) }
    )
}

func mediaResolvedAccessFromJson(_ value: [String: AnySendable]) throws -> MediaResolvedAccess {
    let context = "MediaResolvedAccess"
    let json = plainMap(value)
    return try MediaResolvedAccess(
        source: requiredStringField(json, "source", context),
        localPath: json["localPath"].flatMap { $0 is NSNull ? nil : $0 }.map { _ in try requiredStringField(json, "localPath", context) },
        remote: json["remote"].flatMap { $0 is NSNull ? nil : $0 }.map { _ in try mediaAccessUrlFromJson(coreResponseObject(json["remote"] as Any, context).mapValues(wrapSendable)) }
    )
}

func mediaCacheEntryFromJson(_ value: [String: AnySendable]) throws -> MediaCacheEntry {
    let context = "MediaCacheEntry"
    let json = plainMap(value)
    return try MediaCacheEntry(
        fileId: requiredStringField(json, "fileId", context),
        localPath: requiredStringField(json, "localPath", context),
        mimeType: requiredStringField(json, "mimeType", context),
        sizeBytes: coreInt64(json, "sizeBytes", context),
        updatedAtMs: coreInt64(json, "updatedAtMs", context)
    )
}

func watchMediaCacheRequestToMap(_ request: WatchMediaCacheRequest) -> [String: AnySendable] {
    ["url": wrapSendable(request.url)]
}

func waitMediaCacheCommitRequestToMap(_ request: WaitMediaCacheCommitRequest) -> [String: AnySendable] {
    ["subscriptionId": wrapSendable(request.subscriptionId), "afterRevision": wrapSendable(request.afterRevision)]
}

func closeMediaCacheWatchRequestToMap(_ request: CloseMediaCacheWatchRequest) -> [String: AnySendable] {
    ["subscriptionId": wrapSendable(request.subscriptionId)]
}

func mediaCacheWatchSnapshotFromJson(_ value: [String: AnySendable]) throws -> MediaCacheWatchSnapshot {
    let data = try JSONSerialization.data(withJSONObject: plainMap(value))
    return try JSONDecoder().decode(MediaCacheWatchSnapshot.self, from: data)
}

func mediaCacheCommitWaitFromJson(_ value: [String: AnySendable]) throws -> MediaCacheCommitWait {
    let data = try JSONSerialization.data(withJSONObject: plainMap(value))
    return try JSONDecoder().decode(MediaCacheCommitWait.self, from: data)
}

func closeMediaCacheWatchResponseFromJson(_ value: [String: AnySendable]) throws -> CloseMediaCacheWatchResponse {
    let context = "CloseMediaCacheWatchResponse"
    return try CloseMediaCacheWatchResponse(closed: requiredBoolField(plainMap(value), "closed", context))
}

func mediaCacheStatsFromJson(_ value: [String: AnySendable]) throws -> MediaCacheStats {
    let context = "MediaCacheStats"
    let json = plainMap(value)
    return try MediaCacheStats(
        effectiveRoot: requiredStringField(json, "effectiveRoot", context),
        defaultRoot: requiredStringField(json, "defaultRoot", context),
        maxBytes: requiredUInt64Field(json, "maxBytes", context),
        maxBytesIsDefault: requiredBoolField(json, "maxBytesIsDefault", context),
        totalBytes: coreInt64(json, "totalBytes", context),
        entryCount: coreInt64(json, "entryCount", context),
        cacheApiAvailable: json["cacheApiAvailable"].flatMap { $0 is NSNull ? nil : $0 }.map { _ in try requiredBoolField(json, "cacheApiAvailable", context) }
    )
}

func userDownloadSubfolderResponseFromJson(_ value: [String: AnySendable]) throws -> UserDownloadSubfolderResponse {
    let context = "UserDownloadSubfolderResponse"
    let json = plainMap(value)
    return try UserDownloadSubfolderResponse(
        subfolder: requiredStringField(json, "subfolder", context)
    )
}

func userDownloadSavedPathResponseFromJson(_ value: [String: AnySendable]) throws -> UserDownloadSavedPathResponse {
    let context = "UserDownloadSavedPathResponse"
    let json = plainMap(value)
    return try UserDownloadSavedPathResponse(
        path: json["path"].flatMap { $0 is NSNull ? nil : $0 }.map { _ in try requiredStringField(json, "path", context) }
    )
}

func userDownloadDirectoryFromJson(_ value: [String: AnySendable]) throws -> UserDownloadDirectory {
    let context = "UserDownloadDirectory"
    let json = plainMap(value)
    return try UserDownloadDirectory(
        directory: requiredStringField(json, "directory", context),
        defaultDirectory: requiredStringField(json, "defaultDirectory", context),
        customDirectory: json["customDirectory"].flatMap { $0 is NSNull ? nil : $0 }.map { _ in try requiredStringField(json, "customDirectory", context) },
        isCustom: requiredBoolField(json, "isCustom", context),
        subfolder: requiredStringField(json, "subfolder", context)
    )
}

func userFileDownloadResultFromJson(_ value: [String: AnySendable]) throws -> UserFileDownloadResult {
    let context = "UserFileDownloadResult"
    let json = plainMap(value)
    return try UserFileDownloadResult(
        path: requiredStringField(json, "path", context),
        directory: requiredStringField(json, "directory", context),
        fileName: requiredStringField(json, "fileName", context),
        sizeBytes: requiredUInt64Field(json, "sizeBytes", context),
        fromCache: requiredBoolField(json, "fromCache", context),
        downloadKey: requiredStringField(json, "downloadKey", context)
    )
}

func sdkVersionFromJson(_ value: [String: AnySendable]) throws -> SdkVersion {
    let context = "SdkVersion"
    let json = plainMap(value)
    return try SdkVersion(
        version: requiredStringField(json, "version", context),
        runtime: json["runtime"].flatMap { $0 is NSNull ? nil : $0 }.map { _ in try requiredStringField(json, "runtime", context) }
    )
}

func ffiContractVersionFromJson(_ value: [String: AnySendable]) throws -> FfiContractVersion {
    let context = "FfiContractVersion"
    let json = plainMap(value)
    return try FfiContractVersion(
        version: requiredStringField(json, "version", context)
    )
}

func dataRootResponseFromJson(_ value: [String: AnySendable]) throws -> DataRootResponse {
    let context = "DataRootResponse"
    let json = plainMap(value)
    return try DataRootResponse(
        dataRoot: requiredStringField(json, "dataRoot", context),
        developmentMode: json["developmentMode"].flatMap { $0 is NSNull ? nil : $0 }.map { _ in try requiredBoolField(json, "developmentMode", context) },
        appId: json["appId"].flatMap { $0 is NSNull ? nil : $0 }.map { _ in try requiredStringField(json, "appId", context) }
    )
}

func currentUserIdResponseFromJson(_ value: [String: AnySendable]) throws -> CurrentUserIdResponse {
    let context = "CurrentUserIdResponse"
    let json = plainMap(value)
    return try CurrentUserIdResponse(
        userId: requiredStringField(json, "userId", context)
    )
}

func readReceiptMembersPageFromJson(_ value: [String: AnySendable]) throws -> ReadReceiptMembersPage {
    let context = "ReadReceiptMembersPage"
    let json = plainMap(value)
    return try ReadReceiptMembersPage(
        conversationId: requiredStringField(json, "conversationId", context),
        serverMsgId: requiredStringField(json, "serverMsgId", context),
        available: requiredBoolField(json, "available", context),
        summary: json["summary"].flatMap { $0 is NSNull ? nil : $0 }.map { _ in try coreReadSummary(json["summary"] as Any) },
        userIds: coreStringList(json, "userIds", context),
        nextCursor: json["nextCursor"].flatMap { $0 is NSNull ? nil : $0 }.map { _ in try requiredStringField(json, "nextCursor", context) },
        hasMore: requiredBoolField(json, "hasMore", context)
    )
}

func createClientResponseFromJson(_ value: [String: AnySendable]) throws -> CreateClientResponse {
    let handle = try requiredUInt64Field(plainMap(value), "handle", "CreateClientResponse")
    return CreateClientResponse(handle: handle)
}

func notificationSettingsReadFromJson(_ value: [String: AnySendable]) throws -> NotificationSettingsRead {
    let json = plainMap(value)
    let settings = try (json["value"] as? [String: Any]).map { item in
        try userNotificationSettingsFromJson(item.mapValues { AnySendable($0) })
    }
    return NotificationSettingsRead(value: settings, freshness: try timelineFreshnessFromJson(json["freshness"]))
}

func notificationAlertPreferencesReadFromJson(_ value: [String: AnySendable]) throws -> NotificationAlertPreferencesRead {
    let json = plainMap(value)
    let settings = try (json["value"] as? [String: Any]).map { item in
        try notificationAlertPreferencesFromJson(item.mapValues { AnySendable($0) })
    }
    return NotificationAlertPreferencesRead(value: settings, freshness: try timelineFreshnessFromJson(json["freshness"]))
}

private func attachmentCandidateToWireMap(_ candidate: AttachmentCandidate) -> [String: Any] {
    var map: [String: Any] = [
        "name": candidate.name,
        "sizeBytes": candidate.sizeBytes,
        "headerBase64": candidate.headerBase64,
        "source": candidate.source.rawValue,
    ]
    if let mimeType = candidate.mimeType {
        map["mimeType"] = mimeType
    }
    return map
}

func planAttachmentsRequestToMap(_ request: PlanAttachmentsRequest) -> [String: AnySendable] {
    [
        "candidates": AnySendable(request.candidates.map(attachmentCandidateToWireMap)),
    ]
}

func copyableImageRequestToMap(_ request: CopyableImageRequest) -> [String: AnySendable] {
    var map: [String: AnySendable] = [
        "messageId": wrapSendable(request.messageId),
    ]
    if let imageIndex = request.imageIndex {
        map["imageIndex"] = wrapSendable(imageIndex)
    }
    if let quoted = request.quoted {
        map["quoted"] = wrapSendable(quoted)
    }
    return map
}

private func isCoreWireBool(_ value: Any) -> Bool {
    if let number = value as? NSNumber {
        return CFGetTypeID(number) == CFBooleanGetTypeID()
    }
    return value is Bool
}

private func coreUInt32Value(_ value: Any?, _ field: String) throws -> UInt32 {
    guard let value, !(value is NSNull), !isCoreWireBool(value) else {
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "\(field) must be an unsigned integer",
            operation: "wire.decode",
            details: ["field": field, "expected": "uint32"]
        )
    }
    let parsed: UInt64?
    if let number = value as? UInt32 {
        return number
    } else if let number = value as? UInt64 {
        parsed = number
    } else if let number = value as? UInt {
        parsed = UInt64(number)
    } else if let number = value as? Int, number >= 0 {
        parsed = UInt64(number)
    } else if let number = value as? Int64, number >= 0 {
        parsed = UInt64(number)
    } else if let number = value as? Int32, number >= 0 {
        parsed = UInt64(number)
    } else if let number = value as? Double, number.isFinite, number >= 0, number <= Double(UInt32.max), number.rounded(.towardZero) == number {
        parsed = UInt64(number)
    } else if let number = value as? Float, number.isFinite, number >= 0, Double(number) <= Double(UInt32.max), number.rounded(.towardZero) == number {
        parsed = UInt64(number)
    } else {
        parsed = nil
    }
    guard let raw = parsed, let narrow = UInt32(exactly: raw) else {
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "\(field) must be an unsigned integer",
            operation: "wire.decode",
            details: ["field": field, "expected": "uint32"]
        )
    }
    return narrow
}

private func attachmentPlanMessageFromJson(_ json: [String: Any]) throws -> AttachmentPlanMessage {
    let context = "AttachmentPlanMessage"
    let rawKind = try requiredStringField(json, "kind", context)
    guard let kind = AttachmentMessageKind(rawValue: rawKind) else {
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "\(context).kind has an unknown value: \(rawKind)",
            operation: "wire.decode",
            details: ["field": "\(context).kind", "expected": "AttachmentMessageKind"]
        )
    }
    return AttachmentPlanMessage(
        index: try coreUInt32Value(json["index"], "\(context).index"),
        kind: kind
    )
}

private func attachmentRejectionFromJson(_ json: [String: Any]) throws -> AttachmentRejection {
    let context = "AttachmentRejection"
    let limit: UInt32?
    if let rawLimit = json["limit"], !(rawLimit is NSNull) {
        limit = try coreUInt32Value(rawLimit, "\(context).limit")
    } else {
        limit = nil
    }
    return AttachmentRejection(
        index: try coreUInt32Value(json["index"], "\(context).index"),
        reasonCode: try requiredStringField(json, "reasonCode", context),
        limit: limit
    )
}

func attachmentPlanFromJson(_ value: [String: AnySendable]) throws -> AttachmentPlan {
    let context = "AttachmentPlan"
    let json = plainMap(value)
    guard let albumRaw = json["album"] as? [Any] else {
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "\(context).album must be an array",
            operation: "wire.decode",
            details: ["field": "\(context).album", "expected": "array"]
        )
    }
    let album = try albumRaw.enumerated().map { idx, item in
        try coreUInt32Value(item, "\(context).album[\(idx)]")
    }
    let messages = try requiredListOfMaps(json["messages"], "messages", context).map(attachmentPlanMessageFromJson)
    let rejected = try requiredListOfMaps(json["rejected"], "rejected", context).map(attachmentRejectionFromJson)
    return AttachmentPlan(
        album: album,
        messages: messages,
        rejected: rejected
    )
}

func copyableImageResponseFromJson(_ value: [String: AnySendable]) throws -> CopyableImageResponse {
    let context = "CopyableImageResponse"
    let json = plainMap(value)
    return CopyableImageResponse(
        pngBase64: try requiredStringField(json, "pngBase64", context),
        width: try coreUInt32Value(json["width"], "\(context).width"),
        height: try coreUInt32Value(json["height"], "\(context).height")
    )
}
