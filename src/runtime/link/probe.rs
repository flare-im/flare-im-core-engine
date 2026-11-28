use crate::infrastructure::transport::socket::SocketLinkProbe;

/// 对当前长连接做一次即时验活：立即发一枚 ping，验活窗口（接入策略 `probeWakeTimeoutMs`，缺省 5 s）
/// 内收不到 PONG 就按心跳超时断开，之后由链路状态机换线路重连。
///
/// 用来戳穿「看起来连着、其实早已死掉」的半开连接：网络切换后旧路径上的连接常被中间设备静默
/// 丢弃，本端收不到任何关闭信号，只靠周期心跳要等一个完整的心跳超时（前台 90 s）才发现。
pub trait LinkProbe: Send + Sync {
    /// 请求一次验活，立即返回、不等结果；没有在用的连接时什么也不做。
    fn request_probe(&self);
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
