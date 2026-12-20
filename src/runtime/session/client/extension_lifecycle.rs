use std::sync::Arc;

use crate::error::Result;
use crate::extension::{AccountRecords, ExtensionContext, ExtensionRuntime, LifecycleScope};

use super::ClientRuntime;
use super::link_api::ServiceHttpSnapshot;

impl ClientRuntime {
    /// Installs `extension` on a client made with [`ClientRuntime::new`] (the path the C, Tauri and
    /// WASM bindings take), validated as [`crate::runtime::session::IMClientBuilder::add_extension`]
    /// validates it. It joins every session prepared after this call: install it before the
    /// first `prepare` / `login`; a session already open keeps the extensions it started with.
    pub async fn add_extension(
        &self,
        extension: impl crate::extension::SdkExtension + 'static,
    ) -> Result<()> {
        let mut g = self.device.inner.write().await;
        g.extension_components = g.extension_components.with_extension(extension)?;
        Ok(())
    }

    pub(super) fn extension_lifecycle_snapshot(
        &self,
        g: &super::IMClientInner,
    ) -> Option<(Arc<ExtensionRuntime>, LifecycleScope)> {
        let runtime = g.extension_runtime.clone()?;
        if runtime.lifecycle_count() == 0 {
            return None;
        }
        Some((runtime, self.lifecycle_scope(g)?))
    }

    fn lifecycle_scope(&self, g: &super::IMClientInner) -> Option<LifecycleScope> {
        let engine = g.engine.as_ref()?;
        let session_watch = self.session_end_watch(g.session_generation);
        let media_prefetch = g.apis.as_ref().map(|apis| {
            Arc::new(apis.view_api.engine.clone().for_session(session_watch.clone()))
                as Arc<dyn crate::domain::PublicMediaPrefetch>
        });
        Some(LifecycleScope {
            clock: &crate::runtime::executor::PlatformClock,
            tasks: &crate::runtime::executor::PlatformTasks,
            clear_local_history:
                crate::application::commands::ConversationLocalLifecycle::clear_for_extension,
            stores: engine.stores().store_ports(),
            bus: engine.bus().clone(),
            current_user_id: g.current_user_id.clone(),
            records: Some(AccountRecords {
                backend: engine.stores().extension_records.clone(),
                app: Self::resolve_app_id(g),
                session: Arc::new(session_watch),
            }),
            badge: Some(engine.notify_center().clone()),
            media_prefetch,
        })
    }

    pub(super) async fn finish_extension_login(&self, generation: u64) {
        let Some((runtime, scope)) = ({
            let g = self.device.inner.read().await;
            if g.session_generation != generation {
                return;
            }
            g.extension_runtime.clone().zip(self.lifecycle_scope(&g))
        }) else {
            return;
        };
        if runtime.has_migrations() {
            runtime.run_migrations(&scope).await;
        }
        if let Err(err) = runtime.notify_login(&scope).await {
            tracing::warn!(
                target = "flare_sdk.extension",
                user_id = scope.current_user_id().unwrap_or_default(),
                error = %err,
                "SDK extension login lifecycle failed"
            );
        }
    }

    pub(super) async fn notify_extension_connect_best_effort(&self, generation: u64) {
        let lifecycle = {
            let g = self.device.inner.read().await;
            if g.session_generation != generation {
                return;
            }
            self.extension_lifecycle_snapshot(&g)
        };
        if let Some((runtime, context)) = lifecycle
            && let Err(err) = runtime.notify_connect(&context).await
        {
            tracing::warn!(
                target = "flare_sdk.extension",
                user_id = context.current_user_id().unwrap_or_default(),
                error = %err,
                "SDK extension connect lifecycle failed"
            );
        }
    }

    pub(super) async fn notify_extension_disconnect_snapshot(
        lifecycle: &Option<(Arc<ExtensionRuntime>, LifecycleScope)>,
    ) {
        if let Some((runtime, context)) = lifecycle
            && let Err(err) = runtime.notify_disconnect(context).await
        {
            tracing::warn!(
                target = "flare_sdk.extension",
                user_id = context.current_user_id().unwrap_or_default(),
                error = %err,
                "SDK extension disconnect lifecycle failed"
            );
        }
    }

    pub(super) async fn notify_extension_logout_snapshot(
        lifecycle: &Option<(Arc<ExtensionRuntime>, LifecycleScope)>,
    ) {
        if let Some((runtime, context)) = lifecycle
            && let Err(err) = runtime.notify_logout(context).await
        {
            tracing::warn!(
                target = "flare_sdk.extension",
                user_id = context.current_user_id().unwrap_or_default(),
                error = %err,
                "SDK extension logout lifecycle failed"
            );
        }
    }

    /// A slow extension can recover from its checkpoint without stalling apply or ACK.
    pub async fn subscribe_committed_inbound(
        &self,
        namespace: &str,
    ) -> Result<crate::extension::committed::CommitSubscription> {
        let g = self.device.inner.read().await;
        let engine = g
            .engine
            .as_ref()
            .filter(|_| g.current_user_id.is_some())
            .ok_or_else(Self::not_connected)?;
        let grant = g
            .extension_runtime
            .as_ref()
            .ok_or_else(Self::not_connected)?
            .projection_grant(namespace)?;
        Ok(crate::extension::committed::CommitSubscription::new(
            engine.bus().committed_receiver(),
            Arc::new(self.session_end_watch(g.session_generation)),
            grant.revoked,
        ))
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
        let g = self.device.inner.read().await;
        let user = g.current_user_id.clone().ok_or_else(Self::not_connected)?;
        let runtime = g
            .extension_runtime
            .as_ref()
            .ok_or_else(Self::not_connected)?;
        let grant = runtime.projection_grant(namespace)?;
        let scope = crate::extension::records::RecordScope {
            app: Self::resolve_app_id(&g),
            user,
            namespace: namespace.to_owned(),
            partition,
        };
        let session = Arc::new(self.session_end_watch(g.session_generation));
        drop(g);
        crate::extension::records::ExtensionPartition::open(
            backend,
            scope,
            schema,
            session,
            access,
            grant,
            &crate::runtime::executor::PlatformTasks,
        )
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
        let (runtime, scope, declared) = {
            let g = self.device.inner.read().await;
            let user = g.current_user_id.clone().ok_or_else(Self::not_connected)?;
            let runtime = g
                .extension_runtime
                .clone()
                .ok_or_else(Self::not_connected)?;
            let scope = crate::extension::records::RecordScope {
                app: Self::resolve_app_id(&g),
                user,
                namespace: namespace.to_owned(),
                partition: String::new(),
            };
            let declared = g
                .engine
                .as_ref()
                .and_then(|engine| engine.stores().extension_records.clone());
            (runtime, scope, declared)
        };
        runtime.set_projection_enabled(namespace, false).await?;
        backend.purge_namespace(&scope).await?;
        match declared {
            Some(declared) if !Arc::ptr_eq(&declared, &backend) => {
                declared.purge_namespace(&scope).await
            }
            _ => Ok(()),
        }
    }

    /// 获取扩展运行时快照。
    pub fn extension_runtime(&self) -> Result<Arc<ExtensionRuntime>> {
        self.read_inner()?
            .extension_runtime
            .clone()
            .ok_or_else(Self::not_connected)
    }

    /// 按扩展 namespace 授权的上下文：停用后写入被拒，停用会等已放行的写入完成。
    /// The context carries [`ExtensionContext::http`] bound to the `namespace` route.
    pub async fn extension_context_for(&self, namespace: &str) -> Result<ExtensionContext> {
        let (context, http) = {
            let g = self.device.inner.read().await;
            let runtime = g
                .extension_runtime
                .as_ref()
                .filter(|_| g.current_user_id.is_some())
                .ok_or_else(Self::not_connected)?;
            let scope = self.lifecycle_scope(&g).ok_or_else(Self::not_connected)?;
            let context = runtime
                .granted_context(namespace, &scope)?
                .with_app_foreground(self.app_foreground());
            (context, ServiceHttpSnapshot::capture(&g).ok())
        };
        Ok(match http {
            Some(http) => context.with_http(http.into_http()),
            None => context,
        })
    }
}
