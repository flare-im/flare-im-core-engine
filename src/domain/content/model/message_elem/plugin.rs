use serde::Deserialize;
use serde_json::{Map, Value};

/// Card type of the generic plugin card envelope (APP_CARD only).
pub(crate) const PLUGIN_MESSAGE_CARD_TYPE: &str = "flare.plugin.message.v1";
/// Placeholder reason of content the SDK does not render as what it claims to be.
pub(crate) const UNSUPPORTED_CONTENT_REASON: &str = "unsupported";
/// Most bytes of a plugin card envelope the SDK reads.
pub(crate) const MAX_PLUGIN_CARD_ENVELOPE_BYTES: usize = 65536;

/// The plugin card envelope in `payload` when it is a valid one: at most
/// [`MAX_PLUGIN_CARD_ENVELOPE_BYTES`] of JSON that reads as a
/// [`PluginMessage`](flare_im_plugin_protocol::ui::PluginMessage) and passes its validation.
///
/// Every other plugin message reaches the SDK as a `serde_json::Value` (a presentation request,
/// an operation result), so the envelope is read into one too and only then into its type: the
/// type keeps one deserializer in the binary instead of one per input form. The read refuses
/// what reading the bytes straight into the type refused, an object that repeats a key, and
/// like every value the SDK reads ([`crate::json`]) it reads the envelope from an object only.
pub(crate) fn plugin_card_envelope(
    payload: &[u8],
) -> Option<flare_im_plugin_protocol::ui::PluginMessage> {
    if payload.len() > MAX_PLUGIN_CARD_ENVELOPE_BYTES {
        return None;
    }
    let EnvelopeJson(value) = serde_json::from_slice(payload).ok()?;
    crate::domain::content::policy::json::from_value::<flare_im_plugin_protocol::ui::PluginMessage>(
        value,
    )
    .ok()
    .filter(|message| message.validate().is_ok())
}

/// A card envelope's JSON as a `Value`, refusing an object that repeats a key: a typed read
/// refuses a repeated field, a `Value` would keep the last one. Nested values (the card's own
/// `payload`) are plain `Value`s, as they were in the typed read.
struct EnvelopeJson(Value);

impl<'de> Deserialize<'de> for EnvelopeJson {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Envelope;
        impl<'de> serde::de::Visitor<'de> for Envelope {
            type Value = Value;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a plugin card envelope")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Value, A::Error> {
                let mut object = Map::new();
                while let Some(key) = map.next_key::<String>()? {
                    let value = map.next_value::<Value>()?;
                    if object.insert(key, value).is_some() {
                        return Err(serde::de::Error::custom("repeated key"));
                    }
                }
                Ok(Value::Object(object))
            }
        }
        deserializer.deserialize_any(Envelope).map(EnvelopeJson)
    }
}
