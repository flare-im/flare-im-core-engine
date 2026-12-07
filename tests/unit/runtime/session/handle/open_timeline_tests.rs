use super::*;
use crate::application::commands::ConversationCommandUseCase;
use crate::application::commands::conversation::operations::ConversationCommands;
use crate::application::queries::MessageViewAssembler;
use crate::application::queries::conversation::reads::ConversationQueries;
use crate::application::queries::{ConversationViewAssembler, TimelineReader};
use crate::domain::conversation::model::ConversationType;
use crate::domain::{BootstrapHomeTimelineRequest, Conversation, OpenConversationTimelineRequest};
use crate::domain::{
    ConversationWriter, IMMessage, MessageWriter, SeqRange, TimelineCoverageStore,
};
use crate::events::EventBus;
use crate::infrastructure::persistence::memory_im::{MemoryConversationStore, MemoryMessageStore};
use crate::infrastructure::persistence::{MemoryTimelineCoverageStore, MemoryUserProfileStore};
use flare_im_core_protocol_grpc_types::common::Message as ProtoMessage;

struct Fixture {
    api: ConversationQueries,
    messages: Arc<MemoryMessageStore>,
    conversations: Arc<MemoryConversationStore>,
    coverage: Arc<MemoryTimelineCoverageStore>,
    cursors: Arc<crate::infrastructure::persistence::MemorySyncCursorStore>,
}

fn fixture() -> Fixture {
    let messages = Arc::new(MemoryMessageStore::new());
    let conversations = Arc::new(MemoryConversationStore::new());
    let coverage = Arc::new(MemoryTimelineCoverageStore::new());
    let profiles = Arc::new(MemoryUserProfileStore::new());
    let cursors = Arc::new(crate::infrastructure::persistence::MemorySyncCursorStore::new());
    let view = Arc::new(ConversationViewAssembler::new(
        conversations.clone(),
        profiles.clone(),
    ));
    let timeline = Arc::new(TimelineReader::new(
        view.clone(),
        Arc::new(MessageViewAssembler::new(messages.clone(), profiles)),
        coverage.clone(),
        cursors.clone(),
    ));
    let user = Arc::new(tokio::sync::RwLock::new("reader".to_owned()));
    let api = ConversationQueries::new(
        view,
        timeline,
        crate::runtime::session::account_operation(user, "conversation", None),
    );
    Fixture {
        api,
        messages,
        conversations,
        coverage,
        cursors,
    }
}

#[tokio::test]
async fn snapshots_use_the_checkpoint_for_their_own_read_scope() {
    use crate::domain::timeline::model::TimelineSyncScope;
    use crate::domain::{SyncCursorVo, SyncCursorWriter};

    let fixture = fixture();
    let timeline = || {
        fixture.api.open_timeline(OpenConversationTimelineRequest {
            conversation_id: "c1".into(),
            ..Default::default()
        })
    };
    let home = || fixture.api.bootstrap_home(Default::default());
    assert_eq!(timeline().await.unwrap().freshness, Default::default());
    assert_eq!(home().await.unwrap().freshness, Default::default());

    for (scope, last_seq) in [
        (TimelineSyncScope::Home, 42),
        (TimelineSyncScope::Conversation("c1"), 0),
    ] {
        fixture
            .cursors
            .save_conversation_cursor(&SyncCursorVo {
                user_id: "reader".into(),
                conversation_id: scope.checkpoint_key(),
                last_seq,
                synced_at: 123,
            })
            .await
            .unwrap();
    }
    let absent = fixture.api.get("missing").await.unwrap();
    assert!(absent.value.is_none());
    assert_eq!(absent.freshness.local_version, Some(42));
    let list = fixture.api.list().await.unwrap();
    assert!(list.value.is_empty());
    assert!(list.freshness.first_sync_complete);
    let timeline = timeline().await.unwrap().freshness;
    assert_eq!(timeline.local_version, Some(0));
    assert_eq!(timeline.last_synced_at, Some(123));
    assert!(timeline.first_sync_complete);
    assert_eq!(home().await.unwrap().freshness.local_version, Some(42));
}

impl Fixture {
    async fn conversation(&self, max_seq: u64, visible_after_seq: u64) {
        self.conversations
            .save_one(&Conversation {
                conversation_id: "c1".into(),
                channel_id: "c1".into(),
                conversation_type: ConversationType::Group,
                max_seq,
                visible_after_seq,
                ..Default::default()
            })
            .await
            .unwrap();
    }

    async fn rows(&self, seqs: impl IntoIterator<Item = u64>) {
        let rows = seqs
            .into_iter()
            .map(|seq| {
                IMMessage::try_from(ProtoMessage {
                    conversation_id: "c1".into(),
                    server_id: format!("s{seq}"),
                    client_msg_id: format!("m{seq}"),
                    conversation_seq: seq,
                    ..Default::default()
                })
                .unwrap()
            })
            .collect::<Vec<_>>();
        self.messages.save_batch(&rows).await.unwrap();
    }

    async fn covered(&self, from: u64, to: u64) {
        self.coverage
            .add("c1", SeqRange::new(from, to).unwrap())
            .await
            .unwrap();
    }

    async fn open(&self, limit: u32) -> (Vec<u64>, bool) {
        let snapshot = self
            .api
            .open_timeline(OpenConversationTimelineRequest {
                conversation_id: "c1".into(),
                message_limit: limit,
            })
            .await
            .unwrap();
        (
            snapshot
                .messages
                .iter()
                .map(|message| message.conversation_seq)
                .collect(),
            snapshot.has_more,
        )
    }
}

/// 新设备本地只同步了最新一小段：没有区间证明到起点，绝不能报「没有更多」。
#[tokio::test]
async fn a_partial_local_window_without_proof_still_has_older() {
    let f = fixture();
    f.conversation(1_000_000, 0).await;
    f.rows(999_965..=1_000_000).await;
    let (window, has_older) = f.open(40).await;
    assert_eq!(window.len(), 36);
    assert!(has_older);
}

/// 会话第一条消息是 seq 3（1、2 是已读回执）：区间证明到 1，就没有更早的了。
#[tokio::test]
async fn the_start_is_proven_by_the_ranges_not_by_seq_one() {
    let f = fixture();
    f.conversation(12, 0).await;
    f.rows(3..=12).await;
    f.covered(1, 12).await;
    assert_eq!(f.open(40).await, ((3..=12).collect(), false));
    assert_eq!(
        f.open(4).await,
        ((9..=12).collect(), true),
        "older local rows below the window are older messages"
    );
}

#[tokio::test]
async fn an_empty_window_has_older_only_above_the_visibility_floor() {
    let f = fixture();
    assert_eq!(f.open(40).await, (vec![], false), "unknown conversation");
    f.conversation(30, 30).await;
    assert_eq!(f.open(40).await, (vec![], false), "cleared through max_seq");
    f.conversation(31, 30).await;
    assert_eq!(
        f.open(40).await,
        (vec![], true),
        "one message above the floor"
    );
}

/// 冷启动只拿到尾页 [980, 1000]，本地还有上次留下的 [1, 36]：窗口只含 980 之后。
#[tokio::test]
async fn the_window_stops_at_the_gap_below_the_latest_range() {
    let f = fixture();
    f.conversation(1000, 0).await;
    f.rows((1..=36).chain(980..=1000)).await;
    f.covered(1, 36).await;
    f.covered(980, 1000).await;
    assert_eq!(f.open(40).await, ((980..=1000).collect(), true));
}

/// 实时消息 1001 先于补拉到达：它比最高已证实 seq 新，照常进窗口，下面接着已证实的一段。
#[tokio::test]
async fn rows_above_the_highest_proven_seq_are_kept() {
    let f = fixture();
    f.conversation(1001, 0).await;
    f.rows((961..=990).chain([1001])).await;
    f.covered(961, 990).await;
    let (window, has_older) = f.open(40).await;
    assert_eq!(window, (961..=990).chain([1001]).collect::<Vec<_>>());
    assert!(has_older, "the range does not reach the start");
}

#[tokio::test]
async fn the_cleared_floor_proves_the_start() {
    let f = fixture();
    f.conversation(14, 10).await;
    f.rows(11..=14).await;
    f.covered(11, 14).await;
    assert_eq!(f.open(40).await, ((11..=14).collect(), false));
}
