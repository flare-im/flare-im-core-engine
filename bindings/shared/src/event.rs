use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use flare_im_core_engine::RawSdkEvent;
use flare_im_core_engine::event::{
    ConnectionEvent, ConversationEvent, MessageEvent, NotificationEvent, PluginEvent,
    PresenceChangeOrigin, PresenceDisplay, ReadinessStage, SdkEvent, SyncNotify, SyncPhase,
};
use flare_im_core_engine::model::notification::{NotificationBadgeEvent, NotificationClearEvent};
use flare_im_core_engine::prelude::SyncRunContext;
use flare_im_core_engine::serde_json::{self, Value, json};
use std::fmt::Write as _;

fn message_json(message: &flare_im_core_engine::model::IMMessage) -> Value {
    serde_json::to_value(message).unwrap_or_else(|_| json!({}))
}

fn sync_run_json(run: &SyncRunContext) -> Value {
    json!({
        "runId": run.run_id,
        "trigger": run.trigger.as_str(),
        "scope": run.scope.as_str(),
        "visibility": run.visibility.as_str(),
        "reason": run.reason.as_str(),
    })
}

fn sync_phase_str(phase: &SyncPhase) -> &'static str {
    match phase {
        SyncPhase::Init => "Init",
        SyncPhase::Background => "Background",
    }
}

fn readiness_stage_str(stage: ReadinessStage) -> &'static str {
    match stage {
        ReadinessStage::LocalReady => "LocalReady",
        ReadinessStage::ForegroundFresh => "ForegroundFresh",
        ReadinessStage::Converged => "Converged",
        ReadinessStage::Degraded => "Degraded",
    }
}

fn with_sync_field(mut payload: Value, key: &'static str, value: Value) -> Value {
    if let Some(map) = payload.as_object_mut() {
        map.insert(key.to_string(), value);
    }
    payload
}

pub fn sdk_event_payload(ev: &SdkEvent) -> Option<(&'static str, Value)> {
    let row = match ev {
        SdkEvent::Connection(event) => connection_payload(event),
        SdkEvent::Message(event) => return message_payload(event),
        SdkEvent::Notification(event) => notification_payload(event),
        SdkEvent::Conversation(event) => conversation_payload(event),
        SdkEvent::Sync(event) => sync_payload(event),
        SdkEvent::View(update) => (
            "view.updated",
            serde_json::to_value(update).unwrap_or_else(|_| json!({})),
        ),
        // Extensions publish into the same stream; `source` is the publisher's namespace.
        SdkEvent::Extension(event) => (
            "extension.event",
            json!({
                "source": event.source,
                "eventType": event.event_type,
                "payload": extension_payload(&event.payload),
            }),
        ),
        SdkEvent::Plugin(event) => plugin_payload(event),
    };

    Some(row)
}

fn connection_payload(event: &ConnectionEvent) -> (&'static str, Value) {
    match event {
        ConnectionEvent::Status(status) => (
            "connection.status",
            serde_json::to_value(status).unwrap_or_else(|_| json!({})),
        ),
        ConnectionEvent::SyncStateChanged { state } => (
            "connection.sync_state_changed",
            json!({ "state": format!("{state:?}") }),
        ),
        ConnectionEvent::ServerClock { offset_ms } => (
            "connection.server_clock",
            json!({ "offsetMs": offset_ms, "estimated": true }),
        ),
    }
}

fn message_interaction_payload(event: &MessageEvent) -> Option<(&'static str, Value)> {
    let row = match event {
        MessageEvent::Typing {
            conversation_id,
            event,
        } => (
            "message.typing",
            json!({
                "conversationId": conversation_id,
                "userId": event.user_id,
                "typing": event.typing
            }),
        ),
        MessageEvent::TypingAggregate {
            conversation_id,
            event,
        } => (
            "message.typing_aggregate",
            json!({
                "conversationId": conversation_id,
                "typingUserIds": event.typing_user_ids,
                "typingCount": event.typing_count
            }),
        ),
        MessageEvent::Deleted {
            conversation_id,
            event,
        } => (
            "message.deleted",
            json!({
                "conversationId": conversation_id,
                "messageId": event.server_msg_id,
                "serverMsgId": event.server_msg_id
            }),
        ),
        MessageEvent::ReadReceipt {
            conversation_id,
            event,
        } => (
            "message.read_receipt",
            json!({
                "conversationId": conversation_id,
                "userId": event.user_id,
                "readSeq": event.read_seq,
            }),
        ),
        MessageEvent::PresenceChanged {
            conversation_id,
            event,
            origin,
        } => {
            let display = match *origin {
                PresenceChangeOrigin::Realtime => Some(PresenceDisplay::of_hint(&event.status)),
                PresenceChangeOrigin::Snapshot { online, known } => {
                    PresenceDisplay::of_snapshot(&event.status, online, known)
                }
            };
            (
                "message.presence_changed",
                json!({
                    // A snapshot (a presence read) belongs to no conversation: absent, not "".
                    "conversationId": (!conversation_id.is_empty()).then_some(conversation_id),
                    "userId": event.user_id,
                    "display": display,
                    "status": event.status,
                    "extra": event.attributes
                }),
            )
        }
        MessageEvent::Custom {
            conversation_id,
            event,
        } => (
            "message.custom",
            json!({
                "conversationId": conversation_id,
                "namespace": event.namespace,
                "name": event.name,
                "version": (!event.version.is_empty()).then_some(&event.version),
                // Bytes travel as base64 so every platform reads one string type.
                "payload": BASE64_STANDARD.encode(&event.payload),
                "attributes": event.attributes
            }),
        ),
        _ => return None,
    };
    Some(row)
}

fn message_payload(event: &MessageEvent) -> Option<(&'static str, Value)> {
    let row = match event {
        MessageEvent::Received { message } => ("message.received", message_json(message.as_ref())),
        MessageEvent::ReceivedBatch { messages } => (
            "message.received_batch",
            json!({ "messages": messages.iter().map(message_json).collect::<Vec<_>>() }),
        ),
        MessageEvent::SendAck { ack } => (
            "message.send_ack",
            json!({ "ack": crate::dispatch_support::send_ack_json(ack.as_ref()) }),
        ),
        MessageEvent::SendFailed {
            client_msg_id,
            reason,
            error,
        } => (
            "message.send_failed",
            json!({ "clientMsgId": client_msg_id, "reason": reason, "error": error }),
        ),
        MessageEvent::Recalled {
            conversation_id,
            event,
        } => (
            "message.recalled",
            json!({
                "conversationId": conversation_id,
                "messageId": event.server_msg_id,
                "serverMsgId": event.server_msg_id,
                "recallerId": ""
            }),
        ),
        MessageEvent::Edited {
            conversation_id,
            server_msg_id,
        } => (
            "message.edited",
            json!({
                "conversationId": conversation_id,
                "messageId": server_msg_id,
                "serverMsgId": server_msg_id
            }),
        ),
        MessageEvent::PluginStateChanged {
            conversation_id,
            message_id,
            version,
        } => (
            "message.plugin_state_changed",
            json!({
                "conversationId": conversation_id,
                "messageId": message_id,
                "version": version
            }),
        ),
        MessageEvent::ReadSummariesChanged {
            conversation_id,
            message_ids,
        } => (
            "message.read_summaries_changed",
            json!({
                "conversationId": conversation_id,
                "messageIds": message_ids
            }),
        ),
        MessageEvent::ReactionChanged {
            conversation_id,
            server_msg_id,
            user_id,
            emoji,
            action,
        } => (
            "message.reaction_changed",
            json!({
                "conversationId": conversation_id,
                "serverMsgId": server_msg_id,
                "userId": user_id,
                "emoji": emoji,
                "action": action
            }),
        ),
        _ => return message_interaction_payload(event),
    };
    Some(row)
}

fn notification_payload(event: &NotificationEvent) -> (&'static str, Value) {
    match event {
        NotificationEvent::Received { message } => {
            ("notification.received", message_json(message.as_ref()))
        }
        NotificationEvent::Present(presentation) => (
            "notification.present",
            serde_json::to_value(presentation.as_ref()).unwrap_or_else(|_| json!({})),
        ),
        NotificationEvent::Clear { collapse_ids, all } => (
            "notification.clear",
            serde_json::to_value(NotificationClearEvent {
                collapse_ids: collapse_ids.clone(),
                all: *all,
            })
            .unwrap_or_else(|_| json!({})),
        ),
        NotificationEvent::Badge { count } => (
            "notification.badge",
            serde_json::to_value(NotificationBadgeEvent { count: *count })
                .unwrap_or_else(|_| json!({})),
        ),
        NotificationEvent::SettingsUpdated { settings_version } => (
            "notification.settings_updated",
            json!({ "settingsVersion": settings_version }),
        ),
    }
}

fn conversation_payload(event: &ConversationEvent) -> (&'static str, Value) {
    match event {
        ConversationEvent::Synced { conversation_ids } => (
            "conversation.synced",
            json!({ "conversationIds": conversation_ids }),
        ),
        ConversationEvent::Created { conversation_id } => (
            "conversation.created",
            json!({ "conversationId": conversation_id }),
        ),
        ConversationEvent::Updated { conversation_id } => (
            "conversation.updated",
            json!({ "conversationId": conversation_id }),
        ),
        ConversationEvent::Deleted { conversation_id } => (
            "conversation.deleted",
            json!({ "conversationId": conversation_id }),
        ),
        ConversationEvent::UnreadCountChanged {
            conversation_id,
            unread_count,
        } => (
            "conversation.unread_count_changed",
            json!({ "conversationId": conversation_id, "unreadCount": unread_count }),
        ),
    }
}

fn sync_payload(event: &SyncNotify) -> (&'static str, Value) {
    match event {
        SyncNotify::ResyncNeeded {
            scope,
            reason,
            dropped_events,
        } => (
            "sync.resync_needed",
            json!({
                "scope": scope,
                "reason": reason,
                "droppedEvents": dropped_events
            }),
        ),
        SyncNotify::Started { run } => ("sync.started", sync_run_json(run)),
        SyncNotify::Finished { run, phase } => (
            "sync.finished",
            with_sync_field(sync_run_json(run), "phase", json!(sync_phase_str(phase))),
        ),
        SyncNotify::Failed { run, task, message } => (
            "sync.failed",
            with_sync_field(
                with_sync_field(sync_run_json(run), "task", json!(task)),
                "error",
                json!(message),
            ),
        ),
        SyncNotify::Progress {
            run,
            task,
            progress,
            detail,
        } => (
            "sync.progress",
            with_sync_field(
                with_sync_field(
                    with_sync_field(sync_run_json(run), "task", json!(task)),
                    "progress",
                    json!(progress),
                ),
                "detail",
                json!(detail),
            ),
        ),
        SyncNotify::TaskCompleted { run, task } => (
            "sync.task_completed",
            with_sync_field(sync_run_json(run), "task", json!(task)),
        ),
        SyncNotify::StateChanged { run, state } => (
            "sync.state_changed",
            with_sync_field(sync_run_json(run), "state", json!(format!("{state:?}"))),
        ),
        SyncNotify::Readiness { run, stage } => (
            "sync.readiness",
            with_sync_field(
                sync_run_json(run),
                "stage",
                json!(readiness_stage_str(*stage)),
            ),
        ),
    }
}

fn plugin_payload(event: &PluginEvent) -> (&'static str, Value) {
    match event {
        PluginEvent::Realtime(realtime) => (
            "plugin.realtime",
            json!({
                "pluginId": realtime.plugin_id,
                "packetType": realtime.packet_type,
                "conversationId": realtime.conversation_id,
                "payload": realtime.payload,
                "deliveryId": realtime.delivery_id,
                "expiresAtMs": realtime.expires_at_ms,
            }),
        ),
        PluginEvent::CatalogChanged { version } => {
            ("plugin.catalog_changed", json!({ "version": version }))
        }
        PluginEvent::CapabilityRequest {
            request_id,
            method,
            request,
        } => (
            "plugin.capability_request",
            json!({ "requestId": request_id, "method": method, "request": request }),
        ),
        PluginEvent::Bundle {
            session_id,
            envelope,
            close,
        } => (
            "plugin.bundle_event",
            json!({ "sessionId": session_id, "envelope": envelope, "close": close }),
        ),
    }
}

/// The payload as JSON when its bytes are JSON (what [`ExtensionContext::publish_event`]
/// writes), else the bytes as an array of numbers, as every binary field travels.
///
/// [`ExtensionContext::publish_event`]: flare_im_core_engine::spi::ExtensionContext::publish_event
fn extension_payload(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).unwrap_or_else(|_| json!(bytes))
}

pub fn sdk_event_code(ev: &SdkEvent) -> i32 {
    sdk_event_payload(ev)
        .and_then(|(id, _)| crate::find_event_by_id(id).map(|event| event.c_code))
        .unwrap_or(crate::generated::event_codes::FLARE_EVENT_UNKNOWN)
}

pub fn sdk_event_channel_payload(ev: &SdkEvent) -> Option<(&'static str, Value)> {
    let (id, payload) = sdk_event_payload(ev)?;
    let channel = crate::find_event_by_id(id)?.tauri?;
    Some((channel, payload))
}

pub fn sdk_event_web_payload(ev: &SdkEvent) -> Option<Value> {
    let (channel, payload) = sdk_event_channel_payload(ev)?;
    Some(json!({
        "channel": channel,
        "payload": payload,
    }))
}

pub fn sdk_event_json(ev: &SdkEvent) -> String {
    sdk_event_payload(ev)
        .and_then(|(_, payload)| serde_json::to_string(&payload).ok())
        .unwrap_or_else(|| "{}".to_string())
}

pub fn sdk_event_batch_json<'a, I>(events: I) -> Option<(String, usize)>
where
    I: IntoIterator<Item = &'a RawSdkEvent>,
{
    let mut event_count = 0usize;
    let mut out = String::from("{\"events\":[");

    for event in events {
        let event_type = sdk_event_code(event.event());
        if event_type == crate::generated::event_codes::FLARE_EVENT_UNKNOWN {
            continue;
        }

        let payload = event.cached_json(sdk_event_json);
        if event_count > 0 {
            out.push(',');
        }
        write!(
            &mut out,
            "{{\"eventType\":{event_type},\"payload\":{}",
            payload.as_ref()
        )
        .expect("writing to String cannot fail");
        out.push('}');
        event_count += 1;
    }

    if event_count == 0 {
        return None;
    }

    out.push_str("]}");
    Some((out, event_count))
}

pub fn platform_event_bridge_resync_marker(dropped_events: u64) -> SdkEvent {
    SdkEvent::Sync(SyncNotify::ResyncNeeded {
        scope: "platform_event_bridge".to_string(),
        reason: "platform_event_bridge_lagged".to_string(),
        dropped_events,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dispatch_support::send_ack_json;
    use flare_im_core_engine::EventBus;
    use flare_im_core_engine::model::SendAck;
    use flare_im_core_engine::model::message::send_ack;

    #[test]
    fn an_unknown_presence_snapshot_keeps_its_conversation_and_display_absent() {
        let mut change = MessageEvent::PresenceChanged {
            conversation_id: String::new(),
            event: Default::default(),
            origin: PresenceChangeOrigin::Snapshot {
                online: false,
                known: false,
            },
        };
        if let MessageEvent::PresenceChanged { event, .. } = &mut change {
            event.user_id = "peer".into();
            event.status = "offline".into();
        }
        let (name, payload) = sdk_event_payload(&SdkEvent::Message(change)).unwrap();
        assert_eq!(name, "message.presence_changed");
        assert_eq!(payload["userId"], "peer");
        // A snapshot belongs to no conversation: the decoders take an absent optional as null, never "".
        assert!(payload["conversationId"].is_null());
        assert!(payload["display"].is_null());
    }

    /// `message.send_failed` carries the old `reason` text and the structured `error`, as the
    /// shared golden lays it out.
    #[test]
    fn send_failed_event_wire_matches_the_shared_golden() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../flare-im-core-sdk/sdk-spec/golden/events/send_failed_with_error.json");
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
        let mut golden: Value =
            flare_im_core_engine::serde_json::from_str(&text).expect("golden json");
        golden["error"]["kind"] = json!("rejected");
        let error: flare_im_core_engine::event::SendFailure =
            flare_im_core_engine::serde_json::from_value(golden["error"].clone()).expect("error");
        let event = SdkEvent::Message(MessageEvent::SendFailed {
            client_msg_id: golden["clientMsgId"].as_str().unwrap().to_string(),
            reason: golden["reason"].as_str().unwrap().to_string(),
            error,
        });
        let (name, payload) = sdk_event_payload(&event).expect("send failed payload");
        assert_eq!(name, "message.send_failed");
        assert_eq!(payload, golden);
    }

    /// Extension events reach hosts as `extension.event`: JSON payloads as JSON, other bytes as
    /// numbers, on the contract's code and channel.
    #[test]
    fn extension_events_join_the_binding_event_stream() {
        let event = SdkEvent::custom_extension(
            "example",
            "example.item.changed",
            br#"{"id":"i1","n":9007199254740991}"#.to_vec(),
        );
        let (name, payload) = sdk_event_payload(&event).expect("extension event payload");
        assert_eq!(name, "extension.event");
        assert_eq!(
            payload,
            json!({"source": "example", "eventType": "example.item.changed", "payload": {"id": "i1", "n": 9007199254740991_u64}})
        );
        assert_eq!(
            sdk_event_code(&event),
            crate::generated::event_codes::FLARE_EVENT_EXTENSION
        );
        assert_eq!(
            sdk_event_channel_payload(&event).map(|(channel, _)| channel),
            Some("im://extension")
        );
        let raw = SdkEvent::custom_extension("custom", "blob", vec![0, 255]);
        assert_eq!(
            sdk_event_payload(&raw).unwrap().1["payload"],
            json!([0, 255])
        );
    }

    #[test]
    fn send_ack_event_uses_client_msg_id_when_ack_id_is_absent() {
        let payload = send_ack_json(&SendAck {
            client_msg_id: "client-1".to_string(),
            conversation_id: "conversation-1".to_string(),
            ack_id: None,
            result: None,
        });

        assert_eq!(payload["ackId"], "client-1");
        assert_ne!(payload["ackId"], serde_json::Value::Null);
    }

    #[test]
    fn send_ack_event_payload_wraps_ack_contract() {
        let ack = SendAck {
            client_msg_id: "client-1".to_string(),
            conversation_id: "conversation-1".to_string(),
            ack_id: None,
            result: None,
        };
        let (event, payload) = sdk_event_payload(&SdkEvent::Message(MessageEvent::SendAck {
            ack: Box::new(ack),
        }))
        .expect("send ack should map to sdk event payload");

        assert_eq!(event, "message.send_ack");
        assert!(payload.get("ack").is_some_and(Value::is_object));
        assert_eq!(payload["ack"]["ackId"], "client-1");
        assert_eq!(payload["ack"]["success"], true);
        assert_eq!(payload["ack"]["stage"], "queued");
        assert_eq!(payload["ack"]["errorMessage"], "");
        assert!(payload.get("ackId").is_none());
    }

    #[test]
    fn send_ack_event_distinguishes_server_acceptance_from_persistence() {
        use flare_im_core_engine::model::message::SendAckDurability;

        let mut ack = SendAck::default();
        for (durability, stage) in [
            (SendAckDurability::BrokerAccepted, "accepted"),
            (SendAckDurability::Persisted, "persisted"),
        ] {
            ack.result = Some(send_ack::Result::Accepted(Default::default()));
            if let Some(send_ack::Result::Accepted(accepted)) = &mut ack.result {
                accepted.durability = durability as i32;
            }
            let payload = send_ack_json(&ack);
            assert_eq!(payload["stage"], stage);
            assert_eq!(payload["success"], true);
        }
        ack.result = Some(send_ack::Result::Error(Default::default()));
        assert_eq!(send_ack_json(&ack)["stage"], "failed");
    }

    #[test]
    fn plugin_state_changed_is_forwarded_as_a_message_update() {
        let event = SdkEvent::Message(MessageEvent::PluginStateChanged {
            conversation_id: "conversation-1".to_string(),
            message_id: "server-1".to_string(),
            version: 3,
        });
        let (channel, payload) =
            sdk_event_channel_payload(&event).expect("plugin state should map to channel");

        assert_eq!(channel, "im://message_plugin_state_changed");
        assert_eq!(sdk_event_code(&event), 2022);
        assert_eq!(
            payload,
            json!({"conversationId": "conversation-1", "messageId": "server-1", "version": 3})
        );
    }

    #[test]
    fn plugin_realtime_is_forwarded_with_the_wire_contract_fields() {
        let event = SdkEvent::Plugin(PluginEvent::Realtime(Box::new(
            flare_im_core_engine::event::PluginRealtime {
                plugin_id: "plugin.call".to_string(),
                packet_type: "call.snapshot".to_string(),
                conversation_id: "conversation-1".to_string(),
                payload: json!({"callId": "c-1", "version": 2})
                    .as_object()
                    .cloned()
                    .expect("object"),
                delivery_id: "d-1".to_string(),
                expires_at_ms: 1_730_000_000_000,
            },
        )));
        let (channel, payload) =
            sdk_event_channel_payload(&event).expect("plugin realtime should map to channel");

        assert_eq!(channel, "im://plugin_realtime");
        assert_eq!(sdk_event_code(&event), 7001);
        assert_eq!(
            payload,
            json!({
                "pluginId": "plugin.call",
                "packetType": "call.snapshot",
                "conversationId": "conversation-1",
                "payload": {"callId": "c-1", "version": 2},
                "deliveryId": "d-1",
                "expiresAtMs": 1_730_000_000_000_u64
            })
        );
    }

    #[test]
    fn read_summaries_changed_names_the_conversation_and_its_messages() {
        let event = SdkEvent::Message(MessageEvent::ReadSummariesChanged {
            conversation_id: "group-1".to_string(),
            message_ids: vec!["s-1".to_string(), "s-2".to_string()],
        });
        let (channel, payload) =
            sdk_event_channel_payload(&event).expect("read summaries should map to channel");

        assert_eq!(channel, "im://message_read_summaries_changed");
        assert_eq!(sdk_event_code(&event), 2023);
        assert_eq!(
            payload,
            json!({"conversationId": "group-1", "messageIds": ["s-1", "s-2"]})
        );
        assert_eq!(
            sdk_event_web_payload(&event).expect("web payload")["channel"],
            "im://message_read_summaries_changed"
        );
    }

    #[test]
    fn plugin_catalog_changed_is_forwarded_with_its_version() {
        let event = SdkEvent::Plugin(PluginEvent::CatalogChanged {
            version: "42".to_string(),
        });
        let (channel, payload) =
            sdk_event_channel_payload(&event).expect("catalog change should map to channel");

        assert_eq!(channel, "im://plugin_catalog_changed");
        assert_eq!(sdk_event_code(&event), 7002);
        assert_eq!(payload, json!({"version": "42"}));
    }

    /// NotifyCenter 的三个事件：展示、撤掉、角标，各走自己的通道与事件码。
    #[test]
    fn notification_events_carry_the_presentation_contract() {
        use flare_im_core_engine::model::notification::NotificationPresentation;

        let shown = NotificationPresentation {
            collapse_id: "c:0123456789abcdef0123456789abcdef".into(),
            thread_id: "c:0123456789abcdef0123456789abcdef".into(),
            conversation_id: "conv-1".into(),
            message_id: "m-7".into(),
            seq: 7,
            title: "Team".into(),
            body: "Ann: hi".into(),
            count: 2,
            sound: true,
            vibrate: false,
            channel: "messages".into(),
            surface: "inApp".into(),
            route: None,
        };
        let present = SdkEvent::Notification(NotificationEvent::Present(Box::new(shown.clone())));
        let (channel, payload) = sdk_event_channel_payload(&present).expect("present channel");
        assert_eq!(channel, "im://notification_present");
        assert_eq!(sdk_event_code(&present), 3503);
        assert_eq!(
            payload,
            json!({
                "collapseId": "c:0123456789abcdef0123456789abcdef",
                "threadId": "c:0123456789abcdef0123456789abcdef",
                "conversationId": "conv-1",
                "messageId": "m-7",
                "seq": 7,
                "title": "Team",
                "body": "Ann: hi",
                "count": 2,
                "sound": true,
                "vibrate": false,
                "channel": "messages",
                "surface": "inApp"
            })
        );
        // 业务给了点击目标就原样带上，没有就不出现这个键。
        let routed = SdkEvent::Notification(NotificationEvent::Present(Box::new(
            NotificationPresentation {
                route: Some("app:requests".into()),
                ..shown
            },
        )));
        let (_, payload) = sdk_event_channel_payload(&routed).expect("present channel");
        assert_eq!(payload["route"], "app:requests");

        let clear = SdkEvent::Notification(NotificationEvent::Clear {
            collapse_ids: vec!["c:1".into()],
            all: false,
        });
        let (channel, payload) = sdk_event_channel_payload(&clear).expect("clear channel");
        assert_eq!(channel, "im://notification_clear");
        assert_eq!(sdk_event_code(&clear), 3504);
        assert_eq!(payload, json!({"collapseIds": ["c:1"], "all": false}));

        let badge = SdkEvent::Notification(NotificationEvent::Badge { count: 12 });
        let (channel, payload) = sdk_event_channel_payload(&badge).expect("badge channel");
        assert_eq!(channel, "im://notification_badge");
        assert_eq!(sdk_event_code(&badge), 3505);
        assert_eq!(payload, json!({"count": 12}));

        let updated = SdkEvent::Notification(NotificationEvent::SettingsUpdated {
            settings_version: 0,
        });
        let (channel, payload) = sdk_event_channel_payload(&updated).expect("settings channel");
        assert_eq!(channel, "im://notification_settings_updated");
        assert_eq!(sdk_event_code(&updated), 3506);
        assert_eq!(payload, json!({"settingsVersion": 0}));
    }

    #[test]
    fn plugin_capability_requests_reach_hosts_with_their_request_id() {
        let event = SdkEvent::Plugin(PluginEvent::CapabilityRequest {
            request_id: 7,
            method: "captureDocument".to_string(),
            request: json!({"pluginId": "example.identity", "side": "front"}),
        });
        let (channel, payload) =
            sdk_event_channel_payload(&event).expect("capability request should map to channel");

        assert_eq!(channel, "im://plugin_capability_request");
        assert_eq!(sdk_event_code(&event), 7003);
        assert_eq!(
            payload,
            json!({"requestId": 7, "method": "captureDocument",
                   "request": {"pluginId": "example.identity", "side": "front"}})
        );
    }

    #[test]
    fn plugin_bundle_events_reach_hosts_with_their_session() {
        let event = SdkEvent::Plugin(PluginEvent::Bundle {
            session_id: "s1".to_string(),
            envelope: Some(r#"{"bridge":1,"type":"event","event":"catalog.changed"}"#.into()),
            close: None,
        });
        let (channel, payload) =
            sdk_event_channel_payload(&event).expect("bundle event should map to channel");

        assert_eq!(channel, "im://plugin_bundle_event");
        assert_eq!(sdk_event_code(&event), 7004);
        assert_eq!(payload["sessionId"], "s1");
        assert_eq!(payload["close"], json!(null));
    }

    #[test]
    fn platform_event_bridge_resync_marker_uses_canonical_contract_event() {
        let event = platform_event_bridge_resync_marker(3);
        let (channel, payload) =
            sdk_event_channel_payload(&event).expect("resync marker should map to channel");

        assert_eq!(channel, "im://resync_needed");
        assert_eq!(
            payload.get("scope").and_then(Value::as_str),
            Some("platform_event_bridge")
        );
        assert_eq!(
            payload.get("reason").and_then(Value::as_str),
            Some("platform_event_bridge_lagged")
        );
        assert_eq!(
            payload.get("droppedEvents").and_then(Value::as_u64),
            Some(3)
        );
    }

    #[test]
    fn sync_started_payload_includes_run_context_for_warm_calibration() {
        let run = SyncRunContext::warm_start();
        let (_id, payload) =
            sdk_event_payload(&SdkEvent::Sync(SyncNotify::Started { run })).unwrap();

        assert_eq!(
            payload.get("trigger").and_then(Value::as_str),
            Some("WarmStartupCalibration")
        );
        assert_eq!(
            payload.get("visibility").and_then(Value::as_str),
            Some("NonBlocking")
        );
        assert_eq!(
            payload.get("reason").and_then(Value::as_str),
            Some("WarmStartupCalibration")
        );
        assert!(
            payload
                .get("runId")
                .and_then(Value::as_str)
                .is_some_and(|id| !id.is_empty())
        );
    }

    #[test]
    fn sync_readiness_maps_to_contract_channel_with_stage() {
        let event = SdkEvent::Sync(SyncNotify::Readiness {
            run: SyncRunContext::warm_start(),
            stage: ReadinessStage::ForegroundFresh,
        });
        let (channel, payload) =
            sdk_event_channel_payload(&event).expect("readiness should map to channel");

        assert_eq!(channel, "im://sync_readiness");
        assert_eq!(
            payload.get("stage").and_then(Value::as_str),
            Some("ForegroundFresh")
        );
        assert_eq!(
            payload.get("trigger").and_then(Value::as_str),
            Some("WarmStartupCalibration")
        );
    }

    #[test]
    fn sdk_event_batch_json_uses_stable_event_codes_and_payloads() {
        let bus = EventBus::new();
        let mut rx = bus.subscribe_shared_raw();

        bus.publish(SdkEvent::Connection(ConnectionEvent::Status(
            flare_im_core_engine::event::ConnectionStatus::idle(false),
        )));
        bus.publish(SdkEvent::Connection(ConnectionEvent::Status(
            flare_im_core_engine::event::ConnectionStatus {
                phase: flare_im_core_engine::event::ConnectionPhase::ActionRequired,
                reason: Some("kicked".to_string()),
                ..flare_im_core_engine::event::ConnectionStatus::idle(false)
            },
        )));

        let first = rx.try_recv().expect("first event");
        let second = rx.try_recv().expect("second event");
        let (json, event_count) =
            sdk_event_batch_json([first.as_ref(), second.as_ref()]).expect("batch json");

        assert_eq!(event_count, 2);
        let value: Value = serde_json::from_str(&json).expect("batch JSON parses");
        let events = value
            .get("events")
            .and_then(Value::as_array)
            .expect("events array");
        assert_eq!(events.len(), 2);
        assert_eq!(
            events[0].get("eventType").and_then(Value::as_i64),
            Some(1010)
        );
        assert_eq!(
            events[1].get("eventType").and_then(Value::as_i64),
            Some(1010)
        );
        assert_eq!(
            events[1]
                .get("payload")
                .and_then(|payload| payload.get("phase"))
                .and_then(Value::as_str),
            Some("actionRequired")
        );
        assert_eq!(
            events[1]
                .get("payload")
                .and_then(|payload| payload.get("reason"))
                .and_then(Value::as_str),
            Some("kicked")
        );
    }
}
