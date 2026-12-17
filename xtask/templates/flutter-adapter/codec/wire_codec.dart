// Flutter runtime codec over generated contracts.

import 'dart:developer' as developer;

import '../../model/model.dart';

part 'wire_codec_messages.dart';
part 'wire_codec_timeline.dart';

Map<String, Object?> pluginUiEvaluationRequestToMap(PluginUiEvaluationRequest request) {
  return {'payload': request.payload};
}

Map<String, Object?> pluginCommandRequestToMap(PluginCommandRequest request) {
  return {'payload': request.payload};
}

Map<String, Object?> messageReadReceiptMembersRequestToMap(MessageReadReceiptMembersRequest request) {
  return {'payload': request.payload};
}

Map<String, Object?> conversationListQueryToMap(ConversationListQuery query) {
  return {
    if (query.keyword != null) 'keyword': query.keyword!,
    'includeArchived': query.includeArchived,
    'unreadOnly': query.unreadOnly,
    'mentionMeOnly': query.mentionMeOnly,
    'pinnedOnly': query.pinnedOnly,
    if (query.mutedOnly != null) 'mutedOnly': query.mutedOnly!,
    'hasDraftOnly': query.hasDraftOnly,
    'hasMarkedMessages': query.hasMarkedMessages,
    if (query.conversationTypes.isNotEmpty)
      'conversationTypes': query.conversationTypes
          .map(conversationTypeWireValue)
          .toList(growable: false),
    if (query.cursor != null) 'cursor': query.cursor!,
    if (query.limit != null) 'limit': query.limit!,
  };
}

Map<String, Object?> messageSearchQueryToMap(MessageSearchQuery query) {
  return {
    if (query.keyword != null) 'keyword': query.keyword!,
    if (query.conversationId != null) 'conversationId': query.conversationId!,
    if (query.senderId != null) 'senderId': query.senderId!,
    if (query.fromTime != null) 'fromTime': query.fromTime!,
    if (query.toTime != null) 'toTime': query.toTime!,
    if (query.kinds.isNotEmpty)
      'kinds': query.kinds.map((k) => k.name).toList(growable: false),
    'limit': query.limit,
    'includeRecalled': query.includeRecalled,
  };
}

Map<String, Object?> listMessagesRequestToMap(ListMessagesRequest request) {
  return {
    'conversationId': request.conversationId,
    'beforeSeq': request.beforeSeq,
    'limit': request.limit,
  };
}

Map<String, Object?> bootstrapHomeTimelineRequestToMap(
  BootstrapHomeTimelineRequest request,
) {
  return {'conversationLimit': request.conversationLimit};
}

Map<String, Object?> openConversationTimelineRequestToMap(
  OpenConversationTimelineRequest request,
) {
  return {
    'conversationId': request.conversationId,
    'messageLimit': request.messageLimit,
  };
}

Map<String, Object?> openTimelineViewRequestToMap(
  OpenTimelineViewRequest request,
) {
  final anchor = request.anchor;
  return {
    'conversationId': request.conversationId,
    'messageLimit': request.messageLimit,
    if (anchor != null)
      'anchor': {
        if (anchor.messageId != null) 'messageId': anchor.messageId,
        if (anchor.seq != null) 'seq': anchor.seq,
      },
  };
}

Map<String, Object?> loadOlderTimelineViewRequestToMap(
  LoadOlderTimelineViewRequest request,
) {
  return {'viewId': request.viewId, 'messageLimit': request.messageLimit};
}

Map<String, Object?> loadNewerTimelineViewRequestToMap(
  LoadNewerTimelineViewRequest request,
) {
  return {'viewId': request.viewId, 'messageLimit': request.messageLimit};
}

Map<String, Object?> timelineViewRequestToMap(TimelineViewRequest request) {
  return {'viewId': request.viewId};
}

Map<String, Object?> prefetchGalleryRequestToMap(
  PrefetchGalleryRequest request,
) {
  return {'viewId': request.viewId, 'messageId': request.messageId};
}

Map<String, Object?> openConversationListViewRequestToMap(
  OpenConversationListViewRequest request,
) {
  return {'conversationLimit': request.conversationLimit};
}

Map<String, Object?> closeViewRequestToMap(CloseViewRequest request) {
  return {'viewId': request.viewId};
}

Map<String, Object?> conversationVersionToMap(ConversationVersion version) {
  return {'conversationId': version.conversationId, 'version': version.version};
}

Map<String, Object?> syncConversationSummariesRequestToMap(
  SyncConversationSummariesRequest request,
) {
  return {
    'knownVersions': request.knownVersions
        .map(conversationVersionToMap)
        .toList(growable: false),
  };
}

Map<String, Object?> updateConversationDraftRequestToMap(
  UpdateConversationDraftRequest request,
) {
  return {
    'conversationId': request.conversationId,
    if (request.draft != null) 'draft': request.draft!,
  };
}

Map<String, Object?> setAppStateRequestToMap(SetAppStateRequest request) {
  return {'appState': request.appState.name};
}

Map<String, Object?> setConnectTokenRefresherRequestToMap(
  SetConnectTokenRefresherRequest request,
) {
  return {'enabled': request.enabled};
}

Map<String, Object?> completeConnectTokenRefreshRequestToMap(
  CompleteConnectTokenRefreshRequest request,
) {
  return {
    'requestId': request.requestId,
    if (request.token != null) 'token': request.token!,
  };
}

Map<String, Object?> pluginHostProfileToMap(PluginHostProfile request) {
  return {
    'platform': request.platform,
    'kitVocabulary': request.kitVocabulary,
    if (request.nativeAllowlist != null)
      'nativeAllowlist': request.nativeAllowlist,
    if (request.sealedKinds != null) 'sealedKinds': request.sealedKinds,
    if (request.protectedViewer != null)
      'protectedViewer': request.protectedViewer,
    if (request.flowModalStack != null) 'flowModalStack': request.flowModalStack,
    if (request.bundleRuntime != null) 'bundleRuntime': request.bundleRuntime,
  };
}

PluginProtectedFile pluginProtectedFileFromJson(Map<String, Object?> json) {
  final bytes = json['bytes'];
  if (bytes is! List ||
      bytes.any((byte) => byte is! int || byte < 0 || byte > 255)) {
    throw ArgumentError('PluginProtectedFile.bytes must be an array of bytes');
  }
  return PluginProtectedFile(
    contentType: requiredStringField(json, 'contentType', 'PluginProtectedFile'),
    bytes: List<int>.from(bytes),
  );
}

Map<String, Object?> pluginCapabilityCompletionToMap(
  PluginCapabilityCompletion request,
) {
  return {
    'requestId': request.requestId,
    if (request.result != null) 'result': request.result,
  };
}

Map<String, Object?> setHeartbeatNatTimeoutRequestToMap(
  SetHeartbeatNatTimeoutRequest request,
) {
  return {
    if (request.natTimeoutSecs != null)
      'natTimeoutSecs': request.natTimeoutSecs!,
  };
}

/// Unset optional fields are left out; `capabilities` always goes as a list.
Map<String, Object?> pushTokenInputToMap(PushTokenInput request) {
  return {
    'provider': request.provider,
    'platform': request.platform,
    'token': request.token,
    if (request.appBundle != null) 'appBundle': request.appBundle!,
    if (request.environment != null) 'environment': request.environment!,
    if (request.locale != null) 'locale': request.locale!,
    if (request.timeZone != null) 'timeZone': request.timeZone!,
    if (request.appVersion != null) 'appVersion': request.appVersion!,
    if (request.capabilities != null)
      'capabilities': List<String>.of(request.capabilities!),
  };
}

/// `payload` goes as a JSON object of strings.
Map<String, Object?> handleRemoteMessageRequestToMap(
  HandleRemoteMessageRequest request,
) {
  return {
    'provider': request.provider,
    'payload': Map<String, String>.of(request.payload),
    if (request.budgetMs != null) 'budgetMs': request.budgetMs!,
  };
}

Map<String, Object?> resolveNotificationTapRequestToMap(
  ResolveNotificationTapRequest request,
) {
  return {'payload': Map<String, String>.of(request.payload)};
}

/// No conversation open: the key is left out.
Map<String, Object?> setNotificationFocusRequestToMap(
  SetNotificationFocusRequest request,
) {
  return {
    if (request.conversationId != null)
      'conversationId': request.conversationId!,
  };
}

Map<String, Object?> setBackgroundPresenterRequestToMap(
  SetBackgroundPresenterRequest request,
) {
  return {'attached': request.attached};
}

/// No directory: the key is left out (the engine stops writing the snapshot).
Map<String, Object?> setNotificationSnapshotDirectoryRequestToMap(
  SetNotificationSnapshotDirectoryRequest request,
) {
  return {if (request.directory != null) 'directory': request.directory!};
}

Map<String, Object?> setBadgeContributionRequestToMap(
  SetBadgeContributionRequest request,
) {
  return {'key': request.key, 'count': request.count};
}

Map<String, Object?> backgroundRefreshRequestToMap(
  BackgroundRefreshRequest request,
) {
  return {'budgetMs': request.budgetMs};
}

Map<String, Object?> wakeRequestToMap(WakeRequest request) {
  return {'budgetMs': request.budgetMs};
}

/// Unset facts are left out: the engine keeps their last reported value.
Map<String, Object?> reachFactsToMap(ReachFacts request) {
  return {
    if (request.residentSwitch != null)
      'residentSwitch': request.residentSwitch!,
    if (request.residentRunning != null)
      'residentRunning': request.residentRunning!,
    if (request.powerSaver != null) 'powerSaver': request.powerSaver!,
  };
}

/// Facts the platform could not read are left out: the engine leaves out their checks.
Map<String, Object?> reachDiagnosisRequestToMap(ReachDiagnosisRequest request) {
  return {
    if (request.notificationPermission != null)
      'notificationPermission': request.notificationPermission!,
    if (request.batteryExempt != null) 'batteryExempt': request.batteryExempt!,
    if (request.backgroundRestricted != null)
      'backgroundRestricted': request.backgroundRestricted!,
    if (request.autoStartSettings != null)
      'autoStartSettings': request.autoStartSettings!,
    if (request.standbyBucket != null) 'standbyBucket': request.standbyBucket!,
    if (request.lastExit != null) 'lastExit': request.lastExit!,
    if (request.lastExitAtMs != null) 'lastExitAtMs': request.lastExitAtMs!,
  };
}

Map<String, Object?> quietHoursToMap(QuietHours value) {
  return {
    'startMinute': value.startMinute,
    'endMinute': value.endMinute,
    'weekdays': value.weekdays,
    'allowMentions': value.allowMentions,
  };
}

/// Items the update leaves alone are left out.
Map<String, Object?> updateUserNotificationSettingsRequestToMap(
  UpdateUserNotificationSettingsRequest request,
) {
  return {
    if (request.quietHours != null)
      'quietHours': quietHoursToMap(request.quietHours!),
    'clearQuietHours': request.clearQuietHours,
    if (request.preview != null) 'preview': request.preview!.name,
    if (request.multiDevice != null) 'multiDevice': request.multiDevice!.name,
    if (request.foregroundAlerts != null) 'foregroundAlerts': request.foregroundAlerts,
    if (request.sound != null) 'sound': request.sound,
    if (request.vibration != null) 'vibration': request.vibration,
    'baseSettingsVersion': request.baseSettingsVersion,
  };
}

Map<String, Object?> coreEndpointsToMap(CoreEndpoints request) => {
  'baseUrl': request.baseUrl,
  'websocketUrl': request.websocketUrl,
  if (request.quicUrl != null) 'quicUrl': request.quicUrl,
  if (request.mediaBaseUrl != null) 'mediaBaseUrl': request.mediaBaseUrl,
  if (request.serviceBaseUrls.isNotEmpty) 'serviceBaseUrls': request.serviceBaseUrls,
};

EndpointUpdate endpointUpdateFromJson(Object? value) {
  final json = mapValue(value);
  return EndpointUpdate(
    changed: _requiredBoolField(json, 'changed', 'EndpointUpdate'),
    revision: requiredIntField(json, 'revision', 'EndpointUpdate'),
  );
}

Map<String, Object?> networkChangeRequestToMap(NetworkChangeRequest request) {
  return {
    if (request.available != null) 'available': request.available!,
    if (request.interface != null) 'interface': request.interface!.name,
    if (request.expensive != null) 'expensive': request.expensive!,
    if (request.metered != null) 'metered': request.metered!,
    if (request.reason != null) 'reason': request.reason!,
    if (request.fingerprintHint != null)
      'fingerprintHint': request.fingerprintHint!,
  };
}

ConnectionPhase connectionPhaseFromValue(Object? value) {
  for (final phase in ConnectionPhase.values) {
    if (phase.name == value) {
      return phase;
    }
  }
  throw FormatException(
    'invalid connection phase: ${value ?? '<empty>'}',
    value,
  );
}

ConnectionQuality connectionQualityFromValue(Object? value) {
  for (final quality in ConnectionQuality.values) {
    if (quality.name == value) {
      return quality;
    }
  }
  throw FormatException(
    'invalid connection quality: ${value ?? '<empty>'}',
    value,
  );
}

/// `connection://status` 的载荷与 `connection.getStatus` 的返回值：每个字段都出现，无值为 null。
ConnectionStatus connectionStatusFromJson(Object? value) {
  const context = 'ConnectionStatus';
  final json = mapValue(value);
  final quality = json['quality'];
  return ConnectionStatus(
    phase: connectionPhaseFromValue(json['phase']),
    quality: quality == null ? null : connectionQualityFromValue(quality),
    protocol: _optionalStringField(json, 'protocol', context),
    endpointRevision: _optionalUnsignedField(json, 'endpointRevision', context),
    rttMs: _optionalUnsignedField(json, 'rttMs', context),
    attempt: requiredIntField(json, 'attempt', context),
    nextRetryAt: _optionalSignedField(json, 'nextRetryAt', context),
    reason: _optionalStringField(json, 'reason', context),
    developmentMode: _requiredBoolField(json, 'developmentMode', context),
  );
}

/// `connection.sync_state_changed` 只是粗粒度提示，没有监听器：宽松解码，不因载荷形状抛异常。
ConnectionSyncStateEvent connectionSyncStateEventFromJson(Object? value) {
  final state = mapValue(value)['state'];
  return ConnectionSyncStateEvent(state: state is String ? state : '');
}

bool _requiredBoolField(
  Map<String, Object?> json,
  String key,
  String context,
) {
  final value = json[key];
  if (value is bool) return value;
  throw ArgumentError.value(
    json,
    context,
    value == null
        ? '$context.$key is required'
        : '$context.$key must be a boolean',
  );
}

Map<String, Object?> _requiredMapField(
  Map<String, Object?> json,
  String key,
  String context,
) {
  final value = json[key];
  if (value is Map) return mapValue(value);
  throw ArgumentError.value(
    json,
    context,
    value == null
        ? '$context.$key is required'
        : '$context.$key must be an object',
  );
}

String? _optionalStringField(
  Map<String, Object?> json,
  String key,
  String context,
) {
  final value = json[key];
  if (value == null || value is String) return value as String?;
  throw ArgumentError.value(json, context, '$context.$key must be a string');
}

int? _optionalUnsignedField(
  Map<String, Object?> json,
  String key,
  String context,
) {
  if (json[key] == null) return null;
  return requiredIntField(json, key, context);
}

int _requiredSignedField(
  Map<String, Object?> json,
  String key,
  String context,
) {
  final value = json[key];
  if (value is num && value.isFinite && value.truncateToDouble() == value) {
    return value.toInt();
  }
  throw ArgumentError.value(
    json,
    context,
    value == null
        ? '$context.$key is required'
        : '$context.$key must be an integer',
  );
}

int? _optionalSignedField(
  Map<String, Object?> json,
  String key,
  String context,
) {
  if (json[key] == null) return null;
  return _requiredSignedField(json, key, context);
}

ServerClockResponse serverClockResponseFromJson(Object? value) {
  final json = mapValue(value);
  final offset = json['offsetMs'];
  return ServerClockResponse(
    offsetMs: offset is num && offset.isFinite && offset.truncateToDouble() == offset
        ? offset.toInt()
        : 0,
    estimated: json['estimated'] is bool ? json['estimated'] as bool : false,
  );
}

RemoteMessageOutcome remoteMessageOutcomeFromJson(Object? value) {
  const context = 'RemoteMessageOutcome';
  final json = mapValue(value);
  final clearCollapseIds = json['clearCollapseIds'];
  final presentation = json['presentation'];
  return RemoteMessageOutcome(
    action: requiredStringField(json, 'action', context),
    badge: _optionalUnsignedField(json, 'badge', context),
    clearCollapseIds: clearCollapseIds == null
        ? const []
        : stringList(clearCollapseIds),
    presentation: presentation == null
        ? null
        : notificationPresentationFromJson(
            _requiredMapField(json, 'presentation', context),
          ),
    reason: _optionalStringField(json, 'reason', context),
  );
}

NotificationPresentation notificationPresentationFromJson(Object? value) {
  const context = 'NotificationPresentation';
  final json = mapValue(value);
  return NotificationPresentation(
    body: requiredStringField(json, 'body', context),
    channel: requiredStringField(json, 'channel', context),
    collapseId: requiredStringField(json, 'collapseId', context),
    conversationId: requiredStringField(json, 'conversationId', context),
    count: requiredIntField(json, 'count', context),
    messageId: requiredStringField(json, 'messageId', context),
    seq: requiredIntField(json, 'seq', context),
    sound: _requiredBoolField(json, 'sound', context),
    vibrate: _requiredBoolField(json, 'vibrate', context),
    surface: requiredStringField(json, 'surface', context),
    threadId: requiredStringField(json, 'threadId', context),
    title: requiredStringField(json, 'title', context),
    route: _optionalStringField(json, 'route', context),
  );
}

UserNotificationSettings userNotificationSettingsFromJson(Object? value) {
  const context = 'UserNotificationSettings';
  final json = mapValue(value);
  final quietHours = json['quietHours'];
  return UserNotificationSettings(
    foregroundAlerts: _requiredBoolField(json, 'foregroundAlerts', context),
    sound: _requiredBoolField(json, 'sound', context),
    vibration: _requiredBoolField(json, 'vibration', context),
    multiDevice: _wireEnum(
      MultiDeviceAlertPolicy.values,
      requiredStringField(json, 'multiDevice', context),
      context,
      'multiDevice',
    ),
    preview: _wireEnum(
      NotificationPreview.values,
      requiredStringField(json, 'preview', context),
      context,
      'preview',
    ),
    quietHours: quietHours == null
        ? null
        : quietHoursFromJson(_requiredMapField(json, 'quietHours', context)),
    settingsVersion: requiredIntField(json, 'settingsVersion', context),
  );
}

QuietHours quietHoursFromJson(Object? value) {
  const context = 'QuietHours';
  final json = mapValue(value);
  return QuietHours(
    allowMentions: _requiredBoolField(json, 'allowMentions', context),
    endMinute: requiredIntField(json, 'endMinute', context),
    startMinute: requiredIntField(json, 'startMinute', context),
    weekdays: requiredIntField(json, 'weekdays', context),
  );
}

/// The enum value whose name is the wire string; an unknown string is a decode error.
T _wireEnum<T extends Enum>(
  List<T> values,
  String wire,
  String context,
  String key,
) {
  for (final value in values) {
    if (value.name == wire) return value;
  }
  throw ArgumentError.value(wire, context, '$context.$key has an unknown value');
}

BackgroundRefreshResult backgroundRefreshResultFromJson(Object? value) {
  const context = 'BackgroundRefreshResult';
  final json = mapValue(value);
  return BackgroundRefreshResult(
    completed: _requiredBoolField(json, 'completed', context),
  );
}

WakeResult wakeResultFromJson(Object? value) {
  const context = 'WakeResult';
  final json = mapValue(value);
  return WakeResult(
    online: _requiredBoolField(json, 'online', context),
    nextWakeInMs: _optionalUnsignedField(json, 'nextWakeInMs', context),
  );
}

/// A level this SDK does not know reads as foreground.
ReachPlan reachPlanFromJson(Object? value) {
  const context = 'ReachPlan';
  final json = mapValue(value);
  return ReachPlan(
    level: ReachLevel.values.firstWhere(
      (level) => level.name == json['level'],
      orElse: () => ReachLevel.foreground,
    ),
    backgroundLink: _requiredBoolField(json, 'backgroundLink', context),
    periodicCatchUp: _requiredBoolField(json, 'periodicCatchUp', context),
  );
}

/// Checks stay strings so a new id reaches old kits; a level this SDK does not know reads as
/// foreground.
ReachDiagnosis reachDiagnosisFromJson(Object? value) {
  const context = 'ReachDiagnosis';
  final json = mapValue(value);
  return ReachDiagnosis(
    status: requiredStringField(json, 'status', context),
    level: ReachLevel.values.firstWhere(
      (level) => level.name == json['level'],
      orElse: () => ReachLevel.foreground,
    ),
    checks: requiredWireListOfMaps(json['checks'], 'checks', context)
        .map(mapValue)
        .map(
          (check) => ReachCheck(
            id: requiredStringField(check, 'id', 'ReachCheck'),
            status: requiredStringField(check, 'status', 'ReachCheck'),
            value: _optionalStringField(check, 'value', 'ReachCheck'),
            action: _optionalStringField(check, 'action', 'ReachCheck'),
          ),
        )
        .toList(growable: false),
    lastAlertAtMs: _optionalUnsignedField(json, 'lastAlertAtMs', context),
    lastRemotePushAtMs: _optionalUnsignedField(
      json,
      'lastRemotePushAtMs',
      context,
    ),
    catchUpAlerts: requiredIntField(json, 'catchUpAlerts', context),
    report: requiredStringField(json, 'report', context),
  );
}

NotificationTapResult notificationTapResultFromJson(Object? value) {
  const context = 'NotificationTapResult';
  final json = mapValue(value);
  return NotificationTapResult(
    conversationId: _optionalStringField(json, 'conversationId', context),
    messageId: _optionalStringField(json, 'messageId', context),
    seq: _optionalUnsignedField(json, 'seq', context),
    route: _optionalStringField(json, 'route', context),
  );
}

HeartbeatEffectiveIntervalResponse heartbeatEffectiveIntervalResponseFromJson(
  Object? value,
) {
  final json = mapValue(value);
  return HeartbeatEffectiveIntervalResponse(
    connected: json['connected'] is bool ? json['connected'] as bool : false,
    intervalMs: json['intervalMs'] == null
        ? null
        : intValue(json['intervalMs']),
    intervalSecs: json['intervalSecs'] == null
        ? null
        : intValue(json['intervalSecs']),
  );
}

RuntimeHealthResponse runtimeHealthResponseFromJson(Object? value) {
  final json = mapValue(value);
  return RuntimeHealthResponse(
    metricsEnabled: json['metricsEnabled'] is bool
        ? json['metricsEnabled'] as bool
        : false,
    state: '${json['state'] ?? ''}',
    stateCode: intValue(json['stateCode']),
    sessionGeneration: intValue(json['sessionGeneration']),
    rawSubscriberDroppedTotal: intValue(json['rawSubscriberDroppedTotal']),
    metricsJson: '${json['metricsJson'] ?? ''}',
  );
}

Map<String, Object?> sendMessageRequestToMap(SendMessageRequest request) {
  return {'message': messageToWireMap(request.message), if(request.expectedUserId != null) 'expectedUserId':request.expectedUserId};
}

Map<String, Object?> messageToWireMap(Message message) {
  return {
    'serverId': message.serverId,
    'clientMsgId': message.clientMsgId,
    'conversationId': message.conversationId,
    'conversationType': message.conversationType,
    'channelId': message.channelId,
    'senderId': message.senderId,
    'source': message.source,
    'conversationSeq': message.conversationSeq,
    'createdAt': message.createdAt,
    'clientCreatedAt': message.clientCreatedAt,
    'messageType': message.messageType,
    if (message.content != null)
      'content': messageContentToWireMap(message.content!),
    'senderName': message.senderName,
    'senderAvatar': message.senderAvatar,
    'senderDisplayName': message.senderDisplayName,
    if (message.replyTo != null) 'replyTo': message.replyTo!,
    if (message.quotePreview != null) 'quotePreview': message.quotePreview!,
    if (message.threadId != null) 'threadId': message.threadId!,
    'status': message.status,
    'isRead': message.isRead,
    'isRecalled': message.isRecalled,
    'isEdited': message.isEdited,
    if (message.retentionPolicy != null) 'retentionPolicy': message.retentionPolicy,
    'mentionUsers': message.mentionUsers,
    'mentionAll': message.mentionAll,
    'attributes': message.attributes,
    'extensions': message.extensions,
    'reactions': message.reactions.map(reactionToMap).toList(growable: false),
    'textPreview': message.textPreview,
    'version': message.version,
    'updatedAt': message.updatedAt,
    if (message.localState != null)
      'localState': localStateToMap(message.localState!),
    'timelineKey': message.timelineKey,
    'timelineSortTs': message.timelineSortTs,
  };
}

Map<String, Object?> messageContentToWireMap(MessageContent content) {
  final out = <String, Object?>{
    'contentType': messageContentTypeWireValue(content.contentType),
    ...content.data,
  };
  if (content.contentType == MessageContentType.text &&
      out['mentions'] == null) {
    out['mentions'] = const <Object?>[];
  }
  return out;
}

// RUST-OWNED WIRE BOUNDARY: BEGIN
/// The FFI wire contract is canonical camelCase SDK JSON.
Object? wireEncodeRequest(Object? value) {
  return value;
}

/// The FFI wire contract is canonical camelCase SDK JSON.
Object? wireDecodeResponse(Object? value) {
  return value;
}
// RUST-OWNED WIRE BOUNDARY: END
