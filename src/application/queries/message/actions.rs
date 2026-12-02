use super::message_view::MessageQueries;
use crate::error::Result;

impl MessageQueries {
    /// 一条消息此刻可用的动作（能不能撤回/编辑/复制/置顶……）。
    ///
    /// 规则在核心（`domain::message_actions`），各端只消费结果——
    /// 同一条消息在任何端都必须给出同一个答案。situational 的入参
    /// （多选模式、待发/失败、是否已置顶、是否在线）由调用方给，
    /// 因为那是此刻的 UI 状态，核心看不到。
    pub(crate) async fn action_availability(
        &self,
        message_id: &str,
        multi_select_mode: bool,
        is_pending: bool,
        is_failed: bool,
        is_pinned: bool,
        is_connected: bool,
    ) -> Result<crate::domain::message::policy::actions::MessageActionAvailability> {
        self.session_guard
            .run(async {
                // An unknown message offers no action.
                let Some(message) = self.view_assembler.get(message_id).await? else {
                    return Ok(Default::default());
                };
                // Plugin cards are bound to their conversation unless the catalog says otherwise.
                let plugin_forwardable = match (message.plugin_message(), &self.plugin_cards) {
                    (Some(card), Some(plugin_cards)) => plugin_cards.forwardable(&card).await,
                    _ => false,
                };
                let ctx = crate::domain::message::policy::actions::MessageActionContext {
                    current_user_id: self.session_guard.capture_user().await?.unwrap_or_default(),
                    is_connected,
                    multi_select_mode,
                    is_pending,
                    is_failed,
                    is_pinned,
                    plugin_forwardable,
                };
                Ok(
                    crate::domain::message::policy::actions::message_action_availability(
                        &message, &ctx,
                    ),
                )
            })
            .await
    }
}
