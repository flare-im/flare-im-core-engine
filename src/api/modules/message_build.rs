//! 消息构建 Facade — 所有 `create_*` 必须传入 `conversation_id`；当前用户与 channel 由 SDK/会话内部解析，产出 [`crate::domain::message::model::IMMessage`]。
//! 与 [`super::MessageApi::send`] 配合：先构建再发送。实现委托 [`crate::domain::content::MessageBuilderService`]。
//!
//! 发送前根据本地 [`Conversation`] 记录直接写入消息的 `channel_id` 与 `conversation_type`（映射为 proto 枚举），供 Orchestrator 构建推送目标。

use std::sync::Arc;

use crate::application::commands::{ForwardableCards, MessageDraftRouting};
use crate::domain::CurrentUserIdStore;
use crate::domain::content::{
    BuildCardRequest, BuildLinkCardRequest, BuildLocationRequest, BuildMiniProgramRequest,
    BuildRichDocRequest, BuildScheduleRequest, BuildStickerRequest, BuiltContent,
    MessageBuilderService,
};
use crate::domain::conversation::id as conversation_id;
use crate::domain::message::model::IMMessage;
use crate::domain::{ConversationIdentityService, ConversationStore, UserReader};
use crate::error::{CoreSdkError, ErrorCode, Result};
use flare_proto::common::ImageInfo;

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
impl ForwardableCards for super::CapabilityApi {
    async fn forwardable(&self, card: &flare_im_plugin_protocol::ui::PluginMessage) -> bool {
        self.plugin_card_forwardable(card).await
    }
}

/// 多类型消息的构建入口（不负责发送）。
#[derive(Clone)]
pub struct MessageBuildApi {
    session_guard: crate::runtime::session_guard::SessionGuard,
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
            session_guard: crate::runtime::session_guard::SessionGuard::new(
                current_user_id,
                "message builder",
            ),
            draft: MessageDraftRouting::new(conversations, profiles),
        }
    }

    /// 让转发记录收下声明了 `forwardable` 的插件卡片（与菜单的「转发」同一份目录判定）；
    /// 不接的话插件卡片一律不能转发。
    pub fn with_plugin_cards(self, capability: Arc<super::CapabilityApi>) -> Self {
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
mod forward_sender_tests {
    use std::sync::Arc;

    use tokio::sync::RwLock;

    use super::MessageBuildApi;
    use crate::domain::content::MessageBuilderService;
    use crate::domain::content::message_elem::Elem;
    use crate::domain::{UserProfile, UserWriter};
    use crate::infrastructure::persistence::MemoryUserProfileStore;
    use crate::infrastructure::persistence::memory_im::MemoryConversationStore;

    /// A source the host hands over without a name is named from the identity cache by its sender id, as the
    /// timeline names it; a cached profile that only has the id as its name, or none at all, names no one.
    #[tokio::test]
    async fn a_forward_names_unnamed_sources_from_the_identity_cache() {
        let profiles = Arc::new(MemoryUserProfileStore::new());
        profiles
            .save_batch(&[
                UserProfile::new("u-carol").with_nickname("Lab Carol"),
                UserProfile::new("u-dave"),
                UserProfile::new("u-fay")
                    .with_nickname("Fay")
                    .with_alias("Fay from the lab"),
            ])
            .await
            .expect("profiles");
        let api = MessageBuildApi::new(
            Arc::new(RwLock::new("u-alice".to_string())),
            Arc::new(MemoryConversationStore::new()),
            profiles,
        );
        let source = |sender: &str, display: &str| {
            let mut message = MessageBuilderService::build_text(
                "2ATESTGROUPCID0001",
                sender,
                "hi",
                None,
                false,
                &[],
            )
            .expect("source");
            message.sender_display_name = display.into();
            message
        };
        let record = api
            .create_forward(
                "2ATESTGROUPCID0001",
                true,
                "",
                vec![
                    source("u-carol", ""),
                    source("u-dave", ""),
                    source("u-erin", ""),
                    source("u-bob", "Lab Bob"),
                    source("u-fay", ""),
                ],
            )
            .await
            .expect("forward");
        let Some(Elem::Forward(forward)) = record.content else {
            panic!("a forward elem");
        };
        let names: Vec<Option<&str>> = forward
            .items
            .iter()
            .map(|item| item.source_sender_name.as_deref())
            .collect();
        assert_eq!(
            names,
            vec![
                Some("Lab Carol"),
                None,
                None,
                Some("Lab Bob"),
                Some("Fay from the lab")
            ]
        );
    }

    /// The forwardability the test catalog declares: only these contributions.
    struct Declared(&'static [&'static str]);

    #[async_trait::async_trait]
    impl super::ForwardableCards for Declared {
        async fn forwardable(&self, card: &flare_im_plugin_protocol::ui::PluginMessage) -> bool {
            self.0.contains(&card.contribution_id.as_str())
        }
    }

    fn api() -> MessageBuildApi {
        MessageBuildApi::new(
            Arc::new(RwLock::new("u-alice".to_string())),
            Arc::new(MemoryConversationStore::new()),
            Arc::new(MemoryUserProfileStore::new()),
        )
    }

    fn text(server_id: &str, status: i32) -> crate::domain::message::model::IMMessage {
        let mut message = MessageBuilderService::build_text(
            "2ATESTGROUPCID0001",
            "u-bob",
            "hi",
            None,
            false,
            &[],
        )
        .expect("text");
        message.server_id = server_id.into();
        message.sender_display_name = "Lab Bob".into();
        message.status = status;
        message
    }

    fn card(server_id: &str, plugin: &str, name: &str) -> crate::domain::message::model::IMMessage {
        use crate::domain::content::message_elem::{CustomElem, PLUGIN_MESSAGE_CARD_TYPE};
        let mut message = text(server_id, 3);
        // As a host hands a card over: its JSON carries the Custom projection and no encoded content.
        message.encoded_content.clear();
        message.content = Some(Elem::Custom(CustomElem {
            r#type: PLUGIN_MESSAGE_CARD_TYPE.into(),
            payload: serde_json::to_vec(&serde_json::json!({
                "pluginId": plugin, "contributionId": format!("{plugin}.card"),
                "schemaVersion": 1, "summary": "恭喜发财", "displayName": name,
                "payload": {"packetId": "p1", "amountMinor": "8888", "amountText": "¥88.88"}
            }))
            .expect("envelope"),
            description: String::new(),
            metadata: Default::default(),
        }));
        message
    }

    /// A merged forward of four messages that holds a red packet card and a recalled message is refused as a
    /// whole, naming both: nothing is left out of the record without the forwarder knowing.
    #[tokio::test]
    async fn a_forward_refuses_sources_that_cannot_be_forwarded_and_names_them() {
        let sources = vec![
            text("s-1", 3),
            card("s-2", "plugin.example", "示例"),
            text("s-3", 5),
            text("s-4", 3),
        ];
        for api in [
            api(),
            api().with_forwardable_cards(Arc::new(Declared(&["example.poll.card"]))),
        ] {
            let error = api
                .create_forward("2ATESTGROUPCID0001", true, "", sources.clone())
                .await
                .expect_err("refused");
            assert_eq!(
                error.code(),
                Some(crate::error::ErrorCode::InvalidParameter)
            );
            assert_eq!(
                crate::refused_message_ids(&error),
                Some(vec!["s-2".to_owned(), "s-3".to_owned()])
            );
            assert_eq!(
                error.reason(),
                "sdk.message.forward.not_forwardable: s-2, s-3"
            );
        }
        let error = api()
            .create_forward(
                "2ATESTGROUPCID0001",
                false,
                "",
                vec![card("s-2", "plugin.example", "示例")],
            )
            .await
            .expect_err("a single forward too");
        assert_eq!(error.reason(), "sdk.message.forward.not_forwardable: s-2");
        assert_eq!(
            crate::refused_message_ids(&error),
            Some(vec!["s-2".to_owned()])
        );
        // A source picked twice is named once; one without a server id goes by its client id.
        let mut unsent = text("", 5);
        unsent.client_msg_id = "6b1f0c2e9a4d4f7e8c3b2a1d0e9f8a7b".into();
        let error = api()
            .create_forward(
                "2ATESTGROUPCID0001",
                true,
                "",
                vec![text("s-3", 5), unsent, text("s-3", 5), text("s-1", 3)],
            )
            .await
            .expect_err("refused");
        assert_eq!(
            crate::refused_message_ids(&error),
            Some(vec![
                "s-3".to_owned(),
                "6b1f0c2e9a4d4f7e8c3b2a1d0e9f8a7b".to_owned()
            ])
        );
        let record = api()
            .create_forward(
                "2ATESTGROUPCID0001",
                true,
                "",
                vec![text("s-1", 3), text("s-4", 4)],
            )
            .await
            .expect("plain and failed messages forward");
        assert!(matches!(record.content, Some(Elem::Forward(ref f)) if f.items.len() == 2));
    }

    /// A card whose contribution declares `forwardable` goes into the record, read as `[plugin] summary` and
    /// never as its data.
    #[tokio::test]
    async fn a_card_declared_forwardable_is_forwarded_by_its_words() {
        let api = api().with_forwardable_cards(Arc::new(Declared(&["example.poll.card"])));
        let record = api
            .create_forward(
                "2ATESTGROUPCID0001",
                true,
                "",
                vec![text("s-1", 3), card("s-2", "example.poll", "投票")],
            )
            .await
            .expect("forward");
        let Some(Elem::Forward(forward)) = record.content else {
            panic!("a forward elem");
        };
        assert_eq!(forward.items[1].plain_text, "[投票] 恭喜发财");
        assert!(forward.items[1].content.is_some());
    }
}
