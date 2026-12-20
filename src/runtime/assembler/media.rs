use std::sync::Arc;

use super::EngineAssembly;
use crate::domain::media::port::MediaServiceAdapter;
use crate::infrastructure::platform::media::MediaService;
use crate::infrastructure::transport::{HttpClient, HttpRequestContext};
use crate::runtime::media::cache_watch::CacheWatchApi;

pub(super) fn assemble_media(
    wired: &EngineAssembly,
    core_http: &HttpClient,
    http_request_context: &Arc<HttpRequestContext>,
) -> (Arc<dyn MediaServiceAdapter>, CacheWatchApi) {
    if let Some(service) = &wired.media_service {
        return (service.clone(), CacheWatchApi::new(None));
    }
    let store_ref = wired.engine.stores();
    let media_http_client = core_http
        .for_media()
        .with_request_context(Arc::clone(http_request_context))
        .with_core_bearer();
    #[cfg(not(target_arch = "wasm32"))]
    let watches = store_ref.media_cache_store.as_ref().map(|store| {
        Arc::new(crate::runtime::media::cache_watch::CacheWatches::new(
            media_http_client.clone(),
            store.clone(),
        ))
    });
    #[cfg(target_arch = "wasm32")]
    let watches = None;
    let service = MediaService::new(
        #[cfg(not(target_arch = "wasm32"))]
        crate::runtime::executor::try_spawn_native_task,
        media_http_client,
        wired.current_user_id.clone(),
        store_ref.upload_manifest_store.clone(),
        store_ref.media_cache_store.clone(),
        store_ref.media_cache_admin.clone(),
        store_ref.user_file_download_store.clone(),
        #[cfg(target_arch = "wasm32")]
        store_ref.sent_picture_cache.clone(),
    );
    #[cfg(not(target_arch = "wasm32"))]
    let service = if let Some(watches) = &watches {
        let watches = Arc::downgrade(watches);
        service.on_cache_write(move |entry| {
            if let Some(watches) = watches.upgrade() {
                watches.written(entry);
            }
        })
    } else {
        service
    };
    (Arc::new(service), CacheWatchApi::new(watches))
}
