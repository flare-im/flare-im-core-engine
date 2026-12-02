use super::*;
use decoder::emit_typescript_native_event_decoder;

mod decoder;

fn ts_listener_payload_type(payload: &str) -> &str {
    if payload == "ProgressEvent" {
        "SdkProgressEvent"
    } else {
        payload
    }
}

fn ts_listener_predicate_expr(name: &str) -> Option<&'static str> {
    match name {
        "onInitializing" => Some("lifecycleNameIs(event, LifecycleEventName.Initializing)"),
        "onInitialized" => Some("lifecycleNameIs(event, LifecycleEventName.Initialized)"),
        "onInitFailed" => Some("lifecycleNameIs(event, LifecycleEventName.InitFailed)"),
        "onLoginSucceeded" => Some("lifecycleNameIs(event, LifecycleEventName.LoginSucceeded)"),
        "onLoginFailed" => Some("lifecycleNameIs(event, LifecycleEventName.LoginFailed)"),
        "onLoggedOut" => Some("lifecycleNameIs(event, LifecycleEventName.LoggedOut)"),
        "onDisposed" => Some("lifecycleNameIs(event, LifecycleEventName.Disposed)"),
        "onConnectionStatusChanged" => {
            Some("eventEventIs(event, 'connection', ConnectionEventName.Status)")
        }
        "onMessageReceived" => Some("eventEventIs(event, 'message', MessageEventName.Received)"),
        "onMessageReceivedBatch" => {
            Some("eventEventIs(event, 'message', MessageEventName.ReceivedBatch)")
        }
        "onMessageSendAck" => Some("eventEventIs(event, 'message', MessageEventName.SendAck)"),
        "onMessageSendFailed" => {
            Some("eventEventIs(event, 'message', MessageEventName.SendFailed)")
        }
        "onMessageRecalled" => Some("eventNameIs(event, 'message', MessageEventName.Recalled)"),
        "onMessageEdited" => Some("eventNameIs(event, 'message', MessageEventName.Edited)"),
        "onMessageDeleted" => Some("eventNameIs(event, 'message', MessageEventName.Deleted)"),
        "onMessageReadReceipt" => {
            Some("eventEventIs(event, 'message', MessageEventName.ReadReceipt)")
        }
        "onMessageReactionChanged" => {
            Some("eventEventIs(event, 'message', MessageEventName.ReactionChanged)")
        }
        "onInputStatusChanged" => Some("eventEventIs(event, 'message', MessageEventName.Typing)"),
        "onTypingAggregateChanged" => {
            Some("eventEventIs(event, 'message', MessageEventName.TypingAggregate)")
        }
        "onMessagePinned" => Some("eventNameIs(event, 'message', MessageEventName.Pinned)"),
        "onMessageUnpinned" => Some("eventNameIs(event, 'message', MessageEventName.Unpinned)"),
        "onMessagePluginStateChanged" => {
            Some("eventNameIs(event, 'message', MessageEventName.PluginStateChanged)")
        }
        "onViewUpdated" => Some("eventTypeIs(event, 'view')"),
        "onNewConversation" => {
            Some("eventNameIs(event, 'conversation', ConversationEventName.Created)")
        }
        "onConversationChanged" => {
            Some("eventNameIs(event, 'conversation', ConversationEventName.Updated)")
        }
        "onTotalUnreadMessageCountChanged" => {
            Some("eventNameIs(event, 'conversation', ConversationEventName.UnreadCountChanged)")
        }
        "onConversationDeleted" => {
            Some("eventNameIs(event, 'conversation', ConversationEventName.Deleted)")
        }
        "onSyncServerStart" => Some("eventNameIs(event, 'sync', SyncEventName.Started)"),
        "onSyncServerFinish" => Some("eventNameIs(event, 'sync', SyncEventName.Finished)"),
        "onSyncServerFailed" => Some("eventNameIs(event, 'sync', SyncEventName.Failed)"),
        "onSyncProgress" => Some("eventNameIs(event, 'sync', ProgressEventName.SyncProgress)"),
        "onUploadProgress" => {
            Some("eventNameIs(event, 'progress', ProgressEventName.UploadProgress)")
        }
        "onDownloadProgress" => {
            Some("eventNameIs(event, 'progress', ProgressEventName.DownloadProgress)")
        }
        "onPluginRealtime" => Some("eventEventIs(event, 'plugin', PluginEventName.Realtime)"),
        "onPluginCatalogChanged" => {
            Some("eventEventIs(event, 'plugin', PluginEventName.CatalogChanged)")
        }
        "onPluginCapabilityRequest" => {
            Some("eventEventIs(event, 'plugin', PluginEventName.CapabilityRequest)")
        }
        "onPluginBundleEvent" => Some("eventEventIs(event, 'plugin', PluginEventName.BundleEvent)"),
        "onExtensionEvent" => Some("eventEventIs(event, 'extension', 'event')"),
        "onNotificationPresent" => {
            Some("eventEventIs(event, 'notification', NotificationEventName.Present)")
        }
        "onNotificationClear" => {
            Some("eventEventIs(event, 'notification', NotificationEventName.Clear)")
        }
        "onNotificationBadge" => {
            Some("eventEventIs(event, 'notification', NotificationEventName.Badge)")
        }
        "onNotificationSettingsUpdated" => {
            Some("eventEventIs(event, 'notification', NotificationEventName.SettingsUpdated)")
        }
        _ => ts_listener_predicate_added(name),
    }
}

/// Listeners for events that had no typed listener before; matched on the decoded `type` / `event`.
fn ts_listener_predicate_added(name: &str) -> Option<&'static str> {
    Some(match name {
        "onConnectionSyncStateChanged" => {
            "eventEventIs(event, 'connection', ConnectionEventName.SyncStateChanged)"
        }
        "onServerClockChanged" => {
            "eventEventIs(event, 'connection', ConnectionEventName.ServerClock)"
        }
        "onMessageRetentionScheduled" => "eventEventIs(event, 'message', 'retention_scheduled')",
        "onMessageRetentionExpired" => "eventEventIs(event, 'message', 'retention_expired')",
        "onMessageRetentionPurged" => "eventEventIs(event, 'message', 'retention_purged')",
        "onMessageMarked" => "eventEventIs(event, 'message', 'marked')",
        "onMessageUnmarked" => "eventEventIs(event, 'message', 'unmarked')",
        "onMessageReadSummariesChanged" => {
            "eventEventIs(event, 'message', 'read_summaries_changed')"
        }
        "onPresenceChanged" => "eventEventIs(event, 'message', 'presence_changed')",
        "onMessageCustomEvent" => "eventEventIs(event, 'message', 'custom')",
        "onConversationsSynced" => "eventEventIs(event, 'conversation', 'synced')",
        "onSyncTaskCompleted" => "eventEventIs(event, 'sync', 'task_completed')",
        "onSyncStateChanged" => "eventEventIs(event, 'sync', 'state_changed')",
        "onSyncResyncNeeded" => "eventEventIs(event, 'sync', 'resync_needed')",
        "onSyncReadiness" => "eventEventIs(event, 'sync', 'readiness')",
        "onNotificationReceived" => "eventEventIs(event, 'notification', 'received')",
        _ => return None,
    })
}

fn ts_listener_takes_payload_only(name: &str) -> bool {
    matches!(
        name,
        "onConnectionStatusChanged" | "onServerClockChanged" | "onConnectionSyncStateChanged"
    )
}

pub(super) fn emit_typescript_adapter_events_api(
    spec: &Value,
    event_registry: &[TypescriptEventRegistryEntry],
) -> String {
    let mut lines = event_imports(spec);
    lines.extend(emit_typescript_native_event_decoder(event_registry));
    emit_event_class(&mut lines);
    emit_subscription_methods(&mut lines, spec);
    emit_event_dispatch_methods(&mut lines);
    emit_listener_methods(&mut lines, spec);
    emit_registration_methods(&mut lines);
    emit_object_listener_dispatch(&mut lines, spec);
    lines.extend(["  }".to_string(), "}".to_string()]);
    lines.join("\n")
}

fn event_imports(spec: &Value) -> Vec<String> {
    let listener_payloads = child_arr(spec, "listeners")
        .iter()
        .map(|listener| ts_listener_payload_type(str_field(listener, "payload")).to_string())
        .collect::<BTreeSet<_>>();
    let mut model_imports = [
        "ConnectionEventName",
        "ConnectionPhase",
        "ConnectionQuality",
        "ConnectionStatus",
        "ConnectionSyncStateEvent",
        "ConversationEvent",
        "ConversationEventName",
        "ExtensionEvent",
        "LifecycleEvent",
        "LifecycleEventName",
        "MessageEventName",
        "MessageMutationEvent",
        "MessageReceivedBatchEvent",
        "MessageReceivedEvent",
        "MessageSendAckEvent",
        "MessageSendFailedEvent",
        "NotificationBadgeEvent",
        "NotificationClearEvent",
        "NotificationEventName",
        "NotificationPresentation",
        "NotificationSettingsUpdatedEvent",
        "PluginBundleEvent",
        "PluginCapabilityRequestEvent",
        "PluginCatalogChangedEvent",
        "PluginEventName",
        "PluginRealtimeEvent",
        "PresenceChangedEvent",
        "PresenceDisplay",
        "ProgressEventName",
        "ReactionChangedEvent",
        "ReadReceiptEvent",
        "SdkErrorPayload",
        "ServerClockResponse",
        "SyncEvent",
        "SyncEventName",
        "TypingEvent",
        "ViewUpdate",
    ]
    .into_iter()
    .map(str::to_string)
    .chain(listener_payloads)
    .collect::<BTreeSet<_>>()
    .into_iter()
    .collect::<Vec<_>>();
    if let Some(index) = model_imports
        .iter()
        .position(|item| item == "SdkProgressEvent")
    {
        model_imports.remove(index);
        model_imports.push("ProgressEvent as SdkProgressEvent".to_string());
    }
    let model_import_block = model_imports.join(",\n  ");
    vec![
        "// GENERATED. Do not edit by hand.".to_string(),
        "import { NativeBridge, NativeCallMap } from '../../contract/bridge_contract';".to_string(),
        "import type { EventsApi } from '../../api/modules/events';".to_string(),
        "import type { SubscribeEventsRequest, Subscription, UnsubscribeRequest } from '../../api/types';".to_string(),
        "import type { EventCallback, EventSubscription, FlareImEventListener } from '../../listener';".to_string(),
        "import {".to_string(),
        format!("  {model_import_block},"),
        "} from '../../model';".to_string(),
        "import { withoutNullFields } from '../codec/nativeInvoke';".to_string(),
        "import { messageFromJson, sendAckFromJson, viewUpdateFromJson, wireDecodeResponse } from '../codec/wireCodec';".to_string(),
        "import { FlareSdkException } from '../../bridge/flareSdkException';".to_string(),
        String::new(),
    ]
}

fn emit_event_class(lines: &mut Vec<String>) {
    lines.extend([
        "class DefaultEventSubscription implements EventSubscription {".to_string(),
        "  constructor(".to_string(),
        "    readonly id: string,".to_string(),
        "    private readonly onDispose: () => void,".to_string(),
        "    public handler?: unknown,".to_string(),
        "  ) {}".to_string(),
        String::new(),
        "  unsubscribe(): void {".to_string(),
        "    this.onDispose();".to_string(),
        "  }".to_string(),
        "}".to_string(),
        String::new(),
        "export class DefaultEventsApi implements EventsApi {".to_string(),
        "  private subscriptions: Map<number, DefaultEventSubscription> = new Map();".to_string(),
        "  private nextId = 1;".to_string(),
        String::new(),
        "  constructor(private readonly bridge: NativeBridge) {}".to_string(),
        String::new(),
    ]);
}

fn emit_subscription_methods(lines: &mut Vec<String>, spec: &Value) {
    let event_subscription_methods = child_arr(spec, "modules")
        .iter()
        .find(|module| str_field(module, "key") == "events")
        .map(|module| {
            child_arr(module, "methods")
                .iter()
                .filter(|method| {
                    str_field(method, "request") == "SubscribeEventsRequest"
                        && str_field(method, "response") == "Subscription"
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    for method in event_subscription_methods {
        lines.extend([
            format!(
                "  async {}(request: SubscribeEventsRequest): Promise<Subscription> {{",
                str_field(method, "name")
            ),
            format!(
                "    return this.bridge.invoke<Subscription>(NativeCallMap.{}, this.requestWithDefaultHandler(request));",
                camel_const(str_field(method, "operation"))
            ),
            "  }".to_string(),
            String::new(),
        ]);
    }
}

fn emit_event_dispatch_methods(lines: &mut Vec<String>) {
    lines.extend([
        "  async unsubscribe(request: Record<string, unknown>): Promise<void> {".to_string(),
        "    await this.bridge.invoke<void>(NativeCallMap.eventUnsubscribe, request);".to_string(),
        "  }".to_string(),
        String::new(),
        "  async unsubscribeAll(): Promise<void> {".to_string(),
        "    this.subscriptions.clear();".to_string(),
        "    await this.bridge.invoke<void>(NativeCallMap.eventUnsubscribeAll);".to_string(),
        "  }".to_string(),
        String::new(),
        "  emit(event: unknown): void {".to_string(),
        "    const subscriptions = this.subscriptions;".to_string(),
        "    if (subscriptions.size === 0) {".to_string(),
        "      return;".to_string(),
        "    }".to_string(),
        "    // Fast path: a single subscription (the common case) needs no snapshot allocation."
            .to_string(),
        "    if (subscriptions.size === 1) {".to_string(),
        "      const handler = subscriptions.values().next().value?.handler;".to_string(),
        "      if (handler) {".to_string(),
        "        this.dispatchSafely(handler, event);".to_string(),
        "      }".to_string(),
        "      return;".to_string(),
        "    }".to_string(),
        "    // Snapshot so listeners added/removed during dispatch don't change this fan-out."
            .to_string(),
        "    for (const subscription of Array.from(subscriptions.values())) {".to_string(),
        "      if (subscription.handler) {".to_string(),
        "        this.dispatchSafely(subscription.handler, event);".to_string(),
        "      }".to_string(),
        "    }".to_string(),
        "  }".to_string(),
        String::new(),
        "  private dispatchSafely(handler: unknown, event: unknown): void {".to_string(),
        "    try {".to_string(),
        "      if (typeof handler === 'function') {".to_string(),
        "        (handler as EventCallback<unknown>)(event);".to_string(),
        "      } else {".to_string(),
        "        this.dispatchToListener(handler as FlareImEventListener, event);".to_string(),
        "      }".to_string(),
        "    } catch (error) {".to_string(),
        "      console.error('[flare-core] event listener failed', error);".to_string(),
        "    }".to_string(),
        "  }".to_string(),
        String::new(),
        "  addEventListener(listener: FlareImEventListener): EventSubscription {".to_string(),
        "    return this.register(listener);".to_string(),
        "  }".to_string(),
        String::new(),
        "  removeEventListener(subscription: EventSubscription): void {".to_string(),
        "    subscription.unsubscribe();".to_string(),
        "  }".to_string(),
        String::new(),
        "  emitNativeEvent(eventType: number, payload: unknown): void {".to_string(),
        "    this.emit(nativeEventFromCode(eventType, payload));".to_string(),
        "  }".to_string(),
    ]);
}

fn emit_listener_methods(lines: &mut Vec<String>, spec: &Value) {
    for listener in child_arr(spec, "listeners") {
        let payload = ts_listener_payload_type(str_field(listener, "payload"));
        let name = str_field(listener, "name");
        let register_line = match ts_listener_predicate_expr(name) {
            // Status listeners get the payload alone, as the contract defines it.
            Some(predicate) if ts_listener_takes_payload_only(name) => format!(
                "    return this.registerWhere(listener, (event) => {predicate}, eventPayloadOf);"
            ),
            Some(predicate) => {
                format!("    return this.registerWhere(listener, (event) => {predicate});")
            }
            None => "    return this.registerTyped(listener);".to_string(),
        };
        lines.extend([
            String::new(),
            format!(
                "  {}(listener: EventCallback<{payload}>): EventSubscription {{",
                name
            ),
            register_line,
            "  }".to_string(),
        ]);
    }
}

fn emit_registration_methods(lines: &mut Vec<String>) {
    lines.extend([
        String::new(),
        "  private requestWithDefaultHandler(request: SubscribeEventsRequest): SubscribeEventsRequest {".to_string(),
        "    const record = request as Record<string, unknown>;".to_string(),
        "    if (record.handler !== undefined) {".to_string(),
        "      return request;".to_string(),
        "    }".to_string(),
        "    return {".to_string(),
        "      ...record,".to_string(),
        "      handler: (eventType: number, payload: unknown) => this.emitNativeEvent(eventType, payload),".to_string(),
        "    } as SubscribeEventsRequest;".to_string(),
        "  }".to_string(),
        String::new(),
        "  private register(handler: unknown): EventSubscription {".to_string(),
        "    const subscriptionId = this.nextId++;".to_string(),
        "    const subscription = new DefaultEventSubscription(".to_string(),
        "      subscriptionId.toString(),".to_string(),
        "      () => this.subscriptions.delete(subscriptionId),".to_string(),
        "      handler,".to_string(),
        "    );".to_string(),
        "    this.subscriptions.set(subscriptionId, subscription);".to_string(),
        "    return subscription;".to_string(),
        "  }".to_string(),
        String::new(),
        "  private registerTyped<T>(listener: EventCallback<T>): EventSubscription {".to_string(),
        "    return this.register((event: unknown) => {".to_string(),
        "      listener(event as T);".to_string(),
        "    });".to_string(),
        "  }".to_string(),
        String::new(),
        "  private registerWhere<T>(".to_string(),
        "    listener: EventCallback<T>,".to_string(),
        "    predicate: (event: unknown) => boolean,".to_string(),
        "    project: (event: unknown) => T = (event) => event as T,".to_string(),
        "  ): EventSubscription {".to_string(),
        "    return this.register((event: unknown) => {".to_string(),
        "      if (predicate(event)) {".to_string(),
        "        listener(project(event));".to_string(),
        "      }".to_string(),
        "    });".to_string(),
        "  }".to_string(),
        String::new(),
    ]);
}

fn emit_object_listener_dispatch(lines: &mut Vec<String>, spec: &Value) {
    // The object listener gets each event through the same predicate as its `on*` registration.
    lines.push(
        "  private dispatchToListener(listener: FlareImEventListener, event: unknown): void {"
            .to_string(),
    );
    for listener in child_arr(spec, "listeners") {
        let name = str_field(listener, "name");
        let Some(predicate) = ts_listener_predicate_expr(name) else {
            continue;
        };
        let payload = ts_listener_payload_type(str_field(listener, "payload"));
        let argument = if ts_listener_takes_payload_only(name) {
            format!("eventPayloadOf<{payload}>(event)")
        } else {
            format!("event as {payload}")
        };
        lines.extend([
            format!("    if ({predicate}) {{"),
            format!("      listener.{name}?.({argument});"),
            "      return;".to_string(),
            "    }".to_string(),
        ]);
    }
}
