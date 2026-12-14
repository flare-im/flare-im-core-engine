use anyhow::Result;
use std::{fs, path::Path};

use crate::{core_root, emit_errors, fail};

pub(crate) fn verify_multidevice_state_gate(root: &Path) -> Result<()> {
    let mut errors = Vec::new();
    let monorepo_root = root.parent().unwrap_or_else(|| Path::new(".."));
    let sdk_root = &core_root(root);

    verify_conformance_manifest(&mut errors, root);
    verify_server_conversation_settings(&mut errors, monorepo_root);
    verify_engine_conversation_settings(&mut errors, sdk_root);
    verify_device_identity_encoding(&mut errors, sdk_root);
    verify_presence_and_terminal_kick(&mut errors, sdk_root);
    verify_conversation_sdk_spec(&mut errors, root);
    verify_mobile_conversation_adapters(&mut errors, root);
    verify_harmony_conversation_adapters(&mut errors, root);
    verify_server_presence_routes(&mut errors, monorepo_root);
    verify_conversation_state_storage(&mut errors, sdk_root);

    emit_errors("multi-device state gate", errors)
}

fn verify_conformance_manifest(errors: &mut Vec<String>, root: &Path) {
    require_contains_all(
        errors,
        &root.join("docs/multidevice-state-sync.md"),
        "multi-device state sync doc",
        &[
            "conversation.markRead",
            "conversation.updateDraft",
            "ReadStatesSyncTask",
            "ConversationUserSettingsSync",
            "UpdateConversationUserSettings",
            "propagation errors visible",
            "Device Presence Logout",
            "config.effective_device_id()",
            "`device_id` exactly matches",
            "Device Management",
            "list_current_user_devices",
            "kick_device",
            "Typing State",
            "TypingStatePacket",
            "Multidevice Conformance Matrix",
            "examples/multidevice_conformance.json",
            "message_fanout",
            "read_state_roaming",
            "draft_roaming",
            "device_kick",
            "typing_device_attribution",
        ],
    );
    require_contains_all(
        errors,
        &root.join("examples/multidevice_conformance.json"),
        "multi-device Web/Flutter conformance manifest",
        &[
            "flare.im.examples.multidevice.conformance.v1",
            "\"clients\"",
            "\"web\"",
            "\"flutter\"",
            "\"message_fanout\"",
            "\"read_state_roaming\"",
            "\"draft_roaming\"",
            "\"device_kick\"",
            "\"typing_device_attribution\"",
            "\"webEntrypoints\"",
            "\"flutterEntrypoints\"",
            "\"observables\"",
            "\"conversation_seq\"",
            "\"ConversationUserSettingsSync.draft\"",
            "\"TypingStatePacket.device_id\"",
        ],
    );
    require_contains_all(
        errors,
        // 这份一致性清单测试已从 web app 下沉进 TS SDK 包（web 桥下沉 adapters/web
        // 那轮改造的一部分）。门禁的路径没跟着改，于是一直报「文件缺失」——
        // 而整个 xtask verify 从来没进过 CI，所以没人看见。
        &root.join(
            "packages/flare-core-typescript-sdk/test/multidevice_conformance_manifest.test.ts",
        ),
        "web multi-device conformance manifest test",
        &[
            "multidevice_conformance.json",
            "message_fanout",
            "read_state_roaming",
            "draft_roaming",
            "device_kick",
            "typing_device_attribution",
            "webEntrypoints",
            "flutterEntrypoints",
        ],
    );
    require_contains_all(
        errors,
        &root.join(
            "packages/flare-core-flutter-sdk/test/multidevice_conformance_manifest_test.dart",
        ),
        "flutter multi-device conformance manifest test",
        &[
            "multidevice_conformance.json",
            "message_fanout",
            "read_state_roaming",
            "draft_roaming",
            "device_kick",
            "typing_device_attribution",
            "webEntrypoints",
            "flutterEntrypoints",
        ],
    );
}

fn verify_server_conversation_settings(errors: &mut Vec<String>, monorepo_root: &Path) {
    require_contains_all(
        errors,
        &monorepo_root.join("flare-im-core-protocol/proto/sync.proto"),
        "multi-device state sync proto",
        &[
            "ConversationUserSettingsSync conversation_user_settings = 24",
            "message ConversationUserSettingsSync",
            "optional string draft = 5",
            "message ConversationUserSettingsSyncRes",
        ],
    );
    require_contains_all(
        errors,
        &monorepo_root.join(
            "flare-im-core-server/flare-sync-orchestrator/src/application/handlers/command.rs",
        ),
        "sync orchestrator conversation settings handler",
        &[
            "SyncRequest::ConversationUserSettings",
            "SyncReply::ConversationUserSettings",
            "conversation_user_settings_sync",
        ],
    );
    require_contains_all(
        errors,
        &monorepo_root.join("flare-im-core-server/flare-sync-orchestrator/src/application/handlers/command/settings.rs"),
        "sync orchestrator conversation settings patch",
        &[
            ".update_conversation_user_settings(",
            "draft: req.draft",
        ],
    );
    require_contains_all(
        errors,
        &monorepo_root.join(
            "flare-im-core-server/flare-sync-orchestrator/src/infrastructure/adapters/sync_grpc.rs",
        ),
        "sync orchestrator conversation settings RPC",
        &[
            "UpdateConversationUserSettingsRequest",
            "draft: patch.draft",
        ],
    );
    require_contains_all(
        errors,
        &monorepo_root.join(
            "flare-im-core-server/flare-sync-orchestrator/src/interface/grpc/convert/sync_reply.rs",
        ),
        "sync orchestrator conversation settings wire reply",
        &[
            "Payload::ConversationUserSettings(ConversationUserSettingsSyncRes",
            "settings: settings.map(WireUserSettings::from)",
        ],
    );
    require_contains_all(
        errors,
        &monorepo_root.join("flare-im-core-server/flare-sync-orchestrator/src/application/handlers/command/tests.rs"),
        "sync orchestrator draft roaming regression",
        &[
            "draft: req.draft.unwrap_or_default()",
            "assert_eq!(settings.draft, \"draft text\")",
        ],
    );
    require_contains_all(
        errors,
        &monorepo_root.join(
            "flare-im-core-server/flare-signaling/gateway/src/interface/consumer/link/client_packet.rs",
        ),
        "signaling sync gateway settings decoding",
        &["SyncPayload::ConversationUserSettings(req)) => SyncKind::ConversationUserSettings"],
    );
    require_contains_all(
        errors,
        &monorepo_root.join(
            "flare-im-core-server/flare-signaling/gateway/src/application/handlers/query/sync_service.rs",
        ),
        "signaling sync gateway settings forwarding",
        &[".forward_sync(tx, sync.body)"],
    );
}

fn verify_engine_conversation_settings(errors: &mut Vec<String>, sdk_root: &Path) {
    require_contains_all(
        errors,
        &sdk_root.join("src/domain/conversation/policy/read.rs"),
        "conversation read domain service",
        &[
            "ConversationReadService",
            "plan_mark_read",
            "effective_max_seq",
        ],
    );
    require_contains_all(
        errors,
        &sdk_root.join("tests/unit/domain/conversation/policy/read/tests.rs"),
        "conversation read policy regression coverage",
        &[
            "mark_read_zero_keeps_current_read_position",
            "mark_read_non_zero_is_clamped_by_effective_max_seq",
        ],
    );
    require_contains_all(
        errors,
        &sdk_root.join("src/runtime/sync/adapter/read_and_settings.rs"),
        "state sync adapter",
        &[
            "pub async fn send_read_ack",
            "push_local_read_states",
            "push_local_read_states_before_summary_sync",
            ".send_read_ack(",
            "request_conversation_user_settings",
            "conversation.draft = non_empty(&settings.draft)",
            "draft: conversation.draft.clone()",
        ],
    );
    require_contains_all(
        errors,
        &sdk_root.join("src/infrastructure/protocol/wire/sync_request.rs"),
        "state sync request codec",
        &[
            "fn read_ack",
            "ConversationUserSettingsSync",
            "draft: patch.draft",
        ],
    );
    require_contains_all(
        errors,
        &sdk_root.join("src/infrastructure/protocol/wire/sync.rs"),
        "state sync response codec",
        &[
            "sync_res::Payload::ConversationUserSettings",
            "conversation user settings sync response missing settings",
        ],
    );
    let command = sdk_root.join("src/application/commands/conversation/command.rs");
    match fs::read_to_string(&command) {
        Ok(source) if has_strict_settings_push(&source) => {}
        Ok(_) => fail(
            errors,
            format!(
                "after_user_settings_write must call `{SETTINGS_PUSH}` in {}",
                command.display()
            ),
        ),
        Err(error) => fail(errors, format!("{}: {error}", command.display())),
    }
    require_contains_all(
        errors,
        &sdk_root.join("src/runtime/sync/tasks/read_states.rs"),
        "read states sync task",
        &[
            "ReadStatesSyncTask",
            "\"read_states\"",
            "SyncMode::Background",
            "push_local_read_states",
        ],
    );
    require_contains_all(
        errors,
        &sdk_root.join("src/runtime/sync/tasks/conversation_settings.rs"),
        "conversation settings sync task",
        &[
            "ConversationSettingsSyncTask",
            "\"conversation_user_settings\"",
            "settings_dirty",
            "push_conversation_user_settings_from_local",
            ".await?;",
        ],
    );
    forbid_contains_any(
        errors,
        &sdk_root.join("src/runtime/sync/tasks/conversation_settings.rs"),
        "conversation settings sync task",
        &[".await\n                    .is_ok()"],
    );
    require_contains_all(
        errors,
        &sdk_root.join("src/api/conversation.rs"),
        "conversation state client API",
        &["pub async fn mark_read", "pub async fn update_draft"],
    );
    require_contains_all(
        errors,
        &sdk_root.join("src/application/commands/conversation/operations.rs"),
        "conversation state commands",
        &["ConversationEvent::UnreadCountChanged", "publish_updated"],
    );
}

// A toggle patches one field without a version check. The push itself must propagate errors.
const SETTINGS_PUSH: &str =
    "sync.push_conversation_user_settings(conversation_id, 0, patch).await?;";

fn has_strict_settings_push(source: &str) -> bool {
    // A comment, a diagnostic string or a push in a different method is not evidence.
    let Ok(non_code) = regex::Regex::new(r#"(?s)//[^\n]*|/\*.*?\*/|"(?:\\.|[^"\\])*""#) else {
        return false;
    };
    let code = non_code.replace_all(source, " ");
    let Some((_, method)) = code.split_once("async fn after_user_settings_write(") else {
        return false;
    };
    let Some((_, body)) = method.split_once('{') else {
        return false;
    };
    let mut depth = 1;
    for part in body.split_inclusive(['{', '}', ';']) {
        if part.ends_with('{') {
            depth += 1;
        } else if part.ends_with('}') {
            depth -= 1;
            if depth == 0 {
                break;
            }
        } else if part.lines().map(str::trim).collect::<String>() == SETTINGS_PUSH {
            return true;
        }
    }
    false
}

fn verify_device_identity_encoding(errors: &mut Vec<String>, sdk_root: &Path) {
    require_contains_all(
        errors,
        &sdk_root.join("src/infrastructure/protocol/codec/control_packets.rs"),
        "wire control packet multi-device attribution",
        &[
            "read_ack_packet",
            "AckPayload::Read(ReadAck",
            "read ack device_id must not be empty",
            "typing_realtime_control_packet",
            "TypingStatePacket",
            "device_id: Some(device_id.to_string())",
        ],
    );
    require_contains_all(
        errors,
        &sdk_root.join("tests/unit/infrastructure/protocol/codec/control_packets/tests.rs"),
        "device attribution regression coverage",
        &[
            "read_ack_packet_includes_current_device_id",
            "typing_realtime_control_packet_includes_current_device_id",
        ],
    );
    forbid_contains_any(
        errors,
        &sdk_root.join("src/domain/message/model/transport.rs"),
        "message mutation transport action",
        &["ReadReceipt {"],
    );
    forbid_contains_any(
        errors,
        &sdk_root.join("src/infrastructure/protocol/wire/message_action.rs"),
        "message mutation transport mapper",
        &["EventReadReceipt", "ReadReceiptEvent"],
    );
    require_contains_all(
        errors,
        &sdk_root.join("src/runtime/assembler/mod.rs"),
        "client assembler device identity wiring",
        &["options.config.effective_device_id()"],
    );
}

fn verify_presence_and_terminal_kick(errors: &mut Vec<String>, sdk_root: &Path) {
    // Keep one presence implementation for native and Web.
    require_contains_all(
        errors,
        &sdk_root.join("src/api/presence.rs"),
        "presence facade",
        &["crate::runtime::presence::handle"],
    );
    require_contains_all(
        errors,
        &sdk_root.join("src/runtime/presence/mod.rs"),
        "presence module wiring",
        &["pub(crate) mod handle;"],
    );
    forbid_contains_any(
        errors,
        &sdk_root.join("src/runtime/presence/mod.rs"),
        "presence module wiring",
        &["presence/native.rs", "presence/web.rs"],
    );
    require_contains_all(
        errors,
        &sdk_root.join("src/runtime/presence/mod.rs"),
        "presence exact device logout",
        &[
            "device_id: String",
            "current_device_presence(presence.devices, device_id)",
            "device.device_id.trim() == device_id",
            "pub(crate) async fn list_current_user_devices",
            "pub(crate) async fn get_device",
            "pub(crate) async fn kick_device",
            "ConnectionQualityDto",
        ],
    );
    require_contains_all(
        errors,
        &sdk_root.join("tests/unit/runtime/presence/mod/tests.rs"),
        "presence exact device logout regression",
        &["current_device_presence_selects_exact_device_id_not_recent_device"],
    );
    forbid_contains_any(
        errors,
        &sdk_root.join("src/runtime/presence/mod.rs"),
        "presence exact device logout",
        &[
            "max_by_key(|device| device.last_active_time_ms)",
            "最近活跃",
        ],
    );
    // 同平台新设备登录把本设备顶下线（「已在别处登录」）：上报一次 KickedOff(DEVICE_CONFLICT)、
    // 会话终止、不再自动重连，由本机回环两台同平台设备的集成测试守住。
    // A session-ending kick (device conflict) stops the link supervisor in actionRequired/kicked
    // and never reconnects: reconnecting would knock the new device off again.
    require_contains_all(
        errors,
        &sdk_root.join("src/runtime/link/failover.rs"),
        "session-ending kick classified as a terminal loss",
        &[
            "DisconnectReason::Kicked {",
            "ends_session: true,",
            "ActionRequiredReason::Kicked",
        ],
    );
    require_contains_all(
        errors,
        &sdk_root.join("src/runtime/link/supervisor/signals.rs"),
        "a session-ending loss terminates the link supervisor",
        &["LinkLoss::SessionEnded(reason) => self.terminate(reason).await"],
    );
    require_contains_all(
        errors,
        &sdk_root.join("tests/link_lifecycle.rs"),
        "device conflict kick loopback test",
        &[
            "async fn a_session_ending_kick_needs_the_user()",
            "flare_im_transport::kick::device_conflict_kicked(",
            "assert_eq!(status.reason.as_deref(), Some(\"kicked\"));",
            "\"no reconnect after a kick\"",
        ],
    );
}

fn verify_conversation_sdk_spec(errors: &mut Vec<String>, root: &Path) {
    require_contains_all(
        errors,
        &root.join("sdk-spec/modules/conversations.json"),
        "conversation state SDK spec",
        &[
            "\"operation\": \"conversation.mark_read\"",
            "\"operation\": \"conversation.update_draft\"",
            "\"request\": \"UpdateConversationDraftRequest\"",
        ],
    );
    require_contains_all(
        errors,
        &root.join("sdk-spec/models/conversations.json"),
        "conversation draft SDK model",
        &[
            "\"name\": \"UpdateConversationDraftRequest\"",
            "\"wireName\": \"conversationId\"",
            "\"wireName\": \"draft\"",
            "\"draft\"",
        ],
    );
    require_contains_all(
        errors,
        &root.join("packages/flare-core-typescript-sdk/src/generated/api/modules/conversations.ts"),
        "typescript conversation draft API type",
        &[
            "UpdateConversationDraftRequest } from '../../model';",
            "updateConversationDraft(request: UpdateConversationDraftRequest): Promise<void>",
        ],
    );
    forbid_contains_any(
        errors,
        &root.join("packages/flare-core-typescript-sdk/src/generated/api/types.ts"),
        "typescript conversation draft API type",
        &["export type UpdateConversationDraftRequest = FlareJsonObject"],
    );
}

fn verify_mobile_conversation_adapters(errors: &mut Vec<String>, root: &Path) {
    require_contains_all(
        errors,
        &root.join(
            "packages/flare-core-flutter-sdk/lib/src/generated/adapter/codec/wire_codec.dart",
        ),
        "flutter typed conversation draft codec",
        &[
            "Map<String, Object?> updateConversationDraftRequestToMap(",
            "UpdateConversationDraftRequest request",
            "'conversationId': request.conversationId",
        ],
    );
    require_contains_all(
        errors,
        &root.join("packages/flare-core-flutter-sdk/lib/src/generated/adapter/module/default_conversations_api.dart"),
        "flutter typed conversation draft adapter",
        &[
            "Future<void> updateConversationDraft(UpdateConversationDraftRequest request)",
            "updateConversationDraftRequestToMap(request)",
        ],
    );
    require_contains_all(
        errors,
        &root.join("packages/flare-core-flutter-sdk/lib/src/generated/adapter/module/default_conversations_api.dart"),
        "flutter conversation mark unread unit adapter",
        &[
            "Future<void> markConversationUnread(Map<String, Object?> request)",
            "_bridge.invoke<void>(NativeCallMap.conversationMarkUnread, request)",
        ],
    );
    forbid_contains_any(
        errors,
        &root.join("packages/flare-core-flutter-sdk/lib/src/generated/adapter/module/default_conversations_api.dart"),
        "flutter conversation mark unread unit adapter",
        &["Future<Map<String, Object?>> markConversationUnread"],
    );
    require_contains_all(
        errors,
        &root.join(
            "packages/flare-core-android-sdk/src/main/kotlin/com/flare/im/generated/adapter/module/DefaultConversationsApi.kt",
        ),
        "android typed conversation draft adapter",
        &[
            "override suspend fun updateConversationDraft(request: UpdateConversationDraftRequest): Unit",
            "updateConversationDraftRequestToMap(request)",
        ],
    );
    require_contains_all(
        errors,
        &root.join(
            "packages/flare-core-android-sdk/src/main/kotlin/com/flare/im/generated/adapter/module/DefaultConversationsApi.kt",
        ),
        "android conversation mark unread unit adapter",
        &[
            "override suspend fun markConversationUnread(request: Map<String, Any?>): Unit",
            "invokeUnit(bridge, NativeCallMap.CONVERSATION_MARK_UNREAD, request)",
        ],
    );
    forbid_contains_any(
        errors,
        &root.join(
            "packages/flare-core-android-sdk/src/main/kotlin/com/flare/im/generated/adapter/module/DefaultConversationsApi.kt",
        ),
        "android conversation mark unread unit adapter",
        &["markConversationUnread(request: Map<String, Any?>): Map<String, Any?>"],
    );
    require_contains_all(
        errors,
        &root.join(
            "packages/flare-core-apple-sdk/Sources/FlareCoreAppleSDK/generated/Adapter/Module/DefaultConversationsApi.swift",
        ),
        "apple typed conversation draft adapter",
        &[
            "public func updateConversationDraft(_ request: UpdateConversationDraftRequest)",
            "updateConversationDraftRequestToMap(request)",
        ],
    );
    require_contains_all(
        errors,
        &root.join(
            "packages/flare-core-apple-sdk/Sources/FlareCoreAppleSDK/generated/Adapter/Module/DefaultConversationsApi.swift",
        ),
        "apple conversation mark unread void adapter",
        &[
            "public func markConversationUnread(_ request: [String: AnySendable]) async throws -> Void",
            "invokeVoid(bridge, descriptor: NativeCallMap.conversationMarkUnread",
        ],
    );
    forbid_contains_any(
        errors,
        &root.join(
            "packages/flare-core-apple-sdk/Sources/FlareCoreAppleSDK/generated/Adapter/Module/DefaultConversationsApi.swift",
        ),
        "apple conversation mark unread void adapter",
        &["markConversationUnread(_ request: [String: AnySendable]) async throws -> [String: AnySendable]"],
    );
}

fn verify_harmony_conversation_adapters(errors: &mut Vec<String>, root: &Path) {
    require_contains_all(
        errors,
        &root.join(
            "packages/flare-core-harmony-arkts-sdk/src/main/ets/generated/adapter/module/DefaultConversationsApi.ets",
        ),
        "arkts typed conversation draft adapter",
        &[
            "async updateConversationDraft(request: UpdateConversationDraftRequest)",
            "updateConversationDraftRequestToMap(request)",
        ],
    );
    require_contains_all(
        errors,
        &root.join(
            "packages/flare-core-harmony-cangjie-sdk/src/generated/adapter/module/DefaultConversationsApi.cj",
        ),
        "cangjie typed conversation draft adapter",
        &[
            "public func updateConversationDraft(request: UpdateConversationDraftRequest): Unit",
            "updateConversationDraftRequestToJson(request)",
        ],
    );
}

fn verify_server_presence_routes(errors: &mut Vec<String>, monorepo_root: &Path) {
    require_contains_all(
        errors,
        &monorepo_root.join("flare-im-core-protocol-grpc/proto/online.proto"),
        "presence device management routes",
        &[
            "service OnlineUserService",
            "rpc ListDevices",
            "rpc GetDevice",
            "rpc KickDevice",
            "/users/{user_id}/devices",
            "/devices/{device_id}",
            "/devices/{device_id}/kick",
        ],
    );
    require_contains_all(
        errors,
        // manager.rs 早已拆成 manager/ 目录（mod / ops / lifecycle / trait_impl / tests）。
        // 扇出这几个标记落在 trait_impl.rs 里。用户索引按（应用，用户）即 DeviceOwner 建立。
        &monorepo_root.join("flare-im-transport/src/server/connection/manager/trait_impl.rs"),
        "transport active multi-device fanout",
        &[
            "async fn send_to_user",
            "ConnectionRegistry::get_user_connections(self, owner)",
            "self.connection_handles_for_ids",
            ".for_each_concurrent(",
            "self.fanout_concurrency",
        ],
    );
}

fn verify_conversation_state_storage(errors: &mut Vec<String>, sdk_root: &Path) {
    require_contains_all(
        errors,
        &sdk_root.join("storage/sqlite/src/repos/conversation_repo.rs"),
        "sqlite conversation state persistence",
        &[
            "async fn update_unread",
            "async fn update_draft",
            "last_read_seq",
            "draft",
        ],
    );
    require_contains_all(
        errors,
        &sdk_root.join("storage/indexeddb/src/provider/conversations.rs"),
        "indexeddb conversation state persistence",
        &[
            "async fn update_unread",
            "async fn update_draft",
            "last_read_seq",
            "draft",
        ],
    );
}

fn require_contains_all(errors: &mut Vec<String>, path: &Path, label: &str, needles: &[&str]) {
    let Ok(text) = fs::read_to_string(path) else {
        fail(
            errors,
            format!("{label} missing or unreadable: {}", path.display()),
        );
        return;
    };

    for needle in needles {
        if !text.contains(needle) {
            fail(
                errors,
                format!("{label} missing `{needle}` in {}", path.display()),
            );
        }
    }
}

fn forbid_contains_any(errors: &mut Vec<String>, path: &Path, label: &str, needles: &[&str]) {
    let Ok(text) = fs::read_to_string(path) else {
        fail(
            errors,
            format!("{label} missing or unreadable: {}", path.display()),
        );
        return;
    };

    for needle in needles {
        if text.contains(needle) {
            fail(
                errors,
                format!(
                    "{label} contains forbidden `{needle}` in {}",
                    path.display()
                ),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{SETTINGS_PUSH, has_strict_settings_push};

    #[test]
    fn settings_toggle_requires_zero_base_and_propagates_the_push_error() {
        let check = |base: &str, suffix: &str| {
            has_strict_settings_push(&format!(
                "async fn after_user_settings_write() {{
                    store.save().await?;
                    sync.push_conversation_user_settings(conversation_id, {base}, patch)
                        .await{suffix};
                }}"
            ))
        };
        assert!(check("0", "?"));
        assert!(!check("base", "?"));
        assert!(!check("1", "?"));
        assert!(!check("0", ""));
    }

    #[test]
    fn settings_push_must_be_code_in_the_toggle_method() {
        for source in [
            format!("async fn after_user_settings_write() {{ /* {SETTINGS_PUSH} */ }}"),
            format!("async fn after_user_settings_write() {{ let note = \"{SETTINGS_PUSH}\"; }}"),
            format!("async fn after_user_settings_write() {{}} fn other() {{ {SETTINGS_PUSH} }}"),
        ] {
            assert!(!has_strict_settings_push(&source), "{source}");
        }
    }
}
