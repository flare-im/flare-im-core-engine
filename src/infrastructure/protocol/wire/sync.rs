//! 同步请求、回包和共享记录的协议表示。

use flare_im_core_protocol_grpc_types::common::{
    ConversationSyncSlice, SingleConversationSyncRes, SnapshotConversationRow, SyncRecoveryHint,
    SyncRes, SyncSessionHints, SyncSliceItem, SyncSnapshotSync, SyncSnapshotSyncRes,
    SyncStaleContext, sync_res, sync_slice_item::Payload,
};
use prost::Message;

use crate::domain::conversation::model::user_settings::ConfirmedConversationSettings;
use crate::domain::notification::UserNotificationSettings;
use crate::domain::sync::port::SyncRecordCodec;
use crate::domain::sync::{
    ConversationsPage, CriticalEventsPage, MultiSyncPage, ParticipantsPage, SnapshotEntry,
    SnapshotPage, SnapshotRequest, SnapshotRow, SyncPage, SyncPageEntry, SyncPageItem,
    SyncPageReply,
};
use crate::domain::{Conversation, ConversationParticipant};
use crate::error::{CoreSdkError, ErrorCode, Result};

pub(crate) const SYNC_RECORD_CODEC: SyncRecordCodec = SyncRecordCodec {
    incoming_ack: super::send_ack::synthetic_ack_from_incoming,
    message_content: Message::encode_to_vec,
    message_delete: Message::encode_to_vec,
    event: Message::encode_to_vec,
};

fn entry(item: SyncSliceItem) -> SyncPageEntry {
    SyncPageEntry {
        conversation_seq: item.conversation_seq,
        item: match item.payload {
            Some(Payload::Message(message)) => SyncPageItem::Message(message),
            Some(Payload::Event(event)) => SyncPageItem::Event(event),
            Some(Payload::Skip(_)) | Some(Payload::Tombstone(_)) => SyncPageItem::Absent,
            None => SyncPageItem::Missing,
        },
    }
}

impl From<&SingleConversationSyncRes> for SyncPage {
    fn from(response: &SingleConversationSyncRes) -> Self {
        Self {
            conversation_id: response.conversation_id.clone(),
            entries: response.items.iter().cloned().map(entry).collect(),
            max_conversation_seq: response.max_conversation_seq,
            next_cursor: response.next_cursor.clone(),
            has_more: response.has_more,
        }
    }
}

impl From<SingleConversationSyncRes> for SyncPage {
    fn from(response: SingleConversationSyncRes) -> Self {
        Self {
            conversation_id: response.conversation_id,
            entries: response.items.into_iter().map(entry).collect(),
            max_conversation_seq: response.max_conversation_seq,
            next_cursor: response.next_cursor,
            has_more: response.has_more,
        }
    }
}

impl From<ConversationSyncSlice> for SyncPage {
    fn from(slice: ConversationSyncSlice) -> Self {
        Self {
            conversation_id: slice.conversation_id,
            entries: slice.items.into_iter().map(entry).collect(),
            max_conversation_seq: slice.max_conversation_seq,
            next_cursor: slice.next_cursor,
            has_more: slice.has_more,
        }
    }
}

impl TryFrom<SnapshotConversationRow> for SnapshotEntry {
    type Error = CoreSdkError;

    fn try_from(mut row: SnapshotConversationRow) -> Result<Self> {
        Ok(Self {
            summary: row.summary.take().map(Conversation::try_from).transpose()?,
            last_message_at_ms: u64::try_from(row.last_message_at).unwrap_or_default(),
            row: row.into(),
        })
    }
}

impl From<SnapshotConversationRow> for SnapshotRow {
    fn from(row: SnapshotConversationRow) -> Self {
        Self {
            conversation_id: row.conversation_id,
            messages: row.messages,
            last_conversation_seq: row.last_conversation_seq,
            last_read_seq: row.last_read_seq,
            unread_count: u32::try_from(row.unread_count).unwrap_or_default(),
        }
    }
}

impl From<SnapshotRequest> for SyncSnapshotSync {
    fn from(request: SnapshotRequest) -> Self {
        match request {
            SnapshotRequest::Home {
                cursor,
                page_limit,
                message_limit,
            } => Self {
                messages_per_conversation: message_limit,
                include_conversations: true,
                snapshot_cursor: cursor,
                newest_first: true,
                conversation_page_limit: page_limit,
                ..Self::default()
            },
            SnapshotRequest::Conversation { id, message_limit } => Self {
                conversation_ids: vec![id],
                messages_per_conversation: message_limit,
                conversation_page_limit: 1,
                ..Self::default()
            },
        }
    }
}

impl TryFrom<SyncSnapshotSyncRes> for SnapshotPage {
    type Error = CoreSdkError;

    fn try_from(response: SyncSnapshotSyncRes) -> Result<Self> {
        Ok(Self {
            conversations: response
                .conversations
                .into_iter()
                .map(SnapshotEntry::try_from)
                .collect::<Result<_>>()?,
            next_cursor: response.next_cursor,
            has_more: response.has_more,
        })
    }
}

pub(crate) fn snapshot_cutover_required(
    stale: Option<&SyncStaleContext>,
    hints: Option<&SyncSessionHints>,
) -> bool {
    let requires_snapshot = |code| {
        matches!(
            SyncRecoveryHint::try_from(code).ok(),
            Some(SyncRecoveryHint::RefetchSnapshot | SyncRecoveryHint::ResyncConversation)
        )
    };
    stale.is_some_and(|context| requires_snapshot(context.recommended_action))
        || hints.is_some_and(|hints| requires_snapshot(hints.recovery_hint))
}

pub(crate) fn single_page(response: SyncRes) -> Option<SyncPageReply> {
    let sync_res::Payload::SingleConversation(reply) = response.payload? else {
        return None;
    };
    let snapshot_required = snapshot_cutover_required(reply.stale.as_ref(), reply.hints.as_ref());
    Some(SyncPageReply {
        page: reply.into(),
        snapshot_required,
    })
}

pub(crate) fn multi_page(response: SyncRes) -> Option<MultiSyncPage> {
    let sync_res::Payload::MultiConversation(reply) = response.payload? else {
        return None;
    };
    Some(MultiSyncPage {
        slices: reply.slices.into_iter().map(SyncPage::from).collect(),
        has_more: reply.has_more,
    })
}

pub(crate) fn critical_events(response: SyncRes) -> Option<CriticalEventsPage> {
    let sync_res::Payload::QueryEvents(reply) = response.payload? else {
        return None;
    };
    let snapshot_required = snapshot_cutover_required(reply.stale.as_ref(), reply.hints.as_ref());
    let envelope = reply.envelope.unwrap_or_default();
    Some(CriticalEventsPage {
        events: envelope.events,
        max_conversation_seq: envelope.max_conversation_seq,
        has_more: envelope.has_more,
        snapshot_required,
    })
}

pub(crate) fn participants(response: SyncRes) -> Option<ParticipantsPage> {
    let sync_res::Payload::ConversationParticipants(reply) = response.payload? else {
        return None;
    };
    Some(ParticipantsPage {
        participants: reply
            .participants
            .into_iter()
            .map(ConversationParticipant::from)
            .collect(),
        participant_version: reply.participant_version,
        next_cursor: reply.next_cursor,
        has_more: reply.has_more,
    })
}

pub(crate) fn cursor(response: SyncRes) -> Option<u64> {
    let sync_res::Payload::GetSyncCursor(reply) = response.payload? else {
        return None;
    };
    reply.cursor.map(|cursor| cursor.last_conversation_seq)
}

pub(crate) fn ensure_conversation(response: SyncRes) -> Result<bool> {
    match response.payload {
        Some(sync_res::Payload::EnsureConversation(reply)) => Ok(reply.ok),
        _ => Err(CoreSdkError::localized(
            ErrorCode::GeneralError,
            "unexpected ensure conversation sync response",
        )),
    }
}

pub(crate) fn conversation_settings(response: SyncRes) -> Result<ConfirmedConversationSettings> {
    let Some(sync_res::Payload::ConversationUserSettings(reply)) = response.payload else {
        return Err(CoreSdkError::localized(
            ErrorCode::GeneralError,
            "unexpected conversation user settings sync response",
        ));
    };
    let settings = reply.settings.ok_or_else(|| {
        CoreSdkError::localized(
            ErrorCode::GeneralError,
            "conversation user settings sync response missing settings",
        )
    })?;
    Ok(ConfirmedConversationSettings {
        history_cleared_through_seq: settings.history_cleared_through_seq,
        is_pinned: settings.is_pinned,
        is_muted: settings.is_muted,
        is_mention_only: settings.is_mention_only,
        is_archived: settings.is_archived,
        draft: settings.draft,
        notify_all: settings.notify_all,
        settings_version: settings.settings_version,
    })
}

pub(crate) fn snapshot(response: SyncRes) -> Result<Option<SnapshotPage>> {
    match response.payload {
        Some(sync_res::Payload::SyncSnapshotRes(reply)) => SnapshotPage::try_from(reply).map(Some),
        _ => Ok(None),
    }
}

pub(crate) fn conversations(response: SyncRes) -> Result<Option<ConversationsPage>> {
    let Some(sync_res::Payload::Conversations(reply)) = response.payload else {
        return Ok(None);
    };
    Ok(Some(ConversationsPage {
        conversations: reply
            .conversations
            .into_iter()
            .map(Conversation::try_from)
            .collect::<Result<_>>()?,
        next_cursor: reply.next_cursor,
        has_more: reply.has_more,
    }))
}

pub(crate) fn notification_settings(
    response: SyncRes,
    update: bool,
) -> Result<UserNotificationSettings> {
    match (response.payload, update) {
        (Some(sync_res::Payload::GetUserNotificationSettings(reply)), false) => {
            Ok(super::notification::settings_of(reply.settings.as_ref()))
        }
        (Some(sync_res::Payload::UserNotificationSettings(reply)), true) => {
            Ok(super::notification::settings_of(reply.settings.as_ref()))
        }
        _ => Err(CoreSdkError::localized(
            ErrorCode::GeneralError,
            "unexpected user notification settings sync response",
        )),
    }
}

pub(crate) fn remote_error_retryable(code: i32) -> Option<bool> {
    use flare_im_core_protocol_grpc_types::common::ErrorCode as WireError;
    let code = WireError::try_from(code).ok()?;
    Some(matches!(
        code,
        WireError::ResourceExhausted
            | WireError::RateLimited
            | WireError::SlowDown
            | WireError::NeedsRetry
            | WireError::Timeout
            | WireError::Unavailable
    ))
}

/// The server sends either a bare watermark or a page cursor prefixed by the watermark.
pub(crate) fn cursor_watermark_ms(cursor: &str) -> u64 {
    let ms_part = cursor.split_once('|').map(|(ms, _)| ms).unwrap_or(cursor);
    ms_part.trim().parse::<u64>().unwrap_or_default()
}

#[cfg(test)]
#[path = "../../../../tests/unit/infrastructure/protocol/wire/sync/tests.rs"]
mod tests;
