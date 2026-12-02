use super::*;

impl SyncProtocolAdapter {
    pub(super) async fn get_remote_cursor_seq(
        &self,
        _user_id: &str,
        conversation_id: &str,
    ) -> Result<Option<u64>> {
        // A missing remote cursor triggers a full summary fetch; a zero cursor does not.
        self.sync_socket.request_get_cursor(conversation_id).await
    }

    /// 推送远端游标。**不做读-比较-写**：服务端 `update_sync_cursor` 已单调合并
    /// （merge_cursor_monotonic + read/message/sync_at 取 max，有测试守护）——
    /// 客户端预读 GetSyncCursor 每次推进多一个 RPC 且缓存 miss 时触发服务端全量 bootstrap。
    pub(super) async fn update_remote_cursor_seq(
        &self,
        conversation_id: &str,
        last_seq: u64,
    ) -> Result<()> {
        let local_read_seq = self
            .stores
            .conversations
            .get(conversation_id)
            .await
            .ok()
            .flatten()
            .and_then(|conversation| ReadPosition::from_conversation(&conversation).ack_read_seq())
            .unwrap_or(0);
        self.push_remote_cursor(conversation_id, last_seq, local_read_seq)
            .await
    }

    pub(super) async fn push_remote_cursor(
        &self,
        conversation_id: &str,
        last_seq: u64,
        local_read_seq: u64,
    ) -> Result<()> {
        self.sync_socket
            .request_update_cursor(
                conversation_id,
                last_seq,
                local_read_seq,
                i64::try_from(now_millis()).unwrap_or(i64::MAX),
            )
            .await
    }
}
