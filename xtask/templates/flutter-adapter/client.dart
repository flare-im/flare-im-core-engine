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

part 'module/default_capabilities_api.dart';
part 'module/default_conversations_api.dart';
part 'module/default_media_api.dart';
part 'module/default_messages_api.dart';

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
  /// none. [initializer] replaces the native `sdk.init` call with one that
  /// initializes the core another way (a commercial runtime selecting an
  /// access point) and receives the configuration `sdk.init` would have.
  @override
  Future<void> init(
    Map<String, Object?> request, {
    bool installPlatformLifecycle = true,
    PlatformLifecycleSource? platform,
    NativeInitializer? initializer,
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
      if (initializer != null) {
        await initializer(config);
      } else {
        await _bridge.invoke<void>(NativeCallMap.sdkInit, config);
      }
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
    // The bridge drops this client's native subscriptions on dispose; a
    // process-wide unsubscribe would also cut a host sharing the handle.
    events.removeAllListeners();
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

  @override
  Future<WakeResult> wake(WakeRequest request) async {
    return wakeResultFromJson(
      await _bridge.invoke<Object?>(
        NativeCallMap.lifecycleWake,
        wakeRequestToMap(request),
      ),
    );
  }

  @override
  Future<ReachPlan> reportReachFacts(ReachFacts request) async {
    return reachPlanFromJson(
      await _bridge.invoke<Object?>(
        NativeCallMap.lifecycleReportReachFacts,
        reachFactsToMap(request),
      ),
    );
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
  Future<void> prefetchGallery(PrefetchGalleryRequest request) async {
    await _bridge.invoke<Object?>(
      NativeCallMap.viewTimelinePrefetchGallery,
      prefetchGalleryRequestToMap(request),
    );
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
