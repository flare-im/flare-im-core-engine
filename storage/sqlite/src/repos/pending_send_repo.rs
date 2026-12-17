use async_trait::async_trait;
use prost::Message as ProstMessage;
use sqlx::{QueryBuilder, Sqlite, SqlitePool};

use flare_im_core_engine::storage::{PendingSendReader, PendingSendVo, PendingSendWriter};
use flare_im_core_engine::{CoreSdkError, ErrorCode, Result};

/// 待发队列（SQLite）。
///
/// 发送顺序按入队时刻（发件箱保证它在一个队列里严格递增，跨重启也续得上）；入队时刻相同的旧条目
/// 按写入先后（`rowid`），不看 `client_msg_id`（随机值，按它排会打乱会话内顺序）。
pub struct SqlitePendingSendRepo {
    pool: SqlitePool,
}

impl SqlitePendingSendRepo {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

fn encode_entry(vo: &PendingSendVo) -> Vec<u8> {
    vo.message.to_proto().encode_to_vec()
}

// The wire message omits the local sources needed to finish an upload.
type PendingRow = (Vec<u8>, i64, Option<String>);

fn decode_entry((data, enqueued_at_ms, upload_state): PendingRow) -> Result<PendingSendVo> {
    let proto = flare_im_core_engine::model::Message::decode(data.as_slice()).map_err(|e| {
        CoreSdkError::localized(
            flare_im_core_engine::ErrorCode::DatabaseError,
            e.to_string(),
        )
    })?;
    let mut message = flare_im_core_engine::model::IMMessage::try_from(proto)
        .map_err(|error| CoreSdkError::localized(ErrorCode::DatabaseError, error.to_string()))?;
    if let Some(state) = upload_state {
        message.local_state = serde_json::from_str(&state).map_err(|_| {
            CoreSdkError::localized(ErrorCode::DatabaseError, "invalid pending upload state")
        })?;
        if !message.local_state.uploading || message.local_state.pending_uploads.is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::DatabaseError,
                "missing pending upload sources",
            ));
        }
    }
    Ok(PendingSendVo {
        client_msg_id: message.client_msg_id.clone(),
        conversation_id: message.conversation_id.clone(),
        message,
        enqueued_at_ms: u64::try_from(enqueued_at_ms).map_err(|_| {
            CoreSdkError::localized(ErrorCode::DatabaseError, "invalid pending send time")
        })?,
    })
}

#[async_trait]
impl PendingSendReader for SqlitePendingSendRepo {
    async fn get(&self, client_msg_id: &str) -> Result<Option<PendingSendVo>> {
        let row: Option<PendingRow> = sqlx::query_as(
            "SELECT data, enqueued_at_ms, upload_state FROM pending_sends WHERE client_msg_id = ?",
        )
        .bind(client_msg_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        row.map(decode_entry).transpose()
    }

    async fn list(&self) -> Result<Vec<PendingSendVo>> {
        let rows: Vec<PendingRow> = sqlx::query_as(
            "SELECT data, enqueued_at_ms, upload_state FROM pending_sends ORDER BY enqueued_at_ms ASC, rowid ASC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        rows.into_iter().map(decode_entry).collect()
    }

    async fn take_oldest(&self) -> Result<Option<PendingSendVo>> {
        // 先按索引解析队首 client_msg_id，再主键取 BLOB，避免单条语句对大表排序+拉全行。
        let row: Option<PendingRow> = sqlx::query_as(
            r#"SELECT data, enqueued_at_ms, upload_state FROM pending_sends
               WHERE client_msg_id = (
                 SELECT client_msg_id FROM pending_sends
                 ORDER BY enqueued_at_ms ASC, rowid ASC LIMIT 1
               )"#,
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        row.map(decode_entry).transpose()
    }

    async fn list_oldest_excluding(
        &self,
        excluded_client_msg_ids: &[String],
        limit: usize,
    ) -> Result<Vec<PendingSendVo>> {
        if limit == 0 {
            return Ok(Vec::new());
        }

        let mut builder = QueryBuilder::<Sqlite>::new(
            "SELECT data, enqueued_at_ms, upload_state FROM pending_sends",
        );
        let excluded = excluded_client_msg_ids
            .iter()
            .filter(|id| !id.is_empty())
            .collect::<Vec<_>>();
        if !excluded.is_empty() {
            builder.push(" WHERE client_msg_id NOT IN (");
            let mut separated = builder.separated(", ");
            for id in excluded {
                separated.push_bind(id);
            }
            separated.push_unseparated(")");
        }
        builder.push(" ORDER BY enqueued_at_ms ASC, rowid ASC LIMIT ");
        builder.push_bind(limit as i64);

        let rows: Vec<PendingRow> = builder
            .build_query_as()
            .fetch_all(&self.pool)
            .await
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        rows.into_iter().map(decode_entry).collect()
    }
}

pub(super) async fn insert_pending<'a>(
    executor: impl sqlx::Executor<'a, Database = Sqlite>,
    entry: &PendingSendVo,
) -> Result<()> {
    let data = encode_entry(entry);
    let local = &entry.message.local_state;
    if local.uploading && local.pending_uploads.is_empty() {
        return Err(CoreSdkError::localized(
            ErrorCode::InvalidParameter,
            "missing pending upload sources",
        ));
    }
    let upload_state = local
        .uploading
        .then(|| serde_json::to_string(local))
        .transpose()
        .map_err(|_| {
            CoreSdkError::localized(
                ErrorCode::DatabaseError,
                "cannot encode pending upload state",
            )
        })?;
    sqlx::query(
        r#"INSERT OR REPLACE INTO pending_sends
           (client_msg_id, conversation_id, enqueued_at_ms, data, upload_state)
           VALUES (?, ?, ?, ?, ?)"#,
    )
    .bind(&entry.client_msg_id)
    .bind(&entry.conversation_id)
    .bind(i64::try_from(entry.enqueued_at_ms).map_err(|_| {
        CoreSdkError::localized(ErrorCode::DatabaseError, "invalid pending send time")
    })?)
    .bind(data)
    .bind(upload_state)
    .execute(executor)
    .await
    .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
    Ok(())
}

#[async_trait]
impl PendingSendWriter for SqlitePendingSendRepo {
    async fn push(&self, entry: PendingSendVo) -> Result<()> {
        insert_pending(&self.pool, &entry).await
    }

    async fn pop(&self, client_msg_id: &str) -> Result<Option<PendingSendVo>> {
        let db_err =
            |e: sqlx::Error| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string());
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let row: Option<PendingRow> = sqlx::query_as(
            "DELETE FROM pending_sends WHERE client_msg_id = ? RETURNING data, enqueued_at_ms, upload_state",
        )
        .bind(client_msg_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        // 解码失败时回滚，保留原始记录供重试或修复。
        let entry = row.map(decode_entry).transpose()?;
        tx.commit().await.map_err(db_err)?;
        Ok(entry)
    }
}

#[cfg(test)]
mod tests {
    use super::super::init_schema;
    use super::SqlitePendingSendRepo;
    use flare_im_core_engine::model::IMMessage;
    use flare_im_core_engine::storage::{PendingSendReader, PendingSendVo, PendingSendWriter};
    use sqlx::SqlitePool;

    fn pending(client_msg_id: &str, enqueued_at_ms: u64) -> PendingSendVo {
        let message = IMMessage {
            client_msg_id: client_msg_id.to_string(),
            conversation_id: "conv".to_string(),
            ..Default::default()
        };
        PendingSendVo {
            client_msg_id: client_msg_id.to_string(),
            conversation_id: "conv".to_string(),
            message,
            enqueued_at_ms,
        }
    }

    #[tokio::test]
    async fn pending_media_keeps_local_sources_until_the_uploaded_message_replaces_it() {
        use flare_im_core_engine::content::{ContentBuilder, MessageBuilder};
        use flare_im_core_engine::prelude::MediaSource;

        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        init_schema(&pool).await.unwrap();
        let repo = SqlitePendingSendRepo::new(pool);
        for (path, content, original) in [
            (
                "/local/image.jpg",
                ContentBuilder::image("/local/image.jpg"),
                true,
            ),
            (
                "/local/voice.ogg",
                ContentBuilder::audio("/local/voice.ogg"),
                false,
            ),
        ] {
            let mut message = IMMessage::try_from(
                MessageBuilder::new("conv", "alice")
                    .single_chat()
                    .channel("peer")
                    .content(content.build())
                    .build()
                    .unwrap(),
            )
            .unwrap();
            let id = message.client_msg_id.clone();
            let source = MediaSource::Path(path.into());
            message.local_state.uploading = true;
            message.local_state.send_original = original;
            message.local_state.pending_uploads.push(source.clone());
            let mut entry = pending(&id, 17);
            entry.message = message;
            repo.push(entry.clone()).await.unwrap();
            for row in [
                repo.get(&id).await.unwrap().unwrap(),
                repo.take_oldest().await.unwrap().unwrap(),
                repo.list().await.unwrap().pop().unwrap(),
                repo.list_oldest_excluding(&[], 1)
                    .await
                    .unwrap()
                    .pop()
                    .unwrap(),
                repo.pop(&id).await.unwrap().unwrap(),
            ] {
                let local = row.message.local_state;
                assert!(local.uploading);
                assert_eq!(local.send_original, original);
                assert_eq!(local.pending_uploads, std::slice::from_ref(&source));
            }
            repo.push(entry).await.unwrap();
            repo.push(pending(&id, 17)).await.unwrap();
            let sent = repo.pop(&id).await.unwrap().unwrap();
            assert!(!sent.message.local_state.uploading);
            assert!(sent.message.local_state.pending_uploads.is_empty());
            assert!(repo.list().await.unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn pending_media_keeps_existing_messages_when_adding_upload_state() {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::query(
            "CREATE TABLE pending_sends (client_msg_id TEXT PRIMARY KEY, conversation_id TEXT NOT NULL,
             enqueued_at_ms INTEGER NOT NULL, data BLOB NOT NULL)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO pending_sends VALUES ('saved', 'conv', 17, ?)")
            .bind(super::encode_entry(&pending("saved", 17)))
            .execute(&pool)
            .await
            .unwrap();
        init_schema(&pool).await.unwrap();
        let upload: Option<String> = sqlx::query_scalar(
            "SELECT upload_state FROM pending_sends WHERE client_msg_id = 'saved'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(upload.is_none());
        let repo = SqlitePendingSendRepo::new(pool);
        let saved = repo.pop("saved").await.unwrap().unwrap();
        assert_eq!(saved.enqueued_at_ms, 17);
        assert!(!saved.message.local_state.uploading);
    }

    #[tokio::test]
    async fn concurrent_pops_deliver_the_entry_once() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        init_schema(&pool).await.unwrap();
        let repo = SqlitePendingSendRepo::new(pool);
        repo.push(pending("client-1", 17)).await.unwrap();
        let (first, second) = tokio::join!(repo.pop("client-1"), repo.pop("client-1"));
        let popped: Vec<_> = [first.unwrap(), second.unwrap()]
            .into_iter()
            .flatten()
            .collect();
        assert_eq!(popped.len(), 1);
        assert_eq!(popped[0].client_msg_id, "client-1");
        assert_eq!(popped[0].enqueued_at_ms, 17);
        assert!(repo.get("client-1").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn pop_preserves_the_row_when_the_payload_cannot_be_decoded() {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        init_schema(&pool).await.unwrap();
        sqlx::query("INSERT INTO pending_sends (client_msg_id, conversation_id, enqueued_at_ms, data) VALUES ('broken', 'conv', 17, X'FF')")
            .execute(&pool).await.unwrap();
        let repo = SqlitePendingSendRepo::new(pool.clone());
        assert!(repo.pop("broken").await.is_err());
        let data: Vec<u8> =
            sqlx::query_scalar("SELECT data FROM pending_sends WHERE client_msg_id = 'broken'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(data, vec![0xff]);
    }

    #[tokio::test]
    async fn list_oldest_excluding_filters_in_flight_and_limits() {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        init_schema(&pool).await.unwrap();
        let repo = SqlitePendingSendRepo::new(pool);
        for entry in [
            pending("client-1", 10),
            pending("client-2", 20),
            pending("client-3", 30),
            pending("client-4", 40),
        ] {
            repo.push(entry).await.unwrap();
        }

        let excluded = vec!["client-1".to_string(), "client-3".to_string()];
        let rows = repo.list_oldest_excluding(&excluded, 2).await.unwrap();

        let ids = rows
            .into_iter()
            .map(|entry| entry.client_msg_id)
            .collect::<Vec<_>>();
        assert_eq!(ids, vec!["client-2".to_string(), "client-4".to_string()]);
    }

    /// 入队时刻相同（升级前写下的旧条目）时按写入先后，不按 client_msg_id：会话内顺序不被随机 ID 打乱。
    #[tokio::test]
    async fn equal_enqueue_times_keep_the_write_order() {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        init_schema(&pool).await.unwrap();
        let repo = SqlitePendingSendRepo::new(pool);
        for id in ["zz-first", "mm-second", "aa-third"] {
            repo.push(pending(id, 7)).await.unwrap();
        }
        repo.push(pending("00-later", 8)).await.unwrap();

        let ids = |rows: Vec<PendingSendVo>| {
            rows.into_iter()
                .map(|entry| entry.client_msg_id)
                .collect::<Vec<_>>()
        };
        let order = vec!["zz-first", "mm-second", "aa-third", "00-later"];
        assert_eq!(
            ids(repo.list_oldest_excluding(&[], 10).await.unwrap()),
            order
        );
        assert_eq!(ids(repo.list().await.unwrap()), order);
        assert_eq!(
            repo.take_oldest().await.unwrap().unwrap().client_msg_id,
            "zz-first"
        );
    }
}
