//! The outcome of one capability dispatch, shared by the facade, the plugin registry and the plugins.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::domain::error::{ErrorCode, FlareError, Result};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityDispatchResult {
    pub request_id: String,
    pub success: bool,
    pub plugin_id: String,
    pub capability_id: String,
    pub data: Value,
    pub error: Option<String>,
}

impl CapabilityDispatchResult {
    /// gRPC 已返回但业务层 `success == false`（SFU/插件不可用或拒绝）时转为 [`FlareError`]，便于宿主直接提示用户。
    pub fn fail_if_unsuccessful(self) -> Result<Self> {
        if self.success {
            return Ok(self);
        }
        let msg = self
            .error
            .as_ref()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| "capability service returned failure".to_string());
        Err(FlareError::localized(ErrorCode::ServiceUnavailable, msg))
    }
}
