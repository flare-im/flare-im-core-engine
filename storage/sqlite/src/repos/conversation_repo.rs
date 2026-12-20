//! SQLite 会话仓储：与 [schema] 中 conversations 表结构一致，按列读写，无 data BLOB。
//! 排序与 idx_conversations_sort 一致：is_archived → is_pinned DESC → last_message_at DESC。

use std::collections::HashMap;

use async_trait::async_trait;
use sqlx::{QueryBuilder, Row, Sqlite, SqlitePool};

use super::search::escaped_like_contains;
use flare_im_core_engine::content::message_elem::{
    MessagePreviewElem, decoded_content_to_elem, elem_preview_storage_payload,
};
use flare_im_core_engine::model::conversation::{ConversationLocalState, ConversationType};
use flare_im_core_engine::model::{Conversation, ConversationListQuery, decode_content_bytes};
use flare_im_core_engine::storage::{
    ConversationReader, ConversationWriter, MemberKey, ParticipantDisplaySnapshot, business_name,
    set_local_cleared_through_seq,
};
use flare_im_core_engine::{CoreSdkError, ErrorCode, Result};

use super::identity_repair;

async fn retention_hides_preview_tx(
    tx: &mut sqlx::Transaction<'_, Sqlite>,
    conversation_id: &str,
    message_id: Option<&str>,
) -> Result<bool> {
    let state = sqlx::query_scalar::<_, Vec<u8>>("SELECT retention_state FROM messages WHERE conversation_id = ? AND ((server_id = ? AND server_id != '') OR (server_id = '' AND client_msg_id = ?)) LIMIT 1")
        .bind(conversation_id).bind(message_id).bind(message_id).fetch_optional(&mut **tx).await.map_err(sqlx_err)?;
    let Some(bytes) = state.filter(|bytes| !bytes.is_empty()) else {
        return Ok(false);
    };
    let state = <flare_im_core_protocol::common::MessageRetentionState as prost::Message>::decode(
        bytes.as_slice(),
    )
    .map_err(|error| CoreSdkError::localized(ErrorCode::DatabaseError, error.to_string()))?;
    Ok(flare_im_core_engine::storage::retention_hides_content(
        &state,
    ))
}

/// 与 schema 中 conversations 表列顺序一致的 i32 枚举（由 SDK 会话类型 policy 统一维护）。
fn conversation_type_to_i32(t: &ConversationType) -> i32 {
    t.to_proto_int()
}

fn i32_to_conversation_type(v: i32) -> ConversationType {
    ConversationType::from_proto_int(v)
}

fn sqlx_err(e: sqlx::Error) -> CoreSdkError {
    CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string())
}

fn parse_ext(s: Option<&str>) -> HashMap<String, String> {
    let s = match s {
        Some(x) if !x.is_empty() => x,
        _ => return HashMap::new(),
    };
    serde_json::from_str(s).unwrap_or_default()
}

fn merge_identity_conversation(mut target: Conversation, mut source: Conversation) -> Conversation {
    source.conversation_id = target.conversation_id.clone();
    if target.channel_id.trim().is_empty() {
        target.channel_id = source.channel_id;
    }
    if target.business_type.trim().is_empty() {
        target.business_type = source.business_type;
    }
    if target.display_name.trim().is_empty() {
        target.display_name = source.display_name;
    }
    if target.avatar_url.trim().is_empty() {
        target.avatar_url = source.avatar_url;
    }
    if target.account.remark.is_none() {
        target.account.remark = source.account.remark;
    }
    if target.description.is_none() {
        target.description = source.description;
    }
    if target.draft.is_none() {
        target.draft = source.draft;
    }
    let source_is_newer = source.max_seq > target.max_seq
        || (source.max_seq == target.max_seq
            && source.last_message_at.unwrap_or_default()
                > target.last_message_at.unwrap_or_default());
    if source_is_newer {
        target.last_message_id = source.last_message_id;
        target.last_sender_id = source.last_sender_id;
        target.last_message_at = source.last_message_at;
        target.last_message_preview = source.last_message_preview;
        target.last_message = source.last_message;
        target.last_sender_nickname = source.last_sender_nickname;
        target.last_sender_avatar_url = source.last_sender_avatar_url;
        target.max_seq = target.max_seq.max(source.max_seq);
    }
    target.members_count = target.members_count.max(source.members_count);
    target.unread_count = target.unread_count.max(source.unread_count);
    target.last_read_seq = target.last_read_seq.max(source.last_read_seq);
    target.visible_after_seq = target.visible_after_seq.max(source.visible_after_seq);
    target.is_pinned |= source.is_pinned;
    target.is_muted |= source.is_muted;
    target.is_archived |= source.is_archived;
    target.version = target.version.max(source.version);
    target.updated_at = target.updated_at.max(source.updated_at);
    target.created_at = match (target.created_at, source.created_at) {
        (0, value) => value,
        (value, 0) => value,
        (left, right) => left.min(right),
    };
    target.updated_at_ts = target.updated_at_ts.max(source.updated_at_ts);
    target.mention_count = target.mention_count.max(source.mention_count);
    target.mention_me |= source.mention_me;
    if target.badge.is_none() {
        target.badge = source.badge;
    }
    if target.account.role.is_none() {
        target.account.role = source.account.role;
    }
    for (key, value) in source.ext {
        target.ext.entry(key).or_insert(value);
    }
    target
}

pub struct SqliteConversationRepo {
    pool: SqlitePool,
}

impl SqliteConversationRepo {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    async fn delete_invalid_conversation_rows(&self) -> Result<()> {
        sqlx::query("DELETE FROM conversations WHERE TRIM(COALESCE(conversation_id, '')) = ''")
            .execute(&self.pool)
            .await
            .map_err(sqlx_err)?;
        Ok(())
    }

    async fn repair_missing_message_previews_from_content(&self) -> Result<()> {
        let rows = sqlx::query(
            r#"SELECT rowid, encoded_content
               FROM messages
               WHERE TRIM(COALESCE(text, '')) = ''
                 AND length(COALESCE(encoded_content, X'')) > 0"#,
        )
        .fetch_all(&self.pool)
        .await
        .map_err(sqlx_err)?;

        for row in rows {
            let rowid: i64 = row.try_get("rowid").map_err(sqlx_err)?;
            let encoded_content: Vec<u8> = row.try_get("encoded_content").map_err(sqlx_err)?;
            let Some(preview) = preview_from_encoded_content(&encoded_content) else {
                continue;
            };
            sqlx::query("UPDATE messages SET text = ? WHERE rowid = ?")
                .bind(preview)
                .bind(rowid)
                .execute(&self.pool)
                .await
                .map_err(sqlx_err)?;
        }

        Ok(())
    }

    /// Recover account projections after schema initialization, before exposing readers.
    pub(crate) async fn repair_account_projections(&self) -> Result<()> {
        self.delete_invalid_conversation_rows().await?;
        self.repair_missing_message_previews_from_content().await?;
        identity_repair::repair_single_chat_message_aliases(&self.pool).await?;
        // Seek to the next distinct conversation in the index. Most conversations
        // already have a projection and need no visit to their message bodies.
        sqlx::query(REPAIR_MISSING_CONVERSATION_PROJECTIONS)
            .execute(&self.pool)
            .await
            .map_err(sqlx_err)?;
        Ok(())
    }

    fn select_with_latest_visible_message(where_clause: &str) -> String {
        // The common confirmed-message path can seek by conversation and sequence.
        // Preserve the timestamp rule for unsequenced rows in a separate branch.
        let preview_sql = |alias: &str| {
            format!(
                "COALESCE(NULLIF(TRIM({alias}.text), ''), NULLIF(TRIM(CASE WHEN json_valid(COALESCE({alias}.attributes, '')) THEN json_extract({alias}.attributes, '$.contentText') END), ''))"
            )
        };
        format!(
            r#"SELECT c.conversation_id, c.conversation_type, c.business_type, c.channel_id,
                      c.members_count, c.display_name, c.avatar_url, c.remark, c.description,
                      CASE
                          WHEN lm.rowid IS NOT NULL
                              THEN COALESCE(NULLIF(lm.server_id, ''), NULLIF(lm.client_msg_id, ''), NULLIF(TRIM(c.last_message_id), ''))
                          ELSE NULLIF(TRIM(c.last_message_id), '')
                      END AS last_message_id,
                      CASE
                          WHEN lm.rowid IS NOT NULL
                              THEN COALESCE(NULLIF(lm.sender_id, ''), NULLIF(TRIM(c.last_sender_id), ''))
                          ELSE NULLIF(TRIM(c.last_sender_id), '')
                      END AS last_sender_id,
                      CASE
                          WHEN lm.rowid IS NOT NULL
                              THEN COALESCE(NULLIF(lm.effective_at, 0), c.last_message_at)
                          ELSE c.last_message_at
                      END AS last_message_at,
                      CASE
                          WHEN lm.rowid IS NOT NULL THEN lm.text
                          ELSE c.last_message_preview
                      END AS last_message_preview,
                      c.last_sender_nickname, c.last_sender_avatar_url,
                      c.unread_count, c.last_read_seq, c.max_seq, c.visible_after_seq,
                      c.is_pinned, c.is_muted, c.is_mention_only, c.is_archived, c.version, c.updated_at,
                      c.created_at, c.updated_at_ts, c.ext, c.draft,
                      c.mention_count, c.mention_me, c.badge, c.role, c.member_preview, c.participant_version
               FROM conversations c
               LEFT JOIN (
                   SELECT rowid, server_id, client_msg_id, sender_id, conversation_seq,
                          COALESCE(
                              NULLIF(TRIM(text), ''),
                              NULLIF(TRIM(CASE WHEN json_valid(COALESCE(attributes, '')) THEN json_extract(attributes, '$.contentText') ELSE NULL END), '')
                          ) AS text,
                          CASE
                              WHEN conversation_seq > 0 THEN COALESCE(NULLIF(created_at, 0), NULLIF(client_created_at, 0), NULLIF(sort_ts, 0), 0)
                              ELSE max(max(COALESCE(sort_ts, 0), COALESCE(created_at, 0)), COALESCE(client_created_at, 0))
                          END AS effective_at
                   FROM messages
               ) lm ON lm.rowid = COALESCE(
                   (
                       SELECT pending.rowid
                       FROM messages pending
                       WHERE pending.conversation_id = c.conversation_id
                         AND pending.conversation_seq = 0
                         AND {pending_preview} IS NOT NULL
                         AND {pending_time} > COALESCE((
                             SELECT MAX({stored_time})
                             FROM messages stored
                             WHERE stored.conversation_id = c.conversation_id
                               AND stored.conversation_seq > 0
                               AND {stored_preview} IS NOT NULL
                         ), 0)
                       ORDER BY {pending_time} DESC LIMIT 1
                   ),
                   (
                       SELECT stored.rowid
                       FROM messages stored
                       WHERE stored.conversation_id = c.conversation_id
                         AND stored.conversation_seq > MAX(COALESCE(c.visible_after_seq, 0), 0)
                         AND {stored_preview} IS NOT NULL
                       ORDER BY stored.conversation_seq DESC, {stored_time} DESC LIMIT 1
                   ),
                   (
                       SELECT pending.rowid
                       FROM messages pending
                       WHERE pending.conversation_id = c.conversation_id
                         AND pending.conversation_seq = 0
                         AND {pending_preview} IS NOT NULL
                       ORDER BY {pending_time} DESC LIMIT 1
                   )
               )
               {where_clause}"#,
            pending_preview = preview_sql("pending"),
            pending_time = "max(max(COALESCE(pending.sort_ts, 0), COALESCE(pending.created_at, 0)), COALESCE(pending.client_created_at, 0))",
            stored_preview = preview_sql("stored"),
            stored_time = "COALESCE(NULLIF(stored.created_at, 0), NULLIF(stored.client_created_at, 0), NULLIF(stored.sort_ts, 0), 0)",
        )
    }

    async fn select_by_ids(
        &self,
        conversation_ids: &[String],
        include_latest_message: bool,
    ) -> Result<Vec<Conversation>> {
        let ids: Vec<_> = conversation_ids
            .iter()
            .map(String::as_str)
            .filter(|id| !id.trim().is_empty())
            .collect();
        let mut out = Vec::with_capacity(ids.len());
        for ids in ids.chunks(super::SQLITE_IN_CHUNK) {
            let placeholders = super::in_placeholders(ids.len());
            let where_clause = format!("WHERE c.conversation_id IN ({placeholders})");
            let sql = if include_latest_message {
                Self::select_with_latest_visible_message(&where_clause)
            } else {
                format!("SELECT c.* FROM conversations c {where_clause}")
            };
            let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
            for id in ids {
                query = query.bind(*id);
            }
            for row in query.fetch_all(&self.pool).await.map_err(sqlx_err)? {
                out.push(self.row_to_conversation(&row)?);
            }
        }
        Ok(out)
    }

    fn row_to_conversation(&self, row: &sqlx::sqlite::SqliteRow) -> Result<Conversation> {
        let conversation_id: String = row.try_get("conversation_id").map_err(sqlx_err)?;
        let conversation_type: i32 = row.try_get("conversation_type").map_err(sqlx_err)?;
        let business_type: String = row.try_get("business_type").map_err(sqlx_err)?;
        let channel_id: String = row.try_get("channel_id").map_err(sqlx_err)?;
        let members_count: i64 = row.try_get("members_count").map_err(sqlx_err)?;
        let display_name: String = row.try_get("display_name").map_err(sqlx_err)?;
        let avatar_url: String = row.try_get("avatar_url").map_err(sqlx_err)?;
        let remark: Option<String> = row.try_get("remark").map_err(sqlx_err)?;
        let description: Option<String> = row.try_get("description").map_err(sqlx_err)?;
        let last_message_id: Option<String> = row.try_get("last_message_id").map_err(sqlx_err)?;
        let last_sender_id: Option<String> = row.try_get("last_sender_id").map_err(sqlx_err)?;
        let last_message_at: Option<i64> = row.try_get("last_message_at").map_err(sqlx_err)?;
        let last_message_preview: Option<String> =
            row.try_get("last_message_preview").map_err(sqlx_err)?;
        let last_sender_nickname: String = row.try_get("last_sender_nickname").map_err(sqlx_err)?;
        let last_sender_avatar_url: String =
            row.try_get("last_sender_avatar_url").map_err(sqlx_err)?;
        let unread_count: i32 = row.try_get("unread_count").map_err(sqlx_err)?;
        let last_read_seq: i64 = row.try_get("last_read_seq").map_err(sqlx_err)?;
        let max_seq: i64 = row.try_get("max_seq").map_err(sqlx_err)?;
        let visible_after_seq: i64 = row.try_get("visible_after_seq").map_err(sqlx_err)?;
        let is_pinned: i32 = row.try_get("is_pinned").map_err(sqlx_err)?;
        let is_muted: i32 = row.try_get("is_muted").map_err(sqlx_err)?;
        let is_mention_only: Option<i32> = row.try_get("is_mention_only").map_err(sqlx_err)?;
        let is_archived: i32 = row.try_get("is_archived").map_err(sqlx_err)?;
        let version: i64 = row.try_get("version").map_err(sqlx_err)?;
        let updated_at: i64 = row.try_get("updated_at").map_err(sqlx_err)?;
        let created_at: i64 = row.try_get("created_at").map_err(sqlx_err)?;
        let updated_at_ts: Option<i64> = row.try_get("updated_at_ts").map_err(sqlx_err)?;
        let ext_json: Option<String> = row.try_get("ext").map_err(sqlx_err)?;
        let draft: Option<String> = row.try_get("draft").map_err(sqlx_err)?;
        let mention_count: i32 = row.try_get("mention_count").map_err(sqlx_err)?;
        let mention_me: i32 = row.try_get("mention_me").map_err(sqlx_err)?;
        let badge: Option<String> = row.try_get("badge").map_err(sqlx_err)?;
        let role: Option<String> = row.try_get("role").map_err(sqlx_err)?;
        let ext = parse_ext(ext_json.as_deref());
        let peer_read_seq = ext
            .get("peer_read_seq")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or_default();

        let last_message = last_message_id.as_ref().map(|id| MessagePreviewElem {
            message_id: id.clone(),
            sender_id: last_sender_id.clone().unwrap_or_default(),
            r#type: Default::default(),
            text: last_message_preview.clone().unwrap_or_default(),
            time: last_message_at.map(|ts| ts.max(0) as u64).unwrap_or(0),
        });

        Ok(Conversation {
            conversation_id,
            conversation_type: i32_to_conversation_type(conversation_type),
            business_type,
            channel_id,
            members_count: members_count.max(0) as u32,
            display_name,
            avatar_url,
            account: flare_im_core_engine::model::conversation::ConversationAccountState {
                remark,
                role,
            },
            description,
            last_message_id,
            last_sender_id,
            last_message_at: last_message_at.map(|t| t as u64),
            last_message_preview,
            last_message,
            last_sender_nickname,
            last_sender_avatar_url,
            unread_count: unread_count.max(0) as u32,
            last_read_seq: last_read_seq.max(0) as u64,
            peer_read_seq,
            max_seq: max_seq.max(0) as u64,
            visible_after_seq: visible_after_seq.max(0) as u64,
            is_pinned: is_pinned != 0,
            is_muted: is_muted != 0,
            is_mention_only: is_mention_only.map(|value| value != 0),
            is_archived: is_archived != 0,
            version: version.max(0) as u64,
            updated_at: updated_at.max(0) as u64,
            created_at: created_at.max(0) as u64,
            updated_at_ts: updated_at_ts.map(|t| t as u64),
            ext,
            participant_version: row
                .try_get::<i64, _>("participant_version")
                .map_err(sqlx_err)? as u64,
            member_preview: row
                .try_get::<Option<String>, _>("member_preview")
                .ok()
                .flatten()
                .and_then(|raw| serde_json::from_str(&raw).ok())
                .unwrap_or_default(),
            draft,
            mention_count: mention_count.max(0) as u32,
            mention_me: mention_me != 0,
            badge,
            participants: Vec::new(),
            local_state: ConversationLocalState::default(),
        })
    }
}

fn preview_from_encoded_content(bytes: &[u8]) -> Option<String> {
    decode_content_bytes(bytes)
        .ok()
        .and_then(|decoded| decoded_content_to_elem(&decoded).ok().flatten())
        .and_then(|elem| {
            let payload = elem_preview_storage_payload(&elem);
            if payload.is_empty_for_last_preview() {
                return None;
            }
            serde_json::to_string(&payload).ok()
        })
}

#[async_trait]
impl ConversationReader for SqliteConversationRepo {
    async fn get(&self, conversation_id: &str) -> Result<Option<Conversation>> {
        if conversation_id.trim().is_empty() {
            return Ok(None);
        }
        let sql = Self::select_with_latest_visible_message("WHERE c.conversation_id = ?");
        let row = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(conversation_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        row.map(|r| self.row_to_conversation(&r)).transpose()
    }

    /// 存在性探测：启动分类无需整张 JOIN 列表。
    async fn has_any(&self) -> Result<bool> {
        let row: (i64,) = sqlx::query_as(
            "SELECT EXISTS(SELECT 1 FROM conversations WHERE TRIM(COALESCE(conversation_id, '')) != '' LIMIT 1)",
        )
        .fetch_one(&self.pool)
        .await
        .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        Ok(row.0 != 0)
    }

    /// I7：单条 IN 查询批量点查（分块守 SQLite 绑定变量上限）。
    async fn get_many(&self, conversation_ids: &[String]) -> Result<Vec<Conversation>> {
        self.select_by_ids(conversation_ids, true).await
    }

    async fn get_stored_many(&self, conversation_ids: &[String]) -> Result<Vec<Conversation>> {
        self.select_by_ids(conversation_ids, false).await
    }

    /// 列表：与 idx_conversations_sort 一致 — is_archived → is_pinned DESC → last_message_at DESC
    async fn list(&self) -> Result<Vec<Conversation>> {
        let sql = Self::select_with_latest_visible_message(
            "WHERE TRIM(COALESCE(c.conversation_id, '')) != ''
             ORDER BY c.is_archived ASC, c.is_pinned DESC, COALESCE(last_message_at, 0) DESC",
        );
        let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
            .fetch_all(&self.pool)
            .await
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(self.row_to_conversation(&row)?);
        }
        Ok(out)
    }

    async fn list_by_query(&self, query: &ConversationListQuery) -> Result<Vec<Conversation>> {
        let base = Self::select_with_latest_visible_message(
            "WHERE TRIM(COALESCE(c.conversation_id, '')) != ''",
        );
        let mut qb = QueryBuilder::<Sqlite>::new(base);

        if !query.include_archived {
            qb.push(" AND COALESCE(c.is_archived, 0) = 0");
        }
        if query.unread_only {
            qb.push(" AND COALESCE(c.unread_count, 0) > 0");
        }
        if query.mention_me_only {
            qb.push(" AND (COALESCE(c.mention_me, 0) != 0 OR COALESCE(c.mention_count, 0) > 0)");
        }
        if query.pinned_only {
            qb.push(" AND COALESCE(c.is_pinned, 0) != 0");
        }
        if let Some(muted) = query.muted_only {
            qb.push(" AND COALESCE(c.is_muted, 0) = ");
            qb.push_bind(if muted { 1i32 } else { 0i32 });
        }
        if query.has_draft_only {
            qb.push(" AND TRIM(COALESCE(c.draft, '')) != ''");
        }
        if !query.conversation_types.is_empty() {
            qb.push(" AND c.conversation_type IN (");
            let mut separated = qb.separated(", ");
            for conversation_type in &query.conversation_types {
                separated.push_bind(conversation_type_to_i32(conversation_type));
            }
            separated.push_unseparated(")");
        }
        if query.has_marked_messages {
            qb.push(
                r#" AND EXISTS (
                    SELECT 1
                    FROM messages mm
                    WHERE mm.conversation_id = c.conversation_id
                      AND (mm.conversation_seq = 0 OR mm.conversation_seq > COALESCE(c.visible_after_seq, 0))
                      AND COALESCE(mm.is_recalled, 0) = 0
                      AND COALESCE(mm.attributes, '') LIKE '%markType%'
                    LIMIT 1
                )"#,
            );
        }
        if let Some(keyword) = query.normalized_keyword() {
            let like = escaped_like_contains(&keyword);
            qb.push(" AND (LOWER(COALESCE(c.conversation_id, '')) LIKE ");
            qb.push_bind(like.clone());
            qb.push(" ESCAPE '\\' OR LOWER(COALESCE(c.channel_id, '')) LIKE ");
            qb.push_bind(like.clone());
            qb.push(" ESCAPE '\\' OR LOWER(COALESCE(c.display_name, '')) LIKE ");
            qb.push_bind(like.clone());
            qb.push(" ESCAPE '\\' OR LOWER(COALESCE(c.remark, '')) LIKE ");
            qb.push_bind(like.clone());
            qb.push(" ESCAPE '\\' OR LOWER(COALESCE(c.description, '')) LIKE ");
            qb.push_bind(like.clone());
            qb.push(" ESCAPE '\\' OR LOWER(COALESCE(c.last_message_preview, '')) LIKE ");
            qb.push_bind(like);
            qb.push(" ESCAPE '\\')");
        }

        qb.push(" ORDER BY c.is_archived ASC, c.is_pinned DESC, COALESCE(last_message_at, 0) DESC");

        let rows = qb
            .build()
            .fetch_all(&self.pool)
            .await
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(self.row_to_conversation(&row)?);
        }
        Ok(out)
    }

    async fn member_nicknames(&self, pairs: &[MemberKey]) -> Result<HashMap<MemberKey, String>> {
        let mut out = HashMap::new();
        // 两个变量一对，按 SQLite 变量上限分块。
        for chunk in pairs.chunks(super::SQLITE_IN_CHUNK / 2) {
            if chunk.is_empty() {
                continue;
            }
            let mut builder = QueryBuilder::<Sqlite>::new(
                "SELECT conversation_id, user_id, nickname FROM conversation_member_nicknames WHERE ",
            );
            for (index, (conversation_id, user_id)) in chunk.iter().enumerate() {
                if index > 0 {
                    builder.push(" OR ");
                }
                builder.push("(conversation_id = ");
                builder.push_bind(conversation_id);
                builder.push(" AND user_id = ");
                builder.push_bind(user_id);
                builder.push(")");
            }
            let rows = builder
                .build()
                .fetch_all(&self.pool)
                .await
                .map_err(sqlx_err)?;
            for row in rows {
                let conversation_id: String = row.try_get("conversation_id").map_err(sqlx_err)?;
                let user_id: String = row.try_get("user_id").map_err(sqlx_err)?;
                let nickname: String = row.try_get("nickname").map_err(sqlx_err)?;
                out.insert((conversation_id, user_id), nickname);
            }
        }
        Ok(out)
    }
}

impl SqliteConversationRepo {
    async fn save_batch_with_mode(
        &self,
        conversations: &[Conversation],
        authoritative_user_settings: bool,
    ) -> Result<()> {
        for conversation in conversations {
            if conversation.conversation_id.trim().is_empty() {
                return Err(CoreSdkError::localized(
                    ErrorCode::InvalidParameter,
                    "conversationId 不能为空",
                ));
            }
        }

        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        for c in conversations {
            let existing = sqlx::query(
                r#"SELECT *
                   FROM conversations
                   WHERE conversation_id = ?"#,
            )
            .bind(&c.conversation_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;

            let local = existing
                .as_ref()
                .map(|row| self.row_to_conversation(row))
                .transpose()?;
            let mut merged = if authoritative_user_settings {
                flare_im_core_engine::storage::merge_authoritative_user_settings(local.as_ref(), c)
            } else {
                flare_im_core_engine::storage::merge_incoming_conversation_summary(
                    local.as_ref(),
                    c,
                )
            };

            if retention_hides_preview_tx(
                &mut tx,
                &merged.conversation_id,
                merged.last_message_id.as_deref(),
            )
            .await?
            {
                merged.last_message_preview = None;
            }
            let ext_json = serde_json::to_string(&merged.ext).unwrap_or_default();
            let member_preview_json = serde_json::to_string(&merged.member_preview)
                .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
            sqlx::query(
                r#"INSERT OR REPLACE INTO conversations (
                   conversation_id, conversation_type, business_type, channel_id, members_count,
                   display_name, avatar_url, remark, description, last_message_id, last_sender_id,
                   last_message_at, last_message_preview, last_sender_nickname, last_sender_avatar_url,
                   unread_count, last_read_seq, max_seq, visible_after_seq, is_pinned, is_muted, is_mention_only, is_archived,
                   version, updated_at, created_at, updated_at_ts, ext, draft,
                   mention_count, mention_me, badge, role, member_preview, participant_version)
                VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
            )
            .bind(&merged.conversation_id)
            .bind(conversation_type_to_i32(&merged.conversation_type))
            .bind(&merged.business_type)
            .bind(&merged.channel_id)
            .bind(merged.members_count as i64)
            .bind(&merged.display_name)
            .bind(&merged.avatar_url)
            .bind(&merged.account.remark)
            .bind(&merged.description)
            .bind(&merged.last_message_id)
            .bind(&merged.last_sender_id)
            .bind(merged.last_message_at.map(|t| t as i64))
            .bind(&merged.last_message_preview)
            .bind(&merged.last_sender_nickname)
            .bind(&merged.last_sender_avatar_url)
            .bind(merged.unread_count as i32)
            .bind(merged.last_read_seq as i64)
            .bind(merged.max_seq as i64)
            .bind(merged.visible_after_seq as i64)
            .bind(if merged.is_pinned { 1i32 } else { 0 })
            .bind(if merged.is_muted { 1i32 } else { 0 })
            .bind(merged.is_mention_only.map(i32::from))
            .bind(if merged.is_archived { 1i32 } else { 0 })
            .bind(merged.version as i64)
            .bind(merged.updated_at as i64)
            .bind(merged.created_at as i64)
            .bind(merged.updated_at_ts.map(|t| t as i64))
            .bind(&ext_json)
            .bind(&merged.draft)
            .bind(merged.mention_count as i32)
            .bind(if merged.mention_me { 1i32 } else { 0 })
            .bind(&merged.badge)
            .bind(&merged.account.role)
            .bind(&member_preview_json)
            .bind(merged.participant_version as i64)
            .execute(&mut *tx)
            .await
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        }
        tx.commit()
            .await
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        Ok(())
    }
}

#[async_trait]
impl ConversationWriter for SqliteConversationRepo {
    async fn commit_message_projection(
        &self,
        expected: &Conversation,
        projected: &Conversation,
    ) -> Result<bool> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(sqlx_err)?;
        let sql = Self::select_with_latest_visible_message("WHERE c.conversation_id = ?");
        let row = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(&expected.conversation_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(sqlx_err)?;
        let Some(row) = row else { return Ok(false) };
        let current = self.row_to_conversation(&row)?;
        if !flare_im_core_engine::storage::message_projection_matches(&current, expected) {
            return Ok(false);
        }
        let ext = serde_json::to_string(&projected.ext)
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        let preview = if retention_hides_preview_tx(
            &mut tx,
            &projected.conversation_id,
            projected.last_message_id.as_deref(),
        )
        .await?
        {
            None
        } else {
            projected.last_message_preview.as_deref()
        };
        sqlx::query(
            "UPDATE conversations SET unread_count=?, last_read_seq=?, max_seq=?,
                mention_count=?, mention_me=?, last_message_id=?, last_sender_id=?, last_message_at=?,
                last_message_preview=?, ext=?, updated_at_ts=? WHERE conversation_id=?",
        )
        .bind(projected.unread_count as i64)
        .bind(projected.last_read_seq as i64)
        .bind(projected.max_seq as i64)
        .bind(projected.mention_count as i64)
        .bind(projected.mention_me)
        .bind(&projected.last_message_id)
        .bind(&projected.last_sender_id)
        .bind(projected.last_message_at.map(|v| v as i64))
        .bind(preview)
        .bind(ext)
        .bind(current.updated_at_ts.max(projected.last_message_at).map(|v| v as i64))
        .bind(&projected.conversation_id)
        .execute(&mut *tx)
        .await
        .map_err(sqlx_err)?;
        tx.commit().await.map_err(sqlx_err)?;
        Ok(true)
    }

    async fn save_batch(&self, conversations: &[Conversation]) -> Result<()> {
        self.save_batch_with_mode(conversations, false).await
    }

    async fn save_one(&self, conversation: &Conversation) -> Result<()> {
        ConversationWriter::save_batch(self, std::slice::from_ref(conversation)).await
    }

    async fn save_authoritative_user_settings(&self, conversation: &Conversation) -> Result<()> {
        self.save_batch_with_mode(std::slice::from_ref(conversation), true)
            .await
    }

    async fn update_unread(
        &self,
        conversation_id: &str,
        unread_count: u32,
        last_read_seq: u64,
    ) -> Result<()> {
        sqlx::query(
            r#"UPDATE conversations
               SET
                 last_read_seq = MAX(0, ?),
                 max_seq = MAX(COALESCE(max_seq, 0), ?),
                 unread_count = MAX(0, ?),
                 mention_count = CASE WHEN ? <= 0 THEN 0 ELSE mention_count END,
                 mention_me = CASE WHEN ? <= 0 THEN 0 ELSE mention_me END
               WHERE conversation_id = ?"#,
        )
        .bind(last_read_seq as i64)
        .bind(last_read_seq as i64)
        .bind(unread_count as i64)
        .bind(unread_count as i64)
        .bind(unread_count as i64)
        .bind(conversation_id)
        .execute(&self.pool)
        .await
        .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        Ok(())
    }

    async fn set_pinned(&self, conversation_id: &str, pinned: bool) -> Result<()> {
        sqlx::query(r#"UPDATE conversations SET is_pinned = ? WHERE conversation_id = ?"#)
            .bind(if pinned { 1i32 } else { 0 })
            .bind(conversation_id)
            .execute(&self.pool)
            .await
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        Ok(())
    }

    async fn set_muted(&self, conversation_id: &str, muted: bool) -> Result<()> {
        sqlx::query(r#"UPDATE conversations SET is_muted = ? WHERE conversation_id = ?"#)
            .bind(if muted { 1i32 } else { 0 })
            .bind(conversation_id)
            .execute(&self.pool)
            .await
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        Ok(())
    }

    async fn set_notify_all(&self, conversation_id: &str, enabled: bool) -> Result<()> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        let ext_row: Option<(Option<String>,)> =
            sqlx::query_as("SELECT ext FROM conversations WHERE conversation_id = ?")
                .bind(conversation_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        let Some((raw_ext,)) = ext_row else {
            return Ok(());
        };
        let mut ext = parse_ext(raw_ext.as_deref());
        flare_im_core_engine::model::set_notify_all_in(&mut ext, enabled);
        let ext_json = serde_json::to_string(&ext)
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        sqlx::query("UPDATE conversations SET ext = ? WHERE conversation_id = ?")
            .bind(ext_json)
            .bind(conversation_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        Ok(())
    }

    async fn set_archived(&self, conversation_id: &str, archived: bool) -> Result<()> {
        sqlx::query(r#"UPDATE conversations SET is_archived = ? WHERE conversation_id = ?"#)
            .bind(if archived { 1i32 } else { 0 })
            .bind(conversation_id)
            .execute(&self.pool)
            .await
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        Ok(())
    }

    async fn mark_unread(&self, conversation_id: &str) -> Result<u32> {
        sqlx::query(
            r#"UPDATE conversations
               SET last_read_seq = CASE WHEN max_seq > 0 THEN max_seq - 1 ELSE 0 END,
                   unread_count = CASE WHEN max_seq > 0 THEN 1 ELSE 1 END
               WHERE conversation_id = ?"#,
        )
        .bind(conversation_id)
        .execute(&self.pool)
        .await
        .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        let row =
            sqlx::query(r#"SELECT unread_count FROM conversations WHERE conversation_id = ?"#)
                .bind(conversation_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        Ok(row
            .and_then(|r| r.try_get::<i64, _>("unread_count").ok())
            .unwrap_or(1)
            .max(0) as u32)
    }

    async fn update_draft(&self, conversation_id: &str, draft: Option<&str>) -> Result<()> {
        sqlx::query(r#"UPDATE conversations SET draft = ? WHERE conversation_id = ?"#)
            .bind(draft)
            .bind(conversation_id)
            .execute(&self.pool)
            .await
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        Ok(())
    }

    async fn update_last_message(
        &self,
        conversation_id: &str,
        last_message_id: &str,
        last_sender_id: &str,
        last_message_at: u64,
        last_message_preview: Option<&str>,
        max_seq: u64,
    ) -> Result<()> {
        let mut tx = self.pool.begin().await.map_err(sqlx_err)?;
        let preview =
            if retention_hides_preview_tx(&mut tx, conversation_id, Some(last_message_id)).await? {
                None
            } else {
                Some(last_message_preview.unwrap_or(""))
            };
        sqlx::query(
            r#"UPDATE conversations SET
               last_message_id = ?, last_sender_id = ?, last_message_at = ?, last_message_preview = ?,
               max_seq = MAX(COALESCE(max_seq, 0), ?)
               WHERE conversation_id = ?
                 AND (
                   COALESCE(max_seq, 0) <= ?
                   OR COALESCE(last_message_at, 0) <= ?
                 )"#,
        )
        .bind(last_message_id)
        .bind(last_sender_id)
        .bind(last_message_at as i64)
        .bind(preview)
        .bind(max_seq as i64)
        .bind(conversation_id)
        .bind(max_seq as i64)
        .bind(last_message_at as i64)
        .execute(&mut *tx)
        .await
        .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        tx.commit().await.map_err(sqlx_err)?;
        Ok(())
    }

    async fn recompute_unread_for_user(
        &self,
        conversation_id: &str,
        current_user_id: &str,
    ) -> Result<()> {
        sqlx::query(
            r#"UPDATE conversations
               SET unread_count = (
                   SELECT COUNT(1)
                   FROM messages m
                   WHERE m.conversation_id = conversations.conversation_id
                     AND COALESCE(m.conversation_seq, 0) > COALESCE(conversations.last_read_seq, 0)
                     AND COALESCE(m.sender_id, '') <> ?
                     AND COALESCE(m.is_recalled, 0) = 0
               )
               WHERE conversation_id = ?"#,
        )
        .bind(current_user_id)
        .bind(conversation_id)
        .execute(&self.pool)
        .await
        .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        Ok(())
    }

    async fn clear_local_chat_history(
        &self,
        conversation_id: &str,
        cleared_through_seq: u64,
    ) -> Result<()> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;

        if cleared_through_seq > 0 {
            let ext_row: Option<(Option<String>,)> =
                sqlx::query_as("SELECT ext FROM conversations WHERE conversation_id = ?")
                    .bind(conversation_id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(|e| {
                        CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string())
                    })?;
            let mut ext = parse_ext(ext_row.and_then(|(e,)| e).as_deref());
            set_local_cleared_through_seq(&mut ext, cleared_through_seq);
            let ext_json = serde_json::to_string(&ext)
                .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
            sqlx::query("UPDATE conversations SET ext = ? WHERE conversation_id = ?")
                .bind(ext_json)
                .bind(conversation_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        }

        sqlx::query("DELETE FROM message_reactions WHERE conversation_id = ?")
            .bind(conversation_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        sqlx::query("DELETE FROM messages WHERE conversation_id = ?")
            .bind(conversation_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        sqlx::query("DELETE FROM pending_sends WHERE conversation_id = ?")
            .bind(conversation_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        sqlx::query(
            r#"UPDATE conversations SET
               last_message_id = NULL,
               last_sender_id = NULL,
               last_message_at = NULL,
               last_message_preview = NULL,
               unread_count = 0,
               last_read_seq = MAX(COALESCE(last_read_seq, 0), ?),
               max_seq = MAX(COALESCE(max_seq, 0), ?),
               visible_after_seq = MAX(COALESCE(visible_after_seq, 0), ?)
               WHERE conversation_id = ?"#,
        )
        .bind(cleared_through_seq as i64)
        .bind(cleared_through_seq as i64)
        .bind(cleared_through_seq as i64)
        .bind(conversation_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;

        tx.commit()
            .await
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        Ok(())
    }

    async fn delete(&self, conversation_id: &str) -> Result<()> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;

        sqlx::query("DELETE FROM message_reactions WHERE conversation_id = ?")
            .bind(conversation_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        sqlx::query("DELETE FROM messages WHERE conversation_id = ?")
            .bind(conversation_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        sqlx::query("DELETE FROM pending_sends WHERE conversation_id = ?")
            .bind(conversation_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        sqlx::query("DELETE FROM conversation_participants WHERE conversation_id = ?")
            .bind(conversation_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        sqlx::query("DELETE FROM conversation_member_nicknames WHERE conversation_id = ?")
            .bind(conversation_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        sqlx::query("DELETE FROM sync_conversation_cursors WHERE conversation_id = ?")
            .bind(conversation_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        // 消息删掉了，证明这段历史完整的区间也要删掉。
        sqlx::query("DELETE FROM timeline_coverage WHERE conversation_id = ?")
            .bind(conversation_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        sqlx::query("DELETE FROM conversations WHERE conversation_id = ?")
            .bind(conversation_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;

        tx.commit()
            .await
            .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        Ok(())
    }

    async fn merge_conversation_identity(
        &self,
        from_conversation_id: &str,
        to_conversation_id: &str,
    ) -> Result<()> {
        let from = from_conversation_id.trim();
        let to = to_conversation_id.trim();
        if from.is_empty() || to.is_empty() || from == to {
            return Ok(());
        }

        let Some(mut source) = self.get(from).await? else {
            return Ok(());
        };
        // 旧行的名字可能是它自己的 id；换到新 id 下就再也认不出来，所以先按旧 id 清掉。
        source.display_name = business_name(&source.display_name, &[&source.channel_id, from]);
        source.conversation_id = to.to_string();
        let merged = match self.get(to).await? {
            Some(target) => merge_identity_conversation(target, source),
            None => source,
        };
        self.save_one(&merged).await?;

        let mut tx = self.pool.begin().await.map_err(sqlx_err)?;
        sqlx::query("DELETE FROM conversation_participants WHERE conversation_id = ?")
            .bind(from)
            .execute(&mut *tx)
            .await
            .map_err(sqlx_err)?;
        sqlx::query("DELETE FROM sync_conversation_cursors WHERE conversation_id = ?")
            .bind(from)
            .execute(&mut *tx)
            .await
            .map_err(sqlx_err)?;
        sqlx::query("DELETE FROM pending_sends WHERE conversation_id = ?")
            .bind(from)
            .execute(&mut *tx)
            .await
            .map_err(sqlx_err)?;
        sqlx::query("DELETE FROM conversations WHERE conversation_id = ?")
            .bind(from)
            .execute(&mut *tx)
            .await
            .map_err(sqlx_err)?;
        tx.commit().await.map_err(sqlx_err)?;
        Ok(())
    }

    async fn get_local_max_seq(&self, conversation_id: &str) -> Result<u64> {
        let row = sqlx::query(
            r#"SELECT COALESCE(MAX(conversation_seq), 0) AS max_seq
               FROM messages
               WHERE conversation_id = ?"#,
        )
        .bind(conversation_id)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
        let max_seq = row.try_get::<i64, _>("max_seq").unwrap_or(0).max(0) as u64;
        Ok(max_seq)
    }

    /// I7：GROUP BY 一次查询批量取本地最大 seq（分块守 SQLite 绑定变量上限）。
    async fn get_local_max_seqs(
        &self,
        conversation_ids: &[String],
    ) -> Result<std::collections::HashMap<String, u64>> {
        let mut out = std::collections::HashMap::with_capacity(conversation_ids.len());
        for chunk in conversation_ids.chunks(super::SQLITE_IN_CHUNK) {
            if chunk.is_empty() {
                continue;
            }
            let placeholders = super::in_placeholders(chunk.len());
            let sql = format!(
                "SELECT conversation_id, COALESCE(MAX(conversation_seq), 0) AS max_seq
                 FROM messages
                 WHERE conversation_id IN ({placeholders})
                 GROUP BY conversation_id"
            );
            let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
            for conversation_id in chunk {
                query = query.bind(conversation_id);
            }
            let rows = query
                .fetch_all(&self.pool)
                .await
                .map_err(|e| CoreSdkError::localized(ErrorCode::DatabaseError, e.to_string()))?;
            for row in rows {
                let conversation_id: String = row.try_get("conversation_id").unwrap_or_default();
                let max_seq = row.try_get::<i64, _>("max_seq").unwrap_or(0).max(0) as u64;
                out.insert(conversation_id, max_seq);
            }
        }
        // 无消息的会话补 0，保证返回表覆盖全部入参。
        for conversation_id in conversation_ids {
            out.entry(conversation_id.clone()).or_insert(0);
        }
        Ok(out)
    }

    async fn save_member_nicknames(
        &self,
        snapshots: &[ParticipantDisplaySnapshot],
    ) -> Result<Vec<String>> {
        let mut tx = self.pool.begin().await.map_err(sqlx_err)?;
        let now = flare_im_core_engine::storage::now_millis() as i64;
        let mut changed: Vec<String> = Vec::new();
        for snapshot in snapshots
            .iter()
            .filter_map(ParticipantDisplaySnapshot::normalized)
        {
            let previous: Option<String> = sqlx::query_scalar(
                r#"SELECT nickname FROM conversation_member_nicknames
                   WHERE conversation_id = ? AND user_id = ?"#,
            )
            .bind(&snapshot.conversation_id)
            .bind(&snapshot.user_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(sqlx_err)?;
            if snapshot.nickname.is_empty() {
                if previous.is_none() {
                    continue;
                }
                sqlx::query(
                    r#"DELETE FROM conversation_member_nicknames
                       WHERE conversation_id = ? AND user_id = ?"#,
                )
                .bind(&snapshot.conversation_id)
                .bind(&snapshot.user_id)
                .execute(&mut *tx)
                .await
                .map_err(sqlx_err)?;
            } else {
                if previous.as_deref() == Some(snapshot.nickname.as_str()) {
                    continue;
                }
                sqlx::query(
                    r#"INSERT INTO conversation_member_nicknames
                           (conversation_id, user_id, nickname, updated_at)
                       VALUES (?, ?, ?, ?)
                       ON CONFLICT(conversation_id, user_id) DO UPDATE SET
                           nickname = excluded.nickname,
                           updated_at = excluded.updated_at"#,
                )
                .bind(&snapshot.conversation_id)
                .bind(&snapshot.user_id)
                .bind(&snapshot.nickname)
                .bind(now)
                .execute(&mut *tx)
                .await
                .map_err(sqlx_err)?;
            }
            if !changed.contains(&snapshot.conversation_id) {
                changed.push(snapshot.conversation_id);
            }
        }
        tx.commit().await.map_err(sqlx_err)?;
        Ok(changed)
    }

    async fn apply_user_profile_snapshot(
        &self,
        user_id: &str,
        _nickname: &str,
        avatar_url: &str,
    ) -> Result<Vec<String>> {
        let user_id = user_id.trim();
        if user_id.is_empty() {
            return Ok(Vec::new());
        }
        // 成员预览按 JSON 存，`"userId":"<id>"` 用 instr 精确找（不像 LIKE 有通配符）。
        let preview_needle = format!(
            "\"userId\":{}",
            serde_json::to_string(user_id).unwrap_or_default()
        );
        let rows = sqlx::query(
            r#"SELECT conversation_id
               FROM conversations
               WHERE (conversation_type = 1 AND channel_id = ?)
                  OR last_sender_id = ?
                  OR (conversation_type = 2
                      AND TRIM(COALESCE(remark, '')) IN ('', TRIM(channel_id), TRIM(conversation_id))
                      AND TRIM(display_name) IN ('', TRIM(channel_id), TRIM(conversation_id))
                      AND instr(COALESCE(member_preview, ''), ?) > 0)
               ORDER BY conversation_id"#,
        )
        .bind(user_id)
        .bind(user_id)
        .bind(&preview_needle)
        .fetch_all(&self.pool)
        .await
        .map_err(sqlx_err)?;

        let mut affected = Vec::with_capacity(rows.len());
        let now = flare_im_core_engine::storage::now_millis() as i64;
        for row in rows {
            let conversation_id: String = row.try_get("conversation_id").map_err(sqlx_err)?;
            // 名字在读取时投影，这里只同步头像，不回写名字列。
            sqlx::query(
                r#"UPDATE conversations SET
                   avatar_url = CASE
                       WHEN conversation_type = 1 AND channel_id = ? THEN ?
                       ELSE avatar_url
                   END,
                   last_sender_avatar_url = CASE
                       WHEN last_sender_id = ? THEN ?
                       ELSE last_sender_avatar_url
                   END,
                   updated_at = ?
                   WHERE conversation_id = ?"#,
            )
            .bind(user_id)
            .bind(avatar_url)
            .bind(user_id)
            .bind(avatar_url)
            .bind(now)
            .bind(&conversation_id)
            .execute(&self.pool)
            .await
            .map_err(sqlx_err)?;
            affected.push(conversation_id);
        }
        Ok(affected)
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/storage/sqlite/conversation_repo/tests.rs"]
mod tests;

const REPAIR_MISSING_CONVERSATION_PROJECTIONS: &str = r#"WITH RECURSIVE conversation_ids(conversation_id) AS (
                   SELECT MIN(conversation_id) FROM messages
                   UNION ALL
                   SELECT (
                       SELECT MIN(conversation_id) FROM messages
                       WHERE conversation_id > ids.conversation_id
                   )
                   FROM conversation_ids ids
                   WHERE ids.conversation_id IS NOT NULL
               ), latest_messages AS (
                   SELECT
                       m.conversation_id,
                       CASE
                           WHEN COALESCE(m.conversation_type, 0) > 0 THEN m.conversation_type
                           ELSE 1
                       END AS conversation_type,
                       m.channel_id,
                       m.sender_id,
                       m.sender_name,
                       m.sender_display_name,
                       m.server_id,
                       m.client_msg_id,
                       m.conversation_seq,
                       COALESCE(
                           NULLIF(TRIM(m.text), ''),
                           NULLIF(TRIM(CASE WHEN json_valid(COALESCE(m.attributes, '')) THEN json_extract(m.attributes, '$.contentText') ELSE NULL END), ''),
                           ''
                       ) AS preview,
                       CASE
                           WHEN m.conversation_seq > 0 THEN COALESCE(NULLIF(m.created_at, 0), NULLIF(m.client_created_at, 0), NULLIF(m.sort_ts, 0), 0)
                           ELSE max(max(COALESCE(m.sort_ts, 0), COALESCE(m.created_at, 0)), COALESCE(m.client_created_at, 0))
                       END AS effective_at
                   FROM conversation_ids ids
                   JOIN messages m ON m.rowid = (
                         SELECT s.rowid
                         FROM messages s
                         WHERE s.conversation_id = ids.conversation_id
                           AND COALESCE(s.is_recalled, 0) = 0
                         ORDER BY
                             CASE
                                 WHEN s.conversation_seq = 0
                                  AND max(max(COALESCE(s.sort_ts, 0), COALESCE(s.created_at, 0)), COALESCE(s.client_created_at, 0)) >
                                      COALESCE((
                                          SELECT max(COALESCE(NULLIF(x.created_at, 0), NULLIF(x.client_created_at, 0), NULLIF(x.sort_ts, 0), 0))
                                          FROM messages x
                                          WHERE x.conversation_id = s.conversation_id
                                            AND x.conversation_seq > 0
                                            AND COALESCE(x.is_recalled, 0) = 0
                                      ), 0)
                                 THEN 3
                                 WHEN s.conversation_seq > 0
                                 THEN 2
                                 ELSE 0
                             END DESC,
                             CASE WHEN s.conversation_seq > 0 THEN s.conversation_seq ELSE 0 END DESC,
                             CASE
                                 WHEN s.conversation_seq > 0 THEN COALESCE(NULLIF(s.created_at, 0), NULLIF(s.client_created_at, 0), NULLIF(s.sort_ts, 0), 0)
                                 ELSE max(max(COALESCE(s.sort_ts, 0), COALESCE(s.created_at, 0)), COALESCE(s.client_created_at, 0))
                             END DESC,
                             s.rowid DESC
                         LIMIT 1
                   )
                   WHERE TRIM(COALESCE(ids.conversation_id, '')) != ''
                     AND NOT EXISTS (
                         SELECT 1 FROM conversations c
                         WHERE c.conversation_id = ids.conversation_id
                     )
               )
               INSERT OR IGNORE INTO conversations (
                   conversation_id, conversation_type, business_type, channel_id, members_count,
                   display_name, avatar_url, remark, description,
                   last_message_id, last_sender_id, last_message_at, last_message_preview,
                   last_sender_nickname, last_sender_avatar_url,
                   unread_count, last_read_seq, max_seq,
                   is_pinned, is_muted, is_archived,
                   version, updated_at, created_at, updated_at_ts,
                   ext, draft, mention_count, mention_me, badge, role
               )
               SELECT
                   lm.conversation_id,
                   lm.conversation_type,
                   CASE
                       WHEN lm.conversation_type = 1 THEN 'single'
                       WHEN lm.conversation_type = 2 THEN 'group'
                       WHEN lm.conversation_type = 3 THEN 'ai'
                       WHEN lm.conversation_type = 4 THEN 'system'
                       WHEN lm.conversation_type = 5 THEN 'customer'
                       WHEN lm.conversation_type = 6 THEN 'temp'
                       WHEN lm.conversation_type = 7 THEN 'channel'
                       WHEN lm.conversation_type = 8 THEN 'broadcast'
                       ELSE 'chat'
                   END,
                   COALESCE(
                       NULLIF(TRIM(lm.channel_id), ''),
                       CASE
                           WHEN lm.conversation_type = 1 THEN NULLIF(TRIM(lm.sender_id), '')
                           ELSE NULL
                       END,
                       lm.conversation_id
                   ),
                   0,
                   '',
                   '',
                   NULL,
                   NULL,
                   COALESCE(NULLIF(TRIM(lm.server_id), ''), NULLIF(TRIM(lm.client_msg_id), '')),
                   NULLIF(TRIM(lm.sender_id), ''),
                   CASE
                       WHEN COALESCE(lm.effective_at, 0) > 0 THEN lm.effective_at
                       ELSE CAST(strftime('%s', 'now') AS INTEGER) * 1000
                   END,
                   lm.preview,
                   '',
                   '',
                   0,
                   0,
                   COALESCE((
                       SELECT MAX(COALESCE(mm.conversation_seq, 0))
                       FROM messages mm
                       WHERE mm.conversation_id = lm.conversation_id
                         AND COALESCE(mm.is_recalled, 0) = 0
                   ), 0),
                   0,
                   0,
                   0,
                   0,
                   CASE
                       WHEN COALESCE(lm.effective_at, 0) > 0 THEN lm.effective_at
                       ELSE CAST(strftime('%s', 'now') AS INTEGER) * 1000
                   END,
                   CASE
                       WHEN COALESCE(lm.effective_at, 0) > 0 THEN lm.effective_at
                       ELSE CAST(strftime('%s', 'now') AS INTEGER) * 1000
                   END,
                   CASE
                       WHEN COALESCE(lm.effective_at, 0) > 0 THEN lm.effective_at
                       ELSE CAST(strftime('%s', 'now') AS INTEGER) * 1000
                   END,
                   '',
                   NULL,
                   0,
                   0,
                   NULL,
                   NULL
               FROM latest_messages lm"#;
