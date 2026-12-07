//! Synchronous DATA requests and their wire representations.

use std::collections::HashMap;

use flare_im_core_protocol_grpc_types::common::{
    Ack, ConversationParticipantsSync, ConversationUserSettingsSync, ConversationsSync,
    EnsureConversationSync, GetSyncCursorSync, GetUserNotificationSettingsSync,
    MultiConversationSync, MultiDeviceCursor, QueryEventsSync, ReadAck, SingleConversationSync,
    Sync, UpdateSyncCursorSync, ack, sync::Payload,
};

use crate::domain::conversation::model::user_settings::ConversationUserSettingsPatch;
use crate::domain::notification::UpdateUserNotificationSettingsRequest;
use crate::domain::sync::SnapshotRequest;

pub(crate) fn envelope(device_id: &str, payload: Payload) -> Sync {
    Sync {
        device_id: device_id.to_owned(),
        payload: Some(payload),
    }
}

pub(crate) fn forward_page(id: &str, after_seq: u64, limit: i32, cursor: String) -> Payload {
    Payload::SingleConversation(SingleConversationSync {
        conversation_id: id.to_owned(),
        after_conversation_seq: after_seq,
        cursor,
        limit,
        ..Default::default()
    })
}

pub(crate) fn backfill_page(id: &str, before_seq: u64, limit: i32) -> Payload {
    Payload::SingleConversation(SingleConversationSync {
        conversation_id: id.to_owned(),
        before_conversation_seq: before_seq,
        limit,
        ..Default::default()
    })
}

pub(crate) fn multi_page(ids: Vec<String>, positions: HashMap<String, u64>, limit: i32) -> Payload {
    Payload::MultiConversation(MultiConversationSync {
        conversation_ids: ids,
        last_conversation_seq_per_conversation: positions,
        limit_per_conversation: limit,
    })
}

pub(crate) fn critical_events(
    id: &str,
    after_seq: u64,
    limit: i32,
    event_types: Vec<crate::domain::sync::model::event::EventType>,
) -> Payload {
    Payload::QueryEvents(QueryEventsSync {
        conversation_id: id.to_owned(),
        after_conversation_seq: after_seq,
        limit,
        event_types: event_types.into_iter().map(|kind| kind as i32).collect(),
        include_deleted: true,
        client_last_applied_conversation_seq: after_seq,
        ..Default::default()
    })
}

pub(crate) fn participants(id: &str, version: u64, cursor: String, limit: i32) -> Payload {
    Payload::ConversationParticipants(ConversationParticipantsSync {
        conversation_id: id.to_owned(),
        known_participant_version: version,
        cursor,
        limit,
        include_removed: false,
    })
}

pub(crate) fn get_cursor(device_id: &str, id: &str) -> Payload {
    Payload::GetSyncCursor(GetSyncCursorSync {
        device_id: device_id.to_owned(),
        conversation_id: id.to_owned(),
        ..Default::default()
    })
}

pub(crate) fn update_cursor(
    device_id: &str,
    id: &str,
    last_seq: u64,
    read_seq: u64,
    updated_at: i64,
) -> Payload {
    Payload::UpdateSyncCursor(UpdateSyncCursorSync {
        cursor: Some(MultiDeviceCursor {
            device_id: device_id.to_owned(),
            conversation_id: id.to_owned(),
            last_conversation_seq: last_seq,
            last_read_seq: read_seq,
            last_sync_at: updated_at,
            last_message_seq: 0,
        }),
    })
}

pub(crate) fn conversation_settings(
    id: &str,
    version: u64,
    patch: ConversationUserSettingsPatch,
) -> Payload {
    Payload::ConversationUserSettings(ConversationUserSettingsSync {
        conversation_id: id.to_owned(),
        base_settings_version: version,
        is_pinned: patch.is_pinned,
        is_muted: patch.is_muted,
        is_archived: patch.is_archived,
        draft: patch.draft,
        clear_history_through_seq: patch.clear_history_through_seq,
        notify_all: patch.notify_all,
    })
}

pub(crate) fn notification_settings() -> Payload {
    Payload::GetUserNotificationSettings(GetUserNotificationSettingsSync {})
}

pub(crate) fn update_notification_settings(
    request: &UpdateUserNotificationSettingsRequest,
) -> Payload {
    Payload::UserNotificationSettings(request.into())
}

pub(crate) fn ensure_conversation(
    id: &str,
    conversation_type: crate::domain::conversation::model::ConversationType,
    channel_id: &str,
    member_ids: Vec<String>,
) -> Payload {
    Payload::EnsureConversation(EnsureConversationSync {
        conversation_id: id.to_owned(),
        conversation_type: conversation_type.projection_code(),
        business_type: conversation_type.as_str().to_owned(),
        channel_id: channel_id.to_owned(),
        member_ids,
    })
}

pub(crate) fn snapshot(request: SnapshotRequest) -> Payload {
    Payload::SyncSnapshot(request.into())
}

pub(crate) fn conversations(cursor: String, limit: i32) -> Payload {
    Payload::Conversations(ConversationsSync {
        cursor,
        limit,
        ..Default::default()
    })
}

pub(crate) fn read_ack(device_id: &str, conversation_id: &str, read_seq: u64, now: i64) -> Ack {
    let ack_id = format!("read:{conversation_id}:{read_seq}");
    let device_id = device_id.trim();
    Ack {
        ack_id: Some(ack_id.clone()),
        ack_at: Some(now),
        payload: Some(ack::Payload::Read(ReadAck {
            conversation_id: conversation_id.to_owned(),
            read_seq,
            device_id: (!device_id.is_empty()).then(|| device_id.to_owned()),
            ack_id: Some(ack_id),
        })),
    }
}
