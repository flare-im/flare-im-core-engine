//! 入站编辑的纵深防御。
//!
//! 插件卡（顶层 APP_CARD `flare.plugin.message.v1`）由平台代发并绑定插件实体，Core 不允许编辑它，
//! 也不允许把别的消息编辑成它。SDK 应用入站编辑事件（同步回放与实时下发）时再拦一道：一条编辑
//! 若改的是插件卡，或会把普通消息变成插件卡，就不落库、不发 `Edited`，事件按已处理计入游标
//! （重放也只会得到同样的结论）。
use flare_im_core_protocol::common::MessageContent;

use crate::domain::IMMessage;

/// 本地 `stored` 是否可以按 `new_content` 应用入站编辑：两边都不是顶层插件卡。
pub(crate) fn inbound_edit_allowed(stored: &IMMessage, new_content: &MessageContent) -> bool {
    !stored.content_restricted()
        && !stored.is_top_level_plugin_card()
        && !IMMessage::content_is_plugin_card(new_content)
}

#[cfg(test)]
#[path = "../../../../tests/unit/domain/message/policy/edit/tests.rs"]
mod tests;
