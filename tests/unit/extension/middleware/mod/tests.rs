use super::*;

use flare_im_core_protocol_grpc_types::common::Message as ProtoMessage;

use crate::events::{ConnectionEvent, EventBus};

struct AppendTag(&'static str);

#[async_trait]
impl MessageInterceptor for AppendTag {
    async fn before_send(
        &self,
        message: &mut IMMessage,
        _ctx: &MessageMiddlewareContext,
    ) -> Result<()> {
        message
            .attributes
            .entry("middlewareTags".to_string())
            .or_default()
            .push_str(self.0);
        Ok(())
    }
}

struct DropConnectionEvents;

impl EventInterceptor for DropConnectionEvents {
    fn before_publish(&self, event: &mut SdkEvent) -> Result<EventMiddlewareAction> {
        if matches!(event, SdkEvent::Connection(_)) {
            return Ok(EventMiddlewareAction::Drop);
        }
        Ok(EventMiddlewareAction::Continue)
    }
}

fn test_message() -> IMMessage {
    let proto = ProtoMessage {
        client_msg_id: "client-1".to_string(),
        conversation_id: "conversation-1".to_string(),
        sender_id: "user-1".to_string(),
        ..Default::default()
    };
    IMMessage::try_from(proto).unwrap()
}

#[tokio::test]
async fn message_interceptors_run_in_registration_order() {
    let mut chain = MiddlewareChain::new();
    chain.add_message_interceptor(Arc::new(AppendTag("a")));
    chain.add_message_interceptor(Arc::new(AppendTag("b")));

    let ctx = MessageMiddlewareContext::new(MessageOperation::DirectSend);
    let mut message = test_message();

    chain
        .before_send(&crate::runtime::executor::PlatformClock, &mut message, &ctx)
        .await
        .unwrap();

    assert_eq!(
        message.attributes.get("middlewareTags").map(String::as_str),
        Some("ab")
    );
}

#[tokio::test]
async fn event_interceptor_can_drop_event_before_broadcast() {
    let mut chain = MiddlewareChain::new();
    chain.add_event_interceptor(Arc::new(DropConnectionEvents));
    let bus = EventBus::with_middleware(Arc::new(chain));
    let mut rx = bus.subscribe();

    bus.publish(SdkEvent::Connection(ConnectionEvent::Status(
        crate::events::ConnectionStatus::idle(false),
    )));

    let received = tokio::time::timeout(std::time::Duration::from_millis(30), rx.recv()).await;
    assert!(received.is_err());
}
