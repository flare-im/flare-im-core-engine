// Flutter runtime adapter over generated contracts.

import 'dart:developer' as developer;

import '../api/api.dart';
import '../callback/callback.dart';
import '../contract/bridge_contract.dart';
import '../contract/contract.dart';
import '../model/model.dart';
import '../../bridge/default_events_api.dart';
import '../../flare_core_sdk.dart';
import '../../lifecycle/platform_lifecycle.dart';
import 'module/default_message_builder_api.dart';
import 'codec/wire_codec.dart';
import 'codec/core_responses.dart';

part 'module/default_media_api.dart';

/// Default high-level Flutter client implementation.
final class DefaultFlareImClient implements FlareImClient {
  DefaultFlareImClient(this._bridge)
    : events = DefaultEventsApi(_bridge),
      connection = _DefaultConnectionApi(_bridge),
      lifecycle = _DefaultLifecycleApi(_bridge),
      messageBuilder = DefaultMessageBuilderApi(_bridge),
      conversations = _DefaultConversationsApi(_bridge),
      messages = _DefaultMessagesApi(_bridge),
      sync = _DefaultSyncApi(_bridge),
      user = _DefaultUserApi(_bridge),
      presence = _DefaultPresenceApi(_bridge),
      media = _DefaultMediaApi(_bridge),
      capabilities = _DefaultCapabilitiesApi(_bridge),
      views = _DefaultViewsApi(_bridge),
      diagnostics = _DefaultDiagnosticsApi(_bridge),
      notification = _DefaultNotificationApi(_bridge);

  final NativeBridge _bridge;

  /// The bridge this client calls the core through; extension packages call their
  /// operations through the same bridge and handle.
  NativeBridge get bridge => _bridge;
  PlatformLifecycleSource? _platform;
  PlatformLifecycle? _platformLifecycle;

  @override
  final DefaultEventsApi events;
  @override
  final ConnectionApi connection;
  @override
  @override
  @override
  final LifecycleApi lifecycle;
  @override
  final MessageBuilderApi messageBuilder;
  @override
  final ConversationsApi conversations;
  @override
  final MessagesApi messages;
  @override
  final SyncApi sync;
  @override
  final UserApi user;
  @override
  final PresenceApi presence;
  @override
  final MediaApi media;
  @override
  final CapabilitiesApi capabilities;
  @override
  final ViewsApi views;
  @override
  final DiagnosticsApi diagnostics;
  @override
  final NotificationApi notification;

  @override
  Future<CreateClientResponse> create(Map<String, Object?> request) async {
    return createClientResponseFromJson(await _bridge.invoke<Object?>(
      NativeCallMap.sdkCreate,
      request,
    ));
  }

  /// Initializes the core with [request].
  ///
  /// With a [platform] source (the Flutter plugin's, given by its factory; a
  /// later `init` without one reuses it) the `app` keys the host left out are
  /// filled from the platform, and once the core accepts the configuration a
  /// [PlatformLifecycle] reports the device network and foreground state to
  /// it. [installPlatformLifecycle] `false` keeps that off (tests only). A
  /// second `init` replaces the installed lifecycle; a failed one installs
  /// none.
  @override
  Future<void> init(
    Map<String, Object?> request, {
    bool installPlatformLifecycle = true,
    PlatformLifecycleSource? platform,
  }) async {
    events.emitLifecycle(
      const LifecycleEvent(
        name: LifecycleEventName.initializing,
        operation: 'sdk.init',
      ),
    );
    try {
      if (platform != null) _platform = platform;
      final source = _platform;
      final config = platformInitConfig(
        request,
        source == null ? null : await source.appInfo(),
      );
      await _bridge.invoke<void>(NativeCallMap.sdkInit, config);
      await _uninstallPlatformLifecycle();
      if (installPlatformLifecycle && source != null) {
        _platformLifecycle = PlatformLifecycle(
          source: source,
          notifyNetworkChange: connection.notifyNetworkChange,
          setAppState: lifecycle.setAppState,
          onError: _platformLifecycleFailed,
        )..install();
      }
      events.emitLifecycle(
        const LifecycleEvent(
          name: LifecycleEventName.initialized,
          operation: 'sdk.init',
        ),
      );
    } catch (error) {
      events.emitLifecycle(
        LifecycleEvent(
          name: LifecycleEventName.initFailed,
          operation: 'sdk.init',
          error: sdkErrorFromException(error, 'sdk.init'),
        ),
      );
      rethrow;
    }
  }

  @override
  Future<void> uninit() async {
    await _uninstallPlatformLifecycle();
    await _bridge.invoke<void>(NativeCallMap.sdkUninit);
  }

  Future<void> _uninstallPlatformLifecycle() async {
    final installed = _platformLifecycle;
    _platformLifecycle = null;
    await installed?.dispose();
  }

  /// Reports are best effort; a rejected one is logged, never thrown.
  static void _platformLifecycleFailed(Object error, StackTrace stackTrace) {
    developer.log(
      'platform lifecycle report failed',
      name: 'flare_core',
      error: error,
      stackTrace: stackTrace,
    );
  }

  @override
  Future<void> login(Map<String, Object?> request) async {
    try {
      await _bridge.invoke<void>(NativeCallMap.sdkLogin, request);
      events.emitLifecycle(
        LifecycleEvent(
          name: LifecycleEventName.loginSucceeded,
          operation: 'sdk.login',
          userId: request['userId']?.toString(),
        ),
      );
    } catch (error) {
      events.emitLifecycle(
        LifecycleEvent(
          name: LifecycleEventName.loginFailed,
          operation: 'sdk.login',
          userId: request['userId']?.toString(),
          error: sdkErrorFromException(error, 'sdk.login'),
        ),
      );
      rethrow;
    }
  }

  @override
  Future<void> prepare(Map<String, Object?> request) {
    return _bridge.invoke<void>(NativeCallMap.sdkPrepare, request);
  }

  @override
  Future<void> connect(Map<String, Object?> request) {
    return _bridge.invoke<void>(NativeCallMap.sdkConnect, request);
  }

  @override
  Future<void> updateAccessToken(Map<String, Object?> request) {
    return _bridge.invoke<void>(NativeCallMap.sdkUpdateAccessToken, request);
  }

  @override
  Future<void> setConnectTokenRefresher(
    ConnectTokenRefresher? refresher,
  ) async {
    if (_bridge case final ConnectTokenRefresherBridge hook) {
      await hook.setConnectTokenRefresher(refresher);
      return;
    }
    throw const FlareSdkException(
      code: SdkErrorCodes.capabilityUnavailable,
      message: 'This bridge cannot call back for a connect token.',
      operation: SdkOperations.sdkSetConnectTokenRefresher,
    );
  }

  @override
  Future<void> setHeartbeatNatTimeout(SetHeartbeatNatTimeoutRequest request) {
    return _bridge.invoke<void>(
      NativeCallMap.sdkSetHeartbeatNatTimeout,
      setHeartbeatNatTimeoutRequestToMap(request),
    );
  }

  @override
  Future<HeartbeatEffectiveIntervalResponse>
  heartbeatEffectiveInterval() async {
    final raw = await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.sdkHeartbeatEffectiveInterval,
    );
    return heartbeatEffectiveIntervalResponseFromJson(raw);
  }

  @override
  Future<PushLifecycleStatus> updatePushToken(PushTokenInput request) async {
    final raw = mapValue(
      await _bridge.invoke<Object?>(
        NativeCallMap.sdkUpdatePushToken,
        pushTokenInputToMap(request),
      ),
    );
    return PushLifecycleStatus(
      configuredProviders: intValue(raw['configuredProviders']),
      pendingRevocations: intValue(raw['pendingRevocations']),
      registeredProviders: intValue(raw['registeredProviders']),
      state: raw['state'] as String,
      lastError: raw['lastError'] as String?,
    );
  }

  @override
  Future<PushLifecycleStatus> clearPushToken(
    ClearPushTokenRequest request,
  ) async {
    final raw = mapValue(
      await _bridge.invoke<Object?>(NativeCallMap.sdkClearPushToken, {
        'provider': request.provider,
      }),
    );
    return PushLifecycleStatus(
      configuredProviders: intValue(raw['configuredProviders']),
      pendingRevocations: intValue(raw['pendingRevocations']),
      registeredProviders: intValue(raw['registeredProviders']),
      state: raw['state'] as String,
      lastError: raw['lastError'] as String?,
    );
  }

  @override
  Future<PushLifecycleStatus> setPushPermission(
    SetPushPermissionRequest request,
  ) async {
    final raw = mapValue(
      await _bridge.invoke<Object?>(NativeCallMap.sdkSetPushPermission, {
        'allowed': request.allowed,
      }),
    );
    return PushLifecycleStatus(
      configuredProviders: intValue(raw['configuredProviders']),
      pendingRevocations: intValue(raw['pendingRevocations']),
      registeredProviders: intValue(raw['registeredProviders']),
      state: raw['state'] as String,
      lastError: raw['lastError'] as String?,
    );
  }

  @override
  Future<PushLifecycleStatus> reconcilePush() async {
    final raw = mapValue(
      await _bridge.invoke<Object?>(NativeCallMap.sdkReconcilePush),
    );
    return PushLifecycleStatus(
      configuredProviders: intValue(raw['configuredProviders']),
      pendingRevocations: intValue(raw['pendingRevocations']),
      registeredProviders: intValue(raw['registeredProviders']),
      state: raw['state'] as String,
      lastError: raw['lastError'] as String?,
    );
  }

  @override
  Future<PushLifecycleStatus> pushStatus() async {
    final raw = mapValue(
      await _bridge.invoke<Object?>(NativeCallMap.sdkPushStatus),
    );
    return PushLifecycleStatus(
      configuredProviders: intValue(raw['configuredProviders']),
      pendingRevocations: intValue(raw['pendingRevocations']),
      registeredProviders: intValue(raw['registeredProviders']),
      state: raw['state'] as String,
      lastError: raw['lastError'] as String?,
    );
  }

  @override
  Future<RemoteMessageOutcome> handleRemoteMessage(
    HandleRemoteMessageRequest request,
  ) async {
    return remoteMessageOutcomeFromJson(
      await _bridge.invoke<Object?>(
        NativeCallMap.sdkHandleRemoteMessage,
        handleRemoteMessageRequestToMap(request),
      ),
    );
  }

  @override
  Future<NotificationTapResult> resolveNotificationTap(
    ResolveNotificationTapRequest request,
  ) async {
    return notificationTapResultFromJson(
      await _bridge.invoke<Object?>(
        NativeCallMap.sdkResolveNotificationTap,
        resolveNotificationTapRequestToMap(request),
      ),
    );
  }

  @override
  Future<void> logout() async {
    await _bridge.invoke<void>(NativeCallMap.sdkLogout);
    events.emitLifecycle(
      const LifecycleEvent(
        name: LifecycleEventName.loggedOut,
        operation: 'sdk.logout',
      ),
    );
  }

  @override
  Future<void> dispose() async {
    await _uninstallPlatformLifecycle();
    await events.unsubscribeAll();
    await _bridge.invoke<void>(NativeCallMap.sdkDispose);
    events.emitLifecycle(
      const LifecycleEvent(
        name: LifecycleEventName.disposed,
        operation: 'sdk.dispose',
      ),
    );
  }

  @override
  Future<void> hardReset() async {
    await _uninstallPlatformLifecycle();
    await _bridge.invoke<void>(NativeCallMap.sdkHardReset);
  }

  @override
  Future<CurrentUserIdResponse> currentUserId() async {
    return currentUserIdResponseFromJson(await _bridge.invoke<Map<String, Object?>>(NativeCallMap.sdkCurrentUserId));
  }

  @override
  Future<bool> isConnected() =>
      _bridge.invoke<bool>(NativeCallMap.sdkIsConnected);

  @override
  Future<bool> sessionActive() =>
      _bridge.invoke<bool>(NativeCallMap.sdkSessionActive);
}

final class _DefaultConnectionApi implements ConnectionApi {
  const _DefaultConnectionApi(this._bridge);

  final NativeBridge _bridge;

  @override
  Future<ConnectionStatus> getStatus() async {
    final raw = await _bridge.invoke<Object?>(
      NativeCallMap.connectionGetStatus,
    );
    return connectionStatusFromJson(raw);
  }

  @override
  Future<void> reconnectNow() =>
      _bridge.invoke<void>(NativeCallMap.connectionReconnectNow);

  @override
  Future<EndpointUpdate> replaceEndpoints(CoreEndpoints request) async {
    final result = await _bridge.invoke<Object?>(
      NativeCallMap.connectionReplaceEndpoints,
      coreEndpointsToMap(request),
    );
    return endpointUpdateFromJson(result);
  }

  @override
  Future<void> setProtocolMode(SetProtocolModeRequest request) => _bridge
      .invoke<void>(NativeCallMap.connectionSetProtocolMode, {'mode': request.mode});

  @override
  Future<void> disconnect() =>
      _bridge.invoke<void>(NativeCallMap.connectionDisconnect);

  @override
  Future<ServerClockResponse> getServerClock() async {
    final raw = await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.connectionServerClock,
    );
    return serverClockResponseFromJson(raw);
  }

  @override
  Future<void> notifyNetworkChange(NetworkChangeRequest request) {
    return _bridge.invoke<void>(
      NativeCallMap.connectionNotifyNetworkChange,
      networkChangeRequestToMap(request),
    );
  }
}

final class _DefaultNotificationApi implements NotificationApi {
  const _DefaultNotificationApi(this._bridge);

  final NativeBridge _bridge;

  @override
  Future<void> setFocus(SetNotificationFocusRequest request) {
    return _bridge.invoke<void>(
      NativeCallMap.notificationSetFocus,
      setNotificationFocusRequestToMap(request),
    );
  }

  @override
  Future<NotificationSettingsRead> getSettings() async {
    return notificationSettingsReadFromJson(
      await _bridge.invoke<Object?>(NativeCallMap.notificationGetSettings),
    );
  }

  @override
  Future<UserNotificationSettings> updateSettings(
    UpdateUserNotificationSettingsRequest request,
  ) async {
    return userNotificationSettingsFromJson(
      await _bridge.invoke<Object?>(
        NativeCallMap.notificationUpdateSettings,
        updateUserNotificationSettingsRequestToMap(request),
      ),
    );
  }

  @override
  Future<NotificationAlertPreferencesRead> getAlertPreferences() async {
    return notificationAlertPreferencesReadFromJson(
      await _bridge.invoke<Object?>(NativeCallMap.notificationAlertPreferences),
    );
  }

  @override
  Future<NotificationAlertSaveResult> changeAlertPreferences(
    NotificationAlertPreferences request,
  ) async {
    return notificationAlertSaveResultFromJson(
      await _bridge.invoke<Object?>(
        NativeCallMap.notificationChangeAlertPreferences,
        notificationAlertPreferencesToMap(request),
      ),
    );
  }

  @override
  Future<void> setBackgroundPresenter(SetBackgroundPresenterRequest request) {
    return _bridge.invoke<void>(
      NativeCallMap.notificationSetBackgroundPresenter,
      setBackgroundPresenterRequestToMap(request),
    );
  }

  @override
  Future<void> setSnapshotDirectory(
    SetNotificationSnapshotDirectoryRequest request,
  ) {
    return _bridge.invoke<void>(
      NativeCallMap.notificationSetSnapshotDirectory,
      setNotificationSnapshotDirectoryRequestToMap(request),
    );
  }

  @override
  Future<BackgroundRefreshResult> backgroundRefresh(
    BackgroundRefreshRequest request,
  ) async {
    return backgroundRefreshResultFromJson(
      await _bridge.invoke<Object?>(
        NativeCallMap.notificationBackgroundRefresh,
        backgroundRefreshRequestToMap(request),
      ),
    );
  }
}

final class _DefaultLifecycleApi implements LifecycleApi {
  const _DefaultLifecycleApi(this._bridge);

  final NativeBridge _bridge;

  @override
  Future<void> setAppState(SetAppStateRequest request) {
    return _bridge.invoke<void>(
      NativeCallMap.lifecycleSetAppState,
      setAppStateRequestToMap(request),
    );
  }
}

final class _DefaultConversationsApi implements ConversationsApi {
  const _DefaultConversationsApi(this._bridge);

  final NativeBridge _bridge;

  Future<ListConversationsResponse> _listConversations(
    NativeCallDescriptor descriptor, [
    Map<String, Object?>? request,
  ]) async {
    final raw = await _bridge.invoke<Map<String, Object?>>(descriptor, request);
    return listConversationsResponseFromJson(raw);
  }

  @override
  Future<ListConversationsResponse> listConversations() {
    return _listConversations(NativeCallMap.conversationList);
  }

  @override
  Future<ListConversationsResponse> listConversationsByQuery(
    ConversationListQuery request,
  ) {
    return _listConversations(
      NativeCallMap.conversationListByQuery,
      conversationListQueryToMap(request),
    );
  }

  @override
  Future<ListConversationsResponse> listConversationsIncludingArchived() {
    return _listConversations(NativeCallMap.conversationListIncludingArchived);
  }

  @override
  Future<ConversationMemberResponse> getConversationMember(
    ConversationMemberRequest request,
  ) async {
    final response = await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.conversationMember,
      {
        'conversationId': request.conversationId,
        'user': {'userId': request.user.userId},
      },
    );
    final member = response['member'];
    return ConversationMemberResponse(
      member: member == null ? null : conversationParticipantFromJson(member),
      freshness: timelineFreshnessFromJson(response['freshness']),
    );
  }

  @override
  Future<ConversationLookupResponse> getConversation(Map<String, Object?> request) async {
    final raw = await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.conversationGet,
      request,
    );
    return conversationLookupResponseFromJson(raw);
  }

  @override
  Future<Conversation> getOrCreateConversation(Map<String, Object?> request) async {
    final raw = await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.conversationGetOrCreate,
      request,
    );
    return conversationFromJson(raw);
  }

  @override
  Future<Conversation> getOrCreateGroupConversationByUserIds(
    Map<String, Object?> request,
  ) async {
    final raw = await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.conversationGetOrCreateGroupByUserIds,
      request,
    );
    return conversationFromJson(raw);
  }

  @override
  Future<ListConversationsResponse> getMultipleConversations(
    Map<String, Object?> request,
  ) async {
    final raw = await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.conversationGetMultiple,
      request,
    );
    return listConversationsResponseFromJson(raw);
  }

  @override
  Future<ListConversationsResponse> listConversationsPaginated(
    Map<String, Object?> request,
  ) async {
    final raw = await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.conversationListPaginated,
      request,
    );
    return listConversationsResponseFromJson(raw);
  }

  @override
  Future<ListConversationsResponse> listRawConversations() {
    return _listConversations(NativeCallMap.conversationListRaw);
  }

  @override
  Future<ConversationTotalUnreadResponse> getTotalUnread() async {
    final raw = await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.conversationTotalUnread,
    );
    return ConversationTotalUnreadResponse(
      totalUnread: intValue(raw['totalUnread']),
      freshness: timelineFreshnessFromJson(raw['freshness']),
    );
  }

  @override
  Future<HomeTimelineSnapshot> bootstrapHomeTimeline(
    BootstrapHomeTimelineRequest request,
  ) async {
    final raw = await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.conversationBootstrapHome,
      bootstrapHomeTimelineRequestToMap(request),
    );
    return homeTimelineSnapshotFromJson(raw);
  }

  @override
  Future<ConversationTimelineSnapshot> openConversationTimeline(
    OpenConversationTimelineRequest request,
  ) async {
    final raw = await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.conversationOpenTimeline,
      openConversationTimelineRequestToMap(request),
    );
    return conversationTimelineSnapshotFromJson(raw);
  }

  @override
  Future<void> markConversationRead(Map<String, Object?> request) {
    return _bridge.invoke<void>(NativeCallMap.conversationMarkRead, request);
  }

  @override
  Future<void> setConversationPinned(Map<String, Object?> request) {
    return _bridge.invoke<void>(NativeCallMap.conversationSetPinned, request);
  }

  @override
  Future<void> setConversationMuted(Map<String, Object?> request) {
    return _bridge.invoke<void>(NativeCallMap.conversationSetMuted, request);
  }

  @override
  Future<void> setConversationNotifyAll(Map<String, Object?> request) {
    return _bridge.invoke<void>(NativeCallMap.conversationSetNotifyAll, request);
  }

  @override
  Future<void> setConversationArchived(Map<String, Object?> request) {
    return _bridge.invoke<void>(NativeCallMap.conversationSetArchived, request);
  }

  @override
  Future<void> markConversationUnread(Map<String, Object?> request) {
    return _bridge.invoke<void>(NativeCallMap.conversationMarkUnread, request);
  }

  @override
  Future<void> deleteConversation(Map<String, Object?> request) {
    return _bridge.invoke<void>(NativeCallMap.conversationDelete, request);
  }

  @override
  Future<void> updateConversationDraft(UpdateConversationDraftRequest request) {
    return _bridge.invoke<void>(
      NativeCallMap.conversationUpdateDraft,
      updateConversationDraftRequestToMap(request),
    );
  }

  @override
  Future<void> clearLocalChatHistory(Map<String, Object?> request) {
    return _bridge.invoke<void>(
      NativeCallMap.conversationClearLocalChatHistory,
      request,
    );
  }

  @override
  Future<void> clearChatHistoryForSelf(Map<String, Object?> request) {
    return _bridge.invoke<void>(
      NativeCallMap.conversationClearChatHistoryForSelf,
      request,
    );
  }
}

final class _DefaultMessagesApi implements MessagesApi {
  _DefaultMessagesApi(this._bridge);

  final NativeBridge _bridge;

  Future<Map<String, Object?>> _dispatchMap(
    NativeCallDescriptor descriptor,
    Map<String, Object?> request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(descriptor, request);
  }

  Future<void> _dispatchUnit(
    NativeCallDescriptor descriptor,
    Map<String, Object?> request,
  ) {
    return _bridge.invoke<void>(descriptor, request);
  }

  @override
  Future<Message> createTextMessage(CreateTextMessageRequest request) async {
    final raw = await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.messageCreateText,
      {
        'conversationId': request.conversationId,
        'text': request.text,
        if (request.mentionUsers != null) 'mentionUsers': request.mentionUsers,
        if (request.mentionAll != null) 'mentionAll': request.mentionAll,
      },
    );
    return messageFromJson(raw);
  }

  @override
  Future<Map<String, Object?>> dispatchMessage(Map<String, Object?> request) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.messageDispatch,
      request,
    );
  }

  @override
  Future<SendMessageResponse> sendMessageNoOss(
    SendMessageRequest request,
  ) async {
    final raw = await _dispatchMap(
      NativeCallMap.messageSendNoOss,
      sendMessageRequestToMap(request),
    );
    return sendAckFromJson(raw);
  }

  @override
  Future<SendMessageResponse> sendMessage(
    SendMessageRequest request, [
    MessageSendCallback? callback,
  ]) async {
    final wireRequest = sendMessageRequestToMap(request);
    try {
      final result = await _bridge.invoke<Map<String, Object?>>(
        NativeCallMap.messageSend,
        wireRequest,
      );
      final ack = sendAckFromJson(result);
      callback?.onSuccess(MessageSendAckEvent(ack: ack));
      return ack;
    } catch (error) {
      callback?.onFailure(
        MessageSendFailedEvent(
          clientMsgId: request.message.clientMsgId,
          reason: error.toString(),
          error: sdkErrorFromException(error, 'message.send'),
        ),
      );
      rethrow;
    }
  }

  @override
  Future<ListMessagesResponse> listMessages(ListMessagesRequest request) async {
    final raw = await _bridge
        .invoke<Map<String, Object?>>(NativeCallMap.messageList, {
          'conversationId': request.conversationId,
          'beforeSeq': request.beforeSeq,
          'limit': request.limit,
        });
    return listMessagesResponseFromJson(raw);
  }

  @override
  Future<void> recallMessage(Map<String, Object?> request) {
    return _bridge.invoke<void>(NativeCallMap.messageRecall, request);
  }

  @override
  Future<void> editTextByMessageId(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messageEditTextByMessageId, request);
  }

  @override
  Future<void> deleteMessage(Map<String, Object?> request) {
    return _bridge.invoke<void>(NativeCallMap.messageDelete, request);
  }

  @override
  Future<void> deleteMessageForSelf(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messageDeleteForSelf, request);
  }

  @override
  Future<void> deleteMessageForEveryone(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messageDeleteForEveryone, request);
  }

  @override
  @override
  Future<void> markMessageReadAndBurn(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messageMarkReadAndBurn, request);
  }

  @override
  Future<void> addReaction(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messageAddReaction, request);
  }

  @override
  Future<void> removeReaction(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messageRemoveReaction, request);
  }

  @override
  Future<void> pinMessage(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messagePin, request);
  }

  @override
  Future<void> unpinMessage(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messageUnpin, request);
  }

  @override
  Future<void> pinMessageById(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messagePinByMessageId, request);
  }

  @override
  Future<void> unpinMessageById(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messageUnpinByMessageId, request);
  }

  @override
  Future<void> markMessage(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messageMark, request);
  }

  @override
  Future<void> markMessageWithColor(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messageMarkWithColor, request);
  }

  @override
  Future<void> unmarkMessage(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messageUnmark, request);
  }

  @override
  Future<void> markMessageById(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messageMarkByMessageId, request);
  }

  @override
  Future<void> unmarkMessageById(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messageUnmarkByMessageId, request);
  }

  @override
  Future<MessageLookupResponse> getMessage(Map<String, Object?> request) async {
    final raw = await _dispatchMap(NativeCallMap.messageGet, request);
    return messageLookupResponseFromJson(raw);
  }

  @override
  Future<MessageLookupResponse> getMessageByKey(MessageKey request) async {
    return messageLookupResponseFromJson(await _dispatchMap(NativeCallMap.messageGetByKey, messageKeyToMap(request)));
  }

  @override
  Future<MessageLookupResponse> getRawMessage(Map<String, Object?> request) async {
    return messageLookupResponseFromJson(await _dispatchMap(NativeCallMap.messageGetRaw, request));
  }

  @override
  Future<SendConfirmation> awaitMessageConfirmation(
    ConfirmationRequest request,
  ) async {
    final response = await _dispatchMap(NativeCallMap.messageAwaitConfirmation, {
      'conversationId': request.conversationId,
      'senderId': request.senderId,
      'clientMsgId': request.clientMsgId,
      'timeoutMs': request.timeoutMs,
    });
    const context = 'SendConfirmation';
    switch (requiredStringField(response, 'state', context)) {
      case 'persisted':
        final sequence = response['conversationSeq'];
        if (sequence is! int || sequence < 0) {
          throw ArgumentError('$context.conversationSeq must be an exact unsigned integer');
        }
        return SendConfirmation(
          state: SendConfirmationState.persisted,
          serverId: requiredStringField(response, 'serverId', context),
          conversationSeq: sequence,
        );
      case 'failed':
        return SendConfirmation(
          state: SendConfirmationState.failed,
          reason: requiredStringField(response, 'reason', context),
        );
      default:
        throw ArgumentError('$context.state is unknown');
    }
  }

  @override
  Future<ListMessagesResponse> searchMessagesByQuery(
    MessageSearchQuery request,
  ) async {
    final raw = await _dispatchMap(
      NativeCallMap.messageSearchByQuery,
      messageSearchQueryToMap(request),
    );
    return listMessagesResponseFromJson(raw);
  }

  @override
  Future<ReadReceiptMembersPage> readReceiptMembers(
    MessageReadReceiptMembersRequest request,
  ) async {
    return readReceiptMembersPageFromJson(await _dispatchMap(
      NativeCallMap.messageReadReceiptMembers,
      messageReadReceiptMembersRequestToMap(request),
    ));
  }

  @override
  Future<ForwardMessagesResponse> forwardMessages(
    ForwardMessagesRequest request,
  ) async {
    final raw = await _dispatchMap(
      NativeCallMap.messageForward,
      forwardMessagesRequestToMap(request),
    );
    return forwardMessagesResponseFromJson(raw);
  }

  @override
  Future<MessageActionAvailability> actionAvailability(
    MessageActionAvailabilityRequest request,
  ) async {
    final raw = await _dispatchMap(
      NativeCallMap.messageActionAvailability,
      messageActionAvailabilityRequestToMap(request),
    );
    return messageActionAvailabilityFromJson(raw);
  }

  @override
  Future<void> editRichDocByMessageId(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messageEditRichDocByMessageId, request);
  }

  @override
  Future<void> setTyping(Map<String, Object?> request) {
    return _bridge.invoke<void>(NativeCallMap.messageTyping, request);
  }
}

final class _DefaultSyncApi implements SyncApi {
  const _DefaultSyncApi(this._bridge);

  final NativeBridge _bridge;

  @override
  Future<void> syncConversationSummaries() {
    return _bridge.invoke<void>(NativeCallMap.syncConversationSummaries);
  }

  @override
  Future<SyncConversationSummariesResponse>
  syncConversationSummariesWithVersions(
    SyncConversationSummariesRequest request,
  ) async {
    final raw = await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.syncConversationSummariesWithVersions,
      syncConversationSummariesRequestToMap(request),
    );
    return syncConversationSummariesResponseFromJson(raw);
  }

  @override
  Future<StartupHomeSyncResponse> bootstrapStartupHome(
    StartupHomeSyncRequest request,
  ) async {
    final raw = await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.syncBootstrapStartupHome,
      startupHomeSyncRequestToMap(request),
    );
    return startupHomeSyncResponseFromJson(raw);
  }

  @override
  Future<ConversationHistoryBackfillResponse> backfillConversationHistory(
    ConversationHistoryBackfillRequest request,
  ) async {
    final raw = await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.syncConversationHistoryBackfill,
      conversationHistoryBackfillRequestToMap(request),
    );
    return conversationHistoryBackfillResponseFromJson(raw);
  }

  @override
  Future<void> syncConversation(Map<String, Object?> request) {
    return _bridge.invoke<void>(NativeCallMap.syncConversation, request);
  }

  @override
  Future<void> syncMessages(Map<String, Object?> request) {
    return _bridge.invoke<void>(NativeCallMap.syncMessages, request);
  }
}

final class _DefaultPresenceApi implements PresenceApi {
  const _DefaultPresenceApi(this._bridge);

  final NativeBridge _bridge;

  @override
  Future<UserPresence> getUserPresence(Map<String, Object?> request) async {
    return userPresenceFromJson(
      await _bridge.invoke<Map<String, Object?>>(NativeCallMap.presenceGet, request),
    );
  }

  @override
  Future<BatchGetUserPresenceResponse> batchGetUserPresence(
    Map<String, Object?> request,
  ) async {
    return batchGetUserPresenceResponseFromJson(
      await _bridge.invoke<Map<String, Object?>>(NativeCallMap.presenceBatchGet, request),
    );
  }

  @override
  Future<void> subscribeUserPresence(Map<String, Object?> request) {
    return _bridge.invoke<void>(NativeCallMap.presenceSubscribe, request);
  }
}

/// User profile cache facade. Business pushes identity (name/avatar) here; reads
/// batch-join the cache to render current identity. Operation `user.upsert_profiles`
/// goes through the JSON contract invoke boundary (`flare_sdk_invoke_json`).
final class _DefaultUserApi implements UserApi {
  const _DefaultUserApi(this._bridge);

  final NativeBridge _bridge;

  @override
  Future<void> upsertUserProfiles(Map<String, Object?> request) {
    return _bridge.invoke<void>(NativeCallMap.userUpsertProfiles, request);
  }
}

final class _DefaultCapabilitiesApi implements CapabilitiesApi {
  const _DefaultCapabilitiesApi(this._bridge);

  final NativeBridge _bridge;

  @override
  Future<Map<String, Object?>> preparePluginCommand(
    PluginCommandRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPreparePluginCommand,
      pluginCommandRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> pendingPluginCommand(
    PluginCommandRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPendingPluginCommand,
      pluginCommandRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> submitPluginCommand(
    PluginCommandRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilitySubmitPluginCommand,
      pluginCommandRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> reconcilePluginCommand(
    PluginCommandRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityReconcilePluginCommand,
      pluginCommandRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> acknowledgePluginCommand(
    PluginCommandRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityAcknowledgePluginCommand,
      pluginCommandRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> presentPluginMessage(
    PluginUiEvaluationRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPluginUiPresent,
      pluginUiEvaluationRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> invokePluginAction(
    PluginUiEvaluationRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPluginUiInvoke,
      pluginUiEvaluationRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> pluginUiAction(
    PluginUiEvaluationRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPluginUiAction,
      pluginUiEvaluationRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> resolvePluginMessage(
    PluginUiEvaluationRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPluginUiResolve,
      pluginUiEvaluationRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> pluginUiCatalog(Map<String, Object?> request) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPluginUiCatalog,
      request,
    );
  }

  @override
  Future<Map<String, Object?>> pluginComposerActions(
    PluginUiEvaluationRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPluginComposerActions,
      pluginUiEvaluationRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> pluginDetail(PluginUiEvaluationRequest request) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPluginDetail,
      pluginUiEvaluationRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> pluginPage(PluginUiEvaluationRequest request) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPluginPage,
      pluginUiEvaluationRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> pluginFileUpload(
    PluginUiEvaluationRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPluginFileUpload,
      pluginUiEvaluationRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> pluginAccountEntries(
    PluginUiEvaluationRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPluginAccountEntries,
      pluginUiEvaluationRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> pluginScanHandlers(
    PluginUiEvaluationRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPluginScanHandlers,
      pluginUiEvaluationRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> pluginNativeInvoke(
    PluginUiEvaluationRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPluginNativeInvoke,
      pluginUiEvaluationRequestToMap(request),
    );
  }

  @override
  Future<void> invalidatePluginCatalog(Map<String, Object?> request) {
    return _bridge.invoke<void>(
      NativeCallMap.capabilityPluginCatalogInvalidate,
      request,
    );
  }

  @override
  Future<void> setPluginHostProfile(PluginHostProfile request) {
    return _bridge.invoke<void>(
      NativeCallMap.pluginSetHostProfile,
      pluginHostProfileToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> pluginCapabilityInvoke(
    PluginUiEvaluationRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPluginCapabilityInvoke,
      pluginUiEvaluationRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> pluginBundleOpen(
    PluginUiEvaluationRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPluginBundleOpen,
      pluginUiEvaluationRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> pluginBundleBridge(
    PluginUiEvaluationRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPluginBundleBridge,
      pluginUiEvaluationRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> pluginBundleHostResult(
    PluginUiEvaluationRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPluginBundleHostResult,
      pluginUiEvaluationRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> pluginBundleHostEvent(
    PluginUiEvaluationRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPluginBundleHostEvent,
      pluginUiEvaluationRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> pluginBundleClose(
    PluginUiEvaluationRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPluginBundleClose,
      pluginUiEvaluationRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> pluginBundlePrefetch(
    PluginUiEvaluationRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPluginBundlePrefetch,
      pluginUiEvaluationRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> pluginFileSessionOpen(
    PluginUiEvaluationRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPluginFileSessionOpen,
      pluginUiEvaluationRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> pluginFileAction(
    PluginUiEvaluationRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPluginFileAction,
      pluginUiEvaluationRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> pluginFilePicked(
    PluginUiEvaluationRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPluginFilePicked,
      pluginUiEvaluationRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> pluginFileSend(
    PluginUiEvaluationRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPluginFileSend,
      pluginUiEvaluationRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> pluginFileSessionClose(
    PluginUiEvaluationRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPluginFileSessionClose,
      pluginUiEvaluationRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> pluginBundleOpenRequest(
    PluginUiEvaluationRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPluginBundleOpenRequest,
      pluginUiEvaluationRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> pluginBundleFellBack(
    PluginUiEvaluationRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPluginBundleFellBack,
      pluginUiEvaluationRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> pluginBundlePrefetchWhenIdle(
    PluginUiEvaluationRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPluginBundlePrefetchWhenIdle,
      pluginUiEvaluationRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> pluginCapabilityRequests(
    PluginUiEvaluationRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPluginCapabilityRequests,
      pluginUiEvaluationRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> pluginCapabilityConsents(
    PluginUiEvaluationRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPluginCapabilityConsents,
      pluginUiEvaluationRequestToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> revokePluginCapabilityConsent(
    PluginUiEvaluationRequest request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityPluginCapabilityConsentRevoke,
      pluginUiEvaluationRequestToMap(request),
    );
  }

  @override
  Future<void> completePluginCapabilityRequest(
    PluginCapabilityCompletion request,
  ) {
    return _bridge.invoke<void>(
      NativeCallMap.pluginCapabilityComplete,
      pluginCapabilityCompletionToMap(request),
    );
  }

  @override
  Future<Map<String, Object?>> listCapabilities(Map<String, Object?> request) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityList,
      request,
    );
  }

  @override
  Future<Map<String, Object?>> dispatchCapability(
    Map<String, Object?> request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.capabilityDispatch,
      request,
    );
  }
}

final class _DefaultViewsApi implements ViewsApi {
  const _DefaultViewsApi(this._bridge);

  final NativeBridge _bridge;

  @override
  Future<ViewOpenResponse> openTimeline(OpenTimelineViewRequest request) async {
    final response = await _bridge.invoke<Object?>(
      NativeCallMap.viewTimelineOpen,
      openTimelineViewRequestToMap(request),
    );
    return viewOpenResponseFromJson(response);
  }

  @override
  Future<TimelineViewPageResponse> loadOlderTimeline(
    LoadOlderTimelineViewRequest request,
  ) async {
    final response = await _bridge.invoke<Object?>(
      NativeCallMap.viewTimelineLoadOlder,
      loadOlderTimelineViewRequestToMap(request),
    );
    return timelineViewPageResponseFromJson(response);
  }

  @override
  Future<TimelineViewPageResponse> loadNewerTimeline(
    LoadNewerTimelineViewRequest request,
  ) async {
    final response = await _bridge.invoke<Object?>(
      NativeCallMap.viewTimelineLoadNewer,
      loadNewerTimelineViewRequestToMap(request),
    );
    return timelineViewPageResponseFromJson(response);
  }

  @override
  Future<TimelineViewPageResponse> jumpToLatestTimeline(
    TimelineViewRequest request,
  ) async {
    final response = await _bridge.invoke<Object?>(
      NativeCallMap.viewTimelineJumpToLatest,
      timelineViewRequestToMap(request),
    );
    return timelineViewPageResponseFromJson(response);
  }

  @override
  Future<ViewOpenResponse> timelineSnapshot(TimelineViewRequest request) async {
    final response = await _bridge.invoke<Object?>(
      NativeCallMap.viewTimelineSnapshot,
      timelineViewRequestToMap(request),
    );
    return viewOpenResponseFromJson(response);
  }

  @override
  Future<ViewOpenResponse> openConversationList(
    OpenConversationListViewRequest request,
  ) async {
    final response = await _bridge.invoke<Object?>(
      NativeCallMap.viewConversationListOpen,
      openConversationListViewRequestToMap(request),
    );
    return viewOpenResponseFromJson(response);
  }

  @override
  Future<CloseViewResponse> close(CloseViewRequest request) async {
    final response = await _bridge.invoke<Object?>(
      NativeCallMap.viewClose,
      closeViewRequestToMap(request),
    );
    return closeViewResponseFromJson(response);
  }
}

final class _DefaultDiagnosticsApi implements DiagnosticsApi {
  const _DefaultDiagnosticsApi(this._bridge);

  final NativeBridge _bridge;

  @override
  Future<SdkVersion> getSdkVersion() async {
    return sdkVersionFromJson(await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.diagnosticsSdkVersion,
    ));
  }

  @override
  Future<FfiContractVersion> getFfiContractVersion() async {
    return ffiContractVersionFromJson(await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.diagnosticsFfiContractVersion,
    ));
  }

  @override
  Future<DataRootResponse> getDataRoot() async {
    return dataRootResponseFromJson(await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.diagnosticsDataRoot,
    ));
  }

  @override
  Future<RuntimeHealthResponse> getRuntimeHealth() async {
    final raw = await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.diagnosticsRuntimeHealth,
    );
    return runtimeHealthResponseFromJson(raw);
  }
}

SdkErrorPayload sdkErrorFromException(Object error, String operation) {
  if (error is FlareSdkException) {
    return SdkErrorPayload(
      code: error.code,
      message: error.message,
      operation: error.operation ?? operation,
      details: error.details is Map
          ? (error.details as Map).map(
              (key, value) => MapEntry(key.toString(), value.toString()),
            )
          : const {},
    );
  }
  return SdkErrorPayload(
    code: 'dart_error',
    message: error.toString(),
    operation: operation,
  );
}
