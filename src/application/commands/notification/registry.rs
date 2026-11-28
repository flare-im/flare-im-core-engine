//! Notification handler registry with fan-out dispatch.

use std::sync::Arc;

use async_trait::async_trait;
use tokio::sync::RwLock;
use tracing::warn;

use crate::domain::content::model::message_elem::NotificationElem;
use crate::domain::notification::port::{
    InboundNotificationView, NotificationDispatchReport, NotificationHandleResult,
    NotificationHandler, NotificationPreviewProvider, NotificationPreviewText,
};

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
                kind == ns || crate::domain::config::model::defaults::is_under_namespace(kind, ns)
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
#[path = "../../../../tests/unit/application/commands/notification/registry/tests.rs"]
mod tests;
