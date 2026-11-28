use super::*;
use flare_proto::common::{MessageContent, RichTextContent, message_content::Content};
use prost::Message as _;

fn encoded(content: Content) -> Vec<u8> {
    MessageContent {
        content: Some(content),
    }
    .encode_to_vec()
}

fn nested_doc(depth: usize) -> String {
    // {"type":"doc","version":2,"children":[{...嵌套...}]}
    let mut s = String::from(r#"{"type":"doc","version":2,"children":["#);
    for _ in 0..depth {
        s.push_str(r#"{"type":"paragraph","version":2,"children":["#);
    }
    for _ in 0..depth {
        s.push_str("]}");
    }
    s.push_str("]}");
    s
}

/// 敌意对端发一份深嵌套富文本：客户端**不能**把它交给渲染器。
///
/// 三端（Android / iOS / Flutter）的富文本渲染都是没有深度上界的递归，
/// 这棵树递归下去就是栈溢出；而消息已落库，每次打开还会再崩一次。
#[test]
fn deeply_nested_inbound_rich_doc_is_downgraded_not_rendered() {
    let hostile = encoded(Content::RichText(RichTextContent {
        doc_json: nested_doc(5_000),
        content_schema: "rich_doc".to_string(),
        plain_text: "看起来人畜无害".to_string(),
        ..Default::default()
    }));

    let decoded = decode_content_bytes(&hostile).expect("解码本身不该失败");
    let DecodedContent::Content(content) = decoded else {
        panic!("应当解出内容");
    };
    match *content {
        Content::Text(text) => {
            assert_eq!(
                text.text, "看起来人畜无害",
                "降级后应保留 plain_text，用户仍看得到这条消息说了什么"
            );
        }
        other => panic!("不合规的富文本必须降级成纯文本，实际是 {other:?}"),
    }
}

/// 合规的富文本不受影响 —— 别把正常消息也降级了。
#[test]
fn well_formed_inbound_rich_doc_passes_through() {
    let ok = encoded(Content::RichText(RichTextContent {
        doc_json: r#"{"type":"doc","version":2,"children":[]}"#.to_string(),
        content_schema: "rich_doc".to_string(),
        plain_text: "hi".to_string(),
        ..Default::default()
    }));
    let decoded = decode_content_bytes(&ok).expect("解码");
    let DecodedContent::Content(content) = decoded else {
        panic!("应当解出内容");
    };
    assert!(
        matches!(*content, Content::RichText(_)),
        "合规富文本必须原样通过"
    );
}

/// 非富文本内容不走这条路，零额外开销。
#[test]
fn plain_text_content_is_untouched() {
    let ok = encoded(Content::Text(flare_proto::common::TextContent {
        text: "hello".to_string(),
        mentions: Vec::new(),
    }));
    let decoded = decode_content_bytes(&ok).expect("解码");
    let DecodedContent::Content(content) = decoded else {
        panic!("应当解出内容");
    };
    match *content {
        Content::Text(t) => assert_eq!(t.text, "hello"),
        other => panic!("纯文本不该被改动，实际是 {other:?}"),
    }
}
