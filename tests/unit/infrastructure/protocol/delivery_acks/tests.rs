use super::*;
use crate::infrastructure::protocol::ProtobufCodec;

fn acks() -> DeliveryAcks {
    DeliveryAcks::new(
        &crate::runtime::executor::PlatformTasks,
        Arc::new(PacketSender::new(
            Arc::new(tokio::sync::Mutex::new(None)),
            Arc::new(ProtobufCodec),
        )),
    )
}

fn pairs(acks: &[ConversationAck]) -> Vec<(&str, u64)> {
    acks.iter()
        .map(|ack| (ack.conversation_id.as_str(), ack.last_delivered_seq))
        .collect()
}

/// 窗口内每个会话只留最大值，只有第一批安排定时；取走后下一批重新安排。
#[test]
fn a_window_keeps_the_highest_seq_per_conversation() {
    let acks = acks();
    assert!(acks.note(vec![("c2".into(), 4), ("c1".into(), 7)]));
    assert!(!acks.note(vec![("c1".into(), 5), ("c2".into(), 9)]));
    assert!(!acks.note(vec![("c3".into(), 1)]));
    assert_eq!(pairs(&acks.drain()), vec![("c1", 7), ("c2", 9), ("c3", 1)]);
    assert!(acks.drain().is_empty());
    assert!(acks.note(vec![("c1".into(), 8)]), "新的窗口重新定时");
}

/// 没有会话或没有 seq 的条目确认不了，也不为它们定时。
#[test]
fn entries_without_a_conversation_or_seq_are_skipped() {
    let acks = acks();
    assert!(!acks.note(vec![(String::new(), 3), ("c1".into(), 0)]));
    assert!(!acks.note(Vec::new()));
    assert!(acks.drain().is_empty());
}

/// 没有连接时冲刷不报错，攒着的确认随之丢弃（它们只对写出消息的那条连接有意义）。
#[tokio::test]
async fn flushing_without_a_connection_drops_the_window() {
    let acks = acks();
    assert!(acks.note(vec![("c1".into(), 3)]));
    acks.flush().await;
    assert!(acks.drain().is_empty());
}

impl DeliveryAcks {
    /// 攒着还没发的确认（会话、seq），按会话排序。
    pub(crate) fn pending_confirmations(&self) -> Vec<(String, u64)> {
        let mut pending: Vec<(String, u64)> = self
            .pending()
            .highest
            .iter()
            .map(|(conversation_id, seq)| (conversation_id.clone(), *seq))
            .collect();
        pending.sort();
        pending
    }
}
