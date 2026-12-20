//! Capabilities assembled once for a prepared account and leased to one session generation.

use std::sync::Arc;

use super::{CurrentUserIdStore, SessionEndWatch};
use crate::application::commands::{
    conversation::operations::ConversationCommands,
    media::operations::MediaOperations,
    message::{draft::Draft, operations::MessageCommands},
    session::SessionOperation,
};
use crate::application::queries::{
    conversation::reads::ConversationQueries, message::message_view::MessageQueries,
};
use crate::domain::message::port::ForwardableCards;
use crate::extension::capability::SdkCapabilityRegistry;
use crate::runtime::extension::host::capability::CapabilityApi;
use crate::runtime::media::cache_watch::CacheWatchApi;
use crate::runtime::presence::handle::PresenceApi;
use crate::runtime::session::guard::SessionGuard;
use crate::runtime::timeline::view::handle::ViewApi;

pub(crate) type MessageDraft = Draft;

pub(crate) fn account_operation(
    user: CurrentUserIdStore,
    label: &'static str,
    watch: Option<SessionEndWatch>,
) -> SessionOperation {
    SessionOperation::new(Arc::new(account_guard(user, label, watch)))
}

fn account_guard(
    user: CurrentUserIdStore,
    label: &'static str,
    watch: Option<SessionEndWatch>,
) -> SessionGuard {
    let mut guard = SessionGuard::new(user, label);
    if let Some(watch) = watch {
        guard.bind(watch);
    }
    guard
}

#[async_trait::async_trait]
impl ForwardableCards for CapabilityApi {
    async fn forwardable(&self, card: &flare_im_plugin_sdk_protocol::ui::PluginMessage) -> bool {
        self.plugin_card_forwardable(card).await
    }
}

#[derive(Clone)]
pub(crate) struct AccountSnapshot {
    pub(crate) session_generation: u64,
    pub(crate) current_user_id: CurrentUserIdStore,
    pub(crate) message_commands: MessageCommands,
    pub(crate) message_queries: MessageQueries,
    pub(crate) message_build: Arc<MessageDraft>,
    pub(crate) conversation_commands: ConversationCommands,
    pub(crate) conversation_queries: ConversationQueries,
    pub(crate) media: Arc<MediaOperations>,
    pub(crate) media_watch: CacheWatchApi,
    pub(crate) capability_api: Arc<CapabilityApi>,
    pub(crate) presence_api: Arc<PresenceApi>,
    pub(crate) view_api: Arc<ViewApi>,
    pub(crate) capability_registry: Arc<SdkCapabilityRegistry>,
}

impl AccountSnapshot {
    pub(crate) fn session_generation(&self) -> u64 {
        self.session_generation
    }

    pub(super) fn for_session(&self, generation: u64, watch: SessionEndWatch) -> Self {
        let operation =
            |label| account_operation(self.current_user_id.clone(), label, Some(watch.clone()));
        let message = operation("message");
        let conversation = operation("conversation");
        let media = Arc::new(self.media.as_ref().clone().with_session(operation("media")));
        let capability_api = Arc::new(
            self.capability_api
                .as_ref()
                .clone()
                .for_session(watch.clone())
                .with_bundle_media(media.clone()),
        );
        let view_api = Arc::new(self.view_api.as_ref().clone().for_session(watch.clone()));
        let avatar_prefetch: Option<Arc<dyn crate::domain::PublicMediaPrefetch>> =
            Some(Arc::new(view_api.engine.clone()));
        Self {
            session_generation: generation,
            current_user_id: self.current_user_id.clone(),
            message_commands: self.message_commands.clone().with_session(message.clone()),
            message_queries: self
                .message_queries
                .clone()
                .with_session(message)
                .with_plugin_cards(capability_api.clone()),
            message_build: Arc::new(
                self.message_build
                    .as_ref()
                    .clone()
                    .with_session(operation("message builder"))
                    .with_forwardable_cards(capability_api.clone()),
            ),
            conversation_commands: self
                .conversation_commands
                .clone()
                .with_session(conversation.clone()),
            conversation_queries: self
                .conversation_queries
                .clone()
                .with_session(conversation)
                .with_avatar_prefetch(avatar_prefetch),
            media,
            media_watch: self.media_watch.for_session(generation, watch.clone()),
            capability_api,
            presence_api: Arc::new(
                self.presence_api
                    .as_ref()
                    .clone()
                    .for_session(watch.clone()),
            ),
            view_api,
            capability_registry: Arc::new(self.capability_registry.as_ref().clone().for_session(
                Arc::new(account_guard(
                    self.current_user_id.clone(),
                    "capability registry",
                    Some(watch),
                )),
            )),
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/runtime/session/handle/forward_sender_tests.rs"]
mod forward_sender_tests;

#[cfg(test)]
#[path = "../../../tests/unit/runtime/session/handle/open_timeline_tests.rs"]
mod open_timeline_tests;

#[cfg(test)]
#[path = "../../../tests/unit/runtime/session/handle/total_unread_tests.rs"]
mod total_unread_tests;
