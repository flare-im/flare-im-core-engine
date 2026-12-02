use crate::application::InboundSource;
use crate::domain::content::model::message_elem::MessagePreviewElem;
use crate::domain::conversation::model::ConversationType;
use crate::domain::conversation::model::id as conversation_id;
use crate::domain::transaction::StorePorts;
use crate::domain::{Conversation, IMMessage};
use crate::domain::{ConversationIdentityService, ReadPosition};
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
        unread_mode: InboundSource,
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
            self.commit_message_batch(conversation_id, &messages, current_user_id, unread_mode)
                .await?;
        }
        Ok(())
    }

    async fn commit_message_batch(
        &self,
        conversation_id: &str,
        messages: &[&IMMessage],
        current_user_id: &str,
        unread_mode: InboundSource,
    ) -> Result<()> {
        let Some(latest) = messages
            .iter()
            .copied()
            .min_by(|a, b| IMMessage::compare_for_latest_window_desc(a, b))
        else {
            return Ok(());
        };
        self.ensure_or_repair_conversation_shell(latest, current_user_id)
            .await?;

        for _ in 0..3 {
            let (previous, projected) = self
                .project_message_batch(
                    conversation_id,
                    messages,
                    latest,
                    current_user_id,
                    unread_mode,
                )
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
        unread_mode: InboundSource,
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
        let previous_receipt = crate::domain::message_projection_receipt(&previous)?;
        // Local counts can have holes; only a summary supplies an inferred prefix.
        let summary_seq = if has_receipt {
            previous_receipt.summary_seq
        } else {
            previous_read
                .last_read_seq
                .saturating_add(previous_read.unread_count as u64)
        };
        let mut coverage = crate::domain::TimelineCoverage::from_ranges(previous_receipt.ranges);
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
            .max(previous_receipt.materialized_seq);
        Self::project_latest_message(&mut projected, latest, materialized_max);
        projected.max_seq = projected.max_seq.max(latest.conversation_seq);
        let unread_delta = self.unread_delta_for_conversation(
            &pending,
            conversation_id,
            current_user_id,
            previous_read,
            unread_mode,
            summary_seq,
        );
        if unread_delta > 0 {
            projected.unread_count = projected.unread_count.saturating_add(unread_delta);
            projected.last_read_seq = Self::read_seq_for_unread_window(
                previous_read,
                projected.max_seq,
                projected.unread_count,
            );
        }
        let mention_delta = Self::mention_delta_for_conversation(
            &pending,
            conversation_id,
            current_user_id,
            previous_read,
            unread_mode,
            summary_seq,
        );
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
        Self::write_projection_receipt(
            &mut projected,
            coverage,
            summary_seq,
            materialized_max,
            messages,
        )?;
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
        coverage: crate::domain::TimelineCoverage,
        summary_seq: u64,
        materialized_max: u64,
        messages: &[&IMMessage],
    ) -> Result<()> {
        projected.ext.insert(
            crate::domain::EXT_MESSAGE_PROJECTION.into(),
            serde_json::to_string(&crate::domain::MessageProjectionReceipt {
                ranges: coverage.ranges().to_vec(),
                summary_seq,
                materialized_seq: materialized_max.max(
                    messages
                        .iter()
                        .map(|m| m.conversation_seq)
                        .max()
                        .unwrap_or(0),
                ),
            })
            .map_err(|e| {
                crate::error::CoreSdkError::localized(
                    crate::error::ErrorCode::DatabaseError,
                    e.to_string(),
                )
            })?,
        );
        Ok(())
    }

    fn read_seq_for_unread_window(
        previous_read: ReadPosition,
        conversation_max_seq: u64,
        unread_count: u32,
    ) -> u64 {
        let read_upper_bound = conversation_max_seq.saturating_sub(unread_count as u64);
        previous_read.last_read_seq.min(read_upper_bound)
    }

    fn unread_delta_for_conversation(
        &self,
        messages: &[&IMMessage],
        conversation_id: &str,
        current_user_id: &str,
        previous_read: ReadPosition,
        unread_mode: InboundSource,
        summary_seq: u64,
    ) -> u32 {
        messages
            .iter()
            .filter(|message| message.conversation_id == conversation_id)
            .filter(|message| message.sender_id() != current_user_id)
            .filter(|message| !message.is_recalled)
            .filter(|message| {
                Self::should_count_unread(message, previous_read, unread_mode, summary_seq)
            })
            .count()
            .min(u32::MAX as usize) as u32
    }

    fn mention_delta_for_conversation(
        messages: &[&IMMessage],
        conversation_id: &str,
        current_user_id: &str,
        previous_read: ReadPosition,
        unread_mode: InboundSource,
        summary_seq: u64,
    ) -> u32 {
        messages
            .iter()
            .filter(|message| message.conversation_id == conversation_id)
            .filter(|message| message.sender_id() != current_user_id)
            .filter(|message| !message.is_recalled)
            .filter(|message| {
                Self::should_count_unread(message, previous_read, unread_mode, summary_seq)
            })
            .filter(|message| Self::mentions_current_user(message, current_user_id))
            .count()
            .min(u32::MAX as usize) as u32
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

    fn should_count_unread(
        message: &IMMessage,
        previous_read: ReadPosition,
        unread_mode: InboundSource,
        accounted_through: u64,
    ) -> bool {
        match unread_mode {
            InboundSource::SyncReplay => {
                message.conversation_seq > previous_read.last_read_seq
                    && message.conversation_seq > accounted_through
            }
            InboundSource::RealtimePush => {
                if message.conversation_seq > previous_read.last_read_seq
                    && message.conversation_seq > accounted_through
                {
                    return true;
                }

                // 历史 delivery/read ACK 混淆可能污染服务端摘要：max_seq/last_read_seq 已推进，
                // 但本地从未见过这条实时消息。对零未读的会话尾部新鲜消息做本地恢复。
                previous_read.unread_count == 0
                    && previous_read.max_seq > 0
                    && message.conversation_seq >= previous_read.max_seq
                    && message.conversation_seq >= previous_read.last_read_seq
            }
        }
    }

    async fn ensure_or_repair_conversation_shell(
        &self,
        message: &IMMessage,
        current_user_id: &str,
    ) -> Result<()> {
        let conversation_id = message.conversation_id.trim();
        if conversation_id.is_empty() || crate::domain::conversation::is_user_inbox(conversation_id)
        {
            return Ok(());
        }
        if let Some(mut existing) = self.stores.conversations.get(conversation_id).await? {
            if Self::repair_existing_single_chat_channel(&mut existing, message, current_user_id) {
                self.stores.conversations.save_one(&existing).await?;
            }
            return Ok(());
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
        Ok(())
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
