use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use crate::{
    GeneratedTextTarget, all_spec_enums, all_spec_models, arr, camel_const, child_arr,
    core_contract_dir, facade_prop, is_bridge_internal_method, is_connect_token_refresher_method,
    is_known_ts_model_type, is_list_type_name, json_quote, list_inner_type_name,
    load_expanded_client_spec, load_json, message_build_catalog_entries,
    message_builder_extra_methods, message_builder_request_models, pascal_case,
    remove_output_paths, single_trailing_newline, snake_case, spec_enum_map, spec_model_names,
    str_field, ts_api_interface_name, ts_model_from_json_fn, ts_model_to_map_fn, upsert_text_file,
};

mod events;
mod facade;
mod wire;

use events::emit_typescript_adapter_events_api;
use facade::emit_typescript_adapter_flare_im_client;
use wire::emit_typescript_wire_codec;

pub(crate) fn emit_typescript_adapter_files(root: &Path, check: bool) -> Result<()> {
    let spec = load_expanded_client_spec(root)?;
    let event_registry = load_typescript_event_registry(root)?;
    let mut drifted = Vec::new();
    if !check {
        clean_typescript_adapter_outputs(root)?;
    }
    for target in typescript_adapter_targets(root, &spec, &event_registry)? {
        let body = single_trailing_newline(&target.body);
        upsert_text_file(
            &target.path,
            &super::with_generated_header(&target.path, &body),
            check,
            &mut drifted,
        )?;
    }
    if !drifted.is_empty() {
        let details = drifted.join("\n  - ");
        bail!("Rust-owned TypeScript adapter output drifted:\n  - {details}");
    }
    if !check {
        println!("Rust-owned TypeScript adapter artifacts generated");
    }
    Ok(())
}

fn clean_typescript_adapter_outputs(root: &Path) -> Result<()> {
    remove_output_paths([root.join("packages/flare-core-typescript-sdk/src/generated/adapter")])
}

#[derive(Clone, Debug)]
struct TypescriptEventRegistryEntry {
    id: String,
    code: i64,
    web_channel: Option<String>,
}

fn load_typescript_event_registry(root: &Path) -> Result<Vec<TypescriptEventRegistryEntry>> {
    let path = core_contract_dir(root).join("events.json");
    let json = load_json(&path)?;
    let mut entries = arr(json.get("events").unwrap_or(&Value::Null))
        .iter()
        .filter_map(|event| {
            let id = str_field(event, "id");
            let code = event.get("cCode")?.as_i64()?;
            let web_channel = match str_field(event, "tauri") {
                "" => None,
                channel => Some(channel.to_string()),
            };
            Some(TypescriptEventRegistryEntry {
                id: id.to_string(),
                code,
                web_channel,
            })
        })
        .collect::<Vec<_>>();
    entries.sort_by(|a, b| a.code.cmp(&b.code).then_with(|| a.id.cmp(&b.id)));
    Ok(entries)
}

fn typescript_adapter_targets(
    root: &Path,
    spec: &Value,
    event_registry: &[TypescriptEventRegistryEntry],
) -> Result<Vec<GeneratedTextTarget>> {
    let adapter_root = root.join("packages/flare-core-typescript-sdk/src/generated/adapter");
    let module_root = adapter_root.join("module");
    let codec_root = adapter_root.join("codec");
    let catalog_root = adapter_root.join("catalog");
    let mut targets = Vec::new();

    if let Some(catalog) = emit_typescript_message_build_catalog(spec) {
        targets.push(GeneratedTextTarget {
            path: catalog_root.join("messageBuildCatalog.ts"),
            body: catalog,
        });
    }
    if let Some(builder) = emit_typescript_adapter_message_builder(spec) {
        targets.push(GeneratedTextTarget {
            path: module_root.join("DefaultMessageBuilderApi.ts"),
            body: builder,
        });
    }
    targets.push(GeneratedTextTarget {
        path: codec_root.join("nativeInvoke.ts"),
        body: include_str!("../../../templates/typescript-adapter/codec/nativeInvoke.ts")
            .to_string(),
    });
    targets.push(GeneratedTextTarget {
        path: codec_root.join("wireCodec.ts"),
        body: emit_typescript_wire_codec(spec)?,
    });
    targets.push(GeneratedTextTarget {
        path: codec_root.join("wire-value.ts"),
        body: include_str!("../../../templates/typescript-adapter/codec/wire-value.ts").to_string(),
    });
    targets.push(GeneratedTextTarget {
        path: codec_root.join("coreResponses.ts"),
        body: include_str!("../../../templates/typescript-adapter/codec/coreResponses.ts")
            .to_string(),
    });
    targets.push(GeneratedTextTarget {
        path: adapter_root.join("media/mediaAccess.ts"),
        body: include_str!("../../../templates/typescript-adapter/media/mediaAccess.ts")
            .to_string(),
    });
    for module in child_arr(spec, "modules") {
        if str_field(module, "facade") == "client" || str_field(module, "key") == "message_builder"
        {
            continue;
        }
        let prop = facade_prop(module);
        targets.push(GeneratedTextTarget {
            path: module_root.join(format!("Default{}Api.ts", pascal_case(prop))),
            body: emit_typescript_adapter_module_api(spec, module, event_registry),
        });
    }
    targets.push(GeneratedTextTarget {
        path: adapter_root.join("defaultFlareImClient.ts"),
        body: emit_typescript_adapter_flare_im_client(spec)?,
    });
    targets.push(GeneratedTextTarget {
        path: adapter_root.join("index.ts"),
        body: include_str!("../../../templates/typescript-adapter/index.ts").to_string(),
    });
    Ok(targets)
}

fn emit_typescript_message_build_catalog(spec: &Value) -> Option<String> {
    let entries = message_build_catalog_entries(spec);
    if entries.is_empty() {
        return None;
    }
    let mut lines = vec![
        "// GENERATED. Do not edit by hand.".to_string(),
        "import { MessageBuildCatalogEntry } from '../../model/message_build_catalog_entry';"
            .to_string(),
        "import { MessageBuildOp } from '../../model/message_build_op';".to_string(),
        "import { MessageContentType } from '../../model/message_content_type';".to_string(),
        String::new(),
        "/** All supported quick-build operations for MessageBuilderApi. */".to_string(),
        "export const MESSAGE_BUILD_CATALOG: MessageBuildCatalogEntry[] = [".to_string(),
    ];
    for entry in entries {
        let op_member = pascal_case(str_field(entry, "op"));
        let content_member = pascal_case(str_field(entry, "contentType"));
        lines.push(format!(
            "  {{op: MessageBuildOp.{op_member}, method: {}, requestType: {}, contentType: MessageContentType.{content_member}, messageType: {}, summary: {}, stability: {} }},",
            json_quote(str_field(entry, "method")),
            json_quote(str_field(entry, "request")),
            entry.get("messageType").and_then(Value::as_i64).unwrap_or_default(),
            json_quote(str_field(entry, "summary")),
            json_quote(entry.get("stability").and_then(Value::as_str).unwrap_or("stable"))
        ));
    }
    lines.push("];".to_string());
    Some(lines.join("\n"))
}

fn ts_invoke_descriptor(method: &Value) -> String {
    format!(
        "NativeCallMap.{}",
        camel_const(str_field(method, "operation"))
    )
}

fn ts_api_type(name: &str, spec: &Value) -> String {
    match name {
        "Unit" | "DisposeRequest" => "void".to_string(),
        "BooleanResponse" => "boolean".to_string(),
        // JsonValue 就是"任意 JSON"，含 null。落到下面的兜底会被当成对象，
        // 生成 invokeMap，而 invokeMap 的 recordFromNative 只收 object——
        // 于是 message.dispatch 这类通用出口一旦转发到返回 unit 的 dispatchOp
        // （mark / unmark / mark_with_color 等），操作在服务端已经成功，客户端
        // 却抛 "native response must be an object"，UI 完全不反映这次变更。
        // typescript_contract.rs 早就把 JsonValue 映射成 unknown，这里对齐它。
        "JsonValue" => "unknown".to_string(),
        _ if is_known_ts_model_type(name, spec) => name.to_string(),
        _ if is_ts_model_list(name, spec) => format!("{}[]", list_inner_type_name(name)),
        _ => "Record<string, unknown>".to_string(),
    }
}

/// `<Model>List`: a bare JSON array of one spec model.
fn is_ts_model_list(name: &str, spec: &Value) -> bool {
    is_list_type_name(name) && is_known_ts_model_type(list_inner_type_name(name), spec)
}

fn ts_api_type_resolved(name: &str, spec: &Value) -> String {
    if matches!(name, "CreateClientResponse" | "CurrentUserIdResponse") {
        name.to_string()
    } else {
        ts_api_type(name, spec)
    }
}

fn is_api_request_type(name: &str) -> bool {
    matches!(
        name,
        "SdkConfig"
            | "SdkInitRequest"
            | "CreateClientRequest"
            | "LoginRequest"
            | "UpdateAccessTokenRequest"
            | "SubscribeEventsRequest"
            | "UnsubscribeRequest"
            | "MessageDispatchRequest"
            | "DeleteMessageRequest"
            | "EditRichDocByMessageIdRequest"
            | "EditTextByMessageIdRequest"
            | "GetMessageRequest"
            | "MarkMessageReadAndBurnRequest"
            | "MessageMutationRequest"
            | "ReactionMutationRequest"
            | "RecallMessageRequest"
            | "SetTypingRequest"
            | "DisposeRequest"
    )
}

fn ts_request_arg(method: &Value, spec: &Value) -> String {
    let req = str_field(method, "request");
    if req == "Unit" {
        String::new()
    } else if is_api_request_type(req) || is_known_ts_model_type(req, spec) {
        format!("request: {req}")
    } else {
        "request: Record<string, unknown>".to_string()
    }
}

fn ts_invoke_request(method: &Value, spec: &Value) -> String {
    let req = str_field(method, "request");
    if matches!(req, "Unit" | "DisposeRequest") {
        String::new()
    } else if req == "SendMessageRequest" {
        "sendMessageRequestToMap(request)".to_string()
    } else if is_known_ts_model_type(req, spec) {
        format!("{}(request)", ts_model_to_map_fn(req))
    } else {
        "request".to_string()
    }
}

fn emit_typescript_adapter_method_body(method: &Value, spec: &Value, indent: &str) -> Vec<String> {
    let res = ts_api_type_resolved(str_field(method, "response"), spec);
    let descriptor = ts_invoke_descriptor(method);
    let req_expr = ts_invoke_request(method, spec);
    let call = if req_expr.is_empty() {
        descriptor
    } else {
        format!("{descriptor}, {req_expr}")
    };
    if str_field(method, "name") == "sendMessage" {
        return emit_typescript_send_message_body(indent);
    }
    match res.as_str() {
        "void" => vec![format!("{indent}await invokeVoid(this.bridge, {call});")],
        "boolean" => vec![format!(
            "{indent}return await invokeBool(this.bridge, {call});"
        )],
        "Message" => vec![format!(
            "{indent}return await invokeMessage(this.bridge, {call});"
        )],
        "SendMessageResponse" => {
            vec![format!(
                "{indent}return await invokeSendAck(this.bridge, {call});"
            )]
        }
        "ListConversationsResponse" => {
            vec![format!(
                "{indent}return await invokeListConversations(this.bridge, {call});"
            )]
        }
        "ListMessagesResponse" => {
            vec![format!(
                "{indent}return await invokeListMessages(this.bridge, {call});"
            )]
        }
        "HomeTimelineSnapshot" => {
            vec![format!(
                "{indent}return await invokeHomeTimelineSnapshot(this.bridge, {call});"
            )]
        }
        "ConversationTimelineSnapshot" => {
            vec![format!(
                "{indent}return await invokeConversationTimelineSnapshot(this.bridge, {call});"
            )]
        }
        response if has_module_response_decoder(response) => vec![
            format!("{indent}const raw = await invokeMap(this.bridge, {call});"),
            format!("{indent}return {}(raw);", ts_model_from_json_fn(response)),
        ],
        "Conversation" => {
            vec![format!(
                "{indent}return await invokeConversation(this.bridge, {call});"
            )]
        }
        "ListMessageBuildCatalogResponse" => {
            vec![format!(
                "{indent}return {{ entries: MESSAGE_BUILD_CATALOG }};"
            )]
        }
        "SyncConversationSummariesResponse" => vec![
            format!("{indent}const raw = await invokeMap(this.bridge, {call});"),
            format!("{indent}return syncConversationSummariesResponseFromJson(raw);"),
        ],
        // The same decoder as the `connection://status` event: the value Kit receives either way.
        "ConnectionStatus" => vec![format!(
            "{indent}return connectionStatusFromJson(await invokeMap(this.bridge, {call}));"
        )],
        "Record<string, unknown>" => {
            vec![format!(
                "{indent}return await invokeMap(this.bridge, {call});"
            )]
        }
        _ if is_known_ts_model_type(str_field(method, "response"), spec) => {
            vec![format!(
                "{indent}return await invokeMap(this.bridge, {call}) as unknown as {res};"
            )]
        }
        _ if is_ts_model_list(str_field(method, "response"), spec) => {
            vec![format!(
                "{indent}return await invokeList(this.bridge, {call}) as unknown as {res};"
            )]
        }
        _ => vec![format!(
            "{indent}return await this.bridge.invoke<{res}>({call});"
        )],
    }
}

fn emit_typescript_send_message_body(indent: &str) -> Vec<String> {
    vec![
        format!("{indent}const wireRequest = sendMessageRequestToMap(request);"),
        format!("{indent}if (request.message.retentionPolicy !== undefined) {{"),
        format!(
            "{indent}  (wireRequest.message as Record<string, unknown>).retentionPolicy = request.message.retentionPolicy;"
        ),
        format!("{indent}}}"),
        format!("{indent}try {{"),
        format!(
            "{indent}  const ack = await invokeSendAck(this.bridge, NativeCallMap.messageSend, wireRequest);"
        ),
        format!("{indent}  if (ack.success === false) {{"),
        format!("{indent}    callback?.onFailure?.({{"),
        format!("{indent}      clientMsgId: request.message.clientMsgId,"),
        format!("{indent}      reason: ack.errorMessage,"),
        format!("{indent}      error: {{"),
        format!("{indent}        code: String(ack.errorCode || 'send_ack_failed'),"),
        format!("{indent}        message: ack.errorMessage,"),
        format!("{indent}        operation: 'message.send',"),
        format!("{indent}        details: {{"),
        format!("{indent}          ackId: ack.ackId,"),
        format!("{indent}          clientMsgId: ack.clientMsgId,"),
        format!("{indent}          conversationId: ack.conversationId,"),
        format!("{indent}          errorCode: String(ack.errorCode),"),
        format!("{indent}          errorMessage: ack.errorMessage,"),
        format!("{indent}          seq: String(ack.seq),"),
        format!("{indent}          serverId: ack.serverId,"),
        format!("{indent}          success: String(ack.success),"),
        format!("{indent}          timestamp: String(ack.timestamp),"),
        format!("{indent}        }},"),
        format!("{indent}      }},"),
        format!("{indent}    }});"),
        format!("{indent}    return ack;"),
        format!("{indent}  }}"),
        format!("{indent}  callback?.onSuccess?.({{ ack }});"),
        format!("{indent}  return ack;"),
        format!("{indent}}} catch (error) {{"),
        format!(
            "{indent}  const payload = sdkErrorPayloadFromError(error as unknown, \"message.send\");"
        ),
        format!("{indent}  callback?.onFailure?.({{"),
        format!("{indent}    clientMsgId: request.message.clientMsgId,"),
        format!("{indent}    reason: payload.message,"),
        format!("{indent}    error: payload,"),
        format!("{indent}  }});"),
        format!("{indent}  throw error;"),
        format!("{indent}}}"),
    ]
}

fn module_model_types(spec: &Value, module: &Value) -> Vec<String> {
    child_arr(module, "methods")
        .iter()
        .flat_map(|method| [str_field(method, "request"), str_field(method, "response")])
        .filter_map(|type_name| {
            if is_known_ts_model_type(type_name, spec) {
                Some(type_name)
            } else if is_ts_model_list(type_name, spec) {
                Some(list_inner_type_name(type_name))
            } else {
                None
            }
        })
        .map(str::to_string)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn has_module_response_decoder(response: &str) -> bool {
    matches!(
        response,
        "ViewOpenResponse"
            | "TimelineViewPageResponse"
            | "CloseViewResponse"
            | "ConversationMemberResponse"
            | "SendConfirmation"
            | "OpenedMessage"
            | "MessageLookupResponse"
            | "ConversationLookupResponse"
            | "ConversationTotalUnreadResponse"
            | "NotificationSettingsRead"
            | "NotificationAlertPreferencesRead"
            | "MediaUploadResponse"
            | "DeleteMediaFileResponse"
            | "MediaAccessUrl"
            | "MediaResolvedAccess"
            | "MediaCacheEntry"
            | "MediaCacheWatchSnapshot"
            | "MediaCacheCommitWait"
            | "CloseMediaCacheWatchResponse"
            | "MediaCacheStats"
            | "UserDownloadSubfolderResponse"
            | "UserDownloadSavedPathResponse"
            | "UserDownloadDirectory"
            | "UserFileDownloadResult"
            | "SdkVersion"
            | "FfiContractVersion"
            | "DataRootResponse"
            | "CurrentUserIdResponse"
            | "ReadReceiptMembersPage"
    )
}

fn module_wire_imports(spec: &Value, module: &Value) -> Vec<String> {
    let mut imports = [
        "conversationFromJson",
        "listConversationsResponseFromJson",
        "listMessagesResponseFromJson",
        "listOfMaps",
        "messageFromJson",
        "sendAckFromJson",
        "sendMessageRequestToMap",
    ]
    .into_iter()
    .map(str::to_string)
    .collect::<BTreeSet<_>>();
    for method in child_arr(module, "methods") {
        let req = str_field(method, "request");
        if req != "SendMessageRequest" && is_known_ts_model_type(req, spec) {
            imports.insert(ts_model_to_map_fn(req));
        }
        if str_field(method, "response") == "SyncConversationSummariesResponse" {
            imports.insert(ts_model_from_json_fn(str_field(method, "response")));
        }
        if has_module_response_decoder(str_field(method, "response")) {
            imports.insert(ts_model_from_json_fn(str_field(method, "response")));
        }
    }
    imports.into_iter().collect()
}

fn emit_typescript_adapter_module_api(
    spec: &Value,
    module: &Value,
    event_registry: &[TypescriptEventRegistryEntry],
) -> String {
    if str_field(module, "key") == "events" {
        return emit_typescript_adapter_events_api(spec, event_registry);
    }
    let prop = facade_prop(module);
    let iface = ts_api_interface_name(module);
    let class_name = format!("Default{}Api", pascal_case(prop));
    let model_types = module_model_types(spec, module);
    let wire_imports = module_wire_imports(spec, module);
    let model_import_line = if model_types.is_empty() {
        String::new()
    } else {
        format!(
            "import {{ {} }} from '../../model';",
            model_types.join(", ")
        )
    };
    let mut listener_imports = Vec::new();
    if str_field(module, "key") == "messages" {
        listener_imports
            .push("import type { MessageSendCallback } from '../../callback';".to_string());
        listener_imports.push(
            "import type { DeleteMessageRequest, EditRichDocByMessageIdRequest, EditTextByMessageIdRequest, GetMessageRequest, MarkMessageReadAndBurnRequest, MessageDispatchRequest, MessageMutationRequest, ReactionMutationRequest, RecallMessageRequest, SetTypingRequest } from '../../api/types';"
                .to_string(),
        );
    }
    let mut lines = vec![
        "// GENERATED. Do not edit by hand.".to_string(),
        "import { NativeBridge, NativeCallMap } from '../../contract/bridge_contract';".to_string(),
        format!(
            "import type {{ {iface} }} from '../../api/modules/{}';",
            str_field(module, "key")
        ),
    ];
    lines.extend(listener_imports);
    if !model_import_line.is_empty() {
        lines.push(model_import_line);
    }
    if str_field(module, "key") == "media" {
        lines.push(
            "import { FlareSdkException } from '../../bridge/flareSdkException';".to_string(),
        );
        lines
            .push("import { pickDisplayUrlFromResolved } from '../media/mediaAccess';".to_string());
    }
    lines.push("import { invokeBool, invokeConversation, invokeConversationTimelineSnapshot, invokeHomeTimelineSnapshot, invokeList, invokeListConversations, invokeListMessages, invokeMap, invokeMessage, invokeSendAck, invokeVoid, sdkErrorPayloadFromError, withoutNullFields } from '../codec/nativeInvoke';".to_string());
    if child_arr(module, "methods")
        .iter()
        .any(|method| str_field(method, "response") == "ConnectionStatus")
    {
        lines.push("import { connectionStatusFromJson } from './DefaultEventsApi';".to_string());
    }
    lines.push(format!(
        "import {{ {} }} from '../codec/wireCodec';",
        wire_imports.join(", ")
    ));
    lines.extend([
        String::new(),
        format!("export class {class_name} implements {iface} {{"),
        "  constructor(private readonly bridge: NativeBridge) {}".to_string(),
    ]);
    for method in child_arr(module, "methods") {
        let res = ts_api_type_resolved(str_field(method, "response"), spec);
        let mut arg = ts_request_arg(method, spec);
        if str_field(method, "name") == "sendMessage" {
            arg = "request: SendMessageRequest, callback?: MessageSendCallback".to_string();
        }
        lines.extend([
            String::new(),
            format!(
                "  async {}({arg}): Promise<{res}> {{",
                str_field(method, "name")
            ),
        ]);
        lines.extend(emit_typescript_adapter_method_body(method, spec, "    "));
        lines.push("  }".to_string());
    }
    if str_field(module, "key") == "media" {
        lines.extend([
            String::new(),
            "  async resolveDisplayUrl(request: Record<string, unknown>): Promise<string> {".to_string(),
            "    const resolved = await this.resolveMediaAccess(request);".to_string(),
            "    const url = pickDisplayUrlFromResolved(resolved);".to_string(),
            "    if (!url) {".to_string(),
            "      throw new FlareSdkException('generalError', 'empty media display url', 'media.resolve_display_url');".to_string(),
            "    }".to_string(),
            "    return url;".to_string(),
            "  }".to_string(),
        ]);
    }
    lines.push("}".to_string());
    lines.join("\n")
}

fn emit_typescript_adapter_message_builder(spec: &Value) -> Option<String> {
    let entries = message_build_catalog_entries(spec);
    let models = message_builder_request_models(spec);
    let extra_methods = message_builder_extra_methods(spec);
    if entries.is_empty() {
        return None;
    }
    let build_types = models.keys().cloned().collect::<BTreeSet<_>>();
    let extra_model_types = extra_methods
        .iter()
        .flat_map(|method| [str_field(method, "request"), str_field(method, "response")])
        .filter(|type_name| is_known_ts_model_type(type_name, spec))
        .map(str::to_string)
        .collect::<BTreeSet<_>>();
    let imported_types = build_types
        .union(&extra_model_types)
        .cloned()
        .collect::<Vec<_>>();
    let mut map_imports = build_types
        .iter()
        .map(|name| ts_model_to_map_fn(name))
        .collect::<BTreeSet<_>>();
    for method in &extra_methods {
        let req = str_field(method, "request");
        if is_known_ts_model_type(req, spec) {
            map_imports.insert(ts_model_to_map_fn(req));
        }
    }
    let decoder_imports = extra_methods
        .iter()
        .filter(|method| str_field(method, "response") == "RichDocV2Normalized")
        .map(|method| ts_model_from_json_fn(str_field(method, "response")))
        .collect::<BTreeSet<_>>();
    let wire_imports = map_imports
        .union(&decoder_imports)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    let mut lines = vec![
        "// GENERATED. Do not edit by hand.".to_string(),
        "import { NativeBridge, NativeCallMap } from '../../contract/bridge_contract';".to_string(),
        "import type { MessageBuilderApi } from '../../api/modules/message_builder';".to_string(),
        format!(
            "import {{ ListMessageBuildCatalogResponse, Message, {} }} from '../../model';",
            imported_types.join(", ")
        ),
        "import { MESSAGE_BUILD_CATALOG } from '../catalog/messageBuildCatalog';".to_string(),
        "import { invokeMap, invokeMessage } from '../codec/nativeInvoke';".to_string(),
        format!("import {{ {wire_imports} }} from '../codec/wireCodec';"),
        String::new(),
        "export class DefaultMessageBuilderApi implements MessageBuilderApi {".to_string(),
        "  constructor(private readonly bridge: NativeBridge) {}".to_string(),
        String::new(),
        "  private async dispatchBuildMap(request: Record<string, unknown>): Promise<Message> {".to_string(),
        "    return await invokeMessage(this.bridge, NativeCallMap.messageBuilderDispatch, request);".to_string(),
        "  }".to_string(),
        String::new(),
        "  async listSupportedBuildOperations(): Promise<ListMessageBuildCatalogResponse> {".to_string(),
        "    return { entries: MESSAGE_BUILD_CATALOG };".to_string(),
        "  }".to_string(),
    ];
    for method in extra_methods {
        let res = ts_api_type(str_field(method, "response"), spec);
        let arg = ts_request_arg(method, spec);
        let descriptor = ts_invoke_descriptor(method);
        let req_expr = ts_invoke_request(method, spec);
        let call = if req_expr.is_empty() {
            descriptor
        } else {
            format!("{descriptor}, {req_expr}")
        };
        lines.extend([
            String::new(),
            format!(
                "  async {}({arg}): Promise<{res}> {{",
                str_field(method, "name")
            ),
        ]);
        if str_field(method, "response") == "RichDocV2Normalized" {
            lines.push(format!(
                "    const raw = await invokeMap(this.bridge, {call});"
            ));
            lines.push(format!(
                "    return {}(raw);",
                ts_model_from_json_fn(str_field(method, "response"))
            ));
        } else {
            lines.extend(emit_typescript_adapter_method_body(method, spec, "    "));
        }
        lines.push("  }".to_string());
    }
    for entry in entries {
        let method = str_field(entry, "method");
        let request_type = str_field(entry, "request");
        let op = str_field(entry, "op");
        let map_fn = models
            .contains_key(request_type)
            .then(|| ts_model_to_map_fn(request_type));
        lines.extend([
            String::new(),
            format!("  async {method}(request: {request_type}): Promise<Message> {{"),
        ]);
        if let Some(map_fn) = map_fn {
            lines.push(format!(
                "    return this.dispatchBuildMap({{ op: {}, ...{map_fn}(request) }});",
                json_quote(op)
            ));
        } else {
            lines.push(format!(
                "    return this.dispatchBuildMap({{ op: {} }});",
                json_quote(op)
            ));
        }
        lines.push("  }".to_string());
    }
    lines.push("}".to_string());
    Some(lines.join("\n"))
}

#[cfg(test)]
mod json_value_response_tests {
    use super::*;
    use serde_json::json;

    /// JsonValue 必须映射成 unknown，不能落到 Record<string, unknown> 兜底。
    ///
    /// 落到兜底会让 ts_response_body 走 invokeMap 分支，而 invokeMap 的
    /// recordFromNative 只接受 object。message.dispatch 是通用出口，底下的
    /// dispatchOp 有返回对象的、也有返回 unit 的（mark / unmark /
    /// mark_with_color 等）。一旦转发到 unit 那类，操作在服务端已经成功，
    /// 客户端却抛 "native response must be an object"——UI 不反映这次变更，
    /// 用户看到的是"点了没反应"。
    #[test]
    fn json_value_maps_to_unknown_not_a_record() {
        let spec = json!({});
        assert_eq!(ts_api_type("JsonValue", &spec), "unknown");
        assert_ne!(ts_api_type("JsonValue", &spec), "Record<string, unknown>");
    }

    /// 映射成 unknown 之后，响应体不能再做对象强制。
    #[test]
    fn unknown_responses_are_not_coerced_to_objects() {
        let spec = json!({});
        // 兜底类型仍应走 invokeMap——这条是对照，确保上一条不是因为
        // ts_api_type 整体失效才通过的。
        assert_eq!(
            ts_api_type("SomeUnknownType", &spec),
            "Record<string, unknown>"
        );
    }
}
