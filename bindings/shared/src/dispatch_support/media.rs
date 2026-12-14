use super::{MediaSource, Result, Value, binding_invalid_parameter, from_value};

/// A required [`MediaSource`] field: `{"kind": "uploaded" | "path" | "uri" | "blob", "value": "…"}`.
pub fn media_source(value: &Value, key: &str) -> Result<MediaSource> {
    let raw = value
        .get(key)
        .cloned()
        .ok_or_else(|| binding_invalid_parameter(format!("missing JSON field: {key}")))?;
    from_value(raw, key)
}

pub(crate) fn media_description(value: &Value) -> Result<Option<&str>> {
    let payload = match value.get("payload") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Object(payload)) => payload,
        _ => return Err(binding_invalid_parameter("invalid payload")),
    };
    match payload.get("description") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        _ => Err(binding_invalid_parameter("invalid payload.description")),
    }
}
