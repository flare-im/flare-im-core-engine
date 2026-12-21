//! Recognition and activation policy for user-authored web links.

use std::ops::Range;

use url::{Host, Url};

use crate::domain::content::model::body_link::{
    BodyLink, BodyLinkActivation, BodyLinkRange, BodyLinkTarget,
};

const MAX_URL_BYTES: usize = 2048;

// Conservative auto-link list. A scheme or www. makes the intent explicit,
// including for domains whose suffix can also be a common file extension.
const BARE_SUFFIXES: &str = "com org net edu gov mil int info biz name pro aero coop museum \
    io ai app dev xyz online site tech cloud store blog link live news music \
    ac at au be br ca ch cn de dk es eu fi fr hk id ie in is it jp kr me mx nl no nz \
    pt ru se sg tr tw uk us vn za";
const FILE_SUFFIXES: &str = "c cc cpp cs dart go h html java js json jsx kt md mjs pdf pl ps py rb rs sh swift ts tsx txt xml yaml yml";

/// Link spans within the original text. All other ranges remain ordinary text.
/// Links that intersect possible emoji image replacements require confirmation.
/// The path identifies the text in the caller's view model.
pub fn text_body_links(text: &str, path: &str) -> Vec<BodyLink> {
    text_body_links_with_replacements(text, path, replacement_ranges(text, false))
}

/// The replacement iterator yields ordered byte ranges in the original text.
/// Projected link coordinates use UTF-16 as usual.
pub(super) fn text_body_links_with_replacements(
    text: &str,
    path: &str,
    replaced: impl Iterator<Item = Range<usize>>,
) -> Vec<BodyLink> {
    let mut links = Vec::new();
    let mut byte_offset = 0;
    let mut utf16_offset = 0;
    let mut replaced = replaced.peekable();
    for part in text.split_inclusive(text_boundary) {
        let raw = part.strip_suffix(text_boundary).unwrap_or(part);
        let token = raw.trim_start_matches(['(', '[', '{']);
        let shown = trim_end(token);
        if let Some(url) = parse_web_url(shown, true) {
            let start_bytes = raw.len() - token.len();
            if let (Ok(start), Ok(length)) = (
                u32::try_from(utf16_offset + part[..start_bytes].encode_utf16().count()),
                u32::try_from(shown.encode_utf16().count()),
            ) {
                let start_byte = byte_offset + start_bytes;
                while replaced.next_if(|range| range.end <= start_byte).is_some() {}
                let activation = if replaced
                    .peek()
                    .is_some_and(|range| range.start < start_byte + shown.len())
                {
                    BodyLinkActivation::ConfirmHidden
                } else {
                    BodyLinkActivation::Direct
                };
                links.push(BodyLink {
                    path: path.into(),
                    range: Some(BodyLinkRange { start, length }),
                    raw_url: shown.into(),
                    target: target(url, shown, activation),
                });
            }
        }
        byte_offset += part.len();
        utf16_offset += part.encode_utf16().count();
    }
    links
}

pub(super) fn replacement_ranges(text: &str, covered: bool) -> impl Iterator<Item = Range<usize>> {
    let mut offset = 0;
    text_parts(text, covered).filter_map(move |(visible, replaced)| {
        let start = offset + visible.len();
        offset = start + replaced.len();
        (start < offset).then_some(start..offset)
    })
}

// The renderer can cover a whole spoiler leaf or replace [key] with a catalog image.
pub(super) fn text_parts(text: &str, covered: bool) -> impl Iterator<Item = (&str, &str)> {
    text.split_inclusive(']').map(move |part| {
        if covered {
            ("", part)
        } else if let Some((prefix, key)) = part
            .strip_suffix(']')
            .and_then(|part| part.rsplit_once('['))
            && is_emoji_key(key)
        {
            part.split_at(prefix.len())
        } else {
            (part, "")
        }
    })
}

fn is_emoji_key(key: &str) -> bool {
    let mut bytes = key.bytes();
    bytes.next().is_some_and(|byte| byte.is_ascii_lowercase())
        && bytes.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

/// Classify an explicitly authored destination against the displayed labels.
/// A rejected destination has no activation target.
pub fn classify_body_link(href: &str, labels: &[&str]) -> Option<BodyLinkTarget> {
    classify_body_link_with_site_hint(href, labels, "")
}

pub(super) fn classify_body_link_with_site_hint(
    href: &str,
    labels: &[&str],
    site_hint: &str,
) -> Option<BodyLinkTarget> {
    let url = parse_web_url(href, false)?;
    let activation = if labels
        .iter()
        .copied()
        .chain([site_hint])
        .any(|label| claims_other_site(label, &url))
    {
        BodyLinkActivation::ConfirmSuspicious
    } else if labels
        .iter()
        .any(|label| parse_web_url(label.trim(), false).as_ref() == Some(&url))
    {
        BodyLinkActivation::Direct
    } else {
        BodyLinkActivation::ConfirmHidden
    };
    Some(target(url, href, activation))
}

fn claims_other_site(label: &str, target: &Url) -> bool {
    label.split_inclusive(text_boundary).any(|part| {
        let part = part.strip_suffix(text_boundary).unwrap_or(part);
        let part = part.trim_start_matches(['(', '[', '{']);
        // An explicit site claim can use a suffix outside the auto-link list.
        parse_web_url(trim_end(part), false).is_some_and(|shown| {
            claimed_site(part, &shown)
                && (shown.host() != target.host() || shown.port() != target.port())
        })
    })
}

fn claimed_site(text: &str, url: &Url) -> bool {
    if has_web_scheme(text) {
        return true;
    }
    url.host_str().is_some_and(|host| {
        host.trim_end_matches('.')
            .rsplit_once('.')
            .is_some_and(|(_, suffix)| {
                host.starts_with("www.")
                    || !FILE_SUFFIXES
                        .split_ascii_whitespace()
                        .any(|file| file == suffix)
            })
    })
}

fn target(url: Url, raw: &str, activation: BodyLinkActivation) -> BodyLinkTarget {
    let host = url.host_str().expect("web URL has a host").to_owned();
    let activation =
        if !authority(raw).is_ascii() || host.split('.').any(|label| label.starts_with("xn--")) {
            BodyLinkActivation::ConfirmSuspicious
        } else {
            activation
        };
    BodyLinkTarget {
        url: url.into(),
        host,
        activation,
    }
}

fn has_web_scheme(text: &str) -> bool {
    text.get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("http://"))
        || text
            .get(..8)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("https://"))
}

fn has_non_web_scheme(raw: &str) -> bool {
    let Some((prefix, suffix)) = raw.split_once(':') else {
        return false;
    };
    let mut bytes = prefix.bytes();
    if !bytes.next().is_some_and(|byte| byte.is_ascii_alphabetic())
        || !bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
    {
        return false;
    }

    // A dotted host followed by a decimal port is a bare web address.
    let port = suffix.split(['/', '?', '#']).next().unwrap_or_default();
    !(prefix.contains('.')
        && prefix
            .strip_suffix('.')
            .unwrap_or(prefix)
            .split('.')
            .all(valid_label)
        && !port.is_empty()
        && port.bytes().all(|byte| byte.is_ascii_digit()))
}

fn authority(raw: &str) -> &str {
    let rest = if has_web_scheme(raw) {
        raw.split_once("://").map_or(raw, |(_, rest)| rest)
    } else {
        raw
    };
    rest.split(['/', '?', '#']).next().unwrap_or_default()
}

fn parse_web_url(raw: &str, auto: bool) -> Option<Url> {
    if raw.is_empty()
        || raw.len() > MAX_URL_BYTES
        || raw.contains('\\')
        || raw
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control() || invisible(ch))
    {
        return None;
    }

    let explicit = has_web_scheme(raw);
    if !explicit && has_non_web_scheme(raw) {
        return None;
    }
    let authority = authority(raw);
    if authority.is_empty()
        || authority.contains(['@', '%'])
        || (!explicit && !authority.contains('.'))
    {
        return None;
    }
    let url = if explicit {
        Url::parse(raw).ok()?
    } else {
        Url::parse(&format!("https://{raw}")).ok()?
    };
    if url.as_str().len() > MAX_URL_BYTES {
        return None;
    }
    match url.host()? {
        Host::Domain(host) => {
            let host = host.strip_suffix('.').unwrap_or(host);
            if host.len() > 253 || !host.split('.').all(valid_label) {
                return None;
            }
            if !explicit {
                let (_, suffix) = host.rsplit_once('.')?;
                if auto && !host.starts_with("www.") && !listed_suffix(suffix) {
                    return None;
                }
            }
        }
        Host::Ipv4(ip) => {
            if !explicit || authority.split(':').next()? != ip.to_string() {
                return None;
            }
        }
        Host::Ipv6(_) if !explicit => return None,
        Host::Ipv6(_) => {}
    }
    Some(url)
}

fn valid_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 63
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

fn listed_suffix(suffix: &str) -> bool {
    BARE_SUFFIXES
        .split_ascii_whitespace()
        .any(|allowed| allowed == suffix)
}

fn invisible(ch: char) -> bool {
    matches!(ch, '\u{00ad}' | '\u{061c}' | '\u{200b}'..='\u{200f}'
        | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

fn text_boundary(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            ch,
            '<' | '>' | '"' | '\'' | '“' | '”' | '‘' | '’' | '、' | '。' | '·'
        )
        || matches!(ch, '，' | '！' | '？' | '；' | '：' | '（' | '）')
        || matches!(ch, '\u{3000}'..='\u{303f}' | '\u{3400}'..='\u{9fff}'
            | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{323af}')
}

fn trim_end(text: &str) -> &str {
    let suffix = text.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '}']);
    let mut opening = [0_usize; 3];
    for ch in suffix.bytes() {
        match ch {
            b'(' => opening[0] += 1,
            b'[' => opening[1] += 1,
            b'{' => opening[2] += 1,
            b')' => opening[0] = opening[0].saturating_sub(1),
            b']' => opening[1] = opening[1].saturating_sub(1),
            b'}' => opening[2] = opening[2].saturating_sub(1),
            _ => {}
        }
    }
    let mut end = suffix.len();
    for (index, byte) in text.as_bytes()[suffix.len()..].iter().enumerate() {
        let kind = match byte {
            b')' => 0,
            b']' => 1,
            b'}' => 2,
            _ => continue,
        };
        if opening[kind] == 0 {
            break;
        }
        opening[kind] -= 1;
        end = suffix.len() + index + 1;
    }
    &text[..end]
}

#[cfg(test)]
#[path = "../../../../tests/unit/domain/content/policy/body_link_tests.rs"]
mod tests;
