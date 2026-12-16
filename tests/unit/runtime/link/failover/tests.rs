use super::*;
use crate::runtime::link::status::RetryReason;
use flare_im_transport::client::link::ServerClose;

fn rejection(code: ErrorCode, reason: &str) -> ServerRejection {
    ServerRejection {
        code,
        reason: reason.into(),
        retry_after_ms: None,
        min_build: None,
        release_hint: None,
    }
}

fn policy() -> BackoffPolicy {
    BackoffPolicy {
        base_ms: 1_000,
        cap_foreground_ms: 30_000,
        cap_background_ms: 300_000,
    }
}

/// 去相关抖动：首次落在 [base, 3·base]，之后不超过上一次的 3 倍，且永不超过上限。
#[test]
fn decorrelated_jitter_stays_within_bounds() {
    let mut backoff = Backoff::default();
    assert_eq!(backoff.next(1_000, 60_000, 0.0), 1_000);
    let mut backoff = Backoff::default();
    assert_eq!(backoff.next(1_000, 60_000, 1.0), 3_000);
    assert_eq!(backoff.next(1_000, 60_000, 1.0), 9_000);
    for _ in 0..10 {
        backoff.next(1_000, 60_000, 1.0);
    }
    assert_eq!(backoff.next(1_000, 60_000, 1.0), 60_000, "上限封顶");
    backoff.reset();
    assert_eq!(backoff.next(1_000, 60_000, 0.5), 2_000);
}

#[test]
fn retries_respect_server_windows_and_recovering() {
    let now = 1_000_000;
    let mut backoff = Backoff::default();
    // 服务端窗口比退避长：取窗口。
    let plan = plan_retry(
        &mut backoff,
        &policy(),
        RetryContext {
            foreground: true,
            server_fault: true,
            server_window_ms: Some((10_000, 20_000)),
            now_ms: now,
        },
        0.0,
        0.5,
    );
    assert_eq!(plan.at_ms, now + 15_000);
    assert_eq!(plan.phase, LinkPhase::Recovering);

    // 服务端要等得比前台上限还久：照它（不超过后台上限）。
    let mut backoff = Backoff::default();
    let plan = plan_retry(
        &mut backoff,
        &policy(),
        RetryContext {
            foreground: true,
            server_fault: true,
            server_window_ms: Some((90_000, 90_000)),
            now_ms: now,
        },
        0.0,
        0.0,
    );
    assert_eq!(plan.at_ms - now, 90_000);
    let plan = plan_retry(
        &mut backoff,
        &policy(),
        RetryContext {
            foreground: true,
            server_fault: true,
            server_window_ms: Some((900_000, 900_000)),
            now_ms: now,
        },
        0.0,
        0.0,
    );
    assert_eq!(plan.at_ms - now, 300_000);

    // 传输失败再多轮也只是 Backoff。前台上限 30 s（有人在等），后台 5 分钟。
    for (foreground, cap) in [(true, 30_000), (false, 300_000)] {
        let mut backoff = Backoff { prev_ms: 200_000 };
        let plan = plan_retry(
            &mut backoff,
            &policy(),
            RetryContext {
                foreground,
                server_fault: false,
                server_window_ms: None,
                now_ms: now,
            },
            0.99,
            0.0,
        );
        assert_eq!(plan.phase, LinkPhase::Backoff);
        assert_eq!(plan.at_ms - now, cap, "foreground={foreground}");
    }
}

/// 只有服务端明确的拒绝算服务端故障；排空关闭（不记在接入点头上）照常换入口重试。
#[test]
fn only_explicit_refusals_classify_as_server_faults() {
    assert_eq!(
        classify_rejection(&rejection(
            ErrorCode::ServiceUnavailable,
            "SERVICE_UNAVAILABLE"
        )),
        RejectionKind::Unavailable
    );
    assert!(matches!(
        classify_rejection(&rejection(ErrorCode::Overloaded, "OVERLOADED")),
        RejectionKind::Overloaded { .. }
    ));
    assert!(RetryReason::Overloaded.is_server_fault());
    assert!(RetryReason::Unavailable.is_server_fault());
    assert!(!RetryReason::TransportUnavailable.is_server_fault());
}

/// 引擎实际用的退避：前台两轮之间最多 30 秒。
#[test]
fn the_connection_backoff_caps_the_foreground_at_thirty_seconds() {
    assert_eq!(CONNECTION_BACKOFF.cap_foreground_ms, 30_000);
    assert_eq!(CONNECTION_BACKOFF.cap_background_ms, 300_000);
}

/// 手机在后台最多自己连三轮；前台不限，没有推送可接手的平台（桌面、Web）后台也不限。
#[test]
fn a_backgrounded_phone_gets_three_unattended_rounds() {
    for rounds in 0..BACKGROUND_RECONNECT_ROUNDS {
        assert!(
            unattended_round_allowed(false, true, rounds),
            "round {rounds}"
        );
    }
    assert!(!unattended_round_allowed(
        false,
        true,
        BACKGROUND_RECONNECT_ROUNDS
    ));
    assert!(!unattended_round_allowed(false, true, u32::MAX));
    assert!(unattended_round_allowed(true, true, u32::MAX));
    assert!(unattended_round_allowed(false, false, u32::MAX));
}
