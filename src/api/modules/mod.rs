//! 消息与会话 **Facade**：对应用层引擎与构建器的稳定调用面。
//!
//! 由 [`crate::api::IMClient`] 在连接后持有；事件订阅为 `IMClient::on_*`（见 [`crate::api::events`]，委托 [`crate::events::EventBus`]）。

mod capability;
mod conversation;
mod media;
mod message;
mod message_build;
mod page_command;
mod plugin_command;
// Presence goes through the Core API gateway on every target: the Online
// service is internal and only accepts gateway-signed context.
#[path = "presence/http.rs"]
mod presence;
#[path = "presence/wire.rs"]
mod presence_wire;
mod view;

pub use crate::extension::capability::CapabilityDispatchResult;
pub use crate::extension::capability::ui::PluginComposerAction;
pub(crate) use capability::TenantNotices;
pub(crate) use capability::host_profile::{AppIdentity, PluginHostSlot};
pub use capability::{
    CapabilityApi, CapabilityConsentPrompt, CapabilityDescriptorDto, CapabilityHostAnswer,
    CapabilityHostRequests, CapturedFile, ConfirmationDriver, ConfirmationExchange,
    ConfirmationStep, ConsentDecision, DocumentCapturePrompt, FilePickPrompt, LocationFix,
    LocationPrompt, PaymentConfirmationError, PaymentConfirmationPrompt, PaymentSettled,
    PluginCapabilityHost, PluginFileUploadPage, PluginFileUploadRequest, manifest_major,
};
pub use conversation::ConversationApi;
pub use media::{
    FileDownloadProgress, FileDownloadProgressCallback, MediaApi, MessageMediaReference,
    UploadPhase, UploadProgress, UploadProgressCallback,
};
pub use message::{EditRichDocRequest, MessageApi};
pub use message_build::{
    CreateLocationRequest, CreateRichDocRequest, CreateStickerRequest, MessageBuildApi,
};
pub use presence::{ConnectionQualityDto, DevicePresenceDto, PresenceApi, UserPresenceDto};
pub use view::ViewApi;
