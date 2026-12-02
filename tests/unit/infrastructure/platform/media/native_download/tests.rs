use super::*;

#[test]
fn extension_follows_the_media_type() {
    assert_eq!(extension_for_mime("image/png"), Some("png"));
    assert_eq!(
        extension_for_mime("IMAGE/JPEG; charset=binary"),
        Some("jpg")
    );
    assert_eq!(extension_for_mime("video/quicktime"), Some("mov"));
    assert_eq!(extension_for_mime("application/octet-stream"), None);
}

#[test]
fn download_staging_path_is_unique_and_hidden_inside_the_target_directory() {
    let directory = Path::new("/tmp/flare");
    let first = download_temp_path(directory);
    let second = download_temp_path(directory);
    assert_eq!(first.parent(), Some(directory));
    assert_ne!(first, second);
    let name = first.file_name().unwrap().to_str().unwrap();
    assert!(name.starts_with('.'));
    assert!(name.ends_with(".flaredownload"));
}

#[test]
fn budget_rejects_declared_and_streamed_overflow() {
    assert!(check_budget(Some(11), 0, 0, 10).is_err());
    assert!(check_budget(None, 8, 3, 10).is_err());
    assert!(check_budget(Some(10), 7, 3, 10).is_ok());
}

#[tokio::test]
async fn writable_dir_is_created_and_probed() {
    let root = std::env::temp_dir().join(format!("flare-dl-{}", uuid::Uuid::new_v4().simple()));
    let dir = root.join("a").join("b");
    ensure_writable_dir(&dir).await.expect("writable");
    assert!(dir.is_dir());
    // 探测文件不留痕。
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    assert!(
        ensure_writable_dir(Path::new("relative/dir"))
            .await
            .is_err()
    );
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn copy_failure_leaves_no_partial_file() {
    let root = std::env::temp_dir().join(format!("flare-dl-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&root).unwrap();
    let src = root.join("src.bin");
    std::fs::write(&src, vec![7u8; 4096]).unwrap();
    let dest = root.join(".out.flaredownload");
    // 超出上限：必须失败且不留半截文件。
    assert!(copy_file_to(&src, &dest, 1024, None, None).await.is_err());
    assert!(!dest.exists());
    // 取消同理。
    let cancellation = CancellationToken::new();
    cancellation.cancel();
    assert!(
        copy_file_to(&src, &dest, u64::MAX, Some(&cancellation), None)
            .await
            .is_err()
    );
    assert!(!dest.exists());
    let ok = copy_file_to(&src, &dest, u64::MAX, None, None)
        .await
        .unwrap();
    assert_eq!(ok.size, 4096);
    let _ = std::fs::remove_dir_all(root);
}
