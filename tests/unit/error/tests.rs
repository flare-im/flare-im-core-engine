use super::*;

#[test]
fn only_failures_the_link_retries_keep_the_session() {
    for code in [
        ErrorCode::NetworkUnreachable,
        ErrorCode::ConnectionFailed,
        ErrorCode::ConnectionTimeout,
        ErrorCode::ConnectionClosed,
        ErrorCode::ConnectionRefused,
        ErrorCode::NetworkError,
        ErrorCode::NetworkTimeout,
        ErrorCode::NetworkConnectionLost,
        ErrorCode::Overloaded,
        ErrorCode::ServiceUnavailable,
    ] {
        assert!(
            link_keeps_session(&CoreSdkError::localized(code, "x")),
            "{code:?}"
        );
    }
    for code in [
        ErrorCode::AuthenticationFailed,
        ErrorCode::TokenExpired,
        ErrorCode::UpgradeRequired,
        ErrorCode::PermissionDenied,
        ErrorCode::ConfigurationError,
        ErrorCode::NotConnected,
    ] {
        assert!(
            !link_keeps_session(&CoreSdkError::localized(code, "x")),
            "{code:?}"
        );
    }
}

#[test]
fn an_overload_carries_the_retry_wait_clamped_to_a_day() {
    let overloaded = CoreSdkError::localized(ErrorCode::Overloaded, "OVERLOADED");
    assert_eq!(retry_after_ms(&overloaded), None);
    let waiting = retrying_after(overloaded, 1_500);
    assert_eq!(retry_after_ms(&waiting), Some(1_500));
    assert_eq!(waiting.code(), Some(ErrorCode::Overloaded));
    assert_eq!(
        retry_after_ms(&retrying_after(waiting, u64::MAX)),
        Some(MAX_RETRY_AFTER_MS)
    );
}

fn refusal() -> CoreSdkError {
    CoreSdkError::localized(ErrorCode::InvalidParameter, "sdk.example.refused")
}

fn param(error: &CoreSdkError) -> Option<&str> {
    match error {
        CoreSdkError::Localized {
            params: Some(params),
            ..
        } => params.get(REFUSED_MESSAGE_IDS).map(String::as_str),
        _ => None,
    }
}

#[test]
fn an_error_names_the_messages_it_refused_in_order_and_once() {
    let error = refusing_messages(
        refusal(),
        [
            "s-2",
            "6b1f0c2e9a4d4f7e8c3b2a1d0e9f8a7b",
            "s-2",
            "msg:42.a_b",
        ],
    );
    assert_eq!(
        refused_message_ids(&error),
        Some(vec![
            "s-2".to_owned(),
            "6b1f0c2e9a4d4f7e8c3b2a1d0e9f8a7b".to_owned(),
            "msg:42.a_b".to_owned(),
        ])
    );
    assert_eq!(error.code(), Some(ErrorCode::InvalidParameter));
    assert_eq!(error.reason(), "sdk.example.refused");
}

#[test]
fn a_list_it_cannot_name_whole_names_nothing() {
    let too_long = "a".repeat(MAX_REFUSED_MESSAGE_ID_BYTES + 1);
    let too_many: Vec<String> = (0..=MAX_REFUSED_MESSAGE_IDS)
        .map(|i| format!("m{i}"))
        .collect();
    let cases: [&[&str]; 6] = [
        &[],
        &["s-1", ""],
        &["s-1", "a,b"],
        &["s-1", "<b>"],
        &["s-1", "id with space"],
        &["s-1", "\u{7f5c}"],
    ];
    for ids in cases {
        assert_eq!(param(&refusing_messages(refusal(), ids)), None, "{ids:?}");
    }
    assert_eq!(
        param(&refusing_messages(refusal(), [too_long.as_str()])),
        None
    );
    assert_eq!(param(&refusing_messages(refusal(), &too_many)), None);
    let most: Vec<String> = too_many[..MAX_REFUSED_MESSAGE_IDS].to_vec();
    assert_eq!(
        refused_message_ids(&refusing_messages(refusal(), &most)).map(|ids| ids.len()),
        Some(MAX_REFUSED_MESSAGE_IDS)
    );
    let edge = "a".repeat(MAX_REFUSED_MESSAGE_ID_BYTES);
    assert!(refused_message_ids(&refusing_messages(refusal(), [edge.as_str()])).is_some());
    assert!(param(&refusing_messages(CoreSdkError::system("boom"), ["s-1"])).is_none());
}

#[test]
fn only_a_well_formed_param_reads_back() {
    for raw in ["", "s-1,", "s-1,,s-2", "s-1, s-2", "s-1;s-2"] {
        let mut params = std::collections::HashMap::new();
        params.insert(REFUSED_MESSAGE_IDS.to_owned(), raw.to_owned());
        let error = CoreSdkError::Localized {
            code: ErrorCode::InvalidParameter,
            reason: "x".into(),
            details: None,
            params: Some(params),
            timestamp: Default::default(),
        };
        assert_eq!(refused_message_ids(&error), None, "{raw:?}");
    }
    assert_eq!(refused_message_ids(&refusal()), None);
    assert_eq!(refused_message_ids(&CoreSdkError::system("boom")), None);
}
