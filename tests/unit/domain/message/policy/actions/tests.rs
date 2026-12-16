use super::*;

fn message(sender: &str, message_type: MessageType, status: MessageStatus) -> IMMessage {
    IMMessage {
        server_id: "m1".to_string(),
        sender_id: sender.to_string(),
        message_type,
        status,
        is_recalled: status == MessageStatus::Recalled,
        ..Default::default()
    }
}

fn ctx() -> MessageActionContext {
    MessageActionContext {
        current_user_id: "me".to_string(),
        is_connected: true,
        ..Default::default()
    }
}

#[test]
fn retained_items_have_no_menu_or_forward_path() {
    use flare_im_core_protocol::common::{
        MessageRetentionLifecycle, MessageRetentionPolicy, MessageRetentionState, RetentionMode,
    };
    for kind in [MessageType::Text, MessageType::Image] {
        let mut item = message("me", kind, MessageStatus::Persisted);
        item.retention_policy = Some(MessageRetentionPolicy {
            mode: RetentionMode::AfterRead as i32,
            ..Default::default()
        });
        assert_eq!(
            message_action_availability(&item, &ctx()),
            MessageActionAvailability::default()
        );
        assert!(!message_forwardable(&item, true));
        item.retention_policy = None;
        item.retention_state = Some(MessageRetentionState {
            lifecycle: MessageRetentionLifecycle::Expired as i32,
            ..Default::default()
        });
        assert_eq!(
            message_action_availability(&item, &ctx()),
            MessageActionAvailability::default()
        );
        assert!(!message_forwardable(&item, true));
    }
}

#[test]
fn pin_and_unpin_are_never_offered_together() {
    // Android 的静态菜单同时常显 Pin 与 Unpin —— 其中一个必然是错的。
    let m = message("me", MessageType::Text, MessageStatus::Persisted);
    let unpinned = message_action_availability(&m, &ctx());
    assert!(unpinned.can_pin && !unpinned.can_unpin);

    let pinned_ctx = MessageActionContext {
        is_pinned: true,
        ..ctx()
    };
    let pinned = message_action_availability(&m, &pinned_ctx);
    assert!(!pinned.can_pin && pinned.can_unpin);
}

#[test]
fn only_own_messages_can_be_recalled_or_edited() {
    let mine = message_action_availability(
        &message("me", MessageType::Text, MessageStatus::Persisted),
        &ctx(),
    );
    assert!(mine.can_recall && mine.can_edit);

    let theirs = message_action_availability(
        &message("other", MessageType::Text, MessageStatus::Persisted),
        &ctx(),
    );
    assert!(
        !theirs.can_recall && !theirs.can_edit,
        "别人的消息不能撤回/编辑——点了必然失败"
    );
}

#[test]
fn only_text_like_messages_are_editable() {
    for t in [MessageType::Text, MessageType::RichText] {
        assert!(
            message_action_availability(&message("me", t, MessageStatus::Persisted), &ctx())
                .can_edit
        );
    }
    for t in [
        MessageType::Image,
        MessageType::Video,
        MessageType::Audio,
        MessageType::File,
        MessageType::ImageGroup,
    ] {
        assert!(
            !message_action_availability(&message("me", t, MessageStatus::Persisted), &ctx())
                .can_edit,
            "类型 {t:?} 不该显示编辑"
        );
    }
}

#[test]
fn recalled_and_deleted_messages_are_terminal() {
    for status in [MessageStatus::Recalled, MessageStatus::Deleted] {
        let a = message_action_availability(&message("me", MessageType::Text, status), &ctx());
        assert_eq!(
            a,
            MessageActionAvailability::default(),
            "status={status:?} 是终态，不该再有任何可用动作"
        );
    }
}

#[test]
fn media_can_be_saved_but_text_cannot() {
    assert!(
        message_action_availability(
            &message("me", MessageType::Image, MessageStatus::Persisted),
            &ctx()
        )
        .can_save
    );
    assert!(
        !message_action_availability(
            &message("me", MessageType::Text, MessageStatus::Persisted),
            &ctx()
        )
        .can_save
    );
}

#[test]
fn resend_requires_an_own_failed_message() {
    let failed = message("me", MessageType::Text, MessageStatus::Failed);
    assert!(message_action_availability(&failed, &ctx()).can_resend);
    assert!(
        !message_action_availability(
            &message("other", MessageType::Text, MessageStatus::Failed),
            &ctx()
        )
        .can_resend,
        "别人的失败消息轮不到我重发"
    );
}

/// 普通消息断线时也能重发：回发件箱，联网后发出。
#[test]
fn a_queueable_failed_message_can_be_resent_offline() {
    let offline = MessageActionContext {
        is_connected: false,
        ..ctx()
    };
    for kind in [
        MessageType::Text,
        MessageType::Image,
        MessageType::Video,
        MessageType::Audio,
        MessageType::File,
        MessageType::Location,
        MessageType::Card,
        MessageType::Sticker,
    ] {
        let failed = message("me", kind, MessageStatus::Failed);
        assert!(message_queueable(&failed), "{kind:?}");
        assert!(
            message_action_availability(&failed, &offline).can_resend,
            "{kind:?}"
        );
    }
}

/// 要服务端即时答复的消息（业务自定义、应用卡片、插件消息、系统类）断线时不重发，连着时照常。
#[test]
fn a_failed_message_that_cannot_queue_is_resent_only_online() {
    let offline = MessageActionContext {
        is_connected: false,
        ..ctx()
    };
    let mut plugin = message("me", MessageType::Text, MessageStatus::Failed);
    plugin.content = Some(crate::domain::Elem::Custom(
        crate::domain::content::model::message_elem::CustomElem {
            r#type: "flare.plugin.message.v1".into(),
            payload: serde_json::to_vec(&serde_json::json!({
                "pluginId": "plugin.example", "contributionId": "plugin.example.card",
                "schemaVersion": 1, "summary": "card", "payload": {}
            }))
            .unwrap(),
            description: String::new(),
            metadata: Default::default(),
        },
    ));
    let others = [
        MessageType::Custom,
        MessageType::AppCard,
        MessageType::System,
        MessageType::Notification,
        MessageType::Placeholder,
    ]
    .map(|kind| message("me", kind, MessageStatus::Failed));
    for failed in others.iter().chain([&plugin]) {
        assert!(!message_queueable(failed), "{:?}", failed.message_type);
        assert!(!message_action_availability(failed, &offline).can_resend);
        assert!(message_action_availability(failed, &ctx()).can_resend);
    }
}

#[test]
fn pending_message_blocks_actions_that_need_a_server_id() {
    let pending = MessageActionContext {
        is_pending: true,
        ..ctx()
    };
    let a = message_action_availability(
        &message("me", MessageType::Text, MessageStatus::Created),
        &pending,
    );
    assert!(!a.can_react && !a.can_pin && !a.can_forward && !a.can_edit);
    assert!(a.can_delete, "本地待发的消息仍应可以删掉");
}

#[test]
fn multi_select_mode_hides_single_message_actions() {
    let multi = MessageActionContext {
        multi_select_mode: true,
        ..ctx()
    };
    let a = message_action_availability(
        &message("me", MessageType::Text, MessageStatus::Persisted),
        &multi,
    );
    assert!(!a.can_reply && !a.can_edit && !a.can_recall);
    assert!(a.can_forward, "多选下转发仍然成立（批量转发）");
}

#[test]
fn plugin_cards_forward_only_when_their_contribution_allows_it() {
    let envelope = serde_json::json!({
        "pluginId": "example.poll", "contributionId": "example.poll.card",
        "schemaVersion": 1, "summary": "Poll", "payload": {"pollId": "poll-1"}
    });
    let mut card = message("other", MessageType::AppCard, MessageStatus::Persisted);
    card.content = Some(crate::domain::Elem::Custom(
        crate::domain::content::model::message_elem::CustomElem {
            r#type: "flare.plugin.message.v1".into(),
            payload: serde_json::to_vec(&envelope).unwrap(),
            description: String::new(),
            metadata: Default::default(),
        },
    ));
    let hidden = message_action_availability(&card, &ctx());
    assert!(
        !hidden.can_forward,
        "plugin cards stay in their conversation"
    );
    assert!(
        hidden.can_reply && hidden.can_react,
        "only forward is affected"
    );
    let allowed = MessageActionContext {
        plugin_forwardable: true,
        ..ctx()
    };
    assert!(message_action_availability(&card, &allowed).can_forward);
    assert!(
        message_action_availability(
            &message("other", MessageType::Text, MessageStatus::Persisted),
            &ctx()
        )
        .can_forward,
        "other messages are unaffected"
    );
}

/// The forward builder reads the rule the menu reads: dead content and plugin cards that do not
/// declare `forwardable` cannot be forwarded; pending is the menu's own fact.
#[test]
fn message_forwardable_is_the_rule_behind_can_forward() {
    let text = message("other", MessageType::Text, MessageStatus::Persisted);
    assert!(message_forwardable(&text, false));
    assert!(!message_forwardable(
        &message("other", MessageType::Text, MessageStatus::Recalled),
        false
    ));
    assert!(!message_forwardable(
        &message("other", MessageType::Text, MessageStatus::Deleted),
        true
    ));
    assert!(message_forwardable(
        &message("me", MessageType::Text, MessageStatus::Failed),
        false
    ));
    let mut card = message("other", MessageType::AppCard, MessageStatus::Persisted);
    card.content = Some(crate::domain::Elem::Custom(
        crate::domain::content::model::message_elem::CustomElem {
            r#type: "flare.plugin.message.v1".into(),
            payload: serde_json::to_vec(&serde_json::json!({
                "pluginId": "plugin.example", "contributionId": "plugin.example.card",
                "schemaVersion": 1, "summary": "恭喜发财", "payload": {"packetId": "p1"}
            }))
            .unwrap(),
            description: String::new(),
            metadata: Default::default(),
        },
    ));
    assert!(!message_forwardable(&card, false));
    assert!(message_forwardable(&card, true));
    let pending = MessageActionContext {
        is_pending: true,
        ..ctx()
    };
    assert!(!message_action_availability(&text, &pending).can_forward);
}

/// 把向量写到仓库，供各端一致性用例消费。
///
/// 判据是生成物与已提交内容一致：规则改了而没重新生成，这条就红，
/// 提醒你去看各端是否也要跟着改。
#[test]
fn action_availability_vectors_are_committed_and_current() {
    let generated =
        serde_json::to_string_pretty(&action_availability_vectors()).expect("序列化向量");
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../flare-im-core-sdk/sdk-spec/message-action-vectors.json");
    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    if existing.trim() != generated.trim() {
        std::fs::create_dir_all(path.parent().expect("父目录")).ok();
        std::fs::write(&path, format!("{generated}\n")).expect("写入向量");
        panic!(
            "跨端动作可用性向量已更新（{}）——请一并检查各端实现是否需要跟着改，然后重跑",
            path.display()
        );
    }
}

/// 导出跨端一致性向量：把这条规则在代表性输入下的结果写成 JSON，
/// 各端用例据此断言自己的实现与核心逐位一致。
///
/// 为什么不是"各端直接调核心"：kit 的组件是纯展示的（不碰 SDK），
/// 把异步核心调用塞进展示组件会破坏分层。所以这里退一步——
/// 允许多份实现，但用生成的向量把它们钉在一起，漂移即红。
fn action_availability_vectors() -> serde_json::Value {
    use serde_json::json;
    let mut cases = Vec::new();
    // 覆盖：自己/别人 × 文本/图片/富文本 × 正常/撤回/删除/失败 × pending/pinned/断线/多选
    for (label, sender, mtype, status, has_text, pending, pinned, connected, multi, failed) in [
        (
            "自己的文本",
            "me",
            MessageType::Text,
            MessageStatus::Unspecified,
            true,
            false,
            false,
            true,
            false,
            false,
        ),
        (
            "别人的文本",
            "other",
            MessageType::Text,
            MessageStatus::Unspecified,
            true,
            false,
            false,
            true,
            false,
            false,
        ),
        (
            "自己的图片(无正文)",
            "me",
            MessageType::Image,
            MessageStatus::Unspecified,
            false,
            false,
            false,
            true,
            false,
            false,
        ),
        (
            "自己的富文本",
            "me",
            MessageType::RichText,
            MessageStatus::Unspecified,
            true,
            false,
            false,
            true,
            false,
            false,
        ),
        (
            "已撤回",
            "me",
            MessageType::Text,
            MessageStatus::Recalled,
            true,
            false,
            false,
            true,
            false,
            false,
        ),
        (
            "已删除",
            "me",
            MessageType::Text,
            MessageStatus::Deleted,
            true,
            false,
            false,
            true,
            false,
            false,
        ),
        (
            "发送失败",
            "me",
            MessageType::Text,
            MessageStatus::Failed,
            true,
            false,
            false,
            true,
            false,
            true,
        ),
        (
            "发送失败且断线",
            "me",
            MessageType::Text,
            MessageStatus::Failed,
            true,
            false,
            false,
            false,
            false,
            true,
        ),
        (
            "业务自定义发送失败且断线",
            "me",
            MessageType::Custom,
            MessageStatus::Failed,
            false,
            false,
            false,
            false,
            false,
            true,
        ),
        (
            "发送中(pending)",
            "me",
            MessageType::Text,
            MessageStatus::Unspecified,
            true,
            true,
            false,
            true,
            false,
            false,
        ),
        (
            "已置顶",
            "me",
            MessageType::Text,
            MessageStatus::Unspecified,
            true,
            false,
            true,
            true,
            false,
            false,
        ),
        (
            "对方已读",
            "me",
            MessageType::Text,
            MessageStatus::Unspecified,
            true,
            false,
            false,
            true,
            false,
            false,
        ),
        (
            "别人发的",
            "other",
            MessageType::Text,
            MessageStatus::Unspecified,
            true,
            false,
            false,
            true,
            false,
            false,
        ),
        (
            "多选模式",
            "me",
            MessageType::Text,
            MessageStatus::Unspecified,
            true,
            false,
            false,
            true,
            true,
            false,
        ),
    ] {
        let mut m = message(sender, mtype, status);
        // 复制的判据是「有没有可复制的正文」，所以正文必须走真实内容而不是补个字段。
        // 已读维度：label 带「已读」的用例把 is_read 打开，用来钉双勾。
        m.is_read = label.contains("已读");
        m.content = if has_text {
            Some(crate::domain::Elem::Text(
                crate::domain::content::model::message_elem::TextElem {
                    text: "正文".to_string(),
                    mentions: Vec::new(),
                },
            ))
        } else {
            None
        };
        let ctx = MessageActionContext {
            current_user_id: "me".to_string(),
            is_connected: connected,
            is_pending: pending,
            is_pinned: pinned,
            is_failed: failed,
            multi_select_mode: multi,
            plugin_forwardable: false,
        };
        let a = message_action_availability(&m, &ctx);
        let delivery = message_delivery_state(&m, &ctx);
        cases.push(json!({
            "label": label,
            "input": {
                "isSelf": sender == "me", "isRead": m.is_read,
                "messageType": i32::from(mtype), "status": i32::from(status),
                "hasText": has_text, "isPending": pending, "isPinned": pinned,
                "isConnected": connected, "multiSelectMode": multi, "isFailed": failed,
            },
            "expected": {
                "canReply": a.can_reply, "canForward": a.can_forward, "canCopy": a.can_copy,
                "canEdit": a.can_edit, "canDelete": a.can_delete, "canRecall": a.can_recall,
                "canPin": a.can_pin, "canUnpin": a.can_unpin, "canReact": a.can_react,
                "canMultiSelect": a.can_multi_select, "canSave": a.can_save, "canResend": a.can_resend,
            },
            "deliveryState": delivery.as_str()
        }));
    }
    json!({ "note": "由 flare-im-core-sdk domain::message_actions 生成，勿手改", "cases": cases })
}
