use super::{
    APP_CARD_ANNOUNCEMENT, APP_CARD_SCHEDULE, APP_CARD_TASK, APP_CARD_VOTE, ContentBuilder,
    app_card, set_json_payload, update_json_payload,
};
use flare_proto::common::{
    CustomContent, MessageContent, MessageType, NotificationContent, PlaceholderContent,
    SystemContent,
};
use serde_json::json;

impl ContentBuilder {
    pub fn system(event_kind: impl Into<String>, body: impl Into<String>) -> Self {
        let content = MessageContent {
            content: Some(flare_proto::common::message_content::Content::System(
                SystemContent {
                    event_kind: event_kind.into(),
                    body: body.into(),
                    attributes: std::collections::HashMap::new(),
                    payload: vec![],
                },
            )),
        };
        Self {
            message_type: MessageType::System,
            content: Some(content),
        }
    }

    pub fn data(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_proto::common::message_content::Content::System(ref mut s)) =
                c.content
        {
            s.attributes.insert(key.into(), value.into());
        }
        self
    }

    pub fn notification(title: impl Into<String>, body: impl Into<String>) -> Self {
        let content = MessageContent {
            content: Some(flare_proto::common::message_content::Content::Notification(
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
            )),
        };
        Self {
            message_type: MessageType::Notification,
            content: Some(content),
        }
    }

    pub fn notification_type(mut self, t: impl Into<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_proto::common::message_content::Content::Notification(ref mut n)) =
                c.content
        {
            n.notification_type = t.into();
        }
        self
    }

    pub fn persistent(mut self, v: bool) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_proto::common::message_content::Content::Notification(ref mut n)) =
                c.content
        {
            n.persistent = v;
        }
        self
    }

    pub fn show_badge(mut self, v: bool) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_proto::common::message_content::Content::Notification(ref mut n)) =
                c.content
        {
            n.show_badge = v;
        }
        self
    }

    pub fn vote(
        vote_id: impl Into<String>,
        title: impl Into<String>,
        options: Vec<String>,
    ) -> Self {
        let vote_id = vote_id.into();
        let mut card = app_card(String::new(), APP_CARD_VOTE, title);
        card.summary = options.join(", ");
        set_json_payload(
            &mut card,
            json!({
                "vote_id": vote_id,
                "options": options,
                "participant_user_ids": [],
            }),
        );
        let content = MessageContent {
            content: Some(flare_proto::common::message_content::Content::AppCard(card)),
        };
        Self {
            message_type: MessageType::AppCard,
            content: Some(content),
        }
    }

    pub fn vote_participant_user_ids(mut self, ids: Vec<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_proto::common::message_content::Content::AppCard(ref mut v)) =
                c.content
            && v.card_type == APP_CARD_VOTE
        {
            update_json_payload(v, "participant_user_ids", json!(ids));
        }
        self
    }

    pub fn task(task_id: impl Into<String>, title: impl Into<String>) -> Self {
        let task_id = task_id.into();
        let mut card = app_card(String::new(), APP_CARD_TASK, title);
        set_json_payload(
            &mut card,
            json!({
                "task_id": task_id,
                "status": "",
                "participant_user_ids": [],
            }),
        );
        let content = MessageContent {
            content: Some(flare_proto::common::message_content::Content::AppCard(card)),
        };
        Self {
            message_type: MessageType::AppCard,
            content: Some(content),
        }
    }

    pub fn status(mut self, s: impl Into<String>) -> Self {
        let status = s.into();
        if let Some(ref mut c) = self.content
            && let Some(flare_proto::common::message_content::Content::AppCard(ref mut t)) =
                c.content
            && t.card_type == APP_CARD_TASK
        {
            update_json_payload(t, "status", json!(status));
        }
        self
    }

    pub fn task_participant_user_ids(mut self, ids: Vec<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_proto::common::message_content::Content::AppCard(ref mut t)) =
                c.content
            && t.card_type == APP_CARD_TASK
        {
            update_json_payload(t, "participant_user_ids", json!(ids));
        }
        self
    }

    pub fn schedule(schedule_id: impl Into<String>, title: impl Into<String>) -> Self {
        let schedule_id = schedule_id.into();
        let mut card = app_card(String::new(), APP_CARD_SCHEDULE, title);
        set_json_payload(
            &mut card,
            json!({
                "schedule_id": schedule_id,
                "start_time_ms": 0,
                "end_time_ms": 0,
                "participant_user_ids": [],
            }),
        );
        let content = MessageContent {
            content: Some(flare_proto::common::message_content::Content::AppCard(card)),
        };
        Self {
            message_type: MessageType::AppCard,
            content: Some(content),
        }
    }

    pub fn schedule_times_ms(mut self, start_ms: i64, end_ms: i64) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_proto::common::message_content::Content::AppCard(ref mut s)) =
                c.content
            && s.card_type == APP_CARD_SCHEDULE
        {
            update_json_payload(s, "start_time_ms", json!(start_ms));
            update_json_payload(s, "end_time_ms", json!(end_ms));
        }
        self
    }

    pub fn schedule_participant_user_ids(mut self, ids: Vec<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_proto::common::message_content::Content::AppCard(ref mut sch)) =
                c.content
            && sch.card_type == APP_CARD_SCHEDULE
        {
            update_json_payload(sch, "participant_user_ids", json!(ids));
        }
        self
    }

    pub fn announcement(title: impl Into<String>, body: impl Into<String>) -> Self {
        let mut card = app_card(String::new(), APP_CARD_ANNOUNCEMENT, title);
        card.summary = body.into();
        set_json_payload(&mut card, json!({ "pinned": false }));
        let content = MessageContent {
            content: Some(flare_proto::common::message_content::Content::AppCard(card)),
        };
        Self {
            message_type: MessageType::AppCard,
            content: Some(content),
        }
    }

    pub fn pinned(mut self, v: bool) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_proto::common::message_content::Content::AppCard(ref mut a)) =
                c.content
            && a.card_type == APP_CARD_ANNOUNCEMENT
        {
            update_json_payload(a, "pinned", json!(v));
        }
        self
    }

    pub fn placeholder(reason: impl Into<String>) -> Self {
        let content = MessageContent {
            content: Some(flare_proto::common::message_content::Content::Placeholder(
                PlaceholderContent {
                    reason: reason.into(),
                    payload: vec![],
                    fallback_text: String::new(),
                    attributes: std::collections::HashMap::new(),
                },
            )),
        };
        Self {
            message_type: MessageType::Placeholder,
            content: Some(content),
        }
    }

    pub fn fallback_text(mut self, s: impl Into<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_proto::common::message_content::Content::Placeholder(ref mut p)) =
                c.content
        {
            p.fallback_text = s.into();
        }
        self
    }

    pub fn custom(r#type: impl Into<String>) -> Self {
        let content = MessageContent {
            content: Some(flare_proto::common::message_content::Content::Custom(
                CustomContent {
                    r#type: r#type.into(),
                    payload: vec![],
                    description: String::new(),
                    attributes: std::collections::HashMap::new(),
                },
            )),
        };
        Self {
            message_type: MessageType::Custom,
            content: Some(content),
        }
    }

    pub fn payload(mut self, p: Vec<u8>) -> Self {
        if let Some(ref mut c) = self.content {
            match c.content {
                Some(flare_proto::common::message_content::Content::Custom(ref mut cu)) => {
                    cu.payload = p;
                }
                Some(flare_proto::common::message_content::Content::Placeholder(ref mut ph)) => {
                    ph.payload = p;
                }
                _ => {}
            }
        }
        self
    }

    pub fn metadata(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_proto::common::message_content::Content::Custom(ref mut cu)) =
                c.content
        {
            cu.attributes.insert(key.into(), value.into());
        }
        self
    }
}
