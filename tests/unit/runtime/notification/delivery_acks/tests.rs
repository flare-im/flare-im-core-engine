use super::*;

fn at(conversation_id: &str, seq: u64) -> Delivery {
    Delivery {
        conversation_id: conversation_id.to_owned(),
        seq,
        message_ids: Vec::new(),
    }
}

fn by_id(conversation_id: &str, message_ids: &[&str]) -> Delivery {
    Delivery {
        conversation_id: conversation_id.to_owned(),
        seq: 0,
        message_ids: message_ids.iter().map(|id| (*id).to_owned()).collect(),
    }
}

fn acks() -> DeliveryAcks {
    DeliveryAcks::new(
        &crate::runtime::executor::PlatformTasks,
        Arc::new(PacketSender::new(Arc::new(tokio::sync::Mutex::new(None)))),
    )
}

/// 窗口内每个会话只留最大值，只有第一批安排定时；取走后下一批重新安排。
#[test]
fn a_window_keeps_the_highest_seq_per_conversation() {
    let acks = acks();
    assert!(acks.note(vec![at("c2", 4), at("c1", 7)]));
    assert!(!acks.note(vec![at("c1", 5), at("c2", 9)]));
    assert!(!acks.note(vec![at("c3", 1)]));
    assert_eq!(acks.drain(), vec![at("c1", 7), at("c2", 9), at("c3", 1)]);
    assert!(acks.drain().is_empty());
    assert!(acks.note(vec![at("c1", 8)]), "新的窗口重新定时");
}

/// 没有会话、或既没有 seq 也没有消息 ID 的条目确认不了，也不为它们定时。
#[test]
fn entries_without_a_conversation_or_position_are_skipped() {
    let acks = acks();
    assert!(!acks.note(vec![at("", 3), at("c1", 0), by_id("", &["n-1"])]));
    assert!(!acks.note(Vec::new()));
    assert!(acks.drain().is_empty());
}

/// 没有 seq 的个人通知按消息 ID 逐条确认：同一会话的 ID 在窗口里合并去重，和 seq 一起发。
#[test]
fn message_ids_are_merged_per_conversation() {
    let acks = acks();
    assert!(acks.note(vec![by_id("inbox", &["n-1"])]));
    assert!(!acks.note(vec![by_id("inbox", &["n-2", "n-1"]), at("inbox", 3)]));
    assert_eq!(
        acks.drain(),
        vec![Delivery {
            conversation_id: "inbox".into(),
            seq: 3,
            message_ids: vec!["n-1".into(), "n-2".into()],
        }]
    );
}

/// 没有连接时冲刷不报错，攒着的确认随之丢弃（它们只对写出消息的那条连接有意义）。
#[tokio::test]
async fn flushing_without_a_connection_drops_the_window() {
    let acks = acks();
    assert!(acks.note(vec![at("c1", 3)]));
    acks.flush().await;
    assert!(acks.drain().is_empty());
}

impl DeliveryAcks {
    /// 攒着还没发的按 seq 确认（会话、seq），按会话排序。
    pub(crate) fn pending_confirmations(&self) -> Vec<(String, u64)> {
        let mut pending: Vec<(String, u64)> = self
            .pending()
            .highest
            .values()
            .filter(|delivery| delivery.seq > 0)
            .map(|delivery| (delivery.conversation_id.clone(), delivery.seq))
            .collect();
        pending.sort();
        pending
    }

    /// 攒着还没发的按消息 ID 确认（会话、消息 ID），按会话排序。
    pub(crate) fn pending_message_ids(&self) -> Vec<(String, Vec<String>)> {
        let mut pending: Vec<(String, Vec<String>)> = self
            .pending()
            .highest
            .values()
            .filter(|delivery| !delivery.message_ids.is_empty())
            .map(|delivery| {
                (
                    delivery.conversation_id.clone(),
                    delivery.message_ids.clone(),
                )
            })
            .collect();
        pending.sort();
        pending
    }
}
