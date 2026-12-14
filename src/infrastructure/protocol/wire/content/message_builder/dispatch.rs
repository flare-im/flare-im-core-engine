use super::{BuiltContent, MessageBuilderServiceFor};
use crate::domain::IMMessage;
use crate::domain::content::model::draft::RawDraftContent;
use crate::domain::content::port::DraftRequest;
use crate::domain::message::port::MessageIdentity;
use crate::error::CoreSdkError;
use crate::error::Result;
use flare_im_core_protocol::common::MessageContent;
use prost::Message as _;

pub(crate) fn build_draft<C: MessageIdentity>(
    request: crate::domain::content::port::DraftRequest<'_>,
) -> Result<IMMessage> {
    use crate::domain::content::port::DraftRequest::*;
    type Builders<C> = MessageBuilderServiceFor<C>;
    match request {
        text @ (Text { .. } | Quote { .. } | ThreadReply { .. } | Forward { .. }) => {
            build_text_draft::<C>(text)
        }
        Content {
            conversation_id,
            sender_id,
            content,
        } => Builders::<C>::build_with_content(
            conversation_id,
            sender_id,
            decode_draft_content(content)?,
            None,
        ),
        Location(request) => Builders::<C>::build_location(request),
        Card(request) => Builders::<C>::build_card(request),
        Sticker(request) => Builders::<C>::build_sticker_with(request),
        Emoji {
            conversation_id,
            sender_id,
            emoji,
        } => Builders::<C>::build_emoji(conversation_id, sender_id, emoji, None),
        LinkCard(request) => Builders::<C>::build_link_card(request),
        RichDoc(request) => Builders::<C>::build_rich_doc(request),
        System {
            conversation_id,
            sender_id,
            event_kind,
            body,
        } => Builders::<C>::build_system(conversation_id, sender_id, event_kind, body),
        Notification {
            conversation_id,
            sender_id,
            title,
            body,
        } => Builders::<C>::build_notification(conversation_id, sender_id, title, body),
        Custom {
            conversation_id,
            sender_id,
            kind,
        } => Builders::<C>::build_custom(conversation_id, sender_id, kind, None),
        Placeholder {
            conversation_id,
            sender_id,
            reason,
        } => Builders::<C>::build_placeholder(conversation_id, sender_id, reason),
        media @ (Image { .. }
        | ImageWithThumbnail { .. }
        | ImageGroup { .. }
        | Video { .. }
        | Audio { .. }
        | File { .. }) => build_media_draft::<C>(media),
    }
}

fn build_text_draft<C: MessageIdentity>(request: DraftRequest<'_>) -> Result<IMMessage> {
    use DraftRequest::*;
    type Builders<C> = MessageBuilderServiceFor<C>;
    match request {
        Text {
            conversation_id,
            sender_id,
            text,
            mentions,
        } => Builders::<C>::build_resolved_text(conversation_id, sender_id, text, None, mentions),
        Quote {
            conversation_id,
            sender_id,
            quoted_message_id,
            text,
            quoted_sender_id,
            quoted_text_preview,
            quoted_content,
        } => Builders::<C>::build_quote(
            conversation_id,
            sender_id,
            quoted_message_id,
            text,
            quoted_sender_id,
            quoted_text_preview,
            quoted_content.map(decode_draft_content).transpose()?,
        ),
        ThreadReply {
            conversation_id,
            sender_id,
            thread_id,
            text,
        } => Builders::<C>::build_thread_reply(conversation_id, sender_id, thread_id, text),
        Forward {
            conversation_id,
            sender_id,
            merge,
            title,
            sources,
        } => Builders::<C>::build_forward(conversation_id, sender_id, merge, title, sources),
        _ => unreachable!("text variants selected by build_draft"),
    }
}

fn build_media_draft<C: MessageIdentity>(request: DraftRequest<'_>) -> Result<IMMessage> {
    use DraftRequest::*;
    type Builders<C> = MessageBuilderServiceFor<C>;
    match request {
        Image {
            conversation_id,
            sender_id,
            image_id,
            description,
        } => Builders::<C>::build_image(conversation_id, sender_id, image_id, description, None),
        ImageWithThumbnail {
            conversation_id,
            sender_id,
            source_image_id,
            thumbnail_image_id,
        } => Builders::<C>::build_image_with_thumbnail(
            conversation_id,
            sender_id,
            source_image_id,
            thumbnail_image_id,
            None,
        ),
        ImageGroup {
            conversation_id,
            sender_id,
            images,
            description,
            metadata,
        } => Builders::<C>::build_image_group(
            conversation_id,
            sender_id,
            images
                .into_iter()
                .map(super::super::encode::image_info_into_wire)
                .collect(),
            description,
            metadata,
            None,
        ),
        Video {
            conversation_id,
            sender_id,
            video_id,
            description,
        } => Builders::<C>::build_video(conversation_id, sender_id, video_id, description, None),
        Audio {
            conversation_id,
            sender_id,
            audio_id,
        } => Builders::<C>::build_audio(conversation_id, sender_id, audio_id, None),
        File {
            conversation_id,
            sender_id,
            file_id,
        } => Builders::<C>::build_file(conversation_id, sender_id, file_id, None),
        _ => unreachable!("media variants selected by build_draft"),
    }
}

fn decode_draft_content(content: RawDraftContent) -> Result<BuiltContent> {
    let inner = MessageContent::decode(content.bytes.as_slice()).map_err(|error| {
        CoreSdkError::deserialization_error(format!("decode draft content: {error}"))
    })?;
    Ok(BuiltContent::new(content.message_type, inner))
}
