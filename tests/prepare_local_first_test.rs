//! prepare（本地半段登录）后、connect 之前，本地优先 API 必须可用：
//! 热启动路径依赖 prepare → bootstrap_startup_home 本地出图 → 后台 connect。

use flare_im_core_engine::client::IMClient;
use flare_im_core_engine::client::lifecycle::LoginDbKind;
use flare_im_core_engine::model::StartupHomeSyncRequest;
use flare_im_core_engine::storage::in_memory_im_provider;

#[tokio::test]
async fn prepare_then_bootstrap_startup_home_serves_local_before_connect() {
    let client = IMClient::new();
    // 独占的临时数据根：不读写系统默认数据根（那里留着别的运行写下的会话状态）。
    let root = std::env::temp_dir().join(format!("hot-start-{}", uuid::Uuid::new_v4()));
    client
        .init(
            None,
            Some(flare_im_core_engine::prelude::SdkConfigOverlay {
                data_url: Some(root.display().to_string()),
                ..Default::default()
            }),
        )
        .await
        .expect("init");
    client
        .prepare(
            "hot-start-user",
            LoginDbKind::provided(in_memory_im_provider()),
        )
        .await
        .expect("prepare must succeed without network");

    client
        .conversation_async()
        .await
        .expect("conversation api must be assembled by prepare");

    let response = client
        .bootstrap_startup_home(StartupHomeSyncRequest {
            conversation_limit: 50,
            start_background_convergence: false,
            ..Default::default()
        })
        .await
        .expect("bootstrap_startup_home must serve local snapshot before connect");

    assert!(!response.served_from_local, "empty local store");
    assert!(
        response.degraded_reason.is_some(),
        "offline cold sync should degrade, not fail"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn prepare_rejects_an_incomplete_account_backend_before_exposing_apis() {
    use flare_im_core_engine::storage::{AccountStoreOpener, StoreProvider};
    use std::{path::Path, sync::Arc};

    struct MissingWriter;
    #[async_trait::async_trait]
    impl AccountStoreOpener for MissingWriter {
        async fn open(
            &self,
            _root: &Path,
            app: &str,
            user: &str,
            #[cfg(target_arch = "wasm32")] _deployment: Option<String>,
        ) -> flare_im_core_engine::Result<StoreProvider> {
            assert_eq!((app, user), ("audit-app", "audit-user"));
            let mut stores = in_memory_im_provider();
            stores.pending_send_writer = None;
            Ok(stores)
        }
    }

    let root = std::env::temp_dir().join(format!("account-opener-{}", uuid::Uuid::new_v4()));
    let client = IMClient::new();
    client
        .init(
            None,
            Some(flare_im_core_engine::prelude::SdkConfigOverlay {
                data_url: Some(root.display().to_string()),
                app_id: Some("audit-app".into()),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    let mut no_outbox = in_memory_im_provider();
    no_outbox.outgoing = None;
    no_outbox.pending_send_reader = None;
    no_outbox.pending_send_writer = None;
    for backend in [
        LoginDbKind::Open(Arc::new(MissingWriter)),
        LoginDbKind::provided(no_outbox),
    ] {
        let error = client.prepare("audit-user", backend).await.unwrap_err();
        assert_eq!(
            error.code(),
            Some(flare_im_core_engine::ErrorCode::ConfigurationError)
        );
        assert!(client.conversation_async().await.is_err());
    }
    client
        .prepare("audit-user", LoginDbKind::provided(in_memory_im_provider()))
        .await
        .unwrap();
    assert!(client.conversation_async().await.is_ok());
    client.uninit().await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn prepare_is_invisible_during_outbox_recovery_and_after_a_recovery_failure() {
    use flare_im_core_engine::storage::{PendingSendReader, PendingSendVo};
    use flare_im_core_engine::{CoreSdkError, ErrorCode, Result};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;
    use tokio::sync::Notify;

    #[derive(Default)]
    struct FailingOutbox {
        seeded: AtomicBool,
        started: Notify,
        release: Notify,
    }

    #[async_trait::async_trait]
    impl PendingSendReader for FailingOutbox {
        async fn get(&self, _id: &str) -> Result<Option<PendingSendVo>> {
            Ok(None)
        }

        async fn list(&self) -> Result<Vec<PendingSendVo>> {
            // The queue reads once to seed its enqueue clock, then again to recover.
            if !self.seeded.swap(true, Ordering::AcqRel) {
                return Ok(Vec::new());
            }
            self.started.notify_one();
            self.release.notified().await;
            Err(CoreSdkError::localized(
                ErrorCode::DatabaseError,
                "outbox read failed",
            ))
        }
    }

    let root = std::env::temp_dir().join(format!("prepare-failure-{}", uuid::Uuid::new_v4()));
    let client = IMClient::new();
    client
        .init(
            None,
            Some(flare_im_core_engine::prelude::SdkConfigOverlay {
                data_url: Some(root.display().to_string()),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    let outbox = Arc::new(FailingOutbox::default());
    let mut stores = in_memory_im_provider();
    stores.pending_send_reader = Some(outbox.clone());
    let check_candidate = async {
        outbox.started.notified().await;
        assert!(!client.session_active_sync());
        assert!(client.connected_apis().await.is_err());
        assert!(client.bus().await.is_err());
        outbox.release.notify_one();
    };
    let (failure, ()) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(
            client.prepare("alice", LoginDbKind::provided(stores)),
            check_candidate
        )
    })
    .await
    .expect("candidate recovery is exercised");
    assert_eq!(failure.unwrap_err().code(), Some(ErrorCode::DatabaseError));
    assert!(client.current_user_id().await.is_none());
    assert!(!client.session_active_sync());
    assert!(client.connected_apis().await.is_err());

    client
        .prepare("alice", LoginDbKind::provided(in_memory_im_provider()))
        .await
        .unwrap();
    assert!(client.session_active_sync());
    client.logout().await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}
#[tokio::test]
async fn deferred_session_calls_are_rejected_after_same_account_is_prepared_again() {
    use flare_im_core_engine::ErrorCode;

    let client = IMClient::new();
    let root = std::env::temp_dir().join(format!("deferred-lifecycle-{}", uuid::Uuid::new_v4()));
    client
        .init(
            None,
            Some(flare_im_core_engine::client::SdkConfigOverlay {
                data_url: Some(root.display().to_string()),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    let old_events = client
        .prepare_with_event_receiver("alice", LoginDbKind::provided(in_memory_im_provider()))
        .await
        .unwrap();
    let old_session = client.connected_apis().await.unwrap();
    let read = old_session.message_api.get("absent-message");
    let conversations = old_session.conversation_api.list();
    let draft = old_session
        .message_build_api
        .create_text("c1", "stale", false, &[]);
    let connect = client.connect("alice", Some("previous-session"));
    let disconnect = client.disconnect();
    let reconnect = client.reconnect_now();
    let logout = client.logout();
    let uninit = client.uninit();

    client
        .prepare("alice", LoginDbKind::provided(in_memory_im_provider()))
        .await
        .unwrap();
    let generation = client.session_generation_snapshot();
    for stale in [
        read.await.map(|_| ()),
        conversations.await.map(|_| ()),
        draft.await.map(|_| ()),
        connect.await.map(|_| ()),
        disconnect.await,
        reconnect.await,
        logout.await,
        uninit.await,
    ] {
        assert_eq!(stale.unwrap_err().code(), Some(ErrorCode::NotConnected));
    }
    assert_eq!(client.session_generation_snapshot(), generation);
    assert!(client.session_active_sync());
    assert_eq!(client.current_user_id().await.as_deref(), Some("alice"));
    assert!(old_events.is_retired());
    let new_session = client.connected_apis().await.unwrap();
    assert!(
        new_session
            .message_api
            .get("absent-message")
            .await
            .unwrap()
            .value
            .is_none()
    );
    client.logout().await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn account_followers_are_handed_each_published_account() {
    let client = IMClient::new();
    let root = std::env::temp_dir().join(format!("account-follow-{}", uuid::Uuid::new_v4()));
    client
        .init(
            None,
            Some(flare_im_core_engine::client::SdkConfigOverlay {
                data_url: Some(root.display().to_string()),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    let (tx, mut accounts) = tokio::sync::mpsc::unbounded_channel();
    let follow = client.follow_account_events(move |bus| {
        let _ = tx.send(bus.subscribe_shared_raw());
    });

    client
        .prepare("alice", LoginDbKind::provided(in_memory_im_provider()))
        .await
        .unwrap();
    let alice = accounts
        .try_recv()
        .expect("alice is handed over when published");
    assert!(!alice.is_retired());

    client
        .prepare("bob", LoginDbKind::provided(in_memory_im_provider()))
        .await
        .unwrap();
    let bob = accounts
        .try_recv()
        .expect("bob is handed over when published");
    assert!(alice.is_retired(), "the replaced account's events end");
    assert!(!bob.is_retired());

    drop(follow);
    client
        .prepare("carol", LoginDbKind::provided(in_memory_im_provider()))
        .await
        .unwrap();
    assert!(
        accounts.try_recv().is_err(),
        "a dropped follow is handed nothing"
    );
}
