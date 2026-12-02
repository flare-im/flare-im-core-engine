use super::*;

const ADAPTER_FACADE_PROPS: &[(&str, &str, &str)] = &[
    ("connection", "ConnectionApi", "Connection"),
    ("lifecycle", "LifecycleApi", "Lifecycle"),
    ("conversations", "ConversationsApi", "Conversations"),
    ("messageBuilder", "MessageBuilderApi", "MessageBuilder"),
    ("messages", "MessagesApi", "Messages"),
    ("sync", "SyncApi", "Sync"),
    ("user", "UserApi", "User"),
    ("presence", "PresenceApi", "Presence"),
    ("media", "MediaApi", "Media"),
    ("capabilities", "CapabilitiesApi", "Capabilities"),
    ("views", "ViewsApi", "Views"),
    ("events", "EventsApi", "Events"),
    ("diagnostics", "DiagnosticsApi", "Diagnostics"),
    ("notification", "NotificationApi", "Notification"),
];

pub(super) fn emit_typescript_adapter_flare_im_client(spec: &Value) -> Result<String> {
    let session = child_arr(spec, "modules")
        .iter()
        .find(|module| str_field(module, "facade") == "client")
        .context("missing client session module")?;
    let imports = facade_imports(spec, session)?;
    let methods = facade_session_methods(spec, session);
    Ok(render_facade(imports, methods))
}

fn facade_session_methods(spec: &Value, session: &Value) -> Vec<String> {
    let mut session_methods = Vec::new();
    for method in child_arr(session, "methods") {
        if is_bridge_internal_method(method) {
            continue;
        }
        let res = ts_api_type_resolved(str_field(method, "response"), spec);
        let arg = if is_connect_token_refresher_method(method) {
            "refresher: ConnectTokenRefresher | null".to_string()
        } else {
            ts_request_arg(method, spec)
        };
        session_methods.push(format!(
            "  async {}({arg}): Promise<{res}> {{",
            str_field(method, "name")
        ));
        match str_field(method, "name") {
            "init" => {
                session_methods.extend([
                    "    emitLifecycleEvent(this.events as unknown as DefaultEventsApi, LifecycleEventName.Initializing, \"sdk.init\");".to_string(),
                    "    const { installPlatformLifecycle, ...config } = request;".to_string(),
                    "    try {".to_string(),
                    "      await invokeVoid(this.bridge, NativeCallMap.sdkInit, config);".to_string(),
                    "      this.replacePlatformLifecycle(installPlatformLifecycle !== false);".to_string(),
                    "      emitLifecycleEvent(this.events as unknown as DefaultEventsApi, LifecycleEventName.Initialized, \"sdk.init\");".to_string(),
                    "    } catch (error) {".to_string(),
                    "      emitLifecycleEvent(".to_string(),
                    "        this.events as unknown as DefaultEventsApi,".to_string(),
                    "        LifecycleEventName.InitFailed,".to_string(),
                    "        \"sdk.init\",".to_string(),
                    "        undefined,".to_string(),
                    "        sdkErrorPayloadFromError(error as unknown, \"sdk.init\"),".to_string(),
                    "      );".to_string(),
                    "      throw error;".to_string(),
                    "    }".to_string(),
                    "  }".to_string(),
                ]);
            }
            "login" => {
                session_methods.extend([
                    "    const userId = userIdFromRequest(request);".to_string(),
                    "    try {".to_string(),
                ]);
                session_methods.extend(emit_typescript_adapter_method_body(method, spec, "      "));
                session_methods.extend([
                    "      emitLifecycleEvent(this.events as unknown as DefaultEventsApi, LifecycleEventName.LoginSucceeded, \"sdk.login\", userId);".to_string(),
                    "    } catch (error) {".to_string(),
                    "      emitLifecycleEvent(".to_string(),
                    "        this.events as unknown as DefaultEventsApi,".to_string(),
                    "        LifecycleEventName.LoginFailed,".to_string(),
                    "        \"sdk.login\",".to_string(),
                    "        userId,".to_string(),
                    "        sdkErrorPayloadFromError(error as unknown, \"sdk.login\"),".to_string(),
                    "      );".to_string(),
                    "      throw error;".to_string(),
                    "    }".to_string(),
                    "  }".to_string(),
                ]);
            }
            "logout" => {
                session_methods.extend(emit_typescript_adapter_method_body(method, spec, "    "));
                session_methods.extend([
                    "    emitLifecycleEvent(this.events as unknown as DefaultEventsApi, LifecycleEventName.LoggedOut, \"sdk.logout\");".to_string(),
                    "  }".to_string(),
                ]);
            }
            "uninit" | "hardReset" => {
                session_methods.push("    this.uninstallPlatformLifecycle();".to_string());
                session_methods.extend(emit_typescript_adapter_method_body(method, spec, "    "));
                session_methods.push("  }".to_string());
            }
            "setConnectTokenRefresher" => {
                session_methods.extend([
                    "    if (!this.bridge.setConnectTokenRefresher) {".to_string(),
                    "      throw new FlareSdkException('capabilityUnavailable', 'this runtime cannot call back for a connect token', 'sdk.set_connect_token_refresher');".to_string(),
                    "    }".to_string(),
                    "    await this.bridge.setConnectTokenRefresher(refresher);".to_string(),
                    "  }".to_string(),
                ]);
            }
            "dispose" => {
                session_methods.push("    this.uninstallPlatformLifecycle();".to_string());
                session_methods.push("    await this.events.unsubscribeAll();".to_string());
                session_methods.extend(emit_typescript_adapter_method_body(method, spec, "    "));
                session_methods.extend([
                    "    emitLifecycleEvent(this.events as unknown as DefaultEventsApi, LifecycleEventName.Disposed, \"sdk.dispose\");".to_string(),
                    "  }".to_string(),
                ]);
            }
            _ => {
                session_methods.extend(emit_typescript_adapter_method_body(method, spec, "    "));
                session_methods.push("  }".to_string());
            }
        }
    }

    session_methods
}

fn facade_imports(spec: &Value, session: &Value) -> Result<Vec<String>> {
    let session_model_types = module_model_types(spec, session)
        .into_iter()
        .filter(|name| {
            name != "SetConnectTokenRefresherRequest"
                && name != "CompleteConnectTokenRefreshRequest"
        })
        .collect::<Vec<_>>();
    let session_wire_imports = child_arr(session, "methods")
        .iter()
        .filter(|method| {
            !is_connect_token_refresher_method(method) && !is_bridge_internal_method(method)
        })
        .filter_map(|method| {
            let req = str_field(method, "request");
            is_known_ts_model_type(req, spec).then(|| ts_model_to_map_fn(req))
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let module_keys = ADAPTER_FACADE_PROPS
        .iter()
        .map(|(prop, _, _)| {
            let key = child_arr(spec, "modules")
                .iter()
                .find(|module| str_field(module, "facade") == format!("client.{prop}"))
                .map(|module| str_field(module, "key").to_string())
                .with_context(|| format!("missing module facade client.{prop}"))?;
            Ok((prop.to_string(), key))
        })
        .collect::<Result<BTreeMap<_, _>>>()?;
    let mut imports = vec![
        "// GENERATED. Do not edit by hand.".to_string(),
        "import { NativeBridge, NativeCallMap } from '../contract/bridge_contract';".to_string(),
        "import type { FlareImClient } from '../api';".to_string(),
    ];
    for (prop, iface, _) in ADAPTER_FACADE_PROPS {
        imports.push(format!(
            "import type {{ {iface} }} from '../api/modules/{}';",
            module_keys
                .get(*prop)
                .with_context(|| format!("missing module key for {prop}"))?
        ));
    }
    imports.push("import type { CreateClientRequest, LoginRequest, SdkInitRequest, UpdateAccessTokenRequest } from '../api/types';".to_string());
    if !session_model_types.is_empty() {
        imports.push(format!(
            "import type {{ {} }} from '../model';",
            session_model_types.join(", ")
        ));
    }
    imports.push("import { LifecycleEventName } from '../model';".to_string());
    imports
        .push("import { currentUserIdResponseFromJson } from './codec/coreResponses';".to_string());
    imports.push("import { emitLifecycleEvent, invokeBool, invokeMap, invokeVoid, sdkErrorPayloadFromError, userIdFromRequest } from './codec/nativeInvoke';".to_string());
    if !session_wire_imports.is_empty() {
        imports.push(format!(
            "import {{ {} }} from './codec/wireCodec';",
            session_wire_imports.join(", ")
        ));
    }
    imports.push(
        "import type { ConnectTokenRefresher } from '../contract/bridge_contract';".to_string(),
    );
    imports.push("import { FlareSdkException } from '../bridge/flareSdkException';".to_string());
    imports
        .push("import { PlatformLifecycle } from '../../lifecycle/platformLifecycle';".to_string());
    imports.push("import { DefaultEventsApi } from './module/DefaultEventsApi';".to_string());
    for (prop, _, pascal_suffix) in ADAPTER_FACADE_PROPS {
        if matches!(*prop, "events" | "messageBuilder") {
            continue;
        }
        imports.push(format!(
            "import {{ Default{pascal_suffix}Api }} from './module/Default{pascal_suffix}Api';"
        ));
    }
    imports.push(
        "import { DefaultMessageBuilderApi } from './module/DefaultMessageBuilderApi';".to_string(),
    );

    Ok(imports)
}

fn render_facade(imports: Vec<String>, session_methods: Vec<String>) -> String {
    let mut props_init = Vec::new();
    let mut props_decl = Vec::new();
    for (prop, iface, pascal_suffix) in ADAPTER_FACADE_PROPS {
        let class_name = match *prop {
            "messageBuilder" => "DefaultMessageBuilderApi".to_string(),
            "events" => "DefaultEventsApi".to_string(),
            _ => format!("Default{pascal_suffix}Api"),
        };
        props_decl.push(format!("  readonly {prop}: {iface};"));
        props_init.push(format!("    this.{prop} = new {class_name}(bridge);"));
    }
    props_decl.push(
        "  /** The bridge this client calls the core through; extension packages share it. */"
            .to_string(),
    );
    props_decl.push("  readonly bridge: NativeBridge;".to_string());
    props_decl.push("  private platformLifecycle: PlatformLifecycle | null = null;".to_string());

    let mut lines = imports;
    lines.extend([
        String::new(),
        "export class DefaultFlareImClient implements FlareImClient {".to_string(),
    ]);
    lines.extend(props_decl);
    lines.extend([
        String::new(),
        "  constructor(bridge: NativeBridge) {".to_string(),
        "    this.bridge = bridge;".to_string(),
    ]);
    lines.extend(props_init);
    lines.extend(["  }".to_string(), String::new()]);
    lines.extend(session_methods);
    lines.extend([
        String::new(),
        "  /**".to_string(),
        "   * Installs the PlatformLifecycle (replacing a previous one) unless init turned it off. Never".to_string(),
        "   * throws: init has already succeeded in the core, so a runtime whose globals cannot carry".to_string(),
        "   * listeners only loses the automatic reports.".to_string(),
        "   */".to_string(),
        "  private replacePlatformLifecycle(install: boolean): void {".to_string(),
        "    this.uninstallPlatformLifecycle();".to_string(),
        "    if (!install) return;".to_string(),
        "    const reportFailure = (error: unknown) => console.warn('[flare-core] platform lifecycle', error);".to_string(),
        "    try {".to_string(),
        "      this.platformLifecycle = new PlatformLifecycle({".to_string(),
        "        notifyNetworkChange: (request) => this.connection.notifyNetworkChange(request),".to_string(),
        "        setAppState: (request) => this.lifecycle.setAppState(request),".to_string(),
        "      }, { onError: reportFailure }).install();".to_string(),
        "    } catch (error) {".to_string(),
        "      this.platformLifecycle = null;".to_string(),
        "      reportFailure(error);".to_string(),
        "    }".to_string(),
        "  }".to_string(),
        String::new(),
        "  private uninstallPlatformLifecycle(): void {".to_string(),
        "    this.platformLifecycle?.dispose();".to_string(),
        "    this.platformLifecycle = null;".to_string(),
        "  }".to_string(),
    ]);
    lines.push("}".to_string());
    lines.join("\n")
}
