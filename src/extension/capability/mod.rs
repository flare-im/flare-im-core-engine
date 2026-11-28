//! SDK 侧 **扩展能力** 框架。
//!
//! ## 调用方式
//!
//! 1. **直连 gRPC**（不经过注册表）：[`crate::runtime::extension::host::capability::CapabilityApi`] — `dispatch`。
//! 2. **经插件注册表**（与 `SdkCapabilityPlugin` 对齐）：[`SdkCapabilityRegistry::invoke`] 或 [`crate::runtime::session::IMClient::invoke_capability`]。
//!
//! 插件下行实时包与目录变更通知以类型化事件 [`crate::events::PluginEvent`] 交给宿主。

pub mod bundle;
mod dispatch_result;
mod manifest;
mod plugin;
/// Localized keys of plugin call failures.
pub mod plugin_errors;
/// L3 web bundles: delivery interface, bridge broker, storage and events.
pub(crate) mod port;
pub(crate) mod posted;
mod registry;
/// Shared safe data-only UI evaluation; every binding uses the same contract.
pub mod ui;
/// Plugin pages: request parsing, source paging and page actions.
pub(crate) mod ui_page;
pub use flare_im_plugin_protocol::ui as ui_contract;

pub use dispatch_result::CapabilityDispatchResult;
pub use manifest::{
    SdkPluginEventManifest, SdkPluginManifest, SdkPluginOperationManifest,
    SdkPluginPermissionManifest, SdkPluginUiKitManifest,
};
pub use plugin::SdkCapabilityPlugin;
pub use registry::SdkCapabilityRegistry;
