use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Notify;

use crate::infrastructure::transport::socket::SocketLinkProbe;

use super::liveness::{LinkRtt, SEND_STALL_FLOOR, send_stall_after};

/// 对当前长连接做一次即时验活：立即发一枚 ping，验活窗口（接入策略 `probeWakeTimeoutMs`，缺省 5 s）
/// 内收不到 PONG 就按心跳超时断开，之后由链路状态机换线路重连。
///
/// 用来戳穿「看起来连着、其实早已死掉」的半开连接：网络切换后旧路径上的连接常被中间设备静默
/// 丢弃，本端收不到任何关闭信号，只靠周期心跳要等一个完整的心跳超时（前台 90 s）才发现。
pub trait LinkProbe: Send + Sync {
    /// 请求一次验活，立即返回、不等结果；没有在用的连接时什么也不做。
    fn request_probe(&self);

    /// 链路断开期间发件箱收到了新消息：链路停在退避里时不必等原定的时刻，由链路状态机决定是否
    /// 立即开一轮。立即返回。
    fn outbox_waiting(&self) {}

    /// 帧交给传输层后多久还没回执就请求验活：慢链路上按测得的往返时间推迟。
    fn send_stall_after(&self) -> Duration {
        SEND_STALL_FLOOR
    }
}

impl LinkProbe for SocketLinkProbe {
    fn request_probe(&self) {
        let probe = self.clone();
        crate::runtime::executor::spawn_background(async move {
            if probe.probe_now().await {
                tracing::info!("link probe requested: waiting for PONG on the current connection");
            }
        });
    }
}

/// 引擎的发件箱看到的链路：验活走当前连接，「有消息在等」交给链路状态机。
pub(crate) struct OutboxLink {
    pub probe: SocketLinkProbe,
    /// 链路状态机等的通知：连着几次只算一次。
    pub waiting: Arc<Notify>,
    /// 链路状态机测得的往返时间。
    pub rtt: Arc<LinkRtt>,
}

impl LinkProbe for OutboxLink {
    fn request_probe(&self) {
        self.probe.request_probe();
    }

    fn outbox_waiting(&self) {
        self.waiting.notify_one();
    }

    fn send_stall_after(&self) -> Duration {
        send_stall_after(self.rtt.get())
    }
}
