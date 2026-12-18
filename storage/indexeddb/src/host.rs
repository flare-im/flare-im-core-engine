//! JS IndexedDB host bridge for WASM production storage.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use flare_im_core_engine::model::Conversation;
use flare_im_core_engine::model::IMMessage;
use flare_im_core_engine::storage::{PendingSendVo, StoredMessage, StoredPendingSend};
use flare_im_core_engine::{CoreSdkError, ErrorCode, Result};
use js_sys::Function;
use serde::{Deserialize, Serialize};
use serde_wasm_bindgen::Serializer;
use wasm_bindgen::JsCast;
use wasm_bindgen::JsValue;
use wasm_bindgen_futures::JsFuture;

thread_local! {
    // Only the JS functions live on the browser thread. Stores carry the runtime's own key.
    static CALLBACKS: RefCell<HashMap<u64, Rc<StorageCallbacks>>> = RefCell::new(HashMap::new());
}

pub(crate) struct StorageHost {
    id: u64,
    closed: AtomicBool,
    revision: AtomicU64,
}

impl Default for StorageHost {
    fn default() -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            closed: AtomicBool::new(false),
            revision: AtomicU64::new(0),
        }
    }
}

impl StorageHost {
    pub(crate) fn set(&self, host: &JsValue) -> Result<()> {
        let callbacks = Rc::new(StorageCallbacks::from_js(host)?);
        self.ensure_open()?;
        CALLBACKS.with(|slots| slots.borrow_mut().insert(self.id, callbacks));
        self.revision.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }

    pub(crate) fn clear(&self) {
        CALLBACKS.with(|slots| slots.borrow_mut().remove(&self.id));
        self.revision.fetch_add(1, Ordering::AcqRel);
    }

    pub(crate) fn close(&self) {
        self.closed.store(true, Ordering::Release);
        self.clear();
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    pub(crate) fn ensure_open(&self) -> Result<()> {
        if self.is_closed() {
            return Err(CoreSdkError::localized(
                ErrorCode::NotConnected,
                "storage host closed",
            ));
        }
        Ok(())
    }

    pub(crate) fn configured(&self) -> bool {
        CALLBACKS.with(|slots| slots.borrow().contains_key(&self.id))
    }

    fn callbacks(&self) -> Result<Rc<StorageCallbacks>> {
        self.ensure_open()?;
        CALLBACKS
            .with(|slots| slots.borrow().get(&self.id).cloned())
            .ok_or_else(|| {
                CoreSdkError::localized(ErrorCode::NotConnected, "storage host unavailable")
            })
    }
}

impl Drop for StorageHost {
    fn drop(&mut self) {
        let _ = CALLBACKS.try_with(|slots| slots.borrow_mut().remove(&self.id));
    }
}

#[derive(Clone)]
pub(crate) struct StorageAccount {
    pub(crate) host: Arc<StorageHost>,
    pub(crate) scope: String,
    retired: Arc<AtomicBool>,
    host_revision: u64,
}

impl StorageAccount {
    pub(crate) fn new(host: Arc<StorageHost>, scope: String) -> Self {
        let host_revision = host.revision.load(Ordering::Acquire);
        Self {
            host,
            scope,
            retired: Arc::new(AtomicBool::new(false)),
            host_revision,
        }
    }

    pub(crate) fn retire(&self) {
        self.retired.store(true, Ordering::Release);
    }

    pub(crate) fn ensure_open(&self) -> Result<()> {
        if self.retired.load(Ordering::Acquire)
            || self.host.revision.load(Ordering::Acquire) != self.host_revision
        {
            return Err(CoreSdkError::localized(
                ErrorCode::NotConnected,
                "storage account retired",
            ));
        }
        self.host.ensure_open()
    }

    fn callbacks(&self) -> Result<Rc<StorageCallbacks>> {
        self.ensure_open()?;
        self.host.callbacks()
    }

    pub(crate) async fn acquire_writer(&self) -> Result<Option<Function>> {
        if !self.host.configured() {
            return Ok(None);
        }
        let callbacks = self.callbacks()?;
        let Some(acquire) = callbacks.acquire_account_writer.as_ref() else {
            return Ok(None);
        };
        let payload = to_host_value(
            &serde_json::json!({ "userId": self.scope }),
            "storage writer",
        )?;
        let lease = call_host(acquire, &payload).await?;
        if lease.is_null() {
            return Err(CoreSdkError::localized(
                ErrorCode::LocalStoreInUse,
                "sdk.storage.account_in_use",
            ));
        }
        lease.dyn_into::<Function>().map(Some).map_err(|_| {
            CoreSdkError::localized(
                ErrorCode::ConfigurationError,
                "storage host did not return a writer release function",
            )
        })
    }
}

impl flare_im_core_engine::model::media::port::CopyImageAccount for StorageAccount {
    fn active_partition(&self) -> Result<&str> {
        self.ensure_open()?;
        Ok(&self.scope)
    }
}

/// The JS storage host's methods, read by name and bound to the host object when it
/// is installed, so a host never depends on the order of its callbacks.
struct StorageCallbacks {
    acquire_account_writer: Option<Function>,
    invalidate_media_cache: Option<Function>,
    cache_sent_picture: Option<Function>,
    load_snapshot: Function,
    read_messages: Option<Function>,
    commit_projection: Option<Function>,
    commit_outgoing: Function,
    save_message: Function,
    save_messages: Option<Function>,
    save_conversation: Function,
    save_cursor: Function,
    save_pending_send: Function,
    delete_message: Function,
    delete_conversation: Function,
    delete_pending_send: Function,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct SnapshotPayload {
    #[serde(default)]
    pub messages: Vec<StoredMessage>,
    #[serde(default, rename = "previewRepairs")]
    pub preview_repairs: Vec<StoredMessage>,
    #[serde(default)]
    pub conversations: Vec<Conversation>,
    #[serde(default)]
    pub cursors: std::collections::HashMap<String, String>,
    #[serde(default, rename = "pendingSends")]
    pub pending_sends: Vec<StoredPendingSend>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PersistMessageArgs<'a> {
    user_id: &'a str,
    message: &'a StoredMessage,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PersistMessagesArgs<'a> {
    user_id: &'a str,
    messages: &'a [StoredMessage],
    previews: Vec<Conversation>,
    redacted_ids: Vec<(String, String)>,
}

#[derive(Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub(crate) enum MessageRead {
    Ids {
        ids: Vec<String>,
    },
    Timeline {
        conversation_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        before_seq: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        after_seq: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        limit: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        oldest_seq: Option<f64>,
    },
    Search {
        #[serde(skip_serializing_if = "Option::is_none")]
        after_key: Option<String>,
        limit: u16,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ReadMessagesArgs<'a> {
    user_id: &'a str,
    #[serde(flatten)]
    query: MessageRead,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PersistConversationArgs<'a> {
    user_id: &'a str,
    conversation: &'a Conversation,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PersistCursorArgs<'a> {
    user_id: &'a str,
    key: &'a str,
    value: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PersistPendingSendArgs<'a> {
    user_id: &'a str,
    entry: &'a StoredPendingSend,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DeleteIdArgs<'a> {
    user_id: &'a str,
    id: &'a str,
}

async fn call_host(function: &Function, payload: &JsValue) -> Result<JsValue> {
    let promise = function
        .call1(&JsValue::NULL, payload)
        .map_err(|e| CoreSdkError::system(format!("storage host call failed: {e:?}")))?;
    if promise.is_instance_of::<js_sys::Promise>() {
        return JsFuture::from(js_sys::Promise::from(promise))
            .await
            .map_err(|e| CoreSdkError::system(format!("storage host promise failed: {e:?}")));
    }
    Ok(promise)
}

pub(crate) async fn call_host_void(function: &Function, payload: &JsValue) -> Result<()> {
    call_host(function, payload).await.map(|_| ())
}

async fn call_host_string(function: &Function, payload: &JsValue) -> Result<String> {
    let value = call_host(function, payload).await?;
    if value.is_null() || value.is_undefined() {
        return Ok(String::new());
    }
    value
        .as_string()
        .ok_or_else(|| CoreSdkError::system("storage host returned non-string payload"))
}

fn to_host_value<T: Serialize>(payload: &T, operation: &str) -> Result<JsValue> {
    payload
        .serialize(&Serializer::json_compatible())
        .map_err(|e| CoreSdkError::system(format!("encode {operation} payload failed: {e}")))
}

impl StorageCallbacks {
    fn from_js(host: &JsValue) -> Result<Self> {
        Ok(Self {
            acquire_account_writer: optional_host_method(host, "acquireAccountWriter"),
            invalidate_media_cache: optional_host_method(host, "invalidateMediaCache"),
            cache_sent_picture: optional_host_method(host, "cacheSentPicture"),
            load_snapshot: host_method(host, "loadSnapshot")?,
            read_messages: optional_host_method(host, "readMessages"),
            commit_projection: optional_host_method(host, "commitProjection"),
            commit_outgoing: host_method(host, "commitOutgoing")?,
            save_message: host_method(host, "saveMessage")?,
            save_messages: optional_host_method(host, "saveMessages"),
            save_conversation: host_method(host, "saveConversation")?,
            save_cursor: host_method(host, "saveCursor")?,
            save_pending_send: host_method(host, "savePendingSend")?,
            delete_message: host_method(host, "deleteMessage")?,
            delete_conversation: host_method(host, "deleteConversation")?,
            delete_pending_send: host_method(host, "deletePendingSend")?,
        })
    }
}

/// `host[name]` bound to `host`; an invalid parameter when the host lacks it.
fn host_method(host: &JsValue, name: &str) -> Result<Function> {
    optional_host_method(host, name).ok_or_else(|| {
        CoreSdkError::localized(
            ErrorCode::InvalidParameter,
            format!("storage host has no {name} method"),
        )
    })
}

fn optional_host_method(host: &JsValue, name: &str) -> Option<Function> {
    js_sys::Reflect::get(host, &JsValue::from_str(name))
        .ok()
        .and_then(|value| value.dyn_into::<Function>().ok())
        .map(|method| method.bind0(host))
}

pub(crate) fn loads_messages_on_demand(account: &StorageAccount) -> bool {
    account
        .callbacks()
        .is_ok_and(|host| host.read_messages.is_some())
}

pub(crate) async fn load_snapshot(account: &StorageAccount) -> Result<SnapshotPayload> {
    let host = account.callbacks()?;
    let payload = to_host_value(
        &serde_json::json!({ "userId": account.scope, "metadataOnly": host.read_messages.is_some() }),
        "storage load",
    )?;
    let raw = call_host_string(&host.load_snapshot, &payload).await?;
    if raw.trim().is_empty() {
        return Ok(SnapshotPayload::default());
    }
    flare_im_core_engine::json::from_str(&raw)
        .map_err(|e| CoreSdkError::system(format!("decode storage snapshot failed: {e}")))
}

pub(crate) async fn read_messages(
    account: &StorageAccount,
    query: MessageRead,
) -> Result<Vec<IMMessage>> {
    let raw = read_message_rows(account, query).await?;
    let rows: Vec<StoredMessage> = flare_im_core_engine::json::from_str(&raw)
        .map_err(|e| CoreSdkError::system(format!("decode stored message rows failed: {e}")))?;
    rows.into_iter().map(TryInto::try_into).collect()
}

pub(crate) async fn read_message_rows(
    account: &StorageAccount,
    query: MessageRead,
) -> Result<String> {
    let host = account.callbacks()?;
    let Some(read) = host.read_messages.as_ref() else {
        return Ok("[]".to_owned());
    };
    let payload = to_host_value(
        &ReadMessagesArgs {
            user_id: &account.scope,
            query,
        },
        "read messages",
    )?;
    call_host_string(read, &payload).await
}

pub(crate) async fn persist_message(account: &StorageAccount, message: &IMMessage) -> Result<()> {
    let host = account.callbacks()?;
    let stored = StoredMessage::from(message.clone());
    let payload = to_host_value(
        &PersistMessageArgs {
            user_id: &account.scope,
            message: &stored,
        },
        "persist message",
    )?;
    call_host_void(&host.save_message, &payload).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OutgoingArgs<'a> {
    user_id: &'a str,
    message: StoredMessage,
    conversation: Conversation,
    entry: Option<StoredPendingSend>,
}

pub(crate) async fn commit_outgoing(
    account: &StorageAccount,
    message: IMMessage,
    conversation: Conversation,
    entry: Option<PendingSendVo>,
) -> Result<()> {
    let host = account.callbacks()?;
    let payload = to_host_value(
        &OutgoingArgs {
            user_id: &account.scope,
            message: message.into(),
            conversation,
            entry: entry.map(Into::into),
        },
        "commit outgoing send",
    )?;
    call_host_void(&host.commit_outgoing, &payload).await
}

pub(crate) async fn persist_messages(
    account: &StorageAccount,
    messages: Vec<IMMessage>,
    previews: Vec<Conversation>,
) -> Result<Option<Vec<Conversation>>> {
    let host = account.callbacks()?;
    if let Some(save_messages) = &host.save_messages {
        let redacted: Vec<_> = messages
            .iter()
            .filter(|m| {
                m.retention_state
                    .as_ref()
                    .is_some_and(flare_im_core_engine::storage::retention_hides_content)
            })
            .map(|m| {
                (
                    m.conversation_id.clone(),
                    if m.server_id.is_empty() {
                        m.client_msg_id.clone()
                    } else {
                        m.server_id.clone()
                    },
                )
            })
            .collect();
        let stored: Vec<_> = messages.into_iter().map(StoredMessage::from).collect();
        let payload = to_host_value(
            &PersistMessagesArgs {
                user_id: &account.scope,
                messages: &stored,
                previews,
                redacted_ids: redacted,
            },
            "persist messages",
        )?;
        let committed = call_host_string(save_messages, &payload).await?;
        if committed.is_empty() {
            return Ok(None);
        }
        return serde_json::from_str(&committed)
            .map(Some)
            .map_err(|e| CoreSdkError::system(format!("decode staged conversations: {e}")));
    }
    for message in &messages {
        persist_message(account, message).await?;
    }
    Ok(None)
}

#[derive(Deserialize)]
pub(crate) struct ProjectionResult {
    pub committed: bool,
    pub conversation: Option<Conversation>,
}

pub(crate) async fn commit_projection(
    account: &StorageAccount,
    expected: &Conversation,
    conversation: &Conversation,
) -> Result<Option<ProjectionResult>> {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Request<'a> {
        user_id: &'a str,
        expected: &'a Conversation,
        conversation: &'a Conversation,
    }
    let host = account.callbacks()?;
    let Some(method) = host.commit_projection.as_ref() else {
        return Ok(None);
    };
    let request = to_host_value(
        &Request {
            user_id: &account.scope,
            expected,
            conversation,
        },
        "compare conversation projection",
    )?;
    let response = call_host_string(method, &request).await?;
    serde_json::from_str(&response)
        .map(Some)
        .map_err(|e| CoreSdkError::system(format!("invalid projection reply: {e}")))
}

pub(crate) async fn persist_conversation(
    account: &StorageAccount,
    conversation: &Conversation,
) -> Result<()> {
    let host = account.callbacks()?;
    let payload = to_host_value(
        &PersistConversationArgs {
            user_id: &account.scope,
            conversation,
        },
        "persist conversation",
    )?;
    call_host_void(&host.save_conversation, &payload).await
}

pub(crate) async fn persist_cursor(account: &StorageAccount, key: &str, value: &str) -> Result<()> {
    let host = account.callbacks()?;
    let payload = to_host_value(
        &PersistCursorArgs {
            user_id: &account.scope,
            key,
            value,
        },
        "persist cursor",
    )?;
    call_host_void(&host.save_cursor, &payload).await
}

pub(crate) async fn persist_pending_send(
    account: &StorageAccount,
    entry: &PendingSendVo,
) -> Result<()> {
    let host = account.callbacks()?;
    let stored = StoredPendingSend::from(entry.clone());
    let payload = to_host_value(
        &PersistPendingSendArgs {
            user_id: &account.scope,
            entry: &stored,
        },
        "persist pending send",
    )?;
    call_host_void(&host.save_pending_send, &payload).await
}

pub(crate) async fn invalidate_media_cache(account: &StorageAccount, file_id: &str) -> Result<()> {
    let host = account.callbacks()?;
    let callback = host.invalidate_media_cache.as_ref().ok_or_else(|| {
        CoreSdkError::localized(
            ErrorCode::OperationNotSupported,
            "storage host has no invalidateMediaCache method",
        )
    })?;
    let payload = to_host_value(
        &serde_json::json!({ "userId": account.scope, "fileId": file_id }),
        "invalidate media cache",
    )?;
    call_host_void(callback, &payload).await
}

pub(crate) async fn cache_sent_picture(
    account: &StorageAccount,
    file_id: &str,
    bytes: &[u8],
    mime_type: &str,
) -> Result<()> {
    let host = account.callbacks()?;
    let callback = host.cache_sent_picture.as_ref().ok_or_else(|| {
        CoreSdkError::localized(
            ErrorCode::OperationNotSupported,
            "storage host has no cacheSentPicture method",
        )
    })?;
    let payload = to_host_value(
        &serde_json::json!({ "userId": account.scope, "fileId": file_id, "mimeType": mime_type }),
        "cache sent picture",
    )?;
    js_sys::Reflect::set(
        &payload,
        &"bytes".into(),
        &js_sys::Uint8Array::from(bytes).into(),
    )
    .map_err(|_| CoreSdkError::system("encode sent picture bytes failed"))?;
    call_host_void(callback, &payload).await
}

pub(crate) async fn delete_message(account: &StorageAccount, message_id: &str) -> Result<()> {
    let host = account.callbacks()?;
    let payload = to_host_value(
        &DeleteIdArgs {
            user_id: &account.scope,
            id: message_id,
        },
        "delete message",
    )?;
    call_host_void(&host.delete_message, &payload).await
}

pub(crate) async fn delete_conversation(
    account: &StorageAccount,
    conversation_id: &str,
) -> Result<()> {
    let host = account.callbacks()?;
    let payload = to_host_value(
        &DeleteIdArgs {
            user_id: &account.scope,
            id: conversation_id,
        },
        "delete conversation",
    )?;
    call_host_void(&host.delete_conversation, &payload).await
}

pub(crate) async fn delete_pending_send(
    account: &StorageAccount,
    client_msg_id: &str,
) -> Result<()> {
    let host = account.callbacks()?;
    let payload = to_host_value(
        &DeleteIdArgs {
            user_id: &account.scope,
            id: client_msg_id,
        },
        "delete pending send",
    )?;
    call_host_void(&host.delete_pending_send, &payload).await
}
