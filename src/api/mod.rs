//! Stable client entry points for the device and its prepared account.

mod connection;
pub(crate) mod content;
mod conversation;
pub mod events;
mod host;
pub mod im_client;
mod media;
mod message;
mod notification;
mod people;
mod presence;
pub(crate) mod session;
pub(crate) mod storage;
mod view;

pub use crate::domain::config::{
    CoreEndpoints, EndpointUpdate, RouteCredential, SdkAppConfig, SdkAuthConfig,
    SdkResourceProfile, SdkRuntimeResources, ServiceRoute,
};
pub use crate::domain::{
    MediaAccessUrl, MediaCacheEntryVo, MediaCacheStatsVo, MediaResolvedAccess, UploadOptions,
    UploadedMedia,
};
pub use crate::extension::capability::CapabilityDispatchResult;
pub use crate::extension::{
    ExtensionLifecycle, ExtensionLifecycleContext, ExtensionRegistry, ExtensionSlots, SdkExtension,
};
pub use connection::{NetworkChangeEvent, ServerClockEstimate, connect_platform};
pub use content::{ImageGroupBuildItem, MediaSource, MessageBuildApi};
pub use conversation::ConversationApi;
pub use flare_im_transport::{HeartbeatAppState, TlsConfig};
pub use im_client::{IMClient, IMClientBuilder, SdkConfig, SdkConfigBuilder};
pub use media::{
    FileDownloadProgress, FileDownloadProgressCallback, MediaApi, UploadPhase, UploadProgress,
    UploadProgressCallback,
};
pub use message::{
    CreateLocationRequest, CreateRichDocRequest, CreateStickerRequest, EditRichDocRequest,
    MessageApi,
};
pub use session::ConnectedApis;
pub use session::HostTokenBroker;
pub use session::{CapabilityApi, CapabilityDescriptorDto, PluginCapabilityHost};
pub use session::{
    LoginDbKind, RuntimeHealthSnapshot, SdkConfigOverlay, default_sdk_data_root,
    dev_data_dir_relative_to_cwd, merge_sdk_config, parse_data_url_to_path, resolve_connect_token,
    resolve_sdk_data_root, sanitize_user_id_for_dir,
};

pub(crate) mod handles {
    pub use super::content::{ImageGroupBuildItem, MediaSource, MessageBuildApi};
    pub use super::session::{
        CapabilityApi, CapabilityConsentPrompt, CapabilityDescriptorDto, CapabilityHostAnswer,
        CapabilityHostRequests, CapturedFile, ConfirmationDriver, ConfirmationExchange,
        ConfirmationStep, ConsentDecision, DocumentCapturePrompt, FilePickPrompt, LocationFix,
        LocationPrompt, PaymentConfirmationError, PaymentConfirmationPrompt, PaymentSettled,
        PluginCapabilityHost, PluginFileUploadPage, PluginFileUploadRequest, manifest_major,
    };
    pub use super::{conversation::*, media::*, message::*, presence::*, view::*};
    pub use crate::extension::capability::CapabilityDispatchResult;
    pub use crate::extension::capability::ui::PluginComposerAction;
}
