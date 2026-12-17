use super::*;

/// 安卓手机：通知开着、开关开着、策略允许，其余由各用例改。
fn android() -> ReachInput {
    ReachInput {
        mobile: true,
        parks: false,
        notifications: true,
        push_ready: false,
        resident_switch: true,
        resident_running: true,
        power_saver: false,
        allow_resident_link: true,
    }
}

fn plan(level: ReachLevel, background_link: bool, periodic_catch_up: bool) -> ReachPlan {
    ReachPlan {
        level,
        background_link,
        periodic_catch_up,
    }
}

#[test]
fn push_ready_is_push_and_schedules_nothing() {
    let input = ReachInput {
        push_ready: true,
        resident_switch: false,
        resident_running: false,
        ..android()
    };
    assert_eq!(reach_plan(&input), plan(ReachLevel::Push, false, false));
}

/// HYBRID：推送可用时常驻照留，档位算推送。
#[test]
fn push_with_the_resident_link_keeps_it() {
    let input = ReachInput {
        push_ready: true,
        ..android()
    };
    assert_eq!(reach_plan(&input), plan(ReachLevel::Push, true, false));
}

#[test]
fn saver_with_push_stops_the_resident_link() {
    let input = ReachInput {
        push_ready: true,
        power_saver: true,
        ..android()
    };
    assert_eq!(reach_plan(&input), plan(ReachLevel::Push, false, false));
}

#[test]
fn saver_without_push_keeps_it() {
    let input = ReachInput {
        power_saver: true,
        ..android()
    };
    assert_eq!(reach_plan(&input), plan(ReachLevel::Link, true, false));
}

#[test]
fn running_resident_without_push_is_link() {
    assert_eq!(reach_plan(&android()), plan(ReachLevel::Link, true, false));
}

/// 前台服务被拒或被杀：补拉兜底，平台仍按 `background_link` 重试启动。
#[test]
fn refused_resident_without_push_is_periodic_and_still_wanted() {
    let input = ReachInput {
        resident_running: false,
        ..android()
    };
    assert_eq!(reach_plan(&input), plan(ReachLevel::Periodic, true, true));
}

#[test]
fn switch_off_without_push_is_periodic() {
    let input = ReachInput {
        resident_switch: false,
        ..android()
    };
    assert_eq!(reach_plan(&input), plan(ReachLevel::Periodic, false, true));
}

/// 服务还在跑（平台还没停）也不算常驻：策略说了不许。
#[test]
fn policy_forbids_resident() {
    let input = ReachInput {
        allow_resident_link: false,
        ..android()
    };
    assert_eq!(reach_plan(&input), plan(ReachLevel::Periodic, false, true));
}

#[test]
fn notifications_off_is_foreground() {
    let input = ReachInput {
        notifications: false,
        push_ready: true,
        ..android()
    };
    assert_eq!(
        reach_plan(&input),
        plan(ReachLevel::Foreground, true, false)
    );
}

/// 桌面与 Web 没有通知权限这一说，进程在后台照常运行，也不排补拉、不起常驻服务。
#[test]
fn desktop_is_link() {
    let input = ReachInput {
        mobile: false,
        notifications: false,
        ..android()
    };
    assert_eq!(reach_plan(&input), plan(ReachLevel::Link, false, false));
}

#[test]
fn ios_without_push_is_periodic_and_never_resident() {
    let input = ReachInput {
        parks: true,
        ..android()
    };
    assert_eq!(reach_plan(&input), plan(ReachLevel::Periodic, false, false));
}
