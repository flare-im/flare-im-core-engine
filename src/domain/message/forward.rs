//! Forwarding picked messages to several conversations: which forward records go out, and how a
//! retry of the same pick skips what already went.
//!
//! A merged forward is one record per target carrying every source; a one-by-one forward is one
//! record per source per target (Core's `create_forward` takes exactly one source when `merge` is
//! false). Sources keep the order given (the timeline's).

use serde::{Deserialize, Serialize};

/// `message.forward` request.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForwardMessagesRequest {
    /// Conversations to forward to, in the order they are served.
    pub target_ids: Vec<String>,
    /// The picked messages (client or server ids), in the order they go out.
    pub source_message_ids: Vec<String>,
    #[serde(default)]
    pub merge: bool,
    /// Title of a merged record; empty lets the kit name it.
    #[serde(default)]
    pub forward_title: String,
    /// `deliveredKeys` of an earlier answer for the same pick: those forwards are not sent again.
    #[serde(default)]
    pub delivered_keys: Vec<String>,
}

/// Whether Core refused some of the picked messages (the rest could go) or all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum ForwardRefusalScope {
    Some,
    All,
}

/// Core refused the forward; nothing was sent this round.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForwardRefusal {
    pub scope: ForwardRefusalScope,
    /// The refused sources as Core names them (server id, else client id).
    pub message_ids: Vec<String>,
}

/// `message.forward` answer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForwardMessagesResponse {
    /// Targets that did not get every forward, in request order.
    pub failed_target_ids: Vec<String>,
    /// Every forward of this pick sent so far (the request's plus this round's); pass back to retry.
    pub delivered_keys: Vec<String>,
    /// Set when Core refused some or all sources.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal: Option<ForwardRefusal>,
}

/// One forward record: one `create_forward` and its send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardUnit {
    pub target_id: String,
    pub source_ids: Vec<String>,
    /// Identity of the unit within the pick, for [`ForwardMessagesRequest::delivered_keys`].
    pub key: String,
}

fn distinct(ids: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in ids.iter().map(|id| id.trim()).filter(|id| !id.is_empty()) {
        if !out.iter().any(|seen| seen == id) {
            out.push(id.to_owned());
        }
    }
    out
}

/// The forward records for `sources` to each target: one merged record per target, or one per
/// source. Empty and repeated ids are dropped.
pub fn plan_forward_units(targets: &[String], sources: &[String], merge: bool) -> Vec<ForwardUnit> {
    let sources = distinct(sources);
    if sources.is_empty() {
        return Vec::new();
    }
    let mode = if merge { "merged" } else { "single" };
    let unit = |target: &str, source_ids: Vec<String>| ForwardUnit {
        key: std::iter::once(target)
            .chain(std::iter::once(mode))
            .chain(source_ids.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join("\u{1}"),
        target_id: target.to_owned(),
        source_ids,
    };
    distinct(targets)
        .iter()
        .flat_map(|target| {
            if merge {
                vec![unit(target, sources.clone())]
            } else {
                sources.iter().map(|source| unit(target, vec![source.clone()])).collect()
            }
        })
        .collect()
}

/// `all` when Core refused every one of `source_count` sources or did not say which.
pub fn forward_refusal_scope(refused: &[String], source_count: usize) -> ForwardRefusalScope {
    if refused.is_empty() || refused.len() >= source_count {
        ForwardRefusalScope::All
    } else {
        ForwardRefusalScope::Some
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    #[test]
    fn merged_is_one_unit_per_target_and_single_one_per_source() {
        let merged = plan_forward_units(&ids(&["t1", "t2", "t1"]), &ids(&["a", "b", "a", ""]), true);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].source_ids, ids(&["a", "b"]));
        let single = plan_forward_units(&ids(&["t1"]), &ids(&["a", "b"]), false);
        assert_eq!(single.len(), 2);
        assert_ne!(single[0].key, single[1].key);
        assert!(plan_forward_units(&ids(&["t1"]), &[], true).is_empty());
    }

    #[test]
    fn refusal_scope() {
        assert_eq!(forward_refusal_scope(&ids(&["a"]), 2), ForwardRefusalScope::Some);
        assert_eq!(forward_refusal_scope(&ids(&["a", "b"]), 2), ForwardRefusalScope::All);
        assert_eq!(forward_refusal_scope(&[], 2), ForwardRefusalScope::All);
    }
}
