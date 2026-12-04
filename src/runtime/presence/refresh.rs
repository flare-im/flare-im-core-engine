use std::sync::Arc;

use tokio::sync::{RwLock, mpsc};

use crate::error::Result;
use crate::events::{EventBus, MessageEvent, SdkEvent};
use crate::infrastructure::protocol::wire::presence::{
    BatchGetUserPresenceHttpRequest, BatchGetUserPresenceHttpResponse, snapshot_hint,
};
use crate::infrastructure::transport::http::{HttpApiResponse, HttpClient, unwrap_api_response};
use crate::runtime::session::guard::SessionGuard;

use super::UserPresenceDto;
use super::cache::{PresenceCache, RefreshPeer};
use crate::infrastructure::protocol::wire::presence::HttpUserPresence;

const QUEUE_CAPACITY: usize = 8;
pub(super) const REFRESH_BATCH_SIZE: usize = 100;

pub(super) struct RefreshBatch {
    pub(super) guard: SessionGuard,
    pub(super) owner: String,
    pub(super) peers: Vec<RefreshPeer>,
}

pub(super) fn start(
    http: HttpClient,
    cache: Arc<RwLock<PresenceCache>>,
    bus: EventBus,
) -> mpsc::Sender<RefreshBatch> {
    let (sender, mut receiver) = mpsc::channel::<RefreshBatch>(QUEUE_CAPACITY);
    crate::runtime::executor::spawn_background(async move {
        while let Some(batch) = receiver.recv().await {
            refresh(&http, &cache, &bus, batch).await;
        }
    });
    sender
}

async fn refresh(
    http: &HttpClient,
    cache: &RwLock<PresenceCache>,
    bus: &EventBus,
    batch: RefreshBatch,
) {
    let req = BatchGetUserPresenceHttpRequest {
        user_ids: batch.peers.iter().map(|peer| peer.id.clone()).collect(),
    };
    let guard = &batch.guard;
    let owner = batch.owner.as_str();
    let req = &req;
    let result = guard
        .run_with_user(|user| async move {
            if user.as_deref() != Some(owner) {
                return Err(guard.session_changed_error());
            }
            fetch(http, req).await
        })
        .await;
    let mut snapshots = result.ok().map(|body| body.presences).unwrap_or_default();
    let now = chrono::Utc::now().timestamp_millis();
    let mut cache = cache.write().await;
    for peer in batch.peers {
        let snapshot = (!batch.guard.retired())
            .then(|| snapshots.remove(&peer.id))
            .flatten()
            .and_then(|mut entry| {
                if entry.user_id.is_empty() {
                    entry.user_id.clone_from(&peer.id);
                }
                (entry.user_id == peer.id).then_some(entry)
            });
        if let Some((user, status, origin)) =
            cache.complete_refresh(&batch.owner, peer, snapshot, now)
        {
            publish_snapshot(bus, user, status, now, origin);
        }
    }
}

pub(super) fn publish_snapshot(
    bus: &EventBus,
    user: String,
    status: String,
    now: i64,
    origin: crate::events::PresenceChangeOrigin,
) {
    bus.publish(SdkEvent::Message(MessageEvent::PresenceChanged {
        conversation_id: String::new(),
        event: snapshot_hint(user, status, now),
        origin,
    }));
}

async fn fetch(
    http: &HttpClient,
    req: &BatchGetUserPresenceHttpRequest,
) -> Result<BatchGetUserPresenceHttpResponse<UserPresenceDto>> {
    let body: HttpApiResponse<BatchGetUserPresenceHttpResponse<HttpUserPresence>> =
        http.post("/api/v1/presence/users/batch", req).await?;
    let data = unwrap_api_response(body, "batch get user presence")?;
    Ok(BatchGetUserPresenceHttpResponse {
        presences: data
            .presences
            .into_iter()
            .map(|(id, entry)| (id, entry.into()))
            .collect(),
    })
}
