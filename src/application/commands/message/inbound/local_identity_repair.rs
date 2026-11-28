use std::sync::Arc;

use crate::domain::{ConversationIdentityService, ConversationStore, MessageStore};
use crate::error::Result;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct LocalIdentityRepairReport {
    pub scanned_conversations: u64,
    pub rewritten_conversations: u64,
    pub moved_messages: u64,
    pub repaired_channels: u64,
}

impl LocalIdentityRepairReport {
    fn record_rewrite(&mut self, moved_messages: u64) {
        self.rewritten_conversations += 1;
        self.moved_messages += moved_messages;
    }

    pub(crate) fn has_changes(self) -> bool {
        self.rewritten_conversations > 0 || self.repaired_channels > 0
    }
}

pub(crate) struct LocalIdentityRepairService {
    messages: Arc<dyn MessageStore>,
    conversations: Arc<dyn ConversationStore>,
}

impl LocalIdentityRepairService {
    pub(crate) fn new(
        messages: Arc<dyn MessageStore>,
        conversations: Arc<dyn ConversationStore>,
    ) -> Self {
        Self {
            messages,
            conversations,
        }
    }

    pub(crate) async fn repair_account_conversations(
        &self,
        current_user_id: &str,
    ) -> Result<LocalIdentityRepairReport> {
        let current_user_id = current_user_id.trim();
        if current_user_id.is_empty() {
            return Ok(LocalIdentityRepairReport::default());
        }

        let mut report = LocalIdentityRepairReport::default();
        let conversations = self.conversations.list().await?;
        for conversation in conversations {
            report.scanned_conversations += 1;
            let missing_channel = !conversation.conversation_id.trim().is_empty()
                && conversation.channel_id.trim().is_empty();
            let mut canonical = conversation;
            if let Some(rewrite) =
                ConversationIdentityService::canonicalize_single_chat_conversation(
                    &mut canonical,
                    current_user_id,
                )
            {
                let moved_messages = self
                    .messages
                    .rewrite_conversation_id(&rewrite.from, &rewrite.to)
                    .await?;
                self.conversations
                    .merge_conversation_identity(&rewrite.from, &rewrite.to)
                    .await?;
                report.record_rewrite(moved_messages);
                tracing::info!(
                    target: "flare_sdk.identity",
                    from = %rewrite.from,
                    to = %rewrite.to,
                    moved_messages,
                    "repaired local single chat conversation identity"
                );
                if missing_channel
                    && let Some(mut merged) = self.conversations.get(&rewrite.to).await?
                    && merged.channel_id.trim().is_empty()
                {
                    merged.channel_id = canonical.channel_id;
                    self.conversations.save_one(&merged).await?;
                    report.repaired_channels += 1;
                }
            } else if missing_channel {
                canonical.normalize_channel_id_for_wire();
                if !canonical.channel_id.is_empty() {
                    self.conversations.save_one(&canonical).await?;
                    report.repaired_channels += 1;
                }
            }
        }
        Ok(report)
    }
}

#[cfg(test)]
#[path = "../../../../../tests/unit/application/commands/message/inbound/local_identity_repair/tests.rs"]
mod tests;
