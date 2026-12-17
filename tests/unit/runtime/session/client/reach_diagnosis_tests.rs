//! 触达诊断（`diagnostics.reach`）经 [`IMClient`] 公开入口的行为：登录前能调、报告脱敏且有上限、
//! 远程推送进来记下时刻。判定本身见 `tests/unit/domain/link/policy/diagnosis.rs`。本机测试平台是 `pc`
//! （桌面档案），手机的各行只有领域单测。

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use crate::IMClient;
use crate::domain::link::model::ReachDiagnosisRequest;
use crate::domain::notification::model::push::HandleRemoteMessageRequest;
use crate::runtime::assembler::account_config::SdkConfigOverlay;
use crate::runtime::notification::push::lifecycle::tests::{Fixture, token};

/// 登录前：没有会话，推送与链路两行不出；桌面只出请求带来的通知行。统计都是空的。
#[tokio::test]
async fn diagnosis_before_login_has_no_push_or_link_rows() {
    let client = IMClient::new();
    let diagnosis = client
        .diagnose_reach(ReachDiagnosisRequest {
            notification_permission: Some("granted".into()),
            ..Default::default()
        })
        .await;
    let ids: Vec<&str> = diagnosis.checks.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, vec!["notifications"]);
    assert_eq!(diagnosis.status, "ok");
    assert_eq!(
        (
            diagnosis.last_alert_at_ms,
            diagnosis.last_remote_push_at_ms,
            diagnosis.catch_up_alerts
        ),
        (None, None, 0)
    );
}

/// 线上严格解析：未知字段、取值集以外的值都解不出来（绑定层按 `InvalidParameter` 报）。
#[test]
fn the_wire_refuses_unknown_fields_and_values() {
    for refused in [
        serde_json::json!({"batteryExempt": true, "userId": "u1"}),
        serde_json::json!({"notificationPermission": "provisional"}),
        serde_json::json!({"standbyBucket": "exempted"}),
        serde_json::json!({"lastExit": "crash"}),
        serde_json::json!({"lastExitAtMs": -1}),
    ] {
        assert!(
            crate::json::from_value::<ReachDiagnosisRequest>(refused.clone()).is_err(),
            "{refused}"
        );
    }
    assert_eq!(
        crate::json::from_value::<ReachDiagnosisRequest>(serde_json::json!({})).unwrap(),
        ReachDiagnosisRequest::default()
    );
}

/// 报告是合法 JSON、`schema` 对、不超过 4 KiB，只带白名单字段：夹具里的用户、应用、设备 id，
/// 推送令牌，接入地址一个都找不到；推送绑定只出渠道和可投递。
#[tokio::test]
async fn the_report_is_bounded_and_carries_no_identifier_or_secret() {
    let f = Fixture::new().await;
    let client = IMClient::new();
    client.runtime.device.inner.write().await.sdk_config = Some(SdkConfigOverlay {
        app_id: Some("app-zeta-7".into()),
        device_id: Some("device-omega-9".into()),
        ..Default::default()
    });
    let push = &client.runtime.device.push_lifecycle;
    f.attach(push, "alice-private", Arc::new(AtomicU64::new(1)))
        .await
        .unwrap();
    push.permission(true);
    push.update(token("OS_PRIVATE_TOKEN")).unwrap();
    assert_eq!(push.reconcile().await.state, "registered");

    let now = crate::runtime::executor::now_millis();
    let diagnosis = client
        .diagnose_reach(ReachDiagnosisRequest {
            notification_permission: Some("granted".into()),
            battery_exempt: Some(true),
            standby_bucket: Some("active".into()),
            last_exit: Some("lowMemory".into()),
            last_exit_at_ms: Some(now - 1_000),
            ..Default::default()
        })
        .await;

    assert!(diagnosis.report.len() <= 4096, "{}", diagnosis.report.len());
    let report: serde_json::Value = serde_json::from_str(&diagnosis.report).unwrap();
    assert_eq!(report["schema"], "flare.reach-diagnosis/v1");
    assert_eq!(report["status"], diagnosis.status.as_str());
    assert_eq!(
        report["checks"],
        serde_json::to_value(&diagnosis.checks).unwrap()
    );
    assert_eq!(report["push"]["state"], "registered");
    assert_eq!(
        report["push"]["bindings"],
        serde_json::json!([{"provider": "fcm", "deliverable": null}])
    );
    assert_eq!(report["platformFacts"]["standbyBucket"], "active");
    assert_eq!(report["facts"]["notifications"], true);
    assert!(report["generatedAtMs"].as_u64().unwrap() >= now);
    for hidden in [
        "alice-private",
        "OS_PRIVATE_TOKEN",
        "app-zeta-7",
        "device-omega-9",
        f.base.as_str(),
        "127.0.0.1",
    ] {
        assert!(!diagnosis.report.contains(hidden), "{hidden} leaked");
    }
    // 只有这些顶层键。
    let mut keys: Vec<&str> = report
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        vec![
            "checks",
            "engineVersion",
            "facts",
            "generatedAtMs",
            "level",
            "mode",
            "plan",
            "platform",
            "platformFacts",
            "push",
            "schema",
            "stats",
            "status"
        ]
    );
}

/// 远程推送一进来就记下时刻（没登录被忽略也算）；不碰另外两项。
#[tokio::test]
async fn a_remote_push_is_counted_when_it_arrives() {
    let client = IMClient::new();
    let _ = client
        .handle_remote_message(HandleRemoteMessageRequest {
            provider: "fcm".into(),
            payload: BTreeMap::new(),
            budget_ms: None,
        })
        .await;
    let diagnosis = client
        .diagnose_reach(ReachDiagnosisRequest::default())
        .await;
    assert!(diagnosis.last_remote_push_at_ms.is_some());
    assert_eq!(
        (diagnosis.last_alert_at_ms, diagnosis.catch_up_alerts),
        (None, 0)
    );
    let report: serde_json::Value = serde_json::from_str(&diagnosis.report).unwrap();
    assert_eq!(
        report["stats"]["lastRemotePushAtMs"].as_u64(),
        diagnosis.last_remote_push_at_ms
    );
}
