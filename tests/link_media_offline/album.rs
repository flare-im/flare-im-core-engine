use super::*;
use flare_im_core_engine::model::Elem;

fn pictures() -> [Vec<u8>; 3] {
    let mut seed = 7u32;
    let pixels = image::RgbImage::from_fn(3200, 80, |_, _| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let [r, g, b, _] = seed.to_be_bytes();
        image::Rgb([r, g, b])
    });
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 95)
        .encode_image(&pixels)
        .unwrap();
    let mut png = std::io::Cursor::new(Vec::new());
    pixels.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let mut gif = Vec::new();
    let frames = [[255, 0, 0, 255], [0, 0, 255, 255]]
        .map(|color| image::Frame::new(image::RgbaImage::from_pixel(16, 8, image::Rgba(color))));
    image::codecs::gif::GifEncoder::new(&mut gif)
        .encode_frames(frames)
        .unwrap();
    [jpeg, png.into_inner(), gif]
}

async fn draft(client: &IMClient, root: &Path, bytes: &[Vec<u8>; 3], original: bool) -> IMMessage {
    let mut items = Vec::new();
    for (ext, body) in ["jpg", "png", "gif"].into_iter().zip(bytes) {
        let path = root.join(format!("picked.{ext}"));
        tokio::fs::write(&path, body).await.unwrap();
        let mut item = ImageGroupBuildItem::new(MediaSource::Path(path.display().to_string()));
        // The picker may still report the size before an edit.
        item.size = 13;
        items.push(item);
    }
    client
        .message_build()
        .unwrap()
        .create_image_group(
            CONVERSATION_ID,
            items,
            "album",
            Default::default(),
            original,
        )
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn album_uploads_static_thumbnails_and_weights_progress_by_uploaded_bytes() {
    let ledger = Arc::new(Mutex::new(Ledger::default()));
    let ap = AccessPoint::start("development", ledger, ServerOptions::default()).await;
    let uploads = Arc::new(Mutex::new(Uploads::default()));
    let mut endpoints = development_endpoints(ap.ws_url());
    endpoints.media_base_url = Some(media_endpoint(uploads.clone()).await);
    let root = data_root("link-media", "album");
    tokio::fs::create_dir_all(&root).await.unwrap();
    let client = offline_client(
        &root,
        endpoints,
        LoginDbKind::provided(in_memory_im_provider()),
    )
    .await;
    let bytes = pictures();
    let messages = client.message().unwrap();
    uploads.lock().unwrap().online = true;
    go_online(&client).await;
    for original in [false, true] {
        let message = draft(&client, &root, &bytes, original).await;
        assert_eq!(message.local_state.send_original, original);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let progress = seen.clone();
        let receipt = messages
            .send_with_media_progress(
                message,
                Some(Arc::new(move |p| {
                    progress.lock().unwrap().push((
                        p.uploaded_bytes,
                        p.total_bytes,
                        matches!(p.phase, UploadPhase::Finished),
                    ));
                })),
            )
            .await
            .unwrap();
        let id = receipt.client_msg_id;
        check_media(&messages, &id, if original { 2 } else { 1 }).await;
        let sent = messages
            .get_by_key(message_key(&id))
            .await
            .unwrap()
            .value
            .unwrap();
        let bodies = std::mem::take(&mut uploads.lock().unwrap().bodies);
        verify_album(sent, &bodies, &bytes, original);
        let total: u64 = bodies.iter().map(|b| b.len() as u64).sum();
        let seen = seen.lock().unwrap();
        assert!(seen.iter().all(|p| p.1 == total));
        assert!(seen.contains(&(bodies[0].len() as u64, total, false)));
        assert!(
            seen.windows(2)
                .all(|pair| pair[0].0 <= pair[1].0 && !pair[0].2)
        );
        assert_eq!(seen.last(), Some(&(total, total, true)));
    }
    client.logout().await.unwrap();
    tokio::fs::remove_dir_all(root).await.unwrap();
}

fn verify_album(sent: IMMessage, bodies: &[Vec<u8>], picked: &[Vec<u8>; 3], original: bool) {
    assert_eq!(bodies.len(), if original { 3 } else { 5 });
    let Some(Elem::ImageGroup(group)) = sent.content else {
        panic!("missing album")
    };
    assert_eq!(group.images.len(), 3);
    for (index, (info, body)) in group.images.iter().zip(bodies).enumerate() {
        assert!(info.image_id.starts_with("remote-"));
        assert!(info.url.is_empty());
        assert_eq!(info.size, body.len() as i64);
        assert!(!info.blurhash.is_empty());
        let size = if index == 2 {
            (16, 8)
        } else if original {
            (3200, 80)
        } else {
            (2560, 64)
        };
        assert_eq!((info.width, info.height), size);
        let actual = image::load_from_memory(body).unwrap();
        assert_eq!(
            (actual.width(), actual.height()),
            (size.0 as u32, size.1 as u32)
        );
        if original || index == 2 {
            assert_eq!(body.as_slice(), picked[index].as_slice());
        } else {
            assert!(body.len() < picked[index].len());
            assert_eq!(image::guess_format(body).unwrap(), image::ImageFormat::Jpeg);
            assert_eq!(info.mime_type, "image/jpeg");
        }
    }
    assert!(group.images[2].animated);
    assert_eq!(group.thumbnails.len(), if original { 0 } else { 2 });
    for (index, entry) in group.thumbnails.iter().enumerate() {
        let thumbnail = &entry.thumbnail;
        let body = &bodies[3 + index];
        assert_eq!(entry.image_index, index as u32);
        assert_eq!((thumbnail.width, thumbnail.height), (800, 20));
        let actual = image::load_from_memory(body).unwrap();
        assert_eq!((actual.width(), actual.height()), (800, 20));
        assert_eq!(thumbnail.size, body.len() as i64);
        assert!(thumbnail.image_id.starts_with("remote-"));
        assert_ne!(thumbnail.image_id, group.images[index].image_id);
        assert!(thumbnail.url.is_empty());
    }
    assert_eq!(
        group.images[2].blurhash,
        blurhash(16, 8, &[255, 0, 0].repeat(16 * 8))
    );
}

#[cfg(feature = "storage-sqlite")]
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn offline_album_reuses_compressed_bytes_after_sqlite_reopen() {
    use flare_im_core_engine_storage_sqlite::sqlite;
    let ledger = Arc::new(Mutex::new(Ledger::default()));
    let ap = AccessPoint::start("development", ledger.clone(), ServerOptions::default()).await;
    let uploads = Arc::new(Mutex::new(Uploads::default()));
    let mut endpoints = development_endpoints(ap.ws_url());
    endpoints.media_base_url = Some(media_endpoint(uploads.clone()).await);
    let root = data_root("link-media", "album-reopen");
    tokio::fs::create_dir_all(&root).await.unwrap();
    let client = offline_client(&root, endpoints.clone(), sqlite()).await;
    let bytes = pictures();
    let message = draft(&client, &root, &bytes, false).await;
    let messages = client.message().unwrap();
    let id = messages.send(message).await.unwrap().client_msg_id;
    let queued = messages
        .get_by_key(message_key(&id))
        .await
        .unwrap()
        .value
        .unwrap();
    assert!(queued.local_state.uploading);
    assert_eq!(uploads.lock().unwrap().attempts_offline, 0);
    let prepared: Vec<_> = queued
        .local_state
        .pending_uploads
        .iter()
        .filter_map(|source| {
            use base64::Engine as _;
            let MediaSource::Blob(url) = source else {
                return None;
            };
            Some(
                base64::engine::general_purpose::STANDARD
                    .decode(url.split_once(',').unwrap().1)
                    .unwrap(),
            )
        })
        .collect();
    assert_eq!(prepared.len(), 4);
    drop(messages);
    drop(client);
    for name in ["picked.jpg", "picked.png"] {
        tokio::fs::remove_file(root.join(name)).await.unwrap();
    }
    let client = reopen(&root, endpoints, sqlite).await;
    uploads.lock().unwrap().online = true;
    go_online(&client).await;
    check_media(&client.message().unwrap(), &id, 1).await;
    assert_eq!(ledger.lock().unwrap().first_arrivals, [id]);
    let bodies = std::mem::take(&mut uploads.lock().unwrap().bodies);
    assert_eq!(bodies.len(), 5);
    assert_eq!(bodies[0], prepared[1]);
    assert_eq!(bodies[1], prepared[3]);
    assert_eq!(bodies[2], bytes[2]);
    assert_eq!(bodies[3], prepared[0]);
    assert_eq!(bodies[4], prepared[2]);
    client.logout().await.unwrap();
    tokio::fs::remove_dir_all(root).await.unwrap();
}
