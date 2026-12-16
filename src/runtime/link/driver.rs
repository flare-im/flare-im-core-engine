//! 链路状态机对引擎的要求：建连、关连接、验活、上线后的发件箱与同步。由引擎实现，
//! 状态机只决定「何时、连哪里」，这样状态机可以用假驱动单测，引擎改动也不碰决策。

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use crate::domain::link::model::{DeviceLinkState, LinkHeartbeat, OpenRequest};
use flare_im_transport::client::link::{ConnectFailure, ConnectReport};

use super::MaybeSendSync;

/// 跨平台的装箱 future：原生要能跨线程，浏览器 wasm 单线程不要求。
#[cfg(not(target_arch = "wasm32"))]
pub type LinkFuture<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;
#[cfg(target_arch = "wasm32")]
pub type LinkFuture<T> = Pin<Box<dyn Future<Output = T> + 'static>>;

#[cfg(not(target_arch = "wasm32"))]
pub fn boxed<T, F>(future: F) -> LinkFuture<T>
where
    F: Future<Output = T> + Send + 'static,
{
    Box::pin(future)
}

#[cfg(target_arch = "wasm32")]
pub fn boxed<T, F>(future: F) -> LinkFuture<T>
where
    F: Future<Output = T> + 'static,
{
    Box::pin(future)
}

/// 新连接上线的方式：决定发件箱怎么恢复、同步怎么跑。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkUp {
    /// 本会话第一条连接：冷/热启动分类的首次同步。
    First,
    /// 断开后的新连接（切换线路或重连）：静默补同步，补发断链前发出的 ACK。
    Reconnected { lost_at_ms: Option<i64> },
    /// 连接没断（网络恢复后验活通过）：只恢复发件箱，非阻塞补齐。
    Resumed,
}

#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
pub(crate) trait LinkDriver: MaybeSendSync {
    /// 建一条新连接（交错竞速）。先关掉旧连接；监听器带 `request.epoch`。返回即已收到 CONNECT_ACK。
    /// CONNECT 里带上 `request.device_state`。
    async fn open(&self, request: OpenRequest) -> Result<ConnectReport, ConnectFailure>;

    /// 关闭当前连接（若有）。
    async fn close(&self);

    /// 托管交接完成后关闭当前连接：先告诉服务端这是托管，再关。
    async fn close_parked(&self);

    /// 向服务端上报设备状态（[`DeviceLinkState::Active`] / [`DeviceLinkState::Standby`] /
    /// [`DeviceLinkState::Deferred`]）与这条连接此刻用的心跳间隔（`None` 不声明）。立即返回，不等发出：
    /// 上报按调用顺序送出，连着几次只送最新的；没有连接时丢弃（下一次建连会带上）。正在进行的托管
    /// 交接随之作废。
    fn report_device_state(&self, state: DeviceLinkState, heartbeat_interval: Option<Duration>);

    /// 托管交接：送出攒着的回执、给在途发送一点时间，再上报 [`DeviceLinkState::Parking`]（带此刻的
    /// 心跳间隔）并等服务端应答。返回是否等到了应答；没等到也照样托管（连接关闭时服务端会把没确认的
    /// 帧交给推送）。每一步都有时限。丢弃返回的 future 即取消，随后调 [`Self::report_device_state`]
    /// 把状态报回去。
    async fn hand_over(&self, heartbeat_interval: Option<Duration>) -> bool;

    /// 请求对当前连接立即验活（不等结果）：验活窗口内没有 PONG，连接按心跳超时结束。
    fn probe(&self);

    /// 换当前连接的心跳节奏（后台心跳学到了新的间隔）。前台节奏与判死超时不变；没有连接时
    /// 什么都不做。要等连接的锁，调用方放到后台去等。
    async fn retune_heartbeat(&self, _heartbeat: LinkHeartbeat, _probe_timeout: Duration) {}

    /// 最近一次心跳往返。
    async fn heartbeat_round_trip(&self) -> Option<Duration>;

    /// 新连接已收到 CONNECT_ACK：恢复发件箱，在途与待发以原 `client_msg_id` 立即重发。
    ///
    /// 状态机在自己的执行线上等它完成，它与 [`Self::link_down`] 的先后就是事件的先后。放进与命令并发的
    /// 操作里，断网时的暂停可能排到它前面，发件箱就在离线时恢复了。
    async fn resume_outbox(&self);

    /// 新连接已就绪：补发 ACK、启动补同步（连接没断的 [`LinkUp::Resumed`] 还负责恢复发件箱）。
    /// 返回「补同步就绪」的等待（自带上限，不会无限挂住）。
    async fn link_up(&self, up: LinkUp) -> LinkFuture<()>;

    /// 连接不可用（判死、切换、无网络）：暂停发件箱，冻结在途超时计时。
    async fn link_down(&self);

    /// 会话的链路结束（断开、登出）：停止同步编排。
    async fn stop(&self);

    /// 最近一次发送或同步活动（Unix 毫秒），恢复切回据此判断自然边界。
    fn last_activity_ms(&self) -> i64;

    /// CONNECT_ACK 带回的服务端时间：修正时钟偏差，供令牌提前续期判断。
    fn observe_server_time(&self, server_time_ms: u64);
}
