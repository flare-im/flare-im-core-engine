use super::MessageDeduper;
use crate::domain::IMMessage;

#[tokio::test]
async fn duplicate_server_id_is_deduped() {
    let deduper = MessageDeduper::new(Some(16));
    let mut message = IMMessage::new(flare_proto::common::Message::default());
    message.server_id = "server-1".to_string();

    assert!(deduper.record_if_new(&message).await);
    assert!(!deduper.record_if_new(&message).await);
}
