//! Synchronization scheduling, cursor advancement and page application.

mod adapter;
pub(crate) mod driver;
pub(crate) mod manager;
mod orchestrator;
pub(crate) mod scheduler;
pub(crate) mod startup_timing;
pub mod tasks;

pub use adapter::SyncProtocolAdapter;
