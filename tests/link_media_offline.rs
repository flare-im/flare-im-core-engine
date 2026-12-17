#![cfg(not(target_arch = "wasm32"))]

#[path = "link_media_offline/album.rs"]
mod album;
mod link_lab;

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use flare_im_core_engine::model::{ConfirmationRequest, MessageKey, SendConfirmation};
use flare_im_core_engine::prelude::*;
use flare_im_core_engine::storage::in_memory_im_provider;
use link_lab::*;
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

fn picture() -> Vec<u8> {
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(2, 2)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    png.into_inner()
}

fn voice() -> Vec<u8> {
    // 100 ms, mono PCM at 8 kHz.
    let mut wav = b"RIFF\x44\x03\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x40\x1f\0\0\x01\0\x08\0data\x20\x03\0\0".to_vec();
    wav.extend([128; 800]);
    wav
}

#[derive(Default)]
struct Uploads {
    online: bool,
    attempts_offline: usize,
    initiations: usize,
    drop_next_put: bool,
    hold_complete_reply: Option<tokio::sync::oneshot::Receiver<()>>,
    bodies: Vec<Vec<u8>>,
}

// A loopback media endpoint. The PUT must carry the picked bytes before the message leaves.
async fn media_endpoint(uploads: Arc<Mutex<Uploads>>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let url = base.clone();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let mut stream = BufReader::new(socket);
            let mut request = String::new();
            stream.read_line(&mut request).await.unwrap();
            let mut len = 0;
            loop {
                let mut header = String::new();
                stream.read_line(&mut header).await.unwrap();
                if header.trim().is_empty() {
                    break;
                }
                if let Some(value) = header.to_lowercase().strip_prefix("content-length:") {
                    len = value.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; len];
            stream.read_exact(&mut body).await.unwrap();
            if request.starts_with("PUT /put/")
                && std::mem::take(&mut uploads.lock().unwrap().drop_next_put)
            {
                continue;
            }
            let response = reply(&request, &base, &mut uploads.lock().unwrap(), body);
            if request.contains("/uploads/complete") {
                let gate = uploads.lock().unwrap().hold_complete_reply.take();
                if let Some(gate) = gate {
                    gate.await.unwrap();
                }
            }
            let wire = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
                response.len()
            );
            stream.get_mut().write_all(wire.as_bytes()).await.unwrap();
        }
    });
    url
}

fn reply(request: &str, base: &str, uploads: &mut Uploads, body: Vec<u8>) -> String {
    if !uploads.online {
        uploads.attempts_offline += 1;
        return json!({"code": 503}).to_string();
    }
    if request.starts_with("PUT /put/") {
        uploads.bodies.push(body);
        return String::new();
    }
    let req: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let data = if request.contains("/uploads/initiate") {
        uploads.initiations += 1;
        let id = format!("remote-{}", req["metadata"]["upload_id"].as_str().unwrap());
        json!({
            "upload_id": id, "file_id": id, "success": true,
            "transport_kind": "DIRECT_UPLOAD_TRANSPORT_KIND_SINGLE_PUT",
            "bucket": "media", "object_key": id, "total_parts": 1,
            "part_size": req["metadata"]["file_size"], "upload_url": format!("{base}/put/{id}")
        })
    } else {
        assert!(request.contains("/uploads/complete"));
        json!({"file_id": req["upload_id"], "success": true})
    };
    json!({"code": 0, "data": data}).to_string()
}

async fn offline_client(root: &Path, endpoints: CoreEndpoints, db: LoginDbKind) -> IMClient {
    let client = initialized_client(root, endpoints).await;
    client.prepare(USER_ID, db).await.unwrap();
    client
}

async fn initialized_client(root: &Path, endpoints: CoreEndpoints) -> IMClient {
    let client = IMClient::new();
    client
        .init(
            Some("development".into()),
            Some(SdkConfigOverlay {
                data_url: Some(root.display().to_string()),
                endpoints: Some(endpoints),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    client
        .notify_network_change(NetworkChangeEvent::default())
        .await
        .unwrap();
    client
}

async fn send_pair(client: &IMClient, root: &Path) -> Vec<String> {
    let image_path = root.join("image.png");
    let audio_path = root.join("voice.wav");
    tokio::fs::write(&image_path, picture()).await.unwrap();
    tokio::fs::write(&audio_path, voice()).await.unwrap();
    let build = client.message_build().unwrap();
    let image = build
        .create_image(
            CONVERSATION_ID,
            MediaSource::Path(image_path.display().to_string()),
            None,
            true,
        )
        .await
        .unwrap();
    let audio = build
        .create_audio(
            CONVERSATION_ID,
            MediaSource::Path(audio_path.display().to_string()),
        )
        .await
        .unwrap();
    let mut ids = Vec::new();
    let messages = client.message().unwrap();
    for draft in [image, audio] {
        let id = messages.send(draft.clone()).await.unwrap().client_msg_id;
        // Resubmitting the same local intent must not fork the upload or the message.
        assert_eq!(messages.send(draft).await.unwrap().client_msg_id, id);
        ids.push(id);
    }
    ids
}

async fn reopen(root: &Path, endpoints: CoreEndpoints, database: fn() -> LoginDbKind) -> IMClient {
    // Dropping the client closes SQLite pools asynchronously before releasing the file lock.
    let client = initialized_client(root, endpoints).await;
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match client.prepare(USER_ID, database()).await {
                Err(error)
                    if error.code() == Some(flare_im_core_engine::ErrorCode::LocalStoreInUse) =>
                {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                result => break result.unwrap(),
            }
        }
    })
    .await
    .expect("the previous account released its SQLite writer");
    client
}

async fn recover_pair(case: &str, database: fn() -> LoginDbKind, restart: bool, interrupt: bool) {
    let ledger = Arc::new(Mutex::new(Ledger::default()));
    let ap = AccessPoint::start("development", ledger.clone(), ServerOptions::default()).await;
    let uploads = Arc::new(Mutex::new(Uploads::default()));
    let mut endpoints = development_endpoints(ap.ws_url());
    endpoints.media_base_url = Some(media_endpoint(uploads.clone()).await);
    let root = data_root("link-media", case);
    tokio::fs::create_dir_all(&root).await.unwrap();
    let mut client = offline_client(&root, endpoints.clone(), database()).await;
    if !restart {
        go_online(&client).await;
        disconnect(&client, &ap).await;
    }
    let mut ids = send_pair(&client, &root).await;
    let text = send_text(&client, "after the recording").await;
    if restart {
        drop(client);
        client = reopen(&root, endpoints, database).await;
    }
    assert_eq!(ledger.lock().unwrap().received_total, 0);
    let queued = client
        .message()
        .unwrap()
        .list(CONVERSATION_ID, 0, 10)
        .await
        .unwrap()
        .value;
    assert_eq!(queued.len(), 3);
    assert_eq!(
        queued
            .iter()
            .filter(|message| message.local_state.uploading)
            .count(),
        2
    );
    assert!(queued.iter().all(|message| message.local_state.sending
        && !message.local_state.failed
        && (message.client_msg_id == text || message.local_state.pending_uploads.len() == 1)));
    uploads.lock().unwrap().online = true;
    uploads.lock().unwrap().drop_next_put = interrupt;
    if restart {
        connect(&client).await;
    }
    restore_network(&client).await;
    let messages = client.message().unwrap();
    for (index, id) in ids.iter().enumerate() {
        check_media(&messages, id, u64::try_from(index).unwrap() + 1).await;
    }
    check_sent(&messages, &text, 3).await;
    ids.push(text);
    disconnect(&client, &ap).await;
    restore_network(&client).await;
    wait_phase(&client, ConnectionPhase::Online, Duration::from_secs(10)).await;
    check_history(&messages).await;
    assert_eq!(ledger.lock().unwrap().first_arrivals, ids);
    assert_eq!(ledger.lock().unwrap().received_total, 3);
    assert_eq!(uploads.lock().unwrap().attempts_offline, 0);
    assert_eq!(uploads.lock().unwrap().bodies, [picture(), voice()]);
    assert_eq!(uploads.lock().unwrap().initiations, 2);
    client.logout().await.unwrap();
    tokio::fs::remove_dir_all(root).await.unwrap();
}

async fn disconnect(client: &IMClient, ap: &AccessPoint) {
    let deadline = Duration::from_secs(10);
    wait_phase(client, ConnectionPhase::Online, deadline).await;
    client
        .notify_network_change(NetworkChangeEvent::default())
        .await
        .unwrap();
    ap.relay.cut().await;
    wait_phase(client, ConnectionPhase::WaitingForNetwork, deadline).await;
}

async fn go_online(client: &IMClient) {
    connect(client).await;
    restore_network(client).await;
}

async fn restore_network(client: &IMClient) {
    client
        .notify_network_change(NetworkChangeEvent {
            available: true,
            ..Default::default()
        })
        .await
        .unwrap();
}

fn message_key(id: &str) -> MessageKey {
    MessageKey {
        conversation_id: CONVERSATION_ID.into(),
        sender_id: USER_ID.into(),
        client_msg_id: id.into(),
    }
}

async fn check_sent(messages: &MessageApi, id: &str, seq: u64) {
    let result = messages
        .await_confirmation(ConfirmationRequest {
            key: message_key(id),
            timeout_ms: 5000,
        })
        .await
        .unwrap();
    assert_eq!(
        result,
        SendConfirmation::Persisted {
            server_id: format!("server-{id}"),
            conversation_seq: seq
        }
    );
}

async fn check_media(messages: &MessageApi, id: &str, seq: u64) {
    check_sent(messages, id, seq).await;
    let stored = messages
        .get_by_key(message_key(id))
        .await
        .unwrap()
        .value
        .unwrap();
    assert!(!stored.local_state.failed && !stored.local_state.sending);
    assert!(!stored.local_state.uploading && stored.local_state.pending_uploads.is_empty());
    assert!(
        stored
            .encoded_content
            .windows(7)
            .any(|part| part == b"remote-")
    );
}

async fn check_history(messages: &MessageApi) {
    assert_eq!(
        messages
            .list(CONVERSATION_ID, 0, 10)
            .await
            .unwrap()
            .value
            .len(),
        3
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn offline_picture_and_voice_upload_and_send_once_on_reconnect() {
    recover_pair(
        "memory",
        || LoginDbKind::provided(in_memory_im_provider()),
        false,
        false,
    )
    .await;
}

#[cfg(feature = "storage-sqlite")]
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn offline_picture_and_voice_resume_once_after_sqlite_reopen() {
    recover_pair(
        "reopen",
        flare_im_core_engine_storage_sqlite::sqlite,
        true,
        false,
    )
    .await;
}

#[cfg(feature = "storage-sqlite")]
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn interrupted_put_resumes_the_same_sqlite_manifest() {
    recover_pair(
        "interrupt",
        flare_im_core_engine_storage_sqlite::sqlite,
        false,
        true,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn recall_after_upload_completes_while_the_link_is_paused_prevents_replay() {
    let ledger = Arc::new(Mutex::new(Ledger::default()));
    let ap = AccessPoint::start("development", ledger.clone(), ServerOptions::default()).await;
    let (release, gate) = tokio::sync::oneshot::channel();
    let uploads = Arc::new(Mutex::new(Uploads {
        online: true,
        hold_complete_reply: Some(gate),
        ..Default::default()
    }));
    let mut endpoints = development_endpoints(ap.ws_url());
    endpoints.media_base_url = Some(media_endpoint(uploads.clone()).await);
    let root = data_root("link-media", "recall-uploaded");
    tokio::fs::create_dir_all(&root).await.unwrap();
    let stores = in_memory_im_provider();
    let pending = stores.pending_send_reader.clone().unwrap();
    let client = offline_client(&root, endpoints, LoginDbKind::provided(stores)).await;
    let ids = send_pair(&client, &root).await;
    go_online(&client).await;
    let deadline = Duration::from_secs(5);
    wait_until("picture completion request", deadline, || async {
        uploads.lock().unwrap().hold_complete_reply.is_none()
    })
    .await;

    // A new text sent online must not wait for the picture upload.
    let text = send_text(&client, "while the upload is held").await;
    check_sent(&client.message().unwrap(), &text, 1).await;
    // Let HTTP finish only after the socket outbox has stopped dispatching.
    disconnect(&client, &ap).await;
    release.send(()).unwrap();
    wait_until("picture ready to send", deadline, || async {
        pending
            .get(&ids[0])
            .await
            .unwrap()
            .is_some_and(|entry| !entry.message.local_state.uploading)
    })
    .await;
    assert_eq!(ledger.lock().unwrap().received_total, 1);
    client.message().unwrap().recall(&ids[0]).await.unwrap();
    assert!(pending.get(&ids[0]).await.unwrap().is_none());

    restore_network(&client).await;
    check_media(&client.message().unwrap(), &ids[1], 2).await;
    assert_eq!(
        ledger.lock().unwrap().first_arrivals,
        [text, ids[1].clone()]
    );
    client.logout().await.unwrap();
    tokio::fs::remove_dir_all(root).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn cancelling_or_recalling_an_unsent_upload_removes_it_from_replay() {
    let ledger = Arc::new(Mutex::new(Ledger::default()));
    let ap = AccessPoint::start("development", ledger.clone(), ServerOptions::default()).await;
    let uploads = Arc::new(Mutex::new(Uploads::default()));
    let mut endpoints = development_endpoints(ap.ws_url());
    endpoints.media_base_url = Some(media_endpoint(uploads.clone()).await);
    let root = data_root("link-media", "cancel");
    tokio::fs::create_dir_all(&root).await.unwrap();
    let stores = in_memory_im_provider();
    let pending = stores.pending_send_reader.clone().unwrap();
    let client = offline_client(&root, endpoints, LoginDbKind::provided(stores)).await;
    let ids = send_pair(&client, &root).await;
    let entries = pending.list().await.unwrap();
    assert_eq!(entries.len(), 2);
    assert!(
        entries
            .iter()
            .all(|entry| entry.message.local_state.uploading
                && entry.message.local_state.pending_uploads.len() == 1)
    );
    let media = client.media().unwrap();
    assert!(media.cancel_upload(&ids[0]).await.unwrap());
    assert!(!media.cancel_upload(&ids[0]).await.unwrap());
    let messages = client.message().unwrap();
    messages.recall(&ids[1]).await.unwrap();
    assert!(pending.list().await.unwrap().is_empty());
    let visible = messages.list(CONVERSATION_ID, 0, 10).await.unwrap().value;
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].client_msg_id, ids[0]);
    assert!(visible[0].local_state.failed && !visible[0].local_state.uploading);
    uploads.lock().unwrap().online = true;
    go_online(&client).await;
    let text = send_text(&client, "still connected").await;
    wait_until("text received", Duration::from_secs(5), || async {
        ledger.lock().unwrap().seq_of.contains_key(&text)
    })
    .await;
    assert_eq!(ledger.lock().unwrap().first_arrivals, [text]);
    assert_eq!(uploads.lock().unwrap().initiations, 0);
    client.logout().await.unwrap();
    tokio::fs::remove_dir_all(root).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn a_missing_recording_fails_until_the_user_retries_with_the_source_restored() {
    let ledger = Arc::new(Mutex::new(Ledger::default()));
    let ap = AccessPoint::start("development", ledger.clone(), ServerOptions::default()).await;
    let uploads = Arc::new(Mutex::new(Uploads::default()));
    let mut endpoints = development_endpoints(ap.ws_url());
    endpoints.media_base_url = Some(media_endpoint(uploads.clone()).await);
    let root = data_root("link-media", "missing");
    tokio::fs::create_dir_all(&root).await.unwrap();
    let stores = in_memory_im_provider();
    let pending = stores.pending_send_reader.clone().unwrap();
    let client = offline_client(&root, endpoints, LoginDbKind::provided(stores)).await;
    let path = root.join("missing.wav");
    tokio::fs::write(&path, voice()).await.unwrap();
    let source = MediaSource::Path(path.display().to_string());
    let draft = client
        .message_build()
        .unwrap()
        .create_audio(CONVERSATION_ID, source.clone())
        .await
        .unwrap();
    let messages = client.message().unwrap();
    let id = messages.send(draft.clone()).await.unwrap().client_msg_id;
    let key = message_key(&id);
    tokio::fs::remove_file(&path).await.unwrap();
    uploads.lock().unwrap().online = true;
    go_online(&client).await;
    let outcome = messages
        .await_confirmation(ConfirmationRequest {
            key: key.clone(),
            timeout_ms: 5000,
        })
        .await
        .unwrap();
    assert!(matches!(outcome, SendConfirmation::Failed { .. }));
    let failed = messages
        .get_by_key(key.clone())
        .await
        .unwrap()
        .value
        .unwrap();
    assert!(
        failed.local_state.failed && !failed.local_state.uploading && !failed.local_state.sending
    );
    assert_eq!(failed.local_state.pending_uploads, [source]);
    assert!(pending.list().await.unwrap().is_empty());
    assert_eq!(ledger.lock().unwrap().received_total, 0);

    tokio::fs::write(&path, voice()).await.unwrap();
    assert_eq!(messages.send(failed).await.unwrap().client_msg_id, id);
    check_media(&messages, &id, 1).await;
    // Replaying the original draft after its ACK must keep the confirmed row.
    assert!(messages.send(draft).await.is_err());
    assert!(pending.list().await.unwrap().is_empty());
    assert_eq!(ledger.lock().unwrap().received_total, 1);
    assert_eq!(uploads.lock().unwrap().bodies, [voice()]);
    client.logout().await.unwrap();
    tokio::fs::remove_dir_all(root).await.unwrap();
}
