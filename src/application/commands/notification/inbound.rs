//! Push / Sync 统一的 Notification 入站管道。

use std::sync::Arc;

use crate::application::commands::MessageDeduper;
use crate::domain::IMMessage;
use crate::domain::content::model::message_elem::Elem;
use crate::domain::notification::UserSettingsChange;
use crate::events::port::EventPublisher;
use crate::events::{EventBus, MessageEvent, NotificationEvent, SdkEvent};

use super::registry::NotificationHandlerRegistry;
use crate::domain::notification::port::{
    InboundDelivery, InboundNotificationView, LiveNotificationSink,
};

/// `NotificationContent.persistent=false`：触达但不落本地库、不参与会话摘要投影。
pub fn partition_notification_durability(
    messages: Vec<IMMessage>,
) -> (Vec<IMMessage>, Vec<IMMessage>) {
    let mut durable = Vec::new();
    let mut ephemeral = Vec::new();
    for message in messages {
        if matches!(
            message.content.as_ref(),
            Some(Elem::Notification(n)) if !n.persistent
        ) {
            ephemeral.push(message);
        } else {
            durable.push(message);
        }
    }
    (durable, ephemeral)
}

/// 去重、业务分发之后的一条下行。
enum Prepared {
    /// 进时间线（通知类内容也可能同时进）。
    Timeline(IMMessage),
    /// 只作为通知送达，不进时间线。
    NoticeOnly(IMMessage),
}

#[derive(Clone)]
pub struct NotificationInboundPipeline {
    registry: Arc<NotificationHandlerRegistry>,
    message_deduper: MessageDeduper,
    bus: EventBus,
    /// 链路在线时的提示决策点。引擎为各条连接的分发器装上；同步与单测的管道没有它，不提示。
    notify: Option<Arc<dyn LiveNotificationSink>>,
}

impl NotificationInboundPipeline {
    pub(crate) fn new(
        registry: Arc<NotificationHandlerRegistry>,
        message_deduper: MessageDeduper,
        bus: EventBus,
    ) -> Self {
        Self {
            registry,
            message_deduper,
            bus,
            notify: None,
        }
    }

    pub(crate) fn with_live_notifications(mut self, notify: Arc<dyn LiveNotificationSink>) -> Self {
        self.notify = Some(notify);
        self
    }

    /// 服务端经用户收件箱 `inbox:<用户>` 发来「用户设置变了」：交给提示决策点去重新读。
    pub(crate) fn user_settings_changed(&self, change: UserSettingsChange) {
        if let Some(notify) = &self.notify {
            notify.on_user_settings_changed(change);
        }
    }

    pub fn registry(&self) -> &Arc<NotificationHandlerRegistry> {
        &self.registry
    }

    pub async fn finish_one(&self, message: IMMessage) {
        let Some(Prepared::Timeline(message)) = self
            .prepare_received_message(message, InboundDelivery::Live)
            .await
        else {
            return;
        };
        self.publish_received_message(message);
    }

    async fn prepare_received_message(
        &self,
        message: IMMessage,
        delivery: InboundDelivery,
    ) -> Option<Prepared> {
        if !self.message_deduper.record_if_new(&message).await {
            return None;
        }

        if let Some(view) = InboundNotificationView::from_message(&message) {
            if delivery != InboundDelivery::HistoryReplay && !self.registry.is_empty().await {
                self.registry.dispatch(&view).await;
            }
            if view.is_system() {
                // One System carrier drives business handling and normal timeline display.
                // Publishing a NotificationEvent too would produce a second visual reminder.
                return Some(Prepared::Timeline(message));
            }
            let should_publish_as_message = view.persistent || view.show_in_list;
            if delivery == InboundDelivery::Live {
                self.bus
                    .emit(SdkEvent::Notification(NotificationEvent::Received {
                        message: Box::new(message.clone()),
                    }));
            }
            return Some(if should_publish_as_message {
                Prepared::Timeline(message)
            } else {
                Prepared::NoticeOnly(message)
            });
        }

        Some(Prepared::Timeline(message))
    }

    fn publish_received_message(&self, message: IMMessage) {
        self.bus.emit(SdkEvent::Message(MessageEvent::Received {
            message: Box::new(message),
        }));
    }

    pub async fn finish_batch(&self, messages: Vec<IMMessage>, current_user_id: &str) {
        self.finish_batch_inner(messages, InboundDelivery::Live, Some(current_user_id))
            .await;
    }

    pub async fn finish_batch_with_delivery(
        &self,
        messages: Vec<IMMessage>,
        delivery: InboundDelivery,
    ) {
        self.finish_batch_inner(messages, delivery, None).await;
    }

    async fn finish_batch_inner(
        &self,
        messages: Vec<IMMessage>,
        delivery: InboundDelivery,
        current_user_id: Option<&str>,
    ) {
        let mut received_messages = Vec::with_capacity(messages.len());
        let mut notices = Vec::new();
        for message in messages {
            match self.prepare_received_message(message, delivery).await {
                Some(Prepared::Timeline(message)) => received_messages.push(message),
                Some(Prepared::NoticeOnly(message)) => notices.push(message),
                None => {}
            }
        }

        // 提示候选先挑出来（只拷贝要提示的那几条），时间线不必等提示决策读库。
        let notify = current_user_id.zip(self.notify.as_ref());
        let mut candidates = Vec::new();
        if let Some((user_id, notify)) = notify {
            candidates.extend(notify.live_candidates(&received_messages, user_id));
            candidates.extend(notify.live_candidates(&notices, user_id));
        }
        if !received_messages.is_empty() {
            self.bus
                .emit(SdkEvent::Message(MessageEvent::ReceivedBatch {
                    messages: received_messages,
                }));
        }
        if let Some((user_id, notify)) = notify {
            notify.present_live(candidates, user_id).await;
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/application/commands/notification/inbound/tests.rs"]
mod tests;
