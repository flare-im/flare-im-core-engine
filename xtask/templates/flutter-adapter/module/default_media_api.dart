part of '../default_flare_im_client.dart';

final class _DefaultMediaApi implements MediaApi {
  const _DefaultMediaApi(this._bridge);

  final NativeBridge _bridge;

  @override
  Future<AttachmentPlan> planAttachments(PlanAttachmentsRequest request) async {
    return attachmentPlanFromJson(await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.flareMediaPlanAttachments,
      {
        'candidates': request.candidates.map((candidate) => {
          'name': candidate.name,
          if (candidate.mimeType != null) 'mimeType': candidate.mimeType,
          'sizeBytes': candidate.sizeBytes,
          'headerBase64': candidate.headerBase64,
          'source': candidate.source.name,
        }).toList(growable: false),
      },
    ));
  }

  @override
  Future<CopyableImageResponse> copyableImage(CopyableImageRequest request) async {
    return copyableImageResponseFromJson(await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.flareMediaCopyableImage,
      {
        'messageId': request.messageId,
        if (request.imageIndex != null) 'imageIndex': request.imageIndex,
        if (request.quoted != null) 'quoted': request.quoted,
      },
    ));
  }

  @override
  Future<MediaSavePlanResponse> savePlan(SaveMessageMediaRequest request) async {
    return mediaSavePlanResponseFromJson(await _bridge.invoke<Map<String, Object?>>(NativeCallMap.mediaSavePlan, saveMessageMediaRequestToMap(request)));
  }

  @override
  Future<SaveMessageMediaResponse> saveMessageMedia(SaveMessageMediaRequest request) async {
    return saveMessageMediaResponseFromJson(await _bridge.invoke<Map<String, Object?>>(NativeCallMap.mediaSaveMessageMedia, saveMessageMediaRequestToMap(request)));
  }

  @override
  Future<MediaSavedKeyResponse> savedKey(MediaSavedKeyRequest request) async {
    return mediaSavedKeyResponseFromJson(await _bridge.invoke<Map<String, Object?>>(NativeCallMap.mediaSavedKey, mediaSavedKeyRequestToMap(request)));
  }

  @override
  Future<MediaUploadRecovery> uploadRecovery(MediaUploadRecoveryRequest request) async {
    return mediaUploadRecoveryFromJson(await _bridge.invoke<Map<String, Object?>>(NativeCallMap.mediaUploadRecovery, mediaUploadRecoveryRequestToMap(request)));
  }

  @override
  Future<MediaTransferCancellation> cancelUpload(MediaTransferRequest request) async {
    return mediaTransferCancellationFromJson(await _bridge.invoke<Map<String, Object?>>(NativeCallMap.mediaCancelUpload, mediaTransferRequestToMap(request)));
  }

  @override
  Future<MediaTransferCancellation> cancelTransfer(MediaTransferRequest request) async {
    return mediaTransferCancellationFromJson(await _bridge.invoke<Map<String, Object?>>(NativeCallMap.mediaCancelTransfer, mediaTransferRequestToMap(request)));
  }

  @override
  Future<MediaUploadResponse> uploadFile(Map<String, Object?> request) async {
    return mediaUploadResponseFromJson(await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.mediaUploadFile,
      request,
    ));
  }

  @override
  Future<MediaUploadResponse> uploadImage(Map<String, Object?> request) async {
    return mediaUploadResponseFromJson(await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.mediaUploadImage,
      request,
    ));
  }

  @override
  Future<MediaUploadResponse> uploadVideo(Map<String, Object?> request) async {
    return mediaUploadResponseFromJson(await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.mediaUploadVideo,
      request,
    ));
  }

  @override
  Future<MediaUploadResponse> uploadBytes(Map<String, Object?> request) async {
    return mediaUploadResponseFromJson(await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.mediaUploadBytes,
      request,
    ));
  }

  @override
  Future<DeleteMediaFileResponse> deleteFile(Map<String, Object?> request) async {
    return deleteMediaFileResponseFromJson(await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.mediaDeleteFile,
      request,
    ));
  }

  @override
  Future<MediaAccessUrl> resolveAttachment(Map<String, Object?> request) async {
    return mediaAccessUrlFromJson(await _bridge.invoke<Map<String, Object?>>(NativeCallMap.mediaResolveAttachment, request));
  }

  @override
  Future<MediaAccessUrl> getMediaUrl(Map<String, Object?> request) async {
    return mediaAccessUrlFromJson(await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.mediaGetUrl,
      request,
    ));
  }

  @override
  Future<MediaAccessUrl> getTempDownloadUrl(
    Map<String, Object?> request,
  ) async {
    return mediaAccessUrlFromJson(await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.mediaTempDownloadUrl,
      request,
    ));
  }

  @override
  Future<MediaResolvedAccess> resolveMediaAccess(
    Map<String, Object?> request,
  ) async {
    return mediaResolvedAccessFromJson(await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.mediaResolveAccess,
      request,
    ));
  }

  @override
  Future<MediaCacheEntry> cacheRemoteMedia(Map<String, Object?> request) async {
    return mediaCacheEntryFromJson(await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.mediaCacheRemote,
      request,
    ));
  }

  @override
  Future<MediaCacheWatchSnapshot> watchCache(WatchMediaCacheRequest request) async {
    final raw = await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.mediaWatchCache,
      {'url': request.url},
    );
    return mediaCacheWatchSnapshotFromJson(raw);
  }

  @override
  Future<MediaCacheCommitWait> waitCacheCommit(WaitMediaCacheCommitRequest request) async {
    final raw = await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.mediaWaitCacheCommit,
      {'subscriptionId': request.subscriptionId, 'afterRevision': request.afterRevision},
    );
    return mediaCacheCommitWaitFromJson(raw);
  }

  @override
  Future<CloseMediaCacheWatchResponse> closeCacheWatch(CloseMediaCacheWatchRequest request) async {
    final raw = await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.mediaCloseCacheWatch,
      {'subscriptionId': request.subscriptionId},
    );
    return closeMediaCacheWatchResponseFromJson(raw);
  }

  @override
  Future<MediaCacheStats> getMediaCacheStats() async {
    return mediaCacheStatsFromJson(await _bridge.invoke<Map<String, Object?>>(NativeCallMap.mediaCacheStats));
  }

  @override
  Future<void> setMediaCacheMaxBytes(Map<String, Object?> request) {
    return _bridge.invoke<void>(NativeCallMap.mediaSetCacheMaxBytes, request);
  }

  @override
  Future<void> setMediaCacheRoot(Map<String, Object?> request) {
    return _bridge.invoke<void>(NativeCallMap.mediaSetCacheRoot, request);
  }

  @override
  Future<void> clearMediaCache() =>
      _bridge.invoke<void>(NativeCallMap.mediaClearCache);

  @override
  Future<UserDownloadSubfolderResponse> getUserDownloadSubfolder() async {
    return userDownloadSubfolderResponseFromJson(await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.mediaUserDownloadGetSubfolder,
    ));
  }

  @override
  Future<void> setUserDownloadSubfolder(Map<String, Object?> request) {
    return _bridge.invoke<void>(
      NativeCallMap.mediaUserDownloadSetSubfolder,
      request,
    );
  }

  @override
  Future<UserDownloadSavedPathResponse> getUserDownloadSavedPath(
    Map<String, Object?> request,
  ) async {
    return userDownloadSavedPathResponseFromJson(await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.mediaUserDownloadGetSavedPath,
      request,
    ));
  }

  @override
  Future<void> deleteUserDownloadRecord(Map<String, Object?> request) {
    return _bridge.invoke<void>(
      NativeCallMap.mediaUserDownloadDeleteRecord,
      request,
    );
  }

  @override
  Future<UserDownloadDirectory> getUserDownloadDirectory() async {
    return userDownloadDirectoryFromJson(await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.mediaUserDownloadGetDirectory,
    ));
  }

  @override
  Future<UserDownloadDirectory> setUserDownloadDirectory(
    Map<String, Object?> request,
  ) async {
    return userDownloadDirectoryFromJson(await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.mediaUserDownloadSetDirectory,
      request,
    ));
  }

  @override
  Future<UserFileDownloadResult> downloadToUserDirectory(
    Map<String, Object?> request,
  ) async {
    return userFileDownloadResultFromJson(await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.mediaDownloadToUserDirectory,
      request,
    ));
  }

  @override
  Future<bool> cancelUserFileDownload(Map<String, Object?> request) {
    return _bridge.invoke<bool>(
      NativeCallMap.mediaCancelUserFileDownload,
      request,
    );
  }

  @override
  Future<UserDownloadSavedPathResponse> downloadFileToDownloads(
    Map<String, Object?> request,
  ) async {
    return userDownloadSavedPathResponseFromJson(await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.mediaDownloadFileToDownloads,
      request,
    ));
  }
}
