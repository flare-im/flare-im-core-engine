//! Where a plugin contribution opens on this device, as one rule for every
//! host: the `plugin_bundle_open` request of a page, a card's detail or a
//! "+" form ([`open_request`]), the contributions that open declaratively
//! from now on because the catalog serves no bundle for them
//! ([`BundleChoices`]), and the idle prefetch on an unmetered network.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use flare_im_plugin_protocol::bridge::BridgePresentation;
use serde::Deserialize;
use serde_json::{Map, Value, json};

/// How long the app stays idle on an unmetered network before entry bundles
/// are fetched ahead.
pub const BUNDLE_PREFETCH_IDLE: Duration = Duration::from_secs(10);
/// A card payload larger than this stays out of its detail's arguments (the
/// engine bounds arguments at 16 KiB).
const DETAIL_PAYLOAD_MAX_BYTES: usize = 8 * 1024;

/// `plugin_bundle_open_request`: the place a contribution would open.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BundlePlace {
    pub presentation: BridgePresentation,
    pub plugin_id: String,
    pub contribution_id: String,
    #[serde(default)]
    pub route: Option<String>,
    /// A page's own arguments.
    #[serde(default)]
    pub arguments: Option<Map<String, Value>>,
    #[serde(default)]
    pub conversation_id: Option<String>,
    /// `single` or `group`.
    #[serde(default)]
    pub conversation_type: Option<String>,
    pub locale: String,
    /// A detail's card message.
    #[serde(default)]
    pub message_id: Option<String>,
    /// A detail's card payload.
    #[serde(default)]
    pub payload: Option<Map<String, Value>>,
}

fn non_blank(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|v| !v.trim().is_empty())
}

/// The `plugin_bundle_open` request (without the host's `theme` and
/// `hostOrigin`) of `place`: a page passes its arguments, a detail its card's
/// payload (when small) with the card's `messageId`, a "+" form its
/// conversation.
pub fn open_request(place: &BundlePlace) -> Value {
    let arguments = match place.presentation {
        BridgePresentation::Page => place.arguments.clone().unwrap_or_default(),
        BridgePresentation::Detail => {
            let mut arguments = place
                .payload
                .clone()
                .filter(|p| Value::Object(p.clone()).to_string().len() <= DETAIL_PAYLOAD_MAX_BYTES)
                .unwrap_or_default();
            arguments.remove("messageId");
            if let Some(id) = non_blank(&place.message_id) {
                arguments.insert("messageId".into(), json!(id));
            }
            arguments
        }
        BridgePresentation::ComposerForm => non_blank(&place.conversation_id)
            .map(|id| Map::from_iter([("conversationId".to_owned(), json!(id))]))
            .unwrap_or_default(),
    };
    let mut request = json!({
        "pluginId": place.plugin_id,
        "contributionId": place.contribution_id,
        "presentation": place.presentation,
        "locale": place.locale,
    });
    if let Some(route) = non_blank(&place.route) {
        request["route"] = json!(route);
    }
    if !arguments.is_empty() {
        request["arguments"] = Value::Object(arguments);
    }
    if let Some(id) = non_blank(&place.conversation_id) {
        let kind = if place.conversation_type.as_deref() == Some("group") { "group" } else { "single" };
        request["conversation"] = json!({ "id": id, "type": kind });
    }
    request
}

/// Whether a fallback `reason` means the catalog serves no bundle for that
/// contribution on this device, rather than a failure worth trying again.
pub fn declarative_reason(reason: &str) -> bool {
    matches!(reason, "not_offered" | "unsupported")
}

/// What this client learned about bundles until the catalog may have changed
/// (a catalog invalidation, the session's end).
#[derive(Default)]
pub struct BundleChoices {
    declarative: Mutex<HashSet<(String, String)>>,
    prefetch_round: AtomicU64,
}

impl BundleChoices {
    pub fn is_declarative(&self, plugin_id: &str, contribution_id: &str) -> bool {
        self.declarative
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&(plugin_id.to_owned(), contribution_id.to_owned()))
    }

    /// A bundle fell back for `reason`; whether it opens declaratively from
    /// now on.
    pub fn fell_back(&self, plugin_id: &str, contribution_id: &str, reason: &str) -> bool {
        let declarative = declarative_reason(reason);
        if declarative {
            self.declarative
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert((plugin_id.to_owned(), contribution_id.to_owned()));
        }
        declarative
    }

    pub fn forget(&self) {
        self.declarative.lock().unwrap_or_else(PoisonError::into_inner).clear();
        self.prefetch_round.fetch_add(1, Ordering::Relaxed);
    }

    /// Start a prefetch round; an earlier one still idling is superseded.
    pub fn next_prefetch_round(&self) -> u64 {
        self.prefetch_round.fetch_add(1, Ordering::Relaxed) + 1
    }

    pub fn is_prefetch_round(&self, round: u64) -> bool {
        self.prefetch_round.load(Ordering::Relaxed) == round
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_detail_carries_its_card_and_a_form_its_conversation() {
        let place: BundlePlace = serde_json::from_value(json!({
            "presentation": "detail", "pluginId": "p", "contributionId": "c", "locale": "en",
            "conversationId": "g1", "conversationType": "group", "messageId": "m1",
            "payload": {"amount": 1, "messageId": "forged"}
        }))
        .unwrap();
        let request = open_request(&place);
        assert_eq!(request["arguments"], json!({"amount": 1, "messageId": "m1"}));
        assert_eq!(request["conversation"], json!({"id": "g1", "type": "group"}));
        let form = BundlePlace { presentation: BridgePresentation::ComposerForm, payload: None, ..place };
        assert_eq!(open_request(&form)["arguments"], json!({"conversationId": "g1"}));
    }

    #[test]
    fn only_plain_refusals_are_remembered() {
        let choices = BundleChoices::default();
        assert!(!choices.fell_back("p", "c", "crashed"));
        assert!(choices.fell_back("p", "c", "not_offered"));
        assert!(choices.is_declarative("p", "c"));
        choices.forget();
        assert!(!choices.is_declarative("p", "c"));
    }
}
