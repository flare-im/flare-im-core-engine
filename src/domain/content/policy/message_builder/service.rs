//! 消息构建服务：封装 `ContentBuilder + MessageBuilder` 组合，产出 `IMMessage`。

use crate::domain::content::model::message_elem::{elem_plain_text, elem_to_message_content};
use crate::domain::content::policy::message_builder::MessageBuilderFor;
use crate::domain::content::policy::url_safety::is_safe_remote_url;
use crate::domain::content::{
    BuiltContent, ContentBuilder, DEFAULT_STICKER_DISPLAY_SIDE, MentionCandidate, TextMention,
    resolve_mentions,
};
use crate::domain::message::model::IMMessage;
use crate::domain::message::port::MessageIdentity;
use crate::error::{CoreSdkError, ErrorCode, Result};
use flare_proto::common::{ForwardItem, ForwardMode, ImageInfo};
use std::collections::HashMap;

use crate::domain::content::policy::message_builder::requests::*;

pub struct MessageBuilderServiceFor<C: MessageIdentity>(std::marker::PhantomData<C>);

impl<C: MessageIdentity> MessageBuilderServiceFor<C> {
    pub const INSTANCE: Self = Self(std::marker::PhantomData);

    pub fn build_text(
        conversation_id: impl Into<String>,
        sender_id: impl Into<String>,
        text: impl AsRef<str>,
        channel_id: Option<&str>,
        mention_all: bool,
        mention_user_ids: &[String],
    ) -> Result<IMMessage> {
        let text = text.as_ref();
        let candidates: Vec<_> = mention_user_ids
            .iter()
            .map(|id| MentionCandidate {
                user_id: id.clone(),
                display_names: Vec::new(),
            })
            .collect();
        Self::build_resolved_text(
            conversation_id,
            sender_id,
            text,
            channel_id,
            mention_all,
            resolve_mentions(text, &candidates),
        )
    }

    pub(crate) fn build_resolved_text(
        conversation_id: impl Into<String>,
        sender_id: impl Into<String>,
        text: &str,
        channel_id: Option<&str>,
        explicit_mention_all: bool,
        mentions: Vec<TextMention>,
    ) -> Result<IMMessage> {
        let mut content = ContentBuilder::text(text);
        let mut mention_all = false;
        let mut mention_users = Vec::new();
        for mention in mentions {
            if let Some(user_id) = mention.user_id {
                if !mention_users.contains(&user_id) {
                    mention_users.push(user_id.clone());
                }
                content = content.mention_user(user_id, mention.start, mention.length);
            } else {
                mention_all = true;
                content = content.mention_all(mention.start, mention.length);
            }
        }
        if explicit_mention_all && !mention_all {
            let length = text.chars().count().min(i32::MAX as usize) as i32;
            content = content.mention_all(0, length.max(1));
        }

        let mut builder =
            MessageBuilderFor::<C>::new(conversation_id, sender_id).content(content.build());
        if let Some(channel_id) = channel_id {
            builder = builder.channel(channel_id).single_chat();
        }
        let mut message = IMMessage::new(builder.build()?);
        message.mention_all = mention_all || explicit_mention_all;
        message.mention_users = mention_users;
        Ok(message)
    }

    pub fn build_quote(
        conversation_id: impl Into<String>,
        sender_id: impl Into<String>,
        quoted_message_id: impl Into<String>,
        text: impl AsRef<str>,
        quoted_sender_id: Option<&str>,
        quoted_text_preview: Option<&str>,
        quoted_content: Option<BuiltContent>,
    ) -> Result<IMMessage> {
        let quoted_message_id = quoted_message_id.into();
        if quoted_message_id.trim().is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "sdk.message.quote.invalid_quoted_message_id",
            ));
        }
        let Some(quoted_content) = quoted_content else {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "sdk.message.quote.missing_quoted_content",
            ));
        };

        let quote_preview = quoted_text_preview.unwrap_or("").to_string();
        let current = ContentBuilder::text(text.as_ref()).build();
        let mut quote_builder = ContentBuilder::quote(quoted_message_id.clone())
            .quoted_text_preview(&quote_preview)
            .current(current);
        if let Some(sender_id) = quoted_sender_id
            && !sender_id.trim().is_empty()
        {
            quote_builder = quote_builder.quoted_sender_id(sender_id.trim());
        }
        quote_builder = quote_builder.quoted(quoted_content);
        let content = quote_builder.build();
        let message = MessageBuilderFor::<C>::new(conversation_id, sender_id)
            .content(content)
            .attributes("contentText", text.as_ref())
            .build()?;
        Ok(IMMessage::new(message))
    }

    pub fn build_thread_reply(
        conversation_id: impl Into<String>,
        sender_id: impl Into<String>,
        thread_id: impl Into<String>,
        text: impl AsRef<str>,
    ) -> Result<IMMessage> {
        let thread_id = thread_id.into();
        if thread_id.trim().is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "sdk.message.thread.invalid_thread_id",
            ));
        }
        let content = ContentBuilder::text(text.as_ref()).build();
        let message = MessageBuilderFor::<C>::new(conversation_id, sender_id)
            .thread(thread_id)
            .content(content)
            .build()?;
        Ok(IMMessage::new(message))
    }

    /// 转发记录里源消息的发送者名：读到这条消息时的显示名（身份缓存的当前名字），否则发送时的快照名；账号 id
    /// 不是名字（身份缓存缺名时会以 id 充当显示名），两者都没有就不写，由展示端写「未知发送者」。
    pub fn forward_sender_name(source: &IMMessage) -> Option<String> {
        forward_sender_name(source)
    }

    /// `merge == false` 时必须恰好一条源消息（单条转发，`ForwardMode::Single`）。
    pub fn build_forward(
        conversation_id: impl Into<String>,
        sender_id: impl Into<String>,
        merge: bool,
        title: impl Into<String>,
        sources: &[IMMessage],
    ) -> Result<IMMessage> {
        if sources.is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "sdk.message.forward.empty_sources",
            ));
        }
        let mode = if merge {
            ForwardMode::Merged
        } else if sources.len() == 1 {
            ForwardMode::Single
        } else {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "sdk.message.forward.single_requires_one",
            ));
        };
        let items: Result<Vec<ForwardItem>> =
            sources.iter().map(forward_item_from_source).collect();
        let items = items?;
        let title_str = title.into();
        let title_opt = if title_str.trim().is_empty() {
            None
        } else {
            Some(title_str)
        };
        let content = ContentBuilder::forward(mode, title_opt, items).build();
        let message = MessageBuilderFor::<C>::new(conversation_id, sender_id)
            .content(content)
            .build()?;
        Ok(IMMessage::new(message))
    }

    pub fn build_with_content(
        conversation_id: impl Into<String>,
        sender_id: impl Into<String>,
        content: BuiltContent,
        channel_id: Option<&str>,
    ) -> Result<IMMessage> {
        let mut builder = MessageBuilderFor::<C>::new(conversation_id, sender_id).content(content);
        if let Some(channel_id) = channel_id {
            builder = builder.channel(channel_id).single_chat();
        }
        Ok(IMMessage::new(builder.build()?))
    }

    pub fn build_image(
        conversation_id: impl Into<String>,
        sender_id: impl Into<String>,
        image_id: impl Into<String>,
        channel_id: Option<&str>,
    ) -> Result<IMMessage> {
        Self::build_with_content(
            conversation_id,
            sender_id,
            ContentBuilder::image(image_id).build(),
            channel_id,
        )
    }

    /// 原图与缩略图使用不同本地路径或 file_id 时，发送阶段会分别上传。
    pub fn build_image_with_thumbnail(
        conversation_id: impl Into<String>,
        sender_id: impl Into<String>,
        source_media_id: impl Into<String>,
        thumbnail_media_id: impl Into<String>,
        channel_id: Option<&str>,
    ) -> Result<IMMessage> {
        Self::build_with_content(
            conversation_id,
            sender_id,
            ContentBuilder::image_with_thumbnail(source_media_id, thumbnail_media_id).build(),
            channel_id,
        )
    }

    pub fn build_image_group(
        conversation_id: impl Into<String>,
        sender_id: impl Into<String>,
        images: Vec<ImageInfo>,
        description: impl Into<String>,
        metadata: std::collections::HashMap<String, String>,
        channel_id: Option<&str>,
    ) -> Result<IMMessage> {
        if images.is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "sdk.message.image_group.empty_images",
            ));
        }
        Self::build_with_content(
            conversation_id,
            sender_id,
            ContentBuilder::image_group_with_details(images, description, metadata).build(),
            channel_id,
        )
    }

    pub fn build_video(
        conversation_id: impl Into<String>,
        sender_id: impl Into<String>,
        video_id: impl Into<String>,
        channel_id: Option<&str>,
    ) -> Result<IMMessage> {
        Self::build_with_content(
            conversation_id,
            sender_id,
            ContentBuilder::video(video_id).build(),
            channel_id,
        )
    }

    pub fn build_audio(
        conversation_id: impl Into<String>,
        sender_id: impl Into<String>,
        audio_id: impl Into<String>,
        channel_id: Option<&str>,
    ) -> Result<IMMessage> {
        Self::build_with_content(
            conversation_id,
            sender_id,
            ContentBuilder::audio(audio_id).build(),
            channel_id,
        )
    }

    pub fn build_file(
        conversation_id: impl Into<String>,
        sender_id: impl Into<String>,
        file_id: impl Into<String>,
        channel_id: Option<&str>,
    ) -> Result<IMMessage> {
        Self::build_with_content(
            conversation_id,
            sender_id,
            ContentBuilder::file(file_id).build(),
            channel_id,
        )
    }

    pub fn build_location(request: BuildLocationRequest) -> Result<IMMessage> {
        validate_coordinate(request.latitude, request.longitude)?;
        validate_optional_remote_url(
            "sdk.message.location.snapshot_url",
            request.snapshot_url.as_deref(),
        )?;
        Self::build_with_content(
            request.conversation_id,
            request.sender_id,
            ContentBuilder::location(request.latitude, request.longitude)
                .address(request.address)
                .title(request.title)
                .location_zoom(request.zoom)
                .location_snapshot_url(request.snapshot_url)
                .location_snapshot_local_path(request.snapshot_local_path)
                .build(),
            request.channel_id.as_deref(),
        )
    }

    pub fn build_card(request: BuildCardRequest) -> Result<IMMessage> {
        validate_optional_remote_url("sdk.message.card.avatar", Some(request.avatar.as_str()))?;
        Self::build_with_content(
            request.conversation_id,
            request.sender_id,
            ContentBuilder::card(request.id)
                .card_type(request.card_type)
                .title(request.title)
                .subtitle(request.subtitle)
                .avatar(request.avatar)
                .card_extend_attributes(request.attributes.unwrap_or_default())
                .build(),
            request.channel_id.as_deref(),
        )
    }

    pub fn build_sticker(
        conversation_id: impl Into<String>,
        sender_id: impl Into<String>,
        sticker_id: impl Into<String>,
        channel_id: Option<&str>,
    ) -> Result<IMMessage> {
        Self::build_sticker_with(BuildStickerRequest {
            conversation_id: conversation_id.into(),
            sender_id: sender_id.into(),
            sticker_id: sticker_id.into(),
            channel_id: channel_id.map(ToOwned::to_owned),
            package_id: None,
            url: None,
            width: 0,
            height: 0,
            sticker_format: None,
        })
    }

    /// 构建贴纸消息（`package_id` / `format` 与 proto `StickerContent` 一致）
    pub fn build_sticker_with(request: BuildStickerRequest) -> Result<IMMessage> {
        let mut b = ContentBuilder::sticker(request.sticker_id);
        if let Some(p) = request
            .package_id
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            b = b.package_id(p);
        }
        if let Some(u) = request.url.as_deref().filter(|s| !s.trim().is_empty()) {
            validate_required_remote_url("sdk.message.sticker.url", u)?;
            b = b.url(u);
        }
        let w = if request.width > 0 {
            request.width
        } else {
            DEFAULT_STICKER_DISPLAY_SIDE
        };
        let h = if request.height > 0 {
            request.height
        } else {
            DEFAULT_STICKER_DISPLAY_SIDE
        };
        b = b.size(w, h);
        if let Some(f) = request
            .sticker_format
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            b = b.sticker_format(f);
        }
        Self::build_with_content(
            request.conversation_id,
            request.sender_id,
            b.build(),
            request.channel_id.as_deref(),
        )
    }

    pub fn build_emoji(
        conversation_id: impl Into<String>,
        sender_id: impl Into<String>,
        emoji: impl Into<String>,
        channel_id: Option<&str>,
    ) -> Result<IMMessage> {
        Self::build_with_content(
            conversation_id,
            sender_id,
            ContentBuilder::emoji(emoji).build(),
            channel_id,
        )
    }

    pub fn build_link_card(request: BuildLinkCardRequest) -> Result<IMMessage> {
        validate_required_remote_url("sdk.message.link_card.url", request.url.as_str())?;
        let mut b = ContentBuilder::link_card(request.url);
        if let Some(t) = request
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            b = b.title(t);
        }
        if let Some(d) = request
            .description
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            b = b.description(d);
        }
        if let Some(u) = request
            .thumbnail_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            validate_required_remote_url("sdk.message.link_card.thumbnail_url", u)?;
            b = b.link_card_thumbnail_url(u);
        }
        if let Some(s) = request
            .site_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            b = b.link_card_site_name(s);
        }
        Self::build_with_content(
            request.conversation_id,
            request.sender_id,
            b.build(),
            request.channel_id.as_deref(),
        )
    }

    pub fn build_mini_program(request: BuildMiniProgramRequest) -> Result<IMMessage> {
        let mut b = ContentBuilder::mini_program(request.app_id);
        if let Some(t) = request
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            b = b.title(t);
        }
        if let Some(p) = request
            .page_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            b = b.page_path(p);
        }
        if let Some(u) = request
            .thumbnail_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            validate_required_remote_url("sdk.message.app_card.thumbnail_url", u)?;
            b = b.mini_program_thumbnail_url(u);
        }
        if let Some(e) = request.extra.filter(|m| !m.is_empty()) {
            b = b.mini_program_extend_extra(e);
        }
        Self::build_with_content(
            request.conversation_id,
            request.sender_id,
            b.build(),
            request.channel_id.as_deref(),
        )
    }

    /// 富文本（Rich Doc 主存储）。`content_schema == rich_doc` 时校验 `doc_json` 根结构。
    pub fn build_rich_doc(request: BuildRichDocRequest) -> Result<IMMessage> {
        let mut cb = ContentBuilder::try_rich_doc(
            request.doc_json,
            request.content_schema,
            request.plain_text,
        )
        .map_err(|e| {
            CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                format!("sdk.message.rich_doc_v2.invalid: {e}"),
            )
        })?;
        if let Some(f) = request.input_format {
            cb = cb.rich_text_input_format(f);
        }
        if let Some(v) = request.input_format_version {
            cb = cb.rich_text_input_format_version(v);
        }
        if let Some(map) = request.source_payload {
            for (k, v) in map {
                cb = cb.rich_text_source_payload_entry(k, v);
            }
        }
        cb = cb.rich_text_title(request.title);
        cb = cb.rich_text_search_text(request.search_text);
        cb = cb.rich_text_render_hints_json(request.render_hints_json);
        Self::build_with_content(
            request.conversation_id,
            request.sender_id,
            cb.build(),
            request.channel_id.as_deref(),
        )
    }

    pub fn build_system(
        conversation_id: impl Into<String>,
        sender_id: impl Into<String>,
        event_kind: impl Into<String>,
        body: impl Into<String>,
    ) -> Result<IMMessage> {
        Self::build_with_content(
            conversation_id,
            sender_id,
            ContentBuilder::system(event_kind, body).build(),
            None,
        )
    }

    pub fn build_notification(
        conversation_id: impl Into<String>,
        sender_id: impl Into<String>,
        title: impl Into<String>,
        body: impl Into<String>,
    ) -> Result<IMMessage> {
        Self::build_with_content(
            conversation_id,
            sender_id,
            ContentBuilder::notification(title, body).build(),
            None,
        )
    }

    pub fn build_vote(
        conversation_id: impl Into<String>,
        sender_id: impl Into<String>,
        vote_id: impl Into<String>,
        title: impl Into<String>,
        options: Vec<String>,
        channel_id: Option<&str>,
        participant_user_ids: Option<Vec<String>>,
    ) -> Result<IMMessage> {
        let mut b = ContentBuilder::vote(vote_id, title, options);
        if let Some(p) = participant_user_ids.filter(|v| !v.is_empty()) {
            b = b.vote_participant_user_ids(p);
        }
        Self::build_with_content(conversation_id, sender_id, b.build(), channel_id)
    }

    pub fn build_task(
        conversation_id: impl Into<String>,
        sender_id: impl Into<String>,
        task_id: impl Into<String>,
        title: impl Into<String>,
        channel_id: Option<&str>,
        status: Option<&str>,
        participant_user_ids: Option<Vec<String>>,
    ) -> Result<IMMessage> {
        let mut b = ContentBuilder::task(task_id, title);
        if let Some(s) = status.map(str::trim).filter(|s| !s.is_empty()) {
            b = b.status(s);
        }
        if let Some(p) = participant_user_ids.filter(|v| !v.is_empty()) {
            b = b.task_participant_user_ids(p);
        }
        Self::build_with_content(conversation_id, sender_id, b.build(), channel_id)
    }

    pub fn build_schedule(request: BuildScheduleRequest) -> Result<IMMessage> {
        let mut b = ContentBuilder::schedule(request.schedule_id, request.title)
            .schedule_times_ms(request.start_time_ms, request.end_time_ms);
        if let Some(p) = request.participant_user_ids.filter(|v| !v.is_empty()) {
            b = b.schedule_participant_user_ids(p);
        }
        Self::build_with_content(
            request.conversation_id,
            request.sender_id,
            b.build(),
            request.channel_id.as_deref(),
        )
    }

    pub fn build_announcement(
        conversation_id: impl Into<String>,
        sender_id: impl Into<String>,
        title: impl Into<String>,
        body: impl Into<String>,
    ) -> Result<IMMessage> {
        Self::build_with_content(
            conversation_id,
            sender_id,
            ContentBuilder::announcement(title, body).build(),
            None,
        )
    }

    pub fn build_custom(
        conversation_id: impl Into<String>,
        sender_id: impl Into<String>,
        r#type: impl Into<String>,
        channel_id: Option<&str>,
    ) -> Result<IMMessage> {
        Self::build_with_content(
            conversation_id,
            sender_id,
            ContentBuilder::custom(r#type).build(),
            channel_id,
        )
    }

    pub fn build_placeholder(
        conversation_id: impl Into<String>,
        sender_id: impl Into<String>,
        reason: impl Into<String>,
    ) -> Result<IMMessage> {
        Self::build_with_content(
            conversation_id,
            sender_id,
            ContentBuilder::placeholder(reason).build(),
            None,
        )
    }
}

pub fn forward_sender_name(source: &IMMessage) -> Option<String> {
    let sender_id = source.sender_id.trim();
    [
        source.sender_display_name.as_str(),
        source.sender_name.as_str(),
    ]
    .into_iter()
    .map(str::trim)
    .find(|name| !name.is_empty() && *name != sender_id)
    .map(str::to_owned)
}

fn forward_item_from_source(source: &IMMessage) -> Result<ForwardItem> {
    let elem = source.content.as_ref().ok_or_else(|| {
        CoreSdkError::localized(
            ErrorCode::InvalidParameter,
            "sdk.message.forward.missing_content",
        )
    })?;
    let inner_mc = elem_to_message_content(elem);
    let plain = elem_plain_text(elem);
    let stable_id = {
        let sid = source.server_id.trim();
        if !sid.is_empty() {
            source.server_id.clone()
        } else {
            source.client_msg_id.clone()
        }
    };
    Ok(ForwardItem {
        source_message_id: Some(stable_id),
        source_conversation_id: Some(source.conversation_id.clone()),
        source_sender_id: Some(source.sender_id.clone()),
        source_sender_name: forward_sender_name(source),
        source_message_created_at: Some(i64::try_from(source.created_at).unwrap_or(i64::MAX)),
        message_type: source.message_type,
        plain_text: plain,
        content: Some(inner_mc),
    })
}

#[cfg(test)]
#[path = "../../../../../tests/unit/domain/content/policy/message_builder/tests.rs"]
mod tests;
