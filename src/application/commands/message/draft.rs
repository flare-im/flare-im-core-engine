use std::sync::Arc;

use super::draft_routing::MessageDraftRouting;
use crate::application::commands::session::SessionOperation;
use crate::domain::content::model::draft::RawDraftContent;
use crate::domain::content::model::message_elem::ImageInfoElem;
use crate::domain::content::port::{DraftBuilder, DraftRequest};
use crate::domain::content::{
    BuildCardRequest, BuildLinkCardRequest, BuildLocationRequest, BuildRichDocRequest,
    BuildStickerRequest,
};
use crate::domain::message::model::IMMessage;
use crate::domain::message::port::ForwardableCards;
use crate::domain::{ConversationStore, UserReader};
use crate::error::{CoreSdkError, ErrorCode, Result};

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

#[derive(Clone)]
pub(crate) struct Draft {
    session_guard: SessionOperation,
    draft: MessageDraftRouting,
    build: DraftBuilder,
}

impl Draft {
    pub(crate) fn new(
        session_guard: SessionOperation,
        conversations: Arc<dyn ConversationStore>,
        profiles: Arc<dyn UserReader>,
        build: DraftBuilder,
    ) -> Self {
        Self {
            session_guard,
            draft: MessageDraftRouting::new(conversations, profiles),
            build,
        }
    }

    pub(crate) fn with_session(mut self, session: SessionOperation) -> Self {
        self.session_guard = session;
        self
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

    pub(crate) async fn create_text(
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
        let msg = (self.build)(DraftRequest::Text {
            conversation_id,
            sender_id: &sender_id,
            text,
            mentions: crate::domain::content::TextMentionPlan::new(text, mention_all, mentions),
        })?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub(crate) async fn create_quote(
        &self,
        conversation_id: &str,
        quoted_message_id: &str,
        text: &str,
        quoted_sender_id: Option<&str>,
        quoted_text_preview: Option<&str>,
        quoted_content: Option<RawDraftContent>,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = (self.build)(DraftRequest::Quote {
            conversation_id,
            sender_id: &sender_id,
            quoted_message_id,
            text,
            quoted_sender_id,
            quoted_text_preview,
            quoted_content,
        })?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub(crate) async fn create_thread_reply(
        &self,
        conversation_id: &str,
        thread_id: &str,
        text: &str,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = (self.build)(DraftRequest::ThreadReply {
            conversation_id,
            sender_id: &sender_id,
            thread_id,
            text,
        })?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    /// 源消息里有不能转发的（撤回或删除的、没声明 `forwardable` 的插件卡片）就整个拒绝：
    /// `INVALID_PARAMETER`，被拒的源消息 id 放在结构化的 `refusedMessageIds`
    /// （[`crate::refused_message_ids`]）；原因 `sdk.message.forward.not_forwardable: <id>, …` 只给人看。
    pub(crate) async fn create_forward(
        &self,
        conversation_id: &str,
        merge: bool,
        title: &str,
        mut sources: Vec<IMMessage>,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        self.draft.refuse_unforwardable(&sources).await?;
        self.draft.name_forward_sources(&mut sources).await?;
        let msg = (self.build)(DraftRequest::Forward {
            conversation_id,
            sender_id: &sender_id,
            merge,
            title,
            sources: &sources,
        })?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub(crate) async fn create_with_content(
        &self,
        conversation_id: &str,
        content: RawDraftContent,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = (self.build)(DraftRequest::Content {
            conversation_id,
            sender_id: &sender_id,
            content,
        })?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub(crate) async fn create_image(
        &self,
        conversation_id: &str,
        image_id: &str,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = (self.build)(DraftRequest::Image {
            conversation_id,
            sender_id: &sender_id,
            image_id,
        })?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub(crate) async fn create_image_with_thumbnail(
        &self,
        conversation_id: &str,
        source_image_id: &str,
        thumbnail_image_id: &str,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = (self.build)(DraftRequest::ImageWithThumbnail {
            conversation_id,
            sender_id: &sender_id,
            source_image_id,
            thumbnail_image_id,
        })?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub(crate) async fn create_image_group(
        &self,
        conversation_id: &str,
        images: Vec<ImageInfoElem>,
        description: impl Into<String>,
        metadata: std::collections::HashMap<String, String>,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = (self.build)(DraftRequest::ImageGroup {
            conversation_id,
            sender_id: &sender_id,
            images,
            description: description.into(),
            metadata,
        })?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub(crate) async fn create_video(
        &self,
        conversation_id: &str,
        video_id: &str,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = (self.build)(DraftRequest::Video {
            conversation_id,
            sender_id: &sender_id,
            video_id,
        })?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub(crate) async fn create_audio(
        &self,
        conversation_id: &str,
        audio_id: &str,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = (self.build)(DraftRequest::Audio {
            conversation_id,
            sender_id: &sender_id,
            audio_id,
        })?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub(crate) async fn create_file(
        &self,
        conversation_id: &str,
        file_id: &str,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = (self.build)(DraftRequest::File {
            conversation_id,
            sender_id: &sender_id,
            file_id,
        })?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub(crate) async fn create_location(
        &self,
        request: CreateLocationRequest,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let conversation_id = request.conversation_id.clone();
        let msg = (self.build)(DraftRequest::Location(BuildLocationRequest {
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
        }))?;
        self.apply_conversation_routing(&conversation_id, msg).await
    }

    /// A card message. `attributes` become the card elem's `extra`
    /// (`CardContent.attributes`), such as a shared person's `referrerId`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn create_card(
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
        let msg = (self.build)(DraftRequest::Card(BuildCardRequest {
            conversation_id: conversation_id.to_string(),
            sender_id,
            id: id.to_string(),
            card_type: ct.to_string(),
            title: title.unwrap_or("").to_string(),
            subtitle: subtitle.unwrap_or("").to_string(),
            avatar: avatar.unwrap_or("").to_string(),
            channel_id: None,
            attributes,
        }))?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub(crate) async fn create_sticker(&self, request: CreateStickerRequest) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let conversation_id = request.conversation_id.clone();
        let msg = (self.build)(DraftRequest::Sticker(BuildStickerRequest {
            conversation_id: request.conversation_id,
            sender_id,
            sticker_id: request.sticker_id,
            channel_id: None,
            package_id: request.package_id,
            url: request.url,
            width: request.width.unwrap_or(0),
            height: request.height.unwrap_or(0),
            sticker_format: request.sticker_format,
        }))?;
        self.apply_conversation_routing(&conversation_id, msg).await
    }

    pub(crate) async fn create_emoji(
        &self,
        conversation_id: &str,
        emoji: &str,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = (self.build)(DraftRequest::Emoji {
            conversation_id,
            sender_id: &sender_id,
            emoji,
        })?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub(crate) async fn create_link_card(
        &self,
        conversation_id: &str,
        url: &str,
        title: Option<&str>,
        description: Option<&str>,
        thumbnail_url: Option<&str>,
        site_name: Option<&str>,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = (self.build)(DraftRequest::LinkCard(BuildLinkCardRequest {
            conversation_id: conversation_id.to_string(),
            sender_id,
            url: url.to_string(),
            channel_id: None,
            title: title.map(ToOwned::to_owned),
            description: description.map(ToOwned::to_owned),
            thumbnail_url: thumbnail_url.map(ToOwned::to_owned),
            site_name: site_name.map(ToOwned::to_owned),
        }))?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub(crate) async fn create_rich_doc(&self, request: CreateRichDocRequest) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let conversation_id = request.conversation_id.clone();
        let msg = (self.build)(DraftRequest::RichDoc(BuildRichDocRequest {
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
        }))?;
        self.apply_conversation_routing(&conversation_id, msg).await
    }

    pub(crate) async fn create_system(
        &self,
        conversation_id: &str,
        event_kind: &str,
        body: &str,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = (self.build)(DraftRequest::System {
            conversation_id,
            sender_id: &sender_id,
            event_kind,
            body,
        })?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub(crate) async fn create_notification(
        &self,
        conversation_id: &str,
        title: &str,
        body: &str,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = (self.build)(DraftRequest::Notification {
            conversation_id,
            sender_id: &sender_id,
            title,
            body,
        })?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub(crate) async fn create_custom(
        &self,
        conversation_id: &str,
        r#type: &str,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = (self.build)(DraftRequest::Custom {
            conversation_id,
            sender_id: &sender_id,
            kind: r#type,
        })?;
        self.apply_conversation_routing(conversation_id, msg).await
    }

    pub(crate) async fn create_placeholder(
        &self,
        conversation_id: &str,
        reason: &str,
    ) -> Result<IMMessage> {
        let sender_id = self.current_sender_id().await?;
        let msg = (self.build)(DraftRequest::Placeholder {
            conversation_id,
            sender_id: &sender_id,
            reason,
        })?;
        self.apply_conversation_routing(conversation_id, msg).await
    }
}
