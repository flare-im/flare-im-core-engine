use super::{image_info, message};

use std::sync::Arc;
use std::time::Duration;

use flare_im_core_engine::ErrorCode;
use flare_im_core_engine::client::api::{CopyableImageRequest, MediaApi, MessageMediaReference};
use flare_im_core_engine::client::{IMClient, LoginDbKind};
use flare_im_core_engine::model::message::MessageType;
use flare_im_core_engine::prelude::{CoreEndpoints, SdkConfigOverlay};
use flare_im_core_engine::storage::in_memory_im_provider;
use flare_im_core_engine_storage_sqlite::provider::open_sqlite_store_for_user;
use image::ImageEncoder;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;

const APP: &str = "test-copy";
const USER: &str = "test-account";
const MIB: usize = 1024 * 1024;

struct Gateway {
    original: Vec<u8>,
    read_waiting: Notify,
    read_closed: Notify,
    over_limit_closed: Notify,
}

impl Gateway {
    async fn handle(&self, mut request: BufReader<TcpStream>, base: &str) {
        let mut first = String::new();
        request.read_line(&mut first).await.unwrap();
        let path = first.split_ascii_whitespace().nth(1).unwrap_or("/");
        let mut headers = std::collections::HashMap::new();
        loop {
            let mut line = String::new();
            if request.read_line(&mut line).await.unwrap() == 0 || line == "\r\n" {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
            }
        }
        match path {
            "/api/v1/medias/file-url" => {
                let mut body = vec![0; headers["content-length"].parse().unwrap()];
                request.read_exact(&mut body).await.unwrap();
                let body: Value = serde_json::from_slice(&body).unwrap();
                let file_id = body["file_id"].as_str().unwrap();
                let seq = match file_id {
                    "original" => "7",
                    "oversize" => "8",
                    "stalled" => "9",
                    _ => panic!("unexpected file lookup {file_id}"),
                };
                assert_eq!(headers["authorization"], "Bearer copy-test-token");
                assert_eq!(headers["x-app-id"], APP);
                assert_eq!(headers["x-user-id"], USER);
                assert_eq!(body["conversation_id"], "conversation");
                assert_eq!(body["message_seq"], seq);
                assert_eq!(body["download"], false);
                let body =
                    json!({"code":0,"data":{"url":format!("{base}/blob/{file_id}?grant={seq}")}})
                        .to_string();
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                request
                    .get_mut()
                    .write_all(response.as_bytes())
                    .await
                    .unwrap();
            }
            "/blob/original?grant=7" => {
                assert!(!headers.contains_key("authorization"));
                let socket = request.get_mut();
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    self.original.len()
                );
                socket.write_all(head.as_bytes()).await.unwrap();
                // The 32 MiB display cache rejects on headers and closes this body.
                let _ = socket.write_all(&self.original).await;
            }
            "/blob/oversize?grant=8" => {
                assert!(!headers.contains_key("authorization"));
                let socket = request.get_mut();
                socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n").await.unwrap();
                let chunk = vec![0; MIB];
                for _ in 0..64 {
                    socket.write_all(b"100000\r\n").await.unwrap();
                    socket.write_all(&chunk).await.unwrap();
                    socket.write_all(b"\r\n").await.unwrap();
                }
                socket.write_all(b"1\r\nx\r\n").await.unwrap();
                // The body never terminates normally. Reading to EOF cannot pass this case.
                assert_eq!(request.read(&mut [0]).await.unwrap_or_default(), 0);
                self.over_limit_closed.notify_one();
            }
            "/blob/stalled?grant=9" => {
                assert!(!headers.contains_key("authorization"));
                request.get_mut().write_all(b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: 65536\r\nConnection: close\r\n\r\npartial").await.unwrap();
                self.read_waiting.notify_one();
                assert_eq!(request.read(&mut [0]).await.unwrap_or_default(), 0);
                self.read_closed.notify_one();
            }
            _ => {
                let _ = request
                    .get_mut()
                    .write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    )
                    .await;
            }
        }
    }
}

fn copy_request(message_id: &str) -> CopyableImageRequest {
    CopyableImageRequest {
        message_id: message_id.into(),
        image_index: None,
        quoted: false,
    }
}

async fn start_gateway() -> (String, Arc<Gateway>, tokio::task::JoinHandle<()>) {
    let mut original = Vec::new();
    PngEncoder::new_with_quality(
        &mut original,
        CompressionType::Uncompressed,
        FilterType::NoFilter,
    )
    .write_image(
        &vec![23; 6000 * 6000],
        6000,
        6000,
        image::ExtendedColorType::L8,
    )
    .unwrap();
    assert!((32 * MIB..=64 * MIB).contains(&original.len()));
    let gateway = Arc::new(Gateway {
        original,
        read_waiting: Notify::new(),
        read_closed: Notify::new(),
        over_limit_closed: Notify::new(),
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (host, base_url) = (gateway.clone(), base.clone());
    let server = tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let (host, base_url) = (host.clone(), base_url.clone());
            tokio::spawn(async move { host.handle(BufReader::new(socket), &base_url).await });
        }
    });
    (base, gateway, server)
}

#[tokio::test]
async fn cold_original_copy_uses_authorized_bounded_read_and_releases_on_account_switch() {
    let (base, gateway, server) = start_gateway().await;
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let stores = open_sqlite_store_for_user(&root, "copy-fixture", APP, USER)
        .await
        .unwrap();
    let rows = ["original", "oversize", "stalled"]
        .into_iter()
        .zip(7..=9)
        .map(|(id, seq)| {
            let mut row = message(
                id,
                seq,
                MessageType::Image,
                json!({
                    "contentType":"image","description":"","source":image_info(id)
                }),
            );
            row.materialize_encoded_content_from_elem();
            row
        })
        .collect::<Vec<_>>();
    stores.messages.save_batch(&rows).await.unwrap();
    let client = IMClient::new();
    client
        .init(
            Some("development".into()),
            Some(SdkConfigOverlay {
                app_id: Some(APP.into()),
                data_url: Some(root.display().to_string()),
                endpoints: Some(CoreEndpoints {
                    base_url: base.clone(),
                    websocket_url: format!("{}/offline", base.replacen("http:", "ws:", 1)),
                    quic_url: None,
                    media_base_url: None,
                    service_base_urls: Default::default(),
                }),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    client
        .prepare(USER, LoginDbKind::provided(stores))
        .await
        .unwrap();
    let media: Arc<MediaApi> = client
        .connect(USER, Some("copy-test-token"))
        .await
        .unwrap()
        .media_api;
    let reference = MessageMediaReference::new("conversation".into(), 7).unwrap();
    let display = media
        .cache_remote_media(Some("original"), None, 600, Some(&reference))
        .await
        .unwrap_err();
    assert_eq!(display.code(), Some(ErrorCode::ResourceExhausted));
    let copied = media
        .copyable_image(copy_request("original"))
        .await
        .unwrap();
    let reader = image::ImageReader::with_format(
        std::io::Cursor::new(copied.bytes),
        image::ImageFormat::Png,
    );
    assert_eq!(reader.into_dimensions().unwrap(), (6000, 6000));
    assert_eq!((copied.width, copied.height), (6000, 6000));
    assert_eq!(media.media_cache_stats().await.unwrap().entry_count, 0);

    let deadline = Duration::from_secs(8);
    let oversized = tokio::time::timeout(deadline, media.copyable_image(copy_request("oversize")))
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(oversized.code(), Some(ErrorCode::MessageFormatError));
    assert_eq!(
        oversized.as_localized().unwrap().reason,
        "flare.media.image_copy_decode_failed"
    );
    tokio::time::timeout(deadline, gateway.over_limit_closed.notified())
        .await
        .unwrap();

    let pending = tokio::spawn(async move { media.copyable_image(copy_request("stalled")).await });
    tokio::time::timeout(deadline, gateway.read_waiting.notified())
        .await
        .unwrap();
    client
        .prepare(
            "next-account",
            LoginDbKind::provided(in_memory_im_provider()),
        )
        .await
        .unwrap();
    let stale = tokio::time::timeout(deadline, pending)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert_eq!(stale.code(), Some(ErrorCode::NotConnected));
    tokio::time::timeout(deadline, gateway.read_closed.notified())
        .await
        .unwrap();
    client.uninit().await.unwrap();
    server.abort();
    std::fs::remove_dir_all(root).unwrap();
}
