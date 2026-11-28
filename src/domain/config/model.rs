//! Platform and storage configuration values.

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlatformKind {
    Web,
    Android,
    Ios,
    HarmonyArkTs,
    HarmonyCangjie,
    ReactNative,
    UniApp,
    Electron,
    Tauri,
    Flutter,
    Native,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageKind {
    Memory,
    Sqlite,
    IndexedDb,
    Custom,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StorageEncryptionConfig {
    pub enabled: bool,
    pub key_namespace: Option<String>,
    pub key_name: Option<String>,
}

impl StorageEncryptionConfig {
    pub fn disabled() -> Self {
        Self::default()
    }

    pub fn required() -> Self {
        Self {
            enabled: true,
            ..Self::default()
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StorageConfig {
    pub kind: StorageKind,
    pub namespace: String,
    pub tenant_id: String,
    pub user_id: String,
    pub path: Option<String>,
    #[serde(default)]
    pub encryption: StorageEncryptionConfig,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaRuntimeKind {
    Web,
    Native,
    Harmony,
    Custom,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MediaRuntimeConfig {
    pub kind: MediaRuntimeKind,
    pub cache_namespace: Option<String>,
}
