//! Cross-platform monotonic-ish time helpers for WASM and native targets.

use std::time::Duration;

#[cfg(not(target_arch = "wasm32"))]
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(target_arch = "wasm32")]
use js_sys::Date;

/// Wall-clock milliseconds since UNIX epoch.
pub fn now_millis() -> u64 {
    #[cfg(not(target_arch = "wasm32"))]
    {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64
    }

    #[cfg(target_arch = "wasm32")]
    {
        Date::now() as u64
    }
}

pub fn deadline_after(duration: Duration) -> u64 {
    now_millis().saturating_add(duration.as_millis() as u64)
}

pub fn is_deadline_elapsed(deadline_ms: u64) -> bool {
    now_millis() >= deadline_ms
}
