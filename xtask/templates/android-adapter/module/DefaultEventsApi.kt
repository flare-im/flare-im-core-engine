package com.flare.im.adapter.module

/** GENERATED. Do not edit by hand. */

import com.flare.im.adapter.codec.*
import com.flare.im.api.events.EventsApi
import com.flare.im.bridge.FlareSdkException
import com.flare.im.bridge.JniNativeBridge
import com.flare.im.contract.NativeBridge
import com.flare.im.contract.NativeCallMap
import com.flare.im.contract.SdkErrorCodes
import com.flare.im.listener.*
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

class DefaultEventsApi(
    private val bridge: NativeBridge,
) : EventsApi {

    private val subscriptions = linkedMapOf<Int, DefaultEventSubscription>()
    private var nextId = 1

    init {
        if (bridge is JniNativeBridge) {
            bridge.registerEventSink(::emitNativeEvent)
        }
    }

    override suspend fun subscribeEvents(request: Map<String, Any?>): Map<String, Any?> =
        bridge.invoke(NativeCallMap.EVENT_SUBSCRIBE, request)

    override suspend fun subscribeEventsBatch(request: Map<String, Any?>): Map<String, Any?> =
        bridge.invoke(NativeCallMap.EVENT_SUBSCRIBE_BATCH, request)

    override suspend fun unsubscribe(request: Map<String, Any?>): Unit =
        bridge.invoke(NativeCallMap.EVENT_UNSUBSCRIBE, request)

    override suspend fun unsubscribeAll(): Unit {
        subscriptions.clear()
        bridge.invoke<Unit>(NativeCallMap.EVENT_UNSUBSCRIBE_ALL)
    }

    fun emit(event: Any) {
        val snapshot = subscriptions.values.toList()
        for (subscription in snapshot) {
            dispatchSafely {
                when (val handler = subscription.handler) {
                    is FlareImEventListener -> dispatchToListener(handler, event)
                    is Function1<*, *> -> {
                        @Suppress("UNCHECKED_CAST")
                        (handler as EventCallback<Any>).invoke(event)
                    }
                }
            }
        }
    }

    private fun dispatchSafely(dispatch: () -> Unit) {
        try {
            dispatch()
        } catch (error: Throwable) {
            System.err.println("flare-core event listener failed: ${error.message}")
        }
    }

    override fun addEventListener(listener: FlareImEventListener): EventSubscription =
        register(listener)

    override fun removeEventListener(subscription: EventSubscription) {
        subscription.unsubscribe()
    }

    override fun onInitializing(listener: EventCallback<LifecycleEvent>): EventSubscription =
        registerTyped(LifecycleEvent::class.java, listener) { it.name == LifecycleEventName.INITIALIZING }

    override fun onInitialized(listener: EventCallback<LifecycleEvent>): EventSubscription =
        registerTyped(LifecycleEvent::class.java, listener) { it.name == LifecycleEventName.INITIALIZED }

    override fun onInitFailed(listener: EventCallback<LifecycleEvent>): EventSubscription =
        registerTyped(LifecycleEvent::class.java, listener) { it.name == LifecycleEventName.INIT_FAILED }

    override fun onLoginSucceeded(listener: EventCallback<LifecycleEvent>): EventSubscription =
        registerTyped(LifecycleEvent::class.java, listener) { it.name == LifecycleEventName.LOGIN_SUCCEEDED }

    override fun onLoginFailed(listener: EventCallback<LifecycleEvent>): EventSubscription =
        registerTyped(LifecycleEvent::class.java, listener) { it.name == LifecycleEventName.LOGIN_FAILED }

    override fun onLoggedOut(listener: EventCallback<LifecycleEvent>): EventSubscription =
        registerTyped(LifecycleEvent::class.java, listener) { it.name == LifecycleEventName.LOGGED_OUT }

    override fun onDisposed(listener: EventCallback<LifecycleEvent>): EventSubscription =
        registerTyped(LifecycleEvent::class.java, listener) { it.name == LifecycleEventName.DISPOSED }

    override fun onConnectionStatusChanged(listener: EventCallback<ConnectionStatus>): EventSubscription =
        registerTyped(ConnectionStatus::class.java, listener)

    override fun onConnectionSyncStateChanged(listener: EventCallback<ConnectionSyncStateEvent>): EventSubscription =
        registerTyped(ConnectionSyncStateEvent::class.java, listener)

    override fun onServerClockChanged(listener: EventCallback<ServerClockResponse>): EventSubscription =
        registerTyped(ServerClockResponse::class.java, listener)

    override fun onMessageReceived(listener: EventCallback<MessageReceivedEvent>): EventSubscription =
        registerTyped(MessageReceivedEvent::class.java, listener)

    override fun onMessageReceivedBatch(listener: EventCallback<MessageReceivedBatchEvent>): EventSubscription =
        registerTyped(MessageReceivedBatchEvent::class.java, listener)

    override fun onMessageSendAck(listener: EventCallback<MessageSendAckEvent>): EventSubscription =
        registerTyped(MessageSendAckEvent::class.java, listener)

    override fun onMessageSendFailed(listener: EventCallback<MessageSendFailedEvent>): EventSubscription =
        registerTyped(MessageSendFailedEvent::class.java, listener)

    override fun onMessageRecalled(listener: EventCallback<MessageMutationEvent>): EventSubscription =
        registerTyped(MessageMutationEvent::class.java, listener) { it.name == MessageEventName.RECALLED }

    override fun onMessageEdited(listener: EventCallback<MessageMutationEvent>): EventSubscription =
        registerTyped(MessageMutationEvent::class.java, listener) { it.name == MessageEventName.EDITED }

    override fun onMessageDeleted(listener: EventCallback<MessageMutationEvent>): EventSubscription =
        registerTyped(MessageMutationEvent::class.java, listener) { it.name == MessageEventName.DELETED }

    override fun onMessageReadReceipt(listener: EventCallback<ReadReceiptEvent>): EventSubscription =
        registerTyped(ReadReceiptEvent::class.java, listener)

    override fun onMessageReactionChanged(listener: EventCallback<ReactionChangedEvent>): EventSubscription =
        registerTyped(ReactionChangedEvent::class.java, listener)

    override fun onInputStatusChanged(listener: EventCallback<TypingEvent>): EventSubscription =
        registerTyped(TypingEvent::class.java, listener)

    override fun onTypingAggregateChanged(listener: EventCallback<TypingAggregateEvent>): EventSubscription =
        registerTyped(TypingAggregateEvent::class.java, listener)

    override fun onMessageRetentionScheduled(listener: EventCallback<MessageMutationEvent>): EventSubscription =
        registerTyped(MessageMutationEvent::class.java, listener) { it.name == MessageEventName.RETENTION_SCHEDULED }

    override fun onMessageRetentionExpired(listener: EventCallback<MessageMutationEvent>): EventSubscription =
        registerTyped(MessageMutationEvent::class.java, listener) { it.name == MessageEventName.RETENTION_EXPIRED }

    override fun onMessageRetentionPurged(listener: EventCallback<MessageMutationEvent>): EventSubscription =
        registerTyped(MessageMutationEvent::class.java, listener) { it.name == MessageEventName.RETENTION_PURGED }

    override fun onMessagePinned(listener: EventCallback<MessageMutationEvent>): EventSubscription =
        registerTyped(MessageMutationEvent::class.java, listener) { it.name == MessageEventName.PINNED }

    override fun onMessageUnpinned(listener: EventCallback<MessageMutationEvent>): EventSubscription =
        registerTyped(MessageMutationEvent::class.java, listener) { it.name == MessageEventName.UNPINNED }

    override fun onMessageMarked(listener: EventCallback<MessageMutationEvent>): EventSubscription =
        registerTyped(MessageMutationEvent::class.java, listener) { it.name == MessageEventName.MARKED }

    override fun onMessageUnmarked(listener: EventCallback<MessageMutationEvent>): EventSubscription =
        registerTyped(MessageMutationEvent::class.java, listener) { it.name == MessageEventName.UNMARKED }

    override fun onMessagePluginStateChanged(listener: EventCallback<MessageMutationEvent>): EventSubscription =
        registerTyped(MessageMutationEvent::class.java, listener) { it.name == MessageEventName.PLUGIN_STATE_CHANGED }

    override fun onMessageReadSummariesChanged(listener: EventCallback<ReadSummariesChangedEvent>): EventSubscription =
        registerTyped(ReadSummariesChangedEvent::class.java, listener)

    override fun onPresenceChanged(listener: EventCallback<PresenceChangedEvent>): EventSubscription =
        registerTyped(PresenceChangedEvent::class.java, listener)

    override fun onMessageCustomEvent(listener: EventCallback<MessageCustomEvent>): EventSubscription =
        registerTyped(MessageCustomEvent::class.java, listener)

    override fun onViewUpdated(listener: EventCallback<ViewUpdate>): EventSubscription =
        registerTyped(ViewUpdate::class.java, listener)

    override fun onNewConversation(listener: EventCallback<ConversationEvent>): EventSubscription =
        registerTyped(ConversationEvent::class.java, listener) { it.name == ConversationEventName.CREATED }

    override fun onConversationsSynced(listener: EventCallback<ConversationEvent>): EventSubscription =
        registerTyped(ConversationEvent::class.java, listener) { it.name == ConversationEventName.SYNCED }

    override fun onConversationChanged(listener: EventCallback<ConversationEvent>): EventSubscription =
        registerTyped(ConversationEvent::class.java, listener) { it.name == ConversationEventName.UPDATED }

    override fun onTotalUnreadMessageCountChanged(listener: EventCallback<ConversationEvent>): EventSubscription =
        registerTyped(ConversationEvent::class.java, listener) { it.name == ConversationEventName.UNREAD_COUNT_CHANGED }

    override fun onConversationDeleted(listener: EventCallback<ConversationEvent>): EventSubscription =
        registerTyped(ConversationEvent::class.java, listener) { it.name == ConversationEventName.DELETED }

    override fun onSyncServerStart(listener: EventCallback<SyncEvent>): EventSubscription =
        registerTyped(SyncEvent::class.java, listener) { it.name == SyncEventName.STARTED }

    override fun onSyncServerFinish(listener: EventCallback<SyncEvent>): EventSubscription =
        registerTyped(SyncEvent::class.java, listener) { it.name == SyncEventName.FINISHED }

    override fun onSyncServerFailed(listener: EventCallback<SyncEvent>): EventSubscription =
        registerTyped(SyncEvent::class.java, listener) { it.name == SyncEventName.FAILED }

    override fun onSyncProgress(listener: EventCallback<ProgressEvent>): EventSubscription =
        registerProgress(ProgressEventName.SYNC_PROGRESS, listener)

    override fun onSyncTaskCompleted(listener: EventCallback<SyncEvent>): EventSubscription =
        registerTyped(SyncEvent::class.java, listener) { it.name == SyncEventName.TASK_COMPLETED }

    override fun onSyncStateChanged(listener: EventCallback<SyncEvent>): EventSubscription =
        registerTyped(SyncEvent::class.java, listener) { it.name == SyncEventName.STATE_CHANGED }

    override fun onSyncResyncNeeded(listener: EventCallback<SyncEvent>): EventSubscription =
        registerTyped(SyncEvent::class.java, listener) { it.name == SyncEventName.RESYNC_NEEDED }

    override fun onSyncReadiness(listener: EventCallback<SyncEvent>): EventSubscription =
        registerTyped(SyncEvent::class.java, listener) { it.name == SyncEventName.READINESS }

    override fun onUploadProgress(listener: EventCallback<ProgressEvent>): EventSubscription =
        registerProgress(ProgressEventName.UPLOAD_PROGRESS, listener)

    override fun onDownloadProgress(listener: EventCallback<ProgressEvent>): EventSubscription =
        registerProgress(ProgressEventName.DOWNLOAD_PROGRESS, listener)

    override fun onPluginRealtime(listener: EventCallback<PluginRealtimeEvent>): EventSubscription =
        registerTyped(PluginRealtimeEvent::class.java, listener)

    override fun onPluginCatalogChanged(listener: EventCallback<PluginCatalogChangedEvent>): EventSubscription =
        registerTyped(PluginCatalogChangedEvent::class.java, listener)

    override fun onPluginCapabilityRequest(listener: EventCallback<PluginCapabilityRequestEvent>): EventSubscription =
        registerTyped(PluginCapabilityRequestEvent::class.java, listener)

    override fun onPluginBundleEvent(listener: EventCallback<PluginBundleEvent>): EventSubscription =
        registerTyped(PluginBundleEvent::class.java, listener)

    override fun onExtensionEvent(listener: EventCallback<ExtensionEvent>): EventSubscription =
        registerTyped(ExtensionEvent::class.java, listener)

    override fun onNotificationReceived(listener: EventCallback<NotificationReceivedEvent>): EventSubscription =
        registerTyped(NotificationReceivedEvent::class.java, listener)

    override fun onNotificationPresent(listener: EventCallback<NotificationPresentation>): EventSubscription =
        registerTyped(NotificationPresentation::class.java, listener)

    override fun onNotificationClear(listener: EventCallback<NotificationClearEvent>): EventSubscription =
        registerTyped(NotificationClearEvent::class.java, listener)

    override fun onNotificationBadge(listener: EventCallback<NotificationBadgeEvent>): EventSubscription =
        registerTyped(NotificationBadgeEvent::class.java, listener)

    override fun onNotificationSettingsUpdated(listener: EventCallback<NotificationSettingsUpdatedEvent>): EventSubscription =
        registerTyped(NotificationSettingsUpdatedEvent::class.java, listener)

    private fun register(handler: Any): EventSubscription {
        val subscriptionId = nextId++
        val subscription = DefaultEventSubscription(
            id = subscriptionId.toString(),
            onDispose = { subscriptions.remove(subscriptionId) },
            handler = handler,
        )
        subscriptions[subscriptionId] = subscription
        return subscription
    }

    private fun <T : Any> registerTyped(
        eventClass: Class<T>,
        listener: EventCallback<T>,
        matches: (T) -> Boolean = { true },
    ): EventSubscription =
        register { event: Any ->
            if (eventClass.isInstance(event)) {
                val typedEvent = eventClass.cast(event) ?: return@register
                if (matches(typedEvent)) listener.invoke(typedEvent)
            }
        }

    private fun registerProgress(name: ProgressEventName, listener: EventCallback<ProgressEvent>): EventSubscription =
        register { event: Any ->
            when (event) {
                is ProgressEvent -> {
                    if (event.name == name) {
                        listener.invoke(event)
                    }
                }
                is SyncEvent -> {
                    if (name == ProgressEventName.SYNC_PROGRESS && event.name == SyncEventName.PROGRESS) {
                        listener.invoke(progressEventFromSync(event))
                    }
                }
            }
        }

    fun emitNativeEvent(eventType: Int, payload: Map<String, Any?>) {
        emit(nativeEventFromCode(eventType, payload))
    }

    /** The object listener gets each event through the same match as its `on*` registration. */
    private fun dispatchToListener(listener: FlareImEventListener, event: Any) {
        when {
            event is LifecycleEvent && event.name == LifecycleEventName.INITIALIZING -> listener.onInitializing(event)
            event is LifecycleEvent && event.name == LifecycleEventName.INITIALIZED -> listener.onInitialized(event)
            event is LifecycleEvent && event.name == LifecycleEventName.INIT_FAILED -> listener.onInitFailed(event)
            event is LifecycleEvent && event.name == LifecycleEventName.LOGIN_SUCCEEDED -> listener.onLoginSucceeded(event)
            event is LifecycleEvent && event.name == LifecycleEventName.LOGIN_FAILED -> listener.onLoginFailed(event)
            event is LifecycleEvent && event.name == LifecycleEventName.LOGGED_OUT -> listener.onLoggedOut(event)
            event is LifecycleEvent && event.name == LifecycleEventName.DISPOSED -> listener.onDisposed(event)
            event is ConnectionStatus -> listener.onConnectionStatusChanged(event)
            event is ConnectionSyncStateEvent -> listener.onConnectionSyncStateChanged(event)
            event is ServerClockResponse -> listener.onServerClockChanged(event)
            event is MessageReceivedEvent -> listener.onMessageReceived(event)
            event is MessageReceivedBatchEvent -> listener.onMessageReceivedBatch(event)
            event is MessageSendAckEvent -> listener.onMessageSendAck(event)
            event is MessageSendFailedEvent -> listener.onMessageSendFailed(event)
            event is MessageMutationEvent && event.name == MessageEventName.RECALLED -> listener.onMessageRecalled(event)
            event is MessageMutationEvent && event.name == MessageEventName.EDITED -> listener.onMessageEdited(event)
            event is MessageMutationEvent && event.name == MessageEventName.DELETED -> listener.onMessageDeleted(event)
            event is ReadReceiptEvent -> listener.onMessageReadReceipt(event)
            event is ReactionChangedEvent -> listener.onMessageReactionChanged(event)
            event is TypingEvent -> listener.onInputStatusChanged(event)
            event is TypingAggregateEvent -> listener.onTypingAggregateChanged(event)
            event is MessageMutationEvent && event.name == MessageEventName.RETENTION_SCHEDULED -> listener.onMessageRetentionScheduled(event)
            event is MessageMutationEvent && event.name == MessageEventName.RETENTION_EXPIRED -> listener.onMessageRetentionExpired(event)
            event is MessageMutationEvent && event.name == MessageEventName.RETENTION_PURGED -> listener.onMessageRetentionPurged(event)
            event is MessageMutationEvent && event.name == MessageEventName.PINNED -> listener.onMessagePinned(event)
            event is MessageMutationEvent && event.name == MessageEventName.UNPINNED -> listener.onMessageUnpinned(event)
            event is MessageMutationEvent && event.name == MessageEventName.MARKED -> listener.onMessageMarked(event)
            event is MessageMutationEvent && event.name == MessageEventName.UNMARKED -> listener.onMessageUnmarked(event)
            event is MessageMutationEvent && event.name == MessageEventName.PLUGIN_STATE_CHANGED -> listener.onMessagePluginStateChanged(event)
            event is ReadSummariesChangedEvent -> listener.onMessageReadSummariesChanged(event)
            event is PresenceChangedEvent -> listener.onPresenceChanged(event)
            event is MessageCustomEvent -> listener.onMessageCustomEvent(event)
            event is ViewUpdate -> listener.onViewUpdated(event)
            event is ConversationEvent && event.name == ConversationEventName.CREATED -> listener.onNewConversation(event)
            event is ConversationEvent && event.name == ConversationEventName.SYNCED -> listener.onConversationsSynced(event)
            event is ConversationEvent && event.name == ConversationEventName.UPDATED -> listener.onConversationChanged(event)
            event is ConversationEvent && event.name == ConversationEventName.UNREAD_COUNT_CHANGED -> listener.onTotalUnreadMessageCountChanged(event)
            event is ConversationEvent && event.name == ConversationEventName.DELETED -> listener.onConversationDeleted(event)
            event is SyncEvent && event.name == SyncEventName.STARTED -> listener.onSyncServerStart(event)
            event is SyncEvent && event.name == SyncEventName.FINISHED -> listener.onSyncServerFinish(event)
            event is SyncEvent && event.name == SyncEventName.FAILED -> listener.onSyncServerFailed(event)
            event is SyncEvent && event.name == SyncEventName.PROGRESS -> listener.onSyncProgress(progressEventFromSync(event))
            event is ProgressEvent && event.name == ProgressEventName.SYNC_PROGRESS -> listener.onSyncProgress(event)
            event is SyncEvent && event.name == SyncEventName.TASK_COMPLETED -> listener.onSyncTaskCompleted(event)
            event is SyncEvent && event.name == SyncEventName.STATE_CHANGED -> listener.onSyncStateChanged(event)
            event is SyncEvent && event.name == SyncEventName.RESYNC_NEEDED -> listener.onSyncResyncNeeded(event)
            event is SyncEvent && event.name == SyncEventName.READINESS -> listener.onSyncReadiness(event)
            event is ProgressEvent && event.name == ProgressEventName.UPLOAD_PROGRESS -> listener.onUploadProgress(event)
            event is ProgressEvent && event.name == ProgressEventName.DOWNLOAD_PROGRESS -> listener.onDownloadProgress(event)
            event is PluginRealtimeEvent -> listener.onPluginRealtime(event)
            event is PluginCatalogChangedEvent -> listener.onPluginCatalogChanged(event)
            event is PluginCapabilityRequestEvent -> listener.onPluginCapabilityRequest(event)
            event is PluginBundleEvent -> listener.onPluginBundleEvent(event)
            event is ExtensionEvent -> listener.onExtensionEvent(event)
            event is NotificationReceivedEvent -> listener.onNotificationReceived(event)
            event is NotificationPresentation -> listener.onNotificationPresent(event)
            event is NotificationClearEvent -> listener.onNotificationClear(event)
            event is NotificationBadgeEvent -> listener.onNotificationBadge(event)
            event is NotificationSettingsUpdatedEvent -> listener.onNotificationSettingsUpdated(event)
        }
    }
}

private class DefaultEventSubscription(
    override val id: String,
    private val onDispose: () -> Unit,
    var handler: Any? = null,
) : EventSubscription {
    override fun unsubscribe() = onDispose()
}

private fun nativeEventFromCode(eventType: Int, payload: Map<String, Any?>): Any =
    when (eventType) {
        EventCode.CONNECTION_STATUS -> connectionStatusFromJson(payload)
        EventCode.CONNECTION_SYNC_STATE_CHANGED -> connectionSyncStateEventFromJson(payload)
        EventCode.CONNECTION_SERVER_CLOCK -> serverClockResponseFromJson(payload)
        EventCode.MESSAGE_SEND_ACK -> MessageSendAckEvent(
            ack = sendAckFromJson(requiredEventMap(payload["ack"], "ack")),
        )
        EventCode.MESSAGE_SEND_FAILED -> MessageSendFailedEvent(
            clientMsgId = requiredEventString(payload["clientMsgId"], "clientMsgId"),
            reason = requiredEventString(payload["reason"], "reason"),
            error = sdkErrorPayloadFromEvent(payload["error"]),
        )
        EventCode.MESSAGE_RECEIVED -> MessageReceivedEvent(
            message = messageFromJson(requiredEventMap(payload["message"], "message")),
        )
        EventCode.MESSAGE_RECEIVED_BATCH -> MessageReceivedBatchEvent(
            messages = requiredEventListOfMaps(payload["messages"], "messages").map(::messageFromJson),
        )
        EventCode.MESSAGE_TYPING -> TypingEvent(
            conversationId = requiredEventString(payload["conversationId"], "conversationId"),
            userId = requiredEventString(payload["userId"], "userId"),
            typing = requiredEventBool(payload["typing"], "typing"),
        )
        EventCode.MESSAGE_TYPING_AGGREGATE -> TypingAggregateEvent(
            conversationId = requiredEventString(payload["conversationId"], "conversationId"),
            typingUserIds = requiredEventStringList(payload["typingUserIds"], "typingUserIds"),
            typingCount = requiredEventInt(payload["typingCount"], "typingCount").toInt(),
        )
        EventCode.MESSAGE_READ_RECEIPT -> ReadReceiptEvent(
            conversationId = requiredEventString(payload["conversationId"], "conversationId"),
            userId = requiredEventString(payload["userId"], "userId"),
            readSeq = requiredPositiveEventInt(payload["readSeq"], "readSeq"),
        )
        EventCode.MESSAGE_REACTION_CHANGED -> ReactionChangedEvent(
            conversationId = requiredEventString(payload["conversationId"], "conversationId"),
            serverMsgId = requiredEventString(payload["serverMsgId"], "serverMsgId"),
            userId = requiredEventString(payload["userId"], "userId"),
            emoji = requiredEventString(payload["emoji"], "emoji"),
            action = requiredEventInt(payload["action"], "action").toInt(),
        )
        EventCode.MESSAGE_RECALLED -> messageMutationFromPayload(MessageEventName.RECALLED, payload)
        EventCode.MESSAGE_EDITED -> messageMutationFromPayload(MessageEventName.EDITED, payload)
        EventCode.MESSAGE_DELETED -> messageMutationFromPayload(MessageEventName.DELETED, payload)
        EventCode.MESSAGE_PINNED -> messageMutationFromPayload(MessageEventName.PINNED, payload)
        EventCode.MESSAGE_UNPINNED -> messageMutationFromPayload(MessageEventName.UNPINNED, payload)
        EventCode.MESSAGE_MARKED -> messageMutationFromPayload(MessageEventName.MARKED, payload)
        EventCode.MESSAGE_UNMARKED -> messageMutationFromPayload(MessageEventName.UNMARKED, payload)
        EventCode.MESSAGE_PLUGIN_STATE_CHANGED -> messageMutationFromPayload(MessageEventName.PLUGIN_STATE_CHANGED, payload)
        EventCode.MESSAGE_RETENTION_SCHEDULED -> messageMutationFromPayload(MessageEventName.RETENTION_SCHEDULED, payload)
        EventCode.MESSAGE_RETENTION_EXPIRED -> messageMutationFromPayload(MessageEventName.RETENTION_EXPIRED, payload)
        EventCode.MESSAGE_RETENTION_PURGED -> messageMutationFromPayload(MessageEventName.RETENTION_PURGED, payload)
        EventCode.MESSAGE_PRESENCE_CHANGED -> PresenceChangedEvent(
            conversationId = optionalEventString(payload["conversationId"], "conversationId"),
            userId = requiredEventString(payload["userId"], "userId"),
            status = requiredEventString(payload["status"], "status"),
            display = optionalEventString(payload["display"], "display")?.let { raw ->
                PresenceDisplay.values().firstOrNull { it.name.lowercase() == raw }
                    ?: invalidEventField("display", "online, busy, away or offline")
            },
            extra = optionalEventStringMap(payload["extra"], "extra"),
        )
        EventCode.MESSAGE_CUSTOM -> MessageCustomEvent(
            conversationId = requiredEventString(payload["conversationId"], "conversationId"),
            namespace = requiredEventString(payload["namespace"], "namespace"),
            name = requiredEventString(payload["name"], "name"),
            version = optionalEventString(payload["version"], "version"),
            payload = payload["payload"] as? String ?: invalidEventField("payload", "base64 string"),
            attributes = optionalEventStringMap(payload["attributes"], "attributes"),
        )
        EventCode.MESSAGE_READ_SUMMARIES_CHANGED -> ReadSummariesChangedEvent(
            conversationId = requiredEventString(payload["conversationId"], "conversationId"),
            messageIds = requiredEventStringList(payload["messageIds"], "messageIds"),
        )
        EventCode.NOTIFICATION_RECEIVED -> NotificationReceivedEvent(message = messageFromJson(payload))
        EventCode.CONVERSATION_SYNCED,
        EventCode.CONVERSATION_CREATED,
        EventCode.CONVERSATION_UPDATED,
        EventCode.CONVERSATION_UNREAD_COUNT_CHANGED,
        EventCode.CONVERSATION_DELETED -> conversationEventFromCode(eventType, payload)
        EventCode.SYNC_STARTED,
        EventCode.SYNC_FINISHED,
        EventCode.SYNC_FAILED,
        EventCode.SYNC_PROGRESS,
        EventCode.SYNC_TASK_COMPLETED,
        EventCode.SYNC_STATE_CHANGED,
        EventCode.SYNC_RESYNC_NEEDED,
        EventCode.SYNC_READINESS -> syncEventFromCode(eventType, payload)
        EventCode.PLUGIN_REALTIME -> PluginRealtimeEvent(
            pluginId = requiredEventString(payload["pluginId"], "pluginId"),
            packetType = requiredEventString(payload["packetType"], "packetType"),
            conversationId = requiredEventString(payload["conversationId"], "conversationId"),
            payload = requiredEventMap(payload["payload"], "payload"),
            deliveryId = requiredEventString(payload["deliveryId"], "deliveryId"),
            expiresAtMs = requiredEventInt(payload["expiresAtMs"], "expiresAtMs"),
        )
        EventCode.PLUGIN_CATALOG_CHANGED -> PluginCatalogChangedEvent(
            version = requiredEventString(payload["version"], "version"),
        )
        EventCode.PLUGIN_CAPABILITY_REQUEST -> PluginCapabilityRequestEvent(
            requestId = requiredEventInt(payload["requestId"], "requestId"),
            method = requiredEventString(payload["method"], "method"),
            request = requiredEventMap(payload["request"], "request"),
        )
        EventCode.PLUGIN_BUNDLE_EVENT -> PluginBundleEvent(
            sessionId = requiredEventString(payload["sessionId"], "sessionId"),
            envelope = optionalEventString(payload["envelope"], "envelope"),
            close = optionalEventString(payload["close"], "close"),
        )
        EventCode.NOTIFICATION_PRESENT -> notificationPresentationFromJson(payload)
        EventCode.NOTIFICATION_CLEAR -> NotificationClearEvent(
            all = requiredEventBool(payload["all"], "all"),
            collapseIds = requiredEventStringList(payload["collapseIds"], "collapseIds"),
        )
        EventCode.NOTIFICATION_BADGE -> NotificationBadgeEvent(
            count = java.lang.Math.toIntExact(requiredEventInt(payload["count"], "count")),
        )
        EventCode.NOTIFICATION_SETTINGS_UPDATED -> NotificationSettingsUpdatedEvent(
            settingsVersion = requiredEventInt(payload["settingsVersion"], "settingsVersion"),
        )
        EventCode.VIEW_UPDATED -> viewUpdateFromJson(payload)
        EventCode.EXTENSION -> extensionEventFromPayload(payload) ?: unknownEventFromCode(eventType, payload)
        else -> unknownEventFromCode(eventType, payload)
    }

/** Core also publishes binary payloads (as JSON byte arrays); those stay off onExtensionEvent. */
private fun extensionEventFromPayload(payload: Map<String, Any?>): ExtensionEvent? {
    val source = payload["source"] as? String ?: return null
    val eventType = payload["eventType"] as? String ?: return null
    val body = payload["payload"] as? Map<*, *> ?: return null
    return ExtensionEvent(
        source = source,
        eventType = eventType,
        payload = body.entries.associate { (key, value) -> key.toString() to value },
    )
}

private fun unknownEventFromCode(eventType: Int, payload: Map<String, Any?>): Map<String, Any?> =
    mapOf(
        "type" to "unknown",
        "name" to "unknown",
        "event" to "unknown",
        "eventType" to eventType,
        "payload" to payload,
    )

private fun messageMutationFromPayload(
    name: MessageEventName,
    payload: Map<String, Any?>,
): MessageMutationEvent =
    MessageMutationEvent(
        name = name,
        conversationId = requiredEventString(payload["conversationId"], "conversationId"),
        messageId = optionalEventString(payload["messageId"], "messageId"),
        serverMsgId = optionalEventString(payload["serverMsgId"], "serverMsgId"),
        userId = optionalEventString(payload["userId"], "userId"),
        reason = optionalEventString(payload["reason"], "reason"),
        version = optionalEventLong(payload["version"], "version"),
    )

private fun conversationEventFromCode(eventType: Int, payload: Map<String, Any?>): ConversationEvent =
    ConversationEvent(
        name = when (eventType) {
            EventCode.CONVERSATION_SYNCED -> ConversationEventName.SYNCED
            EventCode.CONVERSATION_CREATED -> ConversationEventName.CREATED
            EventCode.CONVERSATION_UPDATED -> ConversationEventName.UPDATED
            EventCode.CONVERSATION_UNREAD_COUNT_CHANGED -> ConversationEventName.UNREAD_COUNT_CHANGED
            EventCode.CONVERSATION_DELETED -> ConversationEventName.DELETED
            else -> invalidEventCode(eventType)
        },
        conversationId = optionalEventString(payload["conversationId"], "conversationId"),
        conversationIds = optionalEventStringList(payload["conversationIds"], "conversationIds"),
        unreadCount = optionalEventInt(payload["unreadCount"], "unreadCount"),
    )

private fun syncEventFromCode(eventType: Int, payload: Map<String, Any?>): SyncEvent =
    SyncEvent(
        name = when (eventType) {
            EventCode.SYNC_STATE_CHANGED -> SyncEventName.STATE_CHANGED
            EventCode.SYNC_STARTED -> SyncEventName.STARTED
            EventCode.SYNC_FINISHED -> SyncEventName.FINISHED
            EventCode.SYNC_FAILED -> SyncEventName.FAILED
            EventCode.SYNC_PROGRESS -> SyncEventName.PROGRESS
            EventCode.SYNC_TASK_COMPLETED -> SyncEventName.TASK_COMPLETED
            EventCode.SYNC_RESYNC_NEEDED -> SyncEventName.RESYNC_NEEDED
            EventCode.SYNC_READINESS -> SyncEventName.READINESS
            else -> invalidEventCode(eventType)
        },
        runId = optionalEventString(payload["runId"], "runId"),
        trigger = optionalEventString(payload["trigger"], "trigger"),
        scope = optionalEventString(payload["scope"], "scope"),
        visibility = optionalEventString(payload["visibility"], "visibility"),
        reason = optionalEventString(payload["reason"], "reason"),
        phase = optionalEventString(payload["phase"], "phase"),
        task = optionalEventString(payload["task"], "task"),
        stage = optionalEventString(payload["stage"], "stage"),
        progress = optionalEventInt(payload["progress"], "progress"),
        error = sdkErrorPayloadFromEvent(payload["error"]),
        droppedEvents = optionalEventLong(payload["droppedEvents"], "droppedEvents"),
    )

private fun progressEventFromSync(event: SyncEvent): ProgressEvent =
    ProgressEvent(
        name = ProgressEventName.SYNC_PROGRESS,
        operation = event.task ?: event.phase ?: "sync",
        current = (event.progress ?: 0).toLong(),
        total = 100L,
    )

private fun sdkErrorPayloadFromEvent(value: Any?): SdkErrorPayload? {
    if (value == null) return null
    val json = requiredEventMap(value, "error")
    return SdkErrorPayload(
        code = requiredEventString(json["code"], "error.code"),
        machineReason = machineReasonFromEvent(json["machineReason"]),
        message = requiredEventString(json["message"], "error.message"),
        operation = optionalEventString(json["operation"], "error.operation"),
        retryable = optionalEventBool(json["retryable"], "error.retryable"),
        details = optionalEventStringMap(json["details"], "error.details"),
    )
}

/** The server's typed reason; empty for a local failure, which reads as no reason. */
private fun machineReasonFromEvent(value: Any?): String? = when (value) {
    null -> null
    is String -> value.ifEmpty { null }
    else -> invalidEventField("error.machineReason", "string")
}

private fun invalidEventCode(eventType: Int): Nothing =
    throw FlareSdkException(
        SdkErrorCodes.INVALIDPARAMETER,
        "invalid event type: $eventType",
        operation = "event.decode",
        details = mapOf("eventType" to eventType.toString()),
    )

private fun invalidEventField(field: String, expected: String): Nothing =
    throw FlareSdkException(
        SdkErrorCodes.INVALIDPARAMETER,
        "invalid event payload field: $field",
        operation = "event.decode",
        details = mapOf("field" to field, "expected" to expected),
    )

private fun requiredEventMap(value: Any?, field: String): Map<String, Any?> {
    if (value !is Map<*, *>) invalidEventField(field, "object")
    return value.entries.associate { (key, item) -> key.toString() to item }
}

private fun requiredEventString(value: Any?, field: String): String {
    if (value is String && value.isNotEmpty()) return value
    invalidEventField(field, "non-empty string")
}

private fun optionalEventString(value: Any?, field: String): String? {
    if (value == null) return null
    return requiredEventString(value, field)
}

private fun requiredEventInt(value: Any?, field: String): Long {
    val number = value as? Number ?: invalidEventField(field, "unsigned integer")
    val doubleValue = number.toDouble()
    val longValue = number.toLong()
    if (doubleValue >= 0.0 && !doubleValue.isNaN() && !doubleValue.isInfinite() && longValue.toDouble() == doubleValue) {
        return longValue
    }
    invalidEventField(field, "unsigned integer")
}

private fun requiredPositiveEventInt(value: Any?, field: String): Long {
    val parsed = requiredEventInt(value, field)
    if (parsed > 0) return parsed
    invalidEventField(field, "positive integer")
}

private fun optionalEventLong(value: Any?, field: String): Long? {
    if (value == null) return null
    return requiredEventInt(value, field)
}

private fun optionalEventInt(value: Any?, field: String): Int? {
    if (value == null) return null
    return requiredEventInt(value, field).toInt()
}

private fun requiredEventBool(value: Any?, field: String): Boolean {
    if (value is Boolean) return value
    invalidEventField(field, "boolean")
}

private fun optionalEventBool(value: Any?, field: String): Boolean? {
    if (value == null) return null
    return requiredEventBool(value, field)
}

private fun requiredEventListOfMaps(value: Any?, field: String): List<Map<String, Any?>> {
    if (value !is List<*>) invalidEventField(field, "array")
    return value.mapIndexed { index, item -> requiredEventMap(item, "$field.$index") }
}

private fun optionalEventStringList(value: Any?, field: String): List<String> {
    if (value == null) return emptyList()
    if (value !is List<*>) invalidEventField(field, "array")
    return value.mapIndexed { index, item -> requiredEventString(item, "$field.$index") }
}

private fun requiredEventStringList(value: Any?, field: String): List<String> {
    if (value !is List<*>) invalidEventField(field, "array")
    return value.mapIndexed { index, item -> requiredEventString(item, "$field.$index") }
}

private fun optionalEventStringMap(value: Any?, field: String): Map<String, String> {
    if (value == null) return emptyMap()
    val json = requiredEventMap(value, field)
    return json.entries.associate { (key, item) -> key to requiredEventString(item, "$field.$key") }
}
