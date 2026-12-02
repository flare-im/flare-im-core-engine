use super::*;

pub(super) async fn check_awaiting_durable_timeout(st: &mut QueueState) -> Result<()> {
    let ids = st.awaiting_durable.keys().cloned().collect::<Vec<_>>();
    for client_msg_id in ids {
        let Some(awaiting) = st.awaiting_durable.remove(&client_msg_id) else {
            continue;
        };
        let entry = awaiting.entry;
        if !is_deadline_elapsed(awaiting.deadline_ms) {
            st.awaiting_durable.insert(
                entry.client_msg_id.clone(),
                AwaitingDurableAck {
                    entry,
                    deadline_ms: awaiting.deadline_ms,
                },
            );
            continue;
        }

        note_send_congestion(st, "durable_ack_timeout");
        let retries = st
            .retry_count
            .get(&entry.client_msg_id)
            .copied()
            .unwrap_or(0);
        match MessageDeliveryService::decide_timeout_expiry(retries, st.max_retries) {
            RetryDecision::Retry { next_retry_count } => {
                st.metrics.counter_with_labels(
                    "reliable_queue.send_retry_total",
                    &[MetricLabel::new("reason", "durable_ack_timeout")],
                    1,
                );
                st.retry_count
                    .insert(entry.client_msg_id.clone(), next_retry_count);
                dispatch_send_attempt(st, entry, next_retry_count);
            }
            RetryDecision::Fail { reason } => {
                st.metrics.counter_with_labels(
                    "reliable_queue.send_failed_total",
                    &[MetricLabel::new("reason", "durable_ack_timeout")],
                    1,
                );
                mark_send_failed_and_publish(st, &entry, reason).await?;
            }
        }
    }
    Ok(())
}

/// SDK 内补偿：对账 in-flight 与本地消息终态。
///
/// 典型场景：
/// - SendAck 丢失，但下行消息已落库（status>=Sent 且 server_id/seq 已回填）；
/// - 本地消息已被其他路径收敛为 Failed。
///
/// 命中终态时在 SDK 内原子收敛队列，避免前端长期“发送中”。
pub(super) async fn reconcile_in_flight_terminal_states(st: &mut QueueState) -> Result<bool> {
    let ids = st.in_flight.keys().cloned().collect::<Vec<_>>();
    if ids.is_empty() {
        return Ok(false);
    }
    // 批量读取所有 in-flight 对应本地消息，避免每条一次 DB 往返（高在途时抢占 sqlx 连接池）。
    let snapshot_by_id: HashMap<String, DeliveryLocalSnapshot> = st
        .message_store
        .get_by_client_msg_ids(&ids)
        .await?
        .iter()
        .map(|message| {
            (
                message.client_msg_id.clone(),
                DeliveryLocalSnapshot::from(message),
            )
        })
        .collect();
    let mut progressed = false;

    for client_msg_id in ids {
        let Some(in_flight) = st.in_flight.remove(&client_msg_id) else {
            continue;
        };
        let entry = in_flight.entry;
        let local_snapshot = snapshot_by_id
            .get(&entry.client_msg_id)
            .filter(|snapshot| snapshot.conversation_id == entry.conversation_id);

        match MessageDeliveryService::reconcile_in_flight(local_snapshot, &entry.client_msg_id) {
            InFlightReconcileDecision::KeepWaiting => {
                st.in_flight.insert(
                    entry.client_msg_id.clone(),
                    InFlightSend {
                        entry,
                        deadline_ms: in_flight.deadline_ms,
                        sent_at_ms: in_flight.sent_at_ms,
                        send_failed: in_flight.send_failed,
                    },
                );
            }
            InFlightReconcileDecision::MarkFailed { reason } => {
                let _ = st.pending_writer.pop(&entry.client_msg_id).await?;
                st.retry_count.remove(&entry.client_msg_id);
                st.bus.publish(SdkEvent::Message(MessageEvent::SendFailed {
                    client_msg_id: entry.client_msg_id.clone(),
                    reason: reason.to_string(),
                    error: crate::domain::SendFailure::local_reason(reason),
                }));
                progressed = true;
            }
            InFlightReconcileDecision::SynthesizeAck { snapshot } => {
                let _ = st.pending_writer.pop(&entry.client_msg_id).await?;
                st.retry_count.remove(&entry.client_msg_id);
                st.bus.publish(SdkEvent::Message(MessageEvent::SendAck {
                    ack: Box::new(
                        crate::infrastructure::protocol::wire::send_ack::synthetic_ack(
                            &entry.client_msg_id,
                            &snapshot,
                        ),
                    ),
                }));
                progressed = true;
            }
        }
    }

    Ok(progressed)
}

pub(super) async fn reconcile_awaiting_durable_terminal_states(
    st: &mut QueueState,
) -> Result<bool> {
    let ids = st.awaiting_durable.keys().cloned().collect::<Vec<_>>();
    if ids.is_empty() {
        return Ok(false);
    }
    let snapshot_by_id: HashMap<String, DeliveryLocalSnapshot> = st
        .message_store
        .get_by_client_msg_ids(&ids)
        .await?
        .iter()
        .map(|message| {
            (
                message.client_msg_id.clone(),
                DeliveryLocalSnapshot::from(message),
            )
        })
        .collect();
    let mut progressed = false;

    for client_msg_id in ids {
        let Some(awaiting) = st.awaiting_durable.remove(&client_msg_id) else {
            continue;
        };
        let entry = awaiting.entry;
        let local_snapshot = snapshot_by_id
            .get(&entry.client_msg_id)
            .filter(|snapshot| snapshot.conversation_id == entry.conversation_id);

        match MessageDeliveryService::reconcile_in_flight(local_snapshot, &entry.client_msg_id) {
            InFlightReconcileDecision::KeepWaiting => {
                st.awaiting_durable.insert(
                    entry.client_msg_id.clone(),
                    AwaitingDurableAck {
                        entry,
                        deadline_ms: awaiting.deadline_ms,
                    },
                );
            }
            InFlightReconcileDecision::MarkFailed { reason } => {
                let _ = st.pending_writer.pop(&entry.client_msg_id).await?;
                st.retry_count.remove(&entry.client_msg_id);
                st.bus.publish(SdkEvent::Message(MessageEvent::SendFailed {
                    client_msg_id: entry.client_msg_id.clone(),
                    reason: reason.to_string(),
                    error: crate::domain::SendFailure::local_reason(reason),
                }));
                progressed = true;
            }
            InFlightReconcileDecision::SynthesizeAck { snapshot } => {
                let _ = st.pending_writer.pop(&entry.client_msg_id).await?;
                st.retry_count.remove(&entry.client_msg_id);
                st.bus.publish(SdkEvent::Message(MessageEvent::SendAck {
                    ack: Box::new(
                        crate::infrastructure::protocol::wire::send_ack::synthetic_ack(
                            &entry.client_msg_id,
                            &snapshot,
                        ),
                    ),
                }));
                progressed = true;
            }
        }
    }

    Ok(progressed)
}

pub(super) async fn persist_terminal(
    st: &mut QueueState,
    message: IMMessage,
    events: Vec<SdkEvent>,
) -> Result<()> {
    let client_id = message.client_msg_id.clone();
    match st.outgoing.complete_send(&message).await {
        Ok(applied) => {
            st.pending_commits.remove(&client_id);
            st.retry_count.remove(&client_id);
            if applied {
                if !message.server_id.is_empty() {
                    st.bus.notify_committed(std::slice::from_ref(&message));
                }
                for event in events {
                    st.bus.publish(event);
                }
            }
            Ok(())
        }
        Err(error) => {
            warn!(%error, %client_id, "terminal send commit deferred");
            st.pending_commits.insert(client_id, (message, events));
            Err(error)
        }
    }
}

pub(super) async fn retry_pending_commits(st: &mut QueueState) {
    for (_, (message, events)) in std::mem::take(&mut st.pending_commits) {
        let _ = persist_terminal(st, message, events).await;
    }
}

/// Send-to-ack latency above this is logged at warn so a slow send stands out in client logs
/// without a metrics backend; normal sends stay at debug.
const SLOW_SEND_LOG_THRESHOLD_MS: u64 = 1000;

pub(super) fn log_send_latency(client_msg_id: &str, latency_ms: u64, stage: &str) {
    if latency_ms > SLOW_SEND_LOG_THRESHOLD_MS {
        warn!(%client_msg_id, latency_ms, stage, "slow send: ack latency exceeded threshold");
    } else {
        debug!(%client_msg_id, latency_ms, stage, "send ack latency");
    }
}

pub(super) async fn apply_ack_and_publish(
    st: &mut QueueState,
    entry: &PendingSendVo,
    ack: SendAck,
) -> AckApplyResult {
    if crate::infrastructure::protocol::wire::send_ack::durable_accepted_from_ack(&ack).is_some() {
        let latency_ms = now_millis().saturating_sub(entry.enqueued_at_ms);
        st.metrics
            .histogram("reliable_queue.send_ack_latency_ms", latency_ms as f64);
        log_send_latency(&ack.client_msg_id, latency_ms, "durable");
        note_send_success(st);
        let msg = crate::infrastructure::protocol::wire::send_ack::mark_sent_from_ack(
            &entry.message,
            &ack,
        );
        let _ = persist_terminal(
            st,
            msg,
            vec![SdkEvent::Message(MessageEvent::SendAck {
                ack: Box::new(ack),
            })],
        )
        .await;
        return AckApplyResult::Terminal;
    }
    if crate::infrastructure::protocol::wire::send_ack::accepted_from_ack(&ack).is_some() {
        let latency_ms = now_millis().saturating_sub(entry.enqueued_at_ms);
        st.metrics.histogram(
            "reliable_queue.server_accepted_latency_ms",
            latency_ms as f64,
        );
        log_send_latency(&ack.client_msg_id, latency_ms, "accepted");
        note_send_success(st);
        st.bus.publish(SdkEvent::Message(MessageEvent::SendAck {
            ack: Box::new(ack),
        }));
        return AckApplyResult::AwaitDurable;
    }
    if crate::infrastructure::protocol::wire::send_ack::is_retryable_ack_error(&ack) {
        let retries = st.retry_count.get(&ack.client_msg_id).copied().unwrap_or(0);
        if let RetryDecision::Retry { next_retry_count } =
            MessageDeliveryService::decide_retryable_ack_error(retries, st.max_retries)
        {
            schedule_retry_after_backoff(st, entry, &ack, next_retry_count);
            return AckApplyResult::RetryScheduled;
        }
    }
    let failed_msg = MessageDeliveryService::mark_failed(&entry.message);
    let reason = crate::infrastructure::protocol::wire::send_ack::error_message_from_ack(&ack)
        .unwrap_or_else(|| "send ack missing accepted result".to_string());
    let error = crate::infrastructure::protocol::wire::send_ack::send_failure_from_ack(&ack)
        .unwrap_or_else(|| crate::domain::SendFailure::local_reason(&reason));
    let client_msg_id = ack.client_msg_id.clone();
    let events = vec![
        SdkEvent::Message(MessageEvent::SendAck { ack: Box::new(ack) }),
        SdkEvent::Message(MessageEvent::SendFailed {
            client_msg_id,
            reason,
            error,
        }),
    ];
    let _ = persist_terminal(st, failed_msg, events).await;
    AckApplyResult::Terminal
}

pub(super) fn ack_matches_conversation(ack: &SendAck, conversation: &str) -> bool {
    ack.conversation_id == conversation
        || (ack.conversation_id.is_empty()
            && crate::infrastructure::protocol::wire::send_ack::error_message_from_ack(ack)
                .is_some())
}

// A false result suppresses publication of a receipt for another conversation.
pub(super) async fn apply_orphan_durable_ack(st: &mut QueueState, ack: &SendAck) -> Result<bool> {
    let client_msg_id = ack.client_msg_id.trim();
    if client_msg_id.is_empty() {
        return Ok(true);
    }
    let Some(local) = st.message_store.get_by_client_msg_id(client_msg_id).await? else {
        return Ok(true);
    };
    if !ack_matches_conversation(ack, &local.conversation_id) {
        return Ok(false);
    }
    let Some(accepted) =
        crate::infrastructure::protocol::wire::send_ack::durable_accepted_from_ack(ack)
    else {
        return Ok(true);
    };
    if !orphan_durable_ack_should_update(&local, client_msg_id, accepted.conversation_seq) {
        return Ok(true);
    }
    let msg = crate::infrastructure::protocol::wire::send_ack::mark_sent_from_ack(&local, ack);
    if let Err(error) = st.outgoing.complete_send(&msg).await {
        st.pending_commits.insert(
            client_msg_id.to_owned(),
            (
                msg,
                vec![SdkEvent::Message(MessageEvent::SendAck {
                    ack: Box::new(ack.clone()),
                })],
            ),
        );
        return Err(error);
    }
    st.bus.notify_committed(std::slice::from_ref(&msg));
    Ok(true)
}

pub(super) fn orphan_durable_ack_should_update(
    local: &IMMessage,
    client_msg_id: &str,
    ack_seq: u64,
) -> bool {
    let pending_like = local.server_id == client_msg_id
        || local.local_state.is_local
        || local.local_state.sending
        || local.status < MessageStatus::Sent;
    pending_like || local.conversation_seq == 0 || ack_seq > local.conversation_seq
}

#[cfg(all(test, feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[path = "../../../../tests/unit/runtime/reliable_queue/actor/tests.rs"]
mod tests;
