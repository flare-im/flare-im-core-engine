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
use crate::domain::content::model::message_elem::{Elem, NotificationElem};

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
    let message = IMMessage {
        server_id: "srv-1".into(),
        content: Some(Elem::Notification(NotificationElem {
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
        })),
        ..Default::default()
    };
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
