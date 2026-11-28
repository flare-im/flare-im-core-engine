use super::*;

#[test]
fn build_upload_parts_respects_part_boundaries() {
    let manifest = MediaUploadManifestVo {
        local_upload_id: "local-upload-1".to_string(),
        remote_upload_id: None,
        file_id: None,
        storage_upload_id: None,
        tenant_id: String::new(),
        user_id: "u1".to_string(),
        source_kind: UploadSourceKind::StableFile,
        source_locator: "/tmp/demo.bin".to_string(),
        file_name: "demo.bin".to_string(),
        mime_type: "application/octet-stream".to_string(),
        file_size: 10,
        part_size: 4,
        total_parts: 3,
        transport_kind: Some(DirectUploadTransportKindVo::MultipartPut),
        bucket: None,
        object_key: None,
        upload_url: None,
        file_fingerprint: "fp".to_string(),
        head_tail_sha256: "ht".to_string(),
        full_sha256: None,
        state: UploadManifestState::Uploading,
        last_error_code: None,
        last_error_message: None,
        expires_at_ms: None,
        created_at_ms: 0,
        updated_at_ms: 0,
    };

    let parts = build_upload_parts_from_manifest(&manifest);
    assert_eq!(parts.len(), 3);
    assert_eq!(
        (parts[0].part_number, parts[0].offset, parts[0].size),
        (1, 0, 4)
    );
    assert_eq!(
        (parts[1].part_number, parts[1].offset, parts[1].size),
        (2, 4, 4)
    );
    assert_eq!(
        (parts[2].part_number, parts[2].offset, parts[2].size),
        (3, 8, 2)
    );
}

#[test]
fn infer_mime_and_file_type_cover_common_media() {
    assert_eq!(infer_mime_type("photo.png"), "image/png");
    assert_eq!(infer_mime_type("clip.mp4"), "video/mp4");
    assert_eq!(infer_mime_type("voice.mp3"), "audio/mpeg");
    assert_eq!(infer_mime_type("report.pdf"), "application/pdf");
}
