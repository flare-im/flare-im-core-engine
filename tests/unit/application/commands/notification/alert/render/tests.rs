use super::*;
use crate::domain::content::model::message_elem::{
    ImageElem, NotificationElem, PlaceholderElem, TextElem,
};

fn message(content: Option<Elem>) -> IMMessage {
    IMMessage {
        content,
        ..Default::default()
    }
}

fn text(body: &str) -> IMMessage {
    message(Some(Elem::Text(TextElem {
        text: body.into(),
        mentions: vec![],
    })))
}

fn image() -> IMMessage {
    message(Some(Elem::Image(ImageElem {
        source: None,
        thumbnail: None,
        description: String::new(),
        duration_ms: None,
    })))
}

fn facts<'a>(title: Option<&'a str>, sender: Option<&'a str>) -> MessageFacts<'a> {
    MessageFacts {
        title,
        sender,
        mentioned: false,
        count: 1,
        preview: NotificationPreview::Full,
        notice_text: None,
    }
}

fn render(copy: &AlertCopy, lang: Lang) -> (String, String) {
    let AlertText { title, body } = copy.render(lang);
    (title, body)
}

fn pair(title: &str, body: &str) -> (String, String) {
    (title.to_owned(), body.to_owned())
}

/// 单聊：标题是对方，正文是内容；群聊：标题是群，正文前带发送者。
#[test]
fn titles_are_local_and_groups_name_the_sender() {
    let direct = AlertCopy::message(&text("今晚七点见"), &facts(Some("小明"), None));
    assert_eq!(render(&direct, Lang::Zh), pair("小明", "今晚七点见"));
    let group = AlertCopy::message(&text("今天几点开会"), &facts(Some("项目群"), Some("小明")));
    assert_eq!(
        render(&group, Lang::Zh),
        pair("项目群", "小明: 今天几点开会")
    );
    let untitled = AlertCopy::message(&text("hi"), &facts(None, None));
    assert_eq!(render(&untitled, Lang::En), pair("New message", "hi"));
}

/// 只有类型的内容按读者语言用占位；带说明的占位后接说明。
#[test]
fn type_only_content_uses_placeholders() {
    let copy = AlertCopy::message(&image(), &facts(Some("小明"), None));
    assert_eq!(render(&copy, Lang::Zh), pair("小明", "[图片]"));
    assert_eq!(render(&copy, Lang::En), pair("小明", "[Image]"));
    let blank = AlertCopy::message(&text("   "), &facts(Some("小明"), None));
    assert_eq!(render(&blank, Lang::Zh), pair("小明", "[消息]"));
    let undecoded = AlertCopy::message(&message(None), &facts(Some("小明"), None));
    assert_eq!(
        render(&undecoded, Lang::Zh),
        pair("小明", "你收到一条新消息")
    );
}

/// 点名：正文前加标记，文字自己写了就不重复；条数多于 1 时标题前带条数。
#[test]
fn mentions_and_counts_decorate_the_copy() {
    let mut facts = facts(Some("项目群"), Some("小明"));
    facts.mentioned = true;
    facts.count = 3;
    let copy = AlertCopy::message(&text("看下这个"), &facts);
    assert_eq!(
        render(&copy, Lang::Zh),
        pair("[3条] 项目群", "[有人@你] 小明: 看下这个")
    );
    let said = AlertCopy::message(&text("[有人@你] 看下这个"), &facts);
    assert_eq!(render(&said, Lang::Zh).1, "小明: [有人@你] 看下这个");
}

/// 预览：只显示发送者时正文是「发来一条消息」，点名标记保留；隐藏时通用标题与正文。
#[test]
fn the_preview_setting_decides_what_shows() {
    let mut group = facts(Some("项目群"), Some("小明"));
    group.mentioned = true;
    group.preview = NotificationPreview::SenderOnly;
    let copy = AlertCopy::message(&text("机密"), &group);
    assert_eq!(
        render(&copy, Lang::Zh),
        pair("项目群", "[有人@你] 小明发来一条消息")
    );
    assert_eq!(
        render(&copy, Lang::En),
        pair("项目群", "[Mentioned you] 小明 sent you a message")
    );
    let mut direct = facts(Some("小明"), None);
    direct.preview = NotificationPreview::SenderOnly;
    let copy = AlertCopy::message(&text("机密"), &direct);
    assert_eq!(render(&copy, Lang::Zh), pair("小明", "发来一条消息"));
    group.preview = NotificationPreview::Hidden;
    let copy = AlertCopy::message(&text("机密"), &group);
    assert_eq!(render(&copy, Lang::Zh), pair("新消息", "你收到一条新消息"));
}

#[test]
fn retained_message_with_a_stale_body_still_uses_generic_notification_copy() {
    use crate::domain::message::model::retention::after_read_policy;
    use flare_im_core_protocol::common::{
        ContentVisibility, MessageRetentionLifecycle, MessageRetentionState, MessageType,
    };
    let details = facts(Some("name"), Some("sender"));
    let mut draft = text("private");
    draft.retention_policy = Some(after_read_policy(MessageType::Text).unwrap());
    let mut expired = text("private");
    expired.retention_state = Some(MessageRetentionState {
        lifecycle: MessageRetentionLifecycle::Expired.into(),
        content_visibility: ContentVisibility::Available.into(),
        ..Default::default()
    });
    for item in [draft, expired] {
        let copy = AlertCopy::message(&item, &details);
        assert_eq!(render(&copy, Lang::Zh), pair("新消息", "你收到一条新消息"));
        assert!(item.text_for_storage().is_none());
    }
}

/// E2EE 密文与通知类内容：前者一律通用文案，后者用自己的标题正文。
#[test]
fn ciphertext_is_withheld_and_notices_speak_for_themselves() {
    let cipher = message(Some(Elem::Placeholder(PlaceholderElem {
        reason: E2EE_PLACEHOLDER_REASON.into(),
        payload: vec![],
        fallback_text: "secret".into(),
        metadata: Default::default(),
    })));
    let copy = AlertCopy::message(&cipher, &facts(Some("小明"), None));
    assert_eq!(render(&copy, Lang::Zh), pair("新消息", "你收到一条新消息"));

    let notice = |title: &str, body: &str| {
        message(Some(Elem::Notification(NotificationElem {
            title: title.into(),
            body: body.into(),
            notification_type: "example.contact.request_created".into(),
            data: Default::default(),
            target_user_ids: vec![],
            target_role_id: String::new(),
            notify_all: false,
            persistent: true,
            show_in_list: true,
            show_badge: true,
            play_sound: true,
        })))
    };
    let copy = AlertCopy::message(&notice("新请求", "小明发来一个请求"), &facts(None, None));
    assert_eq!(render(&copy, Lang::Zh), pair("新请求", "小明发来一个请求"));
    let copy = AlertCopy::message(&notice("", ""), &facts(Some("通知"), None));
    assert_eq!(
        render(&copy, Lang::En),
        pair("通知", "You have a new notification")
    );
}

/// 扩展为自己的通知类型登记的文案顶替通知自带的；只给一边时另一边照旧，隐藏预览时不露出。
#[test]
fn extension_text_replaces_the_notice_copy() {
    let notice = message(Some(Elem::Notification(NotificationElem {
        title: "own title".into(),
        body: "own body".into(),
        notification_type: "example.item.created".into(),
        data: Default::default(),
        target_user_ids: vec![],
        target_role_id: String::new(),
        notify_all: false,
        persistent: true,
        show_in_list: true,
        show_badge: true,
        play_sound: true,
    })));
    let both = NotificationPreviewText {
        title: Some("Item".into()),
        body: Some(" A new\nitem ".into()),
    };
    let mut with = facts(Some("会话"), None);
    with.notice_text = Some(&both);
    let copy = AlertCopy::message(&notice, &with);
    assert_eq!(render(&copy, Lang::En), pair("Item", "A new item"));
    let title_only = NotificationPreviewText {
        title: Some("Item".into()),
        body: None,
    };
    with.notice_text = Some(&title_only);
    let copy = AlertCopy::message(&notice, &with);
    assert_eq!(render(&copy, Lang::En), pair("Item", "own body"));
    with.notice_text = Some(&both);
    with.preview = NotificationPreview::Hidden;
    let copy = AlertCopy::message(&notice, &with);
    assert_eq!(render(&copy, Lang::Zh), pair("新消息", "你收到一条通知"));
    // A plain message never takes notice text.
    with.preview = NotificationPreview::Full;
    let copy = AlertCopy::message(&text("hi"), &with);
    assert_eq!(render(&copy, Lang::En), pair("会话", "hi"));
}

/// 撤回与摘要的文案。
#[test]
fn recall_and_digest_copies() {
    let copy = AlertCopy::recalled(Some("项目群"), NotificationPreview::Full, 2);
    assert_eq!(
        render(&copy, Lang::Zh),
        pair("[2条] 项目群", "撤回了一条消息")
    );
    let copy = AlertCopy::recalled(Some("项目群"), NotificationPreview::Hidden, 1);
    assert_eq!(
        render(&copy, Lang::En),
        pair("New message", "Message recalled")
    );
    let copy = AlertCopy::digest(7, 42);
    assert_eq!(
        render(&copy, Lang::Zh),
        pair("新消息", "7 个会话有 42 条新消息")
    );
}

/// 清理：控制字符与双向覆盖去掉，空白收成一个，超长截断带省略号。
#[test]
fn text_is_cleaned_and_fitted() {
    assert_eq!(clean(" a\n\tb\u{202E}c ", 64).as_deref(), Some("a bc"));
    assert_eq!(clean("\u{200B}\n", 64), None);
    let long = "字".repeat(200);
    let fitted = clean(&long, BODY_MAX_CHARS).unwrap();
    assert_eq!(fitted.chars().count(), BODY_MAX_CHARS);
    assert!(fitted.ends_with(ELLIPSIS));
}
