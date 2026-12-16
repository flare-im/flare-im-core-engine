//! 弱网下的链路：在本机实验台（`link_lab`）上注入断线、高时延、丢包、闪断与空闲，
//! 记录对外连接阶段的序列、每个阶段停留多久、断开次数、退避与发件箱的表现。
//!
//! 不带 `baseline_` 前缀的用例是验收标准；`baseline_` 用例只打印数字、断言场景确实发生。
//! 几十秒内跑完的验收用例默认跑；按分钟计的、以及要等后续批次才转绿的默认忽略，`ignore` 写明原因：
//!
//! ```bash
//! cargo test -p flare-im-core-engine --features quic --test link_weak_network -- --include-ignored --nocapture --test-threads=16
//! ```

#![cfg(not(target_arch = "wasm32"))]

mod link_lab;

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use flare_im_core_engine::prelude::*;

use link_lab::*;

/// 亚秒断线取样次数（p95 取第 10 个里最慢的那个）。
const SAMPLES: usize = 10;
/// 立即重连之后这么久内又断算闪断（引擎 `IMMEDIATE_ROUND_MIN_INTERVAL_MS`），再留 500 ms 余量。
const FLAP_WINDOW: Duration = Duration::from_millis(10_500);
const SOAK: Duration = Duration::from_secs(300);
const SEND_EVERY: Duration = Duration::from_secs(10);

async fn one_access_point(case: &str) -> (AccessPoint, Arc<Mutex<Ledger>>, std::path::PathBuf) {
    let ledger = Arc::new(Mutex::new(Ledger::default()));
    let ap = AccessPoint::start("development", ledger.clone(), ServerOptions::default()).await;
    (ap, ledger, data_root("link-weak-network", case))
}

fn unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

/// 计时起点。同时记下设备时钟，用来把 `nextRetryAt`（设备时钟毫秒）换成「还要等多久」。
struct Mark {
    at: Instant,
    unix: i64,
}

impl Mark {
    fn now() -> Self {
        Self {
            at: Instant::now(),
            unix: unix_ms(),
        }
    }

    fn ms(&self) -> i64 {
        self.at.elapsed().as_millis() as i64
    }
}

/// 起点之后的每个对外状态：（相对毫秒，状态）。
fn timeline(observed: &Observed, mark: &Mark) -> Vec<(i64, ConnectionStatus)> {
    observed
        .statuses
        .lock()
        .unwrap()
        .iter()
        .filter(|(at, _)| *at >= mark.at)
        .map(|(at, status)| {
            (
                at.duration_since(mark.at).as_millis() as i64,
                status.clone(),
            )
        })
        .collect()
}

fn retry_in(status: &ConnectionStatus, mark: &Mark, ms: i64) -> Option<i64> {
    status.next_retry_at.map(|at| at - (mark.unix + ms))
}

/// 打印阶段序列：只在阶段、轮次、下一轮时刻、原因或质量变化时打一行，`stay` 是这一行保持了多久。
fn print_timeline(name: &str, observed: &Observed, mark: &Mark) {
    let rows = timeline(observed, mark);
    let key = |status: &ConnectionStatus| {
        (
            status.phase,
            status.attempt,
            status.next_retry_at,
            status.reason.clone(),
            status.quality.map(|quality| format!("{quality:?}")),
        )
    };
    let mut changes: Vec<&(i64, ConnectionStatus)> = Vec::new();
    for row in &rows {
        if changes
            .last()
            .is_none_or(|last| key(&last.1) != key(&row.1))
        {
            changes.push(row);
        }
    }
    let end = mark.ms();
    for (index, (ms, status)) in changes.iter().enumerate() {
        let until = changes.get(index + 1).map_or(end, |next| next.0);
        let wait = retry_in(status, mark, *ms)
            .map(|wait| format!(" retry_in={wait}ms"))
            .unwrap_or_default();
        println!(
            "[{name}] +{ms}ms {:?} stay={}ms attempt={}{wait} reason={:?} quality={:?} protocol={:?}",
            status.phase,
            until - ms,
            status.attempt,
            status.reason,
            status.quality,
            status.protocol,
        );
    }
}

/// 连着的连接断了几次（起点时连着）：从 `syncing` / `online` 落到别的阶段算一次。
fn losses(rows: &[(i64, ConnectionStatus)]) -> Vec<i64> {
    let mut was_connected = true;
    let mut lost_at = Vec::new();
    for (ms, status) in rows {
        let connected = matches!(
            status.phase,
            ConnectionPhase::Syncing | ConnectionPhase::Online
        );
        if was_connected && !connected {
            lost_at.push(*ms);
        }
        was_connected = connected;
    }
    lost_at
}

fn first_at(rows: &[(i64, ConnectionStatus)], phase: ConnectionPhase) -> Option<i64> {
    rows.iter()
        .find(|(_, status)| status.phase == phase)
        .map(|(ms, _)| *ms)
}

fn percentile(values: &[u128], p: usize) -> u128 {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let rank = (p * sorted.len()).div_ceil(100).max(1);
    sorted[rank - 1]
}

async fn online_client(
    ap: &AccessPoint,
    root: &std::path::Path,
) -> (IMClient, Arc<Observed>, Vec<Subscription>) {
    let client = lab_client(development_endpoints(ap.ws_url()), root, |_| {}).await;
    let (observed, subscriptions) = Observed::record(&client);
    connect(&client).await;
    wait_phase(&client, ConnectionPhase::Online, Duration::from_secs(20)).await;
    (client, observed, subscriptions)
}

async fn network(client: &IMClient, available: bool) {
    client
        .notify_network_change(NetworkChangeEvent {
            available,
            interface: available.then(|| "wifi".into()),
            ..Default::default()
        })
        .await
        .unwrap();
}

/// 亚秒断线：网络正常、连接被关。断开到重新连上 p95 ≤ 1 s；断开后先报 `switching`，
/// 不出现 `reconnecting`；断开期间发的消息在重连后 1 s 内被接收，且只一条。
///
/// 两次断开相隔至少 10 s：10 s 内又断算闪断，不再立即重连。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_dropped_link_is_back_within_a_second() {
    let (ap, ledger, root) = one_access_point("dropped").await;
    let (client, observed, _subscriptions) = online_client(&ap, &root).await;
    let mut reconnect_ms = Vec::new();
    let mut accept_after_reconnect_ms = Vec::new();
    let mut online_ms = Vec::new();
    let mut first_phases = Vec::new();
    let mut first_waits = Vec::new();
    let mut sent = Vec::new();
    let mut last_cut: Option<Instant> = None;
    for sample in 0..SAMPLES {
        wait_phase(&client, ConnectionPhase::Online, Duration::from_secs(20)).await;
        if let Some(at) = last_cut {
            tokio::time::sleep(FLAP_WINDOW.saturating_sub(at.elapsed())).await;
        }
        last_cut = Some(Instant::now());
        let mark = Mark::now();
        ap.relay.cut().await;
        wait_until("the loss is reported", Duration::from_secs(5), || async {
            client.connection_status().await.phase != ConnectionPhase::Online
        })
        .await;
        sent.push(send_text(&client, &format!("sent during drop {sample}")).await);
        wait_connected(&client, Duration::from_secs(30)).await;
        let reconnected = mark.at.elapsed();
        let message = sent.last().unwrap().clone();
        wait_until(
            "accepted after the reconnect",
            Duration::from_secs(30),
            || async { observed.accepted_distinct().contains(&message) },
        )
        .await;
        let accepted = mark.at.elapsed();
        wait_phase(&client, ConnectionPhase::Online, Duration::from_secs(20)).await;
        let online = mark.at.elapsed();
        let name = format!("dropped#{sample}");
        print_timeline(&name, &observed, &mark);
        let rows = timeline(&observed, &mark);
        let (first_ms, first) = rows.first().cloned().expect("a status after the drop");
        println!(
            "[{name}] reconnected={}ms accepted={}ms online={}ms",
            reconnected.as_millis(),
            accepted.as_millis(),
            online.as_millis()
        );
        first_waits.push(retry_in(&first, &mark, first_ms));
        first_phases.push(first.phase);
        reconnect_ms.push(reconnected.as_millis());
        accept_after_reconnect_ms.push(accepted.saturating_sub(reconnected).as_millis());
        online_ms.push(online.as_millis());
    }
    let p95 = percentile(&reconnect_ms, 95);
    println!(
        "[dropped] reconnect p50={}ms p95={p95}ms; online p50={}ms p95={}ms; accepted after reconnect max={}ms",
        percentile(&reconnect_ms, 50),
        percentile(&online_ms, 50),
        percentile(&online_ms, 95),
        accept_after_reconnect_ms.iter().max().unwrap()
    );
    println!(
        "[dropped] first status after each drop: {first_phases:?}; announced wait: {first_waits:?}"
    );
    {
        let ledger = ledger.lock().unwrap();
        println!(
            "[dropped] server: {} distinct, {} received",
            ledger.first_arrivals.len(),
            ledger.received_total
        );
        assert_eq!(ledger.first_arrivals, sent, "each message once, in order");
        assert!(observed.failed.lock().unwrap().is_empty());
        assert!(
            first_phases
                .iter()
                .all(|phase| *phase == ConnectionPhase::Switching),
            "a drop goes straight to a new round: {first_phases:?}"
        );
        assert!(
            p95 <= 1_000,
            "reconnect p95 {p95}ms > 1000ms: {reconnect_ms:?}"
        );
        assert!(
            accept_after_reconnect_ms.iter().all(|ms| *ms <= 1_000),
            "{accept_after_reconnect_ms:?}"
        );
    }
    let _ = client.logout().await;
}

/// 切网：系统报无网 300 ms 后恢复，连接一直在。对外不离开 `online`，发件箱不暂停
/// （这段时间发的消息 1 s 内被接收），不新建连接。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_brief_network_drop_keeps_the_link_online() {
    let (ap, ledger, root) = one_access_point("network-blip").await;
    let (client, observed, _subscriptions) = online_client(&ap, &root).await;
    let mark = Mark::now();
    network(&client, false).await;
    let message = send_text(&client, "sent during the network blip").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    network(&client, true).await;
    wait_until("accepted", Duration::from_secs(30), || async {
        observed.accepted_distinct().contains(&message)
    })
    .await;
    let accepted = mark.at.elapsed().as_millis();
    wait_until("quality settles", Duration::from_secs(15), || async {
        client.connection_status().await.quality == Some(LinkQuality::Good)
    })
    .await;
    print_timeline("network-blip", &observed, &mark);
    let rows = timeline(&observed, &mark);
    let left: Vec<_> = rows
        .iter()
        .filter(|(_, status)| status.phase != ConnectionPhase::Online)
        .map(|(ms, status)| (*ms, status.phase))
        .collect();
    println!(
        "[network-blip] accepted={accepted}ms new connections={} left online={left:?}",
        ap.relay.accepted() - 1
    );
    assert_eq!(ledger.lock().unwrap().first_arrivals, vec![message]);
    assert_eq!(ap.relay.accepted(), 1, "the link was kept");
    assert!(
        left.is_empty(),
        "stays online through a 300 ms blip: {left:?}"
    );
    assert!(accepted <= 1_000, "the outbox did not pause: {accepted}ms");
    let _ = client.logout().await;
}

struct Soak {
    losses: Vec<i64>,
    new_connections: usize,
    service_unavailable_at: Option<i64>,
    sent: Vec<String>,
    accepted: Vec<String>,
    failed: Vec<(String, String)>,
}

/// 慢链路浸泡：连上之后加时延（和丢包），每 10 s 发一条，持续 `length`，最后留 30 s 让回执回来。
async fn slow_link_soak(
    case: &str,
    one_way: Duration,
    loss: Option<(u64, Duration)>,
    length: Duration,
) -> Soak {
    let (ap, ledger, root) = one_access_point(case).await;
    let (client, observed, _subscriptions) = online_client(&ap, &root).await;
    let admitted = ap.gate.admitted.load(Ordering::SeqCst);
    let mark = Mark::now();
    ap.relay.set_latency(one_way);
    if let Some((every, penalty)) = loss {
        ap.relay.set_loss(every, penalty);
    }
    let mut sent = Vec::new();
    while mark.at.elapsed() < length {
        sent.push(send_text(&client, &format!("{case} #{}", sent.len())).await);
        tokio::time::sleep(SEND_EVERY).await;
    }
    let _ = tokio::time::timeout(
        Duration::from_secs(30),
        wait_until("everything accepted", Duration::from_secs(30), || async {
            sent.iter()
                .all(|id| observed.accepted_distinct().contains(id))
        }),
    )
    .await;
    print_timeline(case, &observed, &mark);
    let rows = timeline(&observed, &mark);
    let accepted = ledger.lock().unwrap().first_arrivals.clone();
    let soak = Soak {
        losses: losses(&rows),
        new_connections: ap.gate.admitted.load(Ordering::SeqCst) - admitted,
        service_unavailable_at: first_at(&rows, ConnectionPhase::ServiceUnavailable),
        failed: observed.failed.lock().unwrap().clone(),
        accepted,
        sent,
    };
    println!(
        "[{case}] losses at {:?}ms; new connections {}; serviceUnavailable at {:?}ms; sent {}, accepted {}, failed {}; connect attempts {}",
        soak.losses,
        soak.new_connections,
        soak.service_unavailable_at,
        soak.sent.len(),
        soak.accepted.len(),
        soak.failed.len(),
        ap.gate.attempts.load(Ordering::SeqCst)
    );
    let _ = client.logout().await;
    soak
}

fn assert_soak_held(soak: &Soak) {
    assert!(
        soak.losses.is_empty(),
        "no drop on a slow link: {:?}",
        soak.losses
    );
    assert_eq!(soak.new_connections, 0);
    assert!(soak.failed.is_empty(), "{:?}", soak.failed);
    assert_eq!(soak.accepted, soak.sent, "all delivered, in order");
}

/// 弱网：RTT 6 s 持续 5 分钟，连接断开 0 次，消息全部送达且有序。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "weak-network acceptance: five minutes"]
async fn a_six_second_rtt_drops_nothing_for_five_minutes() {
    let soak = slow_link_soak("rtt-6s", Duration::from_secs(3), None, SOAK).await;
    assert_soak_held(&soak);
}

/// 弱网：RTT 3 s、约 5% 的段晚一个 RTT（TCP 重传）持续 5 分钟，连接断开 0 次，消息全部送达且有序。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "weak-network acceptance: five minutes"]
async fn a_lossy_three_second_rtt_drops_nothing_for_five_minutes() {
    let soak = slow_link_soak(
        "rtt-3s-loss-5pct",
        Duration::from_millis(1_500),
        Some((20, Duration::from_secs(3))),
        SOAK,
    )
    .await;
    assert_soak_held(&soak);
}

/// 持续失败：网络一直可用、服务端连不上。只出 `reconnecting`（不出 `serviceUnavailable`），
/// `attempt` 递增到 2 以上，前台两轮之间 ≤ 30 s；离线排队的消息不判失败。
async fn persistent_failure(case: &str, black_hole: bool) {
    let (ap, _ledger, root) = one_access_point(case).await;
    let (client, observed, _subscriptions) = online_client(&ap, &root).await;
    let mark = Mark::now();
    if black_hole {
        // 连得上中继、一个字节也到不了服务端：每轮等满握手时限。
        ap.relay.set_latency(Duration::from_secs(3_600));
        ap.relay.cut().await;
    } else {
        ap.relay.take_down().await;
    }
    wait_until("the loss is reported", Duration::from_secs(5), || async {
        client.connection_status().await.phase != ConnectionPhase::Online
    })
    .await;
    let queued = send_text(&client, "queued while unreachable").await;
    tokio::time::sleep(Duration::from_secs(150)).await;
    print_timeline(case, &observed, &mark);
    let rows = timeline(&observed, &mark);
    let mut waits = Vec::new();
    for (ms, status) in &rows {
        if let Some(wait) = retry_in(status, &mark, *ms)
            && waits
                .last()
                .is_none_or(|(_, at, _): &(i64, i64, u32)| *at != *ms + wait)
        {
            waits.push((*ms, *ms + wait, status.attempt));
        }
    }
    let rounds = rows
        .windows(2)
        .filter(|pair| {
            pair[1].1.phase == ConnectionPhase::Switching
                && pair[0].1.phase != ConnectionPhase::Switching
        })
        .count();
    let service_unavailable_at = first_at(&rows, ConnectionPhase::ServiceUnavailable);
    let longest = waits
        .iter()
        .map(|(ms, at, _)| at - ms)
        .max()
        .unwrap_or_default();
    let last = client.connection_status().await;
    let failed = observed.failed.lock().unwrap().clone();
    println!(
        "[{case}] serviceUnavailable at {service_unavailable_at:?}ms; rounds started {rounds}; server-side TCP accepts {}; reason {:?}",
        ap.relay.accepted() - 1,
        rows.iter().find_map(|(_, status)| status.reason.clone())
    );
    println!(
        "[{case}] waits (announced at ms, next round at ms, attempt): {waits:?}; longest {longest}ms"
    );
    println!(
        "[{case}] last {:?} attempt {}; queued message failed: {}",
        last.phase,
        last.attempt,
        failed.iter().any(|(id, _)| *id == queued)
    );
    assert!(failed.is_empty(), "queued messages wait: {failed:?}");
    assert_eq!(
        service_unavailable_at, None,
        "the network is up: reconnecting, not serviceUnavailable"
    );
    assert_eq!(last.phase, ConnectionPhase::Reconnecting);
    assert!(last.attempt >= 2, "{last:?}");
    // 宣布的等待按观察到状态的时刻算，比状态机定时晚几毫秒。
    assert!(
        longest <= 30_000 + 50,
        "foreground rounds at most 30 s apart: {longest}ms"
    );
    let _ = client.logout().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "weak-network acceptance: two and a half minutes"]
async fn a_black_holed_server_keeps_reconnecting_at_most_thirty_seconds_apart() {
    persistent_failure("black-hole", true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "weak-network acceptance: two and a half minutes"]
async fn a_refusing_server_keeps_reconnecting_at_most_thirty_seconds_apart() {
    persistent_failure("refused", false).await;
}

/// 持续失败中用户发消息：链路在退避里、离下一轮还远，发消息后 1 s 内开新一轮并送达。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_send_during_backoff_starts_a_round_at_once() {
    let (ap, _ledger, root) = one_access_point("send-wakes").await;
    let (client, observed, _subscriptions) = online_client(&ap, &root).await;
    let lost = Mark::now();
    ap.relay.set_latency(Duration::from_secs(3_600));
    ap.relay.cut().await;
    wait_until(
        "backed off with a wait ahead",
        Duration::from_secs(90),
        || async {
            let status = client.connection_status().await;
            matches!(
                status.phase,
                ConnectionPhase::Reconnecting | ConnectionPhase::ServiceUnavailable
            ) && status
                .next_retry_at
                .is_some_and(|at| at - unix_ms() >= 3_000)
        },
    )
    .await;
    ap.relay.set_latency(Duration::ZERO);
    let backed_off = client.connection_status().await;
    let wait_left = backed_off.next_retry_at.unwrap() - unix_ms();
    let admitted = ap.gate.admitted.load(Ordering::SeqCst);
    let mark = Mark::now();
    let message = send_text(&client, "sent while backing off").await;
    wait_until(
        "a new round connects",
        Duration::from_millis(wait_left as u64) + Duration::from_secs(20),
        || async { ap.gate.admitted.load(Ordering::SeqCst) > admitted },
    )
    .await;
    let reconnected = mark.at.elapsed().as_millis();
    wait_until("accepted", Duration::from_secs(20), || async {
        observed.accepted_distinct().contains(&message)
    })
    .await;
    let accepted = mark.at.elapsed().as_millis();
    print_timeline("send-wakes", &observed, &lost);
    println!(
        "[send-wakes] sent in {:?} (attempt {}) with {wait_left}ms to the next round; reconnected {reconnected}ms after the send, accepted {accepted}ms",
        backed_off.phase, backed_off.attempt
    );
    assert!(
        reconnected <= 1_000,
        "a send starts a round: {reconnected}ms"
    );
    let _ = client.logout().await;
}

/// 闪断：每次刚连上（CONNECT_ACK 后 500 ms）就又断，共 6 次，每次断开期间发一条。
/// 记录每次断开后宣布的等待（退避增长）、断开到重新连上的时长，以及消息是否只送达一次、有没有被判失败。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "weak-network baseline: prints timings"]
async fn baseline_flapping_link() {
    const FLAPS: usize = 6;
    let (ap, ledger, root) = one_access_point("flapping").await;
    let (client, observed, _subscriptions) = online_client(&ap, &root).await;
    let mark = Mark::now();
    let mut sent = Vec::new();
    let mut outages = Vec::new();
    for flap in 0..FLAPS {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let admitted = ap.gate.admitted.load(Ordering::SeqCst);
        let cut_at = Instant::now();
        ap.relay.cut().await;
        wait_until("the loss is reported", Duration::from_secs(5), || async {
            !matches!(
                client.connection_status().await.phase,
                ConnectionPhase::Online | ConnectionPhase::Syncing
            )
        })
        .await;
        sent.push(send_text(&client, &format!("flap {flap}")).await);
        wait_until("reconnected", Duration::from_secs(90), || async {
            ap.gate.admitted.load(Ordering::SeqCst) > admitted
        })
        .await;
        wait_connected(&client, Duration::from_secs(10)).await;
        outages.push(cut_at.elapsed().as_millis());
    }
    let _ = tokio::time::timeout(
        Duration::from_secs(60),
        wait_until("everything accepted", Duration::from_secs(60), || async {
            sent.iter()
                .all(|id| observed.accepted_distinct().contains(id))
        }),
    )
    .await;
    wait_phase(&client, ConnectionPhase::Online, Duration::from_secs(20)).await;
    print_timeline("flapping", &observed, &mark);
    let rows = timeline(&observed, &mark);
    let announced: Vec<i64> = rows
        .iter()
        .filter(|(_, status)| status.phase == ConnectionPhase::Reconnecting)
        .filter_map(|(ms, status)| retry_in(status, &mark, *ms))
        .collect();
    {
        let ledger = ledger.lock().unwrap();
        let failed = observed.failed.lock().unwrap().clone();
        println!(
            "[flapping] {FLAPS} drops; outage per drop {outages:?}ms; announced waits {announced:?}ms; serviceUnavailable at {:?}",
            first_at(&rows, ConnectionPhase::ServiceUnavailable)
        );
        println!(
            "[flapping] sent {}, distinct at server {}, received {} (with resends), failed {failed:?}",
            sent.len(),
            ledger.first_arrivals.len(),
            ledger.received_total
        );
        assert_eq!(losses(&rows).len(), FLAPS);
        assert_eq!(ledger.first_arrivals, sent, "each message once, in order");
        assert!(failed.is_empty(), "{failed:?}");
    }
    let _ = client.logout().await;
}

/// 空闲：连上后什么都不发，前台 100 s（心跳 30 s）、再后台 130 s（心跳 120 s），记录断开次数。
#[cfg(feature = "quic")]
async fn idle_losses(case: &str, quic: bool) -> (usize, usize) {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_test_writer()
        .try_init();
    let port = {
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        socket.local_addr().unwrap().port()
    };
    let ap = AccessPoint::start(
        "development",
        Arc::new(Mutex::new(Ledger::default())),
        ServerOptions {
            quic_port: quic.then_some(port),
            ..Default::default()
        },
    )
    .await;
    let mut endpoints = development_endpoints(ap.ws_url());
    if quic {
        endpoints.quic_url = Some(format!("quic://127.0.0.1:{port}"));
    }
    let client = lab_client(endpoints, &data_root("link-weak-network", case), |_| {}).await;
    let (observed, _subscriptions) = Observed::record(&client);
    client
        .set_protocol_mode(if quic { "quic" } else { "ws" })
        .await
        .unwrap();
    connect(&client).await;
    wait_phase(&client, ConnectionPhase::Online, Duration::from_secs(20)).await;
    assert_eq!(
        client.connection_status().await.protocol.as_deref(),
        Some(if quic { "quic" } else { "ws" })
    );
    let mark = Mark::now();
    tokio::time::sleep(Duration::from_secs(100)).await;
    let foreground = losses(&timeline(&observed, &mark)).len();
    client
        .set_app_state(flare_im_transport::HeartbeatAppState::Background)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(130)).await;
    print_timeline(case, &observed, &mark);
    let rows = timeline(&observed, &mark);
    let all = losses(&rows);
    println!(
        "[{case}] losses at {all:?}ms (foreground {foreground}, background {}); CONNECT admitted {}",
        all.len() - foreground,
        ap.gate.admitted.load(Ordering::SeqCst)
    );
    let _ = client.logout().await;
    (foreground, all.len() - foreground)
}

/// QUIC 空闲：只走 QUIC，前台与后台空闲都不断开（客户端不设空闲时限，服务端按连接回收时限）。
#[cfg(feature = "quic")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "weak-network acceptance: four minutes"]
async fn an_idle_quic_link_stays_up() {
    assert_eq!(idle_losses("quic-idle", true).await, (0, 0));
}

/// 对照：只走 WebSocket，同样的空闲不断开。
#[cfg(feature = "quic")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "weak-network baseline: four minutes"]
async fn baseline_idle_websocket_link_stays_up() {
    assert_eq!(idle_losses("ws-idle", false).await, (0, 0));
}

/// 断线中点表情回应：本地立即显示；断线期间一来一回的那个不发；恢复后服务端只收到一条，
/// 再断开重连一次也不重发。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_reaction_made_while_disconnected_reaches_the_server_once() {
    use flare_im_core_engine::model::{ConversationType, IMMessage, MessageStatus};
    use flare_im_core_protocol::common::{
        EventType, ReactionAction, ReactionEvent, event::Payload,
    };

    let (ap, ledger, root) = one_access_point("reaction-offline").await;
    let stores = flare_im_core_engine::storage::in_memory_im_provider();
    let server_id = "server-reaction-target";
    stores
        .messages
        .save_batch(&[
            IMMessage::try_from(flare_im_core_protocol::common::Message {
                conversation_id: CONVERSATION_ID.into(),
                conversation_type: ConversationType::Group as i32,
                client_msg_id: "client-reaction-target".into(),
                server_id: server_id.into(),
                sender_id: "bob".into(),
                conversation_seq: 1,
                status: MessageStatus::Persisted as i32,
                ..Default::default()
            })
            .unwrap(),
        ])
        .await
        .unwrap();
    let client =
        lab_client_with_stores(development_endpoints(ap.ws_url()), &root, |_| {}, stores).await;
    connect(&client).await;
    wait_phase(&client, ConnectionPhase::Online, Duration::from_secs(20)).await;
    let reactions = || {
        ledger
            .lock()
            .unwrap()
            .message_events
            .iter()
            .filter(|event| event.r#type == EventType::EventReaction as i32)
            .cloned()
            .collect::<Vec<_>>()
    };

    // 没网时断线：链路挂起等网络，不再开新一轮。
    network(&client, false).await;
    ap.relay.cut().await;
    wait_phase(
        &client,
        ConnectionPhase::WaitingForNetwork,
        Duration::from_secs(10),
    )
    .await;
    let messages = client.message().expect("message api");
    messages.add_reaction(server_id, "👍").await.unwrap();
    messages.add_reaction(server_id, "🎉").await.unwrap();
    messages.remove_reaction(server_id, "🎉").await.unwrap();
    let shown = messages.get(server_id).await.unwrap().value.unwrap();
    assert_eq!(
        shown
            .reactions
            .iter()
            .map(|reaction| reaction.emoji.as_str())
            .collect::<Vec<_>>(),
        ["👍"],
        "shown at once"
    );
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(reactions().is_empty(), "nothing leaves while disconnected");

    network(&client, true).await;
    wait_until(
        "the reaction reaches the server",
        Duration::from_secs(20),
        || async { !reactions().is_empty() },
    )
    .await;
    // 再断一次、再连上：已答复的不再发。
    wait_phase(&client, ConnectionPhase::Online, Duration::from_secs(20)).await;
    network(&client, false).await;
    ap.relay.cut().await;
    wait_phase(
        &client,
        ConnectionPhase::WaitingForNetwork,
        Duration::from_secs(10),
    )
    .await;
    network(&client, true).await;
    wait_connected(&client, Duration::from_secs(20)).await;
    tokio::time::sleep(Duration::from_secs(1)).await;

    let received = reactions();
    println!("[reaction-offline] server received {received:?}");
    assert_eq!(received.len(), 1, "exactly one reaction on the server");
    assert_eq!(
        received[0].payload,
        Some(Payload::Reaction(ReactionEvent {
            server_msg_id: server_id.into(),
            user_id: USER_ID.into(),
            emoji: "👍".into(),
            action: ReactionAction::Add as i32,
        }))
    );
    let _ = client.logout().await;
}
