//! 领域无关同步 SPI：任意领域（消息/会话/业务扩展的自定义领域）实现 [SyncDomain] 并注册进收敛内核，
//! 即复用冷启/热启/重连/追赶/优先级/缺口修复。**内核只提供机制；领域提供语义**（守 flare-im-spec 4/5：
//! `im.messages`/`im.conversations` 为内置领域，`example.items` 之类业务领域由扩展实现注册，core 不认识其业务规则）。

use std::future::Future;
use std::pin::Pin;

use crate::error::Result;
use crate::events::EventBus;
use crate::extension::storage::StoreProvider;

use crate::domain::sync::model::{
    ApplyOutcome, DomainCursor, DomainDelta, DomainId, DomainItem, LaneSpec,
};

/// 同步领域运行期上下文：builder 期注册的领域在真正 pull/apply 时才能拿到用户、
/// store 和 event bus。外部领域可忽略它；内置 `im.messages` 领域需要它复用
/// `SyncEventApplier` / `IncomingMessageConverger`。
#[derive(Clone, Default)]
pub struct SyncDomainContext {
    pub user_id: Option<String>,
    pub store: Option<StoreProvider>,
    pub bus: Option<EventBus>,
}

impl SyncDomainContext {
    pub fn detached() -> Self {
        Self::default()
    }

    pub fn for_user(user_id: impl Into<String>, store: StoreProvider, bus: EventBus) -> Self {
        Self {
            user_id: Some(user_id.into()),
            store: Some(store),
            bus: Some(bus),
        }
    }
}

type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// 同步领域：任意业务领域实现本 trait 并经 `IMClientBuilder::add_sync_domain` 注册即接入收敛内核。
/// `im.messages`/`im.conversations` 为内置实现；`example.items` 之类业务领域由扩展实现。
pub trait SyncDomain: Send + Sync {
    /// 稳定领域标识（开放集）。
    fn id(&self) -> DomainId;

    /// 调度声明（阶段 × 优先级 × 可见性）。
    fn lane(&self) -> LaneSpec;

    /// 拉取自 `since` 之后的增量。返回空 `items` 表示"随全局流多路复用"，由 `DomainStreamRouter` 投喂。
    fn pull(
        &self,
        context: SyncDomainContext,
        since: DomainCursor,
    ) -> BoxFuture<'_, Result<DomainDelta>>;

    /// 应用一项增量：领域自持 LWW / 去重 / 乱序重放。
    fn apply(
        &self,
        context: SyncDomainContext,
        item: &DomainItem,
    ) -> BoxFuture<'_, Result<ApplyOutcome>>;
}

#[cfg(test)]
#[path = "../../../../../tests/unit/application/commands/sync/engine/domain/tests.rs"]
mod tests;
