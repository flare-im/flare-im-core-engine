use super::*;
use serde_json::Value;

#[test]
fn body_link_golden_vectors() {
    let vectors: Value =
        serde_json::from_str(include_str!("../../../../vectors/body_links.json")).unwrap();
    for case in vectors["text"].as_array().unwrap() {
        let input = case["input"].as_str().unwrap();
        let links = text_body_links(input, "/content/text");
        let utf16: Vec<_> = input.encode_utf16().collect();
        let display = links
            .iter()
            .map(|link| {
                let range = link.range.unwrap();
                let start = usize::try_from(range.start).unwrap();
                let end = start + usize::try_from(range.length).unwrap();
                assert_eq!(link.path, "/content/text");
                String::from_utf16(&utf16[start..end]).unwrap()
            })
            .collect::<Vec<_>>();
        let urls = links
            .iter()
            .map(|link| link.target.url.as_str())
            .collect::<Vec<_>>();
        assert_eq!(serde_json::json!(display), case["display"], "{input}");
        assert_eq!(serde_json::json!(urls), case["urls"], "{input}");
    }
    for case in vectors["explicit"].as_array().unwrap() {
        let href = case["href"].as_str().unwrap();
        let label = case["label"].as_str().unwrap();
        let target = serde_json::to_value(classify_body_link(href, &[label])).unwrap();
        assert_eq!(target["activation"], case["activation"], "{href} / {label}");
        assert_eq!(target["host"], case["host"], "{href} / {label}");
    }
}

#[test]
fn rich_doc_body_links_use_the_normalized_document_and_its_pointer() {
    use crate::content::{BodyLinkActivation, rich_doc_body_links, rich_doc_v2};

    let doc = rich_doc_v2::normalize_from_markdown("[Docs](https://example.org/reference)")
        .unwrap()
        .doc_json;
    let links = rich_doc_body_links(&doc, "/body");
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].path, "/body/children/0/children/0");
    assert_eq!(links[0].range, None);
    assert_eq!(links[0].target.host, "example.org");
    assert_eq!(
        links[0].target.activation,
        BodyLinkActivation::ConfirmHidden
    );
    assert!(rich_doc_body_links("{}", "/body").is_empty());
}

#[test]
fn body_link_url_byte_budget_checks_input_and_normalized_target() {
    let prefix = "https://example.com/";
    let max = format!("{prefix}{}", "a".repeat(MAX_URL_BYTES - prefix.len()));
    assert_eq!(text_body_links(&max, "").len(), 1);
    let too_long = format!("{max}a");
    assert!(text_body_links(&too_long, "").is_empty());
    assert!(classify_body_link(&too_long, &["title"]).is_none());
    let encoded_too_long = format!("{prefix}{}", "é".repeat(MAX_URL_BYTES / 4));
    assert!(encoded_too_long.len() < MAX_URL_BYTES);
    assert!(classify_body_link(&encoded_too_long, &["title"]).is_none());
}

#[test]
fn review_body_links_distinguish_bare_ports_from_explicit_schemes() {
    let links = text_body_links("example.com:8443/path www.example.com:9443", "/text");
    assert_eq!(
        links
            .iter()
            .map(|link| link.target.url.as_str())
            .collect::<Vec<_>>(),
        [
            "https://example.com:8443/path",
            "https://www.example.com:9443/"
        ]
    );
    for raw in [
        "example.com://other.test/path",
        "x.test://other.test",
        "ftp://example.com",
        "https:example.com",
    ] {
        assert!(text_body_links(raw, "/text").is_empty(), "{raw}");
        assert!(classify_body_link(raw, &["title"]).is_none(), "{raw}");
    }
}

#[test]
fn review_plain_body_links_api_confirms_only_overlapping_emoji_tokens() {
    use crate::domain::content::model::body_link::BodyLinkActivation::*;

    let text = "🙂 [angry_face] https://example.org/[a1_b] https://example.org/[A_b] https://example.org/[a-b] https://example.org [other]";
    let links = crate::content::text_body_links(text, "/text");
    let utf16: Vec<_> = text.encode_utf16().collect();
    let actual: Vec<_> = links
        .iter()
        .map(|link| {
            assert_eq!(link.path, "/text");
            let range = link.range.unwrap();
            let start = usize::try_from(range.start).unwrap();
            let end = start + usize::try_from(range.length).unwrap();
            (
                String::from_utf16(&utf16[start..end]).unwrap(),
                link.target.activation,
            )
        })
        .collect();
    assert_eq!(
        actual,
        [
            ("https://example.org/[a1_b]".into(), ConfirmHidden),
            ("https://example.org/[A_b]".into(), Direct),
            ("https://example.org/[a-b]".into(), Direct),
            ("https://example.org".into(), Direct),
        ]
    );
}
