use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{RwLock, watch};

use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::events::EventBus;
use crate::infrastructure::protocol::wire::presence::{
    WatchUserPresenceHttpRequest, WatchUserPresenceHttpResponse,
};
use crate::infrastructure::transport::http::{HttpApiResponse, HttpClient, unwrap_api_response};
use crate::runtime::link::failover::Backoff;
use crate::runtime::session::guard::SessionGuard;

use super::UserPresenceDto;
use super::cache::PresenceCache;
use super::refresh::publish_snapshot;
use crate::infrastructure::protocol::wire::presence::HttpUserPresence;

const MAX_WATCHED_USERS: usize = super::refresh::REFRESH_BATCH_SIZE;
const WATCH_RETRY_BASE_MS: u64 = 1_000;
// A rejected bearer fails every poll until the session changes; the cap keeps that to two requests a minute.
const WATCH_RETRY_CAP_MS: u64 = 30_000;

#[derive(Clone)]
pub(super) struct Registration {
    owner: String,
    guard: SessionGuard,
    users: Vec<String>,
}

pub(super) fn register(
    registrations: &watch::Sender<Option<Registration>>,
    owner: String,
    guard: SessionGuard,
    ids: Vec<String>,
) -> Result<()> {
    let users: Vec<_> = ids
        .into_iter()
        .map(|id| id.trim().to_owned())
        .filter(|id| !id.is_empty())
        .collect();
    if users.is_empty() {
        return Ok(());
    }
    let invalid = || {
        CoreSdkError::localized(
            ErrorCode::InvalidParameter,
            "presence subscription requires at most 100 user ids of at most 128 bytes",
        )
    };
    if users.iter().any(|id| id.len() > 128) {
        return Err(invalid());
    }
    let mut result = Ok(());
    registrations.send_if_modified(|current| {
        if guard.retired() {
            result = Err(guard.session_changed_error());
            return false;
        }
        let same_session = current
            .as_ref()
            .filter(|previous| previous.owner == owner && !previous.guard.retired());
        let mut merged = same_session
            .map(|previous| previous.users.clone())
            .unwrap_or_default();
        merged.extend(users);
        merged.sort_unstable();
        merged.dedup();
        if merged.len() > MAX_WATCHED_USERS {
            result = Err(invalid());
            return false;
        }
        if same_session.is_some_and(|previous| previous.users == merged) {
            return false;
        }
        *current = Some(Registration {
            owner,
            guard,
            users: merged,
        });
        true
    });
    result
}

pub(super) fn start(
    http: HttpClient,
    cache: Arc<RwLock<PresenceCache>>,
    bus: EventBus,
) -> watch::Sender<Option<Registration>> {
    let (sender, mut receiver) = watch::channel(None);
    crate::runtime::executor::spawn_background(async move {
        while receiver.changed().await.is_ok() {
            let registration = receiver.borrow_and_update().clone();
            if let Some(registration) = registration {
                watch_session(&http, &cache, &bus, receiver.clone(), registration).await;
            }
        }
    });
    sender
}

async fn watch_session(
    http: &HttpClient,
    cache: &RwLock<PresenceCache>,
    bus: &EventBus,
    mut updates: watch::Receiver<Option<Registration>>,
    registration: Registration,
) {
    let mut cursor = None;
    let mut last_epoch = None;
    let mut backoff = Backoff::default();
    loop {
        let (epoch, versions) = snapshot_versions(cache, &registration).await;
        if last_epoch != Some(epoch) {
            cursor = None;
            last_epoch = Some(epoch);
        }
        let response = tokio::select! {
            biased;
            _ = updates.changed() => return,
            result = registration.guard.run(poll_snapshot(http, &registration.users, cursor.as_deref())) => result,
        };
        if !matches!(updates.has_changed(), Ok(false))
            || registration
                .guard
                .ensure_unchanged(Some(&registration.owner))
                .await
                .is_err()
        {
            return;
        }
        match response {
            Ok(response) => {
                backoff.reset();
                if let Some(next) = response.cursor {
                    let accepted = apply_watch_snapshot(
                        cache,
                        bus,
                        &registration,
                        epoch,
                        versions,
                        response.presences,
                    )
                    .await;
                    cursor = accepted.then_some(next);
                    if !accepted
                        && !retry_after(&mut updates, &registration, Duration::from_millis(100))
                            .await
                    {
                        return;
                    }
                }
            }
            Err(_) => {
                let delay = retry_delay(&mut backoff, rand::random());
                if !retry_after(&mut updates, &registration, delay).await {
                    return;
                }
            }
        }
    }
}

/// The wait before the next poll after a failed one: decorrelated jitter from one second up to 30 seconds.
pub(super) fn retry_delay(backoff: &mut Backoff, unit: f64) -> Duration {
    Duration::from_millis(backoff.next(WATCH_RETRY_BASE_MS, WATCH_RETRY_CAP_MS, unit))
}

async fn retry_after(
    updates: &mut watch::Receiver<Option<Registration>>,
    registration: &Registration,
    delay: Duration,
) -> bool {
    tokio::select! {
        biased;
        _ = updates.changed() => false,
        _ = registration.guard.wait_until_session_changes(&registration.owner) => false,
        _ = crate::runtime::executor::delay(delay) => true,
    }
}

async fn snapshot_versions(
    cache: &RwLock<PresenceCache>,
    registration: &Registration,
) -> (u64, Vec<Option<u64>>) {
    let cache = cache.read().await;
    let versions = registration
        .users
        .iter()
        .map(|id| cache.local_version(&registration.owner, id))
        .collect();
    (cache.reset_epoch(), versions)
}

async fn poll_snapshot(
    http: &HttpClient,
    users: &[String],
    cursor: Option<&str>,
) -> Result<WatchUserPresenceHttpResponse<UserPresenceDto>> {
    let req = WatchUserPresenceHttpRequest {
        user_ids: users,
        cursor,
    };
    let body: HttpApiResponse<WatchUserPresenceHttpResponse<HttpUserPresence>> =
        http.post("/api/v1/presence/users/watch", &req).await?;
    let data = unwrap_api_response(body, "watch user presence")?;
    Ok(WatchUserPresenceHttpResponse {
        cursor: data.cursor,
        presences: data
            .presences
            .into_iter()
            .map(|(id, entry)| (id, entry.into()))
            .collect(),
    })
}

async fn apply_watch_snapshot(
    cache: &RwLock<PresenceCache>,
    bus: &EventBus,
    registration: &Registration,
    epoch: u64,
    versions: Vec<Option<u64>>,
    mut presences: std::collections::HashMap<String, UserPresenceDto>,
) -> bool {
    let now = chrono::Utc::now().timestamp_millis();
    let mut cache = cache.write().await;
    if registration.guard.retired() || cache.reset_epoch() != epoch {
        return false;
    }
    let mut accepted = true;
    for (id, version) in registration.users.iter().zip(versions) {
        let Some(presence) = presences.remove(id).filter(|entry| entry.user_id == *id) else {
            continue;
        };
        if cache.local_version(&registration.owner, id) != version {
            accepted = false;
            continue;
        }
        if let Some((user, status, origin)) =
            cache.apply_snapshot(&registration.owner, id.clone(), version, presence, now)
        {
            publish_snapshot(bus, user, status, now, origin);
        }
    }
    accepted
}
