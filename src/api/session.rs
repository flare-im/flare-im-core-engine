use crate::domain::{
    ConversationHistoryBackfillResponse, StartupHomeSyncRequest, StartupHomeSyncResponse,
    SyncConversationSummariesRequest, SyncConversationSummariesResponse,
};
use crate::extension::capability::SdkCapabilityRegistry;
use std::sync::Arc;

use super::IMClient;
use crate::error::Result;

use super::{ConversationApi, MediaApi, MessageApi, MessageBuildApi};
pub use crate::extension::storage::LoginDbKind;
pub use crate::runtime::assembler::account_config::{
    SdkConfigOverlay, default_sdk_data_root, dev_data_dir_relative_to_cwd, merge_sdk_config,
    merge_sdk_config_onto, parse_data_url_to_path, resolve_connect_token, resolve_sdk_data_root,
    sanitize_user_id_for_dir,
};
pub use crate::runtime::extension::host::capability::{
    CapabilityApi, CapabilityConsentPrompt, CapabilityDescriptorDto, CapabilityHostAnswer,
    CapabilityHostRequests, CapturedFile, ConfirmationDriver, ConfirmationExchange,
    ConfirmationStep, ConsentDecision, DocumentCapturePrompt, FilePickPrompt, LocationFix,
    LocationPrompt, PaymentConfirmationError, PaymentConfirmationPrompt, PaymentSettled,
    PluginCapabilityHost, PluginFileUploadPage, PluginFileUploadRequest, manifest_major,
};
use crate::runtime::presence::handle::PresenceApi;
use crate::runtime::session::AccountSnapshot;
pub use crate::runtime::session::token_broker::HostTokenBroker;
use crate::runtime::timeline::view::handle::ViewApi;

pub use crate::runtime::session::RuntimeHealthSnapshot;

/// Capabilities of one prepared account, available before and between link connections.
#[derive(Clone)]
pub struct ConnectedApis {
    session_generation: u64,
    pub message_api: MessageApi,
    pub conversation_api: ConversationApi,
    pub media_api: Arc<MediaApi>,
    pub capability_api: Arc<CapabilityApi>,
    pub presence_api: Arc<PresenceApi>,
    pub message_build_api: Arc<MessageBuildApi>,
    pub view_api: Arc<ViewApi>,
    pub capability_registry: Arc<SdkCapabilityRegistry>,
}

impl ConnectedApis {
    /// Generation captured with the facades.
    pub fn session_generation(&self) -> u64 {
        self.session_generation
    }

    pub(crate) fn from_snapshot(snapshot: &AccountSnapshot) -> Self {
        Self {
            session_generation: snapshot.session_generation(),
            message_api: MessageApi::from_snapshot(snapshot),
            conversation_api: ConversationApi::from_snapshot(snapshot),
            media_api: Arc::new(MediaApi(snapshot.media.clone())),
            capability_api: snapshot.capability_api.clone(),
            presence_api: snapshot.presence_api.clone(),
            message_build_api: Arc::new(MessageBuildApi(snapshot.message_build.clone())),
            view_api: snapshot.view_api.clone(),
            capability_registry: snapshot.capability_registry.clone(),
        }
    }
}

impl IMClient {
    /// 登录成功后导出 Facade 快照，供 Tauri `SdkState` 缓存（避免每条 IPC 抢 `IMClient` 锁）。
    pub async fn connected_apis(&self) -> Result<ConnectedApis> {
        Ok(ConnectedApis::from_snapshot(
            &self.runtime.read_active_apis().await?,
        ))
    }

    /// 与 [`Self::state`] / 传输层 `Ready` 不同：未登录时引擎可能仍存在，此时本方法为 `false`。
    pub fn session_active_sync(&self) -> bool {
        self.runtime.has_active_session()
    }

    /// 返回当前登录用户 ID；未登录时返回 `None`。
    pub async fn current_user_id(&self) -> Option<String> {
        self.runtime.read_current_user_id().await
    }
}

impl IMClient {
    /// 获取能力插件 API（付费模块入口，包含 RTC/SFU 能力）。
    pub fn capability(&self) -> Result<Arc<CapabilityApi>> {
        Ok(self.runtime.connected_apis_sync()?.capability_api.clone())
    }

    /// 获取 SDK 能力插件注册表（支持多付费插件扩展）。
    pub fn capability_registry(&self) -> Result<Arc<SdkCapabilityRegistry>> {
        Ok(self
            .runtime
            .connected_apis_sync()?
            .capability_registry
            .clone())
    }
}

impl IMClient {
    /// 触发指定会话的增量消息同步（从服务端拉取该会话最新数据）。
    pub async fn sync_conversation(&self, conversation_id: &str) -> Result<()> {
        self.runtime
            .request_conversation_sync(conversation_id)
            .await
    }

    /// 从指定序列号开始拉取会话消息。
    ///
    /// `last_seq` 为客户端已知游标，`limit` 为单次请求上限。
    pub async fn sync_messages(
        &self,
        conversation_id: &str,
        last_seq: u64,
        limit: i32,
    ) -> Result<()> {
        self.runtime
            .request_messages_from(conversation_id, last_seq, limit)
            .await
    }

    /// 静默拉取会话列表摘要（多端补偿，不阻塞 UI）。
    pub async fn sync_conversation_summaries_silent(&self) -> Result<()> {
        self.runtime.request_summary_sync().await
    }

    /// 静默拉取会话列表摘要，并返回调用方缺失或版本落后的会话。
    pub async fn sync_conversation_summaries_with_versions(
        &self,
        request: SyncConversationSummariesRequest,
    ) -> Result<SyncConversationSummariesResponse> {
        self.runtime.request_summary_versions(request).await
    }

    /// Bootstrap the first usable home screen from local projections, then let core-owned
    /// background convergence close any sync gaps.
    ///
    /// This method is the shared cold/hot-start path for all platform SDKs. It does not
    /// wait for full historical backfill before returning the first home snapshot.
    pub async fn bootstrap_startup_home(
        &self,
        request: StartupHomeSyncRequest,
    ) -> Result<StartupHomeSyncResponse> {
        self.runtime.prepare_home_projection(request).await
    }

    /// 将单个会话的服务端历史消息补齐到本地消息库。
    ///
    /// 从已证实区间的边界往旧补：接着最新消息的那一段区间从哪里开始，就以那里为 `before`
    /// 回填，每页之后按扩展后的区间接着补，直到到达起点、服务端说没有更早的或页数用完。
    /// 不从本地全局最旧一条往前补——那样会越过中间的缺口。没有任何区间时从会话已知的最新
    /// seq 之上开始。该方法不扩大当前 UI timeline view 的窗口，只复用同步协议写入本地 store，
    /// 适合登录后做跨端历史一致性补偿。
    pub async fn backfill_conversation_history(
        &self,
        conversation_id: &str,
        limit: i32,
        max_pages: u32,
    ) -> Result<ConversationHistoryBackfillResponse> {
        self.runtime
            .request_history_backfill(conversation_id, limit, max_pages)
            .await
    }
}

use std::future::Future;

impl IMClient {
    /// 会话代际：准备或结束账号会话时递增，供 Tauri `SdkState` 判断 API 快照是否过期。
    pub async fn session_generation(&self) -> u64 {
        self.runtime.session_generation().await
    }

    /// 同步读取当前会话代际快照，供绑定层命中缓存时避开 async 锁。
    pub fn session_generation_snapshot(&self) -> u64 {
        self.runtime.session_generation_snapshot()
    }

    /// Run one operation against its captured login, including same-account relogins.
    /// Dropping the losing future cancels pending reads before they can publish a result.
    pub async fn in_session_generation<T>(
        &self,
        generation: u64,
        operation: impl std::future::Future<Output = Result<T>>,
    ) -> Result<T> {
        self.runtime
            .in_session_generation(generation, operation)
            .await
    }

    /// 按 task id 静默触发 Background 同步任务。
    pub async fn spawn_background_sync_tasks(&self, task_ids: &[&str]) -> Result<()> {
        self.runtime.spawn_background_sync_tasks(task_ids).await
    }

    pub async fn sync_conversation_participants(
        &self,
        conversation_id: &str,
        limit: i32,
    ) -> Result<Vec<crate::domain::ConversationParticipant>> {
        self.runtime
            .sync_conversation_participants(conversation_id, limit)
            .await
    }
}
