// GENERATED. Do not edit by hand.
export * from './CoreResponses';
export * from './WirePlugins';
import {
  AttachmentCandidate,
  CopyableImageRequest,
  PlanAttachmentsRequest,
  BodyLink,
  MessageKey,
  MessageLookupResponse,
  MediaUploadRecoveryRequest,
  MediaTransferRequest,
  MediaUploadRecovery,
  MediaTransferCancellation,
  CompleteConnectTokenRefreshRequest,
  ConnectionPhase,
  ConnectionQuality,
  ConnectionStatus,
  ConnectionSyncStateEvent,
  CoreEndpoints,
  EndpointUpdate,
  PluginUiEvaluationRequest,
  PluginCommandRequest,
  CloseViewRequest,
  CloseViewResponse,
  ConversationVersion,
  ConversationParticipant,
  ConversationMemberRequest,
  ConversationMemberResponse,
  ConversationLookupResponse,
  TimelineFreshness,
  ConfirmationRequest,
  SendConfirmation,
  SendConfirmationState,
  Conversation,
  ConversationType,
  DisplayName,
  DisplayNameKind,
  ListConversationsResponse,
  ListMessagesResponse,
  LoadNewerTimelineViewRequest,
  LoadOlderTimelineViewRequest,
  Message,
  MessageContent,
  MessageContentType,
  MessageLocalState,
  MessagePreview,
  MessageReadReceiptMembersRequest,
  MessageReadSummary,
  MessageReceiptStatus,
  MessageReceiptView,
  MessageSendStage,
  NameEntity,
  NameSource,
  NetworkChangeRequest,
  OpenConversationListViewRequest,
  OpenTimelineViewRequest,
  PrefetchGalleryRequest,
  ReactionEntry,
  RuntimeHealthResponse,
  SendMessageRequest,
  SendMessageResponse,
  ServerClockResponse,
  SetAppStateRequest,
  SetProtocolModeRequest,
  SetConnectTokenRefresherRequest,
  SyncConversationSummariesResponse,
  UpdateConversationDraftRequest,
  TimelineViewPageResponse,
  TimelineViewRequest,
  TimelineViewSnapshot,
  ViewDelta,
  ViewDeltaOp,
  ViewOpenResponse,
  ViewSnapshot,
  ViewUpdate,
} from '../../model';
import { FlareSdkException } from '../../bridge/FlareSdkException';
import { SdkErrorCodes } from '../../contract/SdkContract';

export function pluginUiEvaluationRequestToMap(request: PluginUiEvaluationRequest): Record<string, Object> {
  return { payload: request.payload };
}

export function messageReadReceiptMembersRequestToMap(request: MessageReadReceiptMembersRequest): Record<string, Object> {
  return { payload: request.payload };
}

export function pluginCommandRequestToMap(request: PluginCommandRequest): Record<string, Object> {
  return { payload: request.payload };
}

export function enumWireIndex<T>(order: ReadonlyArray<T>, value: T): number {
  const index = order.indexOf(value);
  return index >= 0 ? index : 0;
}

export function conversationTypeWireValue(value: ConversationType): string {
  return value;
}

export function timelineSyncStateWireValue(value: TimelineSyncState): string {
  return value;
}

export function setProtocolModeRequestToMap(request: SetProtocolModeRequest): Record<string, Object> {
  return { mode: request.mode };
}

export function coreEndpointsToMap(request: CoreEndpoints): Record<string, Object> {
  return {
    baseUrl: request.baseUrl,
    websocketUrl: request.websocketUrl,
    ...(request.quicUrl !== undefined ? { quicUrl: request.quicUrl } : {}),
    ...(request.mediaBaseUrl !== undefined ? { mediaBaseUrl: request.mediaBaseUrl } : {}),
  };
}

export function endpointUpdateFromJson(value: Object | undefined): EndpointUpdate {
  const json = recordValue(value);
  return { changed: field(json, 'changed') === true, revision: intValue(field(json, 'revision')) };
}

export function networkChangeRequestToMap(request: NetworkChangeRequest): Record<string, Object> {
  return {
    ...(request.available !== undefined ? { available: request.available } : {}),
    ...(request.interface !== undefined ? { interface: request.interface } : {}),
    ...(request.expensive !== undefined ? { expensive: request.expensive } : {}),
    ...(request.metered !== undefined ? { metered: request.metered } : {}),
    ...(request.reason !== undefined ? { reason: request.reason } : {}),
    ...(request.fingerprintHint !== undefined ? { fingerprintHint: request.fingerprintHint } : {}),
  };
}

export function setAppStateRequestToMap(request: SetAppStateRequest): Record<string, Object> {
  return {
    appState: request.appState,
  };
}

export function setConnectTokenRefresherRequestToMap(request: SetConnectTokenRefresherRequest): Record<string, Object> {
  return {
    enabled: request.enabled,
  };
}

export function completeConnectTokenRefreshRequestToMap(request: CompleteConnectTokenRefreshRequest): Record<string, Object> {
  return {
    requestId: request.requestId,
    ...(request.token !== undefined ? { token: request.token } : {}),
  };
}

export function updateConversationDraftRequestToMap(request: UpdateConversationDraftRequest): Record<string, Object> {
  return {
    conversationId: request.conversationId,
    ...(request.draft !== undefined ? { draft: request.draft } : {}),
  };
}



const CONVERSATION_TYPE_WIRE_VALUES: ConversationType[] = [ConversationType.Unspecified, ConversationType.Single, ConversationType.Group, ConversationType.Ai, ConversationType.System, ConversationType.Customer, ConversationType.Temp, ConversationType.Channel, ConversationType.Broadcast];
const MESSAGE_CONTENT_TYPE_WIRE_VALUES: MessageContentType[] = [MessageContentType.Text, MessageContentType.Image, MessageContentType.Video, MessageContentType.Audio, MessageContentType.File, MessageContentType.Location, MessageContentType.Card, MessageContentType.Sticker, MessageContentType.Emoji, MessageContentType.Quote, MessageContentType.LinkCard, MessageContentType.Forward, MessageContentType.Thread, MessageContentType.AppCard, MessageContentType.RichText, MessageContentType.ImageGroup, MessageContentType.System, MessageContentType.Notification, MessageContentType.Custom, MessageContentType.Placeholder];
const MESSAGE_SEARCH_KIND_WIRE_ORDER: MessageSearchKind[] = [MessageSearchKind.Message, MessageSearchKind.Text, MessageSearchKind.Media, MessageSearchKind.Image, MessageSearchKind.Video, MessageSearchKind.Audio, MessageSearchKind.File];
const SDK_EVENT_KIND_WIRE_ORDER: SdkEventKind[] = [SdkEventKind.Lifecycle, SdkEventKind.Connection, SdkEventKind.Message, SdkEventKind.Notification, SdkEventKind.Conversation, SdkEventKind.Sync, SdkEventKind.Extension, SdkEventKind.ExtensionEvent, SdkEventKind.Presence, SdkEventKind.Media, SdkEventKind.Plugin, SdkEventKind.View];
const LIFECYCLE_EVENT_NAME_WIRE_ORDER: LifecycleEventName[] = [LifecycleEventName.Initializing, LifecycleEventName.Initialized, LifecycleEventName.InitFailed, LifecycleEventName.LoginSucceeded, LifecycleEventName.LoginFailed, LifecycleEventName.LoggedOut, LifecycleEventName.Disposed];
const CONNECTION_PHASE_WIRE_VALUES: ConnectionPhase[] = [ConnectionPhase.Idle, ConnectionPhase.Connecting, ConnectionPhase.Syncing, ConnectionPhase.Online, ConnectionPhase.Switching, ConnectionPhase.Reconnecting, ConnectionPhase.WaitingForNetwork, ConnectionPhase.ServiceUnavailable, ConnectionPhase.ActionRequired];
const CONNECTION_QUALITY_WIRE_VALUES: ConnectionQuality[] = [ConnectionQuality.Good, ConnectionQuality.Poor];
const MESSAGE_EVENT_NAME_WIRE_ORDER: MessageEventName[] = [MessageEventName.Received, MessageEventName.ReceivedBatch, MessageEventName.SendAck, MessageEventName.SendFailed, MessageEventName.Recalled, MessageEventName.Typing, MessageEventName.Edited, MessageEventName.ReactionChanged, MessageEventName.Deleted, MessageEventName.ReadReceipt, MessageEventName.BurnScheduled, MessageEventName.Burned, MessageEventName.HardDeleted, MessageEventName.Pinned, MessageEventName.Unpinned, MessageEventName.Marked, MessageEventName.Unmarked, MessageEventName.RetentionScheduled, MessageEventName.RetentionExpired, MessageEventName.RetentionPurged, MessageEventName.PresenceChanged, MessageEventName.Custom, MessageEventName.PluginStateChanged, MessageEventName.ReadSummariesChanged];
const CONVERSATION_EVENT_NAME_WIRE_ORDER: ConversationEventName[] = [ConversationEventName.Synced, ConversationEventName.Created, ConversationEventName.Updated, ConversationEventName.UnreadCountChanged, ConversationEventName.Deleted];
const SYNC_EVENT_NAME_WIRE_ORDER: SyncEventName[] = [SyncEventName.StateChanged, SyncEventName.Started, SyncEventName.Finished, SyncEventName.Failed, SyncEventName.Progress, SyncEventName.TaskCompleted, SyncEventName.ResyncNeeded];
const PROGRESS_EVENT_NAME_WIRE_ORDER: ProgressEventName[] = [ProgressEventName.SyncProgress, ProgressEventName.UploadProgress, ProgressEventName.DownloadProgress];



export function setHeartbeatNatTimeoutRequestToMap(request: SetHeartbeatNatTimeoutRequest): Record<string, Object> {
  return {
  ...(request.natTimeoutSecs !== undefined ? { natTimeoutSecs: request.natTimeoutSecs } : {}),
  };
}

export function heartbeatEffectiveIntervalResponseToMap(request: HeartbeatEffectiveIntervalResponse): Record<string, Object> {
  return {
  connected: request.connected,
  ...(request.intervalMs !== undefined ? { intervalMs: request.intervalMs } : {}),
  ...(request.intervalSecs !== undefined ? { intervalSecs: request.intervalSecs } : {}),
  };
}

export function conversationParticipantToMap(request: ConversationParticipant): Record<string, Object> {
  return {
  userId: request.userId,
  ...(request.roles.length > 0 ? { roles: request.roles } : {}),
  muted: request.muted,
  pinned: request.pinned,
  attributes: request.attributes,
  joinedAt: request.joinedAt,
  nickname: request.nickname,
  name: displayNameToMap(request.name),
  };
}

export function displayNameToMap(request: DisplayName): Record<string, Object> {
  return {
  kind: request.kind,
  ...(request.text !== undefined ? { text: request.text } : {}),
  ...(request.source !== undefined ? { source: request.source } : {}),
  ...(request.names !== undefined ? { names: request.names } : {}),
  ...(request.total !== undefined ? { total: request.total } : {}),
  ...(request.entity !== undefined ? { entity: request.entity } : {}),
  ...(request.idTail !== undefined ? { idTail: request.idTail } : {}),
  };
}

export function messagePreviewToMap(request: MessagePreview): Record<string, Object> {
  return {
  messageId: request.messageId,
  senderId: request.senderId,
  type: request.type,
  text: request.text,
  time: request.time,
  };
}

export function conversationToMap(request: Conversation): Record<string, Object> {
  return {
  conversationId: request.conversationId,
  conversationType: conversationTypeWireValue(request.conversationType),
  businessType: request.businessType,
  channelId: request.channelId,
  membersCount: request.membersCount,
  displayName: request.displayName,
  title: displayNameToMap(request.title),
  avatarUrl: request.avatarUrl,
  ...(request.remark !== undefined ? { remark: request.remark } : {}),
  ...(request.description !== undefined ? { description: request.description } : {}),
  ...(request.lastMessageId !== undefined ? { lastMessageId: request.lastMessageId } : {}),
  ...(request.lastSenderId !== undefined ? { lastSenderId: request.lastSenderId } : {}),
  ...(request.lastMessageAt !== undefined ? { lastMessageAt: request.lastMessageAt } : {}),
  ...(request.lastMessagePreview !== undefined ? { lastMessagePreview: request.lastMessagePreview } : {}),
  ...(request.lastMessage !== undefined ? { lastMessage: messagePreviewToMap(request.lastMessage) } : {}),
  lastSenderNickname: request.lastSenderNickname,
  ...(request.lastSender !== undefined ? { lastSender: displayNameToMap(request.lastSender) } : {}),
  lastSenderAvatarUrl: request.lastSenderAvatarUrl,
  unreadCount: request.unreadCount,
  lastReadSeq: request.lastReadSeq,
  peerReadSeq: request.peerReadSeq,
  maxSeq: request.maxSeq,
  visibleAfterSeq: request.visibleAfterSeq,
  isPinned: request.isPinned,
  isMuted: request.isMuted,
  isArchived: request.isArchived,
  version: request.version,
  updatedAt: request.updatedAt,
  createdAt: request.createdAt,
  ...(request.updatedAtTs !== undefined ? { updatedAtTs: request.updatedAtTs } : {}),
  ext: request.ext,
  participantVersion: request.participantVersion,
  ...(request.memberPreview.length > 0 ? { memberPreview: request.memberPreview.map((item) => conversationParticipantToMap(item)) } : {}),
  ...(request.draft !== undefined ? { draft: request.draft } : {}),
  mentionCount: request.mentionCount,
  mentionMe: request.mentionMe,
  ...(request.badge !== undefined ? { badge: request.badge } : {}),
  ...(request.role !== undefined ? { role: request.role } : {}),
  ...(request.participants.length > 0 ? { participants: request.participants.map((item) => conversationParticipantToMap(item)) } : {}),
  };
}

export function conversationListQueryToMap(request: ConversationListQuery): Record<string, Object> {
  return {
  ...(request.keyword !== undefined ? { keyword: request.keyword } : {}),
  includeArchived: request.includeArchived,
  unreadOnly: request.unreadOnly,
  mentionMeOnly: request.mentionMeOnly,
  pinnedOnly: request.pinnedOnly,
  mutedOnly: request.mutedOnly,
  hasDraftOnly: request.hasDraftOnly,
  hasMarkedMessages: request.hasMarkedMessages,
  ...(request.conversationTypes.length > 0 ? { conversationTypes: request.conversationTypes.map((v) => conversationTypeWireValue(v)) } : {}),
  ...(request.cursor !== undefined ? { cursor: request.cursor } : {}),
  ...(request.limit !== undefined ? { limit: request.limit } : {}),
  };
}

export function listConversationsResponseToMap(request: ListConversationsResponse): Record<string, Object> {
  return {
  ...(request.conversations.length > 0 ? { conversations: request.conversations.map((item) => conversationToMap(item)) } : {}),
  };
}

export function bootstrapHomeTimelineRequestToMap(request: BootstrapHomeTimelineRequest): Record<string, Object> {
  return {
  conversationLimit: request.conversationLimit,
  };
}

export function openConversationTimelineRequestToMap(request: OpenConversationTimelineRequest): Record<string, Object> {
  return {
  conversationId: request.conversationId,
  messageLimit: request.messageLimit,
  };
}

export function openTimelineViewRequestToMap(request: OpenTimelineViewRequest): Record<string, Object> {
  const out: Record<string, Object> = {
  conversationId: request.conversationId,
  messageLimit: request.messageLimit,
  };
  if (request.anchor !== undefined) {
    const anchor: Record<string, Object> = {};
    if (request.anchor.messageId !== undefined) {
      anchor['messageId'] = request.anchor.messageId;
    }
    if (request.anchor.seq !== undefined) {
      anchor['seq'] = request.anchor.seq;
    }
    out['anchor'] = anchor;
  }
  return out;
}

export function loadOlderTimelineViewRequestToMap(request: LoadOlderTimelineViewRequest): Record<string, Object> {
  return {
  viewId: request.viewId,
  messageLimit: request.messageLimit,
  };
}

export function loadNewerTimelineViewRequestToMap(request: LoadNewerTimelineViewRequest): Record<string, Object> {
  return {
  viewId: request.viewId,
  messageLimit: request.messageLimit,
  };
}

export function timelineViewRequestToMap(request: TimelineViewRequest): Record<string, Object> {
  return {
  viewId: request.viewId,
  };
}

export function prefetchGalleryRequestToMap(request: PrefetchGalleryRequest): Record<string, Object> {
  return {
  viewId: request.viewId,
  messageId: request.messageId,
  };
}

export function openConversationListViewRequestToMap(request: OpenConversationListViewRequest): Record<string, Object> {
  return {
  conversationLimit: request.conversationLimit,
  };
}

export function closeViewRequestToMap(request: CloseViewRequest): Record<string, Object> {
  return {
  viewId: request.viewId,
  };
}

export function homeTimelineSnapshotToMap(request: HomeTimelineSnapshot): Record<string, Object> {
  return {
  ...(request.conversations.length > 0 ? { conversations: request.conversations.map((item) => conversationToMap(item)) } : {}),
  totalUnread: request.totalUnread,
  freshness: request.freshness,
  syncState: timelineSyncStateWireValue(request.syncState),
  };
}

export function conversationTimelineSnapshotToMap(request: ConversationTimelineSnapshot): Record<string, Object> {
  return {
  ...(request.conversation !== undefined ? { conversation: conversationToMap(request.conversation) } : {}),
  ...(request.messages.length > 0 ? { messages: request.messages.map((item) => messageToMap(item)) } : {}),
  hasMore: request.hasMore,
  freshness: request.freshness,
  };
}

export function conversationVersionToMap(request: ConversationVersion): Record<string, Object> {
  return {
  conversationId: request.conversationId,
  version: request.version,
  };
}

export function syncConversationSummariesRequestToMap(request: SyncConversationSummariesRequest): Record<string, Object> {
  return {
  ...(request.knownVersions.length > 0 ? { knownVersions: request.knownVersions.map((item) => conversationVersionToMap(item)) } : {}),
  };
}

export function syncConversationSummariesResponseToMap(request: SyncConversationSummariesResponse): Record<string, Object> {
  return {
  ...(request.changedConversations.length > 0 ? { changedConversations: request.changedConversations.map((item) => conversationVersionToMap(item)) } : {}),
  };
}

export function reactionEntryToMap(request: ReactionEntry): Record<string, Object> {
  return {
  emoji: request.emoji,
  ...(request.userIds.length > 0 ? { userIds: request.userIds } : {}),
  count: request.count,
  };
}

export function messageLocalStateToMap(request: MessageLocalState): Record<string, Object> {
  return {
  sending: request.sending,
  failed: request.failed,
  isLocal: request.isLocal,
  sendOriginal: request.sendOriginal,
  sortTs: request.sortTs,
  uploadProgress: request.uploadProgress,
  uploading: request.uploading,
  };
}

export function messageContentToMap(request: MessageContent): Record<string, Object> {
  return {
  contentType: request.contentType,
  data: request.data,
  };
}

export function createTextMessageRequestToMap(request: CreateTextMessageRequest): Record<string, Object> {
  return {
  conversationId: request.conversationId,
  text: request.text,
  };
}

export function sendMessageRequestToMap(request: SendMessageRequest): Record<string, Object> {
  return {
  message: messageToMap(request.message),
  };
}

export function sendMessageResponseToMap(request: SendMessageResponse): Record<string, Object> {
  return {
  serverId: request.serverId,
  clientMsgId: request.clientMsgId,
  conversationId: request.conversationId,
  seq: request.seq,
  timestamp: request.timestamp,
  };
}

export function listMessagesRequestToMap(request: ListMessagesRequest): Record<string, Object> {
  return {
  conversationId: request.conversationId,
  beforeSeq: request.beforeSeq,
  limit: request.limit,
  };
}

export function listMessagesResponseToMap(request: ListMessagesResponse): Record<string, Object> {
  return {
  ...(request.messages.length > 0 ? { messages: request.messages.map((item) => messageToMap(item)) } : {}),
  };
}

export function messageSearchQueryToMap(request: MessageSearchQuery): Record<string, Object> {
  return {
  ...(request.keyword !== undefined ? { keyword: request.keyword } : {}),
  ...(request.conversationId !== undefined ? { conversationId: request.conversationId } : {}),
  ...(request.senderId !== undefined ? { senderId: request.senderId } : {}),
  ...(request.fromTime !== undefined ? { fromTime: request.fromTime } : {}),
  ...(request.toTime !== undefined ? { toTime: request.toTime } : {}),
  ...(request.kinds.length > 0 ? { kinds: request.kinds.map((v) => enumWireIndex(MESSAGE_SEARCH_KIND_WIRE_ORDER, v)) } : {}),
  limit: request.limit,
  includeRecalled: request.includeRecalled,
  };
}

export function mediaSourceInfoToMap(request: MediaSourceInfo): Record<string, Object> {
  return {
  ...(request.uuid !== undefined ? { uuid: request.uuid } : {}),
  ...(request.imageId !== undefined ? { imageId: request.imageId } : {}),
  ...(request.url !== undefined ? { url: request.url } : {}),
  ...(request.mimeType !== undefined ? { mimeType: request.mimeType } : {}),
  ...(request.size !== undefined ? { size: request.size } : {}),
  ...(request.width !== undefined ? { width: request.width } : {}),
  ...(request.height !== undefined ? { height: request.height } : {}),
  ...(request.durationMs !== undefined ? { durationMs: request.durationMs } : {}),
  };
}

export function textContentPayloadToMap(request: TextContentPayload): Record<string, Object> {
  return {
  text: request.text,
  };
}

export function imageContentPayloadToMap(request: ImageContentPayload): Record<string, Object> {
  return {
  ...(request.imageId !== undefined ? { imageId: request.imageId } : {}),
  ...(request.source !== undefined ? { source: mediaSourceInfoToMap(request.source) } : {}),
  ...(request.thumbnail !== undefined ? { thumbnail: mediaSourceInfoToMap(request.thumbnail) } : {}),
  ...(request.description !== undefined ? { description: request.description } : {}),
  };
}

export function imageGroupItemToMap(request: ImageGroupItem): Record<string, Object> {
  return {
  imageId: request.imageId,
  ...(request.url !== undefined ? { url: request.url } : {}),
  ...(request.title !== undefined ? { title: request.title } : {}),
  ...(request.width !== undefined ? { width: request.width } : {}),
  ...(request.height !== undefined ? { height: request.height } : {}),
  };
}

export function imageGroupContentPayloadToMap(request: ImageGroupContentPayload): Record<string, Object> {
  return {
  ...(request.images.length > 0 ? { images: request.images.map((item) => imageGroupItemToMap(item)) } : {}),
  ...(request.title !== undefined ? { title: request.title } : {}),
  };
}

export function videoContentPayloadToMap(request: VideoContentPayload): Record<string, Object> {
  return {
  ...(request.videoId !== undefined ? { videoId: request.videoId } : {}),
  ...(request.source !== undefined ? { source: mediaSourceInfoToMap(request.source) } : {}),
  ...(request.cover !== undefined ? { cover: mediaSourceInfoToMap(request.cover) } : {}),
  ...(request.description !== undefined ? { description: request.description } : {}),
  };
}

export function audioContentPayloadToMap(request: AudioContentPayload): Record<string, Object> {
  return {
  ...(request.audioId !== undefined ? { audioId: request.audioId } : {}),
  ...(request.source !== undefined ? { source: mediaSourceInfoToMap(request.source) } : {}),
  ...(request.durationMs !== undefined ? { durationMs: request.durationMs } : {}),
  };
}

export function fileContentPayloadToMap(request: FileContentPayload): Record<string, Object> {
  return {
  ...(request.fileId !== undefined ? { fileId: request.fileId } : {}),
  ...(request.name !== undefined ? { name: request.name } : {}),
  ...(request.url !== undefined ? { url: request.url } : {}),
  ...(request.mimeType !== undefined ? { mimeType: request.mimeType } : {}),
  ...(request.size !== undefined ? { size: request.size } : {}),
  };
}

export function emojiContentPayloadToMap(request: EmojiContentPayload): Record<string, Object> {
  return {
  emoji: request.emoji,
  };
}

export function stickerContentPayloadToMap(request: StickerContentPayload): Record<string, Object> {
  return {
  stickerId: request.stickerId,
  ...(request.packageId !== undefined ? { packageId: request.packageId } : {}),
  ...(request.url !== undefined ? { url: request.url } : {}),
  ...(request.width !== undefined ? { width: request.width } : {}),
  ...(request.height !== undefined ? { height: request.height } : {}),
  ...(request.format !== undefined ? { format: request.format } : {}),
  };
}

export function forwardSourceMessageToMap(request: ForwardSourceMessage): Record<string, Object> {
  return {
  sourceMessageId: request.sourceMessageId,
  ...(request.sourceConversationId !== undefined ? { sourceConversationId: request.sourceConversationId } : {}),
  ...(request.sourceSenderId !== undefined ? { sourceSenderId: request.sourceSenderId } : {}),
  ...(request.plainText !== undefined ? { plainText: request.plainText } : {}),
  };
}

export function forwardContentPayloadToMap(request: ForwardContentPayload): Record<string, Object> {
  return {
  merge: request.merge,
  ...(request.title !== undefined ? { title: request.title } : {}),
  ...(request.sourceMessages.length > 0 ? { sourceMessages: request.sourceMessages.map((item) => forwardSourceMessageToMap(item)) } : {}),
  };
}

export function messageBuildCatalogEntryToMap(request: MessageBuildCatalogEntry): Record<string, Object> {
  return {
  op: request.op,
  method: request.method,
  requestType: request.requestType,
  contentType: request.contentType,
  messageType: request.messageType,
  summary: request.summary,
  stability: request.stability,
  };
}

export function listMessageBuildCatalogResponseToMap(request: ListMessageBuildCatalogResponse): Record<string, Object> {
  return {
  ...(request.entries.length > 0 ? { entries: request.entries.map((item) => messageBuildCatalogEntryToMap(item)) } : {}),
  };
}

export function buildTypedMessageRequestToMap(request: BuildTypedMessageRequest): Record<string, Object> {
  return {
  conversationId: request.conversationId,
  op: request.op,
  data: request.data,
  };
}

export function buildTextMessageRequestToMap(request: BuildTextMessageRequest): Record<string, Object> {
  return {
  conversationId: request.conversationId,
  text: request.text,
  };
}

export function buildQuoteMessageRequestToMap(request: BuildQuoteMessageRequest): Record<string, Object> {
  return {
  conversationId: request.conversationId,
  quotedMessageId: request.quotedMessageId,
  text: request.text,
  ...(request.quotedSenderId !== undefined ? { quotedSenderId: request.quotedSenderId } : {}),
  ...(request.quotedTextPreview !== undefined ? { quotedTextPreview: request.quotedTextPreview } : {}),
  };
}

export function buildThreadReplyMessageRequestToMap(request: BuildThreadReplyMessageRequest): Record<string, Object> {
  return {
  conversationId: request.conversationId,
  threadId: request.threadId,
  text: request.text,
  };
}

export function buildForwardMessageRequestToMap(request: BuildForwardMessageRequest): Record<string, Object> {
  return {
  conversationId: request.conversationId,
  merge: request.merge,
  title: request.title,
  ...(request.sourceMessages.length > 0 ? { sourceMessages: request.sourceMessages.map((item) => messageToMap(item)) } : {}),
  };
}

export function buildImageMessageRequestToMap(request: BuildImageMessageRequest): Record<string, Object> {
  return {
  conversationId: request.conversationId,
  imageId: request.imageId,
  ...(request.payload !== undefined ? { payload: imageContentPayloadToMap(request.payload) } : {}),
  sendOriginal: request.sendOriginal ?? false,
  };
}

export function buildImageGroupMessageRequestToMap(request: BuildImageGroupMessageRequest): Record<string, Object> {
  return {
  conversationId: request.conversationId,
  payload: imageGroupContentPayloadToMap(request.payload),
  sendOriginal: request.sendOriginal ?? false,
  };
}

export function buildVideoMessageRequestToMap(request: BuildVideoMessageRequest): Record<string, Object> {
  return {
  conversationId: request.conversationId,
  videoId: request.videoId,
  ...(request.payload !== undefined ? { payload: videoContentPayloadToMap(request.payload) } : {}),
  };
}

export function buildAudioMessageRequestToMap(request: BuildAudioMessageRequest): Record<string, Object> {
  return {
  conversationId: request.conversationId,
  audioId: request.audioId,
  ...(request.payload !== undefined ? { payload: audioContentPayloadToMap(request.payload) } : {}),
  };
}

export function buildFileMessageRequestToMap(request: BuildFileMessageRequest): Record<string, Object> {
  return {
  conversationId: request.conversationId,
  fileId: request.fileId,
  ...(request.payload !== undefined ? { payload: fileContentPayloadToMap(request.payload) } : {}),
  };
}

export function buildEmojiMessageRequestToMap(request: BuildEmojiMessageRequest): Record<string, Object> {
  return {
  conversationId: request.conversationId,
  emoji: request.emoji,
  };
}

export function buildLocationMessageRequestToMap(request: BuildLocationMessageRequest): Record<string, Object> {
  return {
  conversationId: request.conversationId,
  latitude: request.latitude,
  longitude: request.longitude,
  ...(request.title !== undefined ? { title: request.title } : {}),
  ...(request.address !== undefined ? { address: request.address } : {}),
  };
}

export function buildStickerMessageRequestToMap(request: BuildStickerMessageRequest): Record<string, Object> {
  return {
  conversationId: request.conversationId,
  stickerId: request.stickerId,
  ...(request.packageId !== undefined ? { packageId: request.packageId } : {}),
  ...(request.payload !== undefined ? { payload: stickerContentPayloadToMap(request.payload) } : {}),
  };
}

export function buildLinkCardMessageRequestToMap(request: BuildLinkCardMessageRequest): Record<string, Object> {
  return {
  conversationId: request.conversationId,
  url: request.url,
  ...(request.title !== undefined ? { title: request.title } : {}),
  ...(request.description !== undefined ? { description: request.description } : {}),
  };
}

export function buildCardMessageRequestToMap(request: BuildCardMessageRequest): Record<string, Object> {
  return {
  conversationId: request.conversationId,
  id: request.id,
  ...(request.cardType !== undefined ? { cardType: request.cardType } : {}),
  ...(request.title !== undefined ? { title: request.title } : {}),
  ...(request.subtitle !== undefined ? { subtitle: request.subtitle } : {}),
  ...(request.avatar !== undefined ? { avatar: request.avatar } : {}),
  ...(request.attributes !== undefined ? { attributes: request.attributes } : {}),
  };
}

export function buildRichDocMessageRequestToMap(request: BuildRichDocMessageRequest): Record<string, Object> {
  return {
  conversationId: request.conversationId,
  ...(request.docJson !== undefined ? { docJson: request.docJson } : {}),
  ...(request.markdown !== undefined ? { markdown: request.markdown } : {}),
  ...(request.html !== undefined ? { html: request.html } : {}),
  };
}

export function normalizeRichDocFromMarkdownRequestToMap(request: NormalizeRichDocFromMarkdownRequest): Record<string, Object> {
  return {
  markdown: request.markdown,
  };
}

export function normalizeRichDocFromHtmlRequestToMap(request: NormalizeRichDocFromHtmlRequest): Record<string, Object> {
  return {
  html: request.html,
  };
}

export function normalizeRichDocFromDocJsonRequestToMap(request: NormalizeRichDocFromDocJsonRequest): Record<string, Object> {
  return {
  docJson: request.docJson,
  };
}

export function richDocV2NormalizedToMap(request: RichDocV2Normalized): Record<string, Object> {
  return {
  docJson: request.docJson,
  contentSchema: request.contentSchema,
  version: request.version,
  plainText: request.plainText,
  searchText: request.searchText,
  renderHints: request.renderHints,
  ...(request.inputFormat !== undefined ? { inputFormat: request.inputFormat } : {}),
  sourcePayload: request.sourcePayload,
  };
}

export function buildSystemMessageRequestToMap(request: BuildSystemMessageRequest): Record<string, Object> {
  return {
  conversationId: request.conversationId,
  text: request.text,
  };
}

export function buildNotificationMessageRequestToMap(request: BuildNotificationMessageRequest): Record<string, Object> {
  return {
  conversationId: request.conversationId,
  text: request.text,
  };
}

export function buildCustomMessageRequestToMap(request: BuildCustomMessageRequest): Record<string, Object> {
  return {
  conversationId: request.conversationId,
  typeKey: request.typeKey,
  data: request.data,
  };
}

export function buildPlaceholderMessageRequestToMap(request: BuildPlaceholderMessageRequest): Record<string, Object> {
  return {
  conversationId: request.conversationId,
  ...(request.hint !== undefined ? { hint: request.hint } : {}),
  };
}

export function buildWithContentMessageRequestToMap(request: BuildWithContentMessageRequest): Record<string, Object> {
  return {
  conversationId: request.conversationId,
  content: messageContentToMap(request.content),
  };
}
