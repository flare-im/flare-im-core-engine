//! Storage adapters.
//!
//! `StoreProvider` is the stable storage port consumed by core IM logic.
//! Built-in native storage can open Memory and SQLite. Web/RN/uni-app storage
//! is injected by host adapters as a `StoreProvider`, commonly backed by
//! IndexedDB or platform SQLite.

mod profile;
pub(crate) mod secure_keys;

pub use crate::extension::storage::StoreProvider as CoreStoreProvider;
pub use crate::infrastructure::platform::storage::profile::StorageAdapterProfile;
