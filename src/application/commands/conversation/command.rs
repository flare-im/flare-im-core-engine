use std::sync::Arc;

use crate::application::ConversationLocalLifecycle;
use crate::application::commands::sync::tasks::conversation_settings_sync::{
    ConversationSettingsSync, ConversationUserSettingsPatch,
};
use crate::domain::conversation::model::ConversationType;
use crate::domain::conversation::model::LocalConversationVisibility;
use crate::domain::link::port::Clock;
use crate::domain::session::port::{CurrentUser, TaskSpawner};
use crate::domain::sync::port::SessionSyncRunner;
use crate::domain::timeline::cleared_history_range;
use crate::domain::{
    Conversation, ConversationParticipant, ConversationTombstone, SyncCursorVo,
    apply_remote_settings_version, is_settings_dirty, mark_settings_dirty, notify_all,
    stamp_tombstone_floor, user_settings_version,
};
use crate::domain::{
    ConversationIdentityService, ConversationReadService, ConversationStore, SyncCursorStore,
    TimelineCoverageStore,
};
use crate::error::{CoreSdkError, ErrorCode, Result};

pub struct ConversationCommandUseCase {
    clock: &'static dyn Clock,
    store: Arc<dyn ConversationStore>,
    messages: Option<Arc<dyn crate::domain::MessageStore>>,
    cursors: Option<Arc<dyn SyncCursorStore>>,
    timeline_coverage: Option<Arc<dyn TimelineCoverageStore>>,
    current_user_id: Arc<dyn CurrentUser>,
    identity_service: ConversationIdentityService,
    read_service: ConversationReadService,
    settings_sync: Option<Arc<dyn ConversationSettingsSync>>,
    read_ack_sync: Option<Arc<dyn SessionSyncRunner>>,
    drafts: super::draft_push::DraftPushes,
}

impl ConversationCommandUseCase {
    pub fn new(
        clock: &'static dyn Clock,
        store: Arc<dyn ConversationStore>,
        current_user_id: Arc<dyn CurrentUser>,
        settings_sync: Option<Arc<dyn ConversationSettingsSync>>,
        cursors: Option<Arc<dyn SyncCursorStore>>,
        tasks: &'static dyn TaskSpawner,
    ) -> Self {
        Self {
            drafts: super::draft_push::DraftPushes::new(
                tasks,
                Arc::clone(&store),
                settings_sync.clone(),
            ),
            clock,
            store,
            messages: None,
            cursors,
            timeline_coverage: None,
            current_user_id,
            identity_service: ConversationIdentityService,
            read_service: ConversationReadService,
            read_ack_sync: settings_sync
                .as_ref()
                .map(|sync| Arc::clone(sync) as Arc<dyn SessionSyncRunner>),
            settings_sync,
        }
    }

    pub fn with_message_store(mut self, messages: Arc<dyn crate::domain::MessageStore>) -> Self {
        self.messages = Some(messages);
        self
    }

    /// Only subtract peer messages known to be in the newly read prefix. The
    /// unread total can include history that this device has never downloaded.
    pub(crate) async fn unread_after_read(
        messages: Option<&dyn crate::domain::MessageStore>,
        current: &Conversation,
        through: u64,
        max_seq: u64,
        user: &str,
    ) -> Result<u32> {
        if through >= max_seq {
            return Ok(0);
        }
        let upper = u32::try_from(max_seq - through).unwrap_or(u32::MAX);
        let mut unread = current.unread_count;
        if let Some(messages) = messages {
            let receipt = crate::domain::message_projection_receipt(current)?;
            let summary_through = if current
                .ext
                .contains_key(crate::domain::EXT_MESSAGE_PROJECTION)
            {
                receipt.summary_max_seq
            } else {
                current.max_seq
            };
            let projected = crate::domain::TimelineCoverage::from_ranges(receipt.ranges);
            let mut cursor = current.last_read_seq;
            while cursor < through && unread > 0 {
                let page = messages
                    .get_by_conversation_after(&current.conversation_id, cursor, 128)
                    .await?;
                let Some(last) = page.last() else {
                    break;
                };
                let end = last.conversation_seq;
                if end <= cursor {
                    break;
                }
                let count = page
                    .iter()
                    .filter(|m| {
                        m.conversation_seq > cursor
                            && m.conversation_seq <= through
                            && (m.conversation_seq <= summary_through
                                || projected.range_containing(m.conversation_seq).is_some())
                            && !m.is_recalled
                            && m.status != crate::domain::MessageStatus::Recalled
                            && m.status != crate::domain::MessageStatus::Deleted
                            && m.sender_id() != user
                    })
                    .count();
                unread = unread.saturating_sub(count as u32);
                cursor = end;
                if page.len() < 128 {
                    break;
                }
            }
        }
        Ok(unread.min(upper))
    }

    /// 清空本地记录时把 `[1, 清空水位]` 写进已证实区间。
    pub fn with_timeline_coverage(
        mut self,
        timeline_coverage: Arc<dyn TimelineCoverageStore>,
    ) -> Self {
        self.timeline_coverage = Some(timeline_coverage);
        self
    }

    async fn after_user_settings_write(
        &self,
        conversation_id: &str,
        patch: ConversationUserSettingsPatch,
    ) -> Result<()> {
        let _turn = self.drafts.turn.lock().await;
        let Some(mut conversation) = self.store.get(conversation_id).await? else {
            return Ok(());
        };
        mark_settings_dirty(&mut conversation);
        self.store.save_batch(&[conversation]).await?;
        if let Some(sync) = &self.settings_sync {
            // The patch holds only the setting the user just changed, so it overwrites nothing
            // else and goes without a version check (0). With one, any other write to the row
            // (group do-not-disturb from the IM server, another device) left this device's
            // version behind and every toggle came back as a conflict until the next summary.
            sync.push_conversation_user_settings(conversation_id, 0, patch)
                .await?;
        }
        Ok(())
    }

    fn is_retryable_settings_error(error: &CoreSdkError) -> bool {
        error.is_retryable()
            || matches!(
                error.code(),
                Some(
                    ErrorCode::NotConnected
                        | ErrorCode::ConnectionClosed
                        | ErrorCode::NetworkConnectionLost
                        | ErrorCode::NetworkError
                        | ErrorCode::NetworkTimeout
                        | ErrorCode::ServiceUnavailable
                )
            )
    }

    /// Writes a local preference (`is_pinned` / `is_muted` / `is_archived`), marks it dirty,
    /// pushes to the server, and retains the dirty flag for `ConversationSettingsSyncTask` when
    /// offline or transiently failing. Non-retryable rejections roll back local state.
    async fn push_or_queue_user_setting(
        &self,
        conversation_id: &str,
        patch: ConversationUserSettingsPatch,
    ) -> Result<bool> {
        match self.after_user_settings_write(conversation_id, patch).await {
            Ok(()) => Ok(true),
            Err(error) if Self::is_retryable_settings_error(&error) => {
                tracing::debug!(
                    conversation_id,
                    %error,
                    "conversation setting retained dirty for background synchronization"
                );
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }

    async fn clear_settings_dirty_flag(&self, conversation_id: &str) {
        if let Ok(Some(mut conversation)) = self.store.get(conversation_id).await {
            let version = user_settings_version(&conversation);
            apply_remote_settings_version(&mut conversation, version);
            if let Err(error) = self
                .store
                .save_authoritative_user_settings(&conversation)
                .await
            {
                tracing::warn!(
                    conversation_id,
                    %error,
                    "failed to clear settings_dirty after rollback"
                );
            }
        }
    }

    pub async fn current_user_id(&self) -> Result<String> {
        let uid = self
            .current_user_id
            .current_user_id()
            .await
            .trim()
            .to_string();
        if uid.is_empty() {
            return Err(CoreSdkError::localized(ErrorCode::NotConnected, "未连接"));
        }
        Ok(uid)
    }

    async fn read_reopen_tombstone(
        &self,
        existing: &Option<Conversation>,
        conversation_id: &str,
    ) -> Result<Option<ConversationTombstone>> {
        if existing.is_none()
            && let Some(cursors) = self.cursors.as_deref()
        {
            ConversationLocalLifecycle::read_tombstone(cursors, conversation_id).await
        } else {
            Ok(None)
        }
    }

    async fn clear_reopen_tombstone(
        &self,
        reopened: bool,
        conversation_id: &str,
    ) -> Result<()> {
        if reopened && let Some(cursors) = self.cursors.as_deref() {
            ConversationLocalLifecycle::clear_tombstone(cursors, conversation_id).await?;
        }
        Ok(())
    }

    pub async fn get_or_create(
        &self,
        source_id: &str,
        conversation_type: &ConversationType,
    ) -> Result<Conversation> {
        let user_id = self.current_user_id().await?;
        let conversation_id = self.identity_service.resolve_conversation_id(
            &user_id,
            source_id,
            conversation_type,
        )?;
        let existing = self.store.get(&conversation_id).await?;
        let reopened_tombstone = self
            .read_reopen_tombstone(&existing, &conversation_id)
            .await?;
        let (mut conversation, mut needs_persist) = self.identity_service.merge_or_create(
            existing,
            conversation_id,
            &user_id,
            source_id,
            conversation_type,
        );
        if let Some(tombstone) = &reopened_tombstone {
            stamp_tombstone_floor(&mut conversation, tombstone.deleted_through_seq);
            needs_persist = true;
        }
        // 单聊:把会话连同**双方**参与者一次性交服务端建立(幂等),确保对端成为可投递参与者。
        // 否则服务端会话只含先动作的一方,首发方的消息读扩散时跳过对端 → 单聊单向不达(对端收不到)。
        // Explicit opening is also a request to restore this user's hidden single
        // conversation. A cached establishment flag cannot represent current
        // server visibility after the conversation was hidden and reopened elsewhere.
        // Failure still falls back to first-message roster establishment.
        if *conversation_type == ConversationType::Single
            && let Some(sync) = &self.settings_sync
        {
            let mut members = vec![user_id.clone(), source_id.trim().to_string()];
            members.retain(|m| !m.is_empty());
            members.sort();
            members.dedup();
            if members.len() == 2 {
                match sync
                    .ensure_conversation(
                        &conversation.conversation_id,
                        ConversationType::Single,
                        &conversation.channel_id,
                        members,
                    )
                    .await
                {
                    Ok(true) => {
                        conversation
                            .ext
                            .insert("single_server_established".to_string(), "1".to_string());
                        needs_persist = true;
                    }
                    Ok(false) => tracing::warn!(
                        conversation_id = %conversation.conversation_id,
                        "single ensure_conversation returned not-ok; falling back to message-roster establishment"
                    ),
                    Err(error) => tracing::warn!(
                        conversation_id = %conversation.conversation_id,
                        %error,
                        "single ensure_conversation rpc failed; falling back to message-roster establishment"
                    ),
                }
            }
        }
        if needs_persist {
            self.store
                .save_batch(std::slice::from_ref(&conversation))
                .await?;
            self.clear_reopen_tombstone(
                reopened_tombstone.is_some(),
                &conversation.conversation_id,
            )
            .await?;
        }
        Ok(conversation)
    }

    pub async fn get_or_create_group_by_user_ids(
        &self,
        user_ids: &[String],
        display_name: Option<&str>,
    ) -> Result<Conversation> {
        let current_user_id = self.current_user_id().await?;
        let mut members = user_ids
            .iter()
            .map(|id| id.trim().to_string())
            .filter(|id| !id.is_empty())
            .collect::<Vec<_>>();
        members.push(current_user_id.clone());
        members.sort();
        members.dedup();
        if members.len() < 2 {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "群聊至少需要 2 个成员",
            ));
        }

        let group_key = format!("users:{}", members.join(","));
        let conversation_id = self.identity_service.resolve_conversation_id(
            "",
            &group_key,
            &ConversationType::Group,
        )?;
        let existing = self.store.get(&conversation_id).await?;
        let reopened_tombstone = self
            .read_reopen_tombstone(&existing, &conversation_id)
            .await?;
        let (mut conversation, _) = self.identity_service.merge_or_create(
            existing,
            conversation_id,
            &current_user_id,
            &group_key,
            &ConversationType::Group,
        );
        if let Some(tombstone) = &reopened_tombstone {
            stamp_tombstone_floor(&mut conversation, tombstone.deleted_through_seq);
        }
        // channel_id 绝不存整张成员表:去重身份已由 conversation_id(=hash(group_key))承担,成员在
        // participants/ext。把 "users:<全体成员>" 塞 channel_id 会让每条消息 channel_id 膨胀到 O(成员)
        // (穿 WAL/NATS/投递),大群直接压垮管线。ad-hoc 用户集合群无外部频道名,channel_id 取恒定大小的
        // conversation_id(merge_or_create 默认会把 source_id=group_key 当 channel_id,这里覆盖回收)。
        conversation.channel_id = conversation.conversation_id.clone();
        // 没起名的成员集合群名字列留空：标题在读取时用成员名拼接（resolve_conversation_title）。
        let name = display_name.unwrap_or(conversation.display_name.as_str());
        conversation.display_name = crate::domain::business_name(
            name,
            &[
                &group_key,
                &conversation.channel_id,
                &conversation.conversation_id,
            ],
        );
        conversation.members_count = members.len() as u32;
        let participants = members
            .iter()
            .map(|user_id| ConversationParticipant {
                user_id: user_id.clone(),
                roles: if user_id == &current_user_id {
                    vec!["owner".to_string()]
                } else {
                    vec!["member".to_string()]
                },
                ..Default::default()
            })
            .collect::<Vec<_>>();
        conversation.participant_version = participants.len() as u64;
        conversation.member_preview = participants.iter().take(10).cloned().collect();
        conversation.participants = participants;
        conversation
            .ext
            .insert("group_member_ids".to_string(), members.join(","));
        conversation
            .ext
            .insert("group_source".to_string(), "user_ids".to_string());

        // 显式建群：把整张成员表一次性交服务端建群，成功后消息**永不携带成员表**（超大群建群不再受 NATS
        // 单消息上限约束，且不把成员表落进消息行）。best-effort：失败则保留"首条消息携带成员表"的兜底建群。
        if let Some(sync) = &self.settings_sync {
            match sync
                .ensure_conversation(
                    &conversation.conversation_id,
                    ConversationType::Group,
                    &conversation.channel_id,
                    members.clone(),
                )
                .await
            {
                Ok(true) => {
                    conversation
                        .ext
                        .insert("group_server_established".to_string(), "1".to_string());
                }
                Ok(false) => {
                    tracing::warn!(
                        conversation_id = %conversation.conversation_id,
                        "server ensure_conversation returned not-ok; falling back to message-roster establishment"
                    );
                }
                Err(error) => {
                    tracing::warn!(
                        conversation_id = %conversation.conversation_id,
                        %error,
                        "ensure_conversation rpc failed; falling back to message-roster establishment"
                    );
                }
            }
        }

        self.store.save_batch(&[conversation.clone()]).await?;
        self.clear_reopen_tombstone(reopened_tombstone.is_some(), &conversation.conversation_id)
            .await?;
        Ok(conversation)
    }

    pub async fn mark_read(&self, conversation_id: &str, read_seq: u64) -> Result<u32> {
        if read_seq == 0 {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "read_seq must be greater than 0",
            ));
        }
        // The read watermark and its retry intent share the conversation commit.
        // A concurrent inbound projection or another read must be replanned.
        let user = self.current_user_id().await?;
        let decision = loop {
            let Some(current) = self.store.get(conversation_id).await? else {
                return Ok(0);
            };
            let local_max_seq = self.store.get_local_max_seq(conversation_id).await?;
            let mut decision = self
                .read_service
                .plan_mark_read(&current, local_max_seq, read_seq);
            if decision.next_read_seq <= current.last_read_seq {
                return Ok(current.unread_count);
            }
            decision.unread_count = Self::unread_after_read(
                self.messages.as_deref(),
                &current,
                decision.next_read_seq,
                current.max_seq.max(local_max_seq),
                &user,
            )
            .await?;
            let mut next = current.clone();
            next.last_read_seq = decision.next_read_seq;
            next.max_seq = next.max_seq.max(decision.next_read_seq);
            next.unread_count = decision.unread_count;
            if next.unread_count == 0 {
                next.mention_count = 0;
                next.mention_me = false;
            }
            crate::domain::reconcile_projection_receipt_for_read(&mut next)?;
            let desired = crate::domain::pending_read_seq(&current)
                .unwrap_or(0)
                .max(decision.next_read_seq);
            crate::domain::set_read_intent(&mut next, Some(desired));
            if self
                .store
                .commit_message_projection(&current, &next)
                .await?
            {
                break decision;
            }
        };
        if let Some(sync) = &self.read_ack_sync
            && let Err(error) = sync
                .send_read_ack(conversation_id, decision.next_read_seq)
                .await
        {
            tracing::debug!(conversation_id, %error, "read intent retained for synchronization");
        }

        Ok(decision.unread_count)
    }

    pub async fn delete(&self, conversation_id: &str) -> Result<()> {
        let user_id = self.current_user_id().await?;
        let (cutoff, existing_tombstone) = ConversationLocalLifecycle::compute_delete_cutoff(
            self.store.as_ref(),
            self.cursors.as_deref(),
            &user_id,
            conversation_id,
        )
        .await?;
        let membership_revoked = existing_tombstone
            .as_ref()
            .is_some_and(|tombstone| tombstone.membership_revoked);

        let mut pending_server_clear = existing_tombstone
            .as_ref()
            .is_some_and(|tombstone| tombstone.pending_server_clear);
        if cutoff > 0 {
            if let Some(sync) = &self.settings_sync {
                match sync
                    .push_conversation_user_settings(
                        conversation_id,
                        0,
                        ConversationUserSettingsPatch {
                            clear_history_through_seq: Some(cutoff),
                            ..Default::default()
                        },
                    )
                    .await
                {
                    Ok(()) => {
                        pending_server_clear = false;
                        if let Some(cursors) = self.cursors.as_deref() {
                            ConversationLocalLifecycle::clear_pending_tombstone_clear(
                                cursors,
                                conversation_id,
                                cutoff,
                            )
                            .await?;
                        }
                    }
                    Err(error) => {
                        tracing::debug!(
                            conversation_id,
                            cutoff,
                            %error,
                            "deferred server clear_history_through_seq upload for deleted conversation"
                        );
                        pending_server_clear = true;
                    }
                }
            } else {
                pending_server_clear = true;
            }
        }

        self.store.delete(conversation_id).await?;

        if let Some(cursors) = self.cursors.as_deref() {
            let tombstone = ConversationTombstone {
                deleted_through_seq: cutoff,
                pending_server_clear,
                membership_revoked,
                deleted_at_ms: self.clock.now_ms(),
            };
            ConversationLocalLifecycle::save_tombstone(cursors, conversation_id, &tombstone)
                .await?;
            if pending_server_clear && cutoff > 0 {
                ConversationLocalLifecycle::record_pending_tombstone_clear(
                    cursors,
                    conversation_id,
                    cutoff,
                )
                .await?;
            }
            if cutoff > 0 {
                cursors
                    .save_conversation_cursor(&SyncCursorVo {
                        user_id,
                        conversation_id: conversation_id.to_string(),
                        last_seq: cutoff,
                        synced_at: self.clock.now_ms(),
                    })
                    .await?;
            }
        }
        if let (Some(coverage), Some(range)) = (
            self.timeline_coverage.as_deref(),
            cleared_history_range(cutoff),
        ) {
            coverage.add(conversation_id, range).await?;
        }
        Ok(())
    }

    pub async fn set_pinned(&self, conversation_id: &str, pinned: bool) -> Result<()> {
        self.current_user_id().await?;
        let before = self.store.get(conversation_id).await?;
        let previous = before.as_ref().map(|conversation| conversation.is_pinned);
        let was_dirty = before.as_ref().is_some_and(is_settings_dirty);
        self.store.set_pinned(conversation_id, pinned).await?;
        if let Err(error) = self
            .push_or_queue_user_setting(
                conversation_id,
                ConversationUserSettingsPatch {
                    is_pinned: Some(pinned),
                    ..Default::default()
                },
            )
            .await
        {
            if let Some(previous) = previous.filter(|previous| *previous != pinned)
                && let Err(rollback_err) = self.store.set_pinned(conversation_id, previous).await
            {
                tracing::warn!(conversation_id, %rollback_err, "failed to restore is_pinned after rejected update");
            }
            if !was_dirty {
                self.clear_settings_dirty_flag(conversation_id).await;
            }
            return Err(error);
        }
        Ok(())
    }

    pub async fn set_muted(&self, conversation_id: &str, muted: bool) -> Result<()> {
        self.current_user_id().await?;
        let before = self.store.get(conversation_id).await?;
        let previous = before.as_ref().map(|conversation| conversation.is_muted);
        let was_dirty = before.as_ref().is_some_and(is_settings_dirty);
        self.store.set_muted(conversation_id, muted).await?;
        if let Err(error) = self
            .push_or_queue_user_setting(
                conversation_id,
                ConversationUserSettingsPatch {
                    is_muted: Some(muted),
                    ..Default::default()
                },
            )
            .await
        {
            if let Some(previous) = previous.filter(|previous| *previous != muted)
                && let Err(rollback_err) = self.store.set_muted(conversation_id, previous).await
            {
                tracing::warn!(conversation_id, %rollback_err, "failed to restore is_muted after rejected update");
            }
            if !was_dirty {
                self.clear_settings_dirty_flag(conversation_id).await;
            }
            return Err(error);
        }
        Ok(())
    }

    /// 大群里打开或关掉「全部消息通知」：先写本地，再同步到服务端；服务端没有收下时本地退回原值，
    /// 界面不会停在一个服务端没有的选择上。
    pub async fn set_notify_all(&self, conversation_id: &str, enabled: bool) -> Result<()> {
        self.current_user_id().await?;
        let previous = self
            .store
            .get(conversation_id)
            .await?
            .map(|conversation| notify_all(&conversation));
        self.store.set_notify_all(conversation_id, enabled).await?;
        let pushed = self
            .after_user_settings_write(
                conversation_id,
                ConversationUserSettingsPatch {
                    notify_all: Some(enabled),
                    ..Default::default()
                },
            )
            .await;
        if pushed.is_err()
            && let Some(previous) = previous.filter(|previous| *previous != enabled)
            && let Err(error) = self.store.set_notify_all(conversation_id, previous).await
        {
            tracing::warn!(
                conversation_id,
                %error,
                "failed to restore notify_all after a rejected update"
            );
        }
        pushed
    }

    pub async fn set_archived(&self, conversation_id: &str, archived: bool) -> Result<()> {
        self.current_user_id().await?;
        let before = self.store.get(conversation_id).await?;
        let previous = before.as_ref().map(|conversation| conversation.is_archived);
        let was_dirty = before.as_ref().is_some_and(is_settings_dirty);
        self.store.set_archived(conversation_id, archived).await?;
        if let Err(error) = self
            .push_or_queue_user_setting(
                conversation_id,
                ConversationUserSettingsPatch {
                    is_archived: Some(archived),
                    ..Default::default()
                },
            )
            .await
        {
            if let Some(previous) = previous.filter(|previous| *previous != archived)
                && let Err(rollback_err) = self.store.set_archived(conversation_id, previous).await
            {
                tracing::warn!(conversation_id, %rollback_err, "failed to restore is_archived after rejected update");
            }
            if !was_dirty {
                self.clear_settings_dirty_flag(conversation_id).await;
            }
            return Err(error);
        }
        Ok(())
    }

    pub async fn mark_unread(&self, conversation_id: &str) -> Result<u32> {
        self.current_user_id().await?;
        self.store.mark_unread(conversation_id).await
    }

    /// Returns once the row holds the draft; the push to the server follows in the background
    /// (see `draft_push`), and one that does not land leaves the row dirty for settings sync.
    pub async fn update_draft(&self, conversation_id: &str, draft: Option<&str>) -> Result<()> {
        self.current_user_id().await?;
        self.store.update_draft(conversation_id, draft).await?;
        let Some(mut conversation) = self.store.get(conversation_id).await? else {
            return Ok(());
        };
        mark_settings_dirty(&mut conversation);
        self.store.save_batch(&[conversation]).await?;
        self.drafts
            .schedule(conversation_id, draft.unwrap_or_default());
        Ok(())
    }

    /// Clear the acknowledged timeline through the current snapshot on all of this user's devices.
    pub async fn clear_chat_history_for_self(&self, conversation_id: &str) -> Result<()> {
        self.current_user_id().await?;
        let sync = self.settings_sync.as_ref().ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::NotConnected,
                "history clear requires a server connection",
            )
        })?;
        let conversation = self
            .store
            .get(conversation_id)
            .await?
            .ok_or_else(|| CoreSdkError::general_error("conversation not found"))?;
        let cutoff = conversation
            .max_seq
            .max(self.store.get_local_max_seq(conversation_id).await?);
        sync.push_conversation_user_settings(
            conversation_id,
            0,
            ConversationUserSettingsPatch {
                clear_history_through_seq: Some(cutoff),
                ..Default::default()
            },
        )
        .await
    }

    /// 清空本地聊天记录（保留会话；已清空 seq 及更早消息不再同步落库）。
    pub async fn clear_local_chat_history(&self, conversation_id: &str) -> Result<()> {
        let user_id = self.current_user_id().await?;
        let cleared = ConversationLocalLifecycle::clear_history_boundary_with_ports(
            self.clock,
            self.store.as_ref(),
            self.cursors.as_deref(),
            self.timeline_coverage.as_deref(),
            &user_id,
            conversation_id,
            LocalConversationVisibility::Keep,
        )
        .await?;
        if cleared.is_none() {
            return Err(CoreSdkError::general_error("conversation not found"));
        }
        Ok(())
    }

    pub async fn ensure_local_conversation(
        &self,
        conversation_id: &str,
        display_name: Option<&str>,
        conversation_type: ConversationType,
        business_type: &str,
        channel_id: String,
    ) -> Result<()> {
        self.current_user_id().await?;
        if self.store.get(conversation_id).await?.is_some() {
            return Ok(());
        }
        let summary = self.identity_service.build_local_conversation(
            conversation_id,
            display_name,
            conversation_type,
            business_type,
            channel_id,
        );
        self.store.save_batch(&[summary]).await
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/application/commands/conversation/command/tests.rs"]
mod tests;
