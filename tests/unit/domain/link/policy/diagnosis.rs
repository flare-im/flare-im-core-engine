use super::*;
use crate::domain::link::model::{ReachDiagnosisRequest, ReachPush};

const NOW: u64 = 1_765_000_000_000;
const HOUR: u64 = 60 * 60 * 1000;

/// 安卓手机：通知开着、开关开着、服务在跑、策略允许，推送没好，已登录且在线。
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

fn ios() -> ReachInput {
    ReachInput {
        parks: true,
        resident_switch: false,
        resident_running: false,
        ..android()
    }
}

fn desktop() -> ReachInput {
    ReachInput {
        mobile: false,
        notifications: false,
        resident_switch: false,
        resident_running: false,
        ..android()
    }
}

fn fcm(deliverable: Option<bool>) -> ReachPush {
    ReachPush {
        waiting_for_token: false,
        bindings: vec![("fcm".into(), deliverable)],
    }
}

fn diagnose_at(
    reach: ReachInput,
    push: &ReachPush,
    request: &ReachDiagnosisRequest,
    link: ConnectionPhase,
) -> ReachDiagnosisOutcome {
    reach_diagnosis(&ReachDiagnosisInput {
        reach,
        push,
        request,
        link,
        now_ms: NOW,
    })
}

fn diagnose(reach: ReachInput, request: &ReachDiagnosisRequest) -> ReachDiagnosisOutcome {
    diagnose_at(
        reach,
        &ReachPush::default(),
        request,
        ConnectionPhase::Online,
    )
}

/// `(id, status, value, action)` of every row, in order.
fn rows(outcome: &ReachDiagnosisOutcome) -> Vec<(&str, &str, Option<&str>, Option<&str>)> {
    outcome
        .checks
        .iter()
        .map(|check| {
            (
                check.id.as_str(),
                check.status.as_str(),
                check.value.as_deref(),
                check.action.as_deref(),
            )
        })
        .collect()
}

fn row<'a>(
    outcome: &'a ReachDiagnosisOutcome,
    id: &str,
) -> Option<(&'a str, Option<&'a str>, Option<&'a str>)> {
    outcome
        .checks
        .iter()
        .find(|check| check.id == id)
        .map(|check| {
            (
                check.status.as_str(),
                check.value.as_deref(),
                check.action.as_deref(),
            )
        })
}

fn ids(outcome: &ReachDiagnosisOutcome) -> Vec<&str> {
    outcome
        .checks
        .iter()
        .map(|check| check.id.as_str())
        .collect()
}

/// 已拒绝：通知行 fail，排第一；推送行不出（没有权限谈不上推送）。
#[test]
fn notifications_denied_fails_and_hides_push() {
    let reach = ReachInput {
        notifications: false,
        ..android()
    };
    let outcome = diagnose(reach, &ReachDiagnosisRequest::default());
    assert_eq!(
        outcome.checks[0],
        ReachCheck {
            id: "notifications".into(),
            status: "fail".into(),
            value: None,
            action: Some("openNotificationSettings".into()),
        }
    );
    assert_eq!(outcome.status, "fail");
    assert_eq!(row(&outcome, "push"), None);
}

/// 没问过：warn，动作是去申请权限。
#[test]
fn not_determined_asks() {
    let reach = ReachInput {
        notifications: false,
        ..android()
    };
    let request = ReachDiagnosisRequest {
        notification_permission: Some("notDetermined".into()),
        ..Default::default()
    };
    assert_eq!(
        row(&diagnose(reach, &request), "notifications"),
        Some(("warn", None, Some("requestNotificationPermission")))
    );
}

/// 推送就绪的安卓：推送 ok，开关关着也不需要常驻，没豁免也不劝去要豁免，不建议自启动。
#[test]
fn android_push_ready_needs_no_resident_and_no_exemption() {
    let reach = ReachInput {
        push_ready: true,
        resident_switch: false,
        resident_running: false,
        ..android()
    };
    let request = ReachDiagnosisRequest {
        battery_exempt: Some(false),
        background_restricted: Some(false),
        auto_start_settings: Some(true),
        ..Default::default()
    };
    let outcome = diagnose_at(reach, &fcm(Some(true)), &request, ConnectionPhase::Online);
    assert_eq!(
        rows(&outcome),
        vec![
            ("notifications", "ok", None, None),
            ("push", "ok", Some("ready"), None),
            ("residentLink", "ok", Some("notNeeded"), None),
            ("batteryOptimization", "ok", Some("optimized"), None),
            ("link", "ok", Some("online"), None),
        ]
    );
    assert_eq!(outcome.status, "ok");
    assert_eq!(outcome.plan.level, ReachLevel::Push);
}

/// 没有推送、开关关着：常驻行 warn 并给打开的动作，加一条自启动建议；推送行说没有令牌。
#[test]
fn android_without_push_offers_the_resident_link_and_auto_start() {
    let reach = ReachInput {
        resident_switch: false,
        resident_running: false,
        ..android()
    };
    let push = ReachPush {
        waiting_for_token: true,
        bindings: Vec::new(),
    };
    let request = ReachDiagnosisRequest {
        auto_start_settings: Some(true),
        ..Default::default()
    };
    let outcome = diagnose_at(reach, &push, &request, ConnectionPhase::Online);
    assert_eq!(
        rows(&outcome),
        vec![
            ("push", "warn", Some("unavailable"), None),
            (
                "residentLink",
                "warn",
                Some("off"),
                Some("enableResidentLink")
            ),
            ("autoStart", "advice", None, Some("openAutoStartSettings")),
            ("notifications", "ok", None, None),
            ("link", "ok", Some("online"), None),
        ]
    );
    assert_eq!(outcome.plan.level, ReachLevel::Periodic);
}

/// 计划要常驻、服务却没起来：fail，排第一，去电池设置。
#[test]
fn a_refused_service_fails_first() {
    let reach = ReachInput {
        resident_running: false,
        ..android()
    };
    let outcome = diagnose(reach, &ReachDiagnosisRequest::default());
    assert_eq!(
        rows(&outcome)[0],
        (
            "residentLink",
            "fail",
            Some("notRunning"),
            Some("openBatterySettings")
        )
    );
    assert_eq!(outcome.status, "fail");
}

/// 后台受限压过豁免与否：fail。
#[test]
fn background_restricted_fails() {
    let request = ReachDiagnosisRequest {
        battery_exempt: Some(true),
        background_restricted: Some(true),
        ..Default::default()
    };
    assert_eq!(
        row(&diagnose(android(), &request), "batteryOptimization"),
        Some(("fail", Some("restricted"), Some("openBatterySettings")))
    );
}

/// 要常驻而没豁免：warn，去要豁免；豁免了就 ok。
#[test]
fn resident_without_exemption_asks_for_it() {
    let mut request = ReachDiagnosisRequest {
        battery_exempt: Some(false),
        ..Default::default()
    };
    assert_eq!(
        row(&diagnose(android(), &request), "batteryOptimization"),
        Some(("warn", Some("optimized"), Some("requestBatteryExemption")))
    );
    request.battery_exempt = Some(true);
    assert_eq!(
        row(&diagnose(android(), &request), "batteryOptimization"),
        Some(("ok", Some("exempt"), None))
    );
}

/// 策略不允许常驻：warn，不给动作（用户改不了）。
#[test]
fn policy_forbids_without_action() {
    let reach = ReachInput {
        allow_resident_link: false,
        resident_running: false,
        ..android()
    };
    assert_eq!(
        row(
            &diagnose(reach, &ReachDiagnosisRequest::default()),
            "residentLink"
        ),
        Some(("warn", Some("forbidden"), None))
    );
}

/// 推送可用时省电停掉常驻是预期：ok。
#[test]
fn power_saver_pause_is_ok() {
    let reach = ReachInput {
        push_ready: true,
        power_saver: true,
        resident_running: false,
        ..android()
    };
    let outcome = diagnose_at(
        reach,
        &fcm(None),
        &ReachDiagnosisRequest::default(),
        ConnectionPhase::Online,
    );
    assert_eq!(
        row(&outcome, "residentLink"),
        Some(("ok", Some("pausedForPowerSaver"), None))
    );
    assert_eq!(outcome.status, "ok");
}

/// iOS 推送不可投递：fail（只能靠推送）；安卓才有的几行一律不出，带了也不出。
#[test]
fn ios_without_deliverable_push_fails_and_has_no_android_rows() {
    let request = ReachDiagnosisRequest {
        battery_exempt: Some(false),
        background_restricted: Some(false),
        auto_start_settings: Some(true),
        ..Default::default()
    };
    let push = ReachPush {
        waiting_for_token: false,
        bindings: vec![("apns".into(), Some(false))],
    };
    let outcome = diagnose_at(ios(), &push, &request, ConnectionPhase::Online);
    assert_eq!(
        rows(&outcome),
        vec![
            ("push", "fail", Some("notEnabled"), None),
            ("notifications", "ok", None, None),
            ("link", "ok", Some("online"), None),
        ]
    );
}

/// 桌面：没带权限只有链路行；带了就多一行通知；`unsupported` 不出；推送与安卓几行都不出。
#[test]
fn desktop_shows_only_given_permission_and_link() {
    let mut request = ReachDiagnosisRequest {
        battery_exempt: Some(false),
        auto_start_settings: Some(true),
        ..Default::default()
    };
    assert_eq!(ids(&diagnose(desktop(), &request)), vec!["link"]);
    request.notification_permission = Some("granted".into());
    assert_eq!(
        ids(&diagnose(desktop(), &request)),
        vec!["notifications", "link"]
    );
    request.notification_permission = Some("denied".into());
    assert_eq!(
        row(&diagnose(desktop(), &request), "notifications"),
        Some(("fail", None, Some("openNotificationSettings")))
    );
    request.notification_permission = Some("unsupported".into());
    assert_eq!(ids(&diagnose(desktop(), &request)), vec!["link"]);
    assert_eq!(diagnose(desktop(), &request).mode, "selfHosted");
}

/// 手机上允不允许只认引擎：引擎说允许，请求说拒绝也是 ok；引擎说不允许，请求说允许也算拒绝。
#[test]
fn mobile_uses_the_requested_permission_only_to_tell_not_asked_from_denied() {
    let denied = ReachDiagnosisRequest {
        notification_permission: Some("denied".into()),
        ..Default::default()
    };
    assert_eq!(
        row(&diagnose(android(), &denied), "notifications"),
        Some(("ok", None, None))
    );
    let off = ReachInput {
        notifications: false,
        ..android()
    };
    let granted = ReachDiagnosisRequest {
        notification_permission: Some("granted".into()),
        ..Default::default()
    };
    assert_eq!(
        row(&diagnose(off, &granted), "notifications"),
        Some(("fail", None, Some("openNotificationSettings")))
    );
}

/// 待机桶：restricted 一律 fail；rare 只在档位是周期补拉时 warn；其余 ok。
#[test]
fn restricted_bucket_fails_rare_warns_only_when_periodic() {
    let bucket = |reach: ReachInput, value: &str| {
        let request = ReachDiagnosisRequest {
            standby_bucket: Some(value.into()),
            ..Default::default()
        };
        diagnose(reach, &request)
    };
    assert_eq!(
        row(&bucket(android(), "restricted"), "standbyBucket"),
        Some(("fail", Some("restricted"), Some("openBatterySettings")))
    );
    // 服务在跑：档位是 link。
    assert_eq!(
        row(&bucket(android(), "rare"), "standbyBucket"),
        Some(("ok", Some("rare"), None))
    );
    let periodic = ReachInput {
        resident_running: false,
        ..android()
    };
    assert_eq!(
        row(&bucket(periodic, "rare"), "standbyBucket"),
        Some(("warn", Some("rare"), None))
    );
    assert_eq!(
        row(&bucket(periodic, "workingSet"), "standbyBucket"),
        Some(("ok", Some("workingSet"), None))
    );
}

/// 一天以内的用户停止 warn（有自启动页时给动作），低内存 advice；超过一天、other 都不出。
#[test]
fn a_user_stop_within_a_day_warns_older_is_hidden() {
    let exit = |reason: &str, hours_ago: u64, auto_start: bool| {
        let request = ReachDiagnosisRequest {
            last_exit: Some(reason.into()),
            last_exit_at_ms: Some(NOW - hours_ago * HOUR),
            auto_start_settings: Some(auto_start),
            ..Default::default()
        };
        diagnose(android(), &request)
    };
    assert_eq!(
        row(&exit("userRequested", 2, true), "lastExit"),
        Some(("warn", Some("userRequested"), Some("openAutoStartSettings")))
    );
    assert_eq!(
        row(&exit("userRequested", 24, false), "lastExit"),
        Some(("warn", Some("userRequested"), None))
    );
    assert_eq!(row(&exit("userRequested", 25, true), "lastExit"), None);
    assert_eq!(
        row(&exit("lowMemory", 1, false), "lastExit"),
        Some(("advice", Some("lowMemory"), None))
    );
    assert_eq!(row(&exit("other", 1, false), "lastExit"), None);
    let without_time = ReachDiagnosisRequest {
        last_exit: Some("userRequested".into()),
        ..Default::default()
    };
    assert_eq!(row(&diagnose(android(), &without_time), "lastExit"), None);
}

/// 链路：重连中 warn、要处理 fail，都去网络诊断；同步中算 ok；没有会话（idle）不出链路和推送两行。
#[test]
fn link_recovering_warns_idle_is_hidden() {
    let link = |phase: ConnectionPhase| {
        diagnose_at(
            android(),
            &fcm(None),
            &ReachDiagnosisRequest::default(),
            phase,
        )
    };
    let reconnecting = link(ConnectionPhase::Reconnecting);
    assert_eq!(
        row(&reconnecting, "link"),
        Some((
            "warn",
            Some("reconnecting"),
            Some("openConnectionDiagnostics")
        ))
    );
    assert!(row(&reconnecting, "push").is_some());
    assert_eq!(
        row(&link(ConnectionPhase::WaitingForNetwork), "link"),
        Some((
            "warn",
            Some("waitingForNetwork"),
            Some("openConnectionDiagnostics")
        ))
    );
    assert_eq!(
        row(&link(ConnectionPhase::ActionRequired), "link"),
        Some((
            "fail",
            Some("actionRequired"),
            Some("openConnectionDiagnostics")
        ))
    );
    assert_eq!(
        row(&link(ConnectionPhase::Syncing), "link"),
        Some(("ok", Some("syncing"), None))
    );
    let idle = link(ConnectionPhase::Idle);
    assert_eq!((row(&idle, "link"), row(&idle, "push")), (None, None));
}

/// 排序：fail、warn、advice、ok，同一级按固定顺序（通知、推送、常驻、电池、待机桶、退出、自启动、链路）。
#[test]
fn ordering_is_fail_warn_advice_ok_then_fixed() {
    let reach = ReachInput {
        resident_switch: false,
        resident_running: false,
        ..android()
    };
    let request = ReachDiagnosisRequest {
        battery_exempt: Some(false),
        background_restricted: Some(true),
        auto_start_settings: Some(true),
        standby_bucket: Some("restricted".into()),
        last_exit: Some("lowMemory".into()),
        last_exit_at_ms: Some(NOW - HOUR),
        ..Default::default()
    };
    let outcome = diagnose_at(
        reach,
        &ReachPush::default(),
        &request,
        ConnectionPhase::Reconnecting,
    );
    assert_eq!(
        rows(&outcome)
            .iter()
            .map(|(id, status, _, _)| (*id, *status))
            .collect::<Vec<_>>(),
        vec![
            ("batteryOptimization", "fail"),
            ("standbyBucket", "fail"),
            ("push", "warn"),
            ("residentLink", "warn"),
            ("link", "warn"),
            ("lastExit", "advice"),
            ("autoStart", "advice"),
            ("notifications", "ok"),
        ]
    );
    assert_eq!(outcome.status, "fail");
    let empty = diagnose_at(
        desktop(),
        &ReachPush::default(),
        &ReachDiagnosisRequest::default(),
        ConnectionPhase::Idle,
    );
    assert!(empty.checks.is_empty());
    assert_eq!(empty.status, "ok");
}

/// 模式：常驻加推送是 hybrid，只有推送是 native，个推/极光就绪是 external，只常驻是 selfHosted，
/// 都没有是 none。
#[test]
fn mode_hybrid_native_external_self_hosted() {
    let mode = |reach: ReachInput, push: &ReachPush| {
        diagnose_at(
            reach,
            push,
            &ReachDiagnosisRequest::default(),
            ConnectionPhase::Online,
        )
        .mode
    };
    let pushed = ReachInput {
        push_ready: true,
        ..android()
    };
    assert_eq!(mode(pushed, &fcm(Some(true))), "hybrid");
    let push_only = ReachInput {
        resident_switch: false,
        ..pushed
    };
    assert_eq!(mode(push_only, &fcm(Some(true))), "native");
    let getui = ReachPush {
        waiting_for_token: false,
        bindings: vec![("fcm".into(), Some(false)), ("getui".into(), None)],
    };
    assert_eq!(mode(pushed, &getui), "external");
    assert_eq!(mode(android(), &ReachPush::default()), "selfHosted");
    let nothing = ReachInput {
        resident_switch: false,
        ..android()
    };
    assert_eq!(mode(nothing, &ReachPush::default()), "none");
}
