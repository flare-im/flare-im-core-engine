//! Revoke-only write-ahead journal. No bearer, OS token, message or remote URL.
//!
//! A confirmed binding also records whose it is and what it registered, both as digests, so a
//! restarted process keeps it instead of revoking it.
#[cfg(not(target_arch = "wasm32"))]
use crate::runtime::notification::push::lifecycle::hex_id;
use crate::runtime::notification::push::lifecycle::{ErrorCode, Result, digest, failure};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::{Attempt, HttpClient, PushLifecycle};

pub(super) type JournalLease = Arc<tokio::sync::OwnedMutexGuard<()>>;

pub(super) enum JournalChange {
    Record(Intent),
    Remove(String),
    /// Mark the binding confirmed (`Some`) or release that mark before revoking it (`None`).
    Confirm(String, Option<Confirmed>),
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Intent {
    pub revocation_token: String,
    pub endpoint: String,
    pub provider: String,
    /// Set once the server confirmed the binding.
    pub confirmed: Option<Confirmed>,
}
/// Who a confirmed binding belongs to and what it registered.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Confirmed {
    /// Digest of the session identity (user, app, device).
    pub owner: String,
    /// Digest of the registered input (token and metadata).
    pub input: String,
    /// What the server last said about the channel delivering; absent when it did not say (an
    /// old server), which counts as deliverable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deliverable: Option<bool>,
}
#[derive(Clone)]
pub(super) struct Journal {
    root: PathBuf,
    pub entries: Vec<Intent>,
    #[cfg(not(target_arch = "wasm32"))]
    _lease: Arc<std::fs::File>,
}
impl Journal {
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn open(root: PathBuf) -> Result<Self> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            use std::{
                fs::{OpenOptions, symlink_metadata},
                io::Read,
            };
            let mut dirs = std::fs::DirBuilder::new();
            dirs.recursive(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                dirs.mode(0o700);
            }
            dirs.create(&root)
                .map_err(|_| failure(ErrorCode::DatabaseError))?;
            if symlink_metadata(&root)
                .map_err(|_| failure(ErrorCode::DatabaseError))?
                .file_type()
                .is_symlink()
            {
                return Err(failure(ErrorCode::DatabaseError));
            }
            let open = |path: &Path| -> Result<std::fs::File> {
                let mut options = OpenOptions::new();
                options.read(true).write(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    options.mode(0o600);
                }
                let before = match symlink_metadata(path) {
                    Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => Some(meta),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                    _ => return Err(failure(ErrorCode::DatabaseError)),
                };
                options.create_new(before.is_none());
                let file = options
                    .open(path)
                    .map_err(|_| failure(ErrorCode::DatabaseError))?;
                let meta = file
                    .metadata()
                    .map_err(|_| failure(ErrorCode::DatabaseError))?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    let after =
                        symlink_metadata(path).map_err(|_| failure(ErrorCode::DatabaseError))?;
                    if meta.mode() & 0o077 != 0
                        || meta.nlink() != 1
                        || after.file_type().is_symlink()
                        || after.dev() != meta.dev()
                        || after.ino() != meta.ino()
                        || before
                            .as_ref()
                            .is_some_and(|v| v.dev() != meta.dev() || v.ino() != meta.ino())
                    {
                        return Err(failure(ErrorCode::DatabaseError));
                    }
                }
                Ok(file)
            };
            let lease = open(&root.join("push-revocations.lock"))?;
            lease
                .try_lock()
                .map_err(|_| failure(ErrorCode::DatabaseError))?;
            let file = open(&root.join("push-revocations.json"))?;
            let mut data = Vec::new();
            file.take(65537)
                .read_to_end(&mut data)
                .map_err(|_| failure(ErrorCode::DatabaseError))?;
            if data.len() > 65536 {
                return Err(failure(ErrorCode::DatabaseError));
            }
            let entries: Vec<Intent> = if data.is_empty() {
                vec![]
            } else {
                crate::domain::content::policy::json::from_slice(&data)
                    .map_err(|_| failure(ErrorCode::DatabaseError))?
            };
            if entries.len() > 64
                || entries.iter().any(|e| {
                    !hex_id(&e.revocation_token)
                        || !hex_id(&e.endpoint)
                        || !crate::runtime::notification::push::lifecycle::valid_provider(
                            &e.provider,
                        )
                        || e.confirmed
                            .as_ref()
                            .is_some_and(|c| !hex_id(&c.owner) || !hex_id(&c.input))
                })
            {
                return Err(failure(ErrorCode::DatabaseError));
            }
            Ok(Self {
                root,
                entries,
                _lease: Arc::new(lease),
            })
        }
        #[cfg(target_arch = "wasm32")]
        {
            Ok(Self {
                root,
                entries: vec![],
            })
        }
    }
    pub fn add(&mut self, intent: Intent) -> Result<()> {
        if self.entries.len() >= 64 {
            return Err(failure(ErrorCode::DatabaseError));
        }
        let mut next = self.entries.clone();
        next.push(intent);
        self.save(next)
    }
    pub fn remove(&mut self, id: &str) -> Result<()> {
        let next = self
            .entries
            .iter()
            .filter(|v| digest(&v.revocation_token) != id)
            .cloned()
            .collect::<Vec<_>>();
        self.save(next)
    }
    pub fn confirm(&mut self, id: &str, confirmed: Option<Confirmed>) -> Result<()> {
        let mut changed = false;
        let next = self
            .entries
            .iter()
            .cloned()
            .map(|mut v| {
                if digest(&v.revocation_token) == id && v.confirmed != confirmed {
                    v.confirmed = confirmed.clone();
                    changed = true;
                }
                v
            })
            .collect::<Vec<_>>();
        if !changed {
            return Ok(());
        }
        self.save(next)
    }
    fn save(&mut self, entries: Vec<Intent>) -> Result<()> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            use std::{fs::OpenOptions, io::Write};
            let path = self
                .root
                .join(format!(".push-revocations-{}", uuid::Uuid::new_v4()));
            let mut options = OpenOptions::new();
            options.create_new(true).write(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let result = (|| {
                let mut file = options.open(&path)?;
                file.write_all(&serde_json::to_vec(&entries).map_err(std::io::Error::other)?)?;
                file.sync_all()?;
                std::fs::rename(&path, self.root.join("push-revocations.json"))
            })();
            if result.is_err() {
                // Keep the original write error if temporary file cleanup also fails.
                let _ = std::fs::remove_file(&path);
                return Err(failure(ErrorCode::DatabaseError));
            }
        }
        // Rename makes this snapshot visible. Keep memory aligned even if syncing
        // the directory fails and the caller must stop before sending a registration.
        self.entries = entries;
        #[cfg(not(target_arch = "wasm32"))]
        std::fs::File::open(&self.root)
            .and_then(|dir| dir.sync_all())
            .map_err(|_| failure(ErrorCode::DatabaseError))?;
        Ok(())
    }
}

impl PushLifecycle {
    pub(super) async fn journal_lease(&self) -> JournalLease {
        Arc::new(self.io.clone().lock_owned().await)
    }

    pub(super) async fn run_journal_io(
        &self,
        lease: &JournalLease,
        operation: impl FnOnce(Self) -> Result<()> + Send + 'static,
    ) -> Result<()> {
        let lifecycle = self.clone();
        let lease = lease.clone();
        let operation = move || {
            // A timed-out caller can leave while the blocking operation is running.
            // Hold the lifecycle lease through the durable write and state publication.
            let _lease = lease;
            operation(lifecycle)
        };
        #[cfg(not(target_arch = "wasm32"))]
        return crate::runtime::executor::run_blocking(operation).await;
        #[cfg(target_arch = "wasm32")]
        operation()
    }

    pub(super) fn open_journal(&self, root: PathBuf, transport: HttpClient) -> Result<()> {
        let old = {
            let mut state = self.lock();
            state.session = None;
            if state
                .journal
                .as_ref()
                .is_some_and(|journal| !journal.entries.is_empty())
            {
                // The old deployment's bindings are not kept: revoke them before moving on.
                state.attempts.clear();
                state.last_error = Some("storage".into());
                return Err(failure(ErrorCode::DatabaseError));
            }
            state.transport = None;
            state.journal.take()
        };
        // Release the old file lease before opening the destination journal.
        drop(old);
        let opened = Journal::open(root).inspect_err(|_| {
            self.lock().last_error = Some("storage".into());
        })?;
        let mut state = self.lock();
        // Bindings confirmed before a restart stay until a session claims them (I2).
        state.attempts = opened
            .entries
            .iter()
            .filter_map(|intent| {
                let confirmed = intent.confirmed.as_ref()?;
                Some((
                    digest(&intent.revocation_token),
                    Attempt::restored(&intent.provider, confirmed),
                ))
            })
            .collect();
        state.journal = Some(opened);
        state.transport = Some(transport);
        Ok(())
    }

    pub(super) async fn persist_journal_change(
        &self,
        lease: &JournalLease,
        change: JournalChange,
    ) -> Result<()> {
        self.run_journal_io(lease, move |lifecycle| {
            lifecycle.apply_journal_change(change)
        })
        .await
    }

    pub(super) fn apply_journal_change(&self, change: JournalChange) -> Result<()> {
        let mut journal = self
            .lock()
            .journal
            .clone()
            .ok_or_else(|| failure(ErrorCode::DatabaseError))?;
        let (result, removed_id, confirmed_id) = match change {
            JournalChange::Record(intent) => (journal.add(intent), None, None),
            JournalChange::Remove(id) => (journal.remove(&id), Some(id), None),
            JournalChange::Confirm(id, confirmed) => {
                let marked = confirmed.is_some().then(|| id.clone());
                (journal.confirm(&id, confirmed), None, marked)
            }
        };
        let mut state = self.lock();
        state.journal = Some(journal);
        if let Some(id) = removed_id {
            state.attempts.remove(&id);
        }
        if result.is_ok()
            && let Some(attempt) = confirmed_id.and_then(|id| state.attempts.get_mut(&id))
        {
            attempt.confirmed = true;
        }
        result
    }
}
