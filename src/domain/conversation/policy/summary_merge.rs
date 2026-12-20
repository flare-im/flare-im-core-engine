//! 会话摘要与本地投影字段合并。
//!
//! 服务端会话摘要是远端投影，不允许回滚 SDK 本地已经确认的读位、最新消息、
//! 本地设置和单聊身份修复结果。所有 store 在保存摘要前都应走这里。

use crate::domain::conversation::model::ConversationType;
use crate::domain::{
    Conversation, EXT_NOTIFY_ALL, EXT_SETTINGS_DIRTY, EXT_USER_SETTINGS_VERSION,
};

use crate::domain::conversation::{ReadPosition, local_cleared_through_seq};

/// 摘要同步时保留本地 remark；显式空串是本地投影的清除操作。
#[must_use]
pub fn preserve_local_remark(incoming: Option<&str>, local: Option<&str>) -> Option<String> {
    if let Some(incoming) = incoming {
        return (!incoming.trim().is_empty()).then(|| incoming.to_string());
    }
    local
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

/// 单聊 channel_id 以本地已修复的 peer 为准。
#[must_use]
pub fn preserve_local_single_chat_channel(
    conversation_type: ConversationType,
    incoming_channel: &str,
    local_channel: &str,
) -> String {
    if !conversation_type.is_single_chat_conversation() {
        return incoming_channel.to_string();
    }
    let local = local_channel.trim();
    let incoming = incoming_channel.trim();
    if !local.is_empty() && (incoming.is_empty() || incoming != local) {
        local.to_string()
    } else {
        incoming.to_string()
    }
}

/// 将 incoming 会话摘要合并到本地会话投影。
#[must_use]
pub fn merge_incoming_conversation_summary(
    local: Option<&Conversation>,
    incoming: &Conversation,
) -> Conversation {
    let mut merged = incoming.clone();
    // Only a local read command creates intent. Server summaries cannot inject it.
    crate::domain::conversation::set_read_intent(
        &mut merged,
        local.and_then(crate::domain::conversation::pending_read_seq),
    );
    let merged_read = ReadPosition::merge_with_incoming_summary(
        local
            .map(ReadPosition::from_conversation)
            .unwrap_or_default(),
        ReadPosition::from_conversation(incoming),
    );
    merged.last_read_seq = merged_read.last_read_seq;
    merged.unread_count = merged_read.unread_count;
    merged.max_seq = merged.max_seq.max(merged_read.max_seq);

    if let Some(local) = local {
        merged.updated_at_ts = merged.updated_at_ts.max(local.updated_at_ts);
        if merged.business_type.trim().is_empty() {
            merged.business_type.clone_from(&local.business_type);
        }
        if incoming.member_preview.is_empty()
            || incoming.participant_version < local.participant_version
        {
            merged.member_preview.clone_from(&local.member_preview);
        }
        merged.participant_version = local.participant_version.max(incoming.participant_version);
        if incoming.max_seq <= local.max_seq && incoming.last_read_seq <= local.last_read_seq {
            merged.mention_count = local.mention_count;
            merged.mention_me = local.mention_me;
        }
        let confirmed_floor =
            local_cleared_through_seq(&local.ext).max(local_cleared_through_seq(&merged.ext));
        merge_user_settings(local, &mut merged);
        crate::domain::conversation::set_local_cleared_through_seq(
            &mut merged.ext,
            confirmed_floor,
        );
        preserve_local_latest_message(local, incoming, &mut merged);

        merged.account.remark = preserve_local_remark(
            merged.account.remark.as_deref(),
            local.account.remark.as_deref(),
        );
        merged.channel_id = preserve_local_single_chat_channel(
            local.conversation_type,
            &merged.channel_id,
            &local.channel_id,
        );
    }

    // 名字列只存业务名：等于自己 id（对端、群或会话 id）的值不是名字；备注另存在 `remark`，
    // 不复制进名字列。
    merged.display_name = crate::domain::business_name(
        &merged.display_name,
        &[&merged.channel_id, &merged.conversation_id],
    );

    let local_cleared_floor = crate::domain::sync_visibility_floor(&merged);
    merged.visible_after_seq = local_cleared_floor;
    if local_cleared_floor > 0 {
        merged.last_read_seq = merged.last_read_seq.max(local_cleared_floor);
        merged.max_seq = merged.max_seq.max(local_cleared_floor);
        if incoming.max_seq <= local_cleared_floor {
            merged.last_message_id = None;
            merged.last_sender_id = None;
            merged.last_message_at = None;
            merged.last_message_preview = None;
            merged.last_message = None;
            merged.unread_count = 0;
        }
    }

    merged.unread_count = merged
        .unread_count
        .min(ReadPosition::from_conversation(&merged).unread_upper_bound());
    if merged.unread_count == 0 {
        merged.mention_count = 0;
        merged.mention_me = false;
    }
    crate::domain::conversation::preserve_message_projection(local, Some(incoming), &mut merged);
    merged
}

/// 将权威确认的用户偏好或本地回滚清脏落盘，绕过远端摘要合并的 `local_dirty` 粘滞保留，
/// 同时保留其余消息投影、已读水位和清理水位不变量。
#[must_use]
pub fn merge_authoritative_user_settings(
    local: Option<&Conversation>,
    incoming: &Conversation,
) -> Conversation {
    let mut merged = merge_incoming_conversation_summary(local, incoming);
    merged.is_pinned = incoming.is_pinned;
    merged.is_muted = incoming.is_muted;
    merged.is_mention_only = incoming
        .is_mention_only
        .or_else(|| local.and_then(|conversation| conversation.is_mention_only));
    merged.is_archived = incoming.is_archived;
    merged.draft = incoming.draft.clone();

    let version = settings_version(&incoming.ext)
        .max(local.map_or(0, |conversation| settings_version(&conversation.ext)));
    if version > 0 || incoming.ext.contains_key(EXT_USER_SETTINGS_VERSION) {
        merged
            .ext
            .insert(EXT_USER_SETTINGS_VERSION.to_string(), version.to_string());
    }
    let dirty = incoming
        .ext
        .get(EXT_SETTINGS_DIRTY)
        .cloned()
        .unwrap_or_else(|| "0".to_string());
    merged.ext.insert(EXT_SETTINGS_DIRTY.to_string(), dirty);
    if let Some(notify_all) = incoming.ext.get(EXT_NOTIFY_ALL) {
        merged
            .ext
            .insert(EXT_NOTIFY_ALL.to_string(), notify_all.clone());
    }
    merged
}

fn merge_user_settings(local: &Conversation, merged: &mut Conversation) {
    let local_version = settings_version(&local.ext);
    let incoming_version = settings_version(&merged.ext);
    let local_dirty = settings_dirty(&local.ext);
    let incoming_dirty = settings_dirty(&merged.ext);
    merged.is_mention_only = merged.is_mention_only.or(local.is_mention_only);

    if incoming_dirty && incoming_version >= local_version {
        for (key, value) in &local.ext {
            merged
                .ext
                .entry(key.clone())
                .or_insert_with(|| value.clone());
        }
        merged
            .ext
            .insert(EXT_SETTINGS_DIRTY.to_string(), "1".into());
    } else if local_dirty && incoming_version <= local_version {
        merged.is_pinned = local.is_pinned;
        merged.is_muted = local.is_muted;
        merged.is_mention_only = local.is_mention_only;
        merged.is_archived = local.is_archived;
        merged.draft = local.draft.clone();
        merged.ext = local.ext.clone();
    } else if incoming_version >= local_version {
        for (key, value) in &local.ext {
            merged
                .ext
                .entry(key.clone())
                .or_insert_with(|| value.clone());
        }
        if let Some(dirty) = merged.ext.get_mut(EXT_SETTINGS_DIRTY) {
            *dirty = "0".into();
        }
    } else {
        merged.is_pinned = local.is_pinned;
        merged.is_muted = local.is_muted;
        merged.is_mention_only = local.is_mention_only;
        merged.is_archived = local.is_archived;
        merged.draft = local.draft.clone();
        merged.ext = local.ext.clone();
    }
}

fn settings_version(ext: &std::collections::HashMap<String, String>) -> u64 {
    ext.get(EXT_USER_SETTINGS_VERSION)
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0)
}

fn settings_dirty(ext: &std::collections::HashMap<String, String>) -> bool {
    ext.get(EXT_SETTINGS_DIRTY)
        .is_some_and(|value| value == "1" || value.eq_ignore_ascii_case("true"))
}

fn preserve_local_latest_message(
    local: &Conversation,
    incoming: &Conversation,
    merged: &mut Conversation,
) {
    let local_has_last_message = has_last_message(local);
    let incoming_has_last_message = has_last_message(incoming);
    let incoming_preview_is_empty = incoming
        .last_message_preview
        .as_deref()
        .map(str::trim)
        .is_none_or(str::is_empty);

    if local_has_last_message
        && (incoming.max_seq <= local.max_seq
            || !incoming_has_last_message
            || incoming_preview_is_empty)
    {
        merged.last_message_id = local.last_message_id.clone();
        merged.last_sender_id = local.last_sender_id.clone();
        merged.last_message_at = local.last_message_at;
        merged.last_message_preview = local.last_message_preview.clone();
        merged.last_message = local.last_message.clone();
        merged.last_sender_nickname = local.last_sender_nickname.clone();
        merged.last_sender_avatar_url = local.last_sender_avatar_url.clone();
    }
}

fn has_last_message(conversation: &Conversation) -> bool {
    conversation
        .last_message_id
        .as_deref()
        .map(str::trim)
        .is_some_and(|value| !value.is_empty())
        || conversation
            .last_message_preview
            .as_deref()
            .map(str::trim)
            .is_some_and(|value| !value.is_empty())
        || conversation.last_message_at.unwrap_or_default() > 0
}

#[cfg(test)]
#[path = "../../../../tests/unit/domain/conversation/policy/summary_merge/tests.rs"]
mod tests;
