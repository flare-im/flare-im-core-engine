//! 通知触达方案 B0 的红测：按目标行为断言，改前版本上因问题清单里的原因失败。只有 Core 的隔离栈上
//! 能端到端证明的只有 r14；r15–r20 是挨着代码的单测（`#[ignore]`，写明在哪一批启用）。

use super::*;

/// 只初始化、不登录的客户端：数据目录与设备固定，进程重启后用同一份。
async fn init_at(root: &std::path::Path, device: &str, ws: String) -> IMClient {
    let client = IMClient::new();
    client
        .init(
            Some("development".into()),
            Some(SdkConfigOverlay {
                data_url: Some(root.display().to_string()),
                endpoints: Some(endpoints(ws)),
                app_id: Some(env("LIVE_SMOKE_APP")),
                device_id: Some(device.to_owned()),
                ack_timeout_secs: Some(10),
                ..Default::default()
            }),
        )
        .await
        .expect("init");
    client
}

/// 推送生命周期日志里记着的绑定数（`<数据目录>/push-lifecycle/*/push-revocations.json`）。
fn journaled_bindings(root: &std::path::Path) -> usize {
    let Ok(dirs) = std::fs::read_dir(root.join("push-lifecycle")) else {
        return 0;
    };
    dirs.filter_map(|dir| std::fs::read(dir.ok()?.path().join("push-revocations.json")).ok())
        .filter(|bytes| !bytes.is_empty())
        .map(|bytes| {
            serde_json::from_slice::<Vec<Value>>(&bytes)
                .expect("journal")
                .len()
        })
        .sum()
}

/// r14（R1）：应用被杀后被系统在后台拉起，SDK 初始化完成，平台还没报权限和令牌，也来不及登录、attach。
/// 这时推送绑定必须还在，发给它的消息照样成为推送任务（I2 先立后破）。现在重启的对账把日志里的
/// 有效绑定当成待吊销，设备在用户下次打开应用之前收不到推送。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs the live stack (scripts/live_stack.py)"]
async fn r14_a_restarted_app_keeps_its_push_binding() {
    init_tracing();
    let case = "r14";
    let (a, b) = (format!("r14a-{}", run_id()), format!("r14b-{}", run_id()));
    let device = format!("phone-{}", run_id());
    let root = data_root(case, &device);
    let switch = Switch::start(
        env("LIVE_SMOKE_WS_A")
            .trim_start_matches("ws://")
            .to_owned(),
    )
    .await;
    let client = init_at(&root, &device, switch.ws_url()).await;
    let token = exchange_token(&b, &device).await;
    if let Err(error) = client
        .login(
            &b,
            Some(&token),
            LoginDbKind::provided(in_memory_im_provider()),
            |_, _| {},
        )
        .await
    {
        panic!("login {b}: {error}");
    }
    wait_phase(&client, ConnectionPhase::Online, Duration::from_secs(30)).await;
    register_push(&client).await;
    let journaled_before = journaled_bindings(&root);
    assert!(
        journaled_before >= 1,
        "precondition: the registered binding is in the push journal under {}",
        root.display()
    );

    // 进程被杀：套接字被系统关掉，进程里的一切随之消失。
    switch.close().await;
    drop(client);
    tokio::time::sleep(Duration::from_secs(1)).await;

    // 被拉起：同一份数据目录、同一台设备，只初始化。初始化已在后台对账；再调一次等它做完
    // （对账互斥，这一次排在后台那次之后）。
    let restarted = init_at(&root, &device, switch.ws_url()).await;
    let status = restarted.reconcile_push().await.expect("reconcile push");
    assert_ne!(
        status.last_error.as_deref(),
        Some("storage"),
        "precondition: the restarted client opened the push journal (the killed client released it)"
    );
    let journaled_after = journaled_bindings(&root);

    let sender = online(case, &a, &format!("pc-{}", run_id()), SECONDARY).await;
    let conversation = single_chat(&sender, &b).await;
    let sent_at = now_ms();
    let local_id = send(&sender, &conversation, "r14 after restart", &[]).await;
    let (_, seq) = persisted(&local_id).await;
    let task = wait_task(&b, &device, Duration::from_secs(10), |t| {
        loud(t) && t.envelope.conversation_seq == seq
    })
    .await;

    evidence(
        case,
        json!({
            "journaledBefore": journaled_before,
            "journaledAfterRestart": journaled_after,
            "restartStatus": {
                "state": status.state,
                "pendingRevocations": status.pending_revocations,
                "lastError": status.last_error,
            },
            "task": task.as_ref().map(|t| t.json(sent_at)),
        }),
    );
    assert!(
        task.is_some(),
        "R1: no push task for the restarted phone: the restart revoked its binding \
         (journal {journaled_before} -> {journaled_after})"
    );
}
