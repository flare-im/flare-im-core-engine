export function sdkErrorPayloadToMap(request: SdkErrorPayload): Record<string, Object> {
  return {
  code: request.code,
  message: request.message,
  ...(request.operation !== undefined ? { operation: request.operation } : {}),
  retryable: request.retryable,
  details: request.details,
  };
}

export function sdkEventEnvelopeToMap(request: SdkEventEnvelope): Record<string, Object> {
  return {
  eventId: request.eventId,
  kind: enumWireIndex(SDK_EVENT_KIND_WIRE_ORDER, request.kind),
  name: request.name,
  occurredAt: request.occurredAt,
  ...(request.traceId !== undefined ? { traceId: request.traceId } : {}),
  payload: request.payload,
  };
}

export function lifecycleEventToMap(request: LifecycleEvent): Record<string, Object> {
  return {
  name: enumWireIndex(LIFECYCLE_EVENT_NAME_WIRE_ORDER, request.name),
  operation: request.operation,
  ...(request.userId !== undefined ? { userId: request.userId } : {}),
  ...(request.sessionId !== undefined ? { sessionId: request.sessionId } : {}),
  ...(request.error !== undefined ? { error: sdkErrorPayloadToMap(request.error) } : {}),
  };
}

export function messageReceivedEventToMap(request: MessageReceivedEvent): Record<string, Object> {
  return {
  message: messageToMap(request.message),
  };
}

export function messageReceivedBatchEventToMap(request: MessageReceivedBatchEvent): Record<string, Object> {
  return {
  ...(request.messages.length > 0 ? { messages: request.messages.map((item) => messageToMap(item)) } : {}),
  };
}

export function messageSendAckEventToMap(request: MessageSendAckEvent): Record<string, Object> {
  return {
  ack: sendMessageResponseToMap(request.ack),
  };
}

export function messageSendFailedEventToMap(request: MessageSendFailedEvent): Record<string, Object> {
  return {
  clientMsgId: request.clientMsgId,
  reason: request.reason,
  ...(request.error !== undefined ? { error: sdkErrorPayloadToMap(request.error) } : {}),
  };
}

export function messageMutationEventToMap(request: MessageMutationEvent): Record<string, Object> {
  return {
  name: enumWireIndex(MESSAGE_EVENT_NAME_WIRE_ORDER, request.name),
  conversationId: request.conversationId,
  ...(request.messageId !== undefined ? { messageId: request.messageId } : {}),
  ...(request.serverMsgId !== undefined ? { serverMsgId: request.serverMsgId } : {}),
  ...(request.userId !== undefined ? { userId: request.userId } : {}),
  ...(request.reason !== undefined ? { reason: request.reason } : {}),
  };
}

export function typingEventToMap(request: TypingEvent): Record<string, Object> {
  return {
  conversationId: request.conversationId,
  userId: request.userId,
  typing: request.typing,
  };
}

export function readReceiptEventToMap(request: ReadReceiptEvent): Record<string, Object> {
  return {
  conversationId: request.conversationId,
  userId: request.userId,
  readSeq: request.readSeq,
  };
}

export function reactionChangedEventToMap(request: ReactionChangedEvent): Record<string, Object> {
  return {
  conversationId: request.conversationId,
  serverMsgId: request.serverMsgId,
  userId: request.userId,
  emoji: request.emoji,
  action: request.action,
  };
}

export function conversationEventToMap(request: ConversationEvent): Record<string, Object> {
  return {
  name: enumWireIndex(CONVERSATION_EVENT_NAME_WIRE_ORDER, request.name),
  ...(request.conversationId !== undefined ? { conversationId: request.conversationId } : {}),
  ...(request.conversationIds.length > 0 ? { conversationIds: request.conversationIds } : {}),
  ...(request.unreadCount !== undefined ? { unreadCount: request.unreadCount } : {}),
  };
}

export function presenceChangedEventToMap(request: PresenceChangedEvent): Record<string, Object> {
  return {
  ...(request.conversationId !== undefined ? { conversationId: request.conversationId } : {}),
  userId: request.userId,
  status: request.status,
  extra: request.extra,
  };
}

export function progressEventToMap(request: ProgressEvent): Record<string, Object> {
  return {
  name: enumWireIndex(PROGRESS_EVENT_NAME_WIRE_ORDER, request.name),
  operation: request.operation,
  current: request.current,
  total: request.total,
  ...(request.taskId !== undefined ? { taskId: request.taskId } : {}),
  ...(request.detail !== undefined ? { detail: request.detail } : {}),
  };
}

export function syncEventToMap(request: SyncEvent): Record<string, Object> {
  return {
  name: enumWireIndex(SYNC_EVENT_NAME_WIRE_ORDER, request.name),
  ...(request.trigger !== undefined ? { trigger: request.trigger } : {}),
  ...(request.phase !== undefined ? { phase: request.phase } : {}),
  ...(request.task !== undefined ? { task: request.task } : {}),
  ...(request.progress !== undefined ? { progress: request.progress } : {}),
  ...(request.error !== undefined ? { error: sdkErrorPayloadToMap(request.error) } : {}),
  };
}


export function sendMessageRequestToMap(request: SendMessageRequest): Record<string, Object> {
  const result: Record<string, Object> = { message: messageToWireMap(request.message) };
  if (request.expectedUserId !== undefined) result.expectedUserId = request.expectedUserId;
  return result;
}

export function messageToWireMap(message: Message): Record<string, Object> {
  const content: Record<string, Object> | undefined = message.content
    ? {
        contentType: message.content.contentType,
        ...message.content.data,
      }
    : undefined;
  return {
    serverId: message.serverId,
    clientMsgId: message.clientMsgId,
    conversationId: message.conversationId,
    conversationType: message.conversationType,
    channelId: message.channelId,
    senderId: message.senderId,
    source: message.source,
    conversationSeq: message.conversationSeq,
    createdAt: message.createdAt,
    clientCreatedAt: message.clientCreatedAt,
    messageType: message.messageType,
    ...(content !== undefined ? { content } : {}),
    senderName: message.senderName,
    senderAvatar: message.senderAvatar,
    ...(message.senderAvatarLocalPath !== undefined ? { senderAvatarLocalPath: message.senderAvatarLocalPath } : {}),
    senderDisplayName: message.senderDisplayName,
    ...(message.replyTo !== undefined ? { replyTo: message.replyTo } : {}),
    ...(message.quotePreview !== undefined ? { quotePreview: message.quotePreview } : {}),
    ...(message.threadId !== undefined ? { threadId: message.threadId } : {}),
    status: message.status,
    isRead: message.isRead,
    isRecalled: message.isRecalled,
    isEdited: message.isEdited,
    mentionUsers: message.mentionUsers,
    mentionAll: message.mentionAll,
    attributes: message.attributes,
    extensions: message.extensions,
    reactions: message.reactions.map((item) => reactionEntryToMap(item)),
    ...(message.localState !== undefined ? { localState: messageLocalStateToMap(message.localState) } : {}),
    textPreview: message.textPreview,
    timelineKey: message.timelineKey,
    timelineSortTs: message.timelineSortTs,
    version: message.version,
    updatedAt: message.updatedAt,
  };
}

export function listOfMaps(value: Object | undefined): Array<Record<string, Object>> {
  if (!Array.isArray(value)) {
    return [];
  }
  return value
    .filter((item) => item !== null && typeof item === 'object')
    .map((item) => item as Record<string, Object>);
}

export function intValue(value: Object | undefined): number {
  if (typeof value === 'number') {
    return value;
  }
  if (typeof value === 'string') {
    const parsed = Number.parseInt(value, 10);
    return Number.isNaN(parsed) ? 0 : parsed;
  }
  return 0;
}

export function field(json: Record<string, Object>, key: string): Object | undefined {
  return json[key];
}

export function stringValue(value: Object | undefined): string {
  return value === undefined || value === null ? '' : String(value);
}

export function stringList(value: Object | undefined): Array<string> {
  if (!Array.isArray(value)) {
    return [];
  }
  return value.map((item) => stringValue(item as Object));
}

export function recordValue(value: Object | undefined): Record<string, Object> {
  if (value === undefined || value === null || typeof value !== 'object' || Array.isArray(value)) {
    return {};
  }
  return value as Record<string, Object>;
}

export function serverClockResponseFromJson(value: Object | undefined): ServerClockResponse {
  const json = recordValue(value);
  return {
    offsetMs: intValue(field(json, 'offsetMs')),
    estimated: field(json, 'estimated') === true,
  };
}

export function runtimeHealthResponseFromJson(value: Object | undefined): RuntimeHealthResponse {
  const json = recordValue(value);
  return {
    metricsEnabled: field(json, 'metricsEnabled') === true,
    state: stringValue(field(json, 'state')),
    stateCode: intValue(field(json, 'stateCode')),
    sessionGeneration: intValue(field(json, 'sessionGeneration')),
    rawSubscriberDroppedTotal: intValue(field(json, 'rawSubscriberDroppedTotal')),
    metricsJson: stringValue(field(json, 'metricsJson')),
  };
}

/** A string field; absent, null or not a string reads as undefined. */
function optionalStringField(json: Record<string, Object>, key: string): string | undefined {
  const value = field(json, key);
  return typeof value === 'string' ? value as string : undefined;
}

/** A number field; absent, null or not a finite number reads as undefined. */
function optionalNumberField(json: Record<string, Object>, key: string): number | undefined {
  const value = field(json, key);
  return typeof value === 'number' && Number.isFinite(value as number) ? value as number : undefined;
}

/** The phase is what every host shows; an unknown or missing phase breaks the status contract and throws. */
function connectionPhaseFromJson(value: Object | undefined): ConnectionPhase {
  const phase = CONNECTION_PHASE_WIRE_VALUES.find((candidate) => candidate === value);
  if (phase === undefined) {
    throw new FlareSdkException(
      SdkErrorCodes.invalidParameter,
      `ConnectionStatus.phase must be a connection phase, got ${value === undefined || value === null ? 'nothing' : stringValue(value)}`,
      'wire.decode',
      { field: 'ConnectionStatus.phase', expected: 'ConnectionPhase' },
    );
  }
  return phase;
}

/**
 * Payload of `connection://status` and the value of `connection.getStatus`. Every field is on the wire and null
 * without a value; null reads as absent. An unknown quality reads as absent.
 */
export function connectionStatusFromJson(value: Object | undefined): ConnectionStatus {
  const json = recordValue(value);
  const quality = CONNECTION_QUALITY_WIRE_VALUES.find((candidate) => candidate === field(json, 'quality'));
  const protocol = optionalStringField(json, 'protocol');
  const endpointRevision = optionalNumberField(json, 'endpointRevision');
  const rttMs = optionalNumberField(json, 'rttMs');
  const nextRetryAt = optionalNumberField(json, 'nextRetryAt');
  const reason = optionalStringField(json, 'reason');
  return {
    phase: connectionPhaseFromJson(field(json, 'phase')),
    ...(quality !== undefined ? { quality } : {}),
    ...(protocol !== undefined ? { protocol } : {}),
    ...(endpointRevision !== undefined ? { endpointRevision } : {}),
    ...(rttMs !== undefined ? { rttMs } : {}),
    attempt: intValue(field(json, 'attempt')),
    ...(nextRetryAt !== undefined ? { nextRetryAt } : {}),
    ...(reason !== undefined ? { reason } : {}),
    developmentMode: field(json, 'developmentMode') === true,
  };
}

/** Payload of the coarse sync state hint (`connection.sync_state_changed`); it never fails to decode. */
export function connectionSyncStateEventFromJson(value: Object | undefined): ConnectionSyncStateEvent {
  const json = recordValue(value);
  return {
    state: stringValue(field(json, 'state')),
  };
}

export function stringRecord(value: Object | undefined): Record<string, string> {
  const record = recordValue(value);
  const out: Record<string, string> = {};
  for (const key of Object.keys(record)) {
    out[key] = stringValue(record[key]);
  }
  return out;
}

export function bytesRecord(value: Object | undefined): Record<string, Array<number>> {
  const record = recordValue(value);
  const out: Record<string, Array<number>> = {};
  for (const key of Object.keys(record)) {
    const item = record[key];
    if (Array.isArray(item)) {
      out[key] = item
        .map((entry) => intValue(entry as Object))
        .filter((entry) => entry >= 0 && entry <= 255);
    }
  }
  return out;
}

export function reactionEntryFromJson(value: Object | undefined): ReactionEntry {
  const json = recordValue(value);
  return {
    count: intValue(field(json, 'count')),
    emoji: stringValue(field(json, 'emoji')),
    userIds: stringList(field(json, 'userIds')),
  };
}

export function messageLocalStateFromJson(value: Object | undefined): MessageLocalState | undefined {
  const json = recordValue(value);
  if (Object.keys(json).length === 0) {
    return undefined;
  }
  return {
    failed: field(json, 'failed') === true,
    isLocal: field(json, 'isLocal') === true,
    sendOriginal: field(json, 'sendOriginal') === true,
    sending: field(json, 'sending') === true,
    sortTs: intValue(field(json, 'sortTs')),
    uploadProgress: intValue(field(json, 'uploadProgress')),
    uploading: field(json, 'uploading') === true,
  };
}

/** The core's receipt projection; undefined when absent or malformed (an older core). */
export function messageReceiptViewFromJson(value: Object | undefined): MessageReceiptView | undefined {
  const json = recordValue(value);
  const raw = field(json, 'status');
  const statuses: MessageReceiptStatus[] = [
    MessageReceiptStatus.Pending,
    MessageReceiptStatus.Sending,
    MessageReceiptStatus.Sent,
    MessageReceiptStatus.Read,
    MessageReceiptStatus.Failed,
  ];
  const status = statuses.find((candidate) => candidate === raw);
  if (status === undefined) {
    return undefined;
  }
  const summary = recordValue(field(json, 'readSummary'));
  const count = (key: string): number | undefined => {
    const value = field(summary, key);
    return typeof value === 'number' && Number.isInteger(value) && value >= 0 ? value : undefined;
  };
  const readCount = count('readCount');
  const unreadCount = count('unreadCount');
  const total = count('total');
  if (readCount === undefined || unreadCount === undefined || total === undefined || total === 0) {
    return { status };
  }
  const readSummary: MessageReadSummary = { readCount, unreadCount, total };
  return { status, readSummary };
}

export function messagePreviewFromJson(value: Object | undefined): MessagePreview | undefined {
  const json = recordValue(value);
  if (Object.keys(json).length === 0) {
    return undefined;
  }
  return {
    messageId: stringValue(field(json, 'messageId')),
    senderId: stringValue(field(json, 'senderId')),
    text: stringValue(field(json, 'text')),
    time: intValue(field(json, 'time')),
    type: intValue(field(json, 'type')),
  };
}

const NAME_SOURCE_WIRE_VALUES: NameSource[] = [NameSource.Alias, NameSource.MemberNickname, NameSource.Profile, NameSource.Snapshot, NameSource.Remark, NameSource.Name];
const NAME_ENTITY_WIRE_VALUES: NameEntity[] = [NameEntity.Person, NameEntity.Group, NameEntity.System, NameEntity.Ai, NameEntity.Customer, NameEntity.Channel, NameEntity.Broadcast, NameEntity.Temp];

function unknownPersonName(): DisplayName {
  return { kind: DisplayNameKind.Unnamed, entity: NameEntity.Person, idTail: '' };
}

/**
 * A projected name: conversation `lastSender`; an absent value reads as undefined. A value that is there never fails,
 * by the rule the kits read names with: an unknown `entity` reads as `person`, an unknown `kind`, a `named` value
 * without text or a value that is not an object reads as an unnamed person without an id tail, an unknown `source` is
 * dropped.
 */
export function optionalDisplayNameFromJson(value: Object | undefined): DisplayName | undefined {
  if (value === undefined || value === null) {
    return undefined;
  }
  if (typeof value !== 'object' || Array.isArray(value)) {
    return unknownPersonName();
  }
  const json = value as Record<string, Object>;
  const kind = field(json, 'kind');
  if (kind === DisplayNameKind.Named) {
    const text = field(json, 'text');
    if (typeof text !== 'string') {
      return unknownPersonName();
    }
    const source = NAME_SOURCE_WIRE_VALUES.find((candidate) => candidate === field(json, 'source'));
    return source !== undefined
      ? { kind: DisplayNameKind.Named, text: text as string, source: source }
      : { kind: DisplayNameKind.Named, text: text as string };
  }
  if (kind === DisplayNameKind.Members) {
    const names = field(json, 'names');
    const total = field(json, 'total');
    return {
      kind: DisplayNameKind.Members,
      names: Array.isArray(names) ? (names as Object[]).filter((name) => typeof name === 'string').map((name) => name as string) : [],
      total: typeof total === 'number' && Number.isFinite(total) && (total as number) >= 0 ? Math.trunc(total as number) : 0,
    };
  }
  if (kind === DisplayNameKind.Unnamed) {
    const entity = NAME_ENTITY_WIRE_VALUES.find((candidate) => candidate === field(json, 'entity'));
    const idTail = field(json, 'idTail');
    return {
      kind: DisplayNameKind.Unnamed,
      entity: entity !== undefined ? entity : NameEntity.Person,
      idTail: typeof idTail === 'string' ? idTail as string : '',
    };
  }
  return unknownPersonName();
}

/**
 * A name every value carries: conversation `title`, message `sender`, participant `name`. This decoder reads every
 * field it does not find as that field's default, and this one as an unnamed person without an id tail.
 */
export function displayNameFromJson(value: Object | undefined): DisplayName {
  const name = optionalDisplayNameFromJson(value);
  return name !== undefined ? name : unknownPersonName();
}

export function conversationParticipantFromJson(value: Object | undefined): ConversationParticipant {
  const json = recordValue(value);
  return {
    attributes: stringRecord(field(json, 'attributes')),
    joinedAt: intValue(field(json, 'joinedAt')),
    muted: field(json, 'muted') === true,
    name: displayNameFromJson(field(json, 'name')),
    nickname: stringValue(field(json, 'nickname')),
    pinned: field(json, 'pinned') === true,
    roles: stringList(field(json, 'roles')),
    userId: stringValue(field(json, 'userId')),
  };
}

export function richDocV2NormalizedFromJson(value: Object | undefined): RichDocV2Normalized {
  const json = recordValue(value);
  const sourcePayload = field(json, 'sourcePayload');
  return {
    docJson: stringValue(field(json, 'docJson')),
    contentSchema: stringValue(field(json, 'contentSchema')),
    version: intValue(field(json, 'version')),
    plainText: stringValue(field(json, 'plainText')),
    searchText: stringValue(field(json, 'searchText')),
    renderHints: recordValue(field(json, 'renderHints')),
    inputFormat: field(json, 'inputFormat') !== undefined ? stringValue(field(json, 'inputFormat')) : undefined,
    sourcePayload: sourcePayload !== undefined && sourcePayload !== null ? recordValue(sourcePayload) : undefined,
  };
}

export function messageContentTypeFromJson(value: Object | undefined): MessageContentType {
  if (typeof value === 'string') {
    return MESSAGE_CONTENT_TYPE_WIRE_VALUES.find((item) => item === value) ?? MessageContentType.Custom;
  }
  return MessageContentType.Custom;
}

export function messageContentDataFromJson(rawContent: Record<string, Object>): Record<string, Object> {
  const out: Record<string, Object> = {};
  for (const key of Object.keys(rawContent)) {
    if (key !== 'contentType' && key !== 'messageType') {
      out[key] = rawContent[key];
    }
  }
  return out;
}

export function messageFromJson(value: Object | undefined): Message {
  const json = (value ?? {}) as Record<string, Object>;
  const rawContent = field(json, 'content') as Record<string, Object> | undefined;
  const content: MessageContent | undefined = rawContent
    ? {
        contentType: messageContentTypeFromJson(field(rawContent, 'contentType')),
        data: messageContentDataFromJson(rawContent),
      }
    : undefined;
  const links = field(json, 'bodyLinks');
  return {
    attributes: stringRecord(field(json, 'attributes')),
    ...(Array.isArray(links) ? { bodyLinks: links as BodyLink[] } : {}),
    channelId: String(field(json, 'channelId') ?? ''),
    clientCreatedAt: intValue(field(json, 'clientCreatedAt')),
    clientMsgId: String(field(json, 'clientMsgId') ?? ''),
    ...(content !== undefined ? { content } : {}),
    conversationId: String(field(json, 'conversationId') ?? ''),
    conversationSeq: intValue(field(json, 'conversationSeq')),
    conversationType: intValue(field(json, 'conversationType')),
    createdAt: intValue(field(json, 'createdAt')),
    extensions: bytesRecord(field(json, 'extensions')),
    isEdited: field(json, 'isEdited') === true,
    isRead: field(json, 'isRead') === true,
    isRecalled: field(json, 'isRecalled') === true,
    ...(messageLocalStateFromJson(field(json, 'localState')) !== undefined ? { localState: messageLocalStateFromJson(field(json, 'localState')) } : {}),
    mentionAll: field(json, 'mentionAll') === true,
    mentionUsers: stringList(field(json, 'mentionUsers')),
    messageType: intValue(field(json, 'messageType')),
    ...(field(json, 'quotePreview') !== undefined ? { quotePreview: stringValue(field(json, 'quotePreview')) } : {}),
    reactions: listOfMaps(field(json, 'reactions')).map((item) => reactionEntryFromJson(item)),
    ...(field(json, 'replyTo') !== undefined ? { replyTo: stringValue(field(json, 'replyTo')) } : {}),
    ...(field(json, 'threadId') !== undefined ? { threadId: stringValue(field(json, 'threadId')) } : {}),
    sender: displayNameFromJson(field(json, 'sender')),
    senderAvatar: String(field(json, 'senderAvatar') ?? ''),
    ...(field(json, 'senderAvatarLocalPath') !== undefined ? { senderAvatarLocalPath: stringValue(field(json, 'senderAvatarLocalPath')) } : {}),
    senderDisplayName: String(field(json, 'senderDisplayName') ?? ''),
    senderId: String(field(json, 'senderId') ?? ''),
    senderName: String(field(json, 'senderName') ?? ''),
    serverId: String(field(json, 'serverId') ?? ''),
    source: intValue(field(json, 'source')),
    status: intValue(field(json, 'status')),
    textPreview: String(field(json, 'textPreview') ?? ''),
    updatedAt: intValue(field(json, 'updatedAt')),
    version: intValue(field(json, 'version')),
    timelineKey: String(field(json, 'timelineKey') ?? ''),
    timelineSortTs: intValue(field(json, 'timelineSortTs')),
    ...(messageReceiptViewFromJson(field(json, 'receipt')) !== undefined ? { receipt: messageReceiptViewFromJson(field(json, 'receipt')) } : {}),
  };
}

export function sendAckFromJson(value: Object | undefined): SendMessageResponse {
  const json = (value ?? {}) as Record<string, Object>;
  const stage = field(json, 'stage');
  return {
    ackId: String(field(json, 'ackId') ?? ''),
    serverId: String(field(json, 'serverId') ?? ''),
    clientMsgId: String(field(json, 'clientMsgId') ?? ''),
    conversationId: String(field(json, 'conversationId') ?? ''),
    seq: intValue(field(json, 'seq')),
    timestamp: intValue(field(json, 'timestamp')),
    success: field(json, 'success') === true,
    stage: stage === MessageSendStage.Queued || stage === MessageSendStage.Accepted
      || stage === MessageSendStage.Persisted || stage === MessageSendStage.Failed
      ? stage as MessageSendStage : undefined,
    errorCode: intValue(field(json, 'errorCode')),
    errorMessage: String(field(json, 'errorMessage') ?? ''),
  };
}

export function conversationVersionFromJson(value: Object | undefined): ConversationVersion {
  const json = (value ?? {}) as Record<string, Object>;
  return {
    conversationId: String(field(json, 'conversationId') ?? ''),
    version: intValue(field(json, 'version')),
  };
}

export function syncConversationSummariesResponseFromJson(value: Object | undefined): SyncConversationSummariesResponse {
  const json = (value ?? {}) as Record<string, Object>;
  return {
    changedConversations: listOfMaps(field(json, 'changedConversations')).map((item) => conversationVersionFromJson(item)),
  };
}

export function listConversationsResponseFromJson(value: Object | undefined): ListConversationsResponse {
  const json = (value ?? {}) as Record<string, Object>;
  return {
    conversations: listOfMaps(field(json, 'conversations')).map((item) => conversationFromJson(item)),
    freshness: timelineFreshnessFromJson(field(json, 'freshness')),
  };
}

export function conversationFromJson(json: Record<string, Object>): Conversation {
  const unreadState = recordValue(field(json, 'unreadState'));
  const typeOrder = CONVERSATION_TYPE_WIRE_VALUES;
  const typeRaw = field(json, 'conversationType');
  const typeIndex = typeof typeRaw === 'string'
    ? typeOrder.indexOf(typeRaw as ConversationType)
    : -1;
  return {
    avatarUrl: String(field(json, 'avatarUrl') ?? ''),
    ...(field(json, 'badge') !== undefined ? { badge: stringValue(field(json, 'badge')) } : {}),
    businessType: String(field(json, 'businessType') ?? ''),
    channelId: String(field(json, 'channelId') ?? ''),
    conversationId: String(field(json, 'conversationId') ?? ''),
    conversationType: typeIndex >= 0 ? typeOrder[typeIndex] : ConversationType.Unspecified,
    createdAt: intValue(field(json, 'createdAt')),
    ...(field(json, 'description') !== undefined ? { description: stringValue(field(json, 'description')) } : {}),
    displayName: String(field(json, 'displayName') ?? ''),
    ...(field(json, 'draft') !== undefined ? { draft: stringValue(field(json, 'draft')) } : {}),
    ext: stringRecord(field(json, 'ext')),
    isArchived: field(json, 'isArchived') === true,
    ...(typeof field(json, 'isMentionOnly') === 'boolean'
      ? { isMentionOnly: field(json, 'isMentionOnly') as boolean } : {}),
    isMuted: field(json, 'isMuted') === true,
    isPinned: field(json, 'isPinned') === true,
    ...(messagePreviewFromJson(field(json, 'lastMessage')) !== undefined ? { lastMessage: messagePreviewFromJson(field(json, 'lastMessage')) } : {}),
    lastMessageAt: field(json, 'lastMessageAt') !== undefined ? intValue(field(json, 'lastMessageAt')) : undefined,
    ...(field(json, 'lastMessageId') !== undefined ? { lastMessageId: stringValue(field(json, 'lastMessageId')) } : {}),
    ...(field(json, 'lastMessagePreview') !== undefined ? { lastMessagePreview: stringValue(field(json, 'lastMessagePreview')) } : {}),
    lastReadSeq: intValue(field(json, 'lastReadSeq')),
    ...(optionalDisplayNameFromJson(field(json, 'lastSender')) !== undefined ? { lastSender: optionalDisplayNameFromJson(field(json, 'lastSender')) } : {}),
    lastSenderAvatarUrl: String(field(json, 'lastSenderAvatarUrl') ?? ''),
    ...(field(json, 'lastSenderId') !== undefined ? { lastSenderId: stringValue(field(json, 'lastSenderId')) } : {}),
    lastSenderNickname: String(field(json, 'lastSenderNickname') ?? ''),
    maxSeq: intValue(field(json, 'maxSeq')),
    memberPreview: listOfMaps(field(json, 'memberPreview')).map((item) => conversationParticipantFromJson(item)),
    membersCount: intValue(field(json, 'membersCount')),
    mentionCount: intValue(field(json, 'mentionCount')),
    mentionMe: field(json, 'mentionMe') === true,
    notifyAll: field(json, 'notifyAll') === true,
    participantVersion: intValue(field(json, 'participantVersion')),
    participants: listOfMaps(field(json, 'participants')).map((item) => conversationParticipantFromJson(item)),
    peerReadSeq: intValue(field(json, 'peerReadSeq')),
    ...(field(json, 'remark') !== undefined ? { remark: stringValue(field(json, 'remark')) } : {}),
    ...(field(json, 'role') !== undefined ? { role: stringValue(field(json, 'role')) } : {}),
    title: displayNameFromJson(field(json, 'title')),
    unreadCount: intValue(field(json, 'unreadCount')),
    unreadState: {
      unreadCount: intValue(field(unreadState, 'unreadCount')),
      mentionCount: intValue(field(unreadState, 'mentionCount')),
      mentionMe: field(unreadState, 'mentionMe') === true,
      lastReadSeq: intValue(field(unreadState, 'lastReadSeq')),
      maxSeq: intValue(field(unreadState, 'maxSeq')),
      hasUnread: field(unreadState, 'hasUnread') === true,
      needsAttention: field(unreadState, 'needsAttention') === true,
    },
    updatedAt: intValue(field(json, 'updatedAt')),
    updatedAtTs: field(json, 'updatedAtTs') !== undefined ? intValue(field(json, 'updatedAtTs')) : undefined,
    version: intValue(field(json, 'version')),
    visibleAfterSeq: intValue(field(json, 'visibleAfterSeq')),
  };
}

export function listMessagesResponseFromJson(value: Object | undefined): ListMessagesResponse {
  const json = (value ?? {}) as Record<string, Object>;
  return {
    messages: listOfMaps(field(json, 'messages')).map((item) => messageFromJson(item)),
    freshness: timelineFreshnessFromJson(field(json, 'freshness')),
  };
}

export function viewSnapshotFromJson(value: Object | undefined): ViewSnapshot {
  const json = recordValue(value);
  return {
    viewType: stringValue(field(json, 'viewType')),
    data: recordValue(field(json, 'data')),
  };
}

export function viewOpenResponseFromJson(value: Object | undefined): ViewOpenResponse {
  const json = recordValue(value);
  return {
    viewId: stringValue(field(json, 'viewId')),
    revision: intValue(field(json, 'revision')),
    snapshot: viewSnapshotFromJson(field(json, 'snapshot')),
  };
}

/** Decodes `ViewSnapshot.data` of a timeline view. */
export function timelineViewSnapshotFromJson(value: Object | undefined): TimelineViewSnapshot {
  const json = recordValue(value);
  const conversation = field(json, 'conversation');
  const anchorKey = field(json, 'anchorKey');
  const freshnessValue = field(json, 'freshness');
  const freshness = recordValue(freshnessValue);
  const localVersion = field(freshness, 'localVersion');
  const lastSyncedAt = field(freshness, 'lastSyncedAt');
  return {
    ...(conversation !== undefined ? { conversation: conversationFromJson(recordValue(conversation)) } : {}),
    messages: listOfMaps(field(json, 'messages')).map((item) => messageFromJson(item)),
    hasOlder: field(json, 'hasOlder') === true,
    hasNewer: field(json, 'hasNewer') === true,
    attachedToLatest: field(json, 'attachedToLatest') === true,
    ...(typeof anchorKey === 'string' && anchorKey.trim() !== '' ? { anchorKey } : {}),
    ...(freshnessValue == null ? {} : { freshness: {
      firstSyncComplete: field(freshness, 'firstSyncComplete') === true,
      ...(typeof localVersion === 'number' ? { localVersion } : {}),
      ...(typeof lastSyncedAt === 'number' ? { lastSyncedAt } : {}),
    } }),
  };
}

export function timelineViewPageResponseFromJson(value: Object | undefined): TimelineViewPageResponse {
  const json = recordValue(value);
  return {
    viewId: stringValue(field(json, 'viewId')),
    loadedCount: intValue(field(json, 'loadedCount')),
    revision: intValue(field(json, 'revision')),
  };
}

export function viewDeltaOpFromJson(value: Object | undefined): ViewDeltaOp {
  const json = recordValue(value);
  const fromIndex = field(json, 'fromIndex');
  const item = field(json, 'item');
  return {
    op: stringValue(field(json, 'op')),
    key: stringValue(field(json, 'key')),
    index: intValue(field(json, 'index')),
    ...(fromIndex !== undefined ? { fromIndex: intValue(fromIndex) } : {}),
    ...(item !== undefined ? { item: recordValue(item) } : {}),
  };
}

function viewDeltaRowKeys(value: Object | undefined): string[] {
  return Array.isArray(value) ? (value as Object[]).filter((key) => typeof key === 'string').map((key) => key as string) : [];
}

/**
 * Timeline deltas use the message `timelineKey` (server ID for confirmed rows;
 * ACK migrates the local row identity): remove, upsert in place, prepend, append, then
 * reorder when present. Conversation-list deltas keep the indexed `ops`.
 */
export function viewDeltaFromJson(value: Object | undefined): ViewDelta {
  const json = recordValue(value);
  const viewType = stringValue(field(json, 'viewType'));
  if (viewType === 'conversationList') {
    const totalUnread = field(json, 'totalUnread');
    const syncState = field(json, 'syncState');
    return {
      viewType,
      ops: listOfMaps(field(json, 'ops')).map((item) => viewDeltaOpFromJson(item)),
      ...(totalUnread !== undefined ? { totalUnread: intValue(totalUnread) } : {}),
      ...(syncState !== undefined ? { syncState: stringValue(syncState) } : {}),
    };
  }
  const conversation = field(json, 'conversation');
  const reorder = field(json, 'reorder');
  return {
    viewType,
    prepend: listOfMaps(field(json, 'prepend')).map((item) => messageFromJson(item)),
    append: listOfMaps(field(json, 'append')).map((item) => messageFromJson(item)),
    upsert: listOfMaps(field(json, 'upsert')).map((item) => messageFromJson(item)),
    remove: viewDeltaRowKeys(field(json, 'remove')),
    ...(reorder !== undefined && reorder !== null ? { reorder: viewDeltaRowKeys(reorder) } : {}),
    hasOlder: field(json, 'hasOlder') === true,
    hasNewer: field(json, 'hasNewer') === true,
    attachedToLatest: field(json, 'attachedToLatest') === true,
    ...(conversation !== undefined ? { conversation: conversationFromJson(recordValue(conversation)) } : {}),
  };
}

export function viewUpdateFromJson(value: Object | undefined): ViewUpdate {
  const json = recordValue(value);
  const kind = stringValue(field(json, 'kind')) === 'delta' ? 'delta' : 'snapshot';
  return {
    viewId: stringValue(field(json, 'viewId')),
    revision: intValue(field(json, 'revision')),
    kind,
    ...(kind === 'delta'
      ? { delta: viewDeltaFromJson(field(json, 'delta')) }
      : { snapshot: viewSnapshotFromJson(field(json, 'snapshot')) }),
  };
}

export function closeViewResponseFromJson(value: Object | undefined): CloseViewResponse {
  const json = recordValue(value);
  return {
    closed: field(json, 'closed') === true,
  };
}



export function messageKeyToMap(request: MessageKey): Record<string, Object> {
  return {conversationId: request.conversationId, senderId: request.senderId, clientMsgId: request.clientMsgId};
}

export function mediaUploadRecoveryRequestToMap(request: MediaUploadRecoveryRequest): Record<string, Object> {
  return {sourceKind: request.sourceKind};
}

export function mediaTransferRequestToMap(request: MediaTransferRequest): Record<string, Object> {
  return {transferId: request.transferId};
}

export function planAttachmentsRequestToMap(request: PlanAttachmentsRequest): Record<string, Object> {
  return {
    candidates: request.candidates.map((candidate: AttachmentCandidate): Record<string, Object> => ({
      name: candidate.name,
      ...(candidate.mimeType !== undefined ? {mimeType: candidate.mimeType} : {}),
      sizeBytes: candidate.sizeBytes,
      headerBase64: candidate.headerBase64,
      source: candidate.source,
    })),
  };
}

export function copyableImageRequestToMap(request: CopyableImageRequest): Record<string, Object> {
  return {
    messageId: request.messageId,
    ...(request.imageIndex !== undefined ? {imageIndex: request.imageIndex} : {}),
    ...(request.quoted !== undefined ? {quoted: request.quoted} : {}),
  };
}

export function mediaUploadRecoveryFromJson(value: Object | undefined): MediaUploadRecovery {
  const json = recordValue(value);
  return {sameSession: field(json, 'sameSession') === true, afterRestart: field(json, 'afterRestart') === true, requiresSourceReselection: field(json, 'requiresSourceReselection') === true};
}

export function mediaTransferCancellationFromJson(value: Object | undefined): MediaTransferCancellation {
  const json = recordValue(value);
  return {cancelled: field(json, 'cancelled') === true};
}

function timelineFreshnessFromJson(value: Object | undefined): TimelineFreshness {
  const json = recordValue(value);
  const version = field(json, 'localVersion');
  const timestamp = field(json, 'lastSyncedAt');
  return {
    firstSyncComplete: field(json, 'firstSyncComplete') === true,
    localVersion: version == null ? undefined : intValue(version),
    lastSyncedAt: timestamp == null ? undefined : intValue(timestamp)
  };
}

export function messageLookupResponseFromJson(value: Object | undefined): MessageLookupResponse {
  const json = recordValue(value);
  const message = field(json, 'message');
  return {
    message: message == null ? undefined : messageFromJson(message),
    freshness: timelineFreshnessFromJson(field(json, 'freshness'))
  };
}

export function conversationLookupResponseFromJson(value: Object | undefined): ConversationLookupResponse {
  const json = recordValue(value);
  const conversation = field(json, 'conversation');
  return {
    conversation: conversation == null ? undefined : conversationFromJson(recordValue(conversation)),
    freshness: timelineFreshnessFromJson(field(json, 'freshness'))
  };
}

export function conversationMemberRequestToMap(request: ConversationMemberRequest): Record<string, Object> {
  return {conversationId: request.conversationId, user: {userId: request.user.userId}};
}

export function conversationMemberResponseFromJson(value: Object | undefined): ConversationMemberResponse {
  const json = recordValue(value);
  const member = field(json, 'member');
  return {
    member: member == null ? undefined : conversationParticipantFromJson(member),
    freshness: timelineFreshnessFromJson(field(json, 'freshness'))
  };
}

export function confirmationRequestToMap(request: ConfirmationRequest): Record<string, Object> {
  return {conversationId: request.conversationId, senderId: request.senderId, clientMsgId: request.clientMsgId, timeoutMs: request.timeoutMs};
}

function confirmationField(json: Record<string, Object>, key: string): string {
  const value = field(json, key);
  if (typeof value !== 'string') {
    throw new FlareSdkException('invalidParameter', 'SendConfirmation.' + key + ' must be a string', 'wire.decode');
  }
  return value;
}

export function sendConfirmationFromJson(value: Object | undefined): SendConfirmation {
  const json = recordValue(value);
  const state = confirmationField(json, 'state');
  if (state === SendConfirmationState.Persisted) {
    const seq = field(json, 'conversationSeq');
    if (typeof seq !== 'number' || !Number.isSafeInteger(seq) || seq < 0) {
      throw new FlareSdkException('invalidParameter', 'SendConfirmation.conversationSeq must be a safe unsigned integer', 'wire.decode');
    }
    return {state: SendConfirmationState.Persisted, serverId: confirmationField(json, 'serverId'), conversationSeq: seq};
  }
  if (state === SendConfirmationState.Failed) {
    return {state: SendConfirmationState.Failed, reason: confirmationField(json, 'reason')};
  }
  throw new FlareSdkException('invalidParameter', 'SendConfirmation.state is unknown', 'wire.decode');
}

// RUST-OWNED WIRE BOUNDARY: BEGIN
/** The FFI wire contract is canonical camelCase SDK JSON. */
export function wireEncodeRequest(value: unknown): unknown {
  return value;
}

/** The FFI wire contract is canonical camelCase SDK JSON. */
export function wireDecodeResponse(value: unknown): unknown {
  return value;
}
// RUST-OWNED WIRE BOUNDARY: END
