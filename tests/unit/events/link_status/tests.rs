use super::*;

/// 载荷字段名与 Kit 契约一致，且没有值的字段以 null 出现（宿主整体替换，不做合并）。
#[test]
fn status_serializes_every_field_in_camel_case() {
    let value = serde_json::to_value(ConnectionStatus {
        phase: ConnectionPhase::Reconnecting,
        attempt: 2,
        next_retry_at: Some(1_700_000_000_000),
        ..ConnectionStatus::idle(true)
    })
    .unwrap();
    assert_eq!(
        value,
        serde_json::json!({
            "phase": "reconnecting",
            "quality": null,
            "protocol": null,
            "rttMs": null,
            "attempt": 2,
            "nextRetryAt": 1_700_000_000_000_i64,
            "reason": null,
            "developmentMode": true,
        })
    );
    assert_eq!(
        serde_json::to_value(ConnectionPhase::WaitingForNetwork).unwrap(),
        "waitingForNetwork"
    );
}

#[test]
fn sdk_state_follows_the_phase() {
    let status = |phase| ConnectionStatus {
        phase,
        ..ConnectionStatus::idle(false)
    };
    assert_eq!(status(ConnectionPhase::Online).sdk_state(), SdkState::Ready);
    assert_eq!(
        status(ConnectionPhase::Syncing).sdk_state(),
        SdkState::Connected
    );
    assert_eq!(
        status(ConnectionPhase::Switching).sdk_state(),
        SdkState::Reconnecting
    );
    assert_eq!(
        status(ConnectionPhase::ActionRequired).sdk_state(),
        SdkState::Disconnected
    );
}
