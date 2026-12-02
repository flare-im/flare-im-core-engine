/// 与 `CardContent` 一致；JSON camelCase（如 `cardType`）
#[derive(Debug, Clone)]
pub struct CardElem {
    pub card_type: String,
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub avatar: String,
    pub extra: std::collections::HashMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct LinkCardElem {
    pub url: String,
    pub title: String,
    pub description: String,
    pub thumbnail_url: String,
    pub site_name: String,
}

/// Application-defined card. Core carries the payload and action descriptors as supplied.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AppCardElem {
    pub app_id: String,
    pub card_type: String,
    pub title: String,
    pub subtitle: String,
    pub summary: String,
    pub thumbnail_url: String,
    pub payload_schema: String,
    pub payload: Vec<u8>,
    pub actions: Vec<AppCardActionElem>,
    pub attributes: std::collections::HashMap<String, String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AppCardActionElem {
    pub id: String,
    pub label: String,
    pub action_type: String,
    pub target: String,
    pub attributes: std::collections::HashMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct SystemElem {
    pub event_kind: String,
    pub body: String,
    pub data: std::collections::HashMap<String, String>,
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct NotificationElem {
    pub title: String,
    pub body: String,
    pub notification_type: String,
    pub data: std::collections::HashMap<String, String>,
    pub target_user_ids: Vec<String>,
    pub target_role_id: String,
    pub notify_all: bool,
    pub persistent: bool,
    pub show_in_list: bool,
    pub show_badge: bool,
    pub play_sound: bool,
}

#[derive(Debug, Clone)]
pub struct CustomElem {
    pub r#type: String,
    pub payload: Vec<u8>,
    pub description: String,
    pub metadata: std::collections::HashMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct PlaceholderElem {
    pub reason: String,
    pub payload: Vec<u8>,
    pub fallback_text: String,
    pub metadata: std::collections::HashMap<String, String>,
}
