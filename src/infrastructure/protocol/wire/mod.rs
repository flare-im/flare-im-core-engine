// Remote derives let the wire DTO borrow the typed model fields during serialization.
macro_rules! model_json {
    ($model:ident $(<$generic:ident>)?, $wire:ident $(<$wire_generic:ident>)?) => {
        impl $(<$generic: serde::Serialize>)? serde::Serialize for $model $(<$generic>)? {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                <$wire $(<$wire_generic>)?>::serialize(self, serializer)
            }
        }

        impl<'de $(, $generic: serde::Deserialize<'de>)?> serde::Deserialize<'de> for $model $(<$generic>)? {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                <$wire $(<$wire_generic>)?>::deserialize(deserializer)
            }
        }

    };
}

macro_rules! model_wire {
    ($model:ident $(<$generic:ident>)?, $wire:ident $(<$wire_generic:ident>)?) => {
        model_json!($model $(<$generic>)?, $wire $(<$wire_generic>)?);

        impl $(<$generic: schemars::JsonSchema>)? schemars::JsonSchema for $model $(<$generic>)? {
            fn schema_name() -> std::borrow::Cow<'static, str> {
                <$wire $(<$wire_generic>)?>::schema_name()
            }

            fn schema_id() -> std::borrow::Cow<'static, str> {
                <$wire $(<$wire_generic>)?>::schema_id()
            }

            fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
                <$wire $(<$wire_generic>)?>::json_schema(generator)
            }
        }
    };
}

pub(crate) mod capability;
mod configuration;
pub(crate) mod content;
mod conversation;
mod conversation_views;
mod identities;
mod link_events;
mod local_queries;
mod media;
mod media_save;
mod message;
pub(crate) mod message_action;
mod message_json;
mod message_views;
pub(crate) mod notification;
mod notification_alerts;
mod notification_settings;
pub(crate) mod outbound;
pub(crate) mod presence;
mod projection_storage;
mod push;
pub(crate) mod reachability;
pub(crate) mod realtime;
mod retention;
pub(crate) mod send_ack;
pub(crate) mod sync;
pub(crate) mod sync_request;
mod sync_views;
mod timeline;
