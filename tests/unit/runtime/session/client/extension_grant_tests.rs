use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::Poll;
use std::time::Duration;

use crate::domain::config::RouteCredential;
use crate::domain::config::port::{
    HttpInterceptor, HttpRequestParts, HttpResponseParts, ServiceCredentialLease,
    ServiceCredentialOwner, ServiceCredentialSource, ServiceCredentials, ServiceRequest,
    ServiceTarget, ServiceTransfer,
};
use crate::error::{ErrorCode, Result};
use crate::extension::{ExtensionRegistry, SdkExtension};
use crate::runtime::assembler::device_config::SdkConfig;
use crate::storage::in_memory_im_provider;
use crate::{IMClient, LoginDbKind};

use super::tests::{fixture_endpoints, fresh_data_root};

const NAMESPACE: &str = "example.account";
const ALICE_ROUTE: &str = "https://alice.example.test";
const BOB_ROUTE: &str = "https://bob.example.test";

struct AccountExtension;

impl SdkExtension for AccountExtension {
    fn namespace(&self) -> &str {
        NAMESPACE
    }

    fn install(&self, _: &mut ExtensionRegistry) -> Result<()> {
        Ok(())
    }
}

async fn client(root: &Path, route: &str) -> IMClient {
    std::fs::create_dir_all(root).unwrap();
    let mut endpoints = fixture_endpoints();
    endpoints
        .service_base_urls
        .insert(NAMESPACE.to_owned(), route.to_owned());
    let client = IMClient::builder()
        .config(SdkConfig::with_endpoints(endpoints))
        .stores(in_memory_im_provider())
        .add_extension(AccountExtension)
        .build()
        .unwrap();
    client.runtime.device.inner.write().await.data_root = Some(root.to_path_buf());
    client
}

async fn prepare(client: &IMClient, user: &str) {
    client
        .prepare(user, LoginDbKind::provided(in_memory_im_provider()))
        .await
        .unwrap();
}

#[tokio::test]
async fn extension_grant_and_http_are_one_account_snapshot() {
    let root = fresh_data_root("extension-grant-snapshot");
    let alice = client(&root.join("alice"), ALICE_ROUTE).await;
    let bob = client(&root.join("bob"), BOB_ROUTE).await;
    prepare(&alice, "alice").await;
    prepare(&bob, "bob").await;
    prepare(&bob, "bob").await;
    assert_ne!(
        alice.session_generation().await,
        bob.session_generation().await
    );
    let mut alice_events = alice.bus().await.unwrap().subscribe_shared_raw();
    let mut bob_events = bob.bus().await.unwrap().subscribe_shared_raw();

    let state = &alice.runtime.device.inner;
    let barrier = state.write().await;
    let capture = alice.extension_context_for(NAMESPACE);
    let publish_replacement = state.write();
    tokio::pin!(capture, publish_replacement);
    assert!(futures::poll!(&mut capture).is_pending());
    assert!(futures::poll!(&mut publish_replacement).is_pending());
    drop(barrier);

    let context = match futures::poll!(&mut capture) {
        Poll::Ready(result) => result.unwrap(),
        Poll::Pending => {
            // A queued writer gets the lock if capture releases it between the two reads.
            let mut state = tokio::time::timeout(Duration::from_secs(2), publish_replacement)
                .await
                .expect("the queued account replacement can publish");
            let mut replacement = bob.runtime.device.inner.write().await;
            std::mem::swap(&mut *state, &mut *replacement);
            drop(state);
            capture.await.unwrap()
        }
    };
    context
        .publish_event("example.account.probe", &serde_json::json!({}))
        .unwrap();
    let received = alice_events.try_recv().unwrap();
    assert!(
        matches!(received.event(), crate::events::SdkEvent::Extension(event)
        if event.source == NAMESPACE && event.event_type == "example.account.probe")
    );
    assert!(matches!(
        bob_events.try_recv(),
        Err(tokio::sync::mpsc::error::TryRecvError::Empty)
    ));
    assert_eq!(
        context.http().unwrap().route_base(NAMESPACE).unwrap(),
        ALICE_ROUTE
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[derive(Default)]
struct Probe(AtomicUsize);

impl HttpInterceptor for Probe {
    fn on_request(
        &self,
        namespace: Option<&str>,
        _: &mut HttpRequestParts,
    ) -> Option<HttpResponseParts> {
        assert_eq!(namespace, Some(NAMESPACE));
        self.0.fetch_add(1, Ordering::Relaxed);
        Some(HttpResponseParts {
            status: 204,
            headers: Default::default(),
            body: Vec::new(),
        })
    }
}

fn request(credential: RouteCredential) -> ServiceRequest {
    ServiceRequest {
        target: ServiceTarget::Route {
            id: NAMESPACE.into(),
            path: "/probe".into(),
        },
        method: "GET".into(),
        headers: Default::default(),
        body: None,
        credential: Some(credential),
        as_route: None,
        timeout_ms: Some(1_000),
    }
}

#[derive(Default)]
struct PausedCredentials(AtomicUsize);

#[async_trait::async_trait]
impl ServiceCredentialSource for PausedCredentials {
    async fn current(&self) -> Option<ServiceCredentials> {
        if self.0.fetch_add(1, Ordering::Relaxed) != 0 {
            return std::future::pending().await;
        }
        Some(ServiceCredentials {
            owner: ServiceCredentialOwner {
                app_id: "test".into(),
                user_id: "alice".into(),
                generation: 1,
            },
            bearer: "fixture".into(),
            session_id: "fixture".into(),
        })
    }
}

async fn assert_retired_after_prepare(next_user: &str) {
    let root = fresh_data_root(&format!("extension-grant-retired-{next_user}"));
    let client = client(&root, ALICE_ROUTE).await;
    prepare(&client, "alice").await;
    let host = client.service_http().await.unwrap();
    let probe = Arc::new(Probe::default());
    host.add_interceptor(NAMESPACE, probe.clone()).unwrap();

    let old = client.extension_context_for(NAMESPACE).await.unwrap();
    let old_http = old.http().unwrap().clone();
    let credentials = [
        RouteCredential::Host,
        RouteCredential::Delegated,
        RouteCredential::None,
    ];
    for policy in credentials {
        assert_eq!(old_http.request(request(policy)).await.unwrap().status, 204);
    }
    let generation = client.session_generation().await;
    let delayed = old_http.request(request(RouteCredential::None));
    let authority = Arc::new(PausedCredentials::default());
    let lease = ServiceCredentialLease::capture(authority.clone())
        .await
        .unwrap();
    let in_flight = old_http.request_with_lease(
        request(RouteCredential::None),
        ServiceTransfer::default(),
        &lease,
    );
    tokio::pin!(in_flight);
    assert!(futures::poll!(&mut in_flight).is_pending());
    assert_eq!(authority.0.load(Ordering::Relaxed), 2);
    prepare(&client, next_user).await;
    assert_ne!(client.session_generation().await, generation);

    assert_eq!(
        tokio::time::timeout(Duration::from_secs(1), in_flight)
            .await
            .expect("the pending request must wake when the account retires")
            .unwrap_err()
            .code(),
        Some(ErrorCode::NotConnected)
    );
    assert_eq!(
        delayed
            .await
            .expect_err("an old request must fail before dispatch")
            .code(),
        Some(ErrorCode::NotConnected)
    );
    for policy in credentials {
        assert_eq!(
            old_http.request(request(policy)).await.unwrap_err().code(),
            Some(ErrorCode::NotConnected)
        );
    }
    assert_eq!(
        old.http().err().unwrap().code(),
        Some(ErrorCode::NotConnected)
    );
    assert_eq!(
        old.store()
            .get_conversation("probe")
            .await
            .unwrap_err()
            .code(),
        Some(ErrorCode::NotConnected)
    );
    assert_eq!(
        old.publish_event("example.account.probe", &serde_json::json!({}))
            .unwrap_err()
            .code(),
        Some(ErrorCode::NotConnected)
    );
    assert_eq!(probe.0.load(Ordering::Relaxed), 3);

    let current = client.extension_context_for(NAMESPACE).await.unwrap();
    assert_eq!(
        current
            .http()
            .unwrap()
            .request(request(RouteCredential::None))
            .await
            .unwrap()
            .status,
        204
    );
    assert_eq!(probe.0.load(Ordering::Relaxed), 4);
    assert_eq!(
        host.request(request(RouteCredential::None))
            .await
            .unwrap()
            .status,
        204
    );
    assert_eq!(probe.0.load(Ordering::Relaxed), 5);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn extension_grant_expires_on_account_switch() {
    assert_retired_after_prepare("bob").await;
}

#[tokio::test]
async fn extension_grant_expires_on_same_account_relogin() {
    assert_retired_after_prepare("alice").await;
}

/// 角标贡献一份、两个入口：客户端的 `set_badge_contribution`（平台包的 op）与扩展上下文写进同一个
/// 会话的提醒中心；没有会话时两边都报未连接；换账号后新账号从空开始，旧账号的上下文写不进来。
#[tokio::test]
async fn badge_contributions_are_one_store_per_session_with_two_entries() {
    let root = fresh_data_root("extension-badge-contribution");
    assert_eq!(
        IMClient::new()
            .set_badge_contribution("example.pending", 1)
            .await
            .unwrap_err()
            .code(),
        Some(ErrorCode::NotConnected)
    );
    let client = client(&root.join("account"), ALICE_ROUTE).await;
    prepare(&client, "alice").await;
    let total = |client: &IMClient| {
        let client = client.clone();
        async move {
            client
                .runtime
                .with_engine_async(|engine| engine.notify_center().badge_total(0))
                .await
                .unwrap()
        }
    };
    let alice = client.extension_context_for(NAMESPACE).await.unwrap();
    client
        .set_badge_contribution("example.host", 2)
        .await
        .unwrap();
    alice.set_badge_contribution("example.pending", 3).unwrap();
    assert_eq!(total(&client).await, 5);

    prepare(&client, "bob").await;
    assert_eq!(total(&client).await, 0, "the next account starts empty");
    assert_eq!(
        alice
            .set_badge_contribution("example.pending", 4)
            .unwrap_err()
            .code(),
        Some(ErrorCode::NotConnected)
    );
    assert_eq!(total(&client).await, 0);
    std::fs::remove_dir_all(root).unwrap();
}
