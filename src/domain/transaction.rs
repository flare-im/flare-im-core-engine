//! Account storage and atomic-commit contracts.

use crate::domain::{
    ConversationParticipantStore, ConversationStore, MediaCacheInvalidator, MediaCacheStore,
    MessageStore, PendingSendReader, PendingSendWriter, SyncCursorStore, TimelineCoverageStore,
    UserReader, UserWriter,
};
use std::fmt;
use std::sync::Arc;

use crate::error::{CoreSdkError, ErrorCode, Result};

/// The account's core storage ports. Extension persistence is wired separately.
#[derive(Clone)]
pub(crate) struct StorePorts {
    pub messages: Arc<dyn MessageStore>,
    pub conversations: Arc<dyn ConversationStore>,
    pub conversation_participants: Option<Arc<dyn ConversationParticipantStore>>,
    pub cursors: Arc<dyn SyncCursorStore>,
    pub timeline_coverage: Arc<dyn TimelineCoverageStore>,
    pub user_profiles_reader: Option<Arc<dyn UserReader>>,
    pub user_profiles_writer: Option<Arc<dyn UserWriter>>,
    pub media_cache_store: Option<Arc<dyn MediaCacheStore>>,
    /// Dropping a recalled or deleted message's files from this device.
    pub media_cache_invalidation: Option<Arc<dyn MediaCacheInvalidator>>,
}

pub(crate) fn require_reliable_outbox(outgoing: bool, reader: bool, writer: bool) -> Result<()> {
    if !outgoing || !reader || !writer {
        return Err(CoreSdkError::localized(
            ErrorCode::ConfigurationError,
            "account backend requires an atomic outgoing store and both outbox ports",
        ));
    }
    Ok(())
}

pub(crate) fn pending_sends(
    reader: &Option<Arc<dyn PendingSendReader>>,
    writer: &Option<Arc<dyn PendingSendWriter>>,
) -> Option<(Arc<dyn PendingSendReader>, Arc<dyn PendingSendWriter>)> {
    Some((reader.as_ref()?.clone(), writer.as_ref()?.clone()))
}

/// AES-256/SQLCipher local database key size used by the SDK.
pub const LOCAL_DATABASE_KEY_BYTES: usize = 32;

/// Stable key descriptor used when asking a platform secure store for a secret.
///
/// The descriptor deliberately carries only routing metadata. The key material
/// itself is returned as [`SecureSecret`] and must never be logged or serialized.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct SecureKeyDescriptor {
    namespace: String,
    app_id: String,
    user_id: String,
    purpose: String,
}

impl fmt::Debug for SecureKeyDescriptor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecureKeyDescriptor")
            .field("namespace", &self.namespace)
            .field("app_id", &self.app_id)
            .field("user_id", &self.user_id)
            .field("purpose", &self.purpose)
            .finish()
    }
}

impl SecureKeyDescriptor {
    pub fn new(
        namespace: impl Into<String>,
        app_id: impl Into<String>,
        user_id: impl Into<String>,
        purpose: impl Into<String>,
    ) -> Self {
        Self {
            namespace: normalized_segment(namespace.into(), "flare-im-core-sdk"),
            app_id: normalized_segment(app_id.into(), "0"),
            user_id: normalized_segment(user_id.into(), "unknown"),
            purpose: normalized_segment(purpose.into(), "local_database.v1"),
        }
    }

    pub fn local_database(
        namespace: impl Into<String>,
        app_id: impl Into<String>,
        user_id: impl Into<String>,
    ) -> Self {
        Self::new(namespace, app_id, user_id, "local_database.v1")
    }

    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    pub fn app_id(&self) -> &str {
        &self.app_id
    }

    pub fn user_id(&self) -> &str {
        &self.user_id
    }

    pub fn purpose(&self) -> &str {
        &self.purpose
    }

    /// A stable, platform-safe lookup key for Keychain/Keystore/DPAPI
    /// adapters that prefer a single string identifier.
    pub fn storage_key(&self) -> String {
        format!(
            "{}:{}:{}:{}",
            sanitize_key_segment(&self.namespace),
            sanitize_key_segment(&self.app_id),
            sanitize_key_segment(&self.user_id),
            sanitize_key_segment(&self.purpose)
        )
    }
}

/// Redacted secret material returned by [`SecureKeyStore`].
#[derive(Clone, PartialEq, Eq)]
pub struct SecureSecret {
    bytes: Vec<u8>,
}

impl fmt::Debug for SecureSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecureSecret")
            .field("len", &self.bytes.len())
            .field("bytes", &"<redacted>")
            .finish()
    }
}

impl SecureSecret {
    pub fn new(bytes: Vec<u8>) -> Result<Self> {
        if bytes.is_empty() {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "secure secret must not be empty",
            ));
        }
        Ok(Self { bytes })
    }

    pub fn expose_secret(&self) -> &[u8] {
        &self.bytes
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }
}

/// Platform secure key store SPI.
///
/// Native adapters should back this with Android Keystore, iOS/macOS Keychain,
/// Windows DPAPI/Credential Locker, or an equivalent host-protected secret
/// store. The Rust core only owns key lifecycle policy; it does not persist
/// plaintext database keys itself.
#[async_trait::async_trait]
pub trait SecureKeyStore: Send + Sync {
    async fn get_secret(&self, descriptor: &SecureKeyDescriptor) -> Result<Option<SecureSecret>>;

    async fn put_secret(
        &self,
        descriptor: &SecureKeyDescriptor,
        secret: SecureSecret,
    ) -> Result<()>;

    async fn delete_secret(&self, descriptor: &SecureKeyDescriptor) -> Result<()>;
}

pub fn validate_local_database_key(secret: &SecureSecret) -> Result<()> {
    let len = secret.expose_secret().len();
    if len != LOCAL_DATABASE_KEY_BYTES {
        return Err(CoreSdkError::localized(
            ErrorCode::ConfigurationError,
            format!(
                "local database key must be {} bytes, got {}",
                LOCAL_DATABASE_KEY_BYTES, len
            ),
        ));
    }
    Ok(())
}

fn normalized_segment(value: String, fallback: &str) -> String {
    let value = value.trim();
    if value.is_empty() {
        fallback.to_string()
    } else {
        value.to_string()
    }
}

fn sanitize_key_segment(value: &str) -> String {
    value
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
                ch
            } else {
                '_'
            }
        })
        .collect()
}
