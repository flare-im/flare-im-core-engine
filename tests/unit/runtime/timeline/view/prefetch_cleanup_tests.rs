use std::sync::Arc;

use super::super::harness::CONVERSATION;
use super::super::prefetch_tests::{Media, window};
use super::{RowRef, fetch};
use crate::domain::CloseViewRequest;
use crate::error::ErrorCode;

#[tokio::test]
async fn a_late_retryable_failure_does_not_recreate_a_closed_views_prefetch_entry() {
    let media = Arc::new(Media::refusing("full", ErrorCode::Overloaded));
    let h = window(media.clone()).await;
    h.open().await;
    let view_id = h.view_id();
    let prefetch = h.view.inner.prefetch.as_ref().unwrap();
    assert!(prefetch.views().contains_key(&view_id));

    let closed = h
        .view
        .close(CloseViewRequest {
            view_id: view_id.clone(),
        })
        .await
        .unwrap();
    assert!(closed.closed);
    assert!(!prefetch.views().contains_key(&view_id));

    // Model a fetch completion that reaches the failure handler after view release.
    fetch(
        Arc::downgrade(&h.view.inner),
        h.view.session_guard.clone(),
        media,
        view_id.clone(),
        "full".to_owned(),
        RowRef {
            conversation_id: CONVERSATION.to_owned(),
            message_id: "s2".to_owned(),
            seq: 2,
        },
    )
    .await;
    assert!(!prefetch.views().contains_key(&view_id));
}
