use super::elem_search_text;
use crate::domain::Elem;
use crate::domain::content::model::message_elem::{CustomElem, PLUGIN_MESSAGE_CARD_TYPE};

fn custom(kind: &str, description: &str, payload: &[u8]) -> Elem {
    Elem::Custom(CustomElem {
        r#type: kind.into(),
        description: description.into(),
        payload: payload.to_vec(),
        metadata: Default::default(),
    })
}

#[test]
fn card_search_uses_only_public_envelope_text_and_keeps_type_matches() {
    let payload = br#"{"pluginId":"demo","contributionId":"demo.card","schemaVersion":1,
        "displayName":"Example","summary":"  G3Note-B  ","payload":{"detail":"unlisted"}}"#;
    let card = custom(PLUGIN_MESSAGE_CARD_TYPE, "", payload);
    assert_eq!(
        elem_search_text(&card).unwrap(),
        format!("{PLUGIN_MESSAGE_CARD_TYPE} [Example] G3Note-B")
    );
    let ordinary = custom("demo.custom", " caption ", payload);
    assert_eq!(elem_search_text(&ordinary).unwrap(), "demo.custom caption");
}

#[test]
fn card_search_ignores_invalid_envelopes_and_keeps_the_description() {
    let invalid = custom(
        PLUGIN_MESSAGE_CARD_TYPE,
        "caption",
        br#"{"summary":"unlisted"}"#,
    );
    assert_eq!(
        elem_search_text(&invalid).unwrap(),
        format!("{PLUGIN_MESSAGE_CARD_TYPE} caption")
    );
}
