//! 触达计划：手机在后台时谁来提醒新消息，平台要不要保留常驻链路、要不要排周期补拉。
//!
//! 判断只在这里做，平台只报事实（开关、服务在跑、省电），推送与策略的事实由引擎自己带上。

use super::model::{ReachInput, ReachLevel, ReachPlan};

/// 由事实得出触达计划。
///
/// - 通知关了（只看手机）谁都提醒不了：`foreground`。
/// - 推送可用就交给推送；省电模式下这时还要停掉常驻链路，让系统省电。
/// - 桌面与 Web 的进程在后台照常运行：`link`。
/// - 手机想常驻（不托管、开关开、策略允许）而服务在跑：`link`；否则只能周期补拉：`periodic`，
///   服务没起来时 `background_link` 仍为真，平台接着重试。
pub fn reach_plan(input: &ReachInput) -> ReachPlan {
    let notifications = !input.mobile || input.notifications;
    let push = input.push_ready;
    let wants_link = input.mobile
        && !input.parks
        && input.resident_switch
        && input.allow_resident_link
        && !(input.power_saver && push);
    let linked = wants_link && input.resident_running;
    let level = if !notifications {
        ReachLevel::Foreground
    } else if push {
        ReachLevel::Push
    } else if !input.mobile || linked {
        ReachLevel::Link
    } else {
        ReachLevel::Periodic
    };
    ReachPlan {
        level,
        background_link: wants_link,
        periodic_catch_up: input.mobile && !input.parks && notifications && !push && !linked,
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/domain/link/policy/tests.rs"]
mod tests;
