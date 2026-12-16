//! Device configuration and host extension registration.

use std::path::PathBuf;
use std::sync::Arc;

use super::{IMClient, PluginCapabilityHost, SdkConfigOverlay};
use crate::application::commands::notification::NotificationHandlerRegistry;
use crate::domain::config::port::ServiceHttp;
use crate::error::Result;
use crate::extension::capability::CapabilityDispatchResult;
use crate::extension::{ExtensionContext, ExtensionRuntime, SdkExtension};
use serde_json::Value;

impl IMClient {
    /// This client's state of type `T`, created with `init` on first use and shared by
    /// every clone of the client. Extensions keep their per-client state here.
    pub fn extension_state<T: std::any::Any + Send + Sync>(
        &self,
        init: impl FnOnce() -> T,
    ) -> Arc<T> {
        self.runtime.extension_state(init)
    }

    /// All extension state of this client, as the bindings hand it to extension dispatchers.
    pub fn extension_slots(&self) -> crate::extension::ExtensionSlots {
        self.runtime.extension_slots()
    }

    /// 应用前后台（true 为前台），宿主经 `lifecycle.set_app_state` 报来；没报过时为前台。
    /// 扩展据此决定只在前台做的事（如活动轮询）：`changed().await` 等下一次变化，
    /// 不用再让宿主把前后台另传一遍。
    pub fn app_foreground(&self) -> tokio::sync::watch::Receiver<bool> {
        self.runtime.app_foreground()
    }

    /// Trust the current base of a host-selected service route for plugin private files.
    /// The base is resolved at transfer time so address group changes take effect immediately.
    pub fn set_plugin_file_route(&self, service_http: ServiceHttp, route_id: &str) -> Result<()> {
        self.runtime.set_plugin_file_route(service_http, route_id)
    }

    /// The base URL currently trusted for plugin private files, if configured and resolvable.
    pub async fn plugin_file_origin(&self) -> Option<String> {
        self.runtime
            .plugin_host_slot()
            .await
            .file_http()
            .map(|(_, base)| base)
    }

    /// Install native bundle delivery for this client before opening a session.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn install_bundle_delivery(
        &self,
        delivery: Arc<dyn crate::extension::capability::bundle::provider::BundleDelivery>,
    ) -> Result<()> {
        self.runtime.install_bundle_delivery(delivery).await
    }

    /// 绑定 / 读取本客户端 CONNECT 时上报的设备标识。
    ///
    /// **契约**：该值必须与登录时签进 `im_connect_token` 的 `device_id` 一致——网关在两侧
    /// 都非空且不相等时直接拒绝连接（设备绑定校验）。组合入口（如IM SDK 的
    /// `FlareAppClient`）应在登录**之前**用本方法确定唯一值，再把同一个值同时用于业务层登录
    /// 与本连接，避免两处各自取值而漂移。
    ///
    /// - 传 `Some` 非空值：写入配置并回显（须在 [`Self::login`] / 建连之前调用）；
    /// - 传 `None` 或空值：只读，返回当前已配置值；未配置则返回 `None`，届时连接会回退到
    ///   进程级临时标识（跨重启会变，token 绑定与多端互踢不可用，见 `SdkConfig::effective_device_id`）。
    pub async fn bind_device_id(&self, device_id: Option<String>) -> Option<String> {
        self.runtime.bind_device_id(device_id).await
    }

    /// 返回当前配置的 SDK 数据根目录（未传 `dataUrl` 时为 SDK 默认系统数据目录）。
    pub async fn data_root(&self) -> Option<PathBuf> {
        self.runtime.data_root().await
    }

    /// 基于数据根目录解析一个子路径并确保父目录存在。
    ///
    /// 常用于上层保存附件、缓存或导出文件。若尚未 `init`，会使用 SDK 默认系统数据目录。
    pub async fn resolve_data_subpath(
        &self,
        relative: impl AsRef<std::path::Path>,
    ) -> Result<PathBuf> {
        self.runtime.resolve_data_subpath(relative).await
    }

    /// 返回当前生效的 `(environment, sdkConfig)` 快照。
    pub async fn config_snapshot(&self) -> (Option<String>, Option<SdkConfigOverlay>) {
        self.runtime.config_snapshot().await
    }

    /// Installs `extension` on a client made with [`IMClient::new`] (the path the C, Tauri and
    /// WASM bindings take), validated as [`crate::runtime::session::IMClientBuilder::add_extension`]
    /// validates it. It joins every session prepared after this call: install it before the
    /// first `prepare` / `login`; a session already open keeps the extensions it started with.
    pub async fn add_extension(
        &self,
        extension: impl crate::extension::SdkExtension + 'static,
    ) -> Result<()> {
        self.runtime.add_extension(extension).await
    }

    /// A slow extension can recover from its checkpoint without stalling apply or ACK.
    pub async fn subscribe_committed_inbound(
        &self,
        namespace: &str,
    ) -> Result<crate::extension::committed::CommitSubscription> {
        self.runtime.subscribe_committed_inbound(namespace).await
    }

    /// The composition root hands only the resulting handle to an extension.
    pub async fn open_extension_partition(
        &self,
        namespace: &str,
        partition: String,
        schema: crate::extension::records::RecordSchema,
        access: crate::extension::records::RecordAccess,
        backend: Arc<dyn crate::extension::records::RecordBackend>,
    ) -> Result<crate::extension::records::ExtensionPartition> {
        self.runtime
            .open_extension_partition(namespace, partition, schema, access, backend)
            .await
    }

    /// Uninstall an extension's records for the current account, on `backend` and on the
    /// account's own backend that holds its declared partitions. Its grant is revoked
    /// first and admitted writes drain, so no handle can write while rows are removed.
    pub async fn purge_extension_records(
        &self,
        namespace: &str,
        backend: Arc<dyn crate::extension::records::RecordBackend>,
    ) -> Result<()> {
        self.runtime
            .purge_extension_records(namespace, backend)
            .await
    }

    /// 获取扩展运行时快照。
    pub fn extension_runtime(&self) -> Result<Arc<ExtensionRuntime>> {
        self.runtime.extension_runtime()
    }

    /// 按扩展 namespace 授权的上下文：停用后写入被拒，停用会等已放行的写入完成。
    /// The context carries [`ExtensionContext::http`] bound to the `namespace` route.
    pub async fn extension_context_for(&self, namespace: &str) -> Result<ExtensionContext> {
        self.runtime.extension_context_for(namespace).await
    }

    /// 经注册表派发扩展能力（等价于 `capability_registry()?.invoke(...).await`）。
    pub async fn invoke_capability(
        &self,
        capability_id: &str,
        payload: Value,
        conversation_id: Option<&str>,
        app_id: Option<&str>,
    ) -> Result<CapabilityDispatchResult> {
        self.runtime
            .invoke_capability(capability_id, payload, conversation_id, app_id)
            .await
    }

    pub async fn notification_handlers(&self) -> Result<Arc<NotificationHandlerRegistry>> {
        self.runtime.notification_handlers().await
    }

    /// `plugin.capability_complete`: `{requestId, result}`, the host's answer
    /// to a `plugin.capability_request` event (the result shapes are on
    /// [`EventCapabilityHost`]). Refused with
    /// `sdk.plugin.capability_request_unknown` when that request is no
    /// longer waiting (answered, timed out, or its session ended).
    pub async fn complete_plugin_capability_request(&self, request: Value) -> Result<()> {
        self.runtime
            .complete_plugin_capability_request(request)
            .await
    }

    /// Read the bytes of a pending protected viewer request for the host.
    pub async fn read_plugin_protected_file(&self, request: Value) -> Result<Value> {
        self.runtime.read_plugin_protected_file(request).await
    }

    /// Install the host's picture transcoder (a Web page's browser codecs) before login: every
    /// session from then on sends pictures through it; a running one keeps the one it began
    /// with. `None` removes it (native goes back to the built-in one, Web sends pictures as picked).
    pub async fn set_media_transcoder(
        &self,
        transcoder: Option<Arc<dyn crate::domain::media::port::MediaTranscoder>>,
    ) {
        self.runtime.set_media_transcoder(transcoder).await
    }

    /// Install a Rust host for plugin capabilities instead of the
    /// `plugin.capability_request` events (`None` goes back to the events).
    /// It lasts across sessions, like the host profile.
    pub async fn set_plugin_capability_host(&self, host: Option<Arc<dyn PluginCapabilityHost>>) {
        self.runtime.set_plugin_capability_host(host).await
    }

    /// `plugin.set_host_profile`: `{platform, kitVocabulary, nativeAllowlist?,
    /// bundleRuntime?}`. Declares what the host renders plugin views with:
    /// the kit's `PLUGIN_UI_VOCABULARY`, the native capabilities the app
    /// allows and its web bundle runtime. Call it after `init`, before or
    /// after login; it lasts until the next call. A different profile drops
    /// the catalog read in flight and announces the cards presented lately
    /// again, so hosts present them against what the new profile selects.
    /// Until a host calls it, plugin views are read with vocabulary version 1
    /// and no native capability.
    pub async fn set_plugin_host_profile(&self, request: Value) -> Result<()> {
        self.runtime.set_plugin_host_profile(request).await
    }
}
