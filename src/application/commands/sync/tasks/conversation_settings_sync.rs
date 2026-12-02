//! 会话个人设置上行（置顶、免打扰、归档、草稿、大群全部消息通知）。会话写用例经这个端口推给服务端，
//! 实现走同步协议，在 runtime 装配时注入。

use std::pin::Pin;

pub use crate::domain::conversation::model::user_settings::ConversationUserSettingsPatch;
use crate::domain::sync::port::SessionSyncRunner;
use crate::error::Result;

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
        conversation_type: crate::domain::conversation::model::ConversationType,
        channel_id: &'a str,
        member_ids: Vec<String>,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<bool>> + Send + 'a>>;
}
