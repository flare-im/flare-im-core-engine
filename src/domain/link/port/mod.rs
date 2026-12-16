use std::time::Duration;

use futures::stream::BoxStream;

/// Clock access for code which must not own the platform time source.
#[async_trait::async_trait]
pub trait Clock: Send + Sync {
    fn now_ms(&self) -> u64;
    fn offset_ms(&self) -> i64;
    /// Emits the current estimate first, then distinct published estimates.
    fn watch(&self) -> BoxStream<'static, Option<i64>>;
    async fn sleep(&self, duration: Duration);
}

pub mod transport;

/// Immutable snapshots shared by link routing and HTTP retries.
pub(crate) trait LinkEndpoints: Send + Sync {
    fn endpoint_snapshot(
        &self,
    ) -> crate::error::Result<std::sync::Arc<super::model::EndpointSnapshot>>;
    fn deployment_identity(&self) -> &str;
    fn network_unavailable(&self) -> bool;
    fn allows_cleartext(&self) -> bool;
}

/// A protocol adapter delivers its decoded packet without exposing the packet
/// representation to domain.
#[async_trait::async_trait]
pub(crate) trait InboundSink<Packet, DispatchError>: Send + Sync {
    fn observe_server_time(&self, server_ms: u64);
    async fn dispatch(&self, packet: Packet, epoch: u64) -> Result<(), DispatchError>;
}

pub(crate) trait LinkSignalSink: Send + Sync {
    fn is_current(&self, epoch: u64) -> bool;
    fn send(&self, signal: super::model::LinkSignal);
}

pub(crate) trait DeviceReachPort: Send + Sync {
    fn is_foreground(&self) -> bool;
    fn acknowledge_parking(&self);
    /// 服务端说同一用户有没有别的设备在用（前台且 `ATTENTIVE`）。
    fn note_other_device_attentive(&self, attentive: bool);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TimeoutElapsed;

/// Bounds work using the clock the host wired for this session.
pub(crate) async fn timeout<F: std::future::Future>(
    clock: &dyn Clock,
    duration: Duration,
    work: F,
) -> Result<F::Output, TimeoutElapsed> {
    use futures::future::{Either, select};

    let deadline = clock.sleep(duration);
    futures::pin_mut!(work, deadline);
    match select(work, deadline).await {
        Either::Left((result, _)) => Ok(result),
        Either::Right(_) => Err(TimeoutElapsed),
    }
}
