//! Account preparation and the cancellation signal shared by account-scoped work.

pub(crate) mod credentials;
pub(crate) mod guard;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use tokio::sync::{Notify, RwLock};

use crate::domain::session::port::{CurrentUser, SessionScope};

use super::SdkEngine;
use crate::application::commands::LocalIdentityRepairService;
use crate::error::{CoreSdkError, ErrorCode, Result};

/// A prepared account only resumes pending messages inside this window.
pub(crate) const PENDING_RESUME_MAX_AGE_MS: u64 = 24 * 60 * 60 * 1000;

impl SdkEngine {
    /// Recover the candidate's local state before publishing any account handles.
    pub(crate) async fn prepare_account(&self, user_id: &str, resume_outbox: bool) -> Result<()> {
        let stores = self.stores();
        let report =
            LocalIdentityRepairService::new(stores.messages.clone(), stores.conversations.clone())
                .repair_account_conversations(user_id)
                .await?;
        if report.has_changes() {
            tracing::info!(
                scanned_conversations = report.scanned_conversations,
                rewritten_conversations = report.rewritten_conversations,
                moved_messages = report.moved_messages,
                repaired_channels = report.repaired_channels,
                "repaired local conversation identities on prepare"
            );
        }

        let queue = self.reliable_queue().ok_or_else(|| {
            CoreSdkError::localized(ErrorCode::ConfigurationError, "missing account outbox")
        })?;
        self.adopt_local_session_identity(user_id).await;
        if resume_outbox {
            let expired = queue
                .expire_stale_pending(PENDING_RESUME_MAX_AGE_MS)
                .await?;
            if !expired.is_empty() {
                tracing::info!(
                    expired = expired.len(),
                    "pending sends older than the resume window were marked failed"
                );
            }
        } else {
            queue.reset_pending_on_login().await?;
        }
        Ok(())
    }
}

/// 会话结束信号：会话世代每变一次（登出、重新登录、终止会话）唤醒所有在等的会话监视器；
/// 最后一个 `ClientRuntime` 句柄释放（客户端销毁）时也唤醒一次。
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

/// 会话监视器等待「本世代会话已结束」的句柄，见 `ClientRuntime::session_end_watch`。
#[derive(Clone)]
pub(crate) struct SessionEndWatch {
    notify: Arc<Notify>,
    generation_snapshot: Weak<AtomicU64>,
    generation: u64,
}

impl SessionEndWatch {
    #[cfg(target_arch = "wasm32")]
    pub(super) fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) async fn run<T>(
        &self,
        operation: impl std::future::Future<Output = Result<T>>,
    ) -> Result<T> {
        let ended = || CoreSdkError::localized(ErrorCode::NotConnected, "SDK not connected");
        tokio::select! {
            biased;
            _ = self.ended() => Err(ended()),
            result = operation => {
                if self.is_ended() { Err(ended()) } else { result }
            }
        }
    }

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

pub(crate) type CurrentUserIdStore = Arc<RwLock<String>>;

#[async_trait::async_trait]
impl CurrentUser for RwLock<String> {
    async fn current_user_id(&self) -> String {
        self.read().await.clone()
    }
}

#[async_trait::async_trait]
impl SessionScope for SessionEndWatch {
    fn is_ended(&self) -> bool {
        SessionEndWatch::is_ended(self)
    }

    async fn ended(&self) {
        SessionEndWatch::ended(self).await;
    }
}

pub(crate) mod client;
mod handle;
pub(crate) mod token_broker;

pub(crate) use client::IMClientInner;
pub use client::{ClientRuntime, NetworkChangeEvent, RuntimeHealthSnapshot, ServerClockEstimate};
pub(crate) use handle::{AccountSnapshot, MessageDraft, account_operation};
