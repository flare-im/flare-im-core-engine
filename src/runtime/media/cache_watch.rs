use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tokio::sync::watch;

use crate::domain::{MediaCacheEntryVo, MediaCacheStore, MediaCacheWatchSnapshot};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::infrastructure::platform::media::public_cache_key;
use crate::infrastructure::transport::http::http_client::HttpClient;
use crate::runtime::session::SessionEndWatch;

const MAX_WATCHES: usize = 512;
const WAIT_TIMEOUT: Duration = Duration::from_secs(15);
const READ_RETRY_DELAY: Duration = Duration::from_secs(1);

/// Created with the media service of one prepared account. Socket reconnects keep this state.
pub(crate) struct CacheWatches {
    http: HttpClient,
    store: Arc<dyn MediaCacheStore>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    retired: bool,
    subscriptions: HashMap<String, Registration>,
}

struct Registration {
    key: String,
    commits: watch::Sender<CommitState>,
}

#[derive(Clone, Default)]
struct CommitState {
    revision: u64,
    pending: Option<Arc<MediaCacheEntryVo>>,
}

impl CommitState {
    fn matches(&self, previous: &Self) -> bool {
        self.revision == previous.revision
            && match (&self.pending, &previous.pending) {
                (Some(current), Some(previous)) => Arc::ptr_eq(current, previous),
                (None, None) => true,
                _ => false,
            }
    }
}

impl CacheWatches {
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn new(http: HttpClient, store: Arc<dyn MediaCacheStore>) -> Self {
        Self {
            http,
            store,
            state: Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn written(&self, entry: &MediaCacheEntryVo) {
        let mut candidate = None;
        for registration in self.state().subscriptions.values() {
            if registration.key == entry.file_id {
                let candidate = candidate.get_or_insert_with(|| Arc::new(entry.clone()));
                registration
                    .commits
                    .send_modify(|state| state.pending = Some(candidate.clone()));
            }
        }
    }

    pub(crate) fn retire(&self) {
        let mut state = self.state();
        state.retired = true;
        state.subscriptions.clear();
    }

    fn insert(&self, id: String, key: String) -> Result<()> {
        let mut state = self.state();
        if state.retired {
            return Err(CoreSdkError::localized(
                ErrorCode::NotConnected,
                "session changed",
            ));
        }
        if state.subscriptions.len() >= MAX_WATCHES {
            return Err(CoreSdkError::localized(
                ErrorCode::ResourceExhausted,
                "too many media cache watches",
            ));
        }
        state.subscriptions.insert(
            id,
            Registration {
                key,
                commits: watch::channel(CommitState::default()).0,
            },
        );
        Ok(())
    }

    fn remove(&self, id: &str) -> bool {
        self.state().subscriptions.remove(id).is_some()
    }

    fn with_watch<T>(&self, id: &str, read: impl FnOnce(&Registration) -> T) -> Result<T> {
        self.state()
            .subscriptions
            .get(id)
            .map(read)
            .ok_or_else(closed)
    }

    fn settle(
        &self,
        id: &str,
        before: &CommitState,
        entry: Option<&MediaCacheEntryVo>,
    ) -> Result<Option<u64>> {
        self.with_watch(id, |watch| {
            let mut revision = None;
            watch.commits.send_if_modified(|state| {
                if !state.matches(before) {
                    return false;
                }
                let Some(pending) = state.pending.take() else {
                    revision = Some(state.revision);
                    return false;
                };
                if entry.is_some_and(|entry| {
                    entry.file_id == pending.file_id
                        && cache_path_matches(&pending, entry)
                        && entry.size_bytes == pending.size_bytes
                        && entry.mime_type == pending.mime_type
                }) {
                    state.revision += 1;
                }
                revision = Some(state.revision);
                true
            });
            revision
        })
    }

    async fn snapshot(
        &self,
        id: &str,
        key: &str,
        generation: u64,
    ) -> Result<MediaCacheWatchSnapshot> {
        loop {
            let before = self.with_watch(id, |watch| (*watch.commits.borrow()).clone())?;
            let entry = self.store.read_cache_entry(key).await?;
            // Confirm only the candidate that was current when this single-key read started.
            if let Some(revision) = self.settle(id, &before, entry.as_ref())? {
                return Ok(MediaCacheWatchSnapshot {
                    subscription_id: id.to_owned(),
                    session_generation: generation,
                    media_key: key.to_owned(),
                    revision,
                    entry,
                });
            }
        }
    }
}

fn closed() -> CoreSdkError {
    CoreSdkError::localized(ErrorCode::InvalidParameter, "media cache watch is not open")
}

/// Accepts an identical path or an extensionless cached blob concurrently renamed by `get_cached`
/// to add its playback extension in the same directory.
fn cache_path_matches(pending: &MediaCacheEntryVo, confirmed: &MediaCacheEntryVo) -> bool {
    if confirmed.local_path == pending.local_path {
        return true;
    }
    let pending_path = std::path::Path::new(&pending.local_path);
    let confirmed_path = std::path::Path::new(&confirmed.local_path);
    pending_path.extension().is_none()
        && confirmed_path.extension().is_some()
        && confirmed_path.with_extension("") == pending_path
}

/// Removes a registration if its initial read fails or the open future is cancelled.
struct OpeningWatch<'a> {
    watches: &'a CacheWatches,
    id: Option<String>,
}

impl Drop for OpeningWatch<'_> {
    fn drop(&mut self) {
        if let Some(id) = &self.id {
            self.watches.remove(id);
        }
    }
}

#[derive(Clone)]
pub(crate) struct CacheWatchApi {
    watches: Option<Arc<CacheWatches>>,
    session: Option<(u64, SessionEndWatch)>,
}

impl CacheWatchApi {
    pub(crate) fn new(watches: Option<Arc<CacheWatches>>) -> Self {
        Self {
            watches,
            session: None,
        }
    }

    pub(crate) fn for_session(&self, generation: u64, watch: SessionEndWatch) -> Self {
        Self {
            watches: self.watches.clone(),
            session: Some((generation, watch)),
        }
    }

    pub(crate) fn retire(&self) {
        if let Some(watches) = &self.watches {
            watches.retire();
        }
    }

    fn active(&self) -> Result<(&CacheWatches, u64, &SessionEndWatch)> {
        let (generation, session) = self.session.as_ref().ok_or_else(|| {
            CoreSdkError::localized(ErrorCode::NotConnected, "no active media cache session")
        })?;
        let watches = self.watches.as_deref().ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::OperationNotSupported,
                "media cache observation unavailable",
            )
        })?;
        Ok((watches, *generation, session))
    }

    pub(crate) async fn open(&self, url: &str) -> Result<MediaCacheWatchSnapshot> {
        let (watches, generation, session) = self.active()?;
        let (mut opening, snapshot) = session
            .run(async {
                let key = public_cache_key(&watches.http, url).await?;
                let id = uuid::Uuid::new_v4().to_string();
                watches.insert(id.clone(), key.clone())?;
                let opening = OpeningWatch {
                    watches,
                    id: Some(id.clone()),
                };
                let snapshot = watches.snapshot(&id, &key, generation).await?;
                Ok((opening, snapshot))
            })
            .await?;
        opening.id = None;
        Ok(snapshot)
    }

    pub(crate) async fn wait(
        &self,
        id: &str,
        after_revision: u64,
    ) -> Result<Option<MediaCacheWatchSnapshot>> {
        let (watches, generation, session) = self.active()?;
        session
            .run(async {
                let (key, mut commits) = watches
                    .with_watch(id, |watch| (watch.key.clone(), watch.commits.subscribe()))?;
                if after_revision > commits.borrow().revision {
                    return Err(CoreSdkError::localized(
                        ErrorCode::InvalidParameter,
                        "media cache revision is ahead of this watch",
                    ));
                }
                let update = async {
                    loop {
                        commits
                            .wait_for(|state| {
                                state.revision > after_revision || state.pending.is_some()
                            })
                            .await
                            .map_err(|_| closed())?;
                        match watches.snapshot(id, &key, generation).await {
                            Ok(snapshot) if snapshot.revision > after_revision => {
                                return Ok(snapshot);
                            }
                            Ok(_) => {}
                            Err(error)
                                if matches!(error, CoreSdkError::Io(_))
                                    || error.code() == Some(ErrorCode::DatabaseError) =>
                            {
                                // Keep the candidate across transient reads and host wait deadlines.
                                tokio::select! {
                                    changed = commits.changed() => changed.map_err(|_| closed())?,
                                    _ = crate::runtime::executor::delay(READ_RETRY_DELAY) => {}
                                }
                            }
                            Err(error) => return Err(error),
                        }
                    }
                };
                match crate::runtime::executor::timeout(WAIT_TIMEOUT, update).await {
                    Ok(snapshot) => snapshot.map(Some),
                    Err(_) => Ok(None),
                }
            })
            .await
    }

    pub(crate) async fn close(&self, id: &str) -> Result<bool> {
        let (watches, _, session) = self.active()?;
        session.run(async { Ok(watches.remove(id)) }).await
    }
}
