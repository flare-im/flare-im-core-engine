//! 插件卡片的会话摘要跟读者语言、跟卡片状态。
//!
//! 收到卡片、状态层变化、呈现卡片或拿到新目录时，在后台用账号的本地目录
//! （不读网络）按卡片文档的每种语言算好一行（`UiCatalog::previews`），写进这条消息摘要载荷的 `pv`；
//! 这条是会话的最后一条时一并改会话摘要，再发 `ConversationEvent::Updated` 让列表重读。目录还没读到、
//! 卡片在这里解析不了时什么都不写，列表照旧显示信封摘要 `d`。
use std::sync::{Arc, Mutex, PoisonError};

use flare_im_plugin_sdk_protocol::manifest::UiContributionKind;
use flare_im_plugin_sdk_protocol::ui::UiRenderContext;
use tokio::sync::RwLock;

use super::CapabilityApi;
use crate::domain::content::policy::preview_storage::{decode_or_user_text, keys};
use crate::domain::conversation::port::store::CardPreviews;
use crate::domain::{ConversationStore, IMMessage, MessageStore, OperationApplyResult};
use crate::events::{
    ConversationEvent, EventBus, MessageEvent, MessageEventType, SdkEvent, SdkEventType,
    Subscription,
};
use crate::extension::capability::ui;

#[derive(Clone, Copy, PartialEq)]
enum RefreshScope {
    Messages,
    Inbox,
}

pub(crate) struct CardPreviewDriver {
    /// 读本地目录与客户端平台用；它自己不带驱动。
    api: CapabilityApi,
    messages: Arc<dyn MessageStore>,
    conversations: Arc<dyn ConversationStore>,
    bus: EventBus,
    current_user: Arc<RwLock<String>>,
    // A catalog read must not finish writing an older state after a newer state event.
    writing: tokio::sync::Mutex<()>,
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
            writing: tokio::sync::Mutex::new(()),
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
            this.bus
                .lifetime()
                .until_retired(this.refresh_ids(&ids, RefreshScope::Messages))
                .await;
        });
    }

    /// An inbox may already be on screen when the first catalog lands. Revisit only its
    /// last custom messages, never the history or the viewer-state operation.
    pub(super) fn on_catalog_changed(self: &Arc<Self>) {
        let this = self.clone();
        crate::runtime::executor::spawn_background(async move {
            this.bus
                .lifetime()
                .until_retired(this.refresh_inbox())
                .await;
        });
    }

    async fn refresh_inbox(&self) {
        let rows = match self.conversations.list().await {
            Ok(rows) => rows,
            Err(error) => {
                tracing::debug!(target: "flare_sdk.plugin", %error, "card preview: inbox unavailable");
                return;
            }
        };
        let ids: Vec<_> = rows
            .into_iter()
            .filter_map(|row| {
                let text = row.last_message_preview?;
                if decode_or_user_text(&text).k != keys::CUSTOM {
                    return None;
                }
                row.last_message_id
            })
            .collect();
        self.refresh_ids(&ids, RefreshScope::Inbox).await;
    }

    async fn refresh_ids(&self, ids: &[String], scope: RefreshScope) {
        let user = self.current_user.read().await.trim().to_owned();
        if self.api.local_catalog(&user).is_none() {
            return;
        }
        for batch in ids.chunks(64) {
            let _writing = self.writing.lock().await;
            match self.messages.get_by_message_ids(batch).await {
                Ok(messages) => {
                    for stored in messages {
                        self.refresh_one(&stored, &user, scope).await;
                    }
                }
                Err(error) => {
                    tracing::debug!(target: "flare_sdk.plugin", %error, "card preview: messages unavailable")
                }
            }
        }
    }

    async fn refresh_one(&self, stored: &IMMessage, user: &str, scope: RefreshScope) {
        let mut payload = decode_or_user_text(&stored.text_preview);
        if payload.k != keys::CUSTOM || stored.server_id.is_empty() {
            return;
        }
        let Some(previews) = self.api.localized_lines(stored, user, false) else {
            return;
        };
        let changed = payload.a.localized.as_ref() != Some(&previews);
        // Presenting an unchanged historical card should not read its conversation.
        // Only a catalog refresh also repairs summaries that predate their stored lines.
        if !changed && scope == RefreshScope::Messages {
            return;
        }
        payload.a.localized = Some(previews);
        let Ok(text) = serde_json::to_string(&payload) else {
            return;
        };
        if changed {
            match self
                .messages
                .update_text_preview(&stored.server_id, &text)
                .await
            {
                Ok(OperationApplyResult::Applied) => {}
                Ok(_) => return,
                Err(error) => {
                    tracing::debug!(target: "flare_sdk.plugin", %error, "card preview not stored");
                    return;
                }
            }
        }
        if !self.update_conversation(stored, &text).await && !changed {
            return;
        }
        self.bus
            .publish(SdkEvent::Conversation(ConversationEvent::Updated {
                conversation_id: stored.conversation_id.clone(),
            }));
    }

    /// 这条是会话的最后一条时改会话摘要（内存与 IndexedDB 的列表读它）；更新的消息已经到了就不动。
    async fn update_conversation(&self, stored: &IMMessage, text: &str) -> bool {
        let Ok(Some(conversation)) = self.conversations.get(&stored.conversation_id).await else {
            return false;
        };
        let Some(last) = conversation.last_message_id.as_deref() else {
            return false;
        };
        if (last != stored.server_id && last != stored.client_msg_id)
            || conversation.last_message_preview.as_deref() == Some(text)
        {
            return false;
        }
        let mut next = conversation.clone();
        next.last_message_preview = Some(text.to_owned());
        if let Some(preview) = &mut next.last_message
            && preview.message_id == last
        {
            preview.text = text.to_owned();
        }
        match self
            .conversations
            .commit_message_projection(&conversation, &next)
            .await
        {
            Ok(applied) => applied,
            Err(error) => {
                tracing::debug!(target: "flare_sdk.plugin", %error, "card preview: conversation not updated");
                false
            }
        }
    }
}

impl CardPreviews for CapabilityApi {
    fn localized_lines(
        &self,
        stored: &IMMessage,
        viewer: &str,
        can_reuse_static_lines: bool,
    ) -> Option<std::collections::BTreeMap<String, String>> {
        if stored.is_recalled
            || stored.status == flare_im_core_protocol::common::MessageStatus::Recalled
            || stored
                .retention_state
                .as_ref()
                .is_some_and(crate::domain::retention_hides_content)
        {
            return None;
        }
        let message = stored.plugin_message()?;
        let snapshot = self.local_catalog(viewer)?;
        let kind = UiContributionKind::MessageContent;
        let contribution = ui::contribution_of(&snapshot.catalog, &message, Some(kind))?;
        let entity = contribution.entity_of(&message.payload);
        let state = ui::CardState::of(Some(stored), entity.as_deref());
        // The stored line identifies the envelope, but carries neither the state
        // version nor the field label selected by the current document.
        if can_reuse_static_lines
            && state.shared.is_none()
            && state.local.is_none()
            && contribution
                .schema
                .fields
                .iter()
                .all(|field| field.values.is_empty())
        {
            return None;
        }
        let context = UiRenderContext {
            app: &self.default_app_id,
            platform: self.plugin_client().descriptor.platform,
            kind,
            locale: "",
            viewer,
            // A preview is text: read it with the catalog as last read, due for a recheck or not.
            now_ms: 0,
        };
        let previews = snapshot.catalog.previews(&message, state.layers(), context);
        (!previews.is_empty()).then_some(previews)
    }
}

#[cfg(test)]
#[path = "../../../../../tests/unit/runtime/extension/host/capability/capability_preview_tests.rs"]
mod tests;
