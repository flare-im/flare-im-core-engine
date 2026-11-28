use super::*;
use crate::infrastructure::platform::runtime::{PlatformKind, StorageKind};

#[test]
fn web_requires_host_media_and_storage_adapters() {
    let profile = PlatformAdapterProfile::for_platform(PlatformKind::Web);

    assert_eq!(profile.adapter_platform, AdapterPlatform::Web);
    assert!(profile.requires_host_media_adapter());
    assert!(profile.requires_host_storage_adapter());
    assert_eq!(profile.storage.preferred_kind, StorageKind::IndexedDb);
}

#[test]
fn flutter_uses_native_adapter_family_with_builtin_storage_and_media() {
    let profile = PlatformAdapterProfile::for_platform(PlatformKind::Flutter);

    assert_eq!(profile.adapter_platform, AdapterPlatform::Flutter);
    assert!(!profile.requires_host_media_adapter());
    assert!(!profile.requires_host_storage_adapter());
    assert_eq!(profile.storage.preferred_kind, StorageKind::Sqlite);
}

#[test]
fn harmony_runtimes_share_one_adapter_family() {
    let arkts = PlatformAdapterProfile::for_platform(PlatformKind::HarmonyArkTs);
    let cangjie = PlatformAdapterProfile::for_platform(PlatformKind::HarmonyCangjie);

    assert_eq!(arkts.adapter_platform, AdapterPlatform::Harmony);
    assert_eq!(cangjie.adapter_platform, AdapterPlatform::Harmony);
    assert_eq!(arkts.media.sources, cangjie.media.sources);
    assert_eq!(arkts.storage.preferred_kind, cangjie.storage.preferred_kind);
}
