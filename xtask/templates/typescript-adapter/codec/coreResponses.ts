// GENERATED. Do not edit by hand.
import type { MediaUploadResponse, DeleteMediaFileResponse, MediaAccessUrl, MediaResolvedAccess, MediaCacheEntry, MediaCacheStats, WatchMediaCacheRequest, WaitMediaCacheCommitRequest, CloseMediaCacheWatchRequest, MediaCacheWatchSnapshot, MediaCacheCommitWait, CloseMediaCacheWatchResponse, UserDownloadSubfolderResponse, UserDownloadSavedPathResponse, UserDownloadDirectory, UserFileDownloadResult, SdkVersion, FfiContractVersion, DataRootResponse, CurrentUserIdResponse, ReadReceiptMembersPage, MessageReadSummary, MessageLookupResponse, ConversationLookupResponse, ConversationTotalUnreadResponse } from '../../model';
import { FlareSdkException } from '../../bridge/flareSdkException';
import type { OpenedMessage } from '../../model';
import { MultiDeviceAlertPolicy, NotificationPreview } from '../../model';
import type { NotificationAlertPreferencesRead, NotificationSettingsRead } from '../../model';
import { conversationFromJson, messageFromJson, requiredStringField, requiredStringList, timelineFreshnessFromJson } from './wireCodec';

function coreObject(value: unknown, context: string): Record<string, unknown> {
  if (value != null && typeof value === 'object' && !Array.isArray(value)) return value as Record<string, unknown>;
  throw new FlareSdkException('invalidParameter', `${context} must be an object`, 'wire.decode');
}

function coreInteger(value: unknown, field: string, unsigned = false): number {
  if (typeof value === 'number' && Number.isSafeInteger(value) && (!unsigned || value >= 0)) return value;
  throw new FlareSdkException('invalidParameter', `${field} must be an exact integer`, 'wire.decode');
}

function coreBoolean(value: unknown, field: string): boolean {
  if (typeof value === 'boolean') return value;
  throw new FlareSdkException('invalidParameter', `${field} must be a boolean`, 'wire.decode');
}

export function openedMessageFromJson(value: unknown): OpenedMessage {
  const json = coreObject(value, 'OpenedMessage');
  return {
    expired: coreBoolean(json.expired, 'OpenedMessage.expired'),
    text: json.text == null ? undefined : requiredStringField(json, 'text', 'OpenedMessage'),
    imageBase64: json.imageBase64 == null ? undefined : requiredStringField(json, 'imageBase64', 'OpenedMessage'),
    firstTriggeredAt: json.firstTriggeredAt == null ? undefined : coreInteger(json.firstTriggeredAt, 'OpenedMessage.firstTriggeredAt', true),
    expireAt: json.expireAt == null ? undefined : coreInteger(json.expireAt, 'OpenedMessage.expireAt', true),
    remainingMs: coreInteger(json.remainingMs, 'OpenedMessage.remainingMs', true),
  };
}

function messageReadSummaryFromJson(value: unknown): MessageReadSummary {
  const context = 'MessageReadSummary';
  const json = coreObject(value, context);
  return {
    readCount: coreInteger(json.readCount, `${context}.readCount`, true),
    unreadCount: coreInteger(json.unreadCount, `${context}.unreadCount`, true),
    total: coreInteger(json.total, `${context}.total`, true),
  };
}

export function messageLookupResponseFromJson(value: unknown): MessageLookupResponse {
  const json = coreObject(value, 'MessageLookupResponse');
  return {
    ...(json.message == null ? {} : { message: messageFromJson(json.message) }),
    freshness: timelineFreshnessFromJson(json.freshness),
  };
}

export function conversationLookupResponseFromJson(value: unknown): ConversationLookupResponse {
  const json = coreObject(value, 'ConversationLookupResponse');
  return {
    ...(json.conversation == null ? {} : { conversation: conversationFromJson(coreObject(json.conversation, 'ConversationLookupResponse.conversation')) }),
    freshness: timelineFreshnessFromJson(json.freshness),
  };
}

export function conversationTotalUnreadResponseFromJson(value: unknown): ConversationTotalUnreadResponse {
  const json = coreObject(value, 'ConversationTotalUnreadResponse');
  return {
    totalUnread: coreInteger(json.totalUnread, 'ConversationTotalUnreadResponse.totalUnread', true),
    freshness: timelineFreshnessFromJson(json.freshness),
  };
}

function alertPolicies(json: Record<string, unknown>) {
  const preview = Object.values(NotificationPreview).find(value => value === json.preview);
  const multiDevice = Object.values(MultiDeviceAlertPolicy).find(value => value === json.multiDevice);
  if (!preview || !multiDevice) {
    throw new FlareSdkException('invalidParameter', 'Invalid notification alert policy', 'wire.decode');
  }
  return {
    preview,
    multiDevice,
    sound: coreBoolean(json.sound, 'sound'),
    vibration: coreBoolean(json.vibration, 'vibration'),
  };
}

function quietHoursFields(json: Record<string, unknown>) {
  return {
    startMinute: coreInteger(json.startMinute, 'QuietHours.startMinute', true),
    endMinute: coreInteger(json.endMinute, 'QuietHours.endMinute', true),
    weekdays: coreInteger(json.weekdays, 'QuietHours.weekdays', true),
    allowMentions: coreBoolean(json.allowMentions, 'QuietHours.allowMentions'),
  };
}

export function notificationSettingsReadFromJson(value: unknown): NotificationSettingsRead {
  const json = coreObject(value, 'NotificationSettingsRead');
  const freshness = timelineFreshnessFromJson(json.freshness);
  if (json.value == null) return { freshness };
  const settings = coreObject(json.value, 'UserNotificationSettings');
  return {
    freshness,
    value: {
      ...alertPolicies(settings),
      settingsVersion: coreInteger(settings.settingsVersion, 'UserNotificationSettings.settingsVersion', true),
      ...(settings.quietHours == null ? {} : { quietHours: quietHoursFields(coreObject(settings.quietHours, 'QuietHours')) }),
    },
  };
}

export function notificationAlertPreferencesReadFromJson(value: unknown): NotificationAlertPreferencesRead {
  const json = coreObject(value, 'NotificationAlertPreferencesRead');
  const freshness = timelineFreshnessFromJson(json.freshness);
  if (json.value == null) return { freshness };
  const settings = coreObject(json.value, 'NotificationAlertPreferences');
  const quietHours = coreObject(settings.quietHours, 'QuietHours');
  return {
    freshness,
    value: {
      ...alertPolicies(settings),
      quietHours: { ...quietHoursFields(quietHours), enabled: coreBoolean(quietHours.enabled, 'QuietHours.enabled') },
    },
  };
}

export function mediaUploadResponseFromJson(value: unknown): MediaUploadResponse {
  const context = 'MediaUploadResponse';
  const json = coreObject(value, context);
  return {
    fileId: requiredStringField(json, 'fileId', context),
    fileName: requiredStringField(json, 'fileName', context),
    mimeType: requiredStringField(json, 'mimeType', context),
    size: coreInteger(json.size, `${context}.size`),
    ...(json.url == null ? {} : { url: requiredStringField(json, 'url', context) }),
    ...(json.cdnUrl == null ? {} : { cdnUrl: requiredStringField(json, 'cdnUrl', context) }),
  };
}

export function deleteMediaFileResponseFromJson(value: unknown): DeleteMediaFileResponse {
  const context = 'DeleteMediaFileResponse';
  const json = coreObject(value, context);
  return {
    deleted: coreBoolean(json.deleted, `${context}.deleted`),
  };
}

export function mediaAccessUrlFromJson(value: unknown): MediaAccessUrl {
  const context = 'MediaAccessUrl';
  const json = coreObject(value, context);
  return {
    url: requiredStringField(json, 'url', context),
    ...(json.cdnUrl == null ? {} : { cdnUrl: requiredStringField(json, 'cdnUrl', context) }),
  };
}

export function mediaResolvedAccessFromJson(value: unknown): MediaResolvedAccess {
  const context = 'MediaResolvedAccess';
  const json = coreObject(value, context);
  return {
    source: requiredStringField(json, 'source', context),
    ...(json.localPath == null ? {} : { localPath: requiredStringField(json, 'localPath', context) }),
    ...(json.remote == null ? {} : { remote: mediaAccessUrlFromJson(json.remote) }),
  };
}

export function mediaCacheEntryFromJson(value: unknown): MediaCacheEntry {
  const context = 'MediaCacheEntry';
  const json = coreObject(value, context);
  return {
    fileId: requiredStringField(json, 'fileId', context),
    localPath: requiredStringField(json, 'localPath', context),
    mimeType: requiredStringField(json, 'mimeType', context),
    sizeBytes: coreInteger(json.sizeBytes, `${context}.sizeBytes`),
    updatedAtMs: coreInteger(json.updatedAtMs, `${context}.updatedAtMs`),
  };
}

export function watchMediaCacheRequestToMap(request: WatchMediaCacheRequest): Record<string, unknown> {
  return {url: request.url};
}

export function waitMediaCacheCommitRequestToMap(request: WaitMediaCacheCommitRequest): Record<string, unknown> {
  return {subscriptionId: request.subscriptionId, afterRevision: request.afterRevision};
}

export function closeMediaCacheWatchRequestToMap(request: CloseMediaCacheWatchRequest): Record<string, unknown> {
  return {subscriptionId: request.subscriptionId};
}

export function mediaCacheWatchSnapshotFromJson(value: unknown): MediaCacheWatchSnapshot {
  const context = 'MediaCacheWatchSnapshot';
  const json = coreObject(value, context);
  return {
    subscriptionId: requiredStringField(json, 'subscriptionId', context),
    sessionGeneration: requiredStringField(json, 'sessionGeneration', context),
    mediaKey: requiredStringField(json, 'mediaKey', context),
    revision: requiredStringField(json, 'revision', context),
    entry: json.entry == null ? undefined : mediaCacheEntryFromJson(json.entry),
  };
}

export function mediaCacheCommitWaitFromJson(value: unknown): MediaCacheCommitWait {
  const json = coreObject(value, 'MediaCacheCommitWait');
  return { snapshot: json.snapshot == null ? undefined : mediaCacheWatchSnapshotFromJson(json.snapshot) };
}

export function closeMediaCacheWatchResponseFromJson(value: unknown): CloseMediaCacheWatchResponse {
  const json = coreObject(value, 'CloseMediaCacheWatchResponse');
  return { closed: coreBoolean(json.closed, 'CloseMediaCacheWatchResponse.closed') };
}

export function mediaCacheStatsFromJson(value: unknown): MediaCacheStats {
  const context = 'MediaCacheStats';
  const json = coreObject(value, context);
  return {
    effectiveRoot: requiredStringField(json, 'effectiveRoot', context),
    defaultRoot: requiredStringField(json, 'defaultRoot', context),
    maxBytes: coreInteger(json.maxBytes, `${context}.maxBytes`, true),
    maxBytesIsDefault: coreBoolean(json.maxBytesIsDefault, `${context}.maxBytesIsDefault`),
    totalBytes: coreInteger(json.totalBytes, `${context}.totalBytes`),
    entryCount: coreInteger(json.entryCount, `${context}.entryCount`),
    ...(json.cacheApiAvailable == null ? {} : { cacheApiAvailable: coreBoolean(json.cacheApiAvailable, `${context}.cacheApiAvailable`) }),
  };
}

export function userDownloadSubfolderResponseFromJson(value: unknown): UserDownloadSubfolderResponse {
  const context = 'UserDownloadSubfolderResponse';
  const json = coreObject(value, context);
  return {
    subfolder: requiredStringField(json, 'subfolder', context),
  };
}

export function userDownloadSavedPathResponseFromJson(value: unknown): UserDownloadSavedPathResponse {
  const context = 'UserDownloadSavedPathResponse';
  const json = coreObject(value, context);
  return {
    ...(json.path == null ? {} : { path: requiredStringField(json, 'path', context) }),
  };
}

export function userDownloadDirectoryFromJson(value: unknown): UserDownloadDirectory {
  const context = 'UserDownloadDirectory';
  const json = coreObject(value, context);
  return {
    directory: requiredStringField(json, 'directory', context),
    defaultDirectory: requiredStringField(json, 'defaultDirectory', context),
    ...(json.customDirectory == null ? {} : { customDirectory: requiredStringField(json, 'customDirectory', context) }),
    isCustom: coreBoolean(json.isCustom, `${context}.isCustom`),
    subfolder: requiredStringField(json, 'subfolder', context),
  };
}

export function userFileDownloadResultFromJson(value: unknown): UserFileDownloadResult {
  const context = 'UserFileDownloadResult';
  const json = coreObject(value, context);
  return {
    path: requiredStringField(json, 'path', context),
    directory: requiredStringField(json, 'directory', context),
    fileName: requiredStringField(json, 'fileName', context),
    sizeBytes: coreInteger(json.sizeBytes, `${context}.sizeBytes`, true),
    fromCache: coreBoolean(json.fromCache, `${context}.fromCache`),
    downloadKey: requiredStringField(json, 'downloadKey', context),
  };
}

export function sdkVersionFromJson(value: unknown): SdkVersion {
  const context = 'SdkVersion';
  const json = coreObject(value, context);
  return {
    version: requiredStringField(json, 'version', context),
    ...(json.runtime == null ? {} : { runtime: requiredStringField(json, 'runtime', context) }),
  };
}

export function ffiContractVersionFromJson(value: unknown): FfiContractVersion {
  const context = 'FfiContractVersion';
  const json = coreObject(value, context);
  return {
    version: requiredStringField(json, 'version', context),
  };
}

export function dataRootResponseFromJson(value: unknown): DataRootResponse {
  const context = 'DataRootResponse';
  const json = coreObject(value, context);
  return {
    dataRoot: requiredStringField(json, 'dataRoot', context),
    ...(json.developmentMode == null ? {} : { developmentMode: coreBoolean(json.developmentMode, `${context}.developmentMode`) }),
    ...(json.appId == null ? {} : { appId: requiredStringField(json, 'appId', context) }),
  };
}

export function currentUserIdResponseFromJson(value: unknown): CurrentUserIdResponse {
  const context = 'CurrentUserIdResponse';
  const json = coreObject(value, context);
  return {
    userId: requiredStringField(json, 'userId', context),
  };
}

export function readReceiptMembersPageFromJson(value: unknown): ReadReceiptMembersPage {
  const context = 'ReadReceiptMembersPage';
  const json = coreObject(value, context);
  return {
    conversationId: requiredStringField(json, 'conversationId', context),
    serverMsgId: requiredStringField(json, 'serverMsgId', context),
    available: coreBoolean(json.available, `${context}.available`),
    ...(json.summary == null ? {} : { summary: messageReadSummaryFromJson(json.summary) }),
    userIds: requiredStringList(json.userIds, 'userIds', context),
    ...(json.nextCursor == null ? {} : { nextCursor: requiredStringField(json, 'nextCursor', context) }),
    hasMore: coreBoolean(json.hasMore, `${context}.hasMore`),
  };
}
