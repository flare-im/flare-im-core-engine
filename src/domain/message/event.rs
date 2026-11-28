//! Committed message identity for consumers of the local timeline.

#[derive(Clone, Debug)]
pub struct CommittedMessage {
    pub conversation_id: String,
    pub server_id: String,
    pub client_msg_id: String,
    pub seq: u64,
}
