use super::*;

impl SyncProtocolAdapter {
    pub(super) async fn get_remote_cursor_seq(
        &self,
        _user_id: &str,
        conversation_id: &str,
    ) -> Result<Option<u64>> {
        let resp = self
            .sync_request_use_case
            .request_get_cursor(GetSyncCursorSync {
                device_id: self.sync_request_use_case.device_id().to_string(),
                conversation_id: conversation_id.to_string(),
                ..Default::default()
            })
            .await?;
        let Some(SyncResPayload::GetSyncCursor(res)) = resp.payload else {
            return Ok(None);
        };
        // 编排器 GetSyncCursor 在缓存未命中时返回 cursor=None。若当成 0 再与本地取 max，
        // 会误用本地 SQLite 里陈旧的毫秒游标做增量过滤，导致会话列表永远为空（conversation 侧 bootstrap 实际有数据）。
        let Some(parsed) = res.cursor else {
            return Ok(None);
        };
        Ok(Some(parsed.last_conversation_seq))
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
        let resp = self
            .sync_request_use_case
            .request_update_cursor(UpdateSyncCursorSync {
                cursor: Some(MultiDeviceCursor {
                    device_id: self.sync_request_use_case.device_id().to_string(),
                    conversation_id: conversation_id.to_string(),
                    last_conversation_seq: last_seq,
                    last_sync_at: now_millis() as i64,
                    last_read_seq: local_read_seq,
                    last_message_seq: 0,
                }),
            })
            .await?;
        let Some(SyncResPayload::UpdateSyncCursor(res)) = resp.payload else {
            return Ok(());
        };
        let _ = res.cursor;
        Ok(())
    }
}
