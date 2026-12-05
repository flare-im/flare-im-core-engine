use super::*;

fn row(id: &str, seq: u64) -> IMMessage {
    let message = IMMessage {
        server_id: id.into(),
        client_msg_id: format!("client-{id}"),
        conversation_id: "conversation".into(),
        conversation_seq: seq,
        ..Default::default()
    };
    message
}

#[test]
fn trimming_persisted_rows_keeps_local_and_uncommitted_rows() {
    let mut rows = MemoryMessageRows::default();
    for seq in 1..=6 {
        let id = seq.to_string();
        rows.insert(id.clone(), row(&id, seq));
        rows.record_persisted(&id);
    }
    let mut pending = row("pending", 0);
    pending.local_state.is_local = true;
    rows.insert("pending".into(), pending);
    rows.record_persisted("pending");
    rows.get_mut("1").unwrap().is_edited = true;
    rows.prune_persisted(3);

    assert_eq!(rows.persisted_order.len(), 3);
    assert_eq!(rows.values().count(), 5);
    assert_eq!(rows.conversation("conversation").count(), 5);
    assert!(rows.client_rows("client-2").next().is_none());
    assert!(rows.get("1").unwrap().is_edited);
    assert!(rows.get("pending").unwrap().local_state.is_local);
    for seq in 4..=6 {
        assert!(rows.get(&seq.to_string()).is_some());
    }
}
