//! 消息动作可用性：一条消息此刻能做什么。
//!
//! "谁能撤回""什么能编辑""撤回后还能不能复制"——这些是**产品中立的规则**，
//! 同一条消息在任何端都必须给出同一个答案，所以只能有一份，放在核心
//! （flare-im-spec 约束 4）。
//!
//! 此前这份规则散在各端：iOS 有完整判定（`MessageMenuModel`），
//! Android 的菜单则是一个**无条件全显的静态列表** —— `Pin` 与 `Unpin` 同时出现、
//! 别人的消息上也显示 `Recall`、图片上也显示 `Edit`。用户点了必然失败。
//!
//! 规则取自 iOS 那份（最完整、且已在真机上跑过）。

use crate::domain::{IMMessage, MessageStatus, MessageType};

/// 判定所需的上下文——消息本身给不出的那些。
#[derive(Debug, Clone, Default)]
pub struct MessageActionContext {
    pub current_user_id: String,
    pub is_connected: bool,
    /// 处于多选模式：单条动作（回复/编辑/撤回）此时应让位。
    pub multi_select_mode: bool,
    /// 本地待发（尚未拿到服务端回执）。
    pub is_pending: bool,
    /// 发送失败。
    pub is_failed: bool,
    pub is_pinned: bool,
    /// 插件卡片（`flare.plugin.message.v1`）声明了 `forwardable`。插件卡片默认绑定在所在会话里，
    /// 不能转发；只有当前目录里它的 message-content 贡献声明可转发时，调用方才置 true。
    pub plugin_forwardable: bool,
}

/// 一条消息此刻可用的动作。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MessageActionAvailability {
    pub can_reply: bool,
    pub can_forward: bool,
    pub can_copy: bool,
    pub can_edit: bool,
    pub can_delete: bool,
    pub can_recall: bool,
    pub can_pin: bool,
    pub can_unpin: bool,
    pub can_react: bool,
    pub can_multi_select: bool,
    pub can_save: bool,
    pub can_resend: bool,
}

/// 一条消息本身能不能被转发：撤回或删除的不能；插件卡片（`flare.plugin.message.v1`）默认绑定在所在会话里，
/// 只有当前目录里它的 message-content 贡献声明了 `forwardable`（`plugin_forwardable`）才能。
///
/// 菜单的「转发」（[`message_action_availability`] 的 `can_forward`，另看待发）与构建转发记录
/// （`message_builder.create_forward` 拒收不能转发的源消息）读的是同一条规则。
pub fn message_forwardable(message: &IMMessage, plugin_forwardable: bool) -> bool {
    let active =
        message.status != MessageStatus::Recalled && message.status != MessageStatus::Deleted;
    active
        && !message.content_restricted()
        && (plugin_forwardable || message.plugin_message().is_none())
}

/// 断线时也能重新进发件箱、联网后发出的普通消息（文字、表情、语音、图片、视频、文件、位置、名片等）。
/// 业务自定义、应用卡片、插件消息与系统类消息要服务端即时答复，不排队；阅后即焚在
/// [`message_action_availability`] 里已没有任何动作。
pub fn message_queueable(message: &IMMessage) -> bool {
    message.plugin_message().is_none()
        && matches!(
            message.message_type,
            MessageType::Text
                | MessageType::RichText
                | MessageType::Image
                | MessageType::ImageGroup
                | MessageType::Video
                | MessageType::Audio
                | MessageType::File
                | MessageType::Location
                | MessageType::Card
                | MessageType::Sticker
                | MessageType::Emoji
                | MessageType::LinkCard
                | MessageType::Forward
                | MessageType::Thread
                | MessageType::Quote
        )
}

/// 计算一条消息此刻可用的动作。
pub fn message_action_availability(
    message: &IMMessage,
    ctx: &MessageActionContext,
) -> MessageActionAvailability {
    if message.content_restricted() {
        return MessageActionAvailability::default();
    }
    let recalled = message.status == MessageStatus::Recalled;
    let deleted = message.status == MessageStatus::Deleted;
    // 「活着」= 既没撤回也没删除。撤回/删除是终态，绝大多数动作到此为止。
    let active = !recalled && !deleted;

    let is_failed = ctx.is_failed || message.status == MessageStatus::Failed;
    let self_sent = !ctx.current_user_id.is_empty() && message.sender_id == ctx.current_user_id;
    let editable_type =
        message.message_type == MessageType::Text || message.message_type == MessageType::RichText;
    let media_type = matches!(
        message.message_type,
        MessageType::Image
            | MessageType::Video
            | MessageType::Audio
            | MessageType::File
            | MessageType::ImageGroup
    );
    let single = !ctx.multi_select_mode;

    MessageActionAvailability {
        can_reply: single && active,
        can_forward: !ctx.is_pending && message_forwardable(message, ctx.plugin_forwardable),
        // 复制看的是"有没有可复制的正文"，而不是消息类型：
        // 一条没有文字的图片消息，复制什么都不会发生，不该给这个入口。
        can_copy: active
            && message
                .text_for_storage()
                .is_some_and(|text| !text.trim().is_empty()),
        can_edit: single && self_sent && active && !ctx.is_pending && !is_failed && editable_type,
        can_delete: active,
        can_recall: single && self_sent && active && !is_failed,
        can_pin: active && !ctx.is_pending && !ctx.is_pinned,
        can_unpin: active && !ctx.is_pending && ctx.is_pinned,
        can_react: active && !ctx.is_pending,
        can_multi_select: active,
        can_save: media_type && active && !ctx.is_pending,
        // 自己发的、确实失败的才能重发；普通消息断线时也能重发（回发件箱，联网后发出一次），
        // 不能排队的只在连着时重发。
        can_resend: is_failed && self_sent && (ctx.is_connected || message_queueable(message)),
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/domain/message/policy/actions/tests.rs"]
mod tests;
/// 一条**自己发出的**消息该显示什么送达状态。
///
/// 与动作可用性同理：这是产品中立的展示规则，四端必须一致，
/// 所以真源在核心，各端按 `sdk-spec/message-action-vectors.json` 对齐。
///
/// 视觉约定（与 iOS `DeliveryStatusGlyph`、kit `messageStateToNumber` 一致）：
/// - `sending` 转圈；`failed` 叹号；`delivered` 单勾；`read` 双勾；`none` 不显示。
/// - proto 的 SENT(2) 与 PERSISTED(3) **都是单勾**：对用户而言"服务端收下了"
///   和"已落库"没有区别，不值得用两个符号去区分。
/// - 撤回/删除是终态，由占位气泡接管展示，不再显示送达状态。
/// - 对方发来的消息不显示任何送达状态（那是发送方才关心的事）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageDeliveryState {
    None,
    Sending,
    Failed,
    Delivered,
    Read,
}

impl MessageDeliveryState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Sending => "sending",
            Self::Failed => "failed",
            Self::Delivered => "delivered",
            Self::Read => "read",
        }
    }
}

pub fn message_delivery_state(
    message: &IMMessage,
    ctx: &MessageActionContext,
) -> MessageDeliveryState {
    let self_sent = !ctx.current_user_id.is_empty() && message.sender_id == ctx.current_user_id;
    if !self_sent {
        return MessageDeliveryState::None;
    }
    if message.status == MessageStatus::Recalled || message.status == MessageStatus::Deleted {
        return MessageDeliveryState::None;
    }
    if ctx.is_failed || message.status == MessageStatus::Failed {
        return MessageDeliveryState::Failed;
    }
    if ctx.is_pending {
        return MessageDeliveryState::Sending;
    }
    if message.is_read {
        return MessageDeliveryState::Read;
    }
    MessageDeliveryState::Delivered
}
