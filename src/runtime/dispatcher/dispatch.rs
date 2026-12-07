use super::*;
use crate::application::commands::message::inbound::event_application::{
    MessageEventApplication, MessageEventApplier,
};
use crate::infrastructure::protocol::wire::realtime::{RealtimeControl, RealtimePayload};
use flare_im_core_protocol_grpc_types::common::{
    CapabilityPacket, CustomData, EventEnvelope, MessagePush, SendAck,
};

/// Inbound delivery lag above this is logged at warn so a slow-to-arrive message stands out in
/// client logs; normal deliveries stay at debug.
const SLOW_DELIVERY_LOG_THRESHOLD_MS: u64 = 1000;

impl Dispatcher {
    pub(super) fn event_conversation_id(
        event: &flare_im_core_protocol_grpc_types::common::Event,
    ) -> &str {
        let outer = event.conversation_id.trim();
        if !outer.is_empty() {
            return outer;
        }
        match event.payload.as_ref() {
            Some(EventPayload::Conversation(conversation)) => conversation.conversation_id.trim(),
            _ => "",
        }
    }

    pub async fn dispatch(
        &self,
        payload: DownlinkPayload,
    ) -> flare_im_transport::error::Result<()> {
        self.bus
            .lifetime()
            .until_retired(self.dispatch_active(payload, None))
            .await
            .unwrap_or(Ok(()))
    }

    pub(crate) async fn dispatch_from_link(
        &self,
        payload: DownlinkPayload,
        link: crate::runtime::link::epoch::ConnectionLease,
    ) -> flare_im_transport::error::Result<()> {
        let work = self.dispatch_active(payload, Some(link.clone()));
        self.bus
            .lifetime()
            .until_retired(link.while_current(work))
            .await
            .flatten()
            .unwrap_or(Ok(()))
    }

    async fn dispatch_active(
        &self,
        payload: DownlinkPayload,
        link: Option<crate::runtime::link::epoch::ConnectionLease>,
    ) -> flare_im_transport::error::Result<()> {
        match payload {
            DownlinkPayload::MessagePush(push) => self.dispatch_message_push(push, link).await?,
            DownlinkPayload::Event(ev) => {
                self.metrics.counter_with_labels(
                    "dispatcher.payload_total",
                    &[MetricLabel::new("type", "event")],
                    1,
                );
                let delivery_due = self.delivery_due(arrived_message(&ev));
                self.dispatch_single_event(&ev, delivery_due).await;
            }
            DownlinkPayload::EventEnvelope(env) => self.dispatch_event_envelope(env).await,
            DownlinkPayload::SendAck(ack) => self.dispatch_send_ack(ack).await,
            DownlinkPayload::CustomData(data) => self.dispatch_custom_data(data).await,
            DownlinkPayload::Capability(packet) => self.dispatch_capability(packet).await,
            DownlinkPayload::AppNotice(notice) => {
                self.metrics.counter_with_labels(
                    "dispatcher.payload_total",
                    &[MetricLabel::new("type", "app_notice")],
                    1,
                );
                if let Some(notices) = &self.app_notices {
                    notices.notice(notice);
                }
            }
            DownlinkPayload::RealtimeControl(control) => {
                self.dispatch_realtime_control(control).await
            }
            DownlinkPayload::SyncResp { has_payload } => {
                self.metrics.counter_with_labels(
                    "dispatcher.payload_total",
                    &[MetricLabel::new("type", "sync_response")],
                    1,
                );
                if !has_payload {
                    tracing::warn!("sync response has no payload, ignored");
                }
            }
        }
        Ok(())
    }

    async fn dispatch_message_push(
        &self,
        push: MessagePush,
        link: Option<crate::runtime::link::epoch::ConnectionLease>,
    ) -> flare_im_transport::error::Result<()> {
        self.metrics.counter_with_labels(
            "dispatcher.payload_total",
            &[MetricLabel::new("type", "message_push")],
            1,
        );
        // payload 已按值传入，直接 move 入站 proto，避免在接收热路径上深拷贝整批消息。
        let mut all = Vec::with_capacity(push.messages.len() + push.notifications.len());
        all.extend(push.messages);
        all.extend(push.notifications);
        self.metrics
            .counter("dispatcher.message_push_items_total", all.len() as u64);
        // 送达确认在帧到达时定下，处理完再发（见 `delivery_due`）。
        let arrived = all
            .iter()
            .map(|m| (m.conversation_id.as_str(), m.conversation_seq));
        let delivery_due = self.delivery_due(arrived);
        let messages = all
            .into_iter()
            .map(IMMessage::try_from)
            .collect::<crate::error::Result<Vec<_>>>()?;
        let current_user_id = self.current_user_id.read().await.clone();
        let batch = self
            .prepare_inbound(&current_user_id, messages)
            .await
            .map_err(|e| flare_im_transport::error::TransportError::system(e.to_string()))?;
        if batch.len() != 0 {
            let job = PersistJob {
                link,
                batch,
                user_id: current_user_id,
                delivery_due,
            };
            if let Some(tx) = self.persist_tx.get() {
                if let Err(err) = tx.send(job).await {
                    self.persist_and_confirm(err.0).await;
                }
            } else {
                self.persist_and_confirm(job).await;
            }
        } else {
            // Convergence already proved the messages were projected.
            self.confirm_delivered(delivery_due);
        }
        Ok(())
    }

    async fn dispatch_event_envelope(&self, mut env: EventEnvelope) {
        self.metrics.counter_with_labels(
            "dispatcher.payload_total",
            &[MetricLabel::new("type", "event_envelope")],
            1,
        );
        self.metrics.counter(
            "dispatcher.event_envelope_items_total",
            env.events.len() as u64,
        );
        tracing::debug!(
            event_count = env.events.len(),
            conversation_id = %env.conversation_id,
            max_conversation_seq = env.max_conversation_seq,
            "dispatch EventEnvelope (push/sync)"
        );
        // 信封内的**消息事件**合并为一个 ReceivedBatch（避免逐条回调，与 MessagePush 一致）；
        // 非消息事件（recall/edit/reaction/read 等）仍逐条处理。
        // 消息 payload 按值 move（不再 message+Event 双份深克隆）；失败回滚只保留小去重键。
        // 送达确认在帧到达时定下：信封里全部消息事件，含下面去重掉的重复事件。
        let arrived = env.events.iter().filter_map(arrived_message);
        let mut delivery_due = self.delivery_due(arrived);
        let current_user_id = self.current_user_id.read().await.clone();
        let mut batch_messages: Vec<IMMessage> = Vec::new();
        let mut batched_reservations: Vec<EventReservation> = Vec::new();
        for mut ev in std::mem::take(&mut env.events) {
            if matches!(&ev.payload, Some(EventPayload::Message(_))) {
                match self.event_deduper.claim(&ev) {
                    EventClaim::New(reservation) => {
                        if let Some(EventPayload::Message(m)) = ev.payload.take() {
                            match IMMessage::try_from(m) {
                                Ok(message) => {
                                    batch_messages.push(message);
                                    batched_reservations.push(reservation);
                                }
                                Err(error) => {
                                    delivery_due.clear();
                                    warn!(%error, "invalid message in event envelope");
                                }
                            }
                        }
                    }
                    EventClaim::Applied => {}
                    EventClaim::InFlight => delivery_due.clear(),
                }
            } else {
                self.dispatch_single_event(&ev, Vec::new()).await;
            }
        }
        if batch_messages.is_empty() {
            self.confirm_delivered(delivery_due);
        } else {
            self.dispatch_inbound_message_event_batch(
                batch_messages,
                batched_reservations,
                &current_user_id,
                delivery_due,
            )
            .await;
        }
        self.maybe_trigger_event_envelope_waterline(&env).await;
    }

    async fn dispatch_send_ack(&self, ack: SendAck) {
        self.metrics.counter_with_labels(
            "dispatcher.payload_total",
            &[MetricLabel::new("type", "send_ack")],
            1,
        );
        if ack.conversation_id.trim().is_empty()
            && crate::infrastructure::protocol::wire::send_ack::accepted_from_ack(&ack).is_some()
        {
            warn!(client_msg_id = %ack.client_msg_id, "discarding unscoped send acceptance");
            return;
        }
        let mut ack = ack;
        if ack.conversation_id.trim().is_empty()
            && let Some(ref stores) = self.stores
        {
            match stores
                .messages
                .get_by_client_msg_id(&ack.client_msg_id)
                .await
            {
                Ok(Some(local)) if !local.conversation_id.trim().is_empty() => {
                    ack.conversation_id = local.conversation_id.clone();
                }
                Ok(_) => {}
                Err(e) => {
                    warn!(error = %e, client_msg_id = %ack.client_msg_id, "enrich send ack conversation_id failed");
                }
            }
        }
        if let Some(q) = &self.reliable_queue {
            let _ = q.on_ack(ack.clone()).await;
        } else {
            self.bus.publish(SdkEvent::Message(MessageEvent::SendAck {
                ack: Box::new(ack),
            }));
        }
    }

    async fn dispatch_custom_data(&self, data: CustomData) {
        self.metrics.counter_with_labels(
            "dispatcher.payload_total",
            &[MetricLabel::new("type", "custom_data")],
            1,
        );
        self.maybe_trigger_waterline_pull("custom_data", &data.r#type, None, &data.attributes)
            .await;
        self.bus.publish(SdkEvent::Extension(ExtensionEvent {
            source: "custom".to_string(),
            event_type: data.r#type,
            payload: data.payload,
        }));
    }

    async fn dispatch_capability(&self, packet: CapabilityPacket) {
        self.metrics.counter_with_labels(
            "dispatcher.payload_total",
            &[MetricLabel::new("type", "capability")],
            1,
        );
        let capability_id = packet.capability_id.clone();
        if let Some(handlers) = self
            .realtime_handlers
            .as_ref()
            .filter(|handlers| handlers.claims(&capability_id))
        {
            // An extension's wake-up: never a plugin realtime event.
            handlers.deliver(packet, self.server_clock().now_millis());
        } else {
            // The packet's expiry is the server's clock: compare it with the server time
            // estimate, not the device clock.
            match plugin_packets::classify(packet, self.server_clock().now_millis()) {
                Ok(mut realtime) => {
                    // Hosts compare the expiry with their own clock: hand it over on it.
                    realtime.expires_at_ms =
                        self.server_clock().to_local_millis(realtime.expires_at_ms);
                    self.bus
                        .publish(SdkEvent::Plugin(PluginEvent::Realtime(realtime)));
                }
                Err(reason) => {
                    tracing::debug!(
                        target: "flare_sdk.plugin",
                        %capability_id,
                        ?reason,
                        "plugin capability packet dropped"
                    );
                }
            }
        }
    }

    async fn dispatch_realtime_control(&self, control: RealtimeControl) {
        self.metrics.counter_with_labels(
            "dispatcher.payload_total",
            &[MetricLabel::new("type", "realtime_control")],
            1,
        );
        let RealtimeControl {
            conversation_id,
            control_type,
            attributes,
            payload,
        } = control;
        self.maybe_trigger_waterline_pull(
            "realtime_control",
            &control_type,
            Some(&conversation_id),
            &attributes,
        )
        .await;
        match payload {
            Some(RealtimePayload::Typing(typing)) => {
                self.apply_typing_user(&conversation_id, &typing.user_id, typing.typing);
                self.bus.publish(SdkEvent::Message(MessageEvent::Typing {
                    conversation_id,
                    event: typing,
                }));
            }
            Some(RealtimePayload::Presence(presence)) => {
                self.bus
                    .publish(SdkEvent::Message(MessageEvent::PresenceChanged {
                        conversation_id,
                        event: presence,
                        origin: crate::events::PresenceChangeOrigin::Realtime,
                    }));
            }
            Some(RealtimePayload::TypingAggregate(aggregate)) => {
                self.bus
                    .publish(SdkEvent::Message(MessageEvent::TypingAggregate {
                        conversation_id,
                        event: aggregate,
                    }));
            }
            Some(RealtimePayload::UserSettingsChanged(signal)) => {
                // Only the server sends these frames to this account's inbox.
                let user_id = self.current_user_id.read().await.clone();
                if !user_id.is_empty()
                    && crate::domain::conversation::user_inbox_owner(&conversation_id)
                        == Some(user_id.as_str())
                {
                    match signal.decode() {
                        Ok(change) => self.notification_pipeline.user_settings_changed(change),
                        Err(error) => {
                            tracing::debug!(%error, "malformed user settings change signal")
                        }
                    }
                }
            }
            Some(RealtimePayload::Custom {
                event_type,
                payload,
            }) => {
                self.bus.publish(SdkEvent::Extension(ExtensionEvent {
                    source: "realtime_control".to_string(),
                    event_type,
                    payload,
                }));
            }
            None => {}
        }
    }

    /// 把信封内的消息事件作为**一个批次**汇聚→落库→投递（一个 ReceivedBatch）。镜像 `dispatch_single_event`
    /// 的消息处理路径但批量化；任一步失败则忘记这些事件（解除去重）以便后续重投。
    /// 处理成功后发出 `delivery_due`（这一帧到达时定下的送达确认）；失败不发。
    async fn dispatch_inbound_message_event_batch(
        &self,
        messages: Vec<IMMessage>,
        reservations: Vec<EventReservation>,
        current_user_id: &str,
        delivery_due: Vec<(String, u64)>,
    ) {
        // Delivery-lag visibility (recv side): server create time vs local receipt. On a
        // co-located dev stack clock skew is ~0, so this approximates end-to-end delivery latency
        // and surfaces the "message arrives late" case that server logs cannot show. Uses the
        // newest created_at (smallest lag) so historical sync-backfill batches are not flagged.
        if let Some(newest_created_at) = messages.iter().map(|m| m.created_at).max()
            && newest_created_at > 0
        {
            let lag_ms = crate::runtime::executor::now_millis().saturating_sub(newest_created_at);
            if lag_ms > SLOW_DELIVERY_LOG_THRESHOLD_MS {
                warn!(
                    lag_ms,
                    count = messages.len(),
                    "slow delivery: inbound message batch lag exceeded threshold"
                );
            } else {
                tracing::debug!(
                    lag_ms,
                    count = messages.len(),
                    "inbound message batch delivery lag"
                );
            }
        }
        let batch = match self.prepare_inbound(current_user_id, messages).await {
            Ok(batch) => batch,
            Err(error) => {
                warn!(%error, "event envelope message batch converge failed");
                return;
            }
        };
        // 复用统一持久化管线（save_batch → 会话投影 → seq 补偿）；失败回滚去重键，
        // 事件下次重放（幂等）。
        if !self.commit_inbound_batch(batch, current_user_id).await {
            return;
        }
        for reservation in reservations {
            reservation.complete();
        }
        self.confirm_delivered(delivery_due);
    }

    /// 分发单条 Event（从 EventEnvelope 或单条 Event 下行复用）。`delivery_due` 是这一帧到达时定下的
    /// 送达确认（只有消息事件有），消息处理成功后发出。
    pub(super) async fn dispatch_single_event(
        &self,
        ev: &flare_im_core_protocol_grpc_types::common::Event,
        delivery_due: Vec<(String, u64)>,
    ) {
        let reservation = match self.event_deduper.claim(ev) {
            EventClaim::Applied => {
                self.confirm_delivered(delivery_due);
                return;
            }
            EventClaim::InFlight => return,
            EventClaim::New(reservation) => reservation,
        };
        if self.apply_single_event(ev).await {
            reservation.complete();
            if !matches!(&ev.payload, Some(EventPayload::Message(_))) {
                let conversation_id = Self::event_conversation_id(ev);
                if !conversation_id.is_empty() {
                    self.applied_event_seqs
                        .record(conversation_id, ev.conversation_seq)
                        .await;
                }
                self.maybe_trigger_event_waterline(ev).await;
            }
            self.confirm_delivered(delivery_due);
        }
    }

    async fn apply_single_event(
        &self,
        ev: &flare_im_core_protocol_grpc_types::common::Event,
    ) -> bool {
        let current_user_id = self.current_user_id.read().await.clone();
        if let Some(EventPayload::Message(message)) = &ev.payload {
            let message = match IMMessage::try_from(message.clone()) {
                Ok(message) => message,
                Err(error) => {
                    warn!(%error, "invalid message in event");
                    return false;
                }
            };
            let batch = match self.prepare_inbound(&current_user_id, vec![message]).await {
                Ok(batch) => batch,
                Err(error) => {
                    warn!(%error, "single event message converge failed");
                    return false;
                }
            };
            return self.commit_inbound_batch(batch, &current_user_id).await;
        }
        let conversation_id = Self::event_conversation_id(ev);
        let applier = MessageEventApplier::new(
            self.stores.as_ref(),
            &current_user_id,
            conversation_id,
            ev,
            SYNC_RECORD_CODEC,
        );
        match applier.apply(ev).await {
            Ok(MessageEventApplication::Applied(message)) => self.publish_message_event(message),
            Ok(MessageEventApplication::Other) => {
                return self
                    .apply_conversation_event(ev, conversation_id, &current_user_id)
                    .await;
            }
            Ok(MessageEventApplication::Observed | MessageEventApplication::Unchanged) => {}
            Ok(MessageEventApplication::Missing | MessageEventApplication::Invalid) => {
                warn!(
                    conversation_id,
                    event_type = ev.r#type,
                    "event target or payload is missing; event remains replayable"
                );
                return false;
            }
            Err(error) => {
                warn!(%error, conversation_id, event_type = ev.r#type, "event application failed; event remains replayable");
                return false;
            }
        }
        true
    }

    fn publish_message_event(&self, message: MessageEvent) {
        let deleted = match &message {
            MessageEvent::Deleted { event, .. } => Some((SYNC_RECORD_CODEC.message_delete)(event)),
            _ => None,
        };
        self.bus.publish(SdkEvent::Message(message));
        if let Some(payload) = deleted {
            self.bus.publish(SdkEvent::Extension(ExtensionEvent {
                source: "event".to_string(),
                event_type: "message_delete".to_string(),
                payload,
            }));
        }
    }

    async fn apply_conversation_event(
        &self,
        ev: &flare_im_core_protocol_grpc_types::common::Event,
        conversation_id: &str,
        current_user_id: &str,
    ) -> bool {
        match ev.payload.as_ref() {
            Some(EventPayload::Conversation(conversation)) => {
                if conversation.history_cleared_through_seq.is_some()
                    && !current_user_id.is_empty()
                    && let Some(sync) = self.session_sync.clone()
                {
                    let user_id = current_user_id.to_owned();
                    spawn_background(async move {
                        if let Err(error) = sync.request_history_visibility_sync(&user_id).await {
                            warn!(%error, "history visibility sync failed after clear hint");
                        }
                    });
                }
                if conversation.unread_count > 0 {
                    self.maybe_trigger_waterline_pull(
                        "conversation_update",
                        "conversation.waterline",
                        Some(conversation_id),
                        &HashMap::new(),
                    )
                    .await;
                }
                self.bus
                    .publish(SdkEvent::Conversation(ConversationEvent::Updated {
                        conversation_id: conversation_id.to_string(),
                    }));
            }
            Some(EventPayload::ConversationDelete(_)) => {
                if let Some(stores) = self.stores.as_ref()
                    && let Err(error) = stores.conversations.delete(conversation_id).await
                {
                    warn!(
                        conversation_id = %conversation_id,
                        error = %error,
                        "ConversationDelete push: local conversation purge failed"
                    );
                    return false;
                }
                self.bus
                    .publish(SdkEvent::Conversation(ConversationEvent::Deleted {
                        conversation_id: conversation_id.to_string(),
                    }));
            }
            _ => {}
        }
        true
    }
}
