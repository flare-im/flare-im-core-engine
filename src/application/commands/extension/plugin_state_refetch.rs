//! 升级前缓存的插件卡片补拉共享层。
//!
//! 共享层由 Reader 读回消息时附在 extra（`pluginSharedState*`），之后的变化靠
//! `EVENT_MESSAGE_PLUGIN_STATE` 经实时与同步送达。客户端升级前就缓存了、当时又错过了事件的卡片，
//! 本地没有共享层，会一直显示旧状态。呈现这样一张卡片时（贡献声明了 `entityPath`、本地共享层版本
//! 为 0、消息已有服务端 id 与会话序号），在后台按会话序号向服务端补读这一条消息（同步协议的历史
//! 回溯页，`limit=1`，与翻历史同一条路径），取出它的共享层按版本单调写入；写入了就发
//! `PluginStateChanged`，宿主照常重绘。服务端也没有状态时什么都不写。
//!
//! 预算：
//! - 只有实际被呈现的卡片触发；同一进程每条消息最多补读一次，失败也算，不重试；
//! - 同时最多 [`MAX_IN_FLIGHT`] 条在途，排队最多 [`MAX_PENDING`] 条，排不下的不记账，下次呈现再来；
//! - 记账最多 [`MAX_TRACKED`] 条，满了不再补读，内存有界。
//!
//! 取舍：也可以在同步游标层面补发（把关键事件游标退回去重放类型 17），但那要为每个会话重放全部
//! 状态事件（多数卡片从不被看到），受事件保留期限制，还要一个持久的升级标记；这里只读被看到的卡片，
//! 拿到的是侧表里的最新快照。

use std::collections::{HashSet, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use crate::domain::IMMessage;
use crate::domain::session::port::CurrentUser;
use crate::domain::{MessageStore, OperationApplyResult};
use crate::error::Result;
use crate::events::port::EventPublisher;
use crate::events::{EventBus, MessageEvent, SdkEvent};

/// 同时在途的补读。
pub(crate) const MAX_IN_FLIGHT: usize = 2;
/// 等待补读的卡片。
pub(crate) const MAX_PENDING: usize = 32;
/// 本进程记账的消息（补读过或在排队）。
pub(crate) const MAX_TRACKED: usize = 4096;

pub(crate) type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// 按会话序号从服务端读一条消息；不存在或不可见时为 `None`。
pub(crate) trait RemoteMessageLookup: Send + Sync {
    fn message_at_seq<'a>(
        &'a self,
        conversation_id: &'a str,
        seq: u64,
    ) -> BoxFuture<'a, Result<Option<IMMessage>>>;
}

struct Target {
    conversation_id: String,
    server_id: String,
    seq: u64,
    entity: String,
    /// 呈现时的登录用户；会话换了就不再写。
    user: String,
}

#[derive(Default)]
struct Queue {
    tracked: HashSet<String>,
    pending: VecDeque<Target>,
    workers: usize,
}

use crate::domain::session::port::TaskSpawner;

pub(crate) struct PluginStateRefetch {
    tasks: &'static dyn TaskSpawner,
    lookup: Arc<dyn RemoteMessageLookup>,
    messages: Arc<dyn MessageStore>,
    bus: EventBus,
    current_user: Arc<dyn CurrentUser>,
    queue: Mutex<Queue>,
}

impl PluginStateRefetch {
    pub(crate) fn new(
        tasks: &'static dyn TaskSpawner,
        lookup: Arc<dyn RemoteMessageLookup>,
        messages: Arc<dyn MessageStore>,
        bus: EventBus,
        current_user: Arc<dyn CurrentUser>,
    ) -> Self {
        Self {
            tasks,
            lookup,
            messages,
            bus,
            current_user,
            queue: Mutex::new(Queue::default()),
        }
    }

    /// 呈现一张插件卡片时调用：`stored` 是它所在的本地消息，`entity` 是卡片载荷在 `entityPath`
    /// 处的实体，`user` 是当前登录用户。缺共享层时安排一次后台补读，立即返回。
    pub(crate) fn on_present(self: &Arc<Self>, stored: &IMMessage, entity: &str, user: &str) {
        let server_id = stored.server_id.trim();
        if stored.plugin_shared_state_version() > 0
            || server_id.is_empty()
            || stored.conversation_seq == 0
            || user.is_empty()
        {
            return;
        }
        let mut queue = self
            .queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if queue.tracked.len() >= MAX_TRACKED
            || queue.pending.len() >= MAX_PENDING
            || !queue.tracked.insert(server_id.to_owned())
        {
            return;
        }
        queue.pending.push_back(Target {
            conversation_id: stored.conversation_id.clone(),
            server_id: server_id.to_owned(),
            seq: stored.conversation_seq,
            entity: entity.to_owned(),
            user: user.to_owned(),
        });
        if queue.workers >= MAX_IN_FLIGHT {
            return;
        }
        queue.workers += 1;
        drop(queue);
        let this = self.clone();
        self.tasks
            .detach(Box::pin(async move { this.drain().await }));
    }

    async fn drain(self: Arc<Self>) {
        loop {
            let target = {
                let mut queue = self
                    .queue
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                match queue.pending.pop_front() {
                    Some(target) => target,
                    None => {
                        queue.workers -= 1;
                        return;
                    }
                }
            };
            self.refetch(&target).await;
        }
    }

    async fn same_session(&self, target: &Target) -> bool {
        self.current_user.current_user_id().await.trim() == target.user
    }

    async fn refetch(&self, target: &Target) {
        if !self.same_session(target).await {
            return;
        }
        let remote = match self
            .lookup
            .message_at_seq(&target.conversation_id, target.seq)
            .await
        {
            Ok(Some(remote)) if remote.server_id == target.server_id => remote,
            Ok(_) => {
                tracing::debug!(
                    target: "flare_sdk.plugin",
                    server_id = %target.server_id,
                    seq = target.seq,
                    "plugin card refetch: the server has no such message at this seq"
                );
                return;
            }
            Err(error) => {
                tracing::debug!(
                    target: "flare_sdk.plugin",
                    server_id = %target.server_id,
                    %error,
                    "plugin card refetch failed; not retried in this process"
                );
                return;
            }
        };
        let Some(state) = remote
            .plugin_shared_state(Some(&target.entity))
            .filter(|state| state.entity == target.entity)
        else {
            return;
        };
        if !self.same_session(target).await {
            return;
        }
        match self
            .messages
            .apply_plugin_shared_state(&target.server_id, &state)
            .await
        {
            Ok(OperationApplyResult::Applied) => {
                self.bus
                    .emit(SdkEvent::Message(MessageEvent::PluginStateChanged {
                        conversation_id: target.conversation_id.clone(),
                        message_id: target.server_id.clone(),
                        version: state.version,
                    }));
            }
            // An event got there first, or the message is gone locally.
            Ok(_) => {}
            Err(error) => tracing::warn!(
                target: "flare_sdk.plugin",
                server_id = %target.server_id,
                %error,
                "plugin card refetch: write shared state failed"
            ),
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../../tests/unit/application/commands/extension/plugin_state_refetch/tests.rs"]
mod tests;
