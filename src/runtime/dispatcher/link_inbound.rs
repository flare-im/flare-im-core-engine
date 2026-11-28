use std::sync::Arc;

use crate::domain::link::port::InboundSink;
use crate::infrastructure::protocol::codec::downlink::DownlinkPayload;
use crate::runtime::link::ConnectionEpoch;

use super::Dispatcher;

/// A single socket dispatches through its own lease on the connection epoch.
pub(crate) struct LinkInbound {
    dispatcher: Arc<Dispatcher>,
    epoch: ConnectionEpoch,
}

impl LinkInbound {
    pub(crate) fn new(dispatcher: Arc<Dispatcher>, epoch: ConnectionEpoch) -> Self {
        Self { dispatcher, epoch }
    }
}

#[async_trait::async_trait]
impl InboundSink<DownlinkPayload, flare_im_transport::TransportError> for LinkInbound {
    fn observe_server_time(&self, server_ms: u64) {
        self.dispatcher.server_clock().observe_server_ms(server_ms);
    }

    async fn dispatch(
        &self,
        packet: DownlinkPayload,
        epoch: u64,
    ) -> flare_im_transport::error::Result<()> {
        self.dispatcher
            .dispatch_from_link(packet, self.epoch.lease(epoch))
            .await
    }
}
