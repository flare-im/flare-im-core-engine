use super::*;

#[derive(Clone, Debug)]
struct NativeDescriptorEntry {
    module: String,
    method: String,
    operation: String,
    transport: String,
    c_api: String,
    dispatch_op: String,
    request_encoding: String,
    response_encoding: String,
    return_mode: String,
    callback: String,
    handle_policy: String,
    summary: String,
}

pub(super) fn native_bridge_contract_targets(
    root: &Path,
    spec: &Value,
) -> Vec<GeneratedTextTarget> {
    let entries = native_descriptor_entries(spec);
    vec![
        GeneratedTextTarget {
            path: root.join("packages/flare-core-flutter-sdk/lib/src/generated/contract/bridge_contract.dart"),
            body: emit_dart_bridge_contract(&entries),
        },
        GeneratedTextTarget {
            path: root.join(
                "packages/flare-core-android-sdk/src/main/kotlin/com/flare/im/generated/contract/NativeCallDescriptor.kt",
            ),
            body: emit_kotlin_native_call_descriptor(),
        },
        GeneratedTextTarget {
            path: root.join(
                "packages/flare-core-android-sdk/src/main/kotlin/com/flare/im/generated/contract/NativeBridge.kt",
            ),
            body: emit_kotlin_native_bridge(),
        },
        GeneratedTextTarget {
            path: root.join(
                "packages/flare-core-android-sdk/src/main/kotlin/com/flare/im/generated/contract/NativeCallMap.kt",
            ),
            body: emit_kotlin_native_call_map(&entries),
        },
        GeneratedTextTarget {
            path: root.join(
                "packages/flare-core-apple-sdk/Sources/FlareCoreAppleSDK/generated/Contract/BridgeContract.swift",
            ),
            body: emit_swift_bridge_contract(&entries),
        },
        GeneratedTextTarget {
            path: root.join("packages/flare-core-harmony-arkts-sdk/src/main/ets/generated/contract/BridgeContract.ets"),
            body: emit_arkts_bridge_contract(&entries),
        },
        GeneratedTextTarget {
            path: root.join("packages/flare-core-harmony-cangjie-sdk/src/generated/contract/BridgeContract.cj"),
            body: emit_cangjie_bridge_contract(&entries),
        },
        GeneratedTextTarget {
            path: root.join("packages/flare-core-typescript-sdk/src/generated/contract/bridge_contract.ts"),
            body: emit_typescript_bridge_contract(&entries),
        },
    ]
}

fn native_descriptor_entries(spec: &Value) -> Vec<NativeDescriptorEntry> {
    let mut entries = Vec::new();
    for module in child_arr(spec, "modules") {
        let module_key = str_field(module, "key");
        for method in child_arr(module, "methods") {
            let operation = str_field(method, "operation");
            let binding = method.get("nativeBinding").unwrap_or(&Value::Null);
            if operation.is_empty() {
                continue;
            }
            let dispatch_op = str_field(method, "dispatchOp").to_string();
            let c_api = str_field(method, "cApi").to_string();
            let transport = str_field(method, "transport").to_string();
            entries.push(NativeDescriptorEntry {
                module: module_key.to_string(),
                method: str_field(method, "name").to_string(),
                operation: operation.to_string(),
                transport,
                c_api,
                dispatch_op: dispatch_op.clone(),
                request_encoding: str_field(binding, "requestEncoding").to_string(),
                response_encoding: str_field(binding, "responseEncoding").to_string(),
                return_mode: str_field(binding, "returnMode").to_string(),
                callback: str_field(binding, "callback").to_string(),
                handle_policy: str_field(binding, "handlePolicy").to_string(),
                summary: descriptor_summary(
                    str_field(method, "name"),
                    str_field(method, "cApi"),
                    str_field(method, "transport"),
                    operation,
                    &dispatch_op,
                ),
            });
        }
    }
    entries.push(NativeDescriptorEntry {
        module: "message_builder".to_string(),
        method: "dispatchTypedBuild".to_string(),
        operation: "message_builder.dispatch".to_string(),
        transport: "dispatch-json".to_string(),
        c_api: "flare_message_build_json".to_string(),
        dispatch_op: String::new(),
        request_encoding: "json".to_string(),
        response_encoding: "json-object".to_string(),
        return_mode: "callback".to_string(),
        callback: "FlareResultCallback".to_string(),
        handle_policy: "client-handle".to_string(),
        summary: "Internal typed message builder dispatch over `flare_message_build_json`."
            .to_string(),
    });
    entries
}

fn descriptor_summary(
    method: &str,
    c_api: &str,
    transport: &str,
    operation: &str,
    dispatch_op: &str,
) -> String {
    if dispatch_op.is_empty() {
        format!("{method} maps to `{c_api}` via `{transport}`. Operation: `{operation}`.")
    } else {
        format!(
            "{method} maps to `{c_api}` via `{transport}`, dispatch op `{dispatch_op}`. Operation: `{operation}`."
        )
    }
}

fn native_call_map_name(operation: &str) -> String {
    lower_first(&pascal_case(&operation.replace('.', "_")))
}

fn kotlin_native_call_map_name_from_operation(operation: &str) -> String {
    screaming_snake(&operation.replace('.', "_"))
}

fn quoted(value: &str) -> String {
    json_quote(value)
}

fn nullable_ts(value: &str) -> String {
    if value.is_empty() {
        "null".to_string()
    } else {
        quoted(value)
    }
}

fn nullable_swift(value: &str) -> String {
    if value.is_empty() {
        "nil".to_string()
    } else {
        quoted(value)
    }
}

fn emit_typescript_bridge_contract(entries: &[NativeDescriptorEntry]) -> String {
    let mut lines = vec![
        "/**".to_string(),
        " * GENERATED. Do not edit by hand.".to_string(),
        " *".to_string(),
        " * Native bridge descriptors map SDK operations to the real C ABI.".to_string(),
        " */".to_string(),
        "/** Describes how one SDK operation reaches the native layer. */".to_string(),
        "export interface NativeCallDescriptor {".to_string(),
        "  module: string;".to_string(),
        "  method: string;".to_string(),
        "  operation: string;".to_string(),
        "  transport: string;".to_string(),
        "  cApi: string;".to_string(),
        "  dispatchOp?: string;".to_string(),
        "  requestEncoding: string;".to_string(),
        "  responseEncoding: string;".to_string(),
        "  returnMode: string;".to_string(),
        "  callback?: string | null;".to_string(),
        "  handlePolicy: string;".to_string(),
        "}".to_string(),
        String::new(),
        "/** Platform runtimes implement this bridge using FFI, JNI, N-API, WASM or host IPC. */"
            .to_string(),
        "export interface NativeBridge {".to_string(),
        "  invoke<T>(descriptor: NativeCallDescriptor, request?: unknown): Promise<T>;".to_string(),
        "  /**".to_string(),
        "   * Installs (or, with null, removes) the host's connect token refresher. Runtimes without".to_string(),
        "   * a refresh channel leave it out and the client reports capabilityUnavailable.".to_string(),
        "   */".to_string(),
        "  setConnectTokenRefresher?(refresher: ConnectTokenRefresher | null): Promise<void>;".to_string(),
        "}".to_string(),
        String::new(),
        "/**".to_string(),
        " * Host-managed connect token refresh: called once after the gateway rejects a connection on".to_string(),
        " * authentication. Resolve the new token, or null when none can be obtained; the core waits at".to_string(),
        " * most 20 seconds and then treats it as null.".to_string(),
        " */".to_string(),
        "export type ConnectTokenRefresher = () => Promise<string | null>;".to_string(),
        String::new(),
        "/** Complete generated operation-to-native call map. */".to_string(),
        "export const NativeCallMap = {".to_string(),
    ];
    for entry in entries {
        let mut fields = vec![
            format!("module: {}", quoted(&entry.module)),
            format!("method: {}", quoted(&entry.method)),
            format!("operation: {}", quoted(&entry.operation)),
            format!("transport: {}", quoted(&entry.transport)),
            format!("cApi: {}", quoted(&entry.c_api)),
        ];
        if !entry.dispatch_op.is_empty() {
            fields.push(format!("dispatchOp: {}", quoted(&entry.dispatch_op)));
        }
        fields.extend([
            format!("requestEncoding: {}", quoted(&entry.request_encoding)),
            format!("responseEncoding: {}", quoted(&entry.response_encoding)),
            format!("returnMode: {}", quoted(&entry.return_mode)),
            format!("callback: {}", nullable_ts(&entry.callback)),
            format!("handlePolicy: {}", quoted(&entry.handle_policy)),
        ]);
        lines.push(format!("  /** {} */", entry.summary));
        lines.push(format!(
            "  {}: {{ {} }},",
            native_call_map_name(&entry.operation),
            fields.join(", ")
        ));
    }
    lines.push("} as const satisfies Record<string, NativeCallDescriptor>;".to_string());
    lines.join("\n")
}

fn emit_dart_bridge_contract(entries: &[NativeDescriptorEntry]) -> String {
    let mut lines = vec![
        "// GENERATED. Do not edit by hand.".to_string(),
        "// Native bridge descriptors generated from sdk-spec modules.".to_string(),
        String::new(),
        "/// Describes how one SDK operation reaches the native layer.".to_string(),
        "final class NativeCallDescriptor {".to_string(),
        "  const NativeCallDescriptor({".to_string(),
        "    required this.module,".to_string(),
        "    required this.method,".to_string(),
        "    required this.operation,".to_string(),
        "    required this.transport,".to_string(),
        "    required this.cApi,".to_string(),
        "    required this.requestEncoding,".to_string(),
        "    required this.responseEncoding,".to_string(),
        "    required this.returnMode,".to_string(),
        "    required this.handlePolicy,".to_string(),
        "    this.dispatchOp,".to_string(),
        "    this.callback,".to_string(),
        "  });".to_string(),
        String::new(),
        "  final String module;".to_string(),
        "  final String method;".to_string(),
        "  final String operation;".to_string(),
        "  final String transport;".to_string(),
        "  final String cApi;".to_string(),
        "  final String requestEncoding;".to_string(),
        "  final String responseEncoding;".to_string(),
        "  final String returnMode;".to_string(),
        "  final String handlePolicy;".to_string(),
        "  final String? dispatchOp;".to_string(),
        "  final String? callback;".to_string(),
        "}".to_string(),
        String::new(),
        "/// Platform runtimes implement this bridge using FFI, JNI, N-API, WASM or host IPC."
            .to_string(),
        "/// Host-managed connect token refresh: resolves the new connect token, or null when none".to_string(),
        "/// can be obtained. Called on a background isolate task; the core waits at most 20 seconds.".to_string(),
        "typedef ConnectTokenRefresher = Future<String?> Function();".to_string(),
        String::new(),
        "abstract interface class NativeBridge {".to_string(),
        "  Future<T> invoke<T>(NativeCallDescriptor descriptor, [Object? request]);".to_string(),
        "}".to_string(),
        String::new(),
        "/// Implemented by bridges that can call back for a connect token (the FFI bridge); the client".to_string(),
        "/// reports capabilityUnavailable for a bridge without it.".to_string(),
        "abstract interface class ConnectTokenRefresherBridge {".to_string(),
        "  /// Installs (or, with null, removes) the connect token refresher: registers the native".to_string(),
        "  /// trampoline with flare_sdk_set_connect_token_refresher and answers every request with".to_string(),
        "  /// flare_sdk_complete_connect_token_refresh.".to_string(),
        "  Future<void> setConnectTokenRefresher(ConnectTokenRefresher? refresher);".to_string(),
        "}".to_string(),
        String::new(),
        "abstract final class NativeCallMap {".to_string(),
        "  const NativeCallMap._();".to_string(),
        String::new(),
    ];
    for entry in entries {
        lines.push(format!("  /// {}", entry.summary));
        lines.push(format!(
            "  static const {} = NativeCallDescriptor(",
            native_call_map_name(&entry.operation)
        ));
        lines.extend([
            format!("      module: {},", quoted(&entry.module)),
            format!("      method: {},", quoted(&entry.method)),
            format!("      operation: {},", quoted(&entry.operation)),
            format!("      transport: {},", quoted(&entry.transport)),
            format!("      cApi: {},", quoted(&entry.c_api)),
            format!(
                "      requestEncoding: {},",
                quoted(&entry.request_encoding)
            ),
            format!(
                "      responseEncoding: {},",
                quoted(&entry.response_encoding)
            ),
            format!("      returnMode: {},", quoted(&entry.return_mode)),
            format!("      handlePolicy: {},", quoted(&entry.handle_policy)),
        ]);
        if !entry.dispatch_op.is_empty() {
            lines.push(format!("      dispatchOp: {},", quoted(&entry.dispatch_op)));
        }
        if !entry.callback.is_empty() {
            lines.push(format!("      callback: {},", quoted(&entry.callback)));
        }
        let last = lines.pop().unwrap_or_default();
        lines.push(format!("{});", last.trim_end_matches(',')));
        lines.push(String::new());
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines.push("}".to_string());
    lines.join("\n")
}

fn emit_kotlin_native_bridge() -> String {
    [
        "package com.flare.im.contract",
        "",
        "import com.flare.im.bridge.FlareSdkException",
        "",
        "/** GENERATED. Do not edit by hand. */",
        "/**",
        " * Host-managed connect token refresh: returns the new connect token, or null when none can be",
        " * obtained. The core waits at most 20 seconds.",
        " */",
        "typealias ConnectTokenRefresher = suspend () -> String?",
        "",
        "/** Platform runtimes implement this bridge using FFI, JNI, N-API, WASM or host IPC. */",
        "interface NativeBridge {",
        "    suspend fun <T> invoke(descriptor: NativeCallDescriptor, request: Any? = null): T",
        "",
        "    /**",
        "     * Installs (or, with null, removes) the connect token refresher: registers the native",
        "     * trampoline with flare_sdk_set_connect_token_refresher and answers every request with",
        "     * flare_sdk_complete_connect_token_refresh.",
        "     */",
        "    suspend fun setConnectTokenRefresher(refresher: ConnectTokenRefresher?) {",
        "        // Bridges without a refresh channel (test doubles) report capabilityUnavailable.",
        "        throw FlareSdkException(",
        "            code = SdkErrorCodes.CAPABILITYUNAVAILABLE,",
        "            message = \"This bridge cannot call back for a connect token.\",",
        "            operation = SdkOperations.SDK_SET_CONNECT_TOKEN_REFRESHER,",
        "        )",
        "    }",
        "}",
    ]
    .join("\n")
}

fn emit_kotlin_native_call_descriptor() -> String {
    [
        "package com.flare.im.contract",
        "",
        "/** GENERATED. Do not edit by hand. */",
        "/** Describes how one SDK operation reaches the native layer. */",
        "data class NativeCallDescriptor(",
        "    val module: String,",
        "    val method: String,",
        "    val operation: String,",
        "    val transport: String,",
        "    val cApi: String,",
        "    val requestEncoding: String,",
        "    val responseEncoding: String,",
        "    val returnMode: String,",
        "    val handlePolicy: String,",
        "    val dispatchOp: String? = null,",
        "    val callback: String? = null,",
        ")",
    ]
    .join("\n")
}

fn emit_kotlin_native_call_map(entries: &[NativeDescriptorEntry]) -> String {
    let mut lines = vec![
        "package com.flare.im.contract".to_string(),
        String::new(),
        "/** GENERATED. Do not edit by hand. */".to_string(),
        "object NativeCallMap {".to_string(),
    ];
    for entry in entries {
        let mut args = vec![
            format!("module = {}", quoted(&entry.module)),
            format!("method = {}", quoted(&entry.method)),
            format!("operation = {}", quoted(&entry.operation)),
            format!("transport = {}", quoted(&entry.transport)),
            format!("cApi = {}", quoted(&entry.c_api)),
            format!("requestEncoding = {}", quoted(&entry.request_encoding)),
            format!("responseEncoding = {}", quoted(&entry.response_encoding)),
            format!("returnMode = {}", quoted(&entry.return_mode)),
            format!("handlePolicy = {}", quoted(&entry.handle_policy)),
        ];
        if !entry.dispatch_op.is_empty() {
            args.push(format!("dispatchOp = {}", quoted(&entry.dispatch_op)));
        }
        if !entry.callback.is_empty() {
            args.push(format!("callback = {}", quoted(&entry.callback)));
        }
        lines.push(format!("    /** {} */", entry.summary));
        lines.push(format!(
            "    val {} = NativeCallDescriptor({})",
            kotlin_native_call_map_name_from_operation(&entry.operation),
            args.join(", ")
        ));
    }
    lines.push("}".to_string());
    lines.join("\n")
}

fn emit_swift_bridge_contract(entries: &[NativeDescriptorEntry]) -> String {
    let mut lines = vec![
        "import Foundation".to_string(),
        String::new(),
        "/// GENERATED. Do not edit by hand.".to_string(),
        "/// Describes how one SDK operation reaches the native layer.".to_string(),
        "public struct NativeCallDescriptor: Sendable {".to_string(),
        "    public let module: String".to_string(),
        "    public let method: String".to_string(),
        "    public let operation: String".to_string(),
        "    public let transport: String".to_string(),
        "    public let cApi: String".to_string(),
        "    public let dispatchOp: String?".to_string(),
        "    public let requestEncoding: String".to_string(),
        "    public let responseEncoding: String".to_string(),
        "    public let returnMode: String".to_string(),
        "    public let callback: String?".to_string(),
        "    public let handlePolicy: String".to_string(),
        String::new(),
        "    /// Extension packages describe their own operations with this.".to_string(),
        "    public init(module: String, method: String, operation: String, transport: String, cApi: String, dispatchOp: String?, requestEncoding: String, responseEncoding: String, returnMode: String, callback: String?, handlePolicy: String) {".to_string(),
        "        self.module = module".to_string(),
        "        self.method = method".to_string(),
        "        self.operation = operation".to_string(),
        "        self.transport = transport".to_string(),
        "        self.cApi = cApi".to_string(),
        "        self.dispatchOp = dispatchOp".to_string(),
        "        self.requestEncoding = requestEncoding".to_string(),
        "        self.responseEncoding = responseEncoding".to_string(),
        "        self.returnMode = returnMode".to_string(),
        "        self.callback = callback".to_string(),
        "        self.handlePolicy = handlePolicy".to_string(),
        "    }".to_string(),
        "}".to_string(),
        String::new(),
        "/// Host-managed connect token refresh: returns the new connect token, or nil when none can be".to_string(),
        "/// obtained. The core waits at most 20 seconds.".to_string(),
        "public typealias ConnectTokenRefresher = @Sendable () async -> String?".to_string(),
        String::new(),
        "/// Platform runtimes implement this bridge using FFI, JNI, N-API, WASM or host IPC.".to_string(),
        "public protocol NativeBridgeProtocol: AnyObject {".to_string(),
        "    func invoke(_ descriptor: NativeCallDescriptor, request: AnySendable?) async throws -> AnySendable".to_string(),
        "    /// Installs (or, with nil, removes) the connect token refresher: registers the C trampoline".to_string(),
        "    /// with flare_sdk_set_connect_token_refresher and answers every request with".to_string(),
        "    /// flare_sdk_complete_connect_token_refresh.".to_string(),
        "    func setConnectTokenRefresher(_ refresher: ConnectTokenRefresher?) async throws".to_string(),
        "}".to_string(),
        String::new(),
        "extension NativeBridgeProtocol {".to_string(),
        "    /// Bridges without a refresh channel (test doubles) report capabilityUnavailable.".to_string(),
        "    public func setConnectTokenRefresher(_ refresher: ConnectTokenRefresher?) async throws {".to_string(),
        "        throw FlareSdkException(".to_string(),
        "            code: SdkErrorCodes.capabilityUnavailable,".to_string(),
        "            message: \"This bridge cannot call back for a connect token.\",".to_string(),
        "            operation: SdkOperations.sdkSetConnectTokenRefresher".to_string(),
        "        )".to_string(),
        "    }".to_string(),
        "}".to_string(),
        String::new(),
        "public enum NativeCallMap {".to_string(),
    ];
    for entry in entries {
        lines.push(format!("    /// {}", entry.summary));
        lines.push(format!(
            "    public static let {} = NativeCallDescriptor(module: {}, method: {}, operation: {}, transport: {}, cApi: {}, dispatchOp: {}, requestEncoding: {}, responseEncoding: {}, returnMode: {}, callback: {}, handlePolicy: {})",
            swift_identifier(&native_call_map_name(&entry.operation)),
            quoted(&entry.module),
            quoted(&entry.method),
            quoted(&entry.operation),
            quoted(&entry.transport),
            quoted(&entry.c_api),
            nullable_swift(&entry.dispatch_op),
            quoted(&entry.request_encoding),
            quoted(&entry.response_encoding),
            quoted(&entry.return_mode),
            nullable_swift(&entry.callback),
            quoted(&entry.handle_policy)
        ));
    }
    lines.push("}".to_string());
    lines.join("\n")
}

fn emit_arkts_bridge_contract(entries: &[NativeDescriptorEntry]) -> String {
    let mut lines = vec![
        "// GENERATED. Do not edit by hand.".to_string(),
        "// Native bridge descriptors generated from sdk-spec modules.".to_string(),
        String::new(),
        "/** Describes how one SDK operation reaches the native layer. */".to_string(),
        "export interface NativeCallDescriptor {".to_string(),
        "  module: string;".to_string(),
        "  method: string;".to_string(),
        "  operation: string;".to_string(),
        "  transport: string;".to_string(),
        "  cApi: string;".to_string(),
        "  dispatchOp?: string;".to_string(),
        "  requestEncoding: string;".to_string(),
        "  responseEncoding: string;".to_string(),
        "  returnMode: string;".to_string(),
        "  callback?: string | null;".to_string(),
        "  handlePolicy: string;".to_string(),
        "}".to_string(),
        String::new(),
        "/** Platform runtimes implement this bridge using FFI, JNI, N-API, WASM or host IPC. */"
            .to_string(),
        "/** Host-managed connect token refresh: resolves the new connect token, or null when none can be obtained. */".to_string(),
        "export type ConnectTokenRefresher = () => Promise<string | null>;".to_string(),
        String::new(),
        "export interface NativeBridge {".to_string(),
        "  invoke<T>(descriptor: NativeCallDescriptor, request?: Object): Promise<T>;".to_string(),
        "  /**".to_string(),
        "   * Installs (or, with null, removes) the connect token refresher: registers the native".to_string(),
        "   * trampoline and answers every request with flare_sdk_complete_connect_token_refresh.".to_string(),
        "   */".to_string(),
        "  setConnectTokenRefresher?(refresher: ConnectTokenRefresher | null): Promise<void>;".to_string(),
        "}".to_string(),
        String::new(),
        "export const NativeCallMap = {".to_string(),
    ];
    for entry in entries {
        let mut fields = vec![
            format!("module: {}", quoted(&entry.module)),
            format!("method: {}", quoted(&entry.method)),
            format!("operation: {}", quoted(&entry.operation)),
            format!("transport: {}", quoted(&entry.transport)),
            format!("cApi: {}", quoted(&entry.c_api)),
        ];
        if !entry.dispatch_op.is_empty() {
            fields.push(format!("dispatchOp: {}", quoted(&entry.dispatch_op)));
        }
        fields.extend([
            format!("requestEncoding: {}", quoted(&entry.request_encoding)),
            format!("responseEncoding: {}", quoted(&entry.response_encoding)),
            format!("returnMode: {}", quoted(&entry.return_mode)),
            format!("callback: {}", nullable_ts(&entry.callback)),
            format!("handlePolicy: {}", quoted(&entry.handle_policy)),
        ]);
        lines.push(format!("  /** {} */", entry.summary));
        lines.push(format!(
            "  {}: {{ {} }},",
            native_call_map_name(&entry.operation),
            fields.join(", ")
        ));
    }
    lines.push("} as const;".to_string());
    lines.join("\n")
}

fn emit_cangjie_bridge_contract(entries: &[NativeDescriptorEntry]) -> String {
    let mut lines = vec![
        "package flare_core_harmony_cangjie_sdk.contract".to_string(),
        String::new(),
        "// GENERATED. Do not edit by hand.".to_string(),
        "// Native bridge descriptors generated from sdk-spec modules.".to_string(),
        String::new(),
        "public class NativeCallDescriptor {".to_string(),
        "    public let module: String".to_string(),
        "    public let method: String".to_string(),
        "    public let operation: String".to_string(),
        "    public let transport: String".to_string(),
        "    public let cApi: String".to_string(),
        "    public let dispatchOp: String".to_string(),
        "    public let requestEncoding: String".to_string(),
        "    public let responseEncoding: String".to_string(),
        "    public let returnMode: String".to_string(),
        "    public let callback: String".to_string(),
        "    public let handlePolicy: String".to_string(),
        String::new(),
        "    public init(module!: String, method!: String, operation!: String, transport!: String, cApi!: String, dispatchOp!: String, requestEncoding!: String, responseEncoding!: String, returnMode!: String, callback!: String, handlePolicy!: String) {".to_string(),
        "        this.module = module".to_string(),
        "        this.method = method".to_string(),
        "        this.operation = operation".to_string(),
        "        this.transport = transport".to_string(),
        "        this.cApi = cApi".to_string(),
        "        this.dispatchOp = dispatchOp".to_string(),
        "        this.requestEncoding = requestEncoding".to_string(),
        "        this.responseEncoding = responseEncoding".to_string(),
        "        this.returnMode = returnMode".to_string(),
        "        this.callback = callback".to_string(),
        "        this.handlePolicy = handlePolicy".to_string(),
        "    }".to_string(),
        "}".to_string(),
        String::new(),
        "// Runtime implementations call the real C ABI here and return native result JSON.".to_string(),
        "// Host-managed connect token refresh: returns the new connect token, or None when none can be".to_string(),
        "// obtained. Called off the caller's thread; the core waits at most 20 seconds.".to_string(),
        "public type ConnectTokenRefresher = () -> ?String".to_string(),
        String::new(),
        "public interface NativeBridge {".to_string(),
        "    func invoke(descriptor!: NativeCallDescriptor, requestJson!: String): String".to_string(),
        "    // Installs (or, with None, removes) the connect token refresher: registers the native".to_string(),
        "    // trampoline and answers every request with flare_sdk_complete_connect_token_refresh.".to_string(),
        "    func setConnectTokenRefresher(refresher: ?ConnectTokenRefresher): Unit {".to_string(),
        "        // Bridges without a refresh channel (test doubles) report capabilityUnavailable.".to_string(),
        "        throw Exception(\"FlareSdkException(code=capabilityUnavailable, operation=sdk.set_connect_token_refresher, message=This bridge cannot call back for a connect token.)\")".to_string(),
        "    }".to_string(),
        "}".to_string(),
        String::new(),
        "public class NativeCallMap {".to_string(),
    ];
    for entry in entries {
        lines.push(format!("    // {}", entry.summary));
        lines.push(format!(
            "    public static let {}: NativeCallDescriptor = NativeCallDescriptor(module: {}, method: {}, operation: {}, transport: {}, cApi: {}, dispatchOp: {}, requestEncoding: {}, responseEncoding: {}, returnMode: {}, callback: {}, handlePolicy: {})",
            native_call_map_name(&entry.operation),
            quoted(&entry.module),
            quoted(&entry.method),
            quoted(&entry.operation),
            quoted(&entry.transport),
            quoted(&entry.c_api),
            quoted(&entry.dispatch_op),
            quoted(&entry.request_encoding),
            quoted(&entry.response_encoding),
            quoted(&entry.return_mode),
            quoted(&entry.callback),
            quoted(&entry.handle_policy)
        ));
    }
    lines.push("}".to_string());
    lines.join("\n")
}
