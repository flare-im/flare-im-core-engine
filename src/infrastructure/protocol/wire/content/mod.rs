//! 消息内容解码与预览 — 直接使用 message_content.proto 的 Content，仅做薄包装与预览

use crate::domain::content::ParsedMentions;
use crate::domain::content::model::decoded::DecodedContent;
use crate::domain::content::model::message_elem::elem_plain_summary;

pub(crate) mod builder;
mod decode;
mod encode;
mod message_builder;
pub(crate) use message_builder::{
    CONTENT_ENCODER, MessageBuilderFor, MessageBuilderServiceFor, build_draft,
};

use crate::domain::content::policy::preview_storage;
use crate::domain::message::model::Message;
use crate::error::Result;
pub(crate) use decode::image_info_from_wire;
pub use decode::{decoded_content_to_elem, proto_image_content_is_motion};
pub use encode::elem_to_message_content;
use flare_im_core_protocol_grpc_types::MessageContentExt;
use flare_im_core_protocol_grpc_types::common::MessageType;
use flare_im_core_protocol_grpc_types::common::message_content::Content as ProtoContent;

impl DecodedContent {
    /// 列表/搜索用短文案：与 [`crate::domain::content::model::message_elem::elem_plain_summary`] 一致（JSON 载荷，稳定 `k` + `a`）。
    pub fn text_preview(&self) -> String {
        match self {
            DecodedContent::Content(_) => decoded_content_to_elem(self)
                .inspect_err(|error| tracing::warn!(%error, "invalid message content preview"))
                .ok()
                .flatten()
                .map(|e| elem_plain_summary(&e))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(preview_storage::unknown_preview_json),
            DecodedContent::Unknown => preview_storage::unknown_preview_json(),
        }
    }

    /// 对应的 MessageType（与 proto MessageType 一致）
    pub fn message_type(&self) -> MessageType {
        match self {
            DecodedContent::Content(c) => content_message_type(c),
            DecodedContent::Unknown => MessageType::Unspecified,
        }
    }

    /// 取得内部 proto Content，便于按类型细粒度访问字段
    pub fn as_content(&self) -> Option<&ProtoContent> {
        match self {
            DecodedContent::Content(c) => Some(c.as_ref()),
            DecodedContent::Unknown => None,
        }
    }
}

fn content_message_type(c: &ProtoContent) -> MessageType {
    use MessageType as M;
    use ProtoContent as C;
    match c {
        C::Text(_) => M::Text,
        C::Image(_) => M::Image,
        C::Video(_) => M::Video,
        C::Audio(_) => M::Audio,
        C::File(_) => M::File,
        C::Location(_) => M::Location,
        C::Card(_) => M::Card,
        C::Sticker(_) => M::Sticker,
        C::Emoji(_) => M::Emoji,
        C::Quote(_) => M::Quote,
        C::LinkCard(_) => M::LinkCard,
        C::Forward(_) => M::Forward,
        C::Thread(_) => M::Thread,
        C::AppCard(_) => M::AppCard,
        C::RichText(_) => M::RichText,
        C::ImageGroup(_) => M::ImageGroup,
        C::System(_) => M::System,
        C::Notification(_) => M::Notification,
        C::Custom(_) => M::Custom,
        C::Placeholder(_) => M::Placeholder,
    }
}

/// 从 Message 解码内容（直接使用 message_content.proto 的 Content）
pub fn decode_content(msg: &Message) -> Result<DecodedContent> {
    let Some(content) = msg.content.as_ref() else {
        return Ok(DecodedContent::Unknown);
    };
    Ok(match content.content.clone() {
        Some(c) => DecodedContent::Content(Box::new(c)),
        None => DecodedContent::Unknown,
    })
}

/// 解码 `common.Message.content`（与 [message.proto] field 20、[message_content.proto] `MessageContent` 一致）。
///
/// 规范：`Message.content` **仅**为 `MessageContent` 的 protobuf 编码；`Message.message_type` 应与
/// `MessageContent.content` 所指变体一致（展示侧以解码出的 oneof 为准）。
pub fn decode_content_bytes(bytes: &[u8]) -> Result<DecodedContent> {
    Ok(match decode_wire_content(bytes)? {
        Some(content) => DecodedContent::Content(Box::new(sanitize_inbound_content(content))),
        None => DecodedContent::Unknown,
    })
}

pub(super) fn decode_wire_content(bytes: &[u8]) -> Result<Option<ProtoContent>> {
    if bytes.is_empty() {
        return Ok(None);
    }
    let mc = flare_im_core_protocol_grpc_types::common::MessageContent::decode_from_bytes(bytes)
        .map_err(|e| {
            crate::error::CoreSdkError::deserialization_error(format!(
                "decode MessageContent: {}",
                e
            ))
        })?;
    Ok(mc.content)
}

pub(super) fn inbound_elem(content: ProtoContent) -> Result<crate::domain::Elem> {
    decode::proto_content_to_out(&sanitize_inbound_content(content))
}

/// 入站内容的边界校验。
///
/// 消息正文全部来自**其他用户**，必须按敌意输入对待。此前只有出站路径校验
/// （`validate_outbound_message` 只在 send 上调用），入站一路无人拦：
/// 服务端也只按类型取个预览，从不看 `doc_json`。而 Android / iOS / Flutter
/// 的富文本渲染器都是**没有深度上界的递归**——一份深嵌套 doc_json 就能让
/// 收到它的客户端栈溢出，而且消息已落库，每次打开都会再崩一次。
///
/// 这里不丢弃消息（丢弃等于让攻击者能让别人的消息凭空消失），
/// 而是把不合规的富文本降级成纯文本占位：渲染器永远见不到那棵树。
fn sanitize_inbound_content(
    content: flare_im_core_protocol_grpc_types::common::message_content::Content,
) -> flare_im_core_protocol_grpc_types::common::message_content::Content {
    use flare_im_core_protocol_grpc_types::common::message_content::Content;
    let Content::RichText(ref rich) = content else {
        return content;
    };
    if rich.content_schema
        != crate::domain::content::policy::rich_doc_v2::pipeline::CONTENT_SCHEMA_RICH_DOC
    {
        return content;
    }
    match crate::domain::content::policy::rich_doc_v2::validate_doc_json(&rich.doc_json) {
        Ok(()) => content,
        Err(error) => {
            tracing::warn!(
                error = %error,
                doc_json_bytes = rich.doc_json.len(),
                "入站富文本未通过校验，降级为纯文本占位"
            );
            Content::Text(flare_im_core_protocol_grpc_types::common::TextContent {
                text: rich.plain_text.clone(),
                mentions: Vec::new(),
            })
        }
    }
}

#[cfg(test)]
#[path = "../../../../../tests/unit/infrastructure/protocol/wire/inbound_hardening_tests.rs"]
mod inbound_hardening_tests;

/// 从**已解码的内容**还原提及状态。
///
/// wire 上提及走 `TextContent.mentions`，`Message.mention_all` / `mention_users`
/// 是本地派生字段。发送侧写进 content，接收侧却从来没有读回来 ——
/// 于是对端收到的消息 `mentionAll` 恒为 false：任何端都高亮不了收到的 @，
/// 「只接收@我」也无从判断。跨端判据必须看**对端收到的那条**，
/// 只断言本地构建结果会漏掉这一整段。
pub fn mentions_from_content(
    content: &flare_im_core_protocol_grpc_types::common::MessageContent,
) -> ParsedMentions {
    use flare_im_core_protocol_grpc_types::common::{MentionType, message_content::Content};
    let Some(Content::Text(text)) = content.content.as_ref() else {
        return ParsedMentions::default();
    };
    let mut parsed = ParsedMentions::default();
    for mention in &text.mentions {
        match MentionType::try_from(mention.r#type) {
            Ok(MentionType::All) => parsed.mention_all = true,
            Ok(MentionType::User) => {
                let id = mention.user_id.trim();
                if !id.is_empty() && !parsed.user_ids.iter().any(|x| x == id) {
                    parsed.user_ids.push(id.to_string());
                }
            }
            Ok(MentionType::Multi) => {
                for id in &mention.user_ids {
                    let id = id.trim();
                    if !id.is_empty() && !parsed.user_ids.iter().any(|x| x == id) {
                        parsed.user_ids.push(id.to_string());
                    }
                }
            }
            _ => {}
        }
    }
    parsed
}

pub fn search_text_for_content_bytes(bytes: &[u8]) -> Option<String> {
    decode_content_bytes(bytes)
        .ok()
        .and_then(|decoded| decoded_content_to_elem(&decoded).ok().flatten())
        .and_then(|elem| crate::domain::message::policy::search_projection::elem_search_text(&elem))
}

#[cfg(test)]
#[path = "../../../../../tests/unit/infrastructure/protocol/wire/content_mapping.rs"]
mod content_mapping;

mod json;
