//! Request/response synchronization over the account's DATA connection.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use flare_im_core_protocol_grpc_types::common::{SyncRes, sync::Payload};

use crate::domain::conversation::model::user_settings::{
    ConfirmedConversationSettings, ConversationUserSettingsPatch,
};
use crate::domain::message::port::{RemoteMessage, RemoteMessageLookup};
use crate::domain::notification::{
    NotificationSettingsRemote, UpdateUserNotificationSettingsRequest, UserNotificationSettings,
};
use crate::domain::sync::{
    ConversationsPage, CriticalEventsPage, MultiSyncPage, ParticipantsPage, SnapshotPage,
    SnapshotRequest, SyncPageReply,
};
use crate::domain::{
    CONVERSATIONS_SYNC_TIMEOUT_SECS, GET_SYNC_CURSOR_TIMEOUT_SECS, QUERY_EVENTS_TIMEOUT_SECS,
    UPDATE_CURSOR_TIMEOUT_SECS,
};
use crate::error::{CoreSdkError, Result};
use crate::infrastructure::protocol::wire::{sync as response, sync_request as request};

use super::PacketSender;

const DEFAULT_TIMEOUT_SECS: u64 = 30;
const USER_SETTINGS_TIMEOUT_SECS: u64 = 10;

pub(crate) struct SyncSocket {
    sender: Arc<PacketSender>,
    device_id: String,
}

impl SyncSocket {
    pub(crate) fn new(sender: Arc<PacketSender>, device_id: impl Into<String>) -> Self {
        Self {
            sender,
            device_id: device_id.into(),
        }
    }

    async fn exchange(&self, payload: Payload, timeout_secs: u64) -> Result<SyncRes> {
        let envelope = request::envelope(&self.device_id, payload);
        self.sender
            .send_sync_and_wait(&envelope, Duration::from_secs(timeout_secs))
            .await
    }

    pub(crate) async fn request_single_page(
        &self,
        id: &str,
        after_seq: u64,
        limit: i32,
        cursor: String,
    ) -> Result<Option<SyncPageReply>> {
        self.exchange(
            request::forward_page(id, after_seq, limit, cursor),
            DEFAULT_TIMEOUT_SECS,
        )
        .await
        .map(response::single_page)
    }

    pub(crate) async fn request_backfill_page(
        &self,
        id: &str,
        before_seq: u64,
        limit: i32,
    ) -> Result<Option<SyncPageReply>> {
        self.exchange(
            request::backfill_page(id, before_seq, limit),
            DEFAULT_TIMEOUT_SECS,
        )
        .await
        .map(response::single_page)
    }

    pub(crate) async fn request_multi_conversation(
        &self,
        ids: Vec<String>,
        positions: HashMap<String, u64>,
        limit: i32,
    ) -> Result<Option<MultiSyncPage>> {
        self.exchange(
            request::multi_page(ids, positions, limit),
            DEFAULT_TIMEOUT_SECS,
        )
        .await
        .map(response::multi_page)
    }

    pub(crate) async fn request_query_events(
        &self,
        id: &str,
        after_seq: u64,
        limit: i32,
        event_types: Vec<crate::domain::sync::model::event::EventType>,
    ) -> Result<Option<CriticalEventsPage>> {
        self.exchange(
            request::critical_events(id, after_seq, limit, event_types),
            QUERY_EVENTS_TIMEOUT_SECS,
        )
        .await
        .map(response::critical_events)
    }

    pub(crate) async fn request_conversation_participants(
        &self,
        id: &str,
        known_version: u64,
        cursor: String,
        limit: i32,
    ) -> Result<ParticipantsPage> {
        let reply = self
            .exchange(
                request::participants(id, known_version, cursor, limit),
                DEFAULT_TIMEOUT_SECS,
            )
            .await?;
        response::participants(reply).ok_or_else(|| {
            CoreSdkError::general_error("unexpected conversation participants response".to_owned())
        })
    }

    pub(crate) async fn request_get_cursor(&self, id: &str) -> Result<Option<u64>> {
        self.exchange(
            request::get_cursor(&self.device_id, id),
            GET_SYNC_CURSOR_TIMEOUT_SECS,
        )
        .await
        .map(response::cursor)
    }

    pub(crate) async fn request_update_cursor(
        &self,
        id: &str,
        last_seq: u64,
        read_seq: u64,
        timestamp: i64,
    ) -> Result<()> {
        self.exchange(
            request::update_cursor(&self.device_id, id, last_seq, read_seq, timestamp),
            UPDATE_CURSOR_TIMEOUT_SECS,
        )
        .await?;
        Ok(())
    }

    pub(crate) async fn request_conversation_user_settings(
        &self,
        id: &str,
        version: u64,
        patch: ConversationUserSettingsPatch,
    ) -> Result<ConfirmedConversationSettings> {
        let reply = self
            .exchange(
                request::conversation_settings(id, version, patch),
                DEFAULT_TIMEOUT_SECS,
            )
            .await?;
        response::conversation_settings(reply)
    }

    pub(crate) async fn request_ensure_conversation(
        &self,
        id: &str,
        conversation_type: crate::domain::conversation::model::ConversationType,
        channel_id: &str,
        member_ids: Vec<String>,
    ) -> Result<bool> {
        let reply = self
            .exchange(
                request::ensure_conversation(id, conversation_type, channel_id, member_ids),
                DEFAULT_TIMEOUT_SECS,
            )
            .await?;
        response::ensure_conversation(reply)
    }

    pub(crate) async fn request_sync_snapshot(&self, req: SnapshotRequest) -> Result<SnapshotPage> {
        let reply = self
            .exchange(request::snapshot(req), CONVERSATIONS_SYNC_TIMEOUT_SECS)
            .await?;
        response::snapshot(reply)?.ok_or_else(|| {
            CoreSdkError::general_error("unexpected sync snapshot response".to_owned())
        })
    }

    pub(crate) async fn request_conversations(
        &self,
        cursor: String,
        limit: i32,
    ) -> Result<ConversationsPage> {
        let reply = self
            .exchange(
                request::conversations(cursor, limit),
                CONVERSATIONS_SYNC_TIMEOUT_SECS,
            )
            .await?;
        response::conversations(reply)?.ok_or_else(|| {
            CoreSdkError::general_error("unexpected conversations sync response".to_owned())
        })
    }

    pub(crate) async fn send_read_ack(
        &self,
        id: &str,
        read_seq: u64,
        timestamp: i64,
    ) -> Result<()> {
        let ack = request::read_ack(&self.device_id, id, read_seq, timestamp);
        self.sender.send_ack(&ack).await
    }
}

impl RemoteMessageLookup for SyncSocket {
    fn message_at_seq<'a>(&'a self, conversation_id: &'a str, seq: u64) -> RemoteMessage<'a> {
        Box::pin(async move {
            let page = self
                .request_backfill_page(conversation_id, seq.saturating_add(1), 1)
                .await?;
            page.and_then(|reply| reply.page.into_message_at_seq(seq))
                .map(crate::domain::IMMessage::try_from)
                .transpose()
        })
    }
}

#[async_trait::async_trait]
impl NotificationSettingsRemote for SyncSocket {
    async fn fetch(&self) -> Result<UserNotificationSettings> {
        let reply = self
            .exchange(request::notification_settings(), USER_SETTINGS_TIMEOUT_SECS)
            .await?;
        response::notification_settings(reply, false)
    }

    async fn update(
        &self,
        update: &UpdateUserNotificationSettingsRequest,
    ) -> Result<UserNotificationSettings> {
        let reply = self
            .exchange(
                request::update_notification_settings(update),
                USER_SETTINGS_TIMEOUT_SECS,
            )
            .await?;
        response::notification_settings(reply, true)
    }
}
