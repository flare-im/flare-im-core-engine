use super::*;
use crate::error::{CoreSdkError, ErrorCode};
use std::sync::Mutex;

fn request(targets: &[&str], merge: bool) -> ForwardMessagesRequest {
    ForwardMessagesRequest {
        target_ids: targets.iter().map(|t| t.to_string()).collect(),
        source_message_ids: vec!["a".into(), "b".into()],
        merge,
        ..Default::default()
    }
}

fn sources() -> Vec<(String, Option<String>)> {
    vec![
        ("a".into(), Some("a".into())),
        ("b".into(), Some("b".into())),
    ]
}

#[tokio::test]
async fn a_failed_send_stops_that_target_and_a_retry_skips_what_went() {
    let sent = Mutex::new(Vec::new());
    let answer = run_forward(
        &request(&["t1", "t2"], false),
        sources(),
        |target, sources| async move { Ok(format!("{target}:{}", sources[0])) },
        |built: String| {
            let fail = built == "t1:a";
            sent.lock().unwrap().push(built);
            async move {
                if fail {
                    Err(CoreSdkError::localized(ErrorCode::NotConnected, "x"))
                } else {
                    Ok(())
                }
            }
        },
    )
    .await;
    assert_eq!(answer.failed_target_ids, vec!["t1".to_string()]);
    assert_eq!(answer.delivered_keys.len(), 2);
    assert_eq!(*sent.lock().unwrap(), vec!["t1:a", "t2:a", "t2:b"]);
}

#[tokio::test]
async fn a_refused_source_sends_nothing() {
    let answer = run_forward(
        &request(&["t1", "t2"], true),
        sources(),
        |_, _| async {
            Err(crate::refusing_messages(
                CoreSdkError::localized(
                    ErrorCode::InvalidParameter,
                    "sdk.message.forward.not_forwardable",
                ),
                ["b"],
            ))
        },
        |_: String| async { panic!("nothing is sent") },
    )
    .await;
    let refusal = answer.refusal.expect("refused");
    assert_eq!(
        answer.failed_target_ids,
        vec!["t1".to_string(), "t2".to_string()]
    );
    assert_eq!(
        refusal.scope,
        crate::domain::message::ForwardRefusalScope::Some
    );
}

#[tokio::test]
async fn a_missing_source_is_refused() {
    let answer = run_forward(
        &request(&["t1"], true),
        vec![("a".into(), Some("a".to_string())), ("b".into(), None)],
        |_, _| async { panic!("nothing is built") },
        |_: String| async { panic!("nothing is sent") },
    )
    .await;
    assert_eq!(answer.refusal.unwrap().message_ids, vec!["b".to_string()]);
}
