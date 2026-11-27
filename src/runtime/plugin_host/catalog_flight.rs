//! Coalesced plugin catalog reads for presentation.

/// The last catalog read, kept only so presentations that were already
/// waiting for a read can share it.
struct CatalogRead {
    user: String,
    /// [`CatalogFlight::reads`] when it completed.
    read: u64,
    generation: u64,
    catalog: flare_im_plugin_protocol::ui::UiCatalog,
}
/// Catalog reads for presentation are coalesced, never cached: a
/// presentation reuses a read only when that read completed after the
/// presentation started waiting (a screen of cards shares one read), so no
/// positive grant is kept between calls. An invalidation
/// (`CapabilityApi::invalidate_plugin_catalog`, or a plugin answering
/// disabled, not installed, no permission or unsupported platform) keeps a
/// read that started before it from being shared.
#[derive(Default)]
pub(crate) struct CatalogFlight {
    reads: std::sync::atomic::AtomicU64,
    generation: std::sync::atomic::AtomicU64,
    last: std::sync::Mutex<Option<CatalogRead>>,
    /// One presentation read at a time; the ones waiting reuse its result.
    pub lock: tokio::sync::Mutex<()>,
}
impl CatalogFlight {
    pub fn generation(&self) -> u64 {
        self.generation.load(std::sync::atomic::Ordering::SeqCst)
    }
    pub fn reads(&self) -> u64 {
        self.reads.load(std::sync::atomic::Ordering::SeqCst)
    }
    /// The read that completed after `started` (a [`Self::reads`] value) for
    /// `user`, if no invalidation came since.
    pub fn shared_since(
        &self,
        user: &str,
        started: u64,
    ) -> Option<flare_im_plugin_protocol::ui::UiCatalog> {
        let last = self
            .last
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        last.as_ref()
            .filter(|read| {
                read.user == user && read.read > started && read.generation == self.generation()
            })
            .map(|read| read.catalog.clone())
    }
    pub fn completed(
        &self,
        user: String,
        generation: u64,
        catalog: flare_im_plugin_protocol::ui::UiCatalog,
    ) {
        let read = self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        *self
            .last
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(CatalogRead {
            user,
            read,
            generation,
            catalog,
        });
    }
    pub fn invalidate(&self) {
        self.generation
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        *self
            .last
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }
}
