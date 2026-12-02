//! Operation shapes of an extension pack and their method rendering per platform.
//!
//! A request is `Unit`, a model, or (lenient) anything else: a non-model value named by the
//! method's `requestKey` is sent as `{ requestKey: value }`; without a key, or a `Unit` request
//! whose `params` is `strict` / `lenient`, the method takes a free parameter map. A response is
//! `Unit` or any spec type, including `T?` and `T[]`.

use anyhow::{Result, bail};
use serde_json::Value;

use super::{
    Ty, dart_decode, dart_encode, dart_type, kotlin_decode, kotlin_encode, kotlin_type,
    swift_decode, swift_decode_optional, swift_encode, swift_identifier, swift_type, text, ts_type,
};

pub(super) enum Request {
    None,
    /// A free parameter map, passed through as the operation's JSON object.
    Params,
    Model(String),
    Keyed {
        key: String,
        ty: Ty,
    },
}

pub(super) enum Response {
    Unit,
    Model(String),
    Value { ty: Ty, nullable: bool },
}

pub(super) fn request(
    method: &Value,
    parse: impl Fn(&str) -> Result<(Ty, bool)>,
) -> Result<Request> {
    let takes_params = matches!(
        method.get("params").and_then(Value::as_str),
        Some("strict" | "lenient")
    );
    let Some(raw) = text(method, "request").filter(|raw| !matches!(raw.as_str(), "Unit" | "Void"))
    else {
        return Ok(if takes_params {
            Request::Params
        } else {
            Request::None
        });
    };
    let (ty, nullable) = parse(&raw)?;
    if nullable {
        bail!("a request cannot be nullable: {raw:?}");
    }
    Ok(match (ty, text(method, "requestKey")) {
        (Ty::Model(name), _) => Request::Model(name),
        (Ty::JsonObject, _) => Request::Params,
        (ty, Some(key)) => Request::Keyed { key, ty },
        (_, None) => Request::Params,
    })
}

pub(super) fn response(
    raw: Option<String>,
    parse: impl Fn(&str) -> Result<(Ty, bool)>,
) -> Result<Response> {
    let Some(raw) = raw.filter(|raw| !matches!(raw.as_str(), "Unit" | "Void")) else {
        return Ok(Response::Unit);
    };
    Ok(match parse(&raw)? {
        (Ty::Model(name), false) => Response::Model(name),
        (ty, nullable) => Response::Value { ty, nullable },
    })
}

/// `T` or `T?` in a language whose JSON type is already nullable (`json`).
fn nullable_type(base: String, ty: &Ty, nullable: bool, suffix: &str) -> String {
    if nullable && !matches!(ty, Ty::Json) {
        format!("{base}{suffix}")
    } else {
        base
    }
}

pub(super) struct Op<'a> {
    pub module: &'a str,
    pub name: &'a str,
    pub operation: &'a str,
    pub request: &'a Request,
    pub response: &'a Response,
}

pub(super) fn dart(op: &Op) -> Vec<String> {
    let (param, body) = match op.request {
        Request::None => (String::new(), "const <String, Object?>{}".to_owned()),
        Request::Params => (
            "[Map<String, Object?> params = const <String, Object?>{}]".into(),
            "params".into(),
        ),
        Request::Model(name) => (format!("{name} request"), "request.toJson()".into()),
        Request::Keyed { key, ty } => (
            format!("{} {key}", dart_type(ty)),
            format!("<String, Object?>{{'{key}': {}}}", dart_encode(ty, key, 0)),
        ),
    };
    let call = format!(
        "_bridge.invoke<Object?>(_operation('{}', '{}', '{}'), {body})",
        op.module, op.name, op.operation
    );
    match op.response {
        Response::Model(response) => vec![
            format!("  Future<{response}> {}({param}) async =>", op.name),
            format!(
                "      {response}.fromJson(_asMap(await {call}, '{}'));",
                op.operation
            ),
        ],
        Response::Unit => vec![
            format!("  Future<void> {}({param}) async {{", op.name),
            format!("    await {call};"),
            "  }".into(),
        ],
        Response::Value { ty, nullable } => vec![
            format!(
                "  Future<{}> {}({param}) async {{",
                nullable_type(dart_type(ty), ty, *nullable, "?"),
                op.name
            ),
            format!("    final value = await {call};"),
            if *nullable {
                format!(
                    "    return value == null ? null : {};",
                    dart_decode(ty, "value", 0, op.operation)
                )
            } else {
                format!("    return {};", dart_decode(ty, "value", 0, op.operation))
            },
            "  }".into(),
        ],
    }
}

pub(super) fn kotlin(op: &Op) -> Vec<String> {
    let (param, body) = match op.request {
        Request::None => (String::new(), "emptyMap<String, Any?>()".to_owned()),
        Request::Params => (
            "params: Map<String, Any?> = emptyMap()".into(),
            "params".into(),
        ),
        Request::Model(name) => (format!("request: {name}"), "request.toMap()".into()),
        Request::Keyed { key, ty } => (
            format!("{key}: {}", kotlin_type(ty)),
            format!("mapOf(\"{key}\" to {})", kotlin_encode(ty, key, 0)),
        ),
    };
    let call = format!(
        "bridge.invoke<Any?>(operation(\"{}\", \"{}\", \"{}\"), {body})",
        op.module, op.name, op.operation
    );
    match op.response {
        Response::Model(response) => vec![format!(
            "    suspend fun {}({param}): {response} = {response}.fromMap(asMap({call}, \"{}\"))",
            op.name, op.operation
        )],
        Response::Unit => vec![
            format!("    suspend fun {}({param}) {{", op.name),
            format!("        {call}"),
            "    }".into(),
        ],
        Response::Value { ty, nullable } => vec![
            format!(
                "    suspend fun {}({param}): {} {{",
                op.name,
                nullable_type(kotlin_type(ty), ty, *nullable, "?")
            ),
            format!("        val value = {call}"),
            if *nullable {
                format!(
                    "        return if (value == null) null else {}",
                    kotlin_decode(ty, "value", 0, op.operation)
                )
            } else {
                format!(
                    "        return {}",
                    kotlin_decode(ty, "value", 0, op.operation)
                )
            },
            "    }".into(),
        ],
    }
}

/// Lines up to the body; the caller closes the function.
pub(super) fn swift(op: &Op) -> Vec<String> {
    let (param, body) = match op.request {
        Request::None => (String::new(), "[String: Any]()".to_owned()),
        Request::Params => ("_ params: [String: Any] = [:]".into(), "params".into()),
        Request::Model(name) => (format!("_ request: {name}"), "request.toJson()".into()),
        Request::Keyed { key, ty } => (
            format!("{}: {}", swift_identifier(key), swift_type(ty)),
            format!(
                "[\"{key}\": {}] as [String: Any]",
                swift_encode(ty, &swift_identifier(key), 0)
            ),
        ),
    };
    let call = format!(
        "try await bridge.invoke(extensionOperation(\"{}\", \"{}\", \"{}\"), request: AnySendable({body}))",
        op.module, op.name, op.operation
    );
    let name = swift_identifier(op.name);
    match op.response {
        Response::Model(response) => vec![
            format!("    public func {name}({param}) async throws -> {response} {{"),
            format!("        let response = {call}"),
            format!(
                "        return try {response}(json: _wireMap(response.value, \"{}\"))",
                op.operation
            ),
        ],
        Response::Unit => vec![
            format!("    public func {name}({param}) async throws {{"),
            format!("        _ = {call}"),
        ],
        Response::Value { ty, nullable } => vec![
            format!(
                "    public func {name}({param}) async throws -> {} {{",
                nullable_type(swift_type(ty), ty, *nullable, "?")
            ),
            format!("        let response = {call}"),
            if *nullable {
                format!(
                    "        return {}",
                    swift_decode_optional(ty, "response.value", op.operation)
                )
            } else {
                format!(
                    "        return {}",
                    swift_decode(ty, "response.value", 0, op.operation)
                )
            },
        ],
    }
}

pub(super) fn typescript(op: &Op) -> String {
    let (param, body) = match op.request {
        Request::None => (String::new(), "{}".to_owned()),
        Request::Params => (
            "params: Record<string, unknown> = {}".into(),
            "params".into(),
        ),
        Request::Model(name) => (format!("request: {name}"), "request".into()),
        Request::Keyed { key, ty } => (format!("{key}: {}", ts_type(ty)), format!("{{ {key} }}")),
    };
    let descriptor = format!(
        "operation('{}', '{}', '{}')",
        op.module, op.name, op.operation
    );
    let typed = |response: String| {
        format!(
            "  {}({param}): Promise<{response}> {{\n    return this.bridge.invoke<{response}>({descriptor}, {body});\n  }}",
            op.name
        )
    };
    match op.response {
        Response::Model(response) => typed(response.clone()),
        Response::Unit => format!(
            "  async {}({param}): Promise<void> {{\n    await this.bridge.invoke<unknown>({descriptor}, {body});\n  }}",
            op.name
        ),
        Response::Value { ty, nullable } => {
            typed(nullable_type(ts_type(ty), ty, *nullable, " | null"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(raw: &str) -> Result<(Ty, bool)> {
        let names = std::collections::BTreeSet::from(["Item".to_string()]);
        super::super::spec::parse_type(raw, &names, &Default::default())
    }

    #[test]
    fn non_model_requests_read_leniently_and_responses_take_any_type() {
        let keyed = request(
            &serde_json::json!({"request": "String", "requestKey": "itemId"}),
            parse,
        )
        .unwrap();
        let loose = request(&serde_json::json!({"request": "StringList"}), parse).unwrap();
        let params = request(
            &serde_json::json!({"request": "Unit", "params": "lenient"}),
            parse,
        )
        .unwrap();
        let none = request(
            &serde_json::json!({"request": "Unit", "params": "none"}),
            parse,
        )
        .unwrap();
        assert!(matches!(keyed, Request::Keyed { ref key, ty: Ty::Str } if key == "itemId"));
        assert!(matches!(loose, Request::Params));
        assert!(matches!(params, Request::Params));
        assert!(matches!(none, Request::None));
        assert!(request(&serde_json::json!({"request": "Item?"}), parse).is_err());

        let nullable = response(Some("Item?".into()), parse).unwrap();
        let list = response(Some("Item[]".into()), parse).unwrap();
        let op = |request, response| Op {
            module: "items",
            name: "get",
            operation: "example.items.get",
            request,
            response,
        };
        let dart = dart(&op(&keyed, &nullable)).join("\n");
        assert!(
            dart.contains("Future<Item?> get(String itemId) async {"),
            "{dart}"
        );
        assert!(dart.contains("{'itemId': itemId}"), "{dart}");
        assert!(
            dart.contains(
                "value == null ? null : Item.fromJson(_asMap(value, 'example.items.get'))"
            ),
            "{dart}"
        );
        let kotlin = kotlin(&op(&params, &list)).join("\n");
        assert!(
            kotlin
                .contains("suspend fun get(params: Map<String, Any?> = emptyMap()): List<Item> {"),
            "{kotlin}"
        );
        let swift = swift(&op(&keyed, &nullable)).join("\n");
        assert!(swift.contains("-> Item? {"), "{swift}");
        let ts = typescript(&op(&loose, &nullable));
        assert!(ts.contains("Promise<Item | null>"), "{ts}");
        assert!(ts.contains("params: Record<string, unknown> = {}"), "{ts}");
    }
}
