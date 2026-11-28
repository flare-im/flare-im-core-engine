use super::{ReadinessStage, StartupSyncTiming, SyncRunContext};

#[test]
fn startup_wait_timing_reports_cold_and_warm_readiness_durations() {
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
