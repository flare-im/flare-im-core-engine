//! Platform and storage configuration values.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageConfig {
    pub kind: StorageKind,
    pub namespace: String,
    pub tenant_id: String,
    pub user_id: String,
    pub path: Option<String>,
    pub encryption: StorageEncryptionConfig,
}

#[cfg(test)]
#[path = "../../../../tests/unit/domain/config/model/platform/tests.rs"]
mod tests;
