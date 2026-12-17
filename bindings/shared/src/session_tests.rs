use flare_im_core_engine::client::IMClient;
use flare_im_core_engine::client::{LoginDbKind, SdkConfigOverlay};
use flare_im_core_engine::serde_json::{Value, json};
use flare_im_core_engine::storage::in_memory_im_provider;

use crate::invoke::{InvokeSession, invoke_api_id_json};

struct Session(IMClient);
impl InvokeSession for Session {
    fn client(&self) -> IMClient {
        self.0.clone()
    }
}

async fn media_session(root: &std::path::Path) -> Session {
    use flare_im_core_engine::model::Conversation;
    use flare_im_core_engine::spi::ConversationType;
    let session = Session(IMClient::new());
    session
        .0
        .init(
            None,
            Some(SdkConfigOverlay {
                data_url: Some(root.display().to_string()),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    let stores = in_memory_im_provider();
    stores
        .conversations
        .save_one(&Conversation {
            conversation_id: "media".into(),
            conversation_type: ConversationType::Group,
            channel_id: "channel".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    session
        .0
        .prepare("sender", LoginDbKind::provided(stores))
        .await
        .unwrap();
    session
}

#[tokio::test]
async fn media_captions_round_trip_through_message_build_send_and_read() {
    let root = std::env::temp_dir().join(format!("flare-caption-{}", std::process::id()));
    let session = media_session(&root).await;
    let invoke = |op, params: Value| {
        let session = &session;
        async move {
            crate::binding_response_to_value(
                invoke_api_id_json(session, op, &params.to_string())
                    .await
                    .unwrap(),
            )
        }
    };
    let source = json!({"kind":"uploaded","value":"existing-media"});
    for op in [
        "message_builder.create_image",
        "message_builder.create_video",
    ] {
        for (payload, expected) in [
            (
                Some(json!({"description":"  夏天\n  湖边 \t"})),
                "夏天\n  湖边",
            ),
            (Some(json!({"description":" \n\t"})), ""),
            (Some(json!({"description":null})), ""),
            (Some(json!({"title":"album only"})), ""),
            (Some(Value::Null), ""),
            (None, ""),
        ] {
            let mut request = json!({"conversationId":"media","source":source});
            if let Some(value) = payload {
                request["payload"] = value;
            }
            let draft = invoke(op, request).await;
            assert_eq!(draft["content"]["description"], expected, "{op}");
            let id = draft["clientMsgId"].clone();
            let receipt = invoke("message.send", draft).await;
            assert_eq!(receipt["clientMsgId"], id);
            let read = invoke("message.get", json!({"messageId":id})).await;
            assert_eq!(read["message"]["content"]["description"], expected, "{op}");
        }
        for invalid in [json!({"description":123}), json!("bad payload")] {
            let request = json!({"conversationId":"media","source":source,"payload":invalid});
            let error = invoke_api_id_json(&session, op, &request.to_string())
                .await
                .expect_err("malformed caption request");
            assert_eq!(
                error.code(),
                Some(flare_im_core_engine::ErrorCode::InvalidParameter)
            );
        }
    }
    let album = invoke(
        "message_builder.create_image_group",
        json!({
            "conversationId":"media","payload":{"images":[{"source":source}], "title":"  album  "}
        }),
    )
    .await;
    assert_eq!(album["content"]["description"], "album");
    assert_eq!(album["localState"]["sendOriginal"], false);
    let op = "message_builder.create_image_group";
    let mut request = json!({
        "conversationId":"media", "sendOriginal":true,
        "payload":{"images":[{"source":{"kind":"path","value":"/picked.png"}}]}
    });
    let original = invoke(op, request.clone()).await;
    assert_eq!(original["localState"]["sendOriginal"], true);
    request["sendOriginal"] = json!("true");
    let error = invoke_api_id_json(&session, op, &request.to_string())
        .await
        .expect_err("invalid album option");
    assert_eq!(
        error.code(),
        Some(flare_im_core_engine::ErrorCode::InvalidParameter)
    );
    session.0.logout().await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn clearing_local_history_keeps_the_conversation_pending_and_other_history() {
    use flare_im_core_engine::model::{Conversation, ConversationParticipant, IMMessage};
    use flare_im_core_engine::serde_json::json;
    use flare_im_core_engine::spi::ConversationType;
    use flare_im_core_engine::storage::local_cleared_through_seq;

    let session = Session(IMClient::new());
    let root = std::env::temp_dir().join(format!("flare-binding-clear-{}", std::process::id()));
    session
        .0
        .init(
            None,
            Some(SdkConfigOverlay {
                data_url: Some(root.display().to_string()),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    let stores = in_memory_im_provider();
    for (conversation_id, server_id) in [("selected", "old"), ("other", "untouched")] {
        stores
            .conversations
            .save_batch(&[Conversation {
                conversation_id: conversation_id.into(),
                conversation_type: ConversationType::Group,
                unread_count: 1,
                max_seq: 7,
                last_message_id: Some(server_id.into()),
                last_message_preview: Some("history".into()),
                participants: vec![ConversationParticipant {
                    user_id: format!("peer-{server_id}"),
                    nickname: "Local participant".into(),
                    muted: true,
                    ..Default::default()
                }],
                ..Default::default()
            }])
            .await
            .unwrap();
        let message = IMMessage {
            conversation_id: conversation_id.into(),
            client_msg_id: format!("client-{server_id}"),
            server_id: server_id.into(),
            sender_id: "peer".into(),
            conversation_seq: 7,
            ..Default::default()
        };
        stores.messages.save_batch(&[message]).await.unwrap();
    }
    let conversations = stores.conversations.clone();
    session
        .0
        .prepare("local-user", LoginDbKind::provided(stores))
        .await
        .unwrap();
    let invoke = |op, value: flare_im_core_engine::serde_json::Value| {
        let session = &session;
        async move {
            let reply = invoke_api_id_json(session, op, &value.to_string())
                .await
                .unwrap();
            crate::binding_response_to_value(reply)
        }
    };
    let member = |conversation_id| {
        invoke(
            "conversation.member",
            json!({"conversationId":conversation_id, "user":{"userId":"peer-old"}}),
        )
    };
    let participant = member("selected").await;
    assert_eq!(participant["member"]["userId"], "peer-old");
    assert_eq!(participant["member"]["name"]["text"], "Local participant");
    assert_eq!(participant["member"]["muted"], true);
    let unknown = json!({"localVersion":null,"lastSyncedAt":null,"firstSyncComplete":false});
    assert_eq!(participant["freshness"], unknown);
    assert_eq!(
        member("other").await,
        json!({"member": null, "freshness": unknown})
    );
    let absent_conversation = invoke("conversation.get", json!({"conversationId":"missing"})).await;
    assert_eq!(
        absent_conversation,
        json!({"conversation":null,"freshness":unknown})
    );
    let present_conversation =
        invoke("conversation.get", json!({"conversationId":"selected"})).await;
    assert_eq!(
        present_conversation["conversation"]["conversationId"],
        "selected"
    );
    assert_eq!(present_conversation["freshness"], unknown);

    let mut draft = invoke(
        "message.create_text",
        json!({"conversationId": "selected", "text": "pending"}),
    )
    .await;
    draft["clientMsgId"] = json!("pending-id");
    invoke("message.send", draft).await;
    let list = |id| {
        invoke(
            "message.list",
            json!({"conversationId": id, "beforeSeq": 0}),
        )
    };
    let before = list("selected").await;
    assert_eq!(before["messages"].as_array().unwrap().len(), 2);
    assert_eq!(before["freshness"]["firstSyncComplete"], false);
    let empty = list("unknown").await;
    assert_eq!(empty["messages"], json!([]));
    assert_eq!(empty["freshness"]["localVersion"], json!(null));
    assert_eq!(
        invoke("message.get", json!({"messageId":"missing"})).await,
        json!({"message":null,"freshness":unknown})
    );
    let present_message = invoke("message.get", json!({"messageId":"old"})).await;
    assert_eq!(present_message["message"]["serverId"], "old");
    assert_eq!(present_message["freshness"], unknown);
    assert!(
        before["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["serverId"] == "old")
    );

    assert!(
        invoke(
            "conversation.clear_local_chat_history",
            json!({"conversationId": "selected"})
        )
        .await
        .is_null()
    );
    let rows = list("selected").await;
    assert_eq!(rows["messages"].as_array().unwrap().len(), 1);
    assert_eq!(rows["messages"][0]["clientMsgId"], "pending-id");
    assert_eq!(list("other").await["messages"][0]["serverId"], "untouched");
    let cleared = conversations.get("selected").await.unwrap().unwrap();
    assert_eq!(cleared.unread_count, 0);
    assert!(cleared.last_message_id.is_none());
    assert_eq!(local_cleared_through_seq(&cleared.ext), 7);
    assert_eq!(
        conversations
            .get("other")
            .await
            .unwrap()
            .unwrap()
            .unread_count,
        1
    );
    let image = invoke(
        "message_builder.create_image",
        json!({"conversationId":"selected", "source":{"kind":"uploaded","value":"existing-image"}}),
    )
    .await;
    let receipt = invoke("message.send_no_oss", image.clone()).await;
    assert_eq!(receipt["clientMsgId"], image["clientMsgId"]);
    assert_eq!(receipt["conversationId"], "selected");
    let stored = invoke(
        "message.get_raw",
        json!({"messageId":receipt["clientMsgId"]}),
    )
    .await;
    assert_eq!(
        stored["message"]["content"]["source"]["imageId"],
        "existing-image"
    );
    assert_eq!(stored["message"]["localState"]["sending"], true);
    session.0.logout().await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn search_dispatch_preserves_filters_and_optional_conversation_scope() {
    use flare_im_core_engine::model::{IMMessage, MessageType};
    use flare_im_core_engine::serde_json::{self, Value, json};
    use flare_im_core_engine::storage::in_memory_im_provider;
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
        ("foreign", MessageType::File, 725, "u1", false),
        ("other-sender", MessageType::File, 600, "u2", false),
        ("recalled", MessageType::File, 650, "u1", true),
        ("too-old", MessageType::File, 100, "u1", false),
    ] {
        let m = IMMessage {
            server_id: id.into(),
            client_msg_id: format!("client-{id}"),
            conversation_id: if id == "foreign" { "c2" } else { "c1" }.into(),
            sender_id: sender.into(),
            created_at: time,
            conversation_seq: time,
            message_type: kind,
            is_recalled: recalled,
            content: Some(
                serde_json::from_value(if kind == MessageType::File {
                    json!({"contentType":"file", "fileId":id,"fileName":"report-11.pdf",
                "mimeType":"application/pdf","fileSize":10,"url":"","description":""})
                } else {
                    json!({"contentType":"text","text":"111","mentions":[]})
                })
                .unwrap(),
            ),
            ..Default::default()
        };
        rows.push(m);
    }
    stores.messages.save_batch(&rows).await.unwrap();
    client
        .prepare("u1", LoginDbKind::provided(stores))
        .await
        .unwrap();
    let api = client.message().unwrap();
    let mut query = json!({"conversationId":"c1","keyword":"11","kinds":["file"],
        "senderId":"u1","fromTime":500,"toTime":750,"includeRecalled":false,"limit":10});
    let unknown = json!({"localVersion":null,"lastSyncedAt":null,"firstSyncComplete":false});
    for (scope, expected) in [
        (json!("c1"), &["file"][..]),
        (Value::Null, &["file", "foreign"][..]),
    ] {
        query["conversationId"] = scope;
        let response = crate::generated::dispatch::message::dispatch_message_json(
            &api,
            "search_by_query",
            &query.to_string(),
        )
        .await
        .unwrap();
        let response = crate::binding_response_to_value(response);
        let mut ids = response["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|message| message["serverId"].as_str().unwrap())
            .collect::<Vec<_>>();
        ids.sort_unstable();
        assert_eq!(ids, expected);
        assert_eq!(response["freshness"], unknown);
    }
    let empty = crate::generated::dispatch::message::dispatch_message_json(
        &api,
        "search_by_query",
        r#"{"keyword":"absent"}"#,
    )
    .await
    .unwrap();
    assert_eq!(
        crate::binding_response_to_value(empty),
        json!({"messages":[],"freshness":unknown})
    );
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
    assert!(
        alice
            .message_api
            .search_by_query(flare_im_core_engine::model::MessageSearchQuery::text(
                "hello", 10
            ))
            .await
            .is_err()
    );
    let bob = bob.message_api;
    assert!(
        bob.search_by_query(flare_im_core_engine::model::MessageSearchQuery::text(
            "hello", 10
        ))
        .await
        .unwrap()
        .value
        .is_empty()
    );
    client.logout().await.unwrap();
    assert!(client.connected_apis().await.is_err());
    assert!(
        bob.search_by_query(flare_im_core_engine::model::MessageSearchQuery::text(
            "hello", 10
        ))
        .await
        .is_err()
    );
}

/// `diagnostics.reach` runs before login (desktop host: only the requested permission row) and
/// refuses unknown fields and values outside a field's set as `InvalidParameter`.
#[tokio::test]
async fn reach_diagnosis_runs_before_login_and_refuses_unknown_input() {
    let session = Session(IMClient::new());
    let reply = crate::binding_response_to_value(
        invoke_api_id_json(
            &session,
            "diagnostics.reach",
            r#"{"notificationPermission":"denied"}"#,
        )
        .await
        .unwrap(),
    );
    assert_eq!(reply["status"], "fail");
    assert_eq!(
        reply["checks"],
        json!([{"id": "notifications", "status": "fail", "action": "openNotificationSettings"}])
    );
    assert!(
        reply["report"]
            .as_str()
            .unwrap()
            .contains("flare.reach-diagnosis/v1")
    );
    for body in [r#"{"userId":"u1"}"#, r#"{"standbyBucket":"exempted"}"#] {
        let error = invoke_api_id_json(&session, "diagnostics.reach", body)
            .await
            .expect_err(body);
        assert_eq!(
            error.code(),
            Some(flare_im_core_engine::ErrorCode::InvalidParameter),
            "{body}"
        );
    }
}

/// `notification.set_badge_contribution` reaches the session's badge: before login it fails with
/// `NotConnected`; a body with an unknown field or a missing count is `InvalidParameter`.
#[tokio::test]
async fn badge_contribution_route_needs_a_session_and_a_strict_body() {
    let session = Session(IMClient::new());
    let error = invoke_api_id_json(
        &session,
        "notification.set_badge_contribution",
        r#"{"key":"example.pending","count":2}"#,
    )
    .await
    .expect_err("no session yet");
    assert_eq!(
        error.code(),
        Some(flare_im_core_engine::ErrorCode::NotConnected)
    );

    session
        .0
        .prepare("u1", LoginDbKind::provided(in_memory_im_provider()))
        .await
        .unwrap();
    invoke_api_id_json(
        &session,
        "notification.set_badge_contribution",
        r#"{"key":"example.pending","count":2}"#,
    )
    .await
    .unwrap();
    for body in [
        r#"{"key":"example.pending"}"#,
        r#"{"key":"example.pending","count":1,"userId":"u1"}"#,
        r#"{"key":"","count":1}"#,
    ] {
        let error = invoke_api_id_json(&session, "notification.set_badge_contribution", body)
            .await
            .expect_err(body);
        assert_eq!(
            error.code(),
            Some(flare_im_core_engine::ErrorCode::InvalidParameter),
            "{body}"
        );
    }
}
