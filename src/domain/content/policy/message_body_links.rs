//! Annotates only the parts of a message that are rendered as a full body.

use std::ops::Range;

use serde_json::Value;

use super::body_link::{
    classify_body_link, classify_body_link_with_site_hint, replacement_ranges, text_body_links,
    text_body_links_with_replacements, text_parts,
};
use super::rich_doc_v2::{pipeline::CONTENT_SCHEMA_RICH_DOC, validate::parse_validated_doc};
use crate::domain::content::model::body_link::{
    BodyLink, BodyLinkActivation, BodyLinkRange, BodyLinkTarget,
};
use crate::domain::content::model::message_elem::Elem;

pub(crate) fn message_body_links(content: &Elem) -> Vec<BodyLink> {
    let mut links = Vec::new();
    collect(content, "", &mut links);
    links
}

/// Projects links from validated RichDoc v2 JSON using the same rules as a full message.
/// `path` is the JSON Pointer to the document root in the owning view.
pub fn rich_doc_body_links(doc_json: &str, path: &str) -> Vec<BodyLink> {
    let mut links = Vec::new();
    if let Ok(doc) = parse_validated_doc(doc_json) {
        rich_links(&doc, path, &mut links);
    }
    links
}

fn collect(content: &Elem, path: &str, links: &mut Vec<BodyLink>) {
    match content {
        Elem::Text(text) => {
            links.extend(
                text_body_links(&text.text, &format!("{path}/text"))
                    .into_iter()
                    .filter(|link| {
                        let Some(range) = link.range else {
                            return false;
                        };
                        !text.mentions.iter().any(|mention| {
                            let (Ok(start), Ok(length)) =
                                (u32::try_from(mention.start), u32::try_from(mention.length))
                            else {
                                return false;
                            };
                            length != 0
                                && range.start < start.saturating_add(length)
                                && start < range.start.saturating_add(range.length)
                        })
                    }),
            );
        }
        Elem::RichText(rich) if rich.content_schema == CONTENT_SCHEMA_RICH_DOC => {
            links.extend(rich_doc_body_links(
                &rich.doc_json,
                &format!("{path}/docJson"),
            ));
        }
        Elem::LinkCard(card) => {
            // A renderer may omit the site name, so only the title supports direct opening.
            if let Some(target) =
                classify_body_link_with_site_hint(&card.url, &[&card.title], &card.site_name)
            {
                push_whole_link(path, &card.url, target, links);
            }
        }
        Elem::Quote(quote) => {
            // Only the actual reply, never the quoted summary or quoted snapshot.
            if let Some(reply) = &quote.current_content {
                collect(reply, &format!("{path}/currentContent"), links);
            }
        }
        Elem::Forward(record) => {
            for (index, item) in record.items.iter().enumerate() {
                if let Some(content) = &item.content {
                    collect(content, &format!("{path}/items/{index}/content"), links);
                }
            }
        }
        _ => {}
    }
}

fn rich_links(node: &Value, path: &str, links: &mut Vec<BodyLink>) {
    match node["type"].as_str() {
        Some("link") => {
            let mut label = String::new();
            let mut uncertain = false;
            // Classify the full label, including claims split across formatting nodes.
            if let Some(href) = node["href"].as_str()
                && child_nodes(node).all(|child| append_label(child, &mut label, &mut uncertain))
                && let Some(mut target) = classify_body_link(href, &[&label])
            {
                if uncertain && target.activation == BodyLinkActivation::Direct {
                    target.activation = BodyLinkActivation::ConfirmHidden;
                }
                push_whole_link(path, href, target, links);
            }
        }
        Some("doc" | "paragraph" | "heading" | "quote" | "list_item" | "custom_block") => {
            rich_children(node, path, links);
        }
        Some("bullet_list" | "ordered_list") => {
            for (index, item) in child_nodes(node).enumerate() {
                if item["type"] == "list_item" {
                    rich_links(item, &format!("{path}/children/{index}"), links);
                }
            }
        }
        _ => {}
    }
}

fn rich_children(node: &Value, path: &str, links: &mut Vec<BodyLink>) {
    let Some(children) = node["children"].as_array() else {
        return;
    };
    let is_text = |node: &Value| node["type"] == "text";
    let mut index = 0;
    for run in children.chunk_by(|left, right| is_text(left) == is_text(right)) {
        if is_text(&run[0]) {
            rich_text_run(children, index..index + run.len(), path, links);
        } else {
            for (offset, child) in run.iter().enumerate() {
                rich_links(child, &format!("{path}/children/{}", index + offset), links);
            }
        }
        index += run.len();
    }
}

fn rich_text_run(children: &[Value], run: Range<usize>, path: &str, links: &mut Vec<BodyLink>) {
    let mut text = String::new();
    let mut replaced = Vec::new();
    let mut offset = 0;
    let nodes: Vec<_> = children[run.clone()]
        .iter()
        .map(|node| {
            let leaf = node["text"].as_str().unwrap_or_default();
            let start = offset;
            let byte_start = text.len();
            replaced.extend(
                replacement_ranges(leaf, has_spoiler(node))
                    .map(|part| byte_start + part.start..byte_start + part.end),
            );
            offset += utf16_len(leaf);
            text.push_str(leaf);
            start..offset
        })
        .collect();
    // Other inline nodes can interrupt the scan without visibly separating adjacent text.
    let inline_before = run.start > 0 && children[run.start - 1]["type"] != "hard_break";
    let inline_after = children
        .get(run.end)
        .is_some_and(|node| node["type"] != "hard_break");
    for mut link in text_body_links_with_replacements(&text, path, replaced.into_iter()) {
        let Some(range) = link.range else { continue };
        let end = range.start + range.length;
        let first = nodes.partition_point(|node| node.end <= range.start);
        let limit = nodes.partition_point(|node| node.start < end);
        if link.target.activation == BodyLinkActivation::Direct
            && ((inline_before && range.start == 0) || (inline_after && end == offset))
        {
            link.target.activation = BodyLinkActivation::ConfirmHidden;
        }
        for (relative_index, node) in nodes[first..limit].iter().enumerate() {
            let start = range.start.max(node.start);
            let end = end.min(node.end);
            if start < end {
                links.push(BodyLink {
                    path: format!(
                        "{path}/children/{}/text",
                        run.start + first + relative_index
                    ),
                    range: Some(BodyLinkRange {
                        start: start - node.start,
                        length: end - start,
                    }),
                    raw_url: link.raw_url.clone(),
                    target: link.target.clone(),
                });
            }
        }
    }
}

fn utf16_len(text: &str) -> u32 {
    // The entire validated RichDoc is much smaller than u32::MAX bytes.
    u32::try_from(text.encode_utf16().count()).expect("validated RichDoc text limit")
}

fn append_label(node: &Value, label: &mut String, uncertain: &mut bool) -> bool {
    let text = node["text"].as_str().unwrap_or_default();
    match node["type"].as_str() {
        Some("link") => return false,
        Some("text") => append_visible_text(text, has_spoiler(node), label, uncertain),
        Some("hard_break") => label.push('\n'),
        Some("inline_code") => label.push_str(text),
        Some("emoji") if node["key"].as_str().is_some_and(|key| !key.is_empty()) => {
            hide_label_part(label, uncertain);
        }
        Some("mention") if text.is_empty() => {
            if let Some(id) = node["user_id"].as_str().filter(|id| !id.is_empty()) {
                label.push('@');
                append_visible_text(id, false, label, uncertain);
            }
        }
        Some("mention" | "emoji") => append_visible_text(text, false, label, uncertain),
        _ => hide_label_part(label, uncertain),
    }
    true
}

fn hide_label_part(label: &mut String, uncertain: &mut bool) {
    *uncertain = true;
    label.push(' ');
}

fn append_visible_text(text: &str, covered: bool, label: &mut String, uncertain: &mut bool) {
    for (visible, replaced) in text_parts(text, covered) {
        label.push_str(visible);
        if !replaced.is_empty() {
            hide_label_part(label, uncertain);
        }
    }
}

fn has_spoiler(node: &Value) -> bool {
    node["marks"]
        .as_array()
        .is_some_and(|marks| marks.iter().any(|mark| mark["type"] == "spoiler"))
}

fn child_nodes(node: &Value) -> impl Iterator<Item = &Value> {
    node["children"].as_array().into_iter().flatten()
}

fn push_whole_link(path: &str, raw_url: &str, target: BodyLinkTarget, links: &mut Vec<BodyLink>) {
    links.push(BodyLink {
        path: path.into(),
        range: None,
        raw_url: raw_url.into(),
        target,
    });
}
