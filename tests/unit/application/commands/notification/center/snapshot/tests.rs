use super::*;

fn content(conversations: usize, names: usize) -> SnapshotContent {
    SnapshotContent {
        uid: "u-1".into(),
        tenant: "t-1".into(),
        locale: "zh-CN".into(),
        preview: "full",
        strings: SnapshotStrings::of(Lang::Zh),
        conversations: (0..conversations)
            .map(|index| {
                (
                    format!("c-{index:04}"),
                    SnapshotConversation {
                        t: format!("会话 {index}"),
                        m: index % 2 == 0,
                        o: false,
                        g: true,
                    },
                )
            })
            .collect(),
        names: (0..names)
            .map(|index| (format!("u-{index:05}"), format!("联系人 {index}")))
            .collect(),
    }
}

/// 形状与 iface 一致：版本、身份、语言、预览、五句固定文案、会话、名字、时间。
#[test]
fn the_snapshot_has_the_agreed_shape() {
    let bytes = content(1, 1).render(SNAPSHOT_MAX_BYTES, 1_731_400_000_000);
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["v"], 1);
    assert_eq!(value["uid"], "u-1");
    assert_eq!(value["tenant"], "t-1");
    assert_eq!(value["locale"], "zh-CN");
    assert_eq!(value["preview"], "full");
    assert_eq!(value["at"], 1_731_400_000_000_i64);
    assert_eq!(value["strings"]["genericTitle"], "新消息");
    assert_eq!(value["strings"]["genericBody"], "你收到一条新消息");
    assert_eq!(value["strings"]["sentMessage"], "发来一条消息");
    assert_eq!(value["strings"]["mentionMarker"], "[有人@你]");
    assert_eq!(value["strings"]["recalled"], "撤回了一条消息");
    assert_eq!(
        value["conversations"]["c-0000"],
        serde_json::json!({"t": "会话 0", "m": true, "o": false, "g": true})
    );
    assert_eq!(value["names"]["u-00000"], "联系人 0");
}

/// 超出预算先丢名字（从后往前），名字丢完了才丢最久没动的会话。
#[test]
fn the_budget_drops_names_first_then_the_oldest_conversations() {
    let snapshot = content(400, 20_000);
    let bytes = snapshot.render(SNAPSHOT_MAX_BYTES, 0);
    assert!(bytes.len() <= SNAPSHOT_MAX_BYTES);
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["conversations"].as_object().unwrap().len(), 400);
    let names = value["names"].as_object().unwrap();
    assert!(!names.is_empty() && names.len() < 20_000);
    assert!(names.contains_key("u-00000"), "最前面的名字留下");

    let snapshot = content(500, 0);
    let bytes = snapshot.render(4_096, 0);
    assert!(bytes.len() <= 4_096);
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let conversations = value["conversations"].as_object().unwrap();
    assert!(!conversations.is_empty() && conversations.len() < 500);
    assert!(conversations.contains_key("c-0000"), "最新的会话留下");
    assert!(!conversations.contains_key("c-0499"), "最久没动的先丢");
}

/// 摘要不含时间戳：内容不变就不重写。
#[test]
fn the_digest_ignores_the_timestamp() {
    assert_eq!(content(3, 3).digest(), content(3, 3).digest());
    assert_ne!(content(3, 3).digest(), content(3, 2).digest());
}

/// 预览设置写成 snake_case。
#[test]
fn preview_modes_use_snake_case() {
    assert_eq!(preview_name(NotificationPreview::Full), "full");
    assert_eq!(preview_name(NotificationPreview::SenderOnly), "sender_only");
    assert_eq!(preview_name(NotificationPreview::Hidden), "hidden");
}

/// 发送者：最后一条的发送者、单聊对方、成员；自己与空 ID 不算。
#[test]
fn senders_come_from_the_row_and_skip_the_user() {
    let conversation = Conversation {
        conversation_id: "c1".into(),
        conversation_type: ConversationType::Single,
        channel_id: "bob".into(),
        last_sender_id: Some("me".into()),
        ..Conversation::default()
    };
    assert_eq!(senders_of(&conversation, "me"), vec!["bob"]);
}

/// 没配语言时写 `zh`。
#[test]
fn the_locale_defaults_to_chinese() {
    assert_eq!(SnapshotSlot::new(None).locale, "zh");
    assert_eq!(SnapshotSlot::new(Some(" en-US ")).locale, "en-US");
}
