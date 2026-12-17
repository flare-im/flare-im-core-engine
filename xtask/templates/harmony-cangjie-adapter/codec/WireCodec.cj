package flare_core_harmony_cangjie_sdk.adapter

import encoding.json.JsonBool as CjJsonBool
import encoding.json.JsonInt as CjJsonInt
import encoding.json.JsonObject as CjJsonObject
import encoding.json.JsonString as CjJsonString
import encoding.json.JsonValue as CjJsonValue
import flare_core_harmony_cangjie_sdk.contract.*
import flare_core_harmony_cangjie_sdk.model.*

// GENERATED. Do not edit by hand.

public func jsonObjectFromRaw(raw: String): CjJsonObject {
    try {
        return CjJsonValue.fromStr(raw).asObject()
    } catch (e: Exception) {
        throw Exception("Invalid SDK JSON object: ${e}")
    }
}

public func jsonValueFromRaw(raw: String): CjJsonValue {
    try {
        return CjJsonValue.fromStr(raw)
    } catch (e: Exception) {
        throw Exception("Invalid SDK JSON value: ${e}")
    }
}

public func jsonPutRaw(json: CjJsonObject, key: String, raw: String): Unit {
    json.put(key, jsonValueFromRaw(raw))
}

// The JSON object `raw` without the top-level `key` (a platform-package option the core must not see).
public func jsonWithoutField(raw: String, key: String): String {
    let source = jsonObjectFromRaw(raw)
    let out = jsonObjectFromRaw("{}")
    for ((name, value) in source.getFields()) {
        if (name != key) {
            out.put(name, value)
        }
    }
    return out.toString()
}

public func pluginUiEvaluationRequestToJson(request: PluginUiEvaluationRequest): String {
    let json = CjJsonObject()
    jsonPutRaw(json, "payload", request.payload)
    return json.toJsonString()
}

public func messageReadReceiptMembersRequestToJson(request: MessageReadReceiptMembersRequest): String {
    let json = CjJsonObject()
    jsonPutRaw(json, "payload", request.payload)
    return json.toJsonString()
}

public func pluginCommandRequestToJson(request: PluginCommandRequest): String {
    let json = CjJsonObject()
    jsonPutRaw(json, "payload", request.payload)
    return json.toJsonString()
}

public func jsonPutString(json: CjJsonObject, key: String, value: String): Unit {
    json.put(key, CjJsonString(value))
}

public func jsonPutBool(json: CjJsonObject, key: String, value: Bool): Unit {
    json.put(key, CjJsonBool(value))
}

public func jsonPutInt(json: CjJsonObject, key: String, value: Int64): Unit {
    json.put(key, CjJsonInt(value))
}

public func jsonPutFloat(json: CjJsonObject, key: String, value: Float64): Unit {
    jsonPutRaw(json, key, "${value}")
}

public func jsonStringField(object: CjJsonObject, key: String, fallback: String): String {
    return match (object.get(key)) {
        case Some(value) => value.asString().getValue()
        case None => fallback
    }
}

public func jsonOptionalStringField(object: CjJsonObject, key: String): ?String {
    return match (object.get(key)) {
        case Some(value) => Some(value.asString().getValue())
        case None => None
    }
}

public func jsonBoolField(object: CjJsonObject, key: String, fallback: Bool): Bool {
    return match (object.get(key)) {
        case Some(value) => value.asBool().getValue()
        case None => fallback
    }
}

public func jsonOptionalBoolField(object: CjJsonObject, key: String): ?Bool {
    return match (object.get(key)) {
        case Some(value) => Some(value.asBool().getValue())
        case None => None
    }
}

public func jsonIntField(object: CjJsonObject, key: String, fallback: Int64): Int64 {
    return match (object.get(key)) {
        case Some(value) => value.asInt().getValue()
        case None => fallback
    }
}

public func jsonFloatField(object: CjJsonObject, key: String, fallback: Float64): Float64 {
    return match (object.get(key)) {
        case Some(value) => Float64.parse(value.toJsonString())
        case None => fallback
    }
}

public func jsonOptionalInt32Field(object: CjJsonObject, key: String): ?Int32 {
    return match (object.get(key)) {
        case Some(value) => Some(Int32(value.asInt().getValue()))
        case None => None
    }
}

public func jsonOptionalInt64Field(object: CjJsonObject, key: String): ?Int64 {
    return match (object.get(key)) {
        case Some(value) => Some(value.asInt().getValue())
        case None => None
    }
}

public func jsonOptionalUInt32Field(object: CjJsonObject, key: String): ?UInt32 {
    return match (object.get(key)) {
        case Some(value) => Some(UInt32(value.asInt().getValue()))
        case None => None
    }
}

public func jsonOptionalUInt64Field(object: CjJsonObject, key: String): ?UInt64 {
    return match (object.get(key)) {
        case Some(value) => Some(UInt64(value.asInt().getValue()))
        case None => None
    }
}

public func jsonRawField(object: CjJsonObject, key: String, fallback: String): String {
    return match (object.get(key)) {
        case Some(value) => value.toJsonString()
        case None => fallback
    }
}

public func jsonOptionalRawField(object: CjJsonObject, key: String): ?String {
    return match (object.get(key)) {
        case Some(value) => Some(value.toJsonString())
        case None => None
    }
}

public func enumWireIndex<T>(order: Array<T>, value: T): Int64 {
    var index: Int64 = 0
    for (item in order) {
        if (item == value) {
            return index
        }
        index = index + 1
    }
    return 0
}

public func enumFromWireIndex<T>(order: Array<T>, index: Int64, fallback: T): T {
    var current: Int64 = 0
    for (item in order) {
        if (current == index) {
            return item
        }
        current = current + 1
    }
    return fallback
}

public func jsonEnumField<T>(order: Array<T>, object: CjJsonObject, key: String, fallback: T): T {
    return match (object.get(key)) {
        case Some(value) => enumFromWireIndex(order, value.asInt().getValue(), fallback)
        case None => fallback
    }
}

public func jsonOptionalEnumField<T>(order: Array<T>, object: CjJsonObject, key: String): ?T {
    return match (object.get(key)) {
        case Some(value) => Some(enumFromWireIndex(order, value.asInt().getValue(), order[0]))
        case None => None
    }
}

public func conversationTypeWireValue(value: ConversationType): String {
    if (value == ConversationType.Single) { return "single" }
    if (value == ConversationType.Group) { return "group" }
    if (value == ConversationType.Ai) { return "ai" }
    if (value == ConversationType.System) { return "system" }
    if (value == ConversationType.Customer) { return "customer" }
    if (value == ConversationType.Temp) { return "temp" }
    if (value == ConversationType.Channel) { return "channel" }
    if (value == ConversationType.Broadcast) { return "broadcast" }
    return "unspecified"
}

public func conversationTypeFromWireString(value: String): ConversationType {
    if (value == "single") { return ConversationType.Single }
    if (value == "group") { return ConversationType.Group }
    if (value == "ai") { return ConversationType.Ai }
    if (value == "system") { return ConversationType.System }
    if (value == "customer") { return ConversationType.Customer }
    if (value == "temp") { return ConversationType.Temp }
    if (value == "channel") { return ConversationType.Channel }
    if (value == "broadcast") { return ConversationType.Broadcast }
    return ConversationType.Unspecified
}

public func conversationTypeFromWireValue(value: CjJsonValue): ConversationType {
    try {
        return conversationTypeFromWireString(value.asString().getValue())
    } catch (_) {
        return ConversationType.Unspecified
    }
}

public func jsonConversationTypeField(object: CjJsonObject, key: String, fallback: ConversationType): ConversationType {
    return match (object.get(key)) {
        case Some(value) => conversationTypeFromWireValue(value)
        case None => fallback
    }
}

public func timelineSyncStateWireValue(value: TimelineSyncState): String {
    if (value == TimelineSyncState.Synced) { return "synced" }
    if (value == TimelineSyncState.Partial) { return "partial" }
    return "localReady"
}

public func timelineSyncStateFromWireString(value: String): TimelineSyncState {
    if (value == "synced") { return TimelineSyncState.Synced }
    if (value == "partial") { return TimelineSyncState.Partial }
    return TimelineSyncState.LocalReady
}

public func timelineSyncStateFromWireValue(value: CjJsonValue): TimelineSyncState {
    try {
        return timelineSyncStateFromWireString(value.asString().getValue())
    } catch (_) {
        return TimelineSyncState.LocalReady
    }
}

public func jsonTimelineSyncStateField(object: CjJsonObject, key: String, fallback: TimelineSyncState): TimelineSyncState {
    return match (object.get(key)) {
        case Some(value) => timelineSyncStateFromWireValue(value)
        case None => fallback
    }
}

public func networkInterfaceKindWireValue(value: NetworkInterfaceKind): String {
    if (value == NetworkInterfaceKind.Wifi) { return "wifi" }
    if (value == NetworkInterfaceKind.Cellular) { return "cellular" }
    if (value == NetworkInterfaceKind.Ethernet) { return "ethernet" }
    if (value == NetworkInterfaceKind.Other) { return "other" }
    return "unknown"
}

public func networkInterfaceKindFromWireString(value: String): NetworkInterfaceKind {
    if (value == "wifi") { return NetworkInterfaceKind.Wifi }
    if (value == "cellular") { return NetworkInterfaceKind.Cellular }
    if (value == "ethernet") { return NetworkInterfaceKind.Ethernet }
    if (value == "other") { return NetworkInterfaceKind.Other }
    return NetworkInterfaceKind.Unknown
}

public func jsonOptionalNetworkInterfaceKindField(object: CjJsonObject, key: String): ?NetworkInterfaceKind {
    return match (object.get(key)) {
        case Some(value) => Some(networkInterfaceKindFromWireString(value.asString().getValue()))
        case None => None
    }
}

public func messageContentTypeWireValue(value: MessageContentType): String {
    if (value == MessageContentType.Text) { return "text" }
    if (value == MessageContentType.Image) { return "image" }
    if (value == MessageContentType.Video) { return "video" }
    if (value == MessageContentType.Audio) { return "audio" }
    if (value == MessageContentType.File) { return "file" }
    if (value == MessageContentType.Location) { return "location" }
    if (value == MessageContentType.Card) { return "card" }
    if (value == MessageContentType.Sticker) { return "sticker" }
    if (value == MessageContentType.Emoji) { return "emoji" }
    if (value == MessageContentType.Quote) { return "quote" }
    if (value == MessageContentType.LinkCard) { return "link_card" }
    if (value == MessageContentType.Forward) { return "forward" }
    if (value == MessageContentType.Thread) { return "thread" }
    if (value == MessageContentType.AppCard) { return "app_card" }
    if (value == MessageContentType.RichText) { return "rich_text" }
    if (value == MessageContentType.ImageGroup) { return "image_group" }
    if (value == MessageContentType.System) { return "system" }
    if (value == MessageContentType.Notification) { return "notification" }
    if (value == MessageContentType.Placeholder) { return "placeholder" }
    return "custom"
}

public func messageContentTypeFromWireString(value: String): MessageContentType {
    if (value == "text") { return MessageContentType.Text }
    if (value == "image") { return MessageContentType.Image }
    if (value == "video") { return MessageContentType.Video }
    if (value == "audio") { return MessageContentType.Audio }
    if (value == "file") { return MessageContentType.File }
    if (value == "location") { return MessageContentType.Location }
    if (value == "card") { return MessageContentType.Card }
    if (value == "sticker") { return MessageContentType.Sticker }
    if (value == "emoji") { return MessageContentType.Emoji }
    if (value == "quote") { return MessageContentType.Quote }
    if (value == "link_card") { return MessageContentType.LinkCard }
    if (value == "forward") { return MessageContentType.Forward }
    if (value == "thread") { return MessageContentType.Thread }
    if (value == "app_card") { return MessageContentType.AppCard }
    if (value == "rich_text") { return MessageContentType.RichText }
    if (value == "image_group") { return MessageContentType.ImageGroup }
    if (value == "system") { return MessageContentType.System }
    if (value == "notification") { return MessageContentType.Notification }
    if (value == "placeholder") { return MessageContentType.Placeholder }
    return MessageContentType.Custom
}

public func messageContentTypeFromWireValue(value: CjJsonValue): MessageContentType {
    try {
        return messageContentTypeFromWireString(value.asString().getValue())
    } catch (_) {
        return MessageContentType.Custom
    }
}

public func jsonMessageContentTypeField(object: CjJsonObject, key: String, fallback: MessageContentType): MessageContentType {
    return match (object.get(key)) {
        case Some(value) => messageContentTypeFromWireValue(value)
        case None => fallback
    }
}

public func messageBuildOpWireValue(value: MessageBuildOp): String {
    if (value == MessageBuildOp.CreateQuote) { return "create_quote" }
    if (value == MessageBuildOp.CreateThreadReply) { return "create_thread_reply" }
    if (value == MessageBuildOp.CreateForward) { return "create_forward" }
    if (value == MessageBuildOp.CreateImage) { return "create_image" }
    if (value == MessageBuildOp.CreateImageGroup) { return "create_image_group" }
    if (value == MessageBuildOp.CreateVideo) { return "create_video" }
    if (value == MessageBuildOp.CreateAudio) { return "create_audio" }
    if (value == MessageBuildOp.CreateFile) { return "create_file" }
    if (value == MessageBuildOp.CreateEmoji) { return "create_emoji" }
    if (value == MessageBuildOp.CreateLocation) { return "create_location" }
    if (value == MessageBuildOp.CreateSticker) { return "create_sticker" }
    if (value == MessageBuildOp.CreateLinkCard) { return "create_link_card" }
    if (value == MessageBuildOp.CreateCard) { return "create_card" }
    if (value == MessageBuildOp.CreateRichDoc) { return "create_rich_doc" }
    if (value == MessageBuildOp.CreateSystem) { return "create_system" }
    if (value == MessageBuildOp.CreateNotification) { return "create_notification" }
    if (value == MessageBuildOp.CreateCustom) { return "create_custom" }
    if (value == MessageBuildOp.CreatePlaceholder) { return "create_placeholder" }
    if (value == MessageBuildOp.CreateWithContent) { return "create_with_content" }
    return "create_text"
}

public func messageBuildOpFromWireString(value: String): MessageBuildOp {
    if (value == "create_quote") { return MessageBuildOp.CreateQuote }
    if (value == "create_thread_reply") { return MessageBuildOp.CreateThreadReply }
    if (value == "create_forward") { return MessageBuildOp.CreateForward }
    if (value == "create_image") { return MessageBuildOp.CreateImage }
    if (value == "create_image_group") { return MessageBuildOp.CreateImageGroup }
    if (value == "create_video") { return MessageBuildOp.CreateVideo }
    if (value == "create_audio") { return MessageBuildOp.CreateAudio }
    if (value == "create_file") { return MessageBuildOp.CreateFile }
    if (value == "create_emoji") { return MessageBuildOp.CreateEmoji }
    if (value == "create_location") { return MessageBuildOp.CreateLocation }
    if (value == "create_sticker") { return MessageBuildOp.CreateSticker }
    if (value == "create_link_card") { return MessageBuildOp.CreateLinkCard }
    if (value == "create_card") { return MessageBuildOp.CreateCard }
    if (value == "create_rich_doc") { return MessageBuildOp.CreateRichDoc }
    if (value == "create_system") { return MessageBuildOp.CreateSystem }
    if (value == "create_notification") { return MessageBuildOp.CreateNotification }
    if (value == "create_custom") { return MessageBuildOp.CreateCustom }
    if (value == "create_placeholder") { return MessageBuildOp.CreatePlaceholder }
    if (value == "create_with_content") { return MessageBuildOp.CreateWithContent }
    return MessageBuildOp.CreateText
}

public func messageBuildOpFromWireValue(value: CjJsonValue): MessageBuildOp {
    try {
        return messageBuildOpFromWireString(value.asString().getValue())
    } catch (_) {
        return MessageBuildOp.CreateText
    }
}

public func jsonMessageBuildOpField(object: CjJsonObject, key: String, fallback: MessageBuildOp): MessageBuildOp {
    return match (object.get(key)) {
        case Some(value) => messageBuildOpFromWireValue(value)
        case None => fallback
    }
}

let MESSAGE_SEARCH_KIND_WIRE_ORDER: Array<MessageSearchKind> = [MessageSearchKind.Message, MessageSearchKind.Text, MessageSearchKind.Media, MessageSearchKind.Image, MessageSearchKind.Video, MessageSearchKind.Audio, MessageSearchKind.File]
let SDK_EVENT_KIND_WIRE_ORDER: Array<SdkEventKind> = [SdkEventKind.Lifecycle, SdkEventKind.Connection, SdkEventKind.Message, SdkEventKind.Notification, SdkEventKind.Conversation, SdkEventKind.Sync, SdkEventKind.Extension, SdkEventKind.ExtensionEvent, SdkEventKind.Presence, SdkEventKind.Media, SdkEventKind.Plugin, SdkEventKind.View]
let LIFECYCLE_EVENT_NAME_WIRE_ORDER: Array<LifecycleEventName> = [LifecycleEventName.Initializing, LifecycleEventName.Initialized, LifecycleEventName.InitFailed, LifecycleEventName.LoginSucceeded, LifecycleEventName.LoginFailed, LifecycleEventName.LoggedOut, LifecycleEventName.Disposed]
let MESSAGE_EVENT_NAME_WIRE_ORDER: Array<MessageEventName> = [MessageEventName.Received, MessageEventName.ReceivedBatch, MessageEventName.SendAck, MessageEventName.SendFailed, MessageEventName.Recalled, MessageEventName.Typing, MessageEventName.Edited, MessageEventName.ReactionChanged, MessageEventName.Deleted, MessageEventName.ReadReceipt, MessageEventName.BurnScheduled, MessageEventName.Burned, MessageEventName.HardDeleted, MessageEventName.Pinned, MessageEventName.Unpinned, MessageEventName.Marked, MessageEventName.Unmarked, MessageEventName.RetentionScheduled, MessageEventName.RetentionExpired, MessageEventName.RetentionPurged, MessageEventName.PresenceChanged, MessageEventName.Custom, MessageEventName.PluginStateChanged, MessageEventName.ReadSummariesChanged]
let CONVERSATION_EVENT_NAME_WIRE_ORDER: Array<ConversationEventName> = [ConversationEventName.Synced, ConversationEventName.Created, ConversationEventName.Updated, ConversationEventName.UnreadCountChanged, ConversationEventName.Deleted]
let SYNC_EVENT_NAME_WIRE_ORDER: Array<SyncEventName> = [SyncEventName.StateChanged, SyncEventName.Started, SyncEventName.Finished, SyncEventName.Failed, SyncEventName.Progress, SyncEventName.TaskCompleted, SyncEventName.ResyncNeeded]
let PROGRESS_EVENT_NAME_WIRE_ORDER: Array<ProgressEventName> = [ProgressEventName.SyncProgress, ProgressEventName.UploadProgress, ProgressEventName.DownloadProgress]

public func booleanResponseFromWire(raw: String): BooleanResponse {
    if (raw == "true") { return BooleanResponse(true) }
    if (raw == "false") { return BooleanResponse(false) }
    return booleanResponseFromJson(raw)
}

public func appStateWireValue(value: AppState): String {
    return match (value) {
        case AppState.Foreground => "foreground"
        case AppState.Background => "background"
    }
}

public func setAppStateRequestToJson(request: SetAppStateRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "appState", appStateWireValue(request.appState))
    return json.toJsonString()
}

public func setConnectTokenRefresherRequestToJson(request: SetConnectTokenRefresherRequest): String {
    let json = CjJsonObject()
    jsonPutBool(json, "enabled", request.enabled)
    return json.toJsonString()
}

public func completeConnectTokenRefreshRequestToJson(request: CompleteConnectTokenRefreshRequest): String {
    let json = CjJsonObject()
    jsonPutInt(json, "requestId", Int64(request.requestId))
    match (request.token) {
        case Some(value) => jsonPutString(json, "token", value)
        case None => ()
    }
    return json.toJsonString()
}

public func setHeartbeatNatTimeoutRequestToJson(request: SetHeartbeatNatTimeoutRequest): String {
    let json = CjJsonObject()
    match (request.natTimeoutSecs) {
        case Some(value) => jsonPutInt(json, "natTimeoutSecs", Int64(value))
        case None => ()
    }
    return json.toJsonString()
}

public func setHeartbeatNatTimeoutRequestFromJson(raw: String): SetHeartbeatNatTimeoutRequest {
    return setHeartbeatNatTimeoutRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func setHeartbeatNatTimeoutRequestFromObject(object: CjJsonObject): SetHeartbeatNatTimeoutRequest {
    let natTimeoutSecs: ?UInt32 = jsonOptionalUInt32Field(object, "natTimeoutSecs")
    return SetHeartbeatNatTimeoutRequest(
        natTimeoutSecs: natTimeoutSecs
    )
}

public func setProtocolModeRequestToJson(request: SetProtocolModeRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "mode", request.mode)
    return json.toJsonString()
}

public func coreEndpointsToJson(request: CoreEndpoints): String {
    let json = CjJsonObject()
    jsonPutString(json, "baseUrl", request.baseUrl)
    jsonPutString(json, "websocketUrl", request.websocketUrl)
    match (request.quicUrl) {
        case Some(value) => jsonPutString(json, "quicUrl", value)
        case None => ()
    }
    match (request.mediaBaseUrl) {
        case Some(value) => jsonPutString(json, "mediaBaseUrl", value)
        case None => ()
    }
    return json.toJsonString()
}

public func endpointUpdateFromJson(raw: String): EndpointUpdate {
    let object = wireDecodeResponseObject(jsonObjectFromRaw(raw))
    let revision = match (jsonUInt32OrNone(object, "revision")) {
        case Some(value) => value
        case None => throw Exception("Missing endpoint revision")
    }
    return EndpointUpdate(changed: jsonBoolField(object, "changed", false), revision: revision)
}

public func networkChangeRequestToJson(request: NetworkChangeRequest): String {
    let json = CjJsonObject()
    match (request.available) {
        case Some(value) => jsonPutBool(json, "available", value)
        case None => ()
    }
    match (request.interfaceValue) {
        case Some(value) => jsonPutString(json, "interface", networkInterfaceKindWireValue(value))
        case None => ()
    }
    match (request.expensive) {
        case Some(value) => jsonPutBool(json, "expensive", value)
        case None => ()
    }
    match (request.metered) {
        case Some(value) => jsonPutBool(json, "metered", value)
        case None => ()
    }
    match (request.reason) {
        case Some(value) => jsonPutString(json, "reason", value)
        case None => ()
    }
    match (request.fingerprintHint) {
        case Some(value) => jsonPutString(json, "fingerprintHint", value)
        case None => ()
    }
    return json.toJsonString()
}

public func networkChangeRequestFromJson(raw: String): NetworkChangeRequest {
    return networkChangeRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func networkChangeRequestFromObject(object: CjJsonObject): NetworkChangeRequest {
    let available: ?Bool = jsonOptionalBoolField(object, "available")
    let interfaceValue: ?NetworkInterfaceKind = jsonOptionalNetworkInterfaceKindField(object, "interface")
    let expensive: ?Bool = jsonOptionalBoolField(object, "expensive")
    let metered: ?Bool = jsonOptionalBoolField(object, "metered")
    let reason: ?String = jsonOptionalStringField(object, "reason")
    let fingerprintHint: ?String = jsonOptionalStringField(object, "fingerprintHint")
    return NetworkChangeRequest(
        available: available,
        interfaceValue: interfaceValue,
        expensive: expensive,
        metered: metered,
        reason: reason,
        fingerprintHint: fingerprintHint
    )
}

// Every ConnectionStatus field is on the wire and null without a value; these read null, a missing key or a value of
// another type as None.
func jsonUInt32OrNone(object: CjJsonObject, key: String): ?UInt32 {
    match (object.get(key)) {
        case Some(value) =>
            try {
                return Some(UInt32(value.asInt().getValue()))
            } catch (_) {
                return None
            }
        case None => return None
    }
}

func jsonInt64OrNone(object: CjJsonObject, key: String): ?Int64 {
    match (object.get(key)) {
        case Some(value) =>
            try {
                return Some(value.asInt().getValue())
            } catch (_) {
                return None
            }
        case None => return None
    }
}

func jsonUInt64OrNone(object: CjJsonObject, key: String): ?UInt64 {
    match (object.get(key)) {
        case Some(value) =>
            try {
                return Some(UInt64(value.asInt().getValue()))
            } catch (_) {
                return None
            }
        case None => return None
    }
}

func jsonFloat64OrNone(object: CjJsonObject, key: String): ?Float64 {
    match (object.get(key)) {
        case Some(value) =>
            try {
                return Some(Float64.parse(value.toJsonString()))
            } catch (_) {
                return None
            }
        case None => return None
    }
}

public func connectionPhaseWireValue(value: ConnectionPhase): String {
    return match (value) {
        case ConnectionPhase.Idle => "idle"
        case ConnectionPhase.Connecting => "connecting"
        case ConnectionPhase.Syncing => "syncing"
        case ConnectionPhase.Online => "online"
        case ConnectionPhase.Switching => "switching"
        case ConnectionPhase.Reconnecting => "reconnecting"
        case ConnectionPhase.WaitingForNetwork => "waitingForNetwork"
        case ConnectionPhase.ServiceUnavailable => "serviceUnavailable"
        case ConnectionPhase.ActionRequired => "actionRequired"
    }
}

// The phase is what every host shows: an unknown or missing phase breaks the status contract and throws.
public func connectionPhaseFromWireString(value: String): ConnectionPhase {
    if (value == "idle") { return ConnectionPhase.Idle }
    if (value == "connecting") { return ConnectionPhase.Connecting }
    if (value == "syncing") { return ConnectionPhase.Syncing }
    if (value == "online") { return ConnectionPhase.Online }
    if (value == "switching") { return ConnectionPhase.Switching }
    if (value == "reconnecting") { return ConnectionPhase.Reconnecting }
    if (value == "waitingForNetwork") { return ConnectionPhase.WaitingForNetwork }
    if (value == "serviceUnavailable") { return ConnectionPhase.ServiceUnavailable }
    if (value == "actionRequired") { return ConnectionPhase.ActionRequired }
    throw Exception(
        "FlareSdkException(code=invalidParameter, operation=wire.decode, field=ConnectionStatus.phase, expected=ConnectionPhase, message=ConnectionStatus.phase must be a connection phase, got ${value})"
    )
}

public func connectionQualityWireValue(value: ConnectionQuality): String {
    return match (value) {
        case ConnectionQuality.Good => "good"
        case ConnectionQuality.Poor => "poor"
    }
}

// Line quality is informational: an unknown value reads as absent.
public func connectionQualityFromWireString(value: String): ?ConnectionQuality {
    if (value == "good") { return Some(ConnectionQuality.Good) }
    if (value == "poor") { return Some(ConnectionQuality.Poor) }
    return None
}

// Payload of `connection://status` and the value of `connection.getStatus`.
public func connectionStatusFromJson(raw: String): ConnectionStatus {
    return connectionStatusFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func connectionStatusFromObject(object: CjJsonObject): ConnectionStatus {
    let phase = connectionPhaseFromWireString(match (jsonStringOrNone(object, "phase")) {
        case Some(value) => value
        case None => ""
    })
    let quality: ?ConnectionQuality = match (jsonStringOrNone(object, "quality")) {
        case Some(value) => connectionQualityFromWireString(value)
        case None => None
    }
    let attempt = match (jsonUInt32OrNone(object, "attempt")) {
        case Some(value) => value
        case None => UInt32(0)
    }
    return ConnectionStatus(
        phase: phase,
        quality: quality,
        protocol: jsonStringOrNone(object, "protocol"),
        endpointRevision: jsonUInt32OrNone(object, "endpointRevision"),
        rttMs: jsonUInt32OrNone(object, "rttMs"),
        attempt: attempt,
        nextRetryAt: jsonInt64OrNone(object, "nextRetryAt"),
        reason: jsonStringOrNone(object, "reason"),
        developmentMode: jsonBoolField(object, "developmentMode", false)
    )
}

// Payload of the coarse sync state hint (`connection.sync_state_changed`); it never fails to decode.
public func connectionSyncStateEventFromJson(raw: String): ConnectionSyncStateEvent {
    try {
        return connectionSyncStateEventFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
    } catch (_) {
        return ConnectionSyncStateEvent(state: "")
    }
}

public func connectionSyncStateEventFromObject(object: CjJsonObject): ConnectionSyncStateEvent {
    return ConnectionSyncStateEvent(
        state: match (jsonStringOrNone(object, "state")) {
            case Some(value) => value
            case None => ""
        }
    )
}

// Payload of `access://switched`.
// Payload of `access://changed`.
public func runtimeHealthResponseFromJson(raw: String): RuntimeHealthResponse {
    return runtimeHealthResponseFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func runtimeHealthResponseFromObject(object: CjJsonObject): RuntimeHealthResponse {
    return RuntimeHealthResponse(
        metricsEnabled: jsonBoolField(object, "metricsEnabled", false),
        state: jsonStringField(object, "state", ""),
        stateCode: Int32(jsonIntField(object, "stateCode", 0)),
        sessionGeneration: UInt64(jsonIntField(object, "sessionGeneration", 0)),
        rawSubscriberDroppedTotal: UInt64(jsonIntField(object, "rawSubscriberDroppedTotal", 0)),
        metricsJson: jsonStringField(object, "metricsJson", "")
    )
}

// `ViewSnapshot.data` stays raw JSON; the view type says how to read it.
public func viewSnapshotFromObject(object: CjJsonObject): ViewSnapshot {
    return ViewSnapshot(
        viewType: jsonStringField(object, "viewType", ""),
        data: jsonRawField(object, "data", "{}")
    )
}

public func viewOpenResponseFromJson(raw: String): ViewOpenResponse {
    return viewOpenResponseFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func viewOpenResponseFromObject(object: CjJsonObject): ViewOpenResponse {
    let snapshot = match (object.get("snapshot")) {
        case Some(value) => match (jsonObjectOrNone(value)) {
            case Some(inner) => viewSnapshotFromObject(inner)
            case None => ViewSnapshot(viewType: "", data: "{}")
        }
        case None => ViewSnapshot(viewType: "", data: "{}")
    }
    return ViewOpenResponse(
        viewId: jsonStringField(object, "viewId", ""),
        revision: UInt64(jsonIntField(object, "revision", 0)),
        snapshot: snapshot
    )
}

public func timelineViewPageResponseFromJson(raw: String): TimelineViewPageResponse {
    return timelineViewPageResponseFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func timelineViewPageResponseFromObject(object: CjJsonObject): TimelineViewPageResponse {
    return TimelineViewPageResponse(
        viewId: jsonStringField(object, "viewId", ""),
        loadedCount: UInt32(jsonIntField(object, "loadedCount", 0)),
        revision: UInt64(jsonIntField(object, "revision", 0))
    )
}

public func closeViewResponseFromJson(raw: String): CloseViewResponse {
    return closeViewResponseFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func closeViewResponseFromObject(object: CjJsonObject): CloseViewResponse {
    return CloseViewResponse(
        closed: jsonBoolField(object, "closed", false)
    )
}

public func serverClockResponseToJson(request: ServerClockResponse): String {
    let json = CjJsonObject()
    jsonPutInt(json, "offsetMs", request.offsetMs)
    jsonPutBool(json, "estimated", request.estimated)
    return json.toJsonString()
}

public func serverClockResponseFromJson(raw: String): ServerClockResponse {
    return serverClockResponseFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func serverClockResponseFromObject(object: CjJsonObject): ServerClockResponse {
    let offsetMs = jsonIntField(object, "offsetMs", 0)
    let estimated = jsonBoolField(object, "estimated", false)
    return ServerClockResponse(
        offsetMs: offsetMs,
        estimated: estimated
    )
}

public func updateConversationDraftRequestToJson(request: UpdateConversationDraftRequest): String {
    let json = CjJsonObject()
    jsonPutString(json, "conversationId", request.conversationId)
    match (request.draft) {
        case Some(value) => jsonPutString(json, "draft", value)
        case None => ()
    }
    return json.toJsonString()
}

public func updateConversationDraftRequestFromJson(raw: String): UpdateConversationDraftRequest {
    return updateConversationDraftRequestFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func updateConversationDraftRequestFromObject(object: CjJsonObject): UpdateConversationDraftRequest {
    let conversationId = jsonStringField(object, "conversationId", "")
    let draft: ?String = jsonOptionalStringField(object, "draft")
    return UpdateConversationDraftRequest(
        conversationId: conversationId,
        draft: draft
    )
}

public func heartbeatEffectiveIntervalResponseToJson(request: HeartbeatEffectiveIntervalResponse): String {
    let json = CjJsonObject()
    jsonPutBool(json, "connected", request.connected)
    match (request.intervalMs) {
        case Some(value) => jsonPutInt(json, "intervalMs", Int64(value))
        case None => ()
    }
    match (request.intervalSecs) {
        case Some(value) => jsonPutInt(json, "intervalSecs", Int64(value))
        case None => ()
    }
    return json.toJsonString()
}

public func heartbeatEffectiveIntervalResponseFromJson(raw: String): HeartbeatEffectiveIntervalResponse {
    return heartbeatEffectiveIntervalResponseFromObject(wireDecodeResponseObject(jsonObjectFromRaw(raw)))
}

public func heartbeatEffectiveIntervalResponseFromObject(object: CjJsonObject): HeartbeatEffectiveIntervalResponse {
    let connected = jsonBoolField(object, "connected", false)
    let intervalMs: ?UInt64 = jsonOptionalUInt64Field(object, "intervalMs")
    let intervalSecs: ?UInt64 = jsonOptionalUInt64Field(object, "intervalSecs")
    return HeartbeatEffectiveIntervalResponse(
        connected: connected,
        intervalMs: intervalMs,
        intervalSecs: intervalSecs
    )
}
