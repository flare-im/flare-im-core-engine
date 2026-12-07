use super::*;

pub(super) async fn mark_send_failed_and_publish(
    st: &mut QueueState,
    entry: &PendingSendVo,
    reason: &str,
) -> Result<()> {
    let message = MessageDeliveryService::mark_failed(&entry.message);
    let event = SdkEvent::Message(MessageEvent::SendFailed {
        client_msg_id: entry.client_msg_id.clone(),
        reason: reason.to_string(),
        error: crate::domain::SendFailure::local_reason(reason),
    });
    persist_terminal(st, message, vec![event]).await
}

pub(super) fn dispatch_send_attempt(st: &mut QueueState, entry: PendingSendVo, retries: u32) {
    st.metrics.counter_with_labels(
        "reliable_queue.send_attempt_total",
        &[MetricLabel::new("retry", retries.to_string())],
        1,
    );
    let client_msg_id = entry.client_msg_id.clone();
    st.in_flight.insert(
        client_msg_id,
        InFlightSend {
            entry: entry.clone(),
            deadline_ms: deadline_after(st.timeout_duration),
            sent_at_ms: now_millis(),
            send_failed: false,
        },
    );

    debug!(client_msg_id = %entry.client_msg_id, retries, "reliable queue dispatching send attempt");
    // 派发顺序就是写出顺序：`try_send_next` 按入队先后派发，写出任务按收到的先后写。
    let generation = *st.dispatch_generation.borrow();
    let job = SendJob {
        entry,
        retries,
        generation,
    };
    // 只有重试走得到这里：首次派发在 `try_send_next` 里先看了空位，这个队列又只有 actor 写。
    // 重试的条目已经派发过，排序不受影响；它留在 in_flight，到期再走超时路径重发或判失败。
    if matches!(
        st.writer_tx.try_send(job),
        Err(mpsc::error::TrySendError::Full(_))
    ) {
        note_writer_full(st);
    }
}

/// 写出队列满：计数，并限频告警。
pub(super) fn note_writer_full(st: &mut QueueState) {
    st.metrics.counter("reliable_queue.writer_full_total", 1);
    let now = now_millis();
    if now.saturating_sub(st.writer_full_warned_at_ms) >= WRITER_FULL_WARN_INTERVAL_MS {
        st.writer_full_warned_at_ms = now;
        warn!(
            in_flight = st.in_flight.len(),
            "reliable queue writer is full, holding sends"
        );
    }
}

/// 新连接上整体重发、登录清空：之前派发、还没写出的帧作废，正在写的那条也放弃。
pub(super) fn bump_dispatch_generation(st: &QueueState) {
    st.dispatch_generation
        .send_modify(|generation| *generation = generation.wrapping_add(1));
}

/// 唯一的写出任务：严格按派发顺序把帧写到连接上，写完一条（交给传输层）再写下一条；回执照旧异步回来，
/// 不在这里等。写出结果回流给 actor，由它统一处理重试与失败。
pub(super) async fn run_writer(
    sender: Arc<PacketSender>,
    command_tx: mpsc::Sender<QueueCommand>,
    mut jobs: mpsc::Receiver<SendJob>,
    mut generation: watch::Receiver<u64>,
) {
    while let Some(job) = jobs.recv().await {
        if job.generation != *generation.borrow_and_update() {
            // 旧连接上派发的：新连接上已按入队顺序重新派发。
            continue;
        }
        let result = tokio::select! {
            result = do_send_one(&sender, &job.entry) => result,
            changed = generation.changed() => {
                if changed.is_err() {
                    return;
                }
                // 写到一半连接换了：这次作废，新连接上的重发已经排在后面。
                continue;
            }
        };
        debug!(
            client_msg_id = %job.entry.client_msg_id,
            ok = result.is_ok(),
            "reliable queue send attempt finished"
        );
        if command_tx
            .send(QueueCommand::SendAttemptFinished {
                entry: Box::new(job.entry),
                retries: job.retries,
                result,
            })
            .await
            .is_err()
        {
            return;
        }
    }
}

pub(super) async fn handle_send_attempt_finished(
    st: &mut QueueState,
    entry: PendingSendVo,
    retries: u32,
    result: Result<()>,
) -> Result<()> {
    if result.is_ok() {
        return Ok(());
    }
    let current_retries = st
        .retry_count
        .get(&entry.client_msg_id)
        .copied()
        .unwrap_or(0);
    if current_retries != retries {
        return Ok(());
    }
    let Some(in_flight) = st.in_flight.remove(&entry.client_msg_id) else {
        return Ok(());
    };
    let entry = in_flight.entry;
    let Err(error) = result else {
        return Ok(());
    };
    if st.paused_since_ms.is_some() {
        // 链路正不可用：这次没发出去不怪这条消息，不计重试；恢复时随在途条目一起重发。
        debug!(%error, client_msg_id = %entry.client_msg_id, "send attempt failed while the link is paused; resending on resume");
        st.in_flight.insert(
            entry.client_msg_id.clone(),
            InFlightSend {
                entry,
                deadline_ms: deadline_after(st.timeout_duration),
                sent_at_ms: now_millis(),
                send_failed: true,
            },
        );
        return Ok(());
    }
    note_send_congestion(st, "send_error");
    match MessageDeliveryService::decide_send_attempt_failure(retries, st.max_retries) {
        RetryDecision::Retry { next_retry_count } => {
            st.metrics.counter("reliable_queue.send_retry_total", 1);
            st.retry_count
                .insert(entry.client_msg_id.clone(), next_retry_count);
            warn!(
                %error,
                client_msg_id = %entry.client_msg_id,
                retries = next_retry_count,
                "send attempt failed, keep entry in pending queue for retry"
            );
            st.in_flight.insert(
                entry.client_msg_id.clone(),
                InFlightSend {
                    entry,
                    deadline_ms: deadline_after(st.timeout_duration),
                    sent_at_ms: now_millis(),
                    send_failed: true,
                },
            );
        }
        RetryDecision::Fail { reason } => {
            st.metrics.counter("reliable_queue.send_failed_total", 1);
            mark_send_failed_and_publish(st, &entry, reason).await?;
            try_send_next(st).await?;
        }
    }
    Ok(())
}

pub(super) async fn try_send_next(st: &mut QueueState) -> Result<()> {
    if st.paused_since_ms.is_some() {
        // 链路不可用：消息已持久化并乐观上屏，等恢复后再派发。
        return Ok(());
    }
    loop {
        let current_limit = st.adaptive_window.current();
        let available = current_limit.saturating_sub(st.in_flight.len() + st.pending_commits.len());
        if available == 0 {
            debug!(
                window = current_limit,
                in_flight = st.in_flight.len(),
                awaiting_durable = st.awaiting_durable.len(),
                "reliable queue window full; nothing dispatched"
            );
            return Ok(());
        }
        let mut excluded = st.in_flight.keys().cloned().collect::<Vec<_>>();
        excluded.extend(st.awaiting_durable.keys().cloned());
        excluded.extend(st.retry_backoff.keys().cloned());
        excluded.extend(st.pending_commits.keys().cloned());
        let entries = st
            .pending_reader
            .list_oldest_excluding(&excluded, available)
            .await?;
        if entries.is_empty() {
            debug!(
                window = current_limit,
                in_flight = st.in_flight.len(),
                awaiting_durable = st.awaiting_durable.len(),
                available,
                "reliable queue found no dispatchable pending entry"
            );
            return Ok(());
        }
        debug!(
            window = current_limit,
            in_flight = st.in_flight.len(),
            picked = entries.len(),
            "reliable queue picked pending entries"
        );

        let connected_user_id = st.current_user_id.read().await.clone();
        let local_snapshots = pending_delivery_snapshots(st.message_store.as_ref(), &entries).await;

        let mut made_progress = false;
        for entry in entries {
            if st.in_flight.len() >= st.adaptive_window.current() {
                return Ok(());
            }
            let retries = st
                .retry_count
                .get(&entry.client_msg_id)
                .copied()
                .unwrap_or(0);
            let local_snapshot = local_snapshots.get(&entry.client_msg_id);
            match MessageDeliveryService::decide_pending_dispatch(
                &connected_user_id,
                &entry.client_msg_id,
                &entry.message.sender_id,
                local_snapshot,
                retries,
                st.max_retries,
            ) {
                PendingDispatchDecision::DropAsCrossAccount { reason } => {
                    debug!(
                        client_msg_id = %entry.client_msg_id,
                        sender_id = %entry.message.sender_id,
                        connected_user_id = %connected_user_id,
                        "reliable queue: drop cross-account pending entry"
                    );
                    mark_send_failed_and_publish(st, &entry, reason).await?;
                    made_progress = true;
                    continue;
                }
                PendingDispatchDecision::DropAsTerminal => {
                    debug!(
                        client_msg_id = %entry.client_msg_id,
                        "reliable queue: drop stale pending entry"
                    );
                    st.pending_writer.pop(&entry.client_msg_id).await?;
                    st.retry_count.remove(&entry.client_msg_id);
                    made_progress = true;
                    continue;
                }
                PendingDispatchDecision::FailMaxRetries { reason } => {
                    mark_send_failed_and_publish(st, &entry, reason).await?;
                    made_progress = true;
                    continue;
                }
                PendingDispatchDecision::SendNow => {}
            }
            if st.writer_tx.capacity() == 0 {
                // 写出任务跟不上：这条和后面的都留在 pending，下一轮仍从最老的取，所以不会乱序。
                // 定时检查每秒都走到这里，所以就算没有回执也会接着发。
                note_writer_full(st);
                return Ok(());
            }
            dispatch_send_attempt(st, entry, retries);
            made_progress = true;
        }
        if !made_progress {
            return Ok(());
        }
    }
}

async fn pending_delivery_snapshots(
    store: &dyn MessageStore,
    entries: &[PendingSendVo],
) -> HashMap<String, DeliveryLocalSnapshot> {
    let entry_ids = entries
        .iter()
        .map(|entry| entry.client_msg_id.clone())
        .collect::<Vec<_>>();
    match store.get_by_client_msg_ids(&entry_ids).await {
        Ok(messages) => messages
            .iter()
            .map(|message| {
                (
                    message.client_msg_id.clone(),
                    DeliveryLocalSnapshot::from(message),
                )
            })
            .collect::<HashMap<_, _>>(),
        Err(error) => {
            warn!(%error, "batch load local messages for pending dispatch failed");
            HashMap::new()
        }
    }
}

pub(super) async fn do_send_one(sender: &PacketSender, entry: &PendingSendVo) -> Result<()> {
    let proto = entry.message.to_proto();
    sender.send_message(&proto, Duration::from_secs(15)).await
}

/// 服务端暂时性拒绝（见 [`crate::infrastructure::protocol::wire::send_ack::is_retryable_ack_error`]）：消息保持发送中、
/// 留在 pending 里，退避后用同一个 `client_msg_id` 重发。不发 SendAck/SendFailed 事件——
/// 对应用来说这条消息还在发送中，没有失败。
pub(super) fn schedule_retry_after_backoff(
    st: &mut QueueState,
    entry: &PendingSendVo,
    ack: &SendAck,
    next_retry_count: u32,
) {
    let (min_ms, max_ms) =
        MessageDeliveryService::retryable_ack_backoff_bounds_ms(next_retry_count);
    let backoff_ms = if min_ms == max_ms {
        min_ms
    } else {
        rand::thread_rng().gen_range(min_ms..=max_ms)
    };
    let error_code = match ack.result.as_ref() {
        Some(flare_im_core_protocol_grpc_types::common::send_ack::Result::Error(error)) => {
            error.code
        }
        _ => 0,
    };
    st.metrics.counter_with_labels(
        "reliable_queue.send_retry_total",
        &[MetricLabel::new("reason", "retryable_ack_error")],
        1,
    );
    note_send_congestion(st, "retryable_ack_error");
    st.retry_count
        .insert(entry.client_msg_id.clone(), next_retry_count);
    st.retry_backoff
        .insert(entry.client_msg_id.clone(), next_retry_count);
    warn!(
        client_msg_id = %entry.client_msg_id,
        error_code,
        retries = next_retry_count,
        max_retries = st.max_retries,
        backoff_ms,
        "send rejected for now by the server; resending the same message after backoff"
    );
    let command_tx = st.command_tx.clone();
    let client_msg_id = entry.client_msg_id.clone();
    let _ = spawn_background_task(async move {
        delay(Duration::from_millis(backoff_ms)).await;
        let _ = command_tx
            .send(QueueCommand::RetryBackoffElapsed {
                client_msg_id,
                retries: next_retry_count,
            })
            .await;
    });
}
