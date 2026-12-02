use super::*;
use crate::domain::media::port::{ProcessedMedia, UploadProgressSink};
use crate::domain::{
    MediaAccessUrl, MediaDestinationKind, MediaResolvedAccess, RenderableMediaKind, UploadOptions,
    UploadedMedia,
};
use crate::error::ErrorCode;
use crate::error::Result;
use crate::runtime::session::account_operation;
use std::time::Duration;
use tokio::sync::Notify;
use tokio::sync::RwLock;
use tokio::time::timeout;

struct BlockingUploadService {
    started: Arc<Notify>,
    release: Arc<Notify>,
}

#[async_trait::async_trait]
impl MediaServiceAdapter for BlockingUploadService {
    async fn upload(
        &self,
        _media: ProcessedMedia,
        _options: Option<UploadOptions>,
        _progress: Option<UploadProgressSink>,
    ) -> Result<UploadedMedia> {
        self.started.notify_one();
        self.release.notified().await;
        Ok(UploadedMedia {
            file_id: "file_after_logout".to_string(),
            file_name: "after_logout.txt".to_string(),
            mime_type: "text/plain".to_string(),
            size: 5,
            url: None,
            cdn_url: None,
        })
    }
}

struct ResolvingMediaService;

#[async_trait::async_trait]
impl MediaServiceAdapter for ResolvingMediaService {
    async fn upload(
        &self,
        _media: ProcessedMedia,
        _options: Option<UploadOptions>,
        _progress: Option<UploadProgressSink>,
    ) -> Result<UploadedMedia> {
        Err(crate::domain::media::port::unsupported_media_operation(
            "upload",
        ))
    }

    async fn resolve_media_access(
        &self,
        file_id: &str,
        expires_in: i32,
    ) -> Result<MediaResolvedAccess> {
        assert_eq!(file_id, "file-1");
        assert_eq!(expires_in, 300);
        Ok(MediaResolvedAccess {
            source: "remote".to_string(),
            local_path: None,
            remote: Some(MediaAccessUrl {
                url: "https://media.example/file-1".to_string(),
                cdn_url: None,
            }),
        })
    }
}

#[tokio::test]
async fn cancel_targets_only_the_admitted_upload() {
    let started = Arc::new(Notify::new());
    let api = operations(
        Arc::new(BlockingUploadService {
            started: started.clone(),
            release: Arc::new(Notify::new()),
        }),
        Default::default(),
    );
    let options = UploadOptions {
        transfer_id: Some("file-1".into()),
        ..Default::default()
    };
    let inflight = api.upload_bytes(
        vec![1],
        "a",
        "application/octet-stream",
        Some(options.clone()),
    );
    let cancel = async {
        started.notified().await;
        assert!(!api.cancel_upload("file-2").await.unwrap());
        assert!(
            api.upload_bytes(vec![2], "b", "application/octet-stream", Some(options))
                .await
                .is_err()
        );
        assert!(api.cancel_upload("file-1").await.unwrap());
    };
    let (result, ()) = tokio::join!(inflight, cancel);
    assert!(result.is_err());
    assert!(!api.cancel_upload("file-1").await.unwrap());
}

#[tokio::test]
async fn in_flight_upload_fails_when_session_changes_before_completion() {
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let current_user_id = Arc::new(RwLock::new("alice".to_string()));
    let api = operations(
        Arc::new(BlockingUploadService {
            started: started.clone(),
            release: release.clone(),
        }),
        account_operation(current_user_id.clone(), "media", None),
    );

    let upload = tokio::spawn(async move {
        api.upload_bytes(b"hello".to_vec(), "hello.txt", "text/plain", None)
            .await
    });

    started.notified().await;
    *current_user_id.write().await = String::new();

    let result = timeout(Duration::from_secs(1), upload)
        .await
        .expect("session change should abort in-flight media operation");
    let err = result
        .expect("upload task should not panic")
        .expect_err("session change must cancel successful media result");
    assert_eq!(err.code(), Some(ErrorCode::NotConnected));
}

#[tokio::test]
async fn resolve_for_display_maps_remote_access_to_renderable_media() {
    let api = operations(Arc::new(ResolvingMediaService), Default::default());

    let media = api
        .access
        .resolve_for_display("file-1", 300)
        .await
        .expect("display media");

    assert_eq!(media.file_id, "file-1");
    assert_eq!(media.destination.kind, MediaDestinationKind::InlineDisplay);
    assert_eq!(media.kind, RenderableMediaKind::RemoteUrl);
    assert_eq!(
        media.render_url.as_deref(),
        Some("https://media.example/file-1")
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn host_media_service_is_available_after_replacing_the_account() {
    use crate::infrastructure::persistence::in_memory_im_provider;
    use crate::{IMClient, LoginDbKind, SdkConfigOverlay};

    let root = std::env::temp_dir().join(format!("flare-media-sessions-{}", uuid::Uuid::new_v4()));
    let client = IMClient::builder()
        .stores(in_memory_im_provider())
        .media_service(Arc::new(ResolvingMediaService))
        .build()
        .unwrap();
    client
        .init(
            None,
            Some(SdkConfigOverlay {
                data_url: Some(root.display().to_string()),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    client
        .prepare("alice", LoginDbKind::provided(in_memory_im_provider()))
        .await
        .unwrap();
    let alice = client.media().unwrap();
    assert!(alice.resolve_for_display("file-1", 300).await.is_ok());

    client
        .prepare("bob", LoginDbKind::provided(in_memory_im_provider()))
        .await
        .unwrap();
    let bob = client.media().unwrap();
    let rendered = bob.resolve_for_display("file-1", 300).await.unwrap();
    assert_eq!(
        rendered.render_url.as_deref(),
        Some("https://media.example/file-1")
    );
    let stale = alice.resolve_for_display("file-1", 300).await.unwrap_err();
    assert_eq!(stale.code(), Some(ErrorCode::NotConnected));
    client.logout().await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn account_media_handles_share_one_transfer_registry() {
    use crate::storage::in_memory_im_provider;
    use crate::{IMClient, LoginDbKind, SdkConfigOverlay};

    let started = Arc::new(Notify::new());
    let client = IMClient::builder()
        .stores(in_memory_im_provider())
        .media_service(Arc::new(BlockingUploadService {
            started: started.clone(),
            release: Arc::new(Notify::new()),
        }))
        .build()
        .unwrap();
    let root = std::env::temp_dir().join(format!("flare-media-transfers-{}", uuid::Uuid::new_v4()));
    client
        .init(
            None,
            Some(SdkConfigOverlay {
                data_url: Some(root.display().to_string()),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    client
        .prepare("alice", LoginDbKind::provided(in_memory_im_provider()))
        .await
        .unwrap();

    let uploader = client.media().unwrap();
    let canceller = client.connected_apis().await.unwrap().media_api;
    let transfer_id = "shared-transfer";
    let upload = uploader.upload_bytes(
        vec![1],
        "file",
        "application/octet-stream",
        Some(UploadOptions {
            transfer_id: Some(transfer_id.to_owned()),
            ..Default::default()
        }),
    );
    let cancel = async {
        started.notified().await;
        assert!(canceller.cancel_transfer(transfer_id).await.unwrap());
    };
    let (result, ()) = timeout(Duration::from_secs(2), async {
        tokio::join!(upload, cancel)
    })
    .await
    .expect("the second facade must cancel the registered upload");
    assert_eq!(result.unwrap_err().code(), Some(ErrorCode::OperationFailed));
    assert!(!canceller.cancel_transfer(transfer_id).await.unwrap());

    client.logout().await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}
