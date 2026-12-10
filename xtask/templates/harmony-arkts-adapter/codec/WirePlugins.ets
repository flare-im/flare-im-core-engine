// GENERATED. Do not edit by hand.
import { FlareSdkException } from '../../bridge/FlareSdkException';
import { PluginCapabilityCompletion, PluginHostProfile, PluginProtectedFile, PluginProtectedFileReadRequest } from '../../model';

export function pluginHostProfileToMap(request: PluginHostProfile): Record<string, Object> {
  const result: Record<string, Object> = {
    platform: request.platform,
    kitVocabulary: request.kitVocabulary,
  };
  if (request.nativeAllowlist !== undefined) result['nativeAllowlist'] = request.nativeAllowlist;
  if (request.sealedKinds !== undefined) result['sealedKinds'] = request.sealedKinds;
  if (request.protectedViewer !== undefined) result['protectedViewer'] = request.protectedViewer;
  if (request.flowModalStack !== undefined) result['flowModalStack'] = request.flowModalStack;
  if (request.bundleRuntime !== undefined) result['bundleRuntime'] = request.bundleRuntime;
  return result;
}

export function pluginCapabilityCompletionToMap(request: PluginCapabilityCompletion): Record<string, Object> {
  const result: Record<string, Object> = { requestId: request.requestId };
  if (request.result !== undefined) result['result'] = request.result;
  return result;
}

export function pluginProtectedFileReadRequestToMap(request: PluginProtectedFileReadRequest): Record<string, Object> {
  return { requestId: request.requestId };
}

export function pluginProtectedFileFromJson(json: Record<string, Object>): PluginProtectedFile {
  const contentType = json['contentType'];
  if (typeof contentType !== 'string') {
    throw new FlareSdkException('invalidParameter', 'PluginProtectedFile.contentType must be a string', 'wire.decode');
  }
  const rawBytes = json['bytes'];
  if (!Array.isArray(rawBytes)) {
    throw new FlareSdkException('invalidParameter', 'PluginProtectedFile.bytes must be an array of bytes', 'wire.decode');
  }
  const bytes = (rawBytes as Array<Object>).map((value: Object): number => {
    if (typeof value !== 'number' || !Number.isInteger(value as number) ||
        (value as number) < 0 || (value as number) > 255) {
      throw new FlareSdkException('invalidParameter', 'PluginProtectedFile.bytes must be an array of bytes', 'wire.decode');
    }
    return value as number;
  });
  return { contentType: contentType as string, bytes };
}
