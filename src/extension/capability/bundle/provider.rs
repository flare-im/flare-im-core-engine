//! Native bundle delivery supplied by the application host.

use std::collections::BTreeSet;
use std::path::PathBuf;

use flare_im_plugin_sdk_protocol::bundle::{BundleFile, BundleManifest, WebBundleDecl};

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum BundleDeliveryError {
    #[error("bundle files are unavailable")]
    Unavailable,
    #[error("bundle failed validation")]
    Rejected,
}

/// Keeps the verified files available until the bridge session is dropped.
pub struct BundleLease {
    _guard: Box<dyn Send + Sync>,
}

impl BundleLease {
    pub fn new(guard: impl Send + Sync + 'static) -> Self {
        Self {
            _guard: Box::new(guard),
        }
    }
}

impl std::fmt::Debug for BundleLease {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("BundleLease")
            .finish_non_exhaustive()
    }
}

pub struct DeliveredBundle {
    pub manifest: BundleManifest,
    pub root: PathBuf,
    pub files: Vec<BundleFile>,
    pub lease: BundleLease,
}

/// A previously verified good bundle returned from local cache along with its
/// actual verified digest and plugin version.
pub struct PreviousGoodBundle {
    pub delivered: DeliveredBundle,
    pub sha256: String,
    pub plugin_version: String,
}

/// A trusted host verifies the archive against the catalog before returning it.
#[async_trait::async_trait]
pub trait BundleDelivery: Send + Sync {
    async fn open(
        &self,
        declaration: &WebBundleDecl,
    ) -> Result<DeliveredBundle, BundleDeliveryError>;

    async fn prefetch(&self, declaration: &WebBundleDecl) -> Result<bool, BundleDeliveryError>;

    fn mark_referenced(&self, digests: &BTreeSet<String>);

    /// Try opening from the verified local cache without network I/O.
    /// Returns `None` on cache miss (or after purging a corrupted cache entry).
    fn open_cached(
        &self,
        _declaration: &WebBundleDecl,
    ) -> Option<Result<DeliveredBundle, BundleDeliveryError>> {
        None
    }

    /// Record a successfully opened bundle for `(plugin_id, bundle_id)` slot
    /// tracking so the prior good digest and version can be retained across updates.
    fn record_slot_opened(
        &self,
        _plugin_id: &str,
        _bundle_id: &str,
        _plugin_version: &str,
        _sha256: &str,
    ) {
    }

    /// Open a previously verified good cached bundle for `(plugin_id, bundle_id)`
    /// other than `exclude_sha256`, allowing instant open while a new bundle
    /// downloads in the background. Must only return when a verified
    /// `plugin_version` was recorded for that cached digest.
    fn open_previous_good(
        &self,
        _plugin_id: &str,
        _bundle_id: &str,
        _exclude_sha256: &str,
    ) -> Option<PreviousGoodBundle> {
        None
    }
}
