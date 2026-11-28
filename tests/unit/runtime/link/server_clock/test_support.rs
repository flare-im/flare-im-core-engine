use super::ServerClock;

/// 设备时钟比服务端快 `ahead_ms`（负数为慢）时的时钟：按此刻收到一个服务端时间戳。
pub(crate) fn clock_with_device_ahead_by(ahead_ms: i64) -> ServerClock {
    let clock = ServerClock::new();
    let local = crate::runtime::executor::now_millis() as i64;
    clock.observe_server_ms((local - ahead_ms) as u64);
    clock
}
