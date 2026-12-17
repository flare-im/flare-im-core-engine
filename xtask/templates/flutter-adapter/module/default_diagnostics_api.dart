part of '../default_flare_im_client.dart';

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

  @override
  Future<ReachDiagnosis> diagnoseReach(ReachDiagnosisRequest request) async {
    return reachDiagnosisFromJson(
      await _bridge.invoke<Object?>(
        NativeCallMap.diagnosticsReach,
        reachDiagnosisRequestToMap(request),
      ),
    );
  }
}
