use super::*;

#[test]
fn markdown_normalization_omits_source_payload_by_default() {
    let out = normalize_from_markdown("hello").expect("normalize markdown");

    assert!(out.source_payload.is_none());
}

#[test]
fn markdown_preserves_inline_wire_tags_and_omits_empty_marks() {
    let out = normalize_from_markdown(
        "plain **bold** *italic* ~~strike~~\n`code` [**link**](https://example.test \"Title\")",
    )
    .expect("normalize inline markdown");
    let doc: Value = serde_json::from_str(&out.doc_json).expect("parse generated RichDoc");

    assert_eq!(
        doc["children"][0]["children"],
        serde_json::json!([
            {"type":"text", "text":"plain "},
            {"type":"text", "text":"bold", "marks":[{"type":"bold"}]},
            {"type":"text", "text":" "},
            {"type":"text", "text":"italic", "marks":[{"type":"italic"}]},
            {"type":"text", "text":" "},
            {"type":"text", "text":"strike", "marks":[{"type":"strike"}]},
            {"type":"hard_break"},
            {"type":"inline_code", "text":"code"},
            {"type":"text", "text":" "},
            {
                "type":"link", "href":"https://example.test", "title":"Title",
                "children":[{"type":"text", "text":"link", "marks":[{"type":"bold"}]}],
            },
        ]),
    );
}

#[test]
fn markdown_normalization_rejects_oversized_source() {
    let markdown = "a".repeat(256 * 1024 + 1);

    let err = normalize_from_markdown(&markdown).expect_err("oversized source must fail");

    assert!(err.to_string().contains("source"));
}

#[cfg(not(feature = "rich-doc-html"))]
#[test]
fn html_normalization_reports_unavailable_without_feature() {
    let err = normalize_from_html("<p>Hello</p>").expect_err("html feature is disabled");

    assert!(matches!(err, RichDocV2Error::HtmlUnavailable));
}

#[cfg(all(not(target_arch = "wasm32"), feature = "rich-doc-html"))]
#[test]
fn html_normalization_maps_basic_markup_when_feature_enabled() {
    let out = normalize_from_html("<p>Hello <strong>Flare</strong></p>").expect("normalize html");

    assert_eq!(out.input_format.as_deref(), Some(INPUT_FORMAT_HTML));
    assert!(out.plain_text.contains("Flare"));
    assert!(out.doc_json.contains("\"paragraph\""));
    assert!(out.source_payload.is_none());
}
