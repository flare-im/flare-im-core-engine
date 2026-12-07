use super::history_backfill_boundary;
use crate::domain::SeqRange;
use crate::domain::{Conversation, IMMessage};
use crate::infrastructure::persistence::{StoreProvider, in_memory_im_provider};
use flare_im_core_protocol_grpc_types::common::Message as ProtoMessage;

async fn stores(max_seq: u64, visible_after_seq: u64, rows: &[u64]) -> StoreProvider {
    let stores = in_memory_im_provider();
    stores
        .conversations
        .save_one(&Conversation {
            conversation_id: "c1".into(),
            channel_id: "c1".into(),
            max_seq,
            visible_after_seq,
            ..Default::default()
        })
        .await
        .unwrap();
    let rows = rows
        .iter()
        .map(|seq| {
            IMMessage::try_from(ProtoMessage {
                conversation_id: "c1".into(),
                server_id: format!("s{seq}"),
                client_msg_id: format!("m{seq}"),
                conversation_seq: *seq,
                ..Default::default()
            })
            .unwrap()
        })
        .collect::<Vec<_>>();
    if !rows.is_empty() {
        stores.messages.save_batch(&rows).await.unwrap();
    }
    stores
}

async fn cover(stores: &StoreProvider, from: u64, to: u64) {
    stores
        .timeline_coverage
        .add("c1", SeqRange::new(from, to).unwrap())
        .await
        .unwrap();
}

/// 本地还有更旧的孤岛 [1, 36]：补齐从接着最新的那段区间的起点 980 开始，不从最旧一条开始。
#[tokio::test]
async fn backfill_starts_at_the_latest_range_not_at_the_oldest_local_row() {
    let stores = stores(1000, 0, &[1, 36, 980, 1000]).await;
    cover(&stores, 1, 36).await;
    cover(&stores, 980, 1000).await;
    assert_eq!(history_backfill_boundary(&stores, "c1").await.unwrap(), 980);
}

#[tokio::test]
async fn backfill_is_done_when_the_latest_range_starts_at_one() {
    let stores = stores(12, 0, &[3, 12]).await;
    cover(&stores, 1, 12).await;
    assert_eq!(history_backfill_boundary(&stores, "c1").await.unwrap(), 1);
}

/// 没有任何区间：从会话已知最新 seq 之上开始；清空到 max_seq 的会话已经补完。
#[tokio::test]
async fn without_ranges_backfill_starts_above_the_newest_known_seq() {
    let stores_with_rows = stores(50, 0, &[41, 45]).await;
    assert_eq!(
        history_backfill_boundary(&stores_with_rows, "c1")
            .await
            .unwrap(),
        51
    );
    let cleared = stores(30, 30, &[]).await;
    assert_eq!(history_backfill_boundary(&cleared, "c1").await.unwrap(), 1);
    let cleared_then_new = stores(34, 30, &[31, 34]).await;
    assert_eq!(
        history_backfill_boundary(&cleared_then_new, "c1")
            .await
            .unwrap(),
        35
    );
}
