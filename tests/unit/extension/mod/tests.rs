use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::infrastructure::persistence::in_memory_empty_im_provider;

struct CountingLifecycle {
    calls: Arc<AtomicUsize>,
}

#[async_trait]
impl ExtensionLifecycle for CountingLifecycle {
    fn namespace(&self) -> &str {
        "test.lifecycle"
    }

    async fn on_login(&self, context: &ExtensionLifecycleContext) -> Result<()> {
        assert_eq!(context.current_user_id(), Some("u1"));
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    async fn on_connect(&self, context: &ExtensionLifecycleContext) -> Result<()> {
        assert_eq!(context.current_user_id(), Some("u1"));
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    async fn on_disconnect(&self, context: &ExtensionLifecycleContext) -> Result<()> {
        assert_eq!(context.current_user_id(), Some("u1"));
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    async fn on_logout(&self, context: &ExtensionLifecycleContext) -> Result<()> {
        assert_eq!(context.current_user_id(), Some("u1"));
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

#[tokio::test]
async fn extension_runtime_dispatches_lifecycle_hooks() {
    let calls = Arc::new(AtomicUsize::new(0));
    let runtime = ExtensionRuntime::new(
        vec![Arc::new(CountingLifecycle {
            calls: calls.clone(),
        })],
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
    )
    .with_descriptors(vec![ExtensionDescriptor {
        namespace: "test.lifecycle".into(),
        contract_version: 1,
        partitions: Vec::new(),
    }]);
    let context = LifecycleScope {
        clock: &crate::runtime::executor::PlatformClock,
        tasks: &crate::runtime::executor::PlatformTasks,
        clear_local_history:
            crate::application::commands::ConversationLocalLifecycle::clear_for_extension,
        stores: in_memory_empty_im_provider().store_ports(),
        bus: EventBus::new(),
        current_user_id: Some("u1".to_string()),
        records: None,
        badge: None,
        media_prefetch: None,
    };

    runtime.notify_login(&context).await.unwrap();
    runtime.notify_connect(&context).await.unwrap();
    runtime.notify_disconnect(&context).await.unwrap();
    runtime.notify_logout(&context).await.unwrap();

    assert_eq!(calls.load(Ordering::SeqCst), 4);
    // A disabled extension's hooks are skipped.
    runtime
        .set_projection_enabled("test.lifecycle", false)
        .await
        .unwrap();
    runtime.notify_login(&context).await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 4);
}
/// A granted context publishes under its own namespace; an ungranted one cannot publish.
#[tokio::test]
async fn granted_context_publishes_events_under_its_namespace() {
    let runtime = ExtensionRuntime::default().with_descriptors(vec![ExtensionDescriptor {
        namespace: "example".into(),
        contract_version: 1,
        partitions: Vec::new(),
    }]);
    let bus = EventBus::new();
    let mut events = bus.subscribe();
    let scope = LifecycleScope {
        clock: &crate::runtime::executor::PlatformClock,
        tasks: &crate::runtime::executor::PlatformTasks,
        clear_local_history:
            crate::application::commands::ConversationLocalLifecycle::clear_for_extension,
        stores: in_memory_empty_im_provider().store_ports(),
        bus: bus.clone(),
        current_user_id: Some("u1".to_string()),
        records: None,
        badge: None,
        media_prefetch: None,
    };
    let context = runtime.granted_context("example", &scope).unwrap();
    assert_eq!(context.namespace(), Some("example"));
    // Outside a session there is no badge to add to: a typed refusal, not a silent no-op.
    assert_eq!(
        context
            .set_badge_contribution("example.pending", 1)
            .unwrap_err()
            .code(),
        Some(crate::error::ErrorCode::NotConnected)
    );
    context
        .publish_event("example.item.changed", &serde_json::json!({"id": "i1"}))
        .unwrap();
    match events.try_recv().unwrap() {
        SdkEvent::Extension(event) => {
            assert_eq!(event.source, "example");
            assert_eq!(event.event_type, "example.item.changed");
            assert_eq!(event.payload, br#"{"id":"i1"}"#);
        }
        other => panic!("unexpected event {other:?}"),
    }
    let ungranted = ExtensionContext::from_core(in_memory_empty_im_provider(), bus);
    assert!(
        ungranted
            .publish_event("x", &serde_json::json!({}))
            .is_err()
    );
}

impl ExtensionContext {
    /// Ungranted, for tests that drive the store directly.
    pub(crate) fn from_core(
        stores: crate::extension::storage::StoreProvider,
        bus: EventBus,
    ) -> Self {
        Self::from_core_granted(
            stores.store_ports(),
            bus,
            crate::application::commands::ConversationLocalLifecycle::clear_for_extension,
            &crate::runtime::executor::PlatformClock,
            None,
            None,
        )
    }
}
