//! 提示台账：每个合并键已经提示到哪个 seq、清除到哪个 seq。
//!
//! 同一条消息可能从两条路到达用户：链路在线时引擎确认了它（谁确认谁负责提示），确认却在路上丢了，
//! 服务端照样发推送；推送本身也会重复、乱序。两条路用同一个合并键（`c:` + 会话短哈希，一个会话一条
//! 通知），所以按合并键记下已提示的最大 seq，推送到达时比一下就知道该不该再响。
//!
//! 只在内存里、有上限：进程重启后系统通知栏里的通知照样由合并键覆盖，最坏是多响一次。

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use sha2::{Digest, Sha256};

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
    /// 已提示（或由本进程确认、承诺提示）的最大 seq。
    alerted: u64,
    /// 已清除到的 seq。
    cleared: u64,
    /// 最近一次被碰到的时刻（台账内的逻辑时钟），满了按它淘汰。
    used: u64,
}

#[derive(Default)]
struct Ledger {
    /// 链路记账从会话算合并键，合并键里带租户。
    tenant: Option<String>,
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

/// 一个会话（一个登录账号）的提示台账。链路的分发器往里记「本进程确认了、由我提示」，推送入口往里
/// 记「推送展示了、清除了」，两边都按它判断还该不该提示。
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

    /// 定下台账属于哪个租户：链路确认的消息要靠它算出合并键。租户变了（换了账号），旧记录全部作废。
    pub fn scope(&self, tenant_id: &str) {
        let mut ledger = self.lock();
        if ledger.tenant.as_deref() != Some(tenant_id) {
            ledger.tenant = Some(tenant_id.to_owned());
            ledger.marks.clear();
        }
    }

    /// 会话的合并键（按台账定下的租户）。还没定下租户时为 `None`。
    pub fn collapse_id(&self, conversation_id: &str) -> Option<String> {
        let ledger = self.lock();
        let tenant = ledger.tenant.as_deref()?;
        Some(conversation_collapse_id(tenant, conversation_id))
    }

    /// 链路上实时到达、由本进程确认了的消息（会话、seq）。确认就是承诺由本进程提示，所以同一条的
    /// 推送再到达时不该再响。还没定下租户时算不出合并键，不记。
    pub fn note_confirmed(&self, delivered: &[(String, u64)]) {
        let mut ledger = self.lock();
        let Some(tenant) = ledger.tenant.clone() else {
            return;
        };
        for (conversation_id, seq) in delivered {
            if conversation_id.is_empty() || *seq == 0 {
                continue;
            }
            let mark = ledger.touch(&conversation_collapse_id(&tenant, conversation_id));
            mark.alerted = mark.alerted.max(*seq);
        }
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

/// 会话的合并键：`c:` 加 `SHA-256(租户 \0 会话)` 前 16 字节的小写十六进制。与服务端推送任务里的
/// 合并键逐字节相同，链路与推送才会落在同一条通知上。
pub(crate) fn conversation_collapse_id(tenant_id: &str, conversation_id: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(tenant_id.as_bytes());
    hasher.update([0u8]);
    hasher.update(conversation_id.as_bytes());
    let digest = hasher.finalize();
    format!("c:{}", hex::encode(&digest[..16]))
}

#[cfg(test)]
#[path = "../../../../../tests/unit/application/commands/notification/alert/ledger/tests.rs"]
mod tests;
