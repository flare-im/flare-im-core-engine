//! Search durable messages without hydrating the hot timeline cache.

use super::*;
use flare_im_core_engine::model::MessageSearchQuery;
use flare_im_core_engine::storage::StoredMessage;
use flare_im_core_engine::{CoreSdkError, ErrorCode};

const SEARCH_PAGE_SIZE: u16 = 256;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchPage {
    messages: Vec<StoredMessage>,
    next_cursor: Option<String>,
}

impl PersistingMessageStore {
    pub(super) async fn search_stored_messages(
        &self,
        query: &MessageSearchQuery,
    ) -> Result<Vec<IMMessage>> {
        // Page reads and cache precedence must refer to the same account state.
        let _write = self.reserve_write().await?;
        let mut results = self
            .inner
            .search_visible(query, self.conversations.as_ref())
            .await?;
        if !loads_messages_on_demand(&self.account) {
            return Ok(results);
        }

        if let Some(conversation_id) = query.normalized_conversation_id() {
            let mut before = None;
            loop {
                let rows = self
                    .read_search_page(MessageRead::Timeline {
                        conversation_id: conversation_id.to_owned(),
                        before_seq: before.map(|seq: u64| seq as f64),
                        after_seq: None,
                        limit: Some(u32::from(SEARCH_PAGE_SIZE)),
                        oldest_seq: None,
                    })
                    .await?;
                let next = next_search_page(&rows, before)?;
                self.inner
                    .merge_search_page(query, self.conversations.as_ref(), &mut results, rows)
                    .await?;
                let Some(next) = next else {
                    break;
                };
                before = Some(next);
            }
        } else {
            self.merge_global_search(query, &mut results).await?;
        }
        self.account.ensure_open()?;
        Ok(results)
    }

    async fn read_search_page(&self, query: MessageRead) -> Result<Vec<IMMessage>> {
        let account = self.account.clone();
        let rows =
            await_storage_write(async move { read_messages(&account, query).await }, None).await?;
        self.account.ensure_open()?;
        Ok(rows)
    }

    async fn merge_global_search(
        &self,
        query: &MessageSearchQuery,
        results: &mut Vec<IMMessage>,
    ) -> Result<()> {
        let mut after_key: Option<String> = None;
        loop {
            let account = self.account.clone();
            let read = MessageRead::Search {
                after_key: after_key.clone(),
                limit: SEARCH_PAGE_SIZE,
            };
            let raw = await_storage_write(
                async move { host::read_message_rows(&account, read).await },
                None,
            )
            .await?;
            self.account.ensure_open()?;
            let page: SearchPage =
                flare_im_core_engine::json::from_str(&raw).map_err(decode_error)?;
            if page.messages.len() > usize::from(SEARCH_PAGE_SIZE)
                || page
                    .next_cursor
                    .as_deref()
                    .is_some_and(|next| next.is_empty() || after_key.as_deref() == Some(next))
            {
                return Err(CoreSdkError::localized(
                    ErrorCode::DatabaseError,
                    "invalid storage message search page",
                ));
            }
            let decoded = page
                .messages
                .into_iter()
                .map(TryInto::try_into)
                .collect::<Result<_>>()?;
            self.inner
                .merge_search_page(query, self.conversations.as_ref(), results, decoded)
                .await?;
            let Some(next) = page.next_cursor else {
                return Ok(());
            };
            after_key = Some(next);
        }
    }
}

fn decode_error(error: serde_json::Error) -> CoreSdkError {
    CoreSdkError::system(format!("decode stored message rows failed: {error}"))
}

fn next_search_page(rows: &[IMMessage], before: Option<u64>) -> Result<Option<u64>> {
    let mut oldest = u64::MAX;
    let mut count = 0;
    for seq in rows
        .iter()
        .map(|row| row.conversation_seq)
        .filter(|seq| *seq > 0)
    {
        if before.is_some_and(|before| seq >= before) {
            return Err(CoreSdkError::localized(
                ErrorCode::DatabaseError,
                "storage search page is outside its sequence bound",
            ));
        }
        oldest = oldest.min(seq);
        count += 1;
    }
    // The first read includes pending rows. The host returns complete sequence ties.
    Ok((count >= u32::from(SEARCH_PAGE_SIZE) && oldest > 1).then_some(oldest))
}
