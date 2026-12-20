//! 远程推送的无界面入口：`handleRemoteMessage` 与 `resolveNotificationTap`。
//!
//! 平台推送包收到一条推送（APNs、FCM、个推）就把载荷交给这里，引擎在 150 ms 内答复该怎么展示，
//! 不等网络。链路在线时提示由引擎负责（谁确认谁负责提示），链路不在时由推送通道负责；两条路用同一个
//! 合并键，所以这里按合并键和 seq 去重：链路上已经提示过的、重复或乱序到达的推送不再响，本地已读
//! 覆盖了的改为清除。平台给了后台执行时间时顺带唤醒链路做一次增量同步，答复不等它。
//!
//! 属于当前账号的推送都记一条到达回执（路径 `app`，见 [`crate::runtime::notification::push::receipts`]）；唤醒补完同步
//! 之后把排着的回执报上去。
//!
//! 浏览器没有系统推送：wasm 构建一律返回 OperationNotSupported，不做任何判断。
pub use crate::domain::notification::model::push::{
    HandleRemoteMessageRequest, NotificationTapResult, RemoteMessageOutcome,
    ResolveNotificationTapRequest,
};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::domain::ConversationStore;
use crate::domain::config::model::defaults::normalize_app_id;
use crate::domain::conversation::is_user_inbox;
pub use crate::domain::notification::NotificationPresentation;
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::runtime::executor::spawn_background;
use crate::runtime::executor::timeout;
use crate::runtime::link::{LinkHandle, WakeSource};
use crate::runtime::notification::push::receipts::PushReceipts;
use crate::runtime::notification::{AlertLedger, AlertSkip, NotifyCenter};

/// 读本地已读进度的时限。整个调用要在 150 ms 内答复：读不完就当没读到，照常展示。
const READ_STATE_CAP: Duration = Duration::from_millis(100);
/// 合并键、分组键的长度上限。
const MAX_KEY_LEN: usize = 128;

/// 推送任务的处置（载荷 `disposition`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Disposition {
    Loud,
    Quiet,
    Clear,
    BadgeOnly,
    RecallReplace,
    Digest,
}

impl Disposition {
    fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "loud" => Self::Loud,
            "quiet" => Self::Quiet,
            "clear" => Self::Clear,
            "badge_only" => Self::BadgeOnly,
            "recall_replace" => Self::RecallReplace,
            "digest" => Self::Digest,
            _ => return None,
        })
    }

    /// 要展示一条通知（新通知或原地替换）。
    fn shows(self) -> bool {
        matches!(
            self,
            Self::Loud | Self::Quiet | Self::RecallReplace | Self::Digest
        )
    }

    /// 不指向某个会话里的某条消息：只改角标的，以及跨会话的摘要（设备级合并键，不带会话与 seq，
    /// 不同会话的 seq 不可比）。
    fn spans_conversations(self) -> bool {
        matches!(self, Self::BadgeOnly | Self::Digest)
    }
}

/// 提示等级（载荷 `alert_class`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AlertClass {
    None,
    Silent,
    Normal,
    Mention,
    Urgent,
}

impl AlertClass {
    fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "none" => Self::None,
            "silent" => Self::Silent,
            "normal" => Self::Normal,
            "mention" => Self::Mention,
            "urgent" => Self::Urgent,
            _ => return None,
        })
    }
}

/// 载荷里认得的字段。
struct RemotePayload<'a> {
    uid: &'a str,
    app_id: String,
    conversation_id: &'a str,
    message_id: &'a str,
    seq: u64,
    collapse_id: &'a str,
    thread_id: &'a str,
    disposition: Disposition,
    alert_class: AlertClass,
    count: u32,
    badge: Option<u32>,
    title: &'a str,
    body: &'a str,
    sound: bool,
    vibrate: bool,
    /// 业务给的点击目标（不透明），没有时为空。
    route: &'a str,
    /// 用户收件箱里的个人通知：不是会话，没有 seq，按消息 ID 记一次。
    inbox: bool,
}

impl<'a> RemotePayload<'a> {
    /// 取出认得的字段。缺了必需的键，或某个值认不得（未知的处置或提示等级、数字解析不了）时为
    /// `None`，按 malformed 忽略：服务端总是带齐这些键，认不得说明载荷不是这一版的。
    fn parse(payload: &'a BTreeMap<String, String>) -> Option<Self> {
        let text = move |key: &str| {
            payload
                .get(key)
                .map(|value| value.trim())
                .filter(|value| !value.is_empty())
        };
        let uid = text("uid")?;
        let app_id = normalize_app_id(text("app_id")?);
        let collapse_id = text("collapse_id").filter(|value| plain_key(value))?;
        let disposition = Disposition::parse(text("disposition")?)?;
        // 只改角标的、跨会话的摘要不指向哪个会话的哪条消息；其余处置都要有会话与 seq 才能去重、
        // 才能判断已读。
        let conversation_id = match text("conversation_id") {
            Some(value) => value,
            None if disposition.spans_conversations() => "",
            None => return None,
        };
        let seq = match text("seq") {
            Some(value) => value.parse::<u64>().ok()?,
            None => 0,
        };
        let inbox = is_user_inbox(conversation_id) && text("message_id").is_some();
        if seq == 0 && !disposition.spans_conversations() && !inbox {
            return None;
        }
        let alert_class = match text("alert_class") {
            Some(value) => AlertClass::parse(value)?,
            None => AlertClass::Normal,
        };
        let count = match text("count") {
            Some(value) => value.parse::<u32>().ok()?.max(1),
            None => 1,
        };
        let badge = match text("badge") {
            Some(value) => Some(value.parse::<u32>().ok()?),
            None => None,
        };
        let flag = |key| match text(key) {
            Some("1") => Some(true),
            Some("0") | None => Some(false),
            Some(_) => None,
        };
        let thread_id = match text("thread_id") {
            Some(value) if plain_key(value) => value,
            Some(_) => return None,
            None => collapse_id,
        };
        Some(Self {
            uid,
            app_id,
            conversation_id,
            message_id: text("message_id").unwrap_or(""),
            seq,
            collapse_id,
            thread_id,
            disposition,
            alert_class,
            count,
            badge,
            title: payload.get("title").map_or("", String::as_str),
            body: payload.get("body").map_or("", String::as_str),
            sound: flag("sound")?,
            vibrate: flag("vibrate")?,
            route: text("route").unwrap_or(""),
            inbox,
        })
    }

    /// 载荷是不是发给这个账号（用户与应用）的。
    fn owned_by(&self, user_id: &str, app_id: &str) -> bool {
        self.uid == user_id && self.app_id == app_id
    }
}

/// 合并键、分组键：不长、没有空白与控制字符。
fn plain_key(value: &str) -> bool {
    value.len() <= MAX_KEY_LEN && !value.chars().any(|c| c.is_control() || c.is_whitespace())
}

fn not_supported() -> CoreSdkError {
    CoreSdkError::localized(
        ErrorCode::OperationNotSupported,
        "remote push handling requires a native host",
    )
}

fn outcome(action: &str, badge: Option<u32>) -> RemoteMessageOutcome {
    RemoteMessageOutcome {
        action: action.to_owned(),
        presentation: None,
        clear_collapse_ids: Vec::new(),
        badge,
        reason: None,
    }
}

fn ignored(reason: &str, badge: Option<u32>) -> RemoteMessageOutcome {
    RemoteMessageOutcome {
        reason: Some(reason.to_owned()),
        ..outcome("ignore", badge)
    }
}

fn cleared(collapse_id: &str, badge: Option<u32>) -> RemoteMessageOutcome {
    RemoteMessageOutcome {
        clear_collapse_ids: vec![collapse_id.to_owned()],
        ..outcome("clear", badge)
    }
}

fn skipped(skip: AlertSkip, badge: Option<u32>) -> RemoteMessageOutcome {
    ignored(
        match skip {
            AlertSkip::AlreadyAlerted => "alreadyAlerted",
            AlertSkip::Stale => "stale",
        },
        badge,
    )
}

/// 安卓通知渠道：@我、紧急各有一个；静默更新用安静的渠道；其余都是普通消息。
fn channel(payload: &RemotePayload<'_>) -> &'static str {
    match payload.alert_class {
        AlertClass::Mention => "mentions",
        AlertClass::Urgent => "urgent",
        _ if payload.disposition == Disposition::Quiet => "quiet",
        _ => "messages",
    }
}

/// 一条（已确认属于当前账号的）推送该怎么展示。`read_seq` 是本地已读进度，读不到为 `None`。
fn decide(
    payload: &RemotePayload<'_>,
    alerts: &AlertLedger,
    read_seq: Option<u64>,
) -> RemoteMessageOutcome {
    let badge = payload.badge;
    let collapse_id = payload.collapse_id;
    match payload.disposition {
        Disposition::BadgeOnly => outcome("badgeOnly", badge),
        Disposition::Clear => match alerts.claim_clear(collapse_id, payload.seq) {
            Ok(()) => cleared(collapse_id, badge),
            Err(skip) => skipped(skip, badge),
        },
        // 摘要跨会话、不带 seq：不进按会话 seq 记账的台账，也没有本地已读可比。设备级合并键让新的
        // 一条覆盖旧的，同一条重投也只是原地覆盖。
        Disposition::Digest => presented(payload, true, badge),
        disposition => {
            // 本地已读覆盖了这条：不该再提示，同一合并键上的通知也该撤掉。展示着的若已是已读之后的
            // 新消息就不撤（台账判定为过时）。收件箱没有已读进度。
            if let Some(read_seq) =
                read_seq.filter(|read_seq| !payload.inbox && *read_seq >= payload.seq)
            {
                return match alerts.claim_clear(collapse_id, read_seq) {
                    Ok(()) => cleared(collapse_id, badge),
                    Err(skip) => skipped(skip, badge),
                };
            }
            let replace = disposition == Disposition::RecallReplace;
            // 收件箱通知没有 seq，台账记成 1：链路上提示过的同一条不再响。
            if let Err(skip) = alerts.claim_alert(collapse_id, payload.seq.max(1), replace) {
                return skipped(skip, badge);
            }
            presented(payload, disposition == Disposition::Loud, badge)
        }
    }
}

/// 展示意图：`present` 为真时是要响的新通知，否则是原地静默替换。
fn presented(
    payload: &RemotePayload<'_>,
    present: bool,
    badge: Option<u32>,
) -> RemoteMessageOutcome {
    RemoteMessageOutcome {
        presentation: Some(NotificationPresentation {
            collapse_id: payload.collapse_id.to_owned(),
            thread_id: payload.thread_id.to_owned(),
            // 收件箱不是会话：点开去哪由 route 说。
            conversation_id: if payload.inbox {
                String::new()
            } else {
                payload.conversation_id.to_owned()
            },
            message_id: payload.message_id.to_owned(),
            seq: payload.seq,
            title: payload.title.to_owned(),
            body: payload.body.to_owned(),
            count: payload.count,
            sound: present && payload.sound,
            vibrate: present && payload.vibrate,
            channel: channel(payload).to_owned(),
            route: (!payload.route.is_empty()).then(|| payload.route.to_owned()),
        }),
        ..outcome(if present { "present" } else { "update" }, badge)
    }
}

/// 本地已读进度（会话的 last_read_seq）。限时读：读不完、读失败、本地没有这个会话都当没有。
async fn local_read_seq(
    conversations: &dyn ConversationStore,
    conversation_id: &str,
) -> Option<u64> {
    match timeout(READ_STATE_CAP, conversations.get(conversation_id)).await {
        Ok(Ok(conversation)) => conversation.map(|conversation| conversation.last_read_seq),
        Ok(Err(error)) => {
            tracing::debug!(%error, "reading the read state for a push failed; presenting without it");
            None
        }
        Err(_) => {
            tracing::debug!("reading the read state for a push timed out; presenting without it");
            None
        }
    }
}

/// 点开的通知去哪个会话、哪条消息。不是当前账号的一律什么都不给。
fn resolve_tap(
    account: Option<(&str, &str)>,
    payload: &BTreeMap<String, String>,
) -> NotificationTapResult {
    let text = move |key: &str| {
        payload
            .get(key)
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
    };
    let (Some((user_id, app_id)), Some(uid), Some(app)) =
        (account, text("uid"), text("app_id"))
    else {
        return NotificationTapResult::default();
    };
    if uid != user_id || normalize_app_id(app) != app_id {
        return NotificationTapResult::default();
    }
    let route = text("route").map(ToOwned::to_owned);
    let Some(conversation_id) = text("conversation_id") else {
        // Pure route-only inbox notice without a conversation id.
        if route.is_none() {
            return NotificationTapResult::default();
        }
        return NotificationTapResult {
            message_id: text("message_id").map(ToOwned::to_owned),
            route,
            ..NotificationTapResult::default()
        };
    };
    // 收件箱里的个人通知不是会话：只给消息与 route，去哪由业务解释 route。
    if is_user_inbox(conversation_id) {
        return NotificationTapResult {
            message_id: text("message_id").map(ToOwned::to_owned),
            route,
            ..NotificationTapResult::default()
        };
    }
    NotificationTapResult {
        conversation_id: Some(conversation_id.to_owned()),
        message_id: text("message_id").map(ToOwned::to_owned),
        seq: text("seq")
            .and_then(|seq| seq.parse::<u64>().ok())
            .filter(|seq| *seq > 0),
        route,
    }
}

/// 收推送那一刻要用到的会话事实。
#[derive(Clone)]
pub(crate) struct InboxSession {
    pub user_id: String,
    /// 规整过的应用（与载荷里的比较前同样规整）。
    pub app_id: String,
    /// 本地已读进度从这里读。
    pub conversations: Arc<dyn ConversationStore>,
    /// 这一个登录会话的提示台账：链路确认了的也记在里面。
    pub alerts: Arc<AlertLedger>,
    pub notify: Arc<NotifyCenter>,
    /// 推送唤醒交给链路状态机。
    pub link: LinkHandle,
}

/// 推送入口持有的会话事实：登录准备好、建连开始时装上，登出、断开时卸下。读它不拿客户端的锁，
/// 推送入口因此不会被登录、建连挡住。
#[derive(Default)]
pub(crate) struct PushInbox {
    session: Mutex<Option<InboxSession>>,
    /// 到达回执：跨登录保留（队列在数据根下）。
    receipts: Arc<PushReceipts>,
}

impl PushInbox {
    fn lock(&self) -> MutexGuard<'_, Option<InboxSession>> {
        self.session
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn attach(&self, session: InboxSession) {
        *self.lock() = Some(session);
    }

    pub fn detach(&self) {
        *self.lock() = None;
    }

    fn session(&self) -> Option<InboxSession> {
        self.lock().clone()
    }

    /// 到达回执的队列与上报。
    pub fn receipts(&self) -> &Arc<PushReceipts> {
        &self.receipts
    }

    /// `handleRemoteMessage`：150 ms 内答复，不等网络。统一作为系统通知由平台推送包展示。
    pub async fn handle(
        &self,
        request: HandleRemoteMessageRequest,
    ) -> Result<RemoteMessageOutcome> {
        if cfg!(target_arch = "wasm32") {
            return Err(not_supported());
        }
        if !matches!(
            request.provider.as_str(),
            "apns" | "fcm" | "getui" | "jpush"
        ) {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "unknown push provider",
            ));
        }
        let Some(payload) = RemotePayload::parse(&request.payload) else {
            return Ok(ignored("malformed", None));
        };
        let Some(session) = self.session() else {
            return Ok(ignored("notLoggedIn", None));
        };
        if !payload.owned_by(&session.user_id, &session.app_id) {
            return Ok(ignored("otherAccount", None));
        }
        // 推送到了：记一条到达回执（重复、乱序到达的也算到达，按合并键与 seq 去重）。
        self.receipts
            .record_app(&request.provider, &request.payload);
        if let Some(budget_ms) = request.budget_ms.filter(|budget_ms| *budget_ms > 0) {
            // 唤醒只交给链路状态机，不等建连；展示意图不依赖它。补完同步之后顺带把回执报上去。
            let link = session.link.clone();
            let receipts = self.receipts.clone();
            spawn_background(async move {
                let budget = Duration::from_millis(u64::from(budget_ms));
                if link.wake_until_ready(WakeSource::Push, budget).await {
                    receipts.flush().await;
                }
            });
        }
        let read_seq =
            if payload.disposition.shows() && !payload.conversation_id.is_empty() && !payload.inbox
            {
                local_read_seq(&*session.conversations, payload.conversation_id).await
            } else {
                None
            };
        let mut result = decide(&payload, &session.alerts, read_seq);
        if let Some(presentation) = result.presentation.as_mut()
            && !session.notify.route_remote_presentation(presentation).await
        {
            return Ok(outcome("badgeOnly", result.badge));
        }
        Ok(result)
    }

    /// `resolveNotificationTap`：点开的通知去哪个会话、哪条消息；不是当前账号的什么都不给。
    pub fn resolve_tap(
        &self,
        request: &ResolveNotificationTapRequest,
    ) -> Result<NotificationTapResult> {
        if cfg!(target_arch = "wasm32") {
            return Err(not_supported());
        }
        let session = self.session();
        Ok(resolve_tap(
            session
                .as_ref()
                .map(|session| (session.user_id.as_str(), session.app_id.as_str())),
            &request.payload,
        ))
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../../tests/unit/runtime/notification/push/inbox/tests.rs"]
mod tests;
