use super::ContentBuilder;
use flare_im_core_protocol_grpc_types::common::{
    CustomContent, MessageContent, MessageType, NotificationContent, PlaceholderContent,
    SystemContent,
};

impl ContentBuilder {
    pub fn system(event_kind: impl Into<String>, body: impl Into<String>) -> Self {
        let content = MessageContent {
            content: Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::System(
                    SystemContent {
                        event_kind: event_kind.into(),
                        body: body.into(),
                        attributes: std::collections::HashMap::new(),
                        payload: vec![],
                    },
                ),
            ),
        };
        Self {
            message_type: MessageType::System,
            content: Some(content),
        }
    }

    pub fn data(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::System(
                    ref mut s,
                ),
            ) = c.content
        {
            s.attributes.insert(key.into(), value.into());
        }
        self
    }

    pub fn notification(title: impl Into<String>, body: impl Into<String>) -> Self {
        let content = MessageContent {
            content: Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::Notification(
                    NotificationContent {
                        title: title.into(),
                        body: body.into(),
                        notification_type: String::new(),
                        attributes: std::collections::HashMap::new(),
                        target_user_ids: vec![],
                        target_role_id: String::new(),
                        notify_all: false,
                        persistent: false,
                        show_in_list: false,
                        show_badge: false,
                        play_sound: false,
                    },
                ),
            ),
        };
        Self {
            message_type: MessageType::Notification,
            content: Some(content),
        }
    }

    pub fn notification_type(mut self, t: impl Into<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::Notification(
                    ref mut n,
                ),
            ) = c.content
        {
            n.notification_type = t.into();
        }
        self
    }

    pub fn persistent(mut self, v: bool) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::Notification(
                    ref mut n,
                ),
            ) = c.content
        {
            n.persistent = v;
        }
        self
    }

    pub fn show_badge(mut self, v: bool) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::Notification(
                    ref mut n,
                ),
            ) = c.content
        {
            n.show_badge = v;
        }
        self
    }

    pub fn placeholder(reason: impl Into<String>) -> Self {
        let content = MessageContent {
            content: Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::Placeholder(
                    PlaceholderContent {
                        reason: reason.into(),
                        payload: vec![],
                        fallback_text: String::new(),
                        attributes: std::collections::HashMap::new(),
                    },
                ),
            ),
        };
        Self {
            message_type: MessageType::Placeholder,
            content: Some(content),
        }
    }

    pub fn fallback_text(mut self, s: impl Into<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::Placeholder(
                    ref mut p,
                ),
            ) = c.content
        {
            p.fallback_text = s.into();
        }
        self
    }

    pub fn custom(r#type: impl Into<String>) -> Self {
        let content = MessageContent {
            content: Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::Custom(
                    CustomContent {
                        r#type: r#type.into(),
                        payload: vec![],
                        description: String::new(),
                        attributes: std::collections::HashMap::new(),
                    },
                ),
            ),
        };
        Self {
            message_type: MessageType::Custom,
            content: Some(content),
        }
    }

    pub fn payload(mut self, p: Vec<u8>) -> Self {
        if let Some(ref mut c) = self.content {
            match c.content {
                Some(flare_im_core_protocol_grpc_types::common::message_content::Content::Custom(ref mut cu)) => {
                    cu.payload = p;
                }
                Some(flare_im_core_protocol_grpc_types::common::message_content::Content::Placeholder(ref mut ph)) => {
                    ph.payload = p;
                }
                _ => {}
            }
        }
        self
    }

    pub fn metadata(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::Custom(
                    ref mut cu,
                ),
            ) = c.content
        {
            cu.attributes.insert(key.into(), value.into());
        }
        self
    }
}
