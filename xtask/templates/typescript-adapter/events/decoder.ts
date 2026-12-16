};

export const WEB_EVENT_CHANNELS = Object.freeze(Object.keys(WEB_EVENT_TYPE_BY_CHANNEL));

export function eventTypeForWebChannel(channel: string): number | undefined {
  return WEB_EVENT_TYPE_BY_CHANNEL[channel];
}

function eventPayloadRecord(payload: unknown): Record<string, unknown> {
  const decoded = wireDecodeResponse(payload);
  return decoded && typeof decoded === 'object' && !Array.isArray(decoded)
    ? decoded as Record<string, unknown>
    : {};
}

function invalidEventField(field: string, expected: string): never {
  throw new FlareSdkException('invalidParameter', `invalid event payload field: ${field}`, 'event.decode', { field, expected });
}

function requiredString(value: unknown, field: string): string {
  if (typeof value === 'string' && value.length > 0) return value;
  return invalidEventField(field, 'non-empty string');
}

// 字段必须在且是字符串，但允许为空：摘要通知没有会话与分组，补提示可能没有消息 ID。
function presentString(value: unknown, field: string): string {
  if (typeof value === 'string') return value;
  return invalidEventField(field, 'string');
}

function optionalString(value: unknown, field: string): string | undefined {
  if (value === undefined || value === null) return undefined;
  if (typeof value === 'string' && value.length > 0) return value;
  return invalidEventField(field, 'non-empty string');
}

function requiredNumber(value: unknown, field: string): number {
  if (typeof value === 'number' && Number.isFinite(value)) return value;
  return invalidEventField(field, 'finite number');
}

function optionalNumber(value: unknown, field: string): number | undefined {
  if (value === undefined || value === null) return undefined;
  return requiredNumber(value, field);
}

function requiredBoolean(value: unknown, field: string): boolean {
  if (typeof value === 'boolean') return value;
  return invalidEventField(field, 'boolean');
}

function optionalBoolean(value: unknown, field: string): boolean | undefined {
  if (value === undefined || value === null) return undefined;
  return requiredBoolean(value, field);
}

function requiredArray(value: unknown, field: string): unknown[] {
  if (Array.isArray(value)) return value;
  return invalidEventField(field, 'array');
}

function stringRecord(value: unknown, field: string): Record<string, string> {
  if (value === undefined || value === null) return {};
  const record = eventPayloadRecord(value);
  const out: Record<string, string> = {};
  for (const [key, item] of Object.entries(record)) {
    if (typeof item !== 'string') invalidEventField(`${field}.${key}`, 'string');
    out[key] = item;
  }
  return out;
}

/** The server's typed reason; empty for a local failure, which reads as no reason. */
function machineReasonFromJson(value: unknown): string | undefined {
  if (value === undefined || value === null || value === '') return undefined;
  if (typeof value === 'string') return value;
  return invalidEventField('error.machineReason', 'string');
}

function sdkErrorPayloadFromJson(value: unknown): SdkErrorPayload | undefined {
  if (value === undefined || value === null) return undefined;
  const decoded = wireDecodeResponse(value);
  if (typeof decoded === 'string') return undefined;
  if (!decoded || typeof decoded !== 'object' || Array.isArray(decoded)) invalidEventField('error', 'object');
  const record = decoded as Record<string, unknown>;
  return {
    code: requiredString(record.code, 'error.code'),
    machineReason: machineReasonFromJson(record.machineReason),
    message: requiredString(record.message, 'error.message'),
    operation: optionalString(record.operation, 'error.operation'),
    retryable: optionalBoolean(record.retryable, 'error.retryable'),
    details: stringRecord(record.details, 'error.details'),
  };
}

function nullableString(value: unknown, field: string): string | undefined {
  if (value === undefined || value === null) return undefined;
  if (typeof value === 'string') return value;
  return invalidEventField(field, 'string');
}

function requiredStringList(value: unknown, field: string): string[] {
  return requiredArray(value, field).map((item, index) => requiredString(item, `${field}.${index}`));
}

function enumValue<T extends string>(values: Record<string, T>, value: unknown, field: string): T {
  const known = Object.values(values) as string[];
  if (typeof value === 'string' && known.includes(value)) return value as T;
  return invalidEventField(field, known.join(' | '));
}

/** Decodes a `connection://status` payload. Absent and null fields are left out (never null). */
export function connectionStatusFromJson(payload: unknown): ConnectionStatus {
  const record = eventPayloadRecord(payload);
  const status: ConnectionStatus = {
    phase: enumValue(ConnectionPhase, record.phase, 'phase'),
    attempt: requiredNumber(record.attempt, 'attempt'),
    developmentMode: requiredBoolean(record.developmentMode, 'developmentMode'),
  };
  if (record.quality !== undefined && record.quality !== null) status.quality = enumValue(ConnectionQuality, record.quality, 'quality');
  const protocol = nullableString(record.protocol, 'protocol');
  if (protocol !== undefined) status.protocol = protocol;
  const endpointRevision = optionalNumber(record.endpointRevision, 'endpointRevision');
  if (endpointRevision !== undefined) status.endpointRevision = endpointRevision;
  const rttMs = optionalNumber(record.rttMs, 'rttMs');
  if (rttMs !== undefined) status.rttMs = rttMs;
  const nextRetryAt = optionalNumber(record.nextRetryAt, 'nextRetryAt');
  if (nextRetryAt !== undefined) status.nextRetryAt = nextRetryAt;
  const reason = nullableString(record.reason, 'reason');
  if (reason !== undefined) status.reason = reason;
  return status;
}

function connectionStatusEvent(payload: unknown): ConnectionStatus & Record<string, unknown> {
  return { ...connectionStatusFromJson(payload), type: 'connection', event: ConnectionEventName.Status };
}

function connectionSyncStateEvent(payload: unknown): ConnectionSyncStateEvent & Record<string, unknown> {
  const record = eventPayloadRecord(payload);
  return { type: 'connection', event: ConnectionEventName.SyncStateChanged, state: requiredString(record.state, 'state') };
}

function connectionServerClockEvent(payload: unknown): ServerClockResponse & Record<string, unknown> {
  const record = eventPayloadRecord(payload);
  return { type: 'connection', event: ConnectionEventName.ServerClock, offsetMs: requiredNumber(record.offsetMs, 'offsetMs'), estimated: requiredBoolean(record.estimated, 'estimated') };
}

/** The event's own payload without the `type` / `event` routing keys the decoder adds. */
function eventPayloadOf<T>(event: unknown): T {
  const { type: _type, event: _event, ...payload } = event as Record<string, unknown>;
  return payload as T;
}

function messageReceivedEvent(payload: unknown): MessageReceivedEvent & Record<string, unknown> {
  const record = eventPayloadRecord(payload);
  return { type: 'message', event: 'received', message: messageFromJson(record) };
}

function messageReceivedBatchEvent(payload: unknown): MessageReceivedBatchEvent & Record<string, unknown> {
  const record = eventPayloadRecord(payload);
  const source = requiredArray(record.messages, 'messages');
  return { ...record, type: 'message', event: 'received_batch', messages: source.map((item) => messageFromJson(item)) };
}

function messageSendAckEvent(payload: unknown): MessageSendAckEvent & Record<string, unknown> {
  const record = eventPayloadRecord(payload);
  return { ...record, type: 'message', event: 'send_ack', ack: sendAckFromJson(record.ack) };
}

function messageSendFailedEvent(payload: unknown): MessageSendFailedEvent & Record<string, unknown> {
  const record = eventPayloadRecord(payload);
  const { error: rawError, ...rest } = record;
  const error = sdkErrorPayloadFromJson(rawError);
  return {
    ...rest,
    type: 'message',
    event: 'send_failed',
    clientMsgId: requiredString(record.clientMsgId, 'clientMsgId'),
    reason: requiredString(record.reason, 'reason'),
    ...(error ? { error } : {}),
  };
}

function messageMutationEvent(name: MessageEventName, event: string, payload: unknown): MessageMutationEvent & Record<string, unknown> {
  const record = eventPayloadRecord(payload);
  return {
    ...record,
    type: 'message',
    event,
    name,
    conversationId: requiredString(record.conversationId, 'conversationId'),
    messageId: optionalString(record.messageId, 'messageId'),
    serverMsgId: optionalString(record.serverMsgId, 'serverMsgId'),
    userId: optionalString(record.userId, 'userId'),
    reason: optionalString(record.reason, 'reason'),
  };
}

function typingEvent(payload: unknown): TypingEvent & Record<string, unknown> {
  const record = eventPayloadRecord(payload);
  return { ...record, type: 'message', event: 'typing', conversationId: requiredString(record.conversationId, 'conversationId'), userId: requiredString(record.userId, 'userId'), typing: requiredBoolean(record.typing, 'typing') };
}

function typingAggregateEvent(payload: unknown): TypingAggregateEvent & Record<string, unknown> {
  const record = eventPayloadRecord(payload);
  const typingUserIds = requiredArray(record.typingUserIds, 'typingUserIds').map((item, index) => requiredString(item, `typingUserIds.${index}`));
  return { ...record, type: 'message', event: 'typing_aggregate', name: MessageEventName.TypingAggregate, conversationId: requiredString(record.conversationId, 'conversationId'), typingUserIds, typingCount: requiredNumber(record.typingCount, 'typingCount') };
}

function readReceiptEvent(payload: unknown): ReadReceiptEvent & Record<string, unknown> {
  const record = eventPayloadRecord(payload);
  return { ...record, type: 'message', event: 'read_receipt', conversationId: requiredString(record.conversationId, 'conversationId'), userId: requiredString(record.userId, 'userId'), readSeq: requiredNumber(record.readSeq, 'readSeq') };
}

function reactionChangedEvent(payload: unknown): ReactionChangedEvent & Record<string, unknown> {
  const record = eventPayloadRecord(payload);
  return { ...record, type: 'message', event: 'reaction_changed', conversationId: requiredString(record.conversationId, 'conversationId'), serverMsgId: requiredString(record.serverMsgId, 'serverMsgId'), userId: requiredString(record.userId, 'userId'), emoji: requiredString(record.emoji, 'emoji'), action: requiredNumber(record.action, 'action') };
}

function presenceChangedEvent(payload: unknown): PresenceChangedEvent & Record<string, unknown> {
  const record = eventPayloadRecord(payload);
  const display = record.display === undefined || record.display === null ? undefined : enumValue(PresenceDisplay, record.display, 'display');
  return { ...record, type: 'message', event: 'presence_changed', conversationId: optionalString(record.conversationId, 'conversationId'), userId: requiredString(record.userId, 'userId'), status: requiredString(record.status, 'status'), ...(display ? { display } : {}), extra: stringRecord(record.extra, 'extra') };
}

function messageCustomEvent(payload: unknown): MessageCustomEvent & Record<string, unknown> {
  const record = eventPayloadRecord(payload);
  if (typeof record.payload !== 'string') invalidEventField('payload', 'base64 string');
  return { type: 'message', event: 'custom', conversationId: requiredString(record.conversationId, 'conversationId'), namespace: requiredString(record.namespace, 'namespace'), name: requiredString(record.name, 'name'), version: optionalString(record.version, 'version'), payload: record.payload, attributes: stringRecord(record.attributes, 'attributes') };
}

function readSummariesChangedEvent(payload: unknown): ReadSummariesChangedEvent & Record<string, unknown> {
  const record = eventPayloadRecord(payload);
  return { type: 'message', event: 'read_summaries_changed', conversationId: requiredString(record.conversationId, 'conversationId'), messageIds: requiredStringList(record.messageIds, 'messageIds') };
}

function pluginRealtimeEvent(payload: unknown): PluginRealtimeEvent & Record<string, unknown> {
  const record = eventPayloadRecord(payload);
  const body = record.payload;
  if (!body || typeof body !== 'object' || Array.isArray(body)) invalidEventField('payload', 'object');
  return {
    type: 'plugin',
    event: PluginEventName.Realtime,
    pluginId: requiredString(record.pluginId, 'pluginId'),
    packetType: requiredString(record.packetType, 'packetType'),
    conversationId: requiredString(record.conversationId, 'conversationId'),
    payload: body as Record<string, unknown>,
    deliveryId: requiredString(record.deliveryId, 'deliveryId'),
    expiresAtMs: requiredNumber(record.expiresAtMs, 'expiresAtMs'),
  };
}

// Core also publishes binary payloads (as JSON byte arrays); those stay off onExtensionEvent.
function extensionEvent(payload: unknown): Record<string, unknown> {
  const record = eventPayloadRecord(payload);
  const body = record.payload;
  if (typeof record.source !== 'string' || typeof record.eventType !== 'string' || !body || typeof body !== 'object' || Array.isArray(body)) {
    return contractEvent('extension', 'raw', payload);
  }
  const event: ExtensionEvent = { source: record.source, eventType: record.eventType, payload: body as Record<string, unknown> };
  return { ...event, type: 'extension', event: 'event' };
}

function pluginCatalogChangedEvent(payload: unknown): PluginCatalogChangedEvent & Record<string, unknown> {
  const record = eventPayloadRecord(payload);
  return { type: 'plugin', event: PluginEventName.CatalogChanged, version: requiredString(record.version, 'version') };
}

function pluginCapabilityRequestEvent(payload: unknown): PluginCapabilityRequestEvent & Record<string, unknown> {
  const record = eventPayloadRecord(payload);
  return {
    type: 'plugin',
    event: PluginEventName.CapabilityRequest,
    requestId: requiredNumber(record.requestId, 'requestId'),
    method: requiredString(record.method, 'method'),
    request: eventPayloadRecord(record.request),
  };
}

function pluginBundleEvent(payload: unknown): PluginBundleEvent & Record<string, unknown> {
  const record = eventPayloadRecord(payload);
  return {
    type: 'plugin',
    event: PluginEventName.BundleEvent,
    sessionId: requiredString(record.sessionId, 'sessionId'),
    envelope: optionalString(record.envelope, 'envelope'),
    close: optionalString(record.close, 'close'),
  };
}

function conversationEvent(name: ConversationEventName, event: string, payload: unknown): ConversationEvent & Record<string, unknown> {
  const record = eventPayloadRecord(payload);
  const conversationId = optionalString(record.conversationId, 'conversationId');
  const conversationIds = Array.isArray(record.conversationIds)
    ? record.conversationIds.map((item, index) => requiredString(item, `conversationIds.${index}`))
    : conversationId ? [conversationId] : [];
  return { ...record, type: 'conversation', event, name, conversationId, conversationIds, unreadCount: optionalNumber(record.unreadCount, 'unreadCount') };
}

function syncEvent(name: SyncEventName, event: string, payload: unknown): SyncEvent & Record<string, unknown> {
  const record = eventPayloadRecord(payload);
  const { error: rawError, ...rest } = record;
  const error = sdkErrorPayloadFromJson(rawError);
  return {
    ...rest,
    type: 'sync',
    event,
    name,
    trigger: optionalString(record.trigger, 'trigger'),
    phase: optionalString(record.phase, 'phase'),
    task: optionalString(record.task, 'task'),
    progress: optionalNumber(record.progress, 'progress'),
    ...(error ? { error } : {}),
    ...(typeof rawError === 'string' ? { message: rawError } : {}),
  };
}

function syncProgressEvent(payload: unknown): SdkProgressEvent & Record<string, unknown> {
  const record = eventPayloadRecord(payload);
  const progress = requiredNumber(record.progress, 'progress');
  return {
    ...record,
    type: 'sync',
    event: 'progress',
    name: ProgressEventName.SyncProgress,
    operation: optionalString(record.task, 'task') ?? 'sync',
    current: progress,
    total: 100,
    taskId: optionalString(record.task, 'task'),
    detail: optionalString(record.detail, 'detail'),
  };
}

function viewUpdatedEvent(payload: unknown): ViewUpdate & Record<string, unknown> {
  return { ...viewUpdateFromJson(wireDecodeResponse(payload)), type: 'view', event: 'updated' };
}

function notificationReceivedEvent(payload: unknown): NotificationReceivedEvent & Record<string, unknown> {
  const record = eventPayloadRecord(payload);
  return { type: 'notification', event: 'received', message: messageFromJson(record) };
}

function notificationPresentEvent(payload: unknown): NotificationPresentation & Record<string, unknown> {
  const record = eventPayloadRecord(payload);
  return {
    type: 'notification',
    event: NotificationEventName.Present,
    collapseId: requiredString(record.collapseId, 'collapseId'),
    threadId: presentString(record.threadId, 'threadId'),
    conversationId: presentString(record.conversationId, 'conversationId'),
    messageId: presentString(record.messageId, 'messageId'),
    seq: requiredNumber(record.seq, 'seq'),
    title: requiredString(record.title, 'title'),
    body: requiredString(record.body, 'body'),
    count: requiredNumber(record.count, 'count'),
    sound: requiredBoolean(record.sound, 'sound'),
    vibrate: requiredBoolean(record.vibrate, 'vibrate'),
    channel: requiredString(record.channel, 'channel'),
    surface: requiredString(record.surface, 'surface'),
    route: optionalString(record.route, 'route'),
  };
}

function notificationClearEvent(payload: unknown): NotificationClearEvent & Record<string, unknown> {
  const record = eventPayloadRecord(payload);
  return { type: 'notification', event: NotificationEventName.Clear, collapseIds: requiredStringList(record.collapseIds, 'collapseIds'), all: requiredBoolean(record.all, 'all') };
}

function notificationBadgeEvent(payload: unknown): NotificationBadgeEvent & Record<string, unknown> {
  const record = eventPayloadRecord(payload);
  return { type: 'notification', event: NotificationEventName.Badge, count: requiredNumber(record.count, 'count') };
}

function notificationSettingsUpdatedEvent(payload: unknown): NotificationSettingsUpdatedEvent & Record<string, unknown> {
  const record = eventPayloadRecord(payload);
  return { type: 'notification', event: NotificationEventName.SettingsUpdated, settingsVersion: requiredNumber(record.settingsVersion, 'settingsVersion') };
}

function contractEvent(type: string, event: string, payload: unknown): Record<string, unknown> {
  return { ...eventPayloadRecord(payload), type, event };
}

function emittedEventRecord(event: unknown): { type?: unknown; event?: unknown; name?: unknown } {
  return event && typeof event === 'object'
    ? event as { type?: unknown; event?: unknown; name?: unknown }
    : {};
}

function eventTypeIs(event: unknown, type: string): boolean {
  return String(emittedEventRecord(event).type ?? '') === type;
}

function eventEventIs(event: unknown, type: string, eventName: string): boolean {
  const record = emittedEventRecord(event);
  return String(record.type ?? '') === type && String(record.event ?? '') === eventName;
}

function eventNameIs(event: unknown, type: string, name: string): boolean {
  const record = emittedEventRecord(event);
  return String(record.type ?? '') === type && String(record.name ?? '') === name;
}

function lifecycleNameIs(event: unknown, name: string): boolean {
  return String(emittedEventRecord(event).name ?? '') === name;
}

export function nativeEventFromCode(eventType: number, payload: unknown): unknown {
  switch (eventType) {
