//! 提示台账：每个合并键已经提示到哪个 seq、清除到哪个 seq。
//!
//! 同一条消息可能从两条路到达用户：链路在线时引擎提示了它（或有意不响）并确认，确认却在路上丢了，
//! 服务端照样发推送；推送本身也会重复、乱序。两条路用同一个合并键（`c:` + 会话短哈希，一个会话一条
//! 通知；收件箱一条通知一个键，见 [`alert_scope`]），所以按合并键记下已提示的最大 seq，推送到达时比一下
//! 就知道该不该再响。收件箱通知没有 seq，记成 1：提示过一次就不再响。
//!
//! 只在内存里、有上限：进程重启后系统通知栏里的通知照样由合并键覆盖，最坏是多响一次。

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use sha2::{Digest, Sha256};

use crate::domain::conversation::is_user_inbox;

/// 台账最多记这么多个合并键；再多就丢最久没碰过的那个。
pub(crate) const ALERT_LEDGER_CAPACITY: usize = 512;

/// 一条推送不再展示的原因（诊断用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AlertSkip {
    /// 同一合并键已经在相同或更大的 seq 上提示过。
    AlreadyAlerted,
    /// 已经有更新的通知，或这一段已被清除过。
    Stale,
}

#[derive(Debug, Clone, Copy, Default)]
struct Mark {
    /// 已提示（或本进程有意不响）的最大 seq。
    alerted: u64,
    /// 已清除到的 seq。
    cleared: u64,
    /// 最近一次被碰到的时刻（台账内的逻辑时钟），满了按它淘汰。
    used: u64,
}

#[derive(Default)]
struct Ledger {
    /// 链路记账从会话算合并键，合并键里带应用。
    app: Option<String>,
    marks: HashMap<String, Mark>,
    clock: u64,
}

impl Ledger {
    /// 取（必要时新建）一个合并键的记录并记下这次使用；满了先淘汰最久没碰过的。
    fn touch(&mut self, collapse_id: &str) -> &mut Mark {
        self.clock += 1;
        let clock = self.clock;
        if !self.marks.contains_key(collapse_id) && self.marks.len() >= ALERT_LEDGER_CAPACITY {
            let oldest = self
                .marks
                .iter()
                .min_by_key(|(_, mark)| mark.used)
                .map(|(key, _)| key.clone());
            if let Some(oldest) = oldest {
                self.marks.remove(&oldest);
            }
        }
        let mark = self.marks.entry(collapse_id.to_owned()).or_default();
        mark.used = clock;
        mark
    }
}

/// 一个会话（一个登录账号）的提示台账。链路的提示决策点往里记「真提示了」「有意不响」，推送入口往里
/// 记「推送展示了、清除了」，两边都按它判断还该不该提示。只是确认了、却没提示的不记。
#[derive(Default)]
pub(crate) struct AlertLedger {
    state: Mutex<Ledger>,
}

impl AlertLedger {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, Ledger> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// 定下台账属于哪个应用：链路上的消息要靠它算出合并键。应用变了（换了账号），旧记录全部作废。
    pub fn scope(&self, app_id: &str) {
        let mut ledger = self.lock();
        if ledger.app.as_deref() != Some(app_id) {
            ledger.app = Some(app_id.to_owned());
            ledger.marks.clear();
        }
    }

    /// 会话的合并键（按台账定下的应用）。还没定下应用时为 `None`。
    pub fn collapse_id(&self, conversation_id: &str) -> Option<String> {
        let ledger = self.lock();
        let app = ledger.app.as_deref()?;
        Some(conversation_collapse_id(app, conversation_id))
    }

    /// 这台设备摘要通知的合并键（按台账定下的应用）。还没定下应用时为 `None`。
    pub fn digest_collapse_id(&self, user_id: &str, device_id: &str) -> Option<String> {
        let ledger = self.lock();
        let app = ledger.app.as_deref()?;
        Some(device_digest_collapse_id(app, user_id, device_id))
    }

    /// 链路上实时到达、本进程有意不响的消息（会话、seq）：免打扰、正在看、闸门压住、关了前台提醒。
    /// 本进程照样确认它们，同一条的推送再到达时也不该响。还没定下应用时算不出合并键，不记。
    pub fn note_silenced(&self, silenced: &[(String, u64)]) {
        let mut ledger = self.lock();
        let Some(app) = ledger.app.clone() else {
            return;
        };
        for (conversation_id, seq) in silenced {
            if conversation_id.is_empty() || *seq == 0 {
                continue;
            }
            let mark = ledger.touch(&conversation_collapse_id(&app, conversation_id));
            mark.alerted = mark.alerted.max(*seq);
        }
    }

    /// `collapse_id` 上的 `seq` 已经提示过、有意不响过，或已被清除（只读，不算一次使用）。
    pub fn covers(&self, collapse_id: &str, seq: u64) -> bool {
        self.lock()
            .marks
            .get(collapse_id)
            .is_some_and(|mark| mark.alerted.max(mark.cleared) >= seq)
    }

    /// 推送要在 `collapse_id` 上展示 `seq`。可以展示时记下并返回 `Ok`；同一处已经清除过这一段时是
    /// [`AlertSkip::Stale`]。
    ///
    /// `replace` 为假（新通知、静默更新）：已在相同或更大的 seq 上提示过就是
    /// [`AlertSkip::AlreadyAlerted`]。为真（撤回替换）：替换的正是已经展示的那条，相同的 seq 照常
    /// 放行，只有更新的通知已经展示时才是 [`AlertSkip::Stale`]。
    pub fn claim_alert(&self, collapse_id: &str, seq: u64, replace: bool) -> Result<(), AlertSkip> {
        let mut ledger = self.lock();
        let mark = ledger.touch(collapse_id);
        if mark.cleared >= seq {
            return Err(AlertSkip::Stale);
        }
        if replace {
            if mark.alerted > seq {
                return Err(AlertSkip::Stale);
            }
        } else if mark.alerted >= seq {
            return Err(AlertSkip::AlreadyAlerted);
        }
        mark.alerted = mark.alerted.max(seq);
        Ok(())
    }

    /// 提示过、还没清除的合并键与它们提示到的 seq。应用回到前台时据此撤掉已读会话的通知。
    pub fn uncleared(&self) -> Vec<(String, u64)> {
        self.lock()
            .marks
            .iter()
            .filter(|(_, mark)| mark.alerted > mark.cleared)
            .map(|(collapse_id, mark)| (collapse_id.clone(), mark.alerted))
            .collect()
    }

    /// 清除 `collapse_id` 上截至 `seq` 的通知。展示着的已经是更新的一条（`seq` 之后的消息）时不能
    /// 清，返回 [`AlertSkip::Stale`]。
    pub fn claim_clear(&self, collapse_id: &str, seq: u64) -> Result<(), AlertSkip> {
        let mut ledger = self.lock();
        let mark = ledger.touch(collapse_id);
        if mark.alerted > seq {
            return Err(AlertSkip::Stale);
        }
        mark.cleared = mark.cleared.max(seq);
        Ok(())
    }
}

/// 通知的覆盖范围：合并键与通知状态都按它取。普通会话按会话；用户收件箱里的通知互不相干，每条按
/// 消息各占一个（`inbox:<用户>#<消息>`），否则后一条会替换掉前一条。与服务端推送服务
/// （`push_policy::alert_scope`）同一规则，链路与推送两条路径才落在同一条通知上。
pub(crate) fn alert_scope<'a>(conversation_id: &'a str, message_id: &str) -> Cow<'a, str> {
    let message_id = message_id.trim();
    if is_user_inbox(conversation_id) && !message_id.is_empty() {
        Cow::Owned(format!("{conversation_id}#{message_id}"))
    } else {
        Cow::Borrowed(conversation_id)
    }
}

/// 会话的合并键：`c:` 加 `SHA-256(应用 \0 会话)` 前 16 字节的小写十六进制。与服务端推送任务里的
/// 合并键逐字节相同，链路与推送才会落在同一条通知上。
pub(crate) fn conversation_collapse_id(app_id: &str, conversation_id: &str) -> String {
    collapse_key("c:", &[app_id, conversation_id])
}

/// 一台设备上摘要通知的合并键：`d:` 加 `SHA-256(应用 \0 用户 \0 设备)` 前 16 字节的小写十六进制。
/// 与服务端 `device_digest_collapse_key` 逐字节相同，链路与推送出的摘要才是同一条通知。
pub(crate) fn device_digest_collapse_id(app_id: &str, user_id: &str, device_id: &str) -> String {
    collapse_key("d:", &[app_id, user_id, device_id])
}

/// 各段之间夹一个 0 字节再取 SHA-256，("a","bc") 与 ("ab","c") 不撞。
fn collapse_key(prefix: &str, parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            hasher.update([0u8]);
        }
        hasher.update(part.as_bytes());
    }
    let digest = hasher.finalize();
    format!("{prefix}{}", hex::encode(&digest[..16]))
}

#[cfg(test)]
#[path = "../../../../tests/unit/runtime/notification/alert/ledger/tests.rs"]
mod tests;
