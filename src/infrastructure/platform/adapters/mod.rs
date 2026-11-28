//! Platform adapters.
//!
//! Core IM behavior lives in `domain`, `application`, and `runtime`.
//! Platform differences are isolated here and behind `ports`.

pub mod media;
mod platform;
pub mod storage;

use crate::infrastructure::platform::runtime::PlatformKind;

pub use media::{MediaAdapterProfile, MediaSourceSupport, UploadOnlyMediaService};
pub use platform::{AdapterPlatform, AdapterProvisioning};
pub use storage::StorageAdapterProfile;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PlatformAdapterProfile {
    pub platform: PlatformKind,
    pub adapter_platform: AdapterPlatform,
    pub media: MediaAdapterProfile,
    pub storage: StorageAdapterProfile,
}

impl PlatformAdapterProfile {
    pub fn for_platform(platform: PlatformKind) -> Self {
        let adapter_platform = AdapterPlatform::from_runtime(platform);
        Self {
            platform,
            adapter_platform,
            media: MediaAdapterProfile::for_platform(adapter_platform),
            storage: StorageAdapterProfile::for_platform(adapter_platform),
        }
    }

    pub fn requires_host_media_adapter(&self) -> bool {
        self.media.requires_host_adapter()
    }

    pub fn requires_host_storage_adapter(&self) -> bool {
        self.storage.requires_host_adapter()
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/infrastructure/platform/adapters/mod/tests.rs"]
mod tests;
