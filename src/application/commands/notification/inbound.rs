//! Push / Sync 统一的 Notification 入站管道。

use std::sync::{Arc, OnceLock};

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
    /// 提示决策点。引擎装上一次，这条管道的所有副本共用（连接的分发器提示实时到达的，同步提示补拉
    /// 回来的）；单测的管道没有它，不提示。
    notify: Arc<OnceLock<Arc<dyn LiveNotificationSink>>>,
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
            notify: Arc::default(),
        }
    }

    pub(crate) fn with_live_notifications(self, notify: Arc<dyn LiveNotificationSink>) -> Self {
        let _ = self.notify.set(notify);
        self
    }

    /// 服务端经用户收件箱 `inbox:<用户>` 发来「用户设置变了」：交给提示决策点去重新读。
    pub(crate) fn user_settings_changed(&self, change: UserSettingsChange) {
        if let Some(notify) = self.notify.get() {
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
        self.finish_batch_with_delivery(messages, InboundDelivery::Live, current_user_id)
            .await;
    }

    /// 实时到达与补拉回来的进提示决策点（补拉的只在没人替它提醒时提醒），历史回放不提示。
    pub async fn finish_batch_with_delivery(
        &self,
        messages: Vec<IMMessage>,
        delivery: InboundDelivery,
        current_user_id: &str,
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
        let notify = self
            .notify
            .get()
            .filter(|_| delivery != InboundDelivery::HistoryReplay);
        let mut candidates = Vec::new();
        if let Some(notify) = notify {
            for batch in [&received_messages, &notices] {
                candidates.extend(match delivery {
                    InboundDelivery::Live => notify.live_candidates(batch, current_user_id),
                    _ => notify.catch_up_candidates(batch, current_user_id),
                });
            }
        }
        if !received_messages.is_empty() {
            self.bus
                .emit(SdkEvent::Message(MessageEvent::ReceivedBatch {
                    messages: received_messages,
                }));
        }
        match notify {
            Some(notify) if delivery == InboundDelivery::Live => {
                notify.present_live(candidates, current_user_id).await;
            }
            Some(notify) => notify.present_catch_up(candidates, current_user_id).await,
            None => {}
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/application/commands/notification/inbound/tests.rs"]
mod tests;
