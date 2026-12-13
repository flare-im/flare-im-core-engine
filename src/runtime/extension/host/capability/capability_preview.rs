//! 插件卡片的会话摘要跟读者语言、跟卡片状态。
//!
//! 卡片消息收到、它的状态层变了（`PluginStateChanged`）或宿主呈现它时，在后台用账号的本地目录
//! （不读网络）按卡片文档的每种语言算好一行（`UiCatalog::previews`），写进这条消息摘要载荷的 `pv`；
//! 这条是会话的最后一条时一并改会话摘要，再发 `ConversationEvent::Updated` 让列表重读。目录还没读到、
//! 卡片在这里解析不了时什么都不写，列表照旧显示信封摘要 `d`。
use std::sync::{Arc, Mutex, PoisonError};

use flare_im_plugin_sdk_protocol::manifest::UiContributionKind;
use flare_im_plugin_sdk_protocol::ui::UiRenderContext;
use tokio::sync::RwLock;

use super::CapabilityApi;
use crate::domain::content::policy::preview_storage::{decode_or_user_text, keys};
use crate::domain::{ConversationStore, IMMessage, MessageStore, OperationApplyResult};
use crate::events::{
    ConversationEvent, EventBus, MessageEvent, MessageEventType, SdkEvent, SdkEventType,
    Subscription,
};
use crate::extension::capability::ui;

pub(crate) struct CardPreviewDriver {
    /// 读本地目录与客户端平台用；它自己不带驱动。
    api: CapabilityApi,
    messages: Arc<dyn MessageStore>,
    conversations: Arc<dyn ConversationStore>,
    bus: EventBus,
    current_user: Arc<RwLock<String>>,
    subscriptions: Mutex<Vec<Subscription>>,
}

/// 卡片消息的 server id（卡片都由服务端发出；还没落到服务端的不算）。
fn card_id(message: &IMMessage) -> Option<String> {
    let id = message.server_id.trim();
    (!id.is_empty() && message.plugin_message().is_some()).then(|| id.to_owned())
}

impl CardPreviewDriver {
    pub(crate) fn new(
        api: CapabilityApi,
        messages: Arc<dyn MessageStore>,
        conversations: Arc<dyn ConversationStore>,
        bus: EventBus,
        current_user: Arc<RwLock<String>>,
    ) -> Arc<Self> {
        let driver = Arc::new(Self {
            api,
            messages,
            conversations,
            bus,
            current_user,
            subscriptions: Mutex::default(),
        });
        let subscriptions = [
            MessageEventType::Received,
            MessageEventType::ReceivedBatch,
            MessageEventType::PluginStateChanged,
        ]
        .into_iter()
        .map(|event_type| {
            let weak = Arc::downgrade(&driver);
            driver
                .bus
                .on_event_type(SdkEventType::Message(event_type), move |event| {
                    let Some(driver) = weak.upgrade() else {
                        return;
                    };
                    let ids: Vec<String> = match event.as_ref() {
                        SdkEvent::Message(MessageEvent::Received { message }) => {
                            card_id(message).into_iter().collect()
                        }
                        SdkEvent::Message(MessageEvent::ReceivedBatch { messages }) => {
                            messages.iter().filter_map(card_id).collect()
                        }
                        SdkEvent::Message(MessageEvent::PluginStateChanged {
                            message_id, ..
                        }) => vec![message_id.clone()],
                        _ => Vec::new(),
                    };
                    driver.refresh(ids);
                })
        })
        .collect();
        *driver
            .subscriptions
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = subscriptions;
        driver
    }

    /// 宿主呈现了 `stored` 上的卡片：也刷新一次，补上升级前存的、之后状态再没变过的摘要。
    pub(crate) fn on_present(self: &Arc<Self>, stored: &IMMessage) {
        self.refresh(card_id(stored).into_iter().collect());
    }

    fn refresh(self: &Arc<Self>, ids: Vec<String>) {
        if ids.is_empty() {
            return;
        }
        let this = self.clone();
        crate::runtime::executor::spawn_background(async move {
            for id in ids {
                this.refresh_one(&id).await;
            }
        });
    }

    async fn refresh_one(&self, message_id: &str) {
        let user = self.current_user.read().await.trim().to_owned();
        let Some(snapshot) = self.api.local_catalog(&user) else {
            return;
        };
        let Ok(Some(stored)) = self.messages.get(message_id).await else {
            return;
        };
        let Some(message) = stored.plugin_message() else {
            return;
        };
        let mut payload = decode_or_user_text(&stored.text_preview);
        if payload.k != keys::CUSTOM {
            return;
        }
        let kind = UiContributionKind::MessageContent;
        let entity = ui::contribution_of(&snapshot.catalog, &message, Some(kind))
            .and_then(|contribution| contribution.entity_of(&message.payload));
        let state = ui::CardState::of(Some(&stored), entity.as_deref());
        let context = UiRenderContext {
            app: &self.api.default_app_id,
            platform: self.api.plugin_client().descriptor.platform,
            kind,
            locale: "",
            viewer: &user,
            // A preview is text: read it with the catalog as last read, due for a recheck or not.
            now_ms: 0,
        };
        let previews = snapshot.catalog.previews(&message, state.layers(), context);
        if previews.is_empty() || payload.a.localized.as_ref() == Some(&previews) {
            return;
        }
        payload.a.localized = Some(previews);
        let Ok(text) = serde_json::to_string(&payload) else {
            return;
        };
        match self.messages.update_text_preview(message_id, &text).await {
            Ok(OperationApplyResult::Applied) => {}
            Ok(_) => return,
            Err(error) => {
                tracing::debug!(target: "flare_sdk.plugin", %error, "card preview not stored");
                return;
            }
        }
        self.update_conversation(&stored, &text).await;
        self.bus
            .publish(SdkEvent::Conversation(ConversationEvent::Updated {
                conversation_id: stored.conversation_id.clone(),
            }));
    }

    /// 这条是会话的最后一条时改会话摘要（内存与 IndexedDB 的列表读它）；更新的消息已经到了就不动。
    async fn update_conversation(&self, stored: &IMMessage, text: &str) {
        let Ok(Some(conversation)) = self.conversations.get(&stored.conversation_id).await else {
            return;
        };
        let Some(last) = conversation.last_message_id.as_deref() else {
            return;
        };
        if last != stored.server_id && last != stored.client_msg_id {
            return;
        }
        if let Err(error) = self
            .conversations
            .update_last_message(
                &stored.conversation_id,
                last,
                conversation.last_sender_id.as_deref().unwrap_or_default(),
                conversation.last_message_at.unwrap_or_default(),
                Some(text),
                conversation.max_seq,
            )
            .await
        {
            tracing::debug!(target: "flare_sdk.plugin", %error, "card preview: conversation not updated");
        }
    }
}

#[cfg(test)]
#[path = "../../../../../tests/unit/runtime/extension/host/capability/capability_preview_tests.rs"]
mod tests;
