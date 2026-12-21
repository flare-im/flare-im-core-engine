use flare_im_core_protocol::common::{
    ForwardContent, ForwardItem, ForwardMode, LinkCardContent, MessageContent, MessageType,
    QuoteContent, RichTextContent, TextContent, message_content::Content,
};
use serde_json::{Value, json};

use super::harness::{CONVERSATION, Harness, Setup, proto};
use crate::domain::{
    IMMessage, LoadOlderTimelineViewRequest, OpenTimelineViewRequest, TimelineViewRequest,
};
use crate::events::{EventReceiver, MessageEvent, SdkEvent};

fn text(text: &str) -> MessageContent {
    message(Content::Text(TextContent {
        text: text.into(),
        mentions: Vec::new(),
    }))
}

fn message(content: Content) -> MessageContent {
    MessageContent {
        content: Some(content),
    }
}

fn forward_reply() -> MessageContent {
    let node = |href, children: Vec<Value>| json!({"type":"link","href":href,"children":children});
    let leaf = |text| json!({"type":"text","text":text});
    let doc = json!({"type":"doc","version":2,"children":[{"type":"paragraph","children":[
        node("https://www.bing.com", vec![leaf("必应")]),
        node("https://other.test", vec![leaf("example."), leaf("com")]),
        node("mailto:help@example.com", vec![leaf("Email")]),
        leaf("看看 https://exam"),
        {"type":"text","text":"ple.org","marks":[{"type":"bold"}]},
    ]}]});
    let rich = message(Content::RichText(RichTextContent {
        content_schema: crate::content::rich_doc_v2::pipeline::CONTENT_SCHEMA_RICH_DOC.into(),
        doc_json: doc.to_string(),
        plain_text: "必应 example.com Email 看看 https://example.org".into(),
        ..Default::default()
    }));
    let forward = message(Content::Forward(ForwardContent {
        mode: ForwardMode::Merged as i32,
        items: vec![
            ForwardItem {
                message_type: MessageType::RichText as i32,
                plain_text: "summary https://forward-preview.example".into(),
                content: Some(rich),
                ..Default::default()
            },
            ForwardItem {
                message_type: MessageType::Text as i32,
                plain_text: "summary-only https://summary.example".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    }));
    message(Content::Quote(Box::new(QuoteContent {
        quoted_text_preview: "quote https://quote-preview.example".into(),
        quoted_content: Some(Box::new(text("https://quoted.example"))),
        current_content: Some(Box::new(forward)),
        ..Default::default()
    })))
}

fn timeline_message(seq: u64, kind: MessageType, body: MessageContent) -> IMMessage {
    let mut source = proto(seq);
    source.message_type = kind as i32;
    source.content = Some(body);
    IMMessage::try_from(source).unwrap()
}

async fn publish(h: &Harness, message: IMMessage) {
    h.stores
        .messages
        .save_batch(std::slice::from_ref(&message))
        .await
        .unwrap();
    let event = SdkEvent::Message(MessageEvent::Received {
        message: Box::new(message),
    });
    h.view
        .refresh_open_views(super::view_refresh_plan(&event).unwrap())
        .await;
}

async fn next_delta(events: &mut EventReceiver, view_id: &str, operation: &str) -> Value {
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            if let SdkEvent::View(update) = events.recv().await.unwrap()
                && update.view_id == view_id
            {
                let encoded = serde_json::to_value(update).unwrap();
                if encoded["delta"][operation]
                    .as_array()
                    .is_some_and(|rows| !rows.is_empty())
                {
                    return encoded;
                }
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timeline did not publish {operation}"))
}

#[tokio::test]
async fn timeline_body_link_vectors_cover_snapshot_and_all_row_deltas() {
    let h = Harness::new(Setup {
        page_size: 1,
        max_seq: 2,
        visible_after_seq: 0,
        server: &[[1, 2]],
        local: &[],
        coverage: &[[1, 2]],
    })
    .await;
    let older = timeline_message(1, MessageType::Text, text("🙂 https://example.org"));
    let full = timeline_message(2, MessageType::Quote, forward_reply());
    h.stores
        .messages
        .save_batch(&[older, full.clone()])
        .await
        .unwrap();

    let mut events = h.bus.subscribe_raw();
    let open = h
        .view
        .open_timeline(OpenTimelineViewRequest {
            conversation_id: CONVERSATION.into(),
            message_limit: 1,
            anchor: None,
        })
        .await
        .unwrap();
    let initial = serde_json::to_value(&open).unwrap();
    let rows = initial["snapshot"]["data"]["messages"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    let links = rows[0]["bodyLinks"].as_array().unwrap();
    assert_eq!(
        links.len(),
        4,
        "quoted snapshots, summary-only items and blocked targets have no activation"
    );
    let rich_path = "/currentContent/items/0/content/docJson/children/0/children";
    for (index, (node, activation)) in [
        ("0", "confirmHidden"),
        ("1", "confirmSuspicious"),
        ("3/text", "direct"),
        ("4/text", "direct"),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(links[index]["path"], format!("{rich_path}/{node}"));
        assert_eq!(links[index]["target"]["activation"], activation);
    }
    assert_eq!(links[0]["target"]["url"], "https://www.bing.com/");
    assert_eq!(links[2]["range"], json!({"start":3,"length":12}));
    assert_eq!(links[3]["range"], json!({"start":0,"length":7}));
    assert_eq!(links[2]["target"], links[3]["target"]);
    assert_eq!(links[2]["rawUrl"], "https://example.org");
    assert_eq!(links[3]["rawUrl"], links[2]["rawUrl"]);
    assert!(links.iter().all(|link| link.get("raw_url").is_none()));
    assert_eq!(links[2]["target"]["url"], "https://example.org/");
    let snapshot = h
        .view
        .timeline_snapshot(TimelineViewRequest {
            view_id: open.view_id.clone(),
        })
        .await
        .unwrap();
    let snapshot = serde_json::to_value(snapshot).unwrap();
    assert_eq!(
        snapshot["snapshot"]["data"]["messages"][0]["bodyLinks"],
        rows[0]["bodyLinks"]
    );
    assert!(
        serde_json::to_value(&full)
            .unwrap()
            .get("bodyLinks")
            .is_none()
    );

    h.view
        .load_older_timeline(LoadOlderTimelineViewRequest {
            view_id: open.view_id.clone(),
            message_limit: 1,
        })
        .await
        .unwrap();
    let prepend = next_delta(&mut events, &open.view_id, "prepend").await;
    let plain = &prepend["delta"]["prepend"][0]["bodyLinks"][0];
    assert_eq!(plain["path"], "/text");
    assert_eq!(plain["range"], json!({"start":3,"length":19}));
    assert_eq!(plain["rawUrl"], "https://example.org");

    let card = message(Content::LinkCard(LinkCardContent {
        url: "https://example.net".into(),
        title: "https://example.net".into(),
        ..Default::default()
    }));
    publish(&h, timeline_message(3, MessageType::LinkCard, card)).await;
    let append = next_delta(&mut events, &open.view_id, "append").await;
    let link = &append["delta"]["append"][0]["bodyLinks"][0];
    assert_eq!(link["path"], "");
    assert_eq!(link["rawUrl"], "https://example.net");
    assert!(link.get("range").is_none());

    let mut edited = timeline_message(
        2,
        MessageType::Quote,
        message(Content::Quote(Box::new(QuoteContent {
            quoted_text_preview: "quote https://quote-preview.example".into(),
            current_content: Some(Box::new(text(
                "去 🙂 example.org:8443/path example.com://other.test",
            ))),
            ..Default::default()
        }))),
    );
    edited.version = 2;
    publish(&h, edited).await;
    let upsert = next_delta(&mut events, &open.view_id, "upsert").await;
    let links = upsert["delta"]["upsert"][0]["bodyLinks"]
        .as_array()
        .unwrap();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0]["path"], "/currentContent/text");
    assert_eq!(links[0]["range"], json!({"start":5,"length":21}));
    assert_eq!(links[0]["rawUrl"], "example.org:8443/path");
    assert_eq!(links[0]["target"]["url"], "https://example.org:8443/path");

    let actual = json!({"open": initial, "updates": [prepend, append, upsert]});
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../flare-im-core-sdk/sdk-spec/golden/view/timeline-body-links.json");
    if std::env::var_os("FLARE_WRITE_VIEW_VECTORS").is_some() {
        std::fs::write(
            &fixture,
            serde_json::to_string_pretty(&actual).unwrap() + "\n",
        )
        .unwrap();
    }
    let stored: Value = serde_json::from_str(&std::fs::read_to_string(fixture).unwrap()).unwrap();
    assert_eq!(stored, actual);
}

#[test]
fn review_body_links_require_visible_label_for_direct_activation() {
    let href = "https://example.com/";
    let children = [
        (json!({"type":"custom_inline","text":href}), "confirmHidden"),
        (
            json!({"type":"emoji","key":"catalog-image","text":href}),
            "confirmHidden",
        ),
        (json!({"type":"hard_break","text":href}), "confirmHidden"),
        (json!({"type":"text","text":href}), "direct"),
        (json!({"type":"inline_code","text":href}), "direct"),
        (
            json!({"type":"text","text":href,"marks":[{"type":"spoiler"}]}),
            "confirmHidden",
        ),
        (
            json!({"type":"text","text":"https://elsewhere.org/"}),
            "confirmSuspicious",
        ),
    ];
    for (inline, expected) in children {
        let doc = json!({"type":"doc","version":2,"children":[{"type":"paragraph","children":[
            {"type":"link","href":href,"children":[inline.clone()]}
        ]}]});
        let mut source = proto(1);
        source.content = Some(message(Content::RichText(RichTextContent {
            content_schema: crate::content::rich_doc_v2::pipeline::CONTENT_SCHEMA_RICH_DOC.into(),
            doc_json: doc.to_string(),
            ..Default::default()
        })));
        let model = IMMessage::try_from(source).unwrap();
        let links = crate::domain::content::policy::message_body_links::message_body_links(
            model.content.as_ref().unwrap(),
        );
        assert_eq!(
            serde_json::to_value(&links[0]).unwrap()["target"]["activation"],
            expected,
            "{inline}"
        );
    }
}

#[test]
fn review_body_links_pointer_is_relative_to_content_payload() {
    let mut source = proto(1);
    source.content = Some(forward_reply());
    let model = IMMessage::try_from(source).unwrap();
    let content = model.content.as_ref().unwrap();
    let row_content = serde_json::to_value(content).unwrap();
    let links = crate::domain::content::policy::message_body_links::message_body_links(content);
    for link in links {
        let (prefix, pointer) = link.path.split_once("/docJson").unwrap();
        let doc = row_content
            .pointer(&format!("{prefix}/docJson"))
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("unresolvable body pointer {}", link.path));
        let doc: Value = serde_json::from_str(doc).unwrap();
        assert!(doc.pointer(pointer).is_some(), "{}", link.path);
    }
}

#[test]
fn review_final_body_links_card_site_hint_cannot_enable_direct_activation() {
    use crate::domain::content::model::body_link::BodyLinkActivation::*;

    let href = "https://example.org/guide";
    for (title, site_name, expected) in [
        ("Guide", "Example", ConfirmHidden),
        ("Guide", href, ConfirmHidden),
        (href, "", Direct),
        (href, "unrelated.example", ConfirmSuspicious),
    ] {
        let card = message(Content::LinkCard(LinkCardContent {
            url: href.into(),
            title: title.into(),
            description: "Preview description can hide the site label".into(),
            site_name: site_name.into(),
            ..Default::default()
        }));
        let model = timeline_message(1, MessageType::LinkCard, card);
        let links = crate::domain::content::policy::message_body_links::message_body_links(
            model.content.as_ref().unwrap(),
        );
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].path, "");
        assert_eq!(
            links[0].target.activation, expected,
            "{title} / {site_name}"
        );
    }
}

#[test]
fn review_final_body_links_autolinks_only_open_directly_when_fully_visible() {
    use crate::domain::content::model::body_link::BodyLinkActivation::*;

    let groups = [
        vec![
            json!({"type":"text","text":"🙂 https://exam"}),
            json!({"type":"text","text":"ple.org/café/[angry_face]","marks":[{"type":"bold"}]}),
        ],
        vec![json!({"type":"text","text":"[angry_face] 🙂 https://example.org/café"})],
        vec![
            json!({"type":"text","text":"https://example.org/[angry_"}),
            json!({"type":"text","text":"face]","marks":[{"type":"bold"}]}),
        ],
        vec![
            json!({"type":"text","text":"https://example.org/"}),
            json!({"type":"text","text":"private","marks":[{"type":"spoiler"}]}),
        ],
        vec![
            json!({"type":"text","text":"https://example.org/"}),
            json!({"type":"emoji","key":"angry_face","text":"private"}),
        ],
        vec![
            json!({"type":"text","text":"https://example.org/"}),
            json!({"type":"custom_inline","text":"private"}),
            json!({"type":"text","text":"tail"}),
        ],
        vec![
            json!({"type":"text","text":"https://example.org/"}),
            json!({"type":"hard_break"}),
            json!({"type":"text","text":"tail"}),
        ],
    ];
    let expected = [
        vec![
            (0, 3, "https://exam", ConfirmHidden),
            (1, 0, "ple.org/café/[angry_face]", ConfirmHidden),
        ],
        vec![(0, 16, "https://example.org/café", Direct)],
        vec![
            (0, 0, "https://example.org/[angry_", Direct),
            (1, 0, "face]", Direct),
        ],
        vec![
            (0, 0, "https://example.org/", ConfirmHidden),
            (1, 0, "private", ConfirmHidden),
        ],
        vec![(0, 0, "https://example.org/", ConfirmHidden)],
        vec![(0, 0, "https://example.org/", ConfirmHidden)],
        vec![(0, 0, "https://example.org/", Direct)],
    ];
    for (children, expected) in groups.into_iter().zip(expected) {
        let doc =
            json!({"type":"doc","version":2,"children":[{"type":"paragraph","children":children}]});
        let body = message(Content::RichText(RichTextContent {
            content_schema: crate::content::rich_doc_v2::pipeline::CONTENT_SCHEMA_RICH_DOC.into(),
            doc_json: doc.to_string(),
            ..Default::default()
        }));
        let model = timeline_message(1, MessageType::RichText, body);
        let links = crate::domain::content::policy::message_body_links::message_body_links(
            model.content.as_ref().unwrap(),
        );
        assert_eq!(links.len(), expected.len(), "{doc}");
        for (link, (node, start, shown, activation)) in links.iter().zip(expected) {
            let pointer = format!("/children/0/children/{node}/text");
            assert_eq!(link.path, format!("/docJson{pointer}"));
            let raw: Vec<_> = doc
                .pointer(&pointer)
                .unwrap()
                .as_str()
                .unwrap()
                .encode_utf16()
                .collect();
            let range = link.range.unwrap();
            assert_eq!(range.start, start);
            let start = usize::try_from(range.start).unwrap();
            let end = start + usize::try_from(range.length).unwrap();
            assert_eq!(String::from_utf16(&raw[start..end]).unwrap(), shown);
            assert_eq!(link.target.activation, activation, "{doc}");
        }
    }
}

#[tokio::test]
async fn review_plain_body_links_timeline_preserves_emoji_overlap_decisions() {
    let h = Harness::new(Setup {
        page_size: 1,
        max_seq: 1,
        visible_after_seq: 0,
        server: &[[1, 1]],
        local: &[],
        coverage: &[[1, 1]],
    })
    .await;
    let message = timeline_message(
        1,
        MessageType::Text,
        text("🙂 https://example.org/[angry_face] [angry_face] https://example.net"),
    );
    h.stores.messages.save_batch(&[message]).await.unwrap();
    let open = h
        .view
        .open_timeline(OpenTimelineViewRequest {
            conversation_id: CONVERSATION.into(),
            message_limit: 1,
            anchor: None,
        })
        .await
        .unwrap();
    let encoded = serde_json::to_value(open).unwrap();
    let row = &encoded["snapshot"]["data"]["messages"][0];
    let body: Vec<_> = row["content"]["text"]
        .as_str()
        .unwrap()
        .encode_utf16()
        .collect();
    let links = row["bodyLinks"].as_array().unwrap();
    assert_eq!(links.len(), 2);
    for (link, (shown, activation)) in links.iter().zip([
        ("https://example.org/[angry_face]", "confirmHidden"),
        ("https://example.net", "direct"),
    ]) {
        assert_eq!(link["path"], "/text");
        let start = usize::try_from(link["range"]["start"].as_u64().unwrap()).unwrap();
        let length = usize::try_from(link["range"]["length"].as_u64().unwrap()).unwrap();
        assert_eq!(
            String::from_utf16(&body[start..start + length]).unwrap(),
            shown
        );
        assert_eq!(link["target"]["activation"], activation);
    }
}
