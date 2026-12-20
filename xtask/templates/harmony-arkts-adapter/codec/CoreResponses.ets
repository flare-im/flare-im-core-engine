// GENERATED. Do not edit by hand.
import { CreateClientResponse, MediaUploadResponse, DeleteMediaFileResponse, MediaAccessUrl, MediaResolvedAccess, MediaCacheEntry, MediaCacheStats, WatchMediaCacheRequest, WaitMediaCacheCommitRequest, CloseMediaCacheWatchRequest, MediaCacheWatchSnapshot, MediaCacheCommitWait, CloseMediaCacheWatchResponse, UserDownloadSubfolderResponse, UserDownloadSavedPathResponse, UserDownloadDirectory, UserFileDownloadResult, SdkVersion, FfiContractVersion, DataRootResponse, CurrentUserIdResponse, ReadReceiptMembersPage, MessageReadSummary } from '../../model';
import { FlareSdkException } from '../../bridge/FlareSdkException';
import { OpenedMessage } from '../../model';
import { AttachmentMessageKind, AttachmentPlan, AttachmentPlanMessage, AttachmentRejection, CopyableImageResponse } from '../../model';

function coreObject(value: Object | undefined, context: string): Record<string, Object> {
  if (value !== null && value !== undefined && typeof value === 'object' && !Array.isArray(value)) {
    return value as Record<string, Object>;
  }
  throw new FlareSdkException('invalidParameter', `${context} must be an object`, 'wire.decode');
}

function coreString(value: Object | undefined, name: string): string {
  if (typeof value === 'string') return value as string;
  throw new FlareSdkException('invalidParameter', `${name} must be a string`, 'wire.decode');
}

function coreInteger(value: Object | undefined, name: string, unsigned: boolean): number {
  if (typeof value === 'number' && Number.isSafeInteger(value as number) && (!unsigned || (value as number) >= 0)) {
    return value as number;
  }
  throw new FlareSdkException('invalidParameter', `${name} must be an exact integer`, 'wire.decode');
}

function coreBoolean(value: Object | undefined, name: string): boolean {
  if (typeof value === 'boolean') return value as boolean;
  throw new FlareSdkException('invalidParameter', `${name} must be a boolean`, 'wire.decode');
}

function coreStrings(value: Object | undefined, name: string): Array<string> {
  if (Array.isArray(value)) {
    return (value as Array<Object>).map((item: Object): string => coreString(item, name));
  }
  throw new FlareSdkException('invalidParameter', `${name} must be a string array`, 'wire.decode');
}

function attachmentArray(value: Object | undefined, name: string): Array<Object> {
  if (Array.isArray(value)) return value as Array<Object>;
  throw new FlareSdkException('invalidParameter', `${name} must be an array`, 'wire.decode');
}

function attachmentUInt32(value: Object | undefined, name: string): number {
  const index = coreInteger(value, name, true);
  if (index <= 0xffffffff) return index;
  throw new FlareSdkException('invalidParameter', `${name} exceeds UInt32`, 'wire.decode');
}

function attachmentPlanMessageFromJson(value: Object): AttachmentPlanMessage {
  const json = coreObject(value, 'AttachmentPlanMessage');
  const kind = json['kind'];
  if (kind !== AttachmentMessageKind.Video && kind !== AttachmentMessageKind.File) {
    throw new FlareSdkException('invalidParameter', 'AttachmentPlanMessage.kind must be video or file', 'wire.decode');
  }
  return {index: attachmentUInt32(json['index'], 'AttachmentPlanMessage.index'), kind};
}

function attachmentRejectionFromJson(value: Object): AttachmentRejection {
  const json = coreObject(value, 'AttachmentRejection');
  return {
    index: attachmentUInt32(json['index'], 'AttachmentRejection.index'),
    reasonCode: coreString(json['reasonCode'], 'AttachmentRejection.reasonCode'),
    limit: json['limit'] == null ? undefined : attachmentUInt32(json['limit'], 'AttachmentRejection.limit'),
  };
}

export function attachmentPlanFromJson(value: Object | undefined): AttachmentPlan {
  const json = coreObject(value, 'AttachmentPlan');
  return {
    album: attachmentArray(json['album'], 'AttachmentPlan.album')
      .map((item: Object): number => attachmentUInt32(item, 'AttachmentPlan.album')),
    messages: attachmentArray(json['messages'], 'AttachmentPlan.messages').map(attachmentPlanMessageFromJson),
    rejected: attachmentArray(json['rejected'], 'AttachmentPlan.rejected').map(attachmentRejectionFromJson),
  };
}

export function copyableImageResponseFromJson(value: Object | undefined): CopyableImageResponse {
  const json = coreObject(value, 'CopyableImageResponse');
  return {
    pngBase64: coreString(json['pngBase64'], 'CopyableImageResponse.pngBase64'),
    width: attachmentUInt32(json['width'], 'CopyableImageResponse.width'),
    height: attachmentUInt32(json['height'], 'CopyableImageResponse.height'),
  };
}

function coreReadSummary(value: Object | undefined): MessageReadSummary {
  const json = coreObject(value, 'MessageReadSummary');
  return {
    readCount: coreInteger(json['readCount'], 'MessageReadSummary.readCount', true),
    unreadCount: coreInteger(json['unreadCount'], 'MessageReadSummary.unreadCount', true),
    total: coreInteger(json['total'], 'MessageReadSummary.total', true),
  };
}

export function openedMessageFromJson(value: Object | undefined): OpenedMessage {
  const json = coreObject(value, 'OpenedMessage');
  return {
    expired: coreBoolean(json['expired'], 'OpenedMessage.expired'),
    text: json['text'] == null ? undefined : coreString(json['text'], 'OpenedMessage.text'),
    imageBase64: json['imageBase64'] == null ? undefined : coreString(json['imageBase64'], 'OpenedMessage.imageBase64'),
    firstTriggeredAt: json['firstTriggeredAt'] == null ? undefined : coreInteger(json['firstTriggeredAt'], 'OpenedMessage.firstTriggeredAt', true),
    expireAt: json['expireAt'] == null ? undefined : coreInteger(json['expireAt'], 'OpenedMessage.expireAt', true),
    remainingMs: coreInteger(json['remainingMs'], 'OpenedMessage.remainingMs', true),
  };
}

export function mediaUploadResponseFromJson(value: Object | undefined): MediaUploadResponse {
  const json = coreObject(value, 'MediaUploadResponse');
  const result: MediaUploadResponse = {
    fileId: coreString(json['fileId'], 'MediaUploadResponse.fileId'),
    fileName: coreString(json['fileName'], 'MediaUploadResponse.fileName'),
    mimeType: coreString(json['mimeType'], 'MediaUploadResponse.mimeType'),
    size: coreInteger(json['size'], 'MediaUploadResponse.size', false),
  };
  if (json['url'] !== undefined && json['url'] !== null) result.url = coreString(json['url'], 'MediaUploadResponse.url');
  if (json['cdnUrl'] !== undefined && json['cdnUrl'] !== null) result.cdnUrl = coreString(json['cdnUrl'], 'MediaUploadResponse.cdnUrl');
  return result;
}

export function deleteMediaFileResponseFromJson(value: Object | undefined): DeleteMediaFileResponse {
  const json = coreObject(value, 'DeleteMediaFileResponse');
  const result: DeleteMediaFileResponse = {
    deleted: coreBoolean(json['deleted'], 'DeleteMediaFileResponse.deleted'),
  };
  return result;
}

export function mediaAccessUrlFromJson(value: Object | undefined): MediaAccessUrl {
  const json = coreObject(value, 'MediaAccessUrl');
  const result: MediaAccessUrl = {
    url: coreString(json['url'], 'MediaAccessUrl.url'),
  };
  if (json['cdnUrl'] !== undefined && json['cdnUrl'] !== null) result.cdnUrl = coreString(json['cdnUrl'], 'MediaAccessUrl.cdnUrl');
  return result;
}

export function mediaResolvedAccessFromJson(value: Object | undefined): MediaResolvedAccess {
  const json = coreObject(value, 'MediaResolvedAccess');
  const result: MediaResolvedAccess = {
    source: coreString(json['source'], 'MediaResolvedAccess.source'),
  };
  if (json['localPath'] !== undefined && json['localPath'] !== null) result.localPath = coreString(json['localPath'], 'MediaResolvedAccess.localPath');
  if (json['remote'] !== undefined && json['remote'] !== null) result.remote = mediaAccessUrlFromJson(json['remote']);
  return result;
}

export function mediaCacheEntryFromJson(value: Object | undefined): MediaCacheEntry {
  const json = coreObject(value, 'MediaCacheEntry');
  const result: MediaCacheEntry = {
    fileId: coreString(json['fileId'], 'MediaCacheEntry.fileId'),
    localPath: coreString(json['localPath'], 'MediaCacheEntry.localPath'),
    mimeType: coreString(json['mimeType'], 'MediaCacheEntry.mimeType'),
    sizeBytes: coreInteger(json['sizeBytes'], 'MediaCacheEntry.sizeBytes', false),
    updatedAtMs: coreInteger(json['updatedAtMs'], 'MediaCacheEntry.updatedAtMs', false),
  };
  return result;
}

export function watchMediaCacheRequestToMap(request: WatchMediaCacheRequest): Record<string, Object> {
  return {url: request.url};
}

export function waitMediaCacheCommitRequestToMap(request: WaitMediaCacheCommitRequest): Record<string, Object> {
  return {subscriptionId: request.subscriptionId, afterRevision: request.afterRevision};
}

export function closeMediaCacheWatchRequestToMap(request: CloseMediaCacheWatchRequest): Record<string, Object> {
  return {subscriptionId: request.subscriptionId};
}

export function mediaCacheWatchSnapshotFromJson(value: Object | undefined): MediaCacheWatchSnapshot {
  const json = coreObject(value, 'MediaCacheWatchSnapshot');
  const result: MediaCacheWatchSnapshot = {
    subscriptionId: coreString(json['subscriptionId'], 'MediaCacheWatchSnapshot.subscriptionId'),
    sessionGeneration: coreString(json['sessionGeneration'], 'MediaCacheWatchSnapshot.sessionGeneration'),
    mediaKey: coreString(json['mediaKey'], 'MediaCacheWatchSnapshot.mediaKey'),
    revision: coreString(json['revision'], 'MediaCacheWatchSnapshot.revision'),
  };
  if (json['entry'] !== undefined && json['entry'] !== null) {
    result.entry = mediaCacheEntryFromJson(json['entry']);
  }
  return result;
}

export function mediaCacheCommitWaitFromJson(value: Object | undefined): MediaCacheCommitWait {
  const json = coreObject(value, 'MediaCacheCommitWait');
  const result: MediaCacheCommitWait = {};
  if (json['snapshot'] !== undefined && json['snapshot'] !== null) {
    result.snapshot = mediaCacheWatchSnapshotFromJson(json['snapshot']);
  }
  return result;
}

export function closeMediaCacheWatchResponseFromJson(value: Object | undefined): CloseMediaCacheWatchResponse {
  const json = coreObject(value, 'CloseMediaCacheWatchResponse');
  return { closed: coreBoolean(json['closed'], 'CloseMediaCacheWatchResponse.closed') };
}

export function mediaCacheStatsFromJson(value: Object | undefined): MediaCacheStats {
  const json = coreObject(value, 'MediaCacheStats');
  const result: MediaCacheStats = {
    effectiveRoot: coreString(json['effectiveRoot'], 'MediaCacheStats.effectiveRoot'),
    defaultRoot: coreString(json['defaultRoot'], 'MediaCacheStats.defaultRoot'),
    maxBytes: coreInteger(json['maxBytes'], 'MediaCacheStats.maxBytes', true),
    maxBytesIsDefault: coreBoolean(json['maxBytesIsDefault'], 'MediaCacheStats.maxBytesIsDefault'),
    totalBytes: coreInteger(json['totalBytes'], 'MediaCacheStats.totalBytes', false),
    entryCount: coreInteger(json['entryCount'], 'MediaCacheStats.entryCount', false),
  };
  if (json['cacheApiAvailable'] !== undefined && json['cacheApiAvailable'] !== null) result.cacheApiAvailable = coreBoolean(json['cacheApiAvailable'], 'MediaCacheStats.cacheApiAvailable');
  return result;
}

export function userDownloadSubfolderResponseFromJson(value: Object | undefined): UserDownloadSubfolderResponse {
  const json = coreObject(value, 'UserDownloadSubfolderResponse');
  const result: UserDownloadSubfolderResponse = {
    subfolder: coreString(json['subfolder'], 'UserDownloadSubfolderResponse.subfolder'),
  };
  return result;
}

export function userDownloadSavedPathResponseFromJson(value: Object | undefined): UserDownloadSavedPathResponse {
  const json = coreObject(value, 'UserDownloadSavedPathResponse');
  const result: UserDownloadSavedPathResponse = {

  };
  if (json['path'] !== undefined && json['path'] !== null) result.path = coreString(json['path'], 'UserDownloadSavedPathResponse.path');
  return result;
}

export function userDownloadDirectoryFromJson(value: Object | undefined): UserDownloadDirectory {
  const json = coreObject(value, 'UserDownloadDirectory');
  const result: UserDownloadDirectory = {
    directory: coreString(json['directory'], 'UserDownloadDirectory.directory'),
    defaultDirectory: coreString(json['defaultDirectory'], 'UserDownloadDirectory.defaultDirectory'),
    isCustom: coreBoolean(json['isCustom'], 'UserDownloadDirectory.isCustom'),
    subfolder: coreString(json['subfolder'], 'UserDownloadDirectory.subfolder'),
  };
  if (json['customDirectory'] !== undefined && json['customDirectory'] !== null) result.customDirectory = coreString(json['customDirectory'], 'UserDownloadDirectory.customDirectory');
  return result;
}

export function userFileDownloadResultFromJson(value: Object | undefined): UserFileDownloadResult {
  const json = coreObject(value, 'UserFileDownloadResult');
  const result: UserFileDownloadResult = {
    path: coreString(json['path'], 'UserFileDownloadResult.path'),
    directory: coreString(json['directory'], 'UserFileDownloadResult.directory'),
    fileName: coreString(json['fileName'], 'UserFileDownloadResult.fileName'),
    sizeBytes: coreInteger(json['sizeBytes'], 'UserFileDownloadResult.sizeBytes', true),
    fromCache: coreBoolean(json['fromCache'], 'UserFileDownloadResult.fromCache'),
    downloadKey: coreString(json['downloadKey'], 'UserFileDownloadResult.downloadKey'),
  };
  return result;
}

export function sdkVersionFromJson(value: Object | undefined): SdkVersion {
  const json = coreObject(value, 'SdkVersion');
  const result: SdkVersion = {
    version: coreString(json['version'], 'SdkVersion.version'),
  };
  if (json['runtime'] !== undefined && json['runtime'] !== null) result.runtime = coreString(json['runtime'], 'SdkVersion.runtime');
  return result;
}

export function ffiContractVersionFromJson(value: Object | undefined): FfiContractVersion {
  const json = coreObject(value, 'FfiContractVersion');
  const result: FfiContractVersion = {
    version: coreString(json['version'], 'FfiContractVersion.version'),
  };
  return result;
}

export function dataRootResponseFromJson(value: Object | undefined): DataRootResponse {
  const json = coreObject(value, 'DataRootResponse');
  const result: DataRootResponse = {
    dataRoot: coreString(json['dataRoot'], 'DataRootResponse.dataRoot'),
  };
  if (json['developmentMode'] !== undefined && json['developmentMode'] !== null) result.developmentMode = coreBoolean(json['developmentMode'], 'DataRootResponse.developmentMode');
  if (json['appId'] !== undefined && json['appId'] !== null) result.appId = coreString(json['appId'], 'DataRootResponse.appId');
  return result;
}

export function currentUserIdResponseFromJson(value: Object | undefined): CurrentUserIdResponse {
  const json = coreObject(value, 'CurrentUserIdResponse');
  const result: CurrentUserIdResponse = {
    userId: coreString(json['userId'], 'CurrentUserIdResponse.userId'),
  };
  return result;
}

export function readReceiptMembersPageFromJson(value: Object | undefined): ReadReceiptMembersPage {
  const json = coreObject(value, 'ReadReceiptMembersPage');
  const result: ReadReceiptMembersPage = {
    conversationId: coreString(json['conversationId'], 'ReadReceiptMembersPage.conversationId'),
    serverMsgId: coreString(json['serverMsgId'], 'ReadReceiptMembersPage.serverMsgId'),
    available: coreBoolean(json['available'], 'ReadReceiptMembersPage.available'),
    userIds: coreStrings(json['userIds'], 'ReadReceiptMembersPage.userIds'),
    hasMore: coreBoolean(json['hasMore'], 'ReadReceiptMembersPage.hasMore'),
  };
  if (json['summary'] !== undefined && json['summary'] !== null) result.summary = coreReadSummary(json['summary']);
  if (json['nextCursor'] !== undefined && json['nextCursor'] !== null) result.nextCursor = coreString(json['nextCursor'], 'ReadReceiptMembersPage.nextCursor');
  return result;
}

export function createClientResponseFromJson(value: Object | undefined): CreateClientResponse {
  const json = coreObject(value, 'CreateClientResponse');
  return { handle: coreInteger(json['handle'], 'CreateClientResponse.handle', true) };
}
