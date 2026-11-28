//! 会话个人设置上行（置顶、免打扰、归档、草稿、大群全部消息通知）。会话写用例经这个端口推给服务端，
//! 实现走同步协议，在 runtime 装配时注入。

use std::pin::Pin;

use crate::domain::sync::port::SessionSyncRunner;
use crate::error::Result;

/// 单次设置 patch（optional 表示是否修改该字段）
#[derive(Debug, Clone, Default)]
pub struct ConversationUserSettingsPatch {
    pub is_pinned: Option<bool>,
    pub is_muted: Option<bool>,
    pub is_archived: Option<bool>,
    pub draft: Option<String>,
    pub clear_history_through_seq: Option<u64>,
    /// 大群里显式开启「全部消息通知」。
    pub notify_all: Option<bool>,
}

pub trait ConversationSettingsSync: SessionSyncRunner {
    /// 把 `patch` 里改了的项推给服务端，`base_settings_version` 是本地手上的版本。
    fn push_conversation_user_settings<'a>(
        &'a self,
        conversation_id: &'a str,
        base_settings_version: u64,
        patch: ConversationUserSettingsPatch,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + 'a>>;

    /// 显式建会话：把整张成员表一次性交服务端（之后消息不再携带成员表）。返回服务端是否建成；
    /// 失败时调用方回退到「首条消息携带成员表」的兜底建会话。
    fn ensure_conversation<'a>(
        &'a self,
        conversation_id: &'a str,
        conversation_type: i32,
        business_type: &'a str,
        channel_id: &'a str,
        member_ids: Vec<String>,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<bool>> + Send + 'a>>;
}
