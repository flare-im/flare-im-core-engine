//! Account-scoped capabilities leased for one prepared session.

use std::sync::Arc;

use super::{
    CurrentUserIdStore, conversation::ConversationApi, media::MediaApi, message::MessageApi,
    message_build::MessageBuildApi,
};
use crate::extension::capability::SdkCapabilityRegistry;
use crate::runtime::extension::host::capability::CapabilityApi;
use crate::runtime::presence::handle::PresenceApi;
use crate::runtime::session::guard::SessionGuard;
use crate::runtime::timeline::view::handle::ViewApi;

/// Capabilities of one prepared account, available before and between link connections.
#[derive(Clone)]
pub struct ConnectedApis {
    pub(crate) session_generation: u64,
    pub(crate) current_user_id: CurrentUserIdStore,
    pub message_api: MessageApi,
    pub conversation_api: ConversationApi,
    pub media_api: Arc<MediaApi>,
    pub capability_api: Arc<CapabilityApi>,
    pub presence_api: Arc<PresenceApi>,
    pub message_build_api: Arc<MessageBuildApi>,
    pub view_api: Arc<ViewApi>,
    pub capability_registry: Arc<SdkCapabilityRegistry>,
}

impl ConnectedApis {
    /// Generation captured with the facades; never relabel an old snapshot on install.
    pub fn session_generation(&self) -> u64 {
        self.session_generation
    }

    pub(super) fn for_session(&self, generation: u64, watch: super::SessionEndWatch) -> Self {
        let mut registry_guard =
            SessionGuard::new(self.current_user_id.clone(), "capability registry");
        registry_guard.bind(watch.clone());
        Self {
            session_generation: generation,
            current_user_id: self.current_user_id.clone(),
            message_api: self.message_api.clone().for_session(watch.clone()),
            conversation_api: self.conversation_api.clone().for_session(watch.clone()),
            media_api: Arc::new(self.media_api.as_ref().clone().for_session(watch.clone())),
            capability_api: Arc::new(
                self.capability_api
                    .as_ref()
                    .clone()
                    .for_session(watch.clone()),
            ),
            presence_api: Arc::new(
                self.presence_api
                    .as_ref()
                    .clone()
                    .for_session(watch.clone()),
            ),
            message_build_api: Arc::new(
                self.message_build_api
                    .as_ref()
                    .clone()
                    .for_session(watch.clone()),
            ),
            view_api: Arc::new(self.view_api.as_ref().clone().for_session(watch.clone())),
            capability_registry: Arc::new(
                self.capability_registry
                    .as_ref()
                    .clone()
                    .for_session(Arc::new(registry_guard)),
            ),
        }
    }
}
