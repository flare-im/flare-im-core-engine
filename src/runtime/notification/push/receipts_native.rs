use std::collections::{BTreeMap, HashSet, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::domain::config::model::defaults::normalize_tenant_id;
use crate::error::{CoreSdkError, Result};
use crate::infrastructure::platform::files::atomic_file::{remove_if_present, write_atomic};
use crate::infrastructure::transport::http::http_client::is_core_bearer_expired;
use crate::infrastructure::transport::http::{HttpApiResponse, HttpClient};
use crate::runtime::executor::delay;
use crate::runtime::executor::now_millis;
use crate::runtime::executor::run_blocking;
use crate::runtime::executor::spawn_background;
use crate::runtime::executor::timeout;

/// 上报的路径（与推送令牌同一个 Core API 网关）。
const RECEIPTS_PATH: &str = "/api/v1/push/receipts";
/// 队列文件（在数据根下）。
const QUEUE_FILE: &str = "push-receipts.json";
/// 扩展追加回执的日志（在与扩展共用的目录下）。
const EXTENSION_LOG: &str = "receipts.log";
/// 读的时候先改名成它：扩展照样往新的日志里追加，读到一半的不会和新写的混在一起。
const EXTENSION_LOG_READING: &str = "receipts.log.reading";
/// 队列最多多少条，满了丢最旧的。
const MAX_QUEUED: usize = 500;
/// 报过的记住多少条：扩展与应用进程都记了同一条推送时只报一次。
const MAX_REPORTED: usize = 500;
/// 每批最多多少条。
const BATCH: usize = 100;
/// 一次上报最多发几批：其余的等下一次。
const MAX_BATCHES: usize = 5;
/// 没有别的时机时两次上报至少隔多久。
const FLUSH_GAP_MS: i64 = 30_000;
/// 一次请求的时限。
const REQUEST_CAP: Duration = Duration::from_secs(10);
/// 读扩展日志、队列文件的大小上限（扩展自己在 64 KiB 处停止追加）。
const MAX_FILE_BYTES: usize = 256 * 1024;
/// 键与标识的长度上限：扩展写的日志不可信，超长的行当作坏行。
const MAX_FIELD_LEN: usize = 256;
const QUEUE_VERSION: u32 = 1;

/// 一条回执，线上的形状（JSON 驼峰）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Receipt {
    conversation_id: String,
    message_id: String,
    seq: u64,
    collapse_id: String,
    disposition: String,
    provider: String,
    path: String,
    received_at_ms: i64,
}

impl Receipt {
    fn key(&self) -> ReceiptKey {
        (self.collapse_id.clone(), self.seq, self.provider.clone())
    }

    fn same_delivery(&self, other: &Self) -> bool {
        self.seq == other.seq
            && self.collapse_id == other.collapse_id
            && self.provider == other.provider
    }
}

/// 队列里的一条：回执属于哪个账号（只用这个账号的会话报，不上报）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Queued {
    user_id: String,
    tenant_id: String,
    receipt: Receipt,
}

type ReceiptKey = (String, u64, String);
type ReceiptOwner = (String, String);

struct ReportedReceipt {
    owner: ReceiptOwner,
    key: ReceiptKey,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct QueueFile {
    v: u32,
    #[serde(default)]
    queue: Vec<Queued>,
}

/// 扩展写的一行。
#[derive(Debug, Deserialize)]
struct ExtensionLine {
    /// 推送发给的用户（载荷 `uid`）。
    #[serde(default)]
    u: String,
    /// 推送发给的租户（载荷 `tenant_id`）。
    #[serde(default)]
    n: String,
    c: String,
    #[serde(default)]
    m: String,
    #[serde(default)]
    s: u64,
    k: String,
    #[serde(default)]
    d: String,
    p: String,
    #[serde(default)]
    t: i64,
}

#[derive(Deserialize)]
struct Accepted {
    #[serde(default)]
    #[allow(dead_code)]
    accepted: u32,
}

/// 会话装上之后才有的上报通道：设备、会话共用的 Core API 客户端（凭据每批现取，见 [`send_batch`]）、
/// 这个会话的账号，以及它属于哪一代会话。
#[derive(Clone)]
pub(crate) struct ReceiptSender {
    pub device_id: String,
    /// 共享请求上下文的 Core API 客户端：上下文里的凭据随刷新、续期更新。
    pub http: HttpClient,
    pub user_id: String,
    pub tenant_id: String,
    pub epoch: u64,
    pub generation: Arc<AtomicU64>,
}

impl ReceiptSender {
    fn current(&self) -> bool {
        self.generation.load(Ordering::Acquire) == self.epoch
    }
}

#[derive(Default)]
struct State {
    /// 数据根；队列文件在它下面。
    root: Option<PathBuf>,
    queue: VecDeque<Queued>,
    /// 报过的（或被服务端拒掉的），按先后。
    reported: VecDeque<ReportedReceipt>,
    /// 当前会话的账号：记录与上报都只认它。
    owner: Option<ReceiptOwner>,
    owner_generation: u64,
    sender: Option<ReceiptSender>,
    /// 最近一次登记推送令牌时带的应用版本。
    app_version: Option<String>,
    last_flush_ms: i64,
    flush_scheduled: bool,
}

impl State {
    fn known(&self, user_id: &str, tenant_id: &str, receipt: &Receipt) -> bool {
        self.reported.iter().any(|reported| {
            reported.owner.0 == user_id
                && reported.owner.1 == tenant_id
                && reported.key.0 == receipt.collapse_id
                && reported.key.1 == receipt.seq
                && reported.key.2 == receipt.provider
        }) || self.queue.iter().any(|queued| {
            queued.user_id == user_id
                && queued.tenant_id == tenant_id
                && queued.receipt.same_delivery(receipt)
        })
    }

    fn push(&mut self, user_id: &str, tenant_id: &str, receipt: Receipt) -> bool {
        if self.known(user_id, tenant_id, &receipt) {
            return false;
        }
        while self.queue.len() >= MAX_QUEUED {
            self.queue.pop_front();
        }
        self.queue.push_back(Queued {
            user_id: user_id.to_owned(),
            tenant_id: tenant_id.to_owned(),
            receipt,
        });
        true
    }

    fn note_reported(&mut self, owner: &ReceiptOwner, key: ReceiptKey) {
        while self.reported.len() >= MAX_REPORTED {
            self.reported.pop_front();
        }
        self.reported.push_back(ReportedReceipt {
            owner: owner.clone(),
            key,
        });
    }

    /// 队列文件的内容；没有数据根时为 `None`。
    fn snapshot(&self) -> Option<(PathBuf, QueueFile)> {
        let root = self.root.as_ref()?;
        let file = QueueFile {
            v: QUEUE_VERSION,
            queue: self.queue.iter().cloned().collect(),
        };
        Some((root.join(QUEUE_FILE), file))
    }
}

/// 一批上报的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sent {
    /// 服务端收下了。
    Accepted,
    /// 服务端拒掉了（4xx、业务错误）：再报也一样，丢掉。
    Rejected,
    /// 服务端或网络出了问题（5xx、超时、连不上、凭据过期）：留着下次再报。
    Retry,
}

/// 推送到达回执的队列与上报。跨登录保留（队列在数据根下），上报只用当前会话的凭据。
#[derive(Clone)]
pub(crate) struct PushReceipts {
    state: Arc<Mutex<State>>,
    /// 同一时间只有一次上报。
    flushing: Arc<tokio::sync::Mutex<()>>,
    /// Serializes queue restore, log rotation and queue writes.
    files: Arc<tokio::sync::Mutex<()>>,
    /// One background save can wait for the current file operation.
    pending_save: Arc<Semaphore>,
}

impl Default for PushReceipts {
    fn default() -> Self {
        Self {
            state: Arc::default(),
            flushing: Arc::default(),
            files: Arc::default(),
            pending_save: Arc::new(Semaphore::new(1)),
        }
    }
}

impl PushReceipts {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// 数据根（准备会话时）：换了数据根就从那里读出排着的回执。
    pub(crate) async fn set_root(&self, root: PathBuf) {
        if self.lock().root.as_ref() == Some(&root) {
            return;
        }
        let _files = self.files.lock().await;
        if self.lock().root.as_ref() == Some(&root) {
            return;
        }
        let source = root.join(QUEUE_FILE);
        let loaded = run_blocking(move || Ok(load_queue(&source))).await;
        let mut state = self.lock();
        state.root = Some(root);
        state.queue.clear();
        let loaded = loaded.unwrap_or_else(|error| {
            tracing::debug!(%error, "restoring the push receipt queue failed");
            Vec::new()
        });
        for queued in loaded {
            let Queued {
                user_id,
                tenant_id,
                receipt,
            } = queued;
            state.push(&user_id, &tenant_id, receipt);
        }
    }

    /// 当前会话的账号（准备会话、建连时）。别的账号排着的回执用这个会话报不了，丢掉。
    pub(crate) fn set_owner(&self, user_id: &str, tenant_id: &str) {
        let changed = {
            let mut state = self.lock();
            let owner = (user_id.to_owned(), tenant_id.to_owned());
            if state.owner.as_ref() == Some(&owner) {
                false
            } else {
                let before = state.queue.len();
                state
                    .queue
                    .retain(|queued| queued.user_id == owner.0 && queued.tenant_id == owner.1);
                state.owner = Some(owner);
                state.owner_generation = state.owner_generation.wrapping_add(1);
                state.queue.len() != before
            }
        };
        if changed {
            self.schedule_save();
        }
    }

    /// 会话装上了上报通道（建连之后）。
    pub(crate) fn attach(&self, sender: ReceiptSender) {
        self.lock().sender = Some(sender);
    }

    /// 会话结束（登出、断开）：不再记、不再报；排着的留在文件里，下次同一账号登录再报。
    pub(crate) fn detach(&self) {
        let mut state = self.lock();
        state.sender = None;
        state.owner = None;
        state.owner_generation = state.owner_generation.wrapping_add(1);
    }

    /// 最近一次登记推送令牌时带的应用版本。
    pub(crate) fn set_app_version(&self, app_version: Option<String>) {
        self.lock().app_version = app_version;
    }

    /// 应用进程处理了一条属于当前账号的推送（路径 `app`）。
    pub(crate) fn record_app(self: &Arc<Self>, provider: &str, payload: &BTreeMap<String, String>) {
        let text = |key: &str| {
            payload
                .get(key)
                .map(|value| value.trim())
                .filter(|value| !value.is_empty() && value.len() <= MAX_FIELD_LEN)
                .unwrap_or_default()
                .to_owned()
        };
        let receipt = Receipt {
            conversation_id: text("conversation_id"),
            message_id: text("message_id"),
            seq: text("seq").parse().unwrap_or(0),
            collapse_id: text("collapse_id"),
            disposition: text("disposition"),
            provider: provider.to_owned(),
            path: "app".to_owned(),
            received_at_ms: now_millis() as i64,
        };
        if receipt.collapse_id.is_empty() || receipt.conversation_id.is_empty() {
            return;
        }
        let queued = {
            let mut state = self.lock();
            let Some((user_id, tenant_id)) = state.owner.clone() else {
                return;
            };
            state.push(&user_id, &tenant_id, receipt)
        };
        if queued {
            self.schedule_save();
            self.schedule_flush();
        }
    }

    /// 读进扩展记下的回执（路径 `extension`）：改名、读、删。返回读进来的条数。
    pub(crate) async fn ingest(&self, directory: PathBuf) -> usize {
        let scope = {
            let state = self.lock();
            state
                .owner
                .clone()
                .map(|owner| (owner, state.owner_generation))
        };
        let Some((owner, generation)) = scope else {
            return 0;
        };
        let files = self.files.clone().lock_owned().await;
        let receipts = self.clone();
        match run_blocking(move || {
            let _files = files;
            receipts.ingest_files(&directory, &owner, generation)
        })
        .await
        {
            Ok(count) => count,
            Err(error) => {
                tracing::debug!(%error, "ingesting the extension receipt log failed");
                0
            }
        }
    }

    fn ingest_files(
        &self,
        directory: &Path,
        owner: &ReceiptOwner,
        generation: u64,
    ) -> Result<usize> {
        let log = directory.join(EXTENSION_LOG);
        let reading = directory.join(EXTENSION_LOG_READING);
        let mut ingested = 0;
        // Finish any interrupted import before rotating the current log.
        for _ in 0..2 {
            if self.lock().owner_generation != generation || !stage_extension_log(&log, &reading)? {
                break;
            }
            let bytes = read_bounded(&reading).unwrap_or_default();
            let parsed = parse_extension_log(&bytes, &owner.0, &owner.1);
            let snapshot = {
                let mut state = self.lock();
                if state.owner_generation != generation {
                    break;
                }
                let matched_owner = !parsed.is_empty();
                for receipt in parsed {
                    ingested += usize::from(state.push(&owner.0, &owner.1, receipt));
                }
                matched_owner.then(|| state.snapshot()).flatten()
            };
            // Keep the staged log for retry if storing its receipts fails.
            write_queue(snapshot)?;
            if self.lock().owner_generation != generation {
                break;
            }
            remove_if_present(&reading).map_err(storage_error)?;
        }
        Ok(ingested)
    }

    /// 有新回执时登记一次上报：离上一次不到 30 秒就等到 30 秒。
    fn schedule_flush(self: &Arc<Self>) {
        let wait_ms = {
            let mut state = self.lock();
            if state.flush_scheduled || state.sender.is_none() {
                return;
            }
            state.flush_scheduled = true;
            (state.last_flush_ms + FLUSH_GAP_MS - now_millis() as i64).max(0)
        };
        let receipts = Arc::downgrade(self);
        spawn_background(async move {
            delay(Duration::from_millis(wait_ms as u64)).await;
            if let Some(receipts) = receipts.upgrade() {
                receipts.lock().flush_scheduled = false;
                receipts.flush().await;
            }
        });
    }

    /// 报一次：当前账号排着的回执按批发出去。已有一次在报、没有上报通道时什么都不做。
    pub(crate) async fn flush(&self) {
        let Ok(_flushing) = self.flushing.try_lock() else {
            return;
        };
        for _ in 0..MAX_BATCHES {
            let (sender, batch, app_version) = {
                let state = self.lock();
                let (Some(sender), Some((user_id, tenant_id))) =
                    (state.sender.clone(), state.owner.clone())
                else {
                    return;
                };
                if !sender.current() || sender.user_id != user_id || sender.tenant_id != tenant_id {
                    return;
                }
                let batch: Vec<Receipt> = state
                    .queue
                    .iter()
                    .filter(|queued| queued.user_id == user_id && queued.tenant_id == tenant_id)
                    .take(BATCH)
                    .map(|queued| queued.receipt.clone())
                    .collect();
                if batch.is_empty() {
                    return;
                }
                (sender, batch, state.app_version.clone().unwrap_or_default())
            };
            let body = serde_json::json!({
                "deviceId": sender.device_id,
                "appVersion": app_version,
                "receipts": batch,
            });
            // 会话换代了、或手上没有凭据：这批留着，下次同一账号的会话再报。
            let Some(sent) = send_batch(&sender, &body).await else {
                return;
            };
            if !self.complete_report(&sender, &batch, sent) {
                return;
            }
            self.save(None).await;
        }
    }

    fn complete_report(&self, sender: &ReceiptSender, batch: &[Receipt], sent: Sent) -> bool {
        let mut state = self.lock();
        let Some(owner) = state.owner.clone().filter(|owner| {
            sender.current() && owner.0 == sender.user_id && owner.1 == sender.tenant_id
        }) else {
            return false;
        };
        state.last_flush_ms = now_millis() as i64;
        if sent == Sent::Retry {
            tracing::debug!(count = batch.len(), "push receipts kept for a later report");
            return false;
        }
        if sent == Sent::Rejected {
            tracing::debug!(count = batch.len(), "push receipts rejected; dropped");
        }
        let keys: HashSet<_> = batch.iter().map(Receipt::key).collect();
        state.queue.retain(|queued| {
            queued.user_id != owner.0
                || queued.tenant_id != owner.1
                || !keys.contains(&queued.receipt.key())
        });
        for key in keys {
            state.note_reported(&owner, key);
        }
        true
    }

    fn schedule_save(&self) {
        if self.lock().root.is_none() {
            return;
        }
        let Ok(pending) = self.pending_save.clone().try_acquire_owned() else {
            return;
        };
        let receipts = self.clone();
        spawn_background(async move { receipts.save(Some(pending)).await });
    }

    async fn save(&self, pending: Option<OwnedSemaphorePermit>) {
        let files = self.files.clone().lock_owned().await;
        let receipts = self.clone();
        let result = run_blocking(move || {
            let _files = files;
            let snapshot = {
                let state = receipts.lock();
                // Allow the next save to queue as soon as this snapshot is captured.
                drop(pending);
                state.snapshot()
            };
            write_queue(snapshot)
        })
        .await;
        if let Err(error) = result {
            tracing::debug!(%error, "saving the push receipt queue failed");
        }
    }
}

/// 用会话当前的接入凭据发一批。
///
/// 凭据每批从共享请求上下文现取（令牌刷新、宿主递来新令牌、别的请求续期之后都是新的那枚），钉在这一次
/// 请求上，绝不借用下一个账号的：先取凭据、再核对这一代会话还在。登出、换账号时总是先换代、后换上下文里
/// 的凭据，所以核对通过时取到的一定是这个账号的。
///
/// Core 答凭据过期（401 `TOKEN_EXPIRED`）时和别的 Core 请求一样续期一次：上下文里已经换了新的就用它，
/// 否则走上下文的续期（只为取凭据时的那个凭据主人续期，主人换过就不续）；换到了、会话也还在，就用新的再发一次。续期没换到新的（刷新确实失败了），或答的是
/// 别的 401（和别的 Core 请求一样不续期），才按 401 留着下次再报。会话已经换代、或上下文里没有凭据时为
/// `None`（这批不动）。
async fn send_batch(sender: &ReceiptSender, body: &serde_json::Value) -> Option<Sent> {
    let (mut bearer, epoch) = sender.http.current_core_bearer_with_epoch().await?;
    let mut renewed = false;
    loop {
        if !sender.current() {
            return None;
        }
        let http = sender
            .http
            .pinned_core_auth(bearer.clone(), &sender.user_id, &sender.tenant_id)
            .await;
        if !sender.current() {
            return None;
        }
        let response = timeout(
            REQUEST_CAP,
            http.post::<_, HttpApiResponse<Accepted>>(RECEIPTS_PATH, body),
        )
        .await;
        let error = match response {
            Ok(Ok(response)) if response.is_success() => return Some(Sent::Accepted),
            Ok(Ok(_)) => return Some(Sent::Rejected),
            Ok(Err(error)) => error,
            Err(_) => return Some(Sent::Retry),
        };
        if renewed || !is_core_bearer_expired(&error) {
            return Some(classify_error(&error));
        }
        renewed = true;
        let fresh = match sender
            .http
            .current_core_bearer_with_epoch()
            .await
            .filter(|(current, owner)| *owner == epoch && *current != bearer)
        {
            Some((current, _)) => Some(current),
            None => sender.http.renew_core_bearer(&bearer, epoch).await,
        };
        match fresh {
            Some(fresh) => bearer = fresh,
            None => return Some(classify_error(&error)),
        }
    }
}

/// 4xx 是这批回执本身的问题，丢掉；凭据过期（401，续期也没换到新的）、超时（408）、限流（429）、5xx 与
/// 网络错误下次再报。
fn classify_error(error: &CoreSdkError) -> Sent {
    let status = error
        .as_localized()
        .and_then(|error| error.params)
        .and_then(|params| params.get("httpStatus").cloned())
        .and_then(|status| status.parse::<u16>().ok());
    match status {
        Some(401 | 408 | 429) => Sent::Retry,
        Some(400..=499) => Sent::Rejected,
        _ => Sent::Retry,
    }
}

/// 读一个不太大的文件；不存在、读不了、超过上限时为 `None`。
fn read_bounded(path: &Path) -> Option<Vec<u8>> {
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(u64::try_from(MAX_FILE_BYTES + 1).ok()?)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= MAX_FILE_BYTES).then_some(bytes)
}

fn load_queue(path: &Path) -> Vec<Queued> {
    read_bounded(path)
        .and_then(|bytes| serde_json::from_slice::<QueueFile>(&bytes).ok())
        .filter(|file| file.v == QUEUE_VERSION)
        .map(|file| file.queue)
        .unwrap_or_default()
}

fn storage_error(error: impl std::fmt::Display) -> CoreSdkError {
    CoreSdkError::system(error.to_string())
}

fn stage_extension_log(log: &Path, reading: &Path) -> Result<bool> {
    use std::io::ErrorKind::NotFound;
    match std::fs::symlink_metadata(reading) {
        Ok(_) => return Ok(true),
        Err(error) if error.kind() == NotFound => {}
        Err(error) => return Err(storage_error(error)),
    }
    match std::fs::rename(log, reading) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == NotFound => Ok(false),
        Err(error) => Err(storage_error(error)),
    }
}

fn write_queue(snapshot: Option<(PathBuf, QueueFile)>) -> Result<()> {
    if let Some((path, queue)) = snapshot {
        write_atomic(&path, &encode_queue(&queue)?).map_err(storage_error)?;
    }
    Ok(())
}

fn encode_queue(file: &QueueFile) -> Result<Vec<u8>> {
    #[derive(Serialize)]
    struct QueueSnapshot<'a> {
        v: u32,
        queue: &'a [Queued],
    }
    let encode = |start: usize| {
        serde_json::to_vec(&QueueSnapshot {
            v: file.v,
            queue: &file.queue[start..],
        })
        .map_err(storage_error)
    };
    let bytes = encode(0)?;
    if bytes.len() <= MAX_FILE_BYTES {
        return Ok(bytes);
    }
    // Preserve the largest suffix that fits the same byte limit used for restore.
    let (mut first, mut end) = (1, file.queue.len());
    while first < end {
        let middle = first + (end - first) / 2;
        if encode(middle)?.len() <= MAX_FILE_BYTES {
            end = middle;
        } else {
            first = middle + 1;
        }
    }
    encode(first)
}

/// 扩展日志：一行一个 JSON 对象。坏行、缺键、认不得的通道跳过；推送发给的不是这个账号（`u` 用户、
/// `n` 租户与当前会话不同，或没写）的行丢掉：别人的推送不记到正好登录着的人头上。租户与推送入口认载荷时
/// 一样比：没写的不算，`default` 按默认租户算。
fn parse_extension_log(bytes: &[u8], user_id: &str, tenant_id: &str) -> Vec<Receipt> {
    let field = |value: &str| {
        let value = value.trim();
        (!value.is_empty() && value.len() <= MAX_FIELD_LEN).then(|| value.to_owned())
    };
    let owned = |line: &ExtensionLine| {
        field(&line.u).is_some_and(|user| user == user_id)
            && field(&line.n).is_some_and(|tenant| normalize_tenant_id(tenant) == tenant_id)
    };
    bytes
        .split(|byte| *byte == b'\n')
        .filter_map(|line| serde_json::from_slice::<ExtensionLine>(line).ok())
        .filter(owned)
        .filter_map(|line| {
            let provider = field(&line.p).filter(|provider| {
                matches!(provider.as_str(), "apns" | "fcm" | "getui" | "jpush")
            })?;
            Some(Receipt {
                conversation_id: field(&line.c)?,
                message_id: field(&line.m).unwrap_or_default(),
                seq: line.s,
                collapse_id: field(&line.k)?,
                disposition: field(&line.d).unwrap_or_default(),
                provider,
                path: "extension".to_owned(),
                received_at_ms: line.t,
            })
        })
        .collect()
}

#[cfg(test)]
#[path = "../../../../tests/unit/runtime/notification/push/receipts/native/tests.rs"]
mod tests;
