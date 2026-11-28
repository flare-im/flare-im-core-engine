//! 与 flare-signaling/gateway 协议对齐：处理 PayloadCommand（Message/Event/Ack/Data）。
//! 网关下发：MESSAGE 推送=Payload(type=Message)、SendAck=Payload(type=Ack, payload=encoded Ack(Send))。

use std::sync::Arc;

use crate::error::Result;
use async_trait::async_trait;
use flare_im_transport::client::builder::flare::MessageListener;
use flare_im_transport::client::link::DisconnectReason;
use flare_im_transport::compression;
use flare_im_transport::protocol::Frame;
use flare_im_transport::protocol::flare::core::commands::command::Type as CommandType;
use flare_im_transport::protocol::flare::core::commands::payload_command::Type as PayloadType;
use flare_im_transport::protocol::flare::core::commands::system_command::Type as SystemType;
use flare_proto::common::ack::Payload as AckPayload;
use flare_proto::common::{Ack, DeviceStateAck};
use prost::Message;
use tracing::{debug, warn};

use crate::infrastructure::protocol::downlink::DownlinkPayload;
use crate::infrastructure::protocol::{Codec, MAX_DOWNLINK_PAYLOAD_BYTES};
use crate::runtime::Dispatcher;
use crate::runtime::link::{DeviceReach, LinkSignal, LinkSignals};

/// Socket 推送处理器 — 实现 flare-im-transport `MessageListener`。
///
/// 每条连接一个处理器，带着那条连接的代数：链路状态机换了连接之后，旧连接迟到的帧与断开
/// 一律丢弃，不会被重复处理，也不会把刚连上的新连接当成断了。
pub struct SocketHandler {
    dispatcher: Arc<Dispatcher>,
    codec: Arc<dyn Codec>,
    epoch: u64,
    signals: LinkSignals,
    /// 设备状态的应答记在这里：托管交接在等它。
    reach: Arc<DeviceReach>,
}

impl SocketHandler {
    pub(crate) fn new(
        dispatcher: Arc<Dispatcher>,
        codec: Arc<dyn Codec>,
        epoch: u64,
        signals: LinkSignals,
        reach: Arc<DeviceReach>,
    ) -> Self {
        Self {
            dispatcher,
            codec,
            epoch,
            signals,
            reach,
        }
    }

    fn is_current(&self) -> bool {
        self.signals.epoch().is_current(self.epoch)
    }

    /// `DEVICE_STATE_ACK`：服务端已按上报的状态生效。同一条连接上帧按写出顺序到达，所以它之前
    /// 服务端写出的帧此刻都已到达。
    fn on_device_state_ack(&self, data: &[u8]) {
        match DeviceStateAck::decode(data) {
            Ok(ack) => {
                let state = ack.state();
                debug!(epoch = self.epoch, ?state, "device state acknowledged");
                self.reach.on_state_ack(state);
            }
            Err(error) => warn!(%error, "DEVICE_STATE_ACK payload did not decode; ignored"),
        }
    }
}

#[async_trait]
impl MessageListener for SocketHandler {
    async fn on_message(&self, frame: &Frame) -> flare_im_transport::error::Result<Option<Frame>> {
        if !self.is_current() {
            debug!(
                frame_id = %frame.message_id,
                epoch = self.epoch,
                "dropped a frame from a superseded connection"
            );
            return Ok(None);
        }
        // A payload frame was built by the server and carries its clock: a sample for the
        // server clock estimate. System frames are left out, the local transport synthesizes
        // some of them (a PONG for a WebSocket-level pong) with the device clock.
        if matches!(
            frame.command.as_ref().and_then(|cmd| cmd.r#type.as_ref()),
            Some(CommandType::Payload(_))
        ) {
            self.dispatcher
                .server_clock()
                .observe_server_ms(frame.timestamp);
        }

        let Some(ref cmd) = frame.command else {
            return Ok(None);
        };
        let Some(ref cmd_type) = cmd.r#type else {
            return Ok(None);
        };
        tracing::debug!(
            frame_id = %frame.message_id,
            cmd = ?cmd_type,
            "on_message: receive command",
        );

        // 系统帧里只有设备状态的应答归这里处理，其余（PONG、KICKED、CLOSE）传输层已经处理过。
        // 后台里的 PONG 另外告诉链路状态机：一次后台心跳得到了应答，心跳学习按它拉长间隔。
        if let CommandType::System(system) = cmd_type {
            if system.r#type == SystemType::DeviceStateAck as i32 {
                self.on_device_state_ack(&system.data);
            } else if system.r#type == SystemType::Pong as i32 && !self.reach.is_foreground() {
                self.signals.send(LinkSignal::Beat { epoch: self.epoch });
            }
            return Ok(None);
        }

        // 与 flare-signaling gateway 一致：Frame.command 为 Payload(PayloadCommand)，type 1=Message 2=Event 3=Ack 4=Data
        if let CommandType::Payload(payload_cmd) = cmd_type {
            let pt = payload_cmd.r#type;
            // PayloadType::Ack (3)：网关对 MESSAGE 的回执，payload 为 flare_proto::common::Ack(SendAck)
            if pt == PayloadType::Ack as i32 {
                let payload = ensure_decompressed_payload(&payload_cmd.payload);
                if payload_exceeds_budget(&payload, frame.message_id.as_str(), pt, "ack") {
                    return Ok(None);
                }
                if let Ok(ack) = Ack::decode(payload.as_slice()) {
                    match ack.payload {
                        Some(AckPayload::Send(send_ack)) => {
                            let accepted =
                                send_ack.result.as_ref().and_then(|result| match result {
                                    flare_proto::common::send_ack::Result::Accepted(accepted) => {
                                        Some(accepted)
                                    }
                                    _ => None,
                                });
                            let error = send_ack.result.as_ref().and_then(|result| match result {
                                flare_proto::common::send_ack::Result::Error(error) => Some(error),
                                _ => None,
                            });
                            debug!(
                                frame_id = %frame.message_id,
                                client_msg_id = %send_ack.client_msg_id,
                                server_msg_id = %accepted.map(|a| a.server_msg_id.as_str()).unwrap_or_default(),
                                conversation_seq = accepted.map(|a| a.conversation_seq).unwrap_or_default(),
                                error_code = error.map(|e| e.code).unwrap_or_default(),
                                error_message = %error.map(|e| e.message.as_str()).unwrap_or_default(),
                                "received SendAck (PayloadCommand Ack), dispatching to bus"
                            );
                            let payload = DownlinkPayload::SendAck(send_ack.clone());
                            if let Err(error) = self
                                .dispatcher
                                .dispatch_from_link(payload, self.signals.epoch().lease(self.epoch))
                                .await
                            {
                                warn!(
                                    frame_id = %frame.message_id,
                                    client_msg_id = %send_ack.client_msg_id,
                                    error = %error,
                                    "dispatch SendAck to bus failed"
                                );
                            }
                        }
                        Some(AckPayload::Event(event_ack)) => {
                            debug!(
                                frame_id = %frame.message_id,
                                event_id = %event_ack.event_id,
                                attributes = ?event_ack.attributes,
                                "received EventAck (PayloadCommand Ack)"
                            );
                        }
                        Some(_) | None => {}
                    }
                } else {
                    warn!(
                        frame_id = %frame.message_id,
                        payload_len = payload_cmd.payload.len(),
                        "payload decode as Ack failed, ignored"
                    );
                }
                return Ok(None);
            }
            // PayloadType::Message (1) / Data (4) / Event (2)：内层为 MessagePush / Event / EventEnvelope / DataPacket…（与网关下行约定一致）
            if pt == PayloadType::Message as i32
                || pt == PayloadType::Data as i32
                || pt == PayloadType::Event as i32
            {
                let payload = ensure_decompressed_payload(&payload_cmd.payload);
                if payload_exceeds_budget(&payload, frame.message_id.as_str(), pt, "downlink") {
                    return Ok(None);
                }
                match self.codec.decode_server_payload(pt, &payload) {
                    Ok(downlink) => {
                        debug!(
                            frame_id = %frame.message_id,
                            payload_type = pt,
                            "received push/data/event frame, dispatching to bus"
                        );
                        if let Err(error) = self
                            .dispatcher
                            .dispatch_from_link(downlink, self.signals.epoch().lease(self.epoch))
                            .await
                        {
                            warn!(
                                frame_id = %frame.message_id,
                                payload_type = pt,
                                error = %error,
                                "dispatch push/data/event frame to bus failed"
                            );
                        }
                    }
                    Err(e) => {
                        warn!(
                            frame_id = %frame.message_id,
                            payload_len = payload_cmd.payload.len(),
                            error = %e,
                            "payload decode as downlink failed, ignored"
                        );
                    }
                }
            }
        }
        Ok(None)
    }

    /// flare-im-transport 以类型化原因报连接结束（对端关闭、读写出错、心跳判死、被踢、计划性关闭、主动断开），
    /// 恰好一次。原样交给链路状态机：怎么恢复（换入口、窗口内重连、终止）由它按原因决定，这里不做判断。
    async fn on_disconnect(
        &self,
        reason: &DisconnectReason,
    ) -> flare_im_transport::error::Result<()> {
        if !self.is_current() {
            debug!(epoch = self.epoch, %reason, "ignored the end of a superseded connection");
            return Ok(());
        }
        self.signals.send(LinkSignal::Lost {
            epoch: self.epoch,
            reason: reason.clone(),
        });
        Ok(())
    }
}

/// 若 payload 为 Gzip 等压缩数据则解压，否则返回原数据（与 chatroom_client 一致，协商 Gzip 时服务端可能下发的压缩 payload）。
fn ensure_decompressed_payload(payload: &[u8]) -> Vec<u8> {
    match compression::auto_decompress(payload) {
        Ok((decompressed, _)) => decompressed,
        Err(_) => payload.to_vec(),
    }
}

fn payload_exceeds_budget(payload: &[u8], frame_id: &str, payload_type: i32, label: &str) -> bool {
    if payload.len() <= MAX_DOWNLINK_PAYLOAD_BYTES {
        return false;
    }
    warn!(
        frame_id = %frame_id,
        payload_type,
        payload_len = payload.len(),
        max_payload_len = MAX_DOWNLINK_PAYLOAD_BYTES,
        label,
        "payload exceeds downlink budget, ignored"
    );
    true
}

#[cfg(test)]
#[path = "../../../../tests/unit/infrastructure/transport/socket/socket_handler/tests.rs"]
mod tests;
