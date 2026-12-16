//! 推送恢复日志经 [`IMClient`] 公开入口的行为：初始化时接上旧实例留下的撤销意图与确认绑定、租约、
//! 宿主设备 id。

use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::Duration;

use crate::IMClient;
use crate::runtime::assembler::account_config::SdkConfigOverlay;
use crate::runtime::notification::push::lifecycle::PushLifecycle;
use crate::runtime::notification::push::lifecycle::tests::{Fixture, fixture_endpoints, token};

#[tokio::test]
async fn normal_init_recovers_pending_revoke_before_login() {
    let f = Fixture::new().await;
    {
        let old = PushLifecycle::default();
        f.attach(&old, "alice", Arc::new(AtomicU64::new(1)))
            .await
            .unwrap();
        old.update(token("OS_PRIVATE")).unwrap();
        old.permission(true);
        assert_eq!(old.reconcile().await.state, "registered");
        // 登出时撤销没送到：撤销意图留在日志里。
        f.model.lock().unwrap().offline = true;
        old.sign_out();
        assert_eq!(old.reconcile().await.pending_revocations, 1);
        f.model.lock().unwrap().offline = false;
    }
    let client = IMClient::new();
    client
        .init(
            Some("development".into()),
            Some(SdkConfigOverlay {
                data_url: Some(f.root.to_str().unwrap().into()),
                endpoints: Some(fixture_endpoints(&f.base)),
                device_id: Some("device".into()),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if f.model.lock().unwrap().revokes == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(!f.model.lock().unwrap().active);
    assert_eq!(f.model.lock().unwrap().puts, 1);
}

#[tokio::test]
async fn public_reconcile_reopens_journal_after_old_instance_releases_lease() {
    let f = Fixture::new().await;
    let old = PushLifecycle::default();
    f.attach(&old, "alice", Arc::new(AtomicU64::new(1)))
        .await
        .unwrap();
    old.update(token("OS_PRIVATE")).unwrap();
    old.permission(true);
    assert_eq!(old.reconcile().await.state, "registered");
    let client = IMClient::new();
    client
        .init(
            Some("development".into()),
            Some(SdkConfigOverlay {
                data_url: Some(f.root.to_str().unwrap().into()),
                endpoints: Some(fixture_endpoints(&f.base)),
                device_id: Some("device".into()),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    assert!(
        f.model.lock().unwrap().active,
        "a competing journal lease cannot be bypassed"
    );
    drop(old);
    let status = client.reconcile_push().await.unwrap();
    assert_eq!(status.last_error, None, "the journal reopened");
    assert_eq!(status.pending_revocations, 0);
    let m = f.model.lock().unwrap();
    assert!(
        m.active && m.revokes == 0,
        "I2: the confirmed binding survives the restart"
    );
}

/// 宿主没给设备 id 时推送不开恢复日志：拿临时 id 去开的话，每次启动都是新 id，日志目录
/// 一次一个堆在数据根下，里面的撤销意图下次启动谁也接不上。宿主给了设备才开。
#[tokio::test]
async fn a_client_without_the_hosts_device_opens_no_push_journal() {
    let f = Fixture::new().await;
    let client = IMClient::new();
    client
        .init(
            Some("development".into()),
            Some(SdkConfigOverlay {
                data_url: Some(f.root.to_str().unwrap().into()),
                endpoints: Some(fixture_endpoints(&f.base)),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    let journals = f.root.join("push-lifecycle");
    assert!(
        !journals.exists(),
        "no device of the host's, no push journal"
    );
    client.bind_device_id(Some("device".into())).await;
    assert!(journals.is_dir(), "the host's device opens its journal");
}
