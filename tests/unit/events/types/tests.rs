use super::{ReadinessStage, SyncNotify};
use crate::application::commands::SyncRunContext;

#[test]
fn readiness_is_always_user_visible_even_for_silent_run() {
    // 热启(warm_start) / 重连的 run 为 Silent，但三层就绪信号必须仍可见，
    // 否则会被 event_bus publish 的 silent-sync 丢弃规则吞掉，UI 收不到"可出图/已收敛"信号。
    for stage in [
        ReadinessStage::LocalReady,
        ReadinessStage::ForegroundFresh,
        ReadinessStage::Converged,
        ReadinessStage::Degraded,
    ] {
        let ev = SyncNotify::Readiness {
            run: SyncRunContext::warm_start(),
            stage,
        };
        assert!(
            ev.is_user_visible(),
            "readiness {stage:?} must stay visible for silent run"
        );
    }
}
