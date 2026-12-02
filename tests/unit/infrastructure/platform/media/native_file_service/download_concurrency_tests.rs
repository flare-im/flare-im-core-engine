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
    let (progress, mut updates) = tokio::sync::mpsc::channel(4);
    let mut slow = request("stalled-file", "attachment.bin");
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

    let (progress, mut updates) = tokio::sync::mpsc::channel(4);
    let mut slow = request("stalled-file", "attachment.bin");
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
