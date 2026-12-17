fun listOfMaps(value: Any?): List<Map<String, Any?>> {
    if (value !is List<*>) return emptyList()
    return value.mapNotNull { item ->
        when (item) {
            is Map<*, *> -> item.entries.associate { (k, v) -> k.toString() to v }
            else -> null
        }
    }
}

fun requiredListOfMaps(value: Any?, field: String, context: String): List<Map<String, Any?>> {
    if (value !is List<*>) {
        throw FlareSdkException(
            SdkErrorCodes.INVALIDPARAMETER,
            "$context.$field must be an array",
            operation = "wire.decode",
            details = mapOf("field" to "$context.$field", "expected" to "array"),
        )
    }
    return value.mapIndexed { index, item ->
        if (item !is Map<*, *>) {
            throw FlareSdkException(
                SdkErrorCodes.INVALIDPARAMETER,
                "$context.$field[$index] must be an object",
                operation = "wire.decode",
                details = mapOf("field" to "$context.$field[$index]", "expected" to "object"),
            )
        }
        item.entries.associate { (k, v) -> k.toString() to v }
    }
}

fun intValue(value: Any?): Long {
    val number = when (value) {
        is Byte -> value.toLong()
        is Short -> value.toLong()
        is Int -> value.toLong()
        is Long -> value
        is Float -> if (value.isFinite() && value >= 0 && value % 1.0f == 0.0f) value.toLong() else null
        is Double -> if (value.isFinite() && value >= 0 && value % 1.0 == 0.0) value.toLong() else null
        else -> null
    }
    if (number != null && number >= 0) return number
    throw FlareSdkException(
        SdkErrorCodes.INVALIDPARAMETER,
        "wire field must be an unsigned integer",
        operation = "wire.decode",
        details = mapOf("expected" to "unsigned integer"),
    )
}

internal fun field(json: Map<String, Any?>, key: String): Any? = json[key]

internal fun stringValue(value: Any?): String =
    when (value) {
        is String -> value
        else -> throw FlareSdkException(
            SdkErrorCodes.INVALIDPARAMETER,
            "wire field must be a string",
            operation = "wire.decode",
            details = mapOf("expected" to "string"),
        )
    }

/**
 * 「必填」= 字段**存在且是字符串**，空串是合法值。
 *
 * 曾经额外要求 isNotBlank，于是同一条服务端数据在 web/iOS 上正常、在
 * Android/Flutter 上直接抛异常：真实事件里 clientMsgId 常常是空串（别人发来的
 * 消息没有我方的客户端去重 id），protobuf3 又会把未设置的字符串序列化成 ""。
 * 结果一收到实时消息批就整批解码失败，等于收不到消息。
 *
 * TypeScript 与 Swift 一直是「存在即可」，四端必须一致，
 * 否则同一份 wire 数据在不同端有不同结果。
 */
internal fun requiredStringField(json: Map<String, Any?>, key: String, context: String): String {
    val value = field(json, key)
    if (value is String) return value
    throw FlareSdkException(
        SdkErrorCodes.INVALIDPARAMETER,
        "$context.$key is required",
        operation = "wire.decode",
        details = mapOf("field" to "$context.$key", "expected" to "string"),
    )
}

internal fun requiredLongField(json: Map<String, Any?>, key: String, context: String): Long {
    val value = field(json, key)
    val number = when (value) {
        is Byte -> value.toLong()
        is Short -> value.toLong()
        is Int -> value.toLong()
        is Long -> value
        is Float -> if (value.isFinite() && value >= 0 && value % 1.0f == 0.0f) value.toLong() else null
        is Double -> if (value.isFinite() && value >= 0 && value % 1.0 == 0.0) value.toLong() else null
        else -> null
    }
    if (number != null && number >= 0) return number
    val message = if (value == null) {
        "$context.$key is required"
    } else {
        "$context.$key must be an unsigned integer"
    }
    throw FlareSdkException(
        SdkErrorCodes.INVALIDPARAMETER,
        message,
        operation = "wire.decode",
        details = mapOf("field" to "$context.$key", "expected" to "unsigned integer"),
    )
}

internal fun requiredSignedLongField(json: Map<String, Any?>, key: String, context: String): Long {
    val value = field(json, key)
    val number = when (value) {
        is Byte -> value.toLong()
        is Short -> value.toLong()
        is Int -> value.toLong()
        is Long -> value
        is Float -> if (value.isFinite() && value % 1.0f == 0.0f) value.toLong() else null
        is Double -> if (value.isFinite() && value % 1.0 == 0.0) value.toLong() else null
        else -> null
    }
    if (number != null) return number
    val message = if (value == null) {
        "$context.$key is required"
    } else {
        "$context.$key must be an integer"
    }
    throw FlareSdkException(
        SdkErrorCodes.INVALIDPARAMETER,
        message,
        operation = "wire.decode",
        details = mapOf("field" to "$context.$key", "expected" to "integer"),
    )
}

internal fun requiredBooleanField(json: Map<String, Any?>, key: String, context: String): Boolean {
    val value = field(json, key)
    if (value is Boolean) return value
    val message = if (value == null) {
        "$context.$key is required"
    } else {
        "$context.$key must be a boolean"
    }
    throw FlareSdkException(
        SdkErrorCodes.INVALIDPARAMETER,
        message,
        operation = "wire.decode",
        details = mapOf("field" to "$context.$key", "expected" to "boolean"),
    )
}

internal fun requiredStringList(value: Any?, field: String, context: String): List<String> {
    if (value !is List<*>) {
        throw FlareSdkException(
            SdkErrorCodes.INVALIDPARAMETER,
            "$context.$field must be an array",
            operation = "wire.decode",
            details = mapOf("field" to "$context.$field", "expected" to "array"),
        )
    }
    return value.mapIndexed { index, item ->
        if (item !is String) {
            throw FlareSdkException(
                SdkErrorCodes.INVALIDPARAMETER,
                "$context.$field[$index] must be a string",
                operation = "wire.decode",
                details = mapOf("field" to "$context.$field[$index]", "expected" to "string"),
            )
        }
        item
    }
}

internal fun requiredStringMap(value: Any?, field: String, context: String): Map<String, String> {
    if (value !is Map<*, *>) {
        throw FlareSdkException(
            SdkErrorCodes.INVALIDPARAMETER,
            "$context.$field must be an object",
            operation = "wire.decode",
            details = mapOf("field" to "$context.$field", "expected" to "object"),
        )
    }
    return value.entries.associate { (k, v) ->
        if (k !is String || v !is String) {
            val suffix = if (k is String) ".$k" else ""
            throw FlareSdkException(
                SdkErrorCodes.INVALIDPARAMETER,
                "$context.$field$suffix must be a string",
                operation = "wire.decode",
                details = mapOf("field" to "$context.$field$suffix", "expected" to "string"),
            )
        }
        k to v
    }
}

private fun stringList(value: Any?): List<String> =
    when (value) {
        is List<*> -> value.mapIndexed { index, item ->
            if (item !is String) {
                throw FlareSdkException(
                    SdkErrorCodes.INVALIDPARAMETER,
                    "wire string array item $index must be a string",
                    operation = "wire.decode",
                    details = mapOf("expected" to "string"),
                )
            }
            item
        }
        else -> throw FlareSdkException(
            SdkErrorCodes.INVALIDPARAMETER,
            "wire field must be a string array",
            operation = "wire.decode",
            details = mapOf("expected" to "string array"),
        )
    }

private fun stringMap(value: Any?): Map<String, String> =
    when (value) {
        is Map<*, *> -> value.entries.associate { (k, v) ->
            if (k !is String || v !is String) {
                throw FlareSdkException(
                    SdkErrorCodes.INVALIDPARAMETER,
                    "wire field must be a string map",
                    operation = "wire.decode",
                    details = mapOf("expected" to "string map"),
                )
            }
            k to v
        }
        else -> throw FlareSdkException(
            SdkErrorCodes.INVALIDPARAMETER,
            "wire field must be a string map",
            operation = "wire.decode",
            details = mapOf("expected" to "string map"),
        )
    }

fun mapValue(value: Any?): Map<String, Any?> =
    when (value) {
        is Map<*, *> -> value.entries.associate { (k, v) -> k.toString() to v }
        else -> emptyMap()
    }

fun serverClockResponseFromJson(value: Any?): ServerClockResponse {
    val json = mapValue(value)
    return ServerClockResponse(
        offsetMs = requiredSignedLongField(json, "offsetMs", "ServerClockResponse"),
        estimated = requiredBooleanField(json, "estimated", "ServerClockResponse"),
    )
}

internal fun requiredWireObject(value: Any?, field: String): Map<String, Any?> {
    if (value is Map<*, *>) return value.entries.associate { (k, v) -> k.toString() to v }
    throw FlareSdkException(
        SdkErrorCodes.INVALIDPARAMETER,
        if (value == null) "$field is required" else "$field must be an object",
        operation = "wire.decode",
        details = mapOf("field" to field, "expected" to "object"),
    )
}

/** An optional field: absent and JSON null read as null; a value of another type is a contract error. */
internal fun optionalWireString(json: Map<String, Any?>, key: String, context: String): String? {
    val value = field(json, key) ?: return null
    if (value is String) return value
    throw FlareSdkException(
        SdkErrorCodes.INVALIDPARAMETER,
        "$context.$key must be a string",
        operation = "wire.decode",
        details = mapOf("field" to "$context.$key", "expected" to "string"),
    )
}

internal fun optionalWireUnsigned(json: Map<String, Any?>, key: String, context: String): Long? {
    if (field(json, key) == null) return null
    return requiredLongField(json, key, context)
}

internal fun optionalWireSignedLong(json: Map<String, Any?>, key: String, context: String): Long? {
    if (field(json, key) == null) return null
    return requiredSignedLongField(json, key, context)
}

private fun optionalWireDouble(json: Map<String, Any?>, key: String, context: String): Double? {
    val value = field(json, key) ?: return null
    if (value is Number) {
        val number = value.toDouble()
        if (number.isFinite()) return number
    }
    throw FlareSdkException(
        SdkErrorCodes.INVALIDPARAMETER,
        "$context.$key must be a number",
        operation = "wire.decode",
        details = mapOf("field" to "$context.$key", "expected" to "number"),
    )
}

fun connectionPhaseWireValue(value: ConnectionPhase): String = when (value) {
    ConnectionPhase.IDLE -> "idle"
    ConnectionPhase.CONNECTING -> "connecting"
    ConnectionPhase.SYNCING -> "syncing"
    ConnectionPhase.ONLINE -> "online"
    ConnectionPhase.SWITCHING -> "switching"
    ConnectionPhase.RECONNECTING -> "reconnecting"
    ConnectionPhase.WAITING_FOR_NETWORK -> "waitingForNetwork"
    ConnectionPhase.SERVICE_UNAVAILABLE -> "serviceUnavailable"
    ConnectionPhase.ACTION_REQUIRED -> "actionRequired"
}

fun connectionQualityWireValue(value: ConnectionQuality): String = when (value) {
    ConnectionQuality.GOOD -> "good"
    ConnectionQuality.POOR -> "poor"
}

private fun connectionPhaseFromJson(value: Any?, field: String): ConnectionPhase =
    ConnectionPhase.entries.firstOrNull { connectionPhaseWireValue(it) == value } ?: throw FlareSdkException(
        SdkErrorCodes.INVALIDPARAMETER,
        if (value == null) "$field is required" else "invalid connection phase: $value",
        operation = "wire.decode",
        details = mapOf("field" to field, "expected" to "ConnectionPhase"),
    )

private fun connectionQualityFromJson(value: Any?, field: String): ConnectionQuality? {
    if (value == null) return null
    return ConnectionQuality.entries.firstOrNull { connectionQualityWireValue(it) == value } ?: throw FlareSdkException(
        SdkErrorCodes.INVALIDPARAMETER,
        "invalid connection quality: $value",
        operation = "wire.decode",
        details = mapOf("field" to field, "expected" to "ConnectionQuality"),
    )
}

/** `connection://status` and `connection.getStatus`: every field is present, null without a value. */
fun connectionStatusFromJson(value: Any?): ConnectionStatus {
    val json = mapValue(value)
    val context = "ConnectionStatus"
    return ConnectionStatus(
        phase = connectionPhaseFromJson(field(json, "phase"), "$context.phase"),
        quality = connectionQualityFromJson(field(json, "quality"), "$context.quality"),
        protocol = optionalWireString(json, "protocol", context),
        endpointRevision = optionalWireUnsigned(json, "endpointRevision", context)?.toInt(),
        rttMs = optionalWireUnsigned(json, "rttMs", context)?.toInt(),
        attempt = requiredLongField(json, "attempt", context).toInt(),
        nextRetryAt = optionalWireSignedLong(json, "nextRetryAt", context),
        reason = optionalWireString(json, "reason", context),
        developmentMode = requiredBooleanField(json, "developmentMode", context),
    )
}

/** The coarse sync state hint carries a core state name only; it never fails to decode. */
fun connectionSyncStateEventFromJson(value: Any?): ConnectionSyncStateEvent =
    ConnectionSyncStateEvent(state = mapValue(value)["state"] as? String ?: "")

fun heartbeatEffectiveIntervalResponseFromJson(value: Any?): HeartbeatEffectiveIntervalResponse {
    val json = mapValue(value)
    return HeartbeatEffectiveIntervalResponse(
        connected = requiredBooleanField(json, "connected", "HeartbeatEffectiveIntervalResponse"),
        intervalMs = field(json, "intervalMs")?.let(::intValue),
        intervalSecs = field(json, "intervalSecs")?.let(::intValue),
    )
}

fun remoteMessageOutcomeFromJson(value: Any?): RemoteMessageOutcome {
    val context = "RemoteMessageOutcome"
    val json = mapValue(value)
    return RemoteMessageOutcome(
        action = requiredStringField(json, "action", context),
        badge = optionalWireUnsigned(json, "badge", context)?.let { java.lang.Math.toIntExact(it) },
        clearCollapseIds = field(json, "clearCollapseIds")
            ?.let { requiredStringList(it, "clearCollapseIds", context) }
            ?: emptyList(),
        presentation = field(json, "presentation")?.let {
            notificationPresentationFromJson(requiredWireObject(it, "$context.presentation"))
        },
        reason = optionalWireString(json, "reason", context),
    )
}

fun backgroundRefreshResultFromJson(value: Any?): BackgroundRefreshResult {
    val context = "BackgroundRefreshResult"
    val json = mapValue(value)
    return BackgroundRefreshResult(
        completed = requiredBooleanField(json, "completed", context),
    )
}

fun wakeResultFromJson(value: Any?): WakeResult {
    val context = "WakeResult"
    val json = mapValue(value)
    return WakeResult(
        online = requiredBooleanField(json, "online", context),
        nextWakeInMs = optionalWireUnsigned(json, "nextWakeInMs", context),
    )
}

/** A level this SDK does not know reads as foreground. */
fun reachPlanFromJson(value: Any?): ReachPlan {
    val context = "ReachPlan"
    val json = mapValue(value)
    val level = field(json, "level")
    return ReachPlan(
        level = ReachLevel.entries.firstOrNull { it.name.lowercase() == level } ?: ReachLevel.FOREGROUND,
        backgroundLink = requiredBooleanField(json, "backgroundLink", context),
        periodicCatchUp = requiredBooleanField(json, "periodicCatchUp", context),
    )
}

/** Checks stay strings so a new id reaches old kits; a level this SDK does not know reads as foreground. */
fun reachDiagnosisFromJson(value: Any?): ReachDiagnosis {
    val context = "ReachDiagnosis"
    val json = mapValue(value)
    val level = field(json, "level")
    return ReachDiagnosis(
        status = requiredStringField(json, "status", context),
        level = ReachLevel.entries.firstOrNull { it.name.lowercase() == level } ?: ReachLevel.FOREGROUND,
        checks = listOfMaps(field(json, "checks")).map { check ->
            ReachCheck(
                id = requiredStringField(check, "id", "ReachCheck"),
                status = requiredStringField(check, "status", "ReachCheck"),
                value = optionalWireString(check, "value", "ReachCheck"),
                action = optionalWireString(check, "action", "ReachCheck"),
            )
        },
        lastAlertAtMs = optionalWireUnsigned(json, "lastAlertAtMs", context),
        lastRemotePushAtMs = optionalWireUnsigned(json, "lastRemotePushAtMs", context),
        catchUpAlerts = requiredLongField(json, "catchUpAlerts", context).toInt(),
        report = requiredStringField(json, "report", context),
    )
}

fun notificationTapResultFromJson(value: Any?): NotificationTapResult {
    val context = "NotificationTapResult"
    val json = mapValue(value)
    return NotificationTapResult(
        conversationId = optionalWireString(json, "conversationId", context),
        messageId = optionalWireString(json, "messageId", context),
        seq = optionalWireUnsigned(json, "seq", context),
        route = optionalWireString(json, "route", context),
    )
}

fun runtimeHealthResponseFromJson(value: Any?): RuntimeHealthResponse {
    val json = mapValue(value)
    return RuntimeHealthResponse(
        metricsEnabled = requiredBooleanField(json, "metricsEnabled", "RuntimeHealthResponse"),
        metricsJson = requiredStringField(json, "metricsJson", "RuntimeHealthResponse"),
        rawSubscriberDroppedTotal = requiredLongField(json, "rawSubscriberDroppedTotal", "RuntimeHealthResponse"),
        sessionGeneration = requiredLongField(json, "sessionGeneration", "RuntimeHealthResponse"),
        state = requiredStringField(json, "state", "RuntimeHealthResponse"),
        stateCode = requiredLongField(json, "stateCode", "RuntimeHealthResponse").toInt(),
    )
}

fun timelineSyncStateFromJson(value: Any?): TimelineSyncState {
    val raw = value?.toString()?.trim().orEmpty()
    return when (raw) {
        "localReady" -> TimelineSyncState.LOCAL_READY
        "synced" -> TimelineSyncState.SYNCED
        "partial" -> TimelineSyncState.PARTIAL
        else -> throw FlareSdkException(
            SdkErrorCodes.INVALIDPARAMETER,
            "invalid timeline sync state: ${raw.ifEmpty { "<empty>" }}",
            operation = "wire.timeline.decode",
            details = mapOf("field" to "syncState"),
        )
    }
}

fun reactionEntryFromJson(value: Any?): ReactionEntry {
    val json = mapValue(value)
    return ReactionEntry(
        count = requiredLongField(json, "count", "ReactionEntry").toInt(),
        emoji = requiredStringField(json, "emoji", "ReactionEntry"),
        userIds = requiredStringList(field(json, "userIds"), "userIds", "ReactionEntry"),
    )
}

fun messageLocalStateFromJson(value: Any?): MessageLocalState? {
    val json = mapValue(value)
    if (json.isEmpty()) return null
    return MessageLocalState(
        failed = requiredBooleanField(json, "failed", "MessageLocalState"),
        isLocal = requiredBooleanField(json, "isLocal", "MessageLocalState"),
        pendingUploads = requiredListOfMaps(field(json, "pendingUploads"), "pendingUploads", "MessageLocalState")
            .map(::mediaSourceFromJson),
        sendOriginal = field(json, "sendOriginal") == true,
        sending = requiredBooleanField(json, "sending", "MessageLocalState"),
        sortTs = intValue(field(json, "sortTs")),
        uploadProgress = requiredLongField(json, "uploadProgress", "MessageLocalState").toInt(),
        uploading = requiredBooleanField(json, "uploading", "MessageLocalState"),
    )
}

fun mediaSourceFromJson(json: Map<String, Any?>): MediaSource {
    val raw = requiredStringField(json, "kind", "MediaSource")
    val kind = MediaSourceKind.entries.firstOrNull { it.name.lowercase() == raw } ?: throw FlareSdkException(
        SdkErrorCodes.INVALIDPARAMETER,
        "MediaSource.kind has an unknown value",
        operation = "wire.decode",
        details = mapOf("field" to "MediaSource.kind", "expected" to "MediaSourceKind"),
    )
    return MediaSource(kind = kind, value = requiredStringField(json, "value", "MediaSource"))
}

/** The core's receipt projection; null when absent or malformed (an older core). */
fun messageReceiptViewFromJson(value: Any?): MessageReceiptView? {
    val json = mapValue(value)
    if (json.isEmpty()) return null
    val status = when (field(json, "status")?.toString()) {
        "pending" -> MessageReceiptStatus.PENDING
        "sending" -> MessageReceiptStatus.SENDING
        "sent" -> MessageReceiptStatus.SENT
        "read" -> MessageReceiptStatus.READ
        "failed" -> MessageReceiptStatus.FAILED
        else -> return null
    }
    val summary = mapValue(field(json, "readSummary"))
    fun count(key: String): Int? =
        (field(summary, key) as? Number)?.toLong()?.takeIf { it in 0..Int.MAX_VALUE.toLong() }?.toInt()
    val readCount = count("readCount")
    val unreadCount = count("unreadCount")
    val total = count("total")
    val readSummary =
        if (readCount != null && unreadCount != null && total != null && total > 0) {
            MessageReadSummary(readCount = readCount, unreadCount = unreadCount, total = total)
        } else {
            null
        }
    return MessageReceiptView(status = status, readSummary = readSummary)
}

private val UNKNOWN_PERSON_NAME = DisplayName(kind = DisplayNameKind.UNNAMED, entity = NameEntity.PERSON, idTail = "")

/**
 * A projected name: conversation `title` and `lastSender`, message `sender`, participant `name`. An absent value reads
 * as null; [requiredDisplayNameField] reads the names every value carries. A value that is there never fails, by the
 * rule the kits read names with: an unknown `entity` reads as `person`, an unknown `kind`, a `named` value without
 * text or a value that is not an object reads as an unnamed person without an id tail, an unknown `source` is dropped.
 */
fun displayNameFromJson(value: Any?): DisplayName? {
    if (value == null) return null
    if (value !is Map<*, *>) return UNKNOWN_PERSON_NAME
    val json = mapValue(value)
    return when (field(json, "kind")) {
        "named" -> {
            val text = field(json, "text") as? String ?: return UNKNOWN_PERSON_NAME
            DisplayName(
                kind = DisplayNameKind.NAMED,
                text = text,
                source = NameSource.entries.firstOrNull { nameSourceWireValue(it) == field(json, "source") },
            )
        }
        "members" -> DisplayName(
            kind = DisplayNameKind.MEMBERS,
            names = (field(json, "names") as? List<*>)?.filterIsInstance<String>() ?: emptyList(),
            total = displayNameTotal(field(json, "total")),
        )
        "unnamed" -> DisplayName(
            kind = DisplayNameKind.UNNAMED,
            entity = NameEntity.entries.firstOrNull { it.name.lowercase() == field(json, "entity") } ?: NameEntity.PERSON,
            idTail = field(json, "idTail") as? String ?: "",
        )
        else -> UNKNOWN_PERSON_NAME
    }
}

private fun displayNameTotal(value: Any?): Int {
    val total = (value as? Number)?.toDouble() ?: return 0
    if (!total.isFinite() || total < 0) return 0
    return if (total >= Int.MAX_VALUE) Int.MAX_VALUE else total.toInt()
}

/**
 * A name the value always carries: conversation `title`, message `sender`, participant `name`. The core and this
 * package ship together and the core writes these on every value, so a value without one is a contract error, as
 * with any other required field.
 */
fun requiredDisplayNameField(json: Map<String, Any?>, key: String, context: String): DisplayName =
    displayNameFromJson(field(json, key)) ?: throw FlareSdkException(
        SdkErrorCodes.INVALIDPARAMETER,
        "$context.$key is required",
        operation = "wire.decode",
        details = mapOf("field" to "$context.$key", "expected" to "DisplayName"),
    )

fun messagePreviewFromJson(value: Any?): MessagePreview? {
    val json = mapValue(value)
    if (json.isEmpty()) return null
    return MessagePreview(
        messageId = requiredStringField(json, "messageId", "MessagePreview"),
        senderId = requiredStringField(json, "senderId", "MessagePreview"),
        text = requiredStringField(json, "text", "MessagePreview"),
        time = requiredLongField(json, "time", "MessagePreview"),
        type = requiredLongField(json, "type", "MessagePreview").toInt(),
    )
}

fun conversationParticipantFromJson(value: Any?): ConversationParticipant {
    val json = mapValue(value)
    return ConversationParticipant(
        attributes = requiredStringMap(field(json, "attributes"), "attributes", "ConversationParticipant"),
        joinedAt = requiredLongField(json, "joinedAt", "ConversationParticipant"),
        muted = requiredBooleanField(json, "muted", "ConversationParticipant"),
        name = requiredDisplayNameField(json, "name", "ConversationParticipant"),
        nickname = requiredStringField(json, "nickname", "ConversationParticipant"),
        pinned = requiredBooleanField(json, "pinned", "ConversationParticipant"),
        roles = requiredStringList(field(json, "roles"), "roles", "ConversationParticipant"),
        userId = requiredStringField(json, "userId", "ConversationParticipant"),
    )
}

fun richDocV2NormalizedFromJson(value: Any?): RichDocV2Normalized {
    val json = mapValue(value)
    val sourcePayload = field(json, "sourcePayload")
    return RichDocV2Normalized(
        docJson = stringValue(field(json, "docJson")),
        contentSchema = stringValue(field(json, "contentSchema")),
        version = intValue(field(json, "version")).toInt(),
        plainText = stringValue(field(json, "plainText")),
        searchText = stringValue(field(json, "searchText")),
        renderHints = mapValue(field(json, "renderHints")),
        inputFormat = field(json, "inputFormat")?.toString(),
        sourcePayload = sourcePayload?.let(::mapValue),
    )
}

// RUST-OWNED WIRE BOUNDARY: BEGIN
/** The FFI wire contract is canonical camelCase SDK JSON. */
fun wireEncodeRequest(value: Any?): Any? = value

/** The FFI wire contract is canonical camelCase SDK JSON. */
fun wireDecodeResponse(value: Any?): Any? = value
// RUST-OWNED WIRE BOUNDARY: END
