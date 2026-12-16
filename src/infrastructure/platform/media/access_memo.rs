//! Signed media addresses remembered per request for most of their validity: repeated reads of
//! one file hand out the same URL, so URL-keyed image caches hit, and concurrent reads share one
//! gateway round trip.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};

use crate::domain::MediaAccessUrl;
use crate::error::Result;
use crate::infrastructure::transport::{GetFileUrlHttpRequest, GetFileUrlHttpResponse};

/// Past this many requests, lapsed entries go first, then all of them.
const MAX_REMEMBERED: usize = 512;

#[derive(Clone, PartialEq, Eq, Hash)]
struct AccessKey {
    file_id: String,
    expires_in: i32,
    download: bool,
    conversation_id: String,
    message_seq: i64,
}

/// The address and the device time (ms) until which it is handed out again.
type Slot = Arc<tokio::sync::Mutex<Option<(MediaAccessUrl, i64)>>>;

#[derive(Clone, Default)]
pub(crate) struct AccessMemo {
    slots: Arc<Mutex<HashMap<AccessKey, Slot>>>,
}

impl AccessMemo {
    /// The remembered answer to `request`, else `fetch`'s, remembered for 80% of its remaining
    /// validity (never longer than 80% of the asked `expires_in`). Unsigned answers are not kept.
    ///
    /// shortcut: validity is measured on the device clock; one running more than a fifth of the
    /// validity behind the server can hand out a lapsed URL until its entry ends. Upgrade by
    /// moving `expires_at` onto the device clock with the link's server-clock offset.
    pub(crate) async fn get_or_fetch<Fut>(
        &self,
        request: &GetFileUrlHttpRequest,
        fetch: impl FnOnce() -> Fut,
    ) -> Result<MediaAccessUrl>
    where
        Fut: Future<Output = Result<GetFileUrlHttpResponse>>,
    {
        let slot = self.slot(AccessKey {
            file_id: request.file_id.clone(),
            expires_in: request.expires_in,
            download: request.download,
            conversation_id: request.conversation_id.clone(),
            message_seq: request.message_seq,
        });
        let mut held = slot.lock().await;
        let now = chrono::Utc::now().timestamp_millis();
        if let Some((url, until)) = held.as_ref()
            && *until > now
        {
            return Ok(url.clone());
        }
        let answer = fetch().await?;
        let url = MediaAccessUrl {
            url: answer.url,
            cdn_url: answer.cdn_url,
        };
        *held = answer
            .expires_at
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(&at).ok())
            .map(|at| {
                let remaining =
                    (at.timestamp_millis() - now).min(i64::from(request.expires_in) * 1000);
                (url.clone(), now + remaining * 4 / 5)
            });
        Ok(url)
    }

    fn slot(&self, key: AccessKey) -> Slot {
        let mut slots = self
            .slots
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !slots.contains_key(&key) && slots.len() >= MAX_REMEMBERED {
            let now = chrono::Utc::now().timestamp_millis();
            // A slot that is locked has a fetch in flight; keep it.
            slots.retain(|_, slot| {
                slot.try_lock().map_or(true, |held| {
                    held.as_ref().is_some_and(|(_, until)| *until > now)
                })
            });
            if slots.len() >= MAX_REMEMBERED {
                slots.clear();
            }
        }
        slots.entry(key).or_default().clone()
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/infrastructure/platform/media/access_memo/tests.rs"]
mod tests;
