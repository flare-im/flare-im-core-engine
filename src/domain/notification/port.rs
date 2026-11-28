//! Notification storage contracts provided by the host platform.

#[cfg(not(target_arch = "wasm32"))]
pub(crate) trait SnapshotFiles: Send + Sync {
    fn write(&self, path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()>;
    fn remove(&self, path: &std::path::Path) -> std::io::Result<()>;
}
