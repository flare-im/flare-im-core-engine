use super::*;
use flare_im_core_protocol_grpc_types::common::{AckBatch, ConversationAck, PushAck, ReadAck};

fn delivered(conversation: &str, seq: u64) -> ConversationAck {
    ConversationAck {
        conversation_id: conversation.into(),
        last_delivered_seq: seq,
        ..Default::default()
    }
}

fn batch(conversation_acks: Vec<ConversationAck>) -> Ack {
    Ack {
        ack_id: None,
        ack_at: Some(42),
        payload: Some(AckPayload::Batch(AckBatch {
            conversation_acks,
            ..Default::default()
        })),
    }
}

fn read(conversation: &str, seq: u64) -> Ack {
    Ack {
        ack_id: None,
        ack_at: None,
        payload: Some(AckPayload::Read(ReadAck {
            conversation_id: conversation.into(),
            read_seq: seq,
            device_id: None,
            ack_id: None,
        })),
    }
}

fn seq_of(ack: &Ack) -> u64 {
    match ack.payload.as_ref() {
        Some(AckPayload::Read(read)) => read.read_seq,
        Some(AckPayload::Conversation(delivered)) => delivered.last_delivered_seq,
        _ => 0,
    }
}

/// 每个会话只留最大值；窗口外的不补发；不是取最大值语义的回执不记。
#[test]
fn keeps_the_latest_per_conversation_within_the_window() {
    let mut ledger = AckLedger::default();
    ledger.record(&read("c1", 5), 1_000);
    ledger.record(&read("c1", 3), 1_100);
    ledger.record(&read("c1", 7), 1_200);
    ledger.record(&read("c2", 2), 500);
    ledger.record(
        &Ack {
            ack_id: None,
            ack_at: None,
            payload: Some(AckPayload::Conversation(ConversationAck {
                conversation_id: "c1".into(),
                server_msg_ids: vec![],
                last_delivered_seq: 9,
                attributes: Default::default(),
            })),
        },
        1_300,
    );
    ledger.record(
        &Ack {
            ack_id: None,
            ack_at: None,
            payload: Some(AckPayload::Push(PushAck::default())),
        },
        1_400,
    );
    let due = ledger.since(900);
    assert_eq!(due.iter().map(seq_of).collect::<Vec<_>>(), vec![7, 9]);
    assert_eq!(ledger.len(), 3);
}

/// 批确认拆开按会话记，各自取最大值：补发出来的是一个会话一条，没有整批。
#[test]
fn a_batch_is_kept_per_conversation() {
    let mut ledger = AckLedger::default();
    ledger.record(&batch(vec![delivered("c1", 5), delivered("c2", 8)]), 1_000);
    ledger.record(&batch(vec![delivered("c1", 4), delivered("", 9)]), 1_100);
    ledger.record(&read("c1", 2), 1_200);
    assert_eq!(ledger.len(), 3, "c1 与 c2 的送达确认，外加 c1 的已读");

    let mut kept = Vec::new();
    for ack in ledger.since(0) {
        match ack.payload {
            Some(AckPayload::Conversation(confirmation)) => {
                assert_eq!(ack.ack_at, Some(42), "回执时间随批确认");
                kept.push((
                    confirmation.conversation_id,
                    confirmation.last_delivered_seq,
                ));
            }
            Some(AckPayload::Read(read)) => assert_eq!(read.read_seq, 2),
            other => panic!("unexpected ledger entry {other:?}"),
        }
    }
    kept.sort();
    assert_eq!(kept, vec![("c1".to_owned(), 5), ("c2".to_owned(), 8)]);
}

#[test]
fn is_bounded() {
    let mut ledger = AckLedger::default();
    for i in 0..(MAX_ENTRIES as u64 + 10) {
        ledger.record(&read(&format!("c{i}"), 1), i);
    }
    assert_eq!(ledger.len(), MAX_ENTRIES);
    assert!(
        ledger.since(0).iter().all(|ack| seq_of(ack) == 1),
        "最旧的被淘汰"
    );
}
