use super::*;
use flare_im_core_engine::content::message_elem::Elem;
use flare_im_core_engine::content::{ContentBuilder, MessageBuilder};
use flare_im_core_engine::prelude::MediaSource;

fn outgoing_host() -> Arc<StorageHost> {
    let storage = Arc::new(StorageHost::default());
    let host = install_regression_host(&storage);
    let commit = js_sys::eval(
        r#"(({message, entry}) => {
            eventStorage.messages.push(message);
            eventStorage.pendingSends.push(entry);
            return Promise.resolve();
        })"#,
    )
    .unwrap();
    js_sys::Reflect::set(&host, &"commitOutgoing".into(), &commit).unwrap();
    storage.set(&host).unwrap();
    storage
}

fn upload(locator: &str, content: ContentBuilder, original: bool) -> IMMessage {
    let draft = MessageBuilder::new("c", "u")
        .single_chat()
        .channel("peer")
        .content(content.build())
        .build()
        .unwrap();
    let mut message = IMMessage::try_from(draft).unwrap();
    message.local_state.is_local = true;
    message.local_state.sending = true;
    message.local_state.uploading = true;
    message.local_state.pending_uploads = vec![MediaSource::Blob(locator.into())];
    message.local_state.send_original = original;
    message
}

#[wasm_bindgen_test]
async fn reopening_restores_image_voice_and_album_uploads_in_send_order() {
    let storage = outgoing_host();
    let picture = "data:image/png;base64,iVBORw0KGgo=";
    let voice = "data:audio/ogg;base64,T2dnUw==";
    let jpeg = "data:image/jpeg;name=image.jpg;size=4;base64,/9j/2Q==";
    let mut album = upload(
        jpeg,
        ContentBuilder::image_group(vec![Default::default()]),
        false,
    );
    let Some(Elem::ImageGroup(group)) = album.content.as_mut() else {
        panic!()
    };
    group.images[0].url = jpeg.into();
    group.images[0].width = 320;
    group.images[0].height = 240;
    group.images[0].blurhash = "L0TSUA".into();
    album.encoded_content.clear();
    album.materialize_encoded_content_from_elem();
    let provider = build_web_store_provider(storage.clone(), "core", "a", "u")
        .await
        .unwrap();
    for (at, mut message) in [
        (1, upload(picture, ContentBuilder::image(picture), true)),
        (2, upload(voice, ContentBuilder::audio(voice), false)),
        (3, album),
    ] {
        let entry = PendingSendVo {
            client_msg_id: message.client_msg_id.clone(),
            conversation_id: message.conversation_id.clone(),
            message: message.clone(),
            enqueued_at_ms: at,
        };
        message.server_id = message.client_msg_id.clone();
        provider
            .outgoing
            .as_ref()
            .unwrap()
            .enqueue_send(&message, &entry)
            .await
            .unwrap();
    }
    drop(provider);
    let reopened = build_web_store_provider(storage, "core", "a", "u")
        .await
        .unwrap();
    let entries = reopened.pending_send_reader.unwrap().list().await.unwrap();
    assert_eq!(entries.len(), 3);
    for (entry, locator) in entries.iter().zip([picture, voice, jpeg]) {
        let stored = reopened
            .messages
            .get(&entry.client_msg_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored.client_msg_id, entry.message.client_msg_id);
        for message in [&stored, &entry.message] {
            let state = &message.local_state;
            assert!(state.uploading && state.sending && !state.failed);
            assert_eq!(state.pending_uploads, [MediaSource::Blob(locator.into())]);
            assert_eq!(state.send_original, locator == picture);
            match message.content.as_ref().unwrap() {
                Elem::Image(image) => assert_eq!(image.source.as_ref().unwrap().image_id, picture),
                Elem::Audio(audio) => assert_eq!(audio.audio_id, voice),
                Elem::ImageGroup(group) => {
                    let item = &group.images[0];
                    assert_eq!(item.url, jpeg);
                    assert_eq!((item.width, item.height), (320, 240));
                    assert_eq!(item.blurhash, "L0TSUA");
                }
                _ => panic!("upload lost its media content"),
            }
        }
    }
}
