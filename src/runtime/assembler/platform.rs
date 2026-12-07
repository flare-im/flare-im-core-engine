//! Select platform-owned adapters at the composition root.

use std::sync::Arc;

use flare_im_core_protocol_grpc_access::ParsedUrl;

use crate::domain::IMMessage;
use crate::domain::media::port::{MediaProcessor, MediaServiceAdapter, MediaUploader};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::infrastructure::platform::media::UploadOnlyMediaService;
use crate::infrastructure::transport::HttpClient;
use crate::runtime::assembler::device_config::SdkConfig;

#[derive(Clone)]
pub(crate) enum MediaAdapter {
    Service(Arc<dyn MediaServiceAdapter>),
    Upload {
        uploader: Arc<dyn MediaUploader>,
        processor: Option<Arc<dyn MediaProcessor>>,
    },
}

pub(crate) fn prepare_local_media_preview(
    mut message: IMMessage,
) -> futures::future::BoxFuture<'static, Result<IMMessage>> {
    Box::pin(async move {
        let prepare = move || {
            crate::application::commands::message::attach_local_media_preview(
                &crate::infrastructure::platform::media::probe::PlatformMediaProbe,
                &mut message,
            );
            Ok(message)
        };
        #[cfg(not(target_arch = "wasm32"))]
        return crate::runtime::executor::run_blocking(prepare).await;
        #[cfg(target_arch = "wasm32")]
        prepare()
    })
}

impl MediaAdapter {
    pub(super) fn into_service(self) -> Arc<dyn MediaServiceAdapter> {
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
