use super::*;
use crate::domain::ConversationWriter;
use crate::infrastructure::persistence::MemoryUserProfileStore;
use crate::infrastructure::persistence::memory_im::{MemoryConversationStore, MemoryMessageStore};

fn conversation(id: &str, unread: u32, last_message_at: u64) -> Conversation {
    Conversation {
        conversation_id: id.to_string(),
        channel_id: id.to_string(),
        conversation_type: ConversationType::Single,
        unread_count: unread,
        max_seq: u64::from(unread),
        last_message_at: Some(last_message_at),
        updated_at: last_message_at,
        ..Default::default()
    }
}

async fn api_with(
    conversations: &[Conversation],
) -> (ConversationApi, Arc<MemoryConversationStore>) {
    let store = Arc::new(MemoryConversationStore::new());
    store.save_batch(conversations).await.unwrap();
    let user: CurrentUserIdStore = Arc::new(tokio::sync::RwLock::new("me".to_string()));
    let profiles = Arc::new(MemoryUserProfileStore::new());
    let api = ConversationApi::new(
        Arc::new(ConversationCommandUseCase::new(
            &crate::runtime::executor::PlatformClock,
            store.clone(),
            user.clone(),
            None,
            None,
        )),
        Arc::new(ConversationViewAssembler::new(
            store.clone(),
            profiles.clone(),
        )),
        Arc::new(MessageViewAssembler::new(
            Arc::new(MemoryMessageStore::new()),
            profiles,
        )),
        Arc::new(crate::infrastructure::persistence::MemoryTimelineCoverageStore::new()),
        EventBus::new(),
        user,
    );
    (api, store)
}

/// The home snapshot shows the first conversations only; its total still
/// counts all of them, and is the same number `total_unread` gives.
#[tokio::test]
async fn the_total_does_not_depend_on_how_many_conversations_the_home_shows() {
    let conversations: Vec<_> = (0..5)
        .map(|i| conversation(&format!("c{i}"), 2, 1_000 + i))
        .collect();
    let (api, _) = api_with(&conversations).await;
    for limit in [1, 3, 100] {
        let home = api
            .bootstrap_home(BootstrapHomeTimelineRequest {
                conversation_limit: limit,
            })
            .await
            .unwrap();
        assert_eq!(home.conversations.len(), (limit as usize).min(5));
        assert_eq!(home.total_unread, 10, "home showing {limit} conversations");
    }
    assert_eq!(api.total_unread().await.unwrap(), 10);
}

/// Muting a conversation takes its unread out of the total (it keeps its
/// own count in the list); its mentions of me still count.
#[tokio::test]
async fn muted_conversations_count_only_their_mentions() {
    let mut mentioned = conversation("mentioned", 6, 2_000);
    mentioned.is_muted = true;
    mentioned.mention_count = 1;
    mentioned.mention_me = true;
    let (api, _) = api_with(&[conversation("plain", 3, 3_000), mentioned]).await;
    assert_eq!(api.total_unread().await.unwrap(), 3 + 1);

    api.set_muted("plain", true).await.unwrap();
    assert_eq!(api.total_unread().await.unwrap(), 1);
    let home = api
        .bootstrap_home(BootstrapHomeTimelineRequest::default())
        .await
        .unwrap();
    assert_eq!(home.total_unread, 1);
    assert_eq!(
        home.conversations
            .iter()
            .map(|c| c.unread_count)
            .sum::<u32>(),
        9,
        "rows keep their own unread counts"
    );

    api.set_muted("plain", false).await.unwrap();
    assert_eq!(api.total_unread().await.unwrap(), 4);
}

/// The total follows conversations coming and going and being read.
#[tokio::test]
async fn the_total_follows_new_deleted_and_read_conversations() {
    let (api, store) = api_with(&[conversation("a", 2, 1_000)]).await;
    assert_eq!(api.total_unread().await.unwrap(), 2);

    store
        .save_batch(&[conversation("b", 5, 2_000)])
        .await
        .unwrap();
    assert_eq!(api.total_unread().await.unwrap(), 7);

    api.mark_read("b", 5).await.unwrap();
    assert_eq!(api.total_unread().await.unwrap(), 2);

    api.delete("a").await.unwrap();
    assert_eq!(api.total_unread().await.unwrap(), 0);

    api.set_archived("b", true).await.unwrap();
    api.mark_unread("b").await.unwrap();
    assert_eq!(
        api.total_unread().await.unwrap(),
        0,
        "archived conversations stay out of the total"
    );
}
