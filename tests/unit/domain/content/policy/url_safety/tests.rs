use super::*;

#[test]
fn link_href_allows_safe_schemes_and_relative_values() {
    for href in [
        "https://flare.test",
        "HTTP://flare.test",
        "mailto:team@flare.test",
        "tel:+10000000000",
        "/relative/path",
        "?query=1",
        "#anchor",
    ] {
        assert!(is_safe_link_href(href), "{href}");
    }
}

#[test]
fn link_href_rejects_executable_schemes_after_browser_cleanup() {
    for href in [
        "javascript:alert(1)",
        "java\nscript:alert(1)",
        "\u{1}javascript:alert(1)",
        "data:text/html,<script></script>",
        "vbscript:msgbox(1)",
        "file:///tmp/a",
    ] {
        assert!(!is_safe_link_href(href), "{href}");
    }
}

#[test]
fn remote_url_allows_only_http_and_https() {
    assert!(is_safe_remote_url("https://flare.test/a.png"));
    assert!(is_safe_remote_url("HTTP://flare.test/a.png"));
    assert!(!is_safe_remote_url("/relative.png"));
    assert!(!is_safe_remote_url("mailto:team@flare.test"));
    assert!(!is_safe_remote_url("javascript:alert(1)"));
}
