use flare_im_core_engine::serde_json::Value;
use zeroize::Zeroize;

/// Owns the copy made at the host boundary while an async call is queued.
pub struct InvokeRequestJson {
    json: String,
    sensitive: bool,
}

impl InvokeRequestJson {
    pub fn new(operation: &str, json: String) -> Self {
        Self {
            json,
            sensitive: operation == "plugin.capability_complete",
        }
    }

    pub fn as_str(&self) -> &str {
        &self.json
    }
}

impl Drop for InvokeRequestJson {
    fn drop(&mut self) {
        if self.sensitive {
            self.json.zeroize();
        }
    }
}

#[derive(Debug, Clone)]
pub struct BindingRequest {
    pub operation: String,
    pub payload: Value,
}

#[derive(Debug, Clone)]
pub struct BindingResponse {
    pub payload: Value,
    pub is_unit: bool,
}

impl BindingRequest {
    pub fn new(operation: impl Into<String>, payload: Value) -> Self {
        Self {
            operation: operation.into(),
            payload,
        }
    }
}

impl BindingResponse {
    pub fn json(payload: Value) -> Self {
        Self {
            payload,
            is_unit: false,
        }
    }

    pub fn unit() -> Self {
        Self {
            payload: Value::Null,
            is_unit: true,
        }
    }
}
