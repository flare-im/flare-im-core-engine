//! Conversation avatars: the avatar address a list view shows and this device has not cached is
//! downloaded into the media cache when the media service accepts it as a stable public address
//! of this deployment. A finished batch re-reads the lists, so the next revision carries the
//! rows' `avatarLocalPath` and a later cold start draws them without going online.

use std::sync::Weak;

use super::*;
use crate::domain::media::port::MediaServiceAdapter;

/// Addresses queued at most per batch of rows; the media service downloads a few at a time.
const MAX_AVATARS_PER_BATCH: usize = 64;

pub(super) struct AvatarPrefetch {
    media: Arc<dyn MediaServiceAdapter>,
    fetches: Mutex<AvatarFetches>,
}

#[derive(Default)]
struct AvatarFetches {
    /// Addresses already asked for. A failure the link may get over (offline, timeout) forgets
    /// its address, so the next list update or reconnect asks again.
    asked: HashSet<String>,
    tasks: Vec<BackgroundTask>,
}

impl AvatarPrefetch {
    pub(super) fn new(media: Arc<dyn MediaServiceAdapter>) -> Self {
        Self {
            media,
            fetches: Mutex::new(AvatarFetches::default()),
        }
    }

    fn fetches(&self) -> std::sync::MutexGuard<'_, AvatarFetches> {
        self.fetches
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(super) fn stop_all(&self) {
        self.fetches().tasks.drain(..).for_each(|task| task.abort());
    }
}

impl ViewEngine {
    /// Queues the uncached avatars of the conversation rows an update publishes.
    pub(super) fn prefetch_update_avatars(&self, update: &ViewUpdate) {
        match (&update.snapshot, &update.delta) {
            (Some(ViewSnapshot::ConversationList(snapshot)), _) => {
                self.prefetch_avatars(&snapshot.conversations);
            }
            (_, Some(ViewDelta::ConversationList { ops, .. })) => {
                let rows = ops
                    .iter()
                    .filter_map(|op| op.item.clone())
                    .collect::<Vec<_>>();
                self.prefetch_avatars(&rows);
            }
            _ => {}
        }
    }

    /// Queues the avatars of `rows` that have no cached copy yet.
    pub(super) fn prefetch_avatars(&self, rows: &[ConversationView]) {
        let urls = rows
            .iter()
            .filter(|row| row.avatar_local_path.is_none())
            .map(|row| row.avatar_url.trim())
            .filter(|url| !url.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        self.prefetch_public_urls(urls);
    }

    /// Queues stable public media URLs for background caching (deduped and bounded per call).
    pub(crate) fn prefetch_public_urls(&self, urls: Vec<String>) {
        let Some(avatars) = &self.inner.avatars else {
            return;
        };
        let mut fetches = avatars.fetches();
        let urls = urls
            .into_iter()
            .map(|url| url.trim().to_owned())
            .filter(|url| !url.is_empty())
            .filter(|url| fetches.asked.insert(url.clone()))
            .take(MAX_AVATARS_PER_BATCH)
            .collect::<Vec<_>>();
        if urls.is_empty() {
            return;
        }
        fetches.tasks.retain(|task| !task.is_finished());
        fetches.tasks.push(spawn_background_task(fetch(
            Arc::downgrade(&self.inner),
            self.session_guard.clone(),
            Arc::clone(&avatars.media),
            urls,
        )));
    }

    /// Allows previously queued URLs to be re-fetched after explicit cache invalidation.
    pub(crate) fn forget_public_urls(&self, urls: &[String]) {
        let Some(avatars) = &self.inner.avatars else {
            return;
        };
        let mut fetches = avatars.fetches();
        for url in urls {
            let trimmed = url.trim();
            if !trimmed.is_empty() {
                fetches.asked.remove(trimmed);
            }
        }
    }

    /// Back online: avatars that failed for want of a link are asked for again.
    pub(super) async fn retry_avatar_prefetch(&self) {
        if self.inner.avatars.is_none() {
            return;
        }
        let rows = {
            let views = self.inner.views.read().await;
            views
                .conversation_lists
                .values()
                .flat_map(|view| view.last_snapshot.conversations.iter().cloned())
                .collect::<Vec<_>>()
        };
        self.prefetch_avatars(&rows);
    }
}

impl crate::domain::PublicMediaPrefetch for ViewEngine {
    fn prefetch_public_media(&self, urls: Vec<String>) {
        self.prefetch_public_urls(urls);
    }

    fn forget_public_media(&self, urls: &[String]) {
        self.forget_public_urls(urls);
    }
}

async fn fetch(
    inner: Weak<ViewEngineInner>,
    session_guard: crate::runtime::session::guard::SessionGuard,
    media: Arc<dyn MediaServiceAdapter>,
    urls: Vec<String>,
) {
    let results =
        futures::future::join_all(urls.iter().map(|url| media.cache_public_url(url))).await;
    let Some(inner) = inner.upgrade() else {
        return;
    };
    let engine = ViewEngine {
        inner,
        session_guard,
    };
    let mut cached = false;
    for (url, result) in urls.iter().zip(results) {
        match result {
            Ok(_) => cached = true,
            Err(error) => {
                if (error.is_link_failure() || error.is_retryable())
                    && let Some(avatars) = &engine.inner.avatars
                {
                    avatars.fetches().asked.remove(url);
                }
                tracing::debug!(
                    target = "flare_sdk.view",
                    url,
                    %error,
                    "prefetching a conversation avatar failed"
                );
            }
        }
    }
    if cached {
        engine.refresh_conversation_lists().await;
    }
}
