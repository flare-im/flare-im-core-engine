use crate::application::{ConversationLocalLifecycle, InboundSource};
use crate::domain::content::model::message_elem::MessagePreviewElem;
use crate::domain::conversation::model::ConversationType;
use crate::domain::conversation::model::id as conversation_id;
use crate::domain::transaction::StorePorts;
use crate::domain::{Conversation, IMMessage};
use crate::domain::{
    ConversationIdentityService, ReadPosition, stamp_tombstone_floor, tombstone_blocks_message,
};
use crate::error::Result;
use crate::events::port::EventPublisher;
use crate::events::{ConversationEvent, EventBus, SdkEvent};

pub(crate) struct ConversationProjectionApplier {
    stores: StorePorts,
    bus: EventBus,
}

impl ConversationProjectionApplier {
    pub(crate) fn new(stores: StorePorts, bus: EventBus) -> Self {
        Self { stores, bus }
    }

    pub(crate) async fn apply_messages_with_mode(
        &self,
        messages: &[IMMessage],
        current_user_id: &str,
        _unread_mode: InboundSource,
    ) -> Result<()> {
        if messages.is_empty() {
            return Ok(());
        }

        let mut grouped: std::collections::HashMap<&str, Vec<&IMMessage>> =
            std::collections::HashMap::new();
        for message in messages {
            if !message.conversation_id.trim().is_empty() {
                grouped
                    .entry(&message.conversation_id)
                    .or_default()
                    .push(message);
            }
        }
        for (conversation_id, messages) in grouped {
            self.commit_message_batch(conversation_id, &messages, current_user_id)
                .await?;
        }
        Ok(())
    }

    async fn commit_message_batch(
        &self,
        conversation_id: &str,
        messages: &[&IMMessage],
        current_user_id: &str,
    ) -> Result<()> {
        let Some(latest) = messages
            .iter()
            .copied()
            .min_by(|a, b| IMMessage::compare_for_latest_window_desc(a, b))
        else {
            return Ok(());
        };
        if !self
            .ensure_or_repair_conversation_shell(latest, current_user_id)
            .await?
        {
            return Ok(());
        }

        for _ in 0..3 {
            let (previous, projected) = self
                .project_message_batch(conversation_id, messages, latest, current_user_id)
                .await?;
            if self
                .stores
                .conversations
                .commit_message_projection(&previous, &projected)
                .await?
            {
                if projected.unread_count != previous.unread_count {
                    self.bus.emit(SdkEvent::Conversation(
                        ConversationEvent::UnreadCountChanged {
                            conversation_id: conversation_id.to_owned(),
                            unread_count: projected.unread_count,
                        },
                    ));
                }
                return Ok(());
            }
        }
        Err(crate::error::CoreSdkError::localized(
            crate::error::ErrorCode::DatabaseError,
            "conversation projection changed; retry message application",
        ))
    }

    async fn project_message_batch(
        &self,
        conversation_id: &str,
        messages: &[&IMMessage],
        latest: &IMMessage,
        current_user_id: &str,
    ) -> Result<(Conversation, Conversation)> {
        let previous = self
            .stores
            .conversations
            .get(conversation_id)
            .await?
            .unwrap_or_else(|| Conversation {
                conversation_id: conversation_id.to_owned(),
                ..Default::default()
            });
        let has_receipt = previous
            .ext
            .contains_key(crate::domain::EXT_MESSAGE_PROJECTION);
        let previous_read = ReadPosition::from_conversation(&previous);
        let previous_read = if has_receipt {
            previous_read
        } else {
            previous_read.normalize_for_unread_delta()
        };
        let mut receipt = crate::domain::message_projection_receipt(&previous)?;
        if has_receipt {
            crate::domain::clamp_summary_credits(&mut receipt, &previous);
        } else if previous_read.unread_count > 0 || previous.mention_count > 0 {
            // An unreceipted summary already accounts for its unread/mention counts up
            // through `max_seq`; seed bounded credits instead of guessing dense seqs.
            receipt.summary_max_seq = previous_read.max_seq;
            receipt.summary_unread_credit = previous_read.unread_count;
            receipt.summary_mention_credit = previous.mention_count;
            crate::domain::clamp_summary_credits(&mut receipt, &previous);
        }
        let mut coverage =
            crate::domain::TimelineCoverage::from_ranges(std::mem::take(&mut receipt.ranges));
        // A proven cursor folds interleaved operation gaps into one receipt range.
        if let Some(cursor) = self
            .stores
            .cursors
            .get_conversation_cursor(current_user_id, conversation_id)
            .await?
            && let Some(range) = crate::domain::SeqRange::new(1, cursor.last_seq)
        {
            coverage.insert(range);
        }
        let mut ids = std::collections::HashSet::new();
        let pending: Vec<&IMMessage> = messages
            .iter()
            .copied()
            .filter(|message| {
                coverage
                    .range_containing(message.conversation_seq)
                    .is_none()
                    && ids.insert(if message.server_id.is_empty() {
                        message.client_msg_id.as_str()
                    } else {
                        message.server_id.as_str()
                    })
            })
            .collect();
        let mut projected = previous.clone();
        let materialized_max = self
            .stores
            .conversations
            .get_local_max_seq(conversation_id)
            .await?
            .max(receipt.materialized_seq);
        Self::project_latest_message(&mut projected, latest, materialized_max);
        projected.max_seq = projected.max_seq.max(latest.conversation_seq);
        let (unread_delta, mention_delta) = Self::consume_summary_credits_and_count_deltas(
            &pending,
            conversation_id,
            current_user_id,
            previous_read.last_read_seq,
            &mut receipt,
        );
        projected.unread_count = projected.unread_count.saturating_add(unread_delta);
        if mention_delta > 0 {
            projected.mention_me = true;
            projected.mention_count = projected.mention_count.saturating_add(mention_delta);
        }
        for message in &pending {
            if let Some(range) =
                crate::domain::SeqRange::new(message.conversation_seq, message.conversation_seq)
            {
                coverage.insert(range);
            }
        }
        // Read/cleared history no longer needs individual receipts.
        coverage = coverage.with_visibility_floor(
            previous
                .last_read_seq
                .max(crate::domain::sync_visibility_floor(&previous)),
        );
        receipt.ranges = coverage.ranges().to_vec();
        receipt.materialized_seq = materialized_max;
        crate::domain::clamp_summary_credits(&mut receipt, &projected);
        Self::write_projection_receipt(&mut projected, receipt, messages)?;
        Ok((previous, projected))
    }

    fn project_latest_message(
        projected: &mut Conversation,
        latest: &IMMessage,
        materialized_max: u64,
    ) {
        if latest.conversation_seq >= materialized_max {
            projected.last_message_id = Some(latest.server_id().to_string());
            projected.last_sender_id = Some(latest.sender_id().to_string());
            projected.last_message_at = Some(latest.display_time_ms());
            projected.last_message_preview = latest.text_for_storage();
            projected.last_message = Some(MessagePreviewElem {
                message_id: latest.server_id.clone(),
                sender_id: latest.sender_id.clone(),
                r#type: latest.message_type,
                text: latest.text_for_storage().unwrap_or_default(),
                time: latest.display_time_ms(),
            });
        }
    }

    fn write_projection_receipt(
        projected: &mut Conversation,
        mut receipt: crate::domain::MessageProjectionReceipt,
        messages: &[&IMMessage],
    ) -> Result<()> {
        if let Some(latest) = messages.iter().map(|m| m.conversation_seq).max() {
            receipt.materialized_seq = receipt.materialized_seq.max(latest);
        }
        projected.ext.insert(
            crate::domain::EXT_MESSAGE_PROJECTION.into(),
            serde_json::to_string(&receipt).map_err(|e| {
                crate::error::CoreSdkError::localized(
                    crate::error::ErrorCode::DatabaseError,
                    e.to_string(),
                )
            })?,
        );
        Ok(())
    }

    fn consume_summary_credits_and_count_deltas(
        messages: &[&IMMessage],
        conversation_id: &str,
        current_user_id: &str,
        last_read_seq: u64,
        receipt: &mut crate::domain::MessageProjectionReceipt,
    ) -> (u32, u32) {
        let mut unread_delta = 0u32;
        let mut mention_delta = 0u32;
        for message in messages {
            if !Self::is_unread_candidate(message, conversation_id, current_user_id, last_read_seq)
            {
                continue;
            }
            if message.conversation_seq <= receipt.summary_max_seq
                && receipt.summary_unread_credit > 0
            {
                receipt.summary_unread_credit -= 1;
            } else {
                unread_delta = unread_delta.saturating_add(1);
            }
            if Self::mentions_current_user(message, current_user_id) {
                if message.conversation_seq <= receipt.summary_max_seq
                    && receipt.summary_mention_credit > 0
                {
                    receipt.summary_mention_credit -= 1;
                } else {
                    mention_delta = mention_delta.saturating_add(1);
                }
            }
        }
        (unread_delta, mention_delta)
    }

    fn is_unread_candidate(
        message: &IMMessage,
        conversation_id: &str,
        current_user_id: &str,
        last_read_seq: u64,
    ) -> bool {
        message.conversation_id == conversation_id
            && message.sender_id() != current_user_id
            && !message.is_recalled
            && message.status != crate::domain::MessageStatus::Recalled
            && message.status != crate::domain::MessageStatus::Deleted
            && message.conversation_seq > last_read_seq
    }

    fn mentions_current_user(message: &IMMessage, current_user_id: &str) -> bool {
        let current_user_id = current_user_id.trim();
        if current_user_id.is_empty() {
            return false;
        }
        message.mention_all
            || message
                .mention_users
                .iter()
                .any(|user_id| user_id.trim() == current_user_id)
    }

    async fn ensure_or_repair_conversation_shell(
        &self,
        message: &IMMessage,
        current_user_id: &str,
    ) -> Result<bool> {
        let conversation_id = message.conversation_id.trim();
        if conversation_id.is_empty() || crate::domain::conversation::is_user_inbox(conversation_id)
        {
            return Ok(false);
        }
        let tombstone = ConversationLocalLifecycle::read_tombstone(
            self.stores.cursors.as_ref(),
            conversation_id,
        )
        .await?;
        if tombstone
            .as_ref()
            .is_some_and(|tombstone| tombstone.membership_revoked)
        {
            return Ok(false);
        }
        if let Some(mut existing) = self.stores.conversations.get(conversation_id).await? {
            let mut changed =
                Self::repair_existing_single_chat_channel(&mut existing, message, current_user_id);
            if let Some(tombstone) = &tombstone
                && tombstone.deleted_through_seq > 0
                && crate::domain::sync_visibility_floor(&existing)
                    < tombstone.deleted_through_seq
            {
                stamp_tombstone_floor(&mut existing, tombstone.deleted_through_seq);
                changed = true;
            }
            if changed {
                self.stores.conversations.save_one(&existing).await?;
            }
            if tombstone.is_some() {
                ConversationLocalLifecycle::clear_tombstone(
                    self.stores.cursors.as_ref(),
                    conversation_id,
                )
                .await?;
            }
            return Ok(true);
        }
        if tombstone
            .as_ref()
            .is_some_and(|tombstone| tombstone_blocks_message(tombstone, message.conversation_seq))
        {
            return Ok(false);
        }

        let conversation_type = message.conversation_type;
        let preview = message.text_for_storage().unwrap_or_default();
        let mut conversation = Conversation {
            conversation_id: conversation_id.to_string(),
            conversation_type,
            business_type: "chat".to_string(),
            channel_id: message.channel_id.clone(),
            display_name: String::new(),
            last_message_id: if message.server_id.trim().is_empty() {
                None
            } else {
                Some(message.server_id.clone())
            },
            last_sender_id: if message.sender_id.trim().is_empty() {
                None
            } else {
                Some(message.sender_id.clone())
            },
            last_message_at: Some(message.created_at),
            last_message_preview: if preview.is_empty() {
                None
            } else {
                Some(preview.clone())
            },
            last_message: Some(MessagePreviewElem {
                message_id: message.server_id.clone(),
                sender_id: message.sender_id.clone(),
                r#type: message.message_type,
                text: preview,
                time: message.created_at,
            }),
            max_seq: message.conversation_seq,
            updated_at: message.created_at,
            created_at: message.created_at,
            ..Default::default()
        };
        if let Some(tombstone) = &tombstone {
            stamp_tombstone_floor(&mut conversation, tombstone.deleted_through_seq);
        }
        if conversation.channel_id.trim().is_empty()
            && conversation.conversation_type.is_single_chat_conversation()
        {
            let sender = message.sender_id.trim();
            let me = current_user_id.trim();
            if !sender.is_empty() && sender != me {
                conversation.channel_id = sender.to_string();
            }
        }
        ConversationIdentityService::repair_single_chat_channel(
            &mut conversation,
            current_user_id,
            None,
        );
        // 壳会话不带名字：消息里只有 id，名字由业务快照或会话摘要给，标题在读取时投影。
        self.stores.conversations.save_one(&conversation).await?;
        if tombstone.is_some() {
            ConversationLocalLifecycle::clear_tombstone(
                self.stores.cursors.as_ref(),
                conversation_id,
            )
            .await?;
        }
        Ok(true)
    }

    fn repair_existing_single_chat_channel(
        conversation: &mut Conversation,
        message: &IMMessage,
        current_user_id: &str,
    ) -> bool {
        let is_single = conversation.conversation_type.is_single_chat_conversation()
            || message.conversation_type.is_single_chat_conversation()
            || conversation_id::is_single_chat_conversation(&conversation.conversation_id);
        if !is_single {
            return false;
        }
        let sender = message.sender_id.trim();
        let me = current_user_id.trim();
        if sender.is_empty() || (!me.is_empty() && sender == me) {
            return false;
        }
        let previous_channel = conversation.channel_id.clone();
        if ConversationIdentityService::repair_single_chat_channel(
            conversation,
            current_user_id,
            Some(sender),
        ) {
            conversation.conversation_type = ConversationType::Single;
            // 修好 channel 后名字列里若是 id（旧 channel、本人或对端），清掉而不是换成另一个 id。
            conversation.display_name = crate::domain::business_name(
                &conversation.display_name,
                &[&previous_channel, me, sender, &conversation.conversation_id],
            );
            return true;
        }
        false
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/application/commands/conversation/conversation_projection/tests.rs"]
mod tests;
