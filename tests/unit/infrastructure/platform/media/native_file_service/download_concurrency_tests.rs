use super::*;
use std::time::Duration;

#[tokio::test]
async fn duplicate_download_preserves_cancellation_and_the_key_can_be_retried() {
    let f = fixture().await;
    let chosen = f.root.join("out");
    f.service
        .user_download_set_directory(Some(&chosen.to_string_lossy()))
        .await
        .unwrap();
    let stage = f.root.join("temporary");
    tokio::fs::create_dir(&stage).await.unwrap();
    let (progress, mut updates) = tokio::sync::mpsc::channel(4);
    let mut slow = request("stalled-file", "attachment.bin");
    slow.target_directory = Some(stage.to_string_lossy().into_owned());
    slow.on_progress = Some(Arc::new(move |update| {
        progress.try_send(update).unwrap();
    }));
    let service = f.service.clone();
    let download = tokio::spawn(async move { service.download_to_user_directory(slow).await });
    tokio::time::timeout(Duration::from_secs(2), async {
        updates.recv().await.unwrap();
        updates.recv().await.unwrap();
    })
    .await
    .unwrap();

    let duplicate = f
        .service
        .download_to_user_directory(request("stalled-file", "attachment.bin"))
        .await
        .unwrap_err();
    assert_eq!(duplicate.code(), Some(ErrorCode::InvalidParameter));
    assert!(f.service.cancel_user_file_download("stalled-file"));
    let cancelled = tokio::time::timeout(Duration::from_secs(2), download)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert_eq!(cancelled.code(), Some(ErrorCode::OperationFailed));
    assert!(!f.service.cancel_user_file_download("stalled-file"));
    assert!(leftovers(&chosen).is_empty());
    assert_eq!(std::fs::read_dir(&stage).unwrap().count(), 0);

    let (progress, mut updates) = tokio::sync::mpsc::channel(4);
    let mut slow = request("stalled-file", "attachment.bin");
    slow.target_directory = Some(stage.to_string_lossy().into_owned());
    slow.on_progress = Some(Arc::new(move |update| {
        progress.try_send(update).unwrap();
    }));
    let service = f.service.clone();
    let download = tokio::spawn(async move { service.download_to_user_directory(slow).await });
    tokio::time::timeout(Duration::from_secs(2), async {
        updates.recv().await.unwrap();
        updates.recv().await.unwrap();
    })
    .await
    .unwrap();
    download.abort();
    assert!(download.await.unwrap_err().is_cancelled());
    tokio::time::timeout(Duration::from_secs(2), async {
        while f
            .service
            .download_cancellations
            .lock()
            .unwrap()
            .contains_key("stalled-file")
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(leftovers(&chosen).is_empty());
    assert_eq!(std::fs::read_dir(&stage).unwrap().count(), 0);
    assert!(
        f.downloads
            .get_saved_path("stalled-file")
            .await
            .unwrap()
            .is_none()
    );

    let mut retry = request("ok-retry", "attachment.bin");
    retry.download_key = "stalled-file".into();
    assert!(f.service.download_to_user_directory(retry).await.is_ok());
}

#[tokio::test]
async fn concurrent_downloads_preserve_both_files_with_the_same_display_name() {
    let f = fixture().await;
    let chosen = f.root.join("out");
    f.service
        .user_download_set_directory(Some(&chosen.to_string_lossy()))
        .await
        .unwrap();
    let (first, second) = tokio::join!(
        f.service
            .download_to_user_directory(request("ok-first", "attachment.png")),
        f.service
            .download_to_user_directory(request("ok-second", "attachment.png")),
    );
    let first = first.unwrap();
    let second = second.unwrap();
    assert_ne!(first.path, second.path);
    assert_eq!(tokio::fs::read(&first.path).await.unwrap(), PNG);
    assert_eq!(tokio::fs::read(&second.path).await.unwrap(), PNG);
    assert!(leftovers(&chosen).is_empty());
}

#[tokio::test]
async fn one_time_downloads_keep_separate_destinations_and_no_records() {
    let f = fixture().await;
    let normal = f.root.join("normal");
    f.service
        .user_download_set_directory(normal.to_str())
        .await
        .unwrap();
    let (a, b) = (f.root.join("a"), f.root.join("b"));
    tokio::fs::create_dir(&a).await.unwrap();
    tokio::fs::create_dir(&b).await.unwrap();
    let temporary = |id, dir: &Path| {
        let mut download = request(id, "image.png");
        download.target_directory = Some(dir.to_string_lossy().into_owned());
        download
    };
    let (first, second) = tokio::join!(
        f.service.download_to_user_directory(temporary("ok-a", &a)),
        f.service.download_to_user_directory(temporary("ok-b", &b)),
    );
    for (download, dir) in [(first.unwrap(), &a), (second.unwrap(), &b)] {
        assert_eq!(
            Path::new(&download.path).parent().unwrap(),
            dir.canonicalize().unwrap()
        );
        assert_eq!(tokio::fs::read(&download.path).await.unwrap(), PNG);
        assert!(
            f.downloads
                .get_saved_path(&download.download_key)
                .await
                .unwrap()
                .is_none()
        );
    }
    let failed = f
        .service
        .download_to_user_directory(temporary("broken-stage", &a))
        .await;
    assert!(failed.is_err());
    assert_eq!(std::fs::read_dir(&a).unwrap().count(), 1);
    assert!(
        f.downloads
            .get_saved_path("broken-stage")
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        f.service
            .user_download_get_directory()
            .await
            .unwrap()
            .directory,
        normal.to_str().unwrap()
    );
    assert_eq!(std::fs::read_dir(normal).unwrap().count(), 0);
}

#[tokio::test]
async fn invalid_temporary_download_directories_fail_before_http() {
    let f = fixture().await;
    let chosen = f.root.join("not-a-directory");
    tokio::fs::create_dir_all(&f.root).await.unwrap();
    tokio::fs::write(&chosen, b"file").await.unwrap();
    for (target, error) in [
        (String::new(), ErrorCode::InvalidParameter),
        ("relative".into(), ErrorCode::InvalidParameter),
        (
            chosen.to_string_lossy().into_owned(),
            ErrorCode::PermissionDenied,
        ),
        (
            f.root.join("missing").to_string_lossy().into_owned(),
            ErrorCode::PermissionDenied,
        ),
    ] {
        let mut download = request("ok-never-fetched", "image.png");
        download.target_directory = Some(target);
        assert_eq!(
            f.service
                .download_to_user_directory(download)
                .await
                .unwrap_err()
                .code(),
            Some(error)
        );
    }
    assert_eq!(f.hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_batch_keeps_the_folder_selected_before_its_first_transfer() {
    let f = fixture().await;
    let before = f.root.join("before");
    let after = f.root.join("after");
    f.service
        .user_download_set_directory(before.to_str())
        .await
        .unwrap();
    let publish = f.service.download_publish.lock().await;
    let (started, mut updates) = tokio::sync::mpsc::channel(1);
    let mut first = request("ok-first", "first.png");
    first.on_progress = Some(Arc::new(move |_| {
        let _ = started.try_send(());
    }));
    let service = f.service.clone();
    let batch = tokio::spawn(async move {
        service
            .download_message_media(vec![first, request("ok-second", "second.png")], None)
            .await
    });
    tokio::time::timeout(Duration::from_secs(2), updates.recv())
        .await
        .unwrap()
        .unwrap();
    f.service
        .user_download_set_directory(after.to_str())
        .await
        .unwrap();
    drop(publish);
    let batch = batch.await.unwrap().unwrap();
    assert_eq!(batch.len(), 2);
    assert!(
        batch
            .iter()
            .all(|file| Path::new(&file.path).parent() == Some(before.as_path()))
    );
    assert_eq!(std::fs::read_dir(after).unwrap().count(), 0);
}

#[tokio::test]
async fn a_stable_public_address_is_cached_once_under_itself_and_other_addresses_are_refused() {
    let f = fixture().await;
    let base = f.service.http.url_for("").await.unwrap();
    let url = format!("{}/blob/ok-avatar", base.trim_end_matches('/'));
    let calls = (0..3).map(|_| f.service.cache_public_url(&url));
    for entry in futures::future::join_all(calls).await {
        let entry = entry.unwrap();
        assert_eq!(entry.file_id, url);
        assert_eq!(entry.mime_type, "image/png");
    }
    assert_eq!(f.hits.load(Ordering::SeqCst), 1);
    let cache = f.cache_admin.clone() as Arc<dyn MediaCacheStore>;
    assert!(cache.cached_file_path(&url).await.unwrap().is_some());
    for refused in [
        format!("{url}?X-Amz-Signature=abc"),
        "https://elsewhere.example/blob/ok-avatar".to_owned(),
    ] {
        let error = f.service.cache_public_url(&refused).await.unwrap_err();
        assert_eq!(error.code(), Some(ErrorCode::InvalidParameter), "{refused}");
    }
    assert_eq!(f.hits.load(Ordering::SeqCst), 1);
}
