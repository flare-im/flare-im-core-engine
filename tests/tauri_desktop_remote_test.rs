//! Tauri 使用的 Rust Core 链路联调，走 `IMClient::login` +
//! `flare_im_core_engine_storage_sqlite_im::sqlite()`（`sdk_login` 命令就是这两行的透传），连真实网关，
//! 断言登录 → 会话同步 → **实时推送到达**。
//!
//! 覆盖核心、SQLite 仓储及传输。Tauri 窗口、IPC 和设备行为由对应端的测试验证。
//!
//! 默认跳过。要跑就给环境变量——**别把 token 写进仓库**：
//!   FLARE_E2E_WS_URL=ws://<host>/ws \
//!   FLARE_E2E_USER=<user> \
//!   FLARE_E2E_HTTP_URL=http://<host>/api      # 给了就走 SDK 托管：核心向网关签发/刷新 token
//!   FLARE_E2E_TOKEN=<token>                    # 应用托管：显式 token（与 HTTP_URL 二选一即可）
//!   FLARE_E2E_QUIC_URL=quic://<host>:60443     # 给了就与 WebSocket 交错竞速（清单默认顺序 QUIC 在前）
//!   FLARE_E2E_TLS_CA_CERT=<PEM 或 base64 DER 内联 CA> \
//!   FLARE_E2E_MIN_CONVERSATIONS=<该账号至少应有的会话数，默认 0> \
//!   FLARE_E2E_TAG=<发送端写进消息正文的标记> \
//!   cargo test --features "lifecycle-sqlite quic" --test tauri_desktop_remote_test -- --ignored --nocapture

use std::env;
use std::time::{Duration, Instant};

use flare_im_core_engine::SdkEvent;
use flare_im_core_engine::client::IMClient;
use flare_im_core_engine::client::SdkAuthConfig;
use flare_im_core_engine::client::lifecycle::SdkConfigOverlay;
use flare_im_core_engine::model::StartupHomeSyncRequest;
use flare_im_core_engine::prelude::CoreEndpoints;
use flare_im_core_engine::prelude::MessageEvent;

fn env_var(key: &str) -> Option<String> {
    env::var(key).ok().filter(|value| !value.is_empty())
}

// 必须多线程：核心的 `run_client_async` 用 `block_in_place` 从同步上下文跨进
// 异步，而它在 current-thread runtime 上直接 panic（"can call blocking only when
// running on the multi-threaded runtime"）。Tauri 跑的就是多线程 runtime，
// 单线程跑这条用例等于在测一个真实客户端不会进入的形态。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires a live gateway, test account, and a sender using FLARE_E2E_TAG"]
async fn desktop_stack_logs_in_and_receives_realtime_push() {
    let (Some(ws_url), Some(user_id)) = (env_var("FLARE_E2E_WS_URL"), env_var("FLARE_E2E_USER"))
    else {
        panic!("set FLARE_E2E_WS_URL and FLARE_E2E_USER");
    };
    let tag = env_var("FLARE_E2E_TAG").expect("set FLARE_E2E_TAG for the remote push assertion");
    let token = env_var("FLARE_E2E_TOKEN");
    let http_url = env_var("FLARE_E2E_HTTP_URL");
    assert!(
        token.is_some() || http_url.is_some(),
        "FLARE_E2E_TOKEN（应用托管）与 FLARE_E2E_HTTP_URL（SDK 托管签发）至少给一个"
    );
    // 装上 subscriber，否则核心的 tracing 一行都不会输出——
    // 我曾据此误判"事件根本没到"。
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_test_writer()
        .try_init();

    let data_root = std::env::temp_dir().join(format!(
        "flare-tauri-e2e-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    std::fs::create_dir_all(&data_root).expect("create data root");

    let client = IMClient::new();
    client
        .init(
            Some("development".into()),
            Some(SdkConfigOverlay {
                data_url: Some(format!("file://{}", data_root.display())),
                // 联调：开发模式接入。协议顺序、交错竞速由清单策略决定，不再有「连接协议」开关。
                endpoints: Some(CoreEndpoints {
                    base_url: http_url
                        .clone()
                        .unwrap_or_else(|| "http://127.0.0.1:9".into()),
                    websocket_url: ws_url,
                    quic_url: env_var("FLARE_E2E_QUIC_URL"),
                    media_base_url: None,
                    service_base_urls: Default::default(),
                }),
                tls_ca_cert: env_var("FLARE_E2E_TLS_CA_CERT"),
                tenant_id: Some("0".to_string()),
                // 有 Core HTTP 就由 SDK 托管令牌：向 coreApiUrl 上的标准签发路径签发。
                auth: http_url.as_ref().map(|_| SdkAuthConfig::default()),
                ..Default::default()
            }),
        )
        .await
        .expect("init");

    // 订阅在 login 的 before_connect 闭包里建立——和 sdk_login 把事件桥接到 webview
    // 的时机完全一致：晚于此就会漏掉首批推送。
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<SdkEvent>();
    let login_started = Instant::now();
    client
        .login(
            &user_id,
            token.as_deref(),
            flare_im_core_engine_storage_sqlite_im::sqlite(),
            move |bus, _| {
                let mut raw = bus.subscribe_shared_raw();
                tokio::spawn(async move {
                    while let Ok(event) = raw.recv().await {
                        if tx.send(event.cloned_event()).is_err() {
                            break;
                        }
                    }
                });
            },
        )
        .await
        .expect("login against the real gateway must succeed");
    println!(
        "LOGIN_OK auth={} elapsed_ms={}",
        if token.is_some() {
            "app-managed"
        } else {
            "sdk-managed"
        },
        login_started.elapsed().as_millis()
    );

    assert_eq!(
        client.current_user_id().await,
        Some(user_id.clone()),
        "登录后当前用户应当是 {user_id}"
    );

    let conversations = client
        .conversation_async()
        .await
        .expect("conversation api must be assembled after login");

    // 冷启出图走的就是这一条（app 首屏同款），首次登录本地库是空的，
    // 列表要等同步落库，所以按截止时间轮询而不是登录后立刻断言。
    client
        .bootstrap_startup_home(StartupHomeSyncRequest {
            conversation_limit: 50,
            start_background_convergence: true,
            ..Default::default()
        })
        .await
        .expect("冷启首屏同步必须成功");

    let list_started = Instant::now();
    // 账号在生产上应有的最少会话数（默认 0：新账号本来就是空的，只验登录 + 列表能拉）。
    let min_conversations: usize = env_var("FLARE_E2E_MIN_CONVERSATIONS")
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    let list_deadline = Instant::now() + Duration::from_secs(60);
    let mut summaries = Vec::new();
    while Instant::now() < list_deadline {
        summaries = conversations
            .list()
            .await
            .expect("会话列表必须能拉起来")
            .value;
        if summaries.len() >= min_conversations {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert!(
        summaries.len() >= min_conversations,
        "该账号在生产上至少有 {min_conversations} 个会话，60 秒内列表只拉到 {}",
        summaries.len()
    );
    println!(
        "CONVERSATIONS={} list_ready_ms={}",
        summaries.len(),
        list_started.elapsed().as_millis()
    );
    for summary in summaries.iter().take(5) {
        println!("  {summary:?}");
    }

    println!("LISTENER_READY");
    let deadline = Instant::now() + Duration::from_secs(300);
    let mut hit = false;
    while Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let Ok(Some(event)) = tokio::time::timeout(remaining, rx.recv()).await else {
            break;
        };
        // 只认批量：批量是规范路径，逐条回调对聊天消息不触发。
        let SdkEvent::Message(MessageEvent::ReceivedBatch { messages }) = event else {
            continue;
        };
        if messages
            .iter()
            .any(|message| format!("{message:?}").contains(&tag))
        {
            hit = true;
            println!("RECEIVED {tag}");
            break;
        }
    }
    assert!(hit, "300 秒内没有收到带标记 [{tag}] 的实时推送");
}
