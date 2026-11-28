use super::*;

impl MediaService {
    pub(super) async fn upload_via_direct_session(
        &self,
        path: &Path,
        file_name: String,
        mime_type: String,
        size: i64,
        options: UploadOptions,
        on_progress: Option<&UploadProgressCallback>,
    ) -> Result<UploadedMedia> {
        let user_id = self.current_user_id.read().await.clone();
        let file_type = infer_file_type(&mime_type);
        let source_locator = path.to_string_lossy().to_string();
        let (file_fingerprint, head_tail_sha256, full_sha256) =
            compute_file_fingerprints(path).await?;
        let file_fingerprint = bind_upload_purpose(file_fingerprint, options.purpose);

        let mut manifest = if let Some(store) = &self.upload_manifest_store {
            if let Some(existing) = store
                .find_active_manifest(&source_locator, &file_fingerprint)
                .await?
            {
                existing
            } else {
                self.new_manifest(NewUploadManifest {
                    user_id: &user_id,
                    source_locator: &source_locator,
                    file_name: &file_name,
                    mime_type: &mime_type,
                    file_size: size as u64,
                    file_fingerprint: &file_fingerprint,
                    head_tail_sha256: &head_tail_sha256,
                    full_sha256: full_sha256.clone(),
                })
            }
        } else {
            self.new_manifest(NewUploadManifest {
                user_id: &user_id,
                source_locator: &source_locator,
                file_name: &file_name,
                mime_type: &mime_type,
                file_size: size as u64,
                file_fingerprint: &file_fingerprint,
                head_tail_sha256: &head_tail_sha256,
                full_sha256: full_sha256.clone(),
            })
        };

        if manifest.remote_upload_id.is_none() {
            emit_progress(
                on_progress,
                UploadProgress {
                    file_name: file_name.clone(),
                    upload_id: manifest.local_upload_id.clone(),
                    phase: UploadPhase::Preparing,
                    uploaded_bytes: 0,
                    total_bytes: size as u64,
                    chunk_index: None,
                    total_chunks: None,
                },
            );
            let headers = self.build_control_headers(&manifest.local_upload_id);
            let req = InitiateDirectUploadHttpRequest {
                metadata: build_upload_metadata(
                    file_name.clone(),
                    mime_type.clone(),
                    size,
                    file_type,
                    manifest.local_upload_id.clone(),
                    user_id.clone(),
                    options.purpose,
                ),
                desired_part_size: i64::try_from(options.chunk_size)
                    .map_err(|_| CoreSdkError::general_error("invalid part size"))?,
                file_fingerprint: file_fingerprint.clone(),
                head_tail_sha256: head_tail_sha256.clone(),
                full_sha256: full_sha256.clone().unwrap_or_default(),
            };
            let body: HttpApiResponse<InitiateDirectUploadHttpResponse> = self
                .http
                .post_with_headers("/api/v1/medias/uploads/initiate", &req, &headers)
                .await?;
            let init = unwrap_api_response(body, "initiate direct upload")?;
            if !init.success {
                return Err(CoreSdkError::localized(
                    ErrorCode::GeneralError,
                    init.error_message
                        .unwrap_or_else(|| "initiate direct upload failed".to_string()),
                ));
            }
            manifest.remote_upload_id = Some(init.upload_id.clone());
            manifest.file_id = Some(init.file_id.clone());
            manifest.storage_upload_id = init.storage_upload_id.clone();
            manifest.transport_kind = Some(match init.transport_kind {
                DirectUploadTransportKindHttp::SinglePut => DirectUploadTransportKindVo::SinglePut,
                DirectUploadTransportKindHttp::MultipartPut => {
                    DirectUploadTransportKindVo::MultipartPut
                }
            });
            manifest.bucket = Some(init.bucket.clone());
            manifest.object_key = Some(init.object_key.clone());
            manifest.upload_url = init.upload_url.clone();
            manifest.part_size = u32::try_from(init.part_size.max(1)).unwrap_or(u32::MAX);
            manifest.total_parts = init.total_parts.max(1);
            manifest.state = UploadManifestState::Uploading;
            manifest.updated_at_ms = now_ms();
            if let Some(store) = &self.upload_manifest_store {
                store.upsert_manifest(&manifest).await?;
                if manifest.transport_kind == Some(DirectUploadTransportKindVo::MultipartPut) {
                    let parts = build_upload_parts_from_manifest(&manifest);
                    store
                        .replace_parts(&manifest.local_upload_id, &parts)
                        .await?;
                }
            }
        }

        match manifest
            .transport_kind
            .clone()
            .unwrap_or(DirectUploadTransportKindVo::SinglePut)
        {
            DirectUploadTransportKindVo::SinglePut => {
                let upload_url = manifest.upload_url.clone().ok_or_else(|| {
                    CoreSdkError::localized(
                        ErrorCode::GeneralError,
                        "single put upload_url missing in upload manifest",
                    )
                })?;
                emit_progress(
                    on_progress,
                    UploadProgress {
                        file_name: file_name.clone(),
                        upload_id: manifest.remote_upload_id.clone().unwrap_or_default(),
                        phase: UploadPhase::Uploading,
                        uploaded_bytes: 0,
                        total_bytes: size as u64,
                        chunk_index: Some(0),
                        total_chunks: Some(1),
                    },
                );
                let mut put_headers = HashMap::new();
                put_headers.insert("Content-Type".to_string(), mime_type.clone());
                let on_sent = single_put_progress(
                    on_progress,
                    &file_name,
                    &manifest.remote_upload_id.clone().unwrap_or_default(),
                    size as u64,
                );
                let _ = self
                    .http
                    .put_file_full_url_with_progress(
                        &upload_url,
                        path,
                        size as u64,
                        &put_headers,
                        on_sent,
                    )
                    .await?;
                emit_progress(
                    on_progress,
                    UploadProgress {
                        file_name: file_name.clone(),
                        upload_id: manifest.remote_upload_id.clone().unwrap_or_default(),
                        phase: UploadPhase::Completing,
                        uploaded_bytes: size as u64,
                        total_bytes: size as u64,
                        chunk_index: Some(0),
                        total_chunks: Some(1),
                    },
                );
            }
            DirectUploadTransportKindVo::MultipartPut => {
                let upload_id = manifest.remote_upload_id.clone().ok_or_else(|| {
                    CoreSdkError::localized(ErrorCode::GeneralError, "remote_upload_id missing")
                })?;
                let headers = self.build_control_headers(&upload_id);
                let status_body: HttpApiResponse<GetDirectUploadStatusHttpResponse> = self
                    .http
                    .get_with_headers(
                        "/api/v1/medias/uploads/status",
                        Some(&HashMap::from([(
                            "upload_id".to_string(),
                            upload_id.clone(),
                        )])),
                        &headers,
                    )
                    .await?;
                let status = unwrap_api_response(status_body, "get direct upload status")?;

                let mut parts = if let Some(store) = &self.upload_manifest_store {
                    let existing = store.list_parts(&manifest.local_upload_id).await?;
                    if existing.is_empty() {
                        let generated = build_upload_parts_from_manifest(&manifest);
                        store
                            .replace_parts(&manifest.local_upload_id, &generated)
                            .await?;
                        generated
                    } else {
                        existing
                    }
                } else {
                    build_upload_parts_from_manifest(&manifest)
                };

                for server_part in status.uploaded_parts {
                    if let Some(part) = parts
                        .iter_mut()
                        .find(|part| part.part_number == server_part.part_number)
                    {
                        part.uploaded = true;
                        part.etag = Some(server_part.etag);
                    }
                }

                let missing_parts = parts
                    .iter()
                    .filter(|part| !part.uploaded)
                    .map(|part| part.part_number)
                    .collect::<Vec<_>>();

                if !missing_parts.is_empty() {
                    let presign_body: HttpApiResponse<PresignDirectUploadPartsHttpResponse> = self
                        .http
                        .post_with_headers(
                            "/api/v1/medias/uploads/presign-parts",
                            &PresignDirectUploadPartsHttpRequest {
                                upload_id: upload_id.clone(),
                                part_numbers: missing_parts.clone(),
                                expires_in: 3600,
                            },
                            &headers,
                        )
                        .await?;
                    let presigned =
                        unwrap_api_response(presign_body, "presign direct upload parts")?;
                    let presigned_map = presigned
                        .parts
                        .into_iter()
                        .map(|part| (part.part_number, part))
                        .collect::<HashMap<_, _>>();

                    let mut uploaded_bytes = parts
                        .iter()
                        .filter(|part| part.uploaded)
                        .map(|part| part.size)
                        .sum::<u64>();

                    let upload_path = Arc::new(path.to_path_buf());
                    let upload_jobs = parts
                        .iter()
                        .filter(|part| !part.uploaded)
                        .map(|part| {
                            let presigned_part = presigned_map
                                .get(&part.part_number)
                                .cloned()
                                .ok_or_else(|| {
                                    CoreSdkError::general_error(
                                        "missing presigned url for upload part",
                                    )
                                })?;
                            Ok((part.clone(), presigned_part))
                        })
                        .collect::<Result<Vec<_>>>()?;
                    let mut upload_stream = futures_util::stream::iter(
                        upload_jobs.into_iter().map(|(part, presigned_part)| {
                            let http = self.http.clone();
                            let upload_path = Arc::clone(&upload_path);
                            async move {
                                let data =
                                    read_part_bytes(upload_path.as_path(), part.offset, part.size)
                                        .await?;
                                let sha256 = hex::encode(Sha256::digest(&data));
                                let headers_map = http
                                    .put_bytes_full_url(
                                        &presigned_part.upload_url,
                                        &data,
                                        &presigned_part.headers,
                                    )
                                    .await?;
                                let etag = headers_map
                                    .get("etag")
                                    .cloned()
                                    .or_else(|| headers_map.get("ETag").cloned())
                                    .ok_or_else(|| {
                                        CoreSdkError::general_error(
                                            "object storage response missing ETag",
                                        )
                                    })?;
                                Ok::<UploadedDirectPart, CoreSdkError>(UploadedDirectPart {
                                    part_number: part.part_number,
                                    size: part.size,
                                    sha256,
                                    etag,
                                })
                            }
                        }),
                    )
                    .buffer_unordered(MAX_CONCURRENT_DIRECT_UPLOAD_PARTS);

                    let mut uploaded_parts = Vec::new();
                    while let Some(result) = upload_stream.next().await {
                        let uploaded_part = result?;
                        uploaded_bytes = uploaded_bytes.saturating_add(uploaded_part.size);
                        emit_progress(
                            on_progress,
                            UploadProgress {
                                file_name: file_name.clone(),
                                upload_id: upload_id.clone(),
                                phase: UploadPhase::Uploading,
                                uploaded_bytes,
                                total_bytes: size as u64,
                                chunk_index: Some(uploaded_part.part_number - 1),
                                total_chunks: Some(manifest.total_parts),
                            },
                        );
                        uploaded_parts.push(uploaded_part);
                    }

                    if !uploaded_parts.is_empty() {
                        let commit_parts = uploaded_parts
                            .iter()
                            .map(|part| UploadedPartInfoHttp {
                                part_number: part.part_number,
                                etag: part.etag.clone(),
                                size: part.size as i64,
                                sha256: Some(part.sha256.clone()),
                            })
                            .collect::<Vec<_>>();
                        let commit_body: HttpApiResponse<CommitDirectUploadPartsHttpResponse> =
                            self.http
                                .post_with_headers(
                                    "/api/v1/medias/uploads/commit-parts",
                                    &CommitDirectUploadPartsHttpRequest {
                                        upload_id: upload_id.clone(),
                                        parts: commit_parts,
                                    },
                                    &headers,
                                )
                                .await?;
                        let _ = unwrap_api_response(commit_body, "commit direct upload parts")?;

                        let uploaded_map = uploaded_parts
                            .into_iter()
                            .map(|part| (part.part_number, part))
                            .collect::<HashMap<_, _>>();
                        for part in parts.iter_mut().filter(|part| !part.uploaded) {
                            if let Some(uploaded) = uploaded_map.get(&part.part_number) {
                                part.uploaded = true;
                                part.sha256 = uploaded.sha256.clone();
                                part.etag = Some(uploaded.etag.clone());
                            }
                        }
                    }
                }
                if let Some(store) = &self.upload_manifest_store {
                    store
                        .replace_parts(&manifest.local_upload_id, &parts)
                        .await?;
                }
            }
        }

        let upload_id = manifest.remote_upload_id.clone().ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::GeneralError,
                "remote_upload_id missing for complete",
            )
        })?;
        let headers = self.build_control_headers(&upload_id);
        let complete_body: HttpApiResponse<UploadFileHttpResponse> = self
            .http
            .post_with_headers(
                "/api/v1/medias/uploads/complete",
                &CompleteDirectUploadHttpRequest {
                    upload_id: upload_id.clone(),
                },
                &headers,
            )
            .await?;
        let data = unwrap_api_response(complete_body, "complete direct upload")?;
        if !data.success {
            return Err(CoreSdkError::localized(
                ErrorCode::GeneralError,
                data.error_message
                    .unwrap_or_else(|| "complete direct upload failed".to_string()),
            ));
        }

        if let Some(store) = &self.upload_manifest_store {
            store.delete_manifest(&manifest.local_upload_id).await?;
        }

        emit_progress(
            on_progress,
            UploadProgress {
                file_name: file_name.clone(),
                upload_id,
                phase: UploadPhase::Finished,
                uploaded_bytes: size as u64,
                total_bytes: size as u64,
                chunk_index: None,
                total_chunks: Some(manifest.total_parts.max(1)),
            },
        );

        Ok(upload_file_to_uploaded_media(
            data, file_name, mime_type, size,
        ))
    }
}
