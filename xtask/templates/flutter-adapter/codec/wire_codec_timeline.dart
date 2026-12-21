part of 'wire_codec.dart';

// Conversation and message list decoding.

ListConversationsResponse listConversationsResponseFromJson(Object? value) {
  final json = value is Map ? value : const <String, Object?>{};
  return ListConversationsResponse(
    conversations: conversationsFromJsonList(
      json['conversations'],
      'listConversations',
    ),
    freshness: timelineFreshnessFromJson(json['freshness']),
  );
}

Conversation conversationFromJson(Map<dynamic, dynamic> rawJson) {
  final json = mapValue(rawJson);
  final conversationId = requiredStringField(json, 'conversationId', 'Conversation');
  if (conversationId.trim().isEmpty) {
    throw ArgumentError.value(conversationId, 'conversationId', 'Must not be blank');
  }
  final conversation = Conversation(
    conversationId: conversationId,
    conversationType: conversationTypeFromValue(json['conversationType']),
    businessType: stringFieldOrEmpty(json, 'businessType'),
    channelId: requiredStringField(json, 'channelId', 'Conversation'),
    membersCount: intValue(json['membersCount']),
    displayName: stringFieldOrEmpty(json, 'displayName'),
    title: requiredDisplayNameField(json, 'title', 'Conversation'),
    avatarUrl: stringFieldOrEmpty(json, 'avatarUrl'),
    avatarLocalPath: json['avatarLocalPath']?.toString(),
    remark: json['remark']?.toString(),
    description: json['description']?.toString(),
    lastMessageId: json['lastMessageId']?.toString(),
    lastSenderId: json['lastSenderId']?.toString(),
    lastMessageAt: json['lastMessageAt'] == null
        ? null
        : intValue(json['lastMessageAt']),
    lastMessagePreview: json['lastMessagePreview']?.toString(),
    lastMessage: messagePreviewFromJson(json['lastMessage']),
    lastSenderNickname: stringFieldOrEmpty(json, 'lastSenderNickname'),
    lastSender: displayNameFromJson(json['lastSender']),
    lastSenderAvatarUrl: stringFieldOrEmpty(json, 'lastSenderAvatarUrl'),
    unreadCount: intValue(json['unreadCount']),
    unreadState: conversationUnreadStateFromJson(json['unreadState']),
    lastReadSeq: intValue(json['lastReadSeq']),
    peerReadSeq: intValue(json['peerReadSeq']),
    maxSeq: intValue(json['maxSeq']),
    visibleAfterSeq: intValue(json['visibleAfterSeq']),
    isPinned: boolValue(json['isPinned']),
    isMuted: boolValue(json['isMuted']),
    isMentionOnly: json['isMentionOnly'] is bool
        ? json['isMentionOnly'] as bool
        : null,
    notifyAll: json['notifyAll'] == true,
    isArchived: boolValue(json['isArchived']),
    updatedAt: intValue(json['updatedAt']),
    createdAt: intValue(json['createdAt']),
    updatedAtTs: json['updatedAtTs'] == null
        ? null
        : intValue(json['updatedAtTs']),
    draft: json['draft']?.toString(),
    ext: stringMap(json['ext']),
    participantVersion: intValue(json['participantVersion']),
    memberPreview: conversationParticipantList(
      json['memberPreview'],
      'memberPreview',
      'Conversation',
    ),
    mentionCount: intValue(json['mentionCount']),
    mentionMe: boolValue(json['mentionMe']),
    badge: json['badge']?.toString(),
    role: json['role']?.toString(),
    participants: conversationParticipantList(
      json['participants'],
      'participants',
      'Conversation',
    ),
    version: intValue(json['version']),
  );
  return conversation;
}

String requiredWireString(
  Map<dynamic, dynamic> json,
  String key,
  String model,
) {
  final value = json[key];
  if (value is! String || value.trim().isEmpty) {
    throw FormatException(
      '$model response missing required `$key`',
      json.keys.map((key) => key.toString()).toList(growable: false),
    );
  }
  return value;
}

String stringFieldOrEmpty(Map<dynamic, dynamic> json, String key) {
  return json[key]?.toString() ?? '';
}

List<Conversation> conversationsFromJsonList(Object? value, String source) {
  return requiredWireListOfMaps(
    value,
    'conversations',
    source,
  ).map(conversationFromJson).toList(growable: false);
}

final Set<String> _codecWarningKeys = <String>{};

void warnCodecOnce(String key, String message, Object? details) {
  if (!_codecWarningKeys.add(key)) return;
  developer.log(
    message,
    name: 'flare_im_core_sdk.codec',
    level: 900,
    error: details,
  );
}

ConversationType conversationTypeFromValue(Object? value) {
  final wireValue = value?.toString().trim() ?? '';
  for (final type in ConversationType.values) {
    if (type.name == wireValue) {
      return type;
    }
  }
  throw FormatException(
    'invalid conversation type: ${wireValue.isEmpty ? '<empty>' : wireValue}',
    value,
  );
}

String conversationTypeWireValue(ConversationType type) {
  return type.name;
}

ListMessagesResponse listMessagesResponseFromJson(Object? value) {
  final json = value is Map ? value : const <String, Object?>{};
  final items = requiredWireListOfMaps(
    json['messages'],
    'messages',
    'ListMessagesResponse',
  );
  return ListMessagesResponse(
    messages: items.map(messageFromJson).toList(growable: false),
    freshness: timelineFreshnessFromJson(json['freshness']),
  );
}

TimelineFreshness timelineFreshnessFromJson(Object? value) {
  final json = mapValue(value);
  const context = 'TimelineFreshness';
  return TimelineFreshness(
    firstSyncComplete: boolValue(json['firstSyncComplete'] ?? false),
    lastSyncedAt: _optionalUnsignedField(json, 'lastSyncedAt', context),
    localVersion: _optionalUnsignedField(json, 'localVersion', context),
  );
}

HomeTimelineSnapshot homeTimelineSnapshotFromJson(Object? value) {
  final json = value is Map ? value : const <String, Object?>{};
  final conversations = conversationsFromJsonList(
    json['conversations'],
    'bootstrapHomeTimeline',
  );
  return HomeTimelineSnapshot(
    freshness: timelineFreshnessFromJson(json['freshness']),
    conversations: conversations,
    totalUnread: intValue(json['totalUnread']),
    syncState: timelineSyncStateFromValue(json['syncState']),
  );
}

Map<String, Object?> startupHomeSyncRequestToMap(
  StartupHomeSyncRequest request,
) {
  return {
    'backfillVisibleHistories': request.backfillVisibleHistories,
    'conversationLimit': request.conversationLimit,
    'historyBackfillLimit': request.historyBackfillLimit,
    'historyBackfillMaxConversations': request.historyBackfillMaxConversations,
    'historyBackfillMaxPagesPerConversation':
        request.historyBackfillMaxPagesPerConversation,
    'startBackgroundConvergence': request.startBackgroundConvergence,
  };
}

StartupHomeSyncResponse startupHomeSyncResponseFromJson(Object? value) {
  final json = value is Map ? value : const <String, Object?>{};
  final degradedReason = json['degradedReason'];
  return StartupHomeSyncResponse(
    backgroundConvergenceStarted: json['backgroundConvergenceStarted'] is bool
        ? json['backgroundConvergenceStarted'] as bool
        : false,
    coldSyncPerformed: json['coldSyncPerformed'] is bool
        ? json['coldSyncPerformed'] as bool
        : false,
    degradedReason: degradedReason is String && degradedReason.isNotEmpty
        ? degradedReason
        : null,
    servedFromLocal: json['servedFromLocal'] is bool
        ? json['servedFromLocal'] as bool
        : false,
    snapshot: homeTimelineSnapshotFromJson(json['snapshot']),
  );
}

Map<String, Object?> conversationHistoryBackfillRequestToMap(
  ConversationHistoryBackfillRequest request,
) {
  return {
    'conversationId': request.conversationId,
    if (request.limit != null) 'limit': request.limit,
    if (request.maxPages != null) 'maxPages': request.maxPages,
  };
}

ConversationHistoryBackfillResponse conversationHistoryBackfillResponseFromJson(
  Object? value,
) {
  final json = value is Map ? value : const <String, Object?>{};
  return ConversationHistoryBackfillResponse(
    conversationId: json['conversationId'] is String
        ? json['conversationId'] as String
        : '',
    pagesLoaded: intValue(json['pagesLoaded']),
    oldestSeqBefore: intValue(json['oldestSeqBefore']),
    oldestSeqAfter: intValue(json['oldestSeqAfter']),
    hasMore: json['hasMore'] is bool ? json['hasMore'] as bool : false,
    completed: json['completed'] is bool ? json['completed'] as bool : false,
  );
}

ConversationTimelineSnapshot conversationTimelineSnapshotFromJson(
  Object? value,
) {
  final json = value is Map ? value : const <String, Object?>{};
  final conversationRaw = json['conversation'];
  return ConversationTimelineSnapshot(
    freshness: timelineFreshnessFromJson(json['freshness']),
    conversation: conversationRaw is Map
        ? conversationFromJson(conversationRaw)
        : null,
    messages: requiredWireListOfMaps(
      json['messages'],
      'messages',
      'ConversationTimelineSnapshot',
    ).map(messageFromJson).toList(growable: false),
    hasMore: json['hasMore'] is bool ? json['hasMore'] as bool : false,
  );
}

String viewTypeFromValue(Object? value, String source) {
  final wireValue = value is String ? value.trim() : '';
  return switch (wireValue) {
    'timeline' || 'conversationList' => wireValue,
    _ => throw FormatException(
      'invalid view type: ${wireValue.isEmpty ? '<empty>' : wireValue}',
      {'source': source, 'value': value},
    ),
  };
}

TimelineViewSnapshot timelineViewSnapshotFromJson(Object? value) {
  final json = mapValue(value);
  final conversationRaw = json['conversation'];
  final anchorKey = json['anchorKey'];
  return TimelineViewSnapshot(
    freshness: json['freshness'] == null ? null : timelineFreshnessFromJson(json['freshness']),
    conversation: conversationRaw is Map
        ? conversationFromJson(conversationRaw)
        : null,
    messages: requiredWireListOfMaps(
      json['messages'],
      'messages',
      'TimelineViewSnapshot',
    ).map(messageFromJson).toList(growable: false),
    hasOlder: json['hasOlder'] is bool ? json['hasOlder'] as bool : false,
    hasNewer: json['hasNewer'] is bool ? json['hasNewer'] as bool : false,
    attachedToLatest: json['attachedToLatest'] is bool
        ? json['attachedToLatest'] as bool
        : false,
    anchorKey: anchorKey is String && anchorKey.trim().isNotEmpty
        ? anchorKey
        : null,
  );
}

ViewSnapshot viewSnapshotFromJson(Object? value) {
  final json = mapValue(value);
  final viewType = viewTypeFromValue(json['viewType'], 'ViewSnapshot');
  return ViewSnapshot(
    viewType: viewType,
    data: switch (viewType) {
      'timeline' => timelineViewSnapshotFromJson(json['data']),
      'conversationList' => homeTimelineSnapshotFromJson(json['data']),
      _ => throw StateError('unreachable view type: $viewType'),
    },
  );
}

ViewOpenResponse viewOpenResponseFromJson(Object? value) {
  final json = mapValue(value);
  return ViewOpenResponse(
    viewId: requiredStringField(json, 'viewId', 'ViewOpenResponse'),
    revision: requiredIntField(json, 'revision', 'ViewOpenResponse'),
    snapshot: viewSnapshotFromJson(json['snapshot']),
  );
}

TimelineViewPageResponse timelineViewPageResponseFromJson(Object? value) {
  final json = mapValue(value);
  return TimelineViewPageResponse(
    viewId: requiredStringField(json, 'viewId', 'TimelineViewPageResponse'),
    loadedCount: requiredIntField(
      json,
      'loadedCount',
      'TimelineViewPageResponse',
    ),
    revision: requiredIntField(json, 'revision', 'TimelineViewPageResponse'),
  );
}

String viewDeltaOpKindFromValue(Object? value) {
  final wireValue = value is String ? value.trim() : '';
  return switch (wireValue) {
    'insert' || 'update' || 'remove' || 'move' => wireValue,
    _ => throw FormatException(
      'invalid view delta op: ${wireValue.isEmpty ? '<empty>' : wireValue}',
      value,
    ),
  };
}

ViewDeltaOp viewDeltaOpFromJson(Object? value) {
  final json = mapValue(value);
  final rawItem = json['item'];
  if (rawItem != null && rawItem is! Map) {
    throw FormatException('ViewDeltaOp.item must be an object', rawItem);
  }
  return ViewDeltaOp(
    op: viewDeltaOpKindFromValue(json['op']),
    key: requiredStringField(json, 'key', 'ViewDeltaOp'),
    index: requiredIntField(json, 'index', 'ViewDeltaOp'),
    fromIndex: json['fromIndex'] == null
        ? null
        : requiredIntField(json, 'fromIndex', 'ViewDeltaOp'),
    item: rawItem is Map ? mapValue(rawItem) : null,
  );
}

List<String> viewDeltaRowKeys(Object? value, String field) {
  if (value is! List || value.any((key) => key is! String)) {
    throw FormatException('ViewDelta.$field must be a list of row keys', value);
  }
  return value.cast<String>().toList(growable: false);
}

/// Timeline deltas use the message `timelineKey` (server ID for confirmed rows;
/// ACK migrates the local row identity): remove, upsert in place,
/// prepend, append, then reorder when present. Conversation-list deltas keep
/// the indexed `ops`.
ViewDelta viewDeltaFromJson(Object? value) {
  final json = mapValue(value);
  final viewType = viewTypeFromValue(json['viewType'], 'ViewDelta');
  if (viewType == 'conversationList') {
    return ViewDelta(
      viewType: viewType,
      ops: requiredWireListOfMaps(
        json['ops'],
        'ops',
        'ViewDelta',
      ).map(viewDeltaOpFromJson).toList(growable: false),
      totalUnread: json['totalUnread'] == null
          ? null
          : intValue(json['totalUnread']),
      syncState: json['syncState']?.toString(),
    );
  }
  List<Message> rows(String field) => json[field] == null
      ? const <Message>[]
      : requiredWireListOfMaps(
          json[field],
          field,
          'ViewDelta',
        ).map(messageFromJson).toList(growable: false);
  final rawConversation = json['conversation'];
  return ViewDelta(
    viewType: viewType,
    prepend: rows('prepend'),
    append: rows('append'),
    upsert: rows('upsert'),
    remove: json['remove'] == null
        ? const <String>[]
        : viewDeltaRowKeys(json['remove'], 'remove'),
    reorder: json['reorder'] == null
        ? null
        : viewDeltaRowKeys(json['reorder'], 'reorder'),
    hasOlder: json['hasOlder'] is bool ? json['hasOlder'] as bool : false,
    hasNewer: json['hasNewer'] is bool ? json['hasNewer'] as bool : false,
    attachedToLatest: json['attachedToLatest'] is bool
        ? json['attachedToLatest'] as bool
        : false,
    conversation: rawConversation is Map
        ? conversationFromJson(rawConversation)
        : null,
  );
}

ViewUpdate viewUpdateFromJson(Object? value) {
  final json = mapValue(value);
  final kind = json['kind']?.toString().trim() ?? '';
  if (kind != 'snapshot' && kind != 'delta') {
    throw FormatException(
      'invalid view update kind: ${kind.isEmpty ? '<empty>' : kind}',
      value,
    );
  }
  return ViewUpdate(
    viewId: requiredStringField(json, 'viewId', 'ViewUpdate'),
    revision: requiredIntField(json, 'revision', 'ViewUpdate'),
    kind: kind,
    snapshot: kind == 'delta' ? null : viewSnapshotFromJson(json['snapshot']),
    delta: kind == 'delta' ? viewDeltaFromJson(json['delta']) : null,
  );
}

CloseViewResponse closeViewResponseFromJson(Object? value) {
  final json = value is Map ? value : const <String, Object?>{};
  return CloseViewResponse(
    closed: json['closed'] is bool ? json['closed'] as bool : false,
  );
}

TimelineSyncState timelineSyncStateFromValue(Object? value) {
  final wireValue = value?.toString().trim() ?? '';
  return switch (wireValue) {
    'synced' => TimelineSyncState.synced,
    'partial' => TimelineSyncState.partial,
    'localReady' => TimelineSyncState.localReady,
    _ => throw FormatException(
      'invalid timeline sync state: ${wireValue.isEmpty ? '<empty>' : wireValue}',
      value,
    ),
  };
}

ConversationVersion conversationVersionFromJson(Object? value) {
  final json = mapValue(value);
  return ConversationVersion(
    conversationId: requiredStringField(
      json,
      'conversationId',
      'ConversationVersion',
    ),
    version: requiredIntField(json, 'version', 'ConversationVersion'),
  );
}

SyncConversationSummariesResponse syncConversationSummariesResponseFromJson(
  Object? value,
) {
  final json = mapValue(value);
  return SyncConversationSummariesResponse(
    changedConversations: requiredWireListOfMaps(
      json['changedConversations'],
      'changedConversations',
      'SyncConversationSummariesResponse',
    ).map(conversationVersionFromJson).toList(growable: false),
  );
}

SdkErrorPayload? sdkErrorPayloadFromJson(Object? value) {
  if (value == null) return null;
  if (value is String) {
    final normalized = value.trim();
    if (normalized.isEmpty || normalized == 'null') return null;
    return SdkErrorPayload(
      code: 'native_error',
      message: normalized,
    );
  }
  if (value is! Map) {
    final normalized = value.toString().trim();
    if (normalized.isEmpty || normalized == 'null') return null;
    throw FormatException('invalid SDK error payload field: error', {
      'field': 'error',
      'expected': 'object',
    });
  }
  return SdkErrorPayload(
    code: _requiredSdkErrorString(value, 'code'),
    machineReason: _sdkErrorMachineReason(value['machineReason']),
    message: _requiredSdkErrorString(value, 'message'),
    operation: _optionalSdkErrorString(value['operation'], 'error.operation'),
    retryable: _optionalSdkErrorBool(value['retryable'], 'error.retryable'),
    details: _optionalSdkErrorStringMap(value['details'], 'error.details'),
  );
}

String _requiredSdkErrorString(Map<dynamic, dynamic> json, String key) {
  final value = json[key];
  if (value is String && value.isNotEmpty) return value;
  throw FormatException('invalid SDK error payload field: error.$key', {
    'field': 'error.$key',
    'expected': 'non-empty string',
  });
}

/// The server's typed reason; empty for a local failure, which reads as no reason.
String? _sdkErrorMachineReason(Object? value) {
  if (value == null || value == '') return null;
  if (value is String) return value;
  throw FormatException('invalid SDK error payload field: error.machineReason', {
    'field': 'error.machineReason',
    'expected': 'string',
  });
}

String? _optionalSdkErrorString(Object? value, String field) {
  if (value == null) return null;
  if (value is String && value.isNotEmpty) return value;
  throw FormatException('invalid SDK error payload field: $field', {
    'field': field,
    'expected': 'non-empty string',
  });
}

bool? _optionalSdkErrorBool(Object? value, String field) {
  if (value == null) return null;
  if (value is bool) return value;
  throw FormatException('invalid SDK error payload field: $field', {
    'field': field,
    'expected': 'boolean',
  });
}

Map<String, String> _optionalSdkErrorStringMap(Object? value, String field) {
  if (value == null) return const {};
  if (value is! Map) {
    throw FormatException('invalid SDK error payload field: $field', {
      'field': field,
      'expected': 'object',
    });
  }
  return value.map((key, entry) {
    if (key is! String || entry is! String) {
      final suffix = key is String ? '.$key' : '';
      throw FormatException('invalid SDK error payload field: $field$suffix', {
        'field': '$field$suffix',
        'expected': 'string',
      });
    }
    return MapEntry(key, entry);
  });
}

Map<String, Object?> mapValue(Object? value) {
  if (value is! Map) {
    return const {};
  }
  return value.map((key, entry) => MapEntry(key.toString(), entry));
}

RichDocV2Normalized richDocV2NormalizedFromJson(Object? value) {
  final json = mapValue(value);
  final sourcePayload = json['sourcePayload'];
  return RichDocV2Normalized(
    docJson: json['docJson']?.toString() ?? '',
    contentSchema: json['contentSchema']?.toString() ?? '',
    version: intValue(json['version']),
    plainText: json['plainText']?.toString() ?? '',
    searchText: json['searchText']?.toString() ?? '',
    renderHints: mapValue(json['renderHints']),
    inputFormat: json['inputFormat']?.toString(),
    sourcePayload: sourcePayload == null ? null : mapValue(sourcePayload),
  );
}

MessageRetentionState _retentionState(Object? value) {
  const context = 'MessageRetentionState';
  final json = _requiredWireObject(value, context);
  return MessageRetentionState(
    lifecycle: _wireEnum(MessageRetentionLifecycle.values,
        requiredStringField(json, 'lifecycle', context), context, 'lifecycle'),
    contentVisibility: _wireEnum(ContentVisibility.values,
        requiredStringField(json, 'contentVisibility', context), context, 'contentVisibility'),
    firstTriggeredAt: _optionalUnsignedField(json, 'firstTriggeredAt', context),
    expireAt: _optionalUnsignedField(json, 'expireAt', context),
    expiredAt: _optionalUnsignedField(json, 'expiredAt', context),
    purgedAt: _optionalUnsignedField(json, 'purgedAt', context),
  );
}

BodyLink _bodyLinkFromJson(Map<String, Object?> json) {
  final target = _requiredWireObject(json['target'], 'BodyLink.target');
  final range = json['range'] == null
      ? null
      : _requiredWireObject(json['range'], 'BodyLink.range');
  return BodyLink(
    path: requiredStringField(json, 'path', 'BodyLink'),
    range: range == null ? null : BodyLinkRange(
      start: requiredIntField(range, 'start', 'BodyLinkRange'),
      length: requiredIntField(range, 'length', 'BodyLinkRange'),
    ),
    rawUrl: requiredStringField(json, 'rawUrl', 'BodyLink'),
    target: BodyLinkTarget(
      url: requiredStringField(target, 'url', 'BodyLinkTarget'),
      host: requiredStringField(target, 'host', 'BodyLinkTarget'),
      activation: BodyLinkActivation.values.byName(
        requiredStringField(target, 'activation', 'BodyLinkTarget'),
      ),
    ),
  );
}

Message messageFromJson(Object? value) {
  final json = mapValue(value);
  final rawContent = json['content'];
  MessageContent? content;
  if (rawContent is Map) {
    final contentJson = mapValue(rawContent);
    content = MessageContent(
      contentType: messageContentTypeFromJson(contentJson['contentType']),
      data: messageContentDataFromJson(contentJson),
    );
  }
  return Message(
    serverId: stringFieldOrEmpty(json, 'serverId'),
    clientMsgId: requiredStringField(json, 'clientMsgId', 'Message'),
    conversationId: requiredStringField(json, 'conversationId', 'Message'),
    conversationType: intValue(json['conversationType']),
    channelId: requiredStringField(json, 'channelId', 'Message'),
    senderId: requiredStringField(json, 'senderId', 'Message'),
    source: intValue(json['source']),
    conversationSeq: requiredIntField(json, 'conversationSeq', 'Message'),
    createdAt: intValue(json['createdAt']),
    clientCreatedAt: intValue(json['clientCreatedAt']),
    messageType: intValue(json['messageType']),
    bodyLinks: json['bodyLinks'] == null ? null : requiredWireListOfMaps(
      json['bodyLinks'], 'bodyLinks', 'Message',
    ).map((item) => _bodyLinkFromJson(mapValue(item))).toList(growable: false),
    content: content,
    senderName: stringFieldOrEmpty(json, 'senderName'),
    senderAvatar: stringFieldOrEmpty(json, 'senderAvatar'),
    senderAvatarLocalPath: json['senderAvatarLocalPath']?.toString(),
    senderDisplayName: stringFieldOrEmpty(json, 'senderDisplayName'),
    sender: requiredDisplayNameField(json, 'sender', 'Message'),
    replyTo: json['replyTo']?.toString(),
    quotePreview: json['quotePreview']?.toString(),
    threadId: json['threadId']?.toString(),
    status: intValue(json['status']),
    isRead: boolValue(json['isRead']),
    isRecalled: boolValue(json['isRecalled']),
    isEdited: boolValue(json['isEdited']),
    retentionPolicy: _optionalStringField(json, 'retentionPolicy', 'Message'),
    retentionState: json['retentionState'] == null ? null : _retentionState(json['retentionState']),
    mentionUsers: stringList(json['mentionUsers']),
    mentionAll: boolValue(json['mentionAll']),
    attributes: stringMap(json['attributes']),
    extensions: bytesMap(json['extensions']),
    reactions: reactionList(json['reactions']),
    textPreview: stringFieldOrEmpty(json, 'textPreview'),
    version: intValue(json['version']),
    updatedAt: intValue(json['updatedAt']),
    localState: localStateFromJson(json['localState']),
    timelineKey: requiredStringField(json, 'timelineKey', 'Message'),
    timelineSortTs: requiredIntField(json, 'timelineSortTs', 'Message'),
    receipt: receiptFromJson(json['receipt']),
  );
}
