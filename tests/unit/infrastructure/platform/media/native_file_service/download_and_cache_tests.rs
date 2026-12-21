use super::*;
use crate::domain::{DEFAULT_MEDIA_CACHE_MAX_BYTES, MediaCacheAdmin};
use crate::infrastructure::persistence::sqlite::{
    SqliteMediaCacheRepo, SqliteUserFileDownloadRepo, init_schema,
};
use sqlx::SqlitePool;
use std::sync::atomic::{AtomicUsize, Ordering};

#[path = "download_concurrency_tests.rs"]
mod download_concurrency_tests;
use tokio::io::{AsyncBufReadExt, BufReader};

const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4, 5, 6, 7, 8,
];

fn original_png() -> Vec<u8> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aIZ8AAAAASUVORK5CYII=",
    ).unwrap()
}

/// 假网关：`POST /api/v1/medias/file-url` 返回指向自己的 `/blob/<fileId>`；
/// `GET /blob/ok-*` 返回 PNG 字节，`GET /blob/broken-*` 返回 500。记录 blob 被取的次数。
/// 直传三步（initiate → `PUT /put/<fileId>` → complete）按单次 PUT 应答，fileId 为 `ok-up-<本地上传 id>`。
/// `file-url` for `denied-*` is refused (403);
/// `GET /blob/ok-slow*` answers after 150 ms;
/// `GET /blob/huge*` announces a body one byte over the 32 MiB cache entry limit.
async fn fake_gateway() -> (String, Arc<AtomicUsize>, Arc<Mutex<Vec<Vec<u8>>>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let hits = Arc::new(AtomicUsize::new(0));
    let uploads = Arc::new(Mutex::new(Vec::new()));
    let uploads_observer = uploads.clone();
    let (base_c, hits_c) = (base.clone(), hits.clone());
    tokio::spawn(async move {
        loop {
            let Ok((socket, _)) = listener.accept().await else {
                return;
            };
            let (base, hits) = (base_c.clone(), hits_c.clone());
            let uploads = uploads_observer.clone();
            tokio::spawn(async move {
                let mut reader = BufReader::new(socket);
                let mut request_line = String::new();
                reader.read_line(&mut request_line).await.unwrap();
                let mut len = 0usize;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).await.unwrap();
                    let line = line.trim_end();
                    if line.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':')
                        && k.eq_ignore_ascii_case("content-length")
                    {
                        len = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0u8; len];
                reader.read_exact(&mut body).await.unwrap();
                let path = request_line
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("/")
                    .to_string();
                if path.starts_with("/blob/huge") {
                    hits.fetch_add(1, Ordering::SeqCst);
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        AUTO_CACHE_MAX_ENTRY_BYTES + 1
                    );
                    let _ = reader.get_mut().write_all(head.as_bytes()).await;
                    return;
                }
                if path.starts_with("/blob/ok-slow") {
                    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                }
                if path.starts_with("/blob/stalled") {
                    let socket = reader.get_mut();
                    socket
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4096\r\nConnection: close\r\n\r\npartial")
                        .await
                        .unwrap();
                    // Wait for Core to close the request when the download is cancelled.
                    let _ = reader.read(&mut [0; 1]).await;
                    return;
                }
                let (status, ctype, payload): (&str, &str, Vec<u8>) = if path
                    .starts_with("/api/v1/medias/file-url")
                {
                    let req: serde_json::Value = serde_json::from_slice(&body).unwrap();
                    let fid = req["file_id"].as_str().unwrap_or_default();
                    if fid.starts_with("denied") {
                        let json = serde_json::json!({ "code": 403, "message": "not visible" });
                        let head = format!(
                            "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            json.to_string().len()
                        );
                        let socket = reader.get_mut();
                        socket.write_all(head.as_bytes()).await.unwrap();
                        socket.write_all(json.to_string().as_bytes()).await.unwrap();
                        return;
                    }
                    if fid == "ok-message-reference"
                        || fid == "ok-message-preview"
                        || fid.starts_with("original-")
                    {
                        assert_eq!(req["conversation_id"], "chat-1");
                        assert_eq!(req["message_seq"], "7");
                        assert_eq!(req["download"], fid != "ok-message-preview");
                    }
                    let json = serde_json::json!({
                        "code": 0,
                        "data": { "url": format!("{base}/blob/{fid}") }
                    });
                    ("200 OK", "application/json", json.to_string().into_bytes())
                } else if path.starts_with("/api/v1/medias/uploads/initiate") {
                    let req: serde_json::Value = serde_json::from_slice(&body).unwrap();
                    let local = req["metadata"]["upload_id"].as_str().unwrap_or_default();
                    let fid = format!("ok-up-{local}");
                    let json = serde_json::json!({
                        "code": 0,
                        "data": {
                            "upload_id": fid,
                            "file_id": fid,
                            "transport_kind": "DIRECT_UPLOAD_TRANSPORT_KIND_SINGLE_PUT",
                            "bucket": "flare-media",
                            "object_key": fid,
                            "part_size": req["metadata"]["file_size"],
                            "total_parts": 1,
                            "upload_url": format!("{base}/put/{fid}"),
                            "success": true
                        }
                    });
                    ("200 OK", "application/json", json.to_string().into_bytes())
                } else if path.starts_with("/put/") {
                    uploads.lock().unwrap().push(body);
                    ("200 OK", "text/plain", Vec::new())
                } else if path.starts_with("/api/v1/medias/uploads/complete") {
                    let req: serde_json::Value = serde_json::from_slice(&body).unwrap();
                    let fid = req["upload_id"].as_str().unwrap_or_default();
                    let json = serde_json::json!({
                        "code": 0,
                        "data": {
                            "file_id": fid,
                            "success": true
                        }
                    });
                    ("200 OK", "application/json", json.to_string().into_bytes())
                } else if path.starts_with("/blob/broken") {
                    hits.fetch_add(1, Ordering::SeqCst);
                    ("500 Internal Server Error", "text/plain", b"boom".to_vec())
                } else if path.starts_with("/blob/original-") {
                    hits.fetch_add(1, Ordering::SeqCst);
                    match path.as_str() {
                        "/blob/original-bad-mime.jpg" => ("200 OK", "image/jpeg", original_png()),
                        "/blob/original-generic.bin" => {
                            ("200 OK", "application/octet-stream", original_png())
                        }
                        "/blob/original-html" => {
                            ("200 OK", "image/png", b"<html>expired</html>".to_vec())
                        }
                        _ => ("200 OK", "image/png", original_png()),
                    }
                } else {
                    hits.fetch_add(1, Ordering::SeqCst);
                    ("200 OK", "image/png", PNG.to_vec())
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload.len()
                );
                let socket = reader.get_mut();
                socket.write_all(head.as_bytes()).await.unwrap();
                socket.write_all(&payload).await.unwrap();
            });
        }
    });
    (base, hits, uploads)
}

struct Fixture {
    service: MediaService,
    cache_admin: Arc<SqliteMediaCacheRepo>,
    downloads: Arc<SqliteUserFileDownloadRepo>,
    root: PathBuf,
    hits: Arc<AtomicUsize>,
    uploads: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

async fn fixture() -> Fixture {
    let (base, hits, uploads) = fake_gateway().await;
    let root = std::env::temp_dir().join(format!("flare-media-{}", uuid::Uuid::new_v4().simple()));
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    init_schema(&pool).await.unwrap();
    let cache = Arc::new(
        SqliteMediaCacheRepo::create(pool.clone(), root.join("media_cache"))
            .await
            .unwrap(),
    );
    let downloads =
        Arc::new(SqliteUserFileDownloadRepo::new(pool).with_fallback_root(root.join("downloads")));
    let service = MediaService::new(
        crate::runtime::executor::try_spawn_native_task,
        HttpClient::new(base),
        Arc::new(RwLock::new("u1".to_string())),
        None,
        Some(cache.clone() as Arc<dyn MediaCacheStore>),
        Some(cache.clone() as Arc<dyn MediaCacheAdmin>),
        Some(downloads.clone() as Arc<dyn UserFileDownloadStore>),
    );
    Fixture {
        service,
        cache_admin: cache,
        downloads,
        root,
        hits,
        uploads,
    }
}

fn request(file_id: &str, name: &str) -> UserFileDownloadRequest {
    UserFileDownloadRequest {
        download_key: String::new(),
        display_file_name: name.to_string(),
        source_path: None,
        source_http_url: None,
        remote_file_id: Some(file_id.to_string()),
        message_conversation_id: None,
        message_seq: None,
        expires_in: 600,
        on_progress: None,
        target_directory: None,
        require_image: false,
    }
}

#[tokio::test]
async fn message_media_preview_forwards_reference_without_attachment_disposition() {
    let f = fixture().await;
    let reference =
        crate::domain::media::port::MessageMediaReference::new("chat-1".into(), 7).unwrap();
    let url = MediaServiceAdapter::get_file_url_with_reference(
        &f.service,
        "ok-message-preview",
        600,
        Some(&reference),
    )
    .await
    .unwrap();
    assert!(!url.url.is_empty());
    assert_eq!(f.hits.load(Ordering::SeqCst), 0);
    f.cache_admin.clear_media_cache().await.unwrap();
    let read = MediaServiceAdapter::resolve_media_access_with_reference(
        &f.service,
        "ok-message-preview",
        600,
        Some(&reference),
    )
    .await
    .unwrap();
    assert!(read.local_path.is_none() && read.remote.is_some());
    assert_eq!(f.hits.load(Ordering::SeqCst), 0, "a read never downloads");
    let entry = MediaServiceAdapter::cache_remote_media(
        &f.service,
        "ok-message-preview",
        600,
        Some(&reference),
    )
    .await
    .unwrap();
    assert_eq!(tokio::fs::read(&entry.local_path).await.unwrap(), PNG);
    assert_eq!(f.hits.load(Ordering::SeqCst), 1);
    let again = MediaServiceAdapter::resolve_media_access_with_reference(
        &f.service,
        "ok-message-preview",
        600,
        Some(&reference),
    )
    .await
    .unwrap();
    assert_eq!(again.local_path.as_deref(), Some(entry.local_path.as_str()));
}

#[tokio::test]
async fn message_bound_download_forwards_the_exact_reference_and_rejects_partial_hints() {
    let f = fixture().await;
    let mut valid = request("ok-message-reference", "attachment.txt");
    valid.message_conversation_id = Some("chat-1".into());
    valid.message_seq = Some(7);
    let saved = f
        .service
        .download_to_user_directory(valid.clone())
        .await
        .expect("scoped download");
    assert_eq!(tokio::fs::read(&saved.path).await.unwrap(), PNG);
    assert_eq!(f.hits.load(Ordering::SeqCst), 1);
    for mode in 0..4 {
        let mut bad = valid.clone();
        match mode {
            0 => bad.message_seq = None,
            1 => bad.message_seq = Some(0),
            2 => bad.message_conversation_id = Some(" chat-1".into()),
            _ => bad.source_http_url = Some("https://other.test/file".into()),
        }
        assert!(f.service.download_to_user_directory(bad).await.is_err());
    }
    assert_eq!(
        f.hits.load(Ordering::SeqCst),
        1,
        "invalid hints must fail before HTTP/cache writes"
    );
}

#[tokio::test]
async fn attachment_resolution_and_save_keep_the_message_reference() {
    use crate::application::queries::MessageViewAssembler;
    use crate::domain::media::model::save::SaveMessageMediaRequest;
    use crate::domain::media::{MediaRef, ResolveAttachmentRequest};
    use crate::domain::{IMMessage, MessageType};
    use crate::runtime::media::operations;

    let f = fixture().await;
    let stores = crate::storage::in_memory_im_provider();
    let image = IMMessage {
        conversation_id: "chat-1".into(),
        client_msg_id: "local-image".into(),
        server_id: "server-image".into(),
        conversation_seq: 7,
        message_type: MessageType::Image,
        content: Some(
            serde_json::from_value(serde_json::json!({
                "contentType":"image","source":{"uuid":"","imageId":"ok-message-reference","url":"",
                "mimeType":"image/png","size":16,"width":1,"height":1},
                "thumbnail":null,"description":""
            }))
            .unwrap(),
        ),
        ..Default::default()
    };
    stores.messages.save_batch(&[image]).await.unwrap();
    let api = operations(Arc::new(f.service.clone()), Default::default()).with_messages(Arc::new(
        MessageViewAssembler::new(stores.messages, stores.user_profiles_reader.unwrap()),
    ));
    let mut attachment = ResolveAttachmentRequest {
        media: MediaRef {
            file_id: "ok-message-preview".into(),
            conversation_id: "chat-1".into(),
            message_seq: 7,
        },
        expires_in: Some(600),
    };
    let url = api
        .access
        .resolve_attachment(attachment.clone())
        .await
        .unwrap();
    assert!(url.url.ends_with("/blob/ok-message-preview"));
    assert_eq!(f.hits.load(Ordering::SeqCst), 0);
    attachment.media.message_seq = u64::MAX;
    assert_eq!(
        api.access
            .resolve_attachment(attachment)
            .await
            .unwrap_err()
            .code(),
        Some(crate::ErrorCode::InvalidParameter)
    );
    let downloads = f.root.join("saved");
    api.user_download_set_directory(Some(downloads.to_str().unwrap()))
        .await
        .unwrap();
    let saved = api
        .save_message_media(SaveMessageMediaRequest {
            message_id: "server-image".into(),
            image_index: None,
            target_directory: None,
        })
        .await
        .unwrap();
    assert_eq!(saved.saved.len(), 1);
    let item = &saved.saved[0];
    assert_eq!(item.download_key, "ok-message-reference");
    assert_eq!(item.directory, downloads.to_str().unwrap());
    assert_eq!(tokio::fs::read(&item.path).await.unwrap(), PNG);
    assert_eq!(
        api.access
            .user_download_get_saved_path(&item.download_key)
            .await
            .unwrap()
            .as_deref(),
        Some(item.path.as_str())
    );
    assert_eq!(f.hits.load(Ordering::SeqCst), 1);

    let stage = f.root.join("stage");
    tokio::fs::create_dir(&stage).await.unwrap();
    let export = api
        .save_message_media(SaveMessageMediaRequest {
            message_id: "server-image".into(),
            target_directory: Some(stage.to_string_lossy().into_owned()),
            ..Default::default()
        })
        .await
        .unwrap();
    let staged = &export.saved[0];
    assert_eq!(
        Path::new(&staged.path).parent().unwrap(),
        stage.canonicalize().unwrap()
    );
    assert_eq!(tokio::fs::read(&staged.path).await.unwrap(), PNG);
    assert!(staged.from_cache);
    assert_eq!(
        f.downloads
            .get_saved_path(&item.download_key)
            .await
            .unwrap(),
        Some(item.path.clone())
    );
    assert_eq!(
        f.service
            .user_download_get_directory()
            .await
            .unwrap()
            .directory,
        item.directory
    );
}

#[tokio::test]
async fn message_image_save_validates_original_bytes_from_http_and_cache() {
    use crate::application::queries::MessageViewAssembler;
    use crate::domain::media::model::save::SaveMessageMediaRequest;
    use crate::domain::{IMMessage, MessageType};
    use crate::runtime::media::operations;

    let f = fixture().await;
    let stores = crate::storage::in_memory_im_provider();
    let downloads = f.root.join("saved");
    f.service
        .user_download_set_directory(downloads.to_str())
        .await
        .unwrap();
    let ids = [
        "original-correct",
        "original-generic.bin",
        "original-bad-mime.jpg",
        "original-bad-cache",
        "original-html",
    ];
    let messages = ids.map(|id| IMMessage {
        conversation_id: "chat-1".into(),
        client_msg_id: id.into(),
        conversation_seq: 7,
        message_type: MessageType::Image,
        content: Some(
            serde_json::from_value(serde_json::json!({
                "contentType": "image",
                "source": {"imageId": id, "uuid": "", "url": "", "mimeType": "image/jpeg",
                    "size": original_png().len(), "width": 1, "height": 1},
                "thumbnail": null, "description": "",
            }))
            .unwrap(),
        ),
        ..Default::default()
    });
    stores.messages.save_batch(&messages).await.unwrap();
    f.cache_admin
        .put_bytes("original-bad-cache", &original_png(), "image/jpeg")
        .await
        .unwrap();
    let api = operations(Arc::new(f.service.clone()), Default::default()).with_messages(Arc::new(
        MessageViewAssembler::new(stores.messages, stores.user_profiles_reader.unwrap()),
    ));
    let mut observed = Vec::new();
    for message_id in ids {
        let saved = api
            .save_message_media(SaveMessageMediaRequest {
                message_id: message_id.into(),
                ..Default::default()
            })
            .await;
        if let Ok(saved) = saved {
            let file = &saved.saved[0];
            let end = file.file_name.rsplit_once('.').map_or("", |(_, ext)| ext);
            observed.push((
                end.to_owned(),
                file.from_cache,
                tokio::fs::read(&file.path).await.unwrap() == original_png(),
            ));
        } else {
            observed.push(("rejected".into(), false, false));
        }
    }
    assert_eq!(
        observed,
        [
            ("png".into(), false, true),
            ("png".into(), false, true),
            ("png".into(), false, true),
            ("png".into(), true, true),
            ("rejected".into(), false, false),
        ]
    );
    assert_eq!(f.hits.load(Ordering::SeqCst), 4);
    assert!(leftovers(&downloads).is_empty());
    assert!(
        f.downloads
            .get_saved_path("original-html")
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        f.cache_admin
            .get_cached("original-html")
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn image_download_preserves_svg_bytes_and_corrects_the_supplied_extension() {
    let f = fixture().await;
    let dir = f.root.join("stage");
    tokio::fs::create_dir_all(&dir).await.unwrap();
    let svg =
        br#"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>"#;
    let source = f.root.join("mislabelled.jpg");
    tokio::fs::write(&source, svg).await.unwrap();
    let mut download = request("svg", "original.jpg");
    download.remote_file_id = None;
    download.source_path = Some(source.to_string_lossy().into_owned());
    download.target_directory = Some(dir.to_string_lossy().into_owned());
    download.require_image = true;
    let result = f
        .service
        .download_to_user_directory(download)
        .await
        .unwrap();
    assert_eq!(result.file_name, "original.svg");
    assert_eq!(tokio::fs::read(result.path).await.unwrap(), svg);
    assert_eq!(f.hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn file_and_video_uploads_keep_the_bytes_and_report_native_recovery() {
    use crate::infrastructure::persistence::sqlite::SqliteUploadManifestRepo;
    use crate::runtime::media::operations;

    let f = fixture().await;
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    init_schema(&pool).await.unwrap();
    let mut service = f.service.clone();
    service.upload_manifest_store = Some(Arc::new(SqliteUploadManifestRepo::new(pool)));
    let api = operations(Arc::new(service), Default::default());
    let file = f.root.join("report.txt");
    let video = f.root.join("clip.mp4");
    let video_bytes = b"\x00\x00\x00\x18ftypmp42\x00\x00\x00\x00mp42isom";
    tokio::fs::write(&file, b"fixture report").await.unwrap();
    tokio::fs::write(&video, video_bytes).await.unwrap();
    let uploaded_file = api.upload_file_from_path(&file, None).await.unwrap();
    let uploaded_video = api
        .upload_video_from_path_with_progress(&video, None, None)
        .await
        .unwrap();
    assert_eq!(uploaded_file.file_name, "report.txt");
    assert_eq!(uploaded_file.mime_type, "application/octet-stream");
    assert_eq!(uploaded_video.file_name, "clip.mp4");
    assert_eq!(uploaded_video.mime_type, "video/mp4");
    assert_ne!(uploaded_file.file_id, uploaded_video.file_id);
    assert_eq!(
        *f.uploads.lock().unwrap(),
        vec![b"fixture report".to_vec(), video_bytes.to_vec()]
    );
    for (source, resumable) in [("path", true), ("bytes", false)] {
        let recovery = api.upload_recovery(source).await.unwrap();
        assert_eq!(recovery.same_session, resumable);
        assert_eq!(recovery.after_restart, resumable);
        assert!(!recovery.requires_source_reselection);
    }
}

fn leftovers(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|it| {
            it.filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.ends_with(".flaredownload"))
                .collect()
        })
        .unwrap_or_default()
}

#[tokio::test]
async fn saves_into_chosen_directory_and_reuses_the_cache() {
    let f = fixture().await;
    let chosen = f.root.join("我的下载");
    let info = f
        .service
        .user_download_set_directory(Some(&chosen.to_string_lossy()))
        .await
        .unwrap();
    assert!(info.is_custom);
    assert_eq!(PathBuf::from(&info.directory), chosen);

    let first = f
        .service
        .download_to_user_directory(request("ok-1", "截图.png"))
        .await
        .unwrap();
    assert_eq!(PathBuf::from(&first.path), chosen.join("截图.png"));
    assert_eq!(std::fs::read(&first.path).unwrap(), PNG);
    assert!(!first.from_cache);
    assert_eq!(first.download_key, "ok-1");
    assert_eq!(f.hits.load(Ordering::SeqCst), 1);
    assert!(leftovers(&chosen).is_empty());

    // 远端图片保存时顺带进了缓存：再保存一次不走网络，同名文件带序号。
    let second = f
        .service
        .download_to_user_directory(request("ok-1", "截图.png"))
        .await
        .unwrap();
    assert!(second.from_cache);
    assert_eq!(second.file_name, "截图 (1).png");
    assert_eq!(f.hits.load(Ordering::SeqCst), 1);
    assert_eq!(
        f.service
            .user_download_get_saved_path("ok-1")
            .await
            .unwrap(),
        Some(second.path.clone())
    );
}

#[tokio::test]
async fn a_saved_file_deleted_by_the_user_is_hidden_until_replaced_by_a_download() {
    let f = fixture().await;
    let chosen = f.root.join("gone");
    f.service
        .user_download_set_directory(Some(&chosen.to_string_lossy()))
        .await
        .unwrap();
    let saved = f
        .service
        .download_to_user_directory(request("ok-gone", "合同.pdf"))
        .await
        .unwrap();
    assert_eq!(
        f.service
            .user_download_get_saved_path("ok-gone")
            .await
            .unwrap(),
        Some(saved.path.clone())
    );

    std::fs::remove_file(&saved.path).unwrap();
    assert_eq!(
        f.service
            .user_download_get_saved_path("ok-gone")
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        f.downloads.get_saved_path("ok-gone").await.unwrap(),
        Some(saved.path)
    );

    // 再下载一次回到原名（旧文件已不在），记录指向新文件。
    let again = f
        .service
        .download_to_user_directory(request("ok-gone", "合同.pdf"))
        .await
        .unwrap();
    assert_eq!(again.file_name, "合同.pdf");
    assert_eq!(
        f.service
            .user_download_get_saved_path("ok-gone")
            .await
            .unwrap(),
        Some(again.path)
    );
}

#[tokio::test]
async fn a_name_without_extension_gets_one_from_the_media_type() {
    let f = fixture().await;
    let chosen = f.root.join("ext");
    f.service
        .user_download_set_directory(Some(&chosen.to_string_lossy()))
        .await
        .unwrap();
    let saved = f
        .service
        .download_to_user_directory(request("ok-ext", "IMG_20260927"))
        .await
        .unwrap();
    assert_eq!(saved.file_name, "IMG_20260927.png");
    // 名字自带扩展名时原样保留。
    let named = f
        .service
        .download_to_user_directory(request("ok-ext2", "报告.pdf"))
        .await
        .unwrap();
    assert_eq!(named.file_name, "报告.pdf");
    assert!(leftovers(&chosen).is_empty());
}

#[tokio::test]
async fn default_directory_and_reset() {
    let f = fixture().await;
    let info = f.service.user_download_get_directory().await.unwrap();
    assert!(!info.is_custom);
    assert_eq!(info.custom_directory, None);
    assert_eq!(info.directory, info.default_directory);
    assert!(info.directory.ends_with("flare"), "{}", info.directory);

    assert!(
        f.service
            .user_download_set_directory(Some("relative/dir"))
            .await
            .is_err(),
        "相对路径必须拒绝"
    );
    let chosen = f.root.join("picked");
    f.service
        .user_download_set_directory(Some(&chosen.to_string_lossy()))
        .await
        .unwrap();
    let reset = f.service.user_download_set_directory(None).await.unwrap();
    assert!(!reset.is_custom);
    assert_eq!(reset.directory, info.default_directory);
}

#[tokio::test]
async fn failed_download_leaves_nothing_behind() {
    let f = fixture().await;
    let chosen = f.root.join("out");
    f.service
        .user_download_set_directory(Some(&chosen.to_string_lossy()))
        .await
        .unwrap();
    let err = f
        .service
        .download_to_user_directory(request("broken-1", "坏文件.pdf"))
        .await;
    assert!(err.is_err());
    assert!(!chosen.join("坏文件.pdf").exists());
    assert!(leftovers(&chosen).is_empty(), "{:?}", leftovers(&chosen));
    assert_eq!(
        f.service
            .user_download_get_saved_path("broken-1")
            .await
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn resolving_media_access_never_writes_the_cache() {
    let f = fixture().await;
    let reference =
        crate::domain::media::port::MessageMediaReference::new("chat-1".into(), 7).unwrap();
    for _ in 0..2 {
        let plain = MediaServiceAdapter::resolve_media_access_with_reference(
            &f.service, "ok-read", 600, None,
        )
        .await
        .unwrap();
        assert_eq!(plain.source, "remote");
        let bound = MediaServiceAdapter::resolve_media_access_with_reference(
            &f.service,
            "ok-message-preview",
            600,
            Some(&reference),
        )
        .await
        .unwrap();
        assert_eq!(bound.source, "remote");
    }
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert_eq!(f.hits.load(Ordering::SeqCst), 0, "a read downloaded media");
    assert!(f.cache_admin.get_cached("ok-read").await.unwrap().is_none());
    assert!(
        f.cache_admin
            .get_cached("ok-message-preview")
            .await
            .unwrap()
            .is_none()
    );
}

/// Loop L1 of the image-loading plan: a copy this device already holds is shown without asking
/// the gateway, even with a message reference. The fake gateway refuses `denied-*`, so any
/// `file-url` round trip turns this into an error.
#[tokio::test]
async fn a_cached_copy_is_shown_without_asking_the_gateway() {
    let f = fixture().await;
    f.cache_admin
        .put_bytes("denied-cached", PNG, "image/png")
        .await
        .unwrap();
    let reference =
        crate::domain::media::port::MessageMediaReference::new("chat-1".into(), 7).unwrap();
    let read = MediaServiceAdapter::resolve_media_access_with_reference(
        &f.service,
        "denied-cached",
        600,
        Some(&reference),
    )
    .await
    .expect("a cache hit must not wait for the gateway");
    assert_eq!(read.source, "local");
    assert_eq!(std::fs::read(read.local_path.unwrap()).unwrap(), PNG);
    let hit =
        MediaServiceAdapter::cache_remote_media(&f.service, "denied-cached", 600, Some(&reference))
            .await
            .expect("a cache hit must not wait for the gateway");
    assert_eq!(std::fs::read(hit.local_path).unwrap(), PNG);
    assert_eq!(f.hits.load(Ordering::SeqCst), 0, "a cache hit downloaded");
}

#[tokio::test]
async fn a_timeline_read_finds_the_cached_copies_on_disk_in_one_lookup() {
    let f = fixture().await;
    let kept = f
        .cache_admin
        .put_bytes("a", PNG, "image/png")
        .await
        .unwrap();
    let gone = f
        .cache_admin
        .put_bytes("b", PNG, "image/png")
        .await
        .unwrap();
    std::fs::remove_file(&gone.local_path).unwrap();
    let paths = f
        .cache_admin
        .cached_file_paths(&["a", "b", "never-cached"])
        .await
        .unwrap();
    assert_eq!(
        paths,
        std::collections::HashMap::from([("a".to_owned(), kept.local_path)])
    );
    assert_eq!(f.hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn concurrent_cache_calls_download_a_file_once() {
    let f = fixture().await;
    let calls = (0..4).map(|_| f.service.cache_remote_media("ok-slow-1", 600, None));
    let entries = futures_util::future::join_all(calls).await;
    let paths: Vec<String> = entries.into_iter().map(|e| e.unwrap().local_path).collect();
    assert!(paths.iter().all(|p| p == &paths[0]), "{paths:?}");
    assert_eq!(
        f.hits.load(Ordering::SeqCst),
        1,
        "the same file was downloaded twice"
    );
    assert!(
        f.service.cache_fills.lock().unwrap().is_empty(),
        "the per-file lock is released"
    );
    // Different files still download in parallel, each once.
    let calls = ["ok-slow-2", "ok-slow-3"].map(|fid| f.service.cache_remote_media(fid, 600, None));
    for entry in futures_util::future::join_all(calls).await {
        entry.unwrap();
    }
    assert_eq!(f.hits.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn cache_refuses_an_entry_over_32_mib() {
    let f = fixture().await;
    let err = f
        .service
        .cache_remote_media("huge-video", 600, None)
        .await
        .expect_err("over the cache entry limit");
    assert_eq!(err.code(), Some(ErrorCode::ResourceExhausted));
    assert!(
        f.cache_admin
            .get_cached("huge-video")
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn cache_has_a_default_cap_and_clears_staging() {
    let f = fixture().await;
    let stats = f.cache_admin.media_cache_stats().await.unwrap();
    assert_eq!(stats.max_bytes, DEFAULT_MEDIA_CACHE_MAX_BYTES);
    assert!(stats.max_bytes_is_default);

    let entry = f
        .service
        .cache_remote_media("ok-2", 600, None)
        .await
        .unwrap();
    assert_eq!(entry.mime_type, "image/png");
    assert_eq!(entry.size_bytes, PNG.len() as i64);
    let staging = f.root.join("media_cache").join(".staging");
    std::fs::write(staging.join("orphan.part"), b"x").unwrap();
    f.cache_admin.clear_media_cache().await.unwrap();
    assert!(!staging.exists());
    assert_eq!(
        f.cache_admin.media_cache_stats().await.unwrap().entry_count,
        0
    );

    f.cache_admin.set_media_cache_max_bytes(10).await.unwrap();
    let stats = f.cache_admin.media_cache_stats().await.unwrap();
    assert_eq!(stats.max_bytes, 10);
    assert!(!stats.max_bytes_is_default);
}

/// 发送方选中的一张图：PNG 头 + 一段可区分的字节（与假网关 blob 返回的不同）。
fn picked_image(dir: &Path, name: &str) -> (PathBuf, Vec<u8>) {
    std::fs::create_dir_all(dir).unwrap();
    let mut bytes = PNG[..8].to_vec();
    bytes.extend((0..4096u32).map(|i| (i % 251) as u8));
    let path = dir.join(name);
    std::fs::write(&path, &bytes).unwrap();
    (path, bytes)
}

/// `message.send` 上传本地来源的方式：路径来源、不带载荷。
fn from_path(path: &Path) -> ProcessedMedia {
    ProcessedMedia {
        source: UploadInput::path(path.to_string_lossy().into_owned()),
        metadata: MediaMetadata::default(),
        payload: None,
    }
}

/// `data:` 来源解码后的上传方式：字节载荷。
fn from_payload(name: &str, bytes: &[u8]) -> ProcessedMedia {
    let metadata = MediaMetadata {
        file_name: name.to_string(),
        mime_type: "image/png".to_string(),
        size: bytes.len() as u64,
        ..Default::default()
    };
    ProcessedMedia {
        source: UploadInput::bytes("data:image/png;base64,", metadata.clone()),
        metadata,
        payload: Some(bytes.to_vec()),
    }
}

#[tokio::test]
async fn a_sent_local_image_resolves_to_a_local_copy() {
    let f = fixture().await;
    let (src, bytes) = picked_image(&f.root.join("相册"), "IMG_0001.png");

    // message.send 上传本地来源走的入口。
    let uploaded =
        <MediaService as MediaServiceAdapter>::upload(&f.service, from_path(&src), None, None)
            .await
            .unwrap();
    assert!(
        uploaded.file_id.starts_with("ok-up-"),
        "{}",
        uploaded.file_id
    );

    let access = f
        .service
        .resolve_media_access(&uploaded.file_id, 600, None)
        .await
        .unwrap();
    assert_eq!(access.source, "local");
    let local = PathBuf::from(
        access
            .local_path
            .expect("发送方自己刚发的图应直接命中本地缓存"),
    );
    assert_ne!(local, src, "缓存里是一份副本，不是用户的原文件");
    assert_eq!(std::fs::read(&local).unwrap(), bytes);
    // 原文件原样留在原处。
    assert_eq!(std::fs::read(&src).unwrap(), bytes);
    assert_eq!(
        f.service
            .user_download_get_saved_path(&uploaded.file_id)
            .await
            .unwrap(),
        Some(src.to_string_lossy().into_owned())
    );
    let entry = f
        .cache_admin
        .get_cached(&uploaded.file_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(entry.mime_type, "image/png");
    assert_eq!(entry.size_bytes, bytes.len() as i64);
    std::fs::remove_file(src).unwrap();
    assert_eq!(
        f.service
            .user_download_get_saved_path(&uploaded.file_id)
            .await
            .unwrap(),
        Some(local.to_string_lossy().into_owned())
    );

    // 直接调 media.upload_image 也一样。
    let (src2, bytes2) = picked_image(&f.root.join("相册"), "IMG_0002.png");
    let direct = f
        .service
        .upload_image_from_path_with_progress(&src2, None, None)
        .await
        .unwrap();
    let access2 = f
        .service
        .resolve_media_access(&direct.file_id, 600, None)
        .await
        .unwrap();
    assert_eq!(std::fs::read(access2.local_path.unwrap()).unwrap(), bytes2);
    assert_eq!(
        f.cache_admin.media_cache_stats().await.unwrap().entry_count,
        2
    );

    // 没有为自己刚发出的图再从网络下载一遍。
    assert_eq!(f.hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn an_uploaded_payload_resolves_to_a_local_copy() {
    let f = fixture().await;
    let mut bytes = PNG[..8].to_vec();
    bytes.extend_from_slice(b"pasted screenshot");
    let uploaded = <MediaService as MediaServiceAdapter>::upload(
        &f.service,
        from_payload("paste.png", &bytes),
        None,
        None,
    )
    .await
    .unwrap();
    let access = f
        .service
        .resolve_media_access(&uploaded.file_id, 600, None)
        .await
        .unwrap();
    let local = access.local_path.expect("上传的字节应进缓存");
    assert_eq!(std::fs::read(local).unwrap(), bytes);
    assert_eq!(f.hits.load(Ordering::SeqCst), 0);
}

/// 每次写入都失败的缓存（磁盘满、目录不可写）：记下写入被尝试的次数。
#[derive(Default)]
struct FailingCache {
    writes: AtomicUsize,
}

#[async_trait]
impl MediaCacheStore for FailingCache {
    async fn cached_file_path(&self, _file_id: &str) -> Result<Option<String>> {
        Ok(None)
    }

    async fn get_cached(&self, _file_id: &str) -> Result<Option<MediaCacheEntryVo>> {
        Ok(None)
    }

    async fn put_bytes(
        &self,
        _file_id: &str,
        _data: &[u8],
        _mime_type: &str,
    ) -> Result<MediaCacheEntryVo> {
        self.writes.fetch_add(1, Ordering::SeqCst);
        Err(CoreSdkError::system("media cache write: disk full"))
    }

    async fn remove(&self, _file_id: &str) -> Result<()> {
        Ok(())
    }

    async fn staging_dir(&self) -> Result<PathBuf> {
        Err(CoreSdkError::system("media cache mkdir: disk full"))
    }

    async fn put_file(
        &self,
        _file_id: &str,
        _source: &Path,
        _mime_type: &str,
        _move_source: bool,
    ) -> Result<MediaCacheEntryVo> {
        self.writes.fetch_add(1, Ordering::SeqCst);
        Err(CoreSdkError::system("media cache write: disk full"))
    }
}

#[tokio::test]
async fn a_cache_failure_never_fails_the_upload() {
    let (base, _hits, _) = fake_gateway().await;
    let cache = Arc::new(FailingCache::default());
    let service = MediaService::new(
        crate::runtime::executor::try_spawn_native_task,
        HttpClient::new(base),
        Arc::new(RwLock::new("u1".to_string())),
        None,
        Some(cache.clone() as Arc<dyn MediaCacheStore>),
        None,
        None,
    );
    let dir = std::env::temp_dir().join(format!("flare-media-{}", uuid::Uuid::new_v4().simple()));
    let (src, bytes) = picked_image(&dir, "IMG_0003.png");

    let uploaded =
        <MediaService as MediaServiceAdapter>::upload(&service, from_path(&src), None, None)
            .await
            .expect("缓存写不进去也不能让发送失败");
    assert!(
        uploaded.file_id.starts_with("ok-up-"),
        "{}",
        uploaded.file_id
    );
    assert_eq!(
        cache.writes.load(Ordering::SeqCst),
        1,
        "上传成功后应尝试写缓存"
    );
    assert_eq!(std::fs::read(&src).unwrap(), bytes);

    <MediaService as MediaServiceAdapter>::upload(
        &service,
        from_payload("paste.png", &bytes),
        None,
        None,
    )
    .await
    .expect("字节上传同理");
    assert_eq!(cache.writes.load(Ordering::SeqCst), 2);

    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn uploads_over_the_per_entry_limit_are_not_cached() {
    let f = fixture().await;
    let (src, _) = picked_image(&f.root.join("相册"), "big.png");
    let uploaded = UploadedMedia {
        file_id: "ok-up-big".to_string(),
        file_name: "big.png".to_string(),
        mime_type: "image/png".to_string(),
        size: 0,
        url: None,
        cdn_url: None,
    };
    f.service
        .cache_uploaded_file(&uploaded, &src, AUTO_CACHE_MAX_ENTRY_BYTES + 1)
        .await;
    assert!(
        f.cache_admin
            .get_cached("ok-up-big")
            .await
            .unwrap()
            .is_none()
    );
    f.service
        .cache_uploaded_file(&uploaded, &src, AUTO_CACHE_MAX_ENTRY_BYTES)
        .await;
    assert!(
        f.cache_admin
            .get_cached("ok-up-big")
            .await
            .unwrap()
            .is_some()
    );
    // 用户的原文件始终留在原处。
    assert!(src.exists());
}

#[tokio::test]
async fn uploaded_avatar_dual_writes_public_url_cache_and_notifies_watch() {
    let f = fixture().await;
    let (base, _, _) = fake_gateway().await;
    let notified = Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = notified.clone();
    let service = MediaService::new(
        crate::runtime::executor::try_spawn_native_task,
        HttpClient::new(base.clone()),
        Arc::new(RwLock::new("u1".to_string())),
        None,
        Some(f.cache_admin.clone() as Arc<dyn MediaCacheStore>),
        Some(f.cache_admin.clone()),
        None,
    )
    .on_cache_write(move |entry| {
        sink.lock().unwrap().push(entry.file_id.clone());
    });

    let public_url_bytes = format!("{base}/public/avatar-bytes.png");
    let uploaded_bytes = UploadedMedia {
        file_id: "ok-up-avatar-bytes".to_string(),
        file_name: "avatar.png".to_string(),
        mime_type: "image/png".to_string(),
        size: PNG.len() as i64,
        url: Some(public_url_bytes.clone()),
        cdn_url: None,
    };
    service.cache_uploaded_bytes(&uploaded_bytes, PNG).await;
    assert!(
        f.cache_admin
            .cached_file_path("ok-up-avatar-bytes")
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        f.cache_admin
            .cached_file_path(&public_url_bytes)
            .await
            .unwrap()
            .is_some(),
        "uploaded bytes must also be indexed by public media cache key"
    );
    assert!(
        notified.lock().unwrap().contains(&public_url_bytes),
        "cache_written watch callback must be notified for public url"
    );

    let (src, _) = picked_image(&f.root.join("self"), "avatar-file.png");
    let public_url_file = format!("{base}/public/avatar-file.png");
    let uploaded_file = UploadedMedia {
        file_id: "ok-up-avatar-file".to_string(),
        file_name: "avatar-file.png".to_string(),
        mime_type: "image/png".to_string(),
        size: std::fs::metadata(&src).unwrap().len() as i64,
        url: Some(public_url_file.clone()),
        cdn_url: None,
    };
    service
        .cache_uploaded_file(&uploaded_file, &src, uploaded_file.size as u64)
        .await;
    assert!(
        f.cache_admin
            .cached_file_path("ok-up-avatar-file")
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        f.cache_admin
            .cached_file_path(&public_url_file)
            .await
            .unwrap()
            .is_some(),
        "uploaded file must also be indexed by public media cache key"
    );
    assert!(
        notified.lock().unwrap().contains(&public_url_file),
        "cache_written watch callback must be notified for uploaded file public url"
    );
}
