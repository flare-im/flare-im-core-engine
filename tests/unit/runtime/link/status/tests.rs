use super::*;

fn facts() -> LinkFacts {
    LinkFacts {
        protocol: Some("quic".into()),
        rtt_ms: Some(42),
        attempt: 2,
        next_retry_at: Some(1_700_000_000_000),
        ..Default::default()
    }
}

/// §3.11 表逐行：内部阶段 → phase 与附加字段。
#[test]
fn internal_phases_project_onto_the_kit_phases() {
    let first = facts();
    let mut switching = facts();
    switching.was_online = true;
    switching.switch_reason = Some(SwitchReason::Drain);

    assert_eq!(
        project(LinkPhase::Idle, &first).phase,
        ConnectionPhase::Idle
    );
    for phase in [
        LinkPhase::Resolving,
        LinkPhase::Connecting,
        LinkPhase::Authenticating,
    ] {
        let status = project(phase, &first);
        assert_eq!(status.phase, ConnectionPhase::Connecting);
        assert_eq!(status.protocol.as_deref(), Some("quic"));

        let status = project(phase, &switching);
        assert_eq!(status.phase, ConnectionPhase::Switching);
        assert_eq!(status.reason.as_deref(), Some("drain"));
    }
    let syncing = project(LinkPhase::Syncing, &first);
    assert_eq!(syncing.phase, ConnectionPhase::Syncing);
    assert_eq!(syncing.next_retry_at, None);

    let online = project(LinkPhase::Ready, &first);
    assert_eq!(online.phase, ConnectionPhase::Online);
    assert_eq!(online.quality, Some(LinkQuality::Good));
    assert_eq!(online.rtt_ms, Some(42));
    assert_eq!(
        project(LinkPhase::Degraded, &first).quality,
        Some(LinkQuality::Poor)
    );

    let backoff = project(LinkPhase::Backoff, &first);
    assert_eq!(backoff.phase, ConnectionPhase::Reconnecting);
    assert_eq!(backoff.next_retry_at, Some(1_700_000_000_000));
    assert_eq!(backoff.attempt, 2);

    assert_eq!(
        project(LinkPhase::Suspended, &first).phase,
        ConnectionPhase::WaitingForNetwork
    );
    assert_eq!(
        project(LinkPhase::Recovering, &first).phase,
        ConnectionPhase::ServiceUnavailable
    );

    let mut kicked = facts();
    kicked.action_reason = Some(ActionRequiredReason::Kicked);
    let terminated = project(LinkPhase::Terminated, &kicked);
    assert_eq!(terminated.phase, ConnectionPhase::ActionRequired);
    assert_eq!(terminated.reason.as_deref(), Some("kicked"));
    // 没有记下原因时按「登录已过期」显示（与 Kit 的缺省一致）。
    assert_eq!(
        project(LinkPhase::Terminated, &first).reason.as_deref(),
        Some("expired")
    );
}

/// 托管对外与在线逐字段相同：在线时进后台不产生新的状态事件，界面快照里也不留横幅。
#[test]
fn parked_projects_exactly_like_ready() {
    let facts = facts();
    let parked = project(LinkPhase::Parked, &facts);
    assert_eq!(parked.phase, ConnectionPhase::Online);
    assert_eq!(parked.quality, Some(LinkQuality::Good));
    assert_eq!(parked.next_retry_at, None, "托管时没有重试定时");
    assert_eq!(parked.attempt, 0);
    assert_eq!(parked, project(LinkPhase::Ready, &facts));
}
