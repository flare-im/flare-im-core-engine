use super::*;
use crate::domain::{ConversationWriter, IMMessage, MessageWriter, SeqRange};
use crate::infrastructure::persistence::memory_im::{MemoryConversationStore, MemoryMessageStore};
use crate::infrastructure::persistence::{MemoryTimelineCoverageStore, MemoryUserProfileStore};
use flare_proto::common::Message as ProtoMessage;

struct Fixture {
    api: ConversationApi,
    messages: Arc<MemoryMessageStore>,
    conversations: Arc<MemoryConversationStore>,
    coverage: Arc<MemoryTimelineCoverageStore>,
}

fn fixture() -> Fixture {
    let messages = Arc::new(MemoryMessageStore::new());
    let conversations = Arc::new(MemoryConversationStore::new());
    let coverage = Arc::new(MemoryTimelineCoverageStore::new());
    let user: CurrentUserIdStore = Arc::new(tokio::sync::RwLock::new("me".to_string()));
    let profiles = Arc::new(MemoryUserProfileStore::new());
    let api = ConversationApi::new(
        Arc::new(ConversationCommandUseCase::new(
            &crate::runtime::executor::PlatformClock,
            conversations.clone(),
            user.clone(),
            None,
            None,
        )),
        Arc::new(ConversationViewAssembler::new(
            conversations.clone(),
            profiles.clone(),
        )),
        Arc::new(MessageViewAssembler::new(messages.clone(), profiles)),
        coverage.clone(),
        EventBus::new(),
        user,
    );
    Fixture {
        api,
        messages,
        conversations,
        coverage,
    }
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
                IMMessage::new(ProtoMessage {
                    conversation_id: "c1".into(),
                    server_id: format!("s{seq}"),
                    client_msg_id: format!("m{seq}"),
                    conversation_seq: seq,
                    ..Default::default()
                })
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
