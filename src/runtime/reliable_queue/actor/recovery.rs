use super::*;

pub(super) async fn reset_pending_on_login(st: &mut QueueState) -> Result<Vec<String>> {
    let mut dropped = Vec::new();
    // 清空的条目不能再被写出。
    bump_dispatch_generation(st);
    // 退避中的条目仍在 pending 里，下面按 pending 一并判失败；这里只撤掉它们的重发排期。
    retry_pending_commits(st).await;
    if !st.pending_commits.is_empty() {
        return Err(crate::error::CoreSdkError::system(
            "outgoing terminal commit is pending",
        ));
    }
    st.retry_backoff.clear();

    let in_flight_entries = st
        .in_flight
        .drain()
        .map(|(_, in_flight)| in_flight.entry)
        .collect::<Vec<_>>();
    for in_flight in in_flight_entries {
        let id = in_flight.client_msg_id.clone();
        mark_send_failed_and_publish(
            st,
            &in_flight,
            "pending queue dropped during login session reset",
        )
        .await?;
        dropped.push(id);
    }
    let awaiting_entries = st
        .awaiting_durable
        .drain()
        .map(|(_, awaiting)| awaiting.entry)
        .collect::<Vec<_>>();
    for awaiting in awaiting_entries {
        let id = awaiting.client_msg_id.clone();
        mark_send_failed_and_publish(
            st,
            &awaiting,
            "server accepted queue dropped during login session reset",
        )
        .await?;
        dropped.push(id);
    }

    let pending_entries = st.pending_reader.list().await?;
    for entry in pending_entries {
        mark_send_failed_and_publish(
            st,
            &entry,
            "pending queue dropped during login session reset",
        )
        .await?;
        dropped.push(entry.client_msg_id);
    }

    dropped.sort();
    dropped.dedup();
    Ok(dropped)
}

pub(super) fn pause(st: &mut QueueState) {
    if st.paused_since_ms.is_none() {
        st.paused_since_ms = Some(now_millis());
        debug!(
            in_flight = st.in_flight.len(),
            awaiting_durable = st.awaiting_durable.len(),
            "reliable queue paused: the link is down"
        );
    }
}

pub(super) async fn resume(st: &mut QueueState, resend_in_flight: bool) -> Result<Vec<String>> {
    let now = now_millis();
    let paused_for = st
        .paused_since_ms
        .take()
        .map(|since| now.saturating_sub(since))
        .unwrap_or(0);
    // 暂停期间计时冻结：恢复后按暂停时长顺延，断网多久都不会把消息耗成超时失败。
    for awaiting in st.awaiting_durable.values_mut() {
        awaiting.deadline_ms = awaiting.deadline_ms.saturating_add(paused_for);
    }
    if resend_in_flight {
        // 新连接：在途条目在旧连接上的回执不会再来，立即以原 client_msg_id 重发（重试次数不变）。
        // 旧代号作废：还没写出的旧帧不会插到按入队顺序重发的前面。
        bump_dispatch_generation(st);
        let resend = st.in_flight.len();
        st.in_flight.clear();
        if resend > 0 {
            debug!(
                resend,
                "reliable queue: resending in-flight entries on the new connection"
            );
        }
    } else {
        for in_flight in st.in_flight.values_mut() {
            in_flight.deadline_ms = in_flight.deadline_ms.saturating_add(paused_for);
        }
    }
    recover_pending_for_current_user(st).await
}

/// 同一用户重新 prepare 时，太旧的待发标为失败（[`QueueCommand::ExpireStalePending`]）。
pub(super) async fn expire_stale_pending(
    st: &mut QueueState,
    max_age_ms: u64,
) -> Result<Vec<String>> {
    let cutoff = now_millis().saturating_sub(max_age_ms);
    let mut expired = Vec::new();
    for entry in st.pending_reader.list().await? {
        if entry.enqueued_at_ms >= cutoff || st.pending_commits.contains_key(&entry.client_msg_id) {
            continue;
        }
        st.in_flight.remove(&entry.client_msg_id);
        st.awaiting_durable.remove(&entry.client_msg_id);
        st.retry_backoff.remove(&entry.client_msg_id);
        mark_send_failed_and_publish(st, &entry, PENDING_EXPIRED_BEFORE_RESUME).await?;
        expired.push(entry.client_msg_id);
    }
    Ok(expired)
}

/// 同一用户重新 prepare 时被判失败的待发的原因（创建时间超过恢复窗口）。
pub(crate) const PENDING_EXPIRED_BEFORE_RESUME: &str = "pending send expired before reconnect";

pub(super) async fn recover_pending_for_current_user(st: &mut QueueState) -> Result<Vec<String>> {
    // 连接（重新）建好后调用：旧连接上没回执的尝试不再作数，新连接可以立即被验活。
    st.stall_probe_gate.on_new_connection(now_millis());
    let current_user_id = st.current_user_id.read().await.clone();
    if current_user_id.trim().is_empty() {
        return Ok(Vec::new());
    }

    let pending_entries = st.pending_reader.list().await?;
    note_persisted_enqueue_times(st, &pending_entries);
    st.uploads.replay_through = st.last_enqueued_at_ms;
    let pending_ids: Vec<String> = pending_entries
        .iter()
        .map(|entry| entry.client_msg_id.clone())
        .collect();

    let mut affected = Vec::new();

    let cross_account_ids = st
        .message_store
        .heal_cross_account_pending_messages(&current_user_id, &pending_ids)
        .await?;
    for client_msg_id in &cross_account_ids {
        st.uploads.forget(client_msg_id);
        let _ = st.pending_writer.pop(client_msg_id).await?;
        st.retry_count.remove(client_msg_id);
        st.retry_backoff.remove(client_msg_id);
        st.bus.publish(SdkEvent::Message(MessageEvent::SendFailed {
            client_msg_id: client_msg_id.clone(),
            reason: crate::domain::REASON_PENDING_ANOTHER_ACCOUNT.to_string(),
            error: crate::domain::SendFailure::local_reason(
                crate::domain::REASON_PENDING_ANOTHER_ACCOUNT,
            ),
        }));
    }
    affected.extend(cross_account_ids);

    let remaining_entries = st.pending_reader.list().await?;
    let remaining_ids: Vec<String> = remaining_entries
        .iter()
        .map(|entry| entry.client_msg_id.clone())
        .collect();
    let orphan_ids = st
        .message_store
        .heal_orphan_sending_messages(&current_user_id, &remaining_ids)
        .await?;
    for client_msg_id in &orphan_ids {
        st.bus.publish(SdkEvent::Message(MessageEvent::SendFailed {
            client_msg_id: client_msg_id.clone(),
            reason: REASON_ORPHAN_RECOVERED.to_string(),
            error: crate::domain::SendFailure::local_reason(REASON_ORPHAN_RECOVERED),
        }));
    }
    affected.extend(orphan_ids);

    // 上一次尝试没能发出去的消息：连接刚恢复，立即重发（重试次数照旧累计），不等到超时。
    // 只按超时重发时，断线期间发出的消息要在重连之后再等一个完整的超时（`ack_timeout_secs`，SdkConfig
    // 默认 10 s；队列没拿到配置时兜底 120 s）。
    let unsent = st
        .in_flight
        .iter()
        .filter(|(_, in_flight)| in_flight.send_failed)
        .map(|(client_msg_id, _)| client_msg_id.clone())
        .collect::<Vec<_>>();
    if !unsent.is_empty() {
        debug!(
            count = unsent.len(),
            "reliable queue: resending entries whose last attempt never left the client"
        );
        for client_msg_id in &unsent {
            st.in_flight.remove(client_msg_id);
        }
    }

    affected.sort();
    affected.dedup();
    try_send_next(st).await?;
    Ok(affected)
}

pub(super) async fn check_timeout(st: &mut QueueState) -> Result<()> {
    retry_pending_commits(st).await;
    if st.paused_since_ms.is_some() {
        // 暂停期间不判超时、不派发；只收敛本地已有终态的条目（例如经同步已落库的消息）。
        reconcile_in_flight_terminal_states(st).await?;
        reconcile_awaiting_durable_terminal_states(st).await?;
        return Ok(());
    }
    if reconcile_in_flight_terminal_states(st).await? {
        try_send_next(st).await?;
        return Ok(());
    }
    if reconcile_awaiting_durable_terminal_states(st).await? {
        try_send_next(st).await?;
        return Ok(());
    }
    check_awaiting_durable_timeout(st).await?;
    let ids = st.in_flight.keys().cloned().collect::<Vec<_>>();
    for client_msg_id in ids {
        let Some(in_flight) = st.in_flight.remove(&client_msg_id) else {
            continue;
        };
        let entry = in_flight.entry;
        if is_deadline_elapsed(in_flight.deadline_ms) {
            note_send_congestion(st, "ack_timeout");
            let retries = st
                .retry_count
                .get(&entry.client_msg_id)
                .copied()
                .unwrap_or(0);
            match MessageDeliveryService::decide_timeout_expiry(retries, st.max_retries) {
                RetryDecision::Fail { reason } => {
                    st.metrics.counter_with_labels(
                        "reliable_queue.send_failed_total",
                        &[MetricLabel::new("reason", "timeout")],
                        1,
                    );
                    mark_send_failed_and_publish(st, &entry, reason).await?;
                }
                RetryDecision::Retry { next_retry_count } => {
                    st.metrics.counter_with_labels(
                        "reliable_queue.send_retry_total",
                        &[MetricLabel::new("reason", "timeout")],
                        1,
                    );
                    st.retry_count
                        .insert(entry.client_msg_id.clone(), next_retry_count);
                    dispatch_send_attempt(st, entry, next_retry_count);
                }
            }
        } else {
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
    }
    try_send_next(st).await?;
    Ok(())
}

/// 入队时刻：严格递增（见 [`QueueState::last_enqueued_at_ms`]）。
pub(super) fn next_enqueue_ms(st: &mut QueueState, now_ms: u64) -> u64 {
    let at = now_ms.max(st.last_enqueued_at_ms.saturating_add(1));
    st.last_enqueued_at_ms = at;
    at
}

/// 已持久化的待发里最晚的入队时刻也算进入队时钟。
pub(super) fn note_persisted_enqueue_times(st: &mut QueueState, entries: &[PendingSendVo]) {
    if let Some(latest) = entries.iter().map(|entry| entry.enqueued_at_ms).max() {
        st.last_enqueued_at_ms = st.last_enqueued_at_ms.max(latest);
    }
}

pub(super) async fn seed_enqueue_clock(st: &mut QueueState) {
    match st.pending_reader.list().await {
        Ok(entries) => note_persisted_enqueue_times(st, &entries),
        Err(error) => {
            warn!(%error, "reading the persisted pending queue to seed the enqueue clock failed")
        }
    }
}
