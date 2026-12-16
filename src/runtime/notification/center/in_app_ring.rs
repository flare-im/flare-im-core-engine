//! 前台单会话响铃阶梯：应用在前台、消息来自没在看的会话时，横幅每次都更新，响不响按会话限频。
//!
//! 规则与闸门的槽位响铃阶梯相同（`GateConfig::loud_ladder`，单聊 10/30/120/300 s，群 30/120/600 s）：
//! 会话第一条响；之后过了当前档的间隔才再响；间隔内有普通消息被压住，下一次响铃时升一档；安静满一档
//! 的间隔降一档；空闲超过槽位过期时长从头算。点名与紧急不看阶梯，只受设备最小间隔约束；静默档从不响。
//! 令牌桶、摘要与厂商上限是系统通知的预算，前台不用。

use flare_im_notify_rules::{ConversationKind, GateConfig, Tier};

/// 一个会话在前台的响铃状态。`default()` 是关着的：下一条算第一条。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct InAppRing {
    /// 最近一条消息的时刻；`None` 表示关着。
    last_msg_ms: Option<i64>,
    last_loud_ms: Option<i64>,
    level: u8,
    /// 当前档的间隔内有普通消息被压住没响。
    suppressed: bool,
}

impl InAppRing {
    /// 记入一条消息，答复它该不该响。`device_ok`：设备最小响铃间隔已过，且这一批还没响过。
    pub(super) fn ring(
        &mut self,
        now_ms: i64,
        tier: Tier,
        kind: ConversationKind,
        config: &GateConfig,
        device_ok: bool,
    ) -> bool {
        let ladder = config.loud_ladder(kind);
        if let Some(last) = self.last_msg_ms {
            let idle = now_ms.saturating_sub(last);
            if idle >= config.slot_idle_expiry_ms {
                *self = Self::default();
            } else {
                // 安静满一个当前间隔，之前的「来得太快」不再拿来升档。
                if idle >= ladder.at(self.level) {
                    self.suppressed = false;
                }
                self.level = ladder.down_after_idle(self.level, idle);
            }
        }
        let first = self.last_msg_ms.is_none();
        self.last_msg_ms = Some(now_ms);
        let loud = match tier {
            Tier::Quiet => false,
            Tier::Priority => device_ok,
            Tier::Normal => {
                let ladder_ok = first
                    || self
                        .last_loud_ms
                        .is_none_or(|last| now_ms.saturating_sub(last) >= ladder.at(self.level));
                if !ladder_ok {
                    self.suppressed = true;
                }
                ladder_ok && device_ok
            }
        };
        if loud {
            // 升档放在下一次响铃时：被压住的当下就升，会把正在等的这一次也拉长。
            if self.suppressed {
                self.level = ladder.up(self.level);
            }
            self.suppressed = false;
            self.last_loud_ms = Some(now_ms);
        }
        loud
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/runtime/notification/center/in_app_ring.rs"]
mod tests;
