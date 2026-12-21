//! Window prefetch: media the window's rows show (thumbnails, album pictures, video covers, voice)
//! that is not on this device yet is downloaded into the media cache, newest rows first. Each
//! finished file re-reads its row, so the next window revision carries the row's `localPath`.

use std::sync::Weak;

use super::*;
use crate::application::commands::media::warmup::{MediaWarmupCandidate, MediaWarmupPlan};
use crate::application::queries::timeline::view_refresh::MessageRef;
use crate::domain::media::port::{MediaServiceAdapter, MessageMediaReference};
use crate::domain::{
    MediaProgressiveStage, PrefetchGalleryRequest, row_gallery_originals, row_is_gallery_picture,
    row_media_to_prefetch,
};

/// Files queued at most per batch of rows (a window of albums stays bounded).
const MAX_PREFETCH_PER_BATCH: usize = 64;
/// Validity asked for the download URL; the download starts at once.
const PREFETCH_URL_EXPIRES_IN: i32 = 600;
/// Pictures a gallery prefetches on each side of the one it shows.
const GALLERY_NEIGHBOURS: usize = 2;

/// Downloads by open view: the media service runs at most a few at once and one per file.
pub(super) struct MediaPrefetch {
    media: Arc<dyn MediaServiceAdapter>,
    views: Mutex<HashMap<String, ViewFetches>>,
}

#[derive(Default)]
struct ViewFetches {
    /// Files already asked for in this view. A failure the server or link may get over (offline,
    /// timeout) forgets its file, so the next window update or reconnect asks again.
    asked: HashSet<String>,
    tasks: Vec<BackgroundTask>,
}

impl MediaPrefetch {
    pub(super) fn new(media: Arc<dyn MediaServiceAdapter>) -> Self {
        Self {
            media,
            views: Mutex::new(HashMap::new()),
        }
    }

    fn views(&self) -> std::sync::MutexGuard<'_, HashMap<String, ViewFetches>> {
        self.views
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(super) fn stop_all(&self) {
        for (_, fetches) in self.views().drain() {
            fetches.tasks.iter().for_each(BackgroundTask::abort);
        }
    }
}

/// A row's place for the download: the message reference the gateway authorizes it by, and the
/// id the finished download re-reads the row by.
struct RowRef {
    conversation_id: String,
    message_id: String,
    seq: u64,
}

impl ViewEngine {
    /// Queues the missing media of `rows`, shown in `view_id`. Rows without a server sequence
    /// (still sending) have their files on this device already.
    pub(super) fn prefetch_media(&self, view_id: &str, rows: &[IMMessage]) {
        let Some(prefetch) = &self.inner.prefetch else {
            return;
        };
        let mut places = HashMap::new();
        let mut candidates = Vec::new();
        for row in rows.iter().filter(|row| row.conversation_seq > 0) {
            let Some(content) = row.content.as_ref() else {
                continue;
            };
            for (file_id, size) in row_media_to_prefetch(content) {
                candidates.push(MediaWarmupCandidate::new(
                    row.conversation_id.clone(),
                    file_id,
                    row.conversation_seq,
                    MediaProgressiveStage::Thumbnail,
                    size,
                ));
                places
                    .entry((file_id.to_owned(), row.conversation_seq))
                    .or_insert_with(|| RowRef {
                        conversation_id: row.conversation_id.clone(),
                        message_id: if row.server_id.is_empty() {
                            row.client_msg_id.clone()
                        } else {
                            row.server_id.clone()
                        },
                        seq: row.conversation_seq,
                    });
            }
        }
        if candidates.is_empty() {
            return;
        }
        let plan = MediaWarmupPlan::from_candidates(
            &self.inner.attention.snapshot(),
            candidates,
            MAX_PREFETCH_PER_BATCH,
        );
        let mut views = prefetch.views();
        if !views.contains_key(view_id) && views.len() >= MAX_TIMELINE_VIEWS {
            // Views replaced or evicted without a close leave finished entries behind.
            views.retain(|_, fetches| fetches.tasks.iter().any(|task| !task.is_finished()));
        }
        let fetches = views.entry(view_id.to_owned()).or_default();
        fetches.tasks.retain(|task| !task.is_finished());
        for item in plan.items {
            let Some(place) = places.remove(&(item.file_id.clone(), item.message_seq)) else {
                continue;
            };
            if !fetches.asked.insert(item.file_id.clone()) {
                continue;
            }
            fetches.tasks.push(spawn_background_task(fetch(
                Arc::downgrade(&self.inner),
                self.session_guard.clone(),
                Arc::clone(&prefetch.media),
                view_id.to_owned(),
                item.file_id,
                place,
            )));
        }
    }

    /// A gallery opened on, or paged to, a row of `view_id`: the originals of that row and of up to
    /// [`GALLERY_NEIGHBOURS`] picture rows on each side are queued, nearest first. A file this
    /// view already asked for is not asked again; a finished one revises its row like the window's.
    pub(crate) async fn prefetch_gallery(&self, request: PrefetchGalleryRequest) -> Result<()> {
        self.session_guard
            .run(self.prefetch_gallery_inner(request))
            .await
    }

    async fn prefetch_gallery_inner(&self, request: PrefetchGalleryRequest) -> Result<()> {
        let view_id = required_view_id(&request.view_id)?;
        let message_id = request.message_id.trim();
        let rows = self
            .with_timeline(&view_id, |view| view.window.messages.clone())
            .await
            .ok_or_else(|| {
                CoreSdkError::localized(ErrorCode::InvalidParameter, "sdk.view.not_open")
            })?;
        let at = rows
            .iter()
            .position(|row| {
                !message_id.is_empty()
                    && (row.server_id == message_id || row.client_msg_id == message_id)
            })
            .ok_or_else(|| {
                CoreSdkError::localized(ErrorCode::InvalidParameter, "sdk.view.message_not_in_view")
            })?;
        let picture = |row: &&IMMessage| row.content.as_ref().is_some_and(row_is_gallery_picture);
        let mut before = rows[..at]
            .iter()
            .rev()
            .filter(picture)
            .take(GALLERY_NEIGHBOURS);
        let mut after = rows[at + 1..]
            .iter()
            .filter(picture)
            .take(GALLERY_NEIGHBOURS);
        let mut order = vec![&rows[at]];
        loop {
            let (next, previous) = (after.next(), before.next());
            if next.is_none() && previous.is_none() {
                break;
            }
            order.extend(next.into_iter().chain(previous));
        }
        let Some(prefetch) = &self.inner.prefetch else {
            return Ok(());
        };
        let mut views = prefetch.views();
        let fetches = views.entry(view_id.clone()).or_default();
        fetches.tasks.retain(|task| !task.is_finished());
        for row in order.into_iter().filter(|row| row.conversation_seq > 0) {
            let Some(content) = row.content.as_ref() else {
                continue;
            };
            for (file_id, _) in row_gallery_originals(content) {
                if !fetches.asked.insert(file_id.to_owned()) {
                    continue;
                }
                fetches.tasks.push(spawn_background_task(fetch(
                    Arc::downgrade(&self.inner),
                    self.session_guard.clone(),
                    Arc::clone(&prefetch.media),
                    view_id.clone(),
                    file_id.to_owned(),
                    RowRef {
                        conversation_id: row.conversation_id.clone(),
                        message_id: if row.server_id.is_empty() {
                            row.client_msg_id.clone()
                        } else {
                            row.server_id.clone()
                        },
                        seq: row.conversation_seq,
                    },
                )));
            }
        }
        Ok(())
    }

    /// The view closed: its queued and running downloads stop.
    pub(super) fn stop_prefetch(&self, view_id: &str) {
        if let Some(prefetch) = &self.inner.prefetch
            && let Some(fetches) = prefetch.views().remove(view_id)
        {
            fetches.tasks.iter().for_each(BackgroundTask::abort);
        }
    }

    /// Queues the rows of an update this view publishes: a new window or the rows it changed.
    pub(super) fn prefetch_update(&self, update: &ViewUpdate) {
        match (&update.snapshot, &update.delta) {
            (Some(ViewSnapshot::Timeline(snapshot)), _) => {
                self.prefetch_media(&update.view_id, &snapshot.messages);
            }
            (
                _,
                Some(ViewDelta::Timeline {
                    prepend,
                    append,
                    upsert,
                    ..
                }),
            ) => {
                let rows = prepend
                    .iter()
                    .chain(append)
                    .chain(upsert)
                    .cloned()
                    .collect::<Vec<_>>();
                self.prefetch_media(&update.view_id, &rows);
            }
            _ => {}
        }
    }

    /// Back online: files that failed for want of a link are asked for again.
    pub(super) async fn retry_prefetch(&self) {
        if self.inner.prefetch.is_none() {
            return;
        }
        for (view_id, rows) in self
            .timeline_views(|_, view| Some(view.window.messages.clone()))
            .await
        {
            self.prefetch_media(&view_id, &rows);
        }
    }
}

async fn fetch(
    inner: Weak<ViewEngineInner>,
    session_guard: crate::runtime::session::guard::SessionGuard,
    media: Arc<dyn MediaServiceAdapter>,
    view_id: String,
    file_id: String,
    place: RowRef,
) {
    let result = match i64::try_from(place.seq)
        .ok()
        .and_then(|seq| MessageMediaReference::new(place.conversation_id.clone(), seq).ok())
    {
        Some(reference) => {
            media
                .cache_remote_media(&file_id, PREFETCH_URL_EXPIRES_IN, Some(&reference))
                .await
        }
        None => return,
    };
    let Some(inner) = inner.upgrade() else {
        return;
    };
    let engine = ViewEngine {
        inner,
        session_guard,
    };
    match result {
        Ok(_) => {
            engine
                .refresh_rows(&[MessageRef {
                    conversation_id: Some(place.conversation_id),
                    message_id: place.message_id,
                }])
                .await;
        }
        Err(error) => {
            if (error.is_link_failure() || error.is_retryable())
                && let Some(prefetch) = &engine.inner.prefetch
                && let Some(fetches) = prefetch.views().get_mut(&view_id)
            {
                fetches.asked.remove(&file_id);
            }
            tracing::debug!(
                target = "flare_sdk.view",
                view_id,
                file_id,
                %error,
                "prefetching a row's media failed"
            );
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/runtime/timeline/view/prefetch_cleanup_tests.rs"]
mod cleanup_tests;
