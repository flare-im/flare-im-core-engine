use super::*;
use crate::domain::conversation::model::ConversationType;

#[test]
fn new_conversations_store_no_id_as_their_name() {
    let service = ConversationIdentityService;
    let (single, _) = service.merge_or_create(
        None,
        "1A_cid".to_string(),
        "me",
        "peer",
        &ConversationType::Single,
    );
    assert_eq!(single.channel_id, "peer");
    assert_eq!(single.display_name, "");

    let local = service.build_local_conversation(
        "2A_cid",
        None,
        ConversationType::Group,
        "group",
        "g1".to_string(),
    );
    assert_eq!(local.display_name, "");
    let id_named = service.build_local_conversation(
        "2A_cid",
        Some("g1"),
        ConversationType::Group,
        "group",
        "g1".to_string(),
    );
    assert_eq!(id_named.display_name, "");
    let named = service.build_local_conversation(
        "2A_cid",
        Some(" Ride "),
        ConversationType::Group,
        "group",
        "g1".to_string(),
    );
    assert_eq!(named.display_name, "Ride");
}

#[test]
fn repair_single_chat_channel_overwrites_wrong_peer_with_hint() {
    let mut conversation = Conversation::from_conversation_id("1Atest".into());
    conversation.conversation_type = ConversationType::Single;
    conversation.channel_id = "123456".into();

    let changed = ConversationIdentityService::repair_single_chat_channel(
        &mut conversation,
        "me",
        Some("317501061667487232"),
    );
    assert!(changed);
    assert_eq!(conversation.channel_id, "317501061667487232");
}

#[test]
fn resolve_conversation_id_rejects_blank_single_source() {
    let service = ConversationIdentityService;

    let err = service
        .resolve_conversation_id("u1", "   ", &ConversationType::Single)
        .expect_err("blank source must be rejected");

    assert_eq!(err.code(), Some(ErrorCode::InvalidParameter));
}

#[test]
fn resolve_conversation_id_returns_canonical_non_empty_id() {
    let service = ConversationIdentityService;

    let conversation_id = service
        .resolve_conversation_id(" u1 ", " u2 ", &ConversationType::Single)
        .expect("valid users should resolve");

    assert!(!conversation_id.trim().is_empty());
    assert!(conversation_id::validate_conversation_id(&conversation_id).is_ok());
}

/// 群会话绝不能被"规范化"成单聊——哪怕 conversation_type 字段说它是单聊。
///
/// conversation_type 是每条消息/摘要各带一份的冗余副本，下发链路上任何一环
/// 填错或缺省（服务端按默认值补成 Single）都会让它说谎。而会话 ID 的
/// 类型前缀（2A…=群）是会话身份本身，不会因为某条消息而改变。
///
/// 实测后果：一条 conversation_type 缺省的群消息，让客户端把整个群会话
/// 合并进了某个单聊会话（moved=1），群会话连同消息一起从列表里消失。
#[test]
fn never_canonicalizes_group_conversation_even_if_type_says_single() {
    let group_id = "2AQHH78DMQDHFY4N74".to_string();
    let mut conversation = Conversation::from_conversation_id(group_id.clone());
    // 故意把类型标错成单聊——模拟下发链路把它填错的情形
    conversation.conversation_type = ConversationType::Single;
    conversation.channel_id = "peer-1".to_string();

    assert!(
        ConversationIdentityService::canonicalize_single_chat_conversation(
            &mut conversation,
            "me-1",
        )
        .is_none(),
        "群会话被当成单聊改写了 ID，会导致整个会话被合并掉"
    );
    assert_eq!(
        conversation.conversation_id, group_id,
        "群会话的 ID 不该被改动"
    );
}

#[test]
fn canonicalizes_single_chat_conversation_id_from_channel() {
    let mut conversation = Conversation::from_conversation_id("peer-1".to_string());
    conversation.conversation_type = ConversationType::Single;
    conversation.channel_id = "peer-1".to_string();

    let rewrite = ConversationIdentityService::canonicalize_single_chat_conversation(
        &mut conversation,
        "me-1",
    )
    .expect("wrong single chat id should rewrite");

    let expected = conversation_id::generate_single_chat_conversation_id("me-1", "peer-1");
    assert_eq!(conversation.conversation_id, expected);
    assert_eq!(conversation.channel_id, "peer-1");
    assert_eq!(rewrite.from, "peer-1");
    assert_eq!(rewrite.to, expected);
}

#[test]
fn sync_notification_keeps_its_internal_route_and_wire_recipient() {
    use flare_im_core_protocol_grpc_types::common::message_content::Content;
    use flare_im_core_protocol_grpc_types::common::{Message, MessageContent, NotificationContent};

    for route in ["inbox:me-1", "inbox:other-user", "inbox:", " inbox:me-1 "] {
        let mut message = IMMessage::try_from(Message {
            server_id: "notification-1".into(),
            conversation_id: route.into(),
            conversation_type: ConversationType::Single.to_proto_int(),
            sender_id: "operator-9".into(),
            channel_id: "operator-9".into(),
            content: Some(MessageContent {
                content: Some(Content::Notification(NotificationContent {
                    notification_type: "integration.state_changed".into(),
                    target_user_ids: vec!["me-1".into()],
                    ..Default::default()
                })),
            }),
            ..Default::default()
        })
        .unwrap();
        let wire_content = message.encoded_content.clone();

        assert!(
            ConversationIdentityService::canonicalize_single_chat_message(&mut message, "me-1",)
                .is_none(),
            "reserved route must not produce a local chat merge: {route}"
        );
        assert_eq!(message.conversation_id, route);
        assert_eq!(message.channel_id, "operator-9");
        assert_eq!(message.server_id, "notification-1");
        assert_eq!(message.encoded_content, wire_content);
        let Some(crate::domain::Elem::Notification(notification)) = message.content else {
            panic!("the notification carrier must survive identity repair");
        };
        assert_eq!(notification.target_user_ids, ["me-1"]);
        assert!(notification.title.is_empty() && notification.body.is_empty());
        assert!(!notification.persistent && !notification.show_in_list);
        assert!(!notification.show_badge && !notification.play_sound);
        assert!(!notification.notify_all && notification.target_role_id.is_empty());
    }
}

#[test]
fn sync_conversation_never_repairs_a_peer_or_requests_a_merge() {
    for route in ["inbox:me-1", "inbox:other-user", "inbox:", " inbox:me-1 "] {
        let mut conversation = Conversation::from_conversation_id(route.into());
        conversation.conversation_type = ConversationType::Single;
        conversation.channel_id = "original-route-channel".into();
        conversation.last_sender_id = Some("operator-9".into());

        assert!(
            ConversationIdentityService::canonicalize_single_chat_conversation(
                &mut conversation,
                "me-1",
            )
            .is_none()
        );
        assert!(!ConversationIdentityService::repair_single_chat_channel(
            &mut conversation,
            "me-1",
            Some("operator-9"),
        ));
        assert_eq!(conversation.conversation_id, route);
        assert_eq!(conversation.channel_id, "original-route-channel");
    }
}

#[test]
fn single_chat_route_placeholders_do_not_rewrite_the_conversation() {
    let current_user_id = "user-1";
    let peer = "user-2";
    let cid = conversation_id::generate_single_chat_conversation_id(current_user_id, peer);
    let mut conversation = Conversation::from_conversation_id(cid.clone());
    conversation.conversation_type = ConversationType::Single;
    assert!(conversation.normalize_channel_id_for_wire());
    conversation.last_sender_id = Some(current_user_id.into());
    assert!(
        ConversationIdentityService::canonicalize_single_chat_conversation(
            &mut conversation,
            current_user_id,
        )
        .is_none()
    );
    assert_eq!(conversation.conversation_id, cid);

    let mut message = IMMessage::try_from(flare_im_core_protocol_grpc_types::common::Message {
        conversation_id: cid.clone(),
        conversation_type: ConversationType::Single.to_proto_int(),
        sender_id: current_user_id.into(),
        channel_id: cid.clone(),
        ..Default::default()
    })
    .unwrap();
    assert!(
        ConversationIdentityService::canonicalize_single_chat_message(
            &mut message,
            current_user_id,
        )
        .is_none()
    );
    assert_eq!(message.conversation_id, cid);

    conversation.last_sender_id = Some(peer.into());
    assert!(ConversationIdentityService::repair_single_chat_channel(
        &mut conversation,
        current_user_id,
        None,
    ));
    assert_eq!(conversation.channel_id, peer);
}

#[test]
fn ordinary_single_message_still_canonicalizes_and_nearby_prefix_is_not_reserved() {
    for old_id in ["server-single-id", "sync-me-1", "synch:me-1"] {
        let mut message = IMMessage::try_from(flare_im_core_protocol_grpc_types::common::Message {
            conversation_id: old_id.into(),
            conversation_type: ConversationType::Single.to_proto_int(),
            sender_id: "peer-9".into(),
            channel_id: "peer-9".into(),
            ..Default::default()
        })
        .unwrap();
        let rewrite =
            ConversationIdentityService::canonicalize_single_chat_message(&mut message, "me-1")
                .expect("ordinary single-chat IDs must retain identity repair");
        let expected = conversation_id::generate_single_chat_conversation_id("me-1", "peer-9");
        assert_eq!(rewrite.from, old_id);
        assert_eq!(rewrite.to, expected);
        assert_eq!(message.conversation_id, expected);
    }
}

#[test]
fn ordinary_group_and_system_messages_keep_existing_identity_semantics() {
    let group_id = conversation_id::generate_group_conversation_id("group-1");
    let system_id = conversation_id::generate_system_conversation_id("system-1", None);
    for (id, message_type) in [
        (group_id, ConversationType::Single),
        (system_id, ConversationType::System),
    ] {
        let mut message = IMMessage::try_from(flare_im_core_protocol_grpc_types::common::Message {
            conversation_id: id.clone(),
            conversation_type: message_type.to_proto_int(),
            sender_id: "peer-9".into(),
            channel_id: "original-route-channel".into(),
            ..Default::default()
        })
        .unwrap();
        assert!(
            ConversationIdentityService::canonicalize_single_chat_message(&mut message, "me-1",)
                .is_none()
        );
        assert_eq!(message.conversation_id, id);
        assert_eq!(message.channel_id, "original-route-channel");
    }
}

#[test]
fn canonicalizes_single_chat_conversation_id_from_members_when_local_user_is_last_sender() {
    use crate::domain::conversation::model::ConversationParticipant;

    // Server summary with no channel_id whose last message the local user
    // sent: peer is recoverable only from the membership preview. Without the
    // member fallback this keeps the server id and survives as a duplicate
    // "no message" row in the conversation list.
    let mut conversation = Conversation::from_conversation_id("srv-conv-1".to_string());
    conversation.conversation_type = ConversationType::Single;
    conversation.channel_id = String::new();
    conversation.last_sender_id = Some("me-1".to_string());
    conversation.member_preview = vec![
        ConversationParticipant {
            user_id: "me-1".to_string(),
            ..Default::default()
        },
        ConversationParticipant {
            user_id: "peer-9".to_string(),
            ..Default::default()
        },
    ];

    let rewrite = ConversationIdentityService::canonicalize_single_chat_conversation(
        &mut conversation,
        "me-1",
    )
    .expect("member-derived peer should rewrite server id to canonical");

    let expected = conversation_id::generate_single_chat_conversation_id("me-1", "peer-9");
    assert_eq!(conversation.conversation_id, expected);
    assert_eq!(conversation.channel_id, "peer-9");
    assert_eq!(rewrite.from, "srv-conv-1");
    assert_eq!(rewrite.to, expected);
}
