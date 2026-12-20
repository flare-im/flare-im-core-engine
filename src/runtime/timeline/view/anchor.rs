//! Background completion of a locally opened anchor window.

use super::*;

struct AnchorPull {
    view_id: String,
    conversation_id: String,
    page_size: u32,
    anchor: TimelineAnchor,
    seq: u64,
}

impl ViewEngine {
    pub(super) async fn retry_pending_anchors(&self) {
        let pending = self
            .timeline_views(|_, view| view.pending_anchor.as_ref().map(|_| ()))
            .await;
        for (view_id, ()) in pending {
            self.start_anchor_pull(&view_id, true).await;
        }
    }

    pub(super) async fn start_anchor_pull(&self, view_id: &str, reconnected: bool) {
        let Some(sync) = self.inner.session_sync.clone() else {
            return;
        };
        let pull = {
            let mut views = self.inner.views.write().await;
            let Some(view) = views.timelines.get_mut(view_id) else {
                return;
            };
            let Some(pending) = view.pending_anchor.as_mut() else {
                return;
            };
            match pending.state {
                AnchorPullState::Waiting => pending.state = AnchorPullState::Running,
                AnchorPullState::Running | AnchorPullState::RetryAfterCurrent => {
                    if reconnected {
                        pending.state = AnchorPullState::RetryAfterCurrent;
                    }
                    return;
                }
            }
            AnchorPull {
                view_id: view_id.to_owned(),
                conversation_id: view.window.conversation_id.clone(),
                page_size: view.page_size,
                anchor: pending.anchor.clone(),
                seq: pending.seq,
            }
        };
        let inner = Arc::downgrade(&self.inner);
        let session_guard = self.session_guard.clone();
        let lifetime = self.inner.bus.lifetime().clone();
        spawn_background(async move {
            lifetime
                .until_retired(async {
                    let mut retry = reconnected;
                    loop {
                        let Some(inner) = inner.upgrade() else {
                            return;
                        };
                        let api = Self {
                            inner,
                            session_guard: session_guard.clone(),
                        };
                        let result = api.read_anchor_window(sync.as_ref(), &pull, retry).await;
                        if !api
                            .finish_anchor_pull(&pull.view_id, &pull.conversation_id, result)
                            .await
                        {
                            return;
                        }
                        retry = true;
                    }
                })
                .await;
        });
    }

    async fn read_anchor_window(
        &self,
        sync: &dyn SessionSyncRunner,
        pull: &AnchorPull,
        retry: bool,
    ) -> Result<(TimelineWindow, Option<CoreSdkError>)> {
        let AnchorPull {
            conversation_id,
            page_size,
            anchor,
            seq,
            ..
        } = pull;
        if *seq == 0 {
            return self
                .read_uncached_message_id_anchor(sync, conversation_id, *page_size, anchor)
                .await;
        }
        if retry {
            // Reconnect may have already materialized the requested range.
            let (window, missing) = self
                .window_around(conversation_id, *page_size, anchor)
                .await?;
            if missing.is_none() {
                return Ok((window, None));
            }
        }
        self.pull_around_seq(sync, conversation_id, *page_size, anchor, *seq)
            .await
    }

    async fn read_uncached_message_id_anchor(
        &self,
        sync: &dyn SessionSyncRunner,
        conversation_id: &str,
        page_size: u32,
        anchor: &TimelineAnchor,
    ) -> Result<(TimelineWindow, Option<CoreSdkError>)> {
        let mut sync_error = None;
        let (window, missing) = self.window_around(conversation_id, page_size, anchor).await?;
        let resolved_missing = match missing {
            None => return Ok((window, None)),
            Some(resolved) if resolved > 0 => Some(resolved),
            Some(_) => {
                if let Err(error) = sync.request_message_sync(conversation_id).await {
                    sync_error = Some(error);
                }
                let (after_sync, still_missing) =
                    self.window_around(conversation_id, page_size, anchor).await?;
                match still_missing {
                    None => return Ok((after_sync, None)),
                    Some(resolved) if resolved > 0 => Some(resolved),
                    Some(_) => return Ok((after_sync, sync_error)),
                }
            }
        };
        if let Some(resolved_seq) = resolved_missing {
            return self
                .pull_around_seq(sync, conversation_id, page_size, anchor, resolved_seq)
                .await;
        }
        Ok((window, sync_error))
    }

    async fn pull_around_seq(
        &self,
        sync: &dyn SessionSyncRunner,
        conversation_id: &str,
        page_size: u32,
        anchor: &TimelineAnchor,
        seq: u64,
    ) -> Result<(TimelineWindow, Option<CoreSdkError>)> {
        let limit = i32::try_from((page_size / 2).max(1)).unwrap_or(i32::MAX);
        let (older, newer) = futures::future::join(
            sync.request_message_backfill_before_seq(conversation_id, seq.saturating_add(1), limit),
            sync.request_message_page_after_seq_detached(conversation_id, seq, limit),
        )
        .await;
        let (window, missing) = self
            .window_around(conversation_id, page_size, anchor)
            .await?;
        // One side can make progress even if the other side lost the link.
        let error = missing.and_then(|_| older.err().or_else(|| newer.err()));
        Ok((window, error))
    }

    async fn finish_anchor_pull(
        &self,
        view_id: &str,
        conversation_id: &str,
        result: Result<(TimelineWindow, Option<CoreSdkError>)>,
    ) -> bool {
        let (window, error) = match result {
            Ok((window, error)) => (Some(window), error),
            Err(error) => (None, Some(error)),
        };
        if let Some(error) = &error {
            warn_refresh(view_id, error);
        }
        let (retry, updated) = {
            let mut views = self.inner.views.write().await;
            let Some(view) = views.timelines.get_mut(view_id) else {
                return false;
            };
            let Some(pending) = view.pending_anchor.take() else {
                return false;
            };
            let update = window.and_then(|window| {
                let changed = view.window.anchor_key != window.anchor_key
                    || !matches!(
                        timeline_change(&view.window, &window, CompareRows::All),
                        TimelineChange::None
                    );
                changed.then(|| replace_timeline(view_id, view, window))
            });
            let retry = error.is_some() && pending.state == AnchorPullState::RetryAfterCurrent;
            if error.is_some() {
                view.pending_anchor = Some(PendingTimelineAnchor {
                    state: if retry {
                        AnchorPullState::Running
                    } else {
                        AnchorPullState::Waiting
                    },
                    ..pending
                });
            }
            let updated = update.is_some();
            self.publish(update);
            (retry, updated)
        };
        if updated && error.is_none() {
            self.spawn_foreground_pull(conversation_id, false);
        }
        retry
    }
}
