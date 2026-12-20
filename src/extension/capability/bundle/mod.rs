//! L3 web bundles on the client: the bridge broker that checks and routes every request a
//! bundle sends ([`broker`]), the bundle's own storage ([`storage`]) and the
//! events it may subscribe to ([`events`]).
//!
//! Hosts only move bytes: they show the bundle's files from the cache (or, on
//! Web, from the sandbox origin), hand every message the bundle posts to
//! `plugin_bundle_bridge`, and post back what the engine answers. Every check
//! of the bridge happens here once, for every platform.

pub mod broker;
pub mod choices;
pub mod events;
#[cfg(not(target_arch = "wasm32"))]
pub mod provider;
pub mod storage;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use flare_im_plugin_sdk_protocol::bundle::BundleManifest;
use flare_im_plugin_sdk_protocol::manifest::ClientPlatform;
use sha2::{Digest, Sha256};

/// Maximum number of parsed `bundle.json` manifests kept in memory (WASM LRU).
pub const BUNDLE_MANIFEST_CACHE_CAPACITY: usize = 64;

/// Bounded LRU cache of verified `BundleManifest` values keyed by bundle `sha256`.
#[derive(Default)]
pub struct BundleManifestCache {
    entries: Mutex<VecDeque<(String, BundleManifest)>>,
}

impl BundleManifestCache {
    pub fn get(&self, sha256: &str) -> Option<BundleManifest> {
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        let pos = entries.iter().position(|(key, _)| key == sha256)?;
        let item = entries.remove(pos)?;
        let manifest = item.1.clone();
        entries.push_back(item);
        Some(manifest)
    }

    pub fn insert(&self, sha256: String, manifest: BundleManifest) {
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(pos) = entries.iter().position(|(key, _)| key == &sha256) {
            entries.remove(pos);
        } else if entries.len() >= BUNDLE_MANIFEST_CACHE_CAPACITY {
            entries.pop_front();
        }
        entries.push_back((sha256, manifest));
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }
}

/// Coordinates foreground bundle opens so background batch prefetch yields to them.
#[derive(Default)]
pub struct ForegroundPrefetchGate {
    active_opens: AtomicUsize,
    idle: tokio::sync::Notify,
}

pub struct ForegroundOpenGuard {
    gate: Arc<ForegroundPrefetchGate>,
}

impl Drop for ForegroundOpenGuard {
    fn drop(&mut self) {
        if self.gate.active_opens.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.gate.idle.notify_waiters();
        }
    }
}

impl ForegroundPrefetchGate {
    pub fn enter(self: &Arc<Self>) -> ForegroundOpenGuard {
        self.active_opens.fetch_add(1, Ordering::AcqRel);
        ForegroundOpenGuard {
            gate: Arc::clone(self),
        }
    }

    pub fn has_foreground_open(&self) -> bool {
        self.active_opens.load(Ordering::Acquire) > 0
    }

    pub async fn wait_until_idle(&self) {
        loop {
            let notified = self.idle.notified();
            if !self.has_foreground_open() {
                return;
            }
            notified.await;
        }
    }
}

/// Bundle bridge sessions and the delivery configured by the native host.
#[derive(Default)]
pub struct BundleSlot {
    pub sessions: broker::BundleSessions,
    /// Contributions that open declaratively, and the idle prefetch round.
    pub choices: choices::BundleChoices,
    /// Bounded LRU of parsed `bundle.json` manifests (eliminates repeat WASM fetches).
    pub manifest_cache: BundleManifestCache,
    /// Foreground cache-miss open preemption gate for background prefetch.
    pub foreground_gate: Arc<ForegroundPrefetchGate>,
    /// Forwards shared entity state to open pages while any is open.
    pub(crate) entity_watch: Mutex<Option<crate::events::Subscription>>,
    #[cfg(not(target_arch = "wasm32"))]
    delivery: std::sync::OnceLock<Arc<dyn provider::BundleDelivery>>,
}

impl std::fmt::Debug for BundleSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BundleSlot").finish_non_exhaustive()
    }
}

impl BundleSlot {
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn install_delivery(&self, delivery: Arc<dyn provider::BundleDelivery>) -> bool {
        self.delivery.set(delivery).is_ok()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn delivery(&self) -> Option<&dyn provider::BundleDelivery> {
        self.delivery.get().map(Arc::as_ref)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn delivery_arc(&self) -> Option<Arc<dyn provider::BundleDelivery>> {
        self.delivery.get().cloned()
    }

    pub(crate) fn can_open(&self) -> bool {
        #[cfg(target_arch = "wasm32")]
        return true; // The browser renders the platform's sandbox origin.
        #[cfg(not(target_arch = "wasm32"))]
        return self.delivery().is_some();
    }
}

/// Characters of [`plugin_key`].
pub const PLUGIN_KEY_LEN: usize = 26;

/// The origin key of a plugin of an app (D-03): the first 26 characters of
/// the lowercase, unpadded base32 of `sha256("{app}:{plugin}")`. Every
/// bundle of one plugin of one app shares an origin (the browser and
/// WebView caches stay useful); two plugins, or two apps, never do.
pub fn plugin_key(app_id: &str, plugin_id: &str) -> String {
    const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let digest = Sha256::digest(format!("{app_id}:{plugin_id}").as_bytes());
    let mut out = String::with_capacity(PLUGIN_KEY_LEN);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for byte in digest.iter() {
        buffer = (buffer << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 && out.len() < PLUGIN_KEY_LEN {
            bits -= 5;
            out.push(char::from(ALPHABET[((buffer >> bits) & 31) as usize]));
        }
        if out.len() == PLUGIN_KEY_LEN {
            break;
        }
    }
    out
}

/// Where a bundle's document lives on a platform: the origin the host gives
/// the WebView (`https://{key}.plugin.flare.invalid` on Android, a
/// `flare-plugin://{key}` scheme on iOS and Tauri). On Web the iframe has no
/// `allow-same-origin`, so its origin is opaque (`null`) whatever the sandbox
/// domain serving the files is.
pub fn bundle_origin(platform: ClientPlatform, key: &str) -> String {
    match host_kind(platform) {
        HostKind::Android => format!("https://{key}.plugin.flare.invalid"),
        HostKind::Scheme => format!("flare-plugin://{key}"),
        HostKind::Web => "null".to_owned(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HostKind {
    Android,
    Scheme,
    Web,
}

fn host_kind(platform: ClientPlatform) -> HostKind {
    match platform {
        ClientPlatform::Web => HostKind::Web,
        ClientPlatform::Android => HostKind::Android,
        ClientPlatform::Ios | ClientPlatform::Tauri | ClientPlatform::Harmonyos => HostKind::Scheme,
        // The Flutter host embeds the native host of the device.
        ClientPlatform::Flutter => {
            if cfg!(target_os = "android") {
                HostKind::Android
            } else {
                HostKind::Scheme
            }
        }
    }
}

/// The content security policy of a bundle document (design 8.5), the same
/// on every platform: scripts, styles, images and fonts only from the
/// bundle's own source, no network (`connect-src 'none'`), no frames,
/// workers, plugins or form posts, and only `frame_ancestors` may embed it
/// (`'none'` for a native WebView, which is never framed). Native hosts send
/// it with every file; the Web sandbox server sends the same.
pub fn content_security_policy(source: &str, frame_ancestors: &str) -> String {
    format!(
        "default-src 'none'; script-src {source}; style-src {source}; \
         style-src-attr 'unsafe-inline'; img-src {source} blob: data:; font-src {source}; \
         media-src blob:; connect-src 'none'; frame-src 'none'; worker-src 'none'; \
         child-src 'none'; object-src 'none'; form-action 'none'; base-uri 'none'; \
         frame-ancestors {frame_ancestors}"
    )
}

/// The scheme and authority of an `https` address (`https://host[:port]`).
pub fn https_origin_of(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    (!authority.is_empty() && !authority.contains('@')).then(|| format!("https://{authority}"))
}

#[cfg(test)]
#[path = "../../../../tests/unit/extension/capability/bundle/mod/tests.rs"]
mod tests;
