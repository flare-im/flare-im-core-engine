//! 会话世代的结束信号：入口层的客户端句柄推进世代，各 Facade、注册表与扩展的会话监视器等它结束。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use tokio::sync::Notify;

/// 会话结束信号：会话世代每变一次（登出、断开、重新登录、终止会话）唤醒所有在等的会话监视器；
/// 最后一个 `IMClient` 句柄释放（客户端销毁）时也唤醒一次。
///
/// 监视器只持有里面的 [`Notify`]，不持有本结构，所以句柄全部释放时 `Drop` 一定会跑到。
pub(crate) struct SessionEndSignal(Arc<Notify>);

impl SessionEndSignal {
    pub(crate) fn new() -> Self {
        Self(Arc::new(Notify::new()))
    }

    /// 给第 `generation` 代会话的监视器用：会话结束（世代变化或客户端销毁）时返回。
    pub(crate) fn watch(&self, snapshot: &Arc<AtomicU64>, generation: u64) -> SessionEndWatch {
        SessionEndWatch {
            notify: self.0.clone(),
            generation_snapshot: Arc::downgrade(snapshot),
            generation,
        }
    }

    pub(crate) fn notify(&self) {
        self.0.notify_waiters();
    }
}

impl Drop for SessionEndSignal {
    fn drop(&mut self) {
        self.notify();
    }
}

/// 会话监视器等待「本世代会话已结束」的句柄，见 `IMClient::session_end_watch`。
#[derive(Clone)]
pub(crate) struct SessionEndWatch {
    notify: Arc<Notify>,
    generation_snapshot: Weak<AtomicU64>,
    generation: u64,
}

impl SessionEndWatch {
    /// 会话世代已不是监视器所属的那一代，或客户端已销毁。
    pub(crate) fn is_ended(&self) -> bool {
        self.generation_snapshot
            .upgrade()
            .is_none_or(|snapshot| snapshot.load(Ordering::Acquire) != self.generation)
    }

    /// 本世代会话结束时返回；已结束则立即返回。
    pub(crate) async fn ended(&self) {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            // 先登记再判断：判断与等待之间发生的结束不会被漏掉。
            notified.as_mut().enable();
            if self.is_ended() {
                return;
            }
            notified.await;
        }
    }
}
