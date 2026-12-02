use super::*;

impl MediaService {
    pub(super) async fn upload_bytes_direct(
        &self,
        bytes: &[u8],
        file_name: String,
        mime_type: String,
        options: UploadOptions,
        on_progress: Option<&UploadProgressCallback>,
    ) -> Result<UploadedMedia> {
        if file_name.trim().is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "upload_bytes requires file_name",
            ));
        }
        if mime_type.trim().is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "upload_bytes requires mime_type",
            ));
        }
        let size = i64::try_from(bytes.len())
            .map_err(|_| CoreSdkError::general_error("upload payload too large"))?;
        let init = self
            .initiate_bytes_upload(bytes, &file_name, &mime_type, size, &options, on_progress)
            .await?;

        let upload_id = init.upload_id.clone();
        match init.transport_kind {
            DirectUploadTransportKindHttp::SinglePut => {
                let upload_url = init.upload_url.clone().ok_or_else(|| {
                    CoreSdkError::localized(
                        ErrorCode::GeneralError,
                        "single put upload_url missing",
                    )
                })?;
                emit_progress(
                    on_progress,
                    UploadProgress {
                        file_name: file_name.clone(),
                        upload_id: upload_id.clone(),
                        phase: UploadPhase::Uploading,
                        uploaded_bytes: 0,
                        total_bytes: bytes.len() as u64,
                        chunk_index: Some(0),
                        total_chunks: Some(1),
                    },
                );
                let mut put_headers = HashMap::new();
                put_headers.insert("Content-Type".to_string(), mime_type.clone());
                let on_sent =
                    single_put_progress(on_progress, &file_name, &upload_id, bytes.len() as u64);
                self.http
                    .put_bytes_full_url_with_progress(&upload_url, bytes, &put_headers, on_sent)
                    .await?;
            }
            DirectUploadTransportKindHttp::MultipartPut => {
                self.upload_multipart_bytes(
                    bytes,
                    &upload_id,
                    &file_name,
                    init.part_size.max(1) as u64,
                    init.total_parts.max(1),
                    on_progress,
                )
                .await?;
            }
        }

        emit_progress(
            on_progress,
            UploadProgress {
                file_name: file_name.clone(),
                upload_id: upload_id.clone(),
                phase: UploadPhase::Completing,
                uploaded_bytes: bytes.len() as u64,
                total_bytes: bytes.len() as u64,
                chunk_index: None,
                total_chunks: Some(init.total_parts.max(1)),
            },
        );

        let complete_body: HttpApiResponse<UploadFileHttpResponse> = self
            .http
            .post_with_headers(
                "/api/v1/medias/uploads/complete",
                &CompleteDirectUploadHttpRequest {
                    upload_id: upload_id.clone(),
                },
                &self.build_control_headers(&upload_id),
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

        emit_progress(
            on_progress,
            UploadProgress {
                file_name: file_name.clone(),
                upload_id,
                phase: UploadPhase::Finished,
                uploaded_bytes: bytes.len() as u64,
                total_bytes: bytes.len() as u64,
                chunk_index: None,
                total_chunks: Some(init.total_parts.max(1)),
            },
        );

        Ok(upload_file_to_uploaded_media(
            data, file_name, mime_type, size,
        ))
    }

    async fn initiate_bytes_upload(
        &self,
        bytes: &[u8],
        file_name: &str,
        mime_type: &str,
        size: i64,
        options: &UploadOptions,
        on_progress: Option<&UploadProgressCallback>,
    ) -> Result<InitiateDirectUploadHttpResponse> {
        let user_id = self.current_user_id.read().await.clone();
        let file_type = infer_file_type(mime_type);
        let (file_fingerprint, head_tail_sha256, full_sha256) = compute_bytes_fingerprints(bytes);
        let file_fingerprint = bind_upload_purpose(file_fingerprint, options.purpose);
        let local_upload_id = random_upload_id("native-bytes");

        emit_progress(
            on_progress,
            UploadProgress {
                file_name: file_name.to_owned(),
                upload_id: local_upload_id.clone(),
                phase: UploadPhase::Preparing,
                uploaded_bytes: 0,
                total_bytes: bytes.len() as u64,
                chunk_index: None,
                total_chunks: None,
            },
        );

        let headers = self.build_control_headers(&local_upload_id);
        let body: HttpApiResponse<InitiateDirectUploadHttpResponse> = self
            .http
            .post_with_headers(
                "/api/v1/medias/uploads/initiate",
                &InitiateDirectUploadHttpRequest {
                    metadata: build_upload_metadata(
                        file_name.to_owned(),
                        mime_type.to_owned(),
                        size,
                        file_type,
                        local_upload_id.clone(),
                        user_id,
                        options.purpose,
                    ),
                    desired_part_size: i64::try_from(options.chunk_size)
                        .map_err(|_| CoreSdkError::general_error("invalid part size"))?,
                    file_fingerprint,
                    head_tail_sha256,
                    full_sha256: full_sha256.unwrap_or_default(),
                },
                &headers,
            )
            .await?;
        let init = unwrap_api_response(body, "initiate direct upload")?;
        if !init.success {
            return Err(CoreSdkError::localized(
                ErrorCode::GeneralError,
                init.error_message
                    .unwrap_or_else(|| "initiate direct upload failed".to_string()),
            ));
        }
        Ok(init)
    }

    pub(super) async fn upload_multipart_bytes(
        &self,
        bytes: &[u8],
        upload_id: &str,
        file_name: &str,
        part_size: u64,
        total_parts: u32,
        on_progress: Option<&UploadProgressCallback>,
    ) -> Result<()> {
        let headers = self.build_control_headers(upload_id);
        let parts = self
            .read_direct_byte_parts(
                bytes.len() as u64,
                upload_id,
                part_size,
                total_parts,
                &headers,
            )
            .await?;

        let missing = parts
            .iter()
            .filter(|part| !part.uploaded)
            .map(|part| part.part_number)
            .collect::<Vec<_>>();
        if missing.is_empty() {
            return Ok(());
        }

        let presign_body: HttpApiResponse<PresignDirectUploadPartsHttpResponse> = self
            .http
            .post_with_headers(
                "/api/v1/medias/uploads/presign-parts",
                &PresignDirectUploadPartsHttpRequest {
                    upload_id: upload_id.to_string(),
                    part_numbers: missing,
                    expires_in: 3600,
                },
                &headers,
            )
            .await?;
        let presigned = unwrap_api_response(presign_body, "presign direct upload parts")?;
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
        let upload_jobs = parts
            .iter()
            .filter(|part| !part.uploaded)
            .map(|part| {
                let presigned_part =
                    presigned_map
                        .get(&part.part_number)
                        .cloned()
                        .ok_or_else(|| {
                            CoreSdkError::general_error("missing presigned url for upload part")
                        })?;
                Ok((part.clone(), presigned_part))
            })
            .collect::<Result<Vec<_>>>()?;
        let mut upload_stream =
            futures_util::stream::iter(upload_jobs.into_iter().map(|(part, presigned_part)| {
                let http = self.http.clone();
                let data = bytes[part.offset as usize..(part.offset + part.size) as usize].to_vec();
                async move {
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
                            CoreSdkError::general_error("object storage response missing ETag")
                        })?;
                    Ok::<UploadedDirectPart, CoreSdkError>(UploadedDirectPart {
                        part_number: part.part_number,
                        size: part.size,
                        sha256,
                        etag,
                    })
                }
            }))
            .buffer_unordered(MAX_CONCURRENT_DIRECT_UPLOAD_PARTS);

        let mut uploaded_parts = Vec::new();
        while let Some(result) = upload_stream.next().await {
            let uploaded_part = result?;
            uploaded_bytes = uploaded_bytes.saturating_add(uploaded_part.size);
            emit_progress(
                on_progress,
                UploadProgress {
                    file_name: file_name.to_string(),
                    upload_id: upload_id.to_string(),
                    phase: UploadPhase::Uploading,
                    uploaded_bytes,
                    total_bytes: bytes.len() as u64,
                    chunk_index: Some(uploaded_part.part_number - 1),
                    total_chunks: Some(total_parts),
                },
            );
            uploaded_parts.push(uploaded_part);
        }

        self.commit_direct_byte_parts(upload_id, uploaded_parts, &headers)
            .await
    }

    async fn commit_direct_byte_parts(
        &self,
        upload_id: &str,
        uploaded_parts: Vec<UploadedDirectPart>,
        headers: &HashMap<String, String>,
    ) -> Result<()> {
        if uploaded_parts.is_empty() {
            return Ok(());
        }
        let commit_parts = uploaded_parts
            .iter()
            .map(|part| UploadedPartInfoHttp {
                part_number: part.part_number,
                etag: part.etag.clone(),
                size: part.size as i64,
                sha256: Some(part.sha256.clone()),
            })
            .collect::<Vec<_>>();
        let commit_body: HttpApiResponse<CommitDirectUploadPartsHttpResponse> = self
            .http
            .post_with_headers(
                "/api/v1/medias/uploads/commit-parts",
                &CommitDirectUploadPartsHttpRequest {
                    upload_id: upload_id.to_string(),
                    parts: commit_parts,
                },
                headers,
            )
            .await?;
        let _ = unwrap_api_response(commit_body, "commit direct upload parts")?;
        Ok(())
    }

    async fn read_direct_byte_parts(
        &self,
        total_bytes: u64,
        upload_id: &str,
        part_size: u64,
        total_parts: u32,
        headers: &HashMap<String, String>,
    ) -> Result<Vec<crate::domain::MediaUploadPartVo>> {
        let status_body: HttpApiResponse<GetDirectUploadStatusHttpResponse> = self
            .http
            .get_with_headers(
                "/api/v1/medias/uploads/status",
                Some(&HashMap::from([(
                    "upload_id".to_string(),
                    upload_id.to_string(),
                )])),
                headers,
            )
            .await?;
        let status = unwrap_api_response(status_body, "get direct upload status")?;
        let mut parts = build_upload_parts(total_bytes, part_size, total_parts, upload_id);
        for server_part in status.uploaded_parts {
            if let Some(part) = parts
                .iter_mut()
                .find(|part| part.part_number == server_part.part_number)
            {
                part.uploaded = true;
                part.etag = Some(server_part.etag);
            }
        }
        Ok(parts)
    }
}
