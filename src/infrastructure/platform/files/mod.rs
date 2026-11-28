#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod atomic_file;
pub mod paths;
