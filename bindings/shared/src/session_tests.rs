use flare_im_core_engine::client::IMClient;
use flare_im_core_engine::client::{LoginDbKind, SdkConfigOverlay};
use flare_im_core_engine::prelude::in_memory_im_provider;

#[tokio::test]
async fn all_search_dispatch_routes_preserve_query_filters() {
    use flare_im_core_engine::model::{IMMessage, MessageType};
    use flare_im_core_engine::prelude::in_memory_im_provider;
    use flare_im_core_engine::serde_json::{self, json};
    let client = IMClient::new();
    client
        .init(
            None,
            Some(SdkConfigOverlay {
                data_url: Some("file:///tmp/flare-search-contract-test".into()),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    let stores = in_memory_im_provider();
    let mut rows = Vec::new();
    for (id, kind, time, sender, recalled) in [
        ("text", MessageType::Text, 900, "u1", false),
        ("image", MessageType::Image, 800, "u1", false),
        ("file", MessageType::File, 700, "u1", false),
        ("other-sender", MessageType::File, 600, "u2", false),
        ("recalled", MessageType::File, 650, "u1", true),
        ("too-old", MessageType::File, 100, "u1", false),
    ] {
        let mut m = IMMessage::new(Default::default());
        m.server_id = id.into();
        m.client_msg_id = format!("client-{id}");
        m.conversation_id = "c1".into();
        m.sender_id = sender.into();
        m.created_at = time;
        m.conversation_seq = time;
        m.message_type = kind as i32;
        m.is_recalled = recalled;
        m.content = Some(
            serde_json::from_value(if kind == MessageType::File {
                json!({"contentType":"file", "fileId":id,"fileName":"report-11.pdf",
                "mimeType":"application/pdf","fileSize":10,"url":"","description":""})
            } else {
                json!({"contentType":"text","text":"111","mentions":[]})
            })
            .unwrap(),
        );
        rows.push(m);
    }
    stores.messages.save_batch(&rows).await.unwrap();
    client
        .prepare("u1", LoginDbKind::provided(stores))
        .await
        .unwrap();
    let api = client.message().unwrap();
    let query = json!({"conversationId":"c1","keyword":"11","kinds":["file"],
        "senderId":"u1","fromTime":500,"toTime":750,"includeRecalled":false,"limit":1});
    for operation in ["search", "search_in_conversation", "search_by_query"] {
        let response = crate::generated::dispatch::message::dispatch_message_json(
            &api,
            operation,
            &query.to_string(),
        )
        .await
        .unwrap();
        let response = crate::binding_response_to_value(response);
        assert_eq!(
            response["messages"].as_array().unwrap().len(),
            1,
            "{operation}"
        );
        assert_eq!(response["messages"][0]["serverId"], "file", "{operation}");
    }
    client.logout().await.unwrap();
}

#[tokio::test]
async fn retired_account_handle_cannot_read_the_replacement_account() {
    let client = IMClient::new();
    let root = std::env::temp_dir().join(format!("flare-binding-session-{}", std::process::id()));
    client
        .init(
            None,
            Some(SdkConfigOverlay {
                data_url: Some(format!("file://{}", root.display())),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    client
        .prepare("alice", LoginDbKind::provided(in_memory_im_provider()))
        .await
        .unwrap();
    let alice = client.connected_apis().await.unwrap();
    client
        .prepare("bob", LoginDbKind::provided(in_memory_im_provider()))
        .await
        .unwrap();
    let bob = client.connected_apis().await.unwrap();
    assert_ne!(alice.session_generation(), bob.session_generation());
    assert!(alice.message_api.search("hello", 10).await.is_err());
    let bob = bob.message_api;
    assert!(bob.search("hello", 10).await.unwrap().is_empty());
    client.logout().await.unwrap();
    assert!(client.connected_apis().await.is_err());
    assert!(bob.search("hello", 10).await.is_err());
}
