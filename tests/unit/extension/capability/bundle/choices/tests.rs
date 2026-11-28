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
    assert_eq!(
        request["arguments"],
        json!({"amount": 1, "messageId": "m1"})
    );
    assert_eq!(
        request["conversation"],
        json!({"id": "g1", "type": "group"})
    );
    let form = BundlePlace {
        presentation: BridgePresentation::ComposerForm,
        payload: None,
        ..place
    };
    assert_eq!(
        open_request(&form)["arguments"],
        json!({"conversationId": "g1"})
    );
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
