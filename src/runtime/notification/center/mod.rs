//! NotifyCenter：链路在线时唯一的提示决策点。
//!
//! 实时到达的每条消息（同步拉回的不算）在这里决定提示与否、怎么提示：
//!
//! 1. 本人发的、前台正在看的那个会话里的，不提示；
//! 2. 按规则 crate 决策：提示等级、是否点名、会话偏好（免打扰、仅 @我、大群）、用户设置（勿扰时段）；
//! 3. 前台在别的页面：应用内横幅，不过闸门，但按会话合并（同一会话一条，带条数），响铃按会话的
//!    响铃阶梯限频（与闸门同一套阶梯，见 `in_app_ring`）；
//!    后台且本进程能自己提示（桌面、Web、接上了后台展示方的手机）：系统通知，过闸门（一个会话一条
//!    通知、响铃阶梯、设备预算、摘要）；后台而提示归推送（手机没有后台展示方、iOS 已托管）：不提示，
//!    服务端推送。
//!
//! 结论以 `notification.present` 交给宿主；之后修正已经发出的通知：会话读了撤掉（`notification.clear`），
//! 展示着的消息被撤回就静默替换成「撤回了一条消息」，回到前台时撤掉已读会话的系统通知；未读总数变化时
//! 报角标（`notification.badge`）。
//!
//! 推送通道在服务端跑同一套规则，两边用同一个合并键；本进程提示过的都记进提示台账，同一条的推送再到达
//! 时不再响。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use arc_swap::ArcSwap;
use flare_im_notify_rules::text::Lang;
use flare_im_notify_rules::{
    AlertClass, ConversationKind, ConversationPrefs, ConversationTag, DecideInput, Decision,
    DeviceState, DueAction, Gate, GateInput, Mentioned, MultiDevicePolicy, PreviewMode,
    QuietHours as QuietWindow, SlotAction, SlotState, Tier, UserPrefs, decide,
};

use super::local_time::local_minute_of_week;
use super::{AlertLedger, alert_scope};
use crate::application::commands::notification::alert::render::{AlertCopy, MessageFacts};
use crate::application::queries::people::names::{NameBook, NameRequest};
use crate::domain::content::model::message_elem::Elem;
use crate::domain::conversation::is_user_inbox;
use crate::domain::conversation::model::ConversationType;
use crate::domain::link::port::{Clock, timeout};
#[cfg(not(target_arch = "wasm32"))]
use crate::domain::notification::port::SnapshotFiles;
use crate::domain::notification::{
    MultiDeviceAlertPolicy, NotificationPresentation, NotificationPreview,
    NotificationSettingsRemote, UpdateUserNotificationSettingsRequest, UserNotificationSettings,
    UserSettingsChange,
};
use crate::domain::session::port::{TaskHandle, TaskSpawner};
use crate::domain::transaction::StorePorts;
use crate::domain::{Conversation, IMMessage, notify_all, total_unread};
use crate::domain::{DisplayName, member_nicknames_apply, resolve_person_name};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::events::port::EventPublisher;
use crate::events::{
    ConversationEvent, EventBus, EventFilter, MessageEvent, MessageEventType, NotificationEvent,
    SdkEvent, SdkEventKind, SdkEventType, SyncNotify,
};
use crate::extension::encryption::E2EE_PLACEHOLDER_REASON;
use in_app_ring::InAppRing;

/// 摘要通知的合并键：每台设备一条，与会话的合并键（`c:` 开头）不会撞。
pub(crate) const DIGEST_COLLAPSE_ID: &str = "d:digest";
/// 超过这么多成员的群默认只提示 @我，显式开启「全部消息通知」的除外（与服务端的默认成员上限一致）。
const LARGE_GROUP_MEMBERS: u32 = 1_000;
/// 未读总数变化后等多久再报角标：一批消息落库引起的一串变化只报一次。
const BADGE_DEBOUNCE: Duration = Duration::from_millis(300);
/// 读会话列表（角标、回前台对账）的时限。
const LIST_CAP: Duration = Duration::from_secs(2);
/// 内存里最多跟踪多少个会话的通知状态；再多就丢最久没碰过、手上没有通知的那个。
const MAX_SLOTS: usize = 512;

/// 一条提示展示在哪里。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AlertSurface {
    /// 系统通知（应用在后台，本进程能自己提示）。
    System,
    /// 应用内横幅（应用在前台）。
    InApp,
}

impl AlertSurface {
    fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::InApp => "inApp",
        }
    }
}

/// 本进程此刻能不能自己提示、在哪里提示：由链路的可达状态回答。
pub(crate) trait AlertReach: Send + Sync {
    /// `None`：此刻提示归推送通道（手机在后台而没有后台展示方，或链路已托管）。
    fn alert_surface(&self) -> Option<AlertSurface>;
    /// 多端策略要不要生效：同一用户别的设备在用，而这台设备自己没在用。
    fn other_device_attentive(&self) -> bool;
    /// 补拉到的消息要不要提醒：后台出系统通知，而且提醒不归推送。
    fn catch_up_alerts(&self) -> bool;
}

/// 宿主告诉核心的、跨登录保留的事实：正在看哪个会话，后台有没有展示方，与通知扩展共用哪个目录；
/// 外加触达诊断要的三项提醒统计。
#[derive(Default)]
pub struct NotificationHost {
    focus: Mutex<Option<String>>,
    background_presenter: AtomicBool,
    // shortcut: 三项统计只在内存、只算本进程启动以来，进程重启就归零；要跨重启时再落盘（K6）。
    /// 最近一次系统通知（Unix 毫秒，0 为没有）。
    last_alert_ms: AtomicU64,
    /// 最近一次远程推送进来（Unix 毫秒，0 为没有）。
    last_remote_push_ms: AtomicU64,
    /// 补拉补出的提醒条数。
    catch_up_alerts: AtomicU32,
    /// 与 iOS 通知扩展共用的目录（App Group 容器）：通知快照写在这里，扩展的回执日志也在这里。
    #[cfg(not(target_arch = "wasm32"))]
    snapshot_directory: Mutex<Option<std::path::PathBuf>>,
}

impl NotificationHost {
    fn focus_slot(&self) -> MutexGuard<'_, Option<String>> {
        self.focus
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// 正在看的会话；空白当作没有。
    pub fn set_focus(&self, conversation_id: Option<String>) {
        *self.focus_slot() = conversation_id
            .map(|id| id.trim().to_owned())
            .filter(|id| !id.is_empty());
    }

    pub fn focus(&self) -> Option<String> {
        self.focus_slot().clone()
    }

    fn is_focused(&self, conversation_id: &str) -> bool {
        self.focus_slot().as_deref() == Some(conversation_id)
    }

    pub fn set_background_presenter(&self, attached: bool) {
        self.background_presenter.store(attached, Ordering::Release);
    }

    pub fn background_presenter(&self) -> bool {
        self.background_presenter.load(Ordering::Acquire)
    }

    pub(crate) fn note_system_alert(&self, now_ms: u64) {
        self.last_alert_ms.store(now_ms, Ordering::Release);
    }

    pub(crate) fn note_remote_push(&self, now_ms: u64) {
        self.last_remote_push_ms.store(now_ms, Ordering::Release);
    }

    pub(crate) fn note_catch_up_alerts(&self, count: usize) {
        self.catch_up_alerts
            .fetch_add(u32::try_from(count).unwrap_or(u32::MAX), Ordering::AcqRel);
    }

    /// 本进程最近一次系统通知、最近一次远程推送（没有为 `None`）与补提醒条数。
    pub(crate) fn alert_stats(&self) -> (Option<u64>, Option<u64>, u32) {
        let at = |slot: &AtomicU64| Some(slot.load(Ordering::Acquire)).filter(|ms| *ms > 0);
        (
            at(&self.last_alert_ms),
            at(&self.last_remote_push_ms),
            self.catch_up_alerts.load(Ordering::Acquire),
        )
    }

    /// 与通知扩展共用的目录；`None` 不再写快照（已有的文件不动）。
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_snapshot_directory(&self, directory: Option<std::path::PathBuf>) {
        *self
            .snapshot_directory
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = directory;
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn snapshot_directory(&self) -> Option<std::path::PathBuf> {
        self.snapshot_directory
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

/// 建 NotifyCenter 要的东西。
pub(crate) struct NotifyCenterParts {
    pub clock: &'static dyn Clock,
    pub tasks: &'static dyn TaskSpawner,
    #[cfg(not(target_arch = "wasm32"))]
    pub snapshot_files: &'static dyn SnapshotFiles,
    pub bus: EventBus,
    pub stores: StorePorts,
    pub reach: Arc<dyn AlertReach>,
    pub alerts: Arc<AlertLedger>,
    /// 用户级通知设置的远端读写。
    pub settings_remote: Arc<dyn NotificationSettingsRemote>,
    /// 应用的界面语言（BCP 47）；没给时用中文。
    pub locale: Option<String>,
    /// 扩展为自己的通知类型登记的提示文案。
    pub previews: Arc<crate::application::commands::notification::NotificationHandlerRegistry>,
}

/// 一条进了决策、要提示的消息。
#[derive(Clone)]
struct Candidate {
    message: IMMessage,
    tier: Tier,
    /// 点名到了接收者（含 @所有人）。
    mentioned: bool,
    urgent: bool,
    kind: ConversationKind,
}

/// 宿主眼下展示着的那条通知。
#[derive(Debug, Clone)]
struct Shown {
    seq: u64,
    message_id: String,
    /// 不带条数的标题；通用标题时为 `None`。撤回替换沿用它。
    title: Option<String>,
    count: u32,
    surface: AlertSurface,
}

/// 一个会话在这台设备上的通知状态。
struct Slot {
    collapse_id: String,
    kind: ConversationKind,
    tag: ConversationTag,
    gate: SlotState,
    /// 本中心在这个会话里见过的最大 seq：已读游标越过它，会话就算读完了。
    max_seq: u64,
    /// 闸门吞并、还没展示的最新一条：尾部刷新用它出文案。
    latest: Option<Box<Candidate>>,
    /// 已登记的尾部刷新时刻。
    tail_due_ms: Option<i64>,
    shown: Option<Shown>,
    /// 应用内横幅打开以来代表的消息数。
    in_app_count: u32,
    /// 前台的响铃阶梯；会话被读、被打开时从头算。
    in_app_ring: InAppRing,
    touched_ms: i64,
}

impl Slot {
    fn idle(&self) -> bool {
        self.shown.is_none()
            && self.tail_due_ms.is_none()
            && self.in_app_count == 0
            && !self.gate.is_open()
    }
}

struct CenterState {
    device: DeviceState,
    slots: HashMap<String, Slot>,
    last_in_app_ring_ms: i64,
    /// 当前用户：名字投影排除自己时用（尾部刷新时手上没有别的来源）。
    user_id: String,
    /// 摘要通知展示着：回到前台时撤掉。
    digest_shown: bool,
}

impl Default for CenterState {
    fn default() -> Self {
        Self {
            device: DeviceState::default(),
            slots: HashMap::new(),
            last_in_app_ring_ms: i64::MIN,
            user_id: String::new(),
            digest_shown: false,
        }
    }
}

#[derive(Default)]
struct BadgeState {
    scheduled: bool,
    force: bool,
    last: Option<u32>,
}

/// 决策之后、出文案之前的一次展示。
enum Order {
    Message {
        candidate: Box<Candidate>,
        collapse_id: String,
        count: u32,
        loud: bool,
        surface: AlertSurface,
        /// 替换展示着的那条（尾部刷新）：台账里相同的 seq 也放行。
        replace: bool,
    },
    Digest {
        conversations: u32,
        messages: u32,
    },
}

/// 链路在线时的提示决策点，属于一个登录会话（与提示台账同生命周期）。
pub(crate) struct NotifyCenter {
    clock: &'static dyn Clock,
    tasks: &'static dyn TaskSpawner,
    #[cfg(not(target_arch = "wasm32"))]
    snapshot_files: &'static dyn SnapshotFiles,
    me: Weak<NotifyCenter>,
    bus: EventBus,
    stores: StorePorts,
    reach: Arc<dyn AlertReach>,
    alerts: Arc<AlertLedger>,
    settings_remote: Arc<dyn NotificationSettingsRemote>,
    lang: Lang,
    previews: Arc<crate::application::commands::notification::NotificationHandlerRegistry>,
    gate: Gate,
    host: ArcSwap<NotificationHost>,
    state: Mutex<CenterState>,
    settings: Mutex<Option<crate::domain::timeline::model::ReadResult<UserNotificationSettings>>>,
    settings_scope: std::sync::OnceLock<String>,
    settings_io: tokio::sync::Mutex<()>,
    /// 设置页「提醒」三组的乐观保存（alert_store.rs）。
    pub(super) alert_store: super::AlertStore,
    badge: Mutex<BadgeState>,
    watcher: Mutex<Option<Box<dyn TaskHandle>>>,
    /// 会话已结束（登出、断开）：撤掉全部通知只做一次。
    ended: AtomicBool,
    /// 给 iOS 通知扩展的通知快照（浏览器里没有）。
    #[cfg(not(target_arch = "wasm32"))]
    snapshot: snapshot::SnapshotSlot,
}

#[async_trait::async_trait]
impl crate::domain::notification::port::LiveNotificationSink for NotifyCenter {
    fn on_user_settings_changed(&self, changed: UserSettingsChange) {
        self.on_user_settings_changed(changed);
    }

    fn live_candidates(&self, messages: &[IMMessage], user_id: &str) -> Vec<IMMessage> {
        self.live_candidates(messages, user_id)
    }

    async fn present_live(&self, messages: Vec<IMMessage>, user_id: &str) {
        self.present_live(messages, user_id).await;
    }

    fn catch_up_candidates(&self, messages: &[IMMessage], user_id: &str) -> Vec<IMMessage> {
        self.catch_up_candidates(messages, user_id)
    }

    async fn present_catch_up(&self, messages: Vec<IMMessage>, user_id: &str) {
        self.present_catch_up(messages, user_id).await;
    }
}

impl Drop for NotifyCenter {
    fn drop(&mut self) {
        if let Some(watcher) = self
            .watcher
            .get_mut()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
        {
            watcher.abort();
        }
    }
}

impl NotifyCenter {
    /// 建好并开始盯着会话与撤回事件（已读修正、撤回替换、角标）。
    pub(crate) fn start(parts: NotifyCenterParts) -> Arc<Self> {
        let NotifyCenterParts {
            clock,
            tasks,
            #[cfg(not(target_arch = "wasm32"))]
            snapshot_files,
            bus,
            stores,
            reach,
            alerts,
            settings_remote,
            locale,
            previews,
        } = parts;
        let center = Arc::new_cyclic(|me| Self {
            clock,
            tasks,
            #[cfg(not(target_arch = "wasm32"))]
            snapshot_files,
            me: me.clone(),
            bus,
            stores,
            reach,
            alerts,
            settings_remote,
            lang: Lang::from_locale(locale.as_deref().unwrap_or_default()),
            previews,
            gate: Gate::default(),
            host: ArcSwap::from_pointee(NotificationHost::default()),
            state: Mutex::new(CenterState::default()),
            settings: Mutex::new(None),
            settings_scope: std::sync::OnceLock::new(),
            settings_io: tokio::sync::Mutex::new(()),
            alert_store: Default::default(),
            badge: Mutex::new(BadgeState::default()),
            watcher: Mutex::new(None),
            ended: AtomicBool::new(false),
            #[cfg(not(target_arch = "wasm32"))]
            snapshot: snapshot::SnapshotSlot::new(locale.as_deref()),
        });
        center.start_watcher();
        #[cfg(not(target_arch = "wasm32"))]
        center.start_snapshot_watcher();
        center
    }

    /// 这一个登录会话属于谁（准备好、建连开始时各报一次）：通知快照按它写。
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn attach_session(&self, _user_id: &str, _app_id: &str) {}

    /// 通知快照：浏览器里没有通知扩展，什么都不做。
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn snapshot_changed(&self) {}

    /// 用客户端那份宿主事实（正在看的会话、后台展示方）：它跨登录保留，引擎每次登录新建。
    pub(crate) fn adopt_host(&self, host: Arc<NotificationHost>) {
        self.host.store(host);
    }

    fn lock_state(&self) -> MutexGuard<'_, CenterState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// 会话已结束（登出、断开）：之后到期的定时、晚到的事件一律不再出通知、不再报角标。
    fn ended(&self) -> bool {
        self.ended.load(Ordering::Acquire)
    }

    fn cached_settings(&self) -> Option<UserNotificationSettings> {
        self.settings_projection().map(|read| read.value)
    }

    fn settings_projection(
        &self,
    ) -> Option<crate::domain::timeline::model::ReadResult<UserNotificationSettings>> {
        self.settings
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

/// 一条实时到达的消息值不值得进决策：别人发的、指向一个会话与一个 seq、没被撤回或删除。
fn alertable(message: &IMMessage, user_id: &str) -> bool {
    !user_id.is_empty()
        && !message.sender_id.is_empty()
        && message.sender_id != user_id
        && !message.conversation_id.trim().is_empty()
        && (message.conversation_seq > 0 || inbox_notice(message))
        && !message.is_recalled
        && message.status != flare_im_core_protocol::common::MessageStatus::Deleted
}

/// 用户收件箱里的个人通知：没有 seq，按服务端消息 ID 认。
fn inbox_notice(message: &IMMessage) -> bool {
    is_user_inbox(&message.conversation_id)
        && !message.server_id.trim().is_empty()
        && matches!(message.content, Some(Elem::Notification(_)))
}

/// 消息的通知状态（合并键、闸门槽位、阶梯）按哪个键记：会话；收件箱按消息（见 [`alert_scope`]）。
fn scope_of(message: &IMMessage) -> String {
    alert_scope(&message.conversation_id, &message.server_id).into_owned()
}

/// 点击目标：业务经 `offline_push_info.payload` 给的不透明 route，引擎不解析。
fn route_of(message: &IMMessage) -> Option<String> {
    message
        .offline_push_info
        .as_ref()
        .map(|info| info.payload.trim())
        .filter(|route| !route.is_empty())
        .map(str::to_owned)
}

/// 提示等级，与服务端分类器相同：通知类内容要响铃的是普通消息，只计角标或只进列表的是静默更新，
/// 三者皆无不提示；其余内容一律普通。
fn alert_class(message: &IMMessage) -> AlertClass {
    match message.content.as_ref() {
        Some(Elem::Notification(notice)) => {
            if notice.play_sound {
                AlertClass::Normal
            } else if !(notice.title.trim().is_empty()
                && notice.body.trim().is_empty()
                && !notice.show_in_list
                && !notice.show_badge)
            {
                AlertClass::Silent
            } else {
                AlertClass::None
            }
        }
        _ => AlertClass::Normal,
    }
}

/// 是否点名到这个用户。内容还没解开（E2EE 密文、解码失败）时说不清。
fn mentioned(message: &IMMessage, user_id: &str) -> Mentioned {
    if message.mention_all || message.mention_users.iter().any(|id| id == user_id) {
        return Mentioned::Yes;
    }
    match message.content.as_ref() {
        None => Mentioned::Unknown,
        Some(Elem::Placeholder(placeholder)) if placeholder.reason == E2EE_PLACEHOLDER_REASON => {
            Mentioned::Unknown
        }
        Some(_) => Mentioned::No,
    }
}

/// 会话偏好：免打扰、仅 @我；大群没显式开启「全部消息通知」时也只提示 @我。本地没有这个会话时放行。
fn conversation_prefs(summary: Option<&Conversation>) -> ConversationPrefs {
    let Some(conversation) = summary else {
        return ConversationPrefs::default();
    };
    let large_group = conversation.conversation_type == ConversationType::Group
        && conversation.members_count > LARGE_GROUP_MEMBERS
        && !notify_all(conversation);
    ConversationPrefs {
        muted: conversation.is_muted,
        mention_only: conversation.is_mention_only.unwrap_or(false) || large_group,
    }
}

/// 用户级设置转成规则的输入。没读到设置时用默认值（放行）；越界的勿扰时段当作没有。
fn user_prefs(settings: Option<&UserNotificationSettings>) -> UserPrefs {
    let Some(settings) = settings else {
        return UserPrefs::default();
    };
    let quiet_hours = settings
        .quiet_hours
        .filter(|quiet_hours| quiet_hours.is_valid())
        .map(|quiet_hours| QuietWindow {
            start_minute: quiet_hours.start_minute as u16,
            end_minute: quiet_hours.end_minute as u16,
            weekdays: quiet_hours.weekdays as u8,
            allow_mentions: quiet_hours.allow_mentions,
        });
    UserPrefs {
        sound: settings.sound,
        vibration: settings.vibration,
        quiet_hours,
        preview: match settings.preview {
            NotificationPreview::Full => PreviewMode::Full,
            NotificationPreview::SenderOnly => PreviewMode::SenderOnly,
            NotificationPreview::Hidden => PreviewMode::Hidden,
        },
        multi_device: match settings.multi_device {
            MultiDeviceAlertPolicy::Delay => MultiDevicePolicy::Delay,
            MultiDeviceAlertPolicy::Immediate => MultiDevicePolicy::Immediate,
            MultiDeviceAlertPolicy::BadgeOnly => MultiDevicePolicy::BadgeOnly,
        },
    }
}

fn conversation_type_of(summary: Option<&Conversation>, message: &IMMessage) -> ConversationType {
    summary
        .map(|conversation| conversation.conversation_type)
        .filter(|kind| *kind != ConversationType::Unspecified)
        .unwrap_or(message.conversation_type)
}

/// 用哪条响铃阶梯：多人会话（群、频道、广播）用群的，其余按单聊。
fn conversation_kind(conversation_type: ConversationType) -> ConversationKind {
    match conversation_type {
        ConversationType::Group | ConversationType::Channel | ConversationType::Broadcast => {
            ConversationKind::Group
        }
        _ => ConversationKind::Direct,
    }
}

/// 静默刷新只进通知中心。正常提醒的渠道独立于用户的声音和振动偏好。
fn channel(candidate: &Candidate, loud: bool) -> &'static str {
    if !loud {
        "quiet"
    } else if candidate.urgent {
        "urgent"
    } else if candidate.mentioned {
        "mentions"
    } else {
        "messages"
    }
}

/// 会话标题：本地投影出的标题；本地还没有这个会话时，单聊用发送者的名字。
fn conversation_title(
    book: &NameBook,
    summary: Option<&Conversation>,
    message: &IMMessage,
    user_id: &str,
    lang: Lang,
) -> Option<String> {
    match summary {
        Some(summary) => display_text(&book.conversation_title(summary, user_id), lang),
        None if message.conversation_type == ConversationType::Single => {
            let candidates = book.candidates(
                &message.conversation_id,
                &message.sender_id,
                "",
                &message.sender_name,
            );
            display_text(
                &resolve_person_name(&message.sender_id, &candidates, None),
                lang,
            )
        }
        None => None,
    }
}

/// 群里的发送者显示名（会话内昵称、备注、资料名、消息快照）；都没有时为 `None`。
fn sender_name(
    book: &NameBook,
    summary: Option<&Conversation>,
    message: &IMMessage,
    conversation_type: ConversationType,
) -> Option<String> {
    let row_nickname = summary
        .and_then(|conversation| {
            conversation
                .member_preview
                .iter()
                .chain(conversation.participants.iter())
                .find(|member| member.user_id == message.sender_id)
        })
        .map(|member| member.nickname.as_str())
        .unwrap_or_default();
    book.person(
        &message.conversation_id,
        conversation_type,
        &message.sender_id,
        row_nickname,
        &message.sender_name,
    )
    .text()
    .map(str::to_owned)
}

/// 名字的文字：有名字用名字，无名群用成员名拼接，其余没有文字。
fn display_text(name: &DisplayName, lang: Lang) -> Option<String> {
    match name {
        DisplayName::Named { text, .. } => Some(text.clone()),
        DisplayName::Members { names, .. } if !names.is_empty() => Some(names.join(match lang {
            Lang::Zh => "、",
            Lang::En => ", ",
        })),
        _ => None,
    }
}

fn badge_of(conversations: &[Conversation]) -> u32 {
    u32::try_from(total_unread(conversations)).unwrap_or(u32::MAX)
}

mod catch_up;
mod corrections;
mod in_app_ring;
mod presentation;
mod settings;
#[cfg(not(target_arch = "wasm32"))]
mod snapshot;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../../tests/unit/runtime/notification/center/tests.rs"]
mod tests;

/// The language a [`crate::domain::notification::port::NotificationPreviewProvider`] renders for.
fn language_code(lang: Lang) -> &'static str {
    match lang {
        Lang::Zh => "zh",
        Lang::En => "en",
    }
}
