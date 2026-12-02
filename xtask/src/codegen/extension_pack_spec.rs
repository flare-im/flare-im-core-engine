use std::collections::BTreeSet;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde_json::Value;

use super::{
    EnumDef, Event, Field, Method, Model, Module, Pack, Ty, errors, ops, pascal_case, text,
};

#[derive(Clone, Copy)]
pub(super) enum Auth {
    Gateway,
    Local,
}

impl Auth {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Gateway => "gateway",
            Self::Local => "local",
        }
    }
}

type SpecFile = (String, Value);

pub(super) struct Source {
    pub(super) manifest: Value,
    pub(super) models: Vec<SpecFile>,
    pub(super) modules: Vec<SpecFile>,
    pub(super) events: Vec<SpecFile>,
}

impl Source {
    pub(super) fn read(dir: &Path) -> Result<Self> {
        let manifest = load(&dir.join("manifest.json"))?;
        let read = |key| -> Result<Vec<_>> {
            includes(&manifest, key)
                .into_iter()
                .map(|rel| Ok((rel.clone(), load(&dir.join(&rel))?)))
                .collect()
        };
        Ok(Self {
            models: read("models")?,
            modules: read("modules")?,
            events: read("events")?,
            manifest,
        })
    }
}

pub(super) fn load(path: &Path) -> Result<Value> {
    let body = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    serde_json::from_str(&body).with_context(|| format!("parse {}", path.display()))
}

fn includes(manifest: &Value, key: &str) -> Vec<String> {
    match manifest.pointer(&format!("/include/{key}")) {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        Some(Value::String(one)) => vec![one.clone()],
        _ => Vec::new(),
    }
}

fn valid_namespace(namespace: &str) -> bool {
    !namespace.is_empty()
        && namespace.split('.').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
}

pub(super) fn identifier(value: &str) -> String {
    value.replace(['-', '.'], "_")
}

pub(super) fn parse_pack(source: &Source, indexed: bool) -> Result<Pack> {
    let manifest = &source.manifest;
    let namespace = text(manifest, "namespace").context("manifest.json: namespace is required")?;
    if !valid_namespace(&namespace) {
        bail!("manifest.json: invalid namespace {namespace:?}");
    }
    let name = text(manifest, "name").unwrap_or_else(|| namespace.clone());
    let packages = manifest.get("packages").cloned().unwrap_or(Value::Null);
    let package = |platform: &str, key: &str| packages.get(platform).and_then(|p| text(p, key));
    let types = parse_pack_types(source)?;
    let modules = parse_pack_modules(source, &namespace, indexed, &types.names)?;
    let events = parse_pack_events(source, &namespace, &types.models)?;
    let swift_core =
        package("swift", "corePath").unwrap_or_else(|| "../flare-core-apple-sdk".into());
    Ok(Pack {
        dart_name: package("dart", "name").unwrap_or_else(|| identifier(&name)),
        dart_core: package("dart", "corePath")
            .unwrap_or_else(|| "../flare-core-flutter-sdk".into()),
        kotlin_package: package("kotlin", "package")
            .unwrap_or_else(|| format!("com.flare.im.ext.{}", identifier(&name).replace('_', ""))),
        swift_module: package("swift", "module").unwrap_or_else(|| pascal_case(&identifier(&name))),
        swift_core,
        ts_name: package("typescript", "name").unwrap_or_else(|| name.clone()),
        version: text(manifest, "apiVersion").unwrap_or_else(|| "0.1.0".into()),
        description: text(manifest, "description")
            .unwrap_or_else(|| format!("Typed operations of the {namespace} extension.")),
        namespace,
        name,
        enums: types.enums,
        models: types.models,
        modules,
        events,
        errors: types.errors,
    })
}

struct PackTypes {
    enums: Vec<EnumDef>,
    models: Vec<Model>,
    errors: Vec<errors::ErrorTable>,
    names: PackTypeNames,
}

struct PackTypeNames {
    names: BTreeSet<String>,
    enums: BTreeSet<String>,
}

impl PackTypeNames {
    fn resolve(&self, relative_path: &str, owner: &str, raw: &str) -> Result<(Ty, bool)> {
        parse_type(raw, &self.names, &self.enums)
            .with_context(|| format!("{relative_path}: {owner} has unknown type {raw:?}"))
    }
}

fn parse_pack_types(source: &Source) -> Result<PackTypes> {
    let mut raw_enums = Vec::new();
    let mut raw_models = Vec::new();
    let mut error_tables = Vec::new();
    for (rel, group) in &source.models {
        error_tables.extend(errors::table(rel, group)?);
        for item in group
            .get("enums")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            raw_enums.push((rel.clone(), item.clone()));
        }
        for item in group
            .get("models")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            raw_models.push((rel.clone(), item.clone()));
        }
    }
    for (rel, group) in &source.events {
        for model in group["payloadModels"].as_array().into_iter().flatten() {
            raw_models.push((rel.clone(), model.clone()));
        }
    }
    let mut names = BTreeSet::new();
    let mut enum_names = BTreeSet::new();
    for (rel, item) in raw_enums.iter().chain(&raw_models) {
        let name = text(item, "name").with_context(|| format!("{rel}: a type without a name"))?;
        if !names.insert(name.clone()) {
            bail!("{rel}: type {name} is declared twice");
        }
    }
    for table in &error_tables {
        if !names.insert(table.name.clone()) {
            bail!("error table {} clashes with a declared type", table.name);
        }
    }
    let enums = raw_enums
        .iter()
        .map(|(_, item)| {
            let name = text(item, "name").unwrap_or_default();
            enum_names.insert(name.clone());
            EnumDef {
                name,
                description: text(item, "description"),
                values: item
                    .get("values")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect(),
            }
        })
        .collect::<Vec<_>>();
    if let Some(empty) = enums.iter().find(|e| e.values.is_empty()) {
        bail!("enum {} has no values", empty.name);
    }
    let names = PackTypeNames {
        names,
        enums: enum_names,
    };
    let models = parse_pack_models(&raw_models, &names)?;
    Ok(PackTypes {
        enums,
        models,
        errors: error_tables,
        names,
    })
}

fn parse_pack_models(raw_models: &[(String, Value)], types: &PackTypeNames) -> Result<Vec<Model>> {
    let mut models = Vec::new();
    for (rel, item) in raw_models {
        let model_name = text(item, "name").unwrap_or_default();
        let mut fields = Vec::new();
        for field in item
            .get("fields")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let name = text(field, "name")
                .with_context(|| format!("{rel}: {model_name} has a field without a name"))?;
            let raw = text(field, "type").with_context(|| {
                format!(
                    "{rel}: {model_name}.{name} has unknown type {}",
                    field["type"]
                )
            })?;
            let (ty, nullable) = types.resolve(rel, &format!("{model_name}.{name}"), &raw)?;
            let required = field
                .get("required")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let wire = text(field, "wireName").unwrap_or_else(|| name.clone());
            fields.push(Field {
                wire,
                name: if RESERVED_FIELDS
                    .split_ascii_whitespace()
                    .any(|word| word == name)
                {
                    format!("{name}Value")
                } else {
                    name
                },
                ty,
                optional: nullable || !required,
                description: text(field, "description"),
                sensitive: field
                    .get("sensitive")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            });
        }
        models.push(Model {
            name: model_name,
            description: text(item, "description"),
            fields,
        });
    }
    Ok(models)
}

fn parse_pack_modules(
    source: &Source,
    namespace: &str,
    indexed: bool,
    types: &PackTypeNames,
) -> Result<Vec<Module>> {
    let mut modules = Vec::new();
    let mut operations = BTreeSet::new();
    for (rel, item) in &source.modules {
        let key = text(item, "key").with_context(|| format!("{rel}: key is required"))?;
        let mut methods = Vec::new();
        for method in item
            .get("methods")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let name =
                text(method, "name").with_context(|| format!("{rel}: a method without a name"))?;
            let operation = text(method, "operation")
                .with_context(|| format!("{rel}: {name} has no operation"))?;
            if !under_namespace(&operation, namespace) {
                bail!("{rel}: {name} operation {operation} is outside namespace {namespace}");
            }
            if !operations.insert(operation.clone()) {
                bail!("{rel}: operation {operation} is declared twice");
            }
            let auth = match method.get("auth") {
                Some(Value::String(mode)) if mode == "gateway" => Some(Auth::Gateway),
                Some(Value::String(mode)) if mode == "local" => Some(Auth::Local),
                None if !indexed => None,
                _ => bail!(
                    "{rel}: {operation}.auth: expected 'gateway' or 'local', got {}",
                    method["auth"]
                ),
            };
            for key in ["request", "response"] {
                verify_type_field(method, key)
                    .with_context(|| format!("{rel}: {operation}.{key}"))?;
            }
            methods.push(Method {
                request: ops::request(method, |raw| {
                    types.resolve(rel, &format!("{operation}.request"), raw)
                })?,
                response: ops::response(text(method, "response"), |raw| {
                    types.resolve(rel, &format!("{operation}.response"), raw)
                })?,
                description: text(method, "description"),
                name,
                operation,
                auth,
            });
        }
        modules.push(Module {
            key,
            description: text(item, "description"),
            methods,
        });
    }
    Ok(modules)
}

fn parse_pack_events(source: &Source, namespace: &str, models: &[Model]) -> Result<Vec<Event>> {
    let unit_or_model = |rel: &str, owner: &str, raw: Option<String>| -> Result<Option<String>> {
        match raw.as_deref() {
            None | Some("Unit" | "Void") => Ok(None),
            Some(name) if models.iter().any(|model| model.name == name) => {
                Ok(Some(name.to_owned()))
            }
            Some(other) => {
                bail!("{rel}: {owner} has unknown type {other:?}; expected a model or Unit")
            }
        }
    };
    let mut events = Vec::new();
    let mut event_ids = BTreeSet::new();
    for (rel, group) in &source.events {
        for item in group
            .get("events")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let event_type =
                text(item, "type").with_context(|| format!("{rel}: an event without a type"))?;
            if !under_namespace(&event_type, namespace) {
                bail!("{rel}: event {event_type} is outside namespace {namespace}");
            }
            if !event_ids.insert(event_type.clone()) {
                bail!("{rel}: event {event_type} is declared twice");
            }
            verify_type_field(item, "payload")
                .with_context(|| format!("{rel}: {event_type}.payload"))?;
            events.push(Event {
                payload: unit_or_model(
                    rel,
                    &format!("{event_type}.payload"),
                    text(item, "payload"),
                )?,
                description: text(item, "description"),
                event_type,
            });
        }
    }
    Ok(events)
}

fn under_namespace(id: &str, namespace: &str) -> bool {
    id.strip_prefix(namespace)
        .is_some_and(|rest| rest.starts_with('.'))
}

fn verify_type_field(value: &Value, key: &str) -> Result<()> {
    if let Some(raw) = value.get(key)
        && !raw.is_null()
        && text(value, key).is_none()
    {
        bail!("unknown type {raw}");
    }
    Ok(())
}

// All generated languages keep one field identifier while preserving the source wire key.
const RESERVED_FIELDS: &str = "class default in is operator enum struct protocol extension func +    var let return switch case where as import init self super true false nil null new this +    interface fun val object package when typealias repeat internal static try catch final void +    with do else for if while break continue required throws deinit subscript inout dynamic";

/// A spec type: `T`, `T?` (nullable), `T[]`, `StringList`, primitives in either case.
pub(super) fn parse_type(
    raw: &str,
    names: &BTreeSet<String>,
    enums: &BTreeSet<String>,
) -> Result<(Ty, bool)> {
    let raw = raw.trim();
    if let Some(inner) = raw.strip_suffix('?').or_else(|| {
        raw.rsplit_once('|')
            .and_then(|(ty, tail)| (tail.trim() == "null").then_some(ty))
    }) {
        return Ok((parse_type(inner, names, enums)?.0, true));
    }
    if let Some(inner) = raw.strip_suffix("[]") {
        let (ty, optional) = parse_type(inner, names, enums)?;
        if optional {
            bail!("a list element cannot be nullable: {raw:?}");
        }
        return Ok((Ty::List(Box::new(ty)), false));
    }
    let ty = match raw.to_ascii_lowercase().as_str() {
        "string" => Ty::Str,
        "boolean" | "bool" => Ty::Bool,
        "int32" | "int" | "uint32" => Ty::I32,
        "int64" | "long" => Ty::I64,
        "uint64" => Ty::U64,
        "double" | "float" => Ty::F64,
        "json" => Ty::Json,
        "jsonobject" => Ty::JsonObject,
        "stringlist" => Ty::List(Box::new(Ty::Str)),
        _ if enums.contains(raw) => Ty::Enum(raw.to_owned()),
        _ if names.contains(raw) => Ty::Model(raw.to_owned()),
        _ if let Some(inner) = raw.strip_suffix("List")
            && names.contains(inner) =>
        {
            Ty::List(Box::new(parse_type(inner, names, enums)?.0))
        }
        _ => bail!("unknown type"),
    };
    Ok((ty, false))
}
