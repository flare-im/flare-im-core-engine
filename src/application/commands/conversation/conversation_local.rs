//! 本地会话生命周期边界。
//!
//! 该能力只处理 IM core 通用语义：本地历史清理水位、单会话同步游标、会话可见性。
//! 好友删除、重新加好友、业务重置等上层动作只负责选择目标会话 ID。

use std::collections::{BTreeMap, HashMap};

use crate::domain::conversation::model::{
    LocalConversationClearResult, LocalConversationVisibility,
};
use crate::domain::link::port::Clock;
use crate::domain::timeline::cleared_history_range;
use crate::domain::transaction::StorePorts;
use crate::domain::{
    ConversationStore, ConversationTombstone, PENDING_TOMBSTONE_CLEARS_KEY, SyncCursorStore,
    SyncCursorVo, TimelineCoverageStore, conversation_tombstone_key, encode_conversation_tombstone,
    encode_pending_tombstone_clears, local_cleared_through_seq, parse_conversation_tombstone,
    parse_pending_tombstone_clears,
};
use crate::error::Result;

pub struct ConversationLocalLifecycle;

impl ConversationLocalLifecycle {
    pub(crate) async fn read_tombstone(
        cursors: &dyn SyncCursorStore,
        conversation_id: &str,
    ) -> Result<Option<ConversationTombstone>> {
        crate::domain::read_conversation_tombstone(cursors, conversation_id).await
    }

    pub(crate) async fn read_tombstones(
        cursors: &dyn SyncCursorStore,
        conversation_ids: &[String],
    ) -> Result<HashMap<String, ConversationTombstone>> {
        if conversation_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let keys: Vec<String> = conversation_ids
            .iter()
            .map(|id| conversation_tombstone_key(id))
            .collect();
        let raw_map = cursors.get_raws(&keys).await?;
        let mut out = HashMap::new();
        for (id, key) in conversation_ids.iter().zip(keys.iter()) {
            if let Some(tombstone) =
                parse_conversation_tombstone(raw_map.get(key).map(String::as_str))
            {
                out.insert(id.clone(), tombstone);
            }
        }
        Ok(out)
    }

    pub(crate) async fn save_tombstone(
        cursors: &dyn SyncCursorStore,
        conversation_id: &str,
        tombstone: &ConversationTombstone,
    ) -> Result<()> {
        let key = conversation_tombstone_key(conversation_id);
        let encoded = encode_conversation_tombstone(tombstone)?;
        cursors.save_raw(&key, &encoded).await
    }

    pub(crate) async fn clear_tombstone(
        cursors: &dyn SyncCursorStore,
        conversation_id: &str,
    ) -> Result<()> {
        let key = conversation_tombstone_key(conversation_id);
        if cursors.get_raw(&key).await?.is_some() {
            cursors.save_raw(&key, "").await?;
        }
        Ok(())
    }

    pub(crate) async fn pending_tombstone_clears(
        cursors: &dyn SyncCursorStore,
    ) -> Result<BTreeMap<String, u64>> {
        let raw = cursors.get_raw(PENDING_TOMBSTONE_CLEARS_KEY).await?;
        Ok(parse_pending_tombstone_clears(raw.as_deref()))
    }

    pub(crate) async fn record_pending_tombstone_clear(
        cursors: &dyn SyncCursorStore,
        conversation_id: &str,
        cutoff: u64,
    ) -> Result<()> {
        if cutoff == 0 {
            return Ok(());
        }
        let mut pending = Self::pending_tombstone_clears(cursors).await?;
        let entry = pending.entry(conversation_id.to_string()).or_insert(0);
        if cutoff > *entry {
            *entry = cutoff;
            let encoded = encode_pending_tombstone_clears(&pending)?;
            cursors
                .save_raw(PENDING_TOMBSTONE_CLEARS_KEY, &encoded)
                .await?;
        }
        Ok(())
    }

    pub(crate) async fn clear_pending_tombstone_clear(
        cursors: &dyn SyncCursorStore,
        conversation_id: &str,
        confirmed_through_seq: u64,
    ) -> Result<()> {
        let mut pending = Self::pending_tombstone_clears(cursors).await?;
        let should_remove = pending
            .get(conversation_id)
            .is_some_and(|queued| *queued <= confirmed_through_seq);
        if should_remove {
            pending.remove(conversation_id);
            let encoded = encode_pending_tombstone_clears(&pending)?;
            cursors
                .save_raw(PENDING_TOMBSTONE_CLEARS_KEY, &encoded)
                .await?;
        }
        if let Some(mut tombstone) = Self::read_tombstone(cursors, conversation_id).await?
            && tombstone.pending_server_clear
            && tombstone.deleted_through_seq <= confirmed_through_seq
        {
            tombstone.pending_server_clear = false;
            Self::save_tombstone(cursors, conversation_id, &tombstone).await?;
        }
        Ok(())
    }

    pub(crate) async fn compute_delete_cutoff(
        conversations: &dyn ConversationStore,
        cursors: Option<&dyn SyncCursorStore>,
        current_user_id: &str,
        conversation_id: &str,
    ) -> Result<(u64, Option<ConversationTombstone>)> {
        let existing_tombstone = match cursors {
            Some(store) => Self::read_tombstone(store, conversation_id).await?,
            None => None,
        };
        let mut cutoff = existing_tombstone
            .as_ref()
            .map_or(0, |tombstone| tombstone.deleted_through_seq);
        if let Some(conversation) = conversations.get(conversation_id).await? {
            cutoff = cutoff
                .max(conversation.max_seq)
                .max(local_cleared_through_seq(&conversation.ext))
                .max(conversation.visible_after_seq);
        }
        cutoff = cutoff.max(conversations.get_local_max_seq(conversation_id).await?);
        let user_id = current_user_id.trim();
        if !user_id.is_empty()
            && let Some(cursor_store) = cursors
            && let Some(cursor) = cursor_store
                .get_conversation_cursor(user_id, conversation_id)
                .await?
        {
            cutoff = cutoff.max(cursor.last_seq);
        }
        Ok((cutoff, existing_tombstone))
    }

    pub(crate) async fn mark_membership_revoked(
        clock: &dyn Clock,
        cursors: &dyn SyncCursorStore,
        conversation_id: &str,
    ) -> Result<ConversationTombstone> {
        crate::domain::mark_conversation_membership_revoked(clock, cursors, conversation_id).await
    }

    pub(crate) async fn clear_membership_revoked(
        cursors: &dyn SyncCursorStore,
        conversation_id: &str,
    ) -> Result<Option<u64>> {
        crate::domain::clear_conversation_membership_revoked(cursors, conversation_id).await
    }

    pub(crate) fn clear_for_extension<'a>(
        stores: &'a StorePorts,
        clock: &'a dyn Clock,
        user_id: &'a str,
        conversation_id: &'a str,
        visibility: LocalConversationVisibility,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<Output = Result<Option<LocalConversationClearResult>>>
                + Send
                + 'a,
        >,
    > {
        Box::pin(Self::clear_history_boundary_with_ports(
            clock,
            stores.conversations.as_ref(),
            Some(stores.cursors.as_ref()),
            Some(stores.timeline_coverage.as_ref()),
            user_id,
            conversation_id,
            visibility,
        ))
    }

    pub async fn clear_history_boundary_with_ports(
        clock: &dyn Clock,
        conversations: &dyn ConversationStore,
        cursors: Option<&dyn SyncCursorStore>,
        timeline_coverage: Option<&dyn TimelineCoverageStore>,
        current_user_id: &str,
        conversation_id: &str,
        visibility: LocalConversationVisibility,
    ) -> Result<Option<LocalConversationClearResult>> {
        let Some(conversation) = conversations.get(conversation_id).await? else {
            return Ok(None);
        };

        let mut watermark = conversation.max_seq;
        watermark = watermark.max(conversations.get_local_max_seq(conversation_id).await?);
        watermark = watermark.max(local_cleared_through_seq(&conversation.ext));
        watermark = watermark.max(conversation.visible_after_seq);

        let user_id = current_user_id.trim();
        if !user_id.is_empty()
            && let Some(cursor_store) = cursors
            && let Some(cursor) = cursor_store
                .get_conversation_cursor(user_id, conversation_id)
                .await?
        {
            watermark = watermark.max(cursor.last_seq);
        }

        conversations
            .clear_local_chat_history(conversation_id, watermark)
            .await?;
        // 清空水位及以下不再有可见消息：翻到水位之上第一条即到头，不再回填。
        if let (Some(store), Some(range)) = (timeline_coverage, cleared_history_range(watermark)) {
            store.add(conversation_id, range).await?;
        }

        match visibility {
            LocalConversationVisibility::Keep => {}
            LocalConversationVisibility::Visible => {
                conversations.set_archived(conversation_id, false).await?;
            }
            LocalConversationVisibility::Archived => {
                conversations.set_archived(conversation_id, true).await?;
            }
        }

        if !user_id.is_empty()
            && let Some(cursor_store) = cursors
        {
            cursor_store
                .save_conversation_cursor(&SyncCursorVo {
                    user_id: user_id.to_string(),
                    conversation_id: conversation_id.to_string(),
                    last_seq: watermark,
                    synced_at: clock.now_ms(),
                })
                .await?;
        }

        Ok(Some(LocalConversationClearResult {
            conversation_id: conversation_id.to_string(),
            cleared_through_seq: watermark,
        }))
    }
}
