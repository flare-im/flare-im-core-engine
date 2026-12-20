#![cfg(all(not(target_arch = "wasm32"), feature = "lifecycle-sqlite"))]

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use flare_im_core_engine::client::{CoreEndpoints, IMClient, LoginDbKind, SdkConfigOverlay};
use flare_im_core_engine::event::{SdkEvent, SharedEventReceiver};
use flare_im_core_engine::model::{
    Conversation, ConversationView, MediaCacheEntryVo, MediaCacheWatchSnapshot,
};
use flare_im_core_engine::spi::{ConversationType, UserProfile};
use flare_im_core_engine::storage::{
    AccountStoreOpener, MediaCacheStore, OpenedAccountStore, StoreProvider,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio::time::timeout;

const LIMIT: Duration = Duration::from_secs(3);
const QUIET: Duration = Duration::from_millis(120);
const ACCOUNT: &str = "fixture-account-a";
const OTHER: &str = "fixture-account-b";
const IMAGE: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 4, 0,
    0, 0, 181, 28, 12, 2, 0, 0, 0, 11, 73, 68, 65, 84, 120, 218, 99, 100, 248, 15, 0, 1, 5, 1, 1,
    39, 24, 227, 102, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

struct ObservedStore {
    opener: Arc<dyn AccountStoreOpener>,
    opened: Mutex<Option<StoreProvider>>,
}

impl ObservedStore {
    fn wrap() -> (LoginDbKind, Arc<Self>) {
        let LoginDbKind::Open(opener) = flare_im_core_engine_storage_sqlite::sqlite() else {
            panic!("expected a managed SQLite opener");
        };
        let observer = Arc::new(Self {
            opener,
            opened: Mutex::new(None),
        });
        (LoginDbKind::Open(observer.clone()), observer)
    }

    fn stores(&self) -> StoreProvider {
        self.opened.lock().unwrap().clone().unwrap()
    }
}

#[async_trait::async_trait]
impl AccountStoreOpener for ObservedStore {
    async fn open(
        &self,
        root: &Path,
        app: &str,
        user: &str,
    ) -> flare_im_core_engine::Result<StoreProvider> {
        self.opener.open(root, app, user).await
    }

    async fn open_managed(
        &self,
        root: &Path,
        app: &str,
        user: &str,
    ) -> flare_im_core_engine::Result<OpenedAccountStore> {
        let opened = self.opener.open_managed(root, app, user).await?;
        *self.opened.lock().unwrap() = Some(opened.stores.clone());
        Ok(opened)
    }
}

async fn init_client(root: &Path, media_base: &str) -> IMClient {
    let client = IMClient::new();
    client
        .init(
            Some("development".into()),
            Some(SdkConfigOverlay {
                app_id: Some("fixture-app".into()),
                data_url: Some(root.display().to_string()),
                endpoints: Some(CoreEndpoints {
                    base_url: media_base.into(),
                    websocket_url: "ws://127.0.0.1:9".into(),
                    media_base_url: Some(media_base.into()),
                    quic_url: None,
                    service_base_urls: Default::default(),
                }),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    client
}

async fn accept_http_get(listener: &TcpListener, expected: &str) -> TcpStream {
    timeout(LIMIT, async {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            request.push(stream.read_u8().await.unwrap());
        }
        let head = std::str::from_utf8(&request).unwrap();
        assert!(head.starts_with(&format!("GET {expected} ")));
        assert!(!head.to_ascii_lowercase().contains("\r\nauthorization:"));
        stream
    })
    .await
    .expect("SDK makes the expected public media request")
}

async fn send_payload(mut stream: TcpStream, content_type: &str, body: &[u8]) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body).await
}

async fn fill_late(
    media: &flare_im_core_engine::client::api::MediaApi,
    origin: &TcpListener,
    path: &str,
    url: &str,
) -> flare_im_core_engine::Result<MediaCacheEntryVo> {
    let (result, ()) = tokio::join!(
        timeout(LIMIT, media.cache_remote_media(None, Some(url), 60, None)),
        async {
            send_payload(accept_http_get(origin, path).await, "image/png", IMAGE)
                .await
                .unwrap()
        }
    );
    result.unwrap()
}

async fn no_new_commit(
    media: &flare_im_core_engine::client::api::MediaApi,
    snapshot: &MediaCacheWatchSnapshot,
) {
    assert!(
        timeout(
            QUIET,
            media.wait_cache_commit(&snapshot.subscription_id, &snapshot.revision.to_string())
        )
        .await
        .is_err(),
        "the watch must stay open without a higher revision"
    );
}

fn assert_no_ordinary_avatar_updates(events: &mut SharedEventReceiver) {
    loop {
        match events.try_recv() {
            Ok(event) => assert!(
                !matches!(
                    event.cloned_event(),
                    SdkEvent::Conversation(_) | SdkEvent::Message(_) | SdkEvent::View(_)
                ),
                "local media operation unexpectedly invalidated a list or view"
            ),
            Err(tokio::sync::mpsc::error::TryRecvError::Empty) => return,
            Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                panic!("the registered test receiver must stay live")
            }
        }
    }
}

fn find_row<'a>(rows: &'a [ConversationView], id: &str) -> &'a ConversationView {
    rows.iter().find(|row| row.conversation_id == id).unwrap()
}

#[derive(Default)]
struct SnapshotGate {
    read: Notify,
    release: Notify,
    pause: AtomicBool,
    fail_write: AtomicBool,
    fail_lookup: AtomicBool,
    lookup_failed: Notify,
    lookups: AtomicUsize,
    rename_before_confirm: AtomicBool,
}

impl SnapshotGate {
    fn lookup(&self) -> flare_im_core_engine::Result<()> {
        self.lookups.fetch_add(1, Ordering::SeqCst);
        if self.fail_lookup.load(Ordering::SeqCst) {
            self.lookup_failed.notify_one();
            return Err(flare_im_core_engine::CoreSdkError::localized(
                flare_im_core_engine::ErrorCode::DatabaseError,
                "fixture transient cache lookup failure",
            ));
        }
        Ok(())
    }
}

struct GatedStore {
    sqlite: Arc<dyn MediaCacheStore>,
    gate: Arc<SnapshotGate>,
}

#[async_trait::async_trait]
impl MediaCacheStore for GatedStore {
    async fn read_cache_entry(
        &self,
        key: &str,
    ) -> flare_im_core_engine::Result<Option<MediaCacheEntryVo>> {
        self.gate.lookup()?;
        let mut row = self.sqlite.read_cache_entry(key).await?;
        if self.gate.rename_before_confirm.swap(false, Ordering::SeqCst)
            && let Some(entry) = row.as_mut()
            && Path::new(&entry.local_path).extension().is_none()
        {
            let renamed = Path::new(&entry.local_path).with_extension("wav");
            tokio::fs::rename(&entry.local_path, &renamed)
                .await
                .unwrap();
            entry.local_path = renamed.to_string_lossy().to_string();
        }
        if self.gate.pause.swap(false, Ordering::SeqCst) {
            self.gate.read.notify_one();
            self.gate.release.notified().await;
        }
        Ok(row)
    }

    async fn cached_file_path(&self, key: &str) -> flare_im_core_engine::Result<Option<String>> {
        self.gate.lookup()?;
        self.sqlite.cached_file_path(key).await
    }

    async fn get_cached(
        &self,
        key: &str,
    ) -> flare_im_core_engine::Result<Option<MediaCacheEntryVo>> {
        self.sqlite.get_cached(key).await
    }

    async fn put_bytes(
        &self,
        key: &str,
        data: &[u8],
        mime: &str,
    ) -> flare_im_core_engine::Result<MediaCacheEntryVo> {
        self.sqlite.put_bytes(key, data, mime).await
    }

    async fn put_file(
        &self,
        key: &str,
        path: &Path,
        mime: &str,
        move_source: bool,
    ) -> flare_im_core_engine::Result<MediaCacheEntryVo> {
        if self.gate.fail_write.load(Ordering::SeqCst) {
            return Err(flare_im_core_engine::CoreSdkError::localized(
                flare_im_core_engine::ErrorCode::DatabaseError,
                "fixture index write rejected",
            ));
        }
        self.sqlite.put_file(key, path, mime, move_source).await
    }

    async fn remove(&self, key: &str) -> flare_im_core_engine::Result<()> {
        self.sqlite.remove(key).await
    }

    async fn staging_dir(&self) -> flare_im_core_engine::Result<std::path::PathBuf> {
        self.sqlite.staging_dir().await
    }
}

struct GatedOpener {
    sqlite: Arc<dyn AccountStoreOpener>,
    gate: Arc<SnapshotGate>,
}

#[async_trait::async_trait]
impl AccountStoreOpener for GatedOpener {
    async fn open(
        &self,
        root: &Path,
        app: &str,
        user: &str,
    ) -> flare_im_core_engine::Result<StoreProvider> {
        self.sqlite.open(root, app, user).await
    }

    async fn open_managed(
        &self,
        root: &Path,
        app: &str,
        user: &str,
    ) -> flare_im_core_engine::Result<OpenedAccountStore> {
        let mut opened = self.sqlite.open_managed(root, app, user).await?;
        opened.stores.media_cache_store = Some(Arc::new(GatedStore {
            sqlite: opened.stores.media_cache_store.take().unwrap(),
            gate: self.gate.clone(),
        }));
        Ok(opened)
    }
}

async fn fail_first_truncated_fetch(
    media: &flare_im_core_engine::client::api::MediaApi,
    origin: &TcpListener,
    path: &str,
    url: &str,
) {
    let (first, ()) = tokio::join!(
        timeout(LIMIT, media.cache_remote_media(None, Some(url), 60, None)),
        async {
            let mut stream = accept_http_get(origin, path).await;
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                IMAGE.len()
            );
            stream.write_all(head.as_bytes()).await.unwrap();
            stream.write_all(&IMAGE[..8]).await.unwrap();
            stream.shutdown().await.unwrap();
        }
    );
    assert!(first.unwrap().unwrap_err().is_link_failure());
}

#[tokio::test]
async fn ordinary_avatar_watch_after_settled_failure() {
    let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", origin.local_addr().unwrap());
    let path = "/late-commit.png";
    let url = format!("{base}{path}");
    let wrong_path = "/another-key.png";
    let wrong_url = format!("{base}{wrong_path}");
    let root = std::env::temp_dir().join(format!("watch-qa43-{}", uuid::Uuid::new_v4()));
    let client = init_client(&root, &base).await;
    let (db, _opened) = ObservedStore::wrap();
    let mut events = client
        .prepare_with_event_receiver(ACCOUNT, db)
        .await
        .unwrap();
    let media = client.media().unwrap();
    let same = media.watch_cache(&format!("  {url}  ")).await.unwrap();
    let wrong_key = media.watch_cache(&wrong_url).await.unwrap();
    assert_eq!((same.media_key.as_str(), same.revision), (url.as_str(), 0));
    assert!(same.entry.is_none() && wrong_key.entry.is_none());
    assert_eq!(
        same.session_generation,
        client.session_generation_snapshot()
    );

    fail_first_truncated_fetch(&media, &origin, path, &url).await;
    assert!(timeout(QUIET, origin.accept()).await.is_err());
    let orphan = root.join("orphan.png");
    std::fs::write(&orphan, IMAGE).unwrap();
    no_new_commit(&media, &same).await;

    let other = init_client(&root, &base).await;
    other
        .prepare(OTHER, flare_im_core_engine_storage_sqlite::sqlite())
        .await
        .unwrap();
    let other_media = other.media().unwrap();
    let other_watch = other_media.watch_cache(&url).await.unwrap();
    assert!(other_watch.entry.is_none());
    assert!(
        !other_media
            .close_cache_watch(&same.subscription_id)
            .await
            .unwrap()
    );

    fill_late(&media, &origin, wrong_path, &wrong_url)
        .await
        .unwrap();
    let wrong_update = timeout(
        LIMIT,
        media.wait_cache_commit(&wrong_key.subscription_id, "0"),
    )
    .await
    .unwrap()
    .unwrap()
    .unwrap();
    assert_eq!(wrong_update.media_key, wrong_url);
    no_new_commit(&media, &same).await;

    let fill = fill_late(&client.media().unwrap(), &origin, path, &url)
        .await
        .unwrap();
    let committed = timeout(LIMIT, media.wait_cache_commit(&same.subscription_id, "0"))
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(committed.revision, 1);
    let entry = committed.entry.unwrap();
    assert_eq!((entry.file_id.as_str(), entry.local_path.as_str()), (url.as_str(), fill.local_path.as_str()));
    assert_eq!(std::fs::read(&entry.local_path).unwrap(), IMAGE);
    assert_no_ordinary_avatar_updates(&mut events);
    no_new_commit(&other_media, &other_watch).await;
    no_new_commit(&media, &wrong_update).await;

    let late = media.watch_cache(&url).await.unwrap();
    assert_eq!(late.revision, 0);
    assert_eq!(late.entry.as_ref().unwrap().local_path, entry.local_path);
    let waiting_close = media.wait_cache_commit(&late.subscription_id, "0");
    tokio::pin!(waiting_close);
    assert!(timeout(QUIET, &mut waiting_close).await.is_err());
    assert!(media.close_cache_watch(&late.subscription_id).await.unwrap());
    assert!(timeout(LIMIT, waiting_close).await.unwrap().is_err());

    other.uninit().await.unwrap();
    let waiting_retirement = media.wait_cache_commit(&same.subscription_id, "1");
    tokio::pin!(waiting_retirement);
    assert!(timeout(QUIET, &mut waiting_retirement).await.is_err());
    client
        .prepare(OTHER, flare_im_core_engine_storage_sqlite::sqlite())
        .await
        .unwrap();
    assert!(timeout(LIMIT, waiting_retirement).await.unwrap().is_err());
    assert!(events.is_retired());
    client.uninit().await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}


#[tokio::test]
async fn public_cache_watch_before_initial_answer() {
    let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", origin.local_addr().unwrap());
    let path = "/initial-read-race.png";
    let url = format!("{base}{path}");
    let root = std::env::temp_dir().join(format!("watch-race-{}", uuid::Uuid::new_v4()));
    let client = init_client(&root, &base).await;
    let LoginDbKind::Open(sqlite) = flare_im_core_engine_storage_sqlite::sqlite() else {
        panic!("expected managed SQLite");
    };
    let gate = Arc::new(SnapshotGate {
        pause: AtomicBool::new(true),
        fail_write: AtomicBool::new(true),
        ..SnapshotGate::default()
    });
    client
        .prepare(
            ACCOUNT,
            LoginDbKind::Open(Arc::new(GatedOpener {
                sqlite,
                gate: gate.clone(),
            })),
        )
        .await
        .unwrap();
    let media = client.media().unwrap();
    let open = media.watch_cache(&url);
    let (initial, fill) = tokio::join!(timeout(LIMIT, open), async {
        timeout(LIMIT, gate.read.notified()).await.unwrap();
        assert!(fill_late(&media, &origin, path, &url).await.is_err());
        gate.fail_write.store(false, Ordering::SeqCst);
        media.set_media_cache_max_bytes(1).await.unwrap();
        fill_late(&media, &origin, path, &url).await.unwrap();
        media.set_media_cache_max_bytes(0).await.unwrap();
        let fill = fill_late(&media, &origin, path, &url).await.unwrap();
        gate.release.notify_one();
        fill
    });
    let snapshot = initial.unwrap().unwrap();
    assert_eq!(snapshot.revision, 1);
    assert_eq!(snapshot.entry.as_ref().unwrap().local_path, fill.local_path);
    no_new_commit(&media, &snapshot).await;
    assert!(media.close_cache_watch(&snapshot.subscription_id).await.unwrap());
    client.uninit().await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}


#[tokio::test]
async fn public_cache_writer_is_independent_of_watch_confirmation() {
    let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", origin.local_addr().unwrap());
    let path = "/commit-recovery.png";
    let url = format!("{base}{path}");
    let other_path = "/without-watch.png";
    let other_url = format!("{base}{other_path}");
    let root = std::env::temp_dir().join(format!("watch-recovery-{}", uuid::Uuid::new_v4()));
    let client = init_client(&root, &base).await;
    let LoginDbKind::Open(sqlite) = flare_im_core_engine_storage_sqlite::sqlite() else {
        panic!("expected managed SQLite");
    };
    let gate = Arc::new(SnapshotGate::default());
    client
        .prepare(
            ACCOUNT,
            LoginDbKind::Open(Arc::new(GatedOpener {
                sqlite,
                gate: gate.clone(),
            })),
        )
        .await
        .unwrap();
    let media = client.media().unwrap();
    let initial = media.watch_cache(&url).await.unwrap();
    let lookups = gate.lookups.load(Ordering::SeqCst);

    gate.fail_lookup.store(true, Ordering::SeqCst);
    fill_late(&media, &origin, other_path, &other_url)
        .await
        .unwrap();
    assert_eq!(gate.lookups.load(Ordering::SeqCst), lookups);
    let entry = fill_late(&media, &origin, path, &url).await.unwrap();
    assert_eq!(gate.lookups.load(Ordering::SeqCst), lookups);
    assert_eq!(std::fs::read(&entry.local_path).unwrap(), IMAGE);

    {
        let waiting = media.wait_cache_commit(&initial.subscription_id, "0");
        tokio::pin!(waiting);
        tokio::select! {
            result = &mut waiting => panic!("unconfirmed write completed a watch: {result:?}"),
            failed = timeout(LIMIT, gate.lookup_failed.notified()) => failed.unwrap(),
        }
        assert!(timeout(QUIET, &mut waiting).await.is_err());
    }
    gate.fail_lookup.store(false, Ordering::SeqCst);
    let confirmed = timeout(LIMIT, media.wait_cache_commit(&initial.subscription_id, "0"))
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(confirmed.revision, 1);
    assert_eq!(confirmed.entry.as_ref().unwrap().local_path, entry.local_path);
    assert!(timeout(QUIET, origin.accept()).await.is_err());

    media.clear_media_cache().await.unwrap();
    media.set_media_cache_max_bytes(1).await.unwrap();
    fill_late(&media, &origin, path, &url).await.unwrap();
    no_new_commit(&media, &confirmed).await;

    media.set_media_cache_max_bytes(0).await.unwrap();
    gate.fail_lookup.store(true, Ordering::SeqCst);
    fill_late(&media, &origin, path, &url).await.unwrap();
    let waiting = media.wait_cache_commit(&initial.subscription_id, "1");
    tokio::pin!(waiting);
    tokio::select! {
        result = &mut waiting => panic!("unconfirmed write completed a watch: {result:?}"),
        failed = timeout(LIMIT, gate.lookup_failed.notified()) => failed.unwrap(),
    }
    client.uninit().await.unwrap();
    gate.fail_lookup.store(false, Ordering::SeqCst);
    assert!(timeout(LIMIT, waiting).await.unwrap().is_err());
    std::fs::remove_dir_all(root).unwrap();
}

/// P3-1 settle rename race: an extensionless blob renamed to add an extension between
/// `written(&pending)` and `read_cache_entry` must still settle and advance revision.
#[tokio::test]
async fn media_cache_watch_settle_accepts_playback_extension_rename() {
    let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", origin.local_addr().unwrap());
    let path = "/clip-bin";
    let url = format!("{base}{path}");
    let root = std::env::temp_dir().join(format!("watch-rename-{}", uuid::Uuid::new_v4()));
    let client = init_client(&root, &base).await;
    let LoginDbKind::Open(sqlite) = flare_im_core_engine_storage_sqlite::sqlite() else {
        panic!("expected managed SQLite");
    };
    let gate = Arc::new(SnapshotGate::default());
    client
        .prepare(
            ACCOUNT,
            LoginDbKind::Open(Arc::new(GatedOpener {
                sqlite,
                gate: gate.clone(),
            })),
        )
        .await
        .unwrap();
    let media = client.media().unwrap();
    let initial = media.watch_cache(&url).await.unwrap();
    assert_eq!(initial.revision, 0);

    gate.rename_before_confirm.store(true, Ordering::SeqCst);
    let (entry, ()) = tokio::join!(
        timeout(LIMIT, media.cache_remote_media(None, Some(&url), 60, None)),
        async {
            send_payload(accept_http_get(&origin, path).await, "application/octet-stream", IMAGE)
                .await
                .unwrap()
        }
    );
    let written = entry.unwrap().unwrap();
    assert!(Path::new(&written.local_path).extension().is_none());

    let committed = timeout(LIMIT, media.wait_cache_commit(&initial.subscription_id, "0"))
        .await
        .expect("settle must accept extension rename without stalling")
        .unwrap()
        .expect("snapshot expected");
    assert_eq!(committed.revision, 1);
    let confirmed = committed.entry.unwrap();
    assert!(confirmed.local_path.ends_with(".wav"));
    assert_eq!(
        Path::new(&confirmed.local_path).with_extension(""),
        Path::new(&written.local_path)
    );
    client.uninit().await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}


/// P1: calling `conversation.list` directly must trigger background avatar prefetch into
/// `media_local_cache` without requiring `view.open_conversation_list`.
#[tokio::test]
async fn conversation_list_triggers_background_avatar_prefetch() {
    let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", origin.local_addr().unwrap());
    let path = "/list-avatar.png";
    let url = format!("{base}{path}");
    let root = std::env::temp_dir().join(format!("list-prefetch-{}", uuid::Uuid::new_v4()));
    let client = init_client(&root, &base).await;
    let (db, observer) = ObservedStore::wrap();
    client.prepare(ACCOUNT, db).await.unwrap();
    observer
        .stores()
        .conversations
        .save_one(&Conversation {
            conversation_id: "conv-list-prefetch".to_owned(),
            channel_id: "conv-list-prefetch".to_owned(),
            conversation_type: ConversationType::Group,
            avatar_url: url.clone(),
            ..Default::default()
        })
        .await
        .unwrap();

    let conv = client.conversation_async().await.unwrap();
    let first = conv.list().await.unwrap().value;
    assert_eq!(find_row(&first, "conv-list-prefetch").avatar_local_path, None);

    let stream = accept_http_get(&origin, path).await;
    send_payload(stream, "image/png", IMAGE).await.unwrap();

    let mut hydrated = None;
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(25)).await;
        let rows = conv.list().await.unwrap().value;
        if let Some(p) = find_row(&rows, "conv-list-prefetch").avatar_local_path.clone() {
            hydrated = Some(p);
            break;
        }
    }
    let local_path = hydrated.expect("conversation.list must prefetch avatar into media_local_cache");
    assert_eq!(std::fs::read(&local_path).unwrap(), IMAGE);
    // Repeated list() calls must not trigger duplicate HTTP downloads.
    assert!(timeout(QUIET, origin.accept()).await.is_err());

    client.uninit().await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}


/// B-06: single-chat conversation prefers peer's non-empty `user_profiles.avatar_url` over a
/// stale `conversation.avatar_url`, and falls back to `conversation.avatar_url` when empty.
#[tokio::test]
async fn single_chat_avatar_prefers_non_empty_user_profile_over_stale_row() {
    let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", origin.local_addr().unwrap());
    let old_url = format!("{base}/old.png");
    let new_url = format!("{base}/new.png");
    let root = std::env::temp_dir().join(format!("namebook-avatar-{}", uuid::Uuid::new_v4()));
    let client = init_client(&root, &base).await;
    let (db, observer) = ObservedStore::wrap();
    client.prepare(ACCOUNT, db).await.unwrap();
    let stores = observer.stores();
    stores
        .conversations
        .save_one(&Conversation {
            conversation_id: "1-fixture-account-a-peer-1".to_owned(),
            channel_id: "peer-1".to_owned(),
            conversation_type: ConversationType::Single,
            avatar_url: old_url.clone(),
            ..Default::default()
        })
        .await
        .unwrap();
    stores
        .media_cache_store
        .as_ref()
        .unwrap()
        .put_bytes(&new_url, IMAGE, "image/png")
        .await
        .unwrap();
    stores
        .save_user_profiles(&[UserProfile::new("peer-1")
            .with_nickname("Peer One")
            .with_avatar(&new_url)])
        .await
        .unwrap();

    let conv = client.conversation_async().await.unwrap();
    let rows = conv.list().await.unwrap().value;
    let row = find_row(&rows, "1-fixture-account-a-peer-1");
    assert_eq!(row.avatar_url, new_url);
    assert!(row.avatar_local_path.is_some());

    // Empty profile avatar falls back to conversation.avatar_url.
    stores
        .save_user_profiles(&[UserProfile::new("peer-1").with_nickname("Peer One")])
        .await
        .unwrap();
    let rows_fallback = conv.list().await.unwrap().value;
    let row_fallback = find_row(&rows_fallback, "1-fixture-account-a-peer-1");
    assert_eq!(row_fallback.avatar_url, old_url);

    client.uninit().await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

/// P2 & B-06: ExtensionStore exposes batch `cached_media_paths`, deduped `prefetch_public_media`,
/// and `invalidate_media_cache`; overwriting a key with new bytes produces a new local path.
#[tokio::test]
async fn extension_store_media_cache_ports_prefetch_invalidate_and_rehash() {
    struct TestExt;
    impl flare_im_core_engine::spi::SdkExtension for TestExt {
        fn namespace(&self) -> &str {
            "ext.test"
        }

        fn install(
            &self,
            _registry: &mut flare_im_core_engine::spi::ExtensionRegistry,
        ) -> flare_im_core_engine::Result<()> {
            Ok(())
        }
    }

    let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", origin.local_addr().unwrap());
    let path = "/ext-avatar.png";
    let url = format!("{base}{path}");
    let root = std::env::temp_dir().join(format!("ext-cache-ports-{}", uuid::Uuid::new_v4()));
    let client = init_client(&root, &base).await;
    client.add_extension(TestExt).await.unwrap();
    let (db, _observer) = ObservedStore::wrap();
    client.prepare(ACCOUNT, db).await.unwrap();

    let ctx = client.extension_context_for("ext.test").await.unwrap();
    let store = ctx.store();
    assert!(store.cached_media_paths(std::slice::from_ref(&url)).await.unwrap().is_empty());

    // Duplicate prefetch requests in the same wave trigger only one GET.
    store.prefetch_public_media(vec![url.clone(), url.clone()]).await.unwrap();
    let stream = accept_http_get(&origin, path).await;
    send_payload(stream, "image/png", IMAGE).await.unwrap();

    let mut first_path = None;
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(25)).await;
        if let Some(p) = store.cached_media_paths(std::slice::from_ref(&url)).await.unwrap().remove(&url) {
            first_path = Some(p);
            break;
        }
    }
    let first_path = first_path.expect("prefetch_public_media must populate local cache");
    assert_eq!(std::fs::read(&first_path).unwrap(), IMAGE);
    assert!(timeout(QUIET, origin.accept()).await.is_err());

    // Invalidate removes the cached entry and forgets it in the prefetcher so a new version loads.
    store.invalidate_media_cache(std::slice::from_ref(&url)).await.unwrap();
    assert!(store.cached_media_paths(std::slice::from_ref(&url)).await.unwrap().is_empty());

    let mut image_v2 = IMAGE.to_vec();
    image_v2.extend_from_slice(b"v2");
    store.prefetch_public_media(vec![url.clone()]).await.unwrap();
    let stream2 = accept_http_get(&origin, path).await;
    send_payload(stream2, "image/png", &image_v2).await.unwrap();

    let mut second_path = None;
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(25)).await;
        if let Some(p) = store.cached_media_paths(std::slice::from_ref(&url)).await.unwrap().remove(&url) {
            second_path = Some(p);
            break;
        }
    }
    let second_path = second_path.expect("re-prefetch after invalidate must repopulate cache");
    assert_eq!(std::fs::read(&second_path).unwrap(), image_v2);
    assert_ne!(
        first_path, second_path,
        "overwriting same URL with new bytes must produce a distinct local_path"
    );

    client.uninit().await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}
