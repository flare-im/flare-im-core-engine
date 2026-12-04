//! Platform adapters selected by the engine composition root.

pub(crate) mod files;
pub mod media;
pub mod storage;
#[cfg(target_arch = "wasm32")]
pub(crate) mod web_global;

use crate::domain::config::model::platform::PlatformKind;

pub use crate::infrastructure::platform::media::{
    MediaAdapterProfile, MediaSourceSupport, UploadOnlyMediaService,
};
pub use crate::infrastructure::platform::storage::StorageAdapterProfile;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdapterPlatform {
    Web,
    ReactNative,
    UniApp,
    Android,
    Ios,
    Flutter,
    Harmony,
    Native,
}

impl AdapterPlatform {
    pub fn from_runtime(platform: PlatformKind) -> Self {
        match platform {
            PlatformKind::Web => Self::Web,
            PlatformKind::ReactNative => Self::ReactNative,
            PlatformKind::UniApp => Self::UniApp,
            PlatformKind::Android => Self::Android,
            PlatformKind::Ios => Self::Ios,
            PlatformKind::Flutter => Self::Flutter,
            PlatformKind::HarmonyArkTs | PlatformKind::HarmonyCangjie => Self::Harmony,
            PlatformKind::Electron | PlatformKind::Tauri | PlatformKind::Native => Self::Native,
        }
    }
}

impl From<PlatformKind> for AdapterPlatform {
    fn from(platform: PlatformKind) -> Self {
        Self::from_runtime(platform)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdapterProvisioning {
    BuiltIn,
    HostInjected,
}

impl AdapterProvisioning {
    pub fn is_host_injected(self) -> bool {
        matches!(self, Self::HostInjected)
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/infrastructure/platform/mod/tests.rs"]
mod tests;
