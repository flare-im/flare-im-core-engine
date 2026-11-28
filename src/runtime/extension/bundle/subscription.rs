use super::*;

impl BundleBridge {
    /// While a page is open, forward the shared state of the cards of its
    /// plugin in its conversation (`entity.state`).
    pub(super) fn watch_entity_state(&self) {
        let Some(bus) = self.bus.clone() else {
            return;
        };
        let mut watch = self
            .plugin_host
            .bundles
            .entity_watch
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if watch.is_some() {
            return;
        }
        let bridge = self.clone();
        *watch = Some(bus.on_event_type(
            crate::events::SdkEventType::Message(
                crate::events::MessageEventType::PluginStateChanged,
            ),
            move |event| {
                if let crate::events::SdkEvent::Message(
                    crate::events::MessageEvent::PluginStateChanged {
                        conversation_id,
                        message_id,
                        ..
                    },
                ) = event.as_ref()
                {
                    let bridge = bridge.clone();
                    let (conversation_id, message_id) =
                        (conversation_id.clone(), message_id.clone());
                    crate::runtime::executor::spawn_background(async move {
                        bridge
                            .forward_entity_state(&conversation_id, &message_id)
                            .await;
                    });
                }
            },
        ));
    }

    pub(super) fn unwatch_entity_state(&self) {
        // Dropping the subscription ends it (and the API clone it held).
        let _ = self
            .plugin_host
            .bundles
            .entity_watch
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
    }

    pub(super) async fn forward_entity_state(&self, conversation_id: &str, message_id: &str) {
        let Some(messages) = &self.messages else {
            return;
        };
        let Ok(Some(message)) = messages.get(message_id).await else {
            return;
        };
        let Some(card) = message.plugin_message() else {
            return;
        };
        let Some(state) = message.plugin_shared_state(None) else {
            return;
        };
        let deliveries = self.plugin_host.bundles.sessions.each(|session| {
            if !session.subscribed(BridgeEvent::EntityState) {
                return None;
            }
            events::entity_state(&session.context, &card.plugin_id, conversation_id, &state)
        });
        for (session_id, envelope) in deliveries {
            self.emit_bundle(&session_id, serde_json::to_string(&envelope).ok(), None);
        }
    }
}
