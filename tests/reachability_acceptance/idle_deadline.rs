//! r21（K1）：网关按连接自己声明的心跳间隔定空闲期限。把 gw-b 的默认空闲期限（`connection_timeout_secs`）
//! 调到很短：声明了更长后台间隔的连接，在后台静默得比默认期限还久也不被回收、照常收消息；什么都不声明
//! 的连接（旧客户端）照旧按默认期限回收，CONNECT_ACK 带上网关的心跳上限。
//!
//! 主机上跑的引擎报 `pc`，用的是同样保留链路的桌面后台档：手机档的后台心跳学习编在平台里，这里覆盖不到，
//! 由引擎单测覆盖。

use super::*;

use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;

use flare_im_transport::HeartbeatAppState;
use flare_im_transport::client::builder::flare::{FlareClientBuilder, MessageListener};
use flare_im_transport::client::link::DisconnectReason;
use flare_im_transport::config_types::HeartbeatConfig;
use flare_im_transport::device::{DeviceDescriptor, DevicePlatform};
use flare_im_transport::protocol::SerializationFormat;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::sync::oneshot;

/// gw-b 的默认空闲期限与心跳上限（秒）。
const IDLE_SECS: u64 = 20;
const MAX_HEARTBEAT_SECS: u64 = 60;
/// 网关每 max(默认期限 / 3, 10 s) 查一次：不声明间隔的连接静默到这么久时一定已被回收。
const REAPED_WITHIN: Duration = Duration::from_secs(IDLE_SECS + 10);
/// 后台心跳间隔，比 `REAPED_WITHIN` 长；声明后期限是 5/2 × 45 s。
const BACKGROUND: Duration = Duration::from_secs(45);
/// 在后台待多久：两次以上后台心跳。
const HOLD: Duration = Duration::from_secs(100);

/// 记下客户端发往网关的每段字节的 TCP 中继：数得出建过几条连接、上行最长静默多久。
struct UplinkTap {
    address: String,
    accepted: Arc<AtomicUsize>,
    uplink: Arc<Mutex<Vec<Instant>>>,
    accept_loop: tokio::task::JoinHandle<()>,
}

impl UplinkTap {
    async fn start(target: String) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind tap");
        let address = listener.local_addr().expect("tap address").to_string();
        let accepted = Arc::new(AtomicUsize::new(0));
        let uplink = Arc::new(Mutex::new(Vec::new()));
        let accept_loop = tokio::spawn({
            let (accepted, uplink) = (accepted.clone(), uplink.clone());
            async move {
                while let Ok((client, _)) = listener.accept().await {
                    accepted.fetch_add(1, Ordering::SeqCst);
                    let Ok(server) = tokio::net::TcpStream::connect(&target).await else {
                        continue;
                    };
                    let (mut client_read, mut client_write) = client.into_split();
                    let (mut server_read, mut server_write) = server.into_split();
                    let uplink = uplink.clone();
                    tokio::spawn(async move {
                        let mut buf = vec![0; 16 * 1024];
                        while let Ok(n @ 1..) = client_read.read(&mut buf).await {
                            uplink.lock().unwrap().push(Instant::now());
                            if server_write.write_all(&buf[..n]).await.is_err() {
                                break;
                            }
                        }
                        let _ = server_write.shutdown().await;
                    });
                    tokio::spawn(async move {
                        let _ = tokio::io::copy(&mut server_read, &mut client_write).await;
                        let _ = client_write.shutdown().await;
                    });
                }
            }
        });
        Self {
            address,
            accepted,
            uplink,
            accept_loop,
        }
    }

    /// `from` 到 `to` 之间上行最长的静默，与这段里上行的段数。
    fn silence(&self, from: Instant, to: Instant) -> (Duration, usize) {
        let mut marks: Vec<Instant> = self
            .uplink
            .lock()
            .unwrap()
            .iter()
            .copied()
            .filter(|at| *at > from && *at < to)
            .collect();
        let segments = marks.len();
        marks.insert(0, from);
        marks.push(to);
        let longest = marks.windows(2).map(|w| w[1] - w[0]).max().unwrap();
        (longest, segments)
    }
}

impl Drop for UplinkTap {
    fn drop(&mut self) {
        self.accept_loop.abort();
    }
}

/// 只记连接何时结束。
struct ClosedAt(Mutex<Option<oneshot::Sender<(Instant, String)>>>);

#[async_trait::async_trait]
impl MessageListener for ClosedAt {
    async fn on_disconnect(&self, reason: &DisconnectReason) -> flare_im_transport::Result<()> {
        if let Some(closed) = self.0.lock().unwrap().take() {
            let _ = closed.send((Instant::now(), format!("{reason:?}")));
        }
        Ok(())
    }
}

/// 用例结束（含失败）时把 gw-b 恢复成默认配置。
struct RestoreGateway;

impl Drop for RestoreGateway {
    fn drop(&mut self) {
        ctl(&["restart", "gw-b"]);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs the live stack (scripts/live_stack.py)"]
async fn r21_the_idle_deadline_follows_the_declared_heartbeat() {
    init_tracing();
    let case = "r21";
    ctl(&[
        "restart",
        "gw-b",
        "--env",
        &format!("FLARE_CORE__SERVICES__SIGNALING_GATEWAY__CONNECTION_TIMEOUT_SECS={IDLE_SECS}"),
        "--env",
        &format!(
            "FLARE_CORE__SERVICES__SIGNALING_GATEWAY__MAX_HEARTBEAT_INTERVAL_SECS={MAX_HEARTBEAT_SECS}"
        ),
    ]);
    let _restore = RestoreGateway;

    // 旧客户端：鉴权后什么都不发（不报设备状态、不发心跳）。
    let (old_user, old_device) = (format!("r21a-{}", run_id()), format!("phone-{}", run_id()));
    let (closed_tx, closed_rx) = oneshot::channel();
    let old = FlareClientBuilder::new(env("LIVE_SMOKE_WS_B"))
        .with_user_id(old_user.clone())
        .with_token(exchange_token(&old_user, &old_device).await)
        .with_listener(Arc::new(ClosedAt(Mutex::new(Some(closed_tx)))))
        .with_device_info(DeviceDescriptor::new(old_device, DevicePlatform::Android))
        .with_format(SerializationFormat::Protobuf)
        .with_heartbeat(HeartbeatConfig {
            enabled: false,
            ..HeartbeatConfig::default()
        })
        .build_with_race()
        .await
        .expect("connect the undeclared client");
    let old_connected = Instant::now();
    let ack_cap = old.connect_report().ack.max_heartbeat_interval_sec;

    // 新客户端：经中继连 gw-b，后台间隔 45 s，连上后在后台待 100 s。
    let (user, device) = (format!("r21b-{}", run_id()), format!("pc-{}", run_id()));
    let tap = UplinkTap::start(
        env("LIVE_SMOKE_WS_B")
            .trim_start_matches("ws://")
            .to_owned(),
    )
    .await;
    let client = IMClient::new();
    client
        .init(
            Some("development".into()),
            Some(SdkConfigOverlay {
                data_url: Some(data_root(case, &device).display().to_string()),
                endpoints: Some(endpoints(format!("ws://{}", tap.address))),
                app_id: Some(env("LIVE_SMOKE_APP")),
                device_id: Some(device.clone()),
                ack_timeout_secs: Some(10),
                ..Default::default()
            }),
        )
        .await
        .expect("init");
    client
        .set_link_policy(LinkPolicy {
            heartbeat: LinkHeartbeat {
                interval: Duration::from_secs(10),
                timeout: Duration::from_secs(20),
                background_interval: BACKGROUND,
            },
            ..LinkPolicy::default()
        })
        .await
        .expect("link policy");
    let token = exchange_token(&user, &device).await;
    client
        .login(
            &user,
            Some(&token),
            LoginDbKind::provided(in_memory_im_provider()),
            |_, _| {},
        )
        .await
        .expect("login");
    wait_phase(&client, ConnectionPhase::Online, Duration::from_secs(30)).await;
    let (observed, _subscriptions) = link_lab::Observed::record(&client);
    client
        .set_app_state(HeartbeatAppState::Background)
        .await
        .expect("background");
    let backgrounded = Instant::now();
    tokio::time::sleep(Duration::from_secs(1)).await;
    let interval = client
        .heartbeat_effective_interval()
        .await
        .expect("heartbeat interval");
    tokio::time::sleep(HOLD.saturating_sub(backgrounded.elapsed())).await;
    let (silence, segments) = tap.silence(backgrounded, Instant::now());

    let closed = tokio::time::timeout(Duration::from_secs(30), closed_rx)
        .await
        .ok()
        .and_then(|received| received.ok());
    let closed_after = closed.as_ref().map(|(at, _)| *at - old_connected);

    // 在后台还能收到消息，而且还是同一条连接。
    let sender = online(
        case,
        &format!("r21c-{}", run_id()),
        &format!("pc-{}", run_id()),
        SECONDARY,
    )
    .await;
    let conversation = single_chat(&sender, &user).await;
    let sent = send(&sender, &conversation, "r21 after a long silence", &[]).await;
    let (_, seq) = persisted(&sent).await;
    wait_local(&client, &conversation, seq).await;
    let connections = tap.accepted.load(Ordering::SeqCst);
    let left_online: Vec<String> = observed
        .phases()
        .into_iter()
        .filter(|phase| *phase != ConnectionPhase::Online)
        .map(|phase| format!("{phase:?}"))
        .collect();

    evidence(
        case,
        json!({
            "idleSecs": IDLE_SECS,
            "maxHeartbeatSecs": MAX_HEARTBEAT_SECS,
            "ackMaxHeartbeatIntervalSec": ack_cap,
            "declared": {
                "backgroundIntervalMs": interval.map(|i| i.as_millis() as u64),
                "heldMs": HOLD.as_millis() as u64,
                "longestUplinkSilenceMs": silence.as_millis() as u64,
                "uplinkSegments": segments,
                "connections": connections,
                "leftOnline": left_online,
                "receivedSeq": seq,
            },
            "undeclared": {
                "closedAfterMs": closed_after.map(|d| d.as_millis() as u64),
                "reason": closed.as_ref().map(|(_, reason)| reason.clone()),
            },
        }),
    );
    assert_eq!(
        ack_cap,
        Some(MAX_HEARTBEAT_SECS as u32),
        "CONNECT_ACK heartbeat cap"
    );
    assert_eq!(
        interval,
        Some(BACKGROUND),
        "the policy's background interval"
    );
    assert!(
        silence > REAPED_WITHIN,
        "the declared connection was never silent past the default deadline: {silence:?}"
    );
    assert_eq!(
        connections, 1,
        "the declared connection was dropped and redialled"
    );
    assert!(left_online.is_empty(), "left online: {left_online:?}");
    let closed_after = closed_after.expect("the undeclared silent connection was never reaped");
    // 从收到 CONNECT_ACK 起算；网关从鉴权通过（略早）起算，所以留 1 秒。
    assert!(
        closed_after >= Duration::from_secs(IDLE_SECS - 1),
        "the undeclared connection was reaped before the default deadline: {closed_after:?}"
    );
    assert!(
        closed_after <= REAPED_WITHIN + Duration::from_secs(5),
        "the undeclared connection outlived the default deadline: {closed_after:?}"
    );
    drop(old);
}
