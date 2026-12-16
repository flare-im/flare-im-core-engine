use super::MessageActionQueue;
use crate::application::commands::message::MessageMutationUseCase;
use crate::content::ContentBuilder;
use crate::domain::message::model::{IMMessage, ReactionAction};
use crate::domain::message::port::{MessageRetentionPort, MessageTransportPort};
use crate::domain::{
    MessageActionQueuePort, MessageReader, MessageTransportAction, MessageWriter, SyncCursorReader,
    SyncCursorStore,
};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::events::{EventBus, EventReceiver, MessageEvent, SdkEvent};
use crate::infrastructure::persistence::MemorySyncCursorStore;
use crate::infrastructure::persistence::memory_im::{MemoryConversationStore, MemoryMessageStore};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const CONVERSATION: &str = "c-actions";
const MESSAGE: &str = "s-actions";
const ME: &str = "alice";

/// The server as the queue sees it: the actions that reached it, the reactions it keeps (one per
/// user and emoji), the messages hidden for this user, and whether its answer gets back.
#[derive(Default)]
struct Server {
    online: AtomicBool,
    refuse: AtomicBool,
    /// This many answers are lost after the server applied the action.
    lose_answers: Mutex<usize>,
    /// This many frames are lost before they reach the server.
    lose_frames: Mutex<usize>,
    received: Mutex<Vec<MessageTransportAction>>,
    reactions: Mutex<BTreeSet<String>>,
    hidden: Mutex<BTreeSet<String>>,
}

impl Server {
    fn online() -> Arc<Self> {
        let server = Self::default();
        server.online.store(true, Ordering::SeqCst);
        Arc::new(server)
    }

    fn received(&self) -> Vec<MessageTransportAction> {
        self.received.lock().unwrap().clone()
    }

    fn reactions(&self) -> Vec<String> {
        self.reactions.lock().unwrap().iter().cloned().collect()
    }
}

#[async_trait::async_trait]
impl MessageTransportPort for Server {
    async fn send_action(&self, _: &MessageTransportAction, _: Duration) -> Result<()> {
        unreachable!("queued actions wait for the server's answer")
    }

    async fn send_action_confirmed(
        &self,
        action: &MessageTransportAction,
        _: Duration,
    ) -> Result<()> {
        if !self.online.load(Ordering::SeqCst) {
            return Err(CoreSdkError::localized(ErrorCode::NotConnected, "未连接"));
        }
        if take_one(&self.lose_frames) {
            return Err(CoreSdkError::localized(
                ErrorCode::OperationTimeout,
                "the server did not answer in time",
            ));
        }
        self.received.lock().unwrap().push(action.clone());
        if self.refuse.load(Ordering::SeqCst) {
            return Err(CoreSdkError::localized(
                ErrorCode::MessageSendFailed,
                "not a member",
            ));
        }
        match action {
            MessageTransportAction::Reaction { emoji, action, .. } => {
                let mut reactions = self.reactions.lock().unwrap();
                if *action == ReactionAction::Add as i32 {
                    reactions.insert(emoji.clone());
                } else {
                    reactions.remove(emoji);
                }
            }
            MessageTransportAction::Delete { server_msg_id, .. } => {
                self.hidden.lock().unwrap().insert(server_msg_id.clone());
            }
            _ => unreachable!("only reactions and delete-for-me are queued"),
        }
        if take_one(&self.lose_answers) {
            return Err(CoreSdkError::localized(
                ErrorCode::OperationTimeout,
                "the server did not answer in time",
            ));
        }
        Ok(())
    }

    async fn send_read_ack(&self, _: &str, _: &str, _: u64) -> Result<()> {
        Ok(())
    }

    async fn send_typing_best_effort(&self, _: &str, _: &str, _: &str, _: bool) -> Result<()> {
        Ok(())
    }
}

/// Counts one down; false once it is zero.
fn take_one(counter: &Mutex<usize>) -> bool {
    let mut left = counter.lock().unwrap();
    let taken = *left > 0;
    *left = left.saturating_sub(1);
    taken
}

struct NoRetention;

#[async_trait::async_trait]
impl MessageRetentionPort for NoRetention {
    async fn consume(
        &self,
        _: &str,
        _: &str,
        _: &str,
    ) -> Result<crate::domain::message::model::retention::ConsumedMessage> {
        unreachable!()
    }
}

fn reaction(emoji: &str, add: bool) -> MessageTransportAction {
    MessageTransportAction::Reaction {
        conversation_id: CONVERSATION.into(),
        server_msg_id: MESSAGE.into(),
        user_id: ME.into(),
        emoji: emoji.into(),
        action: if add {
            ReactionAction::Add
        } else {
            ReactionAction::Remove
        } as i32,
    }
}

fn queue(
    server: &Arc<Server>,
    store: Arc<dyn SyncCursorStore>,
    messages: &Arc<MemoryMessageStore>,
    bus: Option<EventBus>,
) -> Arc<MessageActionQueue> {
    Arc::new(MessageActionQueue::new(
        server.clone(),
        store,
        messages.clone(),
        bus,
    ))
}

fn use_case(
    server: &Arc<Server>,
    actions: Arc<MessageActionQueue>,
    messages: &Arc<MemoryMessageStore>,
    bus: &EventBus,
) -> MessageMutationUseCase {
    MessageMutationUseCase::new(
        &crate::runtime::executor::PlatformClock,
        server.clone(),
        actions,
        Arc::new(NoRetention),
        messages.clone(),
        Arc::new(MemoryConversationStore::new()),
        Arc::new(tokio::sync::RwLock::new(ME.to_string())),
        "device-a",
        Some(bus.clone()),
    )
}

async fn stored_message() -> Arc<MemoryMessageStore> {
    let content = ContentBuilder::text("hello").build();
    let message = IMMessage::try_from(flare_im_core_protocol::common::Message {
        server_id: MESSAGE.into(),
        client_msg_id: "m-actions".into(),
        conversation_id: CONVERSATION.into(),
        sender_id: "bob".into(),
        conversation_seq: 7,
        created_at: 1_700_000_000_000,
        message_type: content.message_type as i32,
        content: Some(content.inner),
        ..Default::default()
    })
    .unwrap();
    let messages = Arc::new(MemoryMessageStore::new());
    messages.save_batch(&[message]).await.unwrap();
    messages
}

async fn my_reactions(messages: &MemoryMessageStore) -> Vec<String> {
    let message = messages.get(MESSAGE).await.unwrap().unwrap();
    message
        .reactions
        .iter()
        .filter(|reaction| reaction.user_ids.iter().any(|user| user == ME))
        .map(|reaction| reaction.emoji.clone())
        .collect()
}

/// The reaction changes published so far, as (emoji, added).
fn reaction_changes(events: &mut EventReceiver) -> Vec<(String, bool)> {
    let mut changes = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let SdkEvent::Message(MessageEvent::ReactionChanged { emoji, action, .. }) = event {
            changes.push((emoji, action == ReactionAction::Add as i32));
        }
    }
    changes
}

async fn nothing_pending(store: &dyn SyncCursorStore) -> bool {
    store
        .get_raw("message_actions:pending")
        .await
        .unwrap()
        .is_none_or(|raw| raw == "[]")
}

/// Reacted while offline, the app restarts before the link is back: the reaction reaches the
/// server once, however often the link comes back afterwards.
async fn an_offline_reaction_survives_a_restart(store: Arc<dyn SyncCursorStore>) {
    let server = Arc::new(Server::default());
    let messages = Arc::new(MemoryMessageStore::new());
    let before = queue(&server, store.clone(), &messages, None);
    before.submit(reaction("👍", true)).await.unwrap();
    assert!(server.received().is_empty());
    drop(before);

    server.online.store(true, Ordering::SeqCst);
    let after = queue(&server, store.clone(), &messages, None);
    after.replay().await;
    after.replay().await;

    assert_eq!(server.received(), vec![reaction("👍", true)]);
    assert!(nothing_pending(store.as_ref()).await);
}

#[tokio::test]
async fn an_offline_reaction_reaches_the_server_once_after_a_restart() {
    an_offline_reaction_survives_a_restart(Arc::new(MemorySyncCursorStore::new())).await;
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn an_offline_reaction_kept_in_sqlite_reaches_the_server_once_after_a_restart() {
    use crate::infrastructure::persistence::{SqliteSyncCursorRepo, sqlite_init_schema};
    let path = std::env::temp_dir().join(format!(
        "flare-message-actions-{}-{}.db",
        std::process::id(),
        crate::runtime::executor::now_millis()
    ));
    let url = format!("sqlite://{}?mode=rwc", path.display());
    let open = || async {
        let pool = sqlx::SqlitePool::connect(&url).await.unwrap();
        sqlite_init_schema(&pool).await.unwrap();
        pool
    };
    let server = Arc::new(Server::default());
    let messages = Arc::new(MemoryMessageStore::new());

    let first = open().await;
    let before = queue(
        &server,
        Arc::new(SqliteSyncCursorRepo::new(first.clone())),
        &messages,
        None,
    );
    before.submit(reaction("👍", true)).await.unwrap();
    drop(before);
    first.close().await;

    server.online.store(true, Ordering::SeqCst);
    let second = open().await;
    let store: Arc<dyn SyncCursorStore> = Arc::new(SqliteSyncCursorRepo::new(second.clone()));
    let after = queue(&server, store.clone(), &messages, None);
    after.replay().await;
    after.replay().await;

    assert_eq!(server.received(), vec![reaction("👍", true)]);
    assert!(nothing_pending(store.as_ref()).await);
    second.close().await;
    let _ = std::fs::remove_file(path);
}

/// A toggle made while offline that ends where it started sends nothing.
#[tokio::test]
async fn adding_and_removing_a_reaction_while_offline_sends_nothing() {
    let server = Arc::new(Server::default());
    let store: Arc<dyn SyncCursorStore> = Arc::new(MemorySyncCursorStore::new());
    let actions = queue(&server, store.clone(), &Arc::default(), None);
    actions.submit(reaction("👍", true)).await.unwrap();
    actions.submit(reaction("👍", false)).await.unwrap();
    actions.submit(reaction("🎉", true)).await.unwrap();

    server.online.store(true, Ordering::SeqCst);
    actions.replay().await;

    assert_eq!(server.received(), vec![reaction("🎉", true)]);
    assert!(nothing_pending(store.as_ref()).await);
}

/// The server applied the reaction but its answer was lost: the reaction stays queued and is sent
/// again, and the server still holds one reaction.
#[tokio::test]
async fn a_lost_answer_is_sent_again_and_the_server_keeps_one_reaction() {
    let server = Server::online();
    *server.lose_answers.lock().unwrap() = 1;
    let store: Arc<dyn SyncCursorStore> = Arc::new(MemorySyncCursorStore::new());
    let actions = queue(&server, store.clone(), &Arc::default(), None);

    actions.submit(reaction("👍", true)).await.unwrap();
    assert!(
        !nothing_pending(store.as_ref()).await,
        "kept until answered"
    );
    actions.replay().await;
    actions.replay().await;

    assert_eq!(server.received().len(), 2);
    assert_eq!(server.reactions(), vec!["👍".to_owned()]);
    assert!(nothing_pending(store.as_ref()).await);
}

/// Once a reaction may have reached the server, taking it back must reach the server too: it no
/// longer cancels out locally.
#[tokio::test]
async fn taking_back_a_reaction_whose_answer_was_lost_reaches_the_server() {
    let server = Server::online();
    *server.lose_answers.lock().unwrap() = 1;
    let actions = queue(
        &server,
        Arc::new(MemorySyncCursorStore::new()),
        &Arc::default(),
        None,
    );
    actions.submit(reaction("👍", true)).await.unwrap();
    server.online.store(false, Ordering::SeqCst);
    actions.submit(reaction("👍", false)).await.unwrap();

    server.online.store(true, Ordering::SeqCst);
    actions.replay().await;

    assert_eq!(
        server.received(),
        vec![reaction("👍", true), reaction("👍", false)]
    );
    assert!(server.reactions().is_empty());
}

/// A send without an answer leaves the server's state unknown: a toggle made afterwards that ends
/// where it started still sends that final state instead of cancelling out.
#[tokio::test]
async fn a_toggle_after_an_unanswered_send_still_sends_the_final_state() {
    let server = Server::online();
    *server.lose_frames.lock().unwrap() = 1;
    let actions = queue(
        &server,
        Arc::new(MemorySyncCursorStore::new()),
        &Arc::default(),
        None,
    );
    actions.submit(reaction("👍", true)).await.unwrap();
    server.online.store(false, Ordering::SeqCst);
    actions.submit(reaction("👍", false)).await.unwrap();
    actions.submit(reaction("👍", true)).await.unwrap();

    server.online.store(true, Ordering::SeqCst);
    actions.replay().await;

    assert_eq!(server.received(), vec![reaction("👍", true)]);
    assert_eq!(server.reactions(), vec!["👍".to_owned()]);
}

/// Online and refused: the reaction shown at once is taken back and the caller gets the refusal.
#[tokio::test]
async fn a_refused_reaction_is_undone_and_the_refusal_returned() {
    let server = Server::online();
    server.refuse.store(true, Ordering::SeqCst);
    let messages = stored_message().await;
    let bus = EventBus::new();
    let mut events = bus.subscribe_raw();
    let store: Arc<dyn SyncCursorStore> = Arc::new(MemorySyncCursorStore::new());
    let actions = queue(&server, store.clone(), &messages, Some(bus.clone()));
    let case = use_case(&server, actions, &messages, &bus);

    let error = case.add_reaction(MESSAGE, "👍").await.unwrap_err();

    assert_eq!(error.code(), Some(ErrorCode::MessageSendFailed));
    assert!(my_reactions(&messages).await.is_empty());
    assert_eq!(
        reaction_changes(&mut events),
        vec![("👍".to_owned(), true), ("👍".to_owned(), false)]
    );
    assert!(nothing_pending(store.as_ref()).await);
}

/// Reacted offline, refused once the link is back: the reaction is taken back and the change is
/// published, so the bubble shows it.
#[tokio::test]
async fn a_reaction_refused_after_the_link_returns_is_undone() {
    let server = Arc::new(Server::default());
    let messages = stored_message().await;
    let bus = EventBus::new();
    let mut events = bus.subscribe_raw();
    let store: Arc<dyn SyncCursorStore> = Arc::new(MemorySyncCursorStore::new());
    let actions = queue(&server, store.clone(), &messages, Some(bus.clone()));
    let case = use_case(&server, actions.clone(), &messages, &bus);

    case.add_reaction(MESSAGE, "👍").await.unwrap();
    assert_eq!(my_reactions(&messages).await, vec!["👍".to_owned()]);

    server.online.store(true, Ordering::SeqCst);
    server.refuse.store(true, Ordering::SeqCst);
    actions.replay().await;

    assert!(my_reactions(&messages).await.is_empty());
    assert_eq!(
        reaction_changes(&mut events),
        vec![("👍".to_owned(), true), ("👍".to_owned(), false)]
    );
    assert!(nothing_pending(store.as_ref()).await);
}

/// Deleted for me while offline: hidden at once, still hidden after a restart, and told to the
/// server once when the link is back.
#[tokio::test]
async fn an_offline_delete_for_me_hides_at_once_and_reaches_the_server_once() {
    let server = Arc::new(Server::default());
    let messages = stored_message().await;
    let bus = EventBus::new();
    let store: Arc<dyn SyncCursorStore> = Arc::new(MemorySyncCursorStore::new());
    let before = queue(&server, store.clone(), &messages, Some(bus.clone()));
    use_case(&server, before.clone(), &messages, &bus)
        .delete_for_self(MESSAGE, None)
        .await
        .unwrap();
    assert!(messages.get(MESSAGE).await.unwrap().is_none());
    assert!(server.received().is_empty());
    drop(before);

    server.online.store(true, Ordering::SeqCst);
    let after = queue(&server, store.clone(), &messages, Some(bus));
    after.replay().await;
    after.replay().await;

    let received = server.received();
    assert_eq!(received.len(), 1);
    assert!(matches!(
        &received[0],
        MessageTransportAction::Delete { server_msg_id, target_user_id, .. }
            if server_msg_id == MESSAGE && target_user_id.as_deref() == Some(ME)
    ));
    assert!(messages.get(MESSAGE).await.unwrap().is_none());
    assert!(nothing_pending(store.as_ref()).await);
}

/// The server refuses a delete-for-me: the message stays hidden here, since the delete only
/// changes this user's own view, and the call succeeds.
#[tokio::test]
async fn a_refused_delete_for_me_stays_hidden() {
    let server = Server::online();
    server.refuse.store(true, Ordering::SeqCst);
    let messages = stored_message().await;
    let bus = EventBus::new();
    let store: Arc<dyn SyncCursorStore> = Arc::new(MemorySyncCursorStore::new());
    let actions = queue(&server, store.clone(), &messages, Some(bus.clone()));

    use_case(&server, actions, &messages, &bus)
        .delete_for_self(MESSAGE, None)
        .await
        .unwrap();

    assert_eq!(server.received().len(), 1);
    assert!(messages.get(MESSAGE).await.unwrap().is_none());
    assert!(nothing_pending(store.as_ref()).await);
}
