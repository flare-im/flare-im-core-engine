use super::MessageMutationUseCase;
use super::typing_should_send;
use std::collections::HashMap;
use std::time::Duration;

#[test]
fn typing_source_throttle_suppresses_within_window_and_passes_stop() {
    let mut map: HashMap<String, u64> = HashMap::new();
    let window = Duration::from_millis(3000);
    let t0: u64 = 1_000_000;
    // 首次 typing → 放行
    assert!(typing_should_send(&mut map, "c", true, t0, window));
    // 窗口内再次 typing → 抑制
    assert!(!typing_should_send(&mut map, "c", true, t0 + 500, window));
    // stop 总是放行（并清窗口）
    assert!(typing_should_send(&mut map, "c", false, t0 + 600, window));
    // stop 清窗口后，再次 typing 立即放行
    assert!(typing_should_send(&mut map, "c", true, t0 + 700, window));
    // 超过窗口后 typing 再次放行
    assert!(typing_should_send(
        &mut map,
        "c",
        true,
        t0 + 700 + window.as_millis() as u64,
        window
    ));
    // 不同会话独立
    assert!(typing_should_send(&mut map, "c2", true, t0, window));
}
use crate::content::ContentBuilder;
use crate::domain::Conversation;
use crate::domain::message::model::IMMessage;
use crate::domain::session::port::CurrentUser;
use crate::domain::{
    ConversationReader, ConversationStore, ConversationWriter, MessageActor, MessageLocalUpdate,
    MessageReader, MessageStore, MessageWriter, ResolvedMessage,
};
use crate::error::ErrorCode;
use crate::events::EventBus;
use crate::infrastructure::persistence::memory_im::{MemoryConversationStore, MemoryMessageStore};
use crate::infrastructure::transport::socket::PacketSender;
use std::sync::Arc;
use tokio::sync::{Mutex, RwLock};

fn resolved_message(conversation_id: &str) -> ResolvedMessage {
    let proto = flare_im_core_protocol::common::Message {
        conversation_id: conversation_id.to_string(),
        server_id: "server-1".to_string(),
        ..Default::default()
    };
    ResolvedMessage::new(IMMessage::try_from(proto).unwrap())
}

fn text_message(
    conversation_id: &str,
    server_id: &str,
    client_msg_id: &str,
    text: &str,
) -> IMMessage {
    let content = ContentBuilder::text(text).build();
    IMMessage::try_from(flare_im_core_protocol::common::Message {
        server_id: server_id.to_string(),
        client_msg_id: client_msg_id.to_string(),
        conversation_id: conversation_id.to_string(),
        sender_id: "alice".to_string(),
        conversation_seq: 7,
        created_at: 1_700_000_000_000,
        message_type: content.message_type as i32,
        content: Some(content.inner),
        ..Default::default()
    })
    .unwrap()
}

fn encoded_text(text: &str) -> Vec<u8> {
    ContentBuilder::text(text).build().encode()
}

fn usecase(
    messages: Arc<dyn MessageStore>,
    conversations: Arc<dyn ConversationStore>,
) -> MessageMutationUseCase {
    let sender = Arc::new(PacketSender::new(Arc::new(Mutex::new(None))));
    let current_user_id: Arc<dyn CurrentUser> = Arc::new(RwLock::new("alice".to_string()));
    MessageMutationUseCase::new(
        &crate::runtime::executor::PlatformClock,
        sender.clone(),
        action_queue(sender, messages.clone()),
        Arc::new(FakeRetention::default()),
        messages,
        conversations,
        current_user_id,
        "device-a",
        Some(EventBus::new()),
    )
}

fn action_queue(
    sender: Arc<dyn crate::domain::message::port::MessageTransportPort>,
    messages: Arc<dyn MessageStore>,
) -> Arc<crate::runtime::MessageActionQueue> {
    Arc::new(crate::runtime::MessageActionQueue::new(
        sender,
        Arc::new(crate::infrastructure::persistence::MemorySyncCursorStore::new()),
        messages,
        None,
    ))
}

#[derive(Default)]
struct FakeRetention {
    grant: Mutex<Option<crate::domain::message::model::retention::ConsumedMessage>>,
}

#[async_trait::async_trait]
impl crate::domain::message::port::MessageRetentionPort for FakeRetention {
    async fn consume(
        &self,
        recipient: &str,
        conversation_id: &str,
        message_id: &str,
    ) -> crate::error::Result<crate::domain::message::model::retention::ConsumedMessage> {
        assert_eq!(
            (recipient, conversation_id, message_id),
            ("alice", "room", "id")
        );
        Ok(self
            .grant
            .lock()
            .await
            .take()
            .expect("must not consume twice"))
    }
}

#[path = "retention.rs"]
mod retention;

#[tokio::test]
async fn mutation_resolution_prefers_server_identity_and_rejects_ambiguous_aliases() {
    let messages = Arc::new(MemoryMessageStore::new());
    messages
        .save_batch(&[
            text_message("other", "alias", "target", "other"),
            text_message("wanted", "target", "shared", "wanted"),
            text_message("other", "third", "shared", "third"),
        ])
        .await
        .unwrap();
    let case = usecase(messages, Arc::new(MemoryConversationStore::new()));
    assert_eq!(
        case.resolve_message_id("target").await.unwrap(),
        ("wanted".into(), "target".into())
    );
    assert_eq!(
        case.resolve_message_id("shared").await.unwrap_err().code(),
        Some(ErrorCode::MessageNotFound)
    );
    assert_eq!(
        case.resolve_message_id("alias").await.unwrap(),
        ("other".into(), "alias".into())
    );
}

#[tokio::test]
async fn unauthorized_recall_is_rejected_before_transport_or_local_change() {
    let messages = Arc::new(MemoryMessageStore::new());
    let mut message = text_message("c-denied", "s-denied", "m-denied", "keep original");
    message.sender_id = "bob".into();
    let original = message.text_for_storage();
    messages.save_batch(&[message]).await.unwrap();
    let case = usecase(messages.clone(), Arc::new(MemoryConversationStore::new()));
    let error = case
        .recall("m-denied")
        .await
        .expect_err("only sender recalls");
    assert_eq!(error.code(), Some(ErrorCode::PermissionDenied));
    let stored = messages
        .get_by_client_msg_id("m-denied")
        .await
        .unwrap()
        .unwrap();
    assert!(!stored.is_recalled);
    assert_eq!(stored.text_for_storage(), original);
}

#[tokio::test]
async fn unauthorized_edit_is_rejected_before_transport_or_local_change() {
    let messages = Arc::new(MemoryMessageStore::new());
    let mut message = text_message("c-denied", "s-denied", "m-denied", "keep original");
    message.sender_id = "bob".into();
    let original = message.text_for_storage();
    messages.save_batch(&[message]).await.unwrap();
    let case = usecase(messages.clone(), Arc::new(MemoryConversationStore::new()));
    let error = case
        .edit("c-denied", "m-denied", encoded_text("unauthorized change"))
        .await
        .expect_err("only sender edits");
    assert_eq!(error.code(), Some(ErrorCode::PermissionDenied));
    let stored = messages
        .get_by_client_msg_id("m-denied")
        .await
        .unwrap()
        .unwrap();
    assert!(!stored.is_edited);
    assert_eq!(stored.text_for_storage(), original);
}

#[test]
fn require_resolved_conversation_accepts_matching_conversation() {
    let resolved = resolved_message("conv-a");

    let actual =
        MessageMutationUseCase::require_resolved_conversation("conv-a", &resolved).unwrap();

    assert_eq!(actual, "conv-a");
}

#[test]
fn require_resolved_conversation_rejects_empty_conversation() {
    let resolved = resolved_message("conv-a");

    let err = MessageMutationUseCase::require_resolved_conversation(" ", &resolved)
        .expect_err("empty conversation must be rejected");

    assert_eq!(err.code(), Some(ErrorCode::InvalidParameter));
}

#[test]
fn require_resolved_conversation_rejects_mismatched_conversation() {
    let resolved = resolved_message("conv-a");

    let err = MessageMutationUseCase::require_resolved_conversation("conv-b", &resolved)
        .expect_err("mismatched conversation must be rejected");

    assert_eq!(err.code(), Some(ErrorCode::InvalidParameter));
}

/// 撤回必须像 edit / delete_for_self 一样，**通知本地视图**。
///
/// 线上实测：只改存储不发总线时，发起撤回的那一端会一直显示原文（20s 后仍在），
/// 而对端与全新客户端都正确不显示——只有自己看不到撤回效果，重新登录才好。
#[test]
fn recall_must_notify_local_views_not_only_the_store() {
    let source = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/application/commands/message/mutation.rs"
    ));
    let body = source
        .split("pub async fn recall(")
        .nth(1)
        .expect("recall 存在")
        .split("pub async fn edit(")
        .next()
        .expect("下一个函数存在");
    assert!(
        body.contains("MessageEvent::Recalled"),
        "recall 必须发布 Recalled 事件，否则发起端的视图不会刷新"
    );
    assert!(
        body.contains("recompute_conversation_latest"),
        "recall 必须重算会话最新消息，否则会话列表仍显示被撤回的预览"
    );
    assert!(
        body.contains("update_status"),
        "recall 仍须落库状态（这条原本就有，别在补事件时丢掉）"
    );
}

#[tokio::test]
async fn local_edit_refreshes_message_preview_and_conversation_latest() {
    let messages = Arc::new(MemoryMessageStore::new());
    let conversations = Arc::new(MemoryConversationStore::new());
    let message = text_message("conv-edit", "server-edit", "client-edit", "before edit");
    messages
        .save_batch(std::slice::from_ref(&message))
        .await
        .unwrap();
    conversations
        .save_one(&Conversation {
            conversation_id: "conv-edit".to_string(),
            last_message_id: Some("server-edit".to_string()),
            last_sender_id: Some("alice".to_string()),
            last_message_at: Some(message.display_time_ms()),
            last_message_preview: Some("before edit".to_string()),
            max_seq: message.conversation_seq,
            ..Default::default()
        })
        .await
        .unwrap();
    let usecase = usecase(messages.clone(), conversations.clone());

    usecase
        .apply_local_update(MessageLocalUpdate::UpdateContent {
            message_id: "server-edit".to_string(),
            new_content: encoded_text("after edit"),
        })
        .await
        .unwrap();
    usecase
        .recompute_conversation_latest("conv-edit")
        .await
        .unwrap();

    let stored = messages
        .get("server-edit")
        .await
        .unwrap()
        .expect("edited message");
    assert!(stored.is_edited);
    assert!(
        stored.text_preview.contains("after edit"),
        "message preview should contain edited text: {}",
        stored.text_preview
    );
    let conversation = conversations
        .get("conv-edit")
        .await
        .unwrap()
        .expect("conversation");
    assert_eq!(conversation.last_message_id.as_deref(), Some("server-edit"));
    let latest_preview = conversation
        .last_message_preview
        .as_deref()
        .expect("latest preview");
    assert!(
        latest_preview.contains("after edit"),
        "conversation preview should contain edited text: {latest_preview}"
    );
}

/// A queued row as the send queue stores it: its client id doubles as a placeholder server id.
fn unsent(failed: bool) -> IMMessage {
    let mut message = text_message("conv-q", "client-q", "client-q", "queued");
    message.conversation_seq = 0;
    message.local_state.is_local = true;
    message.local_state.sending = !failed;
    message.local_state.failed = failed;
    message
}

#[tokio::test(start_paused = true)]
async fn a_message_still_sending_is_refused_instead_of_silently_dropped() {
    let messages = Arc::new(MemoryMessageStore::new());
    messages.save_batch(&[unsent(false)]).await.unwrap();
    let case = usecase(messages.clone(), Arc::new(MemoryConversationStore::new()));
    let sending = Some(ErrorCode::OperationTimeout);
    assert_eq!(case.recall("client-q").await.unwrap_err().code(), sending);
    let edit = case.edit("conv-q", "client-q", encoded_text("changed"));
    assert_eq!(edit.await.unwrap_err().code(), sending);
    let delete = case.delete_for_self("client-q", None);
    assert_eq!(delete.await.unwrap_err().code(), sending);
    let stored = messages
        .get_by_client_msg_id("client-q")
        .await
        .unwrap()
        .expect("the queued row stays");
    assert!(!stored.is_recalled && !stored.is_edited);
}

#[tokio::test]
async fn a_failed_send_refuses_recall_and_is_deleted_only_locally() {
    let messages = Arc::new(MemoryMessageStore::new());
    messages.save_batch(&[unsent(true)]).await.unwrap();
    let case = usecase(messages.clone(), Arc::new(MemoryConversationStore::new()));
    let recall = case.recall("client-q").await.unwrap_err();
    assert_eq!(recall.code(), Some(ErrorCode::InvalidParameter));
    // The use case has no connection: a delete that asked the server would fail.
    case.delete_for_self("client-q", None).await.unwrap();
    let stored = messages.get_by_client_msg_id("client-q").await.unwrap();
    assert!(stored.is_none());
}

/// 睡眠只把虚拟时间往前拨：等链路的 10 s 在测试里瞬间过完。
struct VirtualClock(std::sync::atomic::AtomicU64);

#[async_trait::async_trait]
impl crate::domain::link::port::Clock for VirtualClock {
    fn now_ms(&self) -> u64 {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn offset_ms(&self) -> i64 {
        0
    }

    fn watch(&self) -> futures::stream::BoxStream<'static, Option<i64>> {
        Box::pin(futures::stream::empty())
    }

    async fn sleep(&self, duration: Duration) {
        self.0.fetch_add(
            duration.as_millis() as u64,
            std::sync::atomic::Ordering::SeqCst,
        );
    }
}

/// 前 `offline_for` 次发送报没有连接，之后成功；记下发出了几次。
struct LinkComesBack {
    offline_for: usize,
    attempts: std::sync::atomic::AtomicUsize,
}

#[async_trait::async_trait]
impl crate::domain::message::port::MessageTransportPort for LinkComesBack {
    async fn send_action(
        &self,
        _action: &crate::domain::MessageTransportAction,
        _timeout: Duration,
    ) -> crate::error::Result<()> {
        let attempt = self
            .attempts
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if attempt < self.offline_for {
            return Err(crate::error::CoreSdkError::localized(
                ErrorCode::NotConnected,
                "未连接",
            ));
        }
        Ok(())
    }

    async fn send_action_confirmed(
        &self,
        action: &crate::domain::MessageTransportAction,
        timeout: Duration,
    ) -> crate::error::Result<()> {
        self.send_action(action, timeout).await
    }

    async fn send_read_ack(&self, _: &str, _: &str, _: u64) -> crate::error::Result<()> {
        Ok(())
    }

    async fn send_typing_best_effort(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: bool,
    ) -> crate::error::Result<()> {
        Ok(())
    }
}

/// 每个用例各用一只钟：用例并行跑，共用一只会互相拨动。
async fn recall_with_link(
    clock: &'static VirtualClock,
    offline_for: usize,
) -> (crate::error::Result<()>, Arc<LinkComesBack>, u64, bool) {
    use crate::domain::link::port::Clock;
    let messages = Arc::new(MemoryMessageStore::new());
    messages
        .save_batch(&[text_message("c-wait", "s-wait", "m-wait", "hello")])
        .await
        .unwrap();
    let transport = Arc::new(LinkComesBack {
        offline_for,
        attempts: Default::default(),
    });
    let case = MessageMutationUseCase::new(
        clock,
        transport.clone(),
        action_queue(transport.clone(), messages.clone()),
        Arc::new(FakeRetention::default()),
        messages.clone(),
        Arc::new(MemoryConversationStore::new()),
        Arc::new(RwLock::new("alice".to_string())),
        "device-a",
        None,
    );
    let started = clock.now_ms();
    let result = case.recall("m-wait").await;
    let waited = clock.now_ms() - started;
    let recalled = messages
        .get_by_client_msg_id("m-wait")
        .await
        .unwrap()
        .unwrap()
        .is_recalled;
    (result, transport, waited, recalled)
}

/// 撤回时没有连接：等链路恢复再发，恢复了就照常撤回。
#[tokio::test]
async fn a_recall_waits_for_the_link_to_come_back() {
    static CLOCK: VirtualClock = VirtualClock(std::sync::atomic::AtomicU64::new(0));
    let (result, transport, waited, recalled) = recall_with_link(&CLOCK, 8).await;
    result.expect("sent once the link is back");
    assert_eq!(
        transport.attempts.load(std::sync::atomic::Ordering::SeqCst),
        9
    );
    assert_eq!(waited, 8 * super::LINK_WAIT_STEP_MS);
    assert!(recalled);
}

/// 等了 10 s 链路还没回来：说明网络不可用，本地不动。
#[tokio::test]
async fn a_recall_gives_up_after_ten_seconds_without_a_link() {
    static CLOCK: VirtualClock = VirtualClock(std::sync::atomic::AtomicU64::new(0));
    let (result, _transport, waited, recalled) = recall_with_link(&CLOCK, usize::MAX).await;
    let error = result.expect_err("no link within the wait");
    assert_eq!(error.code(), Some(ErrorCode::NotConnected));
    assert!(
        error.to_string().contains("网络不可用，稍后再试"),
        "{error}"
    );
    assert!(
        (super::LINK_WAIT_MS..super::LINK_WAIT_MS + super::LINK_WAIT_STEP_MS).contains(&waited)
    );
    assert!(!recalled, "local state is unchanged");
}

/// Media cache that records which files were dropped.
#[derive(Default)]
struct DroppedFiles(std::sync::Mutex<Vec<String>>);

#[async_trait::async_trait]
impl crate::domain::MediaCacheStore for DroppedFiles {
    async fn get_cached(
        &self,
        _: &str,
    ) -> crate::error::Result<Option<crate::domain::MediaCacheEntryVo>> {
        Ok(None)
    }

    async fn cached_file_path(&self, _: &str) -> crate::error::Result<Option<String>> {
        Ok(None)
    }

    async fn put_bytes(
        &self,
        _: &str,
        _: &[u8],
        _: &str,
    ) -> crate::error::Result<crate::domain::MediaCacheEntryVo> {
        unreachable!()
    }

    async fn remove(&self, file_id: &str) -> crate::error::Result<()> {
        self.0.lock().unwrap().push(file_id.to_owned());
        Ok(())
    }

    async fn staging_dir(&self) -> crate::error::Result<std::path::PathBuf> {
        unreachable!()
    }

    async fn put_file(
        &self,
        _: &str,
        _: &std::path::Path,
        _: &str,
        _: bool,
    ) -> crate::error::Result<crate::domain::MediaCacheEntryVo> {
        unreachable!()
    }
}

/// A recall or two-way delete started on this device never comes back through sync here, so the
/// command itself drops this device's copies, as event application does for the other devices.
#[tokio::test]
async fn a_recall_or_two_way_delete_started_here_drops_this_devices_copies() {
    static CLOCK: VirtualClock = VirtualClock(std::sync::atomic::AtomicU64::new(0));
    let picture = |server_id: &str, file_id: &str| {
        let content = ContentBuilder::image(file_id).build();
        IMMessage::try_from(flare_im_core_protocol::common::Message {
            server_id: server_id.to_string(),
            client_msg_id: format!("m-{server_id}"),
            conversation_id: "c-media".to_string(),
            sender_id: "alice".to_string(),
            conversation_seq: 7,
            created_at: 1_700_000_000_000,
            message_type: content.message_type as i32,
            content: Some(content.inner),
            ..Default::default()
        })
        .unwrap()
    };
    let messages = Arc::new(MemoryMessageStore::new());
    messages
        .save_batch(&[
            picture("s-recall", "f-recall"),
            picture("s-delete", "f-delete"),
        ])
        .await
        .unwrap();
    let cache = Arc::new(DroppedFiles::default());
    let transport = Arc::new(LinkComesBack {
        offline_for: 0,
        attempts: Default::default(),
    });
    let case = MessageMutationUseCase::new(
        &CLOCK,
        transport.clone(),
        action_queue(transport, messages.clone()),
        Arc::new(FakeRetention::default()),
        messages,
        Arc::new(MemoryConversationStore::new()),
        Arc::new(RwLock::new("alice".to_string())),
        "device-a",
        None,
    )
    .with_media_cache(Some(cache.clone()));

    case.recall("s-recall").await.unwrap();
    case.delete_for_everyone("s-delete", None).await.unwrap();

    assert_eq!(*cache.0.lock().unwrap(), vec!["f-recall", "f-delete"]);
}
