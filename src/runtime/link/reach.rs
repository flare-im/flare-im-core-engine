//! 设备可达状态：这台设备此刻由谁负责把新消息提示给用户。
//!
//! 服务端不再把「帧写进了套接字」当成「送到了」：每条需要提示的下行帧都要等设备确认，等不到就在秒级
//! 内转给推送通道。所以引擎确认一条消息，就是在承诺「这条由我提示」；自己提示不了的时候（手机进了
//! 后台、链路已交给推送通道）必须不确认，让推送去提示。提示不了这件事设备自己最清楚，所以它直接
//! 报给服务端（`DEFERRED`），服务端就不必每条消息都等到确认超时才去推送。
//!
//! 这里只放各处共用的事实与判定：平台进后台后的做法、宿主最近报的前后台、后台展示方接没接上、托管
//! 交接走到哪一步、用户最近一次操作，以及由它们得出的设备状态与注意力；再加触达计划的事实（平台的
//! 常驻开关、服务、省电，推送可不可用，策略允不允许常驻）。何时上报、何时托管由链路状态机决定。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::time::Duration;

use arc_swap::ArcSwap;
use tokio::sync::Notify;

use crate::domain::link::model::{DeviceLinkState, ReachFacts, ReachInput, ReachLevel, ReachPlan};
use crate::domain::link::policy::reach_plan;
use crate::runtime::notification::AlertReach;

/// 应用进后台后链路怎么办。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BackgroundMode {
    /// 保留链路（Android、鸿蒙、桌面、Web）：进程还活着时照常收消息。报 `STANDBY` 还是 `DEFERRED`
    /// 看本进程在后台能不能自己提示，见 [`DeviceReach::background_state`]。
    Standby,
    /// 托管（iOS）：系统给一段短后台执行宽限后挂起进程。宿主接上后台展示方（持有短后台宽限）时，
    /// 进后台先保持链路并报 `STANDBY` 由本进程出本地系统通知与角标；宿主卸下后台展示方（系统宽限
    /// 即将到期）或进后台时未接上展示方时，才把提示交给推送通道并主动关掉链路。
    Park,
}

/// 一个平台的可达特征。平台取 CONNECT 里报的那个值（`ios` / `android` / `harmonyos` / `pc` / `web`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ReachProfile {
    pub background: BackgroundMode,
    /// 手机系统：进了后台的进程随时被冻结或回收，那之后的提示靠推送通道。所以后台里没接上后台
    /// 展示方时报 `DEFERRED`、不确认消息，断线后也只自己重连有限的几轮（接没接上展示方都一样）。
    /// 桌面与 Web 的进程在后台照常运行，也没有推送可以接手，这两条都不适用。
    pub mobile: bool,
}

impl ReachProfile {
    pub fn for_platform(platform: &str) -> Self {
        match platform {
            "ios" => Self {
                background: BackgroundMode::Park,
                mobile: true,
            },
            // 推送令牌登记用 `harmony`，CONNECT 用 `harmonyos`，是同一个平台。
            "android" | "harmony" | "harmonyos" => Self {
                background: BackgroundMode::Standby,
                mobile: true,
            },
            _ => Self {
                background: BackgroundMode::Standby,
                mobile: false,
            },
        }
    }
}

/// 触达计划的事实，属于设备、跨登录保留：客户端持有一份，登录前也能报；每次登录新建的
/// [`DeviceReach`] 建连时接过去。平台报的三个初值都是 `false`。
pub(crate) struct DeviceReachFacts {
    resident_switch: AtomicBool,
    resident_running: AtomicBool,
    power_saver: AtomicBool,
    /// 用户允许通知（推送权限）。
    notifications: AtomicBool,
    /// 推送此刻能提示这台设备：权限、服务端确认过的绑定、通道可投递。每次推送对账后更新。
    push_ready: AtomicBool,
    allow_resident_link: AtomicBool,
}

impl Default for DeviceReachFacts {
    fn default() -> Self {
        Self {
            resident_switch: AtomicBool::new(false),
            resident_running: AtomicBool::new(false),
            power_saver: AtomicBool::new(false),
            notifications: AtomicBool::new(false),
            push_ready: AtomicBool::new(false),
            allow_resident_link: AtomicBool::new(true),
        }
    }
}

impl DeviceReachFacts {
    /// 平台报的事实；没带的保持上次的值。
    pub fn report(&self, facts: ReachFacts) {
        for (slot, value) in [
            (&self.resident_switch, facts.resident_switch),
            (&self.resident_running, facts.resident_running),
            (&self.power_saver, facts.power_saver),
        ] {
            if let Some(value) = value {
                slot.store(value, Ordering::Release);
            }
        }
    }

    pub fn set_push(&self, notifications: bool, push_ready: bool) {
        self.notifications.store(notifications, Ordering::Release);
        self.push_ready.store(push_ready, Ordering::Release);
    }

    pub fn set_allow_resident_link(&self, allowed: bool) {
        self.allow_resident_link.store(allowed, Ordering::Release);
    }

    /// 此刻的事实快照：触达计划与触达诊断都从它判。
    pub fn input(&self, profile: ReachProfile) -> ReachInput {
        let load = |slot: &AtomicBool| slot.load(Ordering::Acquire);
        ReachInput {
            mobile: profile.mobile,
            parks: profile.background == BackgroundMode::Park,
            notifications: load(&self.notifications),
            push_ready: load(&self.push_ready),
            resident_switch: load(&self.resident_switch),
            resident_running: load(&self.resident_running),
            power_saver: load(&self.power_saver),
            allow_resident_link: load(&self.allow_resident_link),
        }
    }

    pub fn plan(&self, profile: ReachProfile) -> ReachPlan {
        reach_plan(&self.input(profile))
    }
}

/// 桌面与 Web 在前台多久没有用户操作算空闲：报 `IDLE`，别的设备不再因为它而按多端策略压住提醒。
pub(crate) const IDLE_AFTER: Duration = Duration::from_secs(5 * 60);

/// 没在托管。
const PARKING_NONE: u8 = 0;
/// 已决定托管、`PARKING` 正在送出或等应答。
const PARKING_PENDING: u8 = 1;
/// 服务端已应答 `PARKING`：之后它不再往这条连接写需要提示的帧，还到的帧不确认。
const PARKING_ACKED: u8 = 2;

/// 引擎内共享的可达状态：链路驱动、连接监听器、下行分发各持一份引用，读写都不加锁。
pub(crate) struct DeviceReach {
    profile: ReachProfile,
    /// 宿主最近报的前后台。在 `set_app_state` 的入口就写，不等链路状态机处理到那条命令：
    /// 手机一进后台，之后到的消息就不能再确认。
    foreground: AtomicBool,
    /// 后台展示方（平台推送包的本地通知）是否已接上。
    background_presenter: AtomicBool,
    parking: AtomicU8,
    parking_acked: Notify,
    /// 用户最近一次操作（Unix 毫秒）：回到前台、切换会话、发出消息。
    last_activity_ms: AtomicU64,
    /// 一段空闲因用户操作结束了。
    activity: Notify,
    /// 服务端最近说的「同一用户有别的设备在用」。每条新连接从 `false` 算起。
    other_device_attentive: AtomicBool,
    /// 客户端那份触达事实，建连时接过来（见 [`Self::adopt_facts`]）。
    facts: ArcSwap<DeviceReachFacts>,
}

impl DeviceReach {
    pub fn new(profile: ReachProfile) -> Self {
        Self {
            profile,
            foreground: AtomicBool::new(true),
            background_presenter: AtomicBool::new(false),
            parking: AtomicU8::new(PARKING_NONE),
            parking_acked: Notify::new(),
            last_activity_ms: AtomicU64::new(crate::runtime::executor::now_millis()),
            activity: Notify::new(),
            other_device_attentive: AtomicBool::new(false),
            facts: ArcSwap::from_pointee(DeviceReachFacts::default()),
        }
    }

    /// 用客户端那份触达事实：它跨登录保留，本结构每次登录新建。
    pub fn adopt_facts(&self, facts: Arc<DeviceReachFacts>) {
        self.facts.store(facts);
    }

    /// 此刻的触达计划。
    pub fn plan(&self) -> ReachPlan {
        self.facts.load().plan(self.profile)
    }

    pub fn profile(&self) -> ReachProfile {
        self.profile
    }

    pub fn set_foreground(&self, foreground: bool) {
        self.foreground.store(foreground, Ordering::Release);
    }

    pub fn set_background_presenter(&self, attached: bool) {
        self.background_presenter.store(attached, Ordering::Release);
    }

    /// 后台展示方是否已接上（在托管平台上同时表示宿主持有短后台保活窗口）。
    pub fn has_background_presenter(&self) -> bool {
        self.background_presenter.load(Ordering::Acquire)
    }

    /// 托管平台此刻在后台是否应立即进入托管交接：未接上后台展示方时托管；
    /// 宿主持有短后台窗口并接上展示方期间保持链路，直到宿主在宽限快到期时卸下展示方再优雅 Park。
    pub fn parks_now(&self) -> bool {
        self.profile.background == BackgroundMode::Park && !self.has_background_presenter()
    }

    /// 宿主最近报的是不是前台。
    pub fn is_foreground(&self) -> bool {
        self.foreground.load(Ordering::Acquire)
    }

    /// 用户刚操作过。结束一段空闲时叫醒状态上报，重报 `ATTENTIVE`。
    ///
    /// 引擎看不到键鼠，只认得出用户主动做的事（回到前台、切换会话、发出消息）；只是在读、没有这些操作
    /// 的也会被当成空闲，这时别的设备照常立即提醒，宁可多响一声。
    pub fn note_activity(&self, now_ms: u64) {
        let previous = self.last_activity_ms.swap(now_ms, Ordering::AcqRel);
        if Duration::from_millis(now_ms.saturating_sub(previous)) >= IDLE_AFTER {
            self.activity.notify_one();
        }
    }

    /// 前台的桌面与 Web 还要多久没有操作才算空闲，已经空闲时为零。手机在前台就是在用、后台不报注意力，
    /// 两者都是 `None`。
    pub fn idle_in(&self, now_ms: u64) -> Option<Duration> {
        if self.profile.mobile || !self.is_foreground() {
            return None;
        }
        let quiet = now_ms.saturating_sub(self.last_activity_ms.load(Ordering::Acquire));
        Some(IDLE_AFTER.saturating_sub(Duration::from_millis(quiet)))
    }

    /// 服务端说同一用户有没有别的设备在用；新连接上记回 `false`，等它的服务端再说。
    pub fn note_other_device_attentive(&self, attentive: bool) {
        self.other_device_attentive
            .store(attentive, Ordering::Release);
    }

    /// 此刻前台而用户空闲（只有桌面与 Web 会是）。
    pub fn idle(&self, now_ms: u64) -> bool {
        self.idle_in(now_ms) == Some(Duration::ZERO)
    }

    /// 等一段空闲因用户操作结束（见 [`Self::note_activity`]）。丢弃即取消。
    pub async fn activity(&self) {
        self.activity.notified().await;
    }

    /// 应用在后台、链路保留时的设备状态：本进程能自己提示就是 `STANDBY`（桌面、Web，或接上了后台
    /// 展示方的手机），提示不了就是 `DEFERRED`（手机没有后台展示方），提示交给推送。
    pub fn background_state(&self) -> DeviceLinkState {
        if self.profile.mobile && !self.background_presenter.load(Ordering::Acquire) {
            DeviceLinkState::Deferred
        } else {
            DeviceLinkState::Standby
        }
    }

    /// 链路保留时本进程此刻的设备状态，按宿主最近报的前后台。
    pub fn link_state(&self) -> DeviceLinkState {
        if self.foreground.load(Ordering::Acquire) {
            DeviceLinkState::Active
        } else {
            self.background_state()
        }
    }

    /// 此刻从链路到达的消息由不由本进程确认：谁确认谁负责提示。
    ///
    /// 只在 `ACTIVE` 与 `STANDBY` 确认，这两个状态下提示归本进程。`DEFERRED` 时不确认：服务端已经
    /// 知道提示归推送，也不等确认。托管应答之后到的帧一律不确认。
    pub fn confirms_deliveries(&self) -> bool {
        if self.parking.load(Ordering::Acquire) == PARKING_ACKED {
            return false;
        }
        matches!(
            self.link_state(),
            DeviceLinkState::Active | DeviceLinkState::Standby
        )
    }

    /// 开始托管交接：接下来送出 `PARKING` 并等它的应答。
    pub fn begin_parking(&self) {
        self.parking.store(PARKING_PENDING, Ordering::Release);
    }

    /// 托管作废：用户回到前台、上报了别的状态，或换了一条新连接。之后才到的 `PARKING` 应答不算数。
    pub fn end_parking(&self) {
        self.parking.store(PARKING_NONE, Ordering::Release);
    }

    /// `PARKING` 还该不该送出（没被作废、也还没被应答）。
    pub fn parking_pending(&self) -> bool {
        self.parking.load(Ordering::Acquire) == PARKING_PENDING
    }

    /// 服务端应答了一次状态上报。只有等着的 `PARKING` 被应答才有意义。
    pub fn on_state_ack(&self, state: DeviceLinkState) {
        if state != DeviceLinkState::Parking {
            return;
        }
        if self
            .parking
            .compare_exchange(
                PARKING_PENDING,
                PARKING_ACKED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
        {
            // 存一个许可：等的一方还没开始等也不会错过。
            self.parking_acked.notify_one();
        }
    }

    /// 等到 `PARKING` 被应答。调用方自己加时限；丢弃即取消。
    pub async fn parking_acked(&self) {
        loop {
            if self.parking.load(Ordering::Acquire) == PARKING_ACKED {
                return;
            }
            // 上一次托管留下的许可只会让这里多转一圈。
            self.parking_acked.notified().await;
        }
    }
}

impl crate::domain::link::port::DeviceReachPort for DeviceReach {
    fn is_foreground(&self) -> bool {
        DeviceReach::is_foreground(self)
    }

    fn acknowledge_parking(&self) {
        self.on_state_ack(DeviceLinkState::Parking);
    }

    fn note_other_device_attentive(&self, attentive: bool) {
        DeviceReach::note_other_device_attentive(self, attentive);
    }
}

/// 提示决策点问「此刻由不由本进程提示」：与送达确认同一个判定。本进程确认的消息统一由本进程出
/// 系统通知；不确认的（手机后台没有展示方、托管已应答）提示归推送，这里不提示。
impl AlertReach for DeviceReach {
    fn is_foreground(&self) -> bool {
        DeviceReach::is_foreground(self)
    }

    fn presents_locally(&self) -> bool {
        self.confirms_deliveries()
    }

    /// 别的设备在用，而这台设备自己没在用（在后台，或前台空闲）。这台在用时用户就在这里，
    /// 不让给别的设备。
    fn other_device_attentive(&self) -> bool {
        self.other_device_attentive.load(Ordering::Acquire)
            && (!self.is_foreground() || self.idle(crate::runtime::executor::now_millis()))
    }

    /// 补拉到的消息要提醒：在后台、本进程能出系统通知，而且提醒不归推送（推送会自己补）。
    ///
    /// shortcut: 只看补拉这一刻的档位，断线期间档位变过的，最多多补或少补一次；要精确就得按断线
    /// 期间的档位逐段记账。
    fn catch_up_alerts(&self) -> bool {
        self.presents_locally() && !self.is_foreground() && self.plan().level != ReachLevel::Push
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/runtime/link/reach/tests.rs"]
mod tests;
