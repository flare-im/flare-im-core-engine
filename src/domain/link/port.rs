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
