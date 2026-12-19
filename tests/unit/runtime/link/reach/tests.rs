use std::sync::Arc;
use std::time::Duration;

use super::*;
use crate::infrastructure::protocol::wire::reachability::device_state_report;
use flare_im_core_protocol::common::{DeviceAppState, DeviceAttention};

fn reach(platform: &str) -> DeviceReach {
    DeviceReach::new(ReachProfile::for_platform(platform))
}

/// 只有 iOS 进后台托管；Android 与鸿蒙保留链路但算手机；桌面与 Web 不算。
#[test]
fn platforms_map_onto_their_background_behaviour() {
    assert_eq!(
        ReachProfile::for_platform("ios"),
        ReachProfile {
            background: BackgroundMode::Park,
            mobile: true,
        }
    );
    for phone in ["android", "harmony", "harmonyos"] {
        assert_eq!(
            ReachProfile::for_platform(phone),
            ReachProfile {
                background: BackgroundMode::Standby,
                mobile: true,
            },
            "{phone}"
        );
    }
    for other in ["pc", "web", "h5", "something-else", ""] {
        assert_eq!(
            ReachProfile::for_platform(other),
            ReachProfile {
                background: BackgroundMode::Standby,
                mobile: false,
            },
            "{other}"
        );
    }
}

/// 后台状态：手机没有后台展示方是 DEFERRED，接上了是 STANDBY；桌面与 Web 总是 STANDBY。
/// 前台都是 ACTIVE。
#[test]
fn the_background_state_follows_the_platform_and_the_presenter() {
    for phone in ["ios", "android", "harmonyos"] {
        let reach = reach(phone);
        assert_eq!(reach.link_state(), DeviceLinkState::Active, "{phone}");
        reach.set_foreground(false);
        assert_eq!(reach.link_state(), DeviceLinkState::Deferred, "{phone}");
        reach.set_background_presenter(true);
        assert_eq!(reach.link_state(), DeviceLinkState::Standby, "{phone}");
        assert_eq!(
            reach.background_state(),
            DeviceLinkState::Standby,
            "{phone}"
        );
        reach.set_foreground(true);
        assert_eq!(reach.link_state(), DeviceLinkState::Active, "{phone}");
    }
    for desktop in ["pc", "web"] {
        let reach = reach(desktop);
        reach.set_foreground(false);
        assert_eq!(reach.link_state(), DeviceLinkState::Standby, "{desktop}");
        reach.set_background_presenter(true);
        assert_eq!(reach.link_state(), DeviceLinkState::Standby, "{desktop}");
    }
}

/// 本进程是否负责本地系统通知：前台一律本进程提示；后台的桌面与 Web、接上展示方的手机由本进程
/// 提示；后台没有展示方的手机与托管应答之后不提示（归推送）。补拉提醒只在后台且非推送档位生效。
#[test]
fn local_presentation_follows_who_confirms() {
    for platform in ["ios", "android", "harmonyos", "pc", "web"] {
        let reach = reach(platform);
        assert!(reach.presents_locally(), "{platform}");
        assert!(!reach.catch_up_alerts(), "{platform} foreground");
        reach.set_foreground(false);
        let expected = !reach.profile().mobile;
        assert_eq!(reach.presents_locally(), expected, "{platform}");
        assert_eq!(reach.catch_up_alerts(), expected, "{platform} background");
        reach.set_background_presenter(true);
        assert!(reach.presents_locally(), "{platform} with presenter");
        assert!(reach.catch_up_alerts(), "{platform} background presenter");
        reach.begin_parking();
        reach.on_state_ack(DeviceLinkState::Parking);
        assert!(!reach.presents_locally(), "{platform} parked");
        assert!(!reach.catch_up_alerts(), "{platform} parked");
    }
}

/// 谁确认谁负责提示：只在 ACTIVE 与 STANDBY 确认。前台都确认；后台手机（DEFERRED）不确认，接上
/// 后台展示方（STANDBY）才确认；桌面与 Web 后台照常确认。
#[test]
fn a_backgrounded_phone_confirms_only_with_a_presenter() {
    for phone in ["ios", "android", "harmonyos"] {
        let reach = reach(phone);
        assert!(reach.confirms_deliveries(), "{phone} in the foreground");
        reach.set_foreground(false);
        assert!(!reach.confirms_deliveries(), "{phone} in the background");
        reach.set_background_presenter(true);
        assert!(reach.confirms_deliveries(), "{phone} with a presenter");
        reach.set_background_presenter(false);
        reach.set_foreground(true);
        assert!(
            reach.confirms_deliveries(),
            "{phone} back in the foreground"
        );
    }
    for desktop in ["pc", "web"] {
        let reach = reach(desktop);
        reach.set_foreground(false);
        assert!(reach.confirms_deliveries(), "{desktop} in the background");
    }
}

/// 托管应答之后到的帧不确认，哪怕后台展示方已接上；作废托管后恢复。
#[test]
fn nothing_is_confirmed_after_the_parking_ack() {
    let reach = reach("ios");
    reach.set_foreground(false);
    reach.set_background_presenter(true);
    reach.begin_parking();
    assert!(reach.parking_pending());
    assert!(reach.confirms_deliveries(), "应答之前到的帧照常确认");

    reach.on_state_ack(DeviceLinkState::Parking);
    assert!(!reach.parking_pending());
    assert!(!reach.confirms_deliveries());

    reach.end_parking();
    assert!(reach.confirms_deliveries());
}

/// 没在等的应答不算数：别的状态的应答、托管作废之后才到的 `PARKING` 应答。
#[test]
fn a_stray_ack_does_not_hand_the_link_over() {
    let reach = reach("ios");
    reach.on_state_ack(DeviceLinkState::Parking);
    assert!(reach.confirms_deliveries());

    reach.begin_parking();
    reach.on_state_ack(DeviceLinkState::Active);
    reach.on_state_ack(DeviceLinkState::Standby);
    assert!(reach.parking_pending());

    reach.end_parking();
    reach.on_state_ack(DeviceLinkState::Parking);
    assert!(
        reach.confirms_deliveries(),
        "用户已经回来，迟到的应答不能让前台停止确认"
    );
}

/// 等应答：先到后等、先等后到都能等到；上一次托管留下的许可不会让下一次提前返回。
#[tokio::test]
async fn the_parking_ack_wakes_the_waiter() {
    let reach = Arc::new(reach("ios"));
    reach.begin_parking();
    reach.on_state_ack(DeviceLinkState::Parking);
    tokio::time::timeout(Duration::from_secs(1), reach.parking_acked())
        .await
        .expect("an ack that came first is not missed");

    // 上一次的许可还留着：新一次托管不能凭它返回。
    reach.end_parking();
    reach.begin_parking();
    assert!(
        tokio::time::timeout(Duration::from_millis(50), reach.parking_acked())
            .await
            .is_err(),
        "no ack yet for the second hand-over"
    );
    let waiter = {
        let reach = reach.clone();
        tokio::spawn(async move { reach.parking_acked().await })
    };
    tokio::task::yield_now().await;
    reach.on_state_ack(DeviceLinkState::Parking);
    tokio::time::timeout(Duration::from_secs(1), waiter)
        .await
        .expect("the waiter is woken")
        .unwrap();
}

/// 上报载荷：前台 ACTIVE 带 ATTENTIVE 或 IDLE，后台 STANDBY、DEFERRED 或 PARKING 且不报注意力；
/// 心跳间隔按整秒报，不声明报 0。
#[test]
fn reports_carry_the_state_attention_and_badge() {
    let active = device_state_report(DeviceLinkState::Active, false, 7, None, 1_700_000_000_000);
    assert_eq!(active.state(), DeviceAppState::Active);
    assert_eq!(active.attention(), DeviceAttention::Attentive);
    assert_eq!(active.badge, 7);
    assert_eq!(active.reported_at, 1_700_000_000_000);
    assert_eq!(active.heartbeat_interval_sec, 0, "不声明心跳间隔报 0");

    let idle = device_state_report(
        DeviceLinkState::Active,
        true,
        7,
        Some(Duration::from_secs(30)),
        1,
    );
    assert_eq!(idle.state(), DeviceAppState::Active);
    assert_eq!(idle.attention(), DeviceAttention::Idle);
    assert_eq!(idle.heartbeat_interval_sec, 30);

    let standby = device_state_report(
        DeviceLinkState::Standby,
        true,
        0,
        Some(Duration::from_secs(390)),
        1,
    );
    assert_eq!(standby.state(), DeviceAppState::Standby);
    assert_eq!(standby.attention(), DeviceAttention::Unspecified);
    assert_eq!(standby.heartbeat_interval_sec, 390);

    let deferred = device_state_report(DeviceLinkState::Deferred, false, 5, None, 1);
    assert_eq!(deferred.state(), DeviceAppState::Deferred);
    assert_eq!(deferred.attention(), DeviceAttention::Unspecified);
    assert_eq!(deferred.badge, 5);

    let parking = device_state_report(DeviceLinkState::Parking, false, 3, None, 1);
    assert_eq!(parking.state(), DeviceAppState::Parking);
    assert_eq!(parking.attention(), DeviceAttention::Unspecified);
    assert_eq!(parking.badge, 3);
}

/// X5：前台的桌面与 Web 五分钟没有用户操作算空闲，操作一次就回到在用；结束空闲的那次操作叫醒上报。
/// 手机在前台总是在用，后台不判注意力。
#[tokio::test]
async fn foreground_desktops_go_idle_without_activity_and_phones_never_do() {
    let idle_ms = u64::try_from(IDLE_AFTER.as_millis()).unwrap();
    let desktop = reach("pc");
    desktop.note_activity(1_000);
    assert!(!desktop.idle(1_000 + idle_ms - 1));
    assert_eq!(
        desktop.idle_in(1_000 + idle_ms - 1),
        Some(Duration::from_millis(1))
    );
    assert!(desktop.idle(1_000 + idle_ms));
    assert_eq!(desktop.idle_in(1_000 + idle_ms), Some(Duration::ZERO));

    // 空闲之后的一次操作结束空闲，并叫醒等着的上报。
    let back = 1_000 + idle_ms + 5;
    desktop.note_activity(back);
    assert!(!desktop.idle(back));
    tokio::time::timeout(Duration::from_secs(1), desktop.activity())
        .await
        .expect("ending an idle stretch wakes the reporter");
    // 在用时的操作不叫醒。
    desktop.note_activity(back + 10);
    assert!(
        tokio::time::timeout(Duration::from_millis(20), desktop.activity())
            .await
            .is_err()
    );

    desktop.set_foreground(false);
    assert_eq!(desktop.idle_in(back + 10 * idle_ms), None, "后台不判空闲");

    let phone = reach("android");
    phone.note_activity(0);
    assert_eq!(phone.idle_in(10 * idle_ms), None, "手机前台就是在用");
    assert!(!phone.idle(10 * idle_ms));
}

/// X5：服务端说的「别的设备在用」只在这台自己没在用时生效：后台、前台空闲的桌面让给别的设备，
/// 前台在用的（手机在前台总是在用）不让，用户就在这台上。
#[test]
fn another_attentive_device_counts_only_while_this_one_is_not_in_use() {
    let now = crate::runtime::executor::now_millis();
    let desktop = reach("pc");
    desktop.note_activity(now);
    desktop.note_other_device_attentive(true);
    assert!(!desktop.other_device_attentive(), "前台在用");
    desktop.note_activity(0);
    assert!(desktop.other_device_attentive(), "前台空闲");
    desktop.set_foreground(false);
    assert!(desktop.other_device_attentive(), "后台");
    desktop.note_other_device_attentive(false);
    assert!(!desktop.other_device_attentive());

    let phone = reach("android");
    phone.note_other_device_attentive(true);
    assert!(!phone.other_device_attentive(), "手机前台就是在用");
    phone.set_foreground(false);
    assert!(phone.other_device_attentive());
}

/// 平台没带的事实保持上次的值；新会话接过客户端那份，计划跟着它走。
#[test]
fn reach_facts_keep_what_was_not_reported_and_follow_the_session() {
    let facts = Arc::new(DeviceReachFacts::default());
    facts.set_push(true, false);
    facts.report(ReachFacts {
        resident_switch: Some(true),
        resident_running: Some(true),
        power_saver: None,
    });
    facts.report(ReachFacts {
        power_saver: Some(true),
        ..ReachFacts::default()
    });
    let android = reach("android");
    assert_eq!(
        android.plan().level,
        ReachLevel::Foreground,
        "before adopting"
    );
    android.adopt_facts(facts.clone());
    assert_eq!(android.plan().level, ReachLevel::Link);
    facts.set_allow_resident_link(false);
    assert_eq!(android.plan().level, ReachLevel::Periodic);
}

/// 补拉提醒只在后台出系统通知、且提醒不归推送时有。
#[test]
fn catch_up_alerts_only_in_the_background_without_push() {
    let facts = Arc::new(DeviceReachFacts::default());
    let android = reach("android");
    android.adopt_facts(facts.clone());
    android.set_background_presenter(true);
    assert!(!android.catch_up_alerts(), "foreground");
    android.set_foreground(false);
    assert!(android.catch_up_alerts());
    facts.set_push(true, true);
    assert!(!android.catch_up_alerts(), "push alerts");

    let desktop = reach("pc");
    desktop.set_foreground(false);
    assert!(desktop.catch_up_alerts());
}

/// Bug 1-B: iOS 在宿主接上后台展示方（短后台保活窗口）期间不立即托管，卸下后才触发托管。
#[test]
fn ios_parks_now_follows_background_presenter_window() {
    let ios = reach("ios");
    assert!(ios.parks_now(), "no presenter attached -> park immediately");
    ios.set_background_presenter(true);
    assert!(ios.has_background_presenter());
    assert!(
        !ios.parks_now(),
        "short background window keeps link alive while presenter is attached"
    );
    ios.set_foreground(false);
    assert_eq!(ios.link_state(), DeviceLinkState::Standby);
    assert!(ios.presents_locally());
    assert!(ios.confirms_deliveries());

    ios.set_background_presenter(false);
    assert!(ios.parks_now(), "detaching presenter triggers graceful park");
    assert!(!ios.presents_locally());
    assert!(!ios.confirms_deliveries());

    for non_park in ["android", "pc", "web"] {
        let r = reach(non_park);
        assert!(!r.parks_now(), "{non_park} never parks");
    }
}
