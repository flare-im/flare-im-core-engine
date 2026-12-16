use super::*;

const fn secs(s: u64) -> Duration {
    Duration::from_secs(s)
}

const fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

/// 涨得快、落得慢：一个大样本立即生效，小样本按 1/8 收敛。
#[test]
fn the_smoothed_rtt_rises_at_once_and_falls_slowly() {
    let rtt = LinkRtt::default();
    assert_eq!(rtt.get(), None);
    rtt.observe(ms(100));
    assert_eq!(rtt.get(), Some(ms(100)));
    rtt.observe(secs(6));
    assert_eq!(rtt.get(), Some(secs(6)), "a slower link counts at once");
    rtt.observe(ms(200));
    assert_eq!(rtt.get(), Some(ms(6_000 - 5_800 / 8)));
}

/// 验活窗口 clamp(3 × RTT, 5 s, 15 s)，取整到秒。
#[test]
fn the_probe_window_follows_the_rtt_within_bounds() {
    assert_eq!(probe_window(None), secs(5));
    assert_eq!(probe_window(Some(ms(60))), secs(5));
    assert_eq!(probe_window(Some(ms(2_100))), secs(7));
    assert_eq!(probe_window(Some(secs(6))), secs(15));
}

/// 发送卡住起验 clamp(2 × RTT, 1.5 s, 15 s)。
#[test]
fn a_stalled_send_waits_two_round_trips_before_probing() {
    assert_eq!(send_stall_after(None), ms(1_500));
    assert_eq!(send_stall_after(Some(ms(300))), ms(1_500));
    assert_eq!(send_stall_after(Some(secs(3))), secs(6));
    assert_eq!(send_stall_after(Some(secs(30))), secs(15));
}

/// 握手时限 8 s + 4 × RTT，每失败一轮翻倍，上限 30 s：RTT 6 s 的链路（实验台握手 12 s）
/// 第一轮就能连上，RTT 估计没跟上时第二轮也能。
#[test]
fn the_handshake_timeout_widens_with_the_rtt_and_with_failed_rounds() {
    assert_eq!(connect_timeout(None, 0), secs(8));
    assert_eq!(connect_timeout(Some(ms(50)), 0), ms(8_200));
    assert_eq!(connect_timeout(Some(secs(2)), 0), secs(16));
    assert_eq!(connect_timeout(Some(secs(6)), 0), secs(30));
    assert_eq!(connect_timeout(None, 1), secs(16));
    assert_eq!(connect_timeout(None, 2), secs(30));
    assert_eq!(connect_timeout(None, 40), secs(30));
}
