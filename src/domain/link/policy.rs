//! 触达计划：手机在后台时谁来提醒新消息，平台要不要保留常驻链路、要不要排周期补拉。
//!
//! 判断只在这里做，平台只报事实（开关、服务在跑、省电），推送与策略的事实由引擎自己带上。
//! 触达诊断（`diagnostics.reach`）也在这里：同一份事实加平台独有的几项，判成一张排好序的检查清单。

use super::event::ConnectionPhase;
use super::model::{
    ReachCheck, ReachDiagnosisInput, ReachDiagnosisOutcome, ReachInput, ReachLevel, ReachPlan,
};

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

/// 最近一次退出原因只看一天以内的。
const LAST_EXIT_WINDOW_MS: u64 = 24 * 60 * 60 * 1000;

/// 一项检查：`id`、状态、取值、动作。
type Row<'a> = (
    &'static str,
    &'static str,
    Option<&'a str>,
    Option<&'static str>,
);

/// 触达诊断：按事实判出检查清单，先按 fail、warn、advice、ok，同一级按下面的固定顺序；`status` 取
/// 第一项，没有任何项时为 ok。平台没带的事实不出对应的项。
pub fn reach_diagnosis(input: &ReachDiagnosisInput) -> ReachDiagnosisOutcome {
    let plan = reach_plan(&input.reach);
    let rows = [
        notifications_row(input),
        push_row(input),
        resident_link_row(input, plan),
        battery_row(input, plan),
        standby_bucket_row(input, plan),
        last_exit_row(input),
        auto_start_row(input, plan),
        link_row(input),
    ];
    let mut checks: Vec<ReachCheck> = rows
        .into_iter()
        .flatten()
        .map(|(id, status, value, action)| ReachCheck {
            id: id.to_owned(),
            status: status.to_owned(),
            value: value.map(str::to_owned),
            action: action.map(str::to_owned),
        })
        .collect();
    // 稳定排序：同一级保持上面的固定顺序。
    checks.sort_by_key(|check| {
        ["fail", "warn", "advice", "ok"]
            .iter()
            .position(|status| *status == check.status)
    });
    let status = checks
        .first()
        .map_or_else(|| "ok".to_owned(), |check| check.status.clone());
    ReachDiagnosisOutcome {
        plan,
        checks,
        status,
        mode: reach_mode(input, plan),
    }
}

/// 不托管、自己保活的手机（Android、鸿蒙）。
fn resident_platform(reach: &ReachInput) -> bool {
    reach.mobile && !reach.parks
}

/// 已登录：有会话才谈得上推送绑定与链路。
fn signed_in(input: &ReachDiagnosisInput) -> bool {
    input.link != ConnectionPhase::Idle
}

/// 手机上通知允不允许只认引擎的事实（推送权限），请求里的权限只用来分清「没问过」和「已拒绝」，
/// 档位和权限行就不会自相矛盾；桌面与 Web 只靠请求。
fn notifications_row<'a>(input: &'a ReachDiagnosisInput) -> Option<Row<'a>> {
    let asked = input.request.notification_permission.as_deref();
    let permission = if input.reach.mobile {
        match (input.reach.notifications, asked) {
            (true, _) => "granted",
            (false, Some("notDetermined")) => "notDetermined",
            (false, _) => "denied",
        }
    } else {
        asked?
    };
    match permission {
        "granted" => Some(("notifications", "ok", None, None)),
        "notDetermined" => Some((
            "notifications",
            "warn",
            None,
            Some("requestNotificationPermission"),
        )),
        "denied" => Some((
            "notifications",
            "fail",
            None,
            Some("openNotificationSettings"),
        )),
        _ => None,
    }
}

fn push_row<'a>(input: &'a ReachDiagnosisInput) -> Option<Row<'a>> {
    let reach = &input.reach;
    if !(reach.mobile && signed_in(input) && reach.notifications) {
        return None;
    }
    if reach.push_ready {
        return Some(("push", "ok", Some("ready"), None));
    }
    let value = if input.push.bindings.iter().any(|(_, d)| *d == Some(false)) {
        "notEnabled"
    } else if input.push.waiting_for_token {
        "unavailable"
    } else {
        "pending"
    };
    // iOS 只能靠推送（spec §15.5），部署没配好就是 fail；用户改不了，不给动作。
    let status = if reach.parks { "fail" } else { "warn" };
    Some(("push", status, Some(value), None))
}

fn resident_link_row<'a>(input: &'a ReachDiagnosisInput, plan: ReachPlan) -> Option<Row<'a>> {
    let reach = &input.reach;
    if !resident_platform(reach) {
        return None;
    }
    let (status, value, action) = if plan.background_link && reach.resident_running {
        ("ok", "running", None)
    } else if reach.push_ready
        && reach.power_saver
        && reach.resident_switch
        && reach.allow_resident_link
    {
        ("ok", "pausedForPowerSaver", None)
    } else if reach.push_ready && !reach.resident_switch {
        ("ok", "notNeeded", None)
    } else if !reach.allow_resident_link {
        ("warn", "forbidden", None)
    } else if !reach.resident_switch {
        ("warn", "off", Some("enableResidentLink"))
    } else {
        ("fail", "notRunning", Some("openBatterySettings"))
    };
    Some(("residentLink", status, Some(value), action))
}

fn battery_row<'a>(input: &'a ReachDiagnosisInput, plan: ReachPlan) -> Option<Row<'a>> {
    let exempt = input.request.battery_exempt?;
    if !resident_platform(&input.reach) {
        return None;
    }
    let (status, value, action) = if input.request.background_restricted == Some(true) {
        ("fail", "restricted", Some("openBatterySettings"))
    } else if exempt {
        ("ok", "exempt", None)
    } else if plan.background_link {
        ("warn", "optimized", Some("requestBatteryExemption"))
    } else {
        // 提醒归推送：能用推送的应用不建议去要豁免（D21）。
        ("ok", "optimized", None)
    };
    Some(("batteryOptimization", status, Some(value), action))
}

fn standby_bucket_row<'a>(input: &'a ReachDiagnosisInput, plan: ReachPlan) -> Option<Row<'a>> {
    let bucket = input.request.standby_bucket.as_deref()?;
    let (status, action) = match bucket {
        // 把应用设为不受限即可免于分桶。
        "restricted" => ("fail", Some("openBatterySettings")),
        // 周期任务会被推迟。
        "rare" if plan.level == ReachLevel::Periodic => ("warn", None),
        "active" | "workingSet" | "frequent" | "rare" => ("ok", None),
        _ => return None,
    };
    Some(("standbyBucket", status, Some(bucket), action))
}

fn last_exit_row<'a>(input: &'a ReachDiagnosisInput) -> Option<Row<'a>> {
    let request = input.request;
    let at = request.last_exit_at_ms?;
    if input.now_ms.saturating_sub(at) > LAST_EXIT_WINDOW_MS {
        return None;
    }
    match request.last_exit.as_deref()? {
        // 强行停止和从最近任务划掉报的是同一个原因，分不开。
        reason @ "userRequested" => {
            let action =
                (request.auto_start_settings == Some(true)).then_some("openAutoStartSettings");
            Some(("lastExit", "warn", Some(reason), action))
        }
        reason @ "lowMemory" => Some(("lastExit", "advice", Some(reason), None)),
        _ => None,
    }
}

/// 读不到自启动开没开，只能建议。
fn auto_start_row<'a>(input: &'a ReachDiagnosisInput, plan: ReachPlan) -> Option<Row<'a>> {
    (resident_platform(&input.reach)
        && input.request.auto_start_settings == Some(true)
        && plan.level != ReachLevel::Push)
        .then_some(("autoStart", "advice", None, Some("openAutoStartSettings")))
}

fn link_row<'a>(input: &'a ReachDiagnosisInput) -> Option<Row<'a>> {
    if !signed_in(input) {
        return None;
    }
    let status = match input.link {
        ConnectionPhase::Online | ConnectionPhase::Syncing => "ok",
        ConnectionPhase::ActionRequired => "fail",
        _ => "warn",
    };
    let action = (status != "ok").then_some("openConnectionDiagnostics");
    Some(("link", status, Some(input.link.as_str()), action))
}

/// 报告里的提醒模式。
fn reach_mode(input: &ReachDiagnosisInput, plan: ReachPlan) -> &'static str {
    let push = input.reach.push_ready;
    let vendor = input.push.bindings.iter().any(|(provider, deliverable)| {
        *deliverable != Some(false) && matches!(provider.as_str(), "getui" | "jpush")
    });
    match (input.reach.mobile, push, plan.background_link) {
        (false, _, _) => "selfHosted",
        (true, true, _) if vendor => "external",
        (true, true, true) => "hybrid",
        (true, false, true) => "selfHosted",
        (true, true, false) => "native",
        (true, false, false) => "none",
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/domain/link/policy/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../tests/unit/domain/link/policy/diagnosis.rs"]
mod diagnosis;
