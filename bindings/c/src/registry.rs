//! 句柄注册表 - 使用 DashMap 管理所有对象
//!
//! 所有 Rust 对象通过句柄管理,禁止跨 ABI 传递指针

use dashmap::DashMap;
use flare_im_core_engine::client::IMClient;
use flare_im_core_engine_bindings_runtime::ExtensionSlots;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::error_convert::FLARE_ERR_INVALID_HANDLE;
use crate::session::ImSessionSlot;
use crate::types::FlareHandle;

/// SDK 实例包装
pub struct SdkInstance {
    pub client: IMClient,
    pub runtime: tokio::runtime::Handle,
    pub im_session: ImSessionSlot,
    pub invocations: flare_im_core_engine_bindings_runtime::invocation::InvocationRegistry,
    pub callbacks_enabled: Arc<AtomicBool>,
    /// Extension packs' state for this handle, dropped when the handle is released.
    pub extensions: ExtensionSlots,
}

impl SdkInstance {
    pub async fn message_api(
        &self,
    ) -> flare_im_core_engine::Result<flare_im_core_engine::client::api::MessageApi> {
        self.im_session.message_api(&self.client).await
    }

    pub async fn message_build_api(
        &self,
    ) -> flare_im_core_engine::Result<
        std::sync::Arc<flare_im_core_engine::client::api::MessageBuildApi>,
    > {
        self.im_session.message_build_api(&self.client).await
    }

    pub async fn conversation_api(
        &self,
    ) -> flare_im_core_engine::Result<flare_im_core_engine::client::api::ConversationApi> {
        self.im_session.conversation_api(&self.client).await
    }

    pub async fn media_api(
        &self,
    ) -> flare_im_core_engine::Result<std::sync::Arc<flare_im_core_engine::client::api::MediaApi>>
    {
        self.im_session.media_api(&self.client).await
    }

    pub async fn capability_api(
        &self,
    ) -> flare_im_core_engine::Result<
        std::sync::Arc<flare_im_core_engine::client::api::CapabilityApi>,
    > {
        self.im_session.capability_api(&self.client).await
    }
}

impl SdkInstance {
    /// An instance over `client` on the FFI runtime; `Err` when no runtime can be had.
    pub(crate) fn new(client: IMClient) -> Result<Self, String> {
        Ok(Self {
            client,
            runtime: crate::ffi_runtime::sdk_runtime_handle()?,
            im_session: crate::session::ImSessionSlot::default(),
            invocations: Default::default(),
            callbacks_enabled: Arc::new(AtomicBool::new(true)),
            extensions: ExtensionSlots::default(),
        })
    }
}

/// Registers a handle over a client the caller built, for an extension pack that installs its
/// [`flare_im_core_engine::spi::SdkExtension`] first (`IMClient::new()` then
/// [`IMClient::add_extension`]) and hands the app this handle instead of `flare_sdk_create`.
/// Every Core symbol works on it. Returns 0 when the FFI runtime cannot start.
pub fn register_external_instance(client: IMClient) -> FlareHandle {
    crate::lifecycle::ensure_rustls_crypto_provider();
    match SdkInstance::new(client) {
        Ok(instance) => register_instance(Arc::new(instance)),
        Err(error) => {
            tracing::error!(target: "flare_im_ffi", %error, "failed to register SDK instance");
            0
        }
    }
}

/// The client behind `handle`.
pub fn instance_client(handle: FlareHandle) -> Option<IMClient> {
    retain_instance(handle).map(|instance| instance.client.clone())
}

/// The extension state slots of `handle`: a pack attaches its per-handle state here.
pub fn instance_extensions(handle: FlareHandle) -> Option<ExtensionSlots> {
    retain_instance(handle).map(|instance| instance.extensions.clone())
}

/// 全局句柄 ID 生成器
static NEXT_HANDLE: AtomicU64 = AtomicU64::new(1);

// 全局句柄 → SdkInstance（文档见模块级说明；`lazy_static!` 上无法用 `///` 挂 rustdoc）
lazy_static::lazy_static! {
    static ref HANDLE_REGISTRY: DashMap<u64, Arc<SdkInstance>> = DashMap::new();
}

/// 生成新句柄
#[inline]
pub fn alloc_handle() -> FlareHandle {
    NEXT_HANDLE.fetch_add(1, Ordering::SeqCst)
}

/// 注册实例
#[inline]
pub fn register_instance(instance: Arc<SdkInstance>) -> FlareHandle {
    let handle = alloc_handle();
    HANDLE_REGISTRY.insert(handle, instance);
    handle
}

/// 获取实例 (增加引用计数)
#[inline]
pub fn retain_instance(handle: FlareHandle) -> Option<Arc<SdkInstance>> {
    HANDLE_REGISTRY.get(&handle).map(|v| Arc::clone(v.value()))
}

/// 在 FFI 闭包内解析句柄；无效时返回 `FLARE_ERR_INVALID_HANDLE`（单一出口，便于审计）。
#[inline]
pub fn require_instance(handle: FlareHandle) -> Result<Arc<SdkInstance>, i32> {
    retain_instance(handle).ok_or(FLARE_ERR_INVALID_HANDLE)
}

/// 释放实例 (减少引用计数)
#[inline]
pub fn release_instance(handle: FlareHandle) {
    if let Some((_, instance)) = HANDLE_REGISTRY.remove(&handle) {
        instance.invocations.cancel_pending();
        instance.extensions.clear();
        let client = instance.client.clone();
        instance.runtime.spawn(async move {
            let _ = client.logout().await;
        });
    }
}

/// 释放所有实例（主要用于宿主热重启后的兜底重置）。
#[inline]
pub fn release_all_instances() {
    let handles: Vec<FlareHandle> = HANDLE_REGISTRY.iter().map(|e| *e.key()).collect();
    for h in handles {
        if let Some(instance) = retain_instance(h) {
            // Hot restart invalidates host callback addresses before Rust tasks finish.
            instance.callbacks_enabled.store(false, Ordering::Release);
        }
        release_instance(h);
    }
}
