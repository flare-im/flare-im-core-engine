//! r22–r26（K3）：补拉提醒与触达计划。链路断着时对端发来的消息，接回后由同步补回来；在后台、本进程
//! 出系统通知、而提醒不归推送时，引擎照实时的决策补一次提醒。推送可不可用按服务端的 `deliverable`
//! （Push Proxy 读 `FLARE_LIVE_PUSH_STATUS_FILE`，用例自己写）。
//!
//! 主机上跑的引擎报 `pc`：后台照样由本进程出系统通知，档位只有 `push` 与 `link`。手机才有的常驻服务、
//! 周期补拉档位（S20 的 periodic→link）与闹钟拉起停掉的链路，由 `domain::link::policy` 与闹钟单测覆盖，
//! 真机部分归设备验收。

use super::*;

use std::sync::Mutex;

use flare_im_core_engine::event::{NotificationEvent, SdkEvent, SdkEventKind};
use flare_im_core_engine::model::link::{ReachFacts, ReachLevel};
use flare_im_core_engine::model::notification::NotificationPresentation;
use flare_im_transport::HeartbeatAppState;

/// 这个客户端收到的 `notification.present`，带收到的时刻。
struct Presented {
    seen: Arc<Mutex<Vec<(Instant, NotificationPresentation)>>>,
    _subscription: Subscription,
}

impl Presented {
    fn record(client: &IMClient) -> Self {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = seen.clone();
        let subscription = client
            .on_event_kind(SdkEventKind::Notification, move |event| {
                if let SdkEvent::Notification(NotificationEvent::Present(presentation)) =
                    event.as_ref()
                {
                    sink.lock()
                        .unwrap()
                        .push((Instant::now(), presentation.as_ref().clone()));
                }
            })
            .expect("subscribe notification events");
        Self {
            seen,
            _subscription: subscription,
        }
    }

    /// `at` 之后这个会话的提醒。
    fn since(&self, at: Instant, conversation: &str) -> Vec<NotificationPresentation> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|(when, p)| *when >= at && p.conversation_id == conversation)
            .map(|(_, p)| p.clone())
            .collect()
    }
}

/// 写推送通道状态文件：`listed` 时列出本应用的 fcm 通道（一小时内有效），否则一个应用都不列。
fn write_push_status(listed: bool) {
    let applications = if listed {
        json!([{ "app_id": env("LIVE_SMOKE_APP"), "providers": ["fcm"] }])
    } else {
        json!([])
    };
    let document = json!({
        "schema": "flare.mobile-push-status/v1",
        "valid_until_ms": now_ms() + 3_600_000,
        "applications": applications,
    });
    std::fs::write(env("FLARE_LIVE_PUSH_STATUS_FILE"), document.to_string())
        .expect("write push status file");
}

/// 一台电脑经开关中继接 gw-a；`background` 时随即切到后台。
async fn desktop(case: &str, user: &str, background: bool) -> (IMClient, Switch) {
    let switch = Switch::start(
        env("LIVE_SMOKE_WS_A")
            .trim_start_matches("ws://")
            .to_owned(),
    )
    .await;
    let device = format!("pc-{}", run_id());
    let client = online_at(case, user, &device, switch.ws_url()).await;
    if background {
        client
            .set_app_state(HeartbeatAppState::Background)
            .await
            .expect("background");
    }
    (client, switch)
}

/// 接收方与发送方的单聊：接收方先建好，本地认识这个会话，消息全由补拉带来。
async fn chat(case: &str, client: &IMClient, user: &str) -> (IMClient, String) {
    let peer = format!("{case}p-{}", run_id());
    let sender = online(case, &peer, &format!("pc-{}", run_id()), SECONDARY).await;
    let conversation = single_chat(client, &peer).await;
    assert_eq!(single_chat(&sender, user).await, conversation);
    (sender, conversation)
}

/// 怎么把断着的链路接回来。
enum Rejoin {
    Reconnect,
    Wake,
}

/// 链路断着时对端发 `count` 条，接回来、等补拉落地，再等 `settle` 让提醒出完。返回接回的时刻、
/// 最后一条的 seq 与唤醒的答复（`Rejoin::Wake`）。
async fn miss_while_down(
    client: &IMClient,
    switch: &Switch,
    sender: &IMClient,
    conversation: &str,
    count: usize,
    rejoin: Rejoin,
) -> (Instant, u64, Option<Value>) {
    switch.close().await;
    // 让网关记下这台设备离线，消息只能等补拉。
    tokio::time::sleep(Duration::from_secs(1)).await;
    let mut last = 0;
    for index in 1..=count {
        let id = send(sender, conversation, &format!("catch-up {index}"), &[]).await;
        last = persisted(&id).await.1;
    }
    switch.reopen();
    let rejoined = Instant::now();
    let woke = match rejoin {
        Rejoin::Reconnect => {
            client.reconnect_now().await.expect("reconnect");
            None
        }
        Rejoin::Wake => {
            let result = client.wake(25_000).await.expect("wake");
            Some(json!({ "online": result.online, "nextWakeInMs": result.next_wake_in_ms }))
        }
    };
    wait_phase(client, ConnectionPhase::Online, Duration::from_secs(30)).await;
    wait_local(client, conversation, last).await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    (rejoined, last, woke)
}

fn summary(presented: &[NotificationPresentation]) -> Value {
    json!(
        presented
            .iter()
            .map(|p| json!({ "seq": p.seq, "count": p.count, "sound": p.sound, "surface": p.surface }))
            .collect::<Vec<_>>()
    )
}

/// 补回来的 `count` 条合成一条系统通知：最后一条带对的条数与 seq，整批只响一次，接回后 5 s 内出完。
fn assert_one_catch_up_alert(presented: &[NotificationPresentation], count: u32, last: u64) {
    let latest = presented.last().expect("no catch-up alert");
    assert_eq!(
        (latest.count, latest.seq, latest.surface.as_str()),
        (count, last, "system"),
        "{presented:?}"
    );
    assert_eq!(
        presented.iter().filter(|p| p.sound).count(),
        1,
        "rang other than once: {presented:?}"
    );
}

/// r22（S19）：后台、提醒不归推送（没有推送绑定）。链路断着时对端发 5 条，接回后补一条通知、响一次。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs the live stack (scripts/live_stack.py)"]
async fn r22_background_catch_up_alerts_once_per_conversation() {
    init_tracing();
    let case = "r22";
    let user = format!("r22-{}", run_id());
    let (client, switch) = desktop(case, &user, true).await;
    let (sender, conversation) = chat(case, &client, &user).await;
    let presented = Presented::record(&client);

    let (rejoined, last, _) = miss_while_down(
        &client,
        &switch,
        &sender,
        &conversation,
        5,
        Rejoin::Reconnect,
    )
    .await;
    let alerts = presented.since(rejoined, &conversation);
    let plan = client.report_reach_facts(ReachFacts::default());

    evidence(
        case,
        json!({ "level": format!("{:?}", plan.level), "lastSeq": last, "alerts": summary(&alerts) }),
    );
    assert_eq!(plan.level, ReachLevel::Link);
    assert_one_catch_up_alert(&alerts, 5, last);
}

/// r23（S20，桌面部分）：状态文件不列本应用 → 登记与读回都是 `deliverable=false`，推送算不可用；列出后
/// 一次对账就读到 true，档位变成 `push`。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs the live stack (scripts/live_stack.py)"]
async fn r23_an_undeliverable_channel_is_not_push() {
    init_tracing();
    let case = "r23";
    write_push_status(false);
    let user = format!("r23-{}", run_id());
    let (client, _switch) = desktop(case, &user, true).await;
    register_push(&client).await;
    let registered = client.report_reach_facts(ReachFacts::default()).level;
    client.reconcile_push().await.expect("reconcile");
    let read_back = client.report_reach_facts(ReachFacts::default()).level;
    write_push_status(true);
    client.reconcile_push().await.expect("reconcile");
    let listed = client.report_reach_facts(ReachFacts::default()).level;
    write_push_status(false);

    evidence(
        case,
        json!({
            "registered": format!("{registered:?}"),
            "readBack": format!("{read_back:?}"),
            "listed": format!("{listed:?}"),
        }),
    );
    assert_eq!(
        registered,
        ReachLevel::Link,
        "PUT answered deliverable=false"
    );
    assert_eq!(
        read_back,
        ReachLevel::Link,
        "GET answered deliverable=false"
    );
    assert_eq!(listed, ReachLevel::Push);
}

/// r24（S22，引擎部分）：后台、提醒不归推送。链路断着时对端发 3 条，中继恢复后由 `lifecycle.wake` 接回：
/// 答复在线，补一条通知。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs the live stack (scripts/live_stack.py)"]
async fn r24_a_wake_catches_up_and_alerts() {
    init_tracing();
    let case = "r24";
    let user = format!("r24-{}", run_id());
    let (client, switch) = desktop(case, &user, true).await;
    let (sender, conversation) = chat(case, &client, &user).await;
    let presented = Presented::record(&client);

    let (rejoined, last, woke) =
        miss_while_down(&client, &switch, &sender, &conversation, 3, Rejoin::Wake).await;
    let alerts = presented.since(rejoined, &conversation);

    evidence(
        case,
        json!({ "wake": woke, "lastSeq": last, "alerts": summary(&alerts) }),
    );
    assert_eq!(
        woke.as_ref().map(|w| w["online"].clone()),
        Some(json!(true))
    );
    assert_one_catch_up_alert(&alerts, 3, last);
}

/// r25（S23）：在前台断线重连补拉，不补任何提醒（用户正看着应用）。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs the live stack (scripts/live_stack.py)"]
async fn r25_foreground_catch_up_adds_no_alert() {
    init_tracing();
    let case = "r25";
    let user = format!("r25-{}", run_id());
    let (client, switch) = desktop(case, &user, false).await;
    let (sender, conversation) = chat(case, &client, &user).await;
    let presented = Presented::record(&client);

    let (rejoined, last, _) = miss_while_down(
        &client,
        &switch,
        &sender,
        &conversation,
        3,
        Rejoin::Reconnect,
    )
    .await;
    let alerts = presented.since(rejoined, &conversation);

    evidence(case, json!({ "lastSeq": last, "alerts": summary(&alerts) }));
    assert!(alerts.is_empty(), "{alerts:?}");
}

/// 断开再接回一次（在线时 `reconnect_now` 不打断链路），等每次连上的后台对账把档位刷新成 `want`。
async fn reconnect_until(client: &IMClient, switch: &Switch, want: ReachLevel) {
    switch.close().await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    switch.reopen();
    client.reconnect_now().await.expect("reconnect");
    wait_phase(client, ConnectionPhase::Online, Duration::from_secs(30)).await;
    let started = Instant::now();
    loop {
        let level = client.report_reach_facts(ReachFacts::default()).level;
        if level == want {
            return;
        }
        let push = client.push_status();
        assert!(
            started.elapsed() < Duration::from_secs(15),
            "the reconnect's reconcile never made the level {want:?}: {level:?}, push {} {:?}",
            push.state,
            push.last_error
        );
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

/// r26（S24+S25）：通道可投递时提醒归推送，补拉不提醒；通道撤下后重连一次就不再是 push，按 r22 补提醒；
/// 再列出后重连回到 push，补拉又不提醒。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs the live stack (scripts/live_stack.py)"]
async fn r26_push_owns_the_alert_until_its_channel_goes() {
    init_tracing();
    let case = "r26";
    write_push_status(true);
    let user = format!("r26-{}", run_id());
    let (client, switch) = desktop(case, &user, true).await;
    register_push(&client).await;
    let (sender, conversation) = chat(case, &client, &user).await;
    let presented = Presented::record(&client);
    reconnect_until(&client, &switch, ReachLevel::Push).await;

    let (at_push, _, _) = miss_while_down(
        &client,
        &switch,
        &sender,
        &conversation,
        2,
        Rejoin::Reconnect,
    )
    .await;
    let with_push = presented.since(at_push, &conversation);

    write_push_status(false);
    reconnect_until(&client, &switch, ReachLevel::Link).await;
    let (at_link, last, _) = miss_while_down(
        &client,
        &switch,
        &sender,
        &conversation,
        2,
        Rejoin::Reconnect,
    )
    .await;
    let without_push = presented.since(at_link, &conversation);

    write_push_status(true);
    reconnect_until(&client, &switch, ReachLevel::Push).await;
    let (at_back, _, _) = miss_while_down(
        &client,
        &switch,
        &sender,
        &conversation,
        2,
        Rejoin::Reconnect,
    )
    .await;
    let push_again = presented.since(at_back, &conversation);
    write_push_status(false);

    evidence(
        case,
        json!({
            "withPush": summary(&with_push),
            "withoutPush": summary(&without_push),
            "pushAgain": summary(&push_again),
        }),
    );
    assert!(with_push.is_empty(), "push owns the alert: {with_push:?}");
    // 只数这一批：前一批没提醒过，这一批的两条合成一条、条数从 1 数起。
    assert_one_catch_up_alert(&without_push, 2, last);
    assert!(
        push_again.is_empty(),
        "push owns the alert again: {push_again:?}"
    );
}
