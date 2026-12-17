//! Session-aware message content construction.

use std::sync::Arc;

use super::IMClient;
pub use crate::application::commands::message::draft::ImageGroupBuildItem;
use crate::application::commands::message::draft::{
    CreateLocationRequest, CreateRichDocRequest, CreateStickerRequest,
};
pub use crate::domain::media::MediaSource;
use crate::domain::message::model::IMMessage;
use crate::error::Result;
pub use crate::runtime::assembler::{BuiltContent, ContentBuilder};
use crate::runtime::session::MessageDraft;

#[derive(Clone)]
pub struct MessageBuildApi(pub(crate) Arc<MessageDraft>);

impl IMClient {
    /// 获取消息构建 API（负责组装 `IMMessage`）；未连接时返回 `NotConnected`。
    pub fn message_build(&self) -> Result<Arc<MessageBuildApi>> {
        Ok(Arc::new(MessageBuildApi(
            self.runtime.connected_apis_sync()?.message_build.clone(),
        )))
    }
}

impl MessageBuildApi {
    pub async fn create_text(
        &self,
        conversation_id: &str,
        text: &str,
        mention_all: bool,
        mention_user_ids: &[String],
    ) -> Result<IMMessage> {
        self.0
            .create_text(conversation_id, text, mention_all, mention_user_ids)
            .await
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
        self.0
            .create_quote(
                conversation_id,
                quoted_message_id,
                text,
                quoted_sender_id,
                quoted_text_preview,
                quoted_content.map(BuiltContent::into_draft_content),
            )
            .await
    }

    pub async fn create_thread_reply(
        &self,
        conversation_id: &str,
        thread_id: &str,
        text: &str,
    ) -> Result<IMMessage> {
        self.0
            .create_thread_reply(conversation_id, thread_id, text)
            .await
    }

    /// 源消息里有不能转发的（撤回或删除的、没声明 `forwardable` 的插件卡片）就整个拒绝：
    /// `INVALID_PARAMETER`，被拒的源消息 id 放在结构化的 `refusedMessageIds`
    /// （[`crate::refused_message_ids`]）；原因 `sdk.message.forward.not_forwardable: <id>, …` 只给人看。
    pub async fn create_forward(
        &self,
        conversation_id: &str,
        merge: bool,
        title: &str,
        sources: Vec<IMMessage>,
    ) -> Result<IMMessage> {
        self.0
            .create_forward(conversation_id, merge, title, sources)
            .await
    }

    pub async fn create_with_content(
        &self,
        conversation_id: &str,
        content: BuiltContent,
    ) -> Result<IMMessage> {
        self.0
            .create_with_content(conversation_id, content.into_draft_content())
            .await
    }

    /// An image message from one picture. A local `source` is uploaded by `send` (and
    /// `send_with_media_progress`) before the message leaves; an [`MediaSource::Uploaded`] id goes
    /// out as it is. `send_no_oss` never uploads. A blank description means no caption.
    /// The picture goes up compressed with a thumbnail unless `send_original` (「原图」).
    pub async fn create_image(
        &self,
        conversation_id: &str,
        source: MediaSource,
        description: Option<&str>,
        send_original: bool,
    ) -> Result<IMMessage> {
        self.0
            .create_image(conversation_id, source, description, send_original)
            .await
    }

    /// An image message with a separate thumbnail; each source is uploaded on send when local, as
    /// for [`Self::create_image`]. The same local source given twice is uploaded once.
    pub async fn create_image_with_thumbnail(
        &self,
        conversation_id: &str,
        source: MediaSource,
        thumbnail: MediaSource,
    ) -> Result<IMMessage> {
        self.0
            .create_image_with_thumbnail(conversation_id, source, thumbnail)
            .await
    }

    /// An image group (album) message, pictures in display order. Each local picture is uploaded on
    /// send, as for [`Self::create_image`]. `send_original` keeps the picked bytes for the whole album.
    pub async fn create_image_group(
        &self,
        conversation_id: &str,
        images: Vec<ImageGroupBuildItem>,
        description: impl Into<String>,
        metadata: std::collections::HashMap<String, String>,
        send_original: bool,
    ) -> Result<IMMessage> {
        self.0
            .create_image_group(
                conversation_id,
                images,
                description,
                metadata,
                send_original,
            )
            .await
    }

    /// A video message with the same upload and caption rules as [`Self::create_image`].
    pub async fn create_video(
        &self,
        conversation_id: &str,
        source: MediaSource,
        description: Option<&str>,
    ) -> Result<IMMessage> {
        self.0
            .create_video(conversation_id, source, description)
            .await
    }

    /// A voice / audio message; a local `source` is uploaded on send, as for [`Self::create_image`].
    pub async fn create_audio(
        &self,
        conversation_id: &str,
        source: MediaSource,
    ) -> Result<IMMessage> {
        self.0.create_audio(conversation_id, source).await
    }

    /// A file message; a local `source` is uploaded on send, as for [`Self::create_image`].
    pub async fn create_file(
        &self,
        conversation_id: &str,
        source: MediaSource,
    ) -> Result<IMMessage> {
        self.0.create_file(conversation_id, source).await
    }

    pub async fn create_location(&self, request: CreateLocationRequest) -> Result<IMMessage> {
        self.0.create_location(request).await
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
        self.0
            .create_card(
                conversation_id,
                id,
                card_type,
                title,
                subtitle,
                avatar,
                attributes,
            )
            .await
    }

    pub async fn create_sticker(&self, request: CreateStickerRequest) -> Result<IMMessage> {
        self.0.create_sticker(request).await
    }

    pub async fn create_emoji(&self, conversation_id: &str, emoji: &str) -> Result<IMMessage> {
        self.0.create_emoji(conversation_id, emoji).await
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
        self.0
            .create_link_card(
                conversation_id,
                url,
                title,
                description,
                thumbnail_url,
                site_name,
            )
            .await
    }

    pub async fn create_rich_doc(&self, request: CreateRichDocRequest) -> Result<IMMessage> {
        self.0.create_rich_doc(request).await
    }

    pub async fn create_system(
        &self,
        conversation_id: &str,
        event_kind: &str,
        body: &str,
    ) -> Result<IMMessage> {
        self.0
            .create_system(conversation_id, event_kind, body)
            .await
    }

    pub async fn create_notification(
        &self,
        conversation_id: &str,
        title: &str,
        body: &str,
    ) -> Result<IMMessage> {
        self.0
            .create_notification(conversation_id, title, body)
            .await
    }

    pub async fn create_custom(&self, conversation_id: &str, r#type: &str) -> Result<IMMessage> {
        self.0.create_custom(conversation_id, r#type).await
    }

    pub async fn create_placeholder(
        &self,
        conversation_id: &str,
        reason: &str,
    ) -> Result<IMMessage> {
        self.0.create_placeholder(conversation_id, reason).await
    }
}
