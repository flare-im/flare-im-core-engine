use std::sync::Arc;

use tokio::sync::RwLock;

use super::*;
use crate::events::{ExtensionEventType, PluginEventType, SdkEventType};
use crate::infrastructure::transport::http::http_client::HttpRequestContext;

const SPREAD: u64 = 3_000;

fn pending(version: u64) -> Pending {
    Pending {
        version,
        tenant_wide: false,
    }
}

#[test]
fn a_lone_notice_waits_its_jitter_capped_at_the_spread() {
    for (jitter, expected) in [(0, 0), (1_234, 1_234), (3_000, 3_000), (9_999, 3_000)] {
        let mut window = NoticeWindow::default();
        assert_eq!(
            window.notice(pending(1), 10_000, jitter, SPREAD),
            Some(expected)
        );
    }
    let mut window = NoticeWindow::default();
    assert_eq!(window.notice(pending(1), 0, 40_000, 30_000), Some(30_000));
}

#[test]
fn spreads_are_clamped_and_jitter_stays_inside() {
    let notice = |spread_ms| TenantNotice {
        topic: "flare.release".into(),
        version: 1,
        spread_ms,
        tenant_wide: false,
    };
    assert_eq!(spread_of(&notice(0)), MIN_SPREAD_MS);
    assert_eq!(spread_of(&notice(20_000)), 20_000);
    assert_eq!(spread_of(&notice(u32::MAX)), MAX_SPREAD_MS);
    for _ in 0..1_000 {
        assert!(random_jitter_ms(SPREAD) <= SPREAD);
    }
}

#[test]
fn notices_before_the_handling_merge_into_the_newest_version() {
    let mut window = NoticeWindow::default();
    assert_eq!(window.notice(pending(1), 0, 2_000, SPREAD), Some(2_000));
    assert_eq!(window.notice(pending(3), 500, 0, SPREAD), None);
    assert_eq!(
        window.notice(
            Pending {
                version: 2,
                tenant_wide: true
            },
            1_900,
            0,
            SPREAD
        ),
        None
    );
    assert_eq!(
        window.take(2_000),
        Some(Pending {
            version: 3,
            tenant_wide: true
        })
    );
    assert_eq!(window.take(2_001), None);
}

#[test]
fn handlings_are_a_spread_apart() {
    let mut window = NoticeWindow::default();
    assert_eq!(window.notice(pending(1), 0, 100, SPREAD), Some(100));
    assert_eq!(window.take(100), Some(pending(1)));
    // 0.4 s after the handling: wait out the rest of the spread.
    assert_eq!(window.notice(pending(2), 500, 0, SPREAD), Some(2_600));
    assert_eq!(window.take(3_100), Some(pending(2)));
    // Long after: only the jitter.
    assert_eq!(window.notice(pending(3), 60_000, 700, SPREAD), Some(700));
}

fn capability_api() -> CapabilityApi {
    CapabilityApi::new(
        "http://127.0.0.1:1",
        Arc::new(RwLock::new("u1".to_string())),
        "201",
        Arc::new(HttpRequestContext::new()),
    )
}

fn notice(topic: &str, version: u64) -> TenantNotice {
    TenantNotice {
        topic: topic.into(),
        version,
        spread_ms: 3_000,
        tenant_wide: false,
    }
}

/// The bus hands events to subscribers on a blocking thread and the catalog
/// invalidation tries real HTTP; neither moves with the paused clock. Give
/// them real time, bounded.
async fn settle(done: impl Fn() -> bool) {
    for _ in 0..500 {
        if done() {
            break;
        }
        tokio::task::spawn_blocking(|| std::thread::sleep(Duration::from_millis(2)))
            .await
            .unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn a_catalog_notice_invalidates_the_catalog_then_announces_once_after_the_jitter() {
    let api = capability_api();
    let bus = EventBus::new();
    let announced = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = announced.clone();
    let _subscription = bus.on_event_type(
        SdkEventType::Plugin(PluginEventType::CatalogChanged),
        move |event| {
            if let SdkEvent::Plugin(PluginEvent::CatalogChanged { version }) = event.as_ref() {
                seen.lock().unwrap().push(version.clone());
            }
        },
    );
    let notices = TenantNotices::with_jitter(api.clone(), bus.clone(), |_| 1_500);
    let generation = api.catalog_flight.generation();

    notices.notice(notice(PLUGIN_CATALOG_TOPIC, 7));
    assert!(
        api.catalog_flight.generation() > generation,
        "the catalog is invalidated before the announcement"
    );
    notices.notice(notice(PLUGIN_CATALOG_TOPIC, 8));

    tokio::time::sleep(Duration::from_millis(1_400)).await;
    assert!(
        announced.lock().unwrap().is_empty(),
        "nothing before the jitter"
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    settle(|| !announced.lock().unwrap().is_empty()).await;
    assert_eq!(*announced.lock().unwrap(), vec!["8".to_string()]);
}

#[tokio::test(start_paused = true)]
async fn a_host_release_topic_is_forwarded_as_an_opaque_extension_event() {
    let api = capability_api();
    let bus = EventBus::new();
    let announced = Arc::new(Mutex::new(Vec::<serde_json::Value>::new()));
    let seen = announced.clone();
    let _subscription = bus.on_event_type(
        SdkEventType::Extension(ExtensionEventType::named(
            TENANT_NOTICE_SOURCE,
            "flare.release",
        )),
        move |event| {
            if let SdkEvent::Extension(extension) = event.as_ref() {
                seen.lock()
                    .unwrap()
                    .push(serde_json::from_slice(&extension.payload).unwrap());
            }
        },
    );
    let notices = TenantNotices::with_jitter(api.clone(), bus.clone(), |_| 0);
    let generation = api.catalog_flight.generation();
    notices.notice(TenantNotice {
        tenant_wide: true,
        ..notice("flare.release", 12)
    });
    notices.notice(notice("flare.release", 0));
    assert_eq!(
        api.catalog_flight.generation(),
        generation,
        "another topic leaves the catalog alone"
    );
    tokio::time::sleep(Duration::from_millis(10)).await;
    settle(|| !announced.lock().unwrap().is_empty()).await;
    assert_eq!(
        *announced.lock().unwrap(),
        vec![serde_json::json!({"version": "12", "tenantWide": true})]
    );
}
