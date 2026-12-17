use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::domain::IMMessage;
use crate::domain::link::port::Clock;
use crate::domain::message::model::{MarkType, MessageStatus, OpenedMessage, ReactionAction};
use crate::domain::message::port::{MessageRetentionPort, MessageTransportPort};
use crate::domain::session::port::CurrentUser;
use crate::domain::{
    ConversationStore, DELETE_SCOPE_CONVERSATION_GLOBAL, DELETE_SCOPE_USER_PRIVATE,
    DELETE_TYPE_SOFT, MediaCacheInvalidator, MessageActionQueuePort, MessageActor,
    MessageLocalUpdate, MessageLocatorService, MessageMutationService, MessageStore,
    MessageTransportAction, OperationApplyResult, ResolvedMessage, message_media_file_ids,
};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::events::port::EventPublisher;
use crate::events::{EventBus, MessageEvent, SdkEvent};
use flare_im_core_protocol::common::{
    ContentVisibility, MessageDeleteEvent, MessageRetentionExpiredEvent, MessageRetentionLifecycle,
    MessageRetentionState, PinEvent, UnpinEvent,
};

const REQUEST_TIMEOUT_SECS: u64 = 15;
const RESOLVE_WAIT_STEP_MS: u64 = 100;
const RESOLVE_WAIT_TOTAL_MS: u64 = 3_000;
/// typing 源头节流窗口：每会话 `typing=true` 最多 1 次/此窗口（停止态 stop 不受限，立即上行）。
const TYPING_SOURCE_THROTTLE_MS: u64 = 3_000;
/// 撤回、编辑在没有连接时最多等链路恢复这么久，过了就失败、本地不动。
const LINK_WAIT_MS: u64 = 10_000;
const LINK_WAIT_STEP_MS: u64 = 250;

fn timeout() -> Duration {
    Duration::from_secs(REQUEST_TIMEOUT_SECS)
}

pub struct MessageMutationUseCase {
    clock: &'static dyn Clock,
    sender: Arc<dyn MessageTransportPort>,
    /// Reactions and delete-for-me: applied here first, sent now or once the link is back.
    actions: Arc<dyn MessageActionQueuePort>,
    retention: Arc<dyn MessageRetentionPort>,
    store: Arc<dyn MessageStore>,
    conversation_store: Arc<dyn ConversationStore>,
    current_user_id: Arc<dyn CurrentUser>,
    device_id: String,
    bus: Option<EventBus>,
    locator_service: MessageLocatorService,
    mutation_service: MessageMutationService,
    /// typing 源头节流：每会话上次发送 `typing=true` 的时刻(UNIX 毫秒,wasm 安全),窗口内抑制重复上行。
    typing_throttle: Arc<Mutex<HashMap<String, u64>>>,
    /// This device's copies of message files: a recall or two-way delete started here drops them.
    media_cache_invalidation: Option<Arc<dyn MediaCacheInvalidator>>,
}

impl MessageMutationUseCase {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        clock: &'static dyn Clock,
        sender: Arc<dyn MessageTransportPort>,
        actions: Arc<dyn MessageActionQueuePort>,
        retention: Arc<dyn MessageRetentionPort>,
        store: Arc<dyn MessageStore>,
        conversation_store: Arc<dyn ConversationStore>,
        current_user_id: Arc<dyn CurrentUser>,
        device_id: impl Into<String>,
        bus: Option<EventBus>,
    ) -> Self {
        Self {
            clock,
            sender,
            actions,
            retention,
            store,
            conversation_store,
            current_user_id,
            device_id: device_id.into().trim().to_string(),
            bus,
            locator_service: MessageLocatorService,
            mutation_service: MessageMutationService,
            typing_throttle: Arc::new(Mutex::new(HashMap::new())),
            media_cache_invalidation: None,
        }
    }

    pub(crate) fn with_media_cache_invalidation(
        mut self,
        cache: Option<Arc<dyn MediaCacheInvalidator>>,
    ) -> Self {
        self.media_cache_invalidation = cache;
        self
    }

    /// The same privacy step sync takes for a recall or two-way delete from elsewhere: the
    /// message's files leave this device. Best effort; the message is already gone.
    async fn drop_cached_media(&self, message: &IMMessage) {
        let (Some(cache), Some(content)) =
            (&self.media_cache_invalidation, message.content.as_ref())
        else {
            return;
        };
        for file_id in message_media_file_ids(content) {
            if let Err(error) = cache.invalidate(file_id).await {
                tracing::warn!(%error, file_id, "dropping a revoked message's cached media failed");
            }
        }
    }

    pub async fn current_user_id(&self) -> Result<String> {
        let uid = self.current_user_id.current_user_id().await;
        if uid.is_empty() {
            return Err(CoreSdkError::localized(ErrorCode::NotConnected, "未连接"));
        }
        Ok(uid)
    }

    async fn actor(&self) -> Result<MessageActor> {
        MessageActor::require(self.current_user_id().await?)
    }

    /// The row once its send has settled: stored by the server, or failed. A queued row carries its
    /// client id as a placeholder server id, so only its local state tells it from a stored message.
    async fn settled_message(&self, message_id: &str) -> Result<IMMessage> {
        let pending = |message: &IMMessage| {
            !message.local_state.failed
                && (message.server_id.is_empty() || message.local_state.is_local)
        };
        let mut message = self
            .locator_service
            .require_by_any_id(self.store.as_ref(), message_id)
            .await?;
        let mut waited_ms = 0;
        while pending(&message) && waited_ms < RESOLVE_WAIT_TOTAL_MS {
            self.clock
                .sleep(Duration::from_millis(RESOLVE_WAIT_STEP_MS))
                .await;
            waited_ms += RESOLVE_WAIT_STEP_MS;
            if let Some(updated) = self
                .locator_service
                .find_by_any_id(self.store.as_ref(), message_id)
                .await?
            {
                message = updated;
            }
        }
        if pending(&message) {
            return Err(CoreSdkError::localized(
                ErrorCode::OperationTimeout,
                format!("message is still sending: {message_id} (try again once it is sent)"),
            ));
        }
        Ok(message)
    }

    async fn resolve_message(&self, message_id: &str) -> Result<ResolvedMessage> {
        let message = self.settled_message(message_id).await?;
        if message.local_state.failed {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                format!("message was never sent: {message_id} (resend or delete it)"),
            ));
        }
        Ok(ResolvedMessage::new(message))
    }

    /// The target of a delete, and whether the server holds it. A failed send never reached the
    /// server, so deleting it only removes the local row, which answers to its client id.
    async fn resolve_for_delete(&self, message_id: &str) -> Result<(ResolvedMessage, bool)> {
        let mut message = self.settled_message(message_id).await?;
        let stored = !message.local_state.failed;
        if !stored {
            message.server_id = message.client_msg_id.clone();
        }
        Ok((ResolvedMessage::new(message), stored))
    }

    fn require_resolved_conversation<'a>(
        conversation_id: &str,
        resolved: &'a ResolvedMessage,
    ) -> Result<&'a str> {
        let requested = conversation_id.trim();
        if requested.is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "conversation_id must not be empty",
            ));
        }
        let actual = resolved.conversation_id();
        if requested != actual {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                format!(
                    "conversation_id does not match message: requested={}, actual={}",
                    requested, actual
                ),
            ));
        }
        Ok(actual)
    }

    pub async fn resolve_message_id(&self, message_id: &str) -> Result<(String, String)> {
        let resolved = self.resolve_message(message_id).await?;
        Ok((
            resolved.conversation_id().to_string(),
            resolved.server_id().to_string(),
        ))
    }

    pub async fn recall(&self, message_id: &str) -> Result<()> {
        let actor = self.actor().await?;
        let resolved = self.resolve_message(message_id).await?;
        let conversation_id = resolved.conversation_id().to_string();
        let server_msg_id = resolved.server_id().to_string();
        let plan = self.mutation_service.plan_recall(&actor, &resolved)?;
        self.dispatch_when_linked(&plan.transport_action).await?;
        self.store
            .update_status(
                resolved.server_id(),
                flare_im_core_protocol::common::MessageStatus::Recalled,
            )
            .await?;
        self.drop_cached_media(&resolved.message).await;
        // 只改存储是不够的：可观测视图靠总线事件刷新。
        //
        // 线上实测——发起撤回的那一端会**一直显示原文**（20s 后仍在），
        // 而对端与全新客户端都正确不显示；重新登录后才好。原因就是这里
        // 少了 recompute + publish：`edit` / `delete_for_self` 都有，唯独 recall 没有。
        self.recompute_conversation_latest(&conversation_id).await?;
        if let Some(bus) = &self.bus {
            bus.emit(SdkEvent::Message(MessageEvent::Recalled {
                conversation_id,
                event: flare_im_core_protocol::common::MessageRecallEvent {
                    server_msg_id,
                    ..Default::default()
                },
            }));
        }
        Ok(())
    }

    pub async fn edit(
        &self,
        conversation_id: &str,
        message_id: &str,
        new_content: Vec<u8>,
    ) -> Result<()> {
        let actor = self.actor().await?;
        let resolved = self.resolve_message(message_id).await?;
        let conversation_id = Self::require_resolved_conversation(conversation_id, &resolved)?;
        let plan = self.mutation_service.plan_edit(
            &actor,
            conversation_id,
            &resolved,
            new_content.clone(),
        )?;
        self.dispatch_when_linked(&plan.transport_action).await?;
        self.apply_local_update(plan.local_update).await?;
        self.recompute_conversation_latest(conversation_id).await?;
        if let Some(bus) = &self.bus {
            bus.emit(SdkEvent::Message(MessageEvent::Edited {
                conversation_id: conversation_id.to_string(),
                server_msg_id: resolved.server_id().to_string(),
            }));
        }
        Ok(())
    }

    pub async fn delete_for_self(&self, message_id: &str, reason: Option<String>) -> Result<()> {
        let actor = self.actor().await?;
        let (resolved, stored) = self.resolve_for_delete(message_id).await?;
        let conversation_id = resolved.conversation_id().to_string();
        let server_msg_id = resolved.server_id().to_string();
        let reason_for_event = reason.clone();
        let plan = self
            .mutation_service
            .plan_delete_for_self(&actor, &resolved, reason);
        // Hidden here first; the queue tells the server now or once the link is back.
        self.apply_local_update(plan.local_update).await?;
        self.recompute_conversation_latest(&conversation_id).await?;
        if let Some(bus) = &self.bus {
            bus.emit(SdkEvent::Message(MessageEvent::Deleted {
                conversation_id,
                event: MessageDeleteEvent {
                    server_msg_id,
                    delete_type: Some(DELETE_TYPE_SOFT),
                    scope: Some(DELETE_SCOPE_USER_PRIVATE),
                    reason: reason_for_event,
                    notify_others: Some(false),
                    target_user_id: Some(actor.user_id),
                },
            }));
        }
        if stored {
            self.actions.submit(plan.transport_action).await?;
        }
        Ok(())
    }

    pub async fn delete_for_everyone(
        &self,
        message_id: &str,
        reason: Option<String>,
    ) -> Result<()> {
        let actor = self.actor().await?;
        let (resolved, stored) = self.resolve_for_delete(message_id).await?;
        let conversation_id = resolved.conversation_id().to_string();
        let server_msg_id = resolved.server_id().to_string();
        let reason_for_event = reason.clone();
        let plan = self
            .mutation_service
            .plan_delete_for_everyone(&actor, &resolved, reason)?;
        if stored {
            self.dispatch_transport_action(&plan.transport_action)
                .await?;
        }
        self.apply_local_update(plan.local_update).await?;
        self.drop_cached_media(&resolved.message).await;
        self.recompute_conversation_latest(&conversation_id).await?;
        if let Some(bus) = &self.bus {
            bus.emit(SdkEvent::Message(MessageEvent::Deleted {
                conversation_id,
                event: MessageDeleteEvent {
                    server_msg_id,
                    delete_type: Some(DELETE_TYPE_SOFT),
                    scope: Some(DELETE_SCOPE_CONVERSATION_GLOBAL),
                    reason: reason_for_event,
                    notify_others: Some(true),
                    target_user_id: None,
                },
            }));
        }
        Ok(())
    }

    pub async fn mark_read_and_burn(
        &self,
        message_id: &str,
        owner: Option<&str>,
    ) -> Result<OpenedMessage> {
        let user = self.current_user_id().await?;
        if owner.is_some_and(|owner| owner != user) {
            return Err(CoreSdkError::localized(
                ErrorCode::PermissionDenied,
                "sdk.message.session_changed",
            ));
        }
        let resolved = self.resolve_message(message_id).await?;
        if self.current_user_id().await? != user {
            return Err(CoreSdkError::localized(
                ErrorCode::PermissionDenied,
                "sdk.message.session_changed",
            ));
        }
        let message = &resolved.message;
        let state = message.retention_state.as_ref();
        if message.is_recalled
            || matches!(
                message.status,
                MessageStatus::Recalled | MessageStatus::Deleted
            )
        {
            return Ok(OpenedMessage::expired(state));
        }
        if !message.after_read() {
            if !message.content_restricted() {
                self.sender
                    .send_read_ack(
                        &self.device_id,
                        resolved.conversation_id(),
                        message.conversation_seq(),
                    )
                    .await?;
            }
            return Ok(OpenedMessage::expired(state));
        }
        let Some(hard_deadline) = message.consumption_deadline(&user) else {
            return Ok(OpenedMessage::expired(state));
        };
        let start = self.clock.now_ms();
        let mut grant = self
            .retention
            .consume(&user, resolved.conversation_id(), resolved.server_id())
            .await?;
        if self.current_user_id().await? != user {
            return Err(CoreSdkError::localized(
                ErrorCode::PermissionDenied,
                "sdk.message.session_changed",
            ));
        }
        grant.state.expire_at = grant
            .state
            .expire_at
            .map(|deadline| deadline.min(hard_deadline));
        self.record_consumption(message, grant.state.clone(), grant.server_time_ms)
            .await?;
        grant.open(
            message.message_type,
            self.clock.now_ms().saturating_sub(start),
        )
    }

    async fn record_consumption(
        &self,
        message: &IMMessage,
        mut state: MessageRetentionState,
        now: i64,
    ) -> Result<()> {
        // The viewer alone owns the transient grant. Even while it is visible, reopening
        // from the timeline, storage or another session must not return the body.
        if state.lifecycle() != MessageRetentionLifecycle::Purged {
            state.lifecycle = MessageRetentionLifecycle::Expired.into();
        }
        state.content_visibility = ContentVisibility::Purged.into();
        let expired_at = *state.expired_at.get_or_insert(now);
        let result = self
            .store
            .apply_retention_expired_event(&message.server_id, &state, expired_at, None)
            .await?;
        if result == OperationApplyResult::NotFound {
            return Err(CoreSdkError::localized(
                ErrorCode::MessageNotFound,
                "sdk.message.retention.missing",
            ));
        }
        if result == OperationApplyResult::Applied
            && let Some(bus) = &self.bus
        {
            bus.emit(SdkEvent::Message(MessageEvent::RetentionExpired {
                conversation_id: message.conversation_id.clone(),
                event: MessageRetentionExpiredEvent {
                    conversation_id: message.conversation_id.clone(),
                    server_msg_id: message.server_id.clone(),
                    state: Some(state),
                    expired_at,
                    reader_id: None,
                },
            }));
        }
        Ok(())
    }

    pub async fn typing(&self, conversation_id: &str, typing: bool) -> Result<()> {
        // 源头节流（飞书/Telegram 标准）：每会话 `typing=true` 最多 1 次/窗口（默认 3s），把按键级
        // 调用压成低频上行；`typing=false`(stop) 不受限、立即上行并清窗口（停止态及时）。
        // 与网关侧聚合/去抖互补：源头降上行、网关降下行扇出。
        if !self.should_send_typing(conversation_id, typing) {
            return Ok(());
        }
        let actor = self.actor().await?;
        self.sender
            .send_typing_best_effort(conversation_id, &actor.user_id, &self.device_id, typing)
            .await
    }

    /// typing 源头节流判定。`typing=false` 总是发送（清窗口）；`typing=true` 窗口内抑制。
    fn should_send_typing(&self, conversation_id: &str, typing: bool) -> bool {
        let mut guard = match self.typing_throttle.lock() {
            Ok(guard) => guard,
            Err(_) => return true, // 锁中毒不影响有损信令语义，放行
        };
        typing_should_send(
            &mut guard,
            conversation_id,
            typing,
            self.clock.now_ms(),
            Duration::from_millis(TYPING_SOURCE_THROTTLE_MS),
        )
    }

    pub async fn add_reaction(&self, message_id: &str, emoji: &str) -> Result<()> {
        self.react(message_id, emoji, ReactionAction::Add).await
    }

    pub async fn remove_reaction(&self, message_id: &str, emoji: &str) -> Result<()> {
        self.react(message_id, emoji, ReactionAction::Remove).await
    }

    async fn react(&self, message_id: &str, emoji: &str, action: ReactionAction) -> Result<()> {
        let actor = self.actor().await?;
        let resolved = self.resolve_message(message_id).await?;
        let plan = self.mutation_service.plan_reaction(
            &actor,
            resolved.conversation_id(),
            resolved.server_id(),
            emoji,
            action,
        );
        // Shown here first; the queue sends it now or once the link is back, and undoes it if
        // the server refuses.
        self.store
            .apply_reaction(
                resolved.conversation_id(),
                resolved.server_id(),
                &actor.user_id,
                emoji,
                action as i32,
            )
            .await?;
        if let Some(bus) = &self.bus {
            bus.emit(SdkEvent::Message(MessageEvent::ReactionChanged {
                conversation_id: resolved.conversation_id().to_string(),
                server_msg_id: resolved.server_id().to_string(),
                user_id: actor.user_id.clone(),
                emoji: emoji.to_string(),
                action: action as i32,
            }));
        }
        self.actions.submit(plan.transport_action).await
    }

    pub async fn pin(&self, conversation_id: &str, message_id: &str, scope: i32) -> Result<()> {
        let actor = self.actor().await?;
        let resolved = self.resolve_message(message_id).await?;
        let conversation_id = Self::require_resolved_conversation(conversation_id, &resolved)?;
        let plan =
            self.mutation_service
                .plan_pin(&actor, conversation_id, resolved.server_id(), scope);
        let scope = match &plan.transport_action {
            MessageTransportAction::Pin { scope, .. } => *scope,
            _ => scope,
        };
        self.dispatch_transport_action(&plan.transport_action)
            .await?;
        self.apply_local_update(plan.local_update).await?;
        if let Some(bus) = &self.bus {
            bus.emit(SdkEvent::Message(MessageEvent::Pinned {
                conversation_id: conversation_id.to_string(),
                event: PinEvent {
                    server_msg_id: resolved.server_id().to_string(),
                    pinned_by: actor.user_id.clone(),
                    scope,
                    ..Default::default()
                },
            }));
        }
        Ok(())
    }

    pub async fn unpin(&self, conversation_id: &str, message_id: &str, scope: i32) -> Result<()> {
        let actor = self.actor().await?;
        let resolved = self.resolve_message(message_id).await?;
        let conversation_id = Self::require_resolved_conversation(conversation_id, &resolved)?;
        let plan =
            self.mutation_service
                .plan_unpin(&actor, conversation_id, resolved.server_id(), scope);
        let scope = match &plan.transport_action {
            MessageTransportAction::Unpin { scope, .. } => *scope,
            _ => scope,
        };
        self.dispatch_transport_action(&plan.transport_action)
            .await?;
        self.apply_local_update(plan.local_update).await?;
        if let Some(bus) = &self.bus {
            bus.emit(SdkEvent::Message(MessageEvent::Unpinned {
                conversation_id: conversation_id.to_string(),
                event: UnpinEvent {
                    server_msg_id: resolved.server_id().to_string(),
                    unpinned_by: actor.user_id.clone(),
                    scope,
                },
            }));
        }
        Ok(())
    }

    pub async fn mark(
        &self,
        conversation_id: &str,
        message_id: &str,
        mark_type: MarkType,
        color: &str,
    ) -> Result<()> {
        let actor = self.actor().await?;
        let resolved = self.resolve_message(message_id).await?;
        let conversation_id = Self::require_resolved_conversation(conversation_id, &resolved)?;
        let plan = self.mutation_service.plan_mark(
            &actor,
            conversation_id,
            resolved.server_id(),
            mark_type,
            color,
        );
        self.dispatch_transport_action(&plan.transport_action).await
    }

    pub async fn unmark(
        &self,
        conversation_id: &str,
        message_id: &str,
        mark_type: MarkType,
    ) -> Result<()> {
        let actor = self.actor().await?;
        let resolved = self.resolve_message(message_id).await?;
        let conversation_id = Self::require_resolved_conversation(conversation_id, &resolved)?;
        let plan = self.mutation_service.plan_unmark(
            &actor,
            conversation_id,
            resolved.server_id(),
            mark_type,
        );
        self.dispatch_transport_action(&plan.transport_action).await
    }

    async fn apply_local_update(&self, update: MessageLocalUpdate) -> Result<()> {
        match update {
            MessageLocalUpdate::None => Ok(()),
            MessageLocalUpdate::UpdateContent {
                message_id,
                new_content,
            } => {
                self.store.update_content(&message_id, new_content).await?;
                Ok(())
            }
            MessageLocalUpdate::SetPinned { message_id, pinned } => {
                let applied = self
                    .store
                    .apply_pin_event(&message_id, pinned, None)
                    .await?;
                if !matches!(applied, OperationApplyResult::Applied) {
                    return Err(CoreSdkError::localized(
                        ErrorCode::InvalidParameter,
                        format!("message pin target not found: {message_id}"),
                    ));
                }
                Ok(())
            }
            MessageLocalUpdate::Delete { message_id } => self.store.delete(&message_id).await,
        }
    }

    async fn recompute_conversation_latest(&self, conversation_id: &str) -> Result<()> {
        let conversation_id = conversation_id.trim();
        if conversation_id.is_empty() {
            return Ok(());
        }
        let latest = self
            .store
            .get_by_conversation(conversation_id, 0, 1)
            .await?;
        let Some(message) = latest.first() else {
            return Ok(());
        };
        self.update_conversation_latest_from_message(conversation_id, message)
            .await
    }

    async fn update_conversation_latest_from_message(
        &self,
        conversation_id: &str,
        message: &IMMessage,
    ) -> Result<()> {
        let last_message_id = if message.server_id.trim().is_empty() {
            message.client_msg_id.trim()
        } else {
            message.server_id.trim()
        };
        if last_message_id.is_empty() {
            return Ok(());
        }
        let preview = message.text_for_storage();
        self.conversation_store
            .update_last_message(
                conversation_id,
                last_message_id,
                message.sender_id(),
                message.display_time_ms(),
                preview.as_deref(),
                message.conversation_seq,
            )
            .await
    }

    async fn dispatch_transport_action(&self, action: &MessageTransportAction) -> Result<()> {
        self.sender.send_action(action, timeout()).await
    }

    /// 撤回、编辑要服务端确认、不能本地先生效：没有连接时等链路恢复，最多 [`LINK_WAIT_MS`]。
    /// 只在帧没写出去（`NOT_CONNECTED`）时再试，写出后超时不重发。
    // shortcut: polls the transport every 250 ms instead of waiting on the link's ready signal;
    // move to a link-readiness port if more operations need to wait.
    async fn dispatch_when_linked(&self, action: &MessageTransportAction) -> Result<()> {
        let deadline = self.clock.now_ms().saturating_add(LINK_WAIT_MS);
        loop {
            match self.dispatch_transport_action(action).await {
                Err(error) if error.code() == Some(ErrorCode::NotConnected) => {
                    if self.clock.now_ms() >= deadline {
                        return Err(CoreSdkError::localized(
                            ErrorCode::NotConnected,
                            "网络不可用，稍后再试",
                        ));
                    }
                    self.clock
                        .sleep(Duration::from_millis(LINK_WAIT_STEP_MS))
                        .await;
                }
                other => return other,
            }
        }
    }
}

/// typing 源头节流纯判定（便于单测）：`typing=false` 总放行并清窗口；`typing=true` 窗口内抑制、否则记录并放行。
fn typing_should_send(
    map: &mut HashMap<String, u64>,
    conversation_id: &str,
    typing: bool,
    now: u64,
    window: Duration,
) -> bool {
    if !typing {
        map.remove(conversation_id);
        return true;
    }
    if let Some(last) = map.get(conversation_id)
        && now.saturating_sub(*last) < window.as_millis() as u64
    {
        return false;
    }
    map.insert(conversation_id.to_string(), now);
    true
}

#[cfg(test)]
#[path = "../../../../tests/unit/application/commands/message/mutation/tests.rs"]
mod tests;
