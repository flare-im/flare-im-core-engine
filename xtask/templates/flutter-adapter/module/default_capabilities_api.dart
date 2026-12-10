part of '../default_flare_im_client.dart';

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
  Future<PluginProtectedFile> readPluginProtectedFile(
    PluginProtectedFileReadRequest request,
  ) async {
    final value = await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.pluginProtectedFileRead,
      {'requestId': request.requestId},
    );
    return pluginProtectedFileFromJson(value);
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
