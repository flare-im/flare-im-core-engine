//! `message.forward`: builds every forward record of a pick first, then sends them.
//!
//! When Core refuses any source (recalled or deleted, a plugin card that is not forwardable, a
//! message this device does not have), nothing is sent and the answer says whether some or all
//! sources were refused. Otherwise each record is sent in order; a target whose build or send
//! fails gets none of its later records this round, so a retry with the answer's
//! `deliveredKeys` keeps the order.

use std::collections::HashSet;
use std::future::Future;

use crate::domain::message::{
    ForwardMessagesRequest, ForwardMessagesResponse, ForwardRefusal, forward_refusal_scope,
    plan_forward_units,
};
use crate::error::Result;

/// Runs the forward. `sources` are the picked messages in request order, `None` where this device
/// has no such message; `build` is `create_forward(target, merge, title, sources)` and `send`
/// the send of what it built.
pub(crate) async fn run_forward<M, B, BF, S, SF>(
    request: &ForwardMessagesRequest,
    sources: Vec<(String, Option<M>)>,
    build: B,
    send: S,
) -> ForwardMessagesResponse
where
    M: Clone,
    B: Fn(String, Vec<M>) -> BF,
    BF: Future<Output = Result<M>>,
    S: Fn(M) -> SF,
    SF: Future<Output = Result<()>>,
{
    let mut delivered: Vec<String> = request.delivered_keys.clone();
    let source_ids: Vec<String> = sources.iter().map(|(id, _)| id.clone()).collect();
    let units = plan_forward_units(&request.target_ids, &source_ids, request.merge);
    let mut targets: Vec<String> = Vec::new();
    for unit in &units {
        if !targets.contains(&unit.target_id) {
            targets.push(unit.target_id.clone());
        }
    }
    let mut picked: Vec<&String> = Vec::new();
    for id in units.iter().flat_map(|unit| &unit.source_ids) {
        if !picked.contains(&id) {
            picked.push(id);
        }
    }
    let source_count = picked.len();
    let missing: Vec<String> = sources
        .iter()
        .filter(|(id, message)| message.is_none() && source_ids_contains(&units, id))
        .map(|(id, _)| id.clone())
        .collect();
    let message_of = |id: &str| {
        sources
            .iter()
            .find(|(source, _)| source == id)
            .and_then(|(_, message)| message.clone())
    };
    let pending = |delivered: &[String]| -> Vec<String> {
        targets
            .iter()
            .filter(|target| {
                units
                    .iter()
                    .any(|unit| &unit.target_id == *target && !delivered.contains(&unit.key))
            })
            .cloned()
            .collect()
    };
    if !missing.is_empty() {
        return ForwardMessagesResponse {
            failed_target_ids: pending(&delivered),
            refusal: Some(ForwardRefusal {
                scope: forward_refusal_scope(&missing, source_count),
                message_ids: missing,
            }),
            delivered_keys: delivered,
        };
    }

    let mut failed: HashSet<String> = HashSet::new();
    let mut built: Vec<(usize, M)> = Vec::new();
    let mut refused: Vec<String> = Vec::new();
    let mut refused_in: Option<String> = None;
    for (index, unit) in units.iter().enumerate() {
        // Every target's records carry the same sources: one target's refusals name all of them.
        if refused_in.as_ref().is_some_and(|target| target != &unit.target_id) {
            break;
        }
        if delivered.contains(&unit.key) || failed.contains(&unit.target_id) {
            continue;
        }
        let messages = unit.source_ids.iter().filter_map(|id| message_of(id)).collect();
        match build(unit.target_id.clone(), messages).await {
            Ok(message) => built.push((index, message)),
            Err(error) => match crate::refused_message_ids(&error) {
                Some(ids) if error.code() == Some(crate::error::ErrorCode::InvalidParameter) => {
                    refused_in.get_or_insert_with(|| unit.target_id.clone());
                    for id in ids {
                        if !refused.contains(&id) {
                            refused.push(id);
                        }
                    }
                }
                _ => {
                    tracing::warn!(target = "flare_sdk.forward", target_id = %unit.target_id, %error, "forward build failed");
                    failed.insert(unit.target_id.clone());
                }
            },
        }
    }
    if refused_in.is_some() {
        return ForwardMessagesResponse {
            failed_target_ids: pending(&delivered),
            refusal: Some(ForwardRefusal {
                scope: forward_refusal_scope(&refused, source_count),
                message_ids: refused,
            }),
            delivered_keys: delivered,
        };
    }
    for (index, message) in built {
        let unit = &units[index];
        if failed.contains(&unit.target_id) {
            continue;
        }
        match send(message).await {
            Ok(()) => delivered.push(unit.key.clone()),
            Err(error) => {
                tracing::warn!(target = "flare_sdk.forward", target_id = %unit.target_id, %error, "forward send failed");
                failed.insert(unit.target_id.clone());
            }
        }
    }
    ForwardMessagesResponse {
        failed_target_ids: targets.into_iter().filter(|target| failed.contains(target)).collect(),
        delivered_keys: delivered,
        refusal: None,
    }
}

fn source_ids_contains(units: &[crate::domain::message::ForwardUnit], id: &str) -> bool {
    units.iter().any(|unit| unit.source_ids.iter().any(|source| source == id))
}

#[cfg(test)]
mod tests {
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
        vec![("a".into(), Some("a".into())), ("b".into(), Some("b".into()))]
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
                    CoreSdkError::localized(ErrorCode::InvalidParameter, "sdk.message.forward.not_forwardable"),
                    ["b"],
                ))
            },
            |_: String| async { panic!("nothing is sent") },
        )
        .await;
        let refusal = answer.refusal.expect("refused");
        assert_eq!(answer.failed_target_ids, vec!["t1".to_string(), "t2".to_string()]);
        assert_eq!(refusal.scope, crate::domain::message::ForwardRefusalScope::Some);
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
}
