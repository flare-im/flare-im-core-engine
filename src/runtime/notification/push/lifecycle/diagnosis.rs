//! 触达诊断（`diagnostics.reach`）要的推送事实：本会话保留的已确认绑定（渠道与可投递），以及
//! 平台给没给过令牌。只读内存，不联网；不出令牌、绑定 id、撤销令牌或接入地址。

use super::{PushLifecycle, digest};
use crate::domain::link::model::ReachPush;

impl PushLifecycle {
    /// 与 [`PushLifecycle::push_ready`] 看同一批绑定。浏览器里没有日志，一个都没有。
    pub fn diagnosis(&self) -> ReachPush {
        let s = self.lock();
        let bindings = s.journal.as_ref().map_or_else(Vec::new, |journal| {
            journal
                .entries
                .iter()
                .filter_map(|entry| {
                    let confirmed = entry.confirmed.as_ref()?;
                    self.keep_unlocked(&s, &digest(&entry.revocation_token))
                        .then(|| (entry.provider.clone(), confirmed.deliverable))
                })
                .collect()
        });
        ReachPush {
            waiting_for_token: s.desired.is_empty(),
            bindings,
        }
    }
}
