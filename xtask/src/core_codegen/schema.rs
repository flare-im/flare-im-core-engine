use super::*;

pub(super) fn ensure_client_config_keys_are_camel_case(doc: &Value) -> Result<()> {
    let mut invalid = Vec::new();
    collect_non_camel_json_keys("$", doc, &mut invalid);
    if !invalid.is_empty() {
        bail!(
            "client_config.json contains non-camelCase keys: {}",
            invalid.join(", ")
        );
    }
    Ok(())
}

pub(super) fn collect_non_camel_json_keys(path: &str, value: &Value, invalid: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                if !is_lower_camel_or_plain(key) {
                    invalid.push(format!("{path}.{key}"));
                }
                let child_path = if path == "$" {
                    format!("$.{key}")
                } else {
                    format!("{path}.{key}")
                };
                collect_non_camel_json_keys(&child_path, child, invalid);
            }
        }
        Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                collect_non_camel_json_keys(&format!("{path}[{index}]"), child, invalid);
            }
        }
        _ => {}
    }
}

pub(super) fn ensure_client_config_has_no_removed_aliases(doc: &Value) -> Result<()> {
    let content = serde_json::to_string(doc).context("client config JSON serialization")?;
    let removed = [
        "\"sdk_config\"",
        "\"ws_url\"",
        "\"quic_url\"",
        "\"http_url\"",
        "\"sourceUrl\"",
    ];
    let mut offenders = removed
        .into_iter()
        .filter(|needle| content.contains(needle))
        .map(str::to_string)
        .collect::<Vec<_>>();
    // 地址、传输策略与重连参数已由 `access`（接入清单）接管；它们出现在 sdkConfig 示例或
    // sdkConfigOverlay 说明里，就是在教宿主配一个 SDK 不再读取的字段。
    // 顶层配置只通过完整的 endpoints 提供服务器地址。
    let removed_overlay_keys = [
        "wsUrl",
        "quicUrl",
        "httpUrl",
        "capabilityUrl",
        "onlineUrl",
        "mediaStorageProxyPrefix",
        "mediaStorageProxyTargets",
        "transportPolicy",
        "defaultTransport",
        "protocolRaceOrder",
        "reconnectIntervalSecs",
        "maxReconnectAttempts",
        "appVersion",
        "appBuild",
        // 证书钉扎按接入点来自接入清单（`spkiPins`），没有全局配置项。
        "tlsSpkiSha256Pins",
        "tlsCertificateSha256Pins",
    ];
    for pointer in ["/initRequest/example/sdkConfig", "/sdkConfigOverlay"] {
        let Some(Value::Object(map)) = doc.pointer(pointer) else {
            continue;
        };
        for (key, value) in map {
            if removed_overlay_keys.contains(&key.as_str()) {
                offenders.push(format!("{pointer}/{key}"));
            }
            let Some(items) = value.as_array() else {
                continue;
            };
            offenders.extend(
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|name| removed_overlay_keys.contains(name))
                    .map(|name| format!("{pointer}/{key}[{name}]")),
            );
        }
    }
    if !offenders.is_empty() {
        bail!(
            "client_config.json contains removed compatibility keys: {}",
            offenders.join(", ")
        );
    }
    Ok(())
}

pub(super) struct SchemaArtifact {
    file_name: &'static str,
    type_name: &'static str,
    schema: Value,
}

pub(super) struct SchemaCatalog {
    artifacts: Vec<SchemaArtifact>,
}

fn notification_artifacts() -> Vec<SchemaArtifact> {
    vec![
        schema_artifact::<flare_im_core_engine::client::PushTokenInput>(
            "push_token_input.schema.json",
            "PushTokenInput",
        ),
        schema_artifact::<flare_im_core_engine::client::ClearPushTokenRequest>(
            "clear_push_token_request.schema.json",
            "ClearPushTokenRequest",
        ),
        schema_artifact::<flare_im_core_engine::client::SetPushPermissionRequest>(
            "set_push_permission_request.schema.json",
            "SetPushPermissionRequest",
        ),
        schema_artifact::<flare_im_core_engine::client::PushLifecycleStatus>(
            "push_lifecycle_status.schema.json",
            "PushLifecycleStatus",
        ),
        schema_artifact::<flare_im_core_engine::client::HandleRemoteMessageRequest>(
            "handle_remote_message_request.schema.json",
            "HandleRemoteMessageRequest",
        ),
        schema_artifact::<flare_im_core_engine::client::RemoteMessageOutcome>(
            "remote_message_outcome.schema.json",
            "RemoteMessageOutcome",
        ),
        schema_artifact::<flare_im_core_engine::model::notification::NotificationPresentation>(
            "notification_presentation.schema.json",
            "NotificationPresentation",
        ),
        schema_artifact::<flare_im_core_engine::client::ResolveNotificationTapRequest>(
            "resolve_notification_tap_request.schema.json",
            "ResolveNotificationTapRequest",
        ),
        schema_artifact::<flare_im_core_engine::client::NotificationTapResult>(
            "notification_tap_result.schema.json",
            "NotificationTapResult",
        ),
        schema_artifact::<flare_im_core_engine::model::notification::NotificationClearEvent>(
            "notification_clear_event.schema.json",
            "NotificationClearEvent",
        ),
        schema_artifact::<flare_im_core_engine::model::notification::NotificationBadgeEvent>(
            "notification_badge_event.schema.json",
            "NotificationBadgeEvent",
        ),
        schema_artifact::<flare_im_core_engine::model::notification::NotificationPreview>(
            "notification_preview.schema.json",
            "NotificationPreview",
        ),
        schema_artifact::<flare_im_core_engine::model::notification::MultiDeviceAlertPolicy>(
            "multi_device_alert_policy.schema.json",
            "MultiDeviceAlertPolicy",
        ),
        schema_artifact::<flare_im_core_engine::model::notification::QuietHours>(
            "quiet_hours.schema.json",
            "QuietHours",
        ),
        schema_artifact::<flare_im_core_engine::model::notification::UserNotificationSettings>(
            "user_notification_settings.schema.json",
            "UserNotificationSettings",
        ),
        schema_artifact::<flare_im_core_engine::model::notification::AlertQuietHours>(
            "alert_quiet_hours.schema.json",
            "AlertQuietHours",
        ),
        schema_artifact::<flare_im_core_engine::model::notification::NotificationAlertPreferences>(
            "notification_alert_preferences.schema.json",
            "NotificationAlertPreferences",
        ),
        schema_artifact::<flare_im_core_engine::model::notification::NotificationAlertSaveResult>(
            "notification_alert_save_result.schema.json",
            "NotificationAlertSaveResult",
        ),
        schema_artifact::<
            flare_im_core_engine::model::notification::UpdateUserNotificationSettingsRequest,
        >(
            "update_user_notification_settings_request.schema.json",
            "UpdateUserNotificationSettingsRequest",
        ),
        schema_artifact::<flare_im_core_engine::model::notification::SetNotificationFocusRequest>(
            "set_notification_focus_request.schema.json",
            "SetNotificationFocusRequest",
        ),
        schema_artifact::<flare_im_core_engine::model::notification::SetBackgroundPresenterRequest>(
            "set_background_presenter_request.schema.json",
            "SetBackgroundPresenterRequest",
        ),
        schema_artifact::<flare_im_core_engine::model::notification::SetBadgeContributionRequest>(
            "set_badge_contribution_request.schema.json",
            "SetBadgeContributionRequest",
        ),
        schema_artifact::<
            flare_im_core_engine::model::notification::SetNotificationSnapshotDirectoryRequest,
        >(
            "set_notification_snapshot_directory_request.schema.json",
            "SetNotificationSnapshotDirectoryRequest",
        ),
        schema_artifact::<flare_im_core_engine::model::notification::BackgroundRefreshRequest>(
            "background_refresh_request.schema.json",
            "BackgroundRefreshRequest",
        ),
        schema_artifact::<flare_im_core_engine::model::notification::BackgroundRefreshResult>(
            "background_refresh_result.schema.json",
            "BackgroundRefreshResult",
        ),
    ]
}

/// Platform lifecycle (`lifecycle.*`): alarm wake and background reach, and its diagnosis
/// (`diagnostics.reach`).
fn lifecycle_artifacts() -> Vec<SchemaArtifact> {
    vec![
        schema_artifact::<flare_im_core_engine::model::link::WakeRequest>(
            "wake_request.schema.json",
            "WakeRequest",
        ),
        schema_artifact::<flare_im_core_engine::model::link::WakeResult>(
            "wake_result.schema.json",
            "WakeResult",
        ),
        schema_artifact::<flare_im_core_engine::model::link::ReachFacts>(
            "reach_facts.schema.json",
            "ReachFacts",
        ),
        schema_artifact::<flare_im_core_engine::model::link::ReachLevel>(
            "reach_level.schema.json",
            "ReachLevel",
        ),
        schema_artifact::<flare_im_core_engine::model::link::ReachPlan>(
            "reach_plan.schema.json",
            "ReachPlan",
        ),
        schema_artifact::<flare_im_core_engine::model::link::ReachDiagnosisRequest>(
            "reach_diagnosis_request.schema.json",
            "ReachDiagnosisRequest",
        ),
        schema_artifact::<flare_im_core_engine::model::link::ReachCheck>(
            "reach_check.schema.json",
            "ReachCheck",
        ),
        schema_artifact::<flare_im_core_engine::model::link::ReachDiagnosis>(
            "reach_diagnosis.schema.json",
            "ReachDiagnosis",
        ),
    ]
}

fn conversation_and_view_artifacts() -> Vec<SchemaArtifact> {
    vec![
        schema_artifact::<SdkConversationType>("conversation_type.schema.json", "ConversationType"),
        schema_artifact::<ConversationParticipantView>(
            "conversation_participant.schema.json",
            "ConversationParticipant",
        ),
        schema_artifact::<MessagePreviewElem>("message_preview.schema.json", "MessagePreviewElem"),
        schema_artifact::<ConversationView>("conversation.schema.json", "Conversation"),
        schema_artifact::<TimelineSyncState>(
            "timeline_sync_state.schema.json",
            "TimelineSyncState",
        ),
        schema_artifact::<BootstrapHomeTimelineRequest>(
            "bootstrap_home_timeline_request.schema.json",
            "BootstrapHomeTimelineRequest",
        ),
        schema_artifact::<OpenConversationTimelineRequest>(
            "open_conversation_timeline_request.schema.json",
            "OpenConversationTimelineRequest",
        ),
        schema_artifact::<TimelineFreshness>("timeline_freshness.schema.json", "TimelineFreshness"),
        schema_artifact::<HomeTimelineSnapshot>(
            "home_timeline_snapshot.schema.json",
            "HomeTimelineSnapshot",
        ),
        schema_artifact::<ConversationTimelineSnapshot>(
            "conversation_timeline_snapshot.schema.json",
            "ConversationTimelineSnapshot",
        ),
        schema_artifact::<ViewOpenResponse>("view_open_response.schema.json", "ViewOpenResponse"),
    ]
}

fn message_and_config_artifacts() -> Vec<SchemaArtifact> {
    vec![
        schema_artifact::<ReactionEntry>("reaction_entry.schema.json", "ReactionEntry"),
        schema_artifact::<MessageLocalState>(
            "message_local_state.schema.json",
            "MessageLocalState",
        ),
        schema_artifact::<Elem>("message_content_elem.schema.json", "Elem"),
        schema_artifact::<IMMessage>("message.schema.json", "IMMessage"),
        schema_artifact::<MessageSearchKind>(
            "message_search_kind.schema.json",
            "MessageSearchKind",
        ),
        schema_artifact::<MessageSearchQuery>(
            "message_search_query.schema.json",
            "MessageSearchQuery",
        ),
        schema_artifact::<ConversationListQuery>(
            "conversation_list_query.schema.json",
            "ConversationListQuery",
        ),
        schema_artifact::<ConversationVersion>(
            "conversation_version.schema.json",
            "ConversationVersion",
        ),
        schema_artifact::<SyncConversationSummariesRequest>(
            "sync_conversation_summaries_request.schema.json",
            "SyncConversationSummariesRequest",
        ),
        schema_artifact::<SyncConversationSummariesResponse>(
            "sync_conversation_summaries_response.schema.json",
            "SyncConversationSummariesResponse",
        ),
        schema_artifact::<StartupHomeSyncRequest>(
            "startup_home_sync_request.schema.json",
            "StartupHomeSyncRequest",
        ),
        schema_artifact::<StartupHomeSyncResponse>(
            "startup_home_sync_response.schema.json",
            "StartupHomeSyncResponse",
        ),
        schema_artifact::<MediaAccessUrl>("media_access_url.schema.json", "MediaAccessUrl"),
        schema_artifact::<MediaResolvedAccess>(
            "media_resolved_access.schema.json",
            "MediaResolvedAccess",
        ),
        schema_artifact::<UploadedMedia>("uploaded_media.schema.json", "UploadedMedia"),
        schema_artifact::<SdkConfigOverlay>("sdk_config_overlay.schema.json", "SdkConfigOverlay"),
        schema_artifact::<flare_im_core_engine::client::CoreEndpoints>(
            "core_endpoints.schema.json",
            "CoreEndpoints",
        ),
        schema_artifact::<flare_im_core_engine::client::EndpointUpdate>(
            "endpoint_update.schema.json",
            "EndpointUpdate",
        ),
    ]
}

impl SchemaCatalog {
    pub(super) fn new() -> Self {
        let mut artifacts = notification_artifacts();
        artifacts.extend(lifecycle_artifacts());
        artifacts.extend(conversation_and_view_artifacts());
        artifacts.extend(message_and_config_artifacts());
        Self { artifacts }
    }

    pub(super) fn write(&self, root: &Path, check: bool) -> Result<()> {
        self.verify()?;
        let dir = schema_output_dir(root);
        if !check {
            std::fs::create_dir_all(&dir)
                .with_context(|| format!("failed to create {}", dir.display()))?;
        }
        for artifact in &self.artifacts {
            let path = dir.join(artifact.file_name);
            let content = generated_schema_content(artifact)?;
            if check {
                let current = std::fs::read_to_string(&path)
                    .with_context(|| format!("generated schema missing: {}", path.display()))?;
                if current != content {
                    bail!(
                        "generated schema is stale: {}; run `cargo xtask schema`",
                        path.display()
                    );
                }
            } else {
                std::fs::write(&path, content)
                    .with_context(|| format!("failed to write {}", path.display()))?;
            }
        }
        Ok(())
    }

    pub(super) fn verify(&self) -> Result<()> {
        ensure_unique(
            "generated schema file names",
            self.artifacts.iter().map(|artifact| artifact.file_name),
        )?;
        ensure_unique(
            "generated schema type names",
            self.artifacts.iter().map(|artifact| artifact.type_name),
        )?;
        for artifact in &self.artifacts {
            ensure_schema_has_no_removed_alias_strings(artifact)?;
            ensure_schema_properties_are_camel_case(artifact)?;
        }
        Ok(())
    }
}

pub(super) fn schema_artifact<T>(file_name: &'static str, type_name: &'static str) -> SchemaArtifact
where
    T: schemars::JsonSchema,
{
    SchemaArtifact {
        file_name,
        type_name,
        schema: serde_json::to_value(schema_for!(T)).expect("schema serializes to JSON"),
    }
}

pub(super) fn schema_output_dir(root: &Path) -> PathBuf {
    root.join("bindings/contract/generated/model_schemas")
}

pub(super) fn generated_schema_content(artifact: &SchemaArtifact) -> Result<String> {
    let mut value = artifact.schema.clone();
    if let Some(object) = value.as_object_mut() {
        object.insert(
            "xFlareGeneratedBy".to_string(),
            Value::String("flare-im-core-sdk-xtask".to_string()),
        );
        object.insert(
            "xFlareRustType".to_string(),
            Value::String(artifact.type_name.to_string()),
        );
    }
    serde_json::to_string_pretty(&value)
        .map(|mut content| {
            content.push('\n');
            content
        })
        .context("failed to serialize generated schema")
}

pub(super) fn ensure_schema_has_no_removed_alias_strings(artifact: &SchemaArtifact) -> Result<()> {
    let content = serde_json::to_string(&artifact.schema).context("schema JSON serialization")?;
    let removed = [
        "messages.",
        "conversations.",
        "capabilities.",
        "events.",
        "media.get_file_url",
        "sync.set_conversation_input_state",
        "search_advanced",
        "sourceUrl",
    ];
    let offenders = removed
        .into_iter()
        .filter(|needle| content.contains(needle))
        .collect::<Vec<_>>();
    if !offenders.is_empty() {
        bail!(
            "generated schema {} contains removed compatibility strings: {}",
            artifact.type_name,
            offenders.join(", ")
        );
    }
    Ok(())
}

pub(super) fn ensure_schema_properties_are_camel_case(artifact: &SchemaArtifact) -> Result<()> {
    let mut invalid = Vec::new();
    collect_non_camel_property_names("$", &artifact.schema, &mut invalid);
    if !invalid.is_empty() {
        bail!(
            "generated schema {} contains non-camelCase property names: {}",
            artifact.type_name,
            invalid.join(", ")
        );
    }
    Ok(())
}

pub(super) fn collect_non_camel_property_names(
    path: &str,
    value: &Value,
    invalid: &mut Vec<String>,
) {
    match value {
        Value::Object(map) => {
            if let Some(Value::Object(properties)) = map.get("properties") {
                for name in properties.keys() {
                    if !is_lower_camel_or_plain(name) {
                        invalid.push(format!("{path}.properties.{name}"));
                    }
                }
            }
            for (key, child) in map {
                let child_path = if path == "$" {
                    format!("$.{key}")
                } else {
                    format!("{path}.{key}")
                };
                collect_non_camel_property_names(&child_path, child, invalid);
            }
        }
        Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                collect_non_camel_property_names(&format!("{path}[{index}]"), child, invalid);
            }
        }
        _ => {}
    }
}

pub(super) fn is_lower_camel_or_plain(name: &str) -> bool {
    !name.is_empty()
        && !name.contains('_')
        && name
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '$')
}
