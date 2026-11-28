//! Select platform-owned adapters at the composition root.

use std::sync::Arc;

use flare_access_contract::ParsedUrl;

use crate::domain::media::port::{MediaProcessorPort, MediaServicePort, MediaUploaderPort};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::infrastructure::platform::media::UploadOnlyMediaService;
use crate::infrastructure::transport::HttpClient;
use crate::runtime::assembler::device_config::SdkConfig;

#[derive(Clone)]
pub(crate) enum MediaAdapter {
    Service(Arc<dyn MediaServicePort>),
    Upload {
        uploader: Arc<dyn MediaUploaderPort>,
        processor: Option<Arc<dyn MediaProcessorPort>>,
    },
}

impl MediaAdapter {
    pub(super) fn into_service(self) -> Arc<dyn MediaServicePort> {
        match self {
            Self::Service(service) => service,
            Self::Upload {
                uploader,
                processor,
            } => match processor {
                Some(processor) => {
                    Arc::new(UploadOnlyMediaService::with_processor(uploader, processor))
                }
                None => Arc::new(UploadOnlyMediaService::new(uploader)),
            },
        }
    }
}

pub(crate) fn plugin_file_client(
    origin: &str,
    config: &SdkConfig,
    environment: Option<&str>,
) -> Result<HttpClient> {
    let cleartext = matches!(environment, Some("development" | "dev"));
    let url = ParsedUrl::parse(origin.trim())
        .ok()
        .filter(|url| {
            (url.scheme() == "https" || cleartext && url.scheme() == "http")
                && url.query().is_none()
                && url.fragment().is_none()
        })
        .ok_or_else(|| {
            CoreSdkError::localized(
                ErrorCode::ConfigurationError,
                "plugin file origin requires a valid HTTP(S) base URL; HTTP requires development",
            )
        })?;
    #[cfg(not(target_arch = "wasm32"))]
    let http = HttpClient::with_tls(url.to_string(), config.core_tls_config());
    #[cfg(target_arch = "wasm32")]
    let http = {
        let _ = config;
        HttpClient::new(url.to_string())
    };
    Ok(http)
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn start_media_cache_fill(
    fill: crate::infrastructure::platform::media::MediaCacheFill,
) -> Option<tokio::task::JoinHandle<()>> {
    crate::runtime::executor::try_spawn_current_task(fill.run())
}
