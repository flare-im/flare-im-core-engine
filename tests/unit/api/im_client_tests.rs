use std::future::Future;
use std::pin::Pin;

use super::*;
use crate::domain::sync::model::SyncTaskResult;
use crate::error::{CoreSdkError, ErrorCode};
use crate::extension::sync::{SyncContext, SyncResult};
use crate::extension::{ExtensionLifecycle, ExtensionLifecycleContext};
use crate::infrastructure::persistence::in_memory_empty_im_provider;

struct ReplayTask;

impl SyncTask for ReplayTask {
    fn id(&self) -> &'static str {
        "test.replay"
    }

    fn execute(
        &self,
        _ctx: SyncContext,
    ) -> Pin<Box<dyn Future<Output = SyncResult<SyncTaskResult>> + Send>> {
        Box::pin(async { Ok(SyncTaskResult::ok()) })
    }
}

struct ReplayLifecycle;

/// Lifecycles belong to a declared extension, which gives them their grant.
struct ReplayExtension;
impl crate::extension::SdkExtension for ReplayExtension {
    fn namespace(&self) -> &str {
        "test.lifecycle"
    }
    fn install(&self, registry: &mut crate::extension::ExtensionRegistry) -> Result<()> {
        registry.add_lifecycle(Arc::new(ReplayLifecycle));
        Ok(())
    }
}

#[async_trait::async_trait]
impl ExtensionLifecycle for ReplayLifecycle {
    fn namespace(&self) -> &str {
        "test.lifecycle"
    }

    async fn on_login(&self, _context: &ExtensionLifecycleContext) -> Result<()> {
        Ok(())
    }
}

#[test]
fn extension_components_replay_into_account_assembly() {
    let parent = IMClientBuilder::new()
        .stores(in_memory_empty_im_provider())
        .add_sync_task_arc(Arc::new(ReplayTask))
        .add_extension(ReplayExtension)
        .build()
        .unwrap();
    let components = parent
        .runtime
        .read_inner()
        .unwrap()
        .extension_components
        .clone();

    let inner = assemble(AssemblyOptions {
        extensions: components,
        stores: Some(in_memory_empty_im_provider()),
        ..AssemblyOptions::default()
    })
    .unwrap();
    let extension_task_count = inner
        .engine
        .as_ref()
        .unwrap()
        .sync_manager()
        .registered_tasks()
        .into_iter()
        .filter(|task| task.id() == "test.replay")
        .count();

    assert_eq!(extension_task_count, 1);
    assert_eq!(
        inner.extension_runtime.as_ref().unwrap().lifecycle_count(),
        1
    );
}
/// `IMClient::new` clients (the bindings' path) take extensions too, with the builder's
/// checks, and replay them into the session built at login.
#[tokio::test]
async fn extensions_install_on_a_client_made_without_the_builder() {
    let client = IMClient::new();
    client.add_extension(ReplayExtension).await.unwrap();
    assert!(
        client.add_extension(ReplayExtension).await.is_err(),
        "the same namespace twice overlaps"
    );
    let components = client
        .runtime
        .read_inner_async()
        .await
        .unwrap()
        .extension_components
        .clone();
    let inner = assemble(AssemblyOptions {
        extensions: components,
        stores: Some(in_memory_empty_im_provider()),
        ..AssemblyOptions::default()
    })
    .unwrap();
    assert_eq!(
        inner.extension_runtime.as_ref().unwrap().lifecycle_count(),
        1
    );
}

struct Noop;

#[async_trait::async_trait]
impl crate::extension::realtime::RealtimePacketHandler for Noop {
    async fn on_packet(&self, _packet: &crate::extension::realtime::ExtensionRealtimePacket) {}
}

impl crate::domain::notification::port::NotificationPreviewProvider for Noop {
    fn namespace(&self) -> &str {
        "other"
    }

    fn preview(
        &self,
        _notification: &crate::domain::content::model::message_elem::NotificationElem,
        _language: &str,
    ) -> Option<crate::domain::notification::port::NotificationPreviewText> {
        None
    }
}

struct Subscribing(&'static str, bool);

impl crate::extension::SdkExtension for Subscribing {
    fn namespace(&self) -> &str {
        "example"
    }
    fn install(&self, registry: &mut crate::extension::ExtensionRegistry) -> Result<()> {
        registry.add_realtime_handler(self.0, Arc::new(Noop));
        if self.1 {
            registry.add_notification_preview(Arc::new(Noop));
        }
        Ok(())
    }
}

/// Realtime subscriptions and preview providers stay inside the extension's namespace.
#[test]
fn realtime_and_preview_registrations_are_namespaced() {
    let build = |extension| {
        IMClientBuilder::new()
            .stores(in_memory_empty_im_provider())
            .add_extension(extension)
            .build()
    };
    assert!(build(Subscribing("example.wake", false)).is_ok());
    assert!(build(Subscribing("example", false)).is_ok());
    assert!(build(Subscribing("plugin.call", false)).is_err());
    assert!(build(Subscribing("example.wake", true)).is_err());
}
