// GENERATED. Do not edit by hand.

import '../../model/model.dart';
import 'wire_codec.dart' show notificationAlertPreferencesFromJson, timelineFreshnessFromJson, userNotificationSettingsFromJson;

T _coreField<T>(Map<Object?, Object?> json, String key, String context) {
  final value = json[key];
  if (value is T) return value;
  throw FormatException('$context.$key has the wrong type');
}

Map<Object?, Object?> _coreObject(Object? value, String context) {
  if (value is Map<Object?, Object?>) return value;
  throw FormatException('$context must be an object');
}

int _coreUInt(Map<Object?, Object?> json, String key, String context) {
  final value = _coreField<int>(json, key, context);
  if (value >= 0) return value;
  throw FormatException('$context.$key must be unsigned');
}

MessageReadSummary _coreReadSummary(Object? value) {
  const context = 'MessageReadSummary';
  final json = _coreObject(value, context);
  return MessageReadSummary(
    readCount: _coreUInt(json, 'readCount', context),
    unreadCount: _coreUInt(json, 'unreadCount', context),
    total: _coreUInt(json, 'total', context),
  );
}

MediaUploadResponse mediaUploadResponseFromJson(Object? value) {
  const context = 'MediaUploadResponse';
  final json = _coreObject(value, context);
  return MediaUploadResponse(
    fileId: _coreField<String>(json, 'fileId', context),
    fileName: _coreField<String>(json, 'fileName', context),
    mimeType: _coreField<String>(json, 'mimeType', context),
    size: _coreField<int>(json, 'size', context),
    url: json['url'] == null ? null : _coreField<String>(json, 'url', context),
    cdnUrl: json['cdnUrl'] == null ? null : _coreField<String>(json, 'cdnUrl', context),
  );
}

DeleteMediaFileResponse deleteMediaFileResponseFromJson(Object? value) {
  const context = 'DeleteMediaFileResponse';
  final json = _coreObject(value, context);
  return DeleteMediaFileResponse(
    deleted: _coreField<bool>(json, 'deleted', context),
  );
}

MediaAccessUrl mediaAccessUrlFromJson(Object? value) {
  const context = 'MediaAccessUrl';
  final json = _coreObject(value, context);
  return MediaAccessUrl(
    url: _coreField<String>(json, 'url', context),
    cdnUrl: json['cdnUrl'] == null ? null : _coreField<String>(json, 'cdnUrl', context),
  );
}

MediaResolvedAccess mediaResolvedAccessFromJson(Object? value) {
  const context = 'MediaResolvedAccess';
  final json = _coreObject(value, context);
  return MediaResolvedAccess(
    source: _coreField<String>(json, 'source', context),
    localPath: json['localPath'] == null ? null : _coreField<String>(json, 'localPath', context),
    remote: json['remote'] == null ? null : mediaAccessUrlFromJson(json['remote']),
  );
}

MediaCacheEntry mediaCacheEntryFromJson(Object? value) {
  const context = 'MediaCacheEntry';
  final json = _coreObject(value, context);
  return MediaCacheEntry(
    fileId: _coreField<String>(json, 'fileId', context),
    localPath: _coreField<String>(json, 'localPath', context),
    mimeType: _coreField<String>(json, 'mimeType', context),
    sizeBytes: _coreField<int>(json, 'sizeBytes', context),
    updatedAtMs: _coreField<int>(json, 'updatedAtMs', context),
  );
}

MediaCacheWatchSnapshot mediaCacheWatchSnapshotFromJson(Object? value) {
  const context = 'MediaCacheWatchSnapshot';
  final json = _coreObject(value, context);
  return MediaCacheWatchSnapshot(
    subscriptionId: _coreField<String>(json, 'subscriptionId', context),
    sessionGeneration: _coreField<String>(json, 'sessionGeneration', context),
    mediaKey: _coreField<String>(json, 'mediaKey', context),
    revision: _coreField<String>(json, 'revision', context),
    entry: json['entry'] == null ? null : mediaCacheEntryFromJson(json['entry']),
  );
}

MediaCacheCommitWait mediaCacheCommitWaitFromJson(Object? value) {
  final json = _coreObject(value, 'MediaCacheCommitWait');
  return MediaCacheCommitWait(
    snapshot: json['snapshot'] == null ? null : mediaCacheWatchSnapshotFromJson(json['snapshot']),
  );
}

CloseMediaCacheWatchResponse closeMediaCacheWatchResponseFromJson(Object? value) {
  const context = 'CloseMediaCacheWatchResponse';
  return CloseMediaCacheWatchResponse(
    closed: _coreField<bool>(_coreObject(value, context), 'closed', context),
  );
}

MediaCacheStats mediaCacheStatsFromJson(Object? value) {
  const context = 'MediaCacheStats';
  final json = _coreObject(value, context);
  return MediaCacheStats(
    effectiveRoot: _coreField<String>(json, 'effectiveRoot', context),
    defaultRoot: _coreField<String>(json, 'defaultRoot', context),
    maxBytes: _coreUInt(json, 'maxBytes', context),
    maxBytesIsDefault: _coreField<bool>(json, 'maxBytesIsDefault', context),
    totalBytes: _coreField<int>(json, 'totalBytes', context),
    entryCount: _coreField<int>(json, 'entryCount', context),
    cacheApiAvailable: json['cacheApiAvailable'] == null ? null : _coreField<bool>(json, 'cacheApiAvailable', context),
  );
}

UserDownloadSubfolderResponse userDownloadSubfolderResponseFromJson(Object? value) {
  const context = 'UserDownloadSubfolderResponse';
  final json = _coreObject(value, context);
  return UserDownloadSubfolderResponse(
    subfolder: _coreField<String>(json, 'subfolder', context),
  );
}

UserDownloadSavedPathResponse userDownloadSavedPathResponseFromJson(Object? value) {
  const context = 'UserDownloadSavedPathResponse';
  final json = _coreObject(value, context);
  return UserDownloadSavedPathResponse(
    path: json['path'] == null ? null : _coreField<String>(json, 'path', context),
  );
}

UserDownloadDirectory userDownloadDirectoryFromJson(Object? value) {
  const context = 'UserDownloadDirectory';
  final json = _coreObject(value, context);
  return UserDownloadDirectory(
    directory: _coreField<String>(json, 'directory', context),
    defaultDirectory: _coreField<String>(json, 'defaultDirectory', context),
    customDirectory: json['customDirectory'] == null ? null : _coreField<String>(json, 'customDirectory', context),
    isCustom: _coreField<bool>(json, 'isCustom', context),
    subfolder: _coreField<String>(json, 'subfolder', context),
  );
}

UserFileDownloadResult userFileDownloadResultFromJson(Object? value) {
  const context = 'UserFileDownloadResult';
  final json = _coreObject(value, context);
  return UserFileDownloadResult(
    path: _coreField<String>(json, 'path', context),
    directory: _coreField<String>(json, 'directory', context),
    fileName: _coreField<String>(json, 'fileName', context),
    sizeBytes: _coreUInt(json, 'sizeBytes', context),
    fromCache: _coreField<bool>(json, 'fromCache', context),
    downloadKey: _coreField<String>(json, 'downloadKey', context),
  );
}

SdkVersion sdkVersionFromJson(Object? value) {
  const context = 'SdkVersion';
  final json = _coreObject(value, context);
  return SdkVersion(
    version: _coreField<String>(json, 'version', context),
    runtime: json['runtime'] == null ? null : _coreField<String>(json, 'runtime', context),
  );
}

FfiContractVersion ffiContractVersionFromJson(Object? value) {
  const context = 'FfiContractVersion';
  final json = _coreObject(value, context);
  return FfiContractVersion(
    version: _coreField<String>(json, 'version', context),
  );
}

DataRootResponse dataRootResponseFromJson(Object? value) {
  const context = 'DataRootResponse';
  final json = _coreObject(value, context);
  return DataRootResponse(
    dataRoot: _coreField<String>(json, 'dataRoot', context),
    developmentMode: json['developmentMode'] == null ? null : _coreField<bool>(json, 'developmentMode', context),
    appId: json['appId'] == null ? null : _coreField<String>(json, 'appId', context),
  );
}

CurrentUserIdResponse currentUserIdResponseFromJson(Object? value) {
  const context = 'CurrentUserIdResponse';
  final json = _coreObject(value, context);
  return CurrentUserIdResponse(
    userId: _coreField<String>(json, 'userId', context),
  );
}

ReadReceiptMembersPage readReceiptMembersPageFromJson(Object? value) {
  const context = 'ReadReceiptMembersPage';
  final json = _coreObject(value, context);
  return ReadReceiptMembersPage(
    conversationId: _coreField<String>(json, 'conversationId', context),
    serverMsgId: _coreField<String>(json, 'serverMsgId', context),
    available: _coreField<bool>(json, 'available', context),
    summary: json['summary'] == null ? null : _coreReadSummary(json['summary']),
    userIds: _coreField<List<Object?>>(json, 'userIds', context).cast<String>().toList(growable: false),
    nextCursor: json['nextCursor'] == null ? null : _coreField<String>(json, 'nextCursor', context),
    hasMore: _coreField<bool>(json, 'hasMore', context),
  );
}

CreateClientResponse createClientResponseFromJson(Object? value) {
  const context = 'CreateClientResponse';
  return CreateClientResponse(handle: _coreUInt(_coreObject(value, context), 'handle', context));
}

NotificationSettingsRead notificationSettingsReadFromJson(Object? value) {
  final json = _coreObject(value, 'NotificationSettingsRead');
  final settings = json['value'];
  return NotificationSettingsRead(
    value: settings == null ? null : userNotificationSettingsFromJson(settings),
    freshness: timelineFreshnessFromJson(json['freshness']),
  );
}

NotificationAlertPreferencesRead notificationAlertPreferencesReadFromJson(Object? value) {
  final json = _coreObject(value, 'NotificationAlertPreferencesRead');
  final settings = json['value'];
  return NotificationAlertPreferencesRead(
    value: settings == null ? null : notificationAlertPreferencesFromJson(settings),
    freshness: timelineFreshnessFromJson(json['freshness']),
  );
}
