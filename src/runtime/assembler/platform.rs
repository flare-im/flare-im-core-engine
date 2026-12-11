//! Select platform-owned adapters at the composition root.

use std::sync::Arc;

use crate::domain::IMMessage;
use crate::domain::media::port::{MediaProcessor, MediaServiceAdapter, MediaUploader};
use crate::error::Result;
use crate::infrastructure::platform::media::UploadOnlyMediaService;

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
