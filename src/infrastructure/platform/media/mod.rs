//! Media adapters.
//!
//! Native platforms upload filesystem paths through `NativeFileMediaService`.
//! Web, React Native, and uni-app provide File/Blob/URI upload through their
//! host adapter and should inject a `MediaUploader`.

mod access_memo;
#[cfg(any(target_arch = "wasm32", test))]
mod browser_uploads;
pub(crate) mod duration;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod image_variants;
#[cfg(not(target_arch = "wasm32"))]
mod native_download;
#[cfg(not(target_arch = "wasm32"))]
mod native_file_service;
mod profile;
mod upload_only;
mod upload_shared;
#[cfg(any(target_arch = "wasm32", test))]
mod web_file_range;
#[cfg(target_arch = "wasm32")]
mod web_http_service;
#[cfg(target_arch = "wasm32")]
mod web_sent_cache;

#[cfg(not(target_arch = "wasm32"))]
pub use crate::infrastructure::platform::media::native_file_service::MediaService;
#[cfg(not(target_arch = "wasm32"))]
pub use crate::infrastructure::platform::media::native_file_service::MediaService as NativeFileMediaService;
pub use crate::infrastructure::platform::media::profile::{
    MediaAdapterProfile, MediaSourceSupport,
};
pub use crate::infrastructure::platform::media::upload_only::UploadOnlyMediaService;
#[cfg(target_arch = "wasm32")]
pub use crate::infrastructure::platform::media::web_http_service::MediaService;
#[cfg(target_arch = "wasm32")]
pub use crate::infrastructure::platform::media::web_http_service::MediaService as WebMediaService;

pub(crate) mod probe;
