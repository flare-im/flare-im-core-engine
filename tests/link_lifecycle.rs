//! 链路生命周期：只有链路状态机能建连与重连。断网恢复、服务端停机窗口、暂时性拒绝的退避、
//! 终止类拒绝与结束会话的踢线、网络变化验活、无网络挂起，以及 CONNECT 带上的应用版本与连接代数。
//!
//! 本机真实的 flare-im-transport WebSocket 服务端 + 可控中继（见 `link_lab`），SDK 以开发模式接入。

#![cfg(not(target_arch = "wasm32"))]

mod link_lab;

#[cfg(feature = "lifecycle-sqlite")]
#[path = "support/observed_store.rs"]
mod observed_store;

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use flare_im_core_engine::client::SdkAuthConfig;
use flare_im_core_engine::prelude::*;
use flare_im_core_engine::storage::in_memory_im_provider;
use flare_im_transport::device::DevicePlatform;
use flare_im_transport::protocol::{Reliability, frame_with_system_command};

use link_lab::*;

async fn one_access_point(case: &str) -> (AccessPoint, Arc<Mutex<Ledger>>, std::path::PathBuf) {
    let ledger = Arc::new(Mutex::new(Ledger::default()));
    let a = AccessPoint::start("development", ledger.clone(), ServerOptions::default()).await;
    (a, ledger, data_root("link-lifecycle", case))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn message_actions_send_the_canonical_identity_scope_and_read_watermark() {
    use flare_im_core_engine::model::{
        Conversation, ConversationType, IMMessage, MarkType, MessageStatus,
    };
    use flare_im_core_protocol::common::{
        EventType, MarkEvent, PinEvent, UnmarkEvent, UnpinEvent, event::Payload,
    };

    let (ap, ledger, root) = one_access_point("message-actions").await;
    let stores = in_memory_im_provider();
    let id = "client-incoming";
    let server_id = String::from("server-incoming");
    stores
        .conversations
        .save_one(&Conversation {
            conversation_id: CONVERSATION_ID.into(),
            max_seq: 7,
            last_read_seq: 0,
            unread_count: 7,
            ..Default::default()
        })
        .await
        .unwrap();
    stores
        .messages
        .save_batch(&[
            IMMessage::try_from(flare_im_core_protocol::common::Message {
                conversation_id: CONVERSATION_ID.into(),
                conversation_type: ConversationType::Group as i32,
                client_msg_id: id.into(),
                server_id: server_id.clone(),
                sender_id: "bob".into(),
                conversation_seq: 7,
                status: MessageStatus::Persisted as i32,
                ..Default::default()
            })
            .unwrap(),
        ])
        .await
        .unwrap();
    let client =
        lab_client_with_stores(development_endpoints(ap.ws_url()), &root, |_| {}, stores).await;
    connect(&client).await;
    let api = client.connected_apis().await.unwrap().message_api;
    assert_eq!(
        api.mark("wrong-group", id, MarkType::Important)
            .await
            .unwrap_err()
            .code(),
        Some(flare_im_core_engine::ErrorCode::InvalidParameter)
    );
    api.mark(CONVERSATION_ID, id, MarkType::Important)
        .await
        .unwrap();
    api.mark_with_color(CONVERSATION_ID, id, MarkType::Custom, "#112233")
        .await
        .unwrap();
    api.mark_by_message_id(&server_id, MarkType::Todo, "#abcdef")
        .await
        .unwrap();
    api.unmark(CONVERSATION_ID, id, MarkType::Important)
        .await
        .unwrap();
    api.unmark_by_message_id(&server_id, MarkType::Custom)
        .await
        .unwrap();
    api.pin(CONVERSATION_ID, id, 1).await.unwrap();
    assert_eq!(
        api.get(id).await.unwrap().value.unwrap().attributes["pinned"],
        "true"
    );
    api.unpin(CONVERSATION_ID, id, 0).await.unwrap();
    assert_eq!(
        api.get(id).await.unwrap().value.unwrap().attributes["pinned"],
        "false"
    );
    assert!(ledger.lock().unwrap().read_acks.is_empty());
    api.mark_read_and_burn(&server_id).await.unwrap();

    let mark = |mark_type: MarkType, color: &str| {
        (
            EventType::EventMark as i32,
            Some(Payload::Mark(MarkEvent {
                server_msg_id: server_id.clone(),
                user_id: USER_ID.into(),
                mark_type: mark_type as i32,
                color: color.into(),
            })),
        )
    };
    let unmark = |mark_type: MarkType| {
        (
            EventType::EventUnmark as i32,
            Some(Payload::Unmark(UnmarkEvent {
                server_msg_id: server_id.clone(),
                user_id: USER_ID.into(),
                mark_type: mark_type as i32,
            })),
        )
    };
    wait_until(
        "the message events and read ACK",
        Duration::from_secs(5),
        || async {
            let ledger = ledger.lock().unwrap();
            ledger.message_events.len() >= 7 && !ledger.read_acks.is_empty()
        },
    )
    .await;
    {
        let ledger = ledger.lock().unwrap();
        let events: Vec<_> = ledger
            .message_events
            .iter()
            .map(|event| {
                assert_eq!(event.conversation_id, CONVERSATION_ID);
                (event.r#type, event.payload.clone())
            })
            .collect();
        assert_eq!(
            events,
            [
                mark(MarkType::Important, ""),
                mark(MarkType::Custom, "#112233"),
                mark(MarkType::Todo, "#abcdef"),
                unmark(MarkType::Important),
                unmark(MarkType::Custom),
                (
                    EventType::EventPin as i32,
                    Some(Payload::Pin(PinEvent {
                        server_msg_id: server_id.clone(),
                        pinned_by: USER_ID.into(),
                        scope: 1,
                        ..Default::default()
                    }))
                ),
                (
                    EventType::EventUnpin as i32,
                    Some(Payload::Unpin(UnpinEvent {
                        server_msg_id: server_id,
                        unpinned_by: USER_ID.into(),
                        scope: 0,
                    }))
                ),
            ]
        );
        assert_eq!(ledger.read_acks.len(), 1);
        assert_eq!(ledger.read_acks[0].conversation_id, CONVERSATION_ID);
        assert_eq!(ledger.read_acks[0].read_seq, 7);
        assert_eq!(
            ledger.read_acks[0].ack_id.as_deref(),
            Some(format!("read:{CONVERSATION_ID}:7").as_str())
        );
        assert!(
            ledger.read_acks[0]
                .device_id
                .as_deref()
                .is_some_and(|id| !id.is_empty())
        );
    }
    client.logout().await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_nat_timeout_caps_and_then_restores_the_active_heartbeat() {
    let (ap, _, root) = one_access_point("heartbeat-nat-timeout").await;
    let client = lab_client(development_endpoints(ap.ws_url()), &root, |_| {}).await;
    connect(&client).await;
    let baseline = client
        .heartbeat_effective_interval()
        .await
        .unwrap()
        .unwrap();
    assert!(baseline > Duration::from_secs(28));
    client
        .set_heartbeat_nat_timeout(Some(Duration::from_secs(40)))
        .await
        .unwrap();
    assert_eq!(
        client.heartbeat_effective_interval().await.unwrap(),
        Some(Duration::from_secs(28))
    );
    client.set_heartbeat_nat_timeout(None).await.unwrap();
    assert_eq!(
        client.heartbeat_effective_interval().await.unwrap(),
        Some(baseline)
    );
    client.logout().await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(feature = "lifecycle-sqlite")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn prepared_handle_confirms_the_same_sqlite_outbox_message_after_reconnect() {
    use flare_im_core_engine::model::{ConfirmationRequest, MessageKey, SendConfirmation};

    let (ap, ledger, root) = one_access_point("prepared-outbox").await;
    let client = IMClient::new();
    client
        .init(
            Some("development".into()),
            Some(SdkConfigOverlay {
                data_url: Some(root.display().to_string()),
                endpoints: Some(development_endpoints(ap.ws_url())),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    client
        .notify_network_change(NetworkChangeEvent::default())
        .await
        .unwrap();
    let (db, observed) =
        observed_store::ObservedStore::wrap(flare_im_core_engine_storage_sqlite::sqlite());
    client.prepare(USER_ID, db).await.unwrap();
    let session = client.connected_apis().await.unwrap();
    let generation = session.session_generation();
    let id = send_text(&client, "queued before the first connection").await;
    let request = ConfirmationRequest {
        key: MessageKey {
            conversation_id: CONVERSATION_ID.into(),
            sender_id: USER_ID.into(),
            client_msg_id: id.clone(),
        },
        timeout_ms: 20_000,
    };
    let pending = observed.opened().pending_send_reader.unwrap();
    assert!(pending.get(&id).await.unwrap().is_some());
    let local = session
        .message_api
        .get_by_key(request.key.clone())
        .await
        .unwrap()
        .value
        .unwrap();
    assert!(local.local_state.sending);
    assert_eq!(ap.relay.accepted(), 0);

    ap.ingest.silent.store(true, Ordering::SeqCst);
    connect(&client).await;
    assert_eq!(client.session_generation_snapshot(), generation);
    client
        .notify_network_change(NetworkChangeEvent {
            available: true,
            ..Default::default()
        })
        .await
        .unwrap();
    wait_until(
        "gateway accepts the first attempt without replying",
        Duration::from_secs(10),
        || async { ledger.lock().unwrap().received_total == 1 },
    )
    .await;
    assert!(pending.get(&id).await.unwrap().is_some());
    let first_link_count = ap.relay.accepted();
    ap.relay.cut().await;
    ap.ingest.silent.store(false, Ordering::SeqCst);
    assert_eq!(
        session
            .message_api
            .await_confirmation(request.clone())
            .await
            .unwrap(),
        SendConfirmation::Persisted {
            server_id: format!("server-{id}"),
            conversation_seq: 1,
        }
    );
    assert!(ap.relay.accepted() > first_link_count);
    assert_eq!(client.session_generation_snapshot(), generation);
    assert!(pending.get(&id).await.unwrap().is_none());
    let persisted = session
        .message_api
        .get_by_key(request.key.clone())
        .await
        .unwrap()
        .value
        .unwrap();
    assert_eq!(persisted.conversation_seq, 1);
    assert!(!persisted.local_state.sending);
    let history = session
        .message_api
        .list(CONVERSATION_ID, 0, 10)
        .await
        .unwrap()
        .value;
    assert_eq!(history.len(), 1, "retry must not create a second local row");
    assert_eq!(history[0].client_msg_id, id);
    {
        let ledger = ledger.lock().unwrap();
        assert_eq!(ledger.first_arrivals, [id]);
        assert_eq!(ledger.received_total, 2);
    }

    client.logout().await.unwrap();
    assert!(!client.session_active_sync());
    assert!(client.current_user_id().await.is_none());
    assert!(session.message_api.get_by_key(request.key).await.is_err());
    drop(pending);
    drop(session);
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(feature = "lifecycle-sqlite")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn explicit_disconnect_keeps_local_session_and_confirmations_until_logout() {
    use flare_im_core_engine::event::{
        ConnectionEvent, ConnectionEventType, SdkEvent, SdkEventType,
    };
    use flare_im_core_engine::model::{ConfirmationRequest, MessageKey, SendConfirmation};

    let (ap, ledger, root) = one_access_point("explicit-disconnect").await;
    let client = IMClient::new();
    client
        .init(
            Some("development".into()),
            Some(SdkConfigOverlay {
                data_url: Some(root.display().to_string()),
                endpoints: Some(development_endpoints(ap.ws_url())),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    let (db, observed) =
        observed_store::ObservedStore::wrap(flare_im_core_engine_storage_sqlite::sqlite());
    client.prepare(USER_ID, db).await.unwrap();
    let session = client.connected_apis().await.unwrap();
    let bus = client.bus().await.unwrap();
    let mut status =
        bus.subscribe_event_type(SdkEventType::Connection(ConnectionEventType::Status));
    let pending = observed.opened().pending_send_reader.unwrap();
    let confirmation = |id: &str| ConfirmationRequest {
        key: MessageKey {
            conversation_id: CONVERSATION_ID.into(),
            sender_id: USER_ID.into(),
            client_msg_id: id.into(),
        },
        timeout_ms: 20_000,
    };

    connect(&client).await;
    wait_phase(&client, ConnectionPhase::Online, Duration::from_secs(10)).await;
    assert!(client.is_connected().await);
    ap.ingest.silent.store(true, Ordering::SeqCst);
    let in_flight = send_text(&client, "accepted before disconnect").await;
    wait_until(
        "first send reaches gateway",
        Duration::from_secs(10),
        || async { ledger.lock().unwrap().received_total == 1 },
    )
    .await;
    let in_flight_request = confirmation(&in_flight);
    let confirmation_wait = session
        .message_api
        .await_confirmation(in_flight_request.clone());
    tokio::pin!(confirmation_wait);
    assert!(
        tokio::time::timeout(Duration::from_millis(25), &mut confirmation_wait)
            .await
            .is_err()
    );

    client.disconnect().await.unwrap();
    assert_eq!(
        client.connection_status().await.phase,
        ConnectionPhase::Idle
    );
    assert!(client.session_active_sync());
    assert!(!client.is_connected().await);
    assert_eq!(client.current_user_id().await.as_deref(), Some(USER_ID));
    assert_eq!(
        client.session_generation_snapshot(),
        session.session_generation()
    );
    assert_eq!(client.access_token().await.as_deref(), Some("token"));
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if matches!(status.recv().await.unwrap(), SdkEvent::Connection(ConnectionEvent::Status(value)) if value.phase == ConnectionPhase::Idle) {
                break;
            }
        }
    })
    .await
    .expect("existing status subscription receives idle");

    let offline = send_text(&client, "queued after disconnect").await;
    let offline_request = confirmation(&offline);
    let cached = session
        .message_api
        .get_by_key(offline_request.key.clone())
        .await
        .unwrap()
        .value
        .unwrap();
    assert!(cached.local_state.sending);
    assert!(
        session
            .conversation_api
            .get(CONVERSATION_ID)
            .await
            .unwrap()
            .value
            .is_some()
    );
    assert!(pending.get(&in_flight).await.unwrap().is_some());
    assert!(pending.get(&offline).await.unwrap().is_some());
    let accepted = ap.relay.accepted();
    client.reconnect_now().await.unwrap();
    client
        .notify_network_change(NetworkChangeEvent {
            available: true,
            interface: Some("wifi".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    // Flush the link commands with an acknowledged update of the unchanged endpoints.
    client
        .replace_endpoints(development_endpoints(ap.ws_url()))
        .await
        .unwrap();
    let idle = client.connection_status().await;
    assert_eq!(idle.phase, ConnectionPhase::Idle);
    assert!(idle.next_retry_at.is_none());
    assert_eq!(ap.relay.accepted(), accepted);
    assert_eq!(ledger.lock().unwrap().received_total, 1);

    ap.ingest.silent.store(false, Ordering::SeqCst);
    client.connect(USER_ID, None).await.unwrap();
    wait_phase(&client, ConnectionPhase::Online, Duration::from_secs(10)).await;
    assert!(client.is_connected().await);
    assert_eq!(ap.relay.accepted(), accepted + 1);
    assert_eq!(client.access_token().await.as_deref(), Some("token"));
    assert_eq!(
        client.session_generation_snapshot(),
        session.session_generation()
    );
    assert_eq!(
        confirmation_wait.await.unwrap(),
        SendConfirmation::Persisted {
            server_id: format!("server-{in_flight}"),
            conversation_seq: 1,
        }
    );
    assert_eq!(
        session
            .message_api
            .await_confirmation(offline_request.clone())
            .await
            .unwrap(),
        SendConfirmation::Persisted {
            server_id: format!("server-{offline}"),
            conversation_seq: 2,
        }
    );
    assert!(pending.get(&in_flight).await.unwrap().is_none());
    assert!(pending.get(&offline).await.unwrap().is_none());
    assert_eq!(ledger.lock().unwrap().first_arrivals, [in_flight, offline]);

    client.disconnect().await.unwrap();
    client.logout().await.unwrap();
    assert!(!client.session_active_sync());
    assert!(client.current_user_id().await.is_none());
    assert!(client.access_token().await.is_none());
    assert!(client.connect(USER_ID, None).await.is_err());
    assert!(
        session
            .message_api
            .get_by_key(offline_request.key)
            .await
            .is_err()
    );
    assert!(status.recv().await.is_err());
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn account_switch_cancels_old_confirmation_and_retires_the_old_event_bus() {
    use flare_im_core_engine::event::{MessageEvent, MessageEventType, SdkEvent, SdkEventType};
    use flare_im_core_engine::model::{ConfirmationRequest, MessageKey};

    let (ap, _, root) = one_access_point("account-switch").await;
    let client = lab_client(development_endpoints(ap.ws_url()), &root, |_| {}).await;
    let old = client.connected_apis().await.unwrap();
    let bus = client.bus().await.unwrap();
    let message_event = SdkEventType::Message(MessageEventType::ReceivedBatch);
    let id = send_text(&client, "only Alice can see this").await;
    let mut old_events = bus.subscribe_shared_filter(message_event.clone());
    let request = ConfirmationRequest {
        key: MessageKey {
            conversation_id: CONVERSATION_ID.into(),
            sender_id: USER_ID.into(),
            client_msg_id: id,
        },
        timeout_ms: 5_000,
    };
    let wait = old.message_api.await_confirmation(request.clone());
    tokio::pin!(wait);
    assert!(
        tokio::time::timeout(Duration::from_millis(50), &mut wait)
            .await
            .is_err()
    );

    client
        .prepare("bob", LoginDbKind::provided(in_memory_im_provider()))
        .await
        .unwrap();
    assert!(client.session_generation_snapshot() > old.session_generation());
    assert_eq!(client.current_user_id().await.as_deref(), Some("bob"));
    let bob = client.connected_apis().await.unwrap();
    assert!(
        bob.message_api
            .get_by_key(request.key)
            .await
            .unwrap()
            .value
            .is_none()
    );
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(1), wait)
            .await
            .unwrap()
            .unwrap_err()
            .code(),
        Some(ErrorCode::NotConnected)
    );
    assert!(old_events.recv().await.is_err());
    assert!(bus.subscribe_shared_raw().is_retired());
    let new_bus = client.bus().await.unwrap();
    let mut new_events = new_bus.subscribe_event_type(message_event);
    let bob_id = send_text(&client, "Bob's local message").await;
    let event = tokio::time::timeout(Duration::from_secs(1), new_events.recv())
        .await
        .unwrap()
        .unwrap();
    let SdkEvent::Message(MessageEvent::ReceivedBatch { messages, .. }) = event else {
        panic!("expected the new account's local message batch");
    };
    assert!(
        messages
            .iter()
            .any(|message| message.client_msg_id == bob_id)
    );
    client.logout().await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

/// 断线：没有任何别的路径去复活连接——发送不会自己重连；链路立即重开一轮，断线期间发出的消息
/// 在新连接上发出且只发一次；全程同时最多一条连接。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_outage_is_recovered_by_the_link_alone() {
    let (a, ledger, root) = one_access_point("outage").await;
    let client = lab_client(development_endpoints(a.ws_url()), &root, |_| {}).await;
    let (observed, _subscriptions) = Observed::record(&client);
    connect(&client).await;
    wait_connected(&client, Duration::from_secs(10)).await;
    let session = client.connected_apis().await.unwrap();

    let before_cut = observed.statuses.lock().unwrap().len();
    a.relay.cut().await;
    // 首条连接还在补同步时断的报 connecting，上过线的报 switching。
    let after_cut = || {
        observed.statuses.lock().unwrap()[before_cut..]
            .iter()
            .map(|(_, status)| status.phase)
            .collect::<Vec<_>>()
    };
    wait_until(
        "unexpected loss starts a new round",
        Duration::from_secs(5),
        || async {
            after_cut().iter().any(|phase| {
                matches!(
                    phase,
                    ConnectionPhase::Connecting | ConnectionPhase::Switching
                )
            })
        },
    )
    .await;
    assert!(client.session_active_sync());
    assert_eq!(client.current_user_id().await.as_deref(), Some(USER_ID));
    assert_eq!(client.access_token().await.as_deref(), Some("token"));
    assert_eq!(
        session.message_api.current_user_id().await.unwrap(),
        USER_ID
    );
    let offline = send_text(&client, "sent while offline").await;
    wait_until(
        "accepted after the reconnect",
        Duration::from_secs(15),
        || async { observed.accepted_distinct().contains(&offline) },
    )
    .await;
    assert_eq!(a.relay.accepted(), 2, "exactly one new connection");
    assert_eq!(ledger.lock().unwrap().first_arrivals, vec![offline]);
    wait_phase(&client, ConnectionPhase::Online, Duration::from_secs(10)).await;
    assert!(client.is_connected().await);
    assert_eq!(
        client.session_generation_snapshot(),
        session.session_generation()
    );
    assert!(observed.failed.lock().unwrap().is_empty());
    let phases = after_cut();
    assert!(
        !phases.contains(&ConnectionPhase::Reconnecting),
        "the outage goes straight to a new round: {phases:?}"
    );
    let _ = client.logout().await;
}

/// 服务端暂时放不了行（SERVICE_UNAVAILABLE）：服务端明确的故障，对外 `serviceUnavailable`；链路保留会话、
/// 按退避继续，`connect` 照常成功；放行后上线。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_transient_rejection_backs_off_until_admitted() {
    let (a, _ledger, root) = one_access_point("transient").await;
    *a.gate.mode.lock().unwrap() = GateMode::Retryable;
    let client = lab_client(development_endpoints(a.ws_url()), &root, |_| {}).await;
    client
        .connect(USER_ID, Some("token"))
        .await
        .expect("a recoverable rejection keeps the session");
    let waiting = wait_phase(
        &client,
        ConnectionPhase::ServiceUnavailable,
        Duration::from_secs(5),
    )
    .await;
    assert_eq!(waiting.reason.as_deref(), Some("unavailable"));
    assert!(waiting.next_retry_at.is_some());
    *a.gate.mode.lock().unwrap() = GateMode::Admit;
    wait_connected(&client, Duration::from_secs(15)).await;
    assert!(a.gate.attempts.load(Ordering::SeqCst) >= 2);
    let _ = client.logout().await;
}

/// 应用不可用：终止，不再尝试；只能由用户动作离开（重新登录）。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn app_unavailable_terminates_the_link() {
    let (a, _ledger, root) = one_access_point("app").await;
    *a.gate.mode.lock().unwrap() = GateMode::AppUnavailable;
    let client = lab_client(development_endpoints(a.ws_url()), &root, |_| {}).await;
    let Err(error) = client.connect(USER_ID, Some("token")).await else {
        panic!("app unavailable");
    };
    assert_eq!(error.code(), Some(ErrorCode::PermissionDenied), "{error}");
    let status = wait_phase(
        &client,
        ConnectionPhase::ActionRequired,
        Duration::from_secs(5),
    )
    .await;
    assert_eq!(status.reason.as_deref(), Some("appUnavailable"));
    let attempts = a.gate.attempts.load(Ordering::SeqCst);
    client.reconnect_now().await.expect("accepted, but ignored");
    client
        .notify_network_change(NetworkChangeEvent {
            available: true,
            interface: Some("wifi".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(a.gate.attempts.load(Ordering::SeqCst), attempts, "no retry");
    let _ = client.logout().await;
}

/// 被同平台新设备顶下线（结束会话的踢线）：终止，不重连（连回去会把新设备再顶下线）。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_session_ending_kick_needs_the_user() {
    let (a, _ledger, root) = one_access_point("kick").await;
    let client = lab_client(development_endpoints(a.ws_url()), &root, |_| {}).await;
    connect(&client).await;
    wait_connected(&client, Duration::from_secs(10)).await;
    let old = client.connected_apis().await.unwrap();
    *a.gate.mode.lock().unwrap() = GateMode::RequireToken("fresh-token");
    let kick = flare_im_transport::kick::device_conflict_kicked(&DevicePlatform::PC, "new-device");
    a.server
        .broadcast(&frame_with_system_command(kick, Reliability::AtLeastOnce))
        .await
        .expect("kick");
    let status = wait_phase(
        &client,
        ConnectionPhase::ActionRequired,
        Duration::from_secs(5),
    )
    .await;
    assert_eq!(status.reason.as_deref(), Some("kicked"));
    assert!(status.next_retry_at.is_none());
    assert!(!client.is_connected().await);
    assert!(client.session_active_sync());
    assert_eq!(old.message_api.current_user_id().await.unwrap(), USER_ID);
    assert_eq!(
        client.session_generation_snapshot(),
        old.session_generation()
    );
    let accepted = a.relay.accepted();
    client.reconnect_now().await.unwrap();
    client
        .notify_network_change(NetworkChangeEvent {
            available: true,
            interface: Some("wifi".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    client
        .replace_endpoints(development_endpoints(a.ws_url()))
        .await
        .unwrap();
    let still_kicked = client.connection_status().await;
    assert_eq!(still_kicked.phase, ConnectionPhase::ActionRequired);
    assert_eq!(still_kicked.reason.as_deref(), Some("kicked"));
    assert!(still_kicked.next_retry_at.is_none());
    assert_eq!(a.relay.accepted(), accepted, "no reconnect after a kick");

    let rejected = client.connect(USER_ID, None).await.err().unwrap();
    assert_eq!(rejected.code(), Some(ErrorCode::AuthenticationFailed));
    assert!(!client.is_connected().await);
    assert_eq!(a.gate.admitted.load(Ordering::SeqCst), 1);
    let fresh = client
        .login(
            USER_ID,
            Some("fresh-token"),
            LoginDbKind::provided(in_memory_im_provider()),
            |_, _| {},
        )
        .await
        .unwrap();
    wait_phase(&client, ConnectionPhase::Online, Duration::from_secs(10)).await;
    assert!(client.is_connected().await);
    assert_eq!(a.gate.admitted.load(Ordering::SeqCst), 2);
    assert_eq!(client.access_token().await.as_deref(), Some("fresh-token"));
    assert!(fresh.session_generation() > old.session_generation());
    assert!(old.message_api.current_user_id().await.is_err());
    client.logout().await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn logout_requires_a_new_session_even_for_the_same_account() {
    let (a, _, root) = one_access_point("logout").await;
    let client = lab_client(development_endpoints(a.ws_url()), &root, |_| {}).await;
    connect(&client).await;
    wait_phase(&client, ConnectionPhase::Online, Duration::from_secs(10)).await;
    let old = client.connected_apis().await.unwrap();
    let bus = client.bus().await.unwrap();
    let accepted = a.relay.accepted();

    client.logout().await.unwrap();
    let idle = client.connection_status().await;
    assert_eq!(idle.phase, ConnectionPhase::Idle);
    assert!(idle.next_retry_at.is_none());
    assert!(!client.is_connected().await);
    assert!(!client.session_active_sync());
    assert!(client.current_user_id().await.is_none());
    assert!(client.access_token().await.is_none());
    assert!(client.session_generation_snapshot() > old.session_generation());
    assert!(bus.subscribe_shared_raw().is_retired());
    assert_eq!(
        client.reconnect_now().await.unwrap_err().code(),
        Some(ErrorCode::NotConnected)
    );
    assert_eq!(
        client.connect(USER_ID, None).await.err().unwrap().code(),
        Some(ErrorCode::NotConnected)
    );
    assert_eq!(a.relay.accepted(), accepted);

    let fresh = client
        .login(
            USER_ID,
            Some("fresh-token"),
            LoginDbKind::provided(in_memory_im_provider()),
            |_, _| {},
        )
        .await
        .unwrap();
    wait_phase(&client, ConnectionPhase::Online, Duration::from_secs(10)).await;
    assert!(client.session_active_sync());
    assert!(client.is_connected().await);
    assert_eq!(client.access_token().await.as_deref(), Some("fresh-token"));
    assert_eq!(a.relay.accepted(), accepted + 1);
    assert_eq!(fresh.message_api.current_user_id().await.unwrap(), USER_ID);
    assert_eq!(
        old.message_api.current_user_id().await.unwrap_err().code(),
        Some(ErrorCode::NotConnected)
    );
    client.logout().await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

/// 平台报告网络变化：对还在的连接立即验活；半开的连接在验活窗口内被判死，从当前地址重连。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_network_change_probes_a_half_open_link() {
    let (a, _, root) = one_access_point("network-probe").await;
    let client = lab_client(development_endpoints(a.ws_url()), &root, |_| {}).await;
    connect(&client).await;
    wait_connected(&client, Duration::from_secs(10)).await;
    let before = a.relay.accepted();
    a.relay.freeze();
    let changed_at = Instant::now();
    client
        .notify_network_change(NetworkChangeEvent {
            available: true,
            interface: Some("cellular".into()),
            fingerprint_hint: Some("460-01".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    wait_until(
        "a new connection replaced the half-open connection",
        Duration::from_secs(15),
        || async { a.relay.accepted() > before },
    )
    .await;
    assert!(
        changed_at.elapsed() <= Duration::from_secs(12),
        "the probe window (8 s) finds the dead link: {:?}",
        changed_at.elapsed()
    );
    let _ = client.logout().await;
}

/// 没有网络：链路挂起、发件箱不派发（不白耗重试）；网络回来、连接验活通过后消息发出。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_network_suspends_and_the_outbox_waits() {
    let (a, ledger, root) = one_access_point("suspend").await;
    let client = lab_client(development_endpoints(a.ws_url()), &root, |_| {}).await;
    let (observed, _subscriptions) = Observed::record(&client);
    connect(&client).await;
    wait_connected(&client, Duration::from_secs(10)).await;

    client
        .notify_network_change(NetworkChangeEvent {
            available: false,
            ..Default::default()
        })
        .await
        .unwrap();
    wait_phase(
        &client,
        ConnectionPhase::WaitingForNetwork,
        Duration::from_secs(3),
    )
    .await;
    let queued = send_text(&client, "queued while offline").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        ledger.lock().unwrap().first_arrivals.is_empty(),
        "the outbox waits"
    );

    client
        .notify_network_change(NetworkChangeEvent {
            available: true,
            ..Default::default()
        })
        .await
        .unwrap();
    wait_until(
        "sent after the probe passes",
        Duration::from_secs(15),
        || async { observed.accepted_distinct().contains(&queued) },
    )
    .await;
    assert_eq!(a.relay.accepted(), 1, "the surviving link was kept");
    let _ = client.logout().await;
}

/// 平台在 init 之后、登录之前就首报离线，之后对相同状态去重、不再重报：登录新建的链路要沿用它——
/// 登录成功、显示等网络、不去建连、发件箱暂停；网络恢复后正常上线，排队的消息发出且只发一次。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn offline_reported_before_login_carries_into_the_new_link() {
    let (a, ledger, root) = one_access_point("offline-before-login").await;
    let client = IMClient::new();
    client
        .init(
            Some("development".into()),
            Some(SdkConfigOverlay {
                data_url: Some(root.display().to_string()),
                endpoints: Some(development_endpoints(a.ws_url())),
                ..Default::default()
            }),
        )
        .await
        .expect("init");
    client
        .notify_network_change(NetworkChangeEvent {
            available: false,
            interface: Some("wifi".into()),
            ..Default::default()
        })
        .await
        .unwrap();

    let login = client
        .login(
            USER_ID,
            Some("token"),
            LoginDbKind::provided(in_memory_im_provider()),
            |_, _| {},
        )
        .await;
    // 链路自己会恢复（等网络）：登录成功、会话保留，在不在线只看 connection://status。
    if let Err(error) = login {
        panic!("offline login keeps the session and succeeds: {error}");
    }
    let (observed, _subscriptions) = Observed::record(&client);
    wait_phase(
        &client,
        ConnectionPhase::WaitingForNetwork,
        Duration::from_secs(3),
    )
    .await;
    let queued = send_text(&client, "queued before the network came back").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(a.relay.accepted(), 0, "no connection is attempted offline");
    assert!(
        ledger.lock().unwrap().first_arrivals.is_empty(),
        "the outbox waits"
    );

    client
        .notify_network_change(NetworkChangeEvent {
            available: true,
            interface: Some("wifi".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    wait_until(
        "online and the queued message sent",
        Duration::from_secs(15),
        || async { observed.accepted_distinct().contains(&queued) },
    )
    .await;
    wait_phase(&client, ConnectionPhase::Online, Duration::from_secs(10)).await;
    {
        let ledger = ledger.lock().unwrap();
        assert_eq!(ledger.first_arrivals, vec![queued]);
        assert_eq!(ledger.received_total, 1);
    }
    let _ = client.logout().await;
}

/// SDK 托管令牌（配了 `auth`）的离线冷启动：登录时不先签发——离线时登录成功、链路照常起来、显示
/// 等网络，不发签发请求；联网后先签发、再握手上线，排队的消息恰好送达一次。签发请求经 HttpRouter 走到
/// 接入点的 Core API（开发模式即 coreApiUrl）。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sdk_managed_tokens_are_issued_by_the_link_once_the_network_is_back() {
    let (a, ledger, root) = one_access_point("sdk-managed-offline").await;
    let issuer = TokenIssuer::start().await;
    let mut endpoints = development_endpoints(a.ws_url());
    endpoints.base_url = issuer.url.clone();
    let client = IMClient::new();
    client
        .init(
            Some("development".into()),
            Some(SdkConfigOverlay {
                data_url: Some(root.display().to_string()),
                endpoints: Some(endpoints),
                // SDK 托管：签发走 Core API（开发模式即 coreApiUrl）上的标准路径。
                auth: Some(SdkAuthConfig::default()),
                ..Default::default()
            }),
        )
        .await
        .expect("init");
    client
        .notify_network_change(NetworkChangeEvent {
            available: false,
            ..Default::default()
        })
        .await
        .unwrap();

    let login = client
        .login(
            USER_ID,
            None,
            LoginDbKind::provided(in_memory_im_provider()),
            |_, _| {},
        )
        .await;
    // 链路自己会恢复（等网络）：登录成功、会话保留，在不在线只看 connection://status。
    if let Err(error) = login {
        panic!("offline login keeps the session and succeeds: {error}");
    }
    let (observed, _subscriptions) = Observed::record(&client);
    wait_phase(
        &client,
        ConnectionPhase::WaitingForNetwork,
        Duration::from_secs(3),
    )
    .await;
    let queued = send_text(&client, "queued before the token was issued").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(issuer.issued_at().is_empty(), "nothing is issued offline");
    assert_eq!(a.relay.accepted(), 0, "no connection is attempted offline");

    client
        .notify_network_change(NetworkChangeEvent {
            available: true,
            ..Default::default()
        })
        .await
        .unwrap();
    wait_until(
        "online and the queued message sent",
        Duration::from_secs(15),
        || async { observed.accepted_distinct().contains(&queued) },
    )
    .await;
    let issued = issuer.issued_at();
    assert_eq!(issued.len(), 1, "one token for the session");
    assert!(
        issued[0] <= a.relay.accepted_at()[0],
        "the token is issued before the handshake"
    );
    assert!(client.access_token().await.is_some());
    {
        let ledger = ledger.lock().unwrap();
        assert_eq!(ledger.first_arrivals, vec![queued]);
        assert_eq!(ledger.received_total, 1);
    }
    let _ = client.logout().await;
}

/// CONNECT 带上宿主给的应用信息与链路字段；每次重连的连接代数递增。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn connect_carries_the_app_and_the_connection_epoch() {
    let (a, _ledger, root) = one_access_point("connect-metadata").await;
    let client = lab_client(development_endpoints(a.ws_url()), &root, |config| {
        config.app = SdkAppConfig {
            version: Some("3.2.1".into()),
            build: Some(30201),
            distribution: Some("direct".into()),
            channel: Some("stable".into()),
            ..Default::default()
        };
    })
    .await;
    connect(&client).await;
    wait_connected(&client, Duration::from_secs(10)).await;
    let device = a
        .gate
        .last_device
        .lock()
        .unwrap()
        .clone()
        .expect("device info");
    assert_eq!(device.app_version.as_deref(), Some("3.2.1"));
    let metadata = a.gate.last_metadata.lock().unwrap().clone();
    assert_eq!(metadata.get("app_build").map(String::as_str), Some("30201"));
    assert_eq!(
        metadata.get("distribution").map(String::as_str),
        Some("direct")
    );
    let first_epoch: u64 = metadata
        .get("connection_epoch")
        .and_then(|epoch| epoch.parse().ok())
        .expect("connection_epoch");

    a.relay.cut().await;
    wait_until("reconnected", Duration::from_secs(10), || async {
        a.gate.admitted.load(Ordering::SeqCst) >= 2
    })
    .await;
    let second_epoch: u64 = a
        .gate
        .last_metadata
        .lock()
        .unwrap()
        .get("connection_epoch")
        .and_then(|epoch| epoch.parse().ok())
        .expect("connection_epoch");
    assert!(second_epoch > first_epoch);
    let _ = client.logout().await;
}
