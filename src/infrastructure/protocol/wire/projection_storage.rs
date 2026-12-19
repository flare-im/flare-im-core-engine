//! Stable JSON forms for previews and message projection receipts.

use serde::{Deserialize, Serialize};

use crate::domain::SeqRange;
use crate::domain::content::policy::preview_storage::{
    PreviewArguments, PreviewInterpolation, PreviewNameOrCount, PreviewStoragePayload,
};
use crate::domain::conversation::MessageProjectionReceipt;

#[derive(Serialize, Deserialize)]
#[serde(remote = "PreviewStoragePayload")]
struct PreviewStoragePayloadJson {
    pub k: String,
    #[serde(default, skip_serializing_if = "PreviewArguments::is_empty")]
    pub a: PreviewArguments,
}

model_json!(PreviewStoragePayload, PreviewStoragePayloadJson);

#[derive(Default, Serialize, Deserialize)]
#[serde(remote = "PreviewArguments", default)]
struct PreviewArgumentsJson {
    #[serde(rename = "d", skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(rename = "e", skip_serializing_if = "Option::is_none")]
    pub emoji: Option<String>,
    #[serde(rename = "ek", skip_serializing_if = "Option::is_none")]
    pub event_kind: Option<String>,
    #[serde(rename = "fb", skip_serializing_if = "Option::is_none")]
    pub fallback: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first: Option<Box<PreviewStoragePayload>>,
    #[serde(rename = "ik", skip_serializing_if = "Option::is_none")]
    pub i18n_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inner: Option<Box<PreviewStoragePayload>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(rename = "m", skip_serializing_if = "Option::is_none")]
    pub motion: Option<bool>,
    #[serde(rename = "n", skip_serializing_if = "Option::is_none")]
    pub name_or_count: Option<PreviewNameOrCount>,
    #[serde(rename = "p", skip_serializing_if = "Option::is_none")]
    pub interpolation: Option<PreviewInterpolation>,
    #[serde(rename = "t", skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(rename = "pv", skip_serializing_if = "Option::is_none")]
    pub localized: Option<std::collections::BTreeMap<String, String>>,
}

model_json!(PreviewArguments, PreviewArgumentsJson);

#[derive(Serialize, Deserialize)]
#[serde(remote = "PreviewNameOrCount", untagged)]
enum PreviewNameOrCountJson {
    Name(String),
    Count(u64),
}

model_json!(PreviewNameOrCount, PreviewNameOrCountJson);

impl Serialize for PreviewInterpolation {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let object: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(&self.0).map_err(serde::ser::Error::custom)?;
        object.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for PreviewInterpolation {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let object = serde_json::Map::<String, serde_json::Value>::deserialize(deserializer)?;
        serde_json::to_string(&object)
            .map(Self)
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "MessageProjectionReceipt", rename_all = "camelCase")]
struct MessageProjectionReceiptJson {
    pub ranges: Vec<SeqRange>,
    pub materialized_seq: u64,
    #[serde(default)]
    pub summary_max_seq: u64,
    #[serde(default)]
    pub summary_unread_credit: u32,
    #[serde(default)]
    pub summary_mention_credit: u32,
}

model_json!(MessageProjectionReceipt, MessageProjectionReceiptJson);

#[cfg(test)]
#[path = "../../../../tests/unit/infrastructure/protocol/wire/projection_storage/tests.rs"]
mod tests;
