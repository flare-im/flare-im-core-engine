//! Notification handler registry with fan-out dispatch.

use std::sync::Arc;

use async_trait::async_trait;
use tokio::sync::RwLock;
use tracing::warn;

use super::types::{
    InboundNotificationView, NotificationDispatchReport, NotificationHandleResult,
    NotificationHandler, NotificationPreviewProvider, NotificationPreviewText,
};
use crate::domain::content::message_elem::NotificationElem;

pub struct NotificationHandlerRegistry {
    handlers: RwLock<Vec<Arc<dyn NotificationHandler>>>,
    /// Fixed at build: extensions declare their preview text when they install.
    previews: Vec<Arc<dyn NotificationPreviewProvider>>,
}

impl NotificationHandlerRegistry {
    pub fn new() -> Self {
        Self::with_handlers(Vec::new())
    }

    pub fn with_handlers(handlers: Vec<Arc<dyn NotificationHandler>>) -> Self {
        Self {
            handlers: RwLock::new(handlers),
            previews: Vec::new(),
        }
    }

    /// Adds the preview providers extensions registered for their notification types.
    pub fn with_previews(mut self, previews: Vec<Arc<dyn NotificationPreviewProvider>>) -> Self {
        self.previews = previews;
        self
    }

    /// The alert text the owning extension gives `notification` in `language`, if any. The
    /// most specific namespace that owns the type answers.
    pub fn preview_text(
        &self,
        notification: &NotificationElem,
        language: &str,
    ) -> Option<NotificationPreviewText> {
        let kind = notification.notification_type.trim();
        self.previews
            .iter()
            .filter(|provider| {
                let ns = provider.namespace();
                kind == ns || crate::domain::util::is_under_namespace(kind, ns)
            })
            .max_by_key(|provider| provider.namespace().len())
            .and_then(|provider| provider.preview(notification, language))
    }

    pub async fn register(&self, handler: Arc<dyn NotificationHandler>) {
        self.handlers.write().await.push(handler);
    }

    pub async fn register_for_type(
        &self,
        notification_type: impl Into<String>,
        handler: Arc<dyn NotificationHandler>,
    ) {
        self.register(Arc::new(ExactNotificationHandler {
            notification_type: notification_type.into().trim().to_string(),
            inner: handler,
        }))
        .await;
    }

    pub async fn is_empty(&self) -> bool {
        self.handlers.read().await.is_empty()
    }

    pub async fn dispatch(&self, notification: &InboundNotificationView<'_>) {
        let _ = self.dispatch_all(notification).await;
    }

    pub async fn dispatch_all(
        &self,
        notification: &InboundNotificationView<'_>,
    ) -> NotificationDispatchReport {
        let handlers = self.handlers.read().await.clone();
        let mut report = NotificationDispatchReport::default();

        for handler in handlers.iter() {
            if !handler.matches_view(notification) {
                continue;
            }

            report.matched += 1;
            match handler.handle(notification).await {
                NotificationHandleResult::Handled => report.handled += 1,
                NotificationHandleResult::Ignored => report.ignored += 1,
            }
        }

        if report.matched == 0 && !notification.is_system() {
            warn!(
                notification_type = %notification.notification_type,
                server_id = %notification.message.server_id,
                "notification: no handler registered"
            );
        }

        report
    }
}

struct ExactNotificationHandler {
    notification_type: String,
    inner: Arc<dyn NotificationHandler>,
}

#[async_trait]
impl NotificationHandler for ExactNotificationHandler {
    fn matches(&self, notification_type: &str) -> bool {
        self.notification_type == notification_type.trim()
    }

    async fn handle(&self, notification: &InboundNotificationView<'_>) -> NotificationHandleResult {
        self.inner.handle(notification).await
    }
}

impl Default for NotificationHandlerRegistry {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    struct Preview(&'static str);

    impl NotificationPreviewProvider for Preview {
        fn namespace(&self) -> &str {
            self.0
        }

        fn preview(
            &self,
            notification: &NotificationElem,
            language: &str,
        ) -> Option<NotificationPreviewText> {
            (!notification.data.contains_key("hide")).then(|| NotificationPreviewText {
                title: Some(format!("{}:{language}", self.0)),
                body: None,
            })
        }
    }

    fn notice(kind: &str) -> NotificationElem {
        NotificationElem {
            title: String::new(),
            body: String::new(),
            notification_type: kind.into(),
            data: Default::default(),
            target_user_ids: vec![],
            target_role_id: String::new(),
            notify_all: false,
            persistent: true,
            show_in_list: true,
            show_badge: true,
            play_sound: true,
        }
    }

    /// The provider whose namespace owns the type answers, the most specific one first; a type
    /// no namespace owns, or a lookalike prefix, gets none.
    #[test]
    fn preview_text_comes_from_the_owning_namespace() {
        let registry = NotificationHandlerRegistry::new().with_previews(vec![
            Arc::new(Preview("example")),
            Arc::new(Preview("example.inner")),
        ]);
        let title = |kind: &str| {
            registry
                .preview_text(&notice(kind), "en")
                .and_then(|text| text.title)
        };
        assert_eq!(
            title("example.thing.created").as_deref(),
            Some("example:en")
        );
        assert_eq!(
            title("example.inner.created").as_deref(),
            Some("example.inner:en")
        );
        assert_eq!(title("example"), Some("example:en".into()));
        assert_eq!(title("examples.thing"), None);
        assert_eq!(title("other.thing"), None);
        let mut hidden = notice("example.thing");
        hidden.data.insert("hide".into(), "1".into());
        assert_eq!(registry.preview_text(&hidden, "zh"), None);
    }
    use std::sync::atomic::{AtomicUsize, Ordering};

    use async_trait::async_trait;

    use super::*;
    use crate::domain::IMMessage;
    use crate::domain::content::message_elem::{Elem, NotificationElem};

    struct CountingHandler {
        expected_type: &'static str,
        count: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl NotificationHandler for CountingHandler {
        fn matches(&self, notification_type: &str) -> bool {
            notification_type == self.expected_type
        }

        async fn handle(
            &self,
            _notification: &InboundNotificationView<'_>,
        ) -> NotificationHandleResult {
            self.count.fetch_add(1, Ordering::SeqCst);
            NotificationHandleResult::Handled
        }
    }

    struct AlwaysHandler {
        count: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl NotificationHandler for AlwaysHandler {
        fn matches(&self, _notification_type: &str) -> bool {
            true
        }

        async fn handle(
            &self,
            _notification: &InboundNotificationView<'_>,
        ) -> NotificationHandleResult {
            self.count.fetch_add(1, Ordering::SeqCst);
            NotificationHandleResult::Handled
        }
    }

    fn notification_message(notification_type: &str) -> IMMessage {
        let mut message = IMMessage::new(flare_proto::common::Message::default());
        message.server_id = "srv-1".into();
        message.content = Some(Elem::Notification(NotificationElem {
            title: String::new(),
            body: String::new(),
            notification_type: notification_type.into(),
            data: Default::default(),
            target_user_ids: Vec::new(),
            target_role_id: String::new(),
            notify_all: false,
            persistent: false,
            show_in_list: false,
            show_badge: false,
            play_sound: false,
        }));
        message
    }

    #[tokio::test]
    async fn dispatch_invokes_all_matching_handlers() {
        let registry = NotificationHandlerRegistry::new();
        let count = Arc::new(AtomicUsize::new(0));
        registry
            .register(Arc::new(CountingHandler {
                expected_type: "core.custom",
                count: count.clone(),
            }))
            .await;
        registry
            .register(Arc::new(CountingHandler {
                expected_type: "core.custom",
                count: count.clone(),
            }))
            .await;

        let message = notification_message("core.custom");
        let view = InboundNotificationView::from_message(&message).expect("notification view");
        let report = registry.dispatch_all(&view).await;

        assert_eq!(count.load(Ordering::SeqCst), 2);
        assert_eq!(report.matched, 2);
        assert_eq!(report.handled, 2);
    }

    #[tokio::test]
    async fn register_for_type_routes_exact_notification_type() {
        let registry = NotificationHandlerRegistry::new();
        let count = Arc::new(AtomicUsize::new(0));
        registry
            .register_for_type(
                "core.target",
                Arc::new(AlwaysHandler {
                    count: count.clone(),
                }),
            )
            .await;

        let ignored_message = notification_message("core.other");
        let ignored =
            InboundNotificationView::from_message(&ignored_message).expect("notification view");
        let ignored_report = registry.dispatch_all(&ignored).await;
        assert_eq!(ignored_report.matched, 0);

        let matched_message = notification_message("core.target");
        let matched =
            InboundNotificationView::from_message(&matched_message).expect("notification view");
        let matched_report = registry.dispatch_all(&matched).await;

        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert_eq!(matched_report.matched, 1);
        assert_eq!(matched_report.handled, 1);
    }
}
