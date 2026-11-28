use std::sync::Arc;

use tokio::sync::RwLock;
use tokio::time::{Duration, timeout};

use super::{SdkEngine, SdkEngineConfig};
use crate::application::commands::notification::{
    NotificationHandlerRegistry, NotificationInboundPipeline,
};
use crate::application::commands::{EventDeduper, MessageDeduper};
use crate::domain::IMMessage;
use crate::events::EventBus;
use crate::extension::metrics::MetricsRecorder;
use crate::extension::middleware::MiddlewareChain;
use crate::infrastructure::persistence::memory_im::in_memory_im_provider;
use crate::infrastructure::protocol::{Codec, ProtobufCodec};
use crate::runtime::assembler::device_config::SdkConfig;
use crate::runtime::assembler::device_config::SocketTransport;
use crate::runtime::link::{ConnectionPhase, ConnectionRuntime};
use crate::runtime::session::CurrentUserIdStore;

fn test_engine(current_user_id: CurrentUserIdStore) -> SdkEngine {
    let stores = in_memory_im_provider();
    let bus = EventBus::new();
    let message_deduper = MessageDeduper::new(Some(8));
    SdkEngine::new(SdkEngineConfig {
        stores,
        chain: Arc::new(MiddlewareChain::new()),
        transport: SocketTransport::new(SdkConfig::default()),
        current_user_id,
        codec: Arc::new(ProtobufCodec) as Arc<dyn Codec>,
        bus: bus.clone(),
        sync_response_handler: None,
        session_sync: None,
        conversation_summary_sync: None,
        event_deduper: EventDeduper::new(Some(8)),
        message_deduper: message_deduper.clone(),
        notification_pipeline: NotificationInboundPipeline::new(
            Arc::new(NotificationHandlerRegistry::new()),
            message_deduper,
            bus,
        ),
        ack_timeout_secs: Some(60),
        ack_max_retries: Some(3),
        ack_max_in_flight: Some(4),
        metrics: MetricsRecorder::disabled(),
        connection: Arc::new(ConnectionRuntime::default()),
        network_available: true,
        device_id: "device-1".to_string(),
        locale: None,
        realtime_handlers: None,
    })
}

#[tokio::test]
async fn a_new_engine_is_idle_until_a_session_starts_its_link() {
    let engine = test_engine(Arc::new(RwLock::new(String::new())));
    assert_eq!(engine.connection_status().phase, ConnectionPhase::Idle);
    assert_eq!(engine.state(), crate::domain::SdkState::Disconnected);
}

#[tokio::test]
async fn deactivate_local_session_clears_user_and_stops_reliable_queue() {
    let current_user_id = Arc::new(RwLock::new("u1".to_string()));
    let engine = test_engine(current_user_id.clone());
    let queue = engine
        .reliable_queue()
        .expect("in-memory provider exposes pending send store");

    engine.deactivate_local_session().await;

    assert_eq!(engine.current_user_id().await, "");
    assert_eq!(current_user_id.read().await.as_str(), "");

    let mut message = IMMessage::new(flare_proto::common::Message::default());
    message.client_msg_id = "client-after-logout".to_string();
    message.conversation_id = "conv-after-logout".to_string();
    message.sender_id = "u1".to_string();

    let result = timeout(Duration::from_millis(200), queue.enqueue(message)).await;
    assert!(
        matches!(result, Ok(Err(_))),
        "shutdown queue must reject stale enqueue attempts"
    );
}
