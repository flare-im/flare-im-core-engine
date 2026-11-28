//! Runtime assembly.
//!
//! A runtime selects platform adapters and injects them into the stable core.
//! The public IM APIs remain stable; only runtime assembly changes by platform.

use async_trait::async_trait;
use std::sync::Arc;

mod native;

pub use native::NativeRuntimeAssembler;

use super::device_config::SocketTransport;
pub use crate::domain::config::model::platform::{
    MediaRuntimeConfig, MediaRuntimeKind, PlatformKind, StorageConfig, StorageEncryptionConfig,
    StorageKind,
};
use crate::domain::link::port::Clock;
use crate::domain::media::port::{MediaProcessorPort, MediaServicePort, MediaUploaderPort};
use crate::domain::session::port::TaskSpawner;
use crate::error::Result;
use crate::extension::storage::StoreProvider;
use crate::infrastructure::platform::ports::crypto::CryptoPort;
use crate::runtime::assembler::device_config::SdkConfig;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RuntimeConfig {
    pub platform: PlatformKind,
    pub sdk: SdkConfig,
    pub storage: StorageConfig,
    pub media: MediaRuntimeConfig,
}

pub struct RuntimeComponents {
    pub stores: StoreProvider,
    pub transport: SocketTransport,
    pub clock: Option<Arc<dyn Clock>>,
    pub spawner: Option<Arc<dyn TaskSpawner>>,
    pub media_service: Option<Arc<dyn MediaServicePort>>,
    pub media_processor: Option<Arc<dyn MediaProcessorPort>>,
    pub media_uploader: Option<Arc<dyn MediaUploaderPort>>,
    pub crypto: Option<Arc<dyn CryptoPort>>,
}

impl RuntimeComponents {
    pub fn native_default(config: SdkConfig, stores: StoreProvider) -> Self {
        Self {
            transport: SocketTransport::new(config),
            stores,
            clock: None,
            spawner: None,
            media_service: None,
            media_processor: None,
            media_uploader: None,
            crypto: None,
        }
    }

    pub fn with_media_service(mut self, media_service: Arc<dyn MediaServicePort>) -> Self {
        self.media_service = Some(media_service);
        self
    }

    pub fn with_media_uploader(mut self, media_uploader: Arc<dyn MediaUploaderPort>) -> Self {
        self.media_uploader = Some(media_uploader);
        self
    }

    pub fn with_media_processor(mut self, media_processor: Arc<dyn MediaProcessorPort>) -> Self {
        self.media_processor = Some(media_processor);
        self
    }
}

#[async_trait]
pub trait RuntimeAssembler: Send + Sync {
    async fn assemble(&self, config: RuntimeConfig) -> Result<RuntimeComponents>;
}

#[cfg(test)]
#[path = "../../../../tests/unit/runtime/assembler/platform/mod/tests.rs"]
mod tests;
