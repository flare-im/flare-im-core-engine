//! 消息回执投影 `MessageReceiptView`：核心 SDK 给每条消息算好的回执状态与群聊已读摘要。
//! 宿主与 Kit 只画它，不再从 `status` / `isRead` / `localState` 自己映射。
//!
//! - `status`：pending | sending | sent | read | failed 五态，没有 delivered（没有真实的投递数据，
//!   且与已读只靠颜色区分）。单聊：对方已读（`isRead`，由对端已读回执单调推进）为 read。群聊：
//!   只有已读摘要说全部已读才是 read；没有摘要（超大群、尚未取到）一律 sent，不猜。
//! - `readSummary`：只在群聊里本人发出的消息上，数据来自 Core 的已读摘要查询（见
//!   `application::services::read_summaries`）；单聊、超大群、尚未取到时没有。
//!
//! 摘要只在本机的视图消息上，以 [`READ_SUMMARY_JSON_KEY`] 这个本地属性携带：不入库、不上 wire
//! （收发两个方向都剥离），序列化给宿主时变成 `receipt.readSummary` 并从 `attributes` 里拿掉。
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::domain::message::model::{ConversationType, IMMessage, MessageStatus};

/// 视图消息上携带已读摘要的本地属性键（JSON：[`MessageReadSummary`]）。
pub(crate) const READ_SUMMARY_JSON_KEY: &str = "readSummaryJson";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum MessageReceiptStatus {
    /// 本地已构建、尚未进入发送。
    Pending,
    /// 发送中（含媒体上传中），尚无服务端序号。
    Sending,
    /// 服务端已接受。
    Sent,
    /// 单聊对方已读；群聊全部已读。
    Read,
    /// 发送失败，可重试。
    Failed,
}

/// 群聊里本人一条消息的已读情况（不含发送者本人）。`total = readCount + unreadCount`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MessageReadSummary {
    pub read_count: u32,
    pub unread_count: u32,
    pub total: u32,
}

impl MessageReadSummary {
    /// 可展示的摘要：总数大于 0 且计数自洽（Core 约定 total 为 0 时不显示）。
    pub fn is_displayable(&self) -> bool {
        self.total > 0 && self.read_count.checked_add(self.unread_count) == Some(self.total)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MessageReceiptView {
    pub status: MessageReceiptStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_summary: Option<MessageReadSummary>,
}

impl IMMessage {
    fn is_group_message(&self) -> bool {
        self.conversation_type == ConversationType::Group as i32
    }

    /// 视图消息携带的群已读摘要；不是群消息、没有或不可展示时为 `None`。
    pub fn read_summary(&self) -> Option<MessageReadSummary> {
        if !self.is_group_message() {
            return None;
        }
        let raw = self.attributes.get(READ_SUMMARY_JSON_KEY)?;
        crate::domain::content::policy::json::from_str::<MessageReadSummary>(raw)
            .ok()
            .filter(MessageReadSummary::is_displayable)
    }

    /// 写入（或清除）视图消息上的已读摘要；只用于交给宿主的视图副本。
    pub(crate) fn set_read_summary(&mut self, summary: Option<MessageReadSummary>) {
        match summary.filter(MessageReadSummary::is_displayable) {
            Some(summary) => {
                if let Ok(raw) = serde_json::to_string(&summary) {
                    self.attributes
                        .insert(READ_SUMMARY_JSON_KEY.to_owned(), raw);
                }
            }
            None => {
                self.attributes.remove(READ_SUMMARY_JSON_KEY);
            }
        }
    }

    /// 这条消息的回执投影。发送者是不是本人由宿主判断（Kit 对他人消息不画回执）。
    pub fn receipt_view(&self) -> MessageReceiptView {
        let read_summary = self.read_summary();
        let status = if self.local_state.failed || self.status == MessageStatus::Failed as i32 {
            MessageReceiptStatus::Failed
        } else if self.conversation_seq == 0 && self.status <= MessageStatus::Created as i32 {
            if self.status == MessageStatus::Created as i32
                || self.local_state.sending
                || self.local_state.uploading
            {
                MessageReceiptStatus::Sending
            } else {
                MessageReceiptStatus::Pending
            }
        } else {
            let read = if self.is_group_message() {
                read_summary.is_some_and(|summary| summary.unread_count == 0)
            } else {
                self.is_read
            };
            if read {
                MessageReceiptStatus::Read
            } else {
                MessageReceiptStatus::Sent
            }
        };
        MessageReceiptView {
            status,
            read_summary,
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/domain/message/model/receipt/tests.rs"]
mod tests;
