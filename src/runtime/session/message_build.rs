//! 消息构建 Facade — 所有 `create_*` 必须传入 `conversation_id`；当前用户与 channel 由 SDK/会话内部解析，产出 [`crate::domain::message::model::IMMessage`]。
//! 与 [`super::MessageApi::send`] 配合：先构建再发送。实现委托 [`MessageBuilderService`]。
//!
//! 发送前根据本地 [`Conversation`] 记录直接写入消息的 `channel_id` 与 `conversation_type`（映射为 proto 枚举），供 Orchestrator 构建推送目标。

use std::sync::Arc;

use crate::application::commands::{ForwardableCards, MessageDraftRouting};
use crate::domain::content::policy::message_builder::MessageBuilderServiceFor;
use crate::domain::content::{
    BuildCardRequest, BuildLinkCardRequest, BuildLocationRequest, BuildMiniProgramRequest,
    BuildRichDocRequest, BuildScheduleRequest, BuildStickerRequest, BuiltContent,
};
use crate::domain::conversation::model::id as conversation_id;
use crate::domain::message::model::IMMessage;
use crate::domain::{ConversationIdentityService, ConversationStore, UserReader};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::runtime::executor::PlatformClock;
use crate::runtime::session::CurrentUserIdStore;
use flare_proto::common::ImageInfo;

type MessageBuilderService = MessageBuilderServiceFor<PlatformClock>;

#[derive(Clone, Debug)]
pub struct CreateLocationRequest {
    pub conversation_id: String,
    pub longitude: f64,
    pub latitude: f64,
    pub address: String,
    pub title: String,
    pub zoom: Option<u8>,
    pub snapshot_url: Option<String>,
    pub snapshot_local_path: Option<String>,
}

#[derive(Clone, Debug)]
pub struct CreateStickerRequest {
    pub conversation_id: String,
    pub sticker_id: String,
    pub package_id: Option<String>,
    pub url: Option<String>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub sticker_format: Option<String>,
}

#[derive(Clone, Debug)]
pub struct CreateRichDocRequest {
    pub conversation_id: String,
    pub doc_json: String,
    pub content_schema: String,
    pub plain_text: String,
    pub input_format: Option<String>,
    pub input_format_version: Option<i32>,
    pub source_payload: Option<std::collections::HashMap<String, String>>,
    pub title: Option<String>,
    pub search_text: Option<String>,
    pub render_hints_json: Option<String>,
}

#[async_trait::async_trait]
impl ForwardableCards for crate::runtime::extension::host::capability::CapabilityApi {
    async fn forwardable(&self, card: &flare_im_plugin_protocol::ui::PluginMessage) -> bool {
        self.plugin_card_forwardable(card).await
    }
}

/// 多类型消息的构建入口（不负责发送）。
#[derive(Clone)]
pub struct MessageBuildApi {
    session_guard: crate::runtime::session::guard::SessionGuard,
    draft: MessageDraftRouting,
}

impl MessageBuildApi {
    pub(crate) fn for_session(mut self, watch: crate::runtime::session::SessionEndWatch) -> Self {
        self.session_guard.bind(watch);
        self
    }

    pub fn new(
        current_user_id: CurrentUserIdStore,
        conversations: Arc<dyn ConversationStore>,
        profiles: Arc<dyn UserReader>,
    ) -> Self {
        Self {
            session_guard: crate::runtime::session::guard::SessionGuard::new(
                current_user_id,
                "message builder",
            ),
            draft: MessageDraftRouting::new(conversations, profiles),
        }
    }

    /// 让转发记录收下声明了 `forwardable` 的插件卡片（与菜单的「转发」同一份目录判定）；
    /// 不接的话插件卡片一律不能转发。
    pub fn with_plugin_cards(
        self,
        capability: Arc<crate::runtime::extension::host::capability::CapabilityApi>,
    ) -> Self {
        self.with_forwardable_cards(capability)
    }

    pub(crate) fn with_forwardable_cards(mut self, cards: Arc<dyn ForwardableCards>) -> Self {
        self.draft = self.draft.with_forwardable_cards(cards);
        self
    }

    async fn current_sender_id(&self) -> Result<String> {
        self.session_guard
            .capture_user()
            .await?
            .ok_or_else(|| CoreSdkError::localized(ErrorCode::NotConnected, "未连接"))
    }

    /// 用本地会话行的 `channel_id`、`conversation_type` 覆盖消息对应字段（SDK 类型映射为 proto）。
    async fn apply_conversation_routing(
        &self,
        conversation_id: &str,
        msg: IMMessage,
    ) -> Result<IMMessage> {
        let current_user_id = self.current_sender_id().await?;
        self.session_guard
            .run(
                self.draft
                    .route_message(conversation_id, msg, &current_user_id),
            )
            .await
    }

    pub async fn create_text(
        &self,
        conversation_id: &str,
        text: &str,
        mention_all: bool,
        mention_user_ids: &[String],
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let mentions = self
            .draft
            .resolve_text_mentions(conversation_id, text, &sender_id, mention_user_ids)
            .await;
        let msg = MessageBuilderService::build_resolved_text(
            conversation_id,
            &sender_id,
            text,
            None,
            mention_all,
            mentions,
        )?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub async fn create_quote(
        &self,
        conversation_id: &str,
        quoted_message_id: &str,
        text: &str,
        quoted_sender_id: Option<&str>,
        quoted_text_preview: Option<&str>,
        quoted_content: Option<BuiltContent>,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = MessageBuilderService::build_quote(
            conversation_id,
            &sender_id,
            quoted_message_id,
            text,
            quoted_sender_id,
            quoted_text_preview,
            quoted_content,
        )?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub async fn create_thread_reply(
        &self,
        conversation_id: &str,
        thread_id: &str,
        text: &str,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = MessageBuilderService::build_thread_reply(
            conversation_id,
            &sender_id,
            thread_id,
            text,
        )?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    /// 源消息里有不能转发的（撤回或删除的、没声明 `forwardable` 的插件卡片）就整个拒绝：
    /// `INVALID_PARAMETER`，被拒的源消息 id 放在结构化的 `refusedMessageIds`
    /// （[`crate::refused_message_ids`]）；原因 `sdk.message.forward.not_forwardable: <id>, …` 只给人看。
    pub async fn create_forward(
        &self,
        conversation_id: &str,
        merge: bool,
        title: &str,
        mut sources: Vec<IMMessage>,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        self.draft.refuse_unforwardable(&sources).await?;
        self.draft.name_forward_sources(&mut sources).await?;
        let msg = MessageBuilderService::build_forward(
            conversation_id,
            &sender_id,
            merge,
            title,
            &sources,
        )?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub async fn create_with_content(
        &self,
        conversation_id: &str,
        content: BuiltContent,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg =
            MessageBuilderService::build_with_content(conversation_id, &sender_id, content, None)?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub async fn create_image(&self, conversation_id: &str, image_id: &str) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = MessageBuilderService::build_image(conversation_id, &sender_id, image_id, None)?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub async fn create_image_with_thumbnail(
        &self,
        conversation_id: &str,
        source_image_id: &str,
        thumbnail_image_id: &str,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = MessageBuilderService::build_image_with_thumbnail(
            conversation_id,
            &sender_id,
            source_image_id,
            thumbnail_image_id,
            None,
        )?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub async fn create_image_group(
        &self,
        conversation_id: &str,
        images: Vec<ImageInfo>,
        description: impl Into<String>,
        metadata: std::collections::HashMap<String, String>,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = MessageBuilderService::build_image_group(
            conversation_id,
            &sender_id,
            images,
            description,
            metadata,
            None,
        )?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub async fn create_video(&self, conversation_id: &str, video_id: &str) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = MessageBuilderService::build_video(conversation_id, &sender_id, video_id, None)?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub async fn create_audio(&self, conversation_id: &str, audio_id: &str) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = MessageBuilderService::build_audio(conversation_id, &sender_id, audio_id, None)?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub async fn create_file(&self, conversation_id: &str, file_id: &str) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = MessageBuilderService::build_file(conversation_id, &sender_id, file_id, None)?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub async fn create_location(&self, request: CreateLocationRequest) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let conversation_id = request.conversation_id.clone();
        let msg = MessageBuilderService::build_location(BuildLocationRequest {
            conversation_id: request.conversation_id,
            sender_id,
            longitude: request.longitude,
            latitude: request.latitude,
            address: request.address,
            title: request.title,
            zoom: request.zoom,
            snapshot_url: request.snapshot_url,
            snapshot_local_path: request.snapshot_local_path,
            channel_id: None,
        })?;
        self.apply_conversation_routing(&conversation_id, msg).await
    }

    /// A card message. `attributes` become the card elem's `extra`
    /// (`CardContent.attributes`), such as a shared person's `referrerId`.
    #[allow(clippy::too_many_arguments)]
    pub async fn create_card(
        &self,
        conversation_id: &str,
        id: &str,
        card_type: Option<&str>,
        title: Option<&str>,
        subtitle: Option<&str>,
        avatar: Option<&str>,
        attributes: Option<std::collections::HashMap<String, String>>,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let ct = match card_type {
            Some(s) if !s.is_empty() => s,
            _ => "user",
        };
        let msg = MessageBuilderService::build_card(BuildCardRequest {
            conversation_id: conversation_id.to_string(),
            sender_id,
            id: id.to_string(),
            card_type: ct.to_string(),
            title: title.unwrap_or("").to_string(),
            subtitle: subtitle.unwrap_or("").to_string(),
            avatar: avatar.unwrap_or("").to_string(),
            channel_id: None,
            attributes,
        })?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub async fn create_sticker(&self, request: CreateStickerRequest) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let conversation_id = request.conversation_id.clone();
        let msg = MessageBuilderService::build_sticker_with(BuildStickerRequest {
            conversation_id: request.conversation_id,
            sender_id,
            sticker_id: request.sticker_id,
            channel_id: None,
            package_id: request.package_id,
            url: request.url,
            width: request.width.unwrap_or(0),
            height: request.height.unwrap_or(0),
            sticker_format: request.sticker_format,
        })?;
        self.apply_conversation_routing(&conversation_id, msg).await
    }

    pub async fn create_emoji(&self, conversation_id: &str, emoji: &str) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = MessageBuilderService::build_emoji(conversation_id, &sender_id, emoji, None)?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub async fn create_link_card(
        &self,
        conversation_id: &str,
        url: &str,
        title: Option<&str>,
        description: Option<&str>,
        thumbnail_url: Option<&str>,
        site_name: Option<&str>,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = MessageBuilderService::build_link_card(BuildLinkCardRequest {
            conversation_id: conversation_id.to_string(),
            sender_id,
            url: url.to_string(),
            channel_id: None,
            title: title.map(ToOwned::to_owned),
            description: description.map(ToOwned::to_owned),
            thumbnail_url: thumbnail_url.map(ToOwned::to_owned),
            site_name: site_name.map(ToOwned::to_owned),
        })?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub async fn create_mini_program(
        &self,
        conversation_id: &str,
        app_id: &str,
        title: Option<&str>,
        page_path: Option<&str>,
        thumbnail_url: Option<&str>,
        extra: Option<std::collections::HashMap<String, String>>,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = MessageBuilderService::build_mini_program(BuildMiniProgramRequest {
            conversation_id: conversation_id.to_string(),
            sender_id,
            app_id: app_id.to_string(),
            channel_id: None,
            title: title.map(ToOwned::to_owned),
            page_path: page_path.map(ToOwned::to_owned),
            thumbnail_url: thumbnail_url.map(ToOwned::to_owned),
            extra,
        })?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub async fn create_rich_doc(&self, request: CreateRichDocRequest) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let conversation_id = request.conversation_id.clone();
        let msg = MessageBuilderService::build_rich_doc(BuildRichDocRequest {
            conversation_id: request.conversation_id,
            sender_id,
            doc_json: request.doc_json,
            content_schema: request.content_schema,
            plain_text: request.plain_text,
            channel_id: None,
            input_format: request.input_format,
            input_format_version: request.input_format_version,
            source_payload: request.source_payload,
            title: request.title,
            search_text: request.search_text,
            render_hints_json: request.render_hints_json,
        })?;
        self.apply_conversation_routing(&conversation_id, msg).await
    }

    pub async fn create_system(
        &self,
        conversation_id: &str,
        event_kind: &str,
        body: &str,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg =
            MessageBuilderService::build_system(conversation_id, &sender_id, event_kind, body)?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub async fn create_notification(
        &self,
        conversation_id: &str,
        title: &str,
        body: &str,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg =
            MessageBuilderService::build_notification(conversation_id, &sender_id, title, body)?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub async fn create_vote(
        &self,
        conversation_id: &str,
        vote_id: &str,
        title: &str,
        options: Vec<String>,
        participant_user_ids: Option<Vec<String>>,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = MessageBuilderService::build_vote(
            conversation_id,
            &sender_id,
            vote_id,
            title,
            options,
            None,
            participant_user_ids,
        )?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub async fn create_task(
        &self,
        conversation_id: &str,
        task_id: &str,
        title: &str,
        status: Option<&str>,
        participant_user_ids: Option<Vec<String>>,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = MessageBuilderService::build_task(
            conversation_id,
            &sender_id,
            task_id,
            title,
            None,
            status,
            participant_user_ids,
        )?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub async fn create_schedule(
        &self,
        conversation_id: &str,
        schedule_id: &str,
        title: &str,
        start_time_ms: i64,
        end_time_ms: i64,
        participant_user_ids: Option<Vec<String>>,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = MessageBuilderService::build_schedule(BuildScheduleRequest {
            conversation_id: conversation_id.to_string(),
            sender_id,
            schedule_id: schedule_id.to_string(),
            title: title.to_string(),
            channel_id: None,
            start_time_ms,
            end_time_ms,
            participant_user_ids,
        })?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub async fn create_announcement(
        &self,
        conversation_id: &str,
        title: &str,
        body: &str,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg =
            MessageBuilderService::build_announcement(conversation_id, &sender_id, title, body)?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub async fn create_custom(&self, conversation_id: &str, r#type: &str) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = MessageBuilderService::build_custom(conversation_id, &sender_id, r#type, None)?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub async fn create_placeholder(
        &self,
        conversation_id: &str,
        reason: &str,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = MessageBuilderService::build_placeholder(conversation_id, &sender_id, reason)?;
        self.apply_conversation_routing(conversation_id, msg).await
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/runtime/session/message_build/forward_sender_tests.rs"]
mod forward_sender_tests;
