use super::*;

#[test]
fn minimal_doc_ok() {
    validate_doc_json(r#"{"type":"doc","version":2,"children":[]}"#).unwrap();
}

#[test]
fn rejects_non_doc_root() {
    assert!(validate_doc_json(r#"{"type":"paragraph","version":2,"children":[]}"#).is_err());
}

#[test]
fn paragraph_with_text() {
    validate_doc_json(
            r#"{"type":"doc","version":2,"children":[{"type":"paragraph","children":[{"type":"text","text":"hi","marks":[{"type":"bold"}]}]}]}"#,
        )
        .unwrap();
}

#[test]
fn rejects_oversized_text_node() {
    let text = "a".repeat(128 * 1024 + 1);
    let doc = serde_json::json!({
        "type": "doc",
        "version": 2,
        "children": [{
            "type": "paragraph",
            "children": [{ "type": "text", "text": text }]
        }]
    })
    .to_string();

    let err = validate_doc_json(&doc).expect_err("oversized text must fail");

    assert!(err.to_string().contains("text"));
}

fn doc_with_link_href(href: &str) -> String {
    serde_json::json!({
        "type": "doc",
        "version": 2,
        "children": [{
            "type": "paragraph",
            "children": [{
                "type": "link",
                "href": href,
                "children": [{ "type": "text", "text": "x" }]
            }]
        }]
    })
    .to_string()
}

#[test]
fn rejects_unsafe_link_href_schemes() {
    // Plain, mixed-case, leading-control, leading-space, and tab/newline
    // injected schemes must all be rejected — browsers strip the latter and
    // would otherwise execute `javascript:`.
    for href in [
        "javascript:alert(1)",
        "JavaScript:alert(1)",
        "java\tscript:alert(1)",
        "java\nscript:alert(1)",
        "\u{1}javascript:alert(1)",
        "  javascript:alert(1)",
        "data:text/html,<script>alert(1)</script>",
        "vbscript:msgbox(1)",
        "file:///etc/passwd",
    ] {
        assert!(
            validate_doc_json(&doc_with_link_href(href)).is_err(),
            "unsafe href must be rejected: {href:?}"
        );
    }
}

#[test]
fn allows_safe_link_href_schemes() {
    for href in [
        "https://example.com/path?q=1#frag",
        "http://example.com",
        "mailto:user@example.com",
        "tel:+15551234567",
        "/relative/path",
        "#anchor",
        "relative.html",
    ] {
        validate_doc_json(&doc_with_link_href(href))
            .unwrap_or_else(|e| panic!("safe href {href:?} must be allowed: {e}"));
    }
}
