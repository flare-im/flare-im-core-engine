use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityDescriptorDto {
    pub capability_id: String,
    pub plugin_id: String,
    pub version: String,
    pub scope: String,
    pub visibility: String,
    pub permissions: Vec<String>,
    pub message_types: Vec<String>,
    pub timeout_ms: u64,
    pub description: String,
}

#[cfg(not(target_arch = "wasm32"))]
mod grpc {
    use super::CapabilityDescriptorDto;
    use crate::error::{CoreSdkError, Result};
    use flare_im_core_protocol_grpc::capability::{
        CapabilityDescriptor, DispatchCapabilityRequest, DispatchCapabilityResponse,
    };
    use serde_json::Value;

    pub(crate) struct CapabilityCall {
        pub capability_id: String,
        pub app_id: String,
        pub user_id: String,
        pub conversation_id: String,
        pub message_id: String,
        pub payload: Value,
        pub request_id: String,
    }

    impl TryFrom<CapabilityCall> for DispatchCapabilityRequest {
        type Error = CoreSdkError;

        fn try_from(call: CapabilityCall) -> Result<Self> {
            let payload_json = if call.payload.is_null() {
                String::new()
            } else {
                serde_json::to_string(&call.payload)
                    .map_err(|_| CoreSdkError::system("capability request encoding failed"))?
            };
            Ok(Self {
                capability_id: call.capability_id,
                app_id: call.app_id,
                user_id: call.user_id,
                conversation_id: call.conversation_id,
                payload_json,
                request_id: call.request_id,
                message_id: call.message_id,
            })
        }
    }

    pub(crate) struct CapabilityReply {
        pub request_id: String,
        pub success: bool,
        pub plugin_id: String,
        pub capability_id: String,
        pub data: Value,
        pub error: Option<String>,
    }

    impl TryFrom<DispatchCapabilityResponse> for CapabilityReply {
        type Error = CoreSdkError;

        fn try_from(response: DispatchCapabilityResponse) -> Result<Self> {
            let result = response
                .result
                .ok_or_else(|| CoreSdkError::system("Dispatch: empty result"))?;
            let data = if result.result_json.trim().is_empty() {
                Value::Null
            } else {
                serde_json::from_str(&result.result_json)
                    .map_err(|_| CoreSdkError::system("Dispatch: invalid response JSON"))?
            };
            Ok(Self {
                request_id: result.request_id,
                success: result.success,
                plugin_id: result.plugin_id,
                capability_id: result.capability_id,
                data,
                error: (!result.error_message.is_empty()).then_some(result.error_message),
            })
        }
    }

    impl From<CapabilityDescriptor> for CapabilityDescriptorDto {
        fn from(wire: CapabilityDescriptor) -> Self {
            Self {
                capability_id: wire.capability_id,
                plugin_id: wire.plugin_id,
                version: wire.version,
                scope: wire.scope,
                visibility: wire.visibility,
                permissions: wire.permissions,
                message_types: wire.message_types,
                timeout_ms: wire.timeout_ms,
                description: wire.description,
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use grpc::{CapabilityCall, CapabilityReply};

#[derive(Deserialize)]
pub(crate) struct HttpCapabilityDirectory {
    #[serde(default)]
    pub(crate) capabilities: Vec<HttpCapabilityDescriptor>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct HttpCapabilityDescriptor {
    capability_id: String,
    plugin_id: String,
    version: String,
    scope: String,
    visibility: String,
    permissions: Vec<String>,
    message_types: Vec<String>,
    timeout_ms: u64,
    description: String,
}

impl From<HttpCapabilityDescriptor> for CapabilityDescriptorDto {
    fn from(value: HttpCapabilityDescriptor) -> Self {
        Self {
            capability_id: value.capability_id,
            plugin_id: value.plugin_id,
            version: value.version,
            scope: value.scope,
            visibility: value.visibility,
            permissions: value.permissions,
            message_types: value.message_types,
            timeout_ms: value.timeout_ms,
            description: value.description,
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../../tests/unit/infrastructure/protocol/wire/capability/tests.rs"]
mod tests;

#[derive(Deserialize)]
pub(crate) struct HttpCapabilityReply {
    request_id: String,
    #[serde(default)]
    success: bool,
    #[serde(default)]
    plugin_id: String,
    capability_id: String,
    data: serde_json::Value,
    error: Option<String>,
}

impl From<HttpCapabilityReply> for crate::extension::capability::CapabilityDispatchResult {
    fn from(reply: HttpCapabilityReply) -> Self {
        Self {
            request_id: reply.request_id,
            success: reply.success,
            plugin_id: reply.plugin_id,
            capability_id: reply.capability_id,
            data: reply.data,
            error: reply.error,
        }
    }
}
