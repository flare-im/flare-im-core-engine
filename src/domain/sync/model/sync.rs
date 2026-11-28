use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};

use std::collections::{BTreeMap, HashMap};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::domain::timeline::model::HomeTimelineSnapshot;

/// Version stamp used by sync summary reconciliation.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct ConversationVersion {
    pub conversation_id: String,
    pub version: u64,
}

/// Request for summary sync with client-known conversation versions.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct SyncConversationSummariesRequest {
    pub known_versions: Vec<ConversationVersion>,
}

/// Conversations whose local version is missing or newer than the caller's snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct SyncConversationSummariesResponse {
    pub changed_conversations: Vec<ConversationVersion>,
}

/// Result of direct local-store historical backfill for one conversation.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct ConversationHistoryBackfillResponse {
    pub conversation_id: String,
    pub pages_loaded: u32,
    pub oldest_seq_before: u64,
    pub oldest_seq_after: u64,
    pub has_more: bool,
    pub completed: bool,
}

/// Core-owned startup sync policy shared by all platform SDKs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct StartupHomeSyncRequest {
    pub conversation_limit: u32,
    pub start_background_convergence: bool,
    pub backfill_visible_histories: bool,
    pub history_backfill_limit: i32,
    pub history_backfill_max_pages_per_conversation: u32,
    pub history_backfill_max_conversations: u32,
}

impl Default for StartupHomeSyncRequest {
    fn default() -> Self {
        Self {
            conversation_limit: 100,
            start_background_convergence: true,
            backfill_visible_histories: false,
            history_backfill_limit: 500,
            history_backfill_max_pages_per_conversation: 128,
            history_backfill_max_conversations: 100,
        }
    }
}

/// First usable home snapshot plus diagnostics about the startup sync path.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct StartupHomeSyncResponse {
    pub snapshot: HomeTimelineSnapshot,
    pub served_from_local: bool,
    pub cold_sync_performed: bool,
    pub background_convergence_started: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub degraded_reason: Option<String>,
}

impl Default for StartupHomeSyncResponse {
    fn default() -> Self {
        Self {
            snapshot: HomeTimelineSnapshot {
                conversations: Vec::new(),
                total_unread: 0,
                sync_state: crate::domain::timeline::model::TimelineSyncState::LocalReady,
            },
            served_from_local: false,
            cold_sync_performed: false,
            background_convergence_started: false,
            degraded_reason: None,
        }
    }
}

impl SyncConversationSummariesResponse {
    pub fn from_current_versions(
        known_versions: &[ConversationVersion],
        current_versions: impl IntoIterator<Item = ConversationVersion>,
    ) -> Self {
        let mut known: HashMap<&str, u64> = HashMap::new();
        for stamp in known_versions {
            known
                .entry(stamp.conversation_id.as_str())
                .and_modify(|version| *version = (*version).max(stamp.version))
                .or_insert(stamp.version);
        }

        let mut current: BTreeMap<String, u64> = BTreeMap::new();
        for stamp in current_versions {
            current
                .entry(stamp.conversation_id)
                .and_modify(|version| *version = (*version).max(stamp.version))
                .or_insert(stamp.version);
        }

        let changed_conversations = current
            .into_iter()
            .filter_map(|(conversation_id, version)| {
                let known_version = known.get(conversation_id.as_str()).copied();
                if known_version.is_none() || version > known_version.unwrap_or_default() {
                    Some(ConversationVersion {
                        conversation_id,
                        version,
                    })
                } else {
                    None
                }
            })
            .collect();

        Self {
            changed_conversations,
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/domain/sync/model/sync/tests.rs"]
mod tests;

/// 领域标识：**开放集**稳定字符串（如 `im.messages`、`example.items`、`biz.orders`），
/// 取代闭枚举 SyncScope，使新业务零改引擎接入。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DomainId(pub String);

impl DomainId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// 领域在收敛内核中的调度阶段（对应三层就绪模型）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DomainPhase {
    /// T0：本地水合即可满足，无需网络。
    Hydrate,
    /// T1：前台新鲜度，冷启可 gate。
    Foreground,
    /// T2：环境收敛，静默后台。
    Ambient,
}

/// 收敛优先级（注意力驱动）。派生 `Ord` 使 `P0Foreground < P3Ambient`，
/// 即排序后前台优先——调度器据此从"眼睛所在处"向外补齐。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ConvergencePriority {
    /// P0 前台会话/领域。
    P0Foreground,
    /// P1 可见列表窗口。
    P1VisibleWindow,
    /// P2 近期活跃。
    P2Recent,
    /// P3 长尾 / 维护。
    P3Ambient,
}

/// 领域调度声明：注册时由领域给出，调度器据此编排。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LaneSpec {
    pub phase: DomainPhase,
    pub priority: ConvergencePriority,
    pub visibility: SyncVisibility,
    pub trigger: SyncTrigger,
}

/// 领域子游标：挂在设备全局同步点下的单调位点（不透明字符串，领域自解释）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DomainCursor(pub Option<String>);

impl DomainCursor {
    pub fn empty() -> Self {
        Self(None)
    }
    pub fn at(cursor: impl Into<String>) -> Self {
        Self(Some(cursor.into()))
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }
}

/// 一项领域增量：单调 `entity_seq`（供内核统一排序 + 缺口检测）+ 原始字节（领域自解码）。
#[derive(Clone, Debug)]
pub struct DomainItem {
    pub entity_seq: u64,
    pub payload: Vec<u8>,
}

/// 一批领域增量：`DomainStreamRouter` 从全局流多路复用后按 `DomainId` 投喂，或由领域 `pull` 直接返回。
#[derive(Clone, Debug, Default)]
pub struct DomainDelta {
    pub items: Vec<DomainItem>,
    pub next_cursor: DomainCursor,
    pub has_more: bool,
}

/// 应用一项增量后的结果：沿用现有 applier 的 LWW/去重/乱序语义精神。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApplyOutcome {
    /// 已应用（推进游标）。
    Applied,
    /// 陈旧被忽略（LWW，游标可推进）。
    IgnoredStale,
    /// 目标暂不可用，保留后续重放（缺口/乱序）。
    Deferred,
}

/// 收敛目标：调度最小单元指向的对象。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ConvergenceTarget {
    /// 单会话收敛（消息/已读等）。
    Conversation(String),
    /// 全局收敛（会话列表增量、跨会话关键事件等）。
    Global,
}

/// 注意力状态：客户端上报的视口。core 据此打分，UI 不决定优先级。
#[derive(Clone, Debug, Default)]
pub struct AttentionState {
    /// 前台打开的会话（timeline open）。
    foreground: Option<String>,
    /// 可见会话列表窗口（列表视口区间内的会话）。
    visible: HashSet<String>,
    /// 近期活跃会话（按 last_message_ts 由业务侧喂入）。
    recent: HashSet<String>,
    /// I9：应用是否处于后台/锁屏——后台态收敛降配（批/页减半，让电让带宽）。
    app_in_background: bool,
}

impl AttentionState {
    /// 打开会话时间线 → 该会话升为前台。
    pub fn open_timeline(&mut self, conversation_id: impl Into<String>) {
        self.foreground = Some(conversation_id.into());
    }

    /// 关闭会话时间线 → 若关的是当前前台则清空。
    pub fn close_timeline(&mut self, conversation_id: &str) {
        if self.foreground.as_deref() == Some(conversation_id) {
            self.foreground = None;
        }
    }

    /// 设置可见列表窗口（滑动时整窗替换；滑走即退出可见域）。
    pub fn set_visible<I, S>(&mut self, conversation_ids: I)
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.visible = conversation_ids.into_iter().map(Into::into).collect();
    }

    /// 标记近期活跃（业务侧按 last_message_ts 喂入）。
    pub fn mark_recent(&mut self, conversation_id: impl Into<String>) {
        self.recent.insert(conversation_id.into());
    }

    /// I9：更新应用前后台状态（来自平台生命周期回调）。
    pub fn set_app_in_background(&mut self, in_background: bool) {
        self.app_in_background = in_background;
    }

    pub fn app_in_background(&self) -> bool {
        self.app_in_background
    }

    /// 注意力驱动打分：前台 P0 > 可见 P1 > 近期 P2 > 其余/全局 P3。
    pub fn priority_for(&self, target: &ConvergenceTarget) -> ConvergencePriority {
        match target {
            ConvergenceTarget::Conversation(id) => self.priority_for_conversation(id),
            // 全局收敛是环境层，让位于任何可见会话。
            ConvergenceTarget::Global => ConvergencePriority::P3Ambient,
        }
    }

    /// 按会话 id 打分（免 `ConvergenceTarget` 包装/克隆——热路径批间重排用）。
    pub fn priority_for_conversation(&self, conversation_id: &str) -> ConvergencePriority {
        if self.foreground.as_deref() == Some(conversation_id) {
            ConvergencePriority::P0Foreground
        } else if self.visible.contains(conversation_id) {
            ConvergencePriority::P1VisibleWindow
        } else if self.recent.contains(conversation_id) {
            ConvergencePriority::P2Recent
        } else {
            ConvergencePriority::P3Ambient
        }
    }
}

/// 单个任务的检查点（游标）
#[derive(Clone, Debug, Default)]
pub struct SyncCheckpoint {
    pub task_id: String,
    pub cursor: Option<String>,
}

impl SyncCheckpoint {
    pub fn new(task_id: String, cursor: Option<String>) -> Self {
        Self { task_id, cursor }
    }
}

static NEXT_SYNC_RUN_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncMode {
    Init,
    Background,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncFailurePolicy {
    /// 必要同步门禁：任务失败后本阶段失败，不再发布阶段完成事件。
    FailRun,
    /// 后台补偿/可选任务：记录失败并继续，不影响用户可见同步状态。
    Continue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncTrigger {
    InitialLogin,
    WarmStartupCalibration,
    Reconnect,
    Manual,
    SeqGapRepair,
    CriticalEventReplay,
    ReadStateUpload,
    BackgroundMaintenance,
    RecoveryHint,
}

impl SyncTrigger {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InitialLogin => "InitialLogin",
            Self::WarmStartupCalibration => "WarmStartupCalibration",
            Self::Reconnect => "Reconnect",
            Self::Manual => "Manual",
            Self::SeqGapRepair => "SeqGapRepair",
            Self::CriticalEventReplay => "CriticalEventReplay",
            Self::ReadStateUpload => "ReadStateUpload",
            Self::BackgroundMaintenance => "BackgroundMaintenance",
            Self::RecoveryHint => "RecoveryHint",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncScope {
    Global,
    Conversations,
    SingleConversation,
    CriticalEvents,
    ReadStates,
    Domain(DomainId),
}

impl SyncScope {
    pub fn domain(id: impl Into<String>) -> Self {
        Self::Domain(DomainId::new(id))
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Global => "Global",
            Self::Conversations => "Conversations",
            Self::SingleConversation => "SingleConversation",
            Self::CriticalEvents => "CriticalEvents",
            Self::ReadStates => "ReadStates",
            Self::Domain(id) => id.as_str(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncVisibility {
    /// 用户可见同步门禁：通常可展示 loading / progress。
    UserVisible,
    /// 非阻塞同步：本地可先出图，但同步状态、进度与诊断仍应发布。
    NonBlocking,
    /// 完全静默补偿：不打扰 UI，也不发布常规同步状态事件。
    Silent,
}

impl SyncVisibility {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UserVisible => "UserVisible",
            Self::NonBlocking => "NonBlocking",
            Self::Silent => "Silent",
        }
    }

    pub fn is_user_visible(self) -> bool {
        matches!(self, Self::UserVisible)
    }

    pub fn emits_status_events(self) -> bool {
        matches!(self, Self::UserVisible | Self::NonBlocking)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncReason {
    Startup,
    WarmStartupCalibration,
    ReconnectCatchUp,
    UserRequested,
    SequenceGap,
    CriticalEventCompensation,
    ReadStateFlush,
    BackgroundCatchUp,
    ServerRecoveryHint,
}

impl SyncReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Startup => "Startup",
            Self::WarmStartupCalibration => "WarmStartupCalibration",
            Self::ReconnectCatchUp => "ReconnectCatchUp",
            Self::UserRequested => "UserRequested",
            Self::SequenceGap => "SequenceGap",
            Self::CriticalEventCompensation => "CriticalEventCompensation",
            Self::ReadStateFlush => "ReadStateFlush",
            Self::BackgroundCatchUp => "BackgroundCatchUp",
            Self::ServerRecoveryHint => "ServerRecoveryHint",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncRunContext {
    pub run_id: String,
    pub trigger: SyncTrigger,
    pub scope: SyncScope,
    pub visibility: SyncVisibility,
    pub reason: SyncReason,
    /// 这一轮拉到的页是否推进同步游标。只有围绕某条消息取的页为 false：
    /// 它只写消息与已证实区间，游标留在原处。
    pub advances_cursor: bool,
}

impl SyncRunContext {
    pub fn new(
        trigger: SyncTrigger,
        scope: SyncScope,
        visibility: SyncVisibility,
        reason: SyncReason,
    ) -> Self {
        let id = NEXT_SYNC_RUN_ID.fetch_add(1, Ordering::Relaxed);
        Self {
            run_id: format!("sync-{id}"),
            trigger,
            scope,
            visibility,
            reason,
            advances_cursor: true,
        }
    }

    /// 不推进同步游标的单页（静默）：落库与写区间照常，游标不动。
    pub fn detached_page() -> Self {
        Self {
            advances_cursor: false,
            ..Self::silent_gap_repair()
        }
    }

    pub fn initial_login() -> Self {
        Self::new(
            SyncTrigger::InitialLogin,
            SyncScope::Global,
            SyncVisibility::UserVisible,
            SyncReason::Startup,
        )
    }

    /// 热启动同步：本地已有该用户数据 → 静默补齐，不阻塞首屏（本地优先出图）。
    pub fn warm_start() -> Self {
        Self::new(
            SyncTrigger::WarmStartupCalibration,
            SyncScope::Global,
            SyncVisibility::NonBlocking,
            SyncReason::WarmStartupCalibration,
        )
    }

    /// 重连追赶：本地数据始终存在 → 静默 CatchingUp，不弹同步 loading（连接态仍经连接 FSM 可见）。
    pub fn reconnect() -> Self {
        Self::new(
            SyncTrigger::Reconnect,
            SyncScope::Global,
            SyncVisibility::Silent,
            SyncReason::ReconnectCatchUp,
        )
    }

    pub fn manual_single_conversation() -> Self {
        Self::new(
            SyncTrigger::Manual,
            SyncScope::SingleConversation,
            SyncVisibility::UserVisible,
            SyncReason::UserRequested,
        )
    }

    pub fn silent_gap_repair() -> Self {
        Self::new(
            SyncTrigger::SeqGapRepair,
            SyncScope::SingleConversation,
            SyncVisibility::Silent,
            SyncReason::SequenceGap,
        )
    }

    pub fn silent_background(scope: SyncScope, reason: SyncReason) -> Self {
        Self::new(
            SyncTrigger::BackgroundMaintenance,
            scope,
            SyncVisibility::Silent,
            reason,
        )
    }

    pub fn for_background_phase(&self) -> Self {
        Self {
            run_id: self.run_id.clone(),
            trigger: SyncTrigger::BackgroundMaintenance,
            scope: self.scope.clone(),
            visibility: match self.visibility {
                SyncVisibility::NonBlocking => SyncVisibility::NonBlocking,
                SyncVisibility::UserVisible | SyncVisibility::Silent => SyncVisibility::Silent,
            },
            reason: match self.reason {
                SyncReason::WarmStartupCalibration => SyncReason::WarmStartupCalibration,
                _ => SyncReason::BackgroundCatchUp,
            },
            advances_cursor: self.advances_cursor,
        }
    }

    pub fn needs_startup_catch_up(&self) -> bool {
        matches!(
            self.trigger,
            SyncTrigger::InitialLogin
                | SyncTrigger::WarmStartupCalibration
                | SyncTrigger::Reconnect
        )
    }

    /// 多端私有数据补偿（如通讯录备注）：静默、不阻塞 UI。
    pub fn silent_multidevice_private_data() -> Self {
        Self::silent_background(SyncScope::Global, SyncReason::CriticalEventCompensation)
    }
}

/// 启动分类：区分冷启动（本地空，首屏需网络 gate）与热启动（本地有数据，本地优先出图 + 静默补齐）。
/// 产品中立行为，沉 core；[connect] 据此选择启动同步上下文，UI 只据 visibility 决定是否展示 loading。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupClass {
    /// 本地无该用户数据：首屏 gate 拉取（可接受略慢）。
    Cold,
    /// 本地已有该用户数据：本地优先出图，网络静默补齐（不阻塞首屏）。
    Warm,
}

impl StartupClass {
    /// `has_local_data`：本地是否已有该用户可展示数据（会话/游标）。
    pub fn classify(has_local_data: bool) -> Self {
        if has_local_data {
            Self::Warm
        } else {
            Self::Cold
        }
    }

    /// 启动同步上下文：冷启动用户可见 gate；热启动静默（不阻塞首屏）。
    pub fn startup_sync_run(self) -> SyncRunContext {
        match self {
            Self::Cold => SyncRunContext::initial_login(),
            Self::Warm => SyncRunContext::warm_start(),
        }
    }

    pub fn is_cold(self) -> bool {
        matches!(self, Self::Cold)
    }
}

#[derive(Clone, Debug)]
pub enum SyncPhase {
    Start,
    Progress,
    Done,
}

#[derive(Clone, Debug, Default)]
pub struct SyncTaskResult {
    pub success: bool,
    pub message: Option<String>,
    pub cursor: Option<String>,
}

impl SyncTaskResult {
    pub fn ok() -> Self {
        Self {
            success: true,
            message: None,
            cursor: None,
        }
    }
    pub fn ok_with_cursor(cursor: impl Into<String>) -> Self {
        Self {
            success: true,
            message: None,
            cursor: Some(cursor.into()),
        }
    }
    pub fn fail(msg: impl Into<String>) -> Self {
        Self {
            success: false,
            message: Some(msg.into()),
            cursor: None,
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/domain/sync/model/sync/run_context_tests.rs"]
mod run_context_tests;

#[derive(Debug, Clone)]
pub(crate) struct CriticalEventQueryPlan {
    pub event_types: Vec<i32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DeleteVisibilityDecision {
    pub apply_to_current_user: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ConversationCursorSelection {
    pub selected_cursor_ms: Option<u64>,
    pub drop_local_incremental_cursor: bool,
    pub force_full_sync: bool,
}
