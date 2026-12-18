part of 'wire_codec.dart';

// Message content, send results and action availability.

MessageContentType messageContentTypeFromJson(Object? value) {
  final normalized = value?.toString().trim() ?? '';
  for (final type in MessageContentType.values) {
    if (messageContentTypeWireValue(type) == normalized) {
      return type;
    }
  }
  throw FormatException(
    'invalid message content type: ${normalized.isEmpty ? '<empty>' : normalized}',
    value,
  );
}

String messageContentTypeWireValue(MessageContentType type) {
  return type.name
      .replaceAllMapped(RegExp(r'([A-Z])'), (match) => '_${match.group(1)}')
      .toLowerCase();
}

Map<String, Object?> messageContentDataFromJson(
  Map<String, Object?> contentJson,
) {
  final out = <String, Object?>{};
  for (final entry in contentJson.entries) {
    switch (entry.key) {
      case 'contentType':
      case 'messageType':
        break;
      default:
        out[entry.key] = entry.value;
    }
  }
  return out;
}

SendMessageResponse sendAckFromJson(Object? value) {
  final json = mapValue(value);
  final success = json['success'] is bool ? json['success'] as bool : false;
  return SendMessageResponse(
    ackId: success
        ? requiredStringField(json, 'ackId', 'SendMessageResponse')
        : stringFieldOrEmpty(json, 'ackId'),
    serverId: success
        ? requiredStringField(json, 'serverId', 'SendMessageResponse')
        : stringFieldOrEmpty(json, 'serverId'),
    clientMsgId: success
        ? requiredStringField(json, 'clientMsgId', 'SendMessageResponse')
        : stringFieldOrEmpty(json, 'clientMsgId'),
    conversationId: success
        ? requiredStringField(json, 'conversationId', 'SendMessageResponse')
        : stringFieldOrEmpty(json, 'conversationId'),
    seq: success ? requiredIntField(json, 'seq', 'SendMessageResponse') : 0,
    timestamp: success
        ? requiredIntField(json, 'timestamp', 'SendMessageResponse')
        : 0,
    success: success,
    stage: MessageSendStage.values.where((stage) => stage.name == json['stage']).firstOrNull,
    errorCode: json['errorCode'] == null ? 0 : intValue(json['errorCode']),
    errorMessage: json['errorMessage']?.toString() ?? '',
    errorDetail: json['errorDetail'] == null
        ? null
        : sendErrorDetailFromJson(json['errorDetail']),
  );
}

OpenedMessage openedMessageFromJson(Map<String, Object?> json) {
  // Never attach the private response to a decoding exception.
  final expired = json['expired'];
  final remaining = json['remainingMs'];
  final text = json['text'];
  final image = json['imageBase64'];
  final first = json['firstTriggeredAt'];
  final end = json['expireAt'];
  if (expired is! bool || remaining is! int ||
      (text != null && text is! String) || (image != null && image is! String) ||
      (first != null && first is! int) || (end != null && end is! int) ||
      (expired
          ? text != null || image != null || remaining != 0
          : remaining <= 0 || first is! int || end is! int || end <= first ||
              remaining > end - first || (text == null) == (image == null) ||
              text == '' || image == '')) {
    throw ArgumentError('Invalid OpenedMessage response');
  }
  return OpenedMessage(
    expired: expired,
    remainingMs: remaining,
    text: text as String?,
    imageBase64: image as String?,
    firstTriggeredAt: first as int?,
    expireAt: end as int?,
  );
}

SendErrorDetail sendErrorDetailFromJson(Object? value) {
  final json = _requiredWireObject(value, 'SendMessageResponse.errorDetail');
  return SendErrorDetail(
    code: requiredIntField(json, 'code', 'SendErrorDetail'),
    reason: requiredStringField(json, 'reason', 'SendErrorDetail'),
    message: requiredStringField(json, 'message', 'SendErrorDetail'),
    track: requiredStringField(json, 'track', 'SendErrorDetail'),
  );
}

Map<String, Object?> messageActionAvailabilityRequestToMap(
  MessageActionAvailabilityRequest request,
) =>
    {
      'messageId': request.messageId,
      'multiSelectMode': request.multiSelectMode,
      'isPending': request.isPending,
      'isFailed': request.isFailed,
      'isPinned': request.isPinned,
      'isConnected': request.isConnected,
    };

MessageActionAvailability messageActionAvailabilityFromJson(Object? value) {
  final json = _requiredWireObject(value, 'MessageActionAvailability');
  const c = 'MessageActionAvailability';
  return MessageActionAvailability(
    canReply: _requiredBoolField(json, 'canReply', c),
    canForward: _requiredBoolField(json, 'canForward', c),
    canCopy: _requiredBoolField(json, 'canCopy', c),
    canEdit: _requiredBoolField(json, 'canEdit', c),
    canDelete: _requiredBoolField(json, 'canDelete', c),
    canRecall: _requiredBoolField(json, 'canRecall', c),
    canPin: _requiredBoolField(json, 'canPin', c),
    canUnpin: _requiredBoolField(json, 'canUnpin', c),
    canReact: _requiredBoolField(json, 'canReact', c),
    canMultiSelect: _requiredBoolField(json, 'canMultiSelect', c),
    canSave: _requiredBoolField(json, 'canSave', c),
    canResend: _requiredBoolField(json, 'canResend', c),
  );
}

const DisplayName _unknownPersonName = DisplayName(
  kind: DisplayNameKind.unnamed,
  entity: NameEntity.person,
  idTail: '',
);

/// A projected name: conversation `title` and `lastSender`, message `sender`,
/// participant `name`. An absent value reads as null;
/// [requiredDisplayNameField] reads the names every value carries. A value that
/// is there never fails, by the rule the kits read names with: an unknown
/// `entity` reads as `person`, an unknown `kind`, a `named` value without text
/// or a value that is not an object reads as an unnamed person without an id
/// tail, an unknown `source` is dropped.
DisplayName? displayNameFromJson(Object? value) {
  if (value == null) return null;
  if (value is! Map) return _unknownPersonName;
  final json = mapValue(value);
  switch (json['kind']) {
    case 'named':
      final text = json['text'];
      if (text is! String) return _unknownPersonName;
      final source = json['source'];
      return DisplayName(
        kind: DisplayNameKind.named,
        text: text,
        source: NameSource.values
            .where((candidate) => candidate.name == source)
            .firstOrNull,
      );
    case 'members':
      final names = json['names'];
      final total = json['total'];
      return DisplayName(
        kind: DisplayNameKind.members,
        names: names is List
            ? names.whereType<String>().toList(growable: false)
            : const <String>[],
        total: total is num && total.isFinite && total >= 0 ? total.truncate() : 0,
      );
    case 'unnamed':
      final entity = json['entity'];
      final idTail = json['idTail'];
      return DisplayName(
        kind: DisplayNameKind.unnamed,
        entity: NameEntity.values
                .where((candidate) => candidate.name == entity)
                .firstOrNull ??
            NameEntity.person,
        idTail: idTail is String ? idTail : '',
      );
    default:
      return _unknownPersonName;
  }
}

/// A name the value always carries: conversation `title`, message `sender`,
/// participant `name`. The core and this package ship together and the core
/// writes these on every value, so a value without one is a contract error, as
/// with any other required field.
DisplayName requiredDisplayNameField(
  Map<String, Object?> json,
  String key,
  String context,
) {
  final name = displayNameFromJson(json[key]);
  if (name == null) {
    throw ArgumentError.value(json, context, '$context.$key is required');
  }
  return name;
}

MessagePreview? messagePreviewFromJson(Object? value) {
  if (value == null) return null;
  final json = mapValue(value);
  return MessagePreview(
    messageId: requiredStringField(json, 'messageId', 'MessagePreview'),
    senderId: requiredStringField(json, 'senderId', 'MessagePreview'),
    type: requiredIntField(json, 'type', 'MessagePreview'),
    text: stringFieldOrEmpty(json, 'text'),
    time: requiredIntField(json, 'time', 'MessagePreview'),
  );
}

ConversationParticipant conversationParticipantFromJson(Object? value) {
  final json = mapValue(value);
  return ConversationParticipant(
    userId: requiredStringField(json, 'userId', 'ConversationParticipant'),
    roles: stringList(json['roles']),
    muted: boolValue(json['muted']),
    pinned: boolValue(json['pinned']),
    attributes: stringMap(json['attributes']),
    joinedAt: requiredIntField(json, 'joinedAt', 'ConversationParticipant'),
    nickname: requiredStringField(json, 'nickname', 'ConversationParticipant'),
    name: requiredDisplayNameField(json, 'name', 'ConversationParticipant'),
  );
}

List<ConversationParticipant> conversationParticipantList(
  Object? value,
  String field,
  String source,
) {
  return requiredWireListOfMaps(
    value,
    field,
    source,
  ).map(conversationParticipantFromJson).toList(growable: false);
}

ReactionEntry reactionFromJson(Object? value) {
  final json = mapValue(value);
  return ReactionEntry(
    emoji: requiredStringField(json, 'emoji', 'ReactionEntry'),
    userIds: stringList(json['userIds']),
    count: requiredIntField(json, 'count', 'ReactionEntry'),
  );
}

Map<String, Object?> reactionToMap(ReactionEntry reaction) {
  return {
    'emoji': reaction.emoji,
    'userIds': reaction.userIds,
    'count': reaction.count,
  };
}

List<ReactionEntry> reactionList(Object? value) {
  return requiredWireListOfMaps(
    value,
    'reactions',
    'Message',
  ).map(reactionFromJson).toList(growable: false);
}

/// The core's receipt projection; null when absent or malformed (an older core).
MessageReceiptView? receiptFromJson(Object? value) {
  if (value is! Map) return null;
  final json = mapValue(value);
  final raw = json['status'];
  MessageReceiptStatus? status;
  for (final candidate in MessageReceiptStatus.values) {
    if (candidate.name == raw) status = candidate;
  }
  if (status == null) return null;
  int? count(Map<String, Object?> summary, String key) {
    final value = summary[key];
    return value is int && value >= 0 ? value : null;
  }
  MessageReadSummary? readSummary;
  final rawSummary = json['readSummary'];
  if (rawSummary is Map) {
    final summary = mapValue(rawSummary);
    final readCount = count(summary, 'readCount');
    final unreadCount = count(summary, 'unreadCount');
    final total = count(summary, 'total');
    if (readCount != null && unreadCount != null && total != null && total > 0) {
      readSummary = MessageReadSummary(readCount: readCount, unreadCount: unreadCount, total: total);
    }
  }
  return MessageReceiptView(status: status, readSummary: readSummary);
}

MessageLocalState? localStateFromJson(Object? value) {
  if (value == null) return null;
  final json = mapValue(value);
  return MessageLocalState(
    sending: boolValue(json['sending']),
    failed: boolValue(json['failed']),
    isLocal: boolValue(json['isLocal']),
    pendingUploads: listOfMaps(json['pendingUploads'])
        .map(mediaSourceFromJson)
        .toList(growable: false),
    sendOriginal: json['sendOriginal'] == true,
    sortTs: intValue(json['sortTs']),
    uploadProgress: intValue(json['uploadProgress']),
    uploading: boolValue(json['uploading']),
  );
}

Map<String, Object?> localStateToMap(MessageLocalState state) {
  return {
    'sending': state.sending,
    'failed': state.failed,
    'isLocal': state.isLocal,
    'pendingUploads': state.pendingUploads.map(mediaSourceToMap).toList(growable: false),
    'sendOriginal': state.sendOriginal,
    'sortTs': state.sortTs,
    'uploadProgress': state.uploadProgress,
    'uploading': state.uploading,
  };
}

MediaSource mediaSourceFromJson(Map<dynamic, dynamic> value) {
  const context = 'MediaSource';
  final json = _requiredWireObject(value, context);
  return MediaSource(
    kind: _wireEnum(
      MediaSourceKind.values,
      requiredStringField(json, 'kind', context),
      context,
      'kind',
    ),
    value: requiredStringField(json, 'value', context),
  );
}

Map<String, Object?> mediaSourceToMap(MediaSource source) {
  return {'kind': source.kind.name, 'value': source.value};
}

List<Map<dynamic, dynamic>> listOfMaps(Object? value) {
  if (value is! List) {
    return const [];
  }
  return value.whereType<Map<dynamic, dynamic>>().toList(growable: false);
}

List<Map<dynamic, dynamic>> requiredWireListOfMaps(
  Object? value,
  String field,
  String source,
) {
  if (value is! List) {
    throw FormatException(
      '$source response missing required `$field` array',
      value,
    );
  }
  final out = <Map<dynamic, dynamic>>[];
  for (var index = 0; index < value.length; index += 1) {
    final item = value[index];
    if (item is! Map<dynamic, dynamic>) {
      throw FormatException(
        '$source response `$field.$index` must be an object',
        item,
      );
    }
    out.add(item);
  }
  return out;
}

int intValue(Object? value) {
  if (value is num &&
      value.isFinite &&
      value >= 0 &&
      value.truncateToDouble() == value) {
    return value.toInt();
  }
  throw ArgumentError.value(
    value,
    'wire',
    'wire field must be an unsigned integer',
  );
}

/// 「必填」= 字段**存在且是字符串**，空串是合法值。
///
/// 曾经额外要求非空，于是同一条服务端数据在 web/iOS 上正常、在 Flutter/Android
/// 上直接抛异常：真实事件里 clientMsgId 常常是空串（别人发来的消息没有我方的
/// 客户端去重 id），protobuf3 又会把未设置的字符串序列化成 ""。
/// 结果一收到实时消息批就整批解码失败，等于收不到消息。
///
/// TypeScript 与 Swift 一直是「存在即可」，四端必须一致，
/// 否则同一份 wire 数据在不同端有不同结果。
String requiredStringField(
  Map<String, Object?> json,
  String key,
  String context,
) {
  final value = json[key];
  if (value is! String) {
    throw ArgumentError.value(json, context, '$context.$key is required');
  }
  return value;
}

int requiredIntField(Map<String, Object?> json, String key, String context) {
  final value = json[key];
  if (value == null || (value is String && value.trim().isEmpty)) {
    throw ArgumentError.value(json, context, '$context.$key is required');
  }
  if (value is num &&
      value.isFinite &&
      value >= 0 &&
      value.truncateToDouble() == value) {
    return value.toInt();
  }
  throw ArgumentError.value(
    json,
    context,
    '$context.$key must be an unsigned integer',
  );
}

int? optionalInt(Object? value) {
  if (value == null) return null;
  return intValue(value);
}

bool boolValue(Object? value) {
  if (value is bool) return value;
  throw ArgumentError.value(value, 'wire', 'wire field must be a boolean');
}

List<String> stringList(Object? value) {
  if (value is! List) {
    throw ArgumentError.value(
      value,
      'wire',
      'wire field must be a string array',
    );
  }
  return value
      .map((item) {
        if (item is! String) {
          throw ArgumentError.value(
            item,
            'wire',
            'wire array item must be a string',
          );
        }
        return item;
      })
      .toList(growable: false);
}

Map<String, String> stringMap(Object? value) {
  if (value is! Map) {
    throw ArgumentError.value(value, 'wire', 'wire field must be a string map');
  }
  return value.map((key, entry) {
    if (key is! String || entry is! String) {
      throw ArgumentError.value(
        value,
        'wire',
        'wire map entries must be strings',
      );
    }
    return MapEntry(key, entry);
  });
}

Map<String, List<int>> bytesMap(Object? value) {
  if (value is! Map) return const {};
  return value.map((key, entry) {
    final bytes = entry is List
        ? entry
              .whereType<num>()
              .map((item) => item.toInt())
              .toList(growable: false)
        : const <int>[];
    return MapEntry(key.toString(), bytes);
  });
}


Map<String, Object?> messageKeyToMap(MessageKey request) => {'conversationId': request.conversationId, 'senderId': request.senderId, 'clientMsgId': request.clientMsgId};

Map<String, Object?> mediaUploadRecoveryRequestToMap(MediaUploadRecoveryRequest request) => {'sourceKind': request.sourceKind};

Map<String, Object?> mediaTransferRequestToMap(MediaTransferRequest request) => {'transferId': request.transferId};

MediaUploadRecovery mediaUploadRecoveryFromJson(Object? value) {
  final json = mapValue(value);
  return MediaUploadRecovery(
    sameSession: _requiredBoolField(json, 'sameSession', 'MediaUploadRecovery'),
    afterRestart: _requiredBoolField(json, 'afterRestart', 'MediaUploadRecovery'),
    requiresSourceReselection: _requiredBoolField(json, 'requiresSourceReselection', 'MediaUploadRecovery'),
  );
}

MediaTransferCancellation mediaTransferCancellationFromJson(Object? value) {
  final json = mapValue(value);
  return MediaTransferCancellation(
    cancelled: _requiredBoolField(json, 'cancelled', 'MediaTransferCancellation'),
  );
}

MessageLookupResponse messageLookupResponseFromJson(Object? value) {
  final json = mapValue(value);
  return MessageLookupResponse(
    message: json['message'] == null ? null : messageFromJson(json['message']),
    freshness: timelineFreshnessFromJson(json['freshness']),
  );
}

ConversationLookupResponse conversationLookupResponseFromJson(Object? value) {
  final json = mapValue(value);
  final conversation = json['conversation'];
  return ConversationLookupResponse(
    conversation: conversation == null ? null : conversationFromJson(mapValue(conversation)),
    freshness: timelineFreshnessFromJson(json['freshness']),
  );
}

Map<String, Object?> forwardMessagesRequestToMap(ForwardMessagesRequest request) => {
      'targetIds': request.targetIds,
      'sourceMessageIds': request.sourceMessageIds,
      if (request.merge != null) 'merge': request.merge,
      if (request.forwardTitle != null) 'forwardTitle': request.forwardTitle,
      if (request.deliveredKeys != null) 'deliveredKeys': request.deliveredKeys,
    };

ForwardMessagesResponse forwardMessagesResponseFromJson(Object? value) {
  final json = mapValue(value);
  final refusal = json['refusal'];
  return ForwardMessagesResponse(
    failedTargetIds: stringList(json['failedTargetIds']),
    deliveredKeys: stringList(json['deliveredKeys']),
    refusal: refusal is Map
        ? ForwardRefusal(
            scope: _wireEnum(
              ForwardRefusalScope.values,
              requiredStringField(mapValue(refusal), 'scope', 'ForwardRefusal'),
              'ForwardRefusal',
              'scope',
            ),
            messageIds: stringList(mapValue(refusal)['messageIds']),
          )
        : null,
  );
}

Map<String, Object?> _requiredWireObject(Object? value, String context) {
  if (value is Map) return mapValue(value);
  throw ArgumentError.value(
    value,
    context,
    value == null ? '$context is required' : '$context must be an object',
  );
}

double _requiredDoubleField(
  Map<String, Object?> json,
  String key,
  String context,
) {
  final value = json[key];
  if (value is num) return value.toDouble();
  throw ArgumentError.value(json, context, '$context.$key must be a number');
}

/// The core projects it on every conversation read, so a missing or malformed one is a wire error.
ConversationUnreadState conversationUnreadStateFromJson(Object? value) {
  const context = 'ConversationUnreadState';
  final json = _requiredWireObject(value, context);
  return ConversationUnreadState(
    unreadCount: requiredIntField(json, 'unreadCount', context),
    mentionCount: requiredIntField(json, 'mentionCount', context),
    mentionMe: _requiredBoolField(json, 'mentionMe', context),
    lastReadSeq: requiredIntField(json, 'lastReadSeq', context),
    maxSeq: requiredIntField(json, 'maxSeq', context),
    hasUnread: _requiredBoolField(json, 'hasUnread', context),
    needsAttention: _requiredBoolField(json, 'needsAttention', context),
  );
}

DeviceConnectionQuality deviceConnectionQualityFromJson(Object? value) {
  const context = 'DeviceConnectionQuality';
  final json = _requiredWireObject(value, context);
  return DeviceConnectionQuality(
    rttMs: _requiredSignedField(json, 'rttMs', context),
    packetLossRate: _requiredDoubleField(json, 'packetLossRate', context),
    lastMeasuredAt: _requiredSignedField(json, 'lastMeasuredAt', context),
    networkType: requiredStringField(json, 'networkType', context),
    signalStrength: _requiredSignedField(json, 'signalStrength', context),
  );
}

DevicePresence devicePresenceFromJson(Object? value) {
  const context = 'DevicePresence';
  final json = _requiredWireObject(value, context);
  final quality = json['connectionQuality'];
  return DevicePresence(
    deviceId: requiredStringField(json, 'deviceId', context),
    platform: requiredStringField(json, 'platform', context),
    model: requiredStringField(json, 'model', context),
    osVersion: requiredStringField(json, 'osVersion', context),
    lastActiveTimeMs: _requiredSignedField(json, 'lastActiveTimeMs', context),
    priority: _requiredSignedField(json, 'priority', context),
    tokenVersion: _requiredSignedField(json, 'tokenVersion', context),
    connectionQuality:
        quality == null ? null : deviceConnectionQualityFromJson(quality),
    conversationId: requiredStringField(json, 'conversationId', context),
    gatewayId: requiredStringField(json, 'gatewayId', context),
    serverId: requiredStringField(json, 'serverId', context),
  );
}

UserPresence userPresenceFromJson(Object? value) {
  const context = 'UserPresence';
  final json = _requiredWireObject(value, context);
  final display = json['display'];
  final freshness = mapValue(json['freshness']);
  return UserPresence(
    freshness: PresenceFreshness(
      localVersion: _optionalUnsignedField(freshness, 'localVersion', 'PresenceFreshness'),
      lastSyncedAt: _optionalSignedField(freshness, 'lastSyncedAt', 'PresenceFreshness'),
      firstSyncComplete: boolValue(freshness['firstSyncComplete'] ?? false),
    ),
    userId: requiredStringField(json, 'userId', context),
    isOnline: _requiredBoolField(json, 'isOnline', context),
    status: requiredStringField(json, 'status', context),
    lastSeenMs: _requiredSignedField(json, 'lastSeenMs', context),
    devices: requiredWireListOfMaps(json['devices'], 'devices', context)
        .map(devicePresenceFromJson)
        .toList(),
    display: display == null
        ? null
        : _wireEnum(
            PresenceDisplay.values,
            display is String ? display : display.toString(),
            context,
            'display',
          ),
  );
}

BatchGetUserPresenceResponse batchGetUserPresenceResponseFromJson(Object? value) {
  const context = 'BatchGetUserPresenceResponse';
  final json = _requiredWireObject(value, context);
  return BatchGetUserPresenceResponse(
    presences: requiredWireListOfMaps(json['presences'], 'presences', context)
        .map(userPresenceFromJson)
        .toList(),
  );
}

AttachmentPlan attachmentPlanFromJson(Object? value) {
  const context = 'AttachmentPlan';
  final json = _requiredWireObject(value, context);
  final album = json['album'];
  if (album is! List || album.any((index) => index is! int || index < 0)) {
    throw FormatException('$context.album must contain nonnegative integers');
  }
  return AttachmentPlan(
    album: List<int>.from(album),
    messages: requiredWireListOfMaps(json['messages'], 'messages', context).map((value) {
      final item = _requiredWireObject(value, context);
      return AttachmentPlanMessage(
        index: requiredIntField(item, 'index', context),
        kind: _wireEnum(
          AttachmentMessageKind.values,
          requiredStringField(item, 'kind', context),
          context,
          'kind',
        ),
      );
    }).toList(growable: false),
    rejected: requiredWireListOfMaps(json['rejected'], 'rejected', context).map((value) {
      final item = _requiredWireObject(value, context);
      return AttachmentRejection(
        index: requiredIntField(item, 'index', context),
        reasonCode: requiredStringField(item, 'reasonCode', context),
        limit: item['limit'] == null ? null : requiredIntField(item, 'limit', context),
      );
    }).toList(growable: false),
  );
}

CopyableImageResponse copyableImageResponseFromJson(Object? value) {
  const context = 'CopyableImageResponse';
  final json = _requiredWireObject(value, context);
  return CopyableImageResponse(
    pngBase64: requiredStringField(json, 'pngBase64', context),
    width: requiredIntField(json, 'width', context),
    height: requiredIntField(json, 'height', context),
  );
}

Map<String, Object?> saveMessageMediaRequestToMap(SaveMessageMediaRequest request) => {
  'messageId': request.messageId,
  if (request.imageIndex != null) 'imageIndex': request.imageIndex,
};

Map<String, Object?> mediaSavedKeyRequestToMap(MediaSavedKeyRequest request) => {
  'messageId': request.messageId,
};

MediaSavePlanItem mediaSavePlanItemFromJson(Object? value) {
  const context = 'MediaSavePlanItem';
  final json = _requiredWireObject(value, context);
  return MediaSavePlanItem(
    fileId: _optionalStringField(json, 'fileId', context),
    url: _optionalStringField(json, 'url', context),
    fileName: requiredStringField(json, 'fileName', context),
    downloadKey: requiredStringField(json, 'downloadKey', context),
    kind: _wireEnum(
      MediaSaveKind.values,
      requiredStringField(json, 'kind', context),
      context,
      'kind',
    ),
  );
}

MediaSavePlanResponse mediaSavePlanResponseFromJson(Object? value) {
  const context = 'MediaSavePlanResponse';
  final json = _requiredWireObject(value, context);
  return MediaSavePlanResponse(
    items: requiredWireListOfMaps(json['items'], 'items', context)
        .map(mediaSavePlanItemFromJson)
        .toList(),
  );
}

SavedMediaFile savedMediaFileFromJson(Object? value) {
  const context = 'SavedMediaFile';
  final json = _requiredWireObject(value, context);
  return SavedMediaFile(
    path: requiredStringField(json, 'path', context),
    directory: requiredStringField(json, 'directory', context),
    fileName: requiredStringField(json, 'fileName', context),
    sizeBytes: requiredIntField(json, 'sizeBytes', context),
    fromCache: _requiredBoolField(json, 'fromCache', context),
    downloadKey: requiredStringField(json, 'downloadKey', context),
  );
}

SaveMessageMediaResponse saveMessageMediaResponseFromJson(Object? value) {
  const context = 'SaveMessageMediaResponse';
  final json = _requiredWireObject(value, context);
  return SaveMessageMediaResponse(
    saved: requiredWireListOfMaps(json['saved'], 'saved', context)
        .map(savedMediaFileFromJson)
        .toList(),
  );
}

MediaSavedKeyResponse mediaSavedKeyResponseFromJson(Object? value) {
  const context = 'MediaSavedKeyResponse';
  return MediaSavedKeyResponse(
    downloadKey: _optionalStringField(
      _requiredWireObject(value, context),
      'downloadKey',
      context,
    ),
  );
}

Map<String, Object?> notificationAlertPreferencesToMap(
  NotificationAlertPreferences value,
) {
  final quiet = value.quietHours;
  return {
    'quietHours': {
      'enabled': quiet.enabled,
      'startMinute': quiet.startMinute,
      'endMinute': quiet.endMinute,
      'weekdays': quiet.weekdays,
      'allowMentions': quiet.allowMentions,
    },
    'preview': value.preview.name,
    'multiDevice': value.multiDevice.name,
    'foregroundAlerts': value.foregroundAlerts,
    'sound': value.sound,
    'vibration': value.vibration,
  };
}

NotificationAlertPreferences notificationAlertPreferencesFromJson(Object? value) {
  const context = 'NotificationAlertPreferences';
  const quietContext = 'AlertQuietHours';
  final json = _requiredWireObject(value, context);
  final quiet = _requiredWireObject(json['quietHours'], '$context.quietHours');
  return NotificationAlertPreferences(
    foregroundAlerts: _requiredBoolField(json, 'foregroundAlerts', context),
    sound: _requiredBoolField(json, 'sound', context),
    vibration: _requiredBoolField(json, 'vibration', context),
    quietHours: AlertQuietHours(
      allowMentions: _requiredBoolField(quiet, 'allowMentions', quietContext),
      enabled: _requiredBoolField(quiet, 'enabled', quietContext),
      endMinute: requiredIntField(quiet, 'endMinute', quietContext),
      startMinute: requiredIntField(quiet, 'startMinute', quietContext),
      weekdays: requiredIntField(quiet, 'weekdays', quietContext),
    ),
    preview: _wireEnum(
      NotificationPreview.values,
      requiredStringField(json, 'preview', context),
      context,
      'preview',
    ),
    multiDevice: _wireEnum(
      MultiDeviceAlertPolicy.values,
      requiredStringField(json, 'multiDevice', context),
      context,
      'multiDevice',
    ),
  );
}

NotificationAlertSaveResult notificationAlertSaveResultFromJson(Object? value) {
  const context = 'NotificationAlertSaveResult';
  final json = _requiredWireObject(value, context);
  return NotificationAlertSaveResult(
    value: notificationAlertPreferencesFromJson(json['value']),
    saveFailed: _requiredBoolField(json, 'saveFailed', context),
    superseded: _requiredBoolField(json, 'superseded', context),
  );
}
