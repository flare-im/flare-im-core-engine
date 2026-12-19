use super::*;
use crate::domain::content::model::message_elem::TextElem;
use crate::domain::notification::QuietHours;
use crate::events::EventReceiver;
use crate::extension::storage::StoreProvider;
use crate::infrastructure::persistence::memory_im::in_memory_im_provider;
use crate::runtime::notification::AlertSkip;

/// 推迟时长（毫秒）。
const MULTI_DEVICE_HOLD_MS: u64 = flare_im_notify_rules::MULTI_DEVICE_DELAY_MS as u64;

#[path = "badge.rs"]
mod badge;
#[path = "catch_up.rs"]
mod catch_up;
#[path = "switches.rs"]
mod switches;

/// 没有连接：读写用户级设置一律失败，决策用默认设置。
struct Offline;

#[async_trait::async_trait]
impl NotificationSettingsRemote for Offline {
    async fn fetch(&self) -> Result<UserNotificationSettings> {
        Err(CoreSdkError::localized(ErrorCode::NetworkError, "offline"))
    }

    async fn update(
        &self,
        _request: &UpdateUserNotificationSettingsRequest,
    ) -> Result<UserNotificationSettings> {
        Err(CoreSdkError::localized(ErrorCode::NetworkError, "offline"))
    }
}

/// 由测试决定此刻由不由本进程提示、是否在前台、多端策略生不生效、提醒是不是归推送。
struct Reach {
    presents_locally: AtomicBool,
    foreground: AtomicBool,
    other_device_attentive: AtomicBool,
    push: AtomicBool,
}

impl Reach {
    fn new(presents_locally: bool, foreground: bool) -> Self {
        Self {
            presents_locally: AtomicBool::new(presents_locally),
            foreground: AtomicBool::new(foreground),
            other_device_attentive: AtomicBool::new(false),
            push: AtomicBool::new(false),
        }
    }

    fn set(&self, presents_locally: bool) {
        self.presents_locally
            .store(presents_locally, Ordering::SeqCst);
    }

    fn set_foreground(&self, foreground: bool) {
        self.foreground.store(foreground, Ordering::SeqCst);
    }

    fn set_other_device_attentive(&self, attentive: bool) {
        self.other_device_attentive
            .store(attentive, Ordering::SeqCst);
    }

    fn set_push(&self, push: bool) {
        self.push.store(push, Ordering::SeqCst);
    }
}

impl AlertReach for Reach {
    fn is_foreground(&self) -> bool {
        self.foreground.load(Ordering::SeqCst)
    }

    fn presents_locally(&self) -> bool {
        self.presents_locally.load(Ordering::SeqCst)
    }

    fn other_device_attentive(&self) -> bool {
        self.other_device_attentive.load(Ordering::SeqCst)
    }

    fn catch_up_alerts(&self) -> bool {
        self.presents_locally()
            && !self.foreground.load(Ordering::SeqCst)
            && !self.push.load(Ordering::SeqCst)
    }
}

struct Harness {
    center: Arc<NotifyCenter>,
    reach: Arc<Reach>,
    alerts: Arc<AlertLedger>,
    stores: StoreProvider,
    events: EventReceiver,
}

fn harness(presents_locally: bool) -> Harness {
    harness_with_stores(presents_locally, in_memory_im_provider())
}

fn harness_foreground() -> Harness {
    let h = harness(true);
    h.reach.set_foreground(true);
    h
}

fn harness_with_stores(presents_locally: bool, stores: StoreProvider) -> Harness {
    harness_with_settings(presents_locally, stores, Arc::new(Offline))
}

fn harness_with_settings(
    presents_locally: bool,
    stores: StoreProvider,
    settings_remote: Arc<dyn NotificationSettingsRemote>,
) -> Harness {
    harness_with_clock(
        presents_locally,
        stores,
        settings_remote,
        &crate::runtime::executor::PlatformClock,
    )
}

fn harness_with_clock(
    presents_locally: bool,
    stores: StoreProvider,
    settings_remote: Arc<dyn NotificationSettingsRemote>,
    clock: &'static dyn crate::domain::link::port::Clock,
) -> Harness {
    let bus = EventBus::new();
    let events = bus.subscribe_filter(EventFilter::Kind(SdkEventKind::Notification));
    let reach = Arc::new(Reach::new(presents_locally, false));
    let alerts = Arc::new(AlertLedger::new());
    alerts.scope("0");
    let center = NotifyCenter::start(NotifyCenterParts {
        clock,
        tasks: &crate::runtime::executor::PlatformTasks,
        #[cfg(not(target_arch = "wasm32"))]
        snapshot_files: &crate::infrastructure::platform::files::atomic_file::AtomicSnapshotFiles,
        bus,
        stores: stores.store_ports(),
        reach: reach.clone(),
        alerts: alerts.clone(),
        settings_remote,
        locale: Some("zh-CN".to_owned()),
        previews: Arc::new(
            crate::application::commands::notification::NotificationHandlerRegistry::new(),
        ),
        device_id: "phone".to_owned(),
    });
    Harness {
        center,
        reach,
        alerts,
        stores,
        events,
    }
}

#[derive(Default)]
struct AlertSettingsFixture {
    updates: Mutex<Vec<UpdateUserNotificationSettingsRequest>>,
}

#[async_trait::async_trait]
impl NotificationSettingsRemote for AlertSettingsFixture {
    async fn fetch(&self) -> Result<UserNotificationSettings> {
        let has_saved = !self.updates.lock().unwrap().is_empty();
        Ok(UserNotificationSettings {
            settings_version: if has_saved { 8 } else { 7 },
            preview: if has_saved {
                NotificationPreview::Hidden
            } else {
                NotificationPreview::SenderOnly
            },
            multi_device: MultiDeviceAlertPolicy::Immediate,
            ..Default::default()
        })
    }

    async fn update(
        &self,
        request: &UpdateUserNotificationSettingsRequest,
    ) -> Result<UserNotificationSettings> {
        let count = {
            let mut updates = self.updates.lock().unwrap();
            updates.push(request.clone());
            updates.len()
        };
        if count == 1 {
            self.fetch().await
        } else {
            Err(CoreSdkError::localized(
                ErrorCode::NetworkError,
                "fixture write failed",
            ))
        }
    }
}

#[tokio::test]
async fn alert_preferences_save_only_the_changed_field_and_restore_confirmed_values() {
    use crate::domain::notification::{NotificationAlertPreferences, NotificationAlertSaveResult};

    let remote = Arc::new(AlertSettingsFixture::default());
    let h = harness_with_settings(false, in_memory_im_provider(), remote.clone());
    assert_eq!(
        h.center
            .change_alert_preferences(NotificationAlertPreferences::default())
            .await
            .unwrap_err()
            .code(),
        Some(ErrorCode::InvalidParameter)
    );
    h.center.refresh_settings().await.unwrap();
    let before = h.center.alert_preferences().await.unwrap().value.unwrap();
    assert_eq!(
        before,
        NotificationAlertPreferences {
            preview: NotificationPreview::SenderOnly,
            multi_device: MultiDeviceAlertPolicy::Immediate,
            ..Default::default()
        }
    );
    let changed = NotificationAlertPreferences {
        preview: NotificationPreview::Hidden,
        ..before
    };
    assert_eq!(
        h.center.change_alert_preferences(changed).await.unwrap(),
        NotificationAlertSaveResult {
            value: changed,
            save_failed: false,
            superseded: false
        }
    );
    let rejected = NotificationAlertPreferences {
        multi_device: MultiDeviceAlertPolicy::BadgeOnly,
        ..changed
    };
    assert_eq!(
        h.center.change_alert_preferences(rejected).await.unwrap(),
        NotificationAlertSaveResult {
            value: changed,
            save_failed: true,
            superseded: false
        }
    );
    assert_eq!(
        h.center.alert_preferences().await.unwrap().value,
        Some(changed)
    );
    assert_eq!(
        remote.updates.lock().unwrap().as_slice(),
        [
            UpdateUserNotificationSettingsRequest {
                preview: Some(NotificationPreview::Hidden),
                base_settings_version: 7,
                ..Default::default()
            },
            UpdateUserNotificationSettingsRequest {
                multi_device: Some(MultiDeviceAlertPolicy::BadgeOnly),
                base_settings_version: 8,
                ..Default::default()
            }
        ]
    );
}

fn text(conversation_id: &str, seq: u64, sender: &str, body: &str) -> IMMessage {
    IMMessage {
        server_id: format!("{conversation_id}-{seq}"),
        conversation_id: conversation_id.to_owned(),
        conversation_type: crate::domain::conversation::model::ConversationType::Group,
        sender_id: sender.to_owned(),
        sender_name: sender.to_uppercase(),
        conversation_seq: seq,
        content: Some(Elem::Text(TextElem {
            text: body.to_owned(),
            mentions: vec![],
        })),
        ..Default::default()
    }
}

fn group(conversation_id: &str, name: &str) -> Conversation {
    Conversation {
        conversation_id: conversation_id.to_owned(),
        conversation_type: ConversationType::Group,
        channel_id: conversation_id.to_owned(),
        display_name: name.to_owned(),
        members_count: 12,
        ..Default::default()
    }
}

/// 收下事件队列里的展示与撤掉（角标另有防抖，不在这里看）。
fn drain(events: &mut EventReceiver) -> (Vec<NotificationPresentation>, Vec<Vec<String>>) {
    let mut presented = Vec::new();
    let mut cleared = Vec::new();
    while let Ok(event) = events.try_recv() {
        match event {
            SdkEvent::Notification(NotificationEvent::Present(presentation)) => {
                presented.push(*presentation)
            }
            SdkEvent::Notification(NotificationEvent::Clear { collapse_ids, .. }) => {
                cleared.push(collapse_ids)
            }
            _ => {}
        }
    }
    (presented, cleared)
}

async fn deliver(harness: &Harness, messages: Vec<IMMessage>) {
    let candidates = harness.center.live_candidates(&messages, "me");
    harness.center.present_live(candidates, "me").await;
}

/// S1 + S2 + S3：前台聚焦会话保持静默并记入台账；失焦后恢复系统通知；前台非聚焦会话统一走
/// Gate 产出系统通知（连发合并并排尾部刷新、同刻多会话受设备最小间隔约束）。
#[tokio::test]
async fn foreground_focus_silences_unfocus_restores_and_unfocused_uses_gate() {
    let mut h = harness_foreground();
    h.stores
        .conversations
        .save_one(&group("g1", "项目群"))
        .await
        .unwrap();
    h.stores
        .conversations
        .save_one(&group("g2", "读书会"))
        .await
        .unwrap();
    h.stores
        .conversations
        .save_one(&group("g3", "正在看"))
        .await
        .unwrap();
    let focus = Arc::new(NotificationHost::default());
    focus.set_focus(Some("g3".to_owned()));
    h.center.adopt_host(focus.clone());

    deliver(
        &h,
        vec![
            text("g1", 1, "ann", "第一条"),
            text("g2", 1, "bob", "hello"),
            text("g1", 2, "ann", "第二条"),
            text("g1", 3, "me", "我自己发的"),
            text("g3", 1, "bob", "正在看的会话"),
        ],
    )
    .await;
    let (presented, _) = drain(&mut h.events);
    assert_eq!(presented.len(), 2, "{presented:?}");
    let g1 = &presented[0];
    assert_eq!(g1.conversation_id, "g1");
    assert_eq!(g1.count, 1);
    assert_eq!(g1.seq, 1);
    assert_eq!(
        (g1.title.as_str(), g1.body.as_str()),
        ("项目群", "ANN: 第一条")
    );
    assert!(g1.sound && g1.vibrate, "S3: 首条非聚焦前台消息经 Gate 响铃");
    assert_eq!(g1.channel, "messages");
    assert_eq!(g1.collapse_id, h.alerts.collapse_id("g1").unwrap());
    assert_eq!(g1.thread_id, g1.collapse_id);

    let g2 = &presented[1];
    assert_eq!(g2.conversation_id, "g2");
    assert_eq!(
        (g2.title.as_str(), g2.body.as_str()),
        ("读书会", "BOB: hello")
    );
    assert!(
        !g2.sound && !g2.vibrate,
        "S3: 同一时刻第二会话受 Gate 设备最小间隔约束转静默"
    );
    assert_eq!(g2.channel, "quiet");

    // S1: 聚焦会话 g3 未产出通知，但已记入台账（同 seq 推送不复响）。
    assert_eq!(
        h.alerts
            .claim_alert(&h.alerts.collapse_id("g3").unwrap(), 1, false),
        Err(AlertSkip::AlreadyAlerted)
    );

    // S3: g1 间隔内第 2 条走 Gate 尾部刷新，到期后静默替换计数为 2。
    let due = h.center.lock_state().slots["g1"]
        .tail_due_ms
        .expect("g1 burst schedules a Gate tail refresh");
    h.center.on_tail_due("g1".to_owned(), due).await;
    let (presented, _) = drain(&mut h.events);
    assert_eq!(presented.len(), 1);
    assert_eq!(
        (
            presented[0].seq,
            presented[0].count,
            presented[0].sound,
            presented[0].vibrate,
            presented[0].channel.as_str()
        ),
        (2, 2, false, false, "quiet")
    );
    assert_eq!(
        (presented[0].title.as_str(), presented[0].body.as_str()),
        ("[2条] 项目群", "ANN: 第二条")
    );
    assert_eq!(
        h.alerts.claim_alert(&presented[0].collapse_id, 2, false),
        Err(AlertSkip::AlreadyAlerted)
    );

    // S2: g3 失焦后收到新消息立即恢复系统通知。
    focus.set_focus(None);
    deliver(&h, vec![text("g3", 2, "bob", "失焦后的消息")]).await;
    let (presented, _) = drain(&mut h.events);
    assert_eq!(presented.len(), 1, "S2: 失焦后恢复系统通知");
    assert_eq!(presented[0].conversation_id, "g3");
    assert_eq!(presented[0].seq, 2);
    assert_eq!(presented[0].count, 1);
    assert_eq!(presented[0].body, "BOB: 失焦后的消息");
}

/// 现在由测试拨动；等待仍按真实时间走（设置读取的时限照常）。
struct ManualClock(std::sync::atomic::AtomicU64);

impl ManualClock {
    fn at_s(&self, second: u64) {
        self.0.store(
            1_700_000_000_000 + second * 1_000,
            std::sync::atomic::Ordering::SeqCst,
        );
    }
}

#[async_trait::async_trait]
impl crate::domain::link::port::Clock for ManualClock {
    fn now_ms(&self) -> u64 {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn offset_ms(&self) -> i64 {
        0
    }

    fn watch(&self) -> futures::stream::BoxStream<'static, Option<i64>> {
        Box::pin(futures::stream::empty())
    }

    async fn sleep(&self, duration: Duration) {
        crate::runtime::executor::PlatformClock
            .sleep(duration)
            .await;
    }
}

/// 前台非聚焦刷屏（S3）：走 Gate 响铃阶梯（30 s、再 120 s），点名绕过阶梯，打开过这个会话后重置槽位从头算。
#[tokio::test]
async fn a_flooding_conversation_in_the_foreground_rings_on_the_gate_ladder() {
    let clock: &'static ManualClock =
        Box::leak(Box::new(ManualClock(std::sync::atomic::AtomicU64::new(0))));
    let mut h = harness_with_clock(true, in_memory_im_provider(), Arc::new(Offline), clock);
    h.reach.set_foreground(true);
    h.stores
        .conversations
        .save_one(&group("g1", "项目群"))
        .await
        .unwrap();
    let mut sounds = Vec::new();
    let mut seq = 0;
    // 间隔均 >= 静默更新阶梯，验证 Gate 群聊响铃阶梯（0s、30s、150s）。
    for second in [0, 3, 29, 30, 35, 149, 150] {
        clock.at_s(second);
        seq += 1;
        deliver(&h, vec![text("g1", seq, "ann", "刷屏")]).await;
        let (presented, _) = drain(&mut h.events);
        assert_eq!(presented.len(), 1, "second={second}: {presented:?}");
        assert_eq!(presented[0].count, seq as u32);
        assert_eq!(presented[0].sound, presented[0].vibrate);
        sounds.push((second, presented[0].sound));
    }
    assert_eq!(
        sounds,
        [
            (0, true),
            (3, false),
            (29, false),
            (30, true),
            (35, false),
            (149, false),
            (150, true)
        ]
    );

    // 点名不看阶梯，只受设备最小间隔约束。
    clock.at_s(152);
    let mut mention = text("g1", 8, "ann", "看一下");
    mention.mention_all = true;
    deliver(&h, vec![mention]).await;
    let (presented, _) = drain(&mut h.events);
    assert!(presented[0].sound, "{presented:?}");

    // 打开过这个会话：槽位从头计数，阶梯从头算，失焦后下一条即响。
    h.center.focus_changed(Some("g1"));
    clock.at_s(160);
    deliver(&h, vec![text("g1", 9, "ann", "回来了")]).await;
    let (presented, _) = drain(&mut h.events);
    assert_eq!((presented[0].count, presented[0].sound), (1, true));
}

/// 只给多端策略的设置远端。
struct MultiDeviceRemote(MultiDeviceAlertPolicy);

#[async_trait::async_trait]
impl NotificationSettingsRemote for MultiDeviceRemote {
    async fn fetch(&self) -> Result<UserNotificationSettings> {
        Ok(UserNotificationSettings {
            settings_version: 1,
            multi_device: self.0,
            ..Default::default()
        })
    }

    async fn update(
        &self,
        _request: &UpdateUserNotificationSettingsRequest,
    ) -> Result<UserNotificationSettings> {
        self.fetch().await
    }
}

/// 多端（X5）：别的设备在用时按默认的「推迟」策略，什么都不马上提示；到期时在别处读过的会话不提示
/// （记成有意不响，同一条的推送也不响），没读的照常提示。点名推迟后仍按点名响。
#[tokio::test(start_paused = true)]
async fn another_attentive_device_holds_alerts_until_they_are_read_elsewhere() {
    let mut h = harness(true);
    for (id, name) in [("g1", "项目群"), ("g2", "读书会")] {
        h.stores
            .conversations
            .save_one(&group(id, name))
            .await
            .unwrap();
    }
    h.reach.set_other_device_attentive(true);

    let mut mention = text("g2", 1, "bob", "看一下");
    mention.mention_users.push("me".to_owned());
    deliver(&h, vec![text("g1", 1, "ann", "电脑上看了"), mention]).await;
    let (presented, _) = drain(&mut h.events);
    assert!(presented.is_empty(), "推迟期间不提示：{presented:?}");

    // 电脑上读了 g1：已读游标同步到本地。
    let mut read = group("g1", "项目群");
    read.last_read_seq = 1;
    h.stores.conversations.save_one(&read).await.unwrap();
    tokio::time::sleep(Duration::from_millis(MULTI_DEVICE_HOLD_MS + 1)).await;

    let (presented, _) = drain(&mut h.events);
    assert_eq!(presented.len(), 1, "{presented:?}");
    assert_eq!(presented[0].conversation_id, "g2");
    assert!(presented[0].sound, "点名推迟后仍响");
    assert_eq!(
        h.alerts
            .claim_alert(&h.alerts.collapse_id("g1").unwrap(), 1, false),
        Err(AlertSkip::AlreadyAlerted),
        "别处读过的记成有意不响"
    );
}

/// 多端（X5）：「只更新角标」不提示；别的设备没在用（服务端没说过）时照常立即提示。
#[tokio::test(start_paused = true)]
async fn badge_only_never_alerts_and_no_attentive_device_alerts_at_once() {
    let mut h = harness_with_settings(
        true,
        in_memory_im_provider(),
        Arc::new(MultiDeviceRemote(MultiDeviceAlertPolicy::BadgeOnly)),
    );
    h.center.refresh_settings().await.unwrap();
    h.stores
        .conversations
        .save_one(&group("g1", "项目群"))
        .await
        .unwrap();
    h.reach.set_other_device_attentive(true);

    deliver(&h, vec![text("g1", 1, "ann", "只更新角标")]).await;
    tokio::time::sleep(Duration::from_millis(MULTI_DEVICE_HOLD_MS + 1)).await;
    let (presented, _) = drain(&mut h.events);
    assert!(presented.is_empty(), "{presented:?}");

    h.reach.set_other_device_attentive(false);
    deliver(&h, vec![text("g1", 2, "ann", "电脑空闲了")]).await;
    let (presented, _) = drain(&mut h.events);
    assert_eq!(presented.len(), 1, "{presented:?}");
    assert_eq!(presented[0].seq, 2);
}

/// 会话偏好：免打扰不提示；仅 @我 只提示点名的，点名带标记、走 @我 渠道；没有展示方的后台不提示。
#[tokio::test]
async fn conversation_preferences_and_reach_decide_whether_to_alert() {
    let mut h = harness_foreground();
    let mut muted = group("muted", "免打扰群");
    muted.is_muted = true;
    let mut mention_only = group("mention", "只看 @我");
    mention_only.is_mention_only = Some(true);
    h.stores.conversations.save_one(&muted).await.unwrap();
    h.stores
        .conversations
        .save_one(&mention_only)
        .await
        .unwrap();

    let mut mentioned = text("mention", 2, "ann", "看下这个");
    mentioned.mention_users.push("me".to_owned());
    deliver(
        &h,
        vec![
            text("muted", 1, "ann", "x"),
            text("mention", 1, "ann", "没点名"),
            mentioned,
        ],
    )
    .await;
    let (presented, _) = drain(&mut h.events);
    assert_eq!(presented.len(), 1, "{presented:?}");
    assert_eq!(presented[0].conversation_id, "mention");
    assert_eq!(presented[0].body, "[有人@你] ANN: 看下这个");
    assert_eq!(presented[0].channel, "mentions");

    h.reach.set(false);
    assert!(
        h.center
            .live_candidates(&[text("mention", 3, "ann", "x")], "me")
            .is_empty(),
        "提示归推送时不挑候选"
    );
}

/// 大群默认只提示 @我；显式开启了「全部消息通知」的照常提示。
#[tokio::test]
async fn large_groups_alert_only_mentions_unless_notify_all() {
    let mut h = harness_foreground();
    let mut large = group("large", "千人群");
    large.members_count = 5_000;
    h.stores.conversations.save_one(&large).await.unwrap();
    deliver(&h, vec![text("large", 1, "ann", "大家好")]).await;
    assert!(drain(&mut h.events).0.is_empty());

    h.center.apply_notify_all("large", true).await;
    assert!(notify_all(
        &h.stores.conversations.get("large").await.unwrap().unwrap()
    ));
    deliver(&h, vec![text("large", 2, "ann", "大家好")]).await;
    assert_eq!(drain(&mut h.events).0.len(), 1);
}

/// 后台（本进程能自己提示）：第一条响铃出系统通知；间隔内的吞并，到期补一次静默的尾部刷新，显示
/// 最新一条与正确计数。
#[tokio::test]
async fn the_background_gates_system_notifications_and_refreshes_the_tail() {
    let mut h = harness(true);
    h.stores
        .conversations
        .save_one(&group("g1", "项目群"))
        .await
        .unwrap();
    deliver(
        &h,
        vec![
            text("g1", 1, "ann", "第一条"),
            text("g1", 2, "ann", "第二条"),
        ],
    )
    .await;
    let (presented, _) = drain(&mut h.events);
    assert_eq!(presented.len(), 1);
    assert!(presented[0].sound);
    assert_eq!(presented[0].channel, "messages");
    assert_eq!((presented[0].seq, presented[0].count), (1, 1));

    let due = h.center.lock_state().slots["g1"]
        .tail_due_ms
        .expect("a tail refresh is scheduled");
    h.center.on_tail_due("g1".to_owned(), due).await;
    let (presented, _) = drain(&mut h.events);
    assert_eq!(presented.len(), 1);
    let tail = &presented[0];
    assert!(!tail.sound);
    assert!(!tail.vibrate);
    assert_eq!(tail.channel, "quiet");
    assert_eq!((tail.seq, tail.count), (2, 2));
    assert_eq!(
        (tail.title.as_str(), tail.body.as_str()),
        ("[2条] 项目群", "ANN: 第二条")
    );

    // 已经补过的到期不再算数。
    h.center.on_tail_due("g1".to_owned(), due).await;
    assert!(drain(&mut h.events).0.is_empty());
}

/// 会话读到了提示过的 seq：撤掉通知、关槽位；之后同一段的推送不再展示。
#[tokio::test]
async fn reading_the_conversation_clears_its_notification() {
    let mut h = harness(true);
    h.stores
        .conversations
        .save_one(&group("g1", "项目群"))
        .await
        .unwrap();
    deliver(&h, vec![text("g1", 5, "ann", "hi")]).await;
    let (presented, _) = drain(&mut h.events);
    let collapse_id = presented[0].collapse_id.clone();

    h.center.check_read(vec!["g1".to_owned()]).await;
    assert!(drain(&mut h.events).1.is_empty(), "还没读，不撤");

    h.stores
        .conversations
        .update_unread("g1", 0, 5)
        .await
        .unwrap();
    h.center.check_read(vec!["g1".to_owned()]).await;
    let (_, cleared) = drain(&mut h.events);
    assert_eq!(cleared, vec![vec![collapse_id.clone()]]);
    assert!(
        !h.center.lock_state().slots.contains_key("g1"),
        "读完的槽位不再留"
    );
    assert_eq!(
        h.alerts.claim_alert(&collapse_id, 5, false),
        Err(AlertSkip::Stale)
    );
}

/// 会话删了：推送通道展示过的通知也撤掉（像已读一样记进台账），之后同一段的推送不再展示（X7）。
#[tokio::test(start_paused = true)]
async fn deleting_a_conversation_withdraws_the_notification_the_push_showed() {
    let mut h = harness(true);
    let collapse_id = h.alerts.collapse_id("g1").unwrap();
    h.alerts.claim_alert(&collapse_id, 3, false).unwrap();

    h.center
        .bus
        .emit(SdkEvent::Conversation(ConversationEvent::Deleted {
            conversation_id: "g1".to_owned(),
        }));
    tokio::time::sleep(Duration::from_millis(10)).await;
    assert_eq!(drain(&mut h.events).1, vec![vec![collapse_id.clone()]]);
    assert_eq!(
        h.alerts.claim_alert(&collapse_id, 3, false),
        Err(AlertSkip::Stale)
    );

    // 没提示过的会话删了，不发撤回。
    h.center
        .bus
        .emit(SdkEvent::Conversation(ConversationEvent::Deleted {
            conversation_id: "g2".to_owned(),
        }));
    tokio::time::sleep(Duration::from_millis(10)).await;
    assert!(drain(&mut h.events).1.is_empty());
}

/// 展示着的那条被撤回：同一合并键静默替换成「撤回了一条消息」，计数减一；别的消息撤回不动它。
#[tokio::test]
async fn a_recall_replaces_the_shown_message_silently() {
    let mut h = harness_foreground();
    h.stores
        .conversations
        .save_one(&group("g1", "项目群"))
        .await
        .unwrap();
    deliver(
        &h,
        vec![text("g1", 1, "ann", "一"), text("g1", 2, "ann", "二")],
    )
    .await;
    let _ = drain(&mut h.events);
    let due = h.center.lock_state().slots["g1"]
        .tail_due_ms
        .expect("tail refresh for second message");
    h.center.on_tail_due("g1".to_owned(), due).await;
    let (presented, _) = drain(&mut h.events);
    assert_eq!(presented[0].count, 2);

    h.center.on_recalled("g1", "g1-1").await;
    assert!(drain(&mut h.events).0.is_empty(), "撤回的不是展示着的那条");

    h.center.on_recalled("g1", "g1-2").await;
    let (presented, _) = drain(&mut h.events);
    assert_eq!(presented.len(), 1);
    let replaced = &presented[0];
    assert_eq!(
        (replaced.title.as_str(), replaced.body.as_str()),
        ("项目群", "撤回了一条消息")
    );
    assert_eq!((replaced.seq, replaced.count), (2, 1));
    assert!(!replaced.sound);
    assert_eq!(replaced.channel, "quiet");
}

/// 推送已经展示过的那条，链路再到达时不再提示。
#[tokio::test]
async fn an_alert_the_push_already_showed_is_not_repeated() {
    let mut h = harness_foreground();
    let collapse_id = h.alerts.collapse_id("g1").unwrap();
    h.alerts.claim_alert(&collapse_id, 3, false).unwrap();
    deliver(&h, vec![text("g1", 3, "ann", "hi")]).await;
    assert!(drain(&mut h.events).0.is_empty());
    deliver(&h, vec![text("g1", 4, "ann", "hi")]).await;
    assert_eq!(drain(&mut h.events).0.len(), 1);
}

/// 收件箱里的个人通知（业务申请之类）：没有 seq 也提示，按消息各出一条通知（合并键与服务端同一规则），
/// 会话 id 为空、带业务给的 route；提示过的同一条推送不再响。
#[tokio::test]
async fn inbox_notices_alert_one_by_one_with_their_route() {
    use crate::domain::content::model::message_elem::NotificationElem;
    use flare_im_core_protocol::common::OfflinePushInfo;

    let notice = |id: &str| IMMessage {
        server_id: id.to_owned(),
        conversation_id: "inbox:me".to_owned(),
        sender_id: "integration".to_owned(),
        content: Some(Elem::Notification(NotificationElem {
            title: "新申请".to_owned(),
            body: "有一条新的申请".to_owned(),
            notification_type: "acme.request".to_owned(),
            data: Default::default(),
            target_user_ids: vec!["me".to_owned()],
            target_role_id: String::new(),
            notify_all: false,
            persistent: false,
            show_in_list: false,
            show_badge: true,
            play_sound: true,
        })),
        offline_push_info: Some(OfflinePushInfo {
            payload: "acme:requests".to_owned(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut h = harness(true);
    deliver(&h, vec![notice("n1"), notice("n2")]).await;
    let (presented, _) = drain(&mut h.events);
    assert_eq!(presented.len(), 2, "{presented:?}");
    for (shown, id) in presented.iter().zip(["n1", "n2"]) {
        assert_eq!(shown.conversation_id, "");
        assert_eq!(shown.message_id, id);
        assert_eq!(shown.seq, 0);
        assert_eq!(shown.title, "新申请");
        assert_eq!(shown.route.as_deref(), Some("acme:requests"));
        assert_eq!(
            shown.collapse_id,
            crate::runtime::notification::conversation_collapse_id("0", &format!("inbox:me#{id}"))
        );
        assert_eq!(
            h.alerts.claim_alert(&shown.collapse_id, 1, false),
            Err(AlertSkip::AlreadyAlerted)
        );
    }
    // 没有消息 ID 的认不出是哪一条，照旧不提示。
    deliver(&h, vec![notice("")]).await;
    assert!(drain(&mut h.events).0.is_empty());
}

/// 勿扰时段：普通消息静默送达（出通知不响），点名在放行时照常响。
#[tokio::test]
async fn quiet_hours_silence_ordinary_messages() {
    let mut h = harness_foreground();
    h.stores
        .conversations
        .save_one(&group("g1", "项目群"))
        .await
        .unwrap();
    h.center
        .commit_settings(UserNotificationSettings {
            // 全天、每天。
            quiet_hours: Some(QuietHours {
                start_minute: 0,
                end_minute: 0,
                weekdays: 0,
                allow_mentions: true,
            }),
            ..UserNotificationSettings::default()
        })
        .await;
    deliver(&h, vec![text("g1", 1, "ann", "hi")]).await;
    let (presented, _) = drain(&mut h.events);
    assert_eq!(presented.len(), 1);
    assert!(!presented[0].sound, "勿扰时段里不响");
    assert!(!presented[0].vibrate);
    assert_eq!(presented[0].channel, "quiet");
}

/// 预览设置为隐藏：通用标题与正文。
#[tokio::test]
async fn the_hidden_preview_shows_nothing_of_the_message() {
    let mut h = harness_foreground();
    h.stores
        .conversations
        .save_one(&group("g1", "项目群"))
        .await
        .unwrap();
    h.center
        .commit_settings(UserNotificationSettings {
            preview: NotificationPreview::Hidden,
            settings_version: 2,
            ..UserNotificationSettings::default()
        })
        .await;
    deliver(&h, vec![text("g1", 1, "ann", "机密")]).await;
    let (presented, _) = drain(&mut h.events);
    assert_eq!(
        (presented[0].title.as_str(), presented[0].body.as_str()),
        ("新消息", "你收到一条新消息")
    );
}

/// A late fetch or save reply cannot roll back the projection.
#[tokio::test]
async fn settings_never_go_back_to_an_older_version() {
    let h = harness(false);
    let newer = UserNotificationSettings {
        settings_version: 5,
        ..UserNotificationSettings::default()
    };
    let older = UserNotificationSettings {
        preview: NotificationPreview::Hidden,
        settings_version: 4,
        ..UserNotificationSettings::default()
    };
    h.center.commit_settings(newer.clone()).await;
    assert_eq!(h.center.commit_settings(older).await, newer);
    assert_eq!(
        h.center.settings().await.unwrap().freshness.local_version,
        Some(5)
    );
}

#[tokio::test]
async fn cold_settings_reads_return_while_the_link_fetch_is_pending() {
    use std::time::Duration;
    use tokio::sync::Semaphore;

    struct HeldFetch(Semaphore, Semaphore);

    #[async_trait::async_trait]
    impl NotificationSettingsRemote for HeldFetch {
        async fn fetch(&self) -> Result<UserNotificationSettings> {
            self.0.add_permits(1);
            self.1.acquire().await.unwrap().forget();
            Ok(UserNotificationSettings::default())
        }

        async fn update(
            &self,
            _: &UpdateUserNotificationSettingsRequest,
        ) -> Result<UserNotificationSettings> {
            panic!("a local read must not write remotely")
        }
    }

    let remote = Arc::new(HeldFetch(Semaphore::new(0), Semaphore::new(0)));
    let mut h = harness_with_settings(false, in_memory_im_provider(), remote.clone());
    h.center.bind_settings_scope("app", "alice");
    h.center.on_link_up(false);
    tokio::time::timeout(Duration::from_secs(1), remote.0.acquire())
        .await
        .unwrap()
        .unwrap()
        .forget();

    let settings = tokio::time::timeout(Duration::from_secs(1), h.center.settings())
        .await
        .unwrap()
        .unwrap();
    let alerts = tokio::time::timeout(Duration::from_secs(1), h.center.alert_preferences())
        .await
        .unwrap()
        .unwrap();
    assert!(settings.value.is_none());
    assert!(alerts.value.is_none());
    assert!(!settings.freshness.first_sync_complete);
    assert_eq!(alerts.freshness, settings.freshness);

    remote.1.add_permits(1);
    let update = tokio::time::timeout(Duration::from_secs(1), h.events.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        update,
        SdkEvent::Notification(NotificationEvent::SettingsUpdated {
            settings_version: 0
        })
    ));
    let read = h.center.settings().await.unwrap();
    assert!(read.value.is_some());
    assert!(read.freshness.first_sync_complete);
    assert_eq!(read.freshness.local_version, Some(0));
}

#[cfg(all(feature = "lifecycle-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn notification_settings_survive_offline_restart_and_stay_with_the_account() {
    use crate::sqlite_test_adapter::provider::{
        open_sqlite_store_provider, sqlite_database_url_from_path,
    };
    let base = std::env::temp_dir().join(format!("flare-notify-settings-{}", uuid::Uuid::new_v4()));
    tokio::fs::create_dir_all(&base).await.unwrap();
    let url = sqlite_database_url_from_path(&base.join("user.db"));
    let current = UserNotificationSettings {
        sound: false,
        vibration: false,
        preview: NotificationPreview::Hidden,
        quiet_hours: Some(QuietHours {
            start_minute: 1320,
            end_minute: 420,
            weekdays: 0,
            allow_mentions: true,
        }),
        settings_version: 6,
        ..Default::default()
    };
    {
        let stores = open_sqlite_store_provider(&url, None).await.unwrap();
        let started = harness_with_stores(false, stores);
        started.center.bind_settings_scope("app", "alice");
        started.center.commit_settings(current.clone()).await;
    }
    {
        let stores = open_sqlite_store_provider(&url, None).await.unwrap();
        let restored = harness_with_stores(false, stores.clone());
        restored.center.bind_settings_scope("app", "alice");
        let read = restored.center.settings().await.unwrap();
        assert_eq!(read.value.as_ref(), Some(&current));
        assert_eq!(read.freshness.local_version, Some(6));
        assert!(read.freshness.first_sync_complete);
        assert!(read.freshness.last_synced_at.is_some());
        assert!(restored.center.refresh_settings().await.is_err());
        let old = UserNotificationSettings {
            settings_version: 5,
            ..Default::default()
        };
        assert_eq!(restored.center.commit_settings(old).await, current);

        for (app, user) in [("app", "bob"), ("other-app", "alice")] {
            let other = harness_with_stores(false, stores.clone());
            other.center.bind_settings_scope(app, user);
            let read = other.center.settings().await.unwrap();
            assert!(read.value.is_none());
            assert!(!read.freshness.first_sync_complete);
        }
    }
    let _ = tokio::fs::remove_dir_all(base).await;
}

/// 角标只在数值变了时报，强制时照报；会话结束时撤掉全部通知、角标归零，只做一次。
#[tokio::test]
async fn badges_are_reported_on_change_and_the_session_end_clears_everything() {
    let mut h = harness_foreground();
    let badges = |events: &mut EventReceiver| {
        let mut counts = Vec::new();
        let mut all = 0;
        while let Ok(event) = events.try_recv() {
            match event {
                SdkEvent::Notification(NotificationEvent::Badge { count }) => counts.push(count),
                SdkEvent::Notification(NotificationEvent::Clear { all: true, .. }) => all += 1,
                _ => {}
            }
        }
        (counts, all)
    };
    h.center.publish_badge(3, false);
    h.center.publish_badge(3, false);
    h.center.publish_badge(3, true);
    h.center.publish_badge(4, false);
    assert_eq!(badges(&mut h.events), (vec![3, 3, 4], 0));

    h.center.end_session();
    h.center.end_session();
    assert_eq!(badges(&mut h.events), (vec![0], 1));
}

/// 规则输入：用户设置转成规则的偏好，越界的勿扰时段当作没有。
#[test]
fn user_settings_map_onto_rule_preferences() {
    let settings = UserNotificationSettings {
        quiet_hours: Some(QuietHours {
            start_minute: 1_320,
            end_minute: 420,
            weekdays: 0x1f,
            allow_mentions: true,
        }),
        preview: NotificationPreview::SenderOnly,
        multi_device: MultiDeviceAlertPolicy::Immediate,
        settings_version: 1,
        ..Default::default()
    };
    let prefs = user_prefs(Some(&settings));
    assert_eq!(
        prefs.quiet_hours,
        Some(QuietWindow {
            start_minute: 1_320,
            end_minute: 420,
            weekdays: 0x1f,
            allow_mentions: true,
        })
    );
    assert_eq!(prefs.preview, PreviewMode::SenderOnly);
    assert_eq!(prefs.multi_device, MultiDevicePolicy::Immediate);
    let broken = UserNotificationSettings {
        quiet_hours: Some(QuietHours {
            start_minute: 2_000,
            ..QuietHours::default()
        }),
        ..settings
    };
    assert_eq!(user_prefs(Some(&broken)).quiet_hours, None);
    assert_eq!(user_prefs(None), UserPrefs::default());
}

/// 提示等级与点名：通知类内容按标志分级；E2EE 密文说不清是否点名。
#[test]
fn alert_class_and_mentions_follow_the_server() {
    let mut message = text("g1", 1, "ann", "hi");
    assert_eq!(alert_class(&message), AlertClass::Normal);
    assert_eq!(mentioned(&message, "me"), Mentioned::No);
    message.mention_all = true;
    assert_eq!(mentioned(&message, "me"), Mentioned::Yes);
    message.mention_all = false;
    message.content = Some(Elem::Placeholder(
        crate::domain::content::model::message_elem::PlaceholderElem {
            reason: E2EE_PLACEHOLDER_REASON.to_owned(),
            payload: vec![],
            fallback_text: String::new(),
            metadata: Default::default(),
        },
    ));
    assert_eq!(mentioned(&message, "me"), Mentioned::Unknown);
    let notice = |play_sound, show_badge| {
        let mut message = text("g1", 1, "ann", "");
        message.content = Some(Elem::Notification(
            crate::domain::content::model::message_elem::NotificationElem {
                title: String::new(),
                body: String::new(),
                notification_type: "x".into(),
                data: Default::default(),
                target_user_ids: vec![],
                target_role_id: String::new(),
                notify_all: false,
                persistent: true,
                show_in_list: false,
                show_badge,
                play_sound,
            },
        ));
        message
    };
    assert_eq!(alert_class(&notice(true, false)), AlertClass::Normal);
    assert_eq!(alert_class(&notice(false, true)), AlertClass::Silent);
    assert_eq!(alert_class(&notice(false, false)), AlertClass::None);
}

/// Bug 1-A: 聚焦抑制只在应用处于前台时生效。切到后台后即使宿主的 focus 仍停在当前会话，
/// 实时消息、尾部刷新和远程推送也必须照常产出系统通知；回到前台后聚焦会话重新静默（S1），
/// 前台失焦恢复通知（S2）。
#[tokio::test]
async fn background_does_not_silence_focused_conversation_and_tail_refreshes() {
    let mut h = harness_foreground();
    h.stores
        .conversations
        .save_one(&group("g3", "焦点会话"))
        .await
        .unwrap();
    let focus = Arc::new(NotificationHost::default());
    focus.set_focus(Some("g3".to_owned()));
    h.center.adopt_host(focus.clone());

    // S1: 前台聚焦会话静默。
    deliver(&h, vec![text("g3", 1, "bob", "前台聚焦")]).await;
    assert!(
        drain(&mut h.events).0.is_empty(),
        "S1: foreground focused conversation stays silent"
    );

    // 切后台但 focus 仍停留在 g3：不得误静音，且尾部刷新照常送出。
    h.reach.set_foreground(false);
    deliver(
        &h,
        vec![
            text("g3", 2, "bob", "后台第一条"),
            text("g3", 3, "bob", "后台第二条"),
        ],
    )
    .await;
    let (presented, _) = drain(&mut h.events);
    assert_eq!(
        presented.len(),
        1,
        "background must alert focused conversation: {presented:?}"
    );
    assert_eq!(presented[0].conversation_id, "g3");
    assert_eq!(presented[0].seq, 2);
    assert!(presented[0].sound && presented[0].vibrate);
    assert_eq!(presented[0].channel, "messages");

    let due = h.center.lock_state().slots["g3"]
        .tail_due_ms
        .expect("background burst schedules tail refresh");
    h.center.on_tail_due("g3".to_owned(), due).await;
    let (presented, _) = drain(&mut h.events);
    assert_eq!(
        presented.len(),
        1,
        "background tail refresh must not be silenced by stale focus"
    );
    assert_eq!((presented[0].seq, presented[0].count), (3, 2));
    assert!(!presented[0].sound);

    // 后台收到同会话远程推送同样不受前台焦点抑制。
    let mut remote = NotificationPresentation {
        collapse_id: h.alerts.collapse_id("g3").unwrap(),
        thread_id: h.alerts.collapse_id("g3").unwrap(),
        conversation_id: "g3".to_owned(),
        message_id: "g3-4".to_owned(),
        seq: 4,
        title: "焦点会话".to_owned(),
        body: "BOB: 远程".to_owned(),
        count: 1,
        sound: true,
        vibrate: true,
        channel: "messages".to_owned(),
        route: None,
    };
    assert!(
        h.center.route_remote_presentation(&mut remote).await,
        "remote push in background must not be silenced by foreground focus"
    );

    // 回到前台后，聚焦会话再次静默（S1），失焦后恢复提醒（S2）。
    h.reach.set_foreground(true);
    h.center.on_foreground().await;
    let _ = drain(&mut h.events);
    deliver(&h, vec![text("g3", 5, "bob", "回前台仍聚焦")]).await;
    assert!(
        drain(&mut h.events).0.is_empty(),
        "S1: returning to foreground silences focused conversation again"
    );

    focus.set_focus(None);
    deliver(&h, vec![text("g3", 6, "bob", "前台失焦")]).await;
    let (presented, _) = drain(&mut h.events);
    assert_eq!(presented.len(), 1, "S2: foreground unfocus restores alert");
    assert_eq!(presented[0].seq, 6);
}

/// Bug 1-B: iOS 短后台保活窗口与 AlertLedger 去重闭环。
/// 窗口内（background_presenter=true）来消息产出本地系统通知并记入 AlertLedger；
/// Park 交接时同条消息若触发远程推送必须被 AlertLedger 拦截；
/// 窗口到期（background_presenter=false）后来消息不再本地展示。
#[tokio::test]
async fn ios_short_background_window_presents_dedups_and_stops_after_expiry() {
    use crate::runtime::link::reach::{DeviceReach, ReachProfile};

    let stores = in_memory_im_provider();
    stores
        .conversations
        .save_one(&group("g1", "项目群"))
        .await
        .unwrap();
    let reach = Arc::new(DeviceReach::new(ReachProfile::for_platform("ios")));
    let alerts = Arc::new(AlertLedger::new());
    alerts.scope("0");
    let bus = EventBus::new();
    let mut events = bus.subscribe_filter(EventFilter::Kind(SdkEventKind::Notification));
    let center = NotifyCenter::start(NotifyCenterParts {
        clock: &crate::runtime::executor::PlatformClock,
        tasks: &crate::runtime::executor::PlatformTasks,
        #[cfg(not(target_arch = "wasm32"))]
        snapshot_files: &crate::infrastructure::platform::files::atomic_file::AtomicSnapshotFiles,
        bus,
        stores: stores.store_ports(),
        reach: reach.clone(),
        alerts: alerts.clone(),
        settings_remote: Arc::new(Offline),
        locale: Some("zh-CN".to_owned()),
        previews: Arc::new(
            crate::application::commands::notification::NotificationHandlerRegistry::new(),
        ),
        device_id: "ios-device".to_owned(),
    });
    let focus = Arc::new(NotificationHost::default());
    focus.set_focus(Some("g1".to_owned()));
    center.adopt_host(focus);

    // 进入短后台保活窗口：宿主已启用本地通知展示器，切后台后即使停留在聚焦会话也产出系统通知。
    reach.set_background_presenter(true);
    reach.set_foreground(false);
    assert!(reach.presents_locally());
    assert!(reach.confirms_deliveries());

    let c1 = center.live_candidates(&[text("g1", 10, "ann", "短后台消息")], "me");
    center.present_live(c1, "me").await;
    let (presented, _) = drain(&mut events);
    assert_eq!(presented.len(), 1, "short background window must alert locally");
    assert!(presented[0].sound);
    assert_eq!(presented[0].seq, 10);

    // Park 交接期间同一条消息若补推远程通知，AlertLedger 必须判重拦截。
    let collapse_id = alerts.collapse_id("g1").unwrap();
    assert_eq!(
        alerts.claim_alert(&collapse_id, 10, false),
        Err(AlertSkip::AlreadyAlerted)
    );

    // 窗口到期，宿主卸下展示器触发 Park：后续到达的消息不再本地展示，也不确认送达。
    reach.set_background_presenter(false);
    assert!(!reach.presents_locally());
    assert!(!reach.confirms_deliveries());
    let c2 = center.live_candidates(&[text("g1", 11, "ann", "到期后消息")], "me");
    assert!(c2.is_empty(), "after window expiry no local presentation");
    center.present_live(c2, "me").await;
    assert!(drain(&mut events).0.is_empty());
}
