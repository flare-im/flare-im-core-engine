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
async fn reopening_restores_image_and_voice_uploads_in_send_order() {
    let storage = outgoing_host();
    let picture = "data:image/png;base64,iVBORw0KGgo=";
    let voice = "data:audio/ogg;base64,T2dnUw==";
    let provider = build_web_store_provider(storage.clone(), "core", "a", "u")
        .await
        .unwrap();
    for (at, mut message) in [
        (1, upload(picture, ContentBuilder::image(picture), true)),
        (2, upload(voice, ContentBuilder::audio(voice), false)),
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
    assert_eq!(entries.len(), 2);
    for (entry, locator) in entries.iter().zip([picture, voice]) {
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
                _ => panic!("upload lost its media content"),
            }
        }
    }
}
