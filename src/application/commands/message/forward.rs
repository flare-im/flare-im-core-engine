//! `message.forward`: builds every forward record of a pick first, then sends them.
//!
//! When Core refuses any source (recalled or deleted, a plugin card that is not forwardable, a
//! message this device does not have), nothing is sent and the answer says whether some or all
//! sources were refused. Otherwise each record is sent in order; a target whose build or send
//! fails gets none of its later records this round, so a retry with the answer's
//! `deliveredKeys` keeps the order.

use super::{draft::Draft, operations::MessageCommands};
use crate::application::queries::message::message_view::MessageQueries;
use crate::error::{ErrorCode, Result};
use std::collections::{HashMap, HashSet};
use std::future::Future;

use crate::domain::message::{
    ForwardMessagesRequest, ForwardMessagesResponse, ForwardRefusal, ForwardUnit,
    forward_refusal_scope, plan_forward_units,
};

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
    let mut seen_targets = HashSet::new();
    let targets: Vec<String> = units
        .iter()
        .map(|unit| &unit.target_id)
        .filter(|target| seen_targets.insert(*target))
        .cloned()
        .collect();
    let selected_sources: HashSet<&str> = units
        .iter()
        .flat_map(|unit| unit.source_ids.iter().map(String::as_str))
        .collect();
    let missing: Vec<String> = sources
        .iter()
        .filter(|(id, message)| message.is_none() && selected_sources.contains(id.as_str()))
        .map(|(id, _)| id.clone())
        .collect();
    if !missing.is_empty() {
        return refused_forward(&units, targets, delivered, missing, selected_sources.len());
    }
    let mut messages_by_id = HashMap::with_capacity(sources.len());
    for (id, message) in &sources {
        messages_by_id.entry(id.as_str()).or_insert(message);
    }

    let mut failed: HashSet<String> = HashSet::new();
    let mut built: Vec<(usize, M)> = Vec::new();
    let mut refused: Vec<String> = Vec::new();
    let mut refused_in: Option<String> = None;
    for (index, unit) in units.iter().enumerate() {
        // Every target's records carry the same sources: one target's refusals name all of them.
        if refused_in
            .as_ref()
            .is_some_and(|target| target != &unit.target_id)
        {
            break;
        }
        if delivered.contains(&unit.key) || failed.contains(&unit.target_id) {
            continue;
        }
        let messages = unit
            .source_ids
            .iter()
            .filter_map(|id| messages_by_id.get(id.as_str())?.as_ref().cloned())
            .collect();
        let error = match build(unit.target_id.clone(), messages).await {
            Ok(message) => {
                built.push((index, message));
                continue;
            }
            Err(error) => error,
        };
        if let Some(ids) = crate::refused_message_ids(&error)
            && error.code() == Some(ErrorCode::InvalidParameter)
        {
            refused_in.get_or_insert_with(|| unit.target_id.clone());
            for id in ids {
                if !refused.contains(&id) {
                    refused.push(id);
                }
            }
        } else {
            tracing::warn!(target = "flare_sdk.forward", target_id = %unit.target_id, %error, "forward build failed");
            failed.insert(unit.target_id.clone());
        }
    }
    if refused_in.is_some() {
        return refused_forward(&units, targets, delivered, refused, selected_sources.len());
    }
    send_forward_units(&units, built, send, &mut failed, &mut delivered).await;
    ForwardMessagesResponse {
        failed_target_ids: targets
            .into_iter()
            .filter(|target| failed.contains(target))
            .collect(),
        delivered_keys: delivered,
        refusal: None,
    }
}

fn refused_forward(
    units: &[ForwardUnit],
    targets: Vec<String>,
    delivered_keys: Vec<String>,
    message_ids: Vec<String>,
    selected_source_count: usize,
) -> ForwardMessagesResponse {
    let delivered: HashSet<&str> = delivered_keys.iter().map(String::as_str).collect();
    let pending: HashSet<&str> = units
        .iter()
        .filter(|unit| !delivered.contains(unit.key.as_str()))
        .map(|unit| unit.target_id.as_str())
        .collect();
    ForwardMessagesResponse {
        failed_target_ids: targets
            .into_iter()
            .filter(|target| pending.contains(target.as_str()))
            .collect(),
        refusal: Some(ForwardRefusal {
            scope: forward_refusal_scope(&message_ids, selected_source_count),
            message_ids,
        }),
        delivered_keys,
    }
}

async fn send_forward_units<M, S, SF>(
    units: &[ForwardUnit],
    built: Vec<(usize, M)>,
    send: S,
    failed: &mut HashSet<String>,
    delivered: &mut Vec<String>,
) where
    S: Fn(M) -> SF,
    SF: Future<Output = Result<()>>,
{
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
}

#[cfg(test)]
#[path = "../../../../tests/unit/application/commands/message/forward/tests.rs"]
mod tests;

impl MessageCommands {
    /// `message.forward`: sends the picked messages to each target, merged into one record per
    /// target or one record per message, and answers what did not go
    /// ([`crate::domain::message::ForwardMessagesResponse`]). Nothing is sent when Core refuses
    /// any source; a retry passes the answer's `deliveredKeys` back and skips what went.
    pub(crate) async fn forward(
        &self,
        request: crate::domain::message::ForwardMessagesRequest,
        builder: &Draft,
        queries: &MessageQueries,
    ) -> Result<crate::domain::message::ForwardMessagesResponse> {
        let mut sources = Vec::with_capacity(request.source_message_ids.len());
        for id in &request.source_message_ids {
            sources.push((id.clone(), queries.get(id).await?.value));
        }
        let (merge, title) = (request.merge, request.forward_title.as_str());
        let answer = run_forward(
            &request,
            sources,
            |target, sources| async move {
                builder.create_forward(&target, merge, title, sources).await
            },
            |message| async move { self.send(message).await.map(|_| ()) },
        )
        .await;
        Ok(answer)
    }
}
