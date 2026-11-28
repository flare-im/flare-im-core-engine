use super::{DownloadManifestState, MediaDownloadManifestVo, MediaDownloadPartVo};

fn manifest() -> MediaDownloadManifestVo {
    MediaDownloadManifestVo {
        download_id: "download-1".to_string(),
        file_id: "file-1".to_string(),
        tenant_id: "tenant-1".to_string(),
        user_id: "user-1".to_string(),
        file_name: "image.jpg".to_string(),
        mime_type: "image/jpeg".to_string(),
        file_size: 10,
        part_size: 5,
        total_parts: 2,
        content_sha256: None,
        state: DownloadManifestState::Downloading,
        local_temp_path: "/tmp/file-1.part".to_string(),
        local_final_path: None,
        last_error_code: None,
        last_error_message: None,
        expires_at_ms: None,
        created_at_ms: 1,
        updated_at_ms: 1,
    }
}

#[test]
fn download_part_progress_is_monotonic_and_resumable() {
    let mut part = MediaDownloadPartVo {
        download_id: "download-1".to_string(),
        part_number: 1,
        offset: 5,
        size: 5,
        sha256: None,
        downloaded_bytes: 0,
    };

    assert!(part.record_progress(3));
    assert_eq!(part.resume_offset(), 8);

    assert!(!part.record_progress(2));
    assert_eq!(part.downloaded_bytes, 3);
    assert_eq!(part.resume_offset(), 8);

    assert!(part.record_progress(99));
    assert_eq!(part.downloaded_bytes, 5);
    assert!(part.is_complete());
}

#[test]
fn manifest_resumes_from_first_incomplete_part() {
    let manifest = manifest();
    let parts = vec![
        MediaDownloadPartVo::completed("download-1", 0, 0, 5, None),
        MediaDownloadPartVo::partial("download-1", 1, 5, 5, 2, None),
    ];

    assert_eq!(manifest.completed_bytes(&parts), 7);
    assert_eq!(manifest.next_resume_offset(&parts), 7);
}

#[test]
fn manifest_completes_only_when_all_parts_complete() {
    let mut manifest = manifest();
    let parts = vec![
        MediaDownloadPartVo::completed("download-1", 0, 0, 5, None),
        MediaDownloadPartVo::partial("download-1", 1, 5, 5, 4, None),
    ];

    assert!(!manifest.mark_completed_if_ready(&parts, "/downloads/image.jpg", 20));
    assert_eq!(manifest.state, DownloadManifestState::Downloading);

    let parts = vec![
        MediaDownloadPartVo::completed("download-1", 0, 0, 5, None),
        MediaDownloadPartVo::completed("download-1", 1, 5, 5, None),
    ];

    assert!(manifest.mark_completed_if_ready(&parts, "/downloads/image.jpg", 21));
    assert_eq!(manifest.state, DownloadManifestState::Completed);
    assert_eq!(
        manifest.local_final_path.as_deref(),
        Some("/downloads/image.jpg")
    );
}
