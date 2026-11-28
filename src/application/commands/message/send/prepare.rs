use super::*;

impl MessageSendUseCase {
    pub(super) async fn prepare_outbound_identity(
        &self,
        mut message: IMMessage,
    ) -> Result<IMMessage> {
        let actor = self.actor().await?;
        if let Some(rewrite) = ConversationIdentityService::canonicalize_single_chat_message(
            &mut message,
            &actor.user_id,
        ) {
            self.store
                .rewrite_conversation_id(&rewrite.from, &rewrite.to)
                .await?;
            self.conversation_store
                .merge_conversation_identity(&rewrite.from, &rewrite.to)
                .await?;
        }
        self.draft_service.prepare_outbound_identity(
            &actor,
            self.clock,
            self.new_client_id,
            message,
        )
    }
}
