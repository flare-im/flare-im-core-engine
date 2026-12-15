use crate::domain::{IMMessage, OperationApplyResult, message_attribute_seq};
use flare_im_core_protocol::common::{
    ContentVisibility, MessageRetentionLifecycle, MessageRetentionPolicy, MessageRetentionState,
};

#[derive(Clone, Copy)]
pub enum RetentionEventKind {
    Scheduled,
    Expired,
    Purged,
}

const RETENTION_EVENT_SEQ_KEYS: [&str; 3] = [
    "lastRetentionScheduledEventSeq",
    "lastRetentionExpiredEventSeq",
    "lastRetentionPurgedEventSeq",
];

fn clear_retained_content(message: &mut IMMessage) {
    message.encoded_content.clear();
    message.text_preview.clear();
    message.content = None;
    message.quote_preview = None;
    message.extensions.clear();
    message.offline_push_info = None;
    message.attributes.remove("contentText");
    message.local_state.pending_uploads.clear();
    message.mention_users.clear();
    message.mention_all = false;
}

pub fn retention_hides_content(state: &MessageRetentionState) -> bool {
    !matches!(
        MessageRetentionLifecycle::try_from(state.lifecycle),
        Ok(MessageRetentionLifecycle::None
            | MessageRetentionLifecycle::Active
            | MessageRetentionLifecycle::Scheduled)
    ) || state.content_visibility() != ContentVisibility::Available
}

pub fn enforce_retention_visibility(message: &mut IMMessage) {
    if message.content_restricted() {
        clear_retained_content(message);
    }
}

// A durable ACK contains no retention state. The sender can see the locked item until
// history supplies the authoritative deadline. A replayed ACK must not restart the day.
pub(super) fn project_sender_ack(message: &mut IMMessage, server_time: i64) {
    if server_time <= 0 || !message.after_read() || message.retention_state.is_some() {
        return;
    }
    let earliest = [message.created_at, message.client_created_at]
        .into_iter()
        .filter(|&at| at > 0)
        .fold(server_time as u64, u64::min);
    message.retention_state = Some(MessageRetentionState {
        lifecycle: MessageRetentionLifecycle::Active.into(),
        content_visibility: ContentVisibility::Hidden.into(),
        expire_at: (earliest as i64).checked_add(86_400_000),
        ..Default::default()
    });
}

pub(crate) fn merge_retention(incoming: &mut IMMessage, existing: &IMMessage) {
    // Only a server snapshot populates the policy's hard expiry. Keep that snapshot
    // when an earlier sender ACK arrives late, including after a terminal event.
    let hard_expiry = |m: &IMMessage| m.retention_policy.as_ref().and_then(|p| p.expire_at);
    if existing.after_read()
        && hard_expiry(existing).is_some()
        && hard_expiry(incoming).is_none()
        && incoming
            .retention_state
            .as_ref()
            .is_some_and(|state| state.lifecycle() == MessageRetentionLifecycle::Active)
    {
        incoming.retention_policy = existing.retention_policy.clone();
        incoming.retention_state = existing.retention_state.clone();
    }
    // A late acknowledgment or an incomplete snapshot must never drop a protected policy.
    if existing.after_read() && !incoming.after_read() {
        incoming.retention_policy = existing.retention_policy.clone();
    }
    let latest = |message: &IMMessage| {
        RETENTION_EVENT_SEQ_KEYS
            .iter()
            .map(|key| message_attribute_seq(&message.attributes, key))
            .max()
            .unwrap_or(0)
    };
    // Server snapshots have typed lifecycle state, not the SDK's private event clocks.
    if latest(existing) > 0
        && latest(existing) >= latest(incoming)
        && !incoming
            .retention_state
            .as_ref()
            .is_some_and(retention_hides_content)
    {
        incoming.retention_policy = existing.retention_policy.clone();
        incoming.retention_state = existing.retention_state.clone();
        for key in RETENTION_EVENT_SEQ_KEYS.into_iter() {
            if let Some(value) = existing.attributes.get(key) {
                incoming.attributes.insert(key.into(), value.clone());
            }
        }
        incoming.updated_at = incoming.updated_at.max(existing.updated_at);
    }
    if let Some(previous) = existing
        .retention_state
        .as_ref()
        .filter(|state| retention_hides_content(state))
    {
        let state = incoming
            .retention_state
            .get_or_insert_with(|| previous.clone());
        if previous.lifecycle >= MessageRetentionLifecycle::Expired as i32 {
            if state.lifecycle < previous.lifecycle {
                state.first_triggered_at = previous.first_triggered_at;
                state.expire_at = previous.expire_at;
            }
            state.lifecycle = state.lifecycle.max(previous.lifecycle);
        }
        if retention_hides_content(previous) {
            state.content_visibility = state.content_visibility.max(previous.content_visibility);
        }
        state.expired_at = state.expired_at.or(previous.expired_at);
        state.purged_at = state.purged_at.or(previous.purged_at);
    }
}

/// All backends apply the same lifecycle and cross-phase ordering before persisting.
pub fn apply_retention_event(
    message: &mut IMMessage,
    kind: RetentionEventKind,
    policy: Option<&MessageRetentionPolicy>,
    state: &MessageRetentionState,
    at: i64,
    event_seq: Option<u64>,
) -> OperationApplyResult {
    if message.retention_state.as_ref().is_some_and(|previous| {
        (previous.lifecycle >= MessageRetentionLifecycle::Expired as i32
            && state.lifecycle < previous.lifecycle)
            || (retention_hides_content(previous)
                && state.content_visibility < previous.content_visibility)
    }) {
        return OperationApplyResult::IgnoredStale;
    }
    let keys = RETENTION_EVENT_SEQ_KEYS;
    if let Some(seq) = event_seq {
        let latest = keys
            .iter()
            .map(|key| message_attribute_seq(&message.attributes, key))
            .max()
            .unwrap_or(0);
        if seq <= latest {
            return OperationApplyResult::IgnoredStale;
        }
        let index = match kind {
            RetentionEventKind::Scheduled => 0,
            RetentionEventKind::Expired => 1,
            RetentionEventKind::Purged => 2,
        };
        message
            .attributes
            .insert(keys[index].to_string(), seq.to_string());
    }
    if let Some(policy) = policy {
        message.retention_policy = Some(policy.clone());
    }
    message.retention_state = Some(state.clone());
    message.updated_at = message
        .updated_at
        .max(u64::try_from(at).unwrap_or_default());
    if matches!(kind, RetentionEventKind::Purged) {
        clear_retained_content(message);
    } else {
        enforce_retention_visibility(message);
    }
    OperationApplyResult::Applied
}
