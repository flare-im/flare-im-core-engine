use super::*;

fn ts_event_code_const_name(id: &str) -> String {
    format!(
        "EVENT_CODE_{}",
        snake_case(&id.replace('.', "_")).to_ascii_uppercase()
    )
}

fn ts_event_decoder_expr(entry: &TypescriptEventRegistryEntry) -> String {
    match entry.id.as_str() {
        "connection.status" => "connectionStatusEvent(payload)".to_string(),
        "connection.sync_state_changed" => "connectionSyncStateEvent(payload)".to_string(),
        "connection.server_clock" => "connectionServerClockEvent(payload)".to_string(),
        "message.received" => "messageReceivedEvent(payload)".to_string(),
        "message.received_batch" => "messageReceivedBatchEvent(payload)".to_string(),
        "message.send_ack" => "messageSendAckEvent(payload)".to_string(),
        "message.send_failed" => "messageSendFailedEvent(payload)".to_string(),
        "message.recalled" => {
            "messageMutationEvent(MessageEventName.Recalled, \"recalled\", payload)".to_string()
        }
        "message.edited" => {
            "messageMutationEvent(MessageEventName.Edited, \"edited\", payload)".to_string()
        }
        "message.deleted" => {
            "messageMutationEvent(MessageEventName.Deleted, \"deleted\", payload)".to_string()
        }
        "message.pinned" => {
            "messageMutationEvent(MessageEventName.Pinned, \"pinned\", payload)".to_string()
        }
        "message.unpinned" => {
            "messageMutationEvent(MessageEventName.Unpinned, \"unpinned\", payload)".to_string()
        }
        "message.plugin_state_changed" => {
            "messageMutationEvent(MessageEventName.PluginStateChanged, \"plugin_state_changed\", payload)"
                .to_string()
        }
        "message.marked" => {
            "messageMutationEvent(MessageEventName.Marked, \"marked\", payload)".to_string()
        }
        "message.unmarked" => {
            "messageMutationEvent(MessageEventName.Unmarked, \"unmarked\", payload)".to_string()
        }
        "message.retention_scheduled" => {
            "messageMutationEvent(MessageEventName.RetentionScheduled, \"retention_scheduled\", payload)"
                .to_string()
        }
        "message.retention_expired" => {
            "messageMutationEvent(MessageEventName.RetentionExpired, \"retention_expired\", payload)"
                .to_string()
        }
        "message.retention_purged" => {
            "messageMutationEvent(MessageEventName.RetentionPurged, \"retention_purged\", payload)"
                .to_string()
        }
        "message.typing" => "typingEvent(payload)".to_string(),
        "message.typing_aggregate" => "typingAggregateEvent(payload)".to_string(),
        "message.reaction_changed" => "reactionChangedEvent(payload)".to_string(),
        "message.read_receipt" => "readReceiptEvent(payload)".to_string(),
        "message.presence_changed" => "presenceChangedEvent(payload)".to_string(),
        "message.custom" => "messageCustomEvent(payload)".to_string(),
        "message.read_summaries_changed" => "readSummariesChangedEvent(payload)".to_string(),
        "conversation.synced" => {
            "conversationEvent(ConversationEventName.Synced, \"synced\", payload)".to_string()
        }
        "conversation.created" => {
            "conversationEvent(ConversationEventName.Created, \"created\", payload)".to_string()
        }
        "conversation.updated" => {
            "conversationEvent(ConversationEventName.Updated, \"updated\", payload)".to_string()
        }
        "conversation.unread_count_changed" => {
            "conversationEvent(ConversationEventName.UnreadCountChanged, \"unread_count_changed\", payload)"
                .to_string()
        }
        "conversation.deleted" => {
            "conversationEvent(ConversationEventName.Deleted, \"deleted\", payload)".to_string()
        }
        "notification.received" => "notificationReceivedEvent(payload)".to_string(),
        "notification.present" => "notificationPresentEvent(payload)".to_string(),
        "notification.clear" => "notificationClearEvent(payload)".to_string(),
        "notification.badge" => "notificationBadgeEvent(payload)".to_string(),
        "notification.settings_updated" => "notificationSettingsUpdatedEvent(payload)".to_string(),
        "sync.started" => "syncEvent(SyncEventName.Started, \"started\", payload)".to_string(),
        "sync.finished" => "syncEvent(SyncEventName.Finished, \"finished\", payload)".to_string(),
        "sync.failed" => "syncEvent(SyncEventName.Failed, \"failed\", payload)".to_string(),
        "sync.task_completed" => {
            "syncEvent(SyncEventName.TaskCompleted, \"task_completed\", payload)".to_string()
        }
        "sync.state_changed" => {
            "syncEvent(SyncEventName.StateChanged, \"state_changed\", payload)".to_string()
        }
        "sync.resync_needed" => {
            "syncEvent(SyncEventName.ResyncNeeded, \"resync_needed\", payload)".to_string()
        }
        "sync.readiness" => {
            "syncEvent(SyncEventName.Readiness, \"readiness\", payload)".to_string()
        }
        "sync.progress" => "syncProgressEvent(payload)".to_string(),
        "view.updated" => "viewUpdatedEvent(payload)".to_string(),
        "extension.event" => "extensionEvent(payload)".to_string(),
        "plugin.realtime" => "pluginRealtimeEvent(payload)".to_string(),
        "plugin.catalog_changed" => "pluginCatalogChangedEvent(payload)".to_string(),
        "plugin.capability_request" => "pluginCapabilityRequestEvent(payload)".to_string(),
        "plugin.bundle_event" => "pluginBundleEvent(payload)".to_string(),
        _ => "undefined".to_string(),
    }
}

pub(super) fn emit_typescript_native_event_decoder(
    event_registry: &[TypescriptEventRegistryEntry],
) -> Vec<String> {
    let mut lines = Vec::new();
    for entry in event_registry {
        lines.push(format!(
            "const {} = {};",
            ts_event_code_const_name(&entry.id),
            entry.code
        ));
    }
    lines.extend([
        String::new(),
        "const WEB_EVENT_TYPE_BY_CHANNEL: Record<string, number> = {".to_string(),
    ]);
    for entry in event_registry {
        if let Some(channel) = &entry.web_channel {
            lines.push(format!(
                "  {}: {},",
                json_quote(channel),
                ts_event_code_const_name(&entry.id)
            ));
        }
    }
    lines.extend(
        include_str!("../../../../templates/typescript-adapter/events/decoder.ts")
            .lines()
            .map(str::to_owned),
    );
    for entry in event_registry {
        lines.push(format!(
            "    case {}: return {};",
            ts_event_code_const_name(&entry.id),
            ts_event_decoder_expr(entry)
        ));
    }
    lines.extend([
        "    default: return {".to_string(),
        "      type: 'unknown',".to_string(),
        "      name: 'unknown',".to_string(),
        "      event: 'unknown',".to_string(),
        "      eventType,".to_string(),
        "      payload,".to_string(),
        "    };".to_string(),
        "  }".to_string(),
        "}".to_string(),
        String::new(),
    ]);
    lines
}
