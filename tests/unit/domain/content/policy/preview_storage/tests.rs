use super::*;
use serde_json::json;

#[test]
fn decode_user_text_roundtrip() {
    let p = decode_or_user_text("hello");
    assert_eq!(p.k, keys::USER_TEXT);
    assert_eq!(p.a.get("t").and_then(|v| v.as_str()), Some("hello"));
}

#[test]
fn localizable_system_with_i18n_key() {
    let mut data = HashMap::new();
    data.insert("i18n_key".into(), "example.contact.linked".into());
    data.insert("i18n_params".into(), json!({"user_a": "a"}).to_string());
    let p = localizable_system_preview("contact.linked", "你们已建立联系", &data);
    assert_eq!(p.k, keys::SYSTEM);
    assert_eq!(
        p.a.get("ik").and_then(|v| v.as_str()),
        Some("example.contact.linked")
    );
    assert!(p.a.contains_key("p"));
    assert_eq!(
        p.a.get("fb").and_then(|v| v.as_str()),
        Some("你们已建立联系")
    );
}

/// What a preview reads the same in every language, and what only a reader's own words can say.
#[test]
fn verbatim_text_keeps_the_words_and_leaves_type_words_to_the_reader() {
    let payload = |k: &str, a: serde_json::Value| PreviewStoragePayload {
        k: k.to_string(),
        a: a.as_object().cloned().unwrap_or_default(),
    };
    assert_eq!(
        payload(keys::USER_TEXT, json!({"t": " 今晚七点见 "})).verbatim_text(),
        "今晚七点见"
    );
    assert_eq!(
        payload(
            keys::RICH_TEXT,
            json!({"title": "周报", "body": "进度正常"})
        )
        .verbatim_text(),
        "周报 进度正常"
    );
    assert_eq!(
        payload(keys::RICH_TEXT, json!({"body": "进度正常"})).verbatim_text(),
        "进度正常"
    );
    assert_eq!(
        payload(keys::CUSTOM, json!({"d": "[卡片] 你好"})).verbatim_text(),
        "[卡片] 你好"
    );
    assert_eq!(
        payload(keys::IMAGE, json!({"d": "海边"})).verbatim_text(),
        "海边"
    );
    let quote = payload(
        keys::QUOTE,
        json!({"inner": {"k": keys::USER_TEXT, "a": {"t": "好的"}}}),
    );
    assert_eq!(quote.verbatim_text(), "好的");
    assert_eq!(
        payload(keys::SYSTEM, json!({"t": "标题已修改"})).verbatim_text(),
        "标题已修改"
    );
    // Only a reader's own words can say these: the record leaves them to the client.
    for empty in [
        payload(keys::IMAGE, json!({"m": true})),
        payload(keys::FILE, json!({"n": "report.pdf"})),
        payload(keys::LOCATION, json!({"label": "西站"})),
        payload(keys::CARD, json!({"label": "林夏"})),
        payload(keys::EMOJI, json!({"e": "hundred_points"})),
        payload(keys::STICKER, json!({})),
        payload(keys::VOTE, json!({})),
        payload(keys::FORWARD_MANY, json!({"n": 3})),
        payload(keys::CUSTOM, json!({})),
        payload(
            keys::SYSTEM,
            json!({"ik": "example.space.created", "fb": "空间已创建"}),
        ),
        payload(keys::QUOTE, json!({"inner": {"k": keys::IMAGE}})),
    ] {
        assert_eq!(empty.verbatim_text(), "", "{empty:?}");
    }
}

#[test]
fn localizable_notification_fallback_type() {
    let data = HashMap::new();
    let p = localizable_notification_preview(
        "example.contact.request",
        "联系人申请",
        "有人请求添加你",
        &data,
    );
    assert_eq!(p.k, keys::NOTIFICATION);
    assert_eq!(
        p.a.get("ik").and_then(|v| v.as_str()),
        Some("example.contact.request")
    );
}
