package com.flare.im.adapter.codec

/** GENERATED. Do not edit by hand. */

import com.flare.im.bridge.FlareSdkException
import com.flare.im.contract.SdkErrorCodes
import com.flare.im.model.catalog.*
import com.flare.im.model.command.*
import com.flare.im.model.command.message.*
import com.flare.im.model.command.message.build.*
import com.flare.im.model.common.enums.*
import com.flare.im.model.common.error.*
import com.flare.im.model.content.*
import com.flare.im.model.entity.*
import com.flare.im.model.event.*
import com.flare.im.model.event.connection.*
import com.flare.im.model.event.conversation.*
import com.flare.im.model.event.lifecycle.*
import com.flare.im.model.event.message.*
import com.flare.im.model.event.plugin.*
import com.flare.im.model.event.presence.*
import com.flare.im.model.event.progress.*
import com.flare.im.model.event.sync.*
import com.flare.im.model.media.*
import com.flare.im.model.query.*
import com.flare.im.model.response.*

fun pluginUiEvaluationRequestToMap(request: PluginUiEvaluationRequest): Map<String, Any?> =
    mapOf("payload" to request.payload)

fun pluginCommandRequestToMap(request: PluginCommandRequest): Map<String, Any?> =
    mapOf("payload" to request.payload)

fun messageReadReceiptMembersRequestToMap(request: MessageReadReceiptMembersRequest): Map<String, Any?> =
    mapOf("payload" to request.payload)

@Suppress("UNCHECKED_CAST")


fun appStateWireValue(value: AppState): String = when (value) {
    AppState.FOREGROUND -> "foreground"
    AppState.BACKGROUND -> "background"
}

fun setAppStateRequestToMap(request: SetAppStateRequest): Map<String, Any?> = buildMap {
    put("appState", appStateWireValue(request.appState))
}

fun setHeartbeatNatTimeoutRequestToMap(request: SetHeartbeatNatTimeoutRequest): Map<String, Any?> = buildMap {
    request.natTimeoutSecs?.let { put("natTimeoutSecs", it) }
}

/** Unset optional fields are left out; `capabilities` always goes as a list. */
fun pushTokenInputToMap(request: PushTokenInput): Map<String, Any?> = buildMap {
    put("provider", request.provider)
    put("platform", request.platform)
    put("token", request.token)
    request.appBundle?.let { put("appBundle", it) }
    request.environment?.let { put("environment", it) }
    request.locale?.let { put("locale", it) }
    request.timeZone?.let { put("timeZone", it) }
    request.appVersion?.let { put("appVersion", it) }
    request.capabilities?.let { put("capabilities", it.toList()) }
}

/** `payload` goes as a JSON object of strings. */
fun handleRemoteMessageRequestToMap(request: HandleRemoteMessageRequest): Map<String, Any?> = buildMap {
    put("provider", request.provider)
    put("payload", request.payload.toMap())
    request.budgetMs?.let { put("budgetMs", it) }
}

fun resolveNotificationTapRequestToMap(request: ResolveNotificationTapRequest): Map<String, Any?> = buildMap {
    put("payload", request.payload.toMap())
}

/** No conversation open: the key is left out. */
fun setNotificationFocusRequestToMap(request: SetNotificationFocusRequest): Map<String, Any?> = buildMap {
    request.conversationId?.let { put("conversationId", it) }
}

fun setBackgroundPresenterRequestToMap(request: SetBackgroundPresenterRequest): Map<String, Any?> = buildMap {
    put("attached", request.attached)
}

/** No directory: the key is left out (the engine stops writing the snapshot). */
fun setNotificationSnapshotDirectoryRequestToMap(request: SetNotificationSnapshotDirectoryRequest): Map<String, Any?> = buildMap {
    request.directory?.let { put("directory", it) }
}

fun setBadgeContributionRequestToMap(request: SetBadgeContributionRequest): Map<String, Any?> = buildMap {
    put("key", request.key)
    put("count", request.count)
}

fun backgroundRefreshRequestToMap(request: BackgroundRefreshRequest): Map<String, Any?> = buildMap {
    put("budgetMs", request.budgetMs)
}

fun wakeRequestToMap(request: WakeRequest): Map<String, Any?> = buildMap {
    put("budgetMs", request.budgetMs)
}

/** Unset facts are left out: the engine keeps their last reported value. */
fun reachFactsToMap(request: ReachFacts): Map<String, Any?> = buildMap {
    request.residentSwitch?.let { put("residentSwitch", it) }
    request.residentRunning?.let { put("residentRunning", it) }
    request.powerSaver?.let { put("powerSaver", it) }
}

/** Facts the platform could not read are left out: the engine leaves out their checks. */
fun reachDiagnosisRequestToMap(request: ReachDiagnosisRequest): Map<String, Any?> = buildMap {
    request.notificationPermission?.let { put("notificationPermission", it) }
    request.batteryExempt?.let { put("batteryExempt", it) }
    request.backgroundRestricted?.let { put("backgroundRestricted", it) }
    request.autoStartSettings?.let { put("autoStartSettings", it) }
    request.standbyBucket?.let { put("standbyBucket", it) }
    request.lastExit?.let { put("lastExit", it) }
    request.lastExitAtMs?.let { put("lastExitAtMs", it) }
}

fun networkInterfaceKindWireValue(value: NetworkInterfaceKind): String = when (value) {
    NetworkInterfaceKind.UNKNOWN -> "unknown"
    NetworkInterfaceKind.WIFI -> "wifi"
    NetworkInterfaceKind.CELLULAR -> "cellular"
    NetworkInterfaceKind.ETHERNET -> "ethernet"
    NetworkInterfaceKind.OTHER -> "other"
}

fun setProtocolModeRequestToMap(request: SetProtocolModeRequest): Map<String, Any?> =
    mapOf("mode" to request.mode)

fun coreEndpointsToMap(request: CoreEndpoints): Map<String, Any?> = buildMap {
    put("baseUrl", request.baseUrl)
    put("websocketUrl", request.websocketUrl)
    request.quicUrl?.let { put("quicUrl", it) }
    request.mediaBaseUrl?.let { put("mediaBaseUrl", it) }
    if (request.serviceBaseUrls.isNotEmpty()) put("serviceBaseUrls", request.serviceBaseUrls)
}

fun endpointUpdateFromJson(value: Any?): EndpointUpdate {
    val json = mapValue(value)
    return EndpointUpdate(
        changed = requiredBooleanField(json, "changed", "EndpointUpdate"),
        revision = requiredLongField(json, "revision", "EndpointUpdate").toInt(),
    )
}

fun networkChangeRequestToMap(request: NetworkChangeRequest): Map<String, Any?> = buildMap {
    request.available?.let { put("available", it) }
    request.`interface`?.let { put("interface", networkInterfaceKindWireValue(it)) }
    request.expensive?.let { put("expensive", it) }
    request.metered?.let { put("metered", it) }
    request.reason?.let { put("reason", it) }
    request.fingerprintHint?.let { put("fingerprintHint", it) }
}

fun updateConversationDraftRequestToMap(request: UpdateConversationDraftRequest): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    request.draft?.let { put("draft", it) }
}

fun heartbeatEffectiveIntervalResponseToMap(request: HeartbeatEffectiveIntervalResponse): Map<String, Any?> = buildMap {
    put("connected", request.connected)
    request.intervalMs?.let { put("intervalMs", it) }
    request.intervalSecs?.let { put("intervalSecs", it) }
}

fun conversationParticipantToMap(request: ConversationParticipant): Map<String, Any?> = buildMap {
    put("userId", request.userId)
    if (request.roles.isNotEmpty()) { put("roles", request.roles) }
    put("muted", request.muted)
    put("pinned", request.pinned)
    put("attributes", request.attributes)
    put("joinedAt", request.joinedAt)
    put("nickname", request.nickname)
    put("name", displayNameToMap(request.name))
}

fun nameSourceWireValue(value: NameSource): String = when (value) {
    NameSource.ALIAS -> "alias"
    NameSource.MEMBER_NICKNAME -> "memberNickname"
    NameSource.PROFILE -> "profile"
    NameSource.SNAPSHOT -> "snapshot"
    NameSource.REMARK -> "remark"
    NameSource.NAME -> "name"
}

fun displayNameToMap(request: DisplayName): Map<String, Any?> = buildMap {
    put("kind", request.kind.name.lowercase())
    request.text?.let { put("text", it) }
    request.source?.let { put("source", nameSourceWireValue(it)) }
    request.names?.let { put("names", it) }
    request.total?.let { put("total", it) }
    request.entity?.let { put("entity", it.name.lowercase()) }
    request.idTail?.let { put("idTail", it) }
}

fun messagePreviewToMap(request: MessagePreview): Map<String, Any?> = buildMap {
    put("messageId", request.messageId)
    put("senderId", request.senderId)
    put("type", request.type)
    put("text", request.text)
    put("time", request.time)
}

fun conversationToMap(request: Conversation): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    put("conversationType", conversationTypeWireValue(request.conversationType))
    put("businessType", request.businessType)
    put("channelId", request.channelId)
    put("membersCount", request.membersCount)
    put("displayName", request.displayName)
    put("title", displayNameToMap(request.title))
    put("avatarUrl", request.avatarUrl)
    request.remark?.let { put("remark", it) }
    request.description?.let { put("description", it) }
    request.lastMessageId?.let { put("lastMessageId", it) }
    request.lastSenderId?.let { put("lastSenderId", it) }
    request.lastMessageAt?.let { put("lastMessageAt", it) }
    request.lastMessagePreview?.let { put("lastMessagePreview", it) }
    request.lastMessage?.let { put("lastMessage", messagePreviewToMap(it)) }
    put("lastSenderNickname", request.lastSenderNickname)
    request.lastSender?.let { put("lastSender", displayNameToMap(it)) }
    put("lastSenderAvatarUrl", request.lastSenderAvatarUrl)
    put("unreadCount", request.unreadCount)
    put("lastReadSeq", request.lastReadSeq)
    put("peerReadSeq", request.peerReadSeq)
    put("maxSeq", request.maxSeq)
    put("visibleAfterSeq", request.visibleAfterSeq)
    put("isPinned", request.isPinned)
    put("isMuted", request.isMuted)
    put("isArchived", request.isArchived)
    put("version", request.version)
    put("updatedAt", request.updatedAt)
    put("createdAt", request.createdAt)
    request.updatedAtTs?.let { put("updatedAtTs", it) }
    put("ext", request.ext)
    put("participantVersion", request.participantVersion)
    if (request.memberPreview.isNotEmpty()) {
        put("memberPreview", request.memberPreview.map { conversationParticipantToMap(it) })
    }
    request.draft?.let { put("draft", it) }
    put("mentionCount", request.mentionCount)
    put("mentionMe", request.mentionMe)
    request.badge?.let { put("badge", it) }
    request.role?.let { put("role", it) }
    if (request.participants.isNotEmpty()) {
        put("participants", request.participants.map { conversationParticipantToMap(it) })
    }
}

fun conversationListQueryToMap(request: ConversationListQuery): Map<String, Any?> = buildMap {
    request.keyword?.let { put("keyword", it) }
    put("includeArchived", request.includeArchived)
    put("unreadOnly", request.unreadOnly)
    put("mentionMeOnly", request.mentionMeOnly)
    put("pinnedOnly", request.pinnedOnly)
    put("mutedOnly", request.mutedOnly)
    put("hasDraftOnly", request.hasDraftOnly)
    put("hasMarkedMessages", request.hasMarkedMessages)
    if (request.conversationTypes.isNotEmpty()) {
        put("conversationTypes", request.conversationTypes.map(::conversationTypeWireValue))
    }
    request.cursor?.let { put("cursor", it) }
    request.limit?.let { put("limit", it) }
}

fun conversationTypeWireValue(type: ConversationType): String = type.name.lowercase()

fun listConversationsResponseToMap(request: ListConversationsResponse): Map<String, Any?> = buildMap {
    if (request.conversations.isNotEmpty()) {
        put("conversations", request.conversations.map { conversationToMap(it) })
    }
}

fun bootstrapHomeTimelineRequestToMap(request: BootstrapHomeTimelineRequest): Map<String, Any?> = buildMap {
    put("conversationLimit", request.conversationLimit)
}

fun openConversationTimelineRequestToMap(request: OpenConversationTimelineRequest): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    put("messageLimit", request.messageLimit)
}

fun openTimelineViewRequestToMap(request: OpenTimelineViewRequest): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    put("messageLimit", request.messageLimit)
    request.anchor?.let { anchor ->
        put(
            "anchor",
            buildMap<String, Any?> {
                anchor.messageId?.let { put("messageId", it) }
                anchor.seq?.let { put("seq", it) }
            },
        )
    }
}

fun loadOlderTimelineViewRequestToMap(request: LoadOlderTimelineViewRequest): Map<String, Any?> = buildMap {
    put("viewId", request.viewId)
    put("messageLimit", request.messageLimit)
}

fun loadNewerTimelineViewRequestToMap(request: LoadNewerTimelineViewRequest): Map<String, Any?> = buildMap {
    put("viewId", request.viewId)
    put("messageLimit", request.messageLimit)
}

fun timelineViewRequestToMap(request: TimelineViewRequest): Map<String, Any?> = buildMap {
    put("viewId", request.viewId)
}

fun prefetchGalleryRequestToMap(request: PrefetchGalleryRequest): Map<String, Any?> = buildMap {
    put("viewId", request.viewId)
    put("messageId", request.messageId)
}

fun openConversationListViewRequestToMap(request: OpenConversationListViewRequest): Map<String, Any?> = buildMap {
    put("conversationLimit", request.conversationLimit)
}

fun closeViewRequestToMap(request: CloseViewRequest): Map<String, Any?> = buildMap {
    put("viewId", request.viewId)
}

fun homeTimelineSnapshotToMap(request: HomeTimelineSnapshot): Map<String, Any?> = buildMap {
    if (request.conversations.isNotEmpty()) {
        put("conversations", request.conversations.map { conversationToMap(it) })
    }
    put("totalUnread", request.totalUnread)
    put("syncState", request.syncState.ordinal)
}

fun conversationTimelineSnapshotToMap(request: ConversationTimelineSnapshot): Map<String, Any?> = buildMap {
    request.conversation?.let { put("conversation", conversationToMap(it)) }
    if (request.messages.isNotEmpty()) {
        put("messages", request.messages.map { messageToWireMap(it) })
    }
    put("hasMore", request.hasMore)
}

fun conversationVersionToMap(request: ConversationVersion): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    put("version", request.version)
}

fun syncConversationSummariesRequestToMap(request: SyncConversationSummariesRequest): Map<String, Any?> = buildMap {
    if (request.knownVersions.isNotEmpty()) {
        put("knownVersions", request.knownVersions.map { conversationVersionToMap(it) })
    }
}

fun syncConversationSummariesResponseToMap(request: SyncConversationSummariesResponse): Map<String, Any?> = buildMap {
    if (request.changedConversations.isNotEmpty()) {
        put("changedConversations", request.changedConversations.map { conversationVersionToMap(it) })
    }
}

fun startupHomeSyncRequestToMap(request: StartupHomeSyncRequest): Map<String, Any?> = mapOf(
    "backfillVisibleHistories" to request.backfillVisibleHistories,
    "conversationLimit" to request.conversationLimit,
    "historyBackfillLimit" to request.historyBackfillLimit,
    "historyBackfillMaxConversations" to request.historyBackfillMaxConversations,
    "historyBackfillMaxPagesPerConversation" to request.historyBackfillMaxPagesPerConversation,
    "startBackgroundConvergence" to request.startBackgroundConvergence,
)

fun startupHomeSyncResponseFromJson(value: Any?): StartupHomeSyncResponse {
    val json = mapValue(value)
    val degradedReason = field(json, "degradedReason") as? String
    return StartupHomeSyncResponse(
        backgroundConvergenceStarted = field(json, "backgroundConvergenceStarted") as? Boolean ?: false,
        coldSyncPerformed = field(json, "coldSyncPerformed") as? Boolean ?: false,
        degradedReason = degradedReason?.takeIf { it.isNotEmpty() },
        servedFromLocal = field(json, "servedFromLocal") as? Boolean ?: false,
        snapshot = homeTimelineSnapshotFromJson(field(json, "snapshot")),
    )
}

fun conversationHistoryBackfillRequestToMap(request: ConversationHistoryBackfillRequest): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    request.limit?.let { put("limit", it) }
    request.maxPages?.let { put("maxPages", it) }
}

fun conversationHistoryBackfillResponseFromJson(value: Any?): ConversationHistoryBackfillResponse {
    val json = mapValue(value)
    return ConversationHistoryBackfillResponse(
        conversationId = requiredStringField(json, "conversationId", "ConversationHistoryBackfillResponse"),
        pagesLoaded = requiredLongField(json, "pagesLoaded", "ConversationHistoryBackfillResponse").toInt(),
        oldestSeqBefore = requiredLongField(json, "oldestSeqBefore", "ConversationHistoryBackfillResponse"),
        oldestSeqAfter = requiredLongField(json, "oldestSeqAfter", "ConversationHistoryBackfillResponse"),
        hasMore = requiredBooleanField(json, "hasMore", "ConversationHistoryBackfillResponse"),
        completed = requiredBooleanField(json, "completed", "ConversationHistoryBackfillResponse"),
    )
}

fun reactionEntryToMap(request: ReactionEntry): Map<String, Any?> = buildMap {
    put("emoji", request.emoji)
    if (request.userIds.isNotEmpty()) { put("userIds", request.userIds) }
    put("count", request.count)
}

fun messageLocalStateToMap(request: MessageLocalState): Map<String, Any?> = buildMap {
    put("sending", request.sending)
    put("failed", request.failed)
    put("isLocal", request.isLocal)
    put("pendingUploads", request.pendingUploads.map(::mediaSourceToMap))
    put("sendOriginal", request.sendOriginal)
    put("sortTs", request.sortTs)
    put("uploadProgress", request.uploadProgress)
    put("uploading", request.uploading)
}

fun mediaSourceToMap(request: MediaSource): Map<String, Any?> = buildMap {
    put("kind", request.kind.name.lowercase())
    put("value", request.value)
}

fun messageContentToMap(request: MessageContent): Map<String, Any?> = buildMap {
    put("contentType", request.contentType.name.lowercase())
    put("data", request.data)
}

fun createTextMessageRequestToMap(request: CreateTextMessageRequest): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    put("text", request.text)
    request.mentionUsers?.let { put("mentionUsers", it) }
    request.mentionAll?.let { put("mentionAll", it) }
}

fun sendMessageResponseToMap(request: SendMessageResponse): Map<String, Any?> = buildMap {
    put("serverId", request.serverId)
    put("clientMsgId", request.clientMsgId)
    put("conversationId", request.conversationId)
    put("seq", request.seq)
    put("timestamp", request.timestamp)
}

fun listMessagesRequestToMap(request: ListMessagesRequest): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    put("beforeSeq", request.beforeSeq)
    put("limit", request.limit)
}

fun listMessagesResponseToMap(request: ListMessagesResponse): Map<String, Any?> = buildMap {
    if (request.messages.isNotEmpty()) {
        put("messages", request.messages.map { messageToWireMap(it) })
    }
}

fun messageSearchQueryToMap(request: MessageSearchQuery): Map<String, Any?> = buildMap {
    request.keyword?.let { put("keyword", it) }
    request.conversationId?.let { put("conversationId", it) }
    request.senderId?.let { put("senderId", it) }
    request.fromTime?.let { put("fromTime", it) }
    request.toTime?.let { put("toTime", it) }
    if (request.kinds.isNotEmpty()) { put("kinds", request.kinds.map { it.name.lowercase() }) }
    put("limit", request.limit)
    put("includeRecalled", request.includeRecalled)
}

fun mediaSourceInfoToMap(request: MediaSourceInfo): Map<String, Any?> = buildMap {
    request.uuid?.let { put("uuid", it) }
    request.imageId?.let { put("imageId", it) }
    request.url?.let { put("url", it) }
    request.mimeType?.let { put("mimeType", it) }
    request.size?.let { put("size", it) }
    request.width?.let { put("width", it) }
    request.height?.let { put("height", it) }
    request.durationMs?.let { put("durationMs", it) }
}

fun textContentPayloadToMap(request: TextContentPayload): Map<String, Any?> = buildMap {
    put("text", request.text)
}

fun imageContentPayloadToMap(request: ImageContentPayload): Map<String, Any?> = buildMap {
    request.imageId?.let { put("imageId", it) }
    request.source?.let { put("source", mediaSourceInfoToMap(it)) }
    request.thumbnail?.let { put("thumbnail", mediaSourceInfoToMap(it)) }
    request.description?.let { put("description", it) }
}

fun imageGroupItemToMap(request: ImageGroupItem): Map<String, Any?> = buildMap {
    put("source", mediaSourceToMap(request.source))
    request.url?.let { put("url", it) }
    request.title?.let { put("title", it) }
    request.width?.let { put("width", it) }
    request.height?.let { put("height", it) }
}

fun imageGroupContentPayloadToMap(request: ImageGroupContentPayload): Map<String, Any?> = buildMap {
    if (request.images.isNotEmpty()) {
        put("images", request.images.map { imageGroupItemToMap(it) })
    }
    request.title?.let { put("title", it) }
}

fun videoContentPayloadToMap(request: VideoContentPayload): Map<String, Any?> = buildMap {
    request.videoId?.let { put("videoId", it) }
    request.source?.let { put("source", mediaSourceInfoToMap(it)) }
    request.cover?.let { put("cover", mediaSourceInfoToMap(it)) }
    request.description?.let { put("description", it) }
}

fun audioContentPayloadToMap(request: AudioContentPayload): Map<String, Any?> = buildMap {
    request.audioId?.let { put("audioId", it) }
    request.source?.let { put("source", mediaSourceInfoToMap(it)) }
    request.durationMs?.let { put("durationMs", it) }
}

fun fileContentPayloadToMap(request: FileContentPayload): Map<String, Any?> = buildMap {
    request.fileId?.let { put("fileId", it) }
    request.name?.let { put("name", it) }
    request.url?.let { put("url", it) }
    request.mimeType?.let { put("mimeType", it) }
    request.size?.let { put("size", it) }
}

fun emojiContentPayloadToMap(request: EmojiContentPayload): Map<String, Any?> = buildMap {
    put("emoji", request.emoji)
}

fun stickerContentPayloadToMap(request: StickerContentPayload): Map<String, Any?> = buildMap {
    put("stickerId", request.stickerId)
    request.packageId?.let { put("packageId", it) }
    request.url?.let { put("url", it) }
    request.width?.let { put("width", it) }
    request.height?.let { put("height", it) }
    request.format?.let { put("format", it) }
}

fun forwardSourceMessageToMap(request: ForwardSourceMessage): Map<String, Any?> = buildMap {
    put("sourceMessageId", request.sourceMessageId)
    request.sourceConversationId?.let { put("sourceConversationId", it) }
    request.sourceSenderId?.let { put("sourceSenderId", it) }
    request.plainText?.let { put("plainText", it) }
}

fun forwardContentPayloadToMap(request: ForwardContentPayload): Map<String, Any?> = buildMap {
    put("merge", request.merge)
    request.title?.let { put("title", it) }
    if (request.sourceMessages.isNotEmpty()) {
        put("sourceMessages", request.sourceMessages.map { forwardSourceMessageToMap(it) })
    }
}

fun messageBuildCatalogEntryToMap(request: MessageBuildCatalogEntry): Map<String, Any?> = buildMap {
    put("op", request.op.name.lowercase())
    put("method", request.method)
    put("requestType", request.requestType)
    put("contentType", request.contentType.name.lowercase())
    put("messageType", request.messageType)
    put("summary", request.summary)
    put("stability", request.stability)
}

fun listMessageBuildCatalogResponseToMap(request: ListMessageBuildCatalogResponse): Map<String, Any?> = buildMap {
    if (request.entries.isNotEmpty()) {
        put("entries", request.entries.map { messageBuildCatalogEntryToMap(it) })
    }
}

fun buildTypedMessageRequestToMap(request: BuildTypedMessageRequest): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    put("op", request.op.name.lowercase())
    put("data", request.data)
}

fun buildTextMessageRequestToMap(request: BuildTextMessageRequest): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    put("text", request.text)
    put("mentionUsers", request.mentionUsers ?: emptyList<String>())
    put("mentionAll", request.mentionAll ?: false)
}

fun buildQuoteMessageRequestToMap(request: BuildQuoteMessageRequest): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    put("quotedMessageId", request.quotedMessageId)
    put("text", request.text)
    request.quotedSenderId?.let { put("quotedSenderId", it) }
    request.quotedTextPreview?.let { put("quotedTextPreview", it) }
    put("quotedContent", request.quotedContent.data + ("contentType" to request.quotedContent.contentType.name.lowercase()))
}

fun buildThreadReplyMessageRequestToMap(request: BuildThreadReplyMessageRequest): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    put("threadId", request.threadId)
    put("text", request.text)
}

fun buildForwardMessageRequestToMap(request: BuildForwardMessageRequest): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    put("merge", request.merge)
    put("title", request.title)
    if (request.sourceMessages.isNotEmpty()) {
        // 这里的 sourceMessages 是**完整消息**（BuildForwardMessageRequest），
        // 不同于 ForwardContentPayload 里的 id 存根 —— 两者代码长得一样，别改错。
        // 转发载荷要把原文嵌进去，核心侧 forward_item_from_source 会读
        // content / senderId / conversationId。
        put("sourceMessages", request.sourceMessages.map { messageToWireMap(it) })
    }
}

fun buildImageMessageRequestToMap(request: BuildImageMessageRequest): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    put("source", mediaSourceToMap(request.source))
    request.payload?.let { put("payload", imageContentPayloadToMap(it)) }
    put("sendOriginal", request.sendOriginal ?: false)
}

fun buildImageGroupMessageRequestToMap(request: BuildImageGroupMessageRequest): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    put("payload", imageGroupContentPayloadToMap(request.payload))
    put("sendOriginal", request.sendOriginal ?: false)
}

fun buildVideoMessageRequestToMap(request: BuildVideoMessageRequest): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    put("source", mediaSourceToMap(request.source))
    request.payload?.let { put("payload", videoContentPayloadToMap(it)) }
}

fun buildAudioMessageRequestToMap(request: BuildAudioMessageRequest): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    put("source", mediaSourceToMap(request.source))
    request.payload?.let { put("payload", audioContentPayloadToMap(it)) }
}

fun buildFileMessageRequestToMap(request: BuildFileMessageRequest): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    put("source", mediaSourceToMap(request.source))
    request.payload?.let { put("payload", fileContentPayloadToMap(it)) }
}

fun buildEmojiMessageRequestToMap(request: BuildEmojiMessageRequest): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    put("emoji", request.emoji)
}

fun buildLocationMessageRequestToMap(request: BuildLocationMessageRequest): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    put("latitude", request.latitude)
    put("longitude", request.longitude)
    request.title?.let { put("title", it) }
    request.address?.let { put("address", it) }
}

fun buildStickerMessageRequestToMap(request: BuildStickerMessageRequest): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    put("stickerId", request.stickerId)
    request.packageId?.let { put("packageId", it) }
    request.payload?.let { put("payload", stickerContentPayloadToMap(it)) }
}

fun buildLinkCardMessageRequestToMap(request: BuildLinkCardMessageRequest): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    put("url", request.url)
    request.title?.let { put("title", it) }
    request.description?.let { put("description", it) }
    request.thumbnailUrl?.let { put("thumbnailUrl", it) }
    request.siteName?.let { put("siteName", it) }
}

fun buildCardMessageRequestToMap(request: BuildCardMessageRequest): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    put("id", request.id)
    request.cardType?.let { put("cardType", it) }
    request.title?.let { put("title", it) }
    request.subtitle?.let { put("subtitle", it) }
    request.avatar?.let { put("avatar", it) }
    request.attributes?.let { put("attributes", it) }
}

fun buildRichDocMessageRequestToMap(request: BuildRichDocMessageRequest): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    put("docJson", request.docJson)
    put("contentSchema", request.contentSchema)
    put("plainText", request.plainText)
    request.inputFormat?.let { put("inputFormat", it) }
    request.inputFormatVersion?.let { put("inputFormatVersion", it) }
    request.sourcePayload?.let { put("sourcePayload", it) }
    request.title?.let { put("title", it) }
    request.searchText?.let { put("searchText", it) }
    request.renderHintsJson?.let { put("renderHintsJson", it) }
}

fun normalizeRichDocFromMarkdownRequestToMap(request: NormalizeRichDocFromMarkdownRequest): Map<String, Any?> = buildMap {
    put("markdown", request.markdown)
}

fun normalizeRichDocFromHtmlRequestToMap(request: NormalizeRichDocFromHtmlRequest): Map<String, Any?> = buildMap {
    put("html", request.html)
}

fun normalizeRichDocFromDocJsonRequestToMap(request: NormalizeRichDocFromDocJsonRequest): Map<String, Any?> = buildMap {
    put("docJson", request.docJson)
}

fun richDocV2NormalizedToMap(request: RichDocV2Normalized): Map<String, Any?> = buildMap {
    put("docJson", request.docJson)
    put("contentSchema", request.contentSchema)
    put("version", request.version)
    put("plainText", request.plainText)
    put("searchText", request.searchText)
    put("renderHints", request.renderHints)
    request.inputFormat?.let { put("inputFormat", it) }
    put("sourcePayload", request.sourcePayload)
}

fun buildSystemMessageRequestToMap(request: BuildSystemMessageRequest): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    put("eventKind", request.eventKind)
    put("body", request.body)
}

fun buildNotificationMessageRequestToMap(request: BuildNotificationMessageRequest): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    put("title", request.title)
    put("body", request.body)
}

fun buildCustomMessageRequestToMap(request: BuildCustomMessageRequest): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    put("type", request.type)
}

fun buildPlaceholderMessageRequestToMap(request: BuildPlaceholderMessageRequest): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    put("reason", request.reason)
}

fun buildWithContentMessageRequestToMap(request: BuildWithContentMessageRequest): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    put("content", messageContentToMap(request.content))
}

fun sdkErrorPayloadToMap(request: SdkErrorPayload): Map<String, Any?> = buildMap {
    put("code", request.code)
    request.machineReason?.let { put("machineReason", it) }
    put("message", request.message)
    request.operation?.let { put("operation", it) }
    put("retryable", request.retryable)
    put("details", request.details)
}

fun sdkEventEnvelopeToMap(request: SdkEventEnvelope): Map<String, Any?> = buildMap {
    put("eventId", request.eventId)
    put("kind", request.kind.ordinal)
    put("name", request.name)
    put("occurredAt", request.occurredAt)
    request.traceId?.let { put("traceId", it) }
    put("payload", request.payload)
}

fun lifecycleEventToMap(request: LifecycleEvent): Map<String, Any?> = buildMap {
    put("name", request.name.ordinal)
    put("operation", request.operation)
    request.userId?.let { put("userId", it) }
    request.sessionId?.let { put("sessionId", it) }
    request.error?.let { put("error", sdkErrorPayloadToMap(it)) }
}

fun messageReceivedEventToMap(request: MessageReceivedEvent): Map<String, Any?> = buildMap {
    put("message", messageToWireMap(request.message))
}

fun messageReceivedBatchEventToMap(request: MessageReceivedBatchEvent): Map<String, Any?> = buildMap {
    if (request.messages.isNotEmpty()) {
        put("messages", request.messages.map { messageToWireMap(it) })
    }
}

fun messageSendAckEventToMap(request: MessageSendAckEvent): Map<String, Any?> = buildMap {
    put("ack", sendMessageResponseToMap(request.ack))
}

fun messageSendFailedEventToMap(request: MessageSendFailedEvent): Map<String, Any?> = buildMap {
    put("clientMsgId", request.clientMsgId)
    put("reason", request.reason)
    request.error?.let { put("error", sdkErrorPayloadToMap(it)) }
}

fun messageMutationEventToMap(request: MessageMutationEvent): Map<String, Any?> = buildMap {
    put("name", request.name.ordinal)
    put("conversationId", request.conversationId)
    request.messageId?.let { put("messageId", it) }
    request.serverMsgId?.let { put("serverMsgId", it) }
    request.userId?.let { put("userId", it) }
    request.reason?.let { put("reason", it) }
}

fun typingEventToMap(request: TypingEvent): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    put("userId", request.userId)
    put("typing", request.typing)
}

fun readReceiptEventToMap(request: ReadReceiptEvent): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    put("userId", request.userId)
    put("readSeq", request.readSeq)
}

fun reactionChangedEventToMap(request: ReactionChangedEvent): Map<String, Any?> = buildMap {
    put("conversationId", request.conversationId)
    put("serverMsgId", request.serverMsgId)
    put("userId", request.userId)
    put("emoji", request.emoji)
    put("action", request.action)
}

fun conversationEventToMap(request: ConversationEvent): Map<String, Any?> = buildMap {
    put("name", request.name.ordinal)
    request.conversationId?.let { put("conversationId", it) }
    if (request.conversationIds.isNotEmpty()) { put("conversationIds", request.conversationIds) }
    request.unreadCount?.let { put("unreadCount", it) }
}

fun presenceChangedEventToMap(request: PresenceChangedEvent): Map<String, Any?> = buildMap {
    request.conversationId?.let { put("conversationId", it) }
    put("userId", request.userId)
    put("status", request.status)
    put("extra", request.extra)
}

fun progressEventToMap(request: ProgressEvent): Map<String, Any?> = buildMap {
    put("name", request.name.ordinal)
    put("operation", request.operation)
    put("current", request.current)
    put("total", request.total)
    request.taskId?.let { put("taskId", it) }
    request.detail?.let { put("detail", it) }
}

fun syncEventToMap(request: SyncEvent): Map<String, Any?> = buildMap {
    put("name", request.name.ordinal)
    request.trigger?.let { put("trigger", it) }
    request.phase?.let { put("phase", it) }
    request.task?.let { put("task", it) }
    request.progress?.let { put("progress", it) }
    request.error?.let { put("error", sdkErrorPayloadToMap(it)) }
}


fun sendMessageRequestToMap(request: SendMessageRequest): Map<String, Any?> =
    buildMap { put("message", messageToWireMap(request.message)); request.expectedUserId?.let { put("expectedUserId", it) } }

fun messageToWireMap(message: Message): Map<String, Any?> = buildMap {
    put("serverId", message.serverId)
    put("clientMsgId", message.clientMsgId)
    put("conversationId", message.conversationId)
    put("conversationType", message.conversationType)
    put("channelId", message.channelId)
    put("senderId", message.senderId)
    put("source", message.source)
    put("conversationSeq", message.conversationSeq)
    put("createdAt", message.createdAt)
    put("clientCreatedAt", message.clientCreatedAt)
    put("messageType", message.messageType)
    message.content?.let {
        put("content", buildMap {
            put("contentType", it.contentType.name.lowercase())
            putAll(it.data)
        })
    }
    put("senderName", message.senderName)
    put("senderAvatar", message.senderAvatar)
    message.senderAvatarLocalPath?.let { put("senderAvatarLocalPath", it) }
    put("senderDisplayName", message.senderDisplayName)
    message.replyTo?.let { put("replyTo", it) }
    message.quotePreview?.let { put("quotePreview", it) }
    message.retentionPolicy?.let { put("retentionPolicy", it) }
    message.threadId?.let { put("threadId", it) }
    put("status", message.status)
    put("isRead", message.isRead)
    put("isRecalled", message.isRecalled)
    put("isEdited", message.isEdited)
    put("mentionUsers", message.mentionUsers)
    put("mentionAll", message.mentionAll)
    put("attributes", message.attributes)
    put("extensions", message.extensions)
    put("reactions", message.reactions.map { reactionEntryToMap(it) })
    message.localState?.let { put("localState", messageLocalStateToMap(it)) }
    put("textPreview", message.textPreview)
    put("timelineKey", message.timelineKey)
    put("timelineSortTs", message.timelineSortTs)
    put("version", message.version)
    put("updatedAt", message.updatedAt)
}
