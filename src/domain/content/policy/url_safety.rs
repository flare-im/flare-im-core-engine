//! URL scheme rules shared by structured message content validators.

const ALLOWED_LINK_SCHEMES: &[&str] = &["http", "https", "mailto", "tel"];
const ALLOWED_REMOTE_URL_SCHEMES: &[&str] = &["http", "https"];

pub fn is_safe_link_href(href: &str) -> bool {
    match classify_scheme(href) {
        SchemeClass::Scheme(scheme) => ALLOWED_LINK_SCHEMES.contains(&scheme.as_str()),
        SchemeClass::SchemeLess => true,
        SchemeClass::Invalid => false,
    }
}

pub fn is_safe_remote_url(url: &str) -> bool {
    match classify_scheme(url) {
        SchemeClass::Scheme(scheme) => ALLOWED_REMOTE_URL_SCHEMES.contains(&scheme.as_str()),
        SchemeClass::SchemeLess | SchemeClass::Invalid => false,
    }
}

enum SchemeClass {
    Scheme(String),
    SchemeLess,
    Invalid,
}

fn classify_scheme(input: &str) -> SchemeClass {
    let cleaned: String = input
        .chars()
        .filter(|c| !c.is_whitespace() && !c.is_control())
        .collect();
    if cleaned.is_empty() {
        return SchemeClass::Invalid;
    }

    let mut scheme = String::new();
    for c in cleaned.chars() {
        match c {
            ':' => {
                if scheme.is_empty() {
                    return SchemeClass::Invalid;
                }
                return SchemeClass::Scheme(scheme.to_ascii_lowercase());
            }
            '/' | '?' | '#' => return SchemeClass::SchemeLess,
            c if c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-') => scheme.push(c),
            _ => return SchemeClass::SchemeLess,
        }
    }
    SchemeClass::SchemeLess
}

#[cfg(test)]
#[path = "../../../../tests/unit/domain/content/policy/url_safety/tests.rs"]
mod tests;
