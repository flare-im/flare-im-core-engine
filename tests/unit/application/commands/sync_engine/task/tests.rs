use super::{SyncReason, SyncRunContext, SyncScope, SyncTrigger, SyncVisibility};

#[test]
fn initial_login_sync_is_user_visible_global_startup() {
    let run = SyncRunContext::initial_login();

    assert_eq!(run.trigger, SyncTrigger::InitialLogin);
    assert_eq!(run.scope, SyncScope::Global);
    assert_eq!(run.visibility, SyncVisibility::UserVisible);
    assert_eq!(run.reason, SyncReason::Startup);
    assert!(run.visibility.is_user_visible());
}

#[test]
fn reconnect_sync_is_silent_catch_up() {
    let run = SyncRunContext::reconnect();

    assert_eq!(run.trigger, SyncTrigger::Reconnect);
    // 重连不弹同步 loading：静默 CatchingUp，连接态经连接 FSM 单独可见。
    assert_eq!(run.visibility, SyncVisibility::Silent);
    assert_eq!(run.reason, SyncReason::ReconnectCatchUp);
}

#[test]
fn seq_gap_repair_is_silent_single_conversation_sync() {
    let run = SyncRunContext::silent_gap_repair();

    assert_eq!(run.trigger, SyncTrigger::SeqGapRepair);
    assert_eq!(run.scope, SyncScope::SingleConversation);
    assert_eq!(run.visibility, SyncVisibility::Silent);
    assert_eq!(run.reason, SyncReason::SequenceGap);
}

#[test]
fn startup_classifier_maps_local_data_to_warm_silent_and_empty_to_cold_visible() {
    use super::{StartupClass, SyncReason, SyncScope, SyncVisibility};

    let cold = StartupClass::classify(false);
    let warm = StartupClass::classify(true);
    assert_eq!(cold, StartupClass::Cold);
    assert_eq!(warm, StartupClass::Warm);
    assert!(cold.is_cold());

    // 冷启动：用户可见 gate（首屏可接受略慢）。
    let cold_run = cold.startup_sync_run();
    assert_eq!(cold_run.visibility, SyncVisibility::UserVisible);
    // 热启动：非阻塞校准补齐；本地先出图，但同步状态仍应可观测。
    let warm_run = warm.startup_sync_run();
    assert_eq!(warm_run.visibility, SyncVisibility::NonBlocking);
    assert_eq!(warm_run.trigger, SyncTrigger::WarmStartupCalibration);
    assert_eq!(warm_run.reason, SyncReason::WarmStartupCalibration);
    assert!(!warm_run.visibility.is_user_visible());
    assert!(warm_run.visibility.emits_status_events());

    // 两者都属启动全量域，但热启动在报告里必须可与冷启动区分。
    assert_eq!(cold_run.reason, SyncReason::Startup);
    for run in [cold_run, warm_run] {
        assert_eq!(run.scope, SyncScope::Global);
    }
}

#[test]
fn background_phase_keeps_run_id_but_becomes_silent() {
    let run = SyncRunContext::initial_login();
    let background = run.for_background_phase();

    assert_eq!(background.run_id, run.run_id);
    assert_eq!(background.trigger, SyncTrigger::BackgroundMaintenance);
    assert_eq!(background.visibility, SyncVisibility::Silent);
    assert_eq!(background.reason, SyncReason::BackgroundCatchUp);
}

#[test]
fn warm_start_background_phase_keeps_calibration_status_visible() {
    let run = SyncRunContext::warm_start();
    let background = run.for_background_phase();

    assert_eq!(background.run_id, run.run_id);
    assert_eq!(background.visibility, SyncVisibility::NonBlocking);
    assert_eq!(background.reason, SyncReason::WarmStartupCalibration);
    assert!(background.visibility.emits_status_events());
    assert!(!background.visibility.is_user_visible());
}

#[test]
fn sync_scope_accepts_custom_domain_id() {
    let scope = SyncScope::domain("example.items");
    assert_eq!(scope.as_str(), "example.items");

    let run = SyncRunContext::silent_background(
        SyncScope::domain("biz.orders"),
        SyncReason::BackgroundCatchUp,
    );
    assert_eq!(run.scope.as_str(), "biz.orders");
    assert_eq!(run.visibility, SyncVisibility::Silent);
}

#[test]
fn startup_wait_timing_reports_cold_and_warm_readiness_durations() {
    use crate::application::commands::sync_engine::StartupSyncTiming;
    use crate::events::ReadinessStage;

    let cold_run = SyncRunContext::initial_login();
    let mut cold = StartupSyncTiming::new(cold_run.clone(), 1_000);
    cold.record_readiness(&cold_run, ReadinessStage::LocalReady, 1_020);
    cold.record_readiness(&cold_run, ReadinessStage::ForegroundFresh, 1_260);
    cold.record_readiness(
        &cold_run.for_background_phase(),
        ReadinessStage::Converged,
        1_640,
    );

    let cold_report = cold.report().expect("cold startup report");
    assert_eq!(cold_report.local_ready_wait_ms, Some(20));
    assert_eq!(cold_report.foreground_fresh_wait_ms, Some(260));
    assert_eq!(cold_report.converged_wait_ms, Some(640));
    assert_eq!(cold_report.hot_calibration_wait_ms, None);

    let warm_run = SyncRunContext::warm_start();
    let mut warm = StartupSyncTiming::new(warm_run.clone(), 2_000);
    warm.record_readiness(&warm_run, ReadinessStage::LocalReady, 2_005);
    warm.record_readiness(&warm_run, ReadinessStage::ForegroundFresh, 2_070);
    warm.record_readiness(
        &warm_run.for_background_phase(),
        ReadinessStage::Converged,
        2_180,
    );

    let warm_report = warm.report().expect("warm startup report");
    assert_eq!(warm_report.local_ready_wait_ms, Some(5));
    assert_eq!(warm_report.foreground_fresh_wait_ms, Some(70));
    assert_eq!(warm_report.converged_wait_ms, Some(180));
    assert_eq!(warm_report.hot_calibration_wait_ms, Some(175));
}
