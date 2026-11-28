use super::*;

#[test]
fn builds_upload_parts_with_exact_offsets_and_tail_size() {
    let parts = build_upload_parts(10, 4, 3, "upload-1");

    assert_eq!(parts.len(), 3);
    assert_eq!(
        parts
            .iter()
            .map(|part| (part.part_number, part.offset, part.size))
            .collect::<Vec<_>>(),
        vec![(1, 0, 4), (2, 4, 4), (3, 8, 2)]
    );
    assert!(parts.iter().all(|part| part.local_upload_id == "upload-1"));
}

#[test]
fn builds_upload_parts_from_manifest() {
    let manifest = MediaUploadManifestVo {
        local_upload_id: "manifest-1".to_string(),
        remote_upload_id: None,
        file_id: None,
        storage_upload_id: None,
        tenant_id: "0".to_string(),
        user_id: "u1".to_string(),
        source_kind: crate::domain::UploadSourceKind::StableFile,
        source_locator: "/tmp/a.bin".to_string(),
        file_name: "a.bin".to_string(),
        mime_type: "application/octet-stream".to_string(),
        file_size: 9,
        part_size: 4,
        total_parts: 3,
        transport_kind: None,
        bucket: None,
        object_key: None,
        upload_url: None,
        file_fingerprint: "fp".to_string(),
        head_tail_sha256: "ht".to_string(),
        full_sha256: None,
        state: crate::domain::UploadManifestState::Initiating,
        last_error_code: None,
        last_error_message: None,
        expires_at_ms: None,
        created_at_ms: 1,
        updated_at_ms: 1,
    };

    let parts = build_upload_parts_from_manifest(&manifest);

    assert_eq!(
        parts
            .iter()
            .map(|part| (
                part.local_upload_id.as_str(),
                part.part_number,
                part.offset,
                part.size
            ))
            .collect::<Vec<_>>(),
        vec![
            ("manifest-1", 1, 0, 4),
            ("manifest-1", 2, 4, 4),
            ("manifest-1", 3, 8, 1)
        ]
    );
}

#[test]
fn computes_stable_byte_upload_fingerprints() {
    let (fingerprint_a, head_tail_a, full_a) = compute_bytes_fingerprints(b"flare-bytes");
    let (fingerprint_b, head_tail_b, full_b) = compute_bytes_fingerprints(b"flare-bytes");

    assert_eq!(fingerprint_a, fingerprint_b);
    assert_eq!(head_tail_a, head_tail_b);
    assert_eq!(full_a, full_b);
    assert_eq!(full_a.as_deref().map(str::len), Some(64));
}

#[test]
fn infers_core_media_file_type_from_mime() {
    assert_eq!(infer_file_type("image/png"), 1);
    assert_eq!(infer_file_type("video/mp4"), 2);
    assert_eq!(infer_file_type("audio/mpeg"), 3);
    assert_eq!(infer_file_type("application/pdf"), 4);
    assert_eq!(infer_file_type("application/octet-stream"), 4);
    assert_eq!(infer_file_type("model/gltf+json"), 5);
}
